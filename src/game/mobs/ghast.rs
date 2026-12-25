//! ガスト: 行き先へ少しずつ加速し続けて、大きな弧で漂う（behavior.float_wander・movement 0.03）。
//!
//! BDS 1.26.70.3（12/24 bp/KaroCs5: 誰も狙っていない 3 体の位置を 200 tick、毎 tick）: 速さ = 前の速さ × 0.91 ＋ 行き先の向きへ 0.03。
//! 止まらずに 0.33 ほどで動き続ける。行き先まで 1 を切るか、2〜7 秒（float_duration）たつと次を選び、行き先は横 ±10・縦 ±7（float_wander の
//! 既定の xz_dist・y_dist）。人を撃っている間も同じに漂う（bp/KaroCs1）。
//! 前は 1 tick 0.02 で、ほとんど動かなかった
//!
//! 狙って 20 tick 溜めると口を開けて声を出し、40 で撃ち、81 tick おきに撃つ（ghast.json の charge_charged_trigger 1・charge_shoot_trigger 2。
//! bp/KaroCs1・KaroCs3・KaroCs5。前は 60 おき）

use super::ai::{self, Ctx};
use super::*;

pub(super) const ID: &str = "minecraft:ghast";
/// 1 tick に行き先へ足す速さ。空気の抵抗 0.91 は mod.rs（重力なしの所）
const PUSH: f32 = 0.03;
/// 口を開けるまで・撃つまで（溜めた tick）と、撃ってから次に溜め始めるまで（BDS は 81 tick おきに撃つ）
const OPEN: u64 = 20;
const FULL: u64 = 40;
const REST: u32 = 42;
/// 溜めている印（口を開ける）
const CHARGING: i64 = 1 << 27;

/// 狙っている相手がいる間（ai::think から、毎 tick）。漂いながら、見えている間だけ溜める。見えない間は溜めが減る
pub(super) fn fight(m: &mut Mob, c: &mut Ctx, p: &PlayerView) {
    m.ai.look_at = Some(p.eye);
    let range = m.def().ranged.as_ref().map_or(0.0, |r| r.3);
    let see = ai::seen(m, c, p.eye);
    if see && m.ai.attack_cd == 0 && ai::dist2(m.eye(), p.eye) <= range * range {
        m.ai.x.cd += 1;
        if m.ai.x.cd == OPEN {
            c.actions.push(Action::Sound { mob: m.rid, name: "warn" });
            m.ai.x.lo |= CHARGING;
            m.meta_dirty = true;
        } else if m.ai.x.cd >= FULL {
            close_mouth(m);
            m.ai.x.cd = 0;
            m.ai.attack_cd = REST;
            c.actions.push(Action::Shoot { mob: m.rid, to: ai::chest(p) });
        }
    } else if m.ai.x.cd > 0 {
        m.ai.x.cd -= 1;
        if m.ai.x.cd < OPEN {
            close_mouth(m);
        }
    }
    drift(m, c);
    m.yaw = (-(p.feet[0] - m.pos[0]).atan2(p.feet[2] - m.pos[2])).to_degrees();
}

/// 狙う相手がいない間
pub(super) fn calm(m: &mut Mob, c: &mut Ctx) {
    m.ai.x.cd = 0;
    close_mouth(m);
    drift(m, c);
}

fn close_mouth(m: &mut Mob) {
    if m.ai.x.lo & CHARGING != 0 {
        m.ai.x.lo &= !CHARGING;
        m.meta_dirty = true;
    }
}

fn drift(m: &mut Mob, c: &mut Ctx) {
    m.ai.goal = None;
    m.ai.path.clear();
    if m.ai.x.spot.is_some_and(|g| ai::dist2(m.pos, g) < 1.0 || m.age >= m.ai.x.until) {
        m.ai.x.spot = None;
    }
    if m.ai.x.spot.is_none() && (m.age == 1 || (c.tick + m.rid) % 2 == 0) {
        let mut off = |r: f32| (c.rng.f32() * 2.0 - 1.0) * r;
        let to = [m.pos[0] + off(10.0), m.pos[1] + off(7.0), m.pos[2] + off(10.0)];
        if clear_way(c, m.pos, to, super::body_box(m)) {
            m.ai.x.spot = Some(to);
            m.ai.x.until = m.age + 40 + (c.rng.next() % 101) as u64;
        }
    }
    if let Some(g) = m.ai.x.spot {
        let v = [0, 1, 2].map(|i| g[i] - m.pos[i]);
        let l = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-3);
        for i in 0..3 {
            m.vel[i] += v[i] / l * PUSH;
        }
    }
    if m.vel[0].abs() > 0.003 || m.vel[2].abs() > 0.003 {
        m.yaw = (-m.vel[0].atan2(m.vel[2])).to_degrees();
    }
}

/// 体の箱のまま、まっすぐ行けるか（must_reach）。ふさがっているのは行き先のことが多いので、先から見る。体の幅が 4 なので 2 マスおきで足りる
fn clear_way(c: &mut Ctx, from: [f32; 3], to: [f32; 3], (w, h): (f32, f32)) -> bool {
    let l = ai::dist2(from, to).sqrt();
    let n = (l / 2.0).ceil().max(1.0) as i32;
    (1..=n).rev().all(|k| {
        let r = k as f32 / n as f32;
        physics::box_free(c.t, c.sh, [0, 1, 2].map(|i| from[i] + (to[i] - from[i]) * r), w, h)
    })
}
