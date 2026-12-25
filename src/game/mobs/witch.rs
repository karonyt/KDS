//! ウィッチ: 薬を飲む・投げる薬を選ぶ・襲撃の仲間へ薬を投げる（entities/witch.json の drink_potion・shooter・
//! nearest_prioritized_attackable_target）。
//!
//! BDS 1.26.70.3 で測った（12/24 bp/KaroCs1・KaroCs2。燃やす・傷つける・水に沈める・人を 2.5〜9.5 先に立たせる、を 4〜10 体ずつ）:
//! - 飲むかどうかは 6 tick ごとに決まる。上から順に、水の中 15%・燃えている 15%・傷がある 5%・11 以上先の相手がいる 25%。その効果が
//!   もう付いていれば次を見る
//! - 薬は 33 tick 持ち、32 tick 目に効く。その間は歩き出さず（歩いていたら遅く歩き続ける）、投げもしない。放して 5 tick 後からまた 6 tick ごとに決める。
//!   持っている間は使っている印（flags 4）、効いた時に出来事 29。飲む音は送らない（bp/KaroCs4）
//! - 飲んでいる間は、次に投げるまでの時計も止まる（bp/KaroCs5: 61 おきが、1 回飲むごとに 33 延びる）
//! - 投げる薬: 8 以上先で鈍化が無ければ鈍化、体力 8 以上で毒が無ければ毒、3 以内で弱体化が無ければ 25% で弱体化、ほかは負傷
//!
//! 前は一度も飲まず、投げる薬は相手に付いている効果を見なかった。

use super::ai::{self, Ctx};
use super::*;
use crate::game::effects as fx;

pub const ID: &str = "minecraft:witch";
const DRINKING: u8 = 1;
/// 物を使っている印（flags 4）
const USING: i64 = 1 << 4;
/// 効くまで（tick）。放すのはその次
const SIP: u64 = 32;
const EVERY: u64 = 6;
/// 飲みながら歩く速さ（0.75 の平方根）
const SIP_PACE: f32 = 0.866;

/// 飲み方の段（Act::Drink）
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Sip {
    /// この番号の薬を持つ
    Hold(u32),
    Work,
    LetGo,
}

/// 薬を飲んでいるか
pub(super) fn drinking(m: &Mob) -> bool {
    m.ai.x.st == DRINKING
}

/// ai::think から。飲んでいる間は true（新しく歩き出さない・投げない）
pub(super) fn think(m: &mut Mob, c: &mut Ctx, target: Option<&PlayerView>) -> bool {
    if m.ai.x.st == DRINKING {
        // 投げる時計は止まる（think の頭で 1 減った分を戻す）
        if m.ai.attack_cd > 0 {
            m.ai.attack_cd += 1;
        }
        if m.age == m.ai.x.until {
            c.actions.push(Action::New { mob: m.rid, act: newmob::Act::Drink(Sip::Work) });
        } else if m.age > m.ai.x.until {
            m.ai.x.st = 0;
            m.ai.x.t1 = m.age + EVERY - 1;
            c.actions.push(Action::New { mob: m.rid, act: newmob::Act::Drink(Sip::LetGo) });
        }
        return true;
    }
    if m.age < m.ai.x.t1 {
        return false;
    }
    m.ai.x.t1 = m.age + EVERY;
    if m.raid_id != 0 && target.is_none() && m.age >= m.ai.x.cd2 {
        c.actions.push(Action::New { mob: m.rid, act: newmob::Act::Aid });
    }
    let head = m.eye().map(|v| v.floor() as i32);
    let has = |id: i32| m.effects.has(id);
    let under = [m.pos[0], m.pos[1] - 0.2, m.pos[2]].map(|v| v.floor() as i32);
    let hot = m.fire_ticks > 0 || matches!(c.t.kind(c.sh, under), Some(crate::game::survival::Kind::Magma));
    let far = target.is_some_and(|p| ai::dist2(m.pos, p.feet) >= 121.0);
    let menu = [
        (19, 0.15, !has(fx::WATER_BREATHING) && c.t.is_water(c.sh, head)),
        (12, 0.15, hot && !has(fx::FIRE_RESISTANCE)),
        (21, 0.05, m.health < m.max_hp()),
        (14, 0.25, far && !has(fx::SPEED)),
    ];
    let Some(&(meta, ..)) = menu.iter().find(|p| p.2 && c.rng.f32() < p.1) else { return false };
    m.ai.x.st = DRINKING;
    m.ai.x.until = m.age + SIP;
    // 歩き出してから飲み始めたら、その道を 4 分の 3 の速さで歩きながら飲む（speed_modifier -0.25。BDS 1.26.70.3 12/25 bp/KaroSho1: 遠くの人を追う間
    // 4 tick に 0.54 → 0.40 → 効いて 0.78。前は 33 tick 立ち止まり、追うのが遅かった）。止まっている時に飲み始めたら、飲み終わるまで動かない
    // KDS の歩く速さはこの数の 2 乗で効く（12/25 の測り: 0.75 を掛けると 0.30 になった）ので、平方根を掛ける
    if let Some(g) = m.ai.goal.as_mut() {
        g.1 *= SIP_PACE;
    }
    c.actions.push(Action::New { mob: m.rid, act: newmob::Act::Drink(Sip::Hold(meta)) });
    true
}

/// 薬を持つ・効く・放す（do_action から）
pub(super) fn drink(m: &mut Mobs, mob: u64, sip: Sip, shared: &Shared, out: &mut Outbox) {
    let Some(x) = m.list.get_mut(&mob).filter(|x| x.dead.is_none()) else { return };
    match sip {
        Sip::Hold(meta) => {
            let t = &shared.tables;
            x.equipment = t.by_name("minecraft:potion").map(|i| Stack { id: i.id, meta, count: 1, block_rid: 0, nbt: None, stack_id: 0 });
            x.ai.x.lo |= USING;
            x.meta_dirty = true;
        }
        Sip::Work => {
            x.ai.x.lo &= !USING;
            x.meta_dirty = true;
            send_to(out, &x.viewers, &pk::actor_event(mob, 29, 0));
            let Some(meta) = x.equipment.as_ref().map(|s| s.meta) else { return };
            for (id, amp, ticks) in fx::potion_effects(meta) {
                x.add_effect(id, amp, ticks, true, out);
            }
            return;
        }
        Sip::LetGo => x.equipment = None,
    }
    send_to(out, &x.viewers, &crate::game::inventory::mob_equipment(mob, &x.equipment, 0, 0, &shared.tables));
}

/// 投げる薬を選ぶ（shooter の projectiles を上から順に。dist = 相手までの遠さ、roll = 0〜1 のくじ）
fn pick(dist: f32, health: f32, has: impl Fn(i32) -> bool, raider: bool, roll: f32) -> u32 {
    match () {
        _ if raider && health <= 4.0 => 21,
        _ if raider => 28,
        _ if dist >= 8.0 && !has(fx::SLOWNESS) => 17,
        _ if health >= 8.0 && !has(fx::POISON) => 25,
        _ if dist <= 3.0 && !has(fx::WEAKNESS) && roll < 0.25 => 34,
        _ => 23,
    }
}

/// 薬を投げる（do_action の Shoot から）
pub(super) fn throw(m: &mut Mobs, shared: &Shared, sessions: &HashMap<ConnId, Session>, mob: u64, to: [f32; 3], out: &mut Outbox, rng: &mut Rng) {
    let Some(w) = m.list.get(&mob) else { return };
    let Some(target) = w.ai.target else { return };
    let (pos, raid) = (w.pos, w.raid_id);
    let far = |p: [f32; 3]| ai::dist2(p, pos).sqrt();
    let (meta, raider) = match mobfight::mob_of(target) {
        Some(r) => {
            let Some(t) = m.list.get(&r) else { return };
            let raider = raid != 0 && t.raid_id == raid;
            (pick(far(t.pos), t.health, |e| t.effects.has(e), raider, rng.f32()), raider)
        }
        None => {
            let Some(s) = sessions.get(&target) else { return };
            (pick(far([s.position[0], s.position[1] - 1.62, s.position[2]]), s.health, |e| s.body.effects.has(e), false, rng.f32()), false)
        }
    };
    thrown::mob_throw(m, shared, sessions, mob, to, thrown::Kind::Potion(meta, false), out, rng);
    if raider {
        // lose_target。次に仲間を治すのは 10 秒後から（nearest_prioritized_attackable_target の cooldown）
        let x = m.list.get_mut(&mob).unwrap();
        x.ai.target = None;
        x.ai.foe = None;
        x.ai.x.cd2 = x.age + 200;
    }
}

/// 襲撃のウィッチ: 狙う相手がいなければ、10 以内の襲撃の仲間（ウィッチのほか）へ薬を投げに行く
pub(super) fn aid(m: &mut Mobs, mob: u64) {
    let Some(w) = m.list.get(&mob).filter(|w| w.raid_id != 0 && w.ai.target.is_none() && w.age >= w.ai.x.cd2) else { return };
    let near = m
        .list
        .values()
        .filter(|t| t.raid_id == w.raid_id && t.dim == w.dim && t.dead.is_none() && t.health > 0.0 && t.def().id != ID)
        .map(|t| (ai::dist2(t.pos, w.pos), t.rid))
        .filter(|t| t.0 <= 100.0)
        .min_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((_, r)) = near {
        mobfight::aim(m, mob, r);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_in_order() {
        let none = |_: i32| false;
        assert_eq!(pick(9.0, 20.0, none, false, 0.9), 17);
        assert_eq!(pick(9.0, 20.0, |e| e == fx::SLOWNESS, false, 0.9), 25);
        assert_eq!(pick(5.0, 20.0, none, false, 0.1), 25);
        assert_eq!(pick(5.0, 7.0, none, false, 0.1), 23);
        assert_eq!(pick(2.5, 20.0, |e| e == fx::POISON, false, 0.1), 34);
        assert_eq!(pick(2.5, 20.0, |e| e == fx::POISON, false, 0.3), 23);
        assert_eq!(pick(2.5, 20.0, |e| matches!(e, fx::POISON | fx::WEAKNESS), false, 0.1), 23);
        assert_eq!(pick(2.5, 4.0, none, true, 0.1), 21);
        assert_eq!(pick(9.0, 20.0, none, true, 0.1), 28);
    }
}
