//! ビーコン（画面・支払い・効果）。Java/統合版 Wiki の値にそろえる。
//! - 右クリックで画面（ContainerOpen の種類 13）。支払いの場所は UI の 27（入れ物 8 = BeaconPayment）。
//! - ItemStackRequest の BeaconPayment（主・副の効果）: 鉄・金・ダイヤ・エメラルドのインゴット/宝石・ネザライトのインゴットを 1 つ使う。
//!   選べる効果は段の数で決まる（1: 移動速度・採掘速度 / 2: 耐性・跳躍 / 3: 攻撃力 / 4: 副に再生か主の II）。
//! - ブロックエンティティ {id "Beacon", primary, secondary} に保存し、BlockActorData で見せる。
//! - 4 秒（80 tick）ごとに、段（下のピラミッド）と空（上のブロックが光を通す。岩盤は通す）を見る。動いていれば、
//!   10 + 10×段 マスの四角（上へは全部）の中の人に (9 + 2×段) 秒の効果を付ける。どの次元でも働く。
//! - 音: 動き出した・止まった（activate・deactivate）、動いている間 4 秒ごと（ambient）、効果を選んだ（power）。名前は公式の sounds.json と
//!   minecraft.wiki「Beacon」の統合版の表、鳴る時は Java 26.3 の BeaconBlockEntity（BDS では測っていない）。
//!   12/25 までは地上だけで、音は選んだ時の activate だけだった。
//!
//! 軽さ: 覚えるのは、ビーコンの入ったチャンクを読んだとき・置かれたとき（world/watch.rs）・開いた・払ったときだけ。
//! 見るのは 80 tick に 1 回、近くに人がいるビーコンだけ（同じ tick に固まらないよう、位置でずらす）。

use super::blocks::{sound, sound_near};
use super::effects;
use super::players::Outbox;
use super::session::{Session, Shared, State};
use crate::nethernet::server::ConnId;
use crate::proto::nbt::{Compound, Value};
use crate::world::watch::{self, Lamp};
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
    /// 前に見た時に動いていたか。まだ見ていなければ None（読み込んだだけでは、動き出した音を出さない）
    on: Option<bool>,
}

/// (次元, 位置) → 選んだ効果
static BEACONS: LazyLock<Mutex<HashMap<(i32, [i32; 3]), Beacon>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// 選んだ効果を覚える（動いているかは変えない）
fn choose(p: [i32; 3], primary: i32, secondary: i32) -> Beacon {
    let mut all = BEACONS.lock().unwrap();
    let b = all.entry((super::dim::current(), p)).or_default();
    (b.primary, b.secondary) = (primary, secondary);
    *b
}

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

/// 上が空まで光を通す（ガラスなどは通す。光を止めるブロックがあれば false）。岩盤は通す（ネザーの天井の下でも働く。minecraft.wiki「Beacon」）
fn sees_sky(shared: &Shared, p: [i32; 3]) -> bool {
    ((p[1] + 1)..crate::world::terrain_gen::y_cur().1).all(|y| {
        let h = get(shared, [p[0], y, p[2]]);
        h == shared.air || shared.tables.blocks.get(&h).is_none_or(|b| b.diffuse.unwrap_or(15) < 15) || name(shared, h) == "minecraft:bedrock"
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
    let chosen = |k: &str| be.as_ref().and_then(|c| c.int(k)).unwrap_or(0) as i32;
    let b = choose(p, chosen("primary"), chosen("secondary"));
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
    let nbt = be_of(p, choose(p, primary, secondary));
    if let Some(w) = shared.world() {
        w.set_block_entity(p, Some(nbt.clone()), &shared.blocks, shared.fallback_block);
    }
    out.broadcast(sessions, &super::blocks::block_actor_data(p, &nbt), None);
    out.broadcast(sessions, &sound("beacon.power", p, -1), None);
    if std::env::var_os("KARO_DEBUG").is_some() {
        eprintln!("ビーコン: {:?} 段 {l} 主 {primary} 副 {secondary}", p);
    }
    true
}

/// 近く（200 ブロック）にいる
fn near(s: &Session, d: i32, p: [i32; 3]) -> bool {
    s.state == State::InGame && s.dim == d && (s.position[0] - p[0] as f32).abs() < 200.0 && (s.position[2] - p[2] as f32).abs() < 200.0
}

/// 80 tick のうちの、見る番
fn turn(p: [i32; 3]) -> u64 {
    (p[0].wrapping_mul(31) ^ p[1].wrapping_mul(7) ^ p[2].wrapping_mul(17)).rem_euclid(80) as u64
}

/// 読んだチャンクの物と、置かれた物を覚える。壊された物は忘れる（動いていたら、止まった音）
fn learn(shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| watch::lamp_rid(watch::BEACON, shared.blocks.default_of("minecraft:beacon").map_or(0, |b| b.network_hash)));
    let (chunks, news) = watch::lamp_take(watch::BEACON);
    if chunks.is_empty() && news.is_empty() {
        return;
    }
    let mut all = BEACONS.lock().unwrap();
    for (d, cx, cz) in chunks {
        let Some(w) = shared.world_in(d) else { continue };
        for be in w.block_entities_in(cx, cz, &shared.blocks, shared.fallback_block).iter().filter(|b| b.str("id") == Some("Beacon")) {
            let (Some(x), Some(y), Some(z)) = (be.int("x"), be.int("y"), be.int("z")) else { continue };
            let b = all.entry((d, [x as i32, y as i32, z as i32])).or_default();
            (b.primary, b.secondary) = (be.int("primary").unwrap_or(0) as i32, be.int("secondary").unwrap_or(0) as i32);
        }
    }
    for (d, p, what) in news {
        if what != Lamp::Gone {
            // 選んだ効果つきで置かれた物（/structure load・/clone）もある。12/25 までは、チャンクを読み直すか画面を開くまで効果が出なかった
            let be = shared.world_in(d).and_then(|w| w.block_entity(p, &shared.blocks, shared.fallback_block)).filter(|b| b.str("id") == Some("Beacon"));
            let chosen = |k: &str| be.as_ref().and_then(|c| c.int(k)).unwrap_or(0) as i32;
            let b = all.entry((d, p)).or_insert(Beacon { on: (what == Lamp::Put).then_some(false), ..Default::default() });
            (b.primary, b.secondary) = (chosen("primary"), chosen("secondary"));
        } else if all.remove(&(d, p)).is_some_and(|b| b.on == Some(true)) {
            let _dim = super::dim::enter(d);
            out.broadcast(sessions, &sound("beacon.deactivate", p, -1), None);
        }
    }
}

/// 毎 tick（main から）。読んだチャンクのビーコンを覚え、80 tick ごとに効果を配る。
pub fn tick(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, now: u64) {
    learn(shared, sessions, out);
    BEACONS.lock().unwrap().retain(|&(d, p), b| {
        if turn(p) != now % 80 || !sessions.values().any(|s| near(s, d, p)) {
            return true;
        }
        let _dim = super::dim::enter(d);
        if !name(shared, get(shared, p)).ends_with("beacon") {
            return false;
        }
        let l = levels(shared, p);
        let on = l > 0 && sees_sky(shared, p);
        if b.on.is_some_and(|was| was != on) {
            out.broadcast(sessions, &sound(if on { "beacon.activate" } else { "beacon.deactivate" }, p, -1), None);
        }
        b.on = Some(on);
        if on {
            sound_near("beacon.ambient", [p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5], 32.0, sessions, out);
            if b.primary != 0 {
                give(sessions, d, p, l, *b);
            }
        }
        true
    });
}

/// 四角の中か（x か z の 1 つ）。1 段で南と東へ 20・北と西へ 21 マス（minecraft.wiki「Beacon」の統合版の表）。BDS 1.26.70.3 の 1 段
/// （12/25 bp/KaroMsC2）: 角から +20.9・-20.5 の人に付き、+21.4 の人に付かない。2〜4 段（KaroMsC3）も同じ形で、角から r（30・40・50）+0.9 と -r-0.5 で付き、
/// +r+1.4 と -r-1.2 で付かない。前は r+0.3 まで
fn within(a: f32, corner: i32, l: i32) -> bool {
    (a - corner as f32).abs() < 11.0 + 10.0 * l as f32
}

/// 範囲の人へ効果を付ける
fn give(sessions: &mut HashMap<ConnId, Session>, d: i32, p: [i32; 3], l: i32, b: Beacon) {
    let ticks = (9 + 2 * l) * 20;
    let amp = if l >= 4 && b.secondary == b.primary { 1 } else { 0 };
    for s in sessions.values_mut() {
        if !near(s, d, p) || s.dead || !within(s.position[0], p[0], l) || !within(s.position[2], p[2], l) || s.position[1] < p[1] as f32 - 10.0 - 10.0 * l as f32 {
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

#[cfg(test)]
mod tests {
    use super::*;

    /// 1 段: 角が 0 のビーコンから、南と東は 20 マス先まで・北と西は 21 マス先まで
    #[test]
    fn square_from_the_corner() {
        assert!(within(20.9, 0, 1) && !within(21.4, 0, 1));
        assert!(within(-20.5, 0, 1) && !within(-21.1, 0, 1));
        assert!(within(50.9, 0, 4) && !within(51.1, 0, 4));
    }
}
