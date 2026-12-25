//! ブレイズ: 狙っている間の高さ・溜めて 3 発・近い相手を殴る。
//!
//! BDS 1.26.70.3 で測った（12/24 bp/KaroCs1・KaroCs3・KaroCs5。人を 1.6〜44 先と 6 上に立たせて、8 体の高さを 1400 tick）:
//! - 狙っている間は、100 tick ごとに高さを決め直し、1 tick に 0.1 ずつ上下して、決めた所でぴたりと止まる。高さは「相手の目 − 自分の目 −
//!   (0.5 ± 3)」（112 回の平均 −0.9・ばらつき 2.7。正規分布と見た）。地面より下になれば地面に居る（同じ高さの相手では 6 割ほど）
//! - 横に歩くのは地面に居る間だけで、浮いている間は横に動かない
//! - 狙ってから 80 tick 溜めて 3 発を 6 tick おき、次の 1 発目は前の 1 発目から 173 tick 後。10〜44 先のどこでも同じ。溜め始めに音は鳴らない。
//!   溜めている間の印（flags 27・data 22）は撃つ瞬間に下りる
//! - 2 まで近づいた相手は殴る（6。blaze.json の target_nearby_sensor）。3 より離れたら、撃つ方へ戻る
//!
//! 前は、相手の目が自分より 0.5 高い間だけ上がって落ちるのをくり返し、近い相手にも撃ち、溜め始めに音を鳴らしていた

use super::ai::{self, Ctx};
use super::*;

pub(super) const ID: &str = "minecraft:blaze";
/// 溜め・次の 1 発目まで・3 発の間（tick）
const CHARGE: u32 = 80;
const ROUND: u32 = 173;
const BURST: u64 = 6;
/// 高さを決め直す間（tick）と、1 tick に上下する分
const AGAIN: u64 = 100;
const RISE: f32 = 0.1;
/// 溜めている印
const CHARGING: i64 = 1 << 27;

/// 狙っている相手がいる間（ai::think から、毎 tick）
pub(super) fn fight(m: &mut Mob, c: &mut Ctx, p: &PlayerView) {
    let d = m.def();
    m.ai.look_at = Some(p.eye);
    hover(m, c, p);
    let see = ai::seen(m, c, p.eye);
    let near = ai::dist2(m.pos, p.feet);
    if m.ai.x.flag && near > 9.0 {
        m.ai.x.flag = false;
        m.ai.attack_cd = CHARGE;
    } else if !m.ai.x.flag && near <= 4.0 && see {
        m.ai.x.flag = true;
        m.ai.x.st = 0;
        m.ai.attack_cd = 0;
    }
    if m.ai.x.flag {
        charge(m, false);
        ai::chase_and_hit_dmg(m, c, p, 6.0);
    } else {
        let range = d.ranged.as_ref().map_or(0.0, |r| r.3);
        ai::close_in(m, c, p, range, see, false);
        let reach = ai::dist2(m.eye(), p.eye) <= range * range;
        charge(m, m.ai.x.st == 0 && m.ai.attack_cd > 0 && m.ai.attack_cd <= CHARGE && reach);
        // 3 発の 2・3 発目
        let next = m.ai.x.st > 0 && m.age >= m.ai.x.cd;
        if next && see {
            m.ai.x.st -= 1;
            m.ai.x.cd = m.age + BURST;
            c.actions.push(Action::Shoot { mob: m.rid, to: ai::chest(p) });
        } else if m.ai.x.st == 0 && m.ai.attack_cd == 0 && reach && see {
            m.ai.x.st = 2;
            m.ai.x.cd = m.age + BURST;
            m.ai.attack_cd = ROUND;
            c.actions.push(Action::Shoot { mob: m.rid, to: ai::chest(p) });
        }
    }
    if !m.on_ground {
        m.ai.goal = None;
        m.ai.path.clear();
    }
}

/// 相手がいなくなった
pub(super) fn calm(m: &mut Mob) {
    charge(m, false);
    m.ai.x.st = 0;
    m.ai.x.flag = false;
    m.ai.x.spot = None;
}

/// 狙う相手を見つけた時の、撃つまでの tick
pub(super) fn first() -> u32 {
    CHARGE + ai::FIRST
}

fn charge(m: &mut Mob, on: bool) {
    let want = if on { CHARGING } else { 0 };
    if m.ai.x.lo & CHARGING != want {
        m.ai.x.lo = (m.ai.x.lo & !CHARGING) | want;
        m.meta_dirty = true;
    }
}

/// 高さ（spot の y に、相手の目からどれだけ下かを入れておく）。溶岩の中では mod.rs の浮く方にまかせる
fn hover(m: &mut Mob, c: &mut Ctx, p: &PlayerView) {
    if m.ai.x.spot.is_none() || m.age % AGAIN == 1 {
        m.ai.x.spot = Some([0.0, 0.5 + aim::gauss(c.rng) * 3.0, 0.0]);
    }
    let Some([_, low, _]) = m.ai.x.spot else { return };
    if !physics::in_lava(c.t, c.sh, [m.pos[0], m.pos[1] + 0.4, m.pos[2]]) {
        m.vel[1] = (p.eye[1] - m.eye()[1] - low).clamp(-RISE, RISE);
    }
}

/// 高さを hover が決めているか（mod.rs が重力をかけない）
pub(super) fn hovers(m: &Mob) -> bool {
    m.ai.target.is_some() && m.ai.x.spot.is_some()
}

