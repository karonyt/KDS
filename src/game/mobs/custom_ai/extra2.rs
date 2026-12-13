//! 独自モブの残りの振る舞い その 2（12/12）: use_kinetic_weapon・jump_to_block・hide・pet_sleep_with_owner・random_search_and_dig・
//! skeleton_horse_trap・wither_random_attack_pos_goal・dragon*（7 つ）。run_around_like_crazy は ride.rs（乗ったときに暴れる）、
//! open_door・restrict_open_door は vdoor.rs と ai.rs（道を探すときに扉を通る）。
//!
//! 数はバニラの行動パック（data/vanilla/1.26.66/bp）の JSON の値で動かす。BDS の中の決まった動き（JSON に無い数）は推測で、
//! 下にそれぞれ「推測」と書いた。
//!
//! - use_kinetic_weapon: 手の物が槍（*_spear。数は data/vanilla/1.26.66/bp/items/*_spear.json の kinetic_weapon）のとき、
//!   相手まで approach_distance より遠ければ近づき、近ければ突っ込む（速さ×1.6・推測）。delay tick を過ぎ damage_conditions の
//!   max_duration の間に、reach.max×weapon_reach_multiplier（体の幅を足す）以内で、近づく速さが min_relative_speed×weapon_min_speed_multiplier
//!   （ブロック/秒）以上なら当てる。傷は attack + damage_multiplier×近づく速さ（推測）。当てたあと・時間切れは cooldown_distance まで離れ、
//!   reposition_distance まで戻ったらまた突っ込む。
//! - jump_to_block: cooldown_range 秒おきに、search_width×search_height の中で上が 2 段空いた立てるブロックを探す。
//!   preferred_blocks を preferred_blocks_chance で先に選ぶ・forbidden_blocks は選ばない・minimum_distance より近い所は選ばない。
//!   放物線で跳ぶ（重力 0.08/tick・横の速さは max_velocity まで。scale_factor は使わない＝推測）。
//! - hide: 鐘が鳴ってから duration 秒（bell.rs が St.alarm_at を付ける）、poi_type（bed なら *_bed）の 16 以内のいちばん近い所へ行って止まる。
//! - pet_sleep_with_owner: 飼われていて、飼い主がベッドで寝ていれば（search_height の高さの中）ベッドへ行き、goal_radius で寝る（SLEEPING 76）。
//! - random_search_and_dig: cooldown のあと search_range_xz・y の中から target_blocks の上（上が空き）を find_valid_position_retries 回探す
//!   （見つからなければ on_fail_during_searching）。歩き出しに on_searching_start（SEARCHING 113）。着いたら on_digging_start（DIGGING 106）、
//!   digging_duration_range 秒掘り、spawn_item_after_seconds に前 spawn_item_pos_offset の所へ item_table の物（on_item_found）、
//!   終わりに on_success。途中で動けなくなる（20 秒着かない）・狙われると on_fail_during_digging/searching。
//! - skeleton_horse_trap: within_radius に人が来たら、雷を落とし、自分と 3 頭（同じ種類・minecraft:spring_trap）に
//!   minecraft:skeleton を乗せる（推測: BDS の中の決まった動き）。duration 秒だれも来なければ消える。
//! - wither_random_attack_pos_goal: 相手がいないとき、たまに（40〜80 tick・推測）まわり 10 ブロックのでたらめな所へ
//!   minecraft:wither_skull を撃つ。
//! - dragon*: St.dragon の段階で動く。holdingpattern（家＝出てきた所のまわり半径 40・高さ +20 を回る。10 秒ごとに人がいれば
//!   1/3 で chargeplayer、1/5 で landing）・chargeplayer（いちばん近い人へ突っ込んで殴る・10 秒まで）・landing（家へ降りる）・
//!   flaming（降りて 5 秒、前 4 ブロックの 5 以内の人に instant_damage）・scanning（降りたまま 5 秒、20 以内に人がいれば
//!   chargeplayer）・takeoff（+20 まで上がって holdingpattern）・death（死んでから 200 tick 上がって消える。mod.rs）。
//!   回る速さ・時間・確率は推測（バニラのドラゴンは mobs/dragon.rs が Java の数で動かす）。

use super::*;
use crate::game::bp::entity::{DragonPhase, SearchDig};

fn stop(m: &mut Mob) {
    m.ai.goal = None;
    m.ai.path.clear();
}

fn held_name(m: &Mob, c: &Ctx) -> String {
    m.equipment.as_ref().map(|e| c.sh.tables.name(e.id).to_string()).unwrap_or_default()
}

fn fire(m: &mut Mob, c: &mut Ctx, t: &Option<Trig>) {
    if let Some(t) = t {
        let mut w = wd!(c);
        custom::fire_trig(m, t, c.rng, &mut w);
    }
}

/// 槍の数（delay tick, reach max, damage_multiplier, damage の max_duration tick, min_relative_speed）。
/// data/vanilla/1.26.66/bp/items/*_spear.json の minecraft:kinetic_weapon
fn spear(name: &str) -> Option<(u64, f32, f32, u64, f32)> {
    Some(match name.strip_prefix("minecraft:")? {
        "wooden_spear" => (15, 4.5, 0.7, 300, 4.6),
        "stone_spear" => (14, 4.5, 0.82, 275, 4.6),
        "copper_spear" => (13, 4.5, 0.82, 250, 4.6),
        "golden_spear" => (14, 4.5, 0.7, 275, 4.6),
        "iron_spear" => (12, 4.5, 0.95, 225, 4.6),
        "diamond_spear" => (10, 4.5, 1.075, 200, 4.6),
        "netherite_spear" => (8, 4.5, 1.2, 175, 4.6),
        _ => return None,
    })
}

pub(super) fn move_goal(m: &mut Mob, c: &mut Ctx, g: &Goal, i: usize, running: bool) -> bool {
    let age = m.age;
    let d = m.def();
    match &g.kind {
        GoalKind::Kinetic { approach, repo, cool, reach, min_speed, speed } => {
            let Some(sp) = spear(&held_name(m, c)) else { return false };
            let st = m.bpx.as_ref().unwrap();
            let Some((tid, feet, eye, _)) = target_of(m, st, c) else { return false };
            let dd = d2(feet, m.pos).sqrt();
            // goal_t2: 0 近づく・1 突っ込む（goal_t = 始めた時刻）・2 離れる
            let mut phase = if running { st.goal_t2[i] } else { 0 };
            m.ai.look_at = Some(eye);
            match phase {
                0 => {
                    if dd <= *approach {
                        phase = 1;
                        m.bpx.as_mut().unwrap().goal_t[i] = age;
                    } else {
                        go(m, c, feet, *speed);
                    }
                }
                1 => {
                    let t0 = m.bpx.as_ref().unwrap().goal_t[i];
                    // 近づく速さ（ブロック/秒）
                    let to = [feet[0] - m.pos[0], feet[2] - m.pos[2]];
                    let len = (to[0] * to[0] + to[1] * to[1]).sqrt().max(0.001);
                    let rel = (m.vel[0] * to[0] + m.vel[2] * to[1]) / len * 20.0;
                    let r = sp.1 * reach + d.width / 2.0 + 0.3;
                    if age >= t0 + sp.0 && dd <= r && rel >= sp.4 * min_speed && m.ai.attack_cd == 0 {
                        let dmg = d.attack + sp.2 * rel;
                        m.ai.attack_cd = 10;
                        match tid {
                            Id::P(p) => c.actions.push(Action::Melee { mob: m.rid, target: p, dmg }),
                            Id::M(r) => op(Op::HitMob { by: m.rid, target: r, dmg }),
                        }
                        phase = 2;
                    } else if age >= t0 + sp.3 {
                        phase = 2;
                    } else {
                        // 相手の向こうまで走り抜ける
                        let through = [feet[0] + to[0] / len * 3.0, feet[1], feet[2] + to[1] / len * 3.0];
                        go(m, c, through, speed * 1.6);
                    }
                }
                _ => {
                    if dd >= (cool.0 + cool.1) / 2.0 {
                        phase = 0;
                    } else {
                        let away = [m.pos[0] - feet[0], m.pos[2] - feet[2]];
                        let l = (away[0] * away[0] + away[1] * away[1]).sqrt().max(0.001);
                        let back = repo.1.max(repo.0);
                        go(m, c, [m.pos[0] + away[0] / l * back, m.pos[1], m.pos[2] + away[1] / l * back], *speed);
                    }
                }
            }
            m.bpx.as_mut().unwrap().goal_t2[i] = phase;
            true
        }
        GoalKind::JumpToBlock { cd, max_v, forbidden, min_dist, preferred, pref_chance, h, w, .. } => {
            if running {
                // 着いたら終わり
                if m.on_ground && age > m.bpx.as_ref().unwrap().goal_t2[i] + 2 {
                    let wait = cd.0 + c.rng.f32() * (cd.1 - cd.0).max(0.0);
                    m.bpx.as_mut().unwrap().goal_t[i] = age + (wait * 20.0) as u64;
                    return false;
                }
                return true;
            }
            let t = m.bpx.as_ref().unwrap().goal_t[i];
            if t == 0 {
                let wait = cd.0 + c.rng.f32() * (cd.1 - cd.0).max(0.0);
                m.bpx.as_mut().unwrap().goal_t[i] = age + (wait * 20.0) as u64;
                return false;
            }
            if !m.on_ground || age < t {
                return false;
            }
            let b = [m.pos[0].floor() as i32, m.pos[1].floor() as i32, m.pos[2].floor() as i32];
            let want_pref = !preferred.is_empty() && c.rng.f32() < *pref_chance;
            let mut best: Option<[i32; 3]> = None;
            for _ in 0..24 {
                let q = [b[0] + c.rng.range(-w, *w), b[1] + c.rng.range(-h, *h), b[2] + c.rng.range(-w, *w)];
                let dist = (((q[0] - b[0]).pow(2) + (q[2] - b[2]).pow(2)) as f32).sqrt();
                if dist < *min_dist || !c.t.standable(c.sh, q) {
                    continue;
                }
                let up = [q[0], q[1] + 1, q[2]];
                if c.t.block(c.sh, up) != c.sh.air || c.t.block(c.sh, [q[0], q[1] + 2, q[2]]) != c.sh.air {
                    continue;
                }
                let name = c.sh.blocks.by_hash(c.t.block(c.sh, q)).map(|x| x.name.clone()).unwrap_or_default();
                if forbidden.iter().any(|f| *f == name) {
                    continue;
                }
                let pref = preferred.iter().any(|f| *f == name);
                if want_pref && !pref {
                    if best.is_none() {
                        best = Some(q);
                    }
                    continue;
                }
                best = Some(q);
                break;
            }
            let Some(q) = best else {
                m.bpx.as_mut().unwrap().goal_t[i] = age + 20;
                return false;
            };
            // 放物線: 上がる高さ（着く所 +1.5）から上の速さ、かかる tick から横の速さ
            let to = [q[0] as f32 + 0.5, q[1] as f32 + 1.0, q[2] as f32 + 0.5];
            let dy = to[1] - m.pos[1];
            let peak = dy.max(0.0) + 1.5;
            let vy = (2.0 * 0.08 * peak).sqrt();
            let t_up = vy / 0.08;
            let t_down = (2.0 * (peak - dy) / 0.08).sqrt();
            let t = (t_up + t_down).max(1.0);
            let (dx, dz) = (to[0] - m.pos[0], to[2] - m.pos[2]);
            let hv = ((dx * dx + dz * dz).sqrt() / t).min(*max_v);
            let l = (dx * dx + dz * dz).sqrt().max(0.001);
            m.vel = [dx / l * hv, vy.min(*max_v * 1.5), dz / l * hv];
            m.on_ground = false;
            m.yaw = (-dx).atan2(dz).to_degrees();
            m.bpx.as_mut().unwrap().goal_t2[i] = age;
            stop(m);
            true
        }
        GoalKind::Hide { duration, poi, speed } => {
            // minecraft:hide（隠れる間の印の部品。behavior.hide はこれがある時だけ動かす＝推測。バニラの村人は両方を持つ）
            if d.bpx.as_deref().is_none_or(|x| x.parts.hide.is_none()) {
                return false;
            }
            let at = m.bpx.as_ref().unwrap().alarm_at;
            if at == 0 || age > at + (*duration * 20.0) as u64 {
                return false;
            }
            let mut dest = m.bpx.as_ref().unwrap().goal_t2[i];
            if dest == 0 || !running {
                let want = format!("_{poi}");
                let b = [m.pos[0].floor() as i32, m.pos[1].floor() as i32, m.pos[2].floor() as i32];
                let mut best: Option<([i32; 3], i32)> = None;
                for dx in -16..=16 {
                    for dz in -16..=16 {
                        for dy in -4..=4 {
                            let q = [b[0] + dx, b[1] + dy, b[2] + dz];
                            let ok = c.sh.blocks.by_hash(c.t.block(c.sh, q)).is_some_and(|x| x.name.ends_with(&want) || x.name == format!("minecraft:{poi}"));
                            let dd = dx * dx + dy * dy + dz * dz;
                            if ok && best.is_none_or(|x| dd < x.1) {
                                best = Some((q, dd));
                            }
                        }
                    }
                }
                let Some((q, _)) = best else { return false };
                dest = pack(q) | 1 << 63;
                m.bpx.as_mut().unwrap().goal_t2[i] = dest;
            }
            let q = unpack(dest & !(1 << 63));
            let to = [q[0] as f32 + 0.5, q[1] as f32, q[2] as f32 + 0.5];
            if d2(to, m.pos) > 1.5 * 1.5 {
                go(m, c, to, *speed);
            } else {
                stop(m);
            }
            true
        }
        GoalKind::PetSleep { speed, h, radius } => {
            const F_SLEEPING: u32 = 76;
            let bed = m.owner.and_then(|o| c.players.iter().find(|p| p.rid as i64 == o && p.dim == m.dim)).and_then(|p| p.sleeping);
            let on = bed.filter(|b| m.tamed && (b[1] - m.pos[1].floor() as i32).abs() <= *h && d2([b[0] as f32, b[1] as f32, b[2] as f32], m.pos) < 32.0 * 32.0);
            let Some(b) = on else {
                if running {
                    newmob::set_flag(m, F_SLEEPING, false);
                }
                return false;
            };
            let to = [b[0] as f32 + 0.5, b[1] as f32 + 0.5625, b[2] as f32 + 0.5];
            if d2(to, m.pos).sqrt() > radius + 0.5 {
                go(m, c, to, *speed);
            } else {
                stop(m);
                newmob::set_flag(m, F_SLEEPING, true);
            }
            true
        }
        GoalKind::SearchDig(s) => search_dig(m, c, s, i, running),
        GoalKind::HorseTrap { radius, duration } => {
            if m.bpx.as_ref().unwrap().goal_t2[i] != 0 {
                return false; // もう開いた
            }
            if m.bpx.as_ref().unwrap().goal_t[i] == 0 {
                m.bpx.as_mut().unwrap().goal_t[i] = age + (*duration * 20.0) as u64;
            }
            if c.players.iter().any(|p| p.dim == m.dim && p.targetable && d2(p.feet, m.pos) <= radius * radius) {
                m.bpx.as_mut().unwrap().goal_t2[i] = 1;
                op(Op::Trap { rid: m.rid });
                return false;
            }
            if age >= m.bpx.as_ref().unwrap().goal_t[i] {
                op(Op::Despawn { rid: m.rid });
            }
            false
        }
        GoalKind::WitherRandom => {
            let st = m.bpx.as_ref().unwrap();
            if target_of(m, st, c).is_some() || age < st.goal_t[i] {
                return false;
            }
            m.bpx.as_mut().unwrap().goal_t[i] = age + c.rng.range(40, 80) as u64;
            let to = [m.pos[0] + c.rng.f32() * 20.0 - 10.0, m.pos[1] + c.rng.f32() * 6.0 - 4.0, m.pos[2] + c.rng.f32() * 20.0 - 10.0];
            op(Op::Shoot { by: m.rid, def: "minecraft:wither_skull".into(), to, power: 1.0 });
            false
        }
        GoalKind::Dragon(p) => dragon(m, c, *p, g, running),
        _ => false,
    }
}

fn search_dig(m: &mut Mob, c: &mut Ctx, s: &SearchDig, i: usize, running: bool) -> bool {
    const F_SEARCHING: u32 = 113;
    const F_DIGGING: u32 = 106;
    let age = m.age;
    // goal_t2: 行き先（pack | 1<<63）。goal_t: 次に始めてよい時刻 / 掘り始めた時刻（掘っている間は St.send_done の 1<<31 を立てる＝使い回し）
    let fail = |m: &mut Mob, c: &mut Ctx, dig: bool| {
        newmob::set_flag(m, F_SEARCHING, false);
        newmob::set_flag(m, F_DIGGING, false);
        fire(m, c, if dig { &s.on_fail_dig } else { &s.on_fail_search });
        let st = m.bpx.as_mut().unwrap();
        st.goal_t2[i] = 0;
        st.goal_t[i] = age + ((s.cd.0 + c.rng.f32() * (s.cd.1 - s.cd.0).max(0.0)) * 20.0) as u64 + 20;
    };
    let hunted = m.ai.target.is_some() || m.bpx.as_ref().unwrap().prey.is_some();
    if !running {
        if hunted || age < m.bpx.as_ref().unwrap().goal_t[i] || !m.on_ground {
            return false;
        }
        let b = [m.pos[0].floor() as i32, m.pos[1].floor() as i32, m.pos[2].floor() as i32];
        let mut found = None;
        for _ in 0..s.retries {
            let q = [b[0] + c.rng.range(-s.xz, s.xz), b[1] + c.rng.range(-s.y, s.y), b[2] + c.rng.range(-s.xz, s.xz)];
            let name = c.sh.blocks.by_hash(c.t.block(c.sh, q)).map(|x| x.name.clone()).unwrap_or_default();
            if s.blocks.iter().any(|x| *x == name) && c.t.block(c.sh, [q[0], q[1] + 1, q[2]]) == c.sh.air {
                found = Some(q);
                break;
            }
        }
        let Some(q) = found else {
            fail(m, c, false);
            return false;
        };
        let st = m.bpx.as_mut().unwrap();
        st.goal_t2[i] = pack([q[0], q[1] + 1, q[2]]) | 1 << 63;
        st.goal_t[i] = age; // 歩き出した時刻
        newmob::set_flag(m, F_SEARCHING, true);
        fire(m, c, &s.on_search);
    }
    let dest = m.bpx.as_ref().unwrap().goal_t2[i];
    if dest == 0 {
        return false;
    }
    let digging = dest & (1 << 62) != 0;
    let q = unpack(dest & !(3 << 62));
    let to = [q[0] as f32 + 0.5, q[1] as f32, q[2] as f32 + 0.5];
    let t0 = m.bpx.as_ref().unwrap().goal_t[i];
    if hunted {
        fail(m, c, digging);
        return false;
    }
    if !digging {
        if d2(to, m.pos).sqrt() <= s.radius {
            stop(m);
            newmob::set_flag(m, F_SEARCHING, false);
            newmob::set_flag(m, F_DIGGING, true);
            fire(m, c, &s.on_dig);
            let dur = s.dig.0 + c.rng.f32() * (s.dig.1 - s.dig.0).max(0.0);
            let st = m.bpx.as_mut().unwrap();
            st.goal_t2[i] = dest | 1 << 62;
            // 掘り始めた時刻と長さ（tick）を goal_t に詰める
            st.goal_t[i] = (age << 16) | ((dur * 20.0) as u64 & 0xffff);
            return true;
        }
        if age > t0 + 400 {
            fail(m, c, false);
            return false;
        }
        go(m, c, to, s.speed);
        return true;
    }
    stop(m);
    let start = t0 >> 16;
    let len = t0 & 0xffff;
    let el = age.saturating_sub(start);
    let spawn_at = (s.spawn_after * 20.0) as u64;
    if el == spawn_at.min(len) && !s.table.is_empty() {
        let a = m.yaw.to_radians();
        let at = [m.pos[0] - a.sin() * s.offset, m.pos[1] + 0.3, m.pos[2] + a.cos() * s.offset];
        op(Op::Loot { from: m.rid, table: s.table.clone(), at });
        fire(m, c, &s.on_found);
    }
    if el >= len {
        newmob::set_flag(m, F_DIGGING, false);
        fire(m, c, &s.on_success);
        let st = m.bpx.as_mut().unwrap();
        st.goal_t2[i] = 0;
        st.goal_t[i] = age + ((s.cd.0 + c.rng.f32() * (s.cd.1 - s.cd.0).max(0.0)) * 20.0) as u64 + 1;
        return false;
    }
    true
}

fn phase_no(p: DragonPhase) -> u8 {
    p as u8
}

fn has_phase(x: &X, p: DragonPhase) -> bool {
    x.goals.iter().any(|g| g.kind == GoalKind::Dragon(p))
}

fn set_phase(m: &mut Mob, p: DragonPhase) {
    let st = m.bpx.as_mut().unwrap();
    st.dragon = phase_no(p);
    st.dragon_at = m.age;
}

/// 飛んで向かう（重力は physics が掛ける。毎 tick 速さを決め直す）
fn fly_to(m: &mut Mob, to: [f32; 3], speed: f32) {
    let v = [to[0] - m.pos[0], to[1] - m.pos[1], to[2] - m.pos[2]];
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(0.001);
    let s = speed.min(l);
    m.vel = [v[0] / l * s, v[1] / l * s + 0.08, v[2] / l * s];
    m.yaw = (-v[0]).atan2(v[2]).to_degrees();
    m.on_ground = false;
    m.ai.goal = None;
    m.ai.path.clear();
}

fn dragon(m: &mut Mob, c: &mut Ctx, p: DragonPhase, g: &Goal, _running: bool) -> bool {
    let d = m.def();
    let Some(x) = d.bpx.as_deref() else { return false };
    let age = m.age;
    let cur = m.bpx.as_ref().unwrap().dragon;
    // 今の段階の振る舞いが無ければ holdingpattern へ
    let cur_p = [DragonPhase::Holding, DragonPhase::Scanning, DragonPhase::Charge, DragonPhase::Landing, DragonPhase::Flaming, DragonPhase::Takeoff, DragonPhase::Death]
        .into_iter()
        .find(|q| phase_no(*q) == cur)
        .unwrap_or(DragonPhase::Holding);
    if !has_phase(x, cur_p) && cur_p != DragonPhase::Holding {
        set_phase(m, DragonPhase::Holding);
    }
    if m.bpx.as_ref().unwrap().dragon != phase_no(p) || p == DragonPhase::Death {
        return false;
    }
    let _ = g;
    let since = age.saturating_sub(m.bpx.as_ref().unwrap().dragon_at);
    let home = m.bpx.as_ref().unwrap().home.unwrap_or(m.pos);
    let near: Option<(ConnId, [f32; 3])> = c
        .players
        .iter()
        .filter(|q| q.dim == m.dim && q.targetable)
        .map(|q| (q.id, q.feet))
        .min_by(|a, b| d2(a.1, m.pos).total_cmp(&d2(b.1, m.pos)));
    match p {
        DragonPhase::Holding => {
            let a = (age as f32) * 0.012;
            fly_to(m, [home[0] + a.cos() * 40.0, home[1] + 20.0, home[2] + a.sin() * 40.0], 0.6);
            if since > 0 && since % 200 == 0 && near.is_some_and(|n| d2(n.1, m.pos) < 150.0 * 150.0) {
                let r = c.rng.range(0, 14);
                if r < 5 && has_phase(x, DragonPhase::Charge) {
                    set_phase(m, DragonPhase::Charge);
                } else if r < 8 && has_phase(x, DragonPhase::Landing) {
                    set_phase(m, DragonPhase::Landing);
                }
            }
        }
        DragonPhase::Charge => {
            let Some((pid, feet)) = near else {
                set_phase(m, DragonPhase::Holding);
                return true;
            };
            fly_to(m, [feet[0], feet[1] + 1.0, feet[2]], 1.0);
            if d2(feet, m.pos) < (d.width / 2.0 + 2.0).powi(2) && m.ai.attack_cd == 0 {
                m.ai.attack_cd = 20;
                c.actions.push(Action::Melee { mob: m.rid, target: pid, dmg: d.attack.max(10.0) });
                set_phase(m, DragonPhase::Holding);
            } else if since > 200 {
                set_phase(m, DragonPhase::Holding);
            }
        }
        DragonPhase::Landing => {
            fly_to(m, [home[0], home[1], home[2]], 0.6);
            if d2(home, m.pos) < 2.0 * 2.0 || since > 400 {
                m.vel = [0.0, 0.0, 0.0];
                set_phase(m, if has_phase(x, DragonPhase::Flaming) { DragonPhase::Flaming } else { DragonPhase::Scanning });
            }
        }
        DragonPhase::Flaming => {
            stop(m);
            m.vel[0] = 0.0;
            m.vel[2] = 0.0;
            if since % 10 == 5 {
                let a = m.yaw.to_radians();
                let front = [m.pos[0] - a.sin() * 4.0, m.pos[1], m.pos[2] + a.cos() * 4.0];
                for q in c.players.iter().filter(|q| q.dim == m.dim && q.targetable && d2(q.feet, front) < 25.0) {
                    op(Op::EffectP { player: q.id, effect: "instant_damage".into(), secs: 1.0 });
                }
            }
            if since >= 100 {
                set_phase(m, if has_phase(x, DragonPhase::Scanning) { DragonPhase::Scanning } else { DragonPhase::Takeoff });
            }
        }
        DragonPhase::Scanning => {
            stop(m);
            m.vel[0] = 0.0;
            m.vel[2] = 0.0;
            if let Some((_, feet)) = near.filter(|n| d2(n.1, m.pos) < 20.0 * 20.0) {
                m.ai.look_at = Some(feet);
                if since > 25 && has_phase(x, DragonPhase::Charge) {
                    set_phase(m, DragonPhase::Charge);
                    return true;
                }
            }
            if since >= 100 {
                set_phase(m, if has_phase(x, DragonPhase::Takeoff) { DragonPhase::Takeoff } else { DragonPhase::Holding });
            }
        }
        DragonPhase::Takeoff => {
            fly_to(m, [home[0], home[1] + 20.0, home[2] + 10.0], 0.5);
            if m.pos[1] >= home[1] + 19.0 || since > 200 {
                set_phase(m, DragonPhase::Holding);
            }
        }
        DragonPhase::Death => {}
    }
    true
}

/// 死んでから消えるまでの tick（dragondeath があれば 200 で上がりながら・mod.rs）
pub fn death_ticks(m: &Mob) -> u32 {
    if m.def().bpx.as_deref().is_some_and(|x| has_phase(x, DragonPhase::Death)) {
        200
    } else {
        20
    }
}
