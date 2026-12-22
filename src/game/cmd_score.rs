//! /scoreboard（objectives add/remove/list/setdisplay、players set/add/remove/reset/list/operation/random/test）。
//! 値は Shared.ws.scoreboard に持ち、karo-state.json に保存する。表示中の objective が変わったら SetScore を送る。

use super::cmd_parse::{range_i, Args};
use super::commands::{syntax, Ctx, Ent, Out, W};
use super::selector;
use super::session::{Session, Shared, State};
use super::world_state::{Objective, Scoreboard};
use crate::nethernet::server::ConnId;
use crate::proto::packets_cmd::{self as pc, ScoreEntry};
use crate::sv;
use std::collections::{BTreeMap, HashMap};

/// 参加者（名前と、オンラインなら unique id）→ SetScore の 1 行。
fn entries<'a>(sessions: &HashMap<ConnId, Session>, sb: &mut Scoreboard, obj: &'a str, scores: &'a [(String, i32)]) -> Vec<(i64, &'a str, i32, Option<i64>, &'a str)> {
    scores
        .iter()
        .map(|(k, v)| {
            let id = sb.entry_id(k);
            let uid = sessions.values().find(|s| s.state == State::InGame && s.identity.display_name == *k).map(|s| s.runtime_id as i64);
            (id, obj, *v, uid, k.as_str())
        })
        .collect()
}

fn score_packet(sessions: &HashMap<ConnId, Session>, sb: &mut Scoreboard, obj: &str, scores: &[(String, i32)]) -> Vec<u8> {
    let es = entries(sessions, sb, obj, scores);
    let list: Vec<ScoreEntry> = es
        .iter()
        .map(|&(id, obj, v, uid, name)| match uid {
            Some(u) => ScoreEntry::Player(id, obj, v, u),
            None => ScoreEntry::Fake(id, obj, v, name),
        })
        .collect();
    pc::set_score(&list)
}

/// 入室時に送るもの（objective の補完・表示中の objective と点）。
pub fn join_packets(sessions: &HashMap<ConnId, Session>, shared: &Shared) -> Vec<Vec<u8>> {
    let mut sb = shared.ws.scoreboard.lock().unwrap();
    let mut out = vec![];
    let names: Vec<String> = sb.objectives.iter().map(|o| o.name.clone()).collect();
    if !names.is_empty() {
        out.push(pc::update_soft_enum("ScoreboardObjectives", &names, 2));
    }
    let display: Vec<(String, (String, i32))> = sb.display.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    for (slot, (obj, sort)) in display {
        let Some(o) = sb.objective(&obj).cloned() else { continue };
        out.push(pc::set_display_objective(&slot, &o.name, &o.display, &o.criteria, sort));
        let scores: Vec<(String, i32)> = o.scores.iter().map(|(k, v)| (k.clone(), *v)).collect();
        if !scores.is_empty() {
            out.push(score_packet(sessions, &mut sb, &o.name, &scores));
        }
    }
    out
}

/// その枠の全員共通の表示（setdisplay と点）。枠に何も無ければ空。
/// karo.display がその人だけの上書きを外したとき、共通の表示を送り直すのに使う（src/script/kdisplay.rs）
pub fn slot_packets(sessions: &HashMap<ConnId, Session>, shared: &Shared, slot: &str) -> Vec<Vec<u8>> {
    let mut sb = shared.ws.scoreboard.lock().unwrap();
    let Some((obj, sort)) = sb.display.get(slot).cloned() else { return vec![] };
    let Some(o) = sb.objective(&obj).cloned() else { return vec![] };
    let mut out = vec![pc::set_display_objective(slot, &o.name, &o.display, &o.criteria, sort)];
    let scores: Vec<(String, i32)> = o.scores.iter().map(|(k, v)| (k.clone(), *v)).collect();
    if !scores.is_empty() {
        out.push(score_packet(sessions, &mut sb, &o.name, &scores));
    }
    out
}

/// 枠の表示を全員へ。karo.display でその枠をその人だけ上書きしている人には送らない
fn broadcast_slot(w: &mut W, slot: &str, p: &[u8]) {
    for (&id, s) in w.sessions.iter() {
        if s.state == State::InGame && !crate::script::kdisplay::board_overridden(s.runtime_id, slot) {
            w.out.push(id, p.to_vec());
        }
    }
}

/// 点が変わったら、表示中なら全員へ送る。
pub fn changed(w: &mut W, obj: &str, keys: &[String]) {
    w.shared.ws.mark_dirty();
    let mut sb = w.shared.ws.scoreboard.lock().unwrap();
    if !sb.shown(obj) || keys.is_empty() {
        return;
    }
    let Some(o) = sb.objective(obj) else { return };
    let scores: Vec<(String, i32)> = keys.iter().filter_map(|k| o.scores.get(k).map(|v| (k.clone(), *v))).collect();
    let removed: Vec<String> = keys.iter().filter(|k| !o.scores.contains_key(*k)).cloned().collect();
    let p = score_packet(w.sessions, &mut sb, obj, &scores);
    let rm: Vec<i64> = removed.iter().map(|k| sb.entry_id(k)).collect();
    drop(sb);
    if !scores.is_empty() {
        w.broadcast(&p);
    }
    if !rm.is_empty() {
        let es: Vec<ScoreEntry> = rm.iter().map(|&i| ScoreEntry::Remove(i, obj)).collect();
        w.broadcast(&pc::set_score(&es));
    }
}

/// 参加者を読む（"*" = 記録のある全員、@ = セレクタ、ほかは名前）。
fn who(w: &mut W, ctx: &Ctx, tok: &str, obj: Option<&str>, o: &mut Out) -> Option<Vec<String>> {
    let _ = obj;
    if tok == "*" {
        // * は、どれかの目的に点のある全員（その目的に点が無くても入る）。1 人もいなければ list.empty（12/22 BDS）
        let sb = w.shared.ws.scoreboard.lock().unwrap();
        let mut v: Vec<String> = sb.objectives.iter().flat_map(|x| x.scores.keys().cloned()).collect();
        v.sort();
        v.dedup();
        if v.is_empty() {
            o.err("commands.scoreboard.players.list.empty", vec![]);
            return None;
        }
        return Some(v);
    }
    match selector::parse(tok) {
        Ok(selector::Target::Name(n)) => Some(vec![n]),
        Ok(t) => {
            let es: Vec<Ent> = selector::select(w, ctx, &t);
            if es.is_empty() {
                o.err("commands.generic.noTargetMatch", vec![]);
                return None;
            }
            Some(es.into_iter().map(|e| w.score_key(e)).collect())
        }
        Err((k, p)) => {
            o.err(k, p);
            None
        }
    }
}

fn need_obj(w: &W, name: &str, o: &mut Out) -> bool {
    if w.shared.ws.scoreboard.lock().unwrap().objective(name).is_none() {
        o.err("commands.scoreboard.objectiveNotFound", sv![name]);
        return false;
    }
    true
}

pub fn scoreboard(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    match a.next().as_deref() {
        Some("objectives") => objectives(w, a, o),
        Some("players") => players(w, ctx, a, o),
        _ => syntax(a, o),
    }
}

fn objectives(w: &mut W, a: &mut Args, o: &mut Out) {
    match a.next().as_deref() {
        Some("add") => {
            let Some(name) = a.next() else { return o.err("commands.scoreboard.objectives.add.needName", vec![]) };
            if name.is_empty() || name == "\"\"" {
                return o.err("commands.scoreboard.objectives.add.needName", vec![]);
            }
            let Some(crit) = a.next() else { return syntax(a, o) };
            if crit != "dummy" {
                // 知らない種類は構文の誤り（12/8 BDS で確かめた）
                a.i -= 1;
                return syntax(a, o);
            }
            // 表示名は 1 語（引用符でくくる）。後ろに余りがあれば構文の誤り。長さは BDS は見ない（12/8 BDS で確かめた）
            let display = a.next().map(|s| super::cmd_parse::unquote(&s)).unwrap_or_else(|| name.clone());
            if !a.done() {
                return syntax(a, o);
            }
            if name.chars().count() > 32 {
                return o.err("commands.scoreboard.objectives.add.tooLong", sv![name, 32]);
            }
            let mut sb = w.shared.ws.scoreboard.lock().unwrap();
            if sb.objective(&name).is_some() {
                return o.err("commands.scoreboard.objectives.add.alreadyExists", sv![name]);
            }
            sb.objectives.push(Objective { name: name.clone(), display, criteria: crit, scores: BTreeMap::new() });
            drop(sb);
            w.shared.ws.mark_dirty();
            w.broadcast(&pc::update_soft_enum("ScoreboardObjectives", std::slice::from_ref(&name), 0));
            o.ok("commands.scoreboard.objectives.add.success", sv![name]);
        }
        Some("remove") => {
            let Some(name) = a.next() else { return syntax(a, o) };
            let mut sb = w.shared.ws.scoreboard.lock().unwrap();
            let Some(i) = sb.objectives.iter().position(|x| x.name == name) else {
                return o.err("commands.scoreboard.objectiveNotFound", sv![name]);
            };
            sb.objectives.remove(i);
            sb.display.retain(|_, v| v.0 != name);
            drop(sb);
            w.shared.ws.mark_dirty();
            w.broadcast(&pc::remove_objective(&name));
            w.broadcast(&pc::update_soft_enum("ScoreboardObjectives", std::slice::from_ref(&name), 1));
            o.ok("commands.scoreboard.objectives.remove.success", sv![name]);
        }
        Some("list") => {
            let sb = w.shared.ws.scoreboard.lock().unwrap();
            if sb.objectives.is_empty() {
                // BDS は失敗の扱い（sendcommandfeedback が false でも出る。12/13 BDS 1.26.70.3 で確かめた）
                return o.err("commands.scoreboard.objectives.list.empty", vec![]);
            }
            // BDS は頭に「§a%」を付け、成功数は目的の数（12/8 BDS で確かめた）
            o.ok("§a%commands.scoreboard.objectives.list.count", sv![sb.objectives.len()]);
            o.success += sb.objectives.len() as u32 - 1;
            for x in &sb.objectives {
                o.msgs.push(("commands.scoreboard.objectives.list.entry".into(), true, sv![x.name, x.display, x.criteria]));
            }
        }
        Some("setdisplay") => {
            let Some(slot) = a.next() else { return syntax(a, o) };
            if !matches!(slot.as_str(), "list" | "sidebar" | "belowname") {
                return o.err("commands.scoreboard.objectives.setdisplay.invalidSlot", sv![slot]);
            }
            let obj = a.next();
            let sort = match a.next().as_deref() {
                Some("ascending") => 0,
                Some("descending") | None => 1,
                Some(_) => {
                    a.i -= 1;
                    return syntax(a, o);
                }
            };
            let mut sb = w.shared.ws.scoreboard.lock().unwrap();
            let Some(obj) = obj else {
                let old = sb.display.remove(&slot);
                drop(sb);
                w.shared.ws.mark_dirty();
                if let Some((name, _)) = old {
                    // 消すと全部の表示から外れるので、ほかの場所に出ていれば出し直す
                    w.broadcast(&pc::remove_objective(&name));
                    let slots: Vec<String> = w.shared.ws.scoreboard.lock().unwrap().display.keys().cloned().collect();
                    for sl in slots {
                        for p in slot_packets(w.sessions, w.shared, &sl) {
                            broadcast_slot(w, &sl, &p);
                        }
                    }
                }
                return o.ok("commands.scoreboard.objectives.setdisplay.successCleared", sv![slot]);
            };
            let Some(x) = sb.objective(&obj).cloned() else {
                return o.err("commands.scoreboard.objectiveNotFound", sv![obj]);
            };
            sb.display.insert(slot.clone(), (obj.clone(), sort));
            let scores: Vec<(String, i32)> = x.scores.iter().map(|(k, v)| (k.clone(), *v)).collect();
            let sp = score_packet(w.sessions, &mut sb, &obj, &scores);
            drop(sb);
            w.shared.ws.mark_dirty();
            broadcast_slot(w, &slot, &pc::set_display_objective(&slot, &x.name, &x.display, &x.criteria, sort));
            if !scores.is_empty() {
                broadcast_slot(w, &slot, &sp);
            }
            o.ok("commands.scoreboard.objectives.setdisplay.successSet", sv![slot, obj]);
        }
        _ => syntax(a, o),
    }
}

fn players(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    let Some(act) = a.next() else { return syntax(a, o) };
    match act.as_str() {
        "list" => {
            let Some(tok) = a.next() else {
                let sb = w.shared.ws.scoreboard.lock().unwrap();
                let mut all: Vec<&String> = sb.objectives.iter().flat_map(|x| x.scores.keys()).collect();
                all.sort();
                all.dedup();
                if all.is_empty() {
                    return o.err("commands.scoreboard.players.list.empty", vec![]);
                }
                o.ok("§a%commands.scoreboard.players.list.count", sv![all.len()]);
                // 名前ごとに「%%s」を並べ、引数に名前（12/8 BDS で確かめた）
                let fmt = vec!["%%s"; all.len()].join(", ");
                o.msgs.push((fmt, true, all.iter().map(|s| s.to_string()).collect()));
                return;
            };
            let Some(keys) = who(w, ctx, &tok, None, o) else { return };
            let sb = w.shared.ws.scoreboard.lock().unwrap();
            for k in keys {
                let rows: Vec<(&Objective, i32)> = sb.objectives.iter().filter_map(|x| x.scores.get(&k).map(|v| (x, *v))).collect();
                if rows.is_empty() {
                    o.err("commands.scoreboard.players.list.player.empty", sv![k]);
                    continue;
                }
                o.ok("§a%commands.scoreboard.players.list.player.count", sv![rows.len(), k]);
                for (x, v) in rows {
                    o.msgs.push(("commands.scoreboard.players.list.player.entry".into(), true, sv![v, x.display, x.name]));
                }
            }
        }
        "reset" => {
            let Some(tok) = a.next() else { return syntax(a, o) };
            let obj = a.next();
            if let Some(ob) = &obj {
                if !need_obj(w, ob, o) {
                    return;
                }
            }
            let Some(keys) = who(w, ctx, &tok, obj.as_deref(), o) else { return };
            // 点が 1 つも無い相手は BDS では失敗（players.list.player.empty。12/8 BDS で確かめた）
            let keys: Vec<String> = {
                let sb = w.shared.ws.scoreboard.lock().unwrap();
                keys.into_iter()
                    .filter(|k| {
                        let has = sb.objectives.iter().filter(|x| obj.as_ref().is_none_or(|n| x.name == *n)).any(|x| x.scores.contains_key(k));
                        if !has && obj.is_none() {
                            o.err("commands.scoreboard.players.list.player.empty", sv![k]);
                        }
                        has || obj.is_some()
                    })
                    .collect()
            };
            let mut touched: Vec<String> = vec![];
            {
                let mut sb = w.shared.ws.scoreboard.lock().unwrap();
                for x in sb.objectives.iter_mut().filter(|x| obj.as_ref().is_none_or(|n| x.name == *n)) {
                    for k in &keys {
                        if x.scores.remove(k).is_some() && !touched.contains(&x.name) {
                            touched.push(x.name.clone());
                        }
                    }
                }
            }
            for t in touched {
                changed(w, &t, &keys);
            }
            for k in keys {
                match &obj {
                    Some(ob) => o.ok("commands.scoreboard.players.resetscore.success", sv![ob, k]),
                    None => o.ok("commands.scoreboard.players.reset.success", sv![k]),
                }
            }
        }
        "test" => {
            let (Some(tok), Some(obj), Some(lo)) = (a.next(), a.next(), a.next()) else { return syntax(a, o) };
            let hi = a.next().unwrap_or_else(|| "*".into());
            let lo_v = if lo == "*" { i32::MIN } else { match lo.parse() { Ok(v) => v, Err(_) => return syntax(a, o) } };
            let hi_v = if hi == "*" { i32::MAX } else { match hi.parse() { Ok(v) => v, Err(_) => return syntax(a, o) } };
            if !need_obj(w, &obj, o) {
                return;
            }
            let Some(keys) = who(w, ctx, &tok, Some(&obj), o) else { return };
            let sb = w.shared.ws.scoreboard.lock().unwrap();
            let x = sb.objective(&obj).unwrap();
            for k in keys {
                match x.scores.get(&k) {
                    // どの目的にも点の無い名前は list.player.empty（12/22 BDS）
                    None if !sb.objectives.iter().any(|x| x.scores.contains_key(&k)) => o.err("commands.scoreboard.players.list.player.empty", sv![k]),
                    None => o.err("commands.scoreboard.players.score.notFound", sv![obj, k]),
                    Some(&v) if v >= lo_v && v <= hi_v => o.ok("commands.scoreboard.players.test.success", sv![v, lo_v, hi_v]),
                    Some(&v) => o.err("commands.scoreboard.players.test.failed", sv![v, lo_v, hi_v]),
                }
            }
        }
        "random" | "set" | "add" | "remove" => {
            let (Some(tok), Some(obj)) = (a.next(), a.next()) else { return syntax(a, o) };
            let (n, hi) = if act == "random" {
                let (Some(lo), Some(hi)) = (a.int(), a.int()) else { return syntax(a, o) };
                if lo >= hi {
                    return o.err("commands.scoreboard.players.random.invalidRange", sv![lo, hi]);
                }
                (lo, hi)
            } else {
                let Some(n) = a.int() else { return syntax(a, o) };
                (n, 0)
            };
            if !need_obj(w, &obj, o) {
                return;
            }
            let Some(keys) = who(w, ctx, &tok, Some(&obj), o) else { return };
            let mut results = vec![];
            {
                let rnd: Vec<i32> = keys.iter().map(|_| if act == "random" { w.rng.range(n, hi) } else { 0 }).collect();
                let mut sb = w.shared.ws.scoreboard.lock().unwrap();
                let x = sb.objective_mut(&obj).unwrap();
                for (i, k) in keys.iter().enumerate() {
                    let cur = x.scores.get(k).copied().unwrap_or(0);
                    let v = match act.as_str() {
                        "set" => n,
                        "add" => cur.wrapping_add(n),
                        "remove" => cur.wrapping_sub(n),
                        _ => rnd[i],
                    };
                    x.scores.insert(k.clone(), v);
                    results.push((k.clone(), v));
                }
            }
            changed(w, &obj, &keys);
            if results.len() == 1 {
                let (k, v) = &results[0];
                match act.as_str() {
                    "set" | "random" => o.ok("commands.scoreboard.players.set.success", sv![obj, k, v]),
                    "add" => o.ok("commands.scoreboard.players.add.success", sv![n, obj, k, v]),
                    _ => o.ok("commands.scoreboard.players.remove.success", sv![n, obj, k, v]),
                }
            } else {
                match act.as_str() {
                    "set" | "random" => o.ok("commands.scoreboard.players.set.multiple.success", sv![obj, results.len(), n]),
                    "add" => o.ok("commands.scoreboard.players.add.multiple.success", sv![n, obj, results.len()]),
                    _ => o.ok("commands.scoreboard.players.remove.multiple.success", sv![n, obj, results.len()]),
                }
            }
        }
        "operation" => {
            let (Some(tt), Some(tobj), Some(op), Some(st), Some(sobj)) = (a.next(), a.next(), a.next(), a.next(), a.next()) else { return syntax(a, o) };
            if !need_obj(w, &tobj, o) || !need_obj(w, &sobj, o) {
                return;
            }
            let Some(targets) = who(w, ctx, &tt, Some(&tobj), o) else { return };
            let Some(sources) = who(w, ctx, &st, Some(&sobj), o) else { return };
            let mut n = 0;
            {
                let mut sb = w.shared.ws.scoreboard.lock().unwrap();
                for t in &targets {
                    for s in &sources {
                        let Some(sv_) = sb.objective(&sobj).unwrap().scores.get(s).copied() else {
                            if !sb.objectives.iter().any(|x| x.scores.contains_key(s)) {
                                o.err("commands.scoreboard.players.list.player.empty", sv![s]);
                                continue;
                            }
                            o.err("commands.scoreboard.players.operation.notFound", sv![sobj, s]);
                            continue;
                        };
                        let x = sb.objective_mut(&tobj).unwrap();
                        let tv = x.scores.get(t).copied().unwrap_or(0);
                        let (nt, ns) = match op.as_str() {
                            "+=" => (tv.wrapping_add(sv_), None),
                            "-=" => (tv.wrapping_sub(sv_), None),
                            "*=" => (tv.wrapping_mul(sv_), None),
                            "/=" => (if sv_ == 0 { tv } else { tv.wrapping_div(sv_) }, None),
                            "%=" => (if sv_ == 0 { tv } else { tv.wrapping_rem(sv_) }, None),
                            "=" => (sv_, None),
                            "<" => (tv.min(sv_), None),
                            ">" => (tv.max(sv_), None),
                            "><" => (sv_, Some(tv)),
                            // 知らない演算子は構文の誤り（最初の 1 文字を指す。「?=」→ 「?」「= ...」）
                            _ => {
                                let c = op.chars().next().map(|c| c.len_utf8()).unwrap_or(0);
                                a.i -= 3;
                                let mut p = a.syntax_params();
                                p[2] = super::cmd_parse::syntax_after(&format!("{}{}", &op[c..], &a.line[a.toks[a.i].end..]));
                                p[1] = op[..c].to_string();
                                return o.err("commands.generic.syntax", p);
                            }
                        };
                        x.scores.insert(t.clone(), nt);
                        if let Some(ns) = ns {
                            sb.objective_mut(&sobj).unwrap().scores.insert(s.clone(), ns);
                        }
                        n += 1;
                    }
                }
            }
            changed(w, &tobj, &targets);
            if op == "><" {
                changed(w, &sobj, &sources);
            }
            if n == 0 {
                return o.err("commands.scoreboard.allMatchesFailed", vec![]);
            }
            // 相手が 1 人なら players.set.success（目的・名前・新しい点。12/8 BDS）、何人もいれば operation.success（目的・人数）を 1 つ（12/22 BDS）
            if targets.len() > 1 {
                o.ok("commands.scoreboard.players.operation.success", sv![tobj, targets.len()]);
            } else {
                let sb = w.shared.ws.scoreboard.lock().unwrap();
                for t in &targets {
                    if let Some(v) = sb.objective(&tobj).and_then(|x| x.scores.get(t)) {
                        o.ok("commands.scoreboard.players.set.success", sv![tobj, t, v]);
                    }
                }
            }
        }
        _ => {
            a.i -= 1;
            syntax(a, o)
        }
    }
}

/// execute if score: (target obj) の点と (source obj) の点を比べる・範囲に入るか。
pub fn score_of(w: &W, key: &str, obj: &str) -> Option<i32> {
    w.shared.ws.scoreboard.lock().unwrap().objective(obj).and_then(|x| x.scores.get(key).copied())
}

/// "1..5" などの範囲（execute if score matches）。
pub fn parse_range(s: &str) -> Option<(Option<i32>, Option<i32>)> {
    range_i(s)
}
