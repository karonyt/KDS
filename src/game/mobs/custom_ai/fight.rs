//! 独自モブの「戦い・狙い・飼い主」の振る舞い（BDS 1.26.70.3 の behavior.* のうち、バニラでは 1 体ずつ Rust で書いてあるもの）。
//! バニラの動き（ガーディアンのレーザー・ウォーデンのソニックブーム・クリーパーの導火線・ラヴェジャーの吠え・
//! シルバーフィッシュ・キツネの飛びかかり）を、JSON の引数で動くように写したもの。
//!
//! - swell: start_distance 以内の見える相手で導火線に火（explode の fuse_length）。stop_distance より離れる・見えないと消える。
//! - stomp_turtle_egg: search_range・search_height の中のカメの卵へ行き、着いたら踏む（卵を 1 つ減らす。最後の 1 つで壊れる）。
//! - beg: 好きな物（items）を持った look_distance 以内の人を look_time の間見つめる（止まる）。
//! - fire_at_target: attack_range の中の見える相手へ、pre_shoot_delay 溜めて projectile_def を撃つ。次は post_shoot_delay + attack_cooldown 後。
//!   ブリーズのウィンドチャージはバニラと同じ撃ち方（thrown.rs）。
//! - move_around_target: 相手の周り destination_position_range の所へ歩く（相手まで 24 以内）。
//! - jump_around_target: 地面か水の中で、相手の周り 4〜8 の所へ跳ぶ（jump_cooldown_duration おき）。
//! - knockback_roar: duration の間止まり、attack_time で knockback_range の中を吹き飛ばす（knockback_filters・damage_filters）。終わりに on_roar_end。
//! - roar: 相手を見つけたとき duration の間止まって吠える。
//! - sonic_boom: 15 以内の相手へ溜め（1.7 秒）のあと、防具で減らない傷と吹き飛び。attack_cooldown おき。
//! - guardian_attack: 16 以内の見える相手へ 80 tick 溜めて（actor data 6 で光線）魔法 1（ハード +2）+ attack。
//! - stalk_and_pounce_on_target: max_stalk_dist の中の相手へ stalk_speed で近づき、pounce_max_dist 以内で飛びかかる。
//! - ocelot_sit_on_block: 飼われていて座っていないとき、たまに 8 以内のチェスト・かまど・ベッドの上へ行ってしばらく止まる。
//! - silverfish_merge_with_stone: 相手がいないとき、1/10 で隣の石を虫食いにして消える（mobGriefing）。
//! - silverfish_wake_up_friends: 傷を受けたら、周り（横 10・縦 5）の虫食いブロックからシルバーフィッシュを出す。
//! - target_when_pushed: 体が重なった相手（entity_types）を percent_chance % で狙う。
//! - owner_hurt_by_target・owner_hurt_target・defend_trusted_target: tame.rs の飼い主の出来事から owner_event。
//!
//! goal_t・goal_t2（振る舞いごとの時刻）を使う。St には足さない。

use super::*;

/// 近くの名前の合うブロック（近い所から・数を限る）
fn find_block(m: &Mob, c: &mut Ctx, range: i32, height: i32, ok: impl Fn(&str) -> bool) -> Option<[i32; 3]> {
    let p = [m.pos[0].floor() as i32, m.pos[1].floor() as i32, m.pos[2].floor() as i32];
    let mut n = 0;
    for rr in 0..=range.min(10) {
        for dx in -rr..=rr {
            for dz in -rr..=rr {
                if dx.abs() != rr && dz.abs() != rr {
                    continue;
                }
                for dy in -height..=height {
                    n += 1;
                    if n > 2000 {
                        return None;
                    }
                    let q = [p[0] + dx, p[1] + dy, p[2] + dz];
                    let h = c.t.block(c.sh, q);
                    if c.sh.blocks.by_hash(h).is_some_and(|b| ok(&b.name)) {
                        return Some(q);
                    }
                }
            }
        }
    }
    None
}

fn stop(m: &mut Mob) {
    m.ai.goal = None;
    m.ai.path.clear();
}

fn hdist(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// 狙う振る舞い（target_when_pushed）。決めたら true
pub(super) fn target_goal(m: &mut Mob, c: &mut Ctx, g: &Goal) -> bool {
    let GoalKind::WhenPushed { types, chance } = &g.kind else { return false };
    if m.ai.target.is_some() || m.bpx.as_ref().unwrap().prey.is_some() {
        return false;
    }
    let w = m.def().width;
    let h = m.def().height;
    for o in nearby(m, c, w + 1.5) {
        if o.id == Id::M(m.rid) || !o.targetable {
            continue;
        }
        let ow = o.def.map(|d| d.width).unwrap_or(0.6);
        let r = (w + ow) / 2.0;
        if (o.pos[0] - m.pos[0]).abs() > r || (o.pos[2] - m.pos[2]).abs() > r || o.pos[1] > m.pos[1] + h || o.pos[1] + o.height < m.pos[1] {
            continue;
        }
        if c.rng.f32() * 100.0 >= *chance {
            continue;
        }
        let ok = types.is_empty()
            || types.iter().any(|t| {
                let mut wd = wd!(c);
                wd.other = Some(o.clone());
                custom::check(m, &t.filters, c.rng, &mut wd)
            });
        if ok {
            let mut st = m.bpx.take().unwrap();
            set_target(m, &mut st, Some(o.id));
            m.bpx = Some(st);
            return true;
        }
    }
    false
}

/// 飼い主の出来事（tame.rs から）: 飼い主を殴ったモブ（hurt = true）・飼い主が殴ったモブ。
/// owner_hurt_by_target・defend_trusted_target（within_radius）は前、owner_hurt_target は後
pub fn owner_event(m: &mut Mob, target: u64, target_pos: [f32; 3], hurt: bool) {
    let Some(x) = m.def().bpx.as_deref() else { return };
    if m.rid == target || m.bpx.as_ref().is_some_and(|s| s.sitting) {
        return;
    }
    let ok = x.goals.iter().any(|g| match &g.kind {
        GoalKind::OwnerHurtBy => hurt,
        GoalKind::OwnerHurtTarget => !hurt,
        GoalKind::Defend { within, .. } => hurt && g.name == molang::sym("defend_trusted_target") && d2(target_pos, m.pos) <= within * within,
        _ => false,
    });
    if !ok {
        return;
    }
    let mut st = m.bpx.take().unwrap_or_default();
    set_target(m, &mut st, Some(Id::M(target)));
    m.bpx = Some(st);
}

/// 動きの振る舞い。動いたら true
pub(super) fn move_goal(m: &mut Mob, c: &mut Ctx, g: &Goal, i: usize, running: bool) -> bool {
    let d = m.def();
    let age = m.age;
    match &g.kind {
        GoalKind::Swell { start, stop: stop_d } => {
            let st = m.bpx.as_ref().unwrap();
            let t = target_of(m, st, c);
            let lit = st.fuse > 0;
            let keep = t.as_ref().is_some_and(|t| {
                let dd = d2(t.1, m.pos).sqrt();
                if running || lit { dd <= *stop_d } else { dd <= *start }
            }) && t.as_ref().is_some_and(|t| ai::sees(c, m.eye(), t.2));
            if !keep {
                if lit && running {
                    // 離れた: 導火線を消す
                    m.bpx.as_mut().unwrap().fuse = 0;
                    m.ai.x.lo &= !(1 << 10);
                    m.meta_dirty = true;
                }
                return false;
            }
            let t = t.unwrap();
            if !lit {
                let n = (d.explode.map(|e| e.1).unwrap_or(1.5) * 20.0).max(1.0) as i32;
                m.bpx.as_mut().unwrap().fuse = n;
                m.meta_dirty = true;
                c.actions.push(Action::Sound { mob: m.rid, name: "fuse" });
            }
            m.ai.look_at = Some(t.2);
            stop(m);
            true
        }
        GoalKind::StompEgg { range, height, speed, radius, interval } => {
            let egg = |n: &str| n == "minecraft:turtle_egg";
            let found = m.bpx.as_ref().unwrap().goal_t2[i];
            if found != 0 {
                let q = unpack(found);
                let h = c.t.block(c.sh, q);
                if !c.sh.blocks.by_hash(h).is_some_and(|b| egg(&b.name)) {
                    m.bpx.as_mut().unwrap().goal_t2[i] = 0;
                    return false;
                }
                let tgt = [q[0] as f32 + 0.5, q[1] as f32, q[2] as f32 + 0.5];
                if hdist(tgt, m.pos) <= *radius && (m.pos[1] - tgt[1]).abs() < 1.5 {
                    // 上で跳ねて、着いてから 3 秒で残りが全部なくなる（BDS 1.26.70.3 12/24 bp/KaroZe1。crops.rs の stomp と同じ）。
                    // goal_t は、卵へ向かっている間は 0・着いたら着いた時
                    let since = m.bpx.as_ref().unwrap().goal_t[i];
                    if since == 0 {
                        m.bpx.as_mut().unwrap().goal_t[i] = age.max(1);
                    } else if age >= since + super::super::crops::STOMP_TICKS {
                        op(Op::SetHash { at: q, hash: c.sh.air, force: false, fx: Some(h) });
                        m.bpx.as_mut().unwrap().goal_t2[i] = 0;
                        m.bpx.as_mut().unwrap().goal_t[i] = age + *interval as u64;
                        stop(m);
                        return false;
                    } else if (age - since) % 30 == 10 && m.on_ground {
                        m.vel[1] = 0.34;
                    }
                    m.ai.goal = Some((tgt, *speed));
                    m.ai.path.clear();
                    return true;
                }
                m.bpx.as_mut().unwrap().goal_t[i] = 0;
                go(m, c, tgt, *speed);
                return true;
            }
            if running || age < m.bpx.as_ref().unwrap().goal_t[i] {
                return false;
            }
            m.bpx.as_mut().unwrap().goal_t[i] = age + *interval as u64;
            // 探すのは 9 回に 1 回（interval 20 で、歩き出すまで平均 179 tick）
            if c.rng.next() % 9 != 0 {
                return false;
            }
            match find_block(m, c, *range, *height, egg) {
                Some(q) => {
                    m.bpx.as_mut().unwrap().goal_t2[i] = pack(q);
                    m.bpx.as_mut().unwrap().goal_t[i] = 0;
                    true
                }
                None => false,
            }
        }
        GoalKind::Beg { items, dist, time } => {
            let until = m.bpx.as_ref().unwrap().goal_t[i];
            if !running && (c.tick + m.rid) % 5 != 0 {
                return false;
            }
            let e = m.eye();
            let p = c.players.iter().filter(|p| p.dim == m.dim && !p.held.is_empty() && items.iter().any(|x| *x == p.held) && d2(e, p.eye) < dist * dist).min_by(|a, b| d2(e, a.eye).total_cmp(&d2(e, b.eye))).map(|p| p.eye);
            let Some(pe) = p else { return false };
            if !running {
                let secs = time.0 + c.rng.f32() * (time.1 - time.0).max(0.0);
                m.bpx.as_mut().unwrap().goal_t[i] = age + (secs * 20.0) as u64;
            } else if age >= until {
                return false;
            }
            m.ai.look_at = Some(pe);
            stop(m);
            true
        }
        GoalKind::FireAt { def, range, cooldown, pre, post } => {
            let st = m.bpx.as_ref().unwrap();
            let Some((_, feet, eye, _)) = target_of(m, st, c) else { return false };
            let (start, next) = (st.goal_t[i], st.goal_t2[i]);
            if !running && age < next {
                return false;
            }
            let dd = d2(m.eye(), eye).sqrt();
            if dd < range.0 || dd > range.1 || ((c.tick + m.rid) % 4 == 0 && !ai::sees(c, m.eye(), eye)) {
                return false;
            }
            if !running {
                m.bpx.as_mut().unwrap().goal_t[i] = age;
                stop(m);
                m.ai.look_at = Some(eye);
                return true;
            }
            m.ai.look_at = Some(eye);
            stop(m);
            if age >= start + (pre * 20.0) as u64 {
                let to = [feet[0], (feet[1] + eye[1]) / 2.0, feet[2]];
                if def.contains("wind_charge") {
                    c.actions.push(Action::New { mob: m.rid, act: super::super::newmob::Act::Wind(to) });
                } else if !def.is_empty() {
                    op(Op::Shoot { by: m.rid, def: def.clone(), to, power: 1.6 });
                }
                m.bpx.as_mut().unwrap().goal_t2[i] = age + ((post + cooldown) * 20.0) as u64;
                return false;
            }
            true
        }
        GoalKind::MoveAround { range, speed } => {
            let st = m.bpx.as_ref().unwrap();
            let Some((_, feet, _, _)) = target_of(m, st, c) else { return false };
            if d2(feet, m.pos) > 24.0 * 24.0 || !m.on_ground {
                return false;
            }
            if running && m.ai.goal.is_some() {
                return true;
            }
            if running {
                return false; // 着いた
            }
            let a = c.rng.f32() * std::f32::consts::TAU;
            let r = range.0 + c.rng.f32() * (range.1 - range.0).max(0.0);
            go(m, c, [feet[0] + a.cos() * r, feet[1], feet[2] + a.sin() * r], *speed);
            m.ai.goal.is_some()
        }
        GoalKind::JumpAround { cooldown } => {
            let st = m.bpx.as_ref().unwrap();
            let Some((_, feet, _, _)) = target_of(m, st, c) else { return false };
            if age < st.goal_t2[i] || !(m.on_ground || physics::in_water(c.t, c.sh, m.pos, d.height)) {
                return false;
            }
            let a = c.rng.f32() * std::f32::consts::TAU;
            let r = 4.0 + c.rng.f32() * 4.0;
            let to = [feet[0] + a.cos() * r, feet[1], feet[2] + a.sin() * r];
            let (dx, dz) = (to[0] - m.pos[0], to[2] - m.pos[2]);
            // 跳ぶ時間 ≒ 20 tick で着く速さ
            m.vel = [dx / 20.0, 0.75, dz / 20.0];
            m.on_ground = false;
            m.bpx.as_mut().unwrap().goal_t2[i] = age + (cooldown * 20.0) as u64 + 30;
            stop(m);
            c.actions.push(Action::Sound { mob: m.rid, name: "jump" });
            true
        }
        GoalKind::Roar { duration, attack, dmg, h, v, range, cooldown, kb_filters, dmg_filters, on_end } => {
            let (start, next) = { (m.bpx.as_ref().unwrap().goal_t[i], m.bpx.as_ref().unwrap().goal_t2[i]) };
            if !running {
                if age < next {
                    return false;
                }
                m.bpx.as_mut().unwrap().goal_t[i] = age;
                c.actions.push(Action::Sound { mob: m.rid, name: "roar" });
                stop(m);
                return true;
            }
            stop(m);
            if age == start + (attack * 20.0) as u64 {
                let mut players = vec![];
                let mut mobs = vec![];
                for o in nearby(m, c, *range) {
                    if o.id == Id::M(m.rid) {
                        continue;
                    }
                    let mut wd = wd!(c);
                    wd.other = Some(o.clone());
                    if !custom::check(m, kb_filters, c.rng, &mut wd) {
                        continue;
                    }
                    let mut wd = wd!(c);
                    wd.other = Some(o.clone());
                    let hurt = custom::check(m, dmg_filters, c.rng, &mut wd);
                    match o.id {
                        Id::P(p) => players.push((p, hurt)),
                        Id::M(r) => mobs.push((r, hurt)),
                    }
                }
                op(Op::Push { mob: m.rid, players, mobs, dmg: *dmg, h: *h, v: *v });
            }
            if age >= start + (duration * 20.0).max(1.0) as u64 {
                m.bpx.as_mut().unwrap().goal_t2[i] = age + (cooldown * 20.0) as u64;
                if let Some(t) = on_end {
                    let mut wd = wd!(c);
                    custom::fire_trig(m, t, c.rng, &mut wd);
                }
                return false;
            }
            true
        }
        GoalKind::Shout { duration } => {
            let st = m.bpx.as_ref().unwrap();
            let t = target_of(m, st, c);
            let (start, done) = (st.goal_t[i], st.goal_t2[i]);
            let Some(t) = t else {
                m.bpx.as_mut().unwrap().goal_t2[i] = 0;
                return false;
            };
            if done == 0 {
                let st = m.bpx.as_mut().unwrap();
                st.goal_t[i] = age;
                st.goal_t2[i] = 1;
                c.actions.push(Action::Sound { mob: m.rid, name: "roar" });
            } else if age >= start + (duration * 20.0) as u64 {
                return false;
            }
            m.ai.look_at = Some(t.2);
            stop(m);
            true
        }
        GoalKind::SonicBoom { duration, dmg, h, v, cooldown, speed } => {
            let st = m.bpx.as_ref().unwrap();
            let Some((tid, feet, eye, _)) = target_of(m, st, c) else { return false };
            let (start, next) = (st.goal_t[i], st.goal_t2[i]);
            let near = hdist(feet, m.pos) <= 15.0 && (feet[1] - m.pos[1]).abs() <= 20.0;
            if !running {
                if age < next || !near {
                    return false;
                }
                m.bpx.as_mut().unwrap().goal_t[i] = age;
                c.actions.push(Action::Sound { mob: m.rid, name: "sonic_charge" });
                stop(m);
                m.ai.look_at = Some(eye);
                return true;
            }
            m.ai.look_at = Some(eye);
            stop(m);
            let _ = speed;
            // 溜めの終わり（BDS のウォーデン: 34 tick）に当てる
            let hit_at = start + 34.min((duration * 20.0) as u64);
            if age == hit_at && near {
                c.actions.push(Action::Sound { mob: m.rid, name: "sonic_boom" });
                match tid {
                    Id::P(p) => c.actions.push(Action::New {
                        mob: m.rid,
                        act: super::super::newmob::Act::Zap { target: p, dmg: *dmg, key: "death.attack.sonicBoom", armour: false, kb: [*h, *v], fx: true },
                    }),
                    Id::M(r) => op(Op::HitMob { by: m.rid, target: r, dmg: *dmg }),
                }
            }
            if age >= start + (duration * 20.0).max(35.0) as u64 {
                m.bpx.as_mut().unwrap().goal_t2[i] = age + (cooldown * 20.0) as u64;
                return false;
            }
            true
        }
        GoalKind::Beam { elder } => {
            let st = m.bpx.as_ref().unwrap();
            let t = target_of(m, st, c);
            let start = st.goal_t[i];
            let ok = t.as_ref().is_some_and(|t| d2(t.2, m.eye()) <= 16.0 * 16.0 && ai::sees(c, m.eye(), t.2));
            let Some((tid, _, eye, _)) = t.filter(|_| ok) else {
                if m.ai.x.beam_uid != 0 {
                    m.ai.x.beam_uid = 0;
                    m.meta_dirty = true;
                }
                return false;
            };
            if !running || m.ai.x.beam_uid == 0 {
                m.bpx.as_mut().unwrap().goal_t[i] = age;
                m.ai.x.beam_uid = match tid {
                    Id::P(p) => c.players.iter().find(|q| q.id == p).map(|q| q.rid as i64).unwrap_or(0),
                    Id::M(r) => r as i64,
                };
                m.meta_dirty = true;
                stop(m);
                return true;
            }
            m.ai.look_at = Some(eye);
            stop(m);
            if age >= start + if *elder { 60 } else { 80 } {
                let magic = 1.0 + if c.difficulty >= 3 { 2.0 } else { 0.0 };
                match tid {
                    Id::P(p) => {
                        c.actions.push(Action::New { mob: m.rid, act: super::super::newmob::Act::Zap { target: p, dmg: magic, key: "death.attack.indirectMagic", armour: false, kb: [0.0; 2], fx: false } });
                        if d.attack > 0.0 {
                            c.actions.push(Action::Melee { mob: m.rid, target: p, dmg: d.attack });
                        }
                    }
                    Id::M(r) => op(Op::HitMob { by: m.rid, target: r, dmg: magic + d.attack }),
                }
                // 当てたら相手を忘れる（バニラと同じ）
                m.ai.x.beam_uid = 0;
                m.meta_dirty = true;
                let mut st = m.bpx.take().unwrap();
                set_target(m, &mut st, None);
                m.bpx = Some(st);
                return false;
            }
            true
        }
        GoalKind::Pounce { stalk, max_stalk, leap_h, leap_d, pounce, strike } => {
            let st = m.bpx.as_ref().unwrap();
            let Some((_, feet, eye, _)) = target_of(m, st, c) else { return false };
            let h = hdist(feet, m.pos);
            if h > *max_stalk || h <= *strike {
                return false;
            }
            m.ai.look_at = Some(eye);
            if h <= *pounce && m.on_ground && age >= st.goal_t2[i] {
                let (dx, dz) = ((feet[0] - m.pos[0]) / h, (feet[2] - m.pos[2]) / h);
                m.vel = [dx * leap_d, *leap_h, dz * leap_d];
                m.on_ground = false;
                m.bpx.as_mut().unwrap().goal_t2[i] = age + 40;
                stop(m);
                return true;
            }
            go(m, c, feet, *stalk);
            true
        }
        GoalKind::SitOnBlock { speed } => {
            if !m.tamed || m.bpx.as_ref().unwrap().sitting {
                return false;
            }
            let seat = |n: &str| n == "minecraft:chest" || n == "minecraft:furnace" || n == "minecraft:lit_furnace" || n == "minecraft:bed";
            let (until, found) = (m.bpx.as_ref().unwrap().goal_t[i], m.bpx.as_ref().unwrap().goal_t2[i]);
            if found != 0 {
                let q = unpack(found);
                let tgt = [q[0] as f32 + 0.5, q[1] as f32 + 1.0, q[2] as f32 + 0.5];
                if age >= until {
                    m.bpx.as_mut().unwrap().goal_t2[i] = 0;
                    return false;
                }
                if hdist(tgt, m.pos) < 0.7 && (m.pos[1] - tgt[1]).abs() < 0.6 {
                    stop(m);
                } else {
                    go(m, c, tgt, *speed);
                }
                return true;
            }
            if running || c.rng.next() % 200 != 0 {
                return false;
            }
            let Some(q) = find_block(m, c, 8, 1, seat) else { return false };
            let st = m.bpx.as_mut().unwrap();
            st.goal_t2[i] = pack(q);
            st.goal_t[i] = age + 1200 + c.rng.next() % 1200;
            true
        }
        GoalKind::MergeStone => {
            let st = m.bpx.as_ref().unwrap();
            if running || st.prey.is_some() || m.ai.target.is_some() || m.ai.goal.is_some() || !c.sh.body.gamerules.bool("mobgriefing") || c.rng.next() % 10 != 0 {
                return false;
            }
            let dirs = [[1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1], [0, 1, 0], [0, -1, 0]];
            let dv = dirs[(c.rng.next() % 6) as usize];
            let q = [m.pos[0].floor() as i32 + dv[0], (m.pos[1] + 0.5).floor() as i32 + dv[1], m.pos[2].floor() as i32 + dv[2]];
            let h = c.t.block(c.sh, q);
            let Some(name) = c.sh.blocks.by_hash(h).map(|b| b.name.clone()) else { return false };
            let Some(inf) = infested_of(&name).and_then(|n| c.sh.blocks.default_of(n)).map(|b| b.network_hash) else { return false };
            op(Op::SetHash { at: q, hash: inf, force: false, fx: None });
            op(Op::Despawn { rid: m.rid });
            true
        }
        GoalKind::WakeFriends => {
            let st = m.bpx.as_ref().unwrap();
            if st.hurt_at == 0 || st.hurt_at + 1 < age || st.hurt_by.is_none() || st.goal_t[i] == st.hurt_at {
                return false;
            }
            m.bpx.as_mut().unwrap().goal_t[i] = age;
            let p = [m.pos[0].floor() as i32, m.pos[1].floor() as i32, m.pos[2].floor() as i32];
            let grief = c.sh.body.gamerules.bool("mobgriefing");
            let mut n = 0;
            'o: for dy in -5..=5 {
                for dx in -10..=10 {
                    for dz in -10..=10 {
                        let q = [p[0] + dx, p[1] + dy, p[2] + dz];
                        let h = c.t.block(c.sh, q);
                        let Some(name) = c.sh.blocks.by_hash(h).map(|b| b.name.clone()) else { continue };
                        let Some(plain) = plain_of(&name) else { continue };
                        let to = if grief { c.sh.air } else { c.sh.blocks.default_of(plain).map(|b| b.network_hash).unwrap_or(c.sh.air) };
                        op(Op::SetHash { at: q, hash: to, force: true, fx: grief.then_some(h) });
                        op(Op::Spawn { from: m.rid, entity: "minecraft:silverfish".into(), event: None, count: 1, baby: false });
                        n += 1;
                        if n >= 8 || c.rng.next() % 2 == 0 {
                            break 'o;
                        }
                    }
                }
            }
            false
        }
        _ => false,
    }
}

const INFESTED: [(&str, &str); 7] = [
    ("minecraft:stone", "minecraft:infested_stone"),
    ("minecraft:cobblestone", "minecraft:infested_cobblestone"),
    ("minecraft:stone_bricks", "minecraft:infested_stone_bricks"),
    ("minecraft:mossy_stone_bricks", "minecraft:infested_mossy_stone_bricks"),
    ("minecraft:cracked_stone_bricks", "minecraft:infested_cracked_stone_bricks"),
    ("minecraft:chiseled_stone_bricks", "minecraft:infested_chiseled_stone_bricks"),
    ("minecraft:deepslate", "minecraft:infested_deepslate"),
];

fn infested_of(n: &str) -> Option<&'static str> {
    INFESTED.iter().find(|x| x.0 == n).map(|x| x.1)
}

fn plain_of(n: &str) -> Option<&'static str> {
    INFESTED.iter().find(|x| x.1 == n).map(|x| x.0)
}


