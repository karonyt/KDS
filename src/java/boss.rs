//! ウィザー・ガーディアン・エルダーガーディアンを Java の人に同じに見せる（動きは game/mobs/wither.rs・guardian.rs）。
//! - ウィザー: target_a/b/c（3 つの頭が向く相手のエンティティ番号 = runtime id。0 = 無し）・inv（出てくる間の残り tick。
//!   Java の client は inv > 0 で膨らんで青く光る。鎧は体力が半分以下なら client が自分で描く）。
//! - ガーディアン: moving（トゲを引っ込める）・attack_target（レーザーの相手。client が溜めの線を描く）。
//! - エルダーの呪い: 統合版の LevelEvent 2006（ParticlesElderGuardianCurse）→ GAME_EVENT 10（GUARDIAN_ELDER_EFFECT・値 1）。
//! ボスバー（BossEvent）は display.rs がそのまま CLIENTBOUND_BOSS_EVENT へ直す。

use super::codec::W;
use super::data::JavaData;
use super::meta::Meta;
use crate::game::mobs::Mob;

/// mob の entity data（meta.rs の mob から。種類が違えば何もしない）
pub(crate) fn mob_meta(m: &mut Meta, java: &str, mb: &Mob) {
    match java {
        "wither" => {
            let (t, inv) = crate::game::mobs::wither::java(mb);
            m.int("target_a", t[0]).int("target_b", t[1]).int("target_c", t[2]).int("inv", inv);
            // 体力（Java の client は体力が最大の半分以下で鎧を描く。Java のウィザーの最大は 300 なので割合で直す）
            m.float("health", (mb.health / mb.def().health).clamp(0.0, 1.0) * 300.0);
        }
        "guardian" | "elder_guardian" => {
            let (moving, target) = crate::game::mobs::guardian::java(mb);
            m.boolean("moving", moving).int("attack_target", target);
        }
        _ => {}
    }
}

/// エルダーガーディアンの幽霊（GAME_EVENT 10）
pub(crate) fn elder_curse(data: &JavaData) -> W {
    let mut w = W::packet(data.pid("play", "clientbound", "CLIENTBOUND_GAME_EVENT"));
    w.u8(10).f32(1.0);
    w
}
