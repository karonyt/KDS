//! 移動・水まわり・見回りの振る舞い（GoalKind::Move。読むのは bp/entity_move.rs）。custom_ai.rs の子。
//! 振る舞いごとの覚え: goal_t[i]・goal_t2[i]（u64。時刻 age・印・f32 の bit）。

use super::*;
use crate::game::bp::entity::MoveKind;

fn feet(m: &Mob) -> [i32; 3] {
    [m.pos[0].floor() as i32, m.pos[1].floor() as i32, m.pos[2].floor() as i32]
}

fn is_lava(c: &mut Ctx, p: [i32; 3]) -> bool {
    let h = c.t.block(c.sh, p);
    c.sh.blocks.by_hash(h).is_some_and(|b| b.name.contains("lava"))
}

/// 足か体の真ん中が水の中
fn in_water(m: &Mob, c: &mut Ctx) -> bool {
    let f = feet(m);
    c.t.is_water(c.sh, f) || c.t.is_water(c.sh, [f[0], (m.pos[1] + m.def().height * 0.5).floor() as i32, f[2]])
}

/// 水の中の行き先（avoid_surface なら上が水のところだけ）
fn water_spot(m: &Mob, c: &mut Ctx, xz: i32, y: i32, avoid_surface: bool) -> Option<[f32; 3]> {
    let p = feet(m);
    for _ in 0..10 {
        let q = [p[0] + c.rng.range(-xz, xz), p[1] + c.rng.range(-y, y), p[2] + c.rng.range(-xz, xz)];
        if c.t.is_water(c.sh, q) && (!avoid_surface || c.t.is_water(c.sh, [q[0], q[1] + 1, q[2]])) {
            return Some([q[0] as f32 + 0.5, q[1] as f32 + 0.1, q[2] as f32 + 0.5]);
        }
    }
    None
}

/// その柱の液体の面の高さ（上へ 16 まで）
fn liquid_top(c: &mut Ctx, p: [i32; 3], lava: bool) -> Option<f32> {
    let liq = |c: &mut Ctx, q: [i32; 3]| if lava { is_lava(c, q) } else { c.t.is_water(c.sh, q) };
    if !liq(c, p) {
        return None;
    }
    let mut y = p[1];
    while y < p[1] + 16 && liq(c, [p[0], y + 1, p[2]]) {
        y += 1;
    }
    Some(y as f32 + 1.0)
}

fn stop(m: &mut Mob) {
    m.ai.goal = None;
    m.ai.path.clear();
}

/// 裏で動くもの（優先の順とは別。entity_move::is_side）
pub(super) fn side(m: &mut Mob, c: &mut Ctx, k: &MoveKind, i: usize) {
    match k {
        // BDS: 液体の中なら面 + liquid_y_offset へ、下なら rise_delta・上なら sink_delta ずつ
        MoveKind::RiseToLiquid { offset, rise, sink } => {
            let f = feet(m);
            let lava = is_lava(c, f);
            let Some(top) = liquid_top(c, f, lava) else { return };
            let want = top + offset - 1.0;
            if m.pos[1] < want {
                m.vel[1] = m.vel[1].max(0.0) + rise;
            } else if m.pos[1] > want + 0.05 {
                m.vel[1] -= sink;
            } else {
                m.vel[1] = 0.0;
            }
        }
        // Java の SlimeFloatGoal: 水・溶岩の中で 80% の tick に跳ぶ（水の中の跳びは上へ 0.04）
        MoveKind::SlimeFloat { chance } => {
            let f = feet(m);
            if (c.t.is_water(c.sh, f) || is_lava(c, f)) && c.rng.f32() < *chance {
                m.vel[1] += 0.04;
            }
        }
        // 向きを変える（min〜min+add 秒ごと、turn_range の中で）
        MoveKind::SlimeDir { add, turn, min } => {
            let st = m.bpx.as_mut().unwrap();
            if m.age < st.goal_t[i] {
                return;
            }
            st.goal_t[i] = m.age + ((min + c.rng.f32() * add) * 20.0) as u64;
            m.yaw += (c.rng.f32() - 0.5) * turn;
            m.head_yaw = m.yaw;
        }
        _ => {}
    }
}

/// 動きの振る舞い（custom_ai::move_goal から）。動いたら true
pub(super) fn run(m: &mut Mob, c: &mut Ctx, k: &MoveKind, i: usize, running: bool) -> bool {
    let age = m.age;
    let d = m.def();
    match k {
        MoveKind::FollowParent { speed } => {
            if !m.is_baby() {
                return false;
            }
            // 親がいなければ近く（8×4×8）の同じ種類の大人（BDS の FollowParentGoal）
            let me = d.id.as_str();
            let pos = m.pos;
            let par = m.parent;
            let pp = SNAPS.with(|s| {
                let s = s.borrow();
                par.and_then(|r| s.iter().find(|x| x.id == Id::M(r)).map(|x| x.pos)).or_else(|| {
                    s.iter()
                        .filter(|x| x.dim == m.dim && !x.baby && x.def.is_some_and(|dd| dd.id == me) && (x.pos[0] - pos[0]).abs() <= 8.0 && (x.pos[1] - pos[1]).abs() <= 4.0 && (x.pos[2] - pos[2]).abs() <= 8.0)
                        .min_by(|a, b| d2(a.pos, pos).total_cmp(&d2(b.pos, pos)))
                        .map(|x| x.pos)
                })
            });
            let Some(pp) = pp else { return false };
            let dd = d2(pp, pos);
            if !(9.0..=256.0).contains(&dd) {
                return false;
            }
            go(m, c, pp, *speed);
            true
        }
        MoveKind::Swim { speed, xz, y, interval, avoid_surface, wander } => {
            if !in_water(m, c) {
                return false;
            }
            if running && m.ai.goal.is_some() && (*wander <= 0.0 || age < m.bpx.as_ref().unwrap().goal_t[i]) {
                return true;
            }
            if d.speed <= 0.0 || c.rng.next() % (*interval as u64).max(1) != 0 {
                return false;
            }
            let Some(pt) = water_spot(m, c, *xz, *y, *avoid_surface) else { return false };
            m.bpx.as_mut().unwrap().goal_t[i] = age + (*wander * 20.0) as u64;
            go(m, c, pt, *speed);
            true
        }
        MoveKind::SwimIdle { secs, rate } => {
            if !in_water(m, c) {
                return false;
            }
            let st = m.bpx.as_mut().unwrap();
            if running && age < st.goal_t[i] {
                stop(m);
                return true;
            }
            if running || c.rng.f32() >= *rate / 20.0 {
                return false;
            }
            st.goal_t[i] = age + (*secs * 20.0) as u64;
            stop(m);
            true
        }
        MoveKind::Breach { interval, cooldown, xz } => {
            let st = m.bpx.as_ref().unwrap();
            if running && !m.on_ground && age < st.goal_t2[i] {
                return true;
            }
            if age < st.goal_t[i] || !in_water(m, c) || c.rng.next() % (*interval as u64) != 0 {
                return false;
            }
            // 水面のすぐ下にいるときだけ跳び出す（向いている方へ）
            let f = feet(m);
            if c.t.is_water(c.sh, [f[0], f[1] + 2, f[2]]) {
                return false;
            }
            let yaw = (m.yaw + (c.rng.f32() - 0.5) * 60.0).to_radians();
            let push = (*xz as f32 / 10.0).clamp(0.2, 0.8);
            m.vel = [-yaw.sin() * push, 0.7, yaw.cos() * push];
            let st = m.bpx.as_mut().unwrap();
            st.goal_t[i] = age + (*cooldown * 20.0) as u64 + 20;
            st.goal_t2[i] = age + 30;
            stop(m);
            true
        }
        MoveKind::UpForBreath { speed } => {
            let (Some(b), Some(st)) = (d.bpx.as_ref().and_then(|x| x.breath.as_ref()), m.bpx.as_ref()) else { return false };
            if st.air >= (b.total * 20.0) as i32 / 4 || !in_water(m, c) {
                return false;
            }
            let f = feet(m);
            let Some(top) = liquid_top(c, f, false) else { return false };
            go(m, c, [m.pos[0], top, m.pos[2]], *speed);
            m.vel[1] = m.vel[1].max(0.08);
            true
        }
        MoveKind::SlimeKeep { speed } => {
            if d.speed <= 0.0 {
                return false;
            }
            // 向いている方へ（向きは slime_random_direction・狙いがあればその方）
            let yaw = m.yaw.to_radians();
            let to = [m.pos[0] - yaw.sin() * 3.0, m.pos[1], m.pos[2] + yaw.cos() * 3.0];
            m.ai.goal = Some((to, *speed));
            m.ai.path.clear();
            let st = m.bpx.as_mut().unwrap();
            if m.on_ground && age >= st.goal_t[i] {
                // Java の Slime: 跳ぶ間は 10〜30 tick
                m.vel[1] = 0.42;
                st.goal_t[i] = age + 10 + c.rng.below(20) as u64;
            }
            true
        }
        MoveKind::SquidOut => {
            if in_water(m, c) {
                return false;
            }
            stop(m);
            if m.on_ground && c.rng.below(10) == 0 {
                m.vel = [(c.rng.f32() - 0.5) * 0.4, 0.3, (c.rng.f32() - 0.5) * 0.4];
            }
            true
        }
        MoveKind::SquidAwayGround => {
            if !in_water(m, c) {
                return false;
            }
            let f = feet(m);
            if c.t.passable(c.sh, [f[0], f[1] - 1, f[2]]) {
                return false;
            }
            m.vel[1] = m.vel[1].max(0.05);
            false // 上へ押すだけ（ほかの動きも続ける）
        }
        MoveKind::SquidDive => {
            if !in_water(m, c) {
                return false;
            }
            if running && m.ai.goal.is_some() {
                return true;
            }
            if c.rng.below(100) != 0 {
                return false;
            }
            let f = feet(m);
            let mut y = f[1];
            while y > f[1] - 8 && c.t.is_water(c.sh, [f[0], y - 1, f[2]]) {
                y -= 1;
            }
            if y == f[1] {
                return false;
            }
            go(m, c, [m.pos[0], y as f32 + 0.1, m.pos[2]], 1.0);
            true
        }
        MoveKind::SquidFlee => {
            let st = m.bpx.as_ref().unwrap();
            if st.hurt_at == 0 || age > st.hurt_at + 100 || !in_water(m, c) {
                return false;
            }
            let from = st.hurt_by.and_then(|(id, _)| match id {
                Id::P(p) => c.players.iter().find(|q| q.id == p).map(|q| q.feet),
                Id::M(r) => SNAPS.with(|s| s.borrow().iter().find(|x| x.id == Id::M(r)).map(|x| x.pos)),
            });
            let Some(f) = from else { return false };
            if running && m.ai.goal.is_some() {
                return true;
            }
            let mut dir = [m.pos[0] - f[0], m.pos[1] - f[1], m.pos[2] - f[2]];
            let l = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]).sqrt().max(0.01);
            for v in &mut dir {
                *v /= l;
            }
            let to = [m.pos[0] + dir[0] * 8.0, m.pos[1] + dir[1] * 4.0, m.pos[2] + dir[2] * 8.0];
            go(m, c, to, 1.6);
            true
        }
        MoveKind::HoldGround { min_radius, event } => {
            let st = m.bpx.as_ref().unwrap();
            let Some(t) = target_of(m, st, c) else {
                m.bpx.as_mut().unwrap().goal_t2[i] = 0;
                return false;
            };
            if d2(t.1, m.pos) > min_radius * min_radius {
                m.bpx.as_mut().unwrap().goal_t2[i] = 0;
                return false;
            }
            stop(m);
            m.ai.look_at = Some(t.2);
            if m.bpx.as_ref().unwrap().goal_t2[i] == 0 {
                m.bpx.as_mut().unwrap().goal_t2[i] = 1;
                if let Some(e) = event {
                    let mut w = wd!(c);
                    custom::fire_trig(m, e, c.rng, &mut w);
                }
            }
            true
        }
        MoveKind::Circle { radius, goal_radius, hoff, above, speed } => {
            let Some(home) = m.bpx.as_ref().unwrap().home else { return false };
            let st = m.bpx.as_mut().unwrap();
            // goal_t: 次に高さを選び直す時・goal_t2: 角度（f32 の bit）と高さ（上 32 bit）
            let mut ang = f32::from_bits(st.goal_t2[i] as u32);
            let mut h = f32::from_bits((st.goal_t2[i] >> 32) as u32);
            if st.goal_t2[i] == 0 || age >= st.goal_t[i] {
                h = above.0 + c.rng.f32() * (above.1 - above.0) + hoff.0 + c.rng.f32() * (hoff.1 - hoff.0);
                st.goal_t[i] = age + 200 + c.rng.below(200) as u64;
            }
            let r = radius.max(1.0);
            let goal = [home[0] + ang.cos() * r, home[1] + h, home[2] + ang.sin() * r];
            if d2(goal, m.pos) <= goal_radius.max(1.0).powi(2) {
                ang += 0.35;
            }
            st.goal_t2[i] = (ang.to_bits() as u64) | ((h.to_bits() as u64) << 32);
            go(m, c, goal, *speed);
            true
        }
        MoveKind::LayDown { interval, stop: st_iv } => {
            let laying = m.bpx.as_ref().unwrap().goal_t2[i] == 1;
            if laying {
                if c.rng.below(*st_iv as i32) == 0 || m.bpx.as_ref().unwrap().hurt_at + 1 >= age {
                    m.bpx.as_mut().unwrap().goal_t2[i] = 0;
                    return false;
                }
                stop(m);
                return true;
            }
            if !m.on_ground || c.rng.below(*interval as i32) != 0 {
                return false;
            }
            m.bpx.as_mut().unwrap().goal_t2[i] = 1;
            stop(m);
            true
        }
        MoveKind::Roll { prob } => {
            let st = m.bpx.as_ref().unwrap();
            if running && age < st.goal_t[i] {
                return true;
            }
            if !m.on_ground || c.rng.f32() >= *prob {
                return false;
            }
            let yaw = m.yaw.to_radians();
            m.vel[0] = -yaw.sin() * 0.3;
            m.vel[2] = yaw.cos() * 0.3;
            m.vel[1] = 0.2;
            m.bpx.as_mut().unwrap().goal_t[i] = age + 30;
            stop(m);
            true
        }
        MoveKind::Dig { secs, idle, on_start } => {
            let st = m.bpx.as_ref().unwrap();
            let started = st.goal_t2[i];
            if started != 0 {
                stop(m);
                if age >= started + (*secs * 20.0) as u64 {
                    op(Op::Despawn { rid: m.rid });
                }
                return true;
            }
            // 相手がいる・殴られた間は数え直す
            if target_of(m, st, c).is_some() || st.hurt_at + 1 >= age || st.goal_t[i] == 0 {
                m.bpx.as_mut().unwrap().goal_t[i] = age.max(1);
                return false;
            }
            if age < st.goal_t[i] + (*idle * 20.0) as u64 {
                return false;
            }
            m.bpx.as_mut().unwrap().goal_t2[i] = age.max(1);
            stop(m);
            if let Some(e) = on_start {
                let mut w = wd!(c);
                custom::fire_trig(m, e, c.rng, &mut w);
            }
            true
        }
        MoveKind::Emerge { secs, on_done } => {
            let st = m.bpx.as_mut().unwrap();
            if st.goal_t2[i] == 2 {
                return false;
            }
            if st.goal_t2[i] == 0 {
                st.goal_t2[i] = 1;
                st.goal_t[i] = age + (*secs * 20.0) as u64;
            }
            if age < st.goal_t[i] {
                stop(m);
                return true;
            }
            st.goal_t2[i] = 2;
            if let Some(e) = on_done {
                let mut w = wd!(c);
                custom::fire_trig(m, e, c.rng, &mut w);
            }
            false
        }
        MoveKind::Village { speed, .. } => {
            if running && m.ai.goal.is_some() {
                return true;
            }
            if d.speed <= 0.0 || c.rng.below(200) != 0 {
                return false;
            }
            let Some(pt) = ai::random_spot(m, c, 24, 4) else { return false };
            go(m, c, pt, *speed);
            true
        }
        MoveKind::RiseToLiquid { .. } | MoveKind::SlimeFloat { .. } | MoveKind::SlimeDir { .. } => false,
    }
}

/// 毎 tick の最後（body_rotation_always_follows_head）
pub(super) fn after(m: &mut Mob, x: &crate::game::bp::entity::X) {
    thread_local! {
        static BODY: crate::game::bp::molang::Sym = crate::game::bp::molang::sym("minecraft:body_rotation_always_follows_head");
    }
    if BODY.with(|b| x.comps.contains(b)) {
        m.yaw = m.head_yaw;
    }
}
