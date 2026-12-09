//! /execute（BDS の新しい形）: as at in positioned rotated facing align anchored if/unless(block blocks entity score) run。
//! 文脈（実行者・位置・向き・目の高さ）を順に増やしたり絞ったりして、最後に run を文脈ごとに実行する。

use super::cmd_blocks;
use super::cmd_parse::{in_range, Args, CoordKind};
use super::commands::{block_of, facing, resolve, run_line, syntax, Ctx, Ent, Out, W};
use super::selector;
use crate::sv;

fn select(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) -> Option<Vec<Ent>> {
    let Some(tok) = a.next() else {
        syntax(a, o);
        return None;
    };
    match selector::parse(&tok) {
        Ok(t) => Some(selector::select(w, ctx, &t)),
        Err((k, p)) => {
            o.err(k, p);
            None
        }
    }
}

/// 条件を 1 つ確かめる。Some((合ったか, 数))。読めなければ None（エラーは o に入れる）。
fn condition(w: &mut W, ctx: &Ctx, a: &mut Args, kind: &str, o: &mut Out) -> Option<(bool, usize)> {
    let _dim = super::dim::enter(ctx.dim);
    match kind {
        "block" => {
            let c = a.pos()?;
            let p = block_of(resolve(ctx, &c, false));
            let spec = match cmd_blocks::read_block(a) {
                Ok(s) => s,
                Err((k, v)) => {
                    o.err(k, v);
                    return None;
                }
            };
            if !crate::world::terrain_gen::y_in(p[1]) {
                o.err("commands.execute.outRangedDetectPosition", sv![p[0], p[1], p[2]]);
                return None;
            }
            let ok = cmd_blocks::test_block(w, p, &spec).unwrap_or(false);
            Some((ok, ok as usize))
        }
        "blocks" => {
            let (min, max, n) = cmd_blocks::read_box_pub(w, ctx, a)?;
            let dc = a.pos()?;
            let dst = block_of(resolve(ctx, &dc, false));
            let masked = match a.next().as_deref() {
                Some("masked") => true,
                Some("all") => false,
                _ => return None,
            };
            if n > cmd_blocks::MAX_BLOCKS {
                o.err("commands.execute.ifUnlessBlocks.tooManyBlocks", sv![cmd_blocks::MAX_BLOCKS, n]);
                return None;
            }
            // masked で比べる物が 0 個でも合った扱い（数 0。12/8 BDS で確かめた）
            Some(match cmd_blocks::compare(w, min, max, dst, masked) {
                Ok(n) => (true, n),
                Err(()) => (false, 0),
            })
        }
        "entity" => select(w, ctx, a, o).map(|v| (!v.is_empty(), v.len())),
        "score" => {
            let (Some(tt), Some(tobj), Some(op)) = (a.next(), a.next(), a.next()) else { return None };
            let target = one_key(w, ctx, &tt, o)?;
            // 目的が無いときも「点が無い」と同じ扱い（targets.empty。12/8 BDS で確かめた）
            let tv = super::cmd_score::score_of(w, &target, &tobj);
            // 点が無いときは targets.empty（その名前）を出して合わない扱い（12/8 BDS で確かめた）
            if tv.is_none() {
                o.err("commands.execute.ifUnlessScore.targets.empty", sv![target]);
            }
            if op == "matches" {
                let r = a.next()?;
                let (r, neg) = match r.strip_prefix('!') {
                    Some(x) => (x.to_string(), true),
                    None => (r, false),
                };
                let range = super::cmd_score::parse_range(&r)?;
                let ok = tv.is_some_and(|v| in_range(v, range) != neg);
                return Some((ok, ok as usize));
            }
            let (Some(st), Some(sobj)) = (a.next(), a.next()) else { return None };
            let source = one_key(w, ctx, &st, o)?;
            let sv_ = super::cmd_score::score_of(w, &source, &sobj);
            if sv_.is_none() {
                o.err("commands.execute.ifUnlessScore.targets.empty", sv![source]);
            }
            let (Some(t), Some(s)) = (tv, sv_) else { return Some((false, 0)) };
            let ok = match op.as_str() {
                "<" => t < s,
                "<=" => t <= s,
                "=" => t == s,
                ">=" => t >= s,
                ">" => t > s,
                _ => {
                    o.err("commands.execute.ifUnlessScore.players.compareOperation.invalidOperation", sv![op]);
                    return None;
                }
            };
            Some((ok, ok as usize))
        }
        _ => None,
    }
}

/// スコアの参加者 1 人（セレクタが 2 人以上なら誤り）。
fn one_key(w: &mut W, ctx: &Ctx, tok: &str, o: &mut Out) -> Option<String> {
    match selector::parse(tok) {
        Ok(selector::Target::Name(n)) => Some(n),
        Ok(t) => {
            let v = selector::select(w, ctx, &t);
            match v.len() {
                0 => {
                    o.err("commands.execute.ifUnlessScore.targets.empty", sv![tok]);
                    None
                }
                1 => Some(w.score_key(v[0])),
                n => {
                    o.err("commands.execute.ifUnlessScore.targets.tooMany", sv![n]);
                    None
                }
            }
        }
        Err((k, p)) => {
            o.err(k, p);
            None
        }
    }
}

pub fn execute(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    // run のあとの語が知らないコマンドなら、対象を探す前に構文の誤り 1 つ（BDS は全体を先に読む:
    // 「Unexpected "knw": at "as @a run >>knw<<"」。誰もいなくても同じ。systemd の ExecStop が打つ「execute as @a run knw」。12/8 BDS 1.26.66 で撮った）
    if let Some(r) = (a.i..a.toks.len()).find(|&j| a.toks[j].s == "run") {
        if let Some(t) = a.toks.get(r + 1) {
            let w0 = t.s.trim_start_matches('/').to_ascii_lowercase();
            let known = super::command_tree::tree().get(&w0).is_some_and(|c| super::commands::implemented(&c.name))
                || matches!(w0.as_str(), "help" | "?" | "tps" | "ping" | "spawn" | "querytarget" | "server")
                || crate::script::custom_command_exists(&w0);
            if !known {
                let at = a.i;
                a.i = r + 1;
                syntax(a, o);
                a.i = at;
                return;
            }
        }
    }
    let mut ctxs = vec![ctx.clone()];
    loop {
        let Some(sub) = a.next() else { return syntax(a, o) };
        match sub.as_str() {
            "as" | "at" => {
                let Some(tok) = a.next() else { return syntax(a, o) };
                let t = match selector::parse(&tok) {
                    Ok(t) => t,
                    Err((k, p)) => return o.err(k, p),
                };
                let mut next = vec![];
                for c in &ctxs {
                    for e in selector::select(w, c, &t) {
                        let mut n = c.clone();
                        if sub == "as" {
                            n.executor = Some(e);
                        } else if let Some(p) = w.feet(e) {
                            n.pos = p;
                            n.rot = w.rot(e);
                            n.dim = w.dim_of(e);
                        }
                        next.push(n);
                    }
                }
                // だれも当たらなければ noTargetMatch で終わる（12/8 BDS で確かめた）
                if next.is_empty() && !ctxs.is_empty() {
                    return o.err("commands.generic.noTargetMatch", vec![]);
                }
                ctxs = next;
            }
            "in" => {
                let Some(d) = a.next() else { return syntax(a, o) };
                // overworld・nether・the_end（ワールドが無ければ地上だけ）
                match super::dim::by_name(&d) {
                    Some(n) if n == 0 || !w.shared.worlds.is_empty() => {
                        for c in ctxs.iter_mut() {
                            c.dim = n;
                        }
                    }
                    // 知らない次元は構文の誤り（12/8 BDS で確かめた）
                    _ => {
                        a.i -= 1;
                        return syntax(a, o);
                    }
                }
            }
            "positioned" => {
                if a.eat("as") {
                    let Some(tok) = a.next() else { return syntax(a, o) };
                    let Ok(t) = selector::parse(&tok) else { return syntax(a, o) };
                    let mut next = vec![];
                    for c in &ctxs {
                        for e in selector::select(w, c, &t) {
                            if let Some(p) = w.feet(e) {
                                next.push(Ctx { pos: p, dim: w.dim_of(e), ..c.clone() });
                            }
                        }
                    }
                    ctxs = next;
                } else {
                    let Some(p) = a.pos() else { return syntax(a, o) };
                    for c in ctxs.iter_mut() {
                        c.pos = resolve(c, &p, true);
                    }
                }
            }
            "rotated" => {
                if a.eat("as") {
                    let Some(tok) = a.next() else { return syntax(a, o) };
                    let Ok(t) = selector::parse(&tok) else { return syntax(a, o) };
                    let mut next = vec![];
                    for c in &ctxs {
                        for e in selector::select(w, c, &t) {
                            next.push(Ctx { rot: w.rot(e), ..c.clone() });
                        }
                    }
                    ctxs = next;
                } else {
                    let (Some(y), Some(x)) = (a.rot(), a.rot()) else { return syntax(a, o) };
                    for c in ctxs.iter_mut() {
                        let yaw = if y.kind == CoordKind::Rel { c.rot[0] + y.v as f32 } else { y.v as f32 };
                        let pitch = if x.kind == CoordKind::Rel { c.rot[1] + x.v as f32 } else { x.v as f32 };
                        c.rot = [yaw, pitch.clamp(-90.0, 90.0)];
                    }
                }
            }
            "facing" => {
                if a.eat("entity") {
                    let Some(tok) = a.next() else { return syntax(a, o) };
                    let Ok(t) = selector::parse(&tok) else { return syntax(a, o) };
                    let eyes = match a.next().as_deref() {
                        Some("eyes") => true,
                        Some("feet") => false,
                        _ => return syntax(a, o),
                    };
                    let mut next = vec![];
                    for c in &ctxs {
                        for e in selector::select(w, c, &t) {
                            let Some(mut p) = w.feet(e) else { continue };
                            if eyes && matches!(e, Ent::Player(_)) {
                                p[1] += 1.62;
                            }
                            let from = [c.pos[0], c.pos[1] + if c.eyes { 1.62 } else { 0.0 }, c.pos[2]];
                            next.push(Ctx { rot: facing(from, p), ..c.clone() });
                        }
                    }
                    ctxs = next;
                } else {
                    let Some(p) = a.pos() else { return syntax(a, o) };
                    for c in ctxs.iter_mut() {
                        let to = resolve(c, &p, false);
                        let from = [c.pos[0], c.pos[1] + if c.eyes { 1.62 } else { 0.0 }, c.pos[2]];
                        c.rot = facing(from, to);
                    }
                }
            }
            "align" => {
                let Some(axes) = a.next() else { return syntax(a, o) };
                if axes.is_empty() || !axes.chars().all(|ch| matches!(ch, 'x' | 'y' | 'z')) {
                    return o.err("commands.execute.align.invalidInput", vec![]);
                }
                for c in ctxs.iter_mut() {
                    for (i, ax) in ['x', 'y', 'z'].iter().enumerate() {
                        if axes.contains(*ax) {
                            c.pos[i] = c.pos[i].floor();
                        }
                    }
                }
            }
            "anchored" => {
                let eyes = match a.next().as_deref() {
                    Some("eyes") => true,
                    Some("feet") => false,
                    _ => return syntax(a, o),
                };
                for c in ctxs.iter_mut() {
                    c.eyes = eyes;
                }
            }
            "if" | "unless" => {
                let want = sub == "if";
                let Some(kind) = a.next() else { return syntax(a, o) };
                let start = a.i;
                let mut next = vec![];
                let mut total = 0usize;
                for c in &ctxs {
                    a.i = start;
                    let Some((hit, n)) = condition(w, c, a, &kind, o) else {
                        if o.msgs.iter().all(|m| m.1) {
                            syntax(a, o);
                        }
                        return;
                    };
                    if hit == want {
                        total += if want { n } else { 1 };
                        next.push(c.clone());
                    }
                }
                if ctxs.is_empty() {
                    // 文脈が無くても引数は読み進める
                    let tmp = ctx.clone();
                    let _ = condition(w, &tmp, a, &kind, &mut Out::default());
                }
                let had = !ctxs.is_empty();
                ctxs = next;
                // 条件で文脈が全部落ちたら、run があってもそこで falseCondition（12/8 BDS で確かめた）
                if had && ctxs.is_empty() {
                    return o.err("commands.execute.falseCondition", sv![sub, kind]);
                }
                if a.done() {
                    // run の無い条件だけの execute は、合ったかどうかを返す
                    if ctxs.is_empty() {
                        return o.err("commands.execute.falseCondition", sv![sub, kind]);
                    }
                    // 数を返すのは blocks だけ（entity は trueCondition。12/8 BDS で確かめた）
                    if kind == "blocks" && want {
                        o.ok("commands.execute.trueConditionWithCount", sv![total]);
                    } else {
                        o.ok("commands.execute.trueCondition", vec![]);
                    }
                    o.success = total.max(1) as u32;
                    return;
                }
            }
            "run" => {
                let Some(rest) = a.rest() else { return syntax(a, o) };
                let rest = rest.to_string();
                w.depth += 1;
                let before = o.success;
                let mut any = false;
                let word = rest.trim_start_matches('/').split_whitespace().next().unwrap_or("").to_string();
                for c in &ctxs {
                    let mut inner = Out::default();
                    run_line(w, c, &rest, &mut inner);
                    any |= inner.success > 0;
                    let failed = inner.success == 0 && inner.msgs.iter().any(|m| !m.1);
                    o.msgs.extend(inner.msgs);
                    o.success += inner.success;
                    // 中のコマンドが失敗したら、そのあとに「execute.failed [コマンド名, 実行者]」（12/8 BDS で確かめた）
                    if failed {
                        let who = c.executor.map(|e| w.name(e)).unwrap_or_else(|| c.name.clone());
                        o.err("commands.execute.failed", sv![word, who]);
                    }
                }
                w.depth -= 1;
                if !any && !ctxs.is_empty() && o.msgs.is_empty() {
                    o.err("commands.execute.allInvocationsFailed", sv![rest]);
                }
                let _ = before;
                return;
            }
            _ => {
                a.i -= 1;
                return syntax(a, o);
            }
        }
        if a.done() {
            return syntax(a, o);
        }
    }
}
