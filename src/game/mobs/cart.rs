//! トロッコ（minecraft:minecart と、チェスト・ホッパー・TNT・コマンドブロック付き）。
//!
//! レールの上の動きは Java の AbstractMinecart.moveAlongTrack（1.12〜1.20 の古い動き）にならう:
//! - レールの形（rail_direction 0〜9: 南北・東西・坂 4 つ・曲がり角 4 つ）の 2 つの出口を結ぶ線に乗せ、速さをその向きへ向け直す。
//! - 坂は下りへ 1/128 ずつ速くなり、高さが変わった分（×0.05）も速さに足す/引く。
//! - 遅くなる: 人が乗っていれば 0.997 倍、空なら 0.96 倍。1 tick に動くのは 0.4 まで（乗っていれば速さの 0.75 倍）。
//! - パワードレール（golden_rail）: 電気が来ていれば 0.06 ずつ速く、止まっていれば壁と反対へ 0.02 押し出す。来ていなければ半分にして止める。
//! - ディテクターレール: 上にトロッコがいる間 rail_data_bit = 信号 15（redstone の感圧板と同じ仕組み。トロッコだけを数える）。
//! - アクティベーターレール（電気あり）: 乗っている人を降ろす・ホッパー付きを止める（電気なしで戻す）・TNT 付きに火をつける（80 tick）。
//! - レールが途切れたら外れて、ふつうの体の動き（重さ・地面の摩擦）。行き止まりが壁なら手前で止まる（下り坂・カーブの先は抜けて埋まる）。
//! - ぶつかる: トロッコどうしは速さを入れ替える。速いトロッコはモブを押しのける。人・モブに当たると押される（push.rs）。
//!
//! 付きのトロッコ:
//! - チェスト（27）・ホッパー（5）: 触ると開く（ride.rs の interact_inventory。窓の種類 10・11）。中身は ChestItems で保存、壊すと落とす。
//! - ホッパー: 上の入れ物・トロッコから 2 tick に 1 個、無ければ落ちている物を吸う（hopcart.rs）。
//! - TNT: アクティベーターレール・爆発・火・溶岩・雷・3 ブロックより高く落ちると爆発（強さ 4〜。速いほど強い）。素手で壊すと TNT 付きトロッコを落とす。
//!
//! 軽さ: 動いている・人が乗っている・近くに人がいる（2 tick 前の測りで 3 ブロック）・導火線のトロッコだけを動かす。
//! 止まっているものは 20 tick に 1 度だけ見る（電気が来た・坂に置いた・アクティベーター）。ワールドを広く読むことはしない。
//!
//! 未: かまど付きトロッコ（Bedrock に無い）・コマンドブロック付きトロッコのコマンド・コンパレーターで中身を読む・ホッパーのブロックがトロッコから吸う（ホッパーのブロック自体が動かない）・実機での見た目。

use super::defs::VehicleKind;
use super::physics::Terrain;
use super::{send_to, Mobs};
use crate::game::entities::Entities;
use crate::game::items::Rng;
use crate::game::players::Outbox;
use crate::game::session::{Session, Shared};
use crate::nethernet::server::ConnId;
use std::collections::HashMap;

/// 形ごとの 2 つの出口（Java の EXITS。x, y, z）
const EXITS: [[[i32; 3]; 2]; 10] = [
    [[0, 0, -1], [0, 0, 1]],   // 0 南北
    [[-1, 0, 0], [1, 0, 0]],   // 1 東西
    [[-1, -1, 0], [1, 0, 0]],  // 2 東が高い坂
    [[-1, 0, 0], [1, -1, 0]],  // 3 西が高い坂
    [[0, 0, -1], [0, -1, 1]],  // 4 北が高い坂
    [[0, -1, -1], [0, 0, 1]],  // 5 南が高い坂
    [[0, 0, 1], [1, 0, 0]],    // 6 南と東
    [[0, 0, 1], [-1, 0, 0]],   // 7 南と西
    [[0, 0, -1], [-1, 0, 0]],  // 8 北と西
    [[0, 0, -1], [1, 0, 0]],   // 9 北と東
];
const SLOPE: f32 = 0.0078125;
pub(super) const MAX: f32 = 0.4;
/// TNT 付きトロッコの導火線（アクティベーターレール）
pub const TNT_FUSE: i32 = 80;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Rail {
    Plain,
    /// パワードレール（電気が来ているか）
    Powered(bool),
    Detector,
    Activator(bool),
}

fn rail_of(sh: &Shared, h: u32) -> Option<(u8, Rail)> {
    let b = sh.blocks.by_hash(h)?;
    let on = || b.states.int("rail_data_bit").unwrap_or(0) != 0;
    let kind = match b.name.as_str() {
        "minecraft:rail" => Rail::Plain,
        "minecraft:golden_rail" => Rail::Powered(on()),
        "minecraft:detector_rail" => Rail::Detector,
        "minecraft:activator_rail" => Rail::Activator(on()),
        _ => return None,
    };
    let mut dir = b.states.int("rail_direction").unwrap_or(0).clamp(0, 9) as u8;
    if kind != Rail::Plain && dir > 5 {
        dir = 0;
    }
    Some((dir, kind))
}

/// レールを探す（足もとの 1 つ下、なければ足もと。Java の getPos と同じ順）
fn find(t: &mut Terrain, sh: &Shared, pos: [f32; 3]) -> Option<([i32; 3], u8, Rail)> {
    let (i, k) = (pos[0].floor() as i32, pos[2].floor() as i32);
    let j = (pos[1] + 0.0625).floor() as i32;
    for y in [j - 1, j] {
        let h = t.block(sh, [i, y, k]);
        if let Some((d, r)) = rail_of(sh, h) {
            return Some(([i, y, k], d, r));
        }
    }
    None
}

/// レールの上にいるトロッコの位置の高さ（坂は端から端へ 1 上がる）。
/// BDS 1.26.70.3: 平らなレール（ブロックの高さ 120）に置いたトロッコの位置は 120.5（12/10 まではブロックの高さそのままで、0.5 低かった）。
/// 坂の途中の高さは測っていない（平らと同じだけ上げている）。
pub fn rail_y(b: [i32; 3], shape: u8, x: f32, z: f32) -> f32 {
    let [e0, e1] = EXITS[shape as usize];
    let dy = e1[1] - e0[1];
    if dy == 0 {
        return b[1] as f32 + RAIL_UP;
    }
    let t = if e0[0] != e1[0] { x - b[0] as f32 } else { z - b[2] as f32 }.clamp(0.0, 1.0);
    b[1] as f32 + RAIL_UP + if dy > 0 { t } else { 1.0 - t }
}

/// レールのブロックの高さから、トロッコの位置までの高さ
const RAIL_UP: f32 = 0.5;
/// レールの外のトロッコの、体の底から位置までの高さ（hull::base_offset と同じ）
const OFF_UP: f32 = 0.35;

fn hyp(v: [f32; 2]) -> f32 {
    (v[0] * v[0] + v[1] * v[1]).sqrt()
}

fn solid(t: &mut Terrain, sh: &Shared, p: [i32; 3]) -> bool {
    let h = t.block(sh, p);
    rail_of(sh, h).is_none() && !t.boxes(sh, p).is_empty()
}

/// レールの上の摩擦（1 tick に速さへ掛ける。動く前に掛かる）。BDS 1.26.70.3 12/23 #1560・gt-ops/src/CpS2.js: 空・TNT 0.96、誰かが乗ると 0.997、
/// チェスト・ホッパー付きは空 0.995 → 満杯 0.98（コンパレーターの強さ 1 つにつき 0.001 減る）
fn drag(x: &super::Mob, sh: &Shared) -> f32 {
    if x.seated() > 0 {
        return 0.997;
    }
    let size = match x.def().id.as_str() {
        "minecraft:chest_minecart" => 27,
        "minecraft:hopper_minecart" => 5,
        _ => return 0.96,
    };
    let full: f32 = x.inv.iter().flatten().flatten().map(|s| s.count as f32 / sh.tables.max_count(s.id).max(1) as f32).sum();
    container_drag(full / size as f32)
}

/// 中身の割合（0〜1）から
fn container_drag(full: f32) -> f32 {
    let signal = if full > 0.0 { 1.0 + (full * 14.0).floor() } else { 0.0 };
    0.98 + (15.0 - signal) * 0.001
}

/// 動きの結果
struct Moved {
    pos: [f32; 3],
    vel: [f32; 2],
    on_rail: bool,
    yaw: f32,
}

/// レールの上を 1 tick 進める（b = 今のレール）。純粋な計算（地形は読むだけ）。
#[allow(clippy::too_many_arguments)]
fn rail_move(t: &mut Terrain, sh: &Shared, pos: [f32; 3], vel: [f32; 2], push: [f32; 2], riding: bool, drag: f32, size: (f32, f32), b: [i32; 3], shape: u8, kind: Rail, max: f32) -> Moved {
    let mut v = vel;
    let old_y = rail_y(b, shape, pos[0], pos[2]);
    // 坂を下る向きへ
    match shape {
        2 => v[0] -= SLOPE,
        3 => v[0] += SLOPE,
        4 => v[1] += SLOPE,
        5 => v[1] -= SLOPE,
        _ => {}
    }
    let [e0, e1] = EXITS[shape as usize];
    let (mut dx, mut dz) = ((e1[0] - e0[0]) as f32, (e1[2] - e0[2]) as f32);
    let h = (dx * dx + dz * dz).sqrt();
    if v[0] * dx + v[1] * dz < 0.0 {
        dx = -dx;
        dz = -dz;
    }
    let sp = hyp(v).min(2.0);
    v = [sp * dx / h, sp * dz / h];
    // 乗った人が押す（止まりかけのときだけ。レールの向きに直す）
    if (push[0] != 0.0 || push[1] != 0.0) && sp < 0.01 {
        let (ux, uz) = (dx / h, dz / h);
        let d = push[0] * ux + push[1] * uz;
        v = [ux * d, uz * d];
    }
    // 電気の来ていないパワードレール: 止める
    if kind == Rail::Powered(false) {
        if hyp(v) < 0.03 {
            v = [0.0; 2];
        } else {
            v = [v[0] * 0.5, v[1] * 0.5];
        }
    }
    v = [v[0] * drag, v[1] * drag];
    // レールの線に乗せる
    let fx = |e: [i32; 3]| (b[0] as f32 + 0.5 + e[0] as f32 * 0.5, b[2] as f32 + 0.5 + e[2] as f32 * 0.5);
    let ((x0, z0), (x1, z1)) = (fx(e0), fx(e1));
    let (ddx, ddz) = (x1 - x0, z1 - z0);
    let tt = if ddx == 0.0 {
        pos[2] - b[2] as f32
    } else if ddz == 0.0 {
        pos[0] - b[0] as f32
    } else {
        ((pos[0] - x0) * ddx + (pos[2] - z0) * ddz) * 2.0
    };
    let p = [x0 + ddx * tt, b[1] as f32 + if e0[1] != e1[1] { 1.0 } else { 0.0 }, z0 + ddz * tt];
    // 動く
    let k = if riding { 0.75 } else { 1.0 };
    let mv = [(v[0] * k).clamp(-max, max), (v[1] * k).clamp(-max, max)];
    let mut np = [p[0] + mv[0], p[1], p[2] + mv[1]];
    // ブロックに当たる。箱の底はレールのマスの床の高さ（坂では 1 段上）で、もう重なっているブロックには当たらない（physics::move_cart）。
    // BDS 1.26.70.3 12/23 #1560・gt-ops/src/CpS.js・CpS2.js:
    // - 平らなレールの端の石・ガラス: 手前（0.51）で止まる。跳ね返らない（minecraft.wiki「Minecart」は不透明なら跳ね返ると書くが、BDS では止まったまま）
    // - 坂: 上の段のマス（下りの先なら 1 段上、上りの先なら登った先）に石があれば 0.51 で止まる。下りの先と同じ高さの石は抜けて、中に埋まる
    // - カーブ: 線に乗せた所でもう重なっているので、先の石を抜けて埋まる（wiki: goes through the block）
    let hit = super::physics::move_cart(t, sh, p, size.0, size.1, [mv[0], 0.0, mv[1]], &mut vec![]).pos;
    if (hit[0] - np[0]).abs() > 1e-3 {
        np[0] = hit[0];
        v[0] = 0.0;
    }
    if (hit[2] - np[2]).abs() > 1e-3 {
        np[2] = hit[2];
        v[1] = 0.0;
    }
    let nb = [np[0].floor() as i32, np[2].floor() as i32];
    for e in [e0, e1] {
        if e[1] != 0 && nb[0] - b[0] == e[0] && nb[1] - b[2] == e[2] {
            np[1] += e[1] as f32;
            break;
        }
    }
    let found = find(t, sh, np);
    let changed = nb[0] != b[0] || nb[1] != b[2];
    if found.is_none() {
        // レールを外れた: 体の底は、出た先のマスの床の高さ（BDS 1.26.70.3 12/23 #1560・gt-ops/src/CpR.js: 下りの坂の 0.35 の次の tick に 0。
        // 前はレールの上の高さのまま外れ、そこから落ちていた）
        np[1] += OFF_UP;
    }
    if let Some((rb, rs, _)) = found {
        let ny = rail_y(rb, rs, np[0], np[2]);
        let d = (old_y - ny) * 0.05;
        let s = hyp(v);
        if s > 0.0 {
            v = [v[0] / s * (s + d), v[1] / s * (s + d)];
        }
        np[1] = ny;
    }
    if changed {
        let s = hyp(v);
        v = [s * (nb[0] - b[0]) as f32, s * (nb[1] - b[2]) as f32];
    }
    // パワードレール（電気あり）
    if kind == Rail::Powered(true) {
        let s = hyp(v);
        if s > 0.01 {
            v = [v[0] + v[0] / s * 0.06, v[1] + v[1] / s * 0.06];
        } else if shape == 1 {
            if solid(t, sh, [b[0] - 1, b[1], b[2]]) {
                v[0] = 0.02;
            } else if solid(t, sh, [b[0] + 1, b[1], b[2]]) {
                v[0] = -0.02;
            }
        } else if shape == 0 {
            if solid(t, sh, [b[0], b[1], b[2] - 1]) {
                v[1] = 0.02;
            } else if solid(t, sh, [b[0], b[1], b[2] + 1]) {
                v[1] = -0.02;
            }
        }
    }
    if v[0].abs() < 1e-4 && v[1].abs() < 1e-4 {
        v = [0.0; 2];
    }
    Moved { pos: np, vel: v, on_rail: found.is_some(), yaw: rail_yaw(dx, dz) }
}

/// トロッコの向き（レールの向き。前後の区別はしない）
fn rail_yaw(dx: f32, dz: f32) -> f32 {
    (-dx).atan2(dz).to_degrees().rem_euclid(180.0)
}

/// トロッコの置き場所（クリックしたブロックがレールなら、その上）
pub fn place_spot(m: &mut Mobs, sh: &Shared, p: [i32; 3]) -> Option<[f32; 3]> {
    let h = m.terrain_in(crate::game::dim::current()).block(sh, p);
    let (shape, _) = rail_of(sh, h)?;
    let (x, z) = (p[0] as f32 + 0.5, p[2] as f32 + 0.5);
    Some([x, rail_y(p, shape, x, z), z])
}

/// TNT 付きトロッコの導火線に火をつける（ticks のあとに爆発）。音は火をつけたときだけ（つけ直しでは鳴らさない＝推測）
pub(super) fn prime(m: &mut super::Mob, ticks: i32, out: &mut Outbox) {
    let new = m.ai.fuse < 0;
    m.ai.fuse = ticks;
    m.meta_dirty = true;
    if new {
        send_to(out, &m.viewers, &super::mob_sound("fuse", m.center(), "minecraft:tnt"));
    }
}

/// TNT 付きトロッコが爆発以外の傷を受けた。Some なら、丈夫さは減らさずにそれで終わり（返す傷）。
/// BDS 1.26.70.3 12/24 bp/KaroFw1・KaroMc1: 火・魂の火・溶岩（applyDamage の fire・lava も）は 80 tick の導火線に火がつくだけで壊れない。
/// 燃えているだけ（setOnFire・fireTick）と、applyDamage の blockExplosion・entityExplosion では何も起きない。ほかの傷はふつうのトロッコと同じ。
/// 落ちるのは mod.rs（4 マスから）・火のついた矢は arrows.rs。前は火・爆発・雷・落下のどれでもすぐ爆発していた
pub(super) fn tnt_hurt(m: &mut super::Mob, hit: &super::Hit, dmg: f32, out: &mut Outbox) -> Option<f32> {
    if m.def().id != "minecraft:tnt_minecart" {
        return None;
    }
    match hit.cause {
        "fire" | "lava" => {
            if m.ai.fuse < 0 {
                prime(m, TNT_FUSE, out);
            }
            Some(dmg)
        }
        "fire_tick" | "entity_explosion" | "block_explosion" | "fall" => Some(0.0),
        _ => None,
    }
}

/// TNT 付きトロッコが爆発を受けた: 10〜29 tick の導火線に火がつく（爆発を受けるたびに決め直す）。
/// BDS 1.26.70.3 12/24 bp/KaroMc1: 12・13・18・19・21…29 tick 後に爆発し、5 tick おきに爆発を当て続けると爆発しない。
/// クリーパー（帯電も）の爆発では、届く所ならどの傷でも火がつく（bp/KaroDf1: 横 4 まで・帯電は横 5 で、10〜30 tick 後）。
/// スクリプトの爆発に source のモブを付けた時（by_mob）だけは、傷 47 で火がつき、33 までは何も起きなかった（傷が 40 以上＝推測）
pub(super) fn lit_by_blast(m: &mut super::Mob, dmg: f32, by_mob: bool, rng: &mut Rng, out: &mut Outbox) {
    if by_mob && dmg < 40.0 {
        return;
    }
    prime(m, 10 + (rng.f32() * 20.0) as i32, out);
}

pub(super) fn is_cart(x: &super::Mob) -> bool {
    x.def().vehicle == Some(VehicleKind::Minecart)
}

/// 1 tick（モブの tick の、乗る処理のあと）。
#[allow(clippy::too_many_arguments)]
pub fn tick(m: &mut Mobs, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, difficulty: i32) {
    let now = m.tick;
    let carts: Vec<u64> = m.list.values().filter(|x| is_cart(x) && x.dead.is_none() && !x.boss).map(|x| x.rid).collect();
    if carts.is_empty() {
        return;
    }
    let mut moved: Vec<u64> = vec![];
    let mut booms: Vec<(u64, [f32; 3])> = vec![];
    let mut eject: Vec<ConnId> = vec![];
    let mut hoppers: Vec<u64> = vec![];
    for &rid in &carts {
        let Mobs { list, terrain, terrain_x, near_set, .. } = &mut *m;
        let x = list.get_mut(&rid).unwrap();
        let c = x.chunk();
        if !near_set.contains(&(x.dim, c.0, c.1)) && !shared.ws.in_ticking_area_in(x.dim, c) {
            continue; // 遠いものは止める
        }
        let id = x.def().id.as_str();
        let hopper = id == "minecraft:hopper_minecart";
        let tnt = id == "minecraft:tnt_minecart";
        // 吸うのは、止まっていても走っていても毎 tick 見る（間は hopcart.rs）。体の動きは起こさない
        if hopper && !x.cart_lock {
            hoppers.push(rid);
        }
        let still = x.vel[0].abs() + x.vel[2].abs() < 1e-3;
        // act_rail: 止まっているトロッコの下のアクティベーターレールの入り切り。minecraft.wiki「Activator Rail」の「入った・切れたのと同じ tick に効く」。
        // 前は 1 秒に 1 回だけ見ていて、電気が入ってから最大 1 秒吸い続け、短い信号では止まらなかった（#1610。BDS 1.26.70.3 は 3 tick だけの信号でも止まる）
        let awake = x.rider.is_some() || !still || x.age < 5 || (now + rid) % 20 == 0 || x.ai.fuse >= 0 || x.near2 < 9.0 || (!x.rail && !x.on_ground) || x.act_rail;
        if !awake {
            continue;
        }
        let _dim = crate::game::dim::enter(x.dim);
        let t = if x.dim == 0 { terrain } else { &mut terrain_x[crate::game::dim::idx(x.dim).max(1) - 1] };
        // TNT の導火線
        if tnt && x.ai.fuse >= 0 {
            if x.ai.fuse == 0 {
                booms.push((rid, x.pos));
                x.dead = Some(19);
                continue;
            }
            x.ai.fuse -= 1;
        }
        if super::dbg() && x.rider.is_some() && (now + rid) % 20 == 0 {
            eprintln!("トロッコ: {rid} 位置 {:?}・速さ {:?}・押し {:?}・レール {:?}", x.pos, x.vel, x.cart_push, find(t, shared, x.pos).map(|f| (f.0, f.1)));
        }
        let Some((b, shape, kind)) = find(t, shared, x.pos) else {
            // レールの外: ふつうの体の動き（mod.rs）
            if x.rail {
                x.rail = false;
                x.on_ground = false;
            }
            x.act_rail = false;
            continue;
        };
        x.act_rail = matches!(kind, Rail::Activator(_)) && (hopper || tnt || x.def().bpx.as_deref().is_some_and(|b| b.rail_sensor.is_some()));
        x.fall = 0.0;
        let push = std::mem::take(&mut x.cart_push);
        let r = rail_move(t, shared, x.pos, [x.vel[0], x.vel[2]], push, x.seated() > 0, drag(x, shared), x.size(), b, shape, kind, x.def().bpx.as_deref().and_then(|b| b.rail_max).unwrap_or(MAX));
        x.pos = r.pos;
        // 外れたら、次の tick に床に着く分の重さ（無いと床に触れず、地面で遅くなるのが 1 tick 遅れて 0.2〜0.3 遠くまで滑る。BDS は次の次の tick から半分）
        x.vel = [r.vel[0], if r.on_rail { 0.0 } else { -0.04 }, r.vel[1]];
        // 坂で壁に止められたら、すぐ下り始める（BDS は次の tick から。速さ 0 のままだと、上の「止まっている物は 1 秒に 1 回」で最長 1 秒止まっていた）
        if r.on_rail && r.vel == [0.0; 2] && kind != Rail::Powered(false) {
            match shape {
                2 | 3 => x.vel[0] = if shape == 2 { -0.002 } else { 0.002 },
                4 | 5 => x.vel[2] = if shape == 4 { 0.002 } else { -0.002 },
                _ => {}
            }
        }
        x.yaw = r.yaw;
        x.head_yaw = r.yaw;
        // 外れた tick は、もうここで動いた。体の動き（mod.rs）は次の tick から（前は同じ tick に 2 回動いて、埋める場所が 0.2 ずれていた）
        x.rail = true;
        x.on_ground = r.on_rail;
        if r.vel != [0.0; 2] {
            moved.push(rid);
        }
        // 行動パックの rail_sensor: アクティベーターレールの電気が変わったら on_activate / on_deactivate
        if let (Rail::Activator(on), Some((act, deact))) = (kind, x.def().bpx.as_deref().and_then(|b| b.rail_sensor.as_ref())) {
            if x.cart_lock != on {
                x.cart_lock = on;
                if let Some(t) = if on { act } else { deact } {
                    let mut w = super::custom::Wd::sh(shared);
                    super::custom::fire_trig(x, t, rng, &mut w);
                }
            }
        }
        if let Rail::Activator(on) = kind {
            if hopper && x.cart_lock != on {
                x.cart_lock = on;
                if super::dbg() {
                    eprintln!("トロッコ: ホッパー付き {rid} を{}", if on { "止めた" } else { "動かした" });
                }
            }
            if on {
                if tnt && x.ai.fuse < 0 {
                    prime(x, TNT_FUSE, out);
                    if super::dbg() {
                        eprintln!("トロッコ: TNT 付き {rid} に火がついた {:?}", b);
                    }
                }
                eject.extend(x.people().map(|r| r.0));
            }
        }
    }
    // ぶつかる（動いたトロッコだけが、ほかのトロッコ・モブを見る）
    if !moved.is_empty() {
        collide(m, &carts, &moved);
    }
    for cid in eject {
        if super::dbg() {
            eprintln!("トロッコ: アクティベーターレールで {cid:?} を降ろした");
        }
        super::ride::dismount_in(m, sessions, cid, out);
    }
    if !hoppers.is_empty() {
        super::hopcart::run(m, shared, ents, sessions, out, &hoppers);
    }
    for (rid, p) in booms {
        // 強さはいつも 3（primed_tnt・instant_explode_tnt の minecraft:explode。BDS 1.26.70.3 12/24 bp/KaroTn2 の土の穴 49.7 個もこの強さで合う。
        // 前は Java の式で 4 + 速さの分）。中心は体の底、傷の距離は位置から（Mobs::boom_from）
        const POWER: f32 = 3.0;
        let c = [p[0], p[1] - OFF_UP, p[2]];
        let dim = m.list.get(&rid).map(|x| x.dim).unwrap_or(0);
        let _dim = crate::game::dim::enter(dim);
        if super::dbg() {
            eprintln!("トロッコ: TNT 付き {rid} が爆発 {c:?}");
        }
        m.boom_tnt = true;
        m.boom_from = Some((p, false));
        m.boom_src = m.list.get(&rid).map(crate::script::events::mdesc);
        super::explode(m, shared, ents, sessions, out, rng, c, POWER, shared.body.gamerules.bool("tntexplodes"), difficulty, None);
        m.boom_tnt = false;
    }
}

/// トロッコどうしは速さを入れ替え、重なっていたら離す。速いトロッコはモブを押しのける。
fn collide(m: &mut Mobs, carts: &[u64], moved: &[u64]) {
    let snap: Vec<(u64, i32, [f32; 3], [f32; 3])> = carts.iter().filter_map(|r| m.list.get(r)).filter(|x| x.dead.is_none()).map(|x| (x.rid, x.dim, x.pos, x.vel)).collect();
    let mut dv: HashMap<u64, [f32; 2]> = HashMap::new();
    for &a in moved {
        let Some(&(_, da, pa, va)) = snap.iter().find(|s| s.0 == a) else { continue };
        for &(b, db, pb, vb) in &snap {
            // 両方動いたら 1 度だけ
            if b == a || db != da || (b < a && moved.contains(&b)) {
                continue;
            }
            let (dx, dz) = (pb[0] - pa[0], pb[2] - pa[2]);
            let d = (dx * dx + dz * dz).sqrt();
            // ほぼ同じ所（0.1 未満）に重ねたトロッコは押し合わない（BDS: 重ねトロッコ装置。モブどうしの押し合いと同じ）
            if d >= 1.0 || d < 0.1 || (pb[1] - pa[1]).abs() > 0.7 {
                continue;
            }
            let dir = if d > 1e-3 { [dx / d, dz / d] } else { [1.0, 0.0] };
            let rel = (va[0] - vb[0]) * dir[0] + (va[2] - vb[2]) * dir[1];
            let mut ea = [0.0f32; 2];
            let mut eb = [0.0f32; 2];
            if rel > 0.0 {
                ea = [-dir[0] * rel, -dir[1] * rel];
                eb = [dir[0] * rel, dir[1] * rel];
            }
            // 重なり: 少し離す
            ea[0] -= dir[0] * 0.01;
            ea[1] -= dir[1] * 0.01;
            eb[0] += dir[0] * 0.01;
            eb[1] += dir[1] * 0.01;
            for (k, e) in [(a, ea), (b, eb)] {
                let s = dv.entry(k).or_default();
                s[0] += e[0];
                s[1] += e[1];
            }
        }
    }
    for (k, e) in dv {
        if let Some(x) = m.list.get_mut(&k) {
            x.vel[0] += e[0];
            x.vel[2] += e[1];
        }
    }
    // 速いトロッコがモブを押しのける
    let fast: Vec<(i32, [f32; 3], [f32; 3])> = moved.iter().filter_map(|r| m.list.get(r)).filter(|x| x.vel[0].abs() + x.vel[2].abs() > 0.1).map(|x| (x.dim, x.pos, x.vel)).collect();
    if fast.is_empty() {
        return;
    }
    for x in m.list.values_mut() {
        if x.dead.is_some() || is_cart(x) || x.boss || x.stand.is_some() || x.rider.is_some() {
            continue;
        }
        for (d, p, v) in &fast {
            if *d != x.dim {
                continue;
            }
            let (dx, dz) = (x.pos[0] - p[0], x.pos[2] - p[2]);
            let l = (dx * dx + dz * dz).sqrt();
            if l < 0.9 && (x.pos[1] - p[1]).abs() < 1.0 {
                let dir = if l > 1e-3 { [dx / l, dz / l] } else { [v[2].signum(), -v[0].signum()] };
                x.vel[0] += dir[0] * 0.3 + v[0] * 0.5;
                x.vel[2] += dir[1] * 0.3 + v[2] * 0.5;
                x.vel[1] = x.vel[1].max(0.1);
                x.on_ground = false;
                x.ai.stun = x.ai.stun.max(5);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slopes() {
        // 東が高い坂（2）: 西の端 0・東の端 1
        assert_eq!(rail_y([0, 10, 0], 2, 0.0, 0.5), 10.5);
        assert_eq!(rail_y([0, 10, 0], 2, 1.0, 0.5), 11.5);
        // 北が高い坂（4）: 北の端（z 小）が高い
        assert_eq!(rail_y([0, 10, 0], 4, 0.5, 0.0), 11.5);
        assert_eq!(rail_y([0, 10, 0], 5, 0.5, 0.0), 10.5);
        assert_eq!(rail_y([0, 10, 0], 0, 0.5, 0.3), 10.5);
    }

    /// レールの端の先のブロック（BDS 1.26.70.3 12/23 #1560・gt-ops/src/CpS.js・CpS2.js）
    #[test]
    fn rail_ends() {
        let _ = crate::data::vanilla();
        let sh = Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap());
        let stone = crate::game::blocks::state::of(&sh.blocks, "minecraft:stone", &[]).unwrap();
        // 形・先の石の高さ・止まるか・外れたあとの体の底
        for (shape, walls, stops, floor) in [
            (1u8, &[10][..], true, 0.0f32),
            (1, &[], false, 10.0),
            (3, &[10], false, 10.0),
            (3, &[], false, 10.0),
            (3, &[11], true, 0.0),
            (2, &[10], false, 11.0),
            (2, &[10, 11], true, 0.0),
            (2, &[10, 12], false, 11.0),
        ] {
            let mut t = Terrain::default();
            for x in -2..=3 {
                for z in -2..=2 {
                    for y in 7..=14 {
                        t.memo.insert([x, y, z], if x > 0 && walls.contains(&y) { stone } else { sh.air });
                    }
                }
            }
            let mut p = [0.4, rail_y([0, 10, 0], shape, 0.4, 0.5), 0.5];
            let mut v = [0.35, 0.0];
            let mut on = true;
            for _ in 0..3 {
                if on {
                    let r = rail_move(&mut t, &sh, p, v, [0.0; 2], false, 0.96, (0.98, 0.7), [0, 10, 0], shape, Rail::Plain, MAX);
                    (p, v, on) = (r.pos, r.vel, r.on_rail || r.pos[0] < 1.0);
                }
            }
            if stops {
                assert!(p[0] < 0.512 && v[0] <= 0.0, "{shape} {walls:?}: {p:?} {v:?}");
            } else {
                assert!(!on && p[0] > 1.0 && (p[1] - OFF_UP - floor).abs() < 1e-4, "{shape} {walls:?}: {p:?}");
            }
        }
        for (full, want) in [(0.0, 0.995), (5.0 / 1728.0, 0.994), (13.0 / 27.0, 0.988), (1.0, 0.98)] {
            assert!((container_drag(full) - want).abs() < 1e-6);
        }
    }

    #[test]
    fn yaw_of_rails() {
        assert!((rail_yaw(2.0, 0.0) - 90.0).abs() < 1e-3);
        assert!(rail_yaw(0.0, 2.0).abs() < 1e-3 || (rail_yaw(0.0, 2.0) - 180.0).abs() < 1e-3);
    }
}
