//! ヴェックス: ふだんはまわりへゆっくり漂い、相手が 2〜3 の間にいる時だけ突き、1 回当てたらまた漂う。
//!
//! - 突く条件は behavior.charge_attack の既定（vex.json は priority だけ）: min_distance 2・max_distance 3・success_rate 0.1428
//!   （learn.microsoft.com の Entity Documentation - minecraft:behavior.charge_attack）。
//! - 漂い方・加速は Java の Vex（VexMoveControl・VexChargeAttackGoal・VexRandomMoveGoal）: 横 ±7・縦 ±5 の空いた所へ 0.25、突く時は 1.0、
//!   行き先へ 1 tick に 0.05×速さ ずつ加速（空気の抵抗 0.91 は mod.rs）。
//! - BDS 1.26.70.3（12/23）: 人へ 290 tick に 0〜2 回・村人へ 800 tick に 0〜1 回・ゴーレムへ 0〜5 回で、離れて漂っていく（相手まで 10〜17）。
//!   前の KDS は張り付いて 60 tick ごとに必ず刺した。

use super::ai::{self, Ctx};
use super::*;

const CHARGING: u8 = 2;

pub(super) fn think(m: &mut Mob, c: &mut Ctx, target: Option<PlayerView>) {
    m.ai.goal = None;
    m.ai.path.clear();
    let d = m.def();
    let mut target = target;
    if target.is_none() && (m.age == 6 || m.age > 6 && (c.tick + m.rid) % 10 == 0) {
        target = ai::find_player(m, c, d.follow, d.must_see).cloned();
        m.ai.target = target.as_ref().map(|p| p.id);
    }
    m.ai.look_at = target.as_ref().map(|p| p.eye);
    if m.ai.x.st == CHARGING {
        match &target {
            Some(p) if m.ai.x.spot.is_some() => {
                let r = d.width / 2.0 + p.half;
                if (p.feet[0] - m.pos[0]).abs() < r && (p.feet[2] - m.pos[2]).abs() < r && m.pos[1] < p.eye[1] + 0.2 && m.pos[1] + d.height > p.feet[1] {
                    c.actions.push(Action::Melee { mob: m.rid, target: p.id, dmg: d.attack });
                    charge(m, false);
                } else if ai::dist2(m.pos, p.eye) < 9.0 {
                    m.ai.x.spot = Some(p.eye);
                }
            }
            _ => charge(m, false),
        }
    } else {
        // 漂っている途中でも、2〜3 に入れば突く（BDS 1.26.70.3: 行商人へ 3.5 で 40 tick 何もせず、2.9 に寄って 3 tick 後に当てた）
        let near = target.as_ref().filter(|p| (4.0..=9.0).contains(&ai::dist2(m.pos, p.feet)));
        if let Some(p) = near.filter(|_| c.rng.next() % 7 == 0) {
            m.ai.x.spot = Some(p.eye);
            c.actions.push(Action::Sound { mob: m.rid, name: "charge" });
            charge(m, true);
        } else if m.ai.x.spot.is_none() && c.rng.next() % 7 == 0 {
            for _ in 0..3 {
                let p = [m.pos[0].floor() as i32 + c.rng.range(-7, 7), m.pos[1].floor() as i32 + c.rng.range(-5, 5), m.pos[2].floor() as i32 + c.rng.range(-7, 7)];
                if c.t.boxes(c.sh, p).is_empty() {
                    m.ai.x.spot = Some([p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5]);
                    break;
                }
            }
        }
    }
    let Some(to) = m.ai.x.spot else { return };
    let v = [to[0] - m.pos[0], to[1] - m.pos[1], to[2] - m.pos[2]];
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l < (d.width * 2.0 + d.height) / 3.0 {
        m.ai.x.spot = None;
        m.vel = m.vel.map(|x| x * 0.5);
        return;
    }
    let k = if m.ai.x.st == CHARGING { 0.05 } else { 0.0125 } / l;
    for i in 0..3 {
        m.vel[i] += v[i] * k;
    }
    let f = target.map_or(m.vel, |p| [p.feet[0] - m.pos[0], 0.0, p.feet[2] - m.pos[2]]);
    m.yaw = (-f[0].atan2(f[2])).to_degrees();
}

/// 突く構え（剣を前へ。CHARGING 印）
fn charge(m: &mut Mob, on: bool) {
    m.ai.x.st = if on { CHARGING } else { 0 };
    super::newmob::set_flag(m, super::newmob::F_CHARGING, on);
}
