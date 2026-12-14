//! 世界の出現地点へ出る位置（gamerule spawnradius・安全な地面）。
//!
//! BDS 1.26.70.3 と比べた（12/13 普通の地形・種 1234・bot で kill → リスポーンを繰り返した。/srv/bulk/work/spawnr）:
//! - spawnradius の既定は 10。ベッド・アンカー・/spawnpoint が無くて世界の出現地点へ生き返るときだけ散らばる。
//!   128 にすると中心から ±96 まで離れた所へ出た（10 回中 5 回測った分）。初めて入ったときは散らばらない（128 でも全員同じ所）。
//! - 散らばるときは /setworldspawn の高さを使わず、その列の地面の上に足を置く（Y=150 の空中に決めても 20 なら地面へ）。
//! - spawnradius 0 なら /setworldspawn の高さのまま（Y=150 なら空中に出た）。
//! - 地面: 上から見て最初に当たり判定のあるブロックの 1 つ上。草・花など当たり判定の無い物は通り抜ける
//!   （KDS は「空気でない最初のブロック」の上にしていて、草の上＝1 マス宙に浮いていた）。
//! - 初めて入るとき /setworldspawn の高さがあれば、そこから下の地面へ（水の中なら水の底）。
//!
//! 散らばる形（正方形か円か）は測った数が少なく分からない。ここでは正方形（Java と同じ）にした。
//! 地形がまだ無いチャンクは、その場で作ってから地面を探す（作れない＝地図の外なら別の所を選ぶ）。
use super::session::Shared;
use crate::game::items::Rng;
use crate::world::bedrock::ChunkPos;

/// 1 回の生き返りで、まだ無いチャンクをその場で作ってよい数（重い。作れなかった所は飛ばす）
const MAX_GEN: u32 = 2;
/// 散らばる所を選び直す回数
const TRIES: u32 = 16;

/// 足を置ける高さ。(x, z) の列を from（無ければ世界の天井）から下へ見て、最初に当たり判定のあるブロックの 1 つ上。
/// 戻り値の bool は「安全」（液体・溶岩・マグマ・サボテン・火などの上ではない）。地形が無ければ None。
pub fn ground_in(w: &crate::world::source::KwfWorld, shared: &Shared, x: i32, z: i32, from: Option<i32>) -> Option<(i32, bool)> {
    let (lo, hi) = crate::world::terrain_gen::y_range(0);
    let top = from.map(|f| f.min(hi - 1)).unwrap_or(hi - 1);
    let mut y = top;
    while y >= lo {
        let rid = w.block_at([x, y, z], &shared.blocks, shared.air, shared.fallback_block)?;
        if rid != shared.air {
            let name = super::blocks::state::short(&shared.blocks, rid);
            let name = name.strip_prefix("minecraft:").unwrap_or(name);
            if matches!(name, "water" | "flowing_water" | "lava" | "flowing_lava") {
                // 水・溶岩の上（水は通り抜けて底に足を置ける。危ないので選び直す目印だけ付ける）
                let bottom = ground_in(w, shared, x, z, Some(y - 1)).map(|g| g.0).unwrap_or(y + 1);
                return Some((bottom, false));
            }
            let solid = shared.tables.blocks.get(&rid).map(|b| !b.boxes.is_empty()).unwrap_or(true);
            if solid {
                let bad = matches!(name, "magma" | "cactus" | "fire" | "soul_fire" | "campfire" | "soul_campfire" | "sweet_berry_bush" | "powder_snow" | "wither_rose" | "pointed_dripstone");
                return Some((y + 1, !bad));
            }
        }
        y -= 1;
    }
    None
}

fn overworld(shared: &Shared) -> Option<&crate::world::source::KwfWorld> {
    shared.worlds.get(super::dim::idx(super::dim::OVERWORLD))
}

/// チャンクがあるか。無ければ（budget が残っていれば）その場で作る
fn ensure_chunk(w: &crate::world::source::KwfWorld, shared: &Shared, x: i32, z: i32, budget: &mut u32) -> bool {
    let pos = ChunkPos { x: x >> 4, z: z >> 4, dim: 0 };
    if w.has_chunk(pos, &shared.blocks, shared.fallback_block) {
        return true;
    }
    if *budget == 0 {
        return false;
    }
    *budget -= 1;
    crate::worldgen::server::generate_now(w, &shared.blocks, shared.fallback_block, pos.x, pos.z)
}

/// 世界の出現地点（ブロック）。/setworldspawn → level.dat → 起動時に決めた所
fn center(shared: &Shared) -> ([i32; 3], bool) {
    if let Some(p) = shared.ws.world_spawn.lock().unwrap().filter(|p| super::world_state::sane_block(*p)) {
        return (p, true);
    }
    let s = shared.spawn;
    ([s[0].floor() as i32, (s[1] - 1.62).floor() as i32, s[2].floor() as i32], false)
}

pub fn spawn_radius(shared: &Shared) -> i32 {
    match shared.body.gamerules.get("spawnradius") {
        Some(super::survival::RuleValue::Int(i)) => i.clamp(0, 10_000),
        _ => 10,
    }
}

/// 世界の出現地点へ生き返る位置（目の高さ）。spawnradius が 0 なら None（今までどおり出現地点そのまま）
pub fn around_world_spawn(shared: &Shared, rng: &mut Rng) -> Option<[f32; 3]> {
    let r = spawn_radius(shared);
    if r <= 0 {
        return None;
    }
    let w = overworld(shared)?;
    let (c, _) = center(shared);
    let mut budget = MAX_GEN;
    for _ in 0..TRIES {
        let x = c[0] + rng.below(2 * r + 1) - r;
        let z = c[2] + rng.below(2 * r + 1) - r;
        if !ensure_chunk(w, shared, x, z, &mut budget) {
            continue;
        }
        if let Some((y, true)) = ground_in(w, shared, x, z, None) {
            return Some([x as f32 + 0.5, y as f32 + 1.62, z as f32 + 0.5]);
        }
    }
    // どこも安全でない（海の上など）: 中心の地面（無ければ出現地点のまま）
    let mut budget = 1;
    if ensure_chunk(w, shared, c[0], c[2], &mut budget) {
        if let Some((y, _)) = ground_in(w, shared, c[0], c[2], None) {
            return Some([c[0] as f32 + 0.5, y as f32 + 1.62, c[2] as f32 + 0.5]);
        }
    }
    None
}

/// 初めて入る人の位置（目の高さ）。/setworldspawn の高さがあれば、そこから下の地面へ（BDS も下へ落とした）。
/// 散らばらない（BDS 1.26.70.3: spawnradius 128 でも初めて入った 3 人は同じ所）
pub fn first_join(shared: &Shared) -> [f32; 3] {
    let base = super::world_state::spawn_point(shared.spawn, &shared.ws, None);
    let (c, explicit) = center(shared);
    if !explicit {
        return base;
    }
    let Some(w) = overworld(shared) else { return base };
    let mut budget = 1;
    if !ensure_chunk(w, shared, c[0], c[2], &mut budget) {
        return base;
    }
    match ground_in(w, shared, c[0], c[2], Some(c[1])) {
        Some((y, _)) => [base[0], y as f32 + 1.62, base[2]],
        None => base,
    }
}
