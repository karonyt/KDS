//! karo だけのイベントの担当 D（文字・コマンド）。docs/karo-events.md の D の節。
//!
//! - `signChange`（看板の文字）: 統合版の BlockActorData・Java の SIGN_UPDATE は、どちらも `BlockEv::SignEdit` になる。
//!   players.rs の `Event::Block` で、blocks/mod.rs の sign_edit より前に `sign_before`、あとに `sign_after`。
//! - `bookEdit`（本と羽ペン）: 統合版の BookEdit（97）・Java の EDIT_BOOK。購読があるときだけ、session.rs・java/play.rs が
//!   `Event::BookEdit` を積み、players.rs で `book_edit` が before → 書く → after。購読が無ければ今までどおりその場で書く。
//! - `commandRun`（どのコマンドでも打つ前・打ったあと）: commands.rs の `run_line` の入口で `command_run`。
//!   送り主の種類は、打つ所が `mark` で置く（Player・CommandBlock・Function・Entity・Script）。置かれていない入れ子
//!   （execute の run・JS が内部で打つ scoreboard など）は出さない。置かれていない一番外（depth 0・JS の外）は Server。
//!   JS の中から来た物（runCommand）は before が呼ばれない（入れ子では呼ばない仕組み）。after は届く。

use super::events::{bdesc, pdesc, target_desc, with_frame};
use super::kevents::{self as kv, K};
use crate::game::blocks;
use crate::game::books;
use crate::game::commands::{Ctx, Ent, Out, W};
use crate::game::players::Outbox;
use crate::game::session::{Session, Shared};
use crate::nethernet::server::ConnId;
use crate::proto::nbt::{Compound, Value};
use serde_json::{json, Value as J};
use std::cell::Cell;
use std::collections::HashMap;

// ---- 看板 ----

const SIGN_MAX: usize = 256;

/// sign_before から sign_after へ渡すもの（変えた面・前の文字・書いた文字）
pub struct SignPending {
    p: [i32; 3],
    sides: Vec<(&'static str, String, String)>,
}

fn side_name(k: &str) -> &'static str {
    if k == "BackText" {
        "Back"
    } else {
        "Front"
    }
}

fn cut_bytes(s: &str, max: usize) -> String {
    let mut out = String::new();
    for ch in s.chars() {
        if out.len() + ch.len_utf8() > max {
            break;
        }
        out.push(ch);
    }
    out
}

/// 看板の文字を書く前（players.rs）。Err なら止めた（元の文字をその人へ送り直してある）。書き換えは data の Text を変える。
/// 購読が無い・看板でない・文字が変わらないときは Ok(None)（今までどおり）。
pub fn sign_before(sessions: &HashMap<ConnId, Session>, shared: &Shared, id: ConnId, p: [i32; 3], data: &mut Compound, out: &mut Outbox) -> Result<Option<SignPending>, ()> {
    if !kv::wants_any(&[K::SIGN, K::SIGN_B]) {
        return Ok(None);
    }
    let Some(me) = sessions.get(&id) else { return Ok(None) };
    let Some(w) = shared.world() else { return Ok(None) };
    let rid = w.block_at(p, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
    let name = shared.blocks.by_hash(rid).map(|b| b.name.as_str()).unwrap_or("");
    if !name.ends_with("_sign") || !blocks::may_interact(me, p) {
        return Ok(None);
    }
    let be = w.block_entity(p, &shared.blocks, shared.fallback_block).unwrap_or_default();
    if be.int("IsWaxed") == Some(1) {
        return Ok(None);
    }
    // 文字が変わった面（ふつうは 1 つ）
    let mut sides = vec![];
    for k in ["FrontText", "BackText"] {
        let Some(text) = data.compound(k).and_then(|t| t.str("Text")) else { continue };
        let text = text.trim_end_matches('\n');
        let prev = be.compound(k).and_then(|t| t.str("Text")).unwrap_or("").to_string();
        if text != prev && text.len() <= SIGN_MAX {
            sides.push((k, prev, text.to_string()));
        }
    }
    if sides.is_empty() {
        return Ok(None);
    }
    if kv::wants(K::SIGN_B) {
        let player = pdesc(me);
        let block = bdesc(shared, me.dim, p, rid);
        for (k, prev, text) in sides.iter_mut() {
            let r = kv::before(K::SIGN_B, json!({ "player": player, "block": block, "side": side_name(k), "text": text, "prev": prev }));
            if kv::cancelled(&r) {
                // クライアントは書いたつもりなので、今の看板を送り直す
                let mut b = be.clone();
                if b.str("id").is_none() {
                    b.insert("id", Value::String(if name.ends_with("hanging_sign") { "HangingSign" } else { "Sign" }.into()));
                }
                b.insert("x", Value::Int(p[0]));
                b.insert("y", Value::Int(p[1]));
                b.insert("z", Value::Int(p[2]));
                out.push(id, blocks::block_actor_data(p, &b));
                return Err(());
            }
            if let Some(t) = r.as_ref().and_then(|r| r["text"].as_str()) {
                *text = cut_bytes(t.trim_end_matches('\n'), SIGN_MAX);
            }
        }
        for (k, _, text) in &sides {
            let mut side = data.compound(k).cloned().unwrap_or_default();
            side.insert("Text", Value::String(text.clone()));
            data.insert(*k, Value::Compound(side));
        }
    }
    Ok(Some(SignPending { p, sides }))
}

/// 看板に書いたあと（players.rs）。本当に書けた面だけ after を出す
pub fn sign_after(sessions: &HashMap<ConnId, Session>, shared: &Shared, id: ConnId, a: SignPending) {
    if !kv::wants(K::SIGN) {
        return;
    }
    let (Some(me), Some(w)) = (sessions.get(&id), shared.world()) else { return };
    let be = w.block_entity(a.p, &shared.blocks, shared.fallback_block).unwrap_or_default();
    let rid = w.block_at(a.p, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
    for (k, prev, text) in a.sides {
        if be.compound(k).and_then(|t| t.str("Text")) != Some(text.as_str()) {
            continue;
        }
        kv::after(K::SIGN, json!({ "player": pdesc(me), "block": bdesc(shared, me.dim, a.p, rid), "side": side_name(k), "text": text, "prev": prev }));
    }
}

// ---- 本と羽ペン ----

/// 本の書き込み（購読があるときだけ Event::BookEdit で players.rs へ）
pub enum BookReq {
    /// 統合版の BookEdit（持ち物の場所・書き込み 1 つ）
    Edit(usize, books::Edit),
    /// Java の EDIT_BOOK（ホットバーの場所・全ページ・署名なら題）
    Java(usize, Vec<String>, Option<String>),
}

/// bookEdit を購読しているか（session.rs・java/play.rs）
pub fn wants_book() -> bool {
    kv::wants_any(&[K::BOOK, K::BOOK_B])
}

/// 本を書く（players.rs の Event::BookEdit）: before で止める・ページを書き換える → 書く → after
pub fn book_edit(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, req: BookReq) {
    let Some(me) = sessions.get(&id) else { return };
    let slot = match &req {
        BookReq::Edit(s, _) | BookReq::Java(s, _, _) => *s,
    };
    if !books::is_writable(me, shared, slot) {
        return;
    }
    let Some(st) = me.inv.main[slot].as_ref() else { return };
    let prev = books::pages(st);
    // 書いたあとのページと署名（題・書いた人・xuid）
    let (mut pages, sign) = match req {
        BookReq::Edit(_, e) => {
            let Some(ps) = books::edited(prev.clone(), &e) else { return };
            let sign = match e {
                books::Edit::Sign { title, author, xuid } => Some((title, author, xuid)),
                _ => None,
            };
            (ps, sign)
        }
        BookReq::Java(_, ps, title) => (ps.into_iter().take(books::MAX_PAGES).collect::<Vec<_>>(), title.map(|t| (t, me.identity.display_name.clone(), me.identity.xuid.clone()))),
    };
    let mut sign = sign.map(|(t, a, x)| (t.chars().take(32).collect::<String>(), a, x));
    let mut rewritten = false;
    if kv::wants(K::BOOK_B) {
        let r = kv::before(
            K::BOOK_B,
            json!({ "player": pdesc(me), "slot": slot, "pages": pages, "prev": prev, "title": sign.as_ref().map(|s| &s.0), "author": sign.as_ref().map(|s| &s.1), "signing": sign.is_some() }),
        );
        if kv::cancelled(&r) {
            // クライアントは書いたつもりなので、本を送り直す
            sessions.get_mut(&id).unwrap().resend_slot(slot);
            return;
        }
        if let Some(r) = r {
            if let Some(ps) = r["pages"].as_array() {
                let ps: Vec<String> = ps.iter().take(books::MAX_PAGES).map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())).collect();
                rewritten |= ps != pages;
                pages = ps;
            }
            if let (Some(s), Some(t)) = (sign.as_mut(), r["title"].as_str()) {
                s.0 = t.chars().take(32).collect();
            }
        }
    }
    let signing = sign.is_some();
    let (title, author) = sign.as_ref().map(|s| (s.0.clone(), s.1.clone())).unzip();
    let me = sessions.get_mut(&id).unwrap();
    books::store(me, shared, slot, &pages, sign);
    if rewritten && !signing {
        me.resend_slot(slot);
    }
    if kv::wants(K::BOOK) {
        let pages = me.inv.main[slot].as_ref().map(books::pages).unwrap_or_default();
        kv::after(K::BOOK, json!({ "player": pdesc(me), "slot": slot, "pages": pages, "prev": prev, "title": title, "author": author, "signing": signing }));
    }
}

// ---- コマンド ----

thread_local! {
    /// 次の run_line の送り主の種類（mark で置き、command_run で取る）
    static SRC: Cell<Option<&'static str>> = const { Cell::new(None) };
}

/// commandRun を購読しているか（commands.rs の run_line）
#[inline]
pub fn wants_cmd() -> bool {
    kv::wants_any(&[K::CMD, K::CMD_B])
}

/// 次に打つコマンドの送り主の種類（Player・CommandBlock・Function・Entity・Script）。run_line の直前に置く。購読が無ければ何もしない
#[inline]
pub fn mark(src: &'static str) {
    if wants_cmd() {
        SRC.with(|s| s.set(Some(src)));
    }
}

/// JS が動いている間か（ENGINE を借りている）
fn in_js() -> bool {
    super::ENGINE.with(|e| e.try_borrow_mut().is_err())
}

/// run_line の入口（commandRun を購読しているとき）。before で止める・行を書き換える → run → after
pub fn command_run(w: &mut W, ctx: &Ctx, line: &str, o: &mut Out, run: fn(&mut W, &Ctx, &str, &mut Out)) {
    let marked = SRC.with(|s| s.take());
    let ty = match marked {
        Some(t) => t,
        // 印の無い入れ子（execute の run など）・JS が内部で打つ物は出さない
        None if w.depth > 0 || in_js() => return run(w, ctx, line, o),
        None => "Server",
    };
    let mut line = line.trim().trim_start_matches('/').to_string();
    let source = match ctx.executor {
        Some(Ent::Player(c)) => w.sessions.get(&c).map(pdesc).unwrap_or(J::Null),
        Some(Ent::Mob(r)) | Some(Ent::Item(r)) | Some(Ent::Proj(r)) => target_desc(w.sessions, w.ents, r),
        None => J::Null,
    };
    let block = if ty == "CommandBlock" {
        let p = [ctx.pos[0].floor() as i32, ctx.pos[1].floor() as i32, ctx.pos[2].floor() as i32];
        let _d = crate::game::dim::enter(ctx.dim);
        let rid = w.shared.world().and_then(|x| x.block_at(p, &w.shared.blocks, w.shared.air, w.shared.fallback_block)).unwrap_or(w.shared.air);
        bdesc(w.shared, ctx.dim, p, rid)
    } else {
        J::Null
    };
    if kv::wants(K::CMD_B) {
        let ev = json!({ "type": ty, "source": source, "block": block, "dim": ctx.dim, "line": line });
        let r = with_frame(super::host_from_w(w), || kv::before(K::CMD_B, ev));
        if kv::cancelled(&r) {
            return;
        }
        if let Some(l) = r.as_ref().and_then(|r| r["line"].as_str()) {
            line = l.trim().trim_start_matches('/').to_string();
        }
    }
    let (start, s0) = (o.msgs.len(), o.success);
    run(w, ctx, &line, o);
    if kv::wants(K::CMD) {
        let outs: Vec<J> = o.msgs[start..].iter().map(|(k, ok, p)| json!({ "translate": k, "with": p, "success": ok })).collect();
        kv::after(K::CMD, json!({ "type": ty, "source": source, "block": block, "dim": ctx.dim, "line": line, "success": o.success.saturating_sub(s0), "outs": outs }));
    }
}
