//! 落ちている物（アイテムのエンティティ）。落ちる・止まる・拾われる・消える。
//! 数値は dragonfly の entity/item.go（重力 0.04・空気抵抗 0.02・拾えるまで 0.5 秒/捨てた物は 2 秒・5 分で消える）。

use super::items::{Stack, Tables};
use super::players::Outbox;
use super::session::{Session, Shared, State};
use crate::nethernet::server::ConnId;
use crate::proto::io::Writer;
use crate::proto::packets::{self as pk, packet};
use std::collections::HashMap;

pub struct ItemEntity {
    pub rid: u64,
    pub pos: [f32; 3],
    pub vel: [f32; 3],
    pub stack: Stack,
    pub pickup_delay: u32,
    pub age: u32,
    pub on_ground: bool,
    /// 最後にいた水のマス（新しい水のマスに入ったら、慣性を捨てて水の流れだけで動く。12/16 運営「新しい水に入ると慣性が無視されるように」）
    water_cell: Option<[i32; 3]>,
    sent_pos: [f32; 3],
    /// 次元（src/game/dim.rs）
    pub dim: i32,
    /// 体力（爆発で減り、0 で消える。BDS と同じ 5）
    pub health: f32,
}

#[derive(Default)]
pub struct Entities {
    pub items: HashMap<u64, ItemEntity>,
    /// 経験値のオーブ（xp.rs）
    pub orbs: super::xp::Orbs,
    /// モブ（mobs/）
    pub mobs: super::mobs::Mobs,
    /// 落ちている物をまとめる間隔の数え
    merge_tick: u32,
}

impl ItemEntity {
    /// サーバーが位置を変えた（ピストンで押された）: 全員へ送る
    pub fn resend(&mut self, sessions: &HashMap<ConnId, Session>, out: &mut Outbox) {
        self.sent_pos = self.pos;
        broadcast(sessions, out, &move_actor_absolute(self.rid, self.pos, self.on_ground));
    }
}

fn write_item_metadata(w: &mut Writer) {
    // flags（重力 49）・幅と高さ 0.25
    let ty = |w: &mut Writer, key: u32, t: u32| {
        w.varu32(key).varu32(t).u8(t as u8);
    };
    w.varu32(3);
    ty(w, 0, 7);
    w.vari64(1 << 49);
    ty(w, 53, 3);
    w.f32(0.25);
    ty(w, 54, 3);
    w.f32(0.25);
}

pub fn add_item_actor(e: &ItemEntity, t: &Tables) -> Vec<u8> {
    packet(15, |w| {
        w.vari64(e.rid as i64).varu64(e.rid);
        super::inventory::write_instance(w, &Some(e.stack.clone()), t);
        w.vec3(e.pos).vec3(e.vel);
        write_item_metadata(w);
        w.bool(false);
    })
}

/// 落ちている物の箱の半分の高さ（0.25 角）。位置は箱の真ん中（BDS 1.26.66 は床の上 0.125 に置く）
pub const ITEM_HALF: f32 = 0.125;

/// 拾える所か（足の位置から）。プレイヤーの箱（幅 0.6・高さ 1.8）を横 1・縦 0.5 広げた箱に物の箱が触れる。
/// BDS 1.26.66 で測った: 横は 1.422 で拾い 1.45 で拾わない、上は 2.412 で拾った、下 -0.875 は拾わない。
pub fn in_reach(item: [f32; 3], feet: [f32; 3]) -> bool {
    const H: f32 = 0.3 + 1.0 + ITEM_HALF;
    let dy = item[1] - feet[1];
    (item[0] - feet[0]).abs() <= H && (item[2] - feet[2]).abs() <= H && (-0.5 - ITEM_HALF..=1.8 + 0.5 + ITEM_HALF).contains(&dy)
}

pub fn take_item_actor(item: u64, taker: u64) -> Vec<u8> {
    packet(17, |w| {
        w.varu64(item).varu64(taker);
    })
}

fn move_actor_absolute(rid: u64, pos: [f32; 3], on_ground: bool) -> Vec<u8> {
    packet(18, |w| {
        w.varu64(rid).u8(if on_ground { 1 } else { 0 }).vec3(pos).u8(0).u8(0).u8(0);
    })
}

/// 今の次元（src/game/dim.rs）にいる人へ
fn broadcast(sessions: &HashMap<ConnId, Session>, out: &mut Outbox, p: &[u8]) {
    out.broadcast(sessions, p, None);
}

impl Entities {
    /// 物を出す（pickup_delay は tick）。pos は物の真ん中（底から ITEM_HALF 上。BDS と同じ）。
    pub fn spawn_item(&mut self, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, stack: Stack, pos: [f32; 3], vel: [f32; 3], pickup_delay: u32) {
        if stack.is_empty() {
            return;
        }
        let rid = shared.next_entity_id();
        let mut s = stack;
        s.stack_id = 0;
        let e = ItemEntity { rid, pos, vel, stack: s, pickup_delay, age: 0, on_ground: false, water_cell: None, sent_pos: pos, dim: super::dim::current(), health: 5.0 };
        broadcast(sessions, out, &add_item_actor(&e, &shared.tables));
        self.items.insert(rid, e);
    }

    /// 入ってきた人に、その人の次元（今の次元）にある物を見せる。
    pub fn show_all(&self, shared: &Shared, id: ConnId, out: &mut Outbox) {
        let d = super::dim::current();
        for e in self.items.values().filter(|e| e.dim == d) {
            out.push(id, add_item_actor(e, &shared.tables));
        }
        self.orbs.show_all(id, d, out);
    }

    /// 次元を変えた人へ: 前の次元の物を消し、新しい次元の物を見せる（モブは mobs の見える範囲の処理が入れ替える）。
    pub fn dim_changed(&self, shared: &Shared, id: ConnId, old: i32, new: i32, out: &mut Outbox) {
        for e in self.items.values().filter(|e| e.dim == old) {
            out.push(id, pk::remove_actor(e.rid as i64));
        }
        self.orbs.hide_all(id, old, out);
        for e in self.items.values().filter(|e| e.dim == new) {
            out.push(id, add_item_actor(e, &shared.tables));
        }
        self.orbs.show_all(id, new, out);
    }

    /// 1 tick 進める。
    pub fn tick(&mut self, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox) {
        let mut gone = vec![];
        for e in self.items.values_mut() {
            // 物の次元で動かす（src/game/dim.rs）
            let _dim = super::dim::enter(e.dim);
            let world = shared.world();
            e.age += 1;
            if e.pickup_delay > 0 {
                e.pickup_delay -= 1;
            }
            if e.age > 6000 {
                gone.push(e.rid);
                continue;
            }
            // 水（流れに押される・浮く。src/game/fluid_push.rs）
            let wet = world.and_then(|w| {
                // 2 層目の水（ボタンなどに水を含ませた水源）も水として見る（fluid_push::merge）
                let mut get = |q: [i32; 3]| super::fluid_push::merge(shared, w.layers_at(q, &shared.blocks, shared.air, shared.fallback_block).unwrap_or((shared.air, shared.air)));
                super::fluid_push::touching(shared, &mut get, e.pos, ITEM_HALF, e.pos[1] - ITEM_HALF, 2.0 * ITEM_HALF)
                    .then(|| super::fluid_push::push(shared, &mut get, e.pos, ITEM_HALF, e.pos[1] - ITEM_HALF, 2.0 * ITEM_HALF))
            });
            // ブロックに埋まった物は一番近い空きへ押し出す（Java ItemEntity.moveTowardsClosestSpace と同じ: 西東北南上の
            // 隣が丸ごとのブロックでない向きのうち、面までいちばん近い方へ 0.1〜0.3。下へは出さない）。
            // 前は埋まったまま止まり、満タンの巣をディスペンサーで刈ったハニカムが巣の中に残っていた（12/14 運営報告）
            if let Some(w) = world {
                let mut get = |q: [i32; 3]| w.block_at(q, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
                if super::fluid_push::box_hits(shared, &mut get, e.pos, ITEM_HALF, e.pos[1] - ITEM_HALF, 2.0 * ITEM_HALF) {
                    let f = 0.1 + ((e.rid.wrapping_mul(2654435761) >> 8) % 1000) as f32 / 1000.0 * 0.2;
                    // 真ん中が空いていて端だけ掛かっている物は、いちばん近い横の境目まで寄せるだけ（BDS 1.26.70.3: 落ちた物の隣に
                    // 石を置くと 0.04 だけ横へずれて止まる。飛ばさない）
                    if let Some(q) = edge_shift(shared, &mut get, e.pos) {
                        e.pos = q;
                    } else if let Some((axis, sign)) = closest_space(shared, &mut get, e.pos) {
                        // 出口（隣のマスに箱がちょうど出る位置 + 0.125）までの残りの 1/4 ずつ（BDS 1.26.70.3: 囲いの中で埋めた物は
                        // 上へ 0.27・0.21・0.16・0.12… と 3/4 ずつ減って上に乗り、跳ねない）
                        let b = (e.pos[axis] - sign * ITEM_HALF).floor(); // 抜け出そうとしているマス（後ろの端のマス）
                        let exit = if sign > 0.0 { b + 1.0 + ITEM_HALF + 0.125 } else { b - ITEM_HALF - 0.125 };
                        let step = ((exit - e.pos[axis]) * 0.25).abs().max(f * 0.2);
                        e.vel = [e.vel[0] * 0.75, e.vel[1] * 0.75, e.vel[2] * 0.75];
                        e.vel[axis] = sign * step + if axis == 1 { 0.04 } else { 0.0 };
                        e.on_ground = false;
                    }
                }
            }
            // 止まっている物も、足元の箱が無くなったら落ちる（乗っていたブロックを壊した・ピストンで動いた・水が引いた）。
            // 前は止まった物は物理を眠らせたままで、足元が消えても空中に止まっていた（12/14 20:10 運営報告）。
            // 読めないチャンク（None）は支えありとみなす（境目で落とさない）
            if e.on_ground {
                if let Some(w) = world {
                    if !supported(shared, w, e.pos) {
                        e.on_ground = false;
                    }
                }
            }
            if !e.on_ground || e.vel.iter().any(|v| v.abs() > 1e-3) || wet.is_some_and(|(d, f)| d > 0.0 && f != [0.0; 3] || d > super::fluid_push::FLOAT_DEPTH) {
                match wet {
                    Some((depth, f)) if depth > 0.0 => {
                        // 新しい水のマスに入ったら、前の水で付いた横の速さ（押す力・慣性）を捨てる（そのマスの水の流れだけで動く。流れが 0 のマスでは捨てず維持する。12/16 運営）
                        let cell = [e.pos[0].floor() as i32, e.pos[1].floor() as i32, e.pos[2].floor() as i32];
                        if e.water_cell != Some(cell) {
                            if e.water_cell.is_some() && f != [0.0; 3] {
                                e.vel[0] = 0.0;
                                e.vel[2] = 0.0;
                            }
                            e.water_cell = Some(cell);
                        }
                        super::fluid_push::item_in_water(&mut e.vel, depth, f)
                    }
                    _ => {
                        e.water_cell = None;
                        e.vel[1] -= 0.04
                    }
                }
                let mut np = [e.pos[0] + e.vel[0], e.pos[1] + e.vel[1], e.pos[2] + e.vel[2]];
                // 横の当たり判定（壁を抜けない。前は見ておらず、水路の終わりの壁を抜けていた）
                if let Some(w) = world {
                    let mut get = |q: [i32; 3]| w.block_at(q, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
                    let bottom = e.pos[1] - ITEM_HALF;
                    // もう埋まっている物（ピストンなど）は止めない
                    let stuck = super::fluid_push::box_hits(shared, &mut get, e.pos, ITEM_HALF, bottom, 2.0 * ITEM_HALF);
                    if !stuck && super::fluid_push::box_hits(shared, &mut get, [np[0], e.pos[1], e.pos[2]], ITEM_HALF, bottom, 2.0 * ITEM_HALF) {
                        np[0] = e.pos[0];
                        e.vel[0] = 0.0;
                    }
                    if !stuck && super::fluid_push::box_hits(shared, &mut get, [np[0], e.pos[1], np[2]], ITEM_HALF, bottom, 2.0 * ITEM_HALF) {
                        np[2] = e.pos[2];
                        e.vel[2] = 0.0;
                    }
                }
                // 下の当たり判定（足元のブロックの箱の上面）。位置は物の真ん中（底 + ITEM_HALF。BDS と同じ）
                e.on_ground = false;
                if let Some(w) = world {
                    // 物の足元の四角（±ITEM_HALF）に掛かる箱だけを見る。前は真ん中の列のブロックの一番高い箱を見ていて、
                    // フェンスの柱の横（柱に当たっていない所）で 1.5 の高さの空中に止まり、柱に半分掛かった物は柱を抜けていた（12/14）
                    let e2 = 0.001;
                    let (lo, hi) = ([np[0] - ITEM_HALF + e2, np[2] - ITEM_HALF + e2], [np[0] + ITEM_HALF - e2, np[2] + ITEM_HALF - e2]);
                    let (bot, old_bot) = (np[1] - ITEM_HALF, e.pos[1] - ITEM_HALF);
                    let mut land: Option<f32> = None;
                    // 前の底のマスから今の底の 1 つ下まで見る。速く落ちると 1 tick で薄い箱（雪 1 層・カーペット・感圧板・コンポスターの底）の
                    // マスを飛び越え、その下のブロックで止まっていた（12/17 KDS で測った。BDS はカーペット 0.0625・雪 0.125 で止まる）
                    for by in ((bot.floor() as i32 - 1)..=(old_bot.floor() as i32).max(bot.floor() as i32)).rev() {
                        for bx in lo[0].floor() as i32..=hi[0].floor() as i32 {
                            for bz in lo[1].floor() as i32..=hi[1].floor() as i32 {
                                let h = w.block_at([bx, by, bz], &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
                                for b in shared.tables.boxes(h, shared.air) {
                                    let (x0, x1, z0, z1) = (bx as f32 + b[0], bx as f32 + b[3], bz as f32 + b[2], bz as f32 + b[5]);
                                    if !(lo[0] < x1 && hi[0] > x0 && lo[1] < z1 && hi[1] > z0) {
                                        continue;
                                    }
                                    let top = by as f32 + b[4];
                                    // 前から見ていた 2 マスは今までどおり 0.6 の余裕。飛び越えたマスは、前の tick に上面より上にいたときだけ
                                    let tol = if by >= bot.floor() as i32 - 1 && by <= bot.floor() as i32 { 0.6 } else { 0.001 };
                                    if e.vel[1] <= 0.0 && bot < top && old_bot >= top - tol && land.is_none_or(|l| top > l) {
                                        land = Some(top);
                                    }
                                }
                            }
                        }
                    }
                    if let Some(top) = land {
                        np[1] = top + ITEM_HALF;
                        e.vel[1] = 0.0;
                        e.on_ground = true;
                    }
                }
                if np[1] < -128.0 {
                    gone.push(e.rid);
                    continue;
                }
                e.pos = np;
                // 地面の摩擦（氷の上は滑る。BDS の氷の水路で確かめた）
                let f = if e.on_ground {
                    let under = world
                        .and_then(|w| w.block_at([e.pos[0].floor() as i32, (e.pos[1] - ITEM_HALF - 0.01).floor() as i32, e.pos[2].floor() as i32], &shared.blocks, shared.air, shared.fallback_block))
                        .map(|r| super::fluid_push::slipperiness(super::blocks::state::short(&shared.blocks, r)))
                        .unwrap_or(0.6);
                    under * 0.98
                } else {
                    0.98
                };
                e.vel[0] *= f;
                e.vel[2] *= f;
                e.vel[1] *= 0.98;
                if e.on_ground && e.vel[0].abs() < 0.003 && e.vel[2].abs() < 0.003 {
                    e.vel = [0.0; 3];
                }
                let moved: f32 = (0..3).map(|i| (e.pos[i] - e.sent_pos[i]).powi(2)).sum();
                if moved > 0.0025 || (e.on_ground && moved > 0.0) {
                    e.sent_pos = e.pos;
                    broadcast(sessions, out, &move_actor_absolute(e.rid, e.pos, e.on_ground));
                }
            }
        }
        // 火・魂の火・溶岩・サボテンで燃える/壊れる（12/12 資源4: 画面では消えるのにサーバーに残っていた）。
        // 火とサボテンは 1 tick に 1 減る（体力 5）・溶岩はすぐ消える。ネザライトの物は火と溶岩で燃えない。マグマブロックでは消えない
        if let Some(w) = shared.world() {
            for e in self.items.values_mut() {
                if gone.contains(&e.rid) {
                    continue;
                }
                let _dim = super::dim::enter(e.dim);
                let bot = e.pos[1] - ITEM_HALF;
                let mut hit: Option<&str> = None;
                for y in [bot + 0.01, e.pos[1]] {
                    let q = [e.pos[0].floor() as i32, y.floor() as i32, e.pos[2].floor() as i32];
                    let r = w.block_at(q, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
                    match shared.blocks.by_hash(r).map(|b| b.name.as_str()) {
                        Some("minecraft:lava" | "minecraft:flowing_lava") => hit = Some("lava"),
                        Some("minecraft:fire" | "minecraft:soul_fire") if hit.is_none() => hit = Some("fire"),
                        _ => {}
                    }
                }
                // サボテンは横に触れても（当たり判定がブロックより 1/16 小さい）
                if hit.is_none() {
                    'c: for dx in [-0.13f32, 0.0, 0.13] {
                        for dz in [-0.13f32, 0.0, 0.13] {
                            let q = [(e.pos[0] + dx).floor() as i32, (bot + 0.01).floor() as i32, (e.pos[2] + dz).floor() as i32];
                            let r = w.block_at(q, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
                            if shared.blocks.by_hash(r).is_some_and(|b| b.name == "minecraft:cactus") {
                                hit = Some("cactus");
                                break 'c;
                            }
                        }
                    }
                }
                let Some(h) = hit else { continue };
                let name = shared.tables.name(e.stack.id);
                if h != "cactus" && (name.contains("netherite") || name == "minecraft:ancient_debris") {
                    continue;
                }
                e.health -= if h == "lava" { 100.0 } else { 1.0 };
                if e.health <= 0.0 {
                    gone.push(e.rid);
                }
            }
        }
        // 近くの同じ物を 1 つにまとめる（バニラと同じ。無いと爆発のあと落ちた物が何千個にもなり、
        // 動きの知らせでクライアントが重くなっていた。12/7 実機）
        self.merge_tick = self.merge_tick.wrapping_add(1);
        if self.merge_tick % 10 == 0 && self.items.len() > 1 {
            self.merge_items(shared, sessions, out, &mut gone);
        }
        // スクリプトの beforeEvents.entityItemPickup（購読しているときだけ。止められた組は今回は拾わない）
        let mut blocked: Vec<(ConnId, u64)> = vec![];
        if crate::script::events::wants(crate::script::events::k::PICKUP_B) {
            let mut cand: Vec<(ConnId, u64, serde_json::Value)> = vec![];
            for (&cid, s) in sessions.iter() {
                if s.state != State::InGame || s.game_mode == 6 || s.health <= 0.0 {
                    continue;
                }
                let feet = [s.position[0], s.position[1] - 1.62, s.position[2]];
                for e in self.items.values() {
                    if e.pickup_delay > 0 || gone.contains(&e.rid) || e.dim != s.dim {
                        continue;
                    }
                    if !in_reach(e.pos, feet) {
                        continue;
                    }
                    cand.push((cid, e.rid, crate::script::events::pdesc(s)));
                }
            }
            for (cid, rid, who) in cand {
                let item = serde_json::json!({ "id": rid.to_string(), "p": 0, "t": "minecraft:item", "l": self.items[&rid].pos, "d": self.items[&rid].dim });
                if crate::script::events::pickup_before(who, item) {
                    blocked.push((cid, rid));
                }
            }
        }
        let pick_ev = crate::script::events::wants(crate::script::events::k::PICKUP);
        // 拾う
        for (&cid, s) in sessions.iter_mut() {
            if s.state != State::InGame || s.game_mode == 6 || s.health <= 0.0 {
                continue;
            }
            let feet = [s.position[0], s.position[1] - 1.62, s.position[2]];
            for e in self.items.values_mut() {
                if e.pickup_delay > 0 || gone.contains(&e.rid) || e.dim != s.dim || blocked.contains(&(cid, e.rid)) {
                    continue;
                }
                let _dim = super::dim::enter(e.dim);
                if !in_reach(e.pos, feet) {
                    continue;
                }
                let before = e.stack.count;
                let (rest, touched) = s.inv.add(e.stack.clone(), &shared.tables);
                if touched.is_empty() {
                    continue;
                }
                for slot in touched {
                    let p = super::inventory::inventory_slot(0, slot as u32, &s.inv.main[slot], &shared.tables);
                    out.push(cid, p);
                }
                if pick_ev {
                    let mut got = e.stack.clone();
                    got.count = before - rest.as_ref().map(|r| r.count).unwrap_or(0);
                    if got.count > 0 {
                        crate::script::events::picked_up(s, shared, &got);
                    }
                }
                // 拾う動き（全員に見せる。借用の都合であとで送る）
                out.broadcast_later(take_item_actor(e.rid, s.runtime_id));
                match rest {
                    Some(r) => e.stack = r,
                    None => gone.push(e.rid),
                }
            }
        }
        // 拾う動き（TakeItemActor）は消す（RemoveActor）より先に送る。クライアントは知っている落ちた物にだけ、吸い込まれる動きと
        // ポップ音（クライアントが鳴らす。BDS 1.26.70.3 も音は送らない）を出す。前は消してから送っていて、拾っても音が鳴らなかった（12/14 実機）
        out.flush_broadcasts(sessions);
        for rid in gone {
            if let Some(e) = self.items.remove(&rid) {
                let _dim = super::dim::enter(e.dim);
                broadcast(sessions, out, &pk::remove_actor(rid as i64));
            }
        }
        self.orbs.tick(shared, sessions, out);
        super::mobs::tick(self, shared, sessions, out);
    }
}


// ---- 本体の入れ替え（落ちている物と経験値のオーブを次の本体へ渡す） ----

impl Entities {
    /// 今いるエンティティの番号（入れ替える前に、クライアントから消すため）。
    /// 近くの同じ物をまとめる: 横 0.5・縦 0.5 以内、同じ種類、合わせて最大数以内。数の多い方へ寄せ、
    /// 少ない方は消す（RemoveActor）。残った方の数は ActorEvent 69（UpdateStackSize）で知らせる。
    fn merge_items(&mut self, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, gone: &mut Vec<u64>) {
        let mut cells: HashMap<(i32, i32, i32, i32), Vec<u64>> = HashMap::new();
        let mut ids: Vec<u64> = self.items.keys().copied().filter(|r| !gone.contains(r)).collect();
        ids.sort_unstable();
        for &rid in &ids {
            let e = &self.items[&rid];
            cells.entry((e.dim, e.pos[0].floor() as i32, e.pos[1].floor() as i32, e.pos[2].floor() as i32)).or_default().push(rid);
        }
        let mut dead: std::collections::HashSet<u64> = std::collections::HashSet::new();
        for &rid in &ids {
            if dead.contains(&rid) {
                continue;
            }
            let (dim, p) = { let e = &self.items[&rid]; (e.dim, e.pos) };
            let c = [p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32];
            for dx in -1..=1 {
                for dy in -1..=1 {
                    for dz in -1..=1 {
                        let Some(list) = cells.get(&(dim, c[0] + dx, c[1] + dy, c[2] + dz)) else { continue };
                        for &other in list {
                            if other == rid || dead.contains(&other) || dead.contains(&rid) {
                                continue;
                            }
                            let (a, b) = (&self.items[&rid], &self.items[&other]);
                            if (a.pos[0] - b.pos[0]).abs() > 0.5 || (a.pos[1] - b.pos[1]).abs() > 0.5 || (a.pos[2] - b.pos[2]).abs() > 0.5 || !a.stack.same_kind(&b.stack) {
                                continue;
                            }
                            let max = shared.tables.info(a.stack.id).map(|i| i.max_count).unwrap_or(64) as u32;
                            let total = a.stack.count as u32 + b.stack.count as u32;
                            if total > max || a.stack.count as u32 >= max || b.stack.count as u32 >= max {
                                continue;
                            }
                            // 数の多い方（同じなら番号の若い方）へ寄せる
                            let (keep, drop) = if b.stack.count > a.stack.count { (other, rid) } else { (rid, other) };
                            let (d_age, d_delay) = { let d = &self.items[&drop]; (d.age, d.pickup_delay) };
                            let k = self.items.get_mut(&keep).unwrap();
                            k.stack.count = total as _;
                            k.age = k.age.min(d_age);
                            k.pickup_delay = k.pickup_delay.max(d_delay);
                            let _dim = super::dim::enter(k.dim);
                            broadcast(sessions, out, &crate::proto::packets::actor_event(keep, 69, total as i32));
                            dead.insert(drop);
                        }
                    }
                }
            }
        }
        for rid in dead {
            if let Some(e) = self.items.remove(&rid) {
                let _dim = super::dim::enter(e.dim);
                broadcast(sessions, out, &crate::proto::packets::remove_actor(rid as i64));
            }
        }
    }

    pub fn all_ids(&self) -> Vec<u64> {
        // モブ・飛んでいる物も（入れ替えのあと次の本体は別の番号で出し直すので、消さないと前の姿が画面に残る。12/7 実機）
        let m = &self.mobs;
        self.items.keys().chain(self.orbs.list.keys()).chain(m.list.keys()).chain(m.arrows.keys()).chain(m.thrown.keys()).chain(m.hooks.keys()).chain(m.rockets.keys()).chain(m.tnt.keys()).chain(m.clouds.keys()).copied().collect()
    }

    /// ファイルへ書く（LittleEndian NBT。Entities: [{Kind, Pos, Motion, Item | Value, Age}]）。
    pub fn handoff_save(&self, path: &std::path::Path, shared: &Shared) -> std::io::Result<usize> {
        use crate::proto::nbt::{Compound, Value};
        let f3 = |v: [f32; 3]| Value::List(5, v.iter().map(|x| Value::Float(*x)).collect());
        let mut list = vec![];
        for e in self.items.values() {
            let mut c = Compound::new();
            c.insert("Kind", Value::String("item".into()));
            c.insert("Pos", f3(e.pos));
            c.insert("Motion", f3(e.vel));
            c.insert("Item", Value::Compound(super::inventory::stack_to_nbt(&e.stack, 0, &shared.tables, &shared.blocks)));
            c.insert("Age", Value::Int(e.age as i32));
            c.insert("PickupDelay", Value::Int(e.pickup_delay as i32));
            c.insert("DimensionId", Value::Int(e.dim));
            list.push(Value::Compound(c));
        }
        for o in self.orbs.list.values() {
            let mut c = Compound::new();
            c.insert("Kind", Value::String("orb".into()));
            c.insert("Pos", f3(o.pos));
            c.insert("Value", Value::Int(o.value));
            c.insert("DimensionId", Value::Int(o.dim));
            list.push(Value::Compound(c));
        }
        let n = list.len();
        let mut root = Compound::new();
        root.insert("Entities", Value::List(10, list));
        crate::config::write_atomic(path, &crate::proto::nbt::to_bytes(crate::proto::nbt::Enc::LittleEndian, &root))?;
        Ok(n)
    }

    /// ファイルから戻す（読んだら消す）。
    pub fn handoff_load(&mut self, path: &std::path::Path, shared: &Shared) -> usize {
        use crate::proto::nbt::Value;
        let Ok(b) = std::fs::read(path) else { return 0 };
        let _ = std::fs::remove_file(path);
        let Ok(root) = crate::proto::nbt::read_compound(&mut crate::proto::io::Reader::new(&b), crate::proto::nbt::Enc::LittleEndian) else { return 0 };
        let f3 = |v: Option<&Value>| -> [f32; 3] {
            match v {
                Some(Value::List(_, l)) if l.len() == 3 => {
                    let g = |i: usize| if let Value::Float(x) = l[i] { x } else { 0.0 };
                    [g(0), g(1), g(2)]
                }
                _ => [0.0; 3],
            }
        };
        let sessions = HashMap::new();
        let mut out = Outbox::new();
        let mut rng = super::items::Rng::new();
        let mut n = 0;
        if let Some(Value::List(_, l)) = root.get("Entities") {
            for v in l {
                let Value::Compound(c) = v else { continue };
                let _dim = super::dim::enter(c.int("DimensionId").unwrap_or(0) as i32);
                match c.get("Kind") {
                    Some(Value::String(k)) if k == "item" => {
                        let Some(Value::Compound(it)) = c.get("Item") else { continue };
                        let Some((_, st)) = super::inventory::stack_from_nbt(it, &shared.tables) else { continue };
                        let delay = c.int("PickupDelay").unwrap_or(0).max(0) as u32;
                        self.spawn_item(shared, &sessions, &mut out, st, f3(c.get("Pos")), f3(c.get("Motion")), delay);
                        if let Some(e) = self.items.values_mut().max_by_key(|e| e.rid) {
                            e.age = c.int("Age").unwrap_or(0).max(0) as u32;
                        }
                        n += 1;
                    }
                    Some(Value::String(k)) if k == "orb" => {
                        self.orbs.spawn(shared, &sessions, &mut out, f3(c.get("Pos")), c.int("Value").unwrap_or(1) as i32, &mut rng);
                        n += 1;
                    }
                    _ => {}
                }
            }
        }
        n
    }
}

/// 埋まった物の出口（Java ItemEntity.moveTowardsClosestSpace）: (軸, 向き)。周りが全部丸ごとのブロックなら上。
fn closest_space(shared: &Shared, get: &mut impl FnMut([i32; 3]) -> u32, pos: [f32; 3]) -> Option<(usize, f32)> {
    let b = [pos[0].floor() as i32, pos[1].floor() as i32, pos[2].floor() as i32];
    let fr = [pos[0] - b[0] as f32, pos[1] - b[1] as f32, pos[2] - b[2] as f32];
    let full = |r: u32| {
        let bx = shared.tables.boxes(r, shared.air);
        bx.len() == 1 && bx[0] == [0.0, 0.0, 0.0, 1.0, 1.0, 1.0]
    };
    let mut best = (1, 1.0f32, f32::MAX);
    for (axis, sign) in [(0usize, -1.0f32), (0, 1.0), (2, -1.0), (2, 1.0), (1, 1.0)] {
        let mut q = b;
        q[axis] += sign as i32;
        if full(get(q)) {
            continue;
        }
        let d = if sign < 0.0 { fr[axis] } else { 1.0 - fr[axis] };
        if d < best.2 {
            best = (axis, sign, d);
        }
    }
    Some((best.0, best.1))
}

/// 真ん中のブロックに当たらず、横の隣に掛かっているだけなら、掛かりが消えるいちばん近い位置（x か z を境目 ± ITEM_HALF へ）。
fn edge_shift(shared: &Shared, get: &mut impl FnMut([i32; 3]) -> u32, pos: [f32; 3]) -> Option<[f32; 3]> {
    let b = [pos[0].floor() as i32, pos[1].floor() as i32, pos[2].floor() as i32];
    let own = get(b);
    let inside = shared.tables.boxes(own, shared.air).iter().any(|x| {
        (0..3).all(|i| pos[i] > b[i] as f32 + x[i] && pos[i] < b[i] as f32 + x[i + 3])
    });
    if inside {
        return None;
    }
    let mut best: Option<([f32; 3], f32)> = None;
    for axis in [0usize, 2] {
        for edge in [b[axis] as f32 + ITEM_HALF, b[axis] as f32 + 1.0 - ITEM_HALF] {
            let mut q = pos;
            q[axis] = edge;
            let d = (edge - pos[axis]).abs();
            if best.is_some_and(|(_, bd)| bd <= d) {
                continue;
            }
            if !super::fluid_push::box_hits(shared, get, q, ITEM_HALF, q[1] - ITEM_HALF, 2.0 * ITEM_HALF) {
                best = Some((q, d));
            }
        }
    }
    best.map(|(q, _)| q)
}

/// 物の足元の四角（±ITEM_HALF）の真下 0.02 以内に箱の上面があるか。読めないブロックは支えありとみなす。
fn supported(shared: &Shared, w: &crate::world::source::KwfWorld, pos: [f32; 3]) -> bool {
    let e2 = 0.001;
    let (lo, hi) = ([pos[0] - ITEM_HALF + e2, pos[2] - ITEM_HALF + e2], [pos[0] + ITEM_HALF - e2, pos[2] + ITEM_HALF - e2]);
    let bot = pos[1] - ITEM_HALF;
    for by in [(bot - 0.02).floor() as i32, (bot + 0.02).floor() as i32] {
        for bx in lo[0].floor() as i32..=hi[0].floor() as i32 {
            for bz in lo[1].floor() as i32..=hi[1].floor() as i32 {
                let Some(h) = w.block_at([bx, by, bz], &shared.blocks, shared.air, shared.fallback_block) else { return true };
                for b in shared.tables.boxes(h, shared.air) {
                    let (x0, x1, z0, z1) = (bx as f32 + b[0], bx as f32 + b[3], bz as f32 + b[2], bz as f32 + b[5]);
                    let top = by as f32 + b[4];
                    if lo[0] < x1 && hi[0] > x0 && lo[1] < z1 && hi[1] > z0 && (top - bot).abs() < 0.02 {
                        return true;
                    }
                }
            }
        }
    }
    false
}
