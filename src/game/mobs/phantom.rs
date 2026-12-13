//! ファントム（12/7）: 眠らない日数（TimeSinceRest）で湧く。BDS の spawn_rules にはあるが、自然の湧きでは出さない（spawn.rs）。
//!
//! - 数える: どの次元でも、生きていて眠っていないサバイバル・アドベンチャーの人は 1 tick に 1 増える（20 tick ごとにまとめて）。
//!   ベッドで眠っている間・死んでいる間は 0。保存はプレイヤーの NBT の TimeSinceRest（survival.rs）。
//! - 湧く（Java の PhantomSpawner）: 60〜120 秒ごとに、ピースフルでなく doinsomnia・domobspawning が true で、夜（13000〜23000）か雷雨のとき、
//!   地上にいるサバイバル・アドベンチャーの人で、海面（63）より上・頭の上が空で、TimeSinceRest が 72000（3 日）以上なら
//!   乱数(TimeSinceRest) ≥ 72000 の確率で、頭の上 20〜34・横 ±10 に 1〜(難しさ+1) 体。
//!
//! 軽さ: 20 tick に 1 回、人の数だけ。

use super::*;

/// 3 日（tick）。行動パックの minecraft:player に insomnia があればその days_until_insomnia × 24000
pub const INSOMNIA: i32 = 72000;

fn insomnia() -> i32 {
    crate::game::bp::entity::player_vals().insomnia_ticks
}

/// 試験用: 湧くか見る間隔（KARO_PHANTOM_TICKS）
fn test_every() -> Option<u64> {
    static V: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("KARO_PHANTOM_TICKS").ok().and_then(|v| v.parse().ok()))
}

/// 試験用: 眠っていない tick をこれより下にしない（KARO_SINCE_REST）
fn test_start() -> i32 {
    static V: std::sync::OnceLock<i32> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("KARO_SINCE_REST").ok().and_then(|v| v.parse().ok()).unwrap_or(0))
}

pub fn tick(m: &mut Mobs, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, rng: &mut Rng, difficulty: i32) {
    let now = m.tick;
    if now % 20 != 17 {
        return;
    }
    for s in sessions.values_mut() {
        if s.state != State::InGame {
            continue;
        }
        if s.dead || s.body.sleeping.is_some() {
            s.body.since_rest = 0;
        } else if matches!(s.game_mode, 0 | 2) {
            s.body.since_rest = s.body.since_rest.saturating_add(20).max(test_start());
        }
    }
    let every = |rng: &mut Rng| test_every().unwrap_or(1200 + rng.range(0, 1199) as u64);
    if m.phantom_at == 0 {
        m.phantom_at = now + every(rng);
    }
    if now < m.phantom_at {
        return;
    }
    m.phantom_at = now + every(rng);
    if difficulty == 0 || !shared.body.gamerules.bool("doinsomnia") || !shared.body.gamerules.bool("domobspawning") {
        return;
    }
    let time = shared.time.load(std::sync::atomic::Ordering::Relaxed).rem_euclid(24000);
    let thunder = shared.ws.weather.lock().map(|w| w.thunder).unwrap_or(false);
    if !(13000..23000).contains(&time) && !thunder {
        return;
    }
    let Some(&def) = tables().by_id.get("minecraft:phantom") else { return };
    let w = shared.world_in(0);
    let mut spawns = vec![];
    for s in sessions.values() {
        if s.state != State::InGame || s.dead || s.dim != 0 || !matches!(s.game_mode, 0 | 2) {
            continue;
        }
        let feet = [s.position[0], s.position[1] - 1.62, s.position[2]];
        let tsr = s.body.since_rest;
        if feet[1] < 63.0 || tsr < insomnia() {
            continue;
        }
        // 頭の上が空（いちばん上のブロックが足より下）
        let (bx, bz) = (feet[0].floor() as i32, feet[2].floor() as i32);
        let top = w.and_then(|w| w.top_y(bx, bz, &shared.blocks, shared.air, shared.fallback_block)).unwrap_or(crate::world::terrain_gen::y_cur().0);
        if top as f32 >= feet[1] + 0.5 {
            continue;
        }
        if rng.range(0, tsr.max(1)) < insomnia() {
            continue;
        }
        let n = 1 + rng.range(0, difficulty);
        let base = [feet[0] + rng.range(-10, 10) as f32, feet[1] + 20.0 + rng.range(0, 14) as f32, feet[2] + rng.range(-10, 10) as f32];
        for _ in 0..n {
            spawns.push(base);
        }
        eprintln!("ファントム: {} が {} tick 眠っていない → {n} 体 {:?}", s.identity.display_name, tsr, base);
    }
    let _dim = crate::game::dim::enter(0);
    for p in spawns {
        // karo の entitySpawn（before。script/kevents_dmg.rs）
        if crate::script::kevents_dmg::spawn_before(def, p, 0, "Natural") {
            continue;
        }
        m.spawn(shared, def, p, rng.f32() * 360.0, false);
    }
}
