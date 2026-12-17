//! ネザー・エンドへの行き来（ネザーゲート・エンドポータル）。
//!
//! - ネザーゲート（minecraft:portal）の中にサバイバルで 80 tick（クリエイティブは 1 tick）いると、もう一方の次元へ。
//!   座標は地上 → ネザーで 1/8、ネザー → 地上で 8 倍。行き先の近く（ネザーは 16・地上は 128 ブロック）のゲートを探し、
//!   無ければ黒曜石の枠（外 4×5、中 2×3）を建てる。着いたら一度ゲートから出るまで、また飛ばない。
//! - エンドポータル（minecraft:end_portal）に入ると、すぐエンドの 100,49,0（黒曜石 5×5 の足場を毎回作り直す）へ。
//!   エンドで入ると地上の出現地点へ。
//! - 次元の変え方（ChangeDimension など）は Session::change_dimension、見せ合いは players.rs の DimChanged。

use super::dim;
use super::players::Outbox;
use super::session::{Session, Shared, State};
use crate::nethernet::server::ConnId;
use crate::proto::packets as pk;
use std::collections::{HashMap, HashSet};

/// ゲートの中にいる時間（サバイバル・アドベンチャー）
const NETHER_WAIT: u32 = 80;

/// 毎 tick（main から）: ゲートの中にいる人を数えて、時間が来たら飛ばす。
pub fn tick(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox) {
    if shared.worlds.is_empty() {
        return;
    }
    let ids: Vec<ConnId> = sessions.iter().filter(|(_, s)| s.state == State::InGame && !s.dead && s.dim_changing.is_none() && s.game_mode != 6).map(|(&id, _)| id).collect();
    for id in ids {
        let (d, pos) = {
            let s = &sessions[&id];
            (s.dim, s.position)
        };
        let Some(w) = shared.world_in(d) else { continue };
        let feet = [pos[0].floor() as i32, (pos[1] - 1.62 + 0.05).floor() as i32, pos[2].floor() as i32];
        let mut nether = false;
        let mut end = false;
        let mut gateway = false;
        for p in [feet, [feet[0], feet[1] + 1, feet[2]]] {
            let b = w.block_at(p, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
            match shared.blocks.by_hash(b).map(|x| x.name.as_str()) {
                Some("minecraft:portal") => nether = true,
                Some("minecraft:end_portal") => end = true,
                Some("minecraft:end_gateway") if d == dim::END => gateway = true,
                _ => {}
            }
        }
        let s = sessions.get_mut(&id).unwrap();
        if gateway {
            if !s.portal_wait_exit {
                // karo の playerPortal（before）: 取消すると、一度出るまで飛ばない（script/kevents_dmg.rs）
                if crate::script::kevents_dmg::portal_before(s, dim::END, "EndGateway") {
                    s.portal_wait_exit = true;
                    continue;
                }
                travel_gateway(sessions, shared, id, out);
            }
            continue;
        }
        if !nether && !end {
            s.portal_ticks = 0;
            s.portal_wait_exit = false;
            continue;
        }
        if s.portal_wait_exit {
            continue;
        }
        if end {
            if crate::script::kevents_dmg::portal_before(s, if d == dim::END { dim::OVERWORLD } else { dim::END }, "End") {
                s.portal_wait_exit = true;
                continue;
            }
            travel_end(sessions, shared, id, out);
            continue;
        }
        s.portal_ticks += 1;
        let need = if s.game_mode == 1 { 1 } else { NETHER_WAIT };
        if s.portal_ticks >= need {
            s.portal_ticks = 0;
            if crate::script::kevents_dmg::portal_before(s, if d == dim::NETHER { dim::OVERWORLD } else { dim::NETHER }, "Nether") {
                s.portal_wait_exit = true;
                continue;
            }
            travel_nether(sessions, shared, id, out);
        }
    }
}

/// ネザーゲートで、地上 ⇔ ネザー。
pub fn travel_nether(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, out: &mut Outbox) {
    let Some(s) = sessions.get(&id) else { return };
    let from = s.dim;
    let to = if from == dim::NETHER { dim::OVERWORLD } else { dim::NETHER };
    let p = s.position;
    let scale = if to == dim::NETHER { 0.125 } else { 8.0 };
    let (lo, hi) = crate::world::terrain_gen::y_range(to);
    let ty = ((p[1] - 1.62).floor() as i32).clamp(lo + 2, hi - 6);
    let target = [(p[0] * scale).floor() as i32, ty, (p[2] * scale).floor() as i32];
    let radius = if to == dim::NETHER { 16 } else { 128 };
    let t0 = std::time::Instant::now();
    let (dest, built) = match find_portal(shared, to, target, radius) {
        Some(q) => ([q[0] as f32 + 0.5, q[1] as f32 + 1.62, q[2] as f32 + 0.5], false),
        None => {
            let b = build_portal(sessions, shared, to, target, out);
            ([b[0] as f32 + 1.0, b[1] as f32 + 1.62, b[2] as f32 + 0.5], true)
        }
    };
    eprintln!("ゲート: {} → {} {:?}（{}・{:?}）", dim::name(from), dim::name(to), dest, if built { "建てた" } else { "見つけた" }, t0.elapsed());
    let s = sessions.get_mut(&id).unwrap();
    s.portal_wait_exit = true;
    s.change_dimension(shared, to, dest, false);
}

/// エンドポータルで、エンドへ（エンドからは地上の出現地点へ）。
pub fn travel_end(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, out: &mut Outbox) {
    let Some(s) = sessions.get(&id) else { return };
    if s.dim == dim::END {
        let spawn = super::world_state::spawn_point(shared.spawn, &shared.ws, Some(&s.extra));
        let s = sessions.get_mut(&id).unwrap();
        s.portal_wait_exit = true;
        s.change_dimension(shared, dim::OVERWORLD, spawn, false);
        return;
    }
    end_platform(sessions, shared, out);
    let s = sessions.get_mut(&id).unwrap();
    s.portal_wait_exit = true;
    s.change_dimension(shared, dim::END, [100.5, 49.0 + 1.62, 0.5], false);
}

/// エンドゲートウェイ: 中央の島のまわり（半径 300 より内）からは同じ向きの 1024 ブロック先の外の島へ、外からは中央の島の端へ。
/// 外の島の地形はまだ作らないので、着く所にエンドストーンの足場（半径 5）と帰りのゲートウェイを置く。
pub fn travel_gateway(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, out: &mut Outbox) {
    let Some(s) = sessions.get(&id) else { return };
    let p = s.position;
    let r = (p[0] * p[0] + p[2] * p[2]).sqrt().max(1.0);
    let (dx, dz) = (p[0] / r, p[2] / r);
    let dest = if r < 300.0 {
        let (ox, oz) = ((dx * 1024.0).floor() as i32, (dz * 1024.0).floor() as i32);
        let Some(stone) = shared.blocks.default_of("minecraft:end_stone").map(|b| b.network_hash) else { return };
        let mut list = vec![];
        for x in -5..=5 {
            for z in -5..=5 {
                if x * x + z * z <= 26 {
                    list.push(([ox + x, 60, oz + z], stone));
                    for y in 61..=63 {
                        list.push(([ox + x, y, oz + z], shared.air));
                    }
                }
            }
        }
        put_blocks(sessions, shared, dim::END, &list, out);
        super::mobs::dragon::put_gateway(sessions, shared, [ox, 62, oz], out);
        // ゲートウェイの 3 ブロック手前（中央の島の側）に立つ
        [(ox - (dx * 3.0).round() as i32) as f32 + 0.5, 61.0 + 1.62, (oz - (dz * 3.0).round() as i32) as f32 + 0.5]
    } else {
        let _d = dim::enter(dim::END);
        let (x, z) = ((dx * 70.0).floor() as i32, (dz * 70.0).floor() as i32);
        let top = shared.world().and_then(|w| w.top_y(x, z, &shared.blocks, shared.air, shared.fallback_block)).unwrap_or(60);
        [x as f32 + 0.5, top as f32 + 1.0 + 1.62, z as f32 + 0.5]
    };
    eprintln!("エンドゲートウェイ: {:?} → {:?}", p, dest);
    let s = sessions.get_mut(&id).unwrap();
    s.portal_wait_exit = true;
    s.teleport(dest);
}

/// エンドの出る所の足場（黒曜石 5×5 を y 48 に、上 3 段は空気。毎回作り直す）。
pub fn end_platform(sessions: &HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox) {
    let Some(obs) = shared.blocks.default_of("minecraft:obsidian").map(|b| b.network_hash) else { return };
    let mut list = vec![];
    for x in 98..=102 {
        for z in -2..=2 {
            list.push(([x, 48, z], obs));
            for y in 49..=51 {
                list.push(([x, y, z], shared.air));
            }
        }
    }
    put_blocks(sessions, shared, dim::END, &list, out);
}

/// その次元にブロックを置き、そのチャンクを持っている人へ知らせる。
pub fn put_blocks(sessions: &HashMap<ConnId, Session>, shared: &Shared, d: i32, list: &[([i32; 3], u32)], out: &mut Outbox) {
    let _dim = dim::enter(d);
    let Some(w) = shared.world() else { return };
    w.set_blocks(list, &shared.blocks, shared.air, shared.fallback_block);
    for &(p, _) in list {
        let now = w.block_at(p, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
        let pkt = pk::update_block(p, now);
        for (&cid, s) in sessions.iter() {
            if s.state == State::InGame && s.wants_chunk(p[0] >> 4, p[2] >> 4) {
                out.push(cid, pkt.clone());
            }
        }
    }
}

/// 近くのネザーゲート（いちばん近いものの、いちばん下のブロックの位置）。
/// チャンクの palette にゲートがあるものだけ中を読む（軽い）。
pub fn find_portal(shared: &Shared, d: i32, c: [i32; 3], r: i32) -> Option<[i32; 3]> {
    let w = shared.world_in(d)?;
    let set: HashSet<u32> = shared.blocks.states.iter().filter(|b| b.name == "minecraft:portal").map(|b| b.network_hash).collect();
    let (lo, hi) = crate::world::terrain_gen::y_range(d);
    let sy = (hi - lo) as usize;
    let mut best: Option<(i64, [i32; 3])> = None;
    for cx in (c[0] - r) >> 4..=(c[0] + r) >> 4 {
        for cz in (c[2] - r) >> 4..=(c[2] + r) >> 4 {
            if !w.chunk_has_any(cx, cz, &set, &shared.blocks, shared.fallback_block) {
                continue;
            }
            let min = [cx * 16, lo, cz * 16];
            let v = w.read_box(min, [cx * 16 + 15, hi - 1, cz * 16 + 15], &shared.blocks, shared.air, shared.fallback_block);
            for x in 0..16usize {
                for z in 0..16usize {
                    let col = &v[(x * 16 + z) * sy..(x * 16 + z + 1) * sy];
                    for y in 0..sy {
                        // ゲートのいちばん下だけ
                        if !set.contains(&col[y]) || (y > 0 && set.contains(&col[y - 1])) {
                            continue;
                        }
                        let q = [min[0] + x as i32, lo + y as i32, min[2] + z as i32];
                        if (q[0] - c[0]).abs() > r || (q[2] - c[2]).abs() > r {
                            continue;
                        }
                        let dd = (0..3).map(|i| ((q[i] - c[i]) as i64).pow(2)).sum::<i64>();
                        if best.is_none_or(|b| dd < b.0) {
                            best = Some((dd, q));
                        }
                    }
                }
            }
        }
    }
    best.map(|b| b.1)
}

/// ゲートを建てる（x の向き、外 4×5・中 2×3）。中の左下の位置（足もと）を返す。
/// 置き場所は行き先のまわり 10 ブロックで「下が固く、枠の分（4 幅 × 4 段）が空いている」所を、高さの近い順に探す。
/// 無ければ行き先の高さ（ネザーは 34〜100）にくり抜いて、両側に黒曜石の足場を付ける。
pub fn build_portal(sessions: &HashMap<ConnId, Session>, shared: &Shared, d: i32, t: [i32; 3], out: &mut Outbox) -> [i32; 3] {
    let (lo, hi) = crate::world::terrain_gen::y_range(d);
    let Some(w) = shared.world_in(d) else { return t };
    let air = shared.air;
    let liquid = |b: u32| shared.blocks.by_hash(b).is_some_and(|x| x.name.contains("water") || x.name.contains("lava"));
    let solid = |b: u32| b != air && !liquid(b) && !shared.tables.boxes(b, air).is_empty();
    const R: i32 = 10;
    let min = [t[0] - R - 1, lo, t[2] - R];
    let max = [t[0] + R + 2, hi - 1, t[2] + R];
    let (sz, sy) = ((max[2] - min[2] + 1) as usize, (hi - lo) as usize);
    let v = w.read_box(min, max, &shared.blocks, air, shared.fallback_block);
    let at = |x: i32, y: i32, z: i32| -> u32 {
        if y < lo || y >= hi {
            return air;
        }
        v[(((x - min[0]) as usize) * sz + (z - min[2]) as usize) * sy + (y - lo) as usize]
    };
    let mut spot: Option<(i32, [i32; 3])> = None;
    for x0 in t[0] - R..=t[0] + R {
        for z in t[2] - R..=t[2] + R {
            for y in (lo + 2)..(hi - 5) {
                // 足もと 4 幅が固く、その上 4 段が空気
                let ok = (x0 - 1..=x0 + 2).all(|x| solid(at(x, y - 1, z)) && (y..=y + 3).all(|yy| at(x, yy, z) == air));
                if !ok {
                    continue;
                }
                // 目標にいちばん近い所（距離の 2 乗。Java・Bedrock と同じ）。前は高さのずれを 4 倍にして横 10 ブロックまで離しており、
                // ネザー側のゲートが目標から横に離れて建ち、帰りの ×8 で元と別のゲートが「いちばん近い」になった（12/16 運営「行きと帰りで違うゲートが出る」）
                let score = (y - t[1]).pow(2) + (x0 + 1 - t[0]).pow(2) + (z - t[2]).pow(2);
                if spot.is_none_or(|s| score < s.0) {
                    spot = Some((score, [x0, y, z]));
                }
            }
        }
    }
    let carve = spot.is_none();
    let [x0, y, z] = match spot {
        Some((_, p)) => p,
        None => {
            let y = if d == dim::NETHER {
                t[1].clamp(34, 100)
            } else {
                w.top_y(t[0], t[2], &shared.blocks, air, shared.fallback_block).map(|y| y + 1).unwrap_or(t[1]).clamp(lo + 2, hi - 6)
            };
            [t[0], y, t[2]]
        }
    };
    let h = |n: &str| shared.blocks.default_of(n).map(|b| b.network_hash).unwrap_or(air);
    let obs = h("minecraft:obsidian");
    let portal = super::blocks::state::of(&shared.blocks, "minecraft:portal", &[("portal_axis", super::blocks::state::V::S("x"))]).unwrap_or(air);
    let mut m: HashMap<[i32; 3], u32> = HashMap::new();
    if carve {
        // くり抜き（両側 1 列も）と、両側の足場
        for x in x0 - 1..=x0 + 2 {
            for dz in [-1, 0, 1] {
                for yy in y..=y + 3 {
                    m.insert([x, yy, z + dz], air);
                }
                if dz != 0 && !solid(at(x, y - 1, z + dz)) {
                    m.insert([x, y - 1, z + dz], obs);
                }
            }
        }
    }
    for yy in y - 1..=y + 3 {
        m.insert([x0 - 1, yy, z], obs);
        m.insert([x0 + 2, yy, z], obs);
    }
    for x in x0..=x0 + 1 {
        m.insert([x, y - 1, z], obs);
        m.insert([x, y + 3, z], obs);
        for yy in y..=y + 2 {
            m.insert([x, yy, z], portal);
        }
    }
    let list: Vec<([i32; 3], u32)> = m.into_iter().collect();
    put_blocks(sessions, shared, d, &list, out);
    [x0, y, z]
}

/// エンドポータルの枠（12 個、5×5 の角なし）が、目を入れて全部そろったら、中の 3×3 をエンドポータルにする。
/// p は今目を入れた枠。そろった枠の中の 3×3 の位置を返す。
pub fn end_ring(get: &mut dyn FnMut([i32; 3]) -> (bool, bool), p: [i32; 3]) -> Option<Vec<[i32; 3]>> {
    // 中心から見た 12 個の位置
    let mut ring = vec![];
    for k in -1..=1 {
        ring.push([k, -2]);
        ring.push([k, 2]);
        ring.push([-2, k]);
        ring.push([2, k]);
    }
    for o in &ring {
        let c = [p[0] - o[0], p[1], p[2] - o[1]];
        // (枠か, 目が入っているか)
        if ring.iter().all(|q| get([c[0] + q[0], c[1], c[2] + q[1]]) == (true, true)) {
            let mut v = vec![];
            for dx in -1..=1 {
                for dz in -1..=1 {
                    v.push([c[0] + dx, c[1], c[2] + dz]);
                }
            }
            return Some(v);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ring_detects_full_frame() {
        let c = [10, 40, -3];
        let mut frames: HashSet<[i32; 3]> = HashSet::new();
        for k in -1..=1 {
            frames.insert([c[0] + k, 40, c[2] - 2]);
            frames.insert([c[0] + k, 40, c[2] + 2]);
            frames.insert([c[0] - 2, 40, c[2] + k]);
            frames.insert([c[0] + 2, 40, c[2] + k]);
        }
        let mut get = |q: [i32; 3]| (frames.contains(&q), frames.contains(&q));
        let inside = end_ring(&mut get, [c[0] + 2, 40, c[2]]).unwrap();
        assert_eq!(inside.len(), 9);
        assert!(inside.contains(&c));
        frames.remove(&[c[0] - 2, 40, c[2] + 1]);
        let mut get = |q: [i32; 3]| (frames.contains(&q), frames.contains(&q));
        assert!(end_ring(&mut get, [c[0] + 2, 40, c[2]]).is_none());
    }
}
