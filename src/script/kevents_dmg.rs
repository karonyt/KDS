//! karo だけのイベント（担当 C: 傷・飛び道具・ワープ・湧き・チャンク）。番号は kevents.rs の kev! の C の節、JS は 99-karo.js の C の節。
//! 一覧は docs/karo-events.md の C の節。
//!
//! - `entityDamage`（before）: 防具・耐性で減らした後、体力を減らす直前（survival::hurt_inner・Mob::hurt_inner）。
//!   damage を書き換えられる（0 以下は取消と同じ）。殴った物（weapon）・クリティカルは、殴る所（combat::attack・mobs::player_attack・矢）が `hit` で置く。
//! - `projectileHit`（before）: 矢など（mobs/arrows.rs）・投げ物（mobs/thrown.rs）が当たる直前。取消すると、その場で消える（傷・効果・ワープなし）。
//! - `playerWarp`（before・after）: エンダーパール（thrown.rs の land）・コーラスフルーツ（survival.rs の consume）で飛ぶ前と後。
//! - `playerPortal`（before）: ネザーゲート・エンドポータル・エンドゲートウェイで移る直前（game/dimension.rs の tick）。
//! - `entitySpawn`（before）: 湧く入口（自然・スポナー・卵・繁殖・コマンド）で、出す前（spawn_ex より前）。
//! - `chunkLoad`・`chunkUnload`（after）: モブの tick がチャンクを読み込んだ・手放した瞬間（mobs::tick の loaded）。
//!
//! どれも購読が無ければ `wants` のビットを 1 つ見るだけ（JSON も作らない）。

use super::events::{conn_desc, mdesc, pdesc, peek_damager};
use super::kevents::{after, before, cancelled, wants, K};
use super::*;
use serde_json::{json, Value as J};

thread_local! {
    /// 次の傷の殴った物・クリティカル: (殴られる runtime id, 殴った物, クリティカル)
    static HIT: RefCell<Option<(u64, J, bool)>> = const { RefCell::new(None) };
}

/// entityDamage を購読しているか（events.rs の damager・attack が傷の相手を置くか決める）
#[inline]
pub fn wants_damage() -> bool {
    wants(K::DAMAGE_B)
}

/// 殴る所から: 次に victim が受ける傷の殴った物（ItemStack の JSON。素手は Null）とクリティカル
pub fn hit(victim: u64, weapon: impl FnOnce() -> J, critical: bool) {
    if wants(K::DAMAGE_B) {
        let w = weapon();
        HIT.with(|h| *h.borrow_mut() = Some((victim, w, critical)));
    }
}

/// 殴り終わった（events::clear_damager から）
pub fn clear_hit() {
    HIT.with(|h| {
        if h.borrow().is_some() {
            *h.borrow_mut() = None;
        }
    });
}

fn take_hit(victim: u64, cause: &str) -> (J, bool) {
    let h = HIT.with(|h| h.borrow_mut().take());
    match h {
        Some((v, w, c)) if v == victim && matches!(cause, "entityAttack" | "projectile") => (w, c),
        _ => (J::Null, false),
    }
}

fn damage_before(e: J, victim: u64, raw: f32, dmg: f32, cause: &str, fallback_by: impl FnOnce() -> J) -> Option<f32> {
    let (by, proj) = peek_damager().unwrap_or_else(|| (fallback_by(), None));
    let (weapon, crit) = take_hit(victim, cause);
    let r = before(K::DAMAGE_B, json!({ "e": e, "damage": dmg, "raw": raw, "cause": cause, "by": by, "proj": proj, "weapon": weapon, "crit": crit }));
    if cancelled(&r) {
        return None;
    }
    let d = r.and_then(|j| j["damage"].as_f64()).map(|d| d as f32).unwrap_or(dmg);
    (d.is_finite() && d > 0.0).then_some(d)
}

/// プレイヤーが受ける傷（survival::hurt_inner。raw = 減らす前、dmg = 防具・耐性で減らした後）。None = 受けない
pub fn player_damage(s: &Session, raw: f32, dmg: f32, key: &str) -> Option<f32> {
    if !wants(K::DAMAGE_B) || dmg <= 0.0 {
        return Some(dmg);
    }
    damage_before(pdesc(s), s.runtime_id, raw, dmg, super::events::cause_of_key(key), || J::Null)
}

/// モブが受ける傷（Mob::hurt_inner。防具・damage_sensor の後）。None = 受けない
pub fn mob_damage(m: &crate::game::mobs::Mob, raw: f32, dmg: f32, cause: &str, player: Option<ConnId>) -> Option<f32> {
    if !wants(K::DAMAGE_B) || dmg <= 0.0 {
        return Some(dmg);
    }
    let cause = super::events::camel(cause);
    damage_before(mdesc(m), m.rid, raw, dmg, &cause, || player.map(conn_desc).unwrap_or(J::Null))
}

// ---- 飛び道具 ----

/// projectileHit を購読しているか
#[inline]
pub fn wants_projectile() -> bool {
    wants(K::PROJ_B)
}

/// 飛び道具が当たる直前。取消なら true（呼び手はその場で消す）。entity か block（ブロックの写し・面 0〜5）のどちらか
pub fn projectile_before(proj: J, source: J, dim: i32, at: [f32; 3], vel: [f32; 3], entity: Option<J>, block: Option<(J, i32)>) -> bool {
    if !wants(K::PROJ_B) {
        return false;
    }
    let (b, face) = match block {
        Some((b, f)) => (b, J::from(f)),
        None => (J::Null, J::Null),
    };
    cancelled(&before(K::PROJ_B, json!({ "proj": proj, "src": source, "d": dim, "l": at, "v": vel, "hit": entity.unwrap_or(J::Null), "block": b, "face": face })))
}

// ---- ワープ（パール・コーラスフルーツ）----

/// 飛ぶ前（to は足の位置。JS が toLocation を書き換えたら変える）。取消なら true
pub fn warp_before(s: &Session, to: &mut [f32; 3], cause: &str) -> bool {
    if !wants(K::WARP_B) {
        return false;
    }
    let from = [s.position[0], s.position[1] - 1.62, s.position[2]];
    let r = before(K::WARP_B, json!({ "player": pdesc(s), "from": from, "to": *to, "d": s.dim, "cause": cause }));
    if cancelled(&r) {
        return true;
    }
    if let Some(t) = r.as_ref().and_then(|j| j["to"].as_array()) {
        let v: Vec<f32> = t.iter().filter_map(|x| x.as_f64()).map(|x| x as f32).collect();
        if v.len() == 3 && v.iter().all(|x| x.is_finite()) {
            *to = [v[0], v[1], v[2]];
        }
    }
    false
}

/// 飛んだあと（from・to は足の位置）
pub fn warped(s: &Session, from: [f32; 3], to: [f32; 3], cause: &str) {
    if wants(K::WARP) {
        after(K::WARP, json!({ "player": pdesc(s), "from": from, "to": to, "d": s.dim, "cause": cause }));
    }
}

// ---- ポータル ----

/// ポータルで次元を移る前（portal: Nether・End・EndGateway）。取消なら true
pub fn portal_before(s: &Session, to: i32, portal: &str) -> bool {
    wants(K::PORTAL_B) && cancelled(&before(K::PORTAL_B, json!({ "player": pdesc(s), "from": s.dim, "to": to, "portal": portal })))
}

// ---- 湧く ----

/// entitySpawn（before）を購読しているか
#[inline]
pub fn wants_spawn() -> bool {
    wants(K::SPAWN_B)
}

/// モブを出す前（def は mobs::tables().defs の番号・pos は足の位置）。取消なら true（呼び手は出さない）
/// cause: Natural・Spawner・SpawnEgg・Born・Command
pub fn spawn_before(def: usize, pos: [f32; 3], dim: i32, cause: &str) -> bool {
    if !wants(K::SPAWN_B) {
        return false;
    }
    let t = &crate::game::mobs::tables().defs[def].id;
    cancelled(&before(K::SPAWN_B, json!({ "t": t, "l": pos, "d": dim, "cause": cause })))
}

// ---- チャンク ----

/// モブの tick がチャンクを読み込んだ（load）・手放した（チャンク座標）
pub fn chunk(load: bool, dim: i32, x: i32, z: i32) {
    let k = if load { K::CHUNK_LOAD } else { K::CHUNK_UNLOAD };
    if wants(k) {
        after(k, json!({ "d": dim, "x": x, "z": z }));
    }
}
