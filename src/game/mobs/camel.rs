//! ラクダの座り・立ち上がり（newmob.rs・ride.rs から呼ばれる）。camel.json の behavior.random_look_around_and_sit。
//!
//! - 何もしていない時にときどき座り、しばらくして立つ。座っている間は歩かず、体の箱が低い（大人 0.945・子供 0.944）。
//! - 殴られて逃げる・サボテンで誘われる・人が乗る・鞍が変わると、待たずに立つ（BDS 1.26.70.3・par/cam2b・cam3b。攻めた人のいない傷では立たない）。
//! - 頭の上を石やガラスでふさいでも立つ（par/cam2b・cam3b。minecraft.wiki の「立てない」とは違い、BDS の方に合わせる）。
//! - 音のパケットは送らない（BDS は座る時も立つ時も送らない。鳴らすのはクライアント）。
//! - 座っているかは保存の Sitting（tame.rs の X::sit と同じ所）。

use super::ai::{dist2, Ctx};
use super::newmob::{set_flag, Special};
use super::*;

const F_SITTING: u32 = 24;
/// 座っている時の高さ（大人・子供。camel.json の collision_box と、BDS 1.26.70.3 の par/cam1b の metadata 54）
const LOW: [f32; 2] = [0.945, 0.944];
/// 見回す回数（min/max_look_count）と 1 回の長さ（min/max_look_time。tick）
const LOOKS: (i32, i32) = (2, 5);
const LOOK: (i32, i32) = (80, 100);
/// 座り始める見込み（1 tick に。probability 0.001。par/cam2b・cam3b: サボテンを出すまでに 9760 頭 tick で 9 回）
const ONE_IN: u64 = 1000;

/// 座っている時の体の高さ（座っていなければ None。life.rs の raw_size から）
pub(super) fn low(m: &Mob) -> Option<f32> {
    (m.ai.x.sit && m.def().special == Special::Camel).then(|| LOW[m.is_baby() as usize])
}

fn pose(m: &mut Mob, sit: bool) {
    m.ai.x.sit = sit;
    set_flag(m, F_SITTING, sit);
    m.meta_dirty = true;
}

/// 立つ（人が乗った時。ride.rs から）
pub(super) fn mounted(m: &mut Mob) {
    if m.def().special == Special::Camel && m.ai.x.sit {
        pose(m, false);
    }
}

/// 座る長さ
fn length(rng: &mut Rng) -> u64 {
    (0..rng.range(LOOKS.0, LOOKS.1)).map(|_| rng.range(LOOK.0, LOOK.1) as u64).sum()
}

/// 立ちたいか（時間が来た・逃げる・誘われる）
fn wants_up(age: u64, until: u64, panic_until: u64, tempted: bool) -> bool {
    age >= until || panic_until > age || tempted
}

fn tempted(m: &Mob, c: &Ctx) -> bool {
    let Some((items, _)) = m.def().tempt.as_ref() else { return false };
    let e = m.eye();
    c.players.iter().any(|p| !p.held.is_empty() && items.iter().any(|i| *i == p.held) && dist2(e, p.eye) < 100.0)
}

/// 座っていれば true（ほかの動きをしない）
pub(super) fn think(m: &mut Mob, c: &mut Ctx) -> bool {
    if !m.ai.x.sit {
        let busy = m.love > 0 || m.ai.panic_until > m.age || !m.on_ground;
        if busy || c.rng.next() % ONE_IN != 0 || tempted(m, c) || super::physics::in_water(c.t, c.sh, m.pos, m.size().1) {
            return false;
        }
        m.ai.x.until = m.age + length(c.rng);
        m.ai.x.flag = m.saddled;
        pose(m, true);
        super::sculk::vibrate(m.dim, m.pos, None, super::sculk::VKind::Step);
    } else {
        // 読み直した直後（until は保存しない）
        if m.ai.x.until == 0 {
            m.ai.x.until = m.age + length(c.rng);
            m.ai.x.flag = m.saddled;
        }
        if m.ai.x.flag != m.saddled || wants_up(m.age, m.ai.x.until, m.ai.panic_until, tempted(m, c)) {
            pose(m, false);
            m.ai.x.until = 0;
            super::sculk::vibrate(m.dim, m.pos, None, super::sculk::VKind::Step);
            return false;
        }
    }
    m.ai.goal = None;
    m.ai.path.clear();
    m.vel[0] = 0.0;
    m.vel[2] = 0.0;
    super::ai::look_near(m, c);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 立つ時() {
        assert!(!wants_up(10, 100, 0, false));
        assert!(wants_up(100, 100, 0, false));
        assert!(wants_up(10, 100, 50, false));
        assert!(wants_up(10, 100, 0, true));
    }
}
