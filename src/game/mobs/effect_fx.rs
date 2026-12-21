//! 効果やエンチャントが起こす、まわりへの出来事（モブの tick の中で動かす）。
//! - 激流（トライデント）で回っている人: 近くのモブに 8 の傷（1 回の回転で 1 体 1 回。Java の Player.checkAutoSpinAttack）。
//! - 虫食い（infested）: 傷を受けたら 10% でシルバーフィッシュ 1〜2 匹（survival.rs・Mob::hurt が数を数える）。
//! - 死んだときの効果（Java 1.21 の MobEffect.onMobRemoved）:
//!   風の力（wind_charged）= まわりを吹き飛ばす・機織り（weaving）= クモの巣を 2〜3 個・滲み出し（oozing）= スライムを 2 匹。
//!
//! 軽さ: 回っている人・数の付いた人とモブ・死んだときの効果があるときだけ見る。ふだんは何もしない。

use super::*;
use crate::game::effects;

/// 死んだときに起きる効果（場所は足元）。
pub struct Burst {
    pub pos: [f32; 3],
    pub dim: i32,
    pub fx: Vec<(i32, i32)>,
}

/// 激流の回転の傷（Java の TridentItem: 8）
const SPIN_DAMAGE: f32 = 8.0;

/// 死んだモブの効果を覚える（on_death のあと）。
pub(super) fn on_mob_death(bursts: &mut Vec<Burst>, mob: &Mob) {
    let fx = mob.effects.on_death();
    if !fx.is_empty() {
        bursts.push(Burst { pos: mob.pos, dim: mob.dim, fx });
    }
}

pub(super) fn tick(m: &mut Mobs, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng) {
    // 1) プレイヤー: 激流の回転・虫食い
    let mut infest: Vec<([f32; 3], i32, u8)> = vec![];
    for (&id, s) in sessions.iter_mut() {
        if s.state != State::InGame || s.dead {
            continue;
        }
        if s.body.infest > 0 {
            infest.push(([s.position[0], s.position[1] - 1.62, s.position[2]], s.dim, std::mem::take(&mut s.body.infest)));
        }
        if s.body.age >= s.body.spin_until {
            continue;
        }
        let feet = [s.position[0], s.position[1] - 1.62, s.position[2]];
        for mb in m.list.values_mut() {
            if mb.dim != s.dim || mb.dead.is_some() || s.body.spin_hit.contains(&mb.rid) {
                continue;
            }
            let d = mb.def();
            let reach = d.width / 2.0 + 0.3 + 1.0;
            if (mb.pos[0] - feet[0]).abs() > reach || (mb.pos[2] - feet[2]).abs() > reach || mb.pos[1] > feet[1] + 2.8 || mb.pos[1] + d.height < feet[1] - 1.0 {
                continue;
            }
            s.body.spin_hit.push(mb.rid);
            let h = Hit { player: Some((id, 0)), fire: false, from: Some(feet), kb: 0.0, cause: "entity_attack" };
            if mb.hurt(SPIN_DAMAGE, &h, out) > 0.0 {
                ai::on_hurt(mb, Some(id), rng);
            }
            if dbg() {
                eprintln!("激流: {} が {} {} に当たった", s.identity.display_name, d.id, mb.rid);
            }
        }
    }
    // 1b) 激流で回っている人が、ほかの人に当たる（PvP が有効なとき・サバイバル/アドベンチャーの人だけ。1 回の回転で 1 人 1 回）
    let spinners: Vec<(ConnId, String, [f32; 3], i32)> = sessions
        .iter()
        .filter(|(_, s)| s.state == State::InGame && !s.dead && s.body.age < s.body.spin_until)
        .map(|(&id, s)| (id, s.identity.display_name.clone(), [s.position[0], s.position[1] - 1.62, s.position[2]], s.dim))
        .collect();
    // 当たってよいかは人ごと（combat::pvp_allowed。ダンジョンはハンター PvP のタグ 12/20 #1547）
    if !spinners.is_empty() {
        for (id, name, feet, dim) in spinners {
            let victims: Vec<ConnId> = sessions
                .iter()
                .filter(|(o, t)| {
                    let tf = [t.position[0], t.position[1] - 1.62, t.position[2]];
                    **o != id && sessions.get(&id).is_some_and(|a| crate::game::combat::pvp_allowed(shared, a, t)) && t.state == State::InGame && !t.dead && matches!(t.game_mode, 0 | 2) && t.dim == dim && (tf[0] - feet[0]).abs() <= 1.6 && (tf[2] - feet[2]).abs() <= 1.6 && tf[1] <= feet[1] + 2.8 && tf[1] + 1.8 >= feet[1] - 1.0
                })
                .map(|(&o, _)| o)
                .filter(|o| sessions.get(&id).is_some_and(|s| !s.body.spin_hit.contains(&sessions[o].runtime_id)))
                .collect();
            for v in victims {
                let Some(t) = sessions.get_mut(&v) else { continue };
                let trid = t.runtime_id;
                let dealt = if crate::game::survival::try_block(t, shared, feet, SPIN_DAMAGE, false) { 0.0 } else { crate::game::survival::hurt(t, shared, SPIN_DAMAGE, crate::game::survival::Source::player(&name)) };
                if dealt > 0.0 && !t.dead {
                    let (vx, vz) = (t.position[0] - feet[0], t.position[2] - feet[2]);
                    let l = (vx * vx + vz * vz).sqrt().max(1e-3);
                    let p = pk::set_actor_motion(trid, [vx / l * 0.45, 0.3608, vz / l * 0.45], 0);
                    out.broadcast(sessions, &p, None);
                }
                if let Some(s) = sessions.get_mut(&id) {
                    s.body.spin_hit.push(trid);
                }
                if dbg() {
                    eprintln!("激流: {name} がプレイヤー {trid} に当たった {dealt:.1}");
                }
            }
        }
    }
    // 2) モブの虫食い
    for mb in m.list.values_mut() {
        if mb.infest > 0 {
            infest.push((mb.pos, mb.dim, std::mem::take(&mut mb.infest)));
        }
    }
    if !infest.is_empty() {
        if let Some(def) = tables().find("silverfish") {
            for (p, dim, n) in infest {
                let _d = crate::game::dim::enter(dim);
                for _ in 0..n {
                    let at = [p[0] + (rng.f32() - 0.5), p[1], p[2] + (rng.f32() - 0.5)];
                    m.spawn(shared, def, at, rng.f32() * 360.0, false);
                }
            }
        }
    }
    // 3) 死んだときの効果
    if m.bursts.is_empty() {
        return;
    }
    for b in std::mem::take(&mut m.bursts) {
        let _d = crate::game::dim::enter(b.dim);
        for (id, amp) in b.fx {
            match id {
                effects::WEAVING => weave(shared, sessions, out, rng, b.pos),
                effects::OOZING => {
                    if let Some(def) = tables().find("slime") {
                        for _ in 0..2 {
                            let at = [b.pos[0] + (rng.f32() - 0.5), b.pos[1] + 0.2, b.pos[2] + (rng.f32() - 0.5)];
                            m.spawn(shared, def, at, rng.f32() * 360.0, false);
                        }
                    }
                }
                effects::WIND_CHARGED => wind_burst(m, sessions, out, b.pos, b.dim, 1.0 + 0.2 * amp as f32),
                _ => {}
            }
        }
    }
}

/// 機織り: 足元のまわり（3×3、高さ 2）の空気に、クモの巣を 2〜3 個置く。
fn weave(shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, pos: [f32; 3]) {
    let Some(w) = shared.world() else { return };
    let Some(web) = shared.blocks.default_of("minecraft:web").map(|b| b.network_hash) else { return };
    let base = [pos[0].floor() as i32, pos[1].floor() as i32, pos[2].floor() as i32];
    let mut want = 2 + (rng.f32() < 0.5) as i32;
    for _ in 0..12 {
        if want == 0 {
            break;
        }
        let p = [base[0] + rng.range(-1, 1), base[1] + rng.range(0, 1), base[2] + rng.range(-1, 1)];
        if w.block_at(p, &shared.blocks, shared.air, shared.fallback_block) != Some(shared.air) {
            continue;
        }
        if w.set_block(p, web, &shared.blocks, shared.air, shared.fallback_block) {
            out.broadcast(sessions, &pk::update_block(p, web), None);
            want -= 1;
        }
    }
}

/// 風の力: 半径 3 のモブとプレイヤーを外へ・上へ吹き飛ばす（風のチャージの破裂に近い強さ）。
fn wind_burst(m: &mut Mobs, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, c: [f32; 3], dim: i32, power: f32) {
    out.broadcast(sessions, &mob_sound("wind_charge.burst", c, "minecraft:wind_charge_projectile"), None);
    let push = |p: [f32; 3]| -> Option<[f32; 3]> {
        let d = [p[0] - c[0], p[1] - c[1], p[2] - c[2]];
        let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        if l > 3.0 {
            return None;
        }
        let k = power * (1.0 - l / 3.0).max(0.2);
        let (nx, nz) = if l > 1e-3 { (d[0] / l, d[2] / l) } else { (0.0, 0.0) };
        Some([nx * k, 0.6 * k + 0.2, nz * k])
    };
    for mb in m.list.values_mut() {
        if mb.dim != dim || mb.dead.is_some() {
            continue;
        }
        if let Some(v) = push(mb.pos) {
            mb.vel = v;
            mb.on_ground = false;
            send_to(out, &mb.viewers, &pk::set_actor_motion(mb.rid, v, 0));
        }
    }
    for (&id, s) in sessions.iter() {
        if s.state != State::InGame || s.dead || s.dim != dim {
            continue;
        }
        if let Some(v) = push([s.position[0], s.position[1] - 1.62, s.position[2]]) {
            out.push(id, pk::set_actor_motion(s.runtime_id, v, s.client_tick));
        }
    }
}
