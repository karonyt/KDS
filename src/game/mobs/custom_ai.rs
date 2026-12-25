//! 独自モブ（行動パック）の振る舞い（behavior.*）と、世界とのやり取り。BDS と同じく、振る舞いは優先の順に試し、
//! 動けるもののうち一番優先の高いものが動く（狙う相手を決めるもの・見るものは別に動く）。
//!
//! - think（ai::think から、独自モブだけ）: 溜まった出来事・センサー（environment_sensor・hurt_on_condition・
//!   target_nearby_sensor・entity_sensor・block_sensor）・アニメーションコントローラー・timer 系・息・子供が育つ・
//!   on_target_acquired/escape・導火線・振る舞い。飛び道具（projectile）は動きだけ。
//! - world_tick（モブの tick の後ろ。golem::tick の並び）: ほかのモブの写し（SNAPS）を作り直す・自分以外への出来事・
//!   出す（spawn_entity・summon_entity・addrider・繁殖）・変わる（transformation）・モブがモブを殴る・飛び道具が当たる・ボスバー・
//!   area_attack・mob_effect・消える（despawn）。
//! - interact（プレイヤーが触った）: interact・tameable・healable・breedable・ageable の餌・nameable。
//!
//! 軽さ: 毎 tick の文字列の比べ・JSON は無い（読み込みのときに型・木にしてある）。相手を探すのは scan_interval ごと、
//! 写しは 1 tick に 1 回だけ作り、距離で先に絞ってから filters を見る。

use super::ai::{self, Ctx};
use super::custom::{self, d2, Id, Snap, St, Wd, DEFER, SNAPS};
use super::*;
use crate::game::bp::entity::{flag, Goal, GoalKind, On, Trig, X};
use crate::game::bp::filter::F;
use crate::game::bp::molang;
use std::cell::RefCell;

/// 世界を触ること（think で決めて、world_tick でまとめて行う）
#[derive(Debug, Clone)]
enum Op {
    /// モブを出す（どこから・種類・出来事・数）
    Spawn { from: u64, entity: String, event: Option<String>, count: u32, baby: bool },
    /// 物を落とす
    Drop { from: u64, item: String },
    /// 持っていた物をそのまま落とす（出来事の drop_item）
    DropStack { from: u64, stack: Stack },
    /// 戦利品の表から落とす（random_search_and_dig）
    Loot { from: u64, table: String, at: [f32; 3] },
    /// 骨の馬の罠が開く（skeleton_horse_trap）
    Trap { rid: u64 },
    /// 家のブロックに出来事（execute_event_on_home_block）
    HomeEvent { rid: u64, event: String },
    /// 変わる
    Transform { rid: u64 },
    /// モブがモブを殴る（傷・効果）
    HitMob { by: u64, target: u64, dmg: f32 },
    /// 人に効果を付ける（攻撃の effect_name）
    EffectP { player: ConnId, effect: String, secs: f32 },
    /// 撃つ（行動パックの飛び道具）
    Shoot { by: u64, def: String, to: [f32; 3], power: f32 },
    /// 飛び道具が当たった
    ProjHit { proj: u64, target: Option<Id>, pos: [f32; 3] },
    /// 傷（息・hurt_on_condition・damage_over_time）
    Hurt { rid: u64, dmg: f32, cause: &'static str },
    /// 消える
    Despawn { rid: u64 },
    /// 仲間に知らせる（hurt_by_target の alert_same_type・angry の broadcast_anger）
    Alert { from: u64, target: Id, range: f32 },
    /// 繁殖（親 2 体）
    Breed { a: u64, b: u64 },
    /// ブロックを置き換える（eat_block）
    SetBlock { at: [i32; 3], name: String },
    /// 爆発（導火線が尽きた）
    Explode { rid: u64 },
    /// ブロックを置き換える（ハッシュ。force は mobGriefing を見ない・fx は壊れた絵を出すブロック）。fight.rs
    SetHash { at: [i32; 3], hash: u32, force: bool, fx: Option<u32> },
    /// knockback_roar: 人・モブを吹き飛ばす（相手, 傷を与えるか）。fight.rs
    Push { mob: u64, players: Vec<(ConnId, bool)>, mobs: Vec<(u64, bool)>, dmg: f32, h: f32, v: f32 },
}

thread_local! {
    static OPS: RefCell<Vec<Op>> = const { RefCell::new(Vec::new()) };
}

/// 出来事の drop_item（custom.rs から）。次の world_tick で落とす
pub(super) fn drop_stack(from: u64, stack: Stack) {
    op(Op::DropStack { from, stack });
}

/// 出来事の execute_event_on_home_block（custom.rs から）
pub(super) fn home_event(rid: u64, event: &str) {
    op(Op::HomeEvent { rid, event: event.to_string() });
}

fn op(o: Op) {
    OPS.with(|q| {
        let mut q = q.borrow_mut();
        if q.len() < 8192 {
            q.push(o);
        }
    });
}

macro_rules! wd {
    ($c:expr) => {
        Wd { sh: Some($c.sh), t: Some(&mut *$c.t), players: $c.players, other: None, damager: None, cause: None, difficulty: $c.difficulty }
    };
}

/// 暮らしの振る舞い（繁殖・食事・取引・村の仕事・物の受け渡し）
mod life;
pub use life::heard;
mod fight;
pub use fight::owner_event;
/// 残りの振る舞い（charge_held_item・send_event・scared・take_block・move_indoors/outdoors）
mod extra;
/// 残りの振る舞い その 2（槍・跳ぶ・隠れる・一緒に寝る・掘る・骨の馬の罠・ウィザー・ドラゴン）
mod extra2;
pub use extra2::death_ticks;
/// 12/13 まで読むだけだった部品のうち tick で動くもの（on_wake・grows_crop・peek・trail・flocking・suspect_tracking ほか）
mod parts;

/// 狙っている相手の位置（人は目・モブは足）と、人か
fn target_of(m: &Mob, st: &St, c: &Ctx) -> Option<(Id, [f32; 3], [f32; 3], f32)> {
    if let Some(p) = m.ai.target.and_then(|id| c.players.iter().find(|p| p.id == id && p.targetable && p.dim == m.dim)) {
        return Some((Id::P(p.id), p.feet, p.eye, 0.6));
    }
    let r = st.prey?;
    SNAPS.with(|s| {
        s.borrow().iter().find(|x| x.id == Id::M(r) && x.targetable && x.dim == m.dim).map(|x| (x.id, x.pos, x.eye(), x.def.map(|d| d.width).unwrap_or(0.6)))
    })
}

fn set_target(m: &mut Mob, st: &mut St, t: Option<Id>) {
    match t {
        Some(Id::P(p)) => {
            m.ai.target = Some(p);
            st.prey = None;
        }
        Some(Id::M(r)) => {
            m.ai.target = None;
            st.prey = Some(r);
        }
        None => {
            m.ai.target = None;
            st.prey = None;
        }
    }
}

/// 独自モブの考え（ai::think から）。動かしたら true（ふつうの考えをしない）
pub fn think(m: &mut Mob, c: &mut Ctx) -> bool {
    let d = m.def();
    let Some(x) = d.bpx.as_deref() else { return false };
    if m.bpx.is_none() {
        m.bpx = Some(Default::default());
        custom::refresh(m, c.rng);
    }
    // 飛び道具
    if let Some(p) = &x.projectile {
        projectile(m, c, p);
        return true;
    }
    // 溜まった出来事
    if !m.pending.is_empty() {
        let mut w = wd!(c);
        custom::run_pending(m, c.rng, &mut w);
    }
    // 表が変わったかもしれない
    let d = m.def();
    let Some(x) = d.bpx.as_deref() else { return true };
    let mut st = m.bpx.take().unwrap_or_default();
    st.goal_t.resize(x.goals.len(), 0);
    st.goal_t2.resize(x.goals.len(), 0);
    if st.home.is_none() {
        st.home = Some(m.pos);
    }
    m.bpx = Some(st);
    sensors(m, c, x);
    anim(m, c);
    timers(m, c, x);
    parts::tick(m, c, x);
    // 表が変わっていれば次の tick で
    if !std::ptr::eq(m.def(), d) {
        return true;
    }
    if m.rider.is_some() || m.mount.is_some() {
        m.ai.goal = None;
        m.ai.path.clear();
        return true;
    }
    goals(m, c, x);
    true
}

// ---- センサー ----

/// spell_effects を効かせる（消す → 足す。heal は即時回復）
pub(super) fn spell_effects(m: &mut Mob, sp: &crate::game::bp::entity::SpellFx) {
    use crate::game::effects as fx;
    for r in &sp.remove {
        if let Some(id) = fx::id_of(r) {
            m.effects.remove(id);
        }
    }
    for (name, ticks, amp) in &sp.add {
        let n = if name.trim_start_matches("minecraft:") == "heal" { "instant_health" } else { name.as_str() };
        let Some(id) = fx::id_of(n) else { continue };
        if id == fx::INSTANT_HEALTH {
            m.health = (m.health + (4 << (*amp).clamp(0, 8)) as f32).min(m.max_hp());
        } else {
            m.effects.add(fx::Effect { id, amplifier: *amp, ticks: *ticks, age: 0, particles: true, ambient: false });
        }
    }
    m.meta_dirty = true;
}

fn sensors(m: &mut Mob, c: &mut Ctx, x: &X) {
    let age = m.age;
    // spell_effects: 部品が付いた（変わった）ときに 1 度だけ効果を足す・消す（duration は秒。BDS のバニラ player.json の raid_omen 30 = 30 秒）
    if m.bpx.as_ref().unwrap().spell_last != x.spell {
        m.bpx.as_mut().unwrap().spell_last = x.spell.clone();
        if let Some(sp) = &x.spell {
            spell_effects(m, sp);
        }
    }
    // on_equipment_changed（手の物だけ。外した → 着けた の順）
    if let Some(slots) = &x.on_equip {
        let cur = m.equipment.as_ref().filter(|s| s.count > 0).map(|s| s.id as i32).unwrap_or(-1);
        let prev = m.bpx.as_ref().unwrap().equip_had;
        m.bpx.as_mut().unwrap().equip_had = Some(cur);
        if let Some(prev) = prev.filter(|p| *p != cur) {
            for (slot, on, off) in slots.iter().filter(|s| s.0 == 0) {
                let _ = slot;
                for t in [off.as_ref().filter(|_| prev != -1), on.as_ref().filter(|_| cur != -1)].into_iter().flatten() {
                    let mut w = wd!(c);
                    custom::fire_trig(m, t, c.rng, &mut w);
                }
            }
        }
    }
    // 殴られた（on_hurt・on_hurt_by_player）
    let hurt = m.bpx.as_ref().and_then(|s| s.hurt_by).filter(|h| h.1 + 1 >= age);
    if let Some((by, at)) = hurt {
        if at + 1 == age || at == age {
            let mut w = wd!(c);
            w.other = match by {
                Id::P(p) => c.players.iter().find(|q| q.id == p).map(Snap::of_player),
                Id::M(r) => SNAPS.with(|s| s.borrow().iter().find(|q| q.id == Id::M(r)).cloned()),
            };
            w.damager = w.other.clone();
            custom::fire_on(m, On::Hurt, c.rng, &mut w);
            if matches!(by, Id::P(_)) {
                // anger_level: 人に殴られたら angry_threshold + angry_boost 足す（ウォーデンで 100。BDS の式は推測）
                if let (Some(a), Id::P(p), true) = (&x.anger, by, at + 1 == age) {
                    let st = m.bpx.as_mut().unwrap();
                    match st.anger.iter_mut().find(|q| q.0 == p) {
                        Some(q) => q.1 = (q.1 + a.threshold + a.boost).min(a.max),
                        None => st.anger.push((p, (a.threshold + a.boost).min(a.max))),
                    }
                }
                custom::fire_on(m, On::HurtByPlayer, c.rng, &mut w);
            }
            // 怒る（angry）
            if let Some(a) = &x.angry {
                let st = m.bpx.as_mut().unwrap();
                st.angry_until = age + (a.duration * 20.0) as u64;
                if a.broadcast {
                    op(Op::Alert { from: m.rid, target: by, range: a.broadcast_range });
                }
            }
        }
    }
    // environment_sensor（毎 tick。通る間は出来事を起こす）
    if let Some(env) = &x.env {
        for (f, t) in env {
            let mut w = wd!(c);
            if custom::check(m, f, c.rng, &mut w) {
                custom::fire_trig(m, t, c.rng, &mut w);
            }
        }
    }
    // scheduler: 最短〜最長の秒を待って、filters の通る最初の出来事を起こし、また待つ
    // （BDS の村人の予定に使われる。待ちの数え方・くり返しは BDS の文書とバニラの使い方からの推測）
    if let Some((lo, hi, evs)) = &x.scheduler {
        let at = m.bpx.as_ref().unwrap().sched_at;
        if at == 0 || age >= at {
            if at != 0 {
                for t in evs {
                    let mut w = wd!(c);
                    if custom::fire_trig(m, t, c.rng, &mut w) {
                        break;
                    }
                }
            }
            let wait = *lo + if hi > lo { (c.rng.f32() * (*hi - *lo) as f32) as u32 } else { 0 };
            m.bpx.as_mut().unwrap().sched_at = age + wait.max(1) as u64;
        }
    }
    // teleport: 水に濡れたら・相手が target_distance より遠いと 1 秒ごとに target_teleport_chance・決まった間ごと（明るさの代わりに昼夜で light/dark_teleport_chance を 1 秒ごと。推測）
    if let Some(tp) = &x.teleport {
        if age % 20 == 7 || age >= m.bpx.as_ref().unwrap().tp_at {
            let e = m.pos;
            let wet = c.t.is_water(c.sh, [e[0].floor() as i32, (e[1] + 0.5).floor() as i32, e[2].floor() as i32]);
            let far = target_of(m, m.bpx.as_ref().unwrap(), c).is_some_and(|t| d2(t.1, m.pos).sqrt() > tp.target_distance);
            let tp_at = m.bpx.as_ref().unwrap().tp_at;
            let timed = tp.random && tp_at != 0 && age >= tp_at;
            let lit = age % 20 == 7 && c.rng.f32() < if !(12542..23460).contains(&c.sh.time.load(std::sync::atomic::Ordering::Relaxed).rem_euclid(24000)) { tp.light_chance } else { tp.dark_chance };
            if wet || timed || lit || (far && age % 20 == 7 && c.rng.f32() < tp.target_chance) {
                super::ai::random_tp(m, c, tp.half);
            }
            if tp_at == 0 || age >= m.bpx.as_ref().unwrap().tp_at {
                let (a, b) = tp.time;
                m.bpx.as_mut().unwrap().tp_at = age + ((a + c.rng.f32() * (b - a).max(0.0)) * 20.0).max(20.0) as u64;
            }
        }
    }
    // pushable_by_entity: 体が重なったモブ・人から離れる向きに押される（Java の Entity.push と同じ 0.05。人の幅は 0.6。
    // presets の filters は読まない）
    if x.flags & crate::game::bp::entity::flag::PUSH_ENTITY != 0 && m.mount.is_none() {
        let (me, dim, r, h) = (m.pos, m.dim, m.size().0 / 2.0, m.size().1);
        let mut push = [0f32; 2];
        let mut one = |p: [f32; 3], ph: f32, pr: f32| {
            let (dx, dz) = (me[0] - p[0], me[2] - p[2]);
            if dx.abs() >= r + pr || dz.abs() >= r + pr || p[1] > me[1] + h || p[1] + ph < me[1] {
                return;
            }
            let d = dx.abs().max(dz.abs());
            if d < 0.01 {
                return;
            }
            let s = d.sqrt();
            let f = (1.0 / s).min(1.0) * 0.05;
            push[0] += dx / s * f;
            push[1] += dz / s * f;
        };
        SNAPS.with(|s| {
            for q in s.borrow().iter() {
                if q.dim == dim && q.id != Id::M(m.rid) && !q.riding {
                    one(q.pos, q.height, q.def.map(|d| d.width / 2.0).unwrap_or(0.3));
                }
            }
        });
        for p in c.players.iter() {
            if p.dim == dim {
                one(p.feet, 1.8, 0.3);
            }
        }
        m.vel[0] += push[0];
        m.vel[2] += push[1];
    }
    // genetics: はじめての tick に遺伝子を決めて（親から受け継いだものがあればそれ）、合う birth_event を起こす
    if let Some(gn) = &x.genetics {
        if !m.bpx.as_ref().unwrap().genes_done {
            let mut genes = m.bpx.as_ref().unwrap().genes.clone();
            if genes.len() != gn.genes.len() {
                genes = gn.genes.iter().map(|g| (c.rng.range(g.range.0, g.range.1), c.rng.range(g.range.0, g.range.1))).collect();
            }
            {
                let st = m.bpx.as_mut().unwrap();
                st.genes = genes.clone();
                st.genes_done = true;
            }
            for (g, (a, b)) in gn.genes.iter().zip(genes) {
                if let Some(t) = g.event(a, b) {
                    let mut w = wd!(c);
                    custom::fire_trig(m, t, c.rng, &mut w);
                }
            }
        }
    }
    // anger_level: anger_decrement_interval ごとに 1 下げる・いない人は忘れる・angry_threshold 以上のいちばん怒っている人を狙う
    if let Some(a) = &x.anger {
        let players = c.players;
        let st = m.bpx.as_mut().unwrap();
        if age % a.interval as u64 == 0 {
            st.anger.retain_mut(|q| {
                q.1 -= 1;
                q.1 > 0 && players.iter().any(|p| p.id == q.0 && p.targetable)
            });
        }
        let best = st.anger.iter().filter(|q| q.1 >= a.threshold).max_by_key(|q| q.1).map(|q| q.0);
        match best {
            Some(p) if m.ai.target != Some(p) => {
                st.prey = None;
                m.ai.target = Some(p);
            }
            None if a.remove_below && m.ai.target.is_some_and(|t| st.anger.iter().any(|q| q.0 == t)) => m.ai.target = None,
            _ => {}
        }
    }
    // heartbeat: interval 秒ごとに心臓の音（LevelSoundEvent heartbeat）
    if let Some(e) = &x.heartbeat {
        if age >= m.bpx.as_ref().unwrap().beat_at {
            let mut w = wd!(c);
            let sec = custom::eval(m, e, c.rng, &mut w).n().max(0.05);
            m.bpx.as_mut().unwrap().beat_at = age + (sec * 20.0) as u64;
            c.actions.push(Action::Sound { mob: m.rid, name: "heartbeat" });
        }
    }
    // hurt_on_condition（毎 tick）
    if let Some(h) = &x.hurt_on {
        for hc in h {
            let mut w = wd!(c);
            if custom::check(m, &hc.filters, c.rng, &mut w) && age % 10 == 0 {
                op(Op::Hurt { rid: m.rid, dmg: hc.dmg, cause: cause_of(&hc.cause) });
            }
        }
    }
    // target_nearby_sensor
    if let Some((inside, outside, on_in, on_out, _must_see)) = &x.target_sensor {
        let st = m.bpx.as_ref().unwrap();
        let t = target_of(m, st, c);
        let now = t.map(|t| d2(t.1, m.pos).sqrt());
        let prev = st.ts_inside;
        let state = match now {
            Some(dd) if dd <= *inside => Some(true),
            Some(dd) if dd > *outside => Some(false),
            _ => prev,
        };
        if state != prev {
            m.bpx.as_mut().unwrap().ts_inside = state;
            let mut w = wd!(c);
            match state {
                Some(true) => {
                    if let Some(tr) = on_in {
                        custom::fire_trig(m, tr, c.rng, &mut w);
                    }
                }
                Some(false) => {
                    if let Some(tr) = on_out {
                        custom::fire_trig(m, tr, c.rng, &mut w);
                    }
                }
                None => {}
            }
        }
    }
    // celebrate_hunt: 祝っている間は sound_interval ごとに声・終わったら on_celebration_end_event
    if let Some(cel) = &x.celebrate {
        let st = m.bpx.as_mut().unwrap();
        if st.celebrate_until > 0 {
            if age >= st.celebrate_until {
                st.celebrate_until = 0;
                if let Some(t) = &cel.on_end {
                    let mut w = wd!(c);
                    custom::fire_trig(m, t, c.rng, &mut w);
                }
            } else if age >= st.celebrate_sound_at {
                let (lo, hi) = cel.interval;
                st.celebrate_sound_at = age + ((lo + c.rng.f32() * (hi - lo).max(0.0)) * 20.0).max(1.0) as u64;
                c.actions.push(Action::Sound { mob: m.rid, name: cel.sound });
            }
        }
    }
    // group_size（20 tick ごとに半径の中で filters に合う相手を数える。自分も数える）
    if let Some((r, f)) = &x.group_size {
        if (c.tick + m.rid) % 20 == 0 {
            let mut n = 1;
            for o in nearby(m, c, *r) {
                let mut w = wd!(c);
                w.other = Some(o);
                if custom::check(m, f, c.rng, &mut w) {
                    n += 1;
                }
            }
            m.bpx.as_mut().unwrap().group_count = n;
        }
    }
    // game_event_movement_tracking: 動いた距離 1 ブロックごとに振動（地上 = 歩く・水 = 泳ぐ・宙 = 羽ばたく）。距離の 1 は推測
    if let Some((walk, swim, flap)) = x.move_track {
        let pos = m.pos;
        let st = m.bpx.as_mut().unwrap();
        if let Some(l) = st.track_last {
            let d = ((pos[0] - l[0]).powi(2) + (pos[1] - l[1]).powi(2) + (pos[2] - l[2]).powi(2)).sqrt();
            if d < 4.0 {
                st.track_dist += d;
            }
        }
        st.track_last = Some(pos);
        if st.track_dist >= 1.0 {
            st.track_dist = 0.0;
            let water = c.t.is_water(c.sh, [pos[0].floor() as i32, pos[1].floor() as i32, pos[2].floor() as i32]);
            let emit = if water { swim } else if m.on_ground { walk } else { flap };
            let damped = x.flags & crate::game::bp::entity::flag::DAMPER != 0;
            if emit && !damped {
                super::sculk::vibrate(m.dim, pos, None, super::sculk::VKind::Step);
            }
        }
    }
    // entity_sensor（10 tick ごと）
    if let Some(es) = &x.entity_sensor {
        if (c.tick + m.rid) % 10 == 0 {
            let mut st = m.bpx.take().unwrap();
            st.es_prev.resize(es.len(), false);
            m.bpx = Some(st);
            for (i, (range, lo, hi, tr, f)) in es.iter().enumerate() {
                let near: Vec<Snap> = nearby(m, c, *range);
                let mut n = 0;
                for o in near {
                    let mut w = wd!(c);
                    w.other = Some(o);
                    if custom::check(m, f, c.rng, &mut w) {
                        n += 1;
                    }
                }
                let ok = n >= *lo && (*hi < 0 || n <= *hi);
                if ok {
                    let mut w = wd!(c);
                    custom::fire_trig(m, tr, c.rng, &mut w);
                }
                m.bpx.as_mut().unwrap().es_prev[i] = ok;
            }
        }
    }
    // block_sensor・inside_block_notifier（入っているブロック）
    if let Some(bs) = &x.block_sensor {
        if (c.tick + m.rid) % 5 == 0 {
            let p = [m.pos[0].floor() as i32, m.pos[1].floor() as i32, m.pos[2].floor() as i32];
            let h = c.t.block(c.sh, p);
            if let Some(name) = c.sh.blocks.by_hash(h).map(|b| b.name.clone()) {
                for (names, tr) in bs {
                    if names.iter().any(|n| *n == name) {
                        let mut w = wd!(c);
                        custom::fire_trig(m, tr, c.rng, &mut w);
                    }
                }
            }
        }
    }
    // 消える（despawn。20 tick ごと）
    if let Some(dsp) = &x.despawn {
        if (c.tick + m.rid) % 20 == 0 && !m.persistent && m.name.is_none() {
            let nearest = c.players.iter().filter(|p| p.dim == m.dim).map(|p| d2(p.feet, m.pos)).fold(f32::MAX, f32::min).sqrt();
            let mut go = false;
            if let Some((lo, hi)) = dsp.dist {
                go |= nearest > hi || (nearest > lo && c.rng.next() % 40 == 0);
            }
            if let Some(ch) = dsp.chance {
                go |= c.rng.f32() < ch * 20.0;
            }
            if let Some(t) = dsp.inactivity {
                go |= m.bpx.as_ref().is_some_and(|s| s.idle * 1 > t) && nearest > 32.0;
            }
            if dsp.dist.is_none() && dsp.chance.is_none() && dsp.inactivity.is_none() {
                go = true;
            }
            if go {
                let mut w = wd!(c);
                if custom::check(m, &dsp.filters, c.rng, &mut w) {
                    op(Op::Despawn { rid: m.rid });
                }
            }
        }
    }
    // 動いていない tick
    {
        let moving = m.ai.goal.is_some() || m.vel[0].abs() + m.vel[2].abs() > 0.003;
        let st = m.bpx.as_mut().unwrap();
        st.idle = if moving { 0 } else { st.idle.saturating_add(1) };
    }
}

fn cause_of(s: &str) -> &'static str {
    match s {
        "fire" | "fire_tick" => "fire",
        "lava" => "lava",
        "drowning" => "drowning",
        "magic" => "magic",
        "wither" => "wither",
        "freezing" => "freezing",
        "contact" => "contact",
        "suffocation" => "suffocation",
        "void" => "void",
        _ => "none",
    }
}

/// 近くの狙える人の写し
fn nearby_players(m: &Mob, c: &Ctx, range: f32) -> Vec<Snap> {
    let r2 = range * range;
    c.players.iter().filter(|p| p.targetable && p.dim == m.dim && d2(p.feet, m.pos) <= r2).map(Snap::of_player).collect()
}

/// 近くの人と、その family のどれかを持つモブ（types のどれかが絞れなければ全部）
fn nearby_fams(m: &Mob, c: &Ctx, range: f32, types: &[crate::game::bp::entity::EntType]) -> Vec<Snap> {
    let r2 = range * range;
    let any_open = types.iter().any(|t| t.fams.is_none());
    let mut v = nearby_players(m, c, range);
    SNAPS.with(|s| {
        for x in s.borrow().iter() {
            if x.dim != m.dim || x.id == Id::M(m.rid) || d2(x.pos, m.pos) > r2 {
                continue;
            }
            if !any_open && !types.iter().any(|t| t.fams.as_ref().is_some_and(|f| f.iter().any(|y| x.is_family(molang::sym_str(*y))))) {
                continue;
            }
            v.push(x.clone());
        }
    });
    v
}

/// 近くのモブと人（自分を除く）の写し
fn nearby(m: &Mob, c: &Ctx, range: f32) -> Vec<Snap> {
    let r2 = range * range;
    let mut v: Vec<Snap> = c.players.iter().filter(|p| p.dim == m.dim && d2(p.feet, m.pos) <= r2).map(Snap::of_player).collect();
    SNAPS.with(|s| {
        for x in s.borrow().iter() {
            if x.dim == m.dim && x.id != Id::M(m.rid) && d2(x.pos, m.pos) <= r2 {
                v.push(x.clone());
            }
        }
    });
    v
}

// ---- アニメーション（行動パック） ----

fn act(m: &mut Mob, c: &mut Ctx, a: &crate::game::bp::anim::Act) {
    use crate::game::bp::anim::Act;
    match a {
        Act::Cmd(cmd) => {
            custom_cmd(Some(Id::M(m.rid)), cmd);
        }
        Act::Event(e) => {
            let mut w = wd!(c);
            custom::fire_w(m, e, c.rng, &mut w);
        }
        Act::Molang(e) => {
            let mut w = wd!(c);
            custom::eval(m, e, c.rng, &mut w);
        }
    }
}

fn custom_cmd(who: Option<Id>, line: &str) {
    // custom.rs の溜まりへ（queue_command と同じ）
    let q = crate::game::bp::anim::Act::Cmd(line.to_string());
    let _ = q;
    CMD_Q.with(|v| v.borrow_mut().push((who, line.to_string())));
}

thread_local! {
    static CMD_Q: RefCell<Vec<(Option<Id>, String)>> = const { RefCell::new(Vec::new()) };
}

fn anim(m: &mut Mob, c: &mut Ctx) {
    use crate::game::bp::anim::Res;
    let Some(idx) = m.def().custom else { return };
    let Some(plan) = custom::plan_of(idx) else { return };
    let started = m.bpx.as_ref().is_some_and(|s| s.anim.started);
    if !started {
        let st = m.bpx.as_mut().unwrap();
        st.anim.started = true;
        st.anim.state = plan.top.iter().map(|(r, _)| if let Res::C(k) = r { k.initial } else { 0 }).collect();
        for e in &plan.init {
            let mut w = wd!(c);
            custom::eval(m, e, c.rng, &mut w);
        }
        // 初めの状態の on_entry
        for (i, (r, _)) in plan.top.iter().enumerate() {
            if let Res::C(k) = r {
                let s = m.bpx.as_ref().unwrap().anim.state[i] as usize;
                if let Some(state) = k.states.get(s) {
                    for a in &state.on_entry {
                        act(m, c, a);
                    }
                }
            }
        }
    }
    for e in &plan.pre {
        let mut w = wd!(c);
        custom::eval(m, e, c.rng, &mut w);
    }
    for (i, (r, cond)) in plan.top.iter().enumerate() {
        if let Some(cn) = cond {
            let mut w = wd!(c);
            if !custom::eval(m, cn, c.rng, &mut w).b() {
                continue;
            }
        }
        match r {
            Res::C(k) => {
                let cur = m.bpx.as_ref().unwrap().anim.state.get(i).copied().unwrap_or(0) as usize;
                let Some(state) = k.states.get(cur) else { continue };
                // 状態の中のアニメーション（timeline）
                for (j, (name, cn)) in state.animations.iter().enumerate() {
                    if let Some(cn) = cn {
                        let mut w = wd!(c);
                        if !custom::eval(m, cn, c.rng, &mut w).b() {
                            continue;
                        }
                    }
                    if let Some((_, Res::A(a))) = plan.by_name.iter().find(|x| x.0 == *name) {
                        step_anim(m, c, (1000 + i * 100 + j) as u32, a);
                    }
                }
                let mut next = None;
                for (to, cond) in &state.transitions {
                    let mut w = wd!(c);
                    if custom::eval(m, cond, c.rng, &mut w).b() {
                        next = Some(*to);
                        break;
                    }
                }
                if let Some(n) = next.filter(|n| *n as usize != cur) {
                    for a in &state.on_exit {
                        act(m, c, a);
                    }
                    m.bpx.as_mut().unwrap().anim.state[i] = n;
                    // 入り直すアニメーションの時間を戻す
                    m.bpx.as_mut().unwrap().anim.time.retain(|t| t.0 < 1000 + i as u32 * 100 || t.0 >= 1000 + (i as u32 + 1) * 100);
                    if let Some(ns) = k.states.get(n as usize) {
                        for a in &ns.on_entry {
                            act(m, c, a);
                        }
                    }
                }
            }
            Res::A(a) => step_anim(m, c, i as u32, a),
        }
    }
}

/// アニメーションを 1 tick 進め、通り過ぎた timeline を実行する
fn step_anim(m: &mut Mob, c: &mut Ctx, key: u32, a: &crate::game::bp::anim::Animation) {
    if a.timeline.is_empty() {
        return;
    }
    let st = m.bpx.as_mut().unwrap();
    let t0 = match st.anim.time.iter().find(|x| x.0 == key) {
        Some(x) => x.1,
        None => {
            st.anim.time.push((key, -0.05));
            -0.05
        }
    };
    if t0 > a.length && !a.looping {
        return;
    }
    let mut t1 = t0 + 0.05;
    let mut wrapped = false;
    if a.looping && a.length > 0.0 && t1 > a.length {
        t1 -= a.length;
        wrapped = true;
    }
    if let Some(x) = st.anim.time.iter_mut().find(|x| x.0 == key) {
        x.1 = t1;
    }
    for (t, acts) in &a.timeline {
        let hit = if wrapped { *t > t0 || *t <= t1 } else { *t > t0 && *t <= t1 };
        if hit {
            for x in acts {
                act(m, c, x);
            }
        }
    }
}

// ---- 時間で起きること ----

fn timers(m: &mut Mob, c: &mut Ctx, x: &X) {
    let age = m.age;
    // 導火線
    {
        let st = m.bpx.as_mut().unwrap();
        if st.fuse > 0 {
            st.fuse -= 1;
            m.ai.x.lo |= 1 << 10;
            if st.fuse == 0 {
                op(Op::Explode { rid: m.rid });
            }
        }
    }
    // 子供が育つ（ageable）
    if let Some(a) = &x.ageable {
        if m.is_baby() {
            let st = m.bpx.as_mut().unwrap();
            if st.grow_left <= 0 {
                st.grow_left = (a.duration * 20.0) as i32;
            }
            st.grow_left -= 1;
            if st.grow_left <= 0 {
                if let Some(t) = &a.grow_up {
                    let mut w = wd!(c);
                    custom::fire_trig(m, t, c.rng, &mut w);
                }
            }
        }
    }
    // spawn_entity
    if let Some(list) = &x.spawn {
        for (i, s) in list.iter().enumerate() {
            let at = m.bpx.as_ref().unwrap().spawn_at.get(i).copied().unwrap_or(u64::MAX);
            if age < at {
                continue;
            }
            let next = if s.single_use { u64::MAX } else { age + ((s.wait.0 + c.rng.f32() * (s.wait.1 - s.wait.0).max(0.0)) * 20.0).max(20.0) as u64 };
            if let Some(v) = m.bpx.as_mut().unwrap().spawn_at.get_mut(i) {
                *v = next;
            }
            let mut w = wd!(c);
            if !custom::check(m, &s.filters, c.rng, &mut w) {
                continue;
            }
            if let Some(e) = &s.entity {
                op(Op::Spawn { from: m.rid, entity: e.clone(), event: s.event.clone(), count: s.count.max(1), baby: false });
            }
            if let Some(it) = &s.item {
                for _ in 0..s.count.max(1) {
                    op(Op::Drop { from: m.rid, item: it.clone() });
                }
            }
        }
    }
    // transformation
    if let Some(t) = m.bpx.as_ref().unwrap().transform_at {
        if age >= t && x.transform.is_some() {
            m.bpx.as_mut().unwrap().transform_at = Some(u64::MAX);
            op(Op::Transform { rid: m.rid });
        }
    }
    // 息（breathable）
    if let Some(b) = &x.breath {
        if age % 2 == 0 {
            let eye = m.eye();
            let water = c.t.is_water(c.sh, [eye[0].floor() as i32, eye[1].floor() as i32, eye[2].floor() as i32]);
            let ok = if water { b.water } else { b.air };
            let total = (b.total * 20.0) as i32;
            let st = m.bpx.as_mut().unwrap();
            if ok {
                st.air = (st.air + 8).min(total);
            } else {
                st.air -= 2;
                if st.air <= (b.suffocate * 20.0) as i32 && age % 20 == 0 {
                    op(Op::Hurt { rid: m.rid, dmg: 2.0, cause: if water { "drowning" } else { "suffocation" } });
                }
            }
        }
    }
    // damage_over_time
    if let Some((dmg, every)) = x.dot {
        let st = m.bpx.as_mut().unwrap();
        if age >= st.dot_at {
            st.dot_at = age + every as u64;
            op(Op::Hurt { rid: m.rid, dmg, cause: "none" });
        }
    }
    // drying_out_timer
    if let Some((secs, dried, back)) = &x.drying {
        let water = c.t.is_water(c.sh, [m.pos[0].floor() as i32, m.pos[1].floor() as i32, m.pos[2].floor() as i32]);
        let st = m.bpx.as_mut().unwrap();
        let before = st.dry;
        st.dry = if water { 0 } else { st.dry + 1 };
        let limit = (*secs * 20.0) as u32;
        if before < limit && st.dry >= limit {
            if let Some(t) = dried {
                let t = t.clone();
                let mut w = wd!(c);
                custom::fire_trig(m, &t, c.rng, &mut w);
            }
        } else if before >= limit && st.dry == 0 {
            if let Some(t) = back {
                let t = t.clone();
                let mut w = wd!(c);
                custom::fire_trig(m, &t, c.rng, &mut w);
            }
        }
    }
    // 怒りが冷めた
    if let Some(a) = &x.angry {
        let st = m.bpx.as_ref().unwrap();
        if st.angry_until > 0 && st.angry_until <= age {
            m.bpx.as_mut().unwrap().angry_until = 0;
            if let Some(t) = &a.calm {
                let mut w = wd!(c);
                custom::fire_trig(m, t, c.rng, &mut w);
            }
        }
    }
    // attack_cooldown の終わり
    if let Some((_, Some(t))) = &x.attack_cd {
        let st = m.bpx.as_ref().unwrap();
        if st.attack_cd_until != 0 && st.attack_cd_until <= age {
            m.bpx.as_mut().unwrap().attack_cd_until = 0;
            let mut w = wd!(c);
            custom::fire_trig(m, t, c.rng, &mut w);
        }
    }
    // addrider（出てきたときに 1 度だけ）
    if let Some((e, ev)) = &x.addrider {
        if !m.bpx.as_ref().unwrap().rider_done {
            m.bpx.as_mut().unwrap().rider_done = true;
            op(Op::Spawn { from: m.rid, entity: format!("@ride:{e}"), event: ev.clone(), count: 1, baby: false });
        }
    }
    // timer_flag（動きとは別）
    for (i, g) in x.goals.iter().enumerate() {
        if let GoalKind::TimerFlag { cooldown, duration, on_start, on_end } = &g.kind {
            let (t1, t2) = {
                let st = m.bpx.as_ref().unwrap();
                (st.goal_t[i], st.goal_t2[i])
            };
            if t2 > 0 && age >= t2 {
                // 終わり
                let cd = ((cooldown.0 + c.rng.f32() * (cooldown.1 - cooldown.0).max(0.0)) * 20.0) as u64;
                let st = m.bpx.as_mut().unwrap();
                st.goal_t2[i] = 0;
                st.goal_t[i] = age + cd;
                if let Some(t) = on_end {
                    let mut w = wd!(c);
                    custom::fire_trig(m, t, c.rng, &mut w);
                }
            } else if t2 == 0 && age >= t1 {
                let du = ((duration.0 + c.rng.f32() * (duration.1 - duration.0).max(0.0)) * 20.0).max(1.0) as u64;
                m.bpx.as_mut().unwrap().goal_t2[i] = age + du;
                if let Some(t) = on_start {
                    let mut w = wd!(c);
                    custom::fire_trig(m, t, c.rng, &mut w);
                }
            }
        }
    }
}

// ---- 振る舞い ----

fn goals(m: &mut Mob, c: &mut Ctx, x: &X) {
    let age = m.age;
    // 1. 狙う相手（target の振る舞い）
    let has_target_goal = x.goals.iter().any(|g| g.is_target());
    if !has_target_goal {
        if m.ai.target.is_some() || m.bpx.as_ref().is_some_and(|s| s.prey.is_some()) {
            m.ai.target = None;
            m.bpx.as_mut().unwrap().prey = None;
        }
    } else {
        // 今の相手がいなくなった・遠すぎる
        let st = m.bpx.as_ref().unwrap();
        if (m.ai.target.is_some() || st.prey.is_some()) && target_of(m, st, c).is_none_or(|t| d2(t.1, m.pos) > (m.def().follow.max(16.0) * 1.5).powi(2)) {
            let mut st = m.bpx.take().unwrap();
            set_target(m, &mut st, None);
            m.bpx = Some(st);
        }
        for (i, g) in x.goals.iter().enumerate() {
            if !g.is_target() {
                continue;
            }
            if target_goal(m, c, g, i) {
                break;
            }
        }
    }
    // on_target_acquired・on_target_escape
    let has = m.ai.target.is_some() || m.bpx.as_ref().is_some_and(|s| s.prey.is_some());
    let had = m.bpx.as_ref().unwrap().had_target;
    if has != had {
        m.bpx.as_mut().unwrap().had_target = has;
        let other = {
            let st = m.bpx.as_ref().unwrap();
            target_of(m, st, c).and_then(|t| match t.0 {
                Id::P(p) => c.players.iter().find(|q| q.id == p).map(Snap::of_player),
                Id::M(r) => SNAPS.with(|s| s.borrow().iter().find(|q| q.id == Id::M(r)).cloned()),
            })
        };
        let mut w = wd!(c);
        w.other = other;
        custom::fire_on(m, if has { On::TargetAcquired } else { On::TargetEscape }, c.rng, &mut w);
        if !std::ptr::eq(m.def().bpx.as_deref().unwrap_or(x), x) {
            return; // 表が変わった（次の tick に）
        }
    }
    // 裏で動く移動・水まわり（custom_move.rs）
    for (i, g) in x.goals.iter().enumerate() {
        if let GoalKind::Move(k) = &g.kind {
            if g.is_side() {
                custom_move::side(m, c, k, i);
            }
        } else if matches!(g.kind, GoalKind::TakeBlock { .. }) {
            extra::side(m, c, g);
        }
    }
    // 2. 動き（優先の順に、動けたものが動く）
    let prev = m.bpx.as_ref().unwrap().cur;
    let mut now = None;
    for (i, g) in x.goals.iter().enumerate() {
        if g.is_target() || g.is_look() || g.is_side() {
            continue;
        }
        if move_goal(m, c, g, i, prev == Some(i as u8)) {
            now = Some(i as u8);
            break;
        }
    }
    if now != prev {
        // 動きの持ち主が変わった: 前の行き先を捨てる
        if prev.is_some() && now.is_some() {
            if let Some(p) = prev.and_then(|p| x.goals.get(p as usize)) {
                if !matches!(x.goals.get(now.unwrap() as usize).map(|g| &g.kind), Some(GoalKind::Melee { .. } | GoalKind::Ranged { .. })) || !matches!(p.kind, GoalKind::MoveTowardsTarget { .. }) {
                    m.ai.goal = None;
                    m.ai.path.clear();
                }
            }
        }
        if now.is_none() && prev.is_some() {
            m.ai.goal = None;
            m.ai.path.clear();
        }
        m.bpx.as_mut().unwrap().cur = now;
    }
    // 3. 見る（動きが見る所を決めていなければ）
    let moving_look = now.and_then(|i| x.goals.get(i as usize)).is_some_and(|g| matches!(g.kind, GoalKind::Melee { .. } | GoalKind::Ranged { .. } | GoalKind::Tempt { .. } | GoalKind::MoveTowardsTarget { .. } | GoalKind::Leap { .. }));
    if !moving_look {
        let mut looked = false;
        for g in x.goals.iter().filter(|g| g.is_look()) {
            match &g.kind {
                GoalKind::LookAtTarget => {
                    let st = m.bpx.as_ref().unwrap();
                    if let Some(t) = target_of(m, st, c) {
                        m.ai.look_at = Some(t.2);
                        looked = true;
                    }
                }
                GoalKind::LookAtPlayer { .. } | GoalKind::LookAround { .. } | GoalKind::LookAtEntity { .. } => {
                    ai::look_near(m, c);
                    looked = true;
                }
                _ => {}
            }
            if looked {
                break;
            }
        }
        if !looked && m.ai.look_until <= age {
            m.ai.look_at = None;
        }
    }
    custom_move::after(m, x);
}

/// 狙う相手を決める振る舞い。決めたら true（下の優先のものは試さない）
fn target_goal(m: &mut Mob, c: &mut Ctx, g: &Goal, i: usize) -> bool {
    let age = m.age;
    match &g.kind {
        GoalKind::NearestTarget { types, must_see, reselect, scan, .. } => {
            let has = m.ai.target.is_some() || m.bpx.as_ref().unwrap().prey.is_some();
            if has && !reselect {
                return true;
            }
            if (c.tick + m.rid) % (*scan as u64).max(1) != 0 {
                return has;
            }
            let eye = m.eye();
            let maxd = types.iter().map(|t| t.max_dist).fold(0f32, f32::max).max(1.0);
            // 人だけを狙うもの（filters が is_family player だけ）はモブを見ない
            let player = molang::sym("player");
            let only_players = types.iter().all(|t| t.fams.as_ref().is_some_and(|f| f.iter().all(|x| *x == player)));
            let cands = if only_players { nearby_players(m, c, maxd) } else { nearby_fams(m, c, maxd, types) };
            let mut best: Option<(i32, f32, Id)> = None;
            for o in cands {
                if !o.targetable {
                    continue;
                }
                // 距離は、人なら目の位置まで。見つかりにくさは しゃがむ 0.8・透明 0.7 × 防具の割合（最低 0.1）（BDS 1.26.70.3 12/24 bp/KaroVis1:
                // バニラのモブの nearest_attackable_target で測った）
                let person = match o.id {
                    Id::P(q) => c.players.iter().find(|x| x.id == q),
                    Id::M(_) => None,
                };
                let dd = d2(person.map_or(o.pos, |x| x.eye), m.pos);
                let vis = parts::visibility(&o, c.players);
                for t in types {
                    if dd > t.max_dist * t.max_dist * vis * vis {
                        continue;
                    }
                    if best.is_some_and(|b| (t.priority, dd) >= (b.0, b.1)) {
                        continue;
                    }
                    if t.fams.as_ref().is_some_and(|f| !f.iter().any(|x| o.is_family(molang::sym_str(*x)))) {
                        continue;
                    }
                    let mut w = wd!(c);
                    w.other = Some(o.clone());
                    if !custom::check(m, &t.filters, c.rng, &mut w) {
                        continue;
                    }
                    if (*must_see || t.must_see) && !ai::sees(c, eye, o.eye()) {
                        continue;
                    }
                    best = Some((t.priority, dd, o.id));
                    break;
                }
            }
            if let Some((_, _, id)) = best {
                let mut st = m.bpx.take().unwrap();
                set_target(m, &mut st, Some(id));
                m.bpx = Some(st);
                return true;
            }
            has
        }
        GoalKind::HurtBy { types, alert_same_type } => {
            let Some((by, at)) = m.bpx.as_ref().unwrap().hurt_by else { return false };
            if at + 1 < age {
                return false;
            }
            let ok = types.is_empty() || {
                let o = match by {
                    Id::P(p) => c.players.iter().find(|q| q.id == p).map(Snap::of_player),
                    Id::M(r) => SNAPS.with(|s| s.borrow().iter().find(|q| q.id == Id::M(r)).cloned()),
                };
                let mut ok = false;
                if let Some(o) = o {
                    for t in types {
                        let mut w = wd!(c);
                        w.other = Some(o.clone());
                        if custom::check(m, &t.filters, c.rng, &mut w) {
                            ok = true;
                            break;
                        }
                    }
                }
                ok
            };
            if !ok {
                return false;
            }
            let mut st = m.bpx.take().unwrap();
            set_target(m, &mut st, Some(by));
            m.bpx = Some(st);
            if *alert_same_type {
                op(Op::Alert { from: m.rid, target: by, range: 16.0 });
            }
            let _ = i;
            true
        }
        GoalKind::WhenPushed { .. } => fight::target_goal(m, c, g),
        _ => false,
    }
}

fn go(m: &mut Mob, c: &mut Ctx, to: [f32; 3], speed: f32) {
    ai::go_to(m, c, to, speed);
}

/// 動きの振る舞い。動いたら true
fn move_goal(m: &mut Mob, c: &mut Ctx, g: &Goal, i: usize, running: bool) -> bool {
    let d = m.def();
    let age = m.age;
    match &g.kind {
        GoalKind::StaySitting => m.bpx.as_ref().unwrap().sitting && {
            m.ai.goal = None;
            m.ai.path.clear();
            true
        },
        GoalKind::Panic { speed, causes, force } => {
            let st = m.bpx.as_ref().unwrap();
            let hurt = st.hurt_at > 0 && st.hurt_at + 2 >= age && (causes.is_empty() || causes.iter().any(|c| c == st.last_cause || (c == "entity_attack" && st.last_cause == "entity_attack")));
            if hurt && !running {
                m.ai.panic_until = age + 60 + c.rng.next() % 40;
                m.ai.goal = None;
                m.ai.path.clear();
            }
            let _ = force;
            if m.ai.panic_until > age {
                if m.ai.goal.is_none() {
                    if let Some(pt) = ai::random_spot(m, c, 5, 4) {
                        go(m, c, pt, *speed);
                    }
                }
                return true;
            }
            false
        }
        GoalKind::Melee { speed, cooldown, on_attack, reach, .. } => {
            let st = m.bpx.as_ref().unwrap();
            let Some((tid, feet, eye, tw)) = target_of(m, st, c) else { return false };
            m.ai.look_at = Some(eye);
            let r = (d.width * reach).max(d.width / 2.0 + tw / 2.0 + 0.8);
            let h = ((feet[0] - m.pos[0]).powi(2) + (feet[2] - m.pos[2]).powi(2)).sqrt();
            let vy = feet[1] - m.pos[1];
            let cd_ok = m.ai.attack_cd == 0 && m.bpx.as_ref().unwrap().attack_cd_until <= age;
            if h <= r && vy > -1.5 && vy < d.height.max(1.5) {
                // attack が 0 でも振る（BDS は振って entityHitEntity を出し、傷は 0。Earth のゴブリンなどはスクリプトが傷を決める）。モブ相手は 0 なら振らない
                if cd_ok && (d.attack > 0.0 || matches!(tid, Id::P(_))) {
                    m.ai.attack_cd = *cooldown;
                    if let Some((secs, _)) = d.bpx.as_ref().and_then(|x| x.attack_cd.clone()) {
                        m.bpx.as_mut().unwrap().attack_cd_until = age + (secs * 20.0) as u64;
                    }
                    match tid {
                        Id::P(p) => {
                            c.actions.push(Action::Melee { mob: m.rid, target: p, dmg: d.attack });
                            if let Some((eff, secs)) = d.bpx.as_ref().and_then(|x| x.attack_effect.clone()) {
                                op(Op::EffectP { player: p, effect: eff, secs });
                            }
                        }
                        Id::M(r) => op(Op::HitMob { by: m.rid, target: r, dmg: d.attack }),
                    }
                    if let Some(t) = on_attack {
                        let mut w = wd!(c);
                        custom::fire_trig(m, t, c.rng, &mut w);
                    }
                }
                m.ai.goal = None;
                m.ai.path.clear();
                return true;
            }
            if d.speed > 0.0 {
                go(m, c, feet, *speed);
            }
            true
        }
        GoalKind::Ranged { lo, hi, radius, speed, .. } => {
            let st = m.bpx.as_ref().unwrap();
            let Some((tid, feet, eye, _)) = target_of(m, st, c) else { return false };
            let dist = d2(m.eye(), eye).sqrt();
            m.ai.look_at = Some(eye);
            let see = ai::seen(m, c, eye);
            if (dist > radius * 0.75 || !see) && d.speed > 0.0 {
                go(m, c, feet, *speed);
            } else {
                m.ai.goal = None;
                m.ai.path.clear();
            }
            if dist <= *radius && see && m.ai.attack_cd == 0 && d.bpx.as_deref().is_none_or(|x| extra::may_shoot(m, c, x)) {
                extra::shot(m);
                let iv = lo + c.rng.f32() * (hi - lo).max(0.0);
                m.ai.attack_cd = (iv * 20.0).max(1.0) as u32;
                // 体の真ん中を狙う（人は足元 + 0.9。aim.rs）
                let half = match tid {
                    Id::P(q) => c.players.iter().find(|x| x.id == q).map_or(0.9, |x| x.tall * 0.5),
                    Id::M(_) => (eye[1] - feet[1]) / 1.8,
                };
                let to = [feet[0], feet[1] + half, feet[2]];
                let def = d.bpx.as_ref().and_then(|x| x.shooter.clone()).map(|s| (s.0, s.2)).unwrap_or_default();
                if !def.0.is_empty() && !def.0.starts_with("minecraft:") {
                    op(Op::Shoot { by: m.rid, def: def.0, to, power: def.1 });
                } else if matches!(tid, Id::P(_)) {
                    c.actions.push(Action::Shoot { mob: m.rid, to });
                } else {
                    op(Op::Shoot { by: m.rid, def: if def.0.is_empty() { "minecraft:arrow".into() } else { def.0 }, to, power: def.1 });
                }
            }
            true
        }
        GoalKind::MoveTowardsTarget { speed, within } => {
            let st = m.bpx.as_ref().unwrap();
            let Some((_, feet, eye, _)) = target_of(m, st, c) else { return false };
            let dd = d2(feet, m.pos).sqrt();
            if *within > 0.0 && dd > *within {
                return false;
            }
            if dd < d.width + 1.0 {
                return false;
            }
            m.ai.look_at = Some(eye);
            go(m, c, feet, *speed);
            true
        }
        GoalKind::Leap { yd, must_be_on_ground } => {
            let st = m.bpx.as_ref().unwrap();
            let Some((_, feet, _, _)) = target_of(m, st, c) else { return false };
            let h = ((feet[0] - m.pos[0]).powi(2) + (feet[2] - m.pos[2]).powi(2)).sqrt();
            if (*must_be_on_ground && !m.on_ground) || !(2.0..=4.0).contains(&h) || c.rng.next() % 5 != 0 {
                return false;
            }
            let (dx, dz) = ((feet[0] - m.pos[0]) / h, (feet[2] - m.pos[2]) / h);
            m.vel = [dx * 0.4, *yd, dz * 0.4];
            true
        }
        GoalKind::Avoid { types, max_dist, max_flee, walk, sprint, on_escape } => {
            // 5 tick ごとに見る（逃げている間は続ける）
            if !running && (c.tick + m.rid) % 5 != 0 {
                return false;
            }
            let maxd = types.iter().map(|t| t.max_dist).fold(*max_dist, f32::max);
            let mut threat: Option<([f32; 3], f32, f32)> = None;
            for o in nearby(m, c, maxd) {
                let dd = d2(o.pos, m.pos);
                for t in types {
                    if dd > t.max_dist.max(*max_dist).powi(2) {
                        continue;
                    }
                    let mut w = wd!(c);
                    w.other = Some(o.clone());
                    if custom::check(m, &t.filters, c.rng, &mut w) {
                        let sp = if t.sprint_dist > 0.0 && dd < t.sprint_dist * t.sprint_dist { t.sprint } else { t.walk };
                        if threat.is_none_or(|x| dd < x.1) {
                            threat = Some((o.pos, dd, sp));
                        }
                        break;
                    }
                }
            }
            let Some((from, dd, sp)) = threat else {
                if running {
                    if let Some(t) = on_escape {
                        let mut w = wd!(c);
                        custom::fire_trig(m, t, c.rng, &mut w);
                    }
                }
                return false;
            };
            if m.ai.goal.is_none() || !running || (c.tick + m.rid) % 20 == 0 {
                // 相手から離れる向きへ
                let (vx, vz) = (m.pos[0] - from[0], m.pos[2] - from[2]);
                let l = (vx * vx + vz * vz).sqrt().max(0.01);
                let to = [m.pos[0] + vx / l * max_flee, m.pos[1], m.pos[2] + vz / l * max_flee];
                let spd = if dd < 7.0 * 7.0 { sp.max(*sprint) } else { sp.max(*walk) };
                go(m, c, to, spd);
            }
            true
        }
        GoalKind::AvoidBlock { blocks, range, walk, .. } => {
            if !running && (c.tick + m.rid) % 20 != 0 {
                return false;
            }
            let p = [m.pos[0].floor() as i32, m.pos[1].floor() as i32, m.pos[2].floor() as i32];
            let r = (*range).min(4);
            let mut found = None;
            'o: for dx in -r..=r {
                for dz in -r..=r {
                    for dy in -1..=1 {
                        let q = [p[0] + dx, p[1] + dy, p[2] + dz];
                        let h = c.t.block(c.sh, q);
                        if c.sh.blocks.by_hash(h).is_some_and(|b| blocks.iter().any(|n| *n == b.name)) {
                            found = Some(q);
                            break 'o;
                        }
                    }
                }
            }
            let Some(q) = found else { return false };
            let (vx, vz) = (m.pos[0] - q[0] as f32, m.pos[2] - q[2] as f32);
            let l = (vx * vx + vz * vz).sqrt().max(0.01);
            go(m, c, [m.pos[0] + vx / l * 6.0, m.pos[1], m.pos[2] + vz / l * 6.0], *walk);
            true
        }
        GoalKind::Tempt { items, speed, within } => {
            if (c.tick + m.rid) % 5 == 0 || running {
                let e = m.eye();
                let p = c.players.iter().filter(|p| !p.held.is_empty() && items.iter().any(|i| *i == p.held) && d2(e, p.eye) < within * within).min_by(|a, b| d2(e, a.eye).total_cmp(&d2(e, b.eye))).cloned();
                let Some(p) = p else {
                    if m.ai.tempted.take().is_some() {
                        m.meta_dirty = true;
                    }
                    return false;
                };
                if m.ai.tempted.is_none() {
                    m.meta_dirty = true;
                }
                m.ai.tempted = Some(p.id);
                m.persistent = true; // 誘った動物は距離では消えない（ai.rs の tempt と同じ）
                m.ai.look_at = Some(p.eye);
                if d2(m.pos, p.feet) > 2.5 * 2.5 {
                    go(m, c, p.feet, *speed);
                } else {
                    m.ai.goal = None;
                    m.ai.path.clear();
                }
                return true;
            }
            false
        }
        GoalKind::FollowOwner { speed, start, stop, teleport } => {
            let Some(o) = m.owner else { return false };
            if m.bpx.as_ref().unwrap().sitting {
                return false;
            }
            let Some(p) = c.players.iter().find(|p| p.rid as i64 == o && p.dim == m.dim).cloned() else { return false };
            let dd = d2(p.feet, m.pos).sqrt();
            if !running && dd < *start {
                return false;
            }
            if dd <= *stop {
                m.ai.goal = None;
                m.ai.path.clear();
                return false;
            }
            if *teleport && dd > 12.0 && !d.flies {
                // 飼い主のそば（足もとが立てる所）へ
                for _ in 0..10 {
                    let q = [p.feet[0].floor() as i32 + c.rng.range(-3, 3), p.feet[1].floor() as i32, p.feet[2].floor() as i32 + c.rng.range(-3, 3)];
                    if path::walkable(c.t, c.sh, q, (d.height.ceil() as i32).clamp(1, 3), true) {
                        m.pos = [q[0] as f32 + 0.5, q[1] as f32, q[2] as f32 + 0.5];
                        m.ai.goal = None;
                        m.ai.path.clear();
                        return true;
                    }
                }
            }
            m.ai.look_at = Some(p.eye);
            go(m, c, p.feet, *speed);
            true
        }
        GoalKind::FollowParent { speed } => {
            if !m.is_baby() {
                return false;
            }
            let Some(par) = m.parent else { return false };
            let Some(pp) = SNAPS.with(|s| s.borrow().iter().find(|x| x.id == Id::M(par)).map(|x| x.pos)) else { return false };
            let dd = d2(pp, m.pos);
            if !(9.0..=256.0).contains(&dd) {
                return false;
            }
            go(m, c, pp, *speed);
            true
        }
        GoalKind::FollowMob { speed, stop, range } => {
            if !running && (c.tick + m.rid) % 20 != 0 {
                return false;
            }
            let me = m.def().id.as_str();
            let r2 = range * range;
            let t = SNAPS.with(|s| s.borrow().iter().filter(|x| x.dim == m.dim && x.id != Id::M(m.rid) && x.def.is_some_and(|d| d.id != me) && d2(x.pos, m.pos) < r2).min_by(|a, b| d2(a.pos, m.pos).total_cmp(&d2(b.pos, m.pos))).map(|x| x.pos));
            let Some(tp) = t else { return false };
            if d2(tp, m.pos) <= stop * stop {
                return false;
            }
            go(m, c, tp, *speed);
            true
        }
        GoalKind::Breed { speed } => {
            if m.love <= 0 {
                return false;
            }
            let me = m.def().id.clone();
            let mate = m.bpx.as_ref().unwrap().mate.or_else(|| {
                SNAPS.with(|s| {
                    s.borrow().iter().filter(|x| x.dim == m.dim && x.id != Id::M(m.rid) && x.def.is_some_and(|d| d.id == me) && x.sitting == false && d2(x.pos, m.pos) < 64.0 && LOVERS.with(|l| l.borrow().contains(&x.id))).min_by(|a, b| d2(a.pos, m.pos).total_cmp(&d2(b.pos, m.pos))).and_then(|x| if let Id::M(r) = x.id { Some(r) } else { None })
                })
            });
            let Some(r) = mate else { return true };
            m.bpx.as_mut().unwrap().mate = Some(r);
            let Some(pp) = SNAPS.with(|s| s.borrow().iter().find(|x| x.id == Id::M(r)).map(|x| x.pos)) else {
                m.bpx.as_mut().unwrap().mate = None;
                return true;
            };
            if d2(pp, m.pos) < 2.75 * 2.75 {
                if m.rid < r {
                    op(Op::Breed { a: m.rid, b: r });
                }
                m.love = 0;
                m.bpx.as_mut().unwrap().mate = None;
                m.meta_dirty = true;
                return false;
            }
            go(m, c, pp, *speed);
            true
        }
        GoalKind::Stroll { speed, xz, y, interval, .. } => {
            if running && m.ai.goal.is_some() {
                return true;
            }
            if d.speed <= 0.0 || m.ai.next_think > age || c.rng.next() % (*interval as u64).max(1) != 0 {
                return false;
            }
            // 家（home の restriction_radius）の外へは行かない
            if let Some(pt) = ai::random_spot(m, c, *xz, *y) {
                if let (Some(r), Some(h)) = (d.bpx.as_ref().and_then(|x| x.home), m.bpx.as_ref().unwrap().home) {
                    if r > 0.0 && d2(pt, h) > r * r {
                        return false;
                    }
                }
                go(m, c, pt, *speed);
                return true;
            }
            false
        }
        GoalKind::FleeSun { speed } => {
            if !(c.sky >= 12 && m.fire_ticks > 0) {
                return running && m.ai.goal.is_some();
            }
            if running && m.ai.goal.is_some() {
                return true;
            }
            for _ in 0..10 {
                let Some(pt) = ai::random_spot(m, c, 10, 3) else { continue };
                let top = c.t.sky_top(c.sh, pt[0].floor() as i32, pt[2].floor() as i32);
                if (pt[1] as i32) <= top {
                    go(m, c, pt, *speed);
                    return true;
                }
            }
            false
        }
        GoalKind::MoveToLiquid { water, land, lava, range, speed } => {
            let p = [m.pos[0].floor() as i32, m.pos[1].floor() as i32, m.pos[2].floor() as i32];
            let in_w = c.t.is_water(c.sh, p);
            if (*water && in_w) || (*land && !in_w) {
                return false;
            }
            if running && m.ai.goal.is_some() {
                return true;
            }
            if (c.tick + m.rid) % 20 != 0 {
                return false;
            }
            for _ in 0..12 {
                let q = [p[0] + c.rng.range(-range, *range), p[1] + c.rng.range(-2, 2), p[2] + c.rng.range(-range, *range)];
                let ok = if *land {
                    !c.t.is_water(c.sh, q) && path::walkable(c.t, c.sh, q, 2, true)
                } else if *lava {
                    c.sh.blocks.by_hash(c.t.block(c.sh, q)).is_some_and(|b| b.name.contains("lava"))
                } else {
                    c.t.is_water(c.sh, q)
                };
                if ok {
                    go(m, c, [q[0] as f32 + 0.5, q[1] as f32, q[2] as f32 + 0.5], *speed);
                    return true;
                }
            }
            false
        }
        GoalKind::GoHome { speed, on_home, radius } => {
            let Some(h) = m.bpx.as_ref().unwrap().home else { return false };
            let dd = d2(h, m.pos).sqrt();
            if dd <= radius.max(1.0) {
                if running {
                    if let Some(t) = on_home {
                        let mut w = wd!(c);
                        custom::fire_trig(m, t, c.rng, &mut w);
                    }
                }
                return false;
            }
            if !running && (c.tick + m.rid) % 40 != 0 {
                return false;
            }
            go(m, c, h, *speed);
            true
        }
        GoalKind::MoveTowardsHome { speed } => {
            let (Some(r), Some(h)) = (d.bpx.as_ref().and_then(|x| x.home), m.bpx.as_ref().unwrap().home) else { return false };
            if r <= 0.0 || d2(h, m.pos) <= r * r {
                return false;
            }
            go(m, c, h, *speed);
            true
        }
        GoalKind::MoveToBlock { blocks, range, speed, radius, on_reach, interval } => {
            let st = m.bpx.as_ref().unwrap();
            // goal_t: 次に探す時・goal_t2: 見つけた所（x,y,z を詰めたもの）
            let found = st.goal_t2[i];
            if found != 0 {
                let q = unpack(found);
                let tgt = [q[0] as f32 + 0.5, q[1] as f32, q[2] as f32 + 0.5];
                if d2(tgt, m.pos) <= (radius + 1.0).powi(2) {
                    m.bpx.as_mut().unwrap().goal_t2[i] = 0;
                    m.ai.goal = None;
                    if let Some(t) = on_reach {
                        let mut w = wd!(c);
                        custom::fire_trig(m, t, c.rng, &mut w);
                    }
                    return false;
                }
                go(m, c, tgt, *speed);
                return true;
            }
            if age < st.goal_t[i] {
                return false;
            }
            m.bpx.as_mut().unwrap().goal_t[i] = age + (*interval as u64).max(20);
            let p = [m.pos[0].floor() as i32, m.pos[1].floor() as i32, m.pos[2].floor() as i32];
            let r = (*range).min(8);
            // 近い所から（数を限る: 1 回 600 ブロックまで）
            let mut n = 0;
            for rr in 0..=r {
                for dx in -rr..=rr {
                    for dz in -rr..=rr {
                        if dx.abs() != rr && dz.abs() != rr {
                            continue;
                        }
                        for dy in -1..=1 {
                            n += 1;
                            if n > 600 {
                                return false;
                            }
                            let q = [p[0] + dx, p[1] + dy, p[2] + dz];
                            let h = c.t.block(c.sh, q);
                            if c.sh.blocks.by_hash(h).is_some_and(|b| blocks.iter().any(|x| *x == b.name)) {
                                m.bpx.as_mut().unwrap().goal_t2[i] = pack(q);
                                return true;
                            }
                        }
                    }
                }
            }
            false
        }
        GoalKind::EatBlock { pairs, on_eat, chance } => {
            if c.rng.f32() >= *chance {
                return false;
            }
            let p = [m.pos[0].floor() as i32, m.pos[1].floor() as i32, m.pos[2].floor() as i32];
            for q in [p, [p[0], p[1] - 1, p[2]]] {
                let h = c.t.block(c.sh, q);
                let Some(name) = c.sh.blocks.by_hash(h).map(|b| b.name.clone()) else { continue };
                if let Some((_, rep)) = pairs.iter().find(|x| x.0 == name) {
                    op(Op::SetBlock { at: q, name: rep.clone() });
                    if let Some(t) = on_eat {
                        let mut w = wd!(c);
                        custom::fire_trig(m, t, c.rng, &mut w);
                    }
                    return true;
                }
            }
            false
        }
        GoalKind::Summon { spells } => {
            let st = m.bpx.as_ref().unwrap();
            if age < st.goal_t[i] {
                return false;
            }
            let Some((_, feet, _, _)) = target_of(m, st, c) else { return false };
            let dd = d2(feet, m.pos).sqrt();
            for s in spells {
                if dd > s.range {
                    continue;
                }
                let mut w = wd!(c);
                if !custom::check(m, &s.filters, c.rng, &mut w) {
                    continue;
                }
                m.bpx.as_mut().unwrap().goal_t[i] = age + (s.cooldown * 20.0) as u64;
                op(Op::Spawn { from: m.rid, entity: s.entity.clone(), event: s.event.clone(), count: s.count.max(1), baby: false });
                return true;
            }
            false
        }
        GoalKind::RandomSit { chance, min, .. } => {
            let st = m.bpx.as_ref().unwrap();
            if st.sitting && age < st.goal_t[i] {
                m.ai.goal = None;
                return true;
            }
            if st.sitting {
                m.bpx.as_mut().unwrap().sitting = false;
                m.meta_dirty = true;
                return false;
            }
            if c.rng.f32() < chance / 400.0 {
                let st = m.bpx.as_mut().unwrap();
                st.sitting = true;
                st.goal_t[i] = age + (*min * 20.0) as u64;
                m.ai.goal = None;
                m.meta_dirty = true;
                return true;
            }
            false
        }
        // 拾いに行く（行き先は bp_gear.rs が 10 tick ごとに決める）
        GoalKind::Pickup { speed, .. } => match m.bpx.as_ref().and_then(|s| s.pickup_at) {
            Some(p) if d.speed > 0.0 => {
                go(m, c, p, *speed);
                true
            }
            _ => false,
        },
        GoalKind::Life(l) => {
            let Some(x) = d.bpx.as_deref() else { return false };
            life::step(m, c, x, l, i, running)
        }
        GoalKind::Move(k) => custom_move::run(m, c, k, i, running),
        GoalKind::Swell { .. }
        | GoalKind::StompEgg { .. }
        | GoalKind::Beg { .. }
        | GoalKind::FireAt { .. }
        | GoalKind::MoveAround { .. }
        | GoalKind::JumpAround { .. }
        | GoalKind::Roar { .. }
        | GoalKind::Shout { .. }
        | GoalKind::SonicBoom { .. }
        | GoalKind::Beam { .. }
        | GoalKind::Pounce { .. }
        | GoalKind::SitOnBlock { .. }
        | GoalKind::MergeStone
        | GoalKind::WakeFriends => fight::move_goal(m, c, g, i, running),
        GoalKind::ChargeHeld { .. } | GoalKind::SendEvent { .. } | GoalKind::Scared | GoalKind::MoveInOut { .. } => extra::move_goal(m, c, g, i, running),
        GoalKind::TakeBlock { .. } | GoalKind::OpenDoor { .. } | GoalKind::RestrictOpenDoor | GoalKind::RunCrazy { .. } => false,
        GoalKind::Kinetic { .. }
        | GoalKind::JumpToBlock { .. }
        | GoalKind::Hide { .. }
        | GoalKind::PetSleep { .. }
        | GoalKind::SearchDig(_)
        | GoalKind::HorseTrap { .. }
        | GoalKind::WitherRandom
        | GoalKind::Dragon(_) => extra2::move_goal(m, c, g, i, running),
        GoalKind::Riding | GoalKind::Float | GoalKind::Other(_) => false,
        GoalKind::NearestTarget { .. } | GoalKind::HurtBy { .. } | GoalKind::OwnerHurtBy | GoalKind::OwnerHurtTarget | GoalKind::Defend { .. } | GoalKind::WhenPushed { .. } => false,
        GoalKind::LookAtPlayer { .. } | GoalKind::LookAround { .. } | GoalKind::LookAtTarget | GoalKind::LookAtEntity { .. } | GoalKind::TimerFlag { .. } => false,
    }
}

fn pack(q: [i32; 3]) -> u64 {
    (((q[0] as i64 + (1 << 25)) as u64) << 38) | (((q[1] as i64 + 2048) as u64 & 0xfff) << 26) | ((q[2] as i64 + (1 << 25)) as u64 & 0x3ff_ffff)
}

fn unpack(v: u64) -> [i32; 3] {
    [((v >> 38) as i64 - (1 << 25)) as i32, (((v >> 26) & 0xfff) as i64 - 2048) as i32, ((v & 0x3ff_ffff) as i64 - (1 << 25)) as i32]
}

thread_local! {
    /// 恋をしている独自モブ（world_tick が作る）
    static LOVERS: RefCell<Vec<Id>> = const { RefCell::new(Vec::new()) };
}

// ---- 飛び道具 ----

fn projectile(m: &mut Mob, c: &mut Ctx, p: &crate::game::bp::entity::Projectile) {
    m.ai.goal = None;
    m.ai.path.clear();
    let st = m.bpx.as_ref().unwrap();
    // 速さは St.pvel（最初の tick は出した所が入れた m.vel）
    let mut v = st.pvel;
    if v == [0.0; 3] && !st.stuck {
        v = m.vel;
    }
    m.vel = [0.0; 3];
    if st.stuck || m.age > 1200 {
        if m.age > 1200 {
            op(Op::Despawn { rid: m.rid });
        }
        return;
    }
    let from = m.pos;
    let to = [from[0] + v[0], from[1] + v[1], from[2] + v[2]];
    let shooter = st.shot_by;
    // 当たる相手（線の近く 0.3 + 体の幅）
    let mut hit: Option<(Id, f32)> = None;
    let seg = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
    let len2 = seg.iter().map(|x| x * x).sum::<f32>().max(1e-6);
    let age = m.age;
    let me = m.rid;
    let mut check = |id: Id, pos: [f32; 3], w: f32, h: f32| {
        if Some(id) == shooter && age < 5 {
            return;
        }
        let c3 = [pos[0], pos[1] + h / 2.0, pos[2]];
        let t = (((c3[0] - from[0]) * seg[0] + (c3[1] - from[1]) * seg[1] + (c3[2] - from[2]) * seg[2]) / len2).clamp(0.0, 1.0);
        let q = [from[0] + seg[0] * t, from[1] + seg[1] * t, from[2] + seg[2] * t];
        let r = w / 2.0 + 0.3;
        if (q[0] - c3[0]).abs() <= r && (q[2] - c3[2]).abs() <= r && (q[1] - c3[1]).abs() <= h / 2.0 + 0.3 && hit.is_none_or(|x| t < x.1) {
            hit = Some((id, t));
        }
    };
    for pl in c.players.iter().filter(|q| q.dim == m.dim && q.targetable) {
        check(Id::P(pl.id), pl.feet, 0.6, 1.8);
    }
    SNAPS.with(|s| {
        for x in s.borrow().iter().filter(|x| x.dim == m.dim && x.id != Id::M(me) && x.targetable && x.def.is_some_and(|d| d.bpx.as_ref().is_none_or(|b| b.projectile.is_none()))) {
            check(x.id, x.pos, x.def.map(|d| d.width).unwrap_or(0.6), x.height);
        }
    });
    if let Some((id, _)) = hit {
        op(Op::ProjHit { proj: m.rid, target: Some(id), pos: to });
        m.bpx.as_mut().unwrap().pvel = [0.0; 3];
        return;
    }
    // ブロック
    let b = [to[0].floor() as i32, to[1].floor() as i32, to[2].floor() as i32];
    if c.t.clip(c.sh, b).iter().any(|bx| {
        let l = [to[0] - b[0] as f32, to[1] - b[1] as f32, to[2] - b[2] as f32];
        l[0] >= bx[0] && l[0] <= bx[3] && l[1] >= bx[1] && l[1] <= bx[4] && l[2] >= bx[2] && l[2] <= bx[5]
    }) {
        op(Op::ProjHit { proj: m.rid, target: None, pos: from });
        m.bpx.as_mut().unwrap().pvel = [0.0; 3];
        return;
    }
    m.pos = to;
    let water = c.t.is_water(c.sh, b);
    let k = if water { p.liquid_inertia } else { p.inertia };
    let nv = [v[0] * k, v[1] * k - p.gravity, v[2] * k];
    m.bpx.as_mut().unwrap().pvel = nv;
    // 向き（進む向き）
    let h = (nv[0] * nv[0] + nv[2] * nv[2]).sqrt();
    m.yaw = (-nv[0].atan2(nv[2])).to_degrees();
    m.pitch = (-nv[1].atan2(h)).to_degrees();
    m.head_yaw = m.yaw;
}

// ---- 世界とのやり取り（モブの tick の後ろ） ----

pub fn world_tick(m: &mut Mobs, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, players: &[PlayerView]) {
    let has_custom = crate::game::addon::get().is_some_and(|a| !a.entities.is_empty());
    if !has_custom {
        return;
    }
    // 写しを作り直す（独自モブがいなければ作らない）
    let any = m.list.values().any(|x| x.def().custom.is_some());
    SNAPS.with(|s| {
        let mut s = s.borrow_mut();
        s.clear();
        if any {
            s.extend(m.list.values().filter(|x| x.dead.is_none() && !x.boss && x.hang.is_none()).map(Snap::of_mob));
        }
    });
    // item_hopper: ホッパー付きトロッコと同じく上の入れ物・落ちている物を持ち物へ（hopcart.rs）
    if any {
        let hops: Vec<u64> = m
            .list
            .values()
            .filter(|x| x.dead.is_none() && x.def().custom.is_some() && x.def().bpx.as_deref().is_some_and(|b| b.parts.item_hopper.is_some()))
            .map(|x| x.rid)
            .collect();
        if !hops.is_empty() {
            super::hopcart::run(m, shared, ents, sessions, out, &hops);
        }
    }
    // is_collidable のモブの箱（physics.rs の SOLIDS。人の立ち方はクライアントが決めるので、ここはモブだけ）
    super::physics::SOLIDS.with(|s| {
        let mut s = s.borrow_mut();
        s.clear();
        if any {
            s.extend(
                m.list
                    .values()
                    .filter(|x| x.dead.is_none() && x.def().bpx.as_deref().is_some_and(|b| b.flags & crate::game::bp::entity::flag::COLLIDABLE != 0))
                    .map(|x| (x.dim, x.rid, super::physics::aabb(x.pos, x.size().0, x.size().1))),
            );
        }
    });
    LOVERS.with(|l| {
        let mut l = l.borrow_mut();
        l.clear();
        if any {
            l.extend(m.list.values().filter(|x| x.love > 0 && x.def().custom.is_some()).map(|x| Id::M(x.rid)));
        }
    });
    // コマンド（アニメーションから）を custom.rs の溜まりへ
    CMD_Q.with(|q| {
        for (who, line) in q.borrow_mut().drain(..) {
            custom::queue_cmd_pub(who, &line);
        }
    });
    // 自分以外への出来事
    let defer: Vec<(Id, String, Option<Id>)> = DEFER.with(|d| std::mem::take(&mut *d.borrow_mut()));
    for (to, ev, from) in defer {
        let Id::M(r) = to else { continue };
        let other = from.and_then(|f| match f {
            Id::M(fr) => m.list.get(&fr).map(Snap::of_mob),
            Id::P(p) => players.iter().find(|q| q.id == p).map(Snap::of_player),
        });
        if let Some(x) = m.list.get_mut(&r) {
            let mut w = Wd::sh(shared);
            w.players = players;
            w.other = other;
            custom::fire_w(x, &ev, rng, &mut w);
        }
    }
    let ops: Vec<Op> = OPS.with(|q| std::mem::take(&mut *q.borrow_mut()));
    for o in ops {
        do_op(m, shared, ents, sessions, out, rng, players, o);
    }
    life::world(m, shared, ents, sessions, out, rng, players);
    // ボスバー・area_attack・mob_effect（その部品を持つモブだけ）
    let special: Vec<u64> = m.list.values().filter(|x| x.dead.is_none() && x.def().bpx.as_ref().is_some_and(|b| b.boss.is_some() || b.area.is_some() || b.mob_effect.is_some())).map(|x| x.rid).collect();
    for rid in special {
        let Some(x) = m.list.get(&rid) else { continue };
        let b = x.def().bpx.as_deref().unwrap();
        let (pos, dim, age) = (x.pos, x.dim, x.age);
        let boss_on = b.boss.as_ref().is_some_and(|boss| players.iter().any(|p| p.dim == dim && d2(p.feet, pos) <= boss.range * boss.range) || x.bpx.as_ref().is_some_and(|s| !s.boss_seen.is_empty()));
        if let Some(boss) = b.boss.as_ref().filter(|_| boss_on) {
            let title = if boss.name.is_empty() { x.name.clone().unwrap_or_else(|| format!("entity.{}.name", x.def().id.trim_start_matches("minecraft:"))) } else { boss.name.clone() };
            let hp = (x.health / x.def().health).clamp(0.0, 1.0);
            let near: Vec<ConnId> = players.iter().filter(|p| p.dim == dim && d2(p.feet, pos) <= boss.range * boss.range).map(|p| p.id).collect();
            let st = m.list.get_mut(&rid).unwrap().bpx.get_or_insert_with(Default::default);
            for p in &near {
                if !st.boss_seen.contains(p) {
                    out.push(*p, boss_event(rid, 0, &title, hp));
                } else if (st.boss_hp - hp).abs() > 0.001 || age % 20 == 0 {
                    // 割合が変わったときと 1 秒ごとに、0（出す）を今の割合で送り直す（BDS と同じ）。ボスの姿より先に届くとバーが出ないため。
                    // 4（割合だけ）の短い形は使わない: 1.26.70 は全部の項目を読むので「Block」で切れる
                    out.push(*p, boss_event(rid, 0, &title, hp));
                    // 出ているバーの割合は 0 の送り直しでは変わらない。4 は全部の項目を書いた形で送る
                    out.push(*p, boss_event(rid, 4, &title, hp));
                }
            }
            for p in st.boss_seen.iter().filter(|p| !near.contains(p)) {
                out.push(*p, boss_event(rid, 2, &title, 0.0));
            }
            st.boss_seen = near;
            st.boss_hp = hp;
        }
        if let Some(a) = b.area.clone() {
            if age % 10 == 0 {
                area_attack(m, shared, sessions, out, rng, players, rid, &a);
            }
        }
        if let Some(e) = b.mob_effect.clone() {
            let st = m.list.get(&rid).and_then(|x| x.bpx.as_ref()).map(|s| s.area_at).unwrap_or(0);
            if age >= st && age % 10 == 0 {
                mob_effect(m, shared, sessions, rng, players, rid, &e);
            }
        }
    }
}

/// 消えたモブのボスバーを消す（mod.rs の remove からは呼ばれないので、world_tick で見る）
fn boss_event(uid: u64, ev: u8, title: &str, hp: f32) -> Vec<u8> {
    packet(74, |w| {
        w.vari64(uid as i64).u8(ev).string(title).string("").f32(hp).u8(5).u8(0);
    })
}

fn area_attack(m: &mut Mobs, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, players: &[PlayerView], rid: u64, a: &crate::game::bp::entity::AreaAttack) {
    let Some(x) = m.list.get(&rid) else { return };
    let (pos, dim, w0, h0) = (x.pos, x.dim, x.def().width, x.def().height);
    let r = w0 / 2.0 + a.range;
    let me_snap = Snap::of_mob(x);
    let _ = me_snap;
    // 人
    for p in players.iter().filter(|p| p.dim == dim && p.targetable) {
        if (p.feet[0] - pos[0]).abs() > r + 0.3 || (p.feet[2] - pos[2]).abs() > r + 0.3 || p.feet[1] > pos[1] + h0 || p.feet[1] + 1.8 < pos[1] {
            continue;
        }
        let ok = {
            let x = m.list.get_mut(&rid).unwrap();
            let mut w = Wd::sh(shared);
            w.players = players;
            w.other = Some(Snap::of_player(p));
            custom::check(x, &a.filters, rng, &mut w)
        };
        if ok {
            if let Some(s) = sessions.get_mut(&p.id) {
                let src = crate::game::survival::Source { key: "death.attack.mob", armour: true, resistance: true, fire: false, attacker: None };
                crate::game::survival::hurt(s, shared, a.dmg, src);
            }
        }
    }
    // モブ
    let near: Vec<u64> = m.list.values().filter(|t| t.rid != rid && t.dim == dim && t.dead.is_none() && (t.pos[0] - pos[0]).abs() <= r + t.def().width / 2.0 && (t.pos[2] - pos[2]).abs() <= r + t.def().width / 2.0 && (t.pos[1] - pos[1]).abs() < h0.max(1.0)).map(|t| t.rid).collect();
    for t in near {
        let other = m.list.get(&t).map(Snap::of_mob);
        let ok = {
            let x = m.list.get_mut(&rid).unwrap();
            let mut w = Wd::sh(shared);
            w.players = players;
            w.other = other;
            custom::check(x, &a.filters, rng, &mut w)
        };
        if ok {
            if let Some(tm) = m.list.get_mut(&t) {
                tm.hurt(a.dmg, &Hit { player: None, fire: false, from: Some(pos), kb: 0.0, cause: "contact" }, out);
            }
        }
    }
}

fn mob_effect(m: &mut Mobs, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, rng: &mut Rng, players: &[PlayerView], rid: u64, e: &crate::game::bp::entity::MobEffect) {
    let Some(id) = crate::game::effects::id_of(&e.effect) else { return };
    let Some(x) = m.list.get(&rid) else { return };
    let (pos, dim) = (x.pos, x.dim);
    let r = e.range + x.def().width / 2.0;
    let mut hit = false;
    for p in players.iter().filter(|p| p.dim == dim && p.targetable && d2(p.feet, pos) <= (r + 0.5).powi(2)) {
        let ok = {
            let x = m.list.get_mut(&rid).unwrap();
            let mut w = Wd::sh(shared);
            w.players = players;
            w.other = Some(Snap::of_player(p));
            custom::check(x, &e.filters, rng, &mut w)
        };
        if ok {
            if let Some(s) = sessions.get_mut(&p.id) {
                s.add_effect(id, 0, e.time as i32, true);
                hit = true;
            }
        }
    }
    if hit {
        if let Some(x) = m.list.get_mut(&rid) {
            let age = x.age;
            x.bpx.get_or_insert_with(Default::default).area_at = age + e.cooldown as u64;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn do_op(m: &mut Mobs, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, players: &[PlayerView], o: Op) {
    match o {
        Op::Spawn { from, entity, event, count, baby } => {
            let Some(src) = m.list.get(&from) else { return };
            let (pos, yaw, dim) = (src.pos, src.yaw, src.dim);
            let (ride, entity) = match entity.strip_prefix("@ride:") {
                Some(e) => (true, e.to_string()),
                None => (false, entity),
            };
            let Some(def) = tables().find(&entity) else {
                if dbg() {
                    eprintln!("独自モブ: 出せない種類 {entity}");
                }
                return;
            };
            let _dim = crate::game::dim::enter(dim);
            for _ in 0..count.min(32) {
                let at = if ride || count == 1 { pos } else { [pos[0] + rng.f32() * 2.0 - 1.0, pos[1], pos[2] + rng.f32() * 2.0 - 1.0] };
                let ev = event.as_deref().unwrap_or("minecraft:entity_spawned");
                let r = m.spawn_ex(shared, def, at, yaw, false, Some(ev));
                if let Some(x) = m.list.get_mut(&r) {
                    if baby {
                        x.parent = Some(from);
                    }
                }
                if ride {
                    // 出したモブを乗せる（ride.rs の mob_riders が絵を送る）
                    if let Some(x) = m.list.get_mut(&r) {
                        x.mount = Some(from);
                    }
                }
            }
        }
        Op::Drop { from, item } => {
            let Some(src) = m.list.get(&from) else { return };
            let pos = src.center();
            let Some(info) = shared.tables.by_name(&item) else { return };
            let st = Stack { id: info.id, meta: 0, count: 1, block_rid: 0, nbt: None, stack_id: 0 };
            ents.spawn_item(shared, sessions, out, st, pos, [0.0, 0.2, 0.0], 10);
        }
        Op::DropStack { from, stack } => {
            let Some(src) = m.list.get(&from) else { return };
            let pos = src.center();
            // 手の物が見た目から消えたことを見ている人へ
            send_to(out, &src.viewers, &crate::game::inventory::mob_equipment(from, &src.equipment, 0, 0, &shared.tables));
            ents.spawn_item(shared, sessions, out, stack, pos, [0.0, 0.2, 0.0], 10);
        }
        Op::Loot { from, table, at } => {
            let Some(src) = m.list.get(&from) else { return };
            let _dim = crate::game::dim::enter(src.dim);
            let ctx = defs::LootCtx { killed_by_player: false, looting: 0, on_fire: false, color: 0, difficulty: shared.body.difficulty(), luck: 0 };
            for st in tables().roll(&table, &ctx, &shared.tables, rng) {
                ents.spawn_item(shared, sessions, out, st, at, [0.0, 0.2, 0.0], 10);
            }
        }
        Op::Trap { rid } => {
            let Some(src) = m.list.get(&rid) else { return };
            let (pos, yaw, dim, def) = (src.pos, src.yaw, src.dim, src.def);
            let _dim = crate::game::dim::enter(dim);
            super::lightning::strike(m, shared, sessions, out, pos, None);
            let Some(skel) = tables().find("minecraft:skeleton") else { return };
            let mut horses = vec![rid];
            for _ in 0..3 {
                let at = [pos[0] + rng.f32() * 4.0 - 2.0, pos[1], pos[2] + rng.f32() * 4.0 - 2.0];
                horses.push(m.spawn_ex(shared, def, at, yaw, false, Some("minecraft:spring_trap")));
            }
            for h in horses {
                let Some(hp) = m.list.get(&h).map(|x| x.pos) else { continue };
                let r = m.spawn_ex(shared, skel, hp, yaw, false, Some("minecraft:entity_spawned"));
                if let Some(x) = m.list.get_mut(&r) {
                    x.mount = Some(h);
                }
            }
            if let Some(x) = m.list.get_mut(&rid) {
                let mut w = custom::Wd::sh(shared);
                custom::fire_w(x, "minecraft:spring_trap", rng, &mut w);
            }
        }
        Op::HomeEvent { rid, event } => {
            let Some(src) = m.list.get(&rid) else { return };
            let Some(h) = src.bpx.as_ref().and_then(|s| s.home) else { return };
            let dim = src.dim;
            let _dim = crate::game::dim::enter(dim);
            let at = [h[0].floor() as i32, h[1].floor() as i32, h[2].floor() as i32];
            let Some(w) = shared.world() else { return };
            let b = w.block_at(at, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
            let name = shared.blocks.by_hash(b).map(|x| x.name.as_str()).unwrap_or("");
            // 家のブロックが行動パックの独自ブロックなら、その出来事（ScriptAPI の custom_components は別の人）。
            // クリーキングの心臓が受けたときの音・粒は BDS で確かめていないので出さない（BDS の中の決まった動き）
            let _ = (b, &event);
            if dbg() {
                eprintln!("独自モブ: {rid} の家のブロック {name} {at:?} に {event}");
            }
        }
        Op::Transform { rid } => {
            let Some(x) = m.list.get(&rid) else { return };
            let Some(t) = x.def().bpx.as_ref().and_then(|b| b.transform.clone()) else { return };
            let Some(def) = tables().find(&t.into) else { return };
            let (pos, yaw, dim, name, owner, health_frac, equipment) = (x.pos, x.yaw, x.dim, x.name.clone(), x.owner, x.health / x.def().health, x.equipment.clone());
            let _dim = crate::game::dim::enter(dim);
            m.remove(shared, rid, out);
            let ev = t.event.as_deref().unwrap_or("minecraft:entity_spawned");
            let r = m.spawn_ex(shared, def, pos, yaw, true, Some(ev));
            if let Some(n) = m.list.get_mut(&r) {
                n.name = name;
                if t.keep_owner {
                    n.owner = owner;
                }
                if !t.drop_equipment && equipment.is_some() {
                    n.equipment = equipment;
                }
                n.health = (n.def().health * health_frac).max(1.0);
                n.meta_dirty = true;
            }
        }
        Op::HitMob { by, target, dmg } => {
            let Some(b) = m.list.get(&by) else { return };
            let (pos, viewers, eff) = (b.pos, b.viewers.clone(), b.def().bpx.as_ref().and_then(|x| x.attack_effect.clone()));
            send_to(out, &viewers, &pk::animate(1, by, 0.0));
            if let Some(t) = m.list.get_mut(&target) {
                let h = Hit { player: None, fire: false, from: Some(pos), kb: 0.0, cause: "entity_attack" };
                if t.hurt(dmg, &h, out) > 0.0 {
                    let age = t.age;
                    if t.def().custom.is_some() {
                        let st = t.bpx.get_or_insert_with(Default::default);
                        st.hurt_by = Some((Id::M(by), age));
                    }
                    if let Some((e, secs)) = eff {
                        if let Some(id) = crate::game::effects::id_of(&e) {
                            t.effects.add(crate::game::effects::Effect { id, amplifier: 0, ticks: (secs * 20.0) as i32, age: 0, particles: true, ambient: false });
                        }
                    }
                    if t.health <= 0.0 {
                        let rid = t.rid;
                        let snap = Snap::of_mob(t);
                        kill(m, shared, ents, sessions, out, rng, rid);
                        celebrate(m, shared, rng, by, snap);
                    }
                }
            }
        }
        Op::EffectP { player, effect, secs } => {
            if let (Some(id), Some(s)) = (crate::game::effects::id_of(&effect), sessions.get_mut(&player)) {
                s.add_effect(id, 0, (secs * 20.0) as i32, true);
            }
        }
        Op::Shoot { by, def, to, power } => {
            let Some(b) = m.list.get(&by) else { return };
            let (eye, yaw, dim) = (b.eye(), b.yaw, b.dim);
            let Some(idx) = tables().find(&def) else { return };
            let _dim = crate::game::dim::enter(dim);
            let r = m.spawn_ex(shared, idx, eye, yaw, false, Some("minecraft:entity_spawned"));
            let Some(p) = m.list.get_mut(&r) else { return };
            let pd = p.def().bpx.as_ref().and_then(|x| x.projectile.as_ref().map(|q| (q.power, q.gravity))).unwrap_or((1.3, 0.05));
            let speed = if power > 0.0 { power } else { pd.0 };
            let (dx, dz) = (to[0] - eye[0], to[2] - eye[2]);
            let horiz = (dx * dx + dz * dz).sqrt();
            // 落ちる分だけ上を狙う（重さ 0.05 の矢で 0.2/ブロック。重さが無ければまっすぐ）
            let dy = to[1] - eye[1] + horiz * horiz * pd.1 / (2.0 * speed * speed).max(0.01);
            let l = (dx * dx + dy * dy + dz * dz).sqrt().max(1e-3);
            p.pos = [eye[0] + dx / l * 0.5, eye[1], eye[2] + dz / l * 0.5];
            let st = p.bpx.get_or_insert_with(Default::default);
            st.pvel = [dx / l * speed, dy / l * speed, dz / l * speed];
            st.shot_by = Some(Id::M(by));
            p.meta_dirty = true;
        }
        Op::ProjHit { proj, target, pos } => {
            let Some(p) = m.list.get(&proj) else { return };
            let Some(pd) = p.def().bpx.as_ref().and_then(|x| x.projectile.clone()) else { return };
            let shooter = p.bpx.as_ref().and_then(|s| s.shot_by);
            let vel = p.vel;
            match target {
                Some(Id::P(pl)) => {
                    if let Some(s) = sessions.get_mut(&pl) {
                        if pd.damage > 0.0 {
                            let src = crate::game::survival::Source { key: "death.attack.arrow", armour: true, resistance: true, fire: false, attacker: None };
                            crate::game::survival::hurt(s, shared, pd.damage, src);
                        }
                        if pd.catch_fire {
                            crate::game::survival::set_on_fire(s, 100);
                        }
                        if let Some((e, dur, amp)) = &pd.mob_effect {
                            if let Some(id) = crate::game::effects::id_of(e) {
                                s.add_effect(id, *amp as i32, *dur as i32, true);
                            }
                        }
                    }
                }
                Some(Id::M(r)) => {
                    if let Some(t) = m.list.get_mut(&r) {
                        let h = Hit { player: None, fire: pd.catch_fire, from: Some([pos[0] - vel[0], pos[1], pos[2] - vel[2]]), kb: if pd.knockback { 0.0 } else { -0.4 }, cause: "projectile" };
                        if pd.damage > 0.0 && t.hurt(pd.damage, &h, out) > 0.0 {
                            let age = t.age;
                            if let (Some(sh), true) = (shooter, t.def().custom.is_some()) {
                                t.bpx.get_or_insert_with(Default::default).hurt_by = Some((sh, age));
                            }
                            if t.health <= 0.0 {
                                kill(m, shared, ents, sessions, out, rng, r);
                            }
                        }
                        if let Some(t) = m.list.get_mut(&r) {
                            if pd.catch_fire {
                                t.fire_ticks = t.fire_ticks.max(100);
                            }
                        }
                    }
                }
                None => {}
            }
            // 出来事（definition_event）
            if let Some(ev) = &pd.hit_event {
                if let Some(p) = m.list.get_mut(&proj) {
                    let mut w = Wd::sh(shared);
                    w.players = players;
                    custom::fire_w(p, ev, rng, &mut w);
                }
            }
            if let Some((def, chance)) = &pd.spawn_chance {
                if rng.f32() < *chance {
                    if let Some(idx) = tables().find(def) {
                        m.spawn_ex(shared, idx, pos, 0.0, false, Some("minecraft:entity_born"));
                    }
                }
            }
            if let Some(power) = pd.explode {
                let grief = shared.body.gamerules.bool("mobgriefing");
                m.remove(shared, proj, out);
                explode(m, shared, ents, sessions, out, rng, pos, power, grief, shared.body.difficulty(), Some(proj));
                return;
            }
            if target.is_some() || pd.remove_on_hit || !pd.stick {
                m.remove(shared, proj, out);
            } else if let Some(p) = m.list.get_mut(&proj) {
                p.bpx.get_or_insert_with(Default::default).stuck = true;
                p.pos = pos;
                p.vel = [0.0; 3];
            }
        }
        Op::Hurt { rid, dmg, cause } => {
            if let Some(t) = m.list.get_mut(&rid) {
                t.hurt(dmg, &Hit { player: None, fire: cause == "fire" || cause == "lava", from: None, kb: 0.0, cause }, out);
                if t.health <= 0.0 && t.dead.is_none() {
                    kill(m, shared, ents, sessions, out, rng, rid);
                }
            }
        }
        Op::Despawn { rid } => {
            if let Some(x) = m.list.get(&rid) {
                let dim = x.dim;
                let _dim = crate::game::dim::enter(dim);
                let seen = x.bpx.as_ref().map(|s| s.boss_seen.clone()).unwrap_or_default();
                for p in seen {
                    out.push(p, boss_event(rid, 2, "", 0.0));
                }
                m.remove(shared, rid, out);
            }
        }
        Op::Alert { from, target, range } => {
            let Some(src) = m.list.get(&from) else { return };
            let (pos, id, dim) = (src.pos, src.def().id.clone(), src.dim);
            let near: Vec<u64> = m.list.values().filter(|x| x.rid != from && x.dim == dim && x.def().id == id && d2(x.pos, pos) <= range * range).map(|x| x.rid).collect();
            for r in near {
                if let Some(x) = m.list.get_mut(&r) {
                    let age = x.age;
                    let angry = x.def().bpx.as_ref().and_then(|b| b.angry.as_ref()).map(|a| a.duration);
                    let st = x.bpx.get_or_insert_with(Default::default);
                    st.hurt_by = Some((target, age));
                    if let Some(du) = angry {
                        st.angry_until = age + (du * 20.0) as u64;
                    }
                    let mut s2 = x.bpx.take().unwrap();
                    set_target(x, &mut s2, Some(target));
                    x.bpx = Some(s2);
                    let mut w = Wd::sh(shared);
                    w.players = players;
                    custom::fire_on(x, On::FriendlyAnger, rng, &mut w);
                }
            }
        }
        Op::Breed { a, b } => {
            let (Some(ma), Some(_mb)) = (m.list.get(&a), m.list.get(&b)) else { return };
            let Some(br) = ma.def().bpx.as_ref().and_then(|x| x.breedable.clone()) else { return };
            let (pos, yaw, dim) = (ma.pos, ma.yaw, ma.dim);
            let id = ma.def().id.clone();
            let (baby, ev) = br.with.iter().find(|w| w.0 == id || w.0.is_empty()).map(|w| (if w.1.is_empty() { id.clone() } else { w.1.clone() }, w.2.clone())).unwrap_or((id.clone(), None));
            let Some(def) = tables().find(&baby) else { return };
            let _dim = crate::game::dim::enter(dim);
            let r = crate::script::events::born_scope(|| m.spawn_ex(shared, def, pos, yaw, false, Some(ev.as_deref().unwrap_or("minecraft:entity_born"))));
            if let Some(x) = m.list.get_mut(&r) {
                x.parent = Some(a);
                x.persistent = true;
            }
            for p in [a, b] {
                if let Some(x) = m.list.get_mut(&p) {
                    x.love = 0;
                    x.breed_cd = super::life::BREED_COOLDOWN;
                    x.meta_dirty = true;
                }
            }
            // 経験値（on_bred）
            let _ = ents;
        }
        Op::SetBlock { at, name } => {
            if !shared.body.gamerules.bool("mobgriefing") {
                return;
            }
            let (Some(w), Some(b)) = (shared.world(), shared.blocks.default_of(&name).map(|b| b.network_hash)) else { return };
            // karo.blockChange（Mob。アドオンのモブの eat_block。どのモブかは Op に無いので source なし）
            if crate::script::kevents_blocks::guard(shared, crate::game::dim::current(), at, b, crate::script::kevents_blocks::MOB, &|| serde_json::Value::Null, || w.set_block(at, b, &shared.blocks, shared.air, shared.fallback_block)) == Some(true) {
                out.broadcast(sessions, &pk::update_block(at, b), None);
            }
        }
        Op::Push { mob, players, mobs, dmg, h, v } => {
            let Some(mb) = m.list.get(&mob) else { return };
            let (from, name) = (mb.pos, super::newmob::entity_name(&mb.def().id));
            for (id, hurt) in players {
                let Some(s) = sessions.get_mut(&id) else { continue };
                if hurt {
                    let src = crate::game::survival::Source { key: "death.attack.mob", armour: true, resistance: true, fire: false, attacker: Some(name.clone()) };
                    crate::game::survival::hurt(s, shared, dmg, src);
                }
                let (dx, dz) = (s.position[0] - from[0], s.position[2] - from[2]);
                let l = (dx * dx + dz * dz).sqrt().max(1e-3);
                // knockback_roar の強さ → 速さ（横 ×0.5・上 ×0.1。BDS で測っていない見込みの値）
                let p = pk::set_actor_motion(s.runtime_id, [dx / l * h * 0.5, v * 0.1, dz / l * h * 0.5], s.client_tick);
                out.broadcast(sessions, &p, None);
            }
            for (r, hurt) in mobs {
                let Some(x) = m.list.get_mut(&r) else { continue };
                let (dx, dz) = (x.pos[0] - from[0], x.pos[2] - from[2]);
                let l = (dx * dx + dz * dz).sqrt().max(1e-3);
                if hurt {
                    x.hurt(dmg, &Hit { player: None, fire: false, from: Some(from), kb: 0.0, cause: "entity_attack" }, out);
                }
                x.vel = [dx / l * h * 0.5, v * 0.1, dz / l * h * 0.5];
            }
        }
        Op::SetHash { at, hash, force, fx } => {
            if !force && !shared.body.gamerules.bool("mobgriefing") {
                return;
            }
            let Some(w) = shared.world() else { return };
            if w.set_block(at, hash, &shared.blocks, shared.air, shared.fallback_block) {
                out.broadcast(sessions, &pk::update_block(at, hash), None);
                if let Some(old) = fx {
                    out.broadcast(sessions, &pk::level_event(2001, [at[0] as f32 + 0.5, at[1] as f32 + 0.5, at[2] as f32 + 0.5], old as i32), None);
                }
            }
        }
        Op::Explode { rid } => {
            let Some(x) = m.list.get(&rid) else { return };
            let (power, _, grief) = x.def().explode.unwrap_or((3.0, 1.5, true));
            let (c, from, dim) = (x.pos, super::blast_from(x), x.dim);
            let _dim = crate::game::dim::enter(dim);
            m.boom_from = Some((from, true));
            m.remove(shared, rid, out);
            explode(m, shared, ents, sessions, out, rng, c, power, grief && shared.body.gamerules.bool("mobgriefing"), shared.body.difficulty(), Some(rid));
        }
    }
}

/// モブを倒す（傷で体力が 0 になったとき。ドロップ・経験値はふつうの死に方と同じ）
/// celebrate_hunt: 倒した相手が celebration_targets に合えば祝い始める（broadcast なら半径の中の同じ種類も）
fn celebrate(m: &mut Mobs, shared: &Shared, rng: &mut Rng, by: u64, victim: Snap) {
    let Some(b) = m.list.get_mut(&by) else { return };
    let Some(cel) = b.def().bpx.as_ref().and_then(|x| x.celebrate.clone()) else { return };
    let mut w = Wd::sh(shared);
    w.other = Some(victim);
    if !custom::check(b, &cel.targets, rng, &mut w) {
        return;
    }
    let (pos, id, dim) = (b.pos, b.def().id.clone(), b.dim);
    let until = |x: &Mob| x.age + (cel.duration * 20.0) as u64;
    let mut who = vec![by];
    if cel.broadcast {
        let r2 = cel.radius * cel.radius;
        who.extend(m.list.values().filter(|x| x.rid != by && x.dead.is_none() && x.dim == dim && x.def().id == id && custom::d2(x.pos, pos) <= r2).map(|x| x.rid));
    }
    for r in who {
        if let Some(x) = m.list.get_mut(&r) {
            let u = until(x);
            let st = x.bpx.get_or_insert_with(Default::default);
            st.celebrate_until = u;
            st.celebrate_sound_at = 0;
        }
    }
}

fn kill(m: &mut Mobs, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, rid: u64) {
    let Some(x) = m.list.get_mut(&rid) else { return };
    if x.dead.is_some() {
        return;
    }
    on_death(x, shared, ents, sessions, out, rng);
}

/// on_death の出来事（mod.rs の死ぬ所から）
pub fn died(x: &mut Mob, shared: &Shared, rng: &mut Rng) {
    if x.def().custom.is_none() {
        return;
    }
    let mut w = Wd::sh(shared);
    custom::fire_on(x, On::Death, rng, &mut w);
    let seen = x.bpx.as_ref().map(|s| s.boss_seen.clone()).unwrap_or_default();
    let _ = seen;
}

/// 消える前にボスバーを消す（mod.rs の死ぬ所から）
pub fn hide_boss(x: &mut Mob, out: &mut Outbox) {
    if let Some(st) = x.bpx.as_mut() {
        for p in std::mem::take(&mut st.boss_seen) {
            out.push(p, boss_event(x.rid, 2, "", 0.0));
        }
    }
}

// ---- 触る ----

/// プレイヤーが独自モブに触った（player_interact から）。扱ったら true
pub fn interact(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, target: u64, out: &mut Outbox, rng: &mut Rng) -> bool {
    let Some(x) = ents.mobs.list.get(&target) else { return false };
    let Some(bx) = x.def().bpx.as_deref() else { return false };
    let Some(s) = sessions.get(&id) else { return false };
    let held = s.inv.held().cloned();
    let held_name = held.as_ref().map(|h| shared.tables.name(h.id).to_string()).unwrap_or_default();
    let creative = s.game_mode == 1;
    let pv = PlayerView { id, rid: s.runtime_id, feet: [s.position[0], s.position[1] - 1.62, s.position[2]], eye: s.position, yaw: s.yaw, pitch: s.pitch, targetable: true, view_blocks: 0.0, pumpkin: false, dim: s.dim, held: held_name.clone(), sleeping: s.body.sleeping, invisible: false, armor: 0, half: 0.3, tall: s.body.height(), gold: false, guarded: false, trading: None, sneaking: false, skull: 0 };
    // minecraft:npc: /dialogue change で場面が決まっていれば開く。
    // クリエイティブの人には開かない（BDS はクリエイティブで触っても NpcDialogue を送らなかった。クライアントが NPC の編集画面を出す）
    if bx.npc == Some(true) && creative {
        return true;
    }
    if bx.npc == Some(true) {
        if let Some(p) = crate::game::cmd_dialogue::scene_of(target).and_then(|t| crate::game::cmd_dialogue::open_packets(target, s.runtime_id, &t)) {
            for b in p {
                out.push(id, b);
            }
            return true;
        }
    }
    // not_pickable_from_inside: 体の中にいる人からは触れない（目が体の箱の中）
    if bx.parts.not_pickable_inside.is_some() {
        let (hw, h) = (x.size().0 * 0.5, x.size().1);
        let e = s.position;
        if (e[0] - x.pos[0]).abs() < hw && (e[2] - x.pos[2]).abs() < hw && e[1] >= x.pos[1] && e[1] < x.pos[1] + h {
            return true;
        }
    }
    let mut used = false;
    let mut consume = false;
    // spawn_egg_interaction: 同じ種類のスポーンエッグを使うと子供が出る（BDS・Java と同じ。消費はサバイバルだけ）
    if bx.parts.spawn_egg.is_some() && held_name == format!("{}_spawn_egg", x.def().id) {
        op(Op::Spawn { from: target, entity: x.def().id.clone(), event: None, count: 1, baby: true });
        used = true;
        consume = !creative;
    }
    let x = ents.mobs.list.get_mut(&target).unwrap();
    let age = x.age;
    // interact（filters の通った最初のもの）
    if let Some(list) = &bx.interacts {
        if x.bpx.as_ref().is_none_or(|s| s.interact_at <= age) {
            for it in list {
                let Some(t) = &it.on else { continue };
                let mut w = Wd::sh(shared);
                w.other = Some(Snap::of_player(&pv));
                if !custom::check(x, &t.filters, rng, &mut w) {
                    continue;
                }
                custom::fire_trig(x, &Trig { filters: F::True, ..t.clone() }, rng, &mut w);
                x.bpx.get_or_insert_with(Default::default).interact_at = age + it.cooldown as u64;
                // admire・barter: 手の物を 1 つ渡す
                if it.give {
                    if let Some(h) = held.as_ref() {
                        life::give(x, h, out, &shared.tables);
                    }
                }
                if it.use_item && !creative {
                    consume = true;
                }
                // equip_item_slot: equippable のその場所へ手の物を 1 つ着ける（鞍は Saddled の印、ほかは体の物 decor）
                if let (Some(n), Some(h)) = (it.equip, held.as_ref()) {
                    if let Some(sl) = bx.equippable.as_ref().and_then(|v| v.iter().find(|s| s.slot == n)) {
                        let saddle = held_name == "minecraft:saddle";
                        let empty = if saddle { !x.saddled } else { x.decor.is_none() };
                        if empty && sl.accepted.iter().any(|a| *a == held_name) {
                            if saddle {
                                x.saddled = true;
                                x.meta_dirty = true;
                            } else {
                                let mut one = h.clone();
                                one.count = 1;
                                one.stack_id = 0;
                                x.decor = Some(one);
                                send_to(out, &x.viewers, &super::ride::body_packet(x, &shared.tables));
                            }
                            x.persistent = true;
                            consume = !creative;
                            send_to(out, &x.viewers, &super::said(x, "armor.equip_generic", x.center()));
                            if let Some(tr) = &sl.on_equip {
                                custom::fire_trig(x, tr, rng, &mut w);
                            }
                        }
                    }
                }
                if let Some(table) = &it.spawn_items {
                    let ctx = defs::LootCtx { killed_by_player: false, looting: 0, on_fire: false, color: 0, difficulty: shared.body.difficulty(), luck: 0 };
                    let pos = x.center();
                    for st in tables().roll(table, &ctx, &shared.tables, rng) {
                        ents.spawn_item(shared, sessions, out, st, pos, [0.0, 0.2, 0.0], 10);
                    }
                }
                let x = ents.mobs.list.get_mut(&target).unwrap();
                if it.swing {
                    out.push(id, pk::animate(1, pv.rid, 0.0));
                }
                let _ = x;
                used = true;
                break;
            }
        }
    }
    let x = ents.mobs.list.get_mut(&target).unwrap();
    // trusting: trust_items を渡すと probability で信じる（trust_event・ハート、だめなら煙）
    if !used {
        if let Some((prob, items, ev)) = &bx.trusting {
            let me = pv.rid as i64;
            if items.iter().any(|i| *i == held_name) && !x.bpx.as_ref().is_some_and(|s| s.trusted.contains(&me)) {
                consume = !creative;
                used = true;
                if rng.f32() < *prob {
                    x.bpx.get_or_insert_with(Default::default).trusted.push(me);
                    x.persistent = true;
                    send_to(out, &x.viewers, &pk::actor_event(target, 7, 0));
                    if let Some(t) = ev {
                        let mut w = Wd::sh(shared);
                        w.other = Some(Snap::of_player(&pv));
                        custom::fire_trig(x, t, rng, &mut w);
                    }
                } else {
                    send_to(out, &x.viewers, &pk::actor_event(target, 6, 0));
                }
            }
        }
    }
    // giveable: 物を渡すと on_give（cooldown の間は受け取らない）
    if !used {
        if let Some(gs) = &bx.giveable {
            if x.bpx.as_ref().is_none_or(|s| age >= s.give_at) {
                if let Some((_, cd, on)) = gs.iter().find(|g| g.0.iter().any(|i| *i == held_name)) {
                    x.bpx.get_or_insert_with(Default::default).give_at = age + *cd as u64;
                    consume = !creative;
                    used = true;
                    if let Some(t) = on {
                        let mut w = Wd::sh(shared);
                        w.other = Some(Snap::of_player(&pv));
                        custom::fire_trig(x, t, rng, &mut w);
                    }
                }
            }
        }
    }
    // bribeable: 物を受け取って覚える（BDS はイルカが宝へ案内する前に使う。案内の振る舞いは無いので受け取るだけ。ハートは推測）
    if !used {
        if let Some((items, cd)) = &bx.bribe {
            if items.iter().any(|i| *i == held_name) && x.bpx.as_ref().is_none_or(|s| age >= s.give_at) {
                let st = x.bpx.get_or_insert_with(Default::default);
                st.give_at = age + *cd as u64;
                st.bribed_at = age.max(1);
                consume = !creative;
                used = true;
                send_to(out, &x.viewers, &pk::actor_event(target, 7, 0));
            }
        }
    }
    // なつかせる（tameable）
    if !used && !x.tamed {
        if let Some(t) = &bx.tameable {
            if t.items.iter().any(|i| *i == held_name) || (t.items.is_empty() && held_name.is_empty()) {
                if !creative && !t.items.is_empty() {
                    consume = true;
                }
                if rng.f32() < t.chance {
                    x.owner = Some(pv.rid as i64);
                    x.persistent = true;
                    send_to(out, &x.viewers, &pk::actor_event(target, 7, 0)); // ハート
                    if let Some(tr) = &t.on_tame {
                        let mut w = Wd::sh(shared);
                        w.other = Some(Snap::of_player(&pv));
                        custom::fire_trig(x, tr, rng, &mut w);
                    }
                } else {
                    send_to(out, &x.viewers, &pk::actor_event(target, 6, 0)); // 煙
                }
                used = true;
            }
        }
    }
    // 治す（healable）
    if !used {
        if let Some(h) = &bx.healable {
            if let Some((_, amt)) = h.items.iter().find(|i| i.0 == held_name) {
                if x.health < x.def().health {
                    x.health = (x.health + amt).min(x.def().health);
                    consume = !creative;
                    used = true;
                }
            }
        }
    }
    // 子供に食べさせる（ageable の feed_items）
    if !used && x.is_baby() {
        if let Some(a) = &bx.ageable {
            if let Some((_, g)) = a.feed.iter().find(|f| f.0 == held_name) {
                let st = x.bpx.get_or_insert_with(Default::default);
                st.grow_left = (st.grow_left as f32 * (1.0 - g)).max(1.0) as i32;
                consume = !creative;
                used = true;
                send_to(out, &x.viewers, &pk::actor_event(target, 57, 0));
            }
        }
    }
    // 恋（breedable）
    if !used && !x.is_baby() && x.love <= 0 && x.breed_cd <= 0 {
        if let Some(b) = &bx.breedable {
            if b.items.iter().any(|i| *i == held_name) && (!b.require_tame || x.tamed) {
                let mut w = Wd::sh(shared);
                w.other = Some(Snap::of_player(&pv));
                if custom::check(x, &b.love_filters, rng, &mut w) {
                    x.love = 600;
                    x.love_cause = Some(id);
                    x.meta_dirty = true;
                    consume = !creative;
                    used = true;
                }
            }
        }
    }
    // 座る（sittable。飼い主が手ぶらで触る。座ったら sit_event・立ったら stand_event）
    if !used && x.tamed && x.owner == Some(pv.rid as i64) && held_name.is_empty() && (bx.parts.sittable.is_some() || bx.goals.iter().any(|g| matches!(g.kind, GoalKind::StaySitting))) {
        let st = x.bpx.get_or_insert_with(Default::default);
        st.sitting = !st.sitting;
        let now_sit = st.sitting;
        let mut rng2 = Rng::new();
        custom::refresh(x, &mut rng2);
        if let Some((sit, stand)) = &bx.parts.sittable {
            if let Some(t) = if now_sit { sit } else { stand } {
                let mut w = Wd::sh(shared);
                w.other = Some(Snap::of_player(&pv));
                custom::fire_trig(x, t, &mut rng2, &mut w);
            }
        }
        used = true;
    }
    if consume {
        super::life::use_held(sessions, shared, id, None, out);
    }
    if used {
        if let Some(x) = ents.mobs.list.get_mut(&target) {
            x.meta_dirty = true;
        }
    }
    used && bx.flags & flag::NAMEABLE == 0 || used
}

/// 人が行動パックの飛び道具を投げる・撃つ（throwable・shooter。survival.rs が Event::BpShoot で呼ぶ）。
/// 速さは飛び道具の power × mult、向きは見ている方
pub fn player_launch(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, def: &str, mult: f32, out: &mut Outbox) {
    let _ = out;
    let Some(s) = sessions.get(&id) else { return };
    let (yaw, pitch) = (s.yaw.to_radians(), s.pitch.to_radians());
    let dir = [-yaw.sin() * pitch.cos(), -pitch.sin(), yaw.cos() * pitch.cos()];
    let eye = crate::game::survival::eye_pos(s, shared);
    let from = [eye[0] + dir[0] * 0.5, eye[1] - 0.1 + dir[1] * 0.5, eye[2] + dir[2] * 0.5];
    let (dim, syaw) = (s.dim, s.yaw);
    let Some(idx) = tables().find(def) else { return };
    let _d = crate::game::dim::enter(dim);
    let r = ents.mobs.spawn_ex(shared, idx, from, syaw, false, Some("minecraft:entity_spawned"));
    let Some(p) = ents.mobs.list.get_mut(&r) else { return };
    let speed = p.def().bpx.as_ref().and_then(|x| x.projectile.as_ref().map(|q| q.power)).unwrap_or(1.5) * mult.max(0.05);
    let st = p.bpx.get_or_insert_with(Default::default);
    st.pvel = dir.map(|x| x * speed);
    st.shot_by = Some(Id::P(id));
    p.meta_dirty = true;
    if dbg() {
        eprintln!("行動パック: {id:?} が {def} を投げた 速さ {speed}");
    }
}

// 移動・水まわり・見回り（wd! の後ろに置く）
#[path = "custom_move.rs"]
mod custom_move;

/// 触るボタンの文字（Interact の MouseOverEntity。mobs::interact_text から）。
/// minecraft:npc は action.interact.talk（BDS 1.26.70.3 で確かめた）。interact は filters の通った最初のものの interact_text
/// （無ければ action.interact.use＝推測）。rideable は interact_text（乗れる空きがあれば）。どれも無ければ None
pub fn interact_text_of(ents: &mut Entities, sessions: &HashMap<ConnId, Session>, shared: &Shared, id: ConnId, target: u64, rng: &mut Rng) -> Option<String> {
    let x = ents.mobs.list.get(&target)?;
    let bx = x.def().bpx.as_deref()?;
    let s = sessions.get(&id)?;
    if bx.npc == Some(true) {
        return Some("action.interact.talk".into());
    }
    let held_name = s.inv.held().map(|h| shared.tables.name(h.id).to_string()).unwrap_or_default();
    let pv = PlayerView { id, rid: s.runtime_id, feet: [s.position[0], s.position[1] - 1.62, s.position[2]], eye: s.position, yaw: s.yaw, pitch: s.pitch, targetable: true, view_blocks: 0.0, pumpkin: false, dim: s.dim, held: held_name, sleeping: s.body.sleeping, invisible: false, armor: 0, half: 0.3, tall: s.body.height(), gold: false, guarded: false, trading: None, sneaking: false, skull: 0 };
    if let Some(list) = &bx.interacts {
        let x = ents.mobs.list.get_mut(&target)?;
        for it in list {
            // on_interact の無い interact（ゲートの "minecraft:interact": {} など）は条件なしで触れる。
            // 12/13 Earth でハンターのゲート（mc:gate_*）に触れなかった（4f59010 は on の無いものを飛ばしていた）
            let ok = match &it.on {
                None => true,
                Some(t) => {
                    let mut w = Wd::sh(shared);
                    w.other = Some(Snap::of_player(&pv));
                    custom::check(x, &t.filters, rng, &mut w)
                }
            };
            if ok {
                return Some(if it.text.is_empty() { "action.interact.use".into() } else { it.text.clone() });
            }
        }
    }
    let x = ents.mobs.list.get(&target)?;
    if let Some(r) = bx.rideable.as_ref() {
        if !r.interact_text.is_empty() && x.rider.is_none() {
            return Some(r.interact_text.clone());
        }
    }
    None
}
