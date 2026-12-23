//! 落ちるブロック（minecraft:falling_block のエンティティ）: 砂・砂利・コンクリートパウダー・金床・ドラゴンの卵、
//! 支えを失って落ちる鍾乳石・つらら（blocks/speleothem.rs）。
//!
//! BDS 1.26.70.3 で撮ったもの（12/9。setblock で宙に砂を置いた）:
//! - ブロックが消えて AddActor（位置はブロックの真ん中 = y + 0.5、速さ (0, −0.0392, 0)）。metadata は フラグ 48・49、
//!   2（variant）= ブロックの番号、53・54 = 0.98。クライアントはこの番号のブロックを描く。
//! - 動きは 1 tick ごとに v = (v − 0.04) × 0.98 を足す（位置は毎 tick 届く）。
//! - 着地でエンティティが消え、その場所にブロックが置かれる。置けない所（たいまつ・ハーフの上など）ではアイテムになる。
//! - 鍾乳石・つららは 1 つずつ落ち、着地で LevelEvent 2021（かけら）・1064（音）とアイテム（置かれない）。
//!
//! 着地してブロックを置くのはブロックの tick（ticking/fall.rs の land_all）: 水の層・コンクリートパウダーが固まる・
//! 隣への知らせをそちらの道具でそろえるため、ここでは「着いた」を landed に積むだけ。
//! 当たる（金床・鍾乳石）: 着地のとき箱に重なっている人・モブへ min(⌈落ちた高さ − 1⌉ × 倍率, 上限)（Java の FallingBlockEntity）。
//! 止めるとき（main.rs）は settle_all で、落ちている途中の物を着地の場所へ置いてから保存する。

use super::*;

/// 当たったときのダメージ（1 ブロックあたり・上限・人の死因のキー・モブの cause）
#[derive(Clone, Copy)]
pub struct Hurt {
    pub per: f32,
    pub max: f32,
    pub key: &'static str,
    pub cause: &'static str,
}

pub struct Falling {
    pub rid: u64,
    /// 箱の底の中心
    pub pos: [f32; 3],
    pub vel: [f32; 3],
    pub block: u32,
    pub dim: i32,
    start_y: f32,
    hurt: Option<Hurt>,
    /// 鍾乳石・つらら: 着地で置かれずにアイテムになる
    speleothem: bool,
    age: u32,
    pub(super) viewers: HashSet<ConnId>,
}

/// 着いた（ブロックの tick が置く）
pub struct Landed {
    pub dim: i32,
    pub cell: [i32; 3],
    pub block: u32,
    pub speleothem: bool,
    /// 落ちた高さ（切り上げ − 1。金床の傷みに使う）
    pub fell: i32,
}

const SIZE: f32 = 0.98;
/// 送る位置の高さのずれ（ブロックの真ん中）
const OFFSET: f32 = 0.5;

fn ty(w: &mut Writer, key: u32, t: u32) {
    w.varu32(key).varu32(t).u8(t as u8);
}

fn add_packet(f: &Falling) -> Vec<u8> {
    packet(13, |w| {
        w.vari64(f.rid as i64).varu64(f.rid).string("minecraft:falling_block");
        w.vec3([f.pos[0], f.pos[1] + OFFSET, f.pos[2]]).vec3(f.vel).f32(0.0).f32(0.0).f32(0.0).f32(0.0);
        w.varu32(0);
        w.varu32(7);
        // 0 = フラグ: 48 当たり判定・49 重力
        ty(w, 0, 7);
        w.vari64((1 << 48) | (1 << 49));
        ty(w, 1, 2);
        w.vari32(1);
        // 2 = variant: 描くブロックの番号
        ty(w, 2, 2);
        w.vari32(f.block as i32);
        ty(w, 38, 3);
        w.f32(1.0);
        ty(w, 53, 3);
        w.f32(SIZE);
        ty(w, 54, 3);
        w.f32(SIZE);
        ty(w, 92, 7);
        w.vari64(0);
        w.varu32(0).varu32(0);
        w.varu32(0);
        w.bool(false);
    })
}

/// ブロックの位置 p から落とし始める（ブロックを消すのは呼ぶ側）。今の次元で。
pub fn spawn(m: &mut Mobs, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, p: [i32; 3], block: u32, hurt: Option<Hurt>, speleothem: bool) -> u64 {
    let dim = crate::game::dim::current();
    let rid = shared.next_entity_id();
    let (cx, cz) = (p[0] >> 4, p[2] >> 4);
    let viewers: HashSet<ConnId> = sessions.iter().filter(|(_, o)| o.state == State::InGame && o.wants_chunk_in(dim, cx, cz)).map(|(&i, _)| i).collect();
    let f = Falling { rid, pos: [p[0] as f32 + 0.5, p[1] as f32, p[2] as f32 + 0.5], vel: [0.0, -0.0392, 0.0], block, dim, start_y: p[1] as f32, hurt, speleothem, age: 0, viewers };
    send_to(out, &f.viewers, &add_packet(&f));
    crate::script::events::other_spawned(rid, "minecraft:falling_block", f.pos, dim);
    m.falling.insert(rid, f);
    rid
}

pub(super) fn tick(m: &mut Mobs, ents: &mut Entities, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox) {
    if m.falling.is_empty() {
        return;
    }
    let mut done: Vec<u64> = vec![];
    {
        let Mobs { falling, terrain, terrain_x, buf, .. } = m;
        for f in falling.values_mut() {
            let _dim = crate::game::dim::enter(f.dim);
            let terrain = if f.dim == 0 { &mut *terrain } else { &mut terrain_x[crate::game::dim::idx(f.dim).max(1) - 1] };
            f.age += 1;
            // 出た tick の速さ（−0.0392）でまず動き、そのあと重さと抵抗
            let mv = physics::move_box(terrain, shared, f.pos, SIZE, SIZE, f.vel, buf, false);
            f.pos = mv.pos;
            f.vel[1] = (f.vel[1] - 0.04) * 0.98;
            // 横の速さはスクリプトの applyImpulse でだけ付く（BDS 1.26.70.3 12/23・bp/OpVa: 0.3 → 0.29 → 0.29 → 0.28）
            f.vel[0] *= 0.98;
            f.vel[2] *= 0.98;
            if mv.on_ground || f.pos[1] < -70.0 || f.age > 1200 {
                done.push(f.rid);
                continue;
            }
            send_to(out, &f.viewers, &crate::proto::packets_cmd::move_actor_absolute(f.rid, [f.pos[0], f.pos[1] + OFFSET, f.pos[2]], 0));
        }
    }
    for rid in done {
        // 着いた・置けずに物になった・奈落（BDS 1.26.70.3 12/23・bp/OpVd: どれも entityRemove の before・after が出る）
        lend_removing(m, ents, rid, false);
        let Some(f) = m.falling.remove(&rid) else { continue };
        send_to(out, &f.viewers, &pk::remove_actor(f.rid as i64));
        if f.pos[1] < -70.0 || f.age > 1200 {
            continue;
        }
        // 当たる: 着いた箱に重なっている人・モブ
        if let Some(h) = f.hurt {
            let dmg = (((f.start_y - f.pos[1]).ceil() - 1.0).max(0.0) * h.per).floor().min(h.max);
            if dmg >= 1.0 {
                let (lo, hi) = ([f.pos[0] - 0.49, f.pos[1], f.pos[2] - 0.49], [f.pos[0] + 0.49, f.pos[1] + SIZE, f.pos[2] + 0.49]);
                for s in sessions.values_mut() {
                    if s.state != State::InGame || s.dim != f.dim || s.dead || matches!(s.game_mode, 1 | 6) {
                        continue;
                    }
                    let p = [s.position[0], s.position[1] - 1.62, s.position[2]];
                    if p[0] + 0.3 > lo[0] && p[0] - 0.3 < hi[0] && p[2] + 0.3 > lo[2] && p[2] - 0.3 < hi[2] && p[1] + 1.8 > lo[1] && p[1] < hi[1] {
                        crate::game::survival::hurt(s, shared, dmg, crate::game::survival::Source::new(h.key, true, true, false));
                    }
                }
                for mb in m.list.values_mut() {
                    if mb.dim != f.dim || mb.dead.is_some() {
                        continue;
                    }
                    let (w, ht) = mb.size();
                    let w = w * 0.5;
                    if mb.pos[0] + w > lo[0] && mb.pos[0] - w < hi[0] && mb.pos[2] + w > lo[2] && mb.pos[2] - w < hi[2] && mb.pos[1] + ht > lo[1] && mb.pos[1] < hi[1] {
                        mb.hurt(dmg, &Hit { player: None, fire: false, from: None, kb: 0.0, cause: h.cause }, out);
                    }
                }
            }
        }
        m.falling_landed.push(Landed { dim: f.dim, cell: [f.pos[0].floor() as i32, (f.pos[1] + 0.05).floor() as i32, f.pos[2].floor() as i32], block: f.block, speleothem: f.speleothem, fell: ((f.start_y - f.pos[1]).ceil() as i32 - 1).max(0) });
    }
}

/// 止めるとき: 落ちている途中の物を、真下の着地の場所へ置く（鍾乳石・つららは置けないので消える）。
/// 着いたがまだ置かれていない物（landed）も置く。
pub fn settle_all(m: &mut Mobs, shared: &Shared) {
    let mut list: Vec<(i32, [i32; 3], u32)> = m.falling_landed.drain(..).filter(|l| !l.speleothem).map(|l| (l.dim, l.cell, l.block)).collect();
    list.extend(m.falling.drain().filter(|(_, f)| !f.speleothem).map(|(_, f)| (f.dim, [f.pos[0].floor() as i32, (f.pos[1] + 0.05).floor() as i32, f.pos[2].floor() as i32], f.block)));
    for (dim, mut p, block) in list {
        let Some(w) = shared.world_in(dim) else { continue };
        let get = |q: [i32; 3]| w.block_at(q, &shared.blocks, shared.air, shared.fallback_block);
        if get(p) != Some(shared.air) {
            continue;
        }
        while p[1] > crate::world::terrain_gen::y_range(dim).0 && get([p[0], p[1] - 1, p[2]]) == Some(shared.air) {
            p[1] -= 1;
        }
        w.set_block(p, block, &shared.blocks, shared.air, shared.fallback_block);
    }
}
