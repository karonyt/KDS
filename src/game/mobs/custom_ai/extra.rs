//! 独自モブの残りの振る舞い（12/12）: charge_held_item・send_event・scared・take_block・move_indoors/outdoors。
//!
//! - charge_held_item: 狙う相手がいて、手にクロスボウを持ち、まだ溜まっていなければ止まって溜める
//!   （actor flag CHARGING 43 → 溜まると CHARGED 27）。溜める時間はクロスボウの quick_charge を見る（arrows::charge_ticks）。
//!   ranged_attack はクロスボウを持つモブでこの振る舞いがあれば、溜まっているときだけ撃ち、撃つと CHARGED を消す。
//!   溜められる物はクロスボウと、shooter に charge_on_draw のある独自アイテム（溜める長さは max_draw_duration）。
//!   items（弾）: 手の物の shooter の ammunition か、クロスボウなら矢・花火のどれかが items に入っていなければ溜めない。モブは弾を減らさない（推測）。
//! - send_event: event_choices の中から、min〜max_activation_range にいて filters（other）に合う相手のいる候補を weight で選び、
//!   止まって相手を見ながら cast_duration 秒の間溜め、sequence の base_delay 秒の時に相手へ event を送る。次は cooldown_time 秒後。
//! - scared: 雷雨のあいだ止まり、actor flag SCARED（68）を立てる。
//! - take_block: 狙いが無く手が空いているとき、tick ごとに chance で xz_range・y_range の 1 ブロックを見て、blocks にあれば持つ
//!   （Action::EnderBlock。mobGriefing を見る）。動きは止めない（裏で動く）。
//! - move_indoors・move_outdoors: 空が見える所（外）にいる / いないときに、近く（横 10・縦 4）の逆の所へ歩く。
//!   探して見つからなければ timeout_cooldown 秒待つ。
//!
//! goal_t（次の時刻）・goal_t2（振る舞いごとの覚え）を使う。

use super::*;
use crate::game::bp::entity::EventChoice;

const F_CHARGED: u32 = 27;
const F_CHARGING: u32 = 43;
const F_SCARED: u32 = 68;

fn flag_on(m: &Mob, bit: u32) -> bool {
    if bit >= 64 {
        m.ai.x.hi & (1 << (bit - 64)) != 0
    } else {
        m.ai.x.lo & (1 << bit) != 0
    }
}

fn stop(m: &mut Mob) {
    m.ai.goal = None;
    m.ai.path.clear();
}

/// 手の物が溜めておける物か（クロスボウ・shooter の charge_on_draw の独自アイテム）
fn holds_crossbow(m: &Mob, c: &Ctx) -> bool {
    m.equipment.as_ref().is_some_and(|e| {
        let n = c.sh.tables.name(e.id);
        n == "minecraft:crossbow" || crate::game::bp::item::get(n).is_some_and(|x| x.charge_on_draw)
    })
}

/// 溜める tick（クロスボウは quick_charge を見る・独自アイテムは max_draw_duration）
fn charge_len(m: &Mob, c: &Ctx) -> u64 {
    let Some(e) = m.equipment.as_ref() else { return 25 };
    let n = c.sh.tables.name(e.id);
    match crate::game::bp::item::get(n).filter(|x| x.charge_on_draw && x.max_draw > 0) {
        Some(x) => x.max_draw as u64,
        None => arrows::charge_ticks(e),
    }
}

/// ranged_attack から: 撃ってよいか（クロスボウを持ち charge_held_item のあるモブは溜まっているときだけ）
pub(super) fn may_shoot(m: &Mob, c: &Ctx, x: &X) -> bool {
    if !holds_crossbow(m, c) || !x.goals.iter().any(|g| matches!(g.kind, GoalKind::ChargeHeld { .. })) {
        return true;
    }
    flag_on(m, F_CHARGED)
}

/// ranged_attack から: 撃った（溜めを使い切る）
pub(super) fn shot(m: &mut Mob) {
    if flag_on(m, F_CHARGED) {
        newmob::set_flag(m, F_CHARGED, false);
    }
}

/// items に手の物の弾が入っているか
fn ammo_ok(m: &Mob, c: &Ctx, g: &Goal) -> bool {
    let GoalKind::ChargeHeld { items } = &g.kind else { return false };
    if items.is_empty() {
        return true;
    }
    let Some(e) = m.equipment.as_ref() else { return false };
    let n = c.sh.tables.name(e.id);
    let ammo: Vec<String> = match crate::game::bp::item::get(n).filter(|x| !x.ammo.is_empty()) {
        Some(x) => x.ammo.clone(),
        None => vec!["minecraft:arrow".into(), "minecraft:tipped_arrow".into(), "minecraft:firework_rocket".into()],
    };
    items.iter().any(|i| ammo.contains(i))
}

pub(super) fn move_goal(m: &mut Mob, c: &mut Ctx, g: &Goal, i: usize, running: bool) -> bool {
    let age = m.age;
    match &g.kind {
        GoalKind::ChargeHeld { .. } => {
            let st = m.bpx.as_ref().unwrap();
            let has_target = target_of(m, st, c).is_some();
            if !has_target || !holds_crossbow(m, c) || !ammo_ok(m, c, g) || flag_on(m, F_CHARGED) {
                if flag_on(m, F_CHARGING) {
                    newmob::set_flag(m, F_CHARGING, false);
                }
                return false;
            }
            if !running || !flag_on(m, F_CHARGING) {
                let n = charge_len(m, c).max(1);
                m.bpx.as_mut().unwrap().goal_t[i] = age + n;
                newmob::set_flag(m, F_CHARGING, true);
            }
            let st = m.bpx.as_ref().unwrap();
            if let Some(t) = target_of(m, st, c) {
                m.ai.look_at = Some(t.2);
            }
            stop(m);
            if age >= m.bpx.as_ref().unwrap().goal_t[i] {
                newmob::set_flag(m, F_CHARGING, false);
                newmob::set_flag(m, F_CHARGED, true);
                return false;
            }
            true
        }
        GoalKind::SendEvent { choices } => send_event(m, c, choices, i, running),
        GoalKind::Scared => {
            let w = wd!(c);
            let thunder = w.sh.and_then(|s| s.ws.weather.lock().ok().map(|w| w.thunder)).unwrap_or(false);
            if !thunder {
                if flag_on(m, F_SCARED) {
                    newmob::set_flag(m, F_SCARED, false);
                }
                return false;
            }
            newmob::set_flag(m, F_SCARED, true);
            stop(m);
            true
        }
        GoalKind::MoveInOut { indoors, speed, cooldown } => {
            let p = [m.pos[0].floor() as i32, m.pos[1].floor() as i32, m.pos[2].floor() as i32];
            let outside = |c: &mut Ctx, q: [i32; 3]| c.t.sky_top(c.sh, q[0], q[2]) < q[1];
            // もう望む側にいる
            if outside(c, p) != *indoors {
                if running {
                    stop(m);
                }
                m.bpx.as_mut().unwrap().goal_t2[i] = 0;
                return false;
            }
            let st = m.bpx.as_ref().unwrap();
            if !running && age < st.goal_t[i] {
                return false;
            }
            let mut dest = st.goal_t2[i];
            if dest == 0 || !running {
                dest = 0;
                for _ in 0..10 {
                    let q = [p[0] + c.rng.range(-10, 10), p[1] + c.rng.range(-4, 4), p[2] + c.rng.range(-10, 10)];
                    if outside(c, q) != *indoors && path::walkable(c.t, c.sh, q, 2, false) {
                        dest = pack(q) | 1 << 63;
                        break;
                    }
                }
                if dest == 0 {
                    m.bpx.as_mut().unwrap().goal_t[i] = age + (*cooldown * 20.0) as u64;
                    return false;
                }
                m.bpx.as_mut().unwrap().goal_t2[i] = dest;
            }
            let q = unpack(dest & !(1 << 63));
            let to = [q[0] as f32 + 0.5, q[1] as f32, q[2] as f32 + 0.5];
            if d2(to, m.pos) < 1.0 {
                m.bpx.as_mut().unwrap().goal_t2[i] = 0;
                m.bpx.as_mut().unwrap().goal_t[i] = age + (*cooldown * 20.0) as u64;
                stop(m);
                return false;
            }
            go(m, c, to, *speed);
            true
        }
        _ => false,
    }
}

/// 裏で動く振る舞い（take_block）
pub(super) fn side(m: &mut Mob, c: &mut Ctx, g: &Goal) {
    let GoalKind::TakeBlock { blocks, chance, xz, y } = &g.kind else { return };
    if m.carried.is_some() || m.ai.target.is_some() || m.bpx.as_ref().is_some_and(|s| s.prey.is_some()) {
        return;
    }
    if c.rng.f32() >= *chance {
        return;
    }
    let b = [m.pos[0].floor() as i32, m.pos[1].floor() as i32, m.pos[2].floor() as i32];
    let p = [b[0] + c.rng.range(xz.0, xz.1.max(xz.0)), b[1] + c.rng.range(y.0, y.1.max(y.0)), b[2] + c.rng.range(xz.0, xz.1.max(xz.0))];
    let h = c.t.block(c.sh, p);
    let Some(name) = c.sh.blocks.by_hash(h).map(|x| x.name.clone()) else { return };
    if blocks.iter().any(|x| *x == name) {
        c.actions.push(Action::EnderBlock { mob: m.rid, at: p, take: true });
    }
}

/// send_event。goal_t = 次に試せる時刻・goal_t2 = 始めた時刻（age）<< 8 | 候補の番号
fn send_event(m: &mut Mob, c: &mut Ctx, choices: &[EventChoice], i: usize, running: bool) -> bool {
    let age = m.age;
    if !running {
        if age < m.bpx.as_ref().unwrap().goal_t[i] || choices.is_empty() {
            return false;
        }
        // 候補ごとに相手を探す（近い順）
        let maxr = choices.iter().map(|x| x.max).fold(0.0f32, f32::max);
        let mut near = nearby(m, c, maxr);
        near.sort_by(|a, b| d2(a.pos, m.pos).total_cmp(&d2(b.pos, m.pos)));
        let mut ok: Vec<(usize, Id)> = Vec::new();
        for (k, ch) in choices.iter().enumerate() {
            for o in &near {
                let dd = d2(o.pos, m.pos).sqrt();
                if dd < ch.min || dd > ch.max {
                    continue;
                }
                let mut w = wd!(c);
                w.other = Some(o.clone());
                if custom::check(m, &ch.filters, c.rng, &mut w) {
                    ok.push((k, o.id));
                    break;
                }
            }
        }
        if ok.is_empty() {
            m.bpx.as_mut().unwrap().goal_t[i] = age + 20;
            return false;
        }
        let total: f32 = ok.iter().map(|(k, _)| choices[*k].weight.max(0.0)).sum();
        let mut r = c.rng.f32() * total;
        let mut pick = ok[0];
        for x in &ok {
            let wt = choices[x.0].weight.max(0.0);
            if r < wt {
                pick = *x;
                break;
            }
            r -= wt;
        }
        let st = m.bpx.as_mut().unwrap();
        st.goal_t2[i] = (age << 8) | pick.0 as u64;
        st.send_to = match pick.1 {
            Id::M(r) => Some(r),
            Id::P(_) => None,
        };
        st.send_done = 0;
    }
    let st = m.bpx.as_ref().unwrap();
    let start = st.goal_t2[i] >> 8;
    let k = (st.goal_t2[i] & 0xff) as usize;
    let Some(ch) = choices.get(k) else { return false };
    let el = (age.saturating_sub(start)) as f32 / 20.0;
    let to = st.send_to;
    if let Some(r) = to {
        if let Some(o) = SNAPS.with(|s| s.borrow().iter().find(|x| x.id == Id::M(r)).cloned()) {
            m.ai.look_at = Some([o.pos[0], o.pos[1] + o.height * 0.85, o.pos[2]]);
        }
    }
    stop(m);
    // sequence の出来事（base_delay に達したもの）
    let done = m.bpx.as_ref().unwrap().send_done;
    for (j, (delay, ev)) in ch.seq.iter().enumerate() {
        if j < 32 && done & (1 << j) == 0 && el >= *delay {
            m.bpx.as_mut().unwrap().send_done |= 1 << j;
            if let Some(r) = to {
                DEFER.with(|d| {
                    let mut d = d.borrow_mut();
                    if d.len() < 4096 {
                        d.push((Id::M(r), ev.clone(), Some(Id::M(m.rid))));
                    }
                });
            }
        }
    }
    let last = ch.seq.iter().map(|x| x.0).fold(0.0f32, f32::max);
    if el >= ch.cast.max(last) {
        m.bpx.as_mut().unwrap().goal_t[i] = age + (ch.cooldown * 20.0) as u64;
        return false;
    }
    true
}
