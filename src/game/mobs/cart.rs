//! トロッコ（minecraft:minecart と、チェスト・ホッパー・TNT・コマンドブロック付き）。
//!
//! レールの上の動きは Java の AbstractMinecart.moveAlongTrack（1.12〜1.20 の古い動き）にならう:
//! - レールの形（rail_direction 0〜9: 南北・東西・坂 4 つ・曲がり角 4 つ）の 2 つの出口を結ぶ線に乗せ、速さをその向きへ向け直す。
//! - 坂は下りへ 1/128 ずつ速くなり、高さが変わった分（×0.05）も速さに足す/引く。
//! - 遅くなる: 人が乗っていれば 0.997 倍、空なら 0.96 倍。1 tick に動くのは 0.4 まで（乗っていれば速さの 0.75 倍）。
//! - パワードレール（golden_rail）: 電気が来ていれば 0.06 ずつ速く、止まっていれば壁と反対へ 0.02 押し出す。来ていなければ半分にして止める。
//! - ディテクターレール: 上にトロッコがいる間 rail_data_bit = 信号 15（redstone の感圧板と同じ仕組み。トロッコだけを数える）。
//! - アクティベーターレール（電気あり）: 乗っている人を降ろす・ホッパー付きを止める（電気なしで戻す）・TNT 付きに火をつける（80 tick）。
//! - レールが途切れたら外れて、ふつうの体の動き（重さ・地面の摩擦）。まっすぐの行き止まりが不透明な壁なら跳ね返り、透明なら止まる。
//! - ぶつかる: トロッコどうしは速さを入れ替える。速いトロッコはモブを押しのける。人が歩いて当たると押される。
//!
//! 付きのトロッコ:
//! - チェスト（27）・ホッパー（5）: 触ると開く（ride.rs の interact_inventory。窓の種類 10・11）。中身は ChestItems で保存、壊すと落とす。
//! - ホッパー: 8 tick ごとに、上の入れ物（ブロック）から 1 個、無ければ上に落ちている物を吸う。下（レールの下）のホッパーへ 1 個渡す。
//! - TNT: アクティベーターレール・爆発・火・溶岩・雷・3 ブロックより高く落ちると爆発（強さ 4〜。速いほど強い）。素手で壊すと TNT 付きトロッコを落とす。
//!
//! 軽さ: 動いている・人が乗っている・近くに人がいる（2 tick 前の測りで 3 ブロック）・導火線・ホッパーの番のトロッコだけを動かす。
//! 止まっているものは 20 tick に 1 度だけ見る（電気が来た・坂に置いた・アクティベーター）。ワールドを広く読むことはしない。
//!
//! 未: かまど付きトロッコ（Bedrock に無い）・コマンドブロック付きトロッコのコマンド・コンパレーターで中身を読む・ホッパーのブロックがトロッコから吸う（ホッパーのブロック自体が動かない）・実機での見た目。

use super::defs::VehicleKind;
use super::physics::Terrain;
use super::{send_to, Mobs};
use crate::game::entities::Entities;
use crate::game::items::{Rng, Stack, Tables};
use crate::game::players::Outbox;
use crate::game::session::{Session, Shared, State};
use crate::nethernet::server::ConnId;
use crate::proto::packets as pk;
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
const MAX: f32 = 0.4;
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

fn hyp(v: [f32; 2]) -> f32 {
    (v[0] * v[0] + v[1] * v[1]).sqrt()
}

fn solid(t: &mut Terrain, sh: &Shared, p: [i32; 3]) -> bool {
    let h = t.block(sh, p);
    rail_of(sh, h).is_none() && !t.boxes(sh, p).is_empty()
}

/// 光を通さない固いブロックか（跳ね返る壁。ガラスなど透明な物は止まるだけ）。diffuse が無い・15 なら不透明（blocks/place.rs の opaque と同じ）
fn opaque(t: &mut Terrain, sh: &Shared, p: [i32; 3]) -> bool {
    let h = t.block(sh, p);
    solid(t, sh, p) && sh.tables.blocks.get(&h).map(|b| b.diffuse.unwrap_or(15) == 15).unwrap_or(true)
}

/// 動きの結果
struct Moved {
    pos: [f32; 3],
    vel: [f32; 2],
    on_rail: bool,
    yaw: f32,
}

/// レールの上を 1 tick 進める（b = 今のレール）。純粋な計算（地形は読むだけ）。
fn rail_move(t: &mut Terrain, sh: &Shared, pos: [f32; 3], vel: [f32; 2], push: [f32; 2], riding: bool, b: [i32; 3], shape: u8, kind: Rail, max: f32) -> Moved {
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
    // 出口を越えるなら、越えた分は出口の向きへ（曲がり角で線から外れない）
    let step = hyp(mv);
    for e in [e0, e1] {
        let (ex, ez) = fx(e);
        let to = [ex - p[0], ez - p[2]];
        let dist = hyp(to);
        if to[0] * mv[0] + to[1] * mv[1] > 0.0 && dist < step {
            let rem = step - dist;
            np[0] = ex + e[0] as f32 * rem;
            np[2] = ez + e[2] as f32 * rem;
            break;
        }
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
    if found.is_none() && changed {
        // 行き止まり: 壁なら止まる
        let wall = [nb[0], (np[1] + 0.0625).floor() as i32, nb[1]];
        if solid(t, sh, wall) {
            let yaw = rail_yaw(dx, dz);
            // 坂（上り・下り）とカーブの先が壁なら、そのまま壁の中へ入る（minecraft.wiki「Minecart」: 上り・下り・カーブで前にブロックが
            // 置かれていると、トロッコはそのブロックを抜ける。統合版の「トロッコをブロックに埋める」はこれ）。まっすぐ平らなレールの端だけ止まる。
            // 前は全部止めて押し戻していた（12/17 運営「斜めのレールで体で押し込むと弾かれて埋められない」）。
            // 高さはレールの端の高さ（上りなら +1.5）のまま。そのあとはレールの外の体の動き（重なっているブロックには当たらない）で埋まる
            if shape >= 2 {
                let f = if riding { 0.997 } else { 0.96 };
                return Moved { pos: [np[0], rail_y(b, shape, np[0], np[2]), np[2]], vel: [v[0] * f, v[1] * f], on_rail: false, yaw };
            }
            // まっすぐ平らなレールの端: 不透明で固いブロックなら跳ね返る（向きを逆に）・透明なブロックなら止まる
            // （minecraft.wiki「Minecart」Collision: "A minecart that reaches the end of a rail up against an opaque solid block bounces back,
            // but if the block is transparent then it stops."。12/17 運営）。跳ね返りの速さは書いていないので、ふつうの摩擦だけ掛ける（Claude の判断）
            if opaque(t, sh, wall) {
                let f = if riding { 0.997 } else { 0.96 };
                return Moved { pos: [p[0], old_y, p[2]], vel: [-v[0] * f, -v[1] * f], on_rail: true, yaw };
            }
            return Moved { pos: [p[0], old_y, p[2]], vel: [0.0; 2], on_rail: true, yaw };
        }
    }
    let f = if riding { 0.997 } else { 0.96 };
    v = [v[0] * f, v[1] * f];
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

/// TNT 付きトロッコに火がつく傷（爆発・火・落ちる・雷）なら、すぐ爆発させる（導火線 0）。true なら傷は無し。
pub fn tnt_trigger(m: &mut super::Mob, hit: &super::Hit) -> bool {
    if m.def().id != "minecraft:tnt_minecart" || m.dead.is_some() {
        return false;
    }
    if hit.fire || matches!(hit.cause, "entity_explosion" | "block_explosion" | "fall" | "lava" | "fire_tick" | "lightning" | "fireworks") {
        m.ai.fuse = 0;
        return true;
    }
    false
}

fn is_cart(x: &super::Mob) -> bool {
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
    let mut booms: Vec<(u64, [f32; 3], f32)> = vec![];
    let mut eject: Vec<ConnId> = vec![];
    let mut hoppers: Vec<u64> = vec![];
    // 人の足もと（押す）
    let people: Vec<(i32, [f32; 3], ConnId)> = sessions
        .iter()
        .filter(|(_, s)| s.state == State::InGame && !s.dead && s.game_mode != 6 && s.body.riding.is_none())
        .map(|(&id, s)| (s.dim, [s.position[0], s.position[1] - 1.62, s.position[2]], id))
        .collect();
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
        let hopper_due = hopper && !x.cart_lock && (now + rid) % 8 == 0;
        let still = x.vel[0].abs() + x.vel[2].abs() < 1e-3;
        let awake = x.rider.is_some() || !still || x.age < 5 || (now + rid) % 20 == 0 || x.ai.fuse >= 0 || x.near2 < 9.0 || hopper_due || (!x.rail && !x.on_ground);
        if !awake {
            continue;
        }
        let _dim = crate::game::dim::enter(x.dim);
        let t = if x.dim == 0 { terrain } else { &mut terrain_x[crate::game::dim::idx(x.dim).max(1) - 1] };
        // TNT の導火線
        if tnt && x.ai.fuse >= 0 {
            if x.ai.fuse == 0 {
                let sp = hyp([x.vel[0], x.vel[2]]).min(5.0);
                booms.push((rid, x.center(), 4.0 + rng.f32() * 1.5 * sp));
                x.dead = Some(19);
                continue;
            }
            x.ai.fuse -= 1;
        }
        // 人が歩いて当たると押される（乗っていないとき）
        if x.rider.is_none() {
            for (d, feet, _) in &people {
                if *d != x.dim {
                    continue;
                }
                let (dx, dz) = (x.pos[0] - feet[0], x.pos[2] - feet[2]);
                let l = (dx * dx + dz * dz).sqrt();
                if l < 0.8 && l > 1e-3 && (feet[1] - x.pos[1]).abs() < 1.0 {
                    x.vel[0] += dx / l * 0.03;
                    x.vel[2] += dz / l * 0.03;
                }
            }
        }
        if hopper_due {
            hoppers.push(rid);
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
            continue;
        };
        x.fall = 0.0;
        let push = std::mem::take(&mut x.cart_push);
        let r = rail_move(t, shared, x.pos, [x.vel[0], x.vel[2]], push, x.rider.is_some(), b, shape, kind, x.def().bpx.as_deref().and_then(|b| b.rail_max).unwrap_or(MAX));
        x.pos = r.pos;
        x.vel = [r.vel[0], 0.0, r.vel[1]];
        x.yaw = r.yaw;
        x.head_yaw = r.yaw;
        x.rail = r.on_rail;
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
                    x.ai.fuse = TNT_FUSE;
                    x.meta_dirty = true;
                    send_to(out, &x.viewers, &super::mob_sound("fuse", x.center(), "minecraft:tnt"));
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
    for rid in hoppers {
        hopper_tick(m, shared, ents, sessions, out, rid);
    }
    for (rid, c, power) in booms {
        let dim = m.list.get(&rid).map(|x| x.dim).unwrap_or(0);
        let _dim = crate::game::dim::enter(dim);
        if super::dbg() {
            eprintln!("トロッコ: TNT 付き {rid} が爆発 {c:?} 強さ {power:.1}");
        }
        m.boom_tnt = true;
        super::explode(m, shared, ents, sessions, out, rng, c, power, shared.body.gamerules.bool("tntexplodes"), difficulty, None);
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

/// 入れ物へ 1 個入れられる場所
fn slot_for(items: &[Option<Stack>], st: &Stack, t: &Tables) -> Option<usize> {
    let max = t.max_count(st.id);
    items.iter().position(|x| x.as_ref().is_some_and(|y| y.same_kind(st) && y.count < max)).or_else(|| items.iter().position(|x| x.is_none()))
}

fn put_one(items: &mut [Option<Stack>], st: &Stack, t: &Tables) -> bool {
    let Some(k) = slot_for(items, st, t) else { return false };
    match &mut items[k] {
        Some(y) => y.count += 1,
        None => {
            let mut one = st.clone();
            one.count = 1;
            one.stack_id = 0;
            items[k] = Some(one);
        }
    }
    true
}

fn take_one(items: &mut [Option<Stack>], k: usize) -> Option<Stack> {
    let x = items[k].as_mut()?;
    let mut one = x.clone();
    one.count = 1;
    x.count -= 1;
    if x.count == 0 {
        items[k] = None;
    }
    Some(one)
}

/// ブロックの入れ物（かまど・醸造台は除く）の中身。開かれていたら None（中身は開いている側が正）。
fn container_at(shared: &Shared, p: [i32; 3], want: Option<&str>) -> Option<(crate::proto::nbt::Compound, Vec<Option<Stack>>)> {
    let w = shared.world()?;
    // /setblock で置いたばかりの入れ物にはまだ記録が無い: ブロックの名前から作る（中身は空）
    if crate::game::loot::unpack_at(shared, p) && shared.bw().lock().unwrap().is_loaded(p) {
        return None;
    }
    let be = match w.block_entity(p, &shared.blocks, shared.fallback_block) {
        Some(be) => be,
        None => {
            let h = w.block_at(p, &shared.blocks, shared.air, shared.fallback_block)?;
            let id = crate::game::blocks::entity::be_id(crate::game::blocks::state::short(&shared.blocks, h))?;
            let mut be = crate::proto::nbt::Compound::default();
            be.insert("id", crate::proto::nbt::Value::String(id.into()));
            be
        }
    };
    let id = be.str("id").unwrap_or("").to_string();
    if want.is_some_and(|x| x != id) || id == "BrewingStand" || crate::game::blocks::entity::is_smelter(&id) {
        return None;
    }
    let size = crate::game::blocks::entity::container_size(&id);
    if size == 0 || shared.bw().lock().unwrap().is_loaded(p) {
        return None;
    }
    let items = crate::game::blocks::entity::items_from_nbt(&be, size, &shared.tables);
    Some((be, items))
}

fn container_put(shared: &Shared, p: [i32; 3], mut be: crate::proto::nbt::Compound, items: &[Option<Stack>]) {
    let Some(w) = shared.world() else { return };
    be.insert("Items", crate::game::blocks::entity::items_to_nbt(items, &shared.tables, &shared.blocks));
    w.set_block_entity(p, Some(be), &shared.blocks, shared.fallback_block);
}

/// ホッパー付きトロッコ: 上の入れ物 → 上に落ちている物 → 下のホッパーへ。
/// ホッパー付きトロッコと、行動パックの item_hopper を持つモブ（custom_ai.rs の world_tick から。中身の大きさは inventory の大きさ）
pub(super) fn hopper_tick(m: &mut Mobs, shared: &Shared, ents: &mut Entities, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, rid: u64) {
    // 開いている人がいる間は触らない（画面の中身と食い違わないように）
    if sessions.values().any(|s| s.entity_inv.is_some_and(|e| e.0 == rid)) {
        return;
    }
    let Some(x) = m.list.get_mut(&rid) else { return };
    let _dim = crate::game::dim::enter(x.dim);
    let t = &shared.tables;
    let size = if x.def().id == "minecraft:hopper_minecart" { 5 } else { super::ride::inventory_size(x).unwrap_or(5).max(1) };
    let inv = x.inv.get_or_insert_with(|| vec![None; size]);
    inv.resize(size, None);
    let b = [x.pos[0].floor() as i32, (x.pos[1] + 0.0625).floor() as i32, x.pos[2].floor() as i32];
    let mut did = false;
    // 1) 上の入れ物から 1 個
    if let Some((be, mut items)) = container_at(shared, [b[0], b[1] + 1, b[2]], None) {
        if let Some(k) = (0..items.len()).find(|&k| items[k].as_ref().is_some_and(|s| !s.is_empty() && slot_for(inv, s, t).is_some())) {
            let one = take_one(&mut items, k).unwrap();
            put_one(inv, &one, t);
            container_put(shared, [b[0], b[1] + 1, b[2]], be, &items);
            did = true;
        }
    } else {
        // 2) 上に落ちている物（箱の中と、その上 1 ブロック）
        let (px, py, pz, dim) = (x.pos[0], x.pos[1], x.pos[2], x.dim);
        let mut gone = vec![];
        for e in ents.items.values_mut() {
            if e.dim != dim || e.pickup_delay > 0 || (e.pos[0] - px).abs() > 0.75 || (e.pos[2] - pz).abs() > 0.75 || !(py - 0.25..=py + 1.5).contains(&e.pos[1]) {
                continue;
            }
            let mut n = 0;
            while e.stack.count > 0 && put_one(inv, &e.stack, t) {
                e.stack.count -= 1;
                n += 1;
            }
            if n > 0 {
                did = true;
                out.broadcast_later(crate::game::entities::take_item_actor(e.rid, rid));
                if e.stack.count == 0 {
                    gone.push(e.rid);
                }
            }
        }
        for g in gone {
            ents.items.remove(&g);
            crate::script::events::owner_gone(g);
            out.broadcast(sessions, &pk::remove_actor(g as i64), None);
        }
        out.flush_broadcasts(sessions);
    }
    // 3) レールの下のホッパーへ 1 個
    let below = [b[0], b[1] - 1, b[2]];
    if let Some((be, mut items)) = container_at(shared, below, Some("Hopper")) {
        if let Some(k) = (0..inv.len()).find(|&k| inv[k].as_ref().is_some_and(|s| slot_for(&items, s, t).is_some())) {
            let one = take_one(inv, k).unwrap();
            put_one(&mut items, &one, t);
            container_put(shared, below, be, &items);
            did = true;
        }
    }
    if did {
        x.persistent = true;
        if super::dbg() {
            let n: u32 = inv.iter().flatten().map(|s| s.count as u32).sum();
            eprintln!("トロッコ: ホッパー付き {rid} の中身 {n} 個");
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

    #[test]
    fn yaw_of_rails() {
        assert!((rail_yaw(2.0, 0.0) - 90.0).abs() < 1e-3);
        assert!(rail_yaw(0.0, 2.0).abs() < 1e-3 || (rail_yaw(0.0, 2.0) - 180.0).abs() < 1e-3);
    }
}
