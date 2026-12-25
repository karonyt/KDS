//! カメの里帰りと産卵（turtle.json の home・go_home・lay_egg）。
//!
//! - 家は、初めて出た所（湧いた所・卵から孵った所・スポーンエッグを使った所）。BDS と同じ HomePos・HomeDimensionId で残す。
//!   minecraft.wiki「Turtle」の Home position: 「A turtle remembers the block on which it spawned as its home position」
//!   家の記録が無いカメ（12/25 より前の KDS のカメ）は、初めて見た所を家にする（前と同じように、その近くで産む）
//! - 身ごもると、ふだんどおり過ごしながら 少したつと帰り始め（go_home）、家から 4 の中（goal_radius）に着くと、
//!   近くの砂を探して産む（lay_egg）。身ごもっていることも BDS と同じ component group の名前（definitions）で残す。
//!   前は残さず、チャンクを手放したり起こし直したりすると、産まないまま忘れていた

use super::ai::{self, Ctx};
use super::newmob::{put_block, Special};
use super::*;
use crate::game::blocks::state::{self, V};

pub(super) const ID: &str = "minecraft:turtle";
/// go_home の goal_radius と、帰り始める割合（1 tick に 1/n）。BDS 1.26.70.3 12/25 bp/KaroSea3: 家から 10〜44 離した 12 匹のうち 11 匹が
/// 300〜1100 tick で家の浜へ上がった（行きに 200〜300 tick かかるので、interval 700 の半分の割合）。この試験はイベントで身ごもらせたため、
/// BDS は浜に上がっても産まなかった。産むのは minecraft.wiki「Turtle」
const NEAR: f32 = 4.0;
const EVERY: u64 = 350;

/// 1 匹ごとの覚え
#[derive(Default, Clone, Copy)]
pub struct Home {
    pub at: Option<[f32; 3]>,
    pub dim: i32,
    /// 身ごもった後: 0 = まだ・1 = 家へ帰る途中・2 = 着いて、産む砂を探している
    pub step: u8,
    /// 砂を掘り終える時（age。0 = 掘っていない）
    dig: u64,
}

/// 卵を産む砂へ向かっているか（swim.rs の岸探し）
pub(super) fn laying(m: &Mob) -> bool {
    m.ai.x.flag && m.ai.x.turtle.step == 2
}

/// 家へ帰る途中・掘っている間は true（ほかの歩き回りをしない）。swim::roam から毎 tick
pub(super) fn think(m: &mut Mob, c: &mut Ctx, wet: bool) -> bool {
    if !m.ai.x.flag || m.is_baby() {
        return false;
    }
    if m.ai.x.turtle.dig != 0 {
        m.ai.goal = None;
        m.ai.path.clear();
        return true;
    }
    let h = m.ai.x.turtle;
    if h.step == 2 {
        return false;
    }
    let Some(home) = h.at.filter(|_| h.dim == m.dim) else {
        m.ai.x.turtle.step = 2;
        return false;
    };
    if ai::dist2(home, m.pos) <= NEAR * NEAR {
        m.ai.x.turtle.step = 2;
        m.ai.goal = None;
        m.ai.path.clear();
        return false;
    }
    if h.step == 0 {
        if c.rng.next() % if super::newmob::fast() { 20 } else { EVERY } != 0 {
            return false;
        }
        m.ai.x.turtle.step = 1;
        m.ai.goal = None;
        m.ai.path.clear();
    }
    if m.ai.goal.is_some() || m.ai.next_think > m.age {
        return true;
    }
    let left = |p: [f32; 3]| (p[0] - home[0]).powi(2) + (p[2] - home[2]).powi(2);
    let now = left(m.pos);
    // 家へ近づく所だけ。水の中は水のマス、陸は歩ける所（どちらも横 16 の中から 10 回選んで、いちばん近づく所）
    let mut best: Option<[f32; 3]> = None;
    for _ in 0..if wet { 10 } else { 3 } {
        let p = if wet { super::swim::spot(m, c, 16, 4, true) } else { ai::random_spot(m, c, 16, 5) };
        if let Some(p) = p.filter(|p| left(*p) < best.map_or(now - 4.0, left)) {
            best = Some(p);
        }
    }
    match best {
        Some(p) if wet => super::swim::go(m, p, 1.0),
        Some(p) => ai::stroll_to(m, c, p, 1.0),
        // 近づく所が無い: 水と陸の境なら越える（家のある側の岸か水面を探す）。それも無ければ、ふだんの歩き回りで場所を変える
        None if super::swim::cross(m, c, wet) => {}
        None => {
            m.ai.next_think = m.age + 20;
            return false;
        }
    }
    true
}

/// 1 秒に 1 回（newmob.rs の blocks_tick から）: 家の無いカメに家を決める・着いたカメが砂を探して産む
pub(super) fn tick(m: &mut Mobs, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng) {
    let mut list: Vec<(u64, [f32; 3], i32, bool, u64)> = vec![];
    for x in m.list.values_mut().filter(|x| x.def().id == ID && x.dead.is_none()) {
        if x.ai.x.turtle.at.is_none() {
            (x.ai.x.turtle.at, x.ai.x.turtle.dim) = (Some(x.pos.map(f32::floor)), x.dim);
        }
        if laying(x) && x.on_ground {
            list.push((x.rid, x.pos, x.dim, (x.age / 20 + x.rid) % 5 == 0, x.ai.x.turtle.dig));
        }
    }
    for (rid, pos, dim, scan, dig) in list {
        let _dim = crate::game::dim::enter(dim);
        let Some(world) = shared.world() else { continue };
        let at = |p: [i32; 3]| world.block_at(p, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
        let ok = |p: [i32; 3]| at(p) == shared.air && matches!(state::short(&shared.blocks, at([p[0], p[1] - 1, p[2]])), "sand" | "red_sand");
        let c = [pos[0].floor() as i32, (pos[1] + 0.1).floor() as i32, pos[2].floor() as i32];
        if ok(c) {
            let Some(x) = m.list.get_mut(&rid) else { continue };
            if dig == 0 {
                x.ai.x.turtle.dig = x.age + DIG;
                x.ai.goal = None;
                x.ai.path.clear();
                continue;
            }
            if x.age < dig {
                continue;
            }
            x.ai.x.flag = false;
            (x.ai.x.turtle.step, x.ai.x.turtle.dig) = (0, 0);
            let n = ["one_egg", "two_egg", "three_egg", "four_egg"][rng.range(0, 3) as usize];
            if let Some(b) = shared.blocks.default_of("minecraft:turtle_egg") {
                put_block(shared, sessions, out, c, state::set(&shared.blocks, b.network_hash, &[("turtle_egg_count", V::S(n))]));
                out.broadcast(sessions, &mob_sound("lay_egg", pos, ID), None);
            }
            continue;
        }
        if let Some(x) = m.list.get_mut(&rid).filter(|_| dig != 0) {
            x.ai.x.turtle.dig = 0; // 押されて砂から外れた
        }
        if !scan {
            continue;
        }
        let mut best: Option<(i32, [i32; 3])> = None;
        for x in -8..=8 {
            for z in -8..=8 {
                let d = x * x + z * z;
                if best.is_some_and(|b| b.0 <= d) {
                    continue;
                }
                if let Some(p) = (-2..=2).map(|y| [c[0] + x, c[1] + y, c[2] + z]).find(|p| ok(*p)) {
                    best = Some((d, p));
                }
            }
        }
        if let (Some((_, p)), Some(x)) = (best, m.list.get_mut(&rid)) {
            x.ai.goal = Some(([p[0] as f32 + 0.5, p[1] as f32, p[2] as f32 + 0.5], 1.0));
        }
    }
}

/// 出来事（turtle.json の events）: 身ごもる・産む砂を探す・産み終わった
pub(super) fn event(m: &mut Mob, ev: &str) -> bool {
    m.ai.x.flag = ev != "laid_egg";
    (m.ai.x.turtle.step, m.ai.x.turtle.dig) = (if ev == "go_lay_egg" { 2 } else { 0 }, 0);
    true
}

/// 掘る長さ（minecraft.wiki「Turtle」は砂を掘ってから産むとだけ。長さは推測）
const DIG: u64 = 200;

pub(super) fn save(m: &Mob, c: &mut Compound) {
    let h = m.ai.x.turtle;
    if let Some(p) = h.at {
        c.insert("HomePos", f3(p));
        c.insert("HomeDimensionId", Value::Int(h.dim));
    }
    let mut g = vec!["+minecraft:turtle", if m.is_baby() { "+minecraft:baby" } else { "+minecraft:adult" }];
    if m.ai.x.flag {
        g.push(if h.step == 2 { LAY } else { PREGNANT });
    }
    c.insert("definitions", Value::List(8, g.iter().map(|s| Value::String(s.to_string())).collect()));
}

const PREGNANT: &str = "+minecraft:pregnant";
const LAY: &str = "+minecraft:wants_to_lay_egg";

pub(super) fn load(m: &mut Mob, c: &Compound) {
    m.ai.x.turtle.at = float_list(c, "HomePos").and_then(|v| <[f32; 3]>::try_from(v).ok());
    m.ai.x.turtle.dim = c.int("HomeDimensionId").map_or(m.dim, |d| d as i32);
    let has = |n: &str| matches!(c.get("definitions"), Some(Value::List(_, l)) if l.iter().any(|v| matches!(v, Value::String(s) if s == n)));
    m.ai.x.flag = has(PREGNANT) || has(LAY);
    m.ai.x.turtle.step = if has(LAY) { 2 } else { 0 };
}

/// newmob.rs の save・load から（Special の無いモブのうち、カメだけ）
pub(super) fn is(m: &Mob) -> bool {
    m.def().special == Special::None && m.def().id == ID
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 家と、身ごもっていることが、記録を通して残る（BDS と同じ名前）
    #[test]
    fn home_and_eggs_survive_saving() {
        let _ = crate::data::vanilla();
        let sh = Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap());
        let mut ms = Mobs::default();
        let rid = ms.spawn(&sh, tables().find(ID).unwrap(), [0.5, 64.0, 0.5], 0.0, true);
        let mut m = ms.list.remove(&rid).unwrap();
        m.baby_ticks = 0;
        for step in [1, 2] {
            m.ai.x.turtle = Home { at: Some([-7.0, 63.0, 12.0]), dim: 0, step, dig: 0 };
            m.ai.x.flag = true;
            let mut c = Compound::new();
            save(&m, &mut c);
            m.ai.x.turtle = Home::default();
            m.ai.x.flag = false;
            load(&mut m, &c);
            assert_eq!(m.ai.x.turtle.at, Some([-7.0, 63.0, 12.0]));
            assert_eq!((m.ai.x.flag, m.ai.x.turtle.step), (true, if step == 2 { 2 } else { 0 }));
        }
        assert!(event(&mut m, "become_pregnant") && m.ai.x.flag && m.ai.x.turtle.step == 0);
        assert!(event(&mut m, "laid_egg") && !m.ai.x.flag);
        let mut c = Compound::new();
        save(&m, &mut c);
        m.ai.x.flag = true;
        load(&mut m, &c);
        assert!(!m.ai.x.flag);
    }
}
