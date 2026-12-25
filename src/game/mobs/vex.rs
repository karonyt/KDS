//! ヴェックス: まわりへゆっくり漂い、着いて休むたびに、相手がいれば半々で突く。
//!
//! BDS 1.26.70.3（12/24 bp/KaroCs5: 空中の人のまわりに 10 体、900 tick）:
//! - 動きは Java の Vex と同じ（VexMoveControl・VexChargeAttackGoal・VexRandomMoveGoal）: 行き先へ 1 tick に 0.05×速さ ずつ加速（漂う時 0.25・突く時 1.0。
//!   空気の抵抗 0.91 は mod.rs）、体の大きさ（0.53）まで近づくと速さが半分になって休む。漂う先は横 ±7・縦 ±5
//! - 休んでいる間は 1 tick に 1/7 で突き、1/7 で漂う。突くのは 2 より離れた相手だけで、漂っている途中には突かない（2〜16 先で 51/118 回 = 43%）。
//!   16 より先では 4/49 回だけ（follow_range が 16 なので狙ってもすぐ忘れ、10 tick ごとに見つけ直した時だけ突ける: ai::lost）。41 先から突いた時もある
//! - 突いて当てても止まらず、目の高さまで突き抜けてから休む
//!
//! 前は、2〜3 先にいる時だけ、漂っている途中にも突いた。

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
                    m.ai.x.flag = true;
                } else if ai::dist2(m.pos, p.eye) < 9.0 {
                    m.ai.x.spot = Some(p.eye);
                }
            }
            _ => charge(m, false),
        }
    } else if m.ai.x.spot.is_none() {
        let near = target.as_ref().filter(|p| ai::dist2(m.pos, p.feet) > 4.0);
        if let Some(p) = near.filter(|_| c.rng.next() % 7 == 0) {
            m.ai.x.spot = Some(p.eye);
            c.actions.push(Action::Sound { mob: m.rid, name: "charge" });
            charge(m, true);
        } else if c.rng.next() % 7 == 0 {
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
        m.ai.x.flag = false;
        m.vel = m.vel.map(|x| x * 0.5);
        return;
    }
    // flag: 当てたあと、目まで突き抜けている途中
    let k = if m.ai.x.st == CHARGING || m.ai.x.flag { 0.05 } else { 0.0125 } / l;
    for i in 0..3 {
        m.vel[i] += v[i] * k;
    }
    let f = target.map_or(m.vel, |p| [p.feet[0] - m.pos[0], 0.0, p.feet[2] - m.pos[2]]);
    m.yaw = (-f[0].atan2(f[2])).to_degrees();
}

/// 突いている途中か（ai::lost が見る）
pub(super) fn charging(m: &Mob) -> bool {
    m.ai.x.st == CHARGING && m.def().id == "minecraft:vex"
}

/// 突く構え（剣を前へ。CHARGING 印）
fn charge(m: &mut Mob, on: bool) {
    m.ai.x.st = if on { CHARGING } else { 0 };
    super::newmob::set_flag(m, super::newmob::F_CHARGING, on);
}
