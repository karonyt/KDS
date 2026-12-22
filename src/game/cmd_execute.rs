//! /execute（BDS の新しい形）: as at in positioned rotated facing align anchored if/unless(block blocks entity score) run。
//! 文脈（実行者・位置・向き・目の高さ）を順に増やしたり絞ったりして、最後に run を文脈ごとに実行する。

use super::cmd_blocks;
use super::cmd_parse::{in_range, Args, Coord, CoordKind};
use super::commands::{block_of, facing, resolve, run_line, selector_params, syntax, Ctx, Ent, Out, W};
use super::selector::{self, Target};
use crate::sv;

fn select(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) -> Option<Vec<Ent>> {
    let Some(tok) = a.next() else {
        syntax(a, o);
        return None;
    };
    match selector::parse(&tok) {
        Ok(t) => Some(selector::select(w, ctx, &t)),
        Err((k, p)) => {
            let p = selector_params(a, k, p);
            o.err(k, p);
            None
        }
    }
}

/// 条件を 1 つ確かめる。(合ったか, 数)。確かめられなければ、わけを o に入れて None（BDS はそのあと falseCondition で終わる。12/22）
fn condition(w: &mut W, ctx: &Ctx, a: &mut Args, kind: &str, o: &mut Out) -> Option<(bool, usize)> {
    let _dim = super::dim::enter(ctx.dim);
    match kind {
        "block" => {
            let c = a.pos()?;
            let p = block_of(resolve(ctx, &c, false));
            let spec = match cmd_blocks::read_block(a).and_then(|s| cmd_blocks::check_states(w, &s).map(|_| s)) {
                Ok(s) => s,
                Err((k, v)) => {
                    o.err(k, v);
                    return None;
                }
            };
            if !crate::world::terrain_gen::y_in(p[1]) || !w.loaded_box(p, p) {
                o.err("commands.execute.outRangedDetectPosition", sv![p[0], p[1], p[2]]);
                return None;
            }
            let ok = cmd_blocks::test_block(w, p, &spec).unwrap_or(false);
            Some((ok, ok as usize))
        }
        "blocks" => {
            let (min, max, _) = cmd_blocks::read_box_pub(w, ctx, a)?;
            let dc = a.pos()?;
            let dst = block_of(resolve(ctx, &dc, false));
            let masked = match a.next().as_deref() {
                Some("masked") => true,
                Some("all") => false,
                _ => return None,
            };
            // BDS の数え方は端どうしの差の積（0〜200 × 99〜199 × 0〜200 が 4000000）。キーの綴りも BDS のまま（12/22）
            let n: i64 = (0..3).map(|i| (max[i] as i64) - (min[i] as i64)).product();
            if n > cmd_blocks::MAX_BLOCKS {
                o.err("commands.execute.ifUnlessBLocks.tooManyBlocks", sv![cmd_blocks::MAX_BLOCKS, n]);
                return None;
            }
            let dmax = [0, 1, 2].map(|i| dst[i] + max[i] - min[i]);
            // わけは BDS のまま（12/22）
            if ![min[1], max[1], dst[1], dmax[1]].into_iter().all(crate::world::terrain_gen::y_in) {
                o.err("commands.generic.outOfWorld", vec![]);
                return None;
            }
            if !w.loaded_box(min, max) {
                o.err("commands.generic.sourceNotLoaded", vec![]);
                return None;
            }
            if !w.loaded_box(dst, dmax) {
                o.err("commands.generic.destinationNotLoaded", vec![]);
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
            let tv = score_side(w, ctx, &tt, &tobj, o);
            if op == "matches" {
                let tv = tv?;
                let r = a.next()?;
                let (r, neg) = match r.strip_prefix('!') {
                    Some(x) => (x.to_string(), true),
                    None => (r, false),
                };
                let range = super::cmd_score::parse_range(&r)?;
                let ok = in_range(tv, range) != neg;
                return Some((ok, ok as usize));
            }
            let (Some(st), Some(sobj)) = (a.next(), a.next()) else { return None };
            // 片方が無くても、両方のわけを返す（12/22 BDS）
            let s = score_side(w, ctx, &st, &sobj, o);
            let (tv, s) = (tv?, s?);
            let ok = match op.as_str() {
                "<" => tv < s,
                "<=" => tv <= s,
                "=" => tv == s,
                ">=" => tv >= s,
                ">" => tv > s,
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

/// if score の片側の点。目的が無い・相手がいない・2 人以上・点が無いなら、わけを返して None
fn score_side(w: &mut W, ctx: &Ctx, tok: &str, obj: &str, o: &mut Out) -> Option<i32> {
    let key = one_key(w, ctx, tok, o)?;
    let v = super::cmd_score::score_of(w, &key, obj);
    // 点が無いときは targets.empty（その名前）を出して合わない扱い（12/8 BDS で確かめた）
    if v.is_none() {
        o.err("commands.execute.ifUnlessScore.targets.empty", sv![key]);
    }
    v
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
                    o.err("commands.selector.error.moreThanOne", vec![]);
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
    // 先に全部の段を読む（読めなければ何もしない）
    let mut steps = vec![];
    loop {
        let Some(sub) = a.next() else { return syntax(a, o) };
        let step = match sub.as_str() {
            "as" | "at" => {
                let Some(t) = target(a, o) else { return };
                if sub == "as" { Step::As(t) } else { Step::At(t) }
            }
            "in" => {
                let Some(d) = a.next() else { return syntax(a, o) };
                // overworld・nether・the_end（ワールドが無ければ地上だけ）
                match super::dim::by_name(&d) {
                    Some(n) if n == 0 || !w.shared.worlds.is_empty() => Step::In(n),
                    // 知らない次元は構文の誤り（12/8 BDS で確かめた）
                    _ => {
                        a.i -= 1;
                        return syntax(a, o);
                    }
                }
            }
            "positioned" | "rotated" if a.eat("as") => {
                let Some(t) = target(a, o) else { return };
                if sub == "positioned" { Step::PosAs(t) } else { Step::RotAs(t) }
            }
            "positioned" => {
                let Some(p) = a.pos() else { return syntax(a, o) };
                Step::Pos(p)
            }
            "rotated" => {
                let (Some(y), Some(x)) = (a.rot(), a.rot()) else { return syntax(a, o) };
                Step::Rot(y, x)
            }
            "facing" if a.eat("entity") => {
                let Some(t) = target(a, o) else { return };
                let eyes = match a.next().as_deref() {
                    Some("eyes") => true,
                    Some("feet") => false,
                    _ => return syntax(a, o),
                };
                Step::FaceEnt(t, eyes)
            }
            "facing" => {
                let Some(p) = a.pos() else { return syntax(a, o) };
                Step::Face(p)
            }
            "align" => {
                let Some(axes) = a.next() else { return syntax(a, o) };
                // 同じ軸を 2 度書いた xx も誤り（12/22 BDS）
                if axes.is_empty() || !axes.chars().enumerate().all(|(i, ch)| matches!(ch, 'x' | 'y' | 'z') && !axes[..i].contains(ch)) {
                    return o.err("commands.execute.align.invalidInput", vec![]);
                }
                Step::Align(['x', 'y', 'z'].map(|c| axes.contains(c)))
            }
            "anchored" => Step::Anchor(match a.next().as_deref() {
                Some("eyes") => true,
                Some("feet") => false,
                _ => return syntax(a, o),
            }),
            "if" | "unless" => {
                let Some(kind) = a.next() else { return syntax(a, o) };
                let at = a.i;
                if !skip_condition(a, &kind) {
                    return syntax(a, o);
                }
                Step::If { sub, kind, at, last: a.done() }
            }
            "run" => {
                let Some(rest) = a.rest() else { return syntax(a, o) };
                let word = rest.trim_start_matches('/').split_whitespace().next().unwrap_or("").to_string();
                steps.push(Step::Run(rest.to_string(), word));
                break;
            }
            _ => {
                a.i -= 1;
                return syntax(a, o);
            }
        };
        let last = matches!(step, Step::If { last: true, .. });
        steps.push(step);
        if last {
            break;
        }
        if a.done() {
            return syntax(a, o);
        }
    }
    w.depth += 1;
    walk(w, ctx, a, &steps, o);
    w.depth -= 1;
}

/// execute の 1 段
enum Step {
    As(Target),
    At(Target),
    In(i32),
    PosAs(Target),
    Pos([Coord; 3]),
    RotAs(Target),
    Rot(Coord, Coord),
    FaceEnt(Target, bool),
    Face([Coord; 3]),
    Align([bool; 3]),
    Anchor(bool),
    /// at = 条件の中身が始まる語。last = 後ろに何も無い
    If { sub: String, kind: String, at: usize, last: bool },
    Run(String, String),
}

fn target(a: &mut Args, o: &mut Out) -> Option<Target> {
    let Some(tok) = a.next() else {
        syntax(a, o);
        return None;
    };
    match selector::parse(&tok) {
        Ok(t) => Some(t),
        Err((k, p)) => {
            let p = selector_params(a, k, p);
            o.err(k, p);
            None
        }
    }
}

/// 条件の中身を読み飛ばす
fn skip_condition(a: &mut Args, kind: &str) -> bool {
    match kind {
        "block" => {
            let ok = a.pos().is_some() && a.next().is_some();
            // 名前と離して書いた状態
            if a.peek().is_some_and(|t| t.starts_with('[')) {
                a.next();
            }
            ok
        }
        "blocks" => a.pos().is_some() && a.pos().is_some() && a.pos().is_some() && a.next().is_some(),
        "entity" => a.next().is_some(),
        "score" => {
            let (_, _, op) = (a.next(), a.next(), a.next());
            match op.as_deref() {
                Some("matches") => a.next().is_some(),
                Some(_) => a.next().is_some() && a.next().is_some(),
                None => false,
            }
        }
        _ => false,
    }
}

/// anchored eyes で上げる高さ。人は 1.52（12/22 BDS: 足もと 100 の人の anchored eyes run tp @s ~ ~ ~ が 101.52）
fn eye_height(w: &W, c: &Ctx) -> f64 {
    match c.executor {
        Some(Ent::Player(_)) => 1.52,
        Some(e @ Ent::Mob(r)) => match (w.ents.mobs.list.get(&r), w.feet(e)) {
            (Some(m), Some(f)) => m.eye()[1] as f64 - f[1],
            _ => 0.0,
        },
        _ => 0.0,
    }
}

/// 段を順に進める。相手が何人もいれば、1 人ずつ最後まで進めてから次の人へ移る（BDS と同じ。12/22: as @e at @s if entity … if block … の
/// 返事が人ごとに並ぶ）
fn walk(w: &mut W, c: &Ctx, a: &mut Args, steps: &[Step], o: &mut Out) {
    let Some((step, rest)) = steps.split_first() else { return };
    // 相手ごとに分かれる段
    let split = match step {
        Step::As(t) | Step::At(t) | Step::PosAs(t) | Step::RotAs(t) | Step::FaceEnt(t, _) => Some(t),
        _ => None,
    };
    if let Some(t) = split {
        let es = selector::select(w, c, t);
        // だれも当たらなければ noTargetMatch（12/8・12/22 BDS）
        if es.is_empty() {
            return o.err("commands.generic.noTargetMatch", vec![]);
        }
        for e in es {
            let mut n = c.clone();
            if !matches!(step, Step::As(_)) && w.feet(e).is_none() {
                continue;
            }
            match step {
                Step::As(_) => n.executor = Some(e),
                Step::At(_) => {
                    n.pos = w.feet(e).unwrap_or(c.pos);
                    n.rot = w.rot(e);
                    n.dim = w.dim_of(e);
                    n.eyes = false;
                }
                Step::PosAs(_) => {
                    n.pos = w.feet(e).unwrap_or(c.pos);
                    n.dim = w.dim_of(e);
                    n.eyes = false;
                }
                Step::RotAs(_) => n.rot = w.rot(e),
                Step::FaceEnt(_, eyes) => {
                    let mut p = w.feet(e).unwrap_or(c.pos);
                    if *eyes && matches!(e, Ent::Player(_)) {
                        p[1] += 1.62;
                    }
                    n.rot = facing(c.pos, p);
                }
                _ => {}
            }
            walk(w, &n, a, rest, o);
        }
        return;
    }
    let mut n = c.clone();
    match step {
        Step::In(d) => n.dim = *d,
        Step::Pos(p) => {
            n.pos = resolve(c, p, true);
            // ~ ~ ~ は上げた高さのまま（12/22 BDS）。anchored feet で戻すのは、続けて書いたときだけ
            n.eyes = false;
        }
        Step::Rot(y, x) => {
            let yaw = if y.kind == CoordKind::Rel { c.rot[0] + y.v as f32 } else { y.v as f32 };
            let pitch = if x.kind == CoordKind::Rel { c.rot[1] + x.v as f32 } else { x.v as f32 };
            n.rot = [yaw, pitch.clamp(-90.0, 90.0)];
        }
        Step::Face(p) => n.rot = facing(c.pos, resolve(c, p, false)),
        Step::Align(ax) => {
            for i in 0..3 {
                if ax[i] {
                    n.pos[i] = n.pos[i].floor();
                }
            }
        }
        // 目の高さは、その場で位置に足す（~ ~ ~ にも効く。12/22 BDS）
        Step::Anchor(eyes) if *eyes != c.eyes => {
            let h = eye_height(w, c);
            n.pos[1] += if *eyes { h } else { -h };
            n.eyes = *eyes;
        }
        Step::If { sub, kind, at, last } => {
            a.i = *at;
            // 合わない・確かめられない（わけは o に入っている）なら、そこで falseCondition
            let before = o.msgs.len();
            let got = condition(w, c, a, kind, o);
            // 名前の誤りは構文の誤りだけを返す
            if got.is_none() && o.msgs.last().is_some_and(|m| m.0 == "commands.generic.syntax") {
                return;
            }
            // 点の無い相手への unless score は「合った」（12/22 BDS: targets.empty のあとに trueCondition）
            let empty = got.is_none() && kind == "score" && sub == "unless" && o.msgs.len() > before && o.msgs[before..].iter().all(|m| m.0 == "commands.execute.ifUnlessScore.targets.empty");
            let hit = if empty { Some((false, 0)) } else { got.filter(|r| r.0 == (sub == "if")) };
            let Some((_, count)) = hit else {
                return o.err("commands.execute.falseCondition", sv![sub, kind]);
            };
            if *last {
                // run の無い条件だけの execute は、合ったことを返す。数を返すのは blocks だけで、成功数は 1（12/8・12/22 BDS）
                return if kind == "blocks" && sub == "if" {
                    o.ok("commands.execute.trueConditionWithCount", sv![count])
                } else {
                    o.ok("commands.execute.trueCondition", vec![])
                };
            }
        }
        Step::Run(line, word) => {
            let mut inner = Out::default();
            super::commands::CHECKED.with(|c| c.set(true));
            run_line(w, c, line, &mut inner);
            super::commands::CHECKED.with(|c| c.set(false));
            let failed = inner.success == 0 && inner.msgs.iter().any(|m| !m.1);
            let quiet = inner.success == 0 && inner.msgs.is_empty();
            o.msgs.extend(inner.msgs);
            o.success += inner.success;
            // 中のコマンドが失敗したら、そのあとに「execute.failed [コマンド名, 実行者]」（12/8 BDS で確かめた）
            if failed {
                let who = c.executor.map(|e| w.name(e)).unwrap_or_else(|| c.name.clone());
                o.err("commands.execute.failed", sv![word, who]);
            } else if quiet && o.msgs.is_empty() {
                o.err("commands.execute.allInvocationsFailed", sv![line]);
            }
            return;
        }
        _ => {}
    }
    walk(w, &n, a, rest, o)
}
