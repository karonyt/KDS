//! N.vw_*: 見る人ごとの見え方（karo.view。JS は js/api/99-karo-view.js、仕組みは src/game/view.rs）。
//! 上書きを覚えるのは game::view（送る直前に書き換える）。ここは覚えさせて、今すぐ見せる（戻す）パケットを見る人へ積むだけ。
//! 見る人は Player.id、相手は Entity.id。見る人・相手がいなければ null（JS は false・undefined にする）。

use super::*;
use crate::game::view::{self as gv, Rv, TimeOv};

/// 見る人（接続・runtime id）
fn viewer(w: &W, id: &str) -> Option<(ConnId, u64)> {
    let c = player_conn(w, id)?;
    Some((c, w.sessions.get(&c)?.runtime_id))
}

/// 相手の runtime id
fn target_rid(w: &W, id: &str) -> Option<u64> {
    Some(match target(w, id)? {
        Ent::Player(c) => w.sessions.get(&c)?.runtime_id,
        Ent::Mob(r) | Ent::Item(r) | Ent::Proj(r) => r,
    })
}

/// 本当の名前（上書きを外したときに戻す。プレイヤーは nameTag を変えていればそれ）
fn real_name(w: &W, rid: u64) -> String {
    if let Some(s) = w.sessions.values().find(|s| s.runtime_id == rid) {
        return super::entity::custom_nametag(rid).unwrap_or_else(|| s.identity.display_name.clone());
    }
    w.ents.mobs.list.get(&rid).and_then(|m| m.name.clone()).unwrap_or_default()
}

/// 隠すのをやめた相手を、その人にもう一度見せる（ゲームのいつもの出し方に任せる）
fn reshow(w: &mut W, vc: ConnId, rid: u64) {
    // プレイヤー: 見る人の「見えている人」から外すと、5 tick ごとの出し直し（players.rs）が AddPlayer から送り直す
    if w.sessions.values().any(|s| s.runtime_id == rid) {
        if let Some(v) = w.sessions.get_mut(&vc).and_then(|s| s.near_players.as_mut()) {
            if let Ok(i) = v.binary_search(&rid) {
                v.remove(i);
            }
        }
        return;
    }
    // モブ: 見ている人から外すと、10 tick 以内に AddActor から送り直す（mobs/mod.rs の見せる・隠す）
    if let Some(m) = w.ents.mobs.list.get_mut(&rid) {
        m.viewers.remove(&vc);
        return;
    }
    // 落ちている物: すぐ出す
    let vdim = w.sessions.get(&vc).map(|s| s.dim);
    if let Some(e) = w.ents.items.get_mut(&rid) {
        if Some(e.dim) == vdim {
            let p = crate::game::entities::add_item_actor(e, &w.shared.tables);
            w.out.push(vc, p);
            e.viewers.insert(vc);
        }
    }
    // 飛び道具などは出し直さない（次にゲームが出すとき＝範囲に入り直したときから見える）
}

/// ゲームルールの本当の値（無ければ BDS の既定値）
fn real_rule(w: &W, name: &str) -> Option<Rv> {
    w.shared.body.gamerules.get(name).or_else(|| crate::game::world_state::bds_rules().iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| *v)).map(Rv::from)
}

fn rule_json(v: Rv) -> serde_json::Value {
    match v {
        Rv::Bool(b) => b.into(),
        Rv::Int(i) => i.into(),
        Rv::Float(f) => (f as f64).into(),
    }
}

/// 時刻の上書きを外す（SetTime と、止めていたなら doDayLightCycle を本当の値で）
fn time_reset(w: &mut W, vc: ConnId, vr: u64) {
    let forced = gv::daylight_forced(vr);
    if gv::set_time(vr, None).is_none() {
        return;
    }
    let t = w.world_time();
    w.out.push(vc, crate::proto::packets::set_time(t as i32));
    if forced {
        if let Some(v) = real_rule(w, "dodaylightcycle") {
            w.out.push(vc, gv::rules_packet(&[(crate::game::world_state::rule_canonical("dodaylightcycle"), v)]));
        }
    }
}

fn weather_reset(w: &mut W, vc: ConnId, vr: u64) {
    if gv::set_weather(vr, None).is_none() {
        return;
    }
    let ps = w.shared.ws.weather.lock().map(|x| x.packets()).unwrap_or_default();
    for p in ps {
        w.out.push(vc, p);
    }
}

fn rule_reset(w: &mut W, vc: ConnId, vr: u64, name: &str) -> bool {
    if gv::set_rule(vr, name, None).is_none() {
        return false;
    }
    // 時刻を止めている間の doDayLightCycle は false のまま
    let v = if name.eq_ignore_ascii_case("dodaylightcycle") && gv::daylight_forced(vr) { Some(Rv::Bool(false)) } else { real_rule(w, name) };
    if let Some(v) = v {
        w.out.push(vc, gv::rules_packet(&[(crate::game::world_state::rule_canonical(name), v)]));
    }
    true
}

fn names_reset(w: &mut W, vc: ConnId, vr: u64) -> usize {
    let list = gv::clear_names(vr);
    for &t in &list {
        let n = real_name(w, t);
        let tick = w.tick;
        w.out.push(vc, gv::name_packet(t, &n, tick));
    }
    list.len()
}

fn hidden_reset(w: &mut W, vc: ConnId, vr: u64) -> usize {
    let list = gv::clear_hidden(vr);
    for &t in &list {
        reshow(w, vc, t);
    }
    list.len()
}

fn blocks_reset(w: &mut W, vc: ConnId, vr: u64) -> usize {
    let list = gv::clear_blocks(vr);
    let vdim = w.sessions.get(&vc).map(|s| s.dim);
    for &(d, p) in &list {
        if Some(d) != vdim {
            continue;
        }
        if let Some(r) = super::block::rid_at(w, d, p) {
            w.out.push(vc, crate::proto::packets::update_block(p, r));
        }
    }
    list.len()
}

pub(super) fn register<'js>(ctx: &Ctx<'js>, o: &Object<'js>, _p: &Pk) -> Result<()> {
    // ---- 名前 ----
    // vw_name(見る人, 相手, 名前 か null) → 変えたか（いなければ null）
    o.set(
        "vw_name",
        Function::new(ctx.clone(), |v: String, t: String, name: Option<String>| -> Option<bool> {
            with_w(|w| {
                let (vc, vr) = viewer(w, &v)?;
                let tr = target_rid(w, &t)?;
                let tick = w.tick;
                match name {
                    Some(n) => {
                        gv::set_name(vr, tr, Some(n.clone()));
                        w.out.push(vc, gv::name_packet(tr, &n, tick));
                        Some(true)
                    }
                    None => {
                        let had = gv::set_name(vr, tr, None);
                        if had {
                            let n = real_name(w, tr);
                            w.out.push(vc, gv::name_packet(tr, &n, tick));
                        }
                        Some(had)
                    }
                }
            })
            .flatten()
        })?,
    )?;
    o.set(
        "vw_name_get",
        Function::new(ctx.clone(), |v: String, t: String| -> Option<String> {
            with_w(|w| {
                let (_, vr) = viewer(w, &v)?;
                gv::name_of(vr, target_rid(w, &t)?)
            })
            .flatten()
        })?,
    )?;
    // ---- 隠す ----
    // vw_hide(見る人, 相手, 隠すか) → 変わったか（自分は隠せない: false）
    o.set(
        "vw_hide",
        Function::new(ctx.clone(), |v: String, t: String, hide: bool| -> Option<bool> {
            with_w(|w| {
                let (vc, vr) = viewer(w, &v)?;
                let tr = target_rid(w, &t)?;
                let changed = gv::set_hidden(vr, tr, hide);
                if changed {
                    if hide {
                        w.out.push(vc, crate::proto::packets::remove_actor(tr as i64));
                    } else {
                        reshow(w, vc, tr);
                    }
                }
                Some(changed)
            })
            .flatten()
        })?,
    )?;
    o.set(
        "vw_hidden",
        Function::new(ctx.clone(), |v: String, t: String| -> bool {
            with_w(|w| {
                let (_, vr) = viewer(w, &v)?;
                Some(gv::is_hidden(vr, target_rid(w, &t)?))
            })
            .flatten()
            .unwrap_or(false)
        })?,
    )?;
    // ---- 偽ブロック ----
    // vw_block(見る人, 次元, x, y, z, ブロックの runtime id か -1（外す）) → 前の上書き（無ければ -1。いなければ null）
    o.set(
        "vw_block",
        Function::new(ctx.clone(), |v: String, d: i32, x: i32, y: i32, z: i32, rid: f64| -> Option<f64> {
            with_w(|w| {
                let (vc, vr) = viewer(w, &v)?;
                let p = [x, y, z];
                let vdim = w.sessions.get(&vc)?.dim;
                if rid >= 0.0 {
                    let r = rid as u32;
                    let old = gv::set_block(vr, d, p, Some(r));
                    if d == vdim {
                        w.out.push(vc, crate::proto::packets::update_block(p, r));
                    }
                    Some(old.map_or(-1.0, |o| o as f64))
                } else {
                    let old = gv::set_block(vr, d, p, None);
                    if old.is_some() && d == vdim {
                        if let Some(r) = super::block::rid_at(w, d, p) {
                            w.out.push(vc, crate::proto::packets::update_block(p, r));
                        }
                    }
                    Some(old.map_or(-1.0, |o| o as f64))
                }
            })
            .flatten()
        })?,
    )?;
    o.set(
        "vw_block_get",
        Function::new(ctx.clone(), |v: String, d: i32, x: i32, y: i32, z: i32| -> f64 {
            with_w(|w| {
                let (_, vr) = viewer(w, &v)?;
                gv::block_of(vr, d, [x, y, z])
            })
            .flatten()
            .map_or(-1.0, |r| r as f64)
        })?,
    )?;
    o.set(
        "vw_block_count",
        Function::new(ctx.clone(), |v: String| -> f64 { with_w(|w| Some(gv::block_count(viewer(w, &v)?.1) as f64)).flatten().unwrap_or(0.0) })?,
    )?;
    // ---- 時刻 ----
    // vw_time(見る人, 0 外す・1 止める・2 進める, 時刻（0〜23999 の一日の中の時刻）) → できたか
    o.set(
        "vw_time",
        Function::new(ctx.clone(), |v: String, mode: i32, tod: f64| -> bool {
            with_w(|w| {
                let (vc, vr) = viewer(w, &v)?;
                if mode == 0 {
                    time_reset(w, vc, vr);
                    return Some(true);
                }
                let world = w.world_time();
                let tod = (tod as i64).rem_euclid(24000);
                let abs = world.div_euclid(24000) * 24000 + tod;
                let ov = if mode == 1 { TimeOv::Fixed(abs) } else { TimeOv::Offset(abs - world) };
                let was_forced = gv::daylight_forced(vr);
                gv::set_time(vr, Some(ov));
                // 全体の時刻のまま積む（送る直前に game::view が上書きを当てる。ここで当てると、進める時刻はずれを 2 回足してしまう）
                w.out.push(vc, crate::proto::packets::set_time(world as i32));
                let now_forced = gv::daylight_forced(vr);
                if now_forced != was_forced {
                    let val = if now_forced { Some(Rv::Bool(false)) } else { real_rule(w, "dodaylightcycle") };
                    if let Some(val) = val {
                        w.out.push(vc, gv::rules_packet(&[(crate::game::world_state::rule_canonical("dodaylightcycle"), val)]));
                    }
                }
                Some(true)
            })
            .flatten()
            .unwrap_or(false)
        })?,
    )?;
    // vw_time_get(見る人) → [一日の中の時刻, 止めているか 1/0]（上書きが無ければ null）
    o.set(
        "vw_time_get",
        Function::new(ctx.clone(), |v: String| -> Option<Vec<f64>> {
            with_w(|w| {
                let (_, vr) = viewer(w, &v)?;
                let ov = gv::time_of(vr)?;
                let t = gv::apply_time(ov, w.world_time()).rem_euclid(24000);
                Some(vec![t as f64, if matches!(ov, TimeOv::Fixed(_)) { 1.0 } else { 0.0 }])
            })
            .flatten()
        })?,
    )?;
    // ---- 天気 ----
    // vw_weather(見る人, -1 外す・0 晴れ・1 雨・2 雷雨) → できたか
    o.set(
        "vw_weather",
        Function::new(ctx.clone(), |v: String, kind: i32| -> bool {
            with_w(|w| {
                let (vc, vr) = viewer(w, &v)?;
                if kind < 0 {
                    weather_reset(w, vc, vr);
                    return Some(true);
                }
                let (rain, thunder) = (kind >= 1, kind >= 2);
                gv::set_weather(vr, Some((rain, thunder)));
                for p in gv::weather_packets(rain, thunder) {
                    w.out.push(vc, p);
                }
                Some(true)
            })
            .flatten()
            .unwrap_or(false)
        })?,
    )?;
    o.set(
        "vw_weather_get",
        Function::new(ctx.clone(), |v: String| -> i32 {
            with_w(|w| {
                let (_, vr) = viewer(w, &v)?;
                gv::weather_of(vr).map(|(r, t)| if t { 2 } else if r { 1 } else { 0 })
            })
            .flatten()
            .unwrap_or(-1)
        })?,
    )?;
    // ---- ゲームルール ----
    // vw_rule(見る人, 名前, 値の JSON（true・数）か null（外す）) → ""（できた）かエラーの文
    o.set(
        "vw_rule",
        Function::new(ctx.clone(), |v: String, name: String, val: Option<String>| -> String {
            with_w(|w| {
                let Some((vc, vr)) = viewer(w, &v) else { return "見る人がいない".to_string() };
                let Some(real) = real_rule(w, &name) else { return format!("知らないゲームルール {name}") };
                let Some(val) = val else {
                    rule_reset(w, vc, vr, &name);
                    return String::new();
                };
                let x = match (real, serde_json::from_str::<serde_json::Value>(&val)) {
                    (Rv::Bool(_), Ok(serde_json::Value::Bool(b))) => Rv::Bool(b),
                    (Rv::Int(_), Ok(serde_json::Value::Number(n))) if n.as_f64().is_some_and(|f| f.is_finite()) => Rv::Int(n.as_f64().unwrap() as i32),
                    (Rv::Bool(_), _) => return format!("{name} は true か false"),
                    _ => return format!("{name} は数"),
                };
                gv::set_rule(vr, &name, Some(x));
                w.out.push(vc, gv::rules_packet(&[(crate::game::world_state::rule_canonical(&name), x)]));
                String::new()
            })
            .unwrap_or_else(|| "ワールドが無い".to_string())
        })?,
    )?;
    // vw_rule_get(見る人, 名前) → 値の JSON（上書きが無ければ null）
    o.set(
        "vw_rule_get",
        Function::new(ctx.clone(), |v: String, name: String| -> Option<String> {
            with_w(|w| {
                let (_, vr) = viewer(w, &v)?;
                gv::rule_of(vr, &name).map(|x| rule_json(x).to_string())
            })
            .flatten()
        })?,
    )?;
    o.set(
        "vw_rule_names",
        Function::new(ctx.clone(), |v: String| -> Vec<String> { with_w(|w| Some(gv::rule_names(viewer(w, &v)?.1))).flatten().unwrap_or_default() })?,
    )?;
    // ---- まとめて外す ----
    // vw_reset(見る人, 何を: "names"・"hidden"・"blocks"・"time"・"weather"・"rules"・"all") → 外した数（時刻・天気は 1）
    o.set(
        "vw_reset",
        Function::new(ctx.clone(), |v: String, what: String| -> f64 {
            with_w(|w| {
                let (vc, vr) = viewer(w, &v)?;
                let all = what == "all";
                let mut n = 0usize;
                if all || what == "names" {
                    n += names_reset(w, vc, vr);
                }
                if all || what == "hidden" {
                    n += hidden_reset(w, vc, vr);
                }
                if all || what == "blocks" {
                    n += blocks_reset(w, vc, vr);
                }
                if all || what == "rules" {
                    for name in gv::rule_names(vr) {
                        n += rule_reset(w, vc, vr, &name) as usize;
                    }
                }
                if all || what == "time" {
                    n += gv::time_of(vr).is_some() as usize;
                    time_reset(w, vc, vr);
                }
                if all || what == "weather" {
                    n += gv::weather_of(vr).is_some() as usize;
                    weather_reset(w, vc, vr);
                }
                Some(n as f64)
            })
            .flatten()
            .unwrap_or(0.0)
        })?,
    )?;
    Ok(())
}
