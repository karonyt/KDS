//! モブが木の扉を壊す（BDS の annotation.break_door。12/8 に BDS 1.26.66 で撮って合わせた・gt-join griefdoor/griefvind）。
//!
//! - 壊せるモブ: ゾンビ・ハスク・ゾンビ村人・ドラウンドの 1 割（湧いたとき。component_groups の can_break_doors）は、むずかしいだけ。
//!   襲撃のヴィンディケーター（襲撃の一員か、minecraft:spawn_for_raid で出たもの。raid_configuration）は、ふつう以上。
//!   mobGriefing が false なら壊さない（道も扉を通らない）。
//! - 壊せるモブが相手を追っている間は、木の扉を通る道も探す（path.rs の with_doors）。道の今の足元と次の 2 点の足・頭の高さに
//!   閉じた木の扉があり、1.5 ブロック以内なら叩きはじめる（相手の近くで道を捨ててまっすぐ向かうときは、向いている先の 1 マス）。
//! - 叩きはじめ: LevelEvent 3600（ひびの始まり）data = 65535 / 壊す tick 数（ゾンビ 240 tick = 12 秒で 273）を下の段の真ん中に。
//!   叩いている間は 1 tick に 1/20 で 1010（ゾンビが木の扉を叩く音）。扉から離れたら 3601（ひびの終わり）で、次はやり直し。
//! - 壊れる: 1012（扉が壊れる音）→ 2021（音なしの破片。data は下の段）→ 下の段を空気 → 2001（破片と音。data は上の段）→ 上の段を空気（この順で送る）。物は落とさない。
//!
//! 軽さ: 壊せるモブ（湧いたうち 1 割）で、相手を追っているものだけ見る。

use super::*;
use crate::game::blocks::state;
use std::sync::Mutex;

/// 叩いている扉（モブ, 次元, 下の段, 始めた tick, 壊す tick 数）
static BREAKING: Mutex<Vec<(u64, i32, [i32; 3], u64, u64)>> = Mutex::new(Vec::new());

/// ゾンビの仲間（湧いたときに 1 割が壊せるようになる）
pub fn zombie_kind(id: &str) -> bool {
    matches!(id, "minecraft:zombie" | "minecraft:husk" | "minecraft:zombie_villager" | "minecraft:zombie_villager_v2" | "minecraft:drowned" | "minecraft:frostbite")
}

/// 湧いたとき（mod.rs の spawn_ex）: 壊せるかを振る。1 = ゾンビの仲間（むずかしい・240 tick）、2 = 襲撃のヴィンディケーター
pub fn on_spawn(id: &str, event: &str, rng: &mut Rng) -> u8 {
    if zombie_kind(id) && event == "minecraft:entity_spawned" && rng.below(100) < 10 {
        1
    } else if id == "minecraft:vindicator" && event == "minecraft:spawn_for_raid" {
        2
    } else {
        0
    }
}

/// 今このモブが扉を壊せるか（難易度・mobGriefing・襲撃）。壊す tick 数
pub fn can_break(m: &Mob, shared: &Shared) -> Option<u64> {
    let d = m.def();
    let kind = if m.door_break == 2 || d.id == "minecraft:vindicator" && m.raid_id != 0 { 2 } else { m.door_break };
    let (min, ticks) = match kind {
        1 => (3, 240),
        2 => (2, VIND_TICKS),
        // 行動パックのモブの annotation.break_door（break_time 秒・min_difficulty。12/13）
        _ if super::bp_parts::parts(d).and_then(|p| p.break_door).is_some() => {
            let (t, min) = super::bp_parts::parts(d).and_then(|p| p.break_door).unwrap_or((240, 3));
            (min as i32, t as u64)
        }
        // 行動パックのモブの navigation の can_break_doors（annotation.break_door の既定: むずかしい・12 秒）
        _ if custom_breaker(m) => (3, 240),
        _ => return None,
    };
    (shared.body.difficulty() >= min && shared.body.gamerules.bool("mobgriefing")).then_some(ticks)
}

/// 行動パックのモブで navigation の can_break_doors のもの（annotation.break_door の既定: むずかしい・12 秒。12/8 addon-bp）
fn custom_breaker(m: &Mob) -> bool {
    let d = m.def();
    d.custom.is_some() && d.bpx.as_deref().and_then(|x| x.navx).is_some_and(|n| n.can_break_doors)
}

/// ヴィンディケーターが壊す tick 数（break_time 30）
const VIND_TICKS: u64 = 600;

fn center(p: [i32; 3]) -> [f32; 3] {
    [p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5]
}

/// 閉じた木の扉の下の段（と下・上のブロック）
fn closed_door(shared: &Shared, w: &crate::world::source::KwfWorld, p: [i32; 3]) -> Option<([i32; 3], u32, u32)> {
    let rid = w.block_at(p, &shared.blocks, shared.air, shared.fallback_block)?;
    if !super::path::is_wood_door(shared, rid) {
        return None;
    }
    let lower = if state::get_i(&shared.blocks, rid, "upper_block_bit") == Some(1) { [p[0], p[1] - 1, p[2]] } else { p };
    let lo = w.block_at(lower, &shared.blocks, shared.air, shared.fallback_block)?;
    if !super::path::is_wood_door(shared, lo) || state::get_i(&shared.blocks, lo, "open_bit") == Some(1) {
        return None;
    }
    let up = w.block_at([lower[0], lower[1] + 1, lower[2]], &shared.blocks, shared.air, shared.fallback_block)?;
    Some((lower, lo, up))
}

pub fn tick(m: &mut Mobs, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng) {
    let now = m.tick;
    let mut breaking = BREAKING.lock().unwrap();
    if breaking.is_empty() && !m.list.values().any(|x| x.door_break != 0 || x.raid_id != 0 || custom_breaker(x)) {
        return;
    }
    // 叩ける扉を探す
    let mut seen: Vec<u64> = vec![];
    for x in m.list.values() {
        if x.dead.is_some() || x.ai.target.is_none() && x.ai.x.prey.is_none() {
            continue;
        }
        let Some(ticks) = can_break(x, shared) else { continue };
        // 叩いている途中: 相手を追っていて、扉から 2 ブロック以内なら続ける（押されて向きや道が変わっても）
        if let Some(b) = breaking.iter().find(|b| b.0 == x.rid) {
            let c = center(b.2);
            if (c[0] - x.pos[0]).powi(2) + (c[2] - x.pos[2]).powi(2) <= 2.0 * 2.0 {
                seen.push(x.rid);
                continue;
            }
        }
        let Some(w) = shared.world_in(x.dim) else { continue };
        let here = [x.pos[0].floor() as i32, (x.pos[1] + 0.01).floor() as i32, x.pos[2].floor() as i32];
        let mut found = None;
        // 道の今の足元と次の 2 点。近くて道を捨てた（まっすぐ向かう）ときは、向いている先の 1 マス
        let (s, c) = x.yaw.to_radians().sin_cos();
        let front = [(x.pos[0] - s * 0.8).floor() as i32, here[1], (x.pos[2] + c * 0.8).floor() as i32];
        let pts: Vec<[i32; 3]> = if x.ai.path.is_empty() { vec![here, front] } else { std::iter::once(here).chain(x.ai.path.iter().take(2).copied()).collect() };
        'pts: for p in pts {
            for dy in 0..2 {
                let q = [p[0], p[1] + dy, p[2]];
                if (q[0] as f32 + 0.5 - x.pos[0]).powi(2) + (q[2] as f32 + 0.5 - x.pos[2]).powi(2) > 1.5 * 1.5 {
                    continue;
                }
                if let Some(d) = closed_door(shared, w, q) {
                    found = Some(d);
                    break 'pts;
                }
            }
        }
        let Some((lower, _, _)) = found else { continue };
        seen.push(x.rid);
        match breaking.iter().position(|b| b.0 == x.rid) {
            Some(i) if breaking[i].1 == x.dim && breaking[i].2 == lower => {}
            other => {
                if let Some(i) = other {
                    let b = breaking.remove(i);
                    stop(sessions, out, b.2);
                }
                // 同じ扉をほかのモブが叩いていれば、そのモブに任せる
                if breaking.iter().any(|b| b.1 == x.dim && b.2 == lower) {
                    continue;
                }
                breaking.push((x.rid, x.dim, lower, now, ticks));
                near(sessions, out, lower, &pk::level_event(3600, center(lower), (65535 / ticks) as i32));
                if dbg() {
                    eprintln!("扉を叩く {} {lower:?} {ticks} tick", x.rid);
                }
            }
        }
    }
    // 叩き続ける・やめる・壊す
    let mut keep = vec![];
    for b in std::mem::take(&mut *breaking) {
        let (rid, dim, lower, at, ticks) = b;
        let alive = m.list.get(&rid).is_some_and(|x| x.dead.is_none());
        let door = shared.world_in(dim).and_then(|w| closed_door(shared, w, lower));
        if !alive || !seen.contains(&rid) || door.is_none() {
            if door.is_some() {
                stop(sessions, out, lower);
            }
            continue;
        }
        let (_, lo, up) = door.unwrap();
        if now >= at + ticks {
            // BDS の順: 1012 → 2021（下）→ 下を空気 → 2001（上）→ 上を空気
            let upper = [lower[0], lower[1] + 1, lower[2]];
            // karo.blockChange（Mob。source は叩いたモブ）: 止められたら壊さずにやめる
            let mut kb_after = vec![];
            if crate::script::kevents_blocks::on(crate::script::kevents_blocks::MOB) {
                let src = m.list.get(&rid).map(crate::script::kevents_blocks::mob_src).unwrap_or_default();
                let mut l = vec![(lower, lo, shared.air)];
                if super::path::is_wood_door(shared, up) {
                    l.push((upper, up, shared.air));
                }
                let n = l.len();
                kb_after = crate::script::kevents_blocks::filter_list(shared, dim, &mut l, crate::script::kevents_blocks::MOB, &|| src.clone());
                if l.len() < n {
                    stop(sessions, out, lower);
                    continue;
                }
            }
            let ev = |id: i32, p: [i32; 3], data: i32, out: &mut Outbox| near(sessions, out, lower, &pk::level_event(id, center(p), data));
            ev(1012, lower, 0, out);
            ev(2021, lower, lo as i32, out);
            crate::game::dimension::put_blocks(sessions, shared, dim, &[(lower, shared.air)], out);
            if super::path::is_wood_door(shared, up) {
                ev(2001, upper, up as i32, out);
                crate::game::dimension::put_blocks(sessions, shared, dim, &[(upper, shared.air)], out);
            }
            crate::script::kevents_blocks::post_all(kb_after);
            if dbg() {
                eprintln!("扉を壊した {rid} {lower:?}");
            }
            continue;
        }
        if rng.below(20) == 0 {
            near(sessions, out, lower, &pk::level_event(1010, center(lower), 0));
        }
        keep.push(b);
    }
    *breaking = keep;
}

fn stop(sessions: &HashMap<ConnId, Session>, out: &mut Outbox, lower: [i32; 3]) {
    near(sessions, out, lower, &pk::level_event(3601, center(lower), 0));
}

/// そのチャンクを持っている人へ（dimension::put_blocks と同じ）
fn near(sessions: &HashMap<ConnId, Session>, out: &mut Outbox, p: [i32; 3], pkt: &[u8]) {
    for (&cid, s) in sessions.iter() {
        if s.state == State::InGame && s.wants_chunk(p[0] >> 4, p[2] >> 4) {
            out.push(cid, pkt.to_vec());
        }
    }
}
