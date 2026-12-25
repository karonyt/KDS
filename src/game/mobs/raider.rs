//! 襲撃者の残りの動き（entities/{pillager,vindicator,ravager,witch,evocation_illager,skeleton,stray,bogged,parched}.json）。
//!
//! - 祝い（behavior.celebrate）: 襲撃に勝った襲撃者は 30 秒、その場で 1〜3.5 秒おきに跳ね、2〜7 秒おきに声を出す。相手がいる間は戦う
//! - 巡回の隊長（patrol_captain）: 512 までの遠い所へ 0.55 倍で歩き、着いたら（8 以内）次を選ぶ。相手がいる間は戦う。
//!   手下（patrol_follower）の follow_target_leader は、定義では 5 まで寄るが、BDS 1.26.70.3（12/25 bp/KaroRm1・KaroRm3）では
//!   9 離した 9 体のうち 2 体が 1 度寄っただけで、隊長が 20 離れても付いて行かなかった。ここでは今までどおり歩き回るだけ
//! - 近接（melee_mode）: 弓のスケルトンの仲間は、目が水に浸かるか弓が無いと 1.25 倍で近づいて殴り、水から出て弓があれば撃つ方へ戻る。
//!   ピリジャーは水だけを見る
//! - 日を避ける（behavior.flee_sun）: 燃えている間、相手がいなければ屋根のある所へ行く

use super::ai::{self, Ctx};
use super::*;

const CHEER: u64 = 600;
const MARCH: i32 = 512;
const MARCH_NEAR: f32 = 8.0;

/// 1 体ごとの覚え
#[derive(Default, Clone)]
pub struct Mem {
    /// 巡回の一員（保存する: KaroPatrol）
    pub patrol: bool,
    /// 隊長の行き先（横）
    march: Option<[f32; 2]>,
    /// 祝いの終わり・次に跳ねる時・次に声を出す時（age。0 = 祝っていない）
    cheer: [u64; 3],
    /// 殴る方になっている（melee_mode）
    bare: bool,
    /// 次に日陰を探してよい時（age）
    shade_at: u64,
}

fn secs(rng: &mut Rng, lo: f32, hi: f32) -> u64 {
    ((lo + (hi - lo) * rng.f32()) * 20.0) as u64
}

/// 祝い始める（祝っていればそのまま）
pub(super) fn celebrate(m: &mut Mob, rng: &mut Rng) {
    if m.ai.x.rm.cheer[0] == 0 {
        m.ai.x.rm.cheer = [m.age + CHEER, m.age + secs(rng, 1.0, 3.5), m.age + secs(rng, 2.0, 7.0)];
    }
}

/// 祝っている間（ai::think の頭から）。true ならほかの動きをしない
pub(super) fn cheering(m: &mut Mob, c: &mut Ctx) -> bool {
    let [end, hop, say] = m.ai.x.rm.cheer;
    if end == 0 {
        return false;
    }
    if m.age >= end {
        m.ai.x.rm.cheer = [0; 3];
        return false;
    }
    if m.ai.target.is_some() || m.mount.is_some() {
        return false;
    }
    m.ai.goal = None;
    m.ai.path.clear();
    if m.age >= hop && m.on_ground {
        m.vel[1] = 0.42;
        m.ai.x.rm.cheer[1] = m.age + secs(c.rng, 1.0, 3.5);
    }
    if m.age >= say {
        m.ai.x.rm.cheer[2] = m.age + secs(c.rng, 2.0, 7.0);
        c.actions.push(Action::Noise { mob: m.rid, name: "celebrate", at: m.pos, named: true });
    }
    // 祝いの間も、近くの人には気づく（狙うのは think の続き）
    (c.tick + m.rid) % 10 != 0
}

/// 出来事（spawnEvent・triggerEvent・/event entity）。片付けたら true
pub(super) fn on_event(m: &mut Mob, ev: &str) -> bool {
    let id = m.def().id.as_str();
    let raider = matches!(id, "minecraft:pillager" | "minecraft:vindicator" | "minecraft:ravager" | "minecraft:witch" | "minecraft:evocation_illager");
    match ev.trim_start_matches("minecraft:") {
        "start_celebrating" if raider => celebrate(m, &mut Rng::new()),
        "stop_celebrating" if raider => m.ai.x.rm.cheer = [0; 3],
        "promote_to_patrol_captain" if matches!(id, "minecraft:pillager" | "minecraft:vindicator") => {
            m.captain = true;
            m.ai.x.rm.patrol = true;
        }
        "spawn_as_patrol_follower" if matches!(id, "minecraft:pillager" | "minecraft:vindicator") => m.ai.x.rm.patrol = true,
        "become_stunned" if id == "minecraft:ravager" => super::ravager::stun(m),
        _ => return false,
    }
    true
}

/// 相手のいない巡回の隊長（ai::think から）。true なら歩き回らない
pub(super) fn patrol(m: &mut Mob, c: &mut Ctx) -> bool {
    if !m.ai.x.rm.patrol || !m.captain || m.raid_id != 0 || m.mount.is_some() {
        return false;
    }
    let to = match m.ai.x.rm.march.filter(|t| (t[0] - m.pos[0]).hypot(t[1] - m.pos[2]) > MARCH_NEAR) {
        Some(t) => t,
        None => {
            let t = [m.pos[0] + c.rng.range(-MARCH, MARCH) as f32, m.pos[2] + c.rng.range(-MARCH, MARCH) as f32];
            m.ai.x.rm.march = Some(t);
            t
        }
    };
    if m.ai.goal.is_none() && m.age >= m.ai.path_at {
        // 遠い所へは、向きの合う近い所を継いで行く
        let back = [m.pos[0] - to[0], m.pos[2] - to[1]];
        let l = back[0].hypot(back[1]).max(1e-3);
        let ahead = |p: &[f32; 3]| -((p[0] - m.pos[0]) * back[0] + (p[2] - m.pos[2]) * back[1]) / l;
        let mut best: Option<[f32; 3]> = None;
        for _ in 0..3 {
            if let Some(p) = ai::random_spot_away(m, c, 12, 7, Some([-back[0], -back[1]])) {
                if best.is_none_or(|b| ahead(&p) > ahead(&b)) {
                    best = Some(p);
                }
            }
        }
        match best {
            Some(p) => ai::stroll_to(m, c, p, 0.55),
            // 進める所が無い（崖・海）: 別の所を選ぶ
            None => {
                m.ai.x.rm.march = None;
                m.ai.path_at = m.age + 20;
            }
        }
    }
    true
}

/// 弓・クロスボウのモブが殴る方か。殴る方なら、その傷
pub(super) fn bare(m: &mut Mob, c: &mut Ctx) -> Option<f32> {
    let d = m.def();
    if d.custom.is_some() {
        return None;
    }
    let (dmg, looks) = match d.id.as_str() {
        "minecraft:skeleton" | "minecraft:parched" => (2.0, true),
        "minecraft:stray" | "minecraft:bogged" => (3.0, true),
        "minecraft:pillager" => (3.0, false),
        _ => return None,
    };
    let e = m.eye();
    let armed = !looks || m.equipment.as_ref().is_some_and(|x| matches!(c.sh.tables.name(x.id), "minecraft:bow" | "minecraft:crossbow"));
    let under = c.t.is_water(c.sh, [e[0].floor() as i32, e[1].floor() as i32, e[2].floor() as i32]);
    let was = m.ai.x.rm.bare;
    let now = !armed || under || was && super::physics::in_water(c.t, c.sh, m.pos, m.size().1);
    m.ai.x.rm.bare = now;
    now.then_some(dmg)
}

/// 間引かないもの: 祝っている襲撃者・歩いている巡回の隊長・気絶か咆哮のラヴェジャー（間引くと 2〜4 倍遅い）
pub(super) fn busy(m: &Mob) -> bool {
    m.ai.x.rm.cheer[0] != 0 || m.captain && m.ai.x.rm.patrol && m.ai.goal.is_some() || super::ravager::reeling(m)
}

/// 近づいて殴る。スケルトンの仲間は 1.25 倍で近づく（melee_box_attack の speed_multiplier。ピリジャーは 1 倍）
pub(super) fn hit_bare(m: &mut Mob, c: &mut Ctx, p: &PlayerView, dmg: f32) {
    ai::chase_and_hit_dmg(m, c, p, dmg);
    if m.def().id != "minecraft:pillager" {
        if let Some(g) = &mut m.ai.goal {
            g.1 = 1.25;
        }
    }
}

/// 燃えていて日なたにいれば、日陰を探して向かう（相手のいない時。ai::think から）
pub(super) fn shade(m: &mut Mob, c: &mut Ctx) -> bool {
    if m.fire_ticks <= 0 || c.sky < 12 || !matches!(m.def().id.as_str(), "minecraft:skeleton" | "minecraft:stray" | "minecraft:bogged" | "minecraft:parched" | "minecraft:drowned") {
        return false;
    }
    let e = m.eye();
    if (e[1].floor() as i32) <= c.t.sky_top(c.sh, e[0].floor() as i32, e[2].floor() as i32) {
        return false;
    }
    if m.age < m.ai.x.rm.shade_at {
        return m.ai.goal.is_some();
    }
    // 向かっている間は 10 tick ごとに見直さず、着くか動けなくなるまで
    m.ai.x.rm.shade_at = m.age + 10;
    if m.ai.goal.is_some_and(|g| (g.0[1].floor() as i32) <= c.t.sky_top(c.sh, g.0[0].floor() as i32, g.0[2].floor() as i32)) {
        return true;
    }
    for _ in 0..10 {
        let Some(p) = ai::random_spot(m, c, 10, 3) else { continue };
        if (p[1].floor() as i32) <= c.t.sky_top(c.sh, p[0].floor() as i32, p[2].floor() as i32) {
            ai::go_to(m, c, p, 1.0);
            return true;
        }
    }
    false
}

/// 扉を開けて通るモブ（annotation.open_door と navigation の can_open_doors が両方ある。村人は vlife）
pub(super) fn opens_doors(d: &MobDef) -> bool {
    d.custom.is_none() && matches!(d.id.as_str(), "minecraft:piglin" | "minecraft:piglin_brute")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cheer_times() {
        let mut rng = Rng::new();
        for _ in 0..200 {
            assert!((20..=70).contains(&secs(&mut rng, 1.0, 3.5)));
            assert!((40..=140).contains(&secs(&mut rng, 2.0, 7.0)));
        }
    }
}
