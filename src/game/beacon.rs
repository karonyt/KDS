//! ビーコン（画面・支払い・効果）。Java/統合版 Wiki の値にそろえる。
//! - 右クリックで画面（ContainerOpen の種類 13）。支払いの場所は UI の 27（入れ物 8 = BeaconPayment）。
//! - ItemStackRequest の BeaconPayment（主・副の効果）: 鉄・金・ダイヤ・エメラルドのインゴット/宝石・ネザライトのインゴットを 1 つ使う。
//!   選べる効果は段の数で決まる（1: 移動速度・採掘速度 / 2: 耐性・跳躍 / 3: 攻撃力 / 4: 副に再生か主の II）。
//! - ブロックエンティティ {id "Beacon", primary, secondary} に保存し、BlockActorData で見せる。
//! - 4 秒（80 tick）ごとに、段（下のピラミッド）と空（上のブロックが光を通す）を見て、
//!   半径 10 + 10×段（高さは全部）の人に (9 + 2×段) 秒の効果を付ける。
//!
//! 軽さ: 覚えるのは、ビーコンの入ったチャンクを読んだとき（world/watch.rs の目印 "Beacon"）・開いた・払ったときだけ。
//! 見るのは 80 tick に 1 回、近くに人がいるビーコンだけ。今は地上だけ（コマンドブロックと同じ）。

use super::effects;
use super::players::Outbox;
use super::session::{Session, Shared, State};
use crate::nethernet::server::ConnId;
use crate::proto::nbt::{Compound, Value};
use crate::world::watch;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

/// ContainerOpen の種類（gophertunnel の ContainerTypeBeacon）
pub const CONTAINER_TYPE: u8 = 13;
/// 支払いの場所（UI の窓）
pub const PAYMENT_SLOT: usize = 27;

#[derive(Clone, Copy, Default)]
struct Beacon {
    primary: i32,
    secondary: i32,
}

static BEACONS: LazyLock<Mutex<HashMap<[i32; 3], Beacon>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// 支払いに使える物
pub fn is_payment(name: &str) -> bool {
    matches!(name, "minecraft:iron_ingot" | "minecraft:gold_ingot" | "minecraft:diamond" | "minecraft:emerald" | "minecraft:netherite_ingot")
}

/// その段で選べる主の効果か
fn primary_ok(id: i32, levels: i32) -> bool {
    match id {
        effects::SPEED | effects::HASTE => levels >= 1,
        effects::RESISTANCE | effects::JUMP_BOOST => levels >= 2,
        effects::STRENGTH => levels >= 3,
        _ => false,
    }
}

fn get(shared: &Shared, p: [i32; 3]) -> u32 {
    shared.world().and_then(|w| w.block_at(p, &shared.blocks, shared.air, shared.fallback_block)).unwrap_or(shared.air)
}

fn name(shared: &Shared, rid: u32) -> &str {
    shared.blocks.by_hash(rid).map(|b| b.name.as_str()).unwrap_or("")
}

/// 下のピラミッドの段（0〜4）
fn levels(shared: &Shared, p: [i32; 3]) -> i32 {
    let ok = |n: &str| matches!(n, "minecraft:iron_block" | "minecraft:gold_block" | "minecraft:diamond_block" | "minecraft:emerald_block" | "minecraft:netherite_block");
    for l in 1..=4 {
        let y = p[1] - l;
        for x in (p[0] - l)..=(p[0] + l) {
            for z in (p[2] - l)..=(p[2] + l) {
                if !ok(name(shared, get(shared, [x, y, z]))) {
                    return l - 1;
                }
            }
        }
    }
    4
}

/// 上が空まで光を通す（ガラスなどは通す。光を止めるブロックがあれば false）
fn sees_sky(shared: &Shared, p: [i32; 3]) -> bool {
    ((p[1] + 1)..crate::world::terrain_gen::y_cur().1).all(|y| {
        let h = get(shared, [p[0], y, p[2]]);
        h == shared.air || shared.tables.blocks.get(&h).is_none_or(|b| b.diffuse.unwrap_or(15) < 15)
    })
}

fn be_of(p: [i32; 3], b: Beacon) -> Compound {
    let mut c = Compound::new();
    c.insert("id", Value::String("Beacon".into()));
    c.insert("isMovable", Value::Byte(1));
    c.insert("primary", Value::Int(b.primary));
    c.insert("secondary", Value::Int(b.secondary));
    c.insert("x", Value::Int(p[0]));
    c.insert("y", Value::Int(p[1]));
    c.insert("z", Value::Int(p[2]));
    c
}

/// 開いた（覚えて、今の選択をクライアントへ見せる）
pub fn on_open(shared: &Shared, sessions: &HashMap<ConnId, Session>, id: ConnId, p: [i32; 3], out: &mut Outbox) {
    let Some(w) = shared.world() else { return };
    let be = w.block_entity(p, &shared.blocks, shared.fallback_block).filter(|b| b.str("id") == Some("Beacon"));
    let b = be.as_ref().map(|c| Beacon { primary: c.int("primary").unwrap_or(0) as i32, secondary: c.int("secondary").unwrap_or(0) as i32 }).unwrap_or_default();
    BEACONS.lock().unwrap().insert(p, b);
    if sessions.contains_key(&id) {
        out.push(id, super::blocks::block_actor_data(p, &be_of(p, b)));
    }
}

/// その位置のビーコンで、その主の効果を選べるか（支払いの前に session.rs が見る）
pub fn can_pay(shared: &Shared, p: [i32; 3], primary: i32) -> bool {
    p[1] >= crate::world::terrain_gen::y_cur().0 && name(shared, get(shared, p)).ends_with("beacon") && primary_ok(primary, levels(shared, p))
}

/// 払った（BeaconPayment）。選べない効果なら false（呼んだ側は何もしない）。
pub fn pay(shared: &Shared, sessions: &HashMap<ConnId, Session>, p: [i32; 3], primary: i32, secondary: i32, out: &mut Outbox) -> bool {
    if p[1] < crate::world::terrain_gen::y_cur().0 || !name(shared, get(shared, p)).ends_with("beacon") {
        return false;
    }
    let l = levels(shared, p);
    if !primary_ok(primary, l) {
        return false;
    }
    // 副: 4 段のときだけ。再生か、主と同じ（II）
    let secondary = if l >= 4 && (secondary == effects::REGENERATION || secondary == primary) { secondary } else { 0 };
    let b = Beacon { primary, secondary };
    BEACONS.lock().unwrap().insert(p, b);
    let nbt = be_of(p, b);
    if let Some(w) = shared.world() {
        w.set_block_entity(p, Some(nbt.clone()), &shared.blocks, shared.fallback_block);
    }
    out.broadcast(sessions, &super::blocks::block_actor_data(p, &nbt), None);
    out.broadcast(sessions, &super::blocks::sound("beacon.activate", p, 0), None);
    if std::env::var_os("KARO_DEBUG").is_some() {
        eprintln!("ビーコン: {:?} 段 {l} 主 {primary} 副 {secondary}", p);
    }
    true
}

/// 毎 tick（main から）。読んだチャンクのビーコンを覚え、80 tick ごとに効果を配る。
pub fn tick(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, now: u64) {
    if let Some(w) = shared.world() {
        for (cx, cz) in watch::beacon_take_loaded() {
            for be in w.block_entities_in(cx, cz, &shared.blocks, shared.fallback_block) {
                if be.str("id") != Some("Beacon") {
                    continue;
                }
                let (Some(x), Some(y), Some(z)) = (be.int("x"), be.int("y"), be.int("z")) else { continue };
                let b = Beacon { primary: be.int("primary").unwrap_or(0) as i32, secondary: be.int("secondary").unwrap_or(0) as i32 };
                BEACONS.lock().unwrap().insert([x as i32, y as i32, z as i32], b);
            }
        }
    }
    if now % 80 != 0 {
        return;
    }
    let list: Vec<([i32; 3], Beacon)> = BEACONS.lock().unwrap().iter().map(|(p, b)| (*p, *b)).collect();
    for (p, b) in list {
        if b.primary == 0 {
            continue;
        }
        // 近く（200 ブロック）に人がいなければ見ない
        let near = |s: &Session| s.state == State::InGame && s.dim == 0 && (s.position[0] - p[0] as f32).abs() < 200.0 && (s.position[2] - p[2] as f32).abs() < 200.0;
        if !sessions.values().any(near) {
            continue;
        }
        if !name(shared, get(shared, p)).ends_with("beacon") {
            BEACONS.lock().unwrap().remove(&p);
            continue;
        }
        let l = levels(shared, p);
        if l == 0 || !sees_sky(shared, p) {
            continue;
        }
        let range = 10.0 + 10.0 * l as f32;
        let ticks = (9 + 2 * l) * 20;
        let amp = if l >= 4 && b.secondary == b.primary { 1 } else { 0 };
        for s in sessions.values_mut() {
            if !near(s) || s.dead {
                continue;
            }
            let (dx, dz) = (s.position[0] - (p[0] as f32 + 0.5), s.position[2] - (p[2] as f32 + 0.5));
            if dx.abs() > range || dz.abs() > range || s.position[1] < p[1] as f32 - range {
                continue;
            }
            if primary_ok(b.primary, l) {
                s.add_effect(b.primary, amp, ticks, true);
            }
            if l >= 4 && b.secondary == effects::REGENERATION {
                s.add_effect(effects::REGENERATION, 0, ticks, true);
            }
        }
    }
}
