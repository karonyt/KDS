//! ウーパールーパー: 死んだふりと再生（axolotl.json の behavior.play_dead）・水の外で乾く（drying_out_timer）。
//!
//! - 死んだふり: 水の中で傷つくと 1/3 で、傷が 0〜2 の乱数より大きければ 10 秒沈んで動かず、再生 I が付く。体力が 8 を下回れば必ず
//!   （force_below_health 8・random_start_chance 0.33・random_damage_range 0〜2・duration 10・apply_regeneration。minecraft.wiki「Axolotl」）。
//!   BDS 1.26.70.3（12/25 bp/KaroGt2）: 体力 14 で傷 1 は 41 回に 3 回・2 は 13 回に 1 回・3 は 13 回に 4 回（どれも 1/3 × くじの割合に合う）・
//!   傷 7（残り 7）は 13 回とも。火と飛び道具の 1 は 0 回。次の tick に再生 I（200 tick。すぐ 1 回復）が付き、約 200 tick 動かない
//!   その間は、水の敵（ドラウンド・ガーディアン）に狙われない（wiki: Hostile aquatic mobs ignore healing axolotls）
//! - 乾く: 水にも雨にも触れずに 300 秒たつと、無敵時間ごとに 1 ずつ傷つく。水か雨に触れると初めから数え直す。水の瓶が当たると 90 秒ぶん戻る。
//!   残りは BDS と同じ名前（TicksRemainingUntilDryOut。minecraft.wiki「Bedrock Edition level format/Entity format」）で残す

use super::ai::Ctx;
use super::newmob::set_flag;
use super::*;

pub const ID: &str = "minecraft:axolotl";
/// 死んだふりの印（FlagsTwo 98）
const F_PLAYING_DEAD: u32 = 98;
const PLAY: u64 = 200;
const DRY: u32 = 6000;
const BOTTLE: u32 = 1800;

#[derive(Default, Clone, Copy, Debug)]
pub struct State {
    /// 死んだふりの終わり（age。0 = していない）
    play: u64,
    /// 始めたばかり（再生を付けるのは次の tick）
    begun: bool,
    /// 水の外で過ごした tick と、最後に数えた時（世界の tick）
    dry: u32,
    seen: u64,
    /// この前の tick に水の中だったか
    wet: bool,
}

/// 死んだふりの間か
pub(super) fn playing(m: &Mob) -> bool {
    m.ai.axo.play > m.age
}

/// 死んだふりを始めるか。roll は 0〜1 の乱数、die は 0〜2 の乱数（どちらも random_start_chance・random_damage_range のくじ）
fn starts(left: f32, dmg: f32, roll: f32, die: i32) -> bool {
    left > 0.0 && (left < 8.0 || roll < 0.33 && (die as f32) < dmg)
}

/// 傷ついた（Mob::hurt_inner。left は残りの体力）
pub(super) fn hurt(m: &mut Mob, dmg: f32, cause: &str) {
    if !m.ai.axo.wet || playing(m) || !matches!(cause, "contact" | "entity_attack" | "entity_explosion" | "magic" | "projectile" | "thorns" | "wither") {
        return;
    }
    let mut r = Rng::new();
    let (roll, die) = (r.f32(), r.range(0, 2));
    if starts(m.health, dmg, roll, die) {
        // 再生は tick で付ける（ここでは傷の途中）
        m.ai.axo.play = m.age + PLAY;
        m.ai.axo.begun = true;
    }
}

/// 毎 tick の考えの頭（ai::think）。true なら、ほかの考えをしない
pub(super) fn think(m: &mut Mob, _c: &mut Ctx) -> bool {
    if m.def().id != ID || !playing(m) {
        return false;
    }
    m.ai.goal = None;
    m.ai.path.clear();
    m.ai.target = None;
    m.ai.panic_until = 0;
    true
}

/// 体の動きのあと、毎 tick。wet = 水の中・rain = 雨に当たっている。true なら乾いて倒れた
pub(super) fn tick(m: &mut Mob, now: u64, wet: bool, rain: impl FnOnce(&Mob) -> bool, out: &mut Outbox) -> bool {
    m.ai.axo.wet = wet;
    let play = playing(m);
    if std::mem::take(&mut m.ai.axo.begun) {
        m.add_effect(crate::game::effects::REGENERATION, 0, PLAY as i32, true, out);
    }
    set_flag(m, F_PLAYING_DEAD, play);
    if wet {
        m.ai.axo.dry = 0;
        m.ai.axo.seen = now;
        return false;
    }
    // 間引かれている間（人から 24 より遠い）も同じ速さで数える
    let went = now.saturating_sub(m.ai.axo.seen).clamp(1, 4) as u32;
    m.ai.axo.seen = now;
    if m.age % 10 == 0 && rain(m) {
        m.ai.axo.dry = 0;
        return false;
    }
    m.ai.axo.dry = (m.ai.axo.dry + went).min(DRY);
    m.ai.axo.dry >= DRY && m.hurt(1.0, &Hit { player: None, fire: false, from: None, kb: 0.0, cause: "none" }, out) > 0.0 && m.health <= 0.0
}

/// 水の瓶が当たった
pub(super) fn splashed(m: &mut Mob) {
    m.ai.axo.dry = m.ai.axo.dry.saturating_sub(BOTTLE);
}

pub(super) fn save(m: &Mob, c: &mut Compound) {
    if m.def().id == ID {
        c.insert("TicksRemainingUntilDryOut", Value::Int((DRY - m.ai.axo.dry) as i32));
    }
}

pub(super) fn load(m: &mut Mob, c: &Compound) {
    if m.def().id == ID {
        m.ai.axo.dry = c.int("TicksRemainingUntilDryOut").map_or(0, |t| DRY - (t.clamp(0, DRY as i64) as u32));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plays_dead_by_the_table() {
        // 体力が 8 を下回れば必ず・倒れたらしない
        assert!(starts(7.0, 1.0, 0.99, 2));
        assert!(!starts(0.0, 9.0, 0.0, 0));
        // 8 以上は 0.33 のくじと、傷の大きさのくじの両方
        assert!(!starts(13.0, 1.0, 0.4, 0));
        assert!(starts(13.0, 1.0, 0.1, 0));
        assert!(!starts(13.0, 1.0, 0.1, 1));
        assert!(starts(11.0, 3.0, 0.1, 2));
    }
}
