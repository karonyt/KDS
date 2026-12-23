//! karo だけの「その人にだけ見せる」表示（`globalThis.karo.display`。JS は js/api/99-karo-display.js、一覧は docs/karo-display.md）。
//! どれも Player を 1 人指定して、その人の接続にだけ送る（全員共通の world.scoreboard・onScreenDisplay とは別）。
//!
//! パケットの形は gophertunnel（1.26.60 の v1.63.0 と 1.26.70 の gophertunnel-2670）の Marshal で確かめた（12/19）。
//! 1.26.60 → 1.26.70 で変わったのは Text の Queue だけ（翻訳・ポップアップ・ジュークボックスの型。proto/v2670.rs が足す）。
//! ToastRequest・BossEvent・SetDisplayObjective・SetScore・SetTitle・NPCDialogue・NPCRequest・ServerSettingsRequest/Response・
//! AddActor・RemoveActor・MoveActorAbsolute・SetActorData は 2 つの版で同じ。
//!
//! - 文字（Text 3 Popup・4 JukeboxPopup・5 Tip・6 System）: 文字か、翻訳キー＋引数（3・4 だけ。5・6 の Text は引数の欄が無い）。
//! - トースト（ToastRequest 186）: 題・本文。
//! - ボスバー（BossEvent 74）: 1 本ごとに見えない仮のエンティティ（AddActor をその人にだけ）を作り、その番号で出す。
//!   KDS のカスタムボス（mobs/custom_ai.rs）で「バーの絵（BossEvent 0）がエンティティより先に届くと出ない」と分かっているので、
//!   エンティティを先に送り、0（出す）を 1 秒ごとに送り直す（BDS と同じ）。割合・題・色は 0 のあとに 4・5・6 を全部の欄を書いて送る
//!   （1.26.70 は短い形を読めない。0d370427）。仮のエンティティは毎 tick 見て、4 マス以上離れたらその人の足もとの 10 マス下（BAR_DOWN）へ動かす。
//!   次元を移ったら（クライアントはエンティティを捨てる）40 tick あとに作り直す。抜けたら忘れる。
//!   ロード画面なしの移動（game/moving.rs）は、送った AddActor・BossEvent を覚えていて消すので、ここでは何もしない。
//! - スコア（SetDisplayObjective 107・SetScore 108）: その人だけ、表示枠（list・sidebar・belowname）を仮の目的「karo:pp_<枠>」で上書きする。
//!   上書きしている枠には、全員共通の表示（/scoreboard objectives setdisplay・world.scoreboard）を送らない（game/cmd_score.rs）。
//!   外すと仮の目的を消し、共通の表示をその人に送り直す。ロード画面なしの移動では、移る前に仮の目的を消す（moving.rs の depart）。
//! - NPC の会話の画面（NPCDialogue 169・NPCRequest 98）: 指定のエンティティか、その人にだけ見える仮の NPC で開く。
//!   ボタン・閉じたは、フォームと同じ道（st.forms → __karo_form_done）でそのパックへ返す。
//! - 設定画面のサーバーのタブ（ServerSettingsRequest 102 → ServerSettingsResponse 103）: その人（か全員の既定）のフォームを返す。
//!   返事は ModalFormResponse（101）で来るので、フォームと同じ道で返す。

use super::host::{player_conn, Pk};
use super::{st, with_w};
use crate::game::commands::{Ent, W};
use crate::game::session::{Session, State};
use crate::proto::packets::packet;
use crate::proto::packets_cmd::{self as pc, ScoreEntry};
use rquickjs::{Ctx, Function, Object, Result};
use std::cell::RefCell;
use std::collections::HashMap;

const ID_TEXT: u32 = 9;
const ID_ADD_ACTOR: u32 = 13;
const ID_SET_ACTOR_DATA: u32 = 39;
const ID_BOSS_EVENT: u32 = 74;
const ID_SERVER_SETTINGS_RESPONSE: u32 = 103;
const ID_NPC_DIALOGUE: u32 = 169;
const ID_TOAST: u32 = 186;

/// 仮のスコアの行の番号（cmd_score の Scoreboard::entry_id は 1 から数えるので、ぶつからない高い所から）
const ENTRY_BASE: i64 = 1 << 52;
/// ボスバーの仮のエンティティの種類（見えない・動かない・音なし・大きさ 0）
const BAR_ACTOR: &str = "minecraft:slime";
/// 仮のエンティティを足もとから下へ離す高さ。大きさ 0 でも、置く先のマスの中にいると、客は「体がじゃま」と見て置かない
/// （職業の報酬のバーが出ている約 3 秒、足元へ縦に積めなかった。#1630 の動画で、バーが消えた瞬間にだけ置けていた）。
/// 10 は Geyser（core/.../session/cache/BossBar.java の addBossEntity: `position().down(10)`・大きさ 0）と同じ。
/// 4 マス離れるまでは追わないので足もとの 6〜14 マス下になり、手（目から 7 マス）が届かない
const BAR_DOWN: f32 = 10.0;
/// 次元を移ってから作り直すまで（tick）
const REDO_AFTER_DIM: u64 = 40;
/// duration つきの Popup・JukeboxPopup・Tip を送り直す間（tick）。クライアントが自分で消すまでの時間は本物のクライアントで
/// 測れていない（偽クライアントは絵を出さない）ので、1 秒ごとに送り直す（クライアントが 1 秒より長く出すなら途切れない）
const TEXT_RESEND: u64 = 20;

/// options の duration（tick）→ 終わる tick。書かない・0 以下は None（ずっと）
fn until_of(j: &serde_json::Value, now: u64) -> Option<u64> {
    j["duration"].as_f64().filter(|d| *d >= 1.0).map(|d| now + d as u64)
}

/// duration つきの文字（送り直す）
#[derive(Clone, Debug)]
struct Timed {
    ty: u8,
    pkt: Vec<u8>,
    until: u64,
    next: u64,
}

#[derive(Clone, Debug)]
struct Bar {
    id: String,
    uid: i64,
    title: String,
    pct: f32,
    color: u8,
    overlay: u8,
    /// 仮のエンティティを最後に置いた所
    at: [f32; 3],
    /// duration: この tick で消す
    until: Option<u64>,
}

#[derive(Clone, Debug)]
enum Who {
    Name(String),
    /// Player.id（送るときに runtime id を引く）
    Player(String),
}

#[derive(Clone, Debug)]
struct Line {
    who: Who,
    score: i32,
    eid: i64,
}

#[derive(Clone, Debug, Default)]
struct Board {
    display: String,
    sort: i32,
    lines: Vec<Line>,
    /// duration: この tick で外す（共通の表示へ戻す）
    until: Option<u64>,
}

#[derive(Clone, Debug)]
struct Npc {
    /// 会話の相手のエンティティ（unique id）
    uid: i64,
    /// 仮の NPC（終わったら消す）か
    fake: bool,
    /// st.forms の番号（返事の道）
    form: u32,
    /// duration: この tick で閉じる（返事は canceled）
    until: Option<u64>,
}

#[derive(Clone, Debug)]
struct Settings {
    pack: usize,
    id: String,
    json: String,
}

#[derive(Default)]
struct PState {
    bars: Vec<Bar>,
    boards: HashMap<String, Board>,
    npc: Option<Npc>,
    settings: Option<Settings>,
    /// 仮のエンティティを置いた次元（変わったら作り直す）
    dim: i32,
    /// 作り直す tick
    redo_at: Option<u64>,
    /// duration つきの文字（型ごとに 1 つ。新しく送ると置き換わる）
    texts: Vec<Timed>,
}

#[derive(Default)]
struct KState {
    /// 人（runtime id）ごと
    p: HashMap<u64, PState>,
    /// 設定画面の全員の既定
    settings_default: Option<Settings>,
    /// 設定画面の返事の番号 → (人の runtime id, 設定の id)
    ss_forms: HashMap<u32, (u64, String)>,
    next_entry: i64,
    /// 抜けた人（on_leave）のうち、仮の目的を出していた人。ロード画面なしの移動の depart で消すパケットを作る
    left_boards: HashMap<u64, Vec<String>>,
}

thread_local! {
    static K: RefCell<KState> = RefCell::new(KState::default());
}

fn with_k<R>(f: impl FnOnce(&mut KState) -> R) -> R {
    K.with(|k| f(&mut k.borrow_mut()))
}

/// 仮の目的の名前
fn board_obj(slot: &str) -> String {
    format!("karo:pp_{slot}")
}

/// ScriptAPI の DisplaySlotId（"Sidebar" など）・コマンドの枠の名前（"sidebar"）→ コマンドの枠の名前
fn slot_name(s: &str) -> Option<&'static str> {
    match s.to_ascii_lowercase().as_str() {
        "sidebar" => Some("sidebar"),
        "list" => Some("list"),
        "belowname" => Some("belowname"),
        _ => None,
    }
}

// ---- パケット ----

/// Text 3（Popup）・4（JukeboxPopup）: 引数つき（分類 2 = MessageWithParameters）。5（Tip）・6（System）: 本文だけ（分類 0 = MessageOnly）。
/// gophertunnel の Text.Marshal: bool 翻訳・u8 分類・u8 型・（型ごとの欄）・XUID・PlatformChatID・Optional の FilteredMessage
fn text_packet(ty: u8, msg: &str, params: &[String], translate: bool) -> Vec<u8> {
    packet(ID_TEXT, |w| {
        match ty {
            3 | 4 => {
                w.bool(translate).u8(2).u8(ty).string(msg);
                w.varu32(params.len() as u32);
                for p in params {
                    w.string(p);
                }
            }
            _ => {
                w.bool(translate).u8(0).u8(ty).string(msg);
            }
        }
        w.string("").string("").bool(false);
    })
}

/// ToastRequest（186）: 題・本文
fn toast_packet(title: &str, msg: &str) -> Vec<u8> {
    packet(ID_TOAST, |w| {
        w.string(title).string(msg);
    })
}

/// BossEvent（74）: 全部の欄を書く（1.26.70 は型にかかわらず全部読む。0d370427）
fn boss_packet(uid: i64, ev: u8, b: &Bar) -> Vec<u8> {
    packet(ID_BOSS_EVENT, |w| {
        w.vari64(uid).u8(ev).string(&b.title).string("").f32(b.pct).u8(b.color).u8(b.overlay);
    })
}

/// メタデータの 1 つ（key・型の varuint・同じ番号の u8（gophertunnel の legacyDataType））
fn meta(w: &mut crate::proto::io::Writer, key: u32, ty: u32) {
    w.varu32(key).varu32(ty).u8(ty as u8);
}

/// 見えない仮のエンティティ（AddActor 13）。印は 5 Invisible・16 NoAI・17 Silent（重力 49・当たり判定 48 は無し）。
/// 38 大きさ 0・53/54 幅・高さ 0。npc（会話）なら 39 HasNPC・41 Actions も（キーは小さい順。gophertunnel の EntityMetadata と同じ）
fn add_fake_actor(uid: i64, ty: &str, pos: [f32; 3], npc_actions: Option<&str>) -> Vec<u8> {
    packet(ID_ADD_ACTOR, |w| {
        w.vari64(uid).varu64(uid as u64).string(ty);
        w.vec3(pos).vec3([0.0; 3]).f32(0.0).f32(0.0).f32(0.0).f32(0.0);
        w.varu32(0); // 属性なし
        let n = if npc_actions.is_some() { 6 } else { 4 };
        w.varu32(n);
        meta(w, 0, 7);
        w.vari64((1 << 5) | (1 << 16) | (1 << 17));
        meta(w, 38, 3);
        w.f32(0.0);
        if let Some(a) = npc_actions {
            meta(w, 39, 0);
            w.u8(1);
            meta(w, 41, 4);
            w.string(a);
        }
        meta(w, 53, 3);
        w.f32(0.0);
        meta(w, 54, 3);
        w.f32(0.0);
        w.varu32(0).varu32(0); // エンティティのプロパティ（int・float）なし
        w.varu32(0); // つながりなし
        w.bool(false); // PassengerOfBlock なし
    })
}

/// 今ある（ほかの人にも見える）エンティティに、その人にだけ NPC の印を付ける・外す（SetActorData 39。cmd_dialogue と同じ形）
fn npc_meta_packet(uid: i64, actions: Option<&str>) -> Vec<u8> {
    packet(ID_SET_ACTOR_DATA, |w| {
        w.varu64(uid as u64);
        match actions {
            Some(a) => {
                w.varu32(2);
                meta(w, 39, 0);
                w.u8(1);
                meta(w, 41, 4);
                w.string(a);
            }
            None => {
                w.varu32(1);
                meta(w, 39, 0);
                w.u8(0);
            }
        }
        w.varu32(0).varu32(0).varu64(0);
    })
}

/// NPCDialogue（169）: unique id（u64 LE）・action（0 開く・1 閉じる）・台詞・場面・名前・ボタンの JSON
fn npc_dialogue_packet(uid: i64, action: i32, text: &str, scene: &str, name: &str, actions: &str) -> Vec<u8> {
    packet(ID_NPC_DIALOGUE, |w| {
        w.u64(uid as u64).vari32(action).string(text).string(scene).string(name).string(actions);
    })
}

/// ボタンの JSON（cmd_dialogue::action_json と同じ形。コマンドは無し）
fn npc_actions_json(buttons: &[String]) -> String {
    serde_json::Value::Array(buttons.iter().map(|b| serde_json::json!({"button_name": b, "data": [], "mode": 0, "text": "", "type": 1})).collect()).to_string()
}

fn server_settings_packet(form: u32, json: &str) -> Vec<u8> {
    packet(ID_SERVER_SETTINGS_RESPONSE, |w| {
        w.varu32(form).string(json);
    })
}

/// 足もと（Session.position は目の高さ）
fn feet(s: &Session) -> [f32; 3] {
    [s.position[0], s.position[1] - 1.62, s.position[2]]
}

/// ボスバーの仮のエンティティを置く所
fn bar_pos(feet: [f32; 3]) -> [f32; 3] {
    [feet[0], feet[1] - BAR_DOWN, feet[2]]
}

fn rid_of(w: &W, conn: crate::nethernet::server::ConnId) -> Option<u64> {
    w.sessions.get(&conn).map(|s| s.runtime_id)
}

// ---- ボスバー ----

/// 出す（エンティティ → 0 → 4・5・6）
fn bar_show_packets(b: &Bar, pos: [f32; 3]) -> Vec<Vec<u8>> {
    vec![
        add_fake_actor(b.uid, BAR_ACTOR, pos, None),
        boss_packet(b.uid, 0, b),
        boss_packet(b.uid, 4, b),
        boss_packet(b.uid, 5, b),
        boss_packet(b.uid, 6, b),
    ]
}

fn bar_hide_packets(b: &Bar) -> Vec<Vec<u8>> {
    vec![boss_packet(b.uid, 2, b), crate::proto::packets::remove_actor(b.uid)]
}

/// 作る・変える。j: {title?, percent?(0〜1), color?(0〜7), overlay?(0〜4)}
fn bar_set(w: &mut W, pid: &str, id: &str, j: &serde_json::Value) -> bool {
    let Some(conn) = player_conn(w, pid) else { return false };
    let s = &w.sessions[&conn];
    let (rid, pos, dim) = (s.runtime_id, bar_pos(feet(s)), s.dim);
    let now = w.tick;
    let fresh_uid = || w.shared.next_entity_id() as i64;
    let uid_new = with_k(|k| k.p.get(&rid).and_then(|p| p.bars.iter().find(|b| b.id == id)).map(|b| b.uid)).is_none().then(fresh_uid);
    let pk = with_k(|k| {
        let p = k.p.entry(rid).or_insert_with(|| PState { dim, ..Default::default() });
        if p.bars.is_empty() && p.redo_at.is_none() {
            p.dim = dim;
        }
        let idx = match p.bars.iter().position(|b| b.id == id) {
            Some(i) => i,
            None => {
                p.bars.push(Bar { id: id.to_string(), uid: uid_new.unwrap_or(0), title: String::new(), pct: 1.0, color: 5, overlay: 0, at: pos, until: None });
                p.bars.len() - 1
            }
        };
        let b = &mut p.bars[idx];
        let was_new = uid_new.is_some();
        let (t0, p0, c0, o0) = (b.title.clone(), b.pct, b.color, b.overlay);
        if let Some(t) = j["title"].as_str() {
            b.title = t.to_string();
        }
        if let Some(v) = j["percent"].as_f64() {
            b.pct = (v as f32).clamp(0.0, 1.0);
        }
        if let Some(v) = j["color"].as_u64() {
            b.color = v.min(7) as u8;
        }
        if let Some(v) = j["overlay"].as_u64() {
            b.overlay = v.min(4) as u8;
        }
        // duration を書いたときだけ変える（0 はずっと）
        if !j["duration"].is_null() {
            b.until = until_of(j, now);
        }
        // 次元を移って作り直す待ちの間は、作り直すときにまとめて送る
        if p.redo_at.is_some() {
            return vec![];
        }
        let b = &p.bars[idx];
        if was_new {
            return bar_show_packets(b, pos);
        }
        let mut v = vec![];
        if b.title != t0 || b.pct != p0 || b.color != c0 || b.overlay != o0 {
            v.push(boss_packet(b.uid, 0, b));
        }
        if b.pct != p0 {
            v.push(boss_packet(b.uid, 4, b));
        }
        if b.title != t0 {
            v.push(boss_packet(b.uid, 5, b));
        }
        if b.color != c0 || b.overlay != o0 {
            v.push(boss_packet(b.uid, 6, b));
        }
        v
    });
    for p in pk {
        w.out.push(conn, p);
    }
    true
}

fn bar_del(w: &mut W, pid: &str, id: Option<&str>) -> bool {
    let Some(conn) = player_conn(w, pid) else { return false };
    let Some(rid) = rid_of(w, conn) else { return false };
    let gone: Vec<Bar> = with_k(|k| {
        let Some(p) = k.p.get_mut(&rid) else { return vec![] };
        let (gone, keep): (Vec<Bar>, Vec<Bar>) = p.bars.drain(..).partition(|b| id.is_none_or(|i| b.id == i));
        p.bars = keep;
        gone
    });
    let any = !gone.is_empty();
    for b in gone {
        for p in bar_hide_packets(&b) {
            w.out.push(conn, p);
        }
    }
    any
}

fn bar_get(w: &mut W, pid: &str) -> Option<serde_json::Value> {
    let conn = player_conn(w, pid)?;
    let rid = rid_of(w, conn)?;
    Some(with_k(|k| {
        let bars = k.p.get(&rid).map(|p| p.bars.clone()).unwrap_or_default();
        serde_json::Value::Array(bars.iter().map(|b| serde_json::json!({"id": b.id, "title": b.title, "percent": b.pct, "color": b.color, "overlay": b.overlay})).collect())
    }))
}

// ---- スコア ----

fn who_of(v: &serde_json::Value) -> Option<Who> {
    if let Some(n) = v["n"].as_str() {
        return Some(Who::Name(n.to_string()));
    }
    v["p"].as_str().map(|p| Who::Player(p.to_string()))
}

fn same_who(a: &Who, b: &Who) -> bool {
    match (a, b) {
        (Who::Name(x), Who::Name(y)) | (Who::Player(x), Who::Player(y)) => x == y,
        _ => false,
    }
}

/// 行 → SetScore の行（Player は今いれば changeplayer、いなければ名前の行は出さない）
fn score_entries<'a>(w: &W, obj: &'a str, lines: &'a [Line]) -> Vec<ScoreEntry<'a>> {
    lines
        .iter()
        .filter_map(|l| match &l.who {
            Who::Name(n) => Some(ScoreEntry::Fake(l.eid, obj, l.score, n.as_str())),
            Who::Player(id) => {
                let c = player_conn(w, id)?;
                Some(ScoreEntry::Player(l.eid, obj, l.score, w.sessions.get(&c)?.runtime_id as i64))
            }
        })
        .collect()
}

/// 枠を上書きする（全部の行を置き換える）。j: {display, sort(0 昇順・1 降順), scores: [[who, score]]}
fn board_set(w: &mut W, pid: &str, slot: &str, j: &serde_json::Value) -> bool {
    let Some(conn) = player_conn(w, pid) else { return false };
    let Some(rid) = rid_of(w, conn) else { return false };
    let dim = w.sessions[&conn].dim;
    let now = w.tick;
    let obj = board_obj(slot);
    let (had, board) = with_k(|k| {
        let mut lines = vec![];
        for e in j["scores"].as_array().into_iter().flatten() {
            let Some(who) = who_of(&e[0]) else { continue };
            let score = e[1].as_f64().unwrap_or(0.0) as i32;
            if let Some(l) = lines.iter_mut().find(|l: &&mut Line| same_who(&l.who, &who)) {
                l.score = score;
                continue;
            }
            k.next_entry += 1;
            lines.push(Line { who, score, eid: ENTRY_BASE + k.next_entry });
        }
        let b = Board { display: j["display"].as_str().unwrap_or("").to_string(), sort: j["sort"].as_i64().unwrap_or(1).clamp(0, 1) as i32, lines, until: until_of(j, now) };
        let p = k.p.entry(rid).or_insert_with(|| PState { dim, ..Default::default() });
        let had = p.boards.insert(slot.to_string(), b.clone()).is_some();
        (had, b)
    });
    if had {
        w.out.push(conn, pc::remove_objective(&obj));
    }
    w.out.push(conn, pc::set_display_objective(slot, &obj, &board.display, "dummy", board.sort));
    let es = score_entries(w, &obj, &board.lines);
    if !es.is_empty() {
        let p = pc::set_score(&es);
        w.out.push(conn, p);
    }
    true
}

/// 行を変える（score が null なら消す）。j: [[who, score|null], ...]。上書きしていなければ false
fn board_scores(w: &mut W, pid: &str, slot: &str, j: &serde_json::Value) -> bool {
    let Some(conn) = player_conn(w, pid) else { return false };
    let Some(rid) = rid_of(w, conn) else { return false };
    let obj = board_obj(slot);
    let r = with_k(|k| {
        let mut next = k.next_entry;
        let p = k.p.get_mut(&rid)?;
        let b = p.boards.get_mut(slot)?;
        let mut changed: Vec<Line> = vec![];
        let mut removed: Vec<i64> = vec![];
        for e in j.as_array().into_iter().flatten() {
            let Some(who) = who_of(&e[0]) else { continue };
            let pos = b.lines.iter().position(|l| same_who(&l.who, &who));
            match (e[1].as_f64(), pos) {
                (None, Some(i)) => removed.push(b.lines.remove(i).eid),
                (None, None) => {}
                (Some(v), Some(i)) => {
                    b.lines[i].score = v as i32;
                    changed.push(b.lines[i].clone());
                }
                (Some(v), None) => {
                    next += 1;
                    let l = Line { who, score: v as i32, eid: ENTRY_BASE + next };
                    b.lines.push(l.clone());
                    changed.push(l);
                }
            }
        }
        k.next_entry = next;
        Some((changed, removed))
    });
    let Some((changed, removed)) = r else { return false };
    if !removed.is_empty() {
        let es: Vec<ScoreEntry> = removed.iter().map(|&i| ScoreEntry::Remove(i, &obj)).collect();
        w.out.push(conn, pc::set_score(&es));
    }
    let es = score_entries(w, &obj, &changed);
    if !es.is_empty() {
        let p = pc::set_score(&es);
        w.out.push(conn, p);
    }
    true
}

/// 上書きを外し、全員共通の表示（その枠にあれば）を送り直す
fn board_clear(w: &mut W, pid: &str, slot: Option<&str>) -> bool {
    let Some(conn) = player_conn(w, pid) else { return false };
    let Some(rid) = rid_of(w, conn) else { return false };
    board_clear_conn(w, conn, rid, slot)
}

fn board_clear_conn(w: &mut W, conn: crate::nethernet::server::ConnId, rid: u64, slot: Option<&str>) -> bool {
    let gone: Vec<String> = with_k(|k| {
        let Some(p) = k.p.get_mut(&rid) else { return vec![] };
        let v: Vec<String> = p.boards.keys().filter(|s| slot.is_none_or(|x| x == s.as_str())).cloned().collect();
        for s in &v {
            p.boards.remove(s);
        }
        v
    });
    for s in &gone {
        w.out.push(conn, pc::remove_objective(&board_obj(s)));
        for p in crate::game::cmd_score::slot_packets(w.sessions, w.shared, s) {
            w.out.push(conn, p);
        }
    }
    !gone.is_empty()
}

fn board_get(w: &mut W, pid: &str, slot: &str) -> Option<serde_json::Value> {
    let conn = player_conn(w, pid)?;
    let rid = rid_of(w, conn)?;
    with_k(|k| {
        let b = k.p.get(&rid)?.boards.get(slot)?;
        let scores: Vec<serde_json::Value> = b
            .lines
            .iter()
            .map(|l| match &l.who {
                Who::Name(n) => serde_json::json!([{"n": n}, l.score]),
                Who::Player(p) => serde_json::json!([{"p": p}, l.score]),
            })
            .collect();
        Some(serde_json::json!({"display": b.display, "sort": b.sort, "scores": scores}))
    })
}

/// 全員共通の表示を、その人に送らない枠か（game/cmd_score.rs の setdisplay から）
pub fn board_overridden(rid: u64, slot: &str) -> bool {
    K.with(|k| k.try_borrow().map(|k| k.p.get(&rid).is_some_and(|p| p.boards.contains_key(slot))).unwrap_or(false))
}

// ---- NPC の会話の画面 ----

/// 開く。j: {entity?: Entity.id, name, text, scene, buttons: [文字]}。返事のフォームの番号（0 は開けなかった）
fn npc_open(w: &mut W, pack: usize, pid: &str, j: &serde_json::Value) -> u32 {
    let Some(conn) = player_conn(w, pid) else { return 0 };
    let s = &w.sessions[&conn];
    let (rid, pos) = (s.runtime_id, feet(s));
    // 開いていれば閉じる（前の返事は閉じた）
    npc_close_conn(w, conn, rid);
    let buttons: Vec<String> = j["buttons"].as_array().into_iter().flatten().map(|b| b.as_str().unwrap_or("").to_string()).collect();
    let actions = npc_actions_json(&buttons);
    let (uid, fake) = match j["entity"].as_str().filter(|e| !e.is_empty()) {
        Some(e) => match super::host::target(w, e) {
            Some(Ent::Mob(r)) => (r as i64, false),
            _ => return 0,
        },
        None => (w.shared.next_entity_id() as i64, true),
    };
    let form = st(|s| {
        let f = s.next_form;
        s.next_form = s.next_form.wrapping_add(1).max(1);
        s.forms.insert(f, (pack, rid));
        f
    })
    .unwrap_or(0);
    if form == 0 {
        return 0;
    }
    if fake {
        w.out.push(conn, add_fake_actor(uid, crate::game::mobs::npc::ID, pos, Some(&actions)));
    } else {
        w.out.push(conn, npc_meta_packet(uid, Some(&actions)));
    }
    let name = j["name"].as_str().unwrap_or("");
    let text = j["text"].as_str().unwrap_or("");
    let scene = j["scene"].as_str().unwrap_or("");
    w.out.push(conn, npc_dialogue_packet(uid, 0, text, scene, name, &actions));
    let until = until_of(j, w.tick);
    with_k(|k| k.p.entry(rid).or_default().npc = Some(Npc { uid, fake, form, until }));
    form
}

/// 後片付けのパケット（閉じる・仮の NPC を消す・印を外す）
fn npc_end_packets(n: &Npc, send_close: bool) -> Vec<Vec<u8>> {
    let mut v = vec![];
    if send_close {
        v.push(npc_dialogue_packet(n.uid, 1, "", "", "", ""));
    }
    if n.fake {
        v.push(crate::proto::packets::remove_actor(n.uid));
    } else {
        v.push(npc_meta_packet(n.uid, None));
    }
    v
}

fn npc_close_conn(w: &mut W, conn: crate::nethernet::server::ConnId, rid: u64) -> bool {
    let Some(n) = with_k(|k| k.p.get_mut(&rid).and_then(|p| p.npc.take())) else { return false };
    for p in npc_end_packets(&n, true) {
        w.out.push(conn, p);
    }
    // 返事は「閉じた」（cancel 0 = UserClosed と同じ）
    super::on_form_response(rid, n.form, None, Some(0));
    true
}

fn npc_close(w: &mut W, pid: &str) -> bool {
    let Some(conn) = player_conn(w, pid) else { return false };
    let Some(rid) = rid_of(w, conn) else { return false };
    npc_close_conn(w, conn, rid)
}

/// NpcRequest（mobs/npc.rs の on_request の初めから）。スクリプトが開いた画面への要求なら、送るパケット（Some）を返す。
/// req: 1 ExecuteAction（ボタン。action が並びの番号）・2 ExecuteClosingCommands（閉じた）・6 ExecuteOpeningCommands（開いた）
pub fn npc_request(rid: u64, npc: u64, req: u8, action: u8) -> Option<Vec<Vec<u8>>> {
    let n = K.with(|k| k.try_borrow().ok().and_then(|k| k.p.get(&rid).and_then(|p| p.npc.clone())))?;
    if n.uid as u64 != npc {
        return None;
    }
    match req {
        1 => {
            with_k(|k| k.p.get_mut(&rid).map(|p| p.npc = None));
            super::on_form_response(rid, n.form, Some(action.to_string()), None);
            Some(npc_end_packets(&n, true))
        }
        2 => {
            with_k(|k| k.p.get_mut(&rid).map(|p| p.npc = None));
            super::on_form_response(rid, n.form, None, Some(0));
            Some(npc_end_packets(&n, false))
        }
        _ => Some(vec![]),
    }
}

// ---- 設定画面のサーバーのタブ ----

fn ss_set(w: &mut W, pack: usize, pid: &str, id: &str, json: &str) -> bool {
    let s = Settings { pack, id: id.to_string(), json: json.to_string() };
    if pid.is_empty() {
        with_k(|k| k.settings_default = Some(s));
        return true;
    }
    let Some(conn) = player_conn(w, pid) else { return false };
    let Some(rid) = rid_of(w, conn) else { return false };
    with_k(|k| k.p.entry(rid).or_default().settings = Some(s));
    true
}

fn ss_clear(w: &mut W, pid: &str) -> bool {
    if pid.is_empty() {
        return with_k(|k| k.settings_default.take().is_some());
    }
    let Some(conn) = player_conn(w, pid) else { return false };
    let Some(rid) = rid_of(w, conn) else { return false };
    with_k(|k| k.p.get_mut(&rid).and_then(|p| p.settings.take()).is_some())
}

/// ServerSettingsRequest（102。session.rs から）: その人のフォーム（無ければ全員の既定）を返す。無ければ何も送らない
pub fn settings_request(s: &mut Session) {
    if !super::active() {
        return;
    }
    let rid = s.runtime_id;
    let Some(set) = K.with(|k| k.try_borrow().ok().and_then(|k| k.p.get(&rid).and_then(|p| p.settings.clone()).or_else(|| k.settings_default.clone()))) else { return };
    let Some(form) = st(|x| {
        let f = x.next_form;
        x.next_form = x.next_form.wrapping_add(1).max(1);
        x.forms.insert(f, (set.pack, rid));
        f
    }) else {
        return;
    };
    // 返事の来なかった前の番号は捨てる（同じ人の分）
    let old: Vec<u32> = with_k(|k| {
        let v: Vec<u32> = k.ss_forms.iter().filter(|(f, v)| v.0 == rid && **f != form).map(|(f, _)| *f).collect();
        for f in &v {
            k.ss_forms.remove(f);
        }
        k.ss_forms.insert(form, (rid, set.id.clone()));
        v
    });
    st(|x| {
        for f in &old {
            x.forms.remove(f);
        }
    });
    s.queue(server_settings_packet(form, &set.json));
}

// ---- 毎 tick・抜けた ----

/// 毎 tick（script::tick）。ボスバーの仮のエンティティを人について行かせ、出す（0）を 1 秒ごとに送り直す。次元を移ったら作り直す
pub fn tick(w: &mut W) {
    let any = K.with(|k| {
        k.try_borrow()
            .map(|k| k.p.values().any(|p| !p.bars.is_empty() || !p.texts.is_empty() || p.npc.as_ref().is_some_and(|n| n.until.is_some()) || p.boards.values().any(|b| b.until.is_some())))
            .unwrap_or(false)
    });
    if !any {
        return;
    }
    let tick = w.tick;
    type Conn = crate::nethernet::server::ConnId;
    let mut send: Vec<(Conn, Vec<u8>)> = vec![];
    // 時間が来た物（スコアの上書き・会話の画面は、共通の表示へ戻す・返事を出すので with_k の外で）
    let mut boards_end: Vec<(Conn, u64, String)> = vec![];
    let mut npc_end: Vec<(Conn, u64)> = vec![];
    let conns: Vec<(Conn, u64, [f32; 3], i32)> = w.sessions.iter().filter(|(_, s)| s.state == State::InGame).map(|(&c, s)| (c, s.runtime_id, feet(s), s.dim)).collect();
    with_k(|k| {
        for (c, rid, pos, dim) in conns {
            let Some(p) = k.p.get_mut(&rid) else { continue };
            // duration つきの文字: 終わるまで送り直す
            p.texts.retain_mut(|t| {
                if tick >= t.until {
                    return false;
                }
                if tick >= t.next {
                    t.next = tick + TEXT_RESEND;
                    send.push((c, t.pkt.clone()));
                }
                true
            });
            for (slot, b) in &p.boards {
                if b.until.is_some_and(|u| tick >= u) {
                    boards_end.push((c, rid, slot.clone()));
                }
            }
            if p.npc.as_ref().is_some_and(|n| n.until.is_some_and(|u| tick >= u)) {
                npc_end.push((c, rid));
            }
            // duration の来たボスバーを消す
            let (gone, keep): (Vec<Bar>, Vec<Bar>) = p.bars.drain(..).partition(|b| b.until.is_some_and(|u| tick >= u));
            p.bars = keep;
            for b in gone {
                for x in bar_hide_packets(&b) {
                    send.push((c, x));
                }
            }
            if p.bars.is_empty() {
                p.dim = dim;
                p.redo_at = None;
                continue;
            }
            if p.dim != dim {
                p.dim = dim;
                p.redo_at = Some(tick + REDO_AFTER_DIM);
                continue;
            }
            let pos = bar_pos(pos);
            if let Some(t) = p.redo_at {
                if tick < t {
                    continue;
                }
                p.redo_at = None;
                for b in p.bars.iter_mut() {
                    b.at = pos;
                    // 前の次元で消えていなければ二重になるので、先に消す
                    send.push((c, crate::proto::packets::remove_actor(b.uid)));
                    for x in bar_show_packets(b, pos) {
                        send.push((c, x));
                    }
                }
                continue;
            }
            for b in p.bars.iter_mut() {
                // 毎 tick 見る: 落ちる人は 10 tick で 10 マスより多く動き、仮のエンティティに追いつく
                let d = (0..3).map(|i| (b.at[i] - pos[i]).powi(2)).sum::<f32>();
                if d > 16.0 {
                    b.at = pos;
                    send.push((c, pc::move_actor_absolute(b.uid as u64, pos, 2)));
                }
                if tick % 20 == 0 {
                    send.push((c, boss_packet(b.uid, 0, b)));
                }
            }
        }
    });
    for (c, p) in send {
        w.out.push(c, p);
    }
    for (c, rid, slot) in boards_end {
        board_clear_conn(w, c, rid, Some(&slot));
    }
    for (c, rid) in npc_end {
        npc_close_conn(w, c, rid);
    }
}

/// 抜けた（script::on_leave）。その人の物を忘れる（クライアントは切れるか、ロード画面なしの移動なら moving.rs が消す）
pub fn forget(rid: u64) {
    with_k(|k| {
        if let Some(p) = k.p.remove(&rid) {
            if !p.boards.is_empty() {
                k.left_boards.insert(rid, p.boards.keys().cloned().collect());
            }
        }
        k.ss_forms.retain(|_, v| v.0 != rid);
        // 移動の depart は on_leave のすぐ後。残りは次に誰かが抜けたときに捨てる
        if k.left_boards.len() > 64 {
            k.left_boards.clear();
        }
    });
}

/// ロード画面なしの移動の前（moving.rs の depart）: 出していた仮の目的を消すパケット
/// 本体の入れ替え（SIGUSR1・main.rs detach_and_exec）の前に、その人のクライアントから karo.display の物を消すパケット。
/// 新しい本体はこの表示を覚えていない（アドオンが読み直しのあと別の番号で出し直す）ので、消さないと前のボスバー（仮の slime）・
/// 仮の目的・仮の NPC がクライアントに残り、ボスバーが 2 本重なる（#1578 12/20 ゲートの「この階の討伐」）。
pub fn detach_packets(rid: u64) -> Vec<Vec<u8>> {
    with_k(|k| {
        let Some(p) = k.p.get(&rid) else { return vec![] };
        let mut v: Vec<Vec<u8>> = p.bars.iter().flat_map(bar_hide_packets).collect();
        v.extend(p.boards.keys().map(|s| pc::remove_objective(&board_obj(s))));
        if let Some(n) = p.npc.as_ref().filter(|n| n.fake) {
            v.push(crate::proto::packets::remove_actor(n.uid));
        }
        v
    })
}

pub fn depart_packets(rid: u64) -> Vec<Vec<u8>> {
    with_k(|k| k.left_boards.remove(&rid)).unwrap_or_default().iter().map(|s| pc::remove_objective(&board_obj(s))).collect()
}

// ---- JS へ（N.kd_*。host/mod.rs の PARTS）----

pub(super) fn register<'js>(ctx: &Ctx<'js>, o: &Object<'js>, p: &Pk) -> Result<()> {
    let pi = p.pi;
    // 文字: 型（3〜6）・本文（翻訳キー）・引数（null なら翻訳しない）
    o.set(
        "kd_text",
        Function::new(ctx.clone(), |pid: String, ty: f64, msg: String, params: Option<Vec<String>>, duration: Option<f64>| -> bool {
            let ty = ty as u8;
            if !(3..=6).contains(&ty) {
                return false;
            }
            with_w(|w| {
                let Some(c) = player_conn(w, &pid) else { return false };
                let tr = params.is_some();
                let pkt = text_packet(ty, &msg, params.as_deref().unwrap_or(&[]), tr);
                w.out.push(c, pkt.clone());
                // duration（tick）: Popup・JukeboxPopup・Tip は終わるまで送り直す（System はチャットに残るので送り直さない）
                let rid = w.sessions[&c].runtime_id;
                let now = w.tick;
                let d = duration.filter(|d| *d >= 1.0 && ty != 6).map(|d| d as u64);
                with_k(|k| {
                    let p = k.p.entry(rid).or_default();
                    p.texts.retain(|t| t.ty != ty);
                    if let Some(d) = d {
                        p.texts.push(Timed { ty, pkt, until: now + d, next: now + TEXT_RESEND });
                    }
                });
                true
            })
            .unwrap_or(false)
        })?,
    )?;
    o.set(
        "kd_toast",
        Function::new(ctx.clone(), |pid: String, title: String, msg: String| -> bool {
            with_w(|w| {
                let Some(c) = player_conn(w, &pid) else { return false };
                w.out.push(c, toast_packet(&title, &msg));
                true
            })
            .unwrap_or(false)
        })?,
    )?;
    o.set(
        "kd_bar_set",
        Function::new(ctx.clone(), |pid: String, id: String, json: String| -> bool {
            let j: serde_json::Value = serde_json::from_str(&json).unwrap_or_default();
            with_w(|w| bar_set(w, &pid, &id, &j)).unwrap_or(false)
        })?,
    )?;
    o.set("kd_bar_del", Function::new(ctx.clone(), |pid: String, id: Option<String>| -> bool { with_w(|w| bar_del(w, &pid, id.as_deref())).unwrap_or(false) })?)?;
    o.set(
        "kd_bar_get",
        Function::new(ctx.clone(), |pid: String| -> Option<String> { with_w(|w| bar_get(w, &pid)).flatten().map(|v| v.to_string()) })?,
    )?;
    o.set(
        "kd_sb_set",
        Function::new(ctx.clone(), |pid: String, slot: String, json: String| -> bool {
            let Some(slot) = slot_name(&slot) else { return false };
            let j: serde_json::Value = serde_json::from_str(&json).unwrap_or_default();
            with_w(|w| board_set(w, &pid, slot, &j)).unwrap_or(false)
        })?,
    )?;
    o.set(
        "kd_sb_scores",
        Function::new(ctx.clone(), |pid: String, slot: String, json: String| -> bool {
            let Some(slot) = slot_name(&slot) else { return false };
            let j: serde_json::Value = serde_json::from_str(&json).unwrap_or_default();
            with_w(|w| board_scores(w, &pid, slot, &j)).unwrap_or(false)
        })?,
    )?;
    o.set(
        "kd_sb_clear",
        Function::new(ctx.clone(), |pid: String, slot: Option<String>| -> bool {
            let slot = match slot {
                Some(s) => match slot_name(&s) {
                    Some(x) => Some(x),
                    None => return false,
                },
                None => None,
            };
            with_w(|w| board_clear(w, &pid, slot)).unwrap_or(false)
        })?,
    )?;
    o.set(
        "kd_sb_get",
        Function::new(ctx.clone(), |pid: String, slot: String| -> Option<String> {
            let slot = slot_name(&slot)?;
            with_w(|w| board_get(w, &pid, slot)).flatten().map(|v| v.to_string())
        })?,
    )?;
    o.set(
        "kd_npc_open",
        Function::new(ctx.clone(), move |pid: String, json: String| -> f64 {
            let j: serde_json::Value = serde_json::from_str(&json).unwrap_or_default();
            with_w(|w| npc_open(w, pi, &pid, &j)).unwrap_or(0) as f64
        })?,
    )?;
    o.set("kd_npc_close", Function::new(ctx.clone(), |pid: String| -> bool { with_w(|w| npc_close(w, &pid)).unwrap_or(false) })?)?;
    o.set(
        "kd_ss_set",
        Function::new(ctx.clone(), move |pid: String, id: String, json: String| -> bool { with_w(|w| ss_set(w, pi, &pid, &id, &json)).unwrap_or(false) })?,
    )?;
    o.set("kd_ss_clear", Function::new(ctx.clone(), |pid: String| -> bool { with_w(|w| ss_clear(w, &pid)).unwrap_or(false) })?)?;
    // 返事のフォームの番号 → [Player.id, 設定の id]（設定画面の返事でなければ null）
    o.set(
        "kd_ss_take",
        Function::new(ctx.clone(), |form: f64| -> Option<Vec<String>> {
            let (rid, id) = with_k(|k| k.ss_forms.remove(&(form as u32)))?;
            let pid = st(|s| s.id_of.get(&rid).cloned()).flatten()?;
            Some(vec![pid, id])
        })?,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 見出し（varuint）を飛ばした中身
    fn body(p: &[u8]) -> &[u8] {
        let mut i = 0;
        while p[i] & 0x80 != 0 {
            i += 1;
        }
        &p[i + 1..]
    }

    #[test]
    fn text_shapes() {
        // Popup・翻訳つき: bool 1・分類 2・型 3・"a.b"・引数 2 つ・XUID・Platform・Filtered なし
        let p = text_packet(3, "a.b", &["x".into(), "y".into()], true);
        assert_eq!(body(&p), &[1, 2, 3, 3, b'a', b'.', b'b', 2, 1, b'x', 1, b'y', 0, 0, 0]);
        // Tip: 分類 0（本文だけ）
        let p = text_packet(5, "hi", &[], false);
        assert_eq!(body(&p), &[0, 0, 5, 2, b'h', b'i', 0, 0, 0]);
        // 26.70 は Popup・Jukebox に Queue が入る（v2670.rs）。Tip・System は変わらない
        let one = |p: Vec<u8>| {
            let mut b = vec![];
            crate::proto::batch::append(&mut b, &p);
            b
        };
        let b = one(text_packet(4, "k", &[], true));
        assert_eq!(crate::proto::v2670::upgrade_body(&b).len(), b.len() + 1);
        let b = one(text_packet(6, "k", &[], true));
        assert_eq!(crate::proto::v2670::upgrade_body(&b).len(), b.len());
    }

    #[test]
    fn bar_actor_is_out_of_reach() {
        // 足もとから 4 マス動くまで追わなくても、置けるマス（目の高さ 1.62 から 7 マス）の中に入らない
        let feet = [0.5, 100.0, 0.5];
        for moved in [-4.0, 0.0, 4.0] {
            let eye = feet[1] + moved + 1.62;
            assert!(eye - bar_pos(feet)[1] > 7.0, "{moved}");
        }
    }

    #[test]
    fn toast_and_boss_shapes() {
        assert_eq!(body(&toast_packet("t", "m")), &[1, b't', 1, b'm']);
        let b = Bar { id: "a".into(), uid: 5, title: "T".into(), pct: 0.5, color: 2, overlay: 1, at: [0.0; 3], until: None };
        // vari64(5) = 10・型 4・題・空の題・f32 0.5・色・重ね
        assert_eq!(body(&boss_packet(5, 4, &b)), &[10, 4, 1, b'T', 0, 0, 0, 0, 0x3f, 2, 1]);
    }

    #[test]
    fn npc_actions_like_cmd_dialogue() {
        assert_eq!(npc_actions_json(&["はい".into()]), r#"[{"button_name":"はい","data":[],"mode":0,"text":"","type":1}]"#);
    }
}

#[cfg(test)]
mod detach_tests {
    use super::*;

    /// 入れ替えの前に、出していたボスバー（消す 2 と RemoveActor）と仮の目的を消す（#1578）
    #[test]
    fn detach_hides_bars_and_boards() {
        let rid = 0xD7AC_u64;
        with_k(|k| {
            let mut p = PState::default();
            p.bars.push(Bar { id: "floor".into(), uid: 777, title: "t".into(), pct: 0.9, color: 5, overlay: 0, at: [0.0; 3], until: None });
            k.p.insert(rid, p);
        });
        let v = detach_packets(rid);
        assert_eq!(v.len(), 2);
        let b = &v[0];
        assert_eq!(b[0], ID_BOSS_EVENT as u8);
        assert_eq!(v[1], crate::proto::packets::remove_actor(777));
        assert!(detach_packets(rid ^ 1).is_empty());
        with_k(|k| k.p.remove(&rid));
    }
}
