//! スカルク: 振動 → スカルクセンサー（レッドストーンを出す）→ シュリーカー（警告の段・暗闇・段 4 でウォーデン）、スカルクカタリスト。
//! 値は Java/統合版の決まり: センサーの届く距離 8（調律されたもの 16）・感じている 30 tick → 休み 10 tick、
//! 強さ = max(1, 15 − ⌊15×距離/届く距離⌋)、シュリーカーはセンサーから 8 以内・叫ぶ 90 tick・人ごとの警告は 10 秒に 1 段まで・
//! 10 分上がらなければ 1 段下がる・暗闇は 40 ブロック 260 tick（can_summon のものだけ）・段 4 でまわり 5×6×5 にウォーデンを出す（48 以内にいなければ）。
//! 振動になるもの: ブロックを置く・壊す・開け閉め（watch の変化から。センサー自身・レッドストーンの部品・水と溶岩・作物などは数えない）、
//! しゃがまずに歩く・跳ぶ、投げた物・矢が当たる、音符ブロック。
//! 軽さの決まり: 近くにセンサー・シュリーカー・ウォーデンがいないときは変化をためない（watch::vib_enable）。

use super::spots::{Kind, Spots, P};
use super::*;
use crate::game::blocks::state::{self, V};
use crate::game::effects as fx;
use std::sync::{Mutex, RwLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VKind {
    Block,
    Step,
    Projectile,
    Note,
}

#[derive(Clone, Copy, Debug)]
pub struct Vib {
    pub dim: i32,
    pub pos: [f32; 3],
    pub by: Option<ConnId>,
    pub kind: VKind,
}

static Q: Mutex<Vec<Vib>> = Mutex::new(Vec::new());
/// スクリプトが足した触媒の広がり（次元, 位置, 量）。次の tick に倒れたモブと同じに広げる
pub static EXTRA_CHARGE: Mutex<Vec<(i32, [f32; 3], i32)>> = Mutex::new(Vec::new());
/// 感じているセンサーの強さ（地上だけ。レッドストーンの engine が読む）
static POWER: RwLock<Option<HashMap<P, u8>>> = RwLock::new(None);

/// 振動を起こす（投げた物・矢・音符ブロックなど、ほかの所から）
pub fn vibrate(dim: i32, pos: [f32; 3], by: Option<ConnId>, kind: VKind) {
    if let Ok(mut q) = Q.lock() {
        if q.len() < 1000 {
            q.push(Vib { dim, pos, by, kind });
        }
    }
}

/// レッドストーンから: センサーの強さ（覚えが無ければ 15）
pub fn power_at(p: P) -> u8 {
    POWER.read().ok().and_then(|m| m.as_ref().and_then(|m| m.get(&p).copied())).unwrap_or(15)
}

#[derive(Default)]
pub struct Sculk {
    /// 感じているセンサー: (次元, 位置) → (休みに入る tick, 戻る tick)
    active: HashMap<(i32, P), (u64, u64)>,
    /// 叫んでいるシュリーカー: (次元, 位置) → (終わる tick, 叫ばせた人)
    shrieking: HashMap<(i32, P), (u64, Option<String>)>,
    /// 人ごとの警告の段と、最後に上がった tick
    warn: HashMap<String, (u8, u64)>,
    /// 歩いた距離（足音の振動）
    steps: HashMap<ConnId, ([f32; 3], f32)>,
    /// 咲いている触媒: (次元, 位置) → 戻る tick
    bloom: HashMap<(i32, P), u64>,
    /// 倒れたモブ（次元, 位置, 経験値）
    deaths: Vec<(i32, [f32; 3], i32)>,
}

impl Sculk {
    pub fn on_death(&mut self, dim: i32, pos: [f32; 3], xp: i32) {
        if xp > 0 && self.deaths.len() < 64 {
            self.deaths.push((dim, pos, xp));
        }
    }
}

fn block_name(shared: &Shared, rid: u32) -> &str {
    state::short(&shared.blocks, rid)
}

/// 変化が振動になるか（前と後のどちらかの名前で決める）
fn vibrates(n: &str) -> bool {
    !(n.contains("sculk")
        || n.contains("redstone")
        || n.contains("repeater")
        || n.contains("comparator")
        || n.contains("water")
        || n.contains("lava")
        || n == "fire"
        || n == "soul_fire"
        || n.contains("leaves")
        || n.contains("copper")
        || n.ends_with("_crop")
        || matches!(n, "wheat" | "carrots" | "potatoes" | "beetroot" | "melon_stem" | "pumpkin_stem" | "sweet_berry_bush" | "cocoa" | "bamboo" | "kelp" | "vine" | "cave_vines" | "reeds" | "farmland" | "snow_layer" | "frog_spawn" | "sniffer_egg" | "trial_spawner" | "vault" | "bee_nest" | "beehive" | "piston_arm_collision" | "sticky_piston_arm_collision" | "moving_block" | "observer" | "daylight_detector" | "daylight_detector_inverted" | "powered_rail" | "golden_rail" | "detector_rail" | "activator_rail"))
}

fn put(shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, p: P, rid: u32) {
    let Some(w) = shared.world() else { return };
    if w.set_block(p, rid, &shared.blocks, shared.air, shared.fallback_block) {
        out.broadcast(sessions, &pk::update_block(p, rid), None);
    }
}

fn center(p: P) -> [f32; 3] {
    [p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5]
}

/// スクリプト（setPermutation・setType）で置いた位置。振動にしない（BDS 1.26.70.3 12/22・bp/Tickrs: センサーのそばで
/// スクリプトがブロックを置いても壊しても動かなかった）
static QUIET: std::sync::Mutex<Vec<(i32, P)>> = std::sync::Mutex::new(Vec::new());

pub fn quiet(dim: i32, p: P) {
    if crate::world::watch::vib_on() {
        if let Ok(mut q) = QUIET.lock() {
            if q.len() < 4096 {
                q.push((dim, p));
            }
        }
    }
}

/// 振動が羊毛にさえぎられるか（from は足もと。ほかのブロックは通り抜ける。minecraft.wiki/w/Vibration・BDS 1.26.70.3 12/23 Karo1223mW）
pub(super) fn muffled(shared: &Shared, dim: i32, from: [f32; 3], to: [f32; 3]) -> bool {
    let _dim = crate::game::dim::enter(dim);
    let Some(w) = shared.world() else { return false };
    let from = [from[0], from[1] + 0.5, from[2]];
    let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
    let n = ((d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() / 0.25).ceil() as i32;
    let mut last = None;
    for i in 1..n {
        let k = i as f32 / n as f32;
        let p = [0, 1, 2].map(|a| (from[a] + d[a] * k).floor() as i32);
        if last == Some(p) {
            continue;
        }
        last = Some(p);
        if w.block_at(p, &shared.blocks, shared.air, shared.fallback_block).is_some_and(|b| block_name(shared, b).ends_with("wool")) {
            return true;
        }
    }
    false
}

/// 毎 tick（mod.rs の tick から。edits = watch::vib_take の変化）
#[allow(clippy::too_many_arguments)]
pub fn tick(m: &mut Mobs, sp: &Spots, sc: &mut Sculk, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, edits: &[(i32, P, u32, u32)], difficulty: i32) {
    let now = m.tick;
    let listeners = [Kind::Sensor, Kind::Calibrated, Kind::Shrieker];
    let quiet = QUIET.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default();
    let any_sensor = sp.any(&listeners);
    let any_warden = m.list.values().any(|x| x.def().special == newmob::Special::Warden && x.dead.is_none());
    if now % 20 == 0 {
        crate::world::watch::vib_enable(any_sensor || any_warden);
    }
    let mut vibs: Vec<Vib> = Q.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default();
    if any_sensor || any_warden {
        // ブロックの変化
        if edits.len() < 4096 {
            for &(d, p, old, new) in edits {
                if quiet.contains(&(d, p)) {
                    continue;
                }
                if old == u32::MAX || new == u32::MAX {
                    continue;
                }
                let (a, b) = (block_name(shared, old), block_name(shared, new));
                if a == b && !(a.contains("door") || a.contains("gate") || a == "lever" || a.ends_with("_button") || a.contains("chest") || a == "barrel") {
                    continue;
                }
                if !vibrates(a) || !vibrates(b) {
                    continue;
                }
                let c = center(p);
                // 近く（6 ブロック）の人がしたことにする
                let by = sessions
                    .iter()
                    .filter(|(_, s)| s.state == State::InGame && s.dim == d && s.game_mode != 6)
                    .map(|(&id, s)| (id, (0..3).map(|i| (s.position[i] - c[i]).powi(2)).sum::<f32>()))
                    .filter(|x| x.1 < 36.0)
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|x| x.0);
                vibs.push(Vib { dim: d, pos: c, by, kind: VKind::Block });
            }
        }
        // 足音（しゃがまずに 1.5 ブロック歩くごと・飛んでいない）
        let mut stepped_on = vec![];
        for (&id, s) in sessions.iter() {
            if s.state != State::InGame || s.dead || s.game_mode == 6 || s.body.riding.is_some() {
                continue;
            }
            let feet = [s.position[0], s.position[1] - 1.62, s.position[2]];
            let e = sc.steps.entry(id).or_insert((feet, 0.0));
            let moved = ((feet[0] - e.0[0]).powi(2) + (feet[2] - e.0[2]).powi(2)).sqrt();
            let fell = e.0[1] - feet[1];
            e.0 = feet;
            if s.body.sneaking || moved > 4.0 {
                e.1 = 0.0;
                continue;
            }
            e.1 += moved + fell.max(0.0) * 0.5;
            if e.1 >= 1.5 {
                e.1 = 0.0;
                vibs.push(Vib { dim: s.dim, pos: feet, by: Some(id), kind: VKind::Step });
                // シュリーカーの上を歩いた
                let below = [feet[0].floor() as i32, (feet[1] - 0.5).floor() as i32, feet[2].floor() as i32];
                if sp.at.get(&(s.dim, below)) == Some(&Kind::Shrieker) {
                    stepped_on.push((s.dim, below, id));
                }
            }
        }
        for (d, below, id) in stepped_on {
            shriek(sc, shared, sessions, out, d, below, Some(id), now, difficulty);
        }
        if now % 200 == 0 {
            sc.steps.retain(|id, _| sessions.contains_key(id));
        }
    }
    // 振動を配る
    for v in vibs {
        let mut sensed = false;
        for (p, k) in sp.near(v.dim, v.pos, 16.0, &[Kind::Sensor, Kind::Calibrated]) {
            let range = if k == Kind::Calibrated { 16.0 } else { 8.0 };
            let dist = super::spots::dist2(p, v.pos).sqrt();
            if dist > range || dist < 0.5 || sc.active.contains_key(&(v.dim, p)) {
                continue;
            }
            let _dim = crate::game::dim::enter(v.dim);
            let Some(w) = shared.world() else { continue };
            let Some(rid) = w.block_at(p, &shared.blocks, shared.air, shared.fallback_block) else { continue };
            if state::get_i(&shared.blocks, rid, "sculk_sensor_phase") != Some(0) {
                continue;
            }
            let power = (15 - (15.0 * dist / range).floor() as i32).clamp(1, 15) as u8;
            if v.dim == 0 {
                if let Ok(mut pw) = POWER.write() {
                    pw.get_or_insert_with(HashMap::new).insert(p, power);
                }
            }
            put(shared, sessions, out, p, state::set(&shared.blocks, rid, &[("sculk_sensor_phase", V::I(1))]));
            out.broadcast(sessions, &mob_sound("power.on.sculk_sensor", center(p), ""), None);
            sc.active.insert((v.dim, p), (now + 30, now + 40));
            sensed = true;
            if dbg() {
                eprintln!("スカルク: {:?} のセンサーが {:?} の振動（{:?}・{:.1} ブロック）を感じた 強さ {power}", p, v.pos, v.kind, dist);
            }
            // 8 以内のシュリーカーが叫ぶ（人のしたことだけ）
            if v.by.is_some() {
                for (q, _) in sp.near(v.dim, center(p), 8.0, &[Kind::Shrieker]) {
                    shriek(sc, shared, sessions, out, v.dim, q, v.by, now, difficulty);
                }
            }
        }
        let _ = sensed;
        // 行動パックのモブ（investigate_suspicious_location・音符ブロックへ届ける。custom_ai/life.rs）
        super::custom_ai::heard(v.dim, v.pos, v.kind == VKind::Note, now);
        // 行動パックの suspect_tracking（vibration_listener の 16 以内）: 振動の所を怪しい所として覚える（custom_ai/parts.rs が見に行く）
        for mb in m.list.values_mut() {
            let ok = mb.def().bpx.as_deref().is_some_and(|x| x.flags & crate::game::bp::entity::flag::VIB != 0 && x.parts.suspect.is_some());
            if ok && mb.dim == v.dim && mb.dead.is_none() && (0..3).map(|i| (mb.pos[i] - v.pos[i]).powi(2)).sum::<f32>() <= 16.0 * 16.0 {
                mb.bpx.get_or_insert_with(Default::default).p_suspect = Some(v.pos);
            }
        }
        // 行動パックの vibration_listener + anger_level（16 以内）: 起こした人へ default_annoyingness（投げ物は default_projectile_annoyingness）。
        // nuisance_filter は人には通るものとして見ない（バニラは warden・inanimate を除くだけ）。音は on_increase_sounds の最初に合うもの
        if let Some(p) = v.by {
            for mb in m.list.values_mut() {
                let Some(a) = mb.def().bpx.as_deref().filter(|x| x.flags & crate::game::bp::entity::flag::VIB != 0).and_then(|x| x.anger.clone()) else { continue };
                if mb.dim != v.dim || mb.dead.is_some() || (0..3).map(|i| (mb.pos[i] - v.pos[i]).powi(2)).sum::<f32>() > 16.0 * 16.0 {
                    continue;
                }
                let add = if v.kind == VKind::Projectile { a.projectile } else { a.default };
                let st = mb.bpx.get_or_insert_with(Default::default);
                let lv = match st.anger.iter_mut().find(|q| q.0 == p) {
                    Some(q) => {
                        q.1 = (q.1 + add).min(a.max);
                        q.1
                    }
                    None => {
                        st.anger.push((p, add.min(a.max)));
                        add.min(a.max)
                    }
                };
                if let Some((_, snd)) = a.sounds.iter().find(|s| lv >= s.0) {
                    send_to(out, &mb.viewers, &mob_sound(snd, mb.eye(), &mb.def().id));
                }
            }
        }
        // ウォーデン（16 以内）
        for mb in m.list.values_mut() {
            if mb.dim != v.dim || mb.dead.is_some() || mb.def().special != newmob::Special::Warden {
                continue;
            }
            let d2: f32 = (0..3).map(|i| (mb.pos[i] - v.pos[i]).powi(2)).sum();
            if d2 <= 16.0 * 16.0 && !muffled(shared, v.dim, v.pos, mb.eye()) {
                newmob::warden_hear(mb, v.pos, v.by, v.kind == VKind::Projectile);
            }
        }
        // アレイは音符ブロックを好きになる（16 以内・30 秒）
        if v.kind == VKind::Note {
            for mb in m.list.values_mut() {
                if mb.dim == v.dim && mb.def().special == newmob::Special::Allay && mb.equipment.is_some() {
                    let d2: f32 = (0..3).map(|i| (mb.pos[i] - v.pos[i]).powi(2)).sum();
                    if d2 <= 16.0 * 16.0 {
                        mb.ai.x.home = Some([v.pos[0].floor() as i32, v.pos[1].floor() as i32, v.pos[2].floor() as i32]);
                        mb.ai.x.cd2 = mb.age + 600;
                    }
                }
            }
        }
    }
    // センサー: 感じている → 休み → 戻る
    let mut done = vec![];
    for (&(d, p), &mut (cool_at, end_at)) in sc.active.iter_mut() {
        if now == cool_at || now == end_at {
            let _dim = crate::game::dim::enter(d);
            let Some(w) = shared.world() else { continue };
            let Some(rid) = w.block_at(p, &shared.blocks, shared.air, shared.fallback_block) else { continue };
            if state::get_i(&shared.blocks, rid, "sculk_sensor_phase").is_none() {
                done.push((d, p));
                continue;
            }
            let phase = if now == cool_at { 2 } else { 0 };
            put(shared, sessions, out, p, state::set(&shared.blocks, rid, &[("sculk_sensor_phase", V::I(phase))]));
            if phase == 2 && d == 0 {
                if let Ok(mut pw) = POWER.write() {
                    if let Some(m) = pw.as_mut() {
                        m.remove(&p);
                    }
                }
            }
        }
        if now >= end_at {
            done.push((d, p));
        }
    }
    for k in done {
        sc.active.remove(&k);
    }
    // シュリーカー: 叫び終わり → 戻す・段 4 ならウォーデン
    let ended: Vec<((i32, P), Option<String>)> = sc.shrieking.iter().filter(|(_, v)| v.0 <= now).map(|(k, v)| (*k, v.1.clone())).collect();
    for ((d, p), who) in ended {
        sc.shrieking.remove(&(d, p));
        let _dim = crate::game::dim::enter(d);
        let Some(w) = shared.world() else { continue };
        let Some(rid) = w.block_at(p, &shared.blocks, shared.air, shared.fallback_block) else { continue };
        if state::short(&shared.blocks, rid) != "sculk_shrieker" {
            continue;
        }
        put(shared, sessions, out, p, state::set(&shared.blocks, rid, &[("active", V::B(false))]));
        let can_summon = state::get_i(&shared.blocks, rid, "can_summon") == Some(1);
        let level = who.as_ref().and_then(|n| sc.warn.get(n)).map(|x| x.0).unwrap_or(0);
        if can_summon && level >= 4 && difficulty > 0 && shared.body.gamerules.bool("domobspawning") {
            // 48 以内にウォーデンがいなければ出す
            let c = center(p);
            let near = m.list.values().any(|x| x.dim == d && x.def().special == newmob::Special::Warden && x.dead.is_none() && (0..3).map(|i| (x.pos[i] - c[i]).powi(2)).sum::<f32>() < 48.0 * 48.0);
            if !near {
                if let Some(at) = warden_spot(m, shared, p, rng) {
                    if let Some(def) = tables().find("minecraft:warden") {
                        let rid = m.spawn_ex(shared, def, at, rng.f32() * 360.0, false, Some("minecraft:spawn_emerging"));
                        if let Some(n) = &who {
                            sc.warn.insert(n.clone(), (0, now));
                        }
                        eprintln!("スカルク: シュリーカー {:?} の警告が 4 段 → ウォーデン {rid} を {:?} に出す", p, at);
                    }
                }
            }
        } else if can_summon && level > 0 {
            // 警告の声（段ごと）
            out.broadcast(sessions, &mob_sound("ambient", center(p), "minecraft:warden"), None);
        }
    }
    // 警告の段は 10 分（12000 tick）上がらなければ 1 段下がる
    if now % 200 == 0 {
        for v in sc.warn.values_mut() {
            if v.0 > 0 && now >= v.1 + 12000 {
                v.0 -= 1;
                v.1 = now;
            }
        }
        sc.warn.retain(|_, v| v.0 > 0);
    }
    // 触媒
    let mut deaths = std::mem::take(&mut sc.deaths);
    // ScriptAPI の SculkSpreader.addCursorsWithOffset（script/host/world1.rs）から足した広がり
    deaths.extend(EXTRA_CHARGE.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default());
    for (d, pos, xp) in deaths {
        let cats = sp.near(d, pos, 8.0, &[Kind::Catalyst]);
        let Some(&(cp, _)) = cats.first() else { continue };
        let _dim = crate::game::dim::enter(d);
        let Some(w) = shared.world() else { continue };
        if let Some(rid) = w.block_at(cp, &shared.blocks, shared.air, shared.fallback_block) {
            put(shared, sessions, out, cp, state::set(&shared.blocks, rid, &[("bloom", V::B(true))]));
            sc.bloom.insert((d, cp), now + 20);
        }
        spread(shared, sessions, out, pos, xp, rng);
    }
    let fade: Vec<(i32, P)> = sc.bloom.iter().filter(|(_, t)| **t <= now).map(|(k, _)| *k).collect();
    for (d, p) in fade {
        sc.bloom.remove(&(d, p));
        let _dim = crate::game::dim::enter(d);
        let Some(w) = shared.world() else { continue };
        if let Some(rid) = w.block_at(p, &shared.blocks, shared.air, shared.fallback_block) {
            if state::short(&shared.blocks, rid) == "sculk_catalyst" {
                put(shared, sessions, out, p, state::set(&shared.blocks, rid, &[("bloom", V::B(false))]));
            }
        }
    }
}

/// シュリーカーが叫ぶ（人ごとの警告の段を上げる・暗闇）
#[allow(clippy::too_many_arguments)]
fn shriek(sc: &mut Sculk, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, dim: i32, p: P, by: Option<ConnId>, now: u64, difficulty: i32) {
    if sc.shrieking.contains_key(&(dim, p)) {
        return;
    }
    let Some(who) = by.and_then(|id| sessions.get(&id)).filter(|s| s.game_mode != 1 && s.game_mode != 6) else { return };
    let name = who.identity.display_name.clone();
    let _dim = crate::game::dim::enter(dim);
    let Some(w) = shared.world() else { return };
    let Some(rid) = w.block_at(p, &shared.blocks, shared.air, shared.fallback_block) else { return };
    if state::short(&shared.blocks, rid) != "sculk_shrieker" {
        return;
    }
    let can_summon = state::get_i(&shared.blocks, rid, "can_summon") == Some(1);
    // 警告は人ごとに 10 秒に 1 段まで
    let e = sc.warn.entry(name.clone()).or_insert((0, 0));
    if can_summon {
        if e.0 > 0 && now < e.1 + if newmob::fast() { 20 } else { 200 } {
            return;
        }
        e.0 = (e.0 + 1).min(4);
        e.1 = now;
    }
    let level = e.0;
    put(shared, sessions, out, p, state::set(&shared.blocks, rid, &[("active", V::B(true))]));
    let c = center(p);
    out.broadcast(sessions, &mob_sound("block.sculk_shrieker.shriek", c, ""), None);
    sc.shrieking.insert((dim, p), (now + 90, Some(name.clone())));
    // ピースフルでは暗闇を付けない（Java の SculkShriekerBlockEntity.canRespond は can_summon かつ難易度がピースフルでないこと。
    // 統合版も MCPE-162033「ピースフルではシュリーカーの暗闇が出ない」。12/18 #1545 資源3（ピースフル）で暗闇が付いていた）
    if can_summon && difficulty > 0 {
        for s in sessions.values_mut() {
            if s.state == State::InGame && s.dim == dim && !s.dead && (0..3).map(|i| (s.position[i] - c[i]).powi(2)).sum::<f32>() < 40.0 * 40.0 {
                s.add_effect(fx::DARKNESS, 0, 260, true);
            }
        }
    }
    eprintln!("スカルク: シュリーカー {:?} が叫んだ（{name} の警告 {level} 段・呼べる={can_summon}）", p);
}

/// ウォーデンを出す所（まわり 5×6×5 で、立てて 3 段空いている所）
fn warden_spot(m: &mut Mobs, shared: &Shared, p: P, rng: &mut Rng) -> Option<[f32; 3]> {
    let t = m.terrain_in(crate::game::dim::current());
    for _ in 0..20 {
        let x = p[0] + rng.range(-5, 5);
        let z = p[2] + rng.range(-5, 5);
        for dy in (-6..=6).rev() {
            let y = p[1] + dy;
            if path::walkable(t, shared, [x, y, z], 3, false) {
                return Some([x as f32 + 0.5, y as f32, z as f32 + 0.5]);
            }
        }
    }
    None
}

/// 触媒: 倒れた所の下のまわりを、経験値の数だけスカルクにする（上が空いた固いブロック・近い順）
fn spread(shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, pos: [f32; 3], xp: i32, rng: &mut Rng) {
    let Some(w) = shared.world() else { return };
    let Some(sculk) = shared.blocks.default_of("minecraft:sculk").map(|b| b.network_hash) else { return };
    let base = [pos[0].floor() as i32, pos[1].floor() as i32 - 1, pos[2].floor() as i32];
    let mut cands = vec![];
    for dx in -3i32..=3 {
        for dz in -3i32..=3 {
            for dy in -2i32..=1 {
                cands.push(([base[0] + dx, base[1] + dy, base[2] + dz], dx * dx + dz * dz + dy * dy * 2 + rng.range(0, 2)));
            }
        }
    }
    cands.sort_by_key(|c| c.1);
    let mut left = xp;
    for (p, _) in cands {
        if left <= 0 {
            break;
        }
        let Some(r) = w.block_at(p, &shared.blocks, shared.air, shared.fallback_block) else { continue };
        let n = state::short(&shared.blocks, r);
        let ok = matches!(n, "stone" | "dirt" | "grass_block" | "deepslate" | "tuff" | "gravel" | "sand" | "clay" | "moss_block" | "netherrack" | "andesite" | "diorite" | "granite" | "calcite" | "mud" | "cobblestone" | "cobbled_deepslate" | "coarse_dirt" | "podzol" | "mycelium" | "red_sand" | "soul_sand" | "soul_soil" | "end_stone")
            || n.ends_with("terracotta") && !n.contains("glazed");
        if !ok {
            continue;
        }
        let above = w.block_at([p[0], p[1] + 1, p[2]], &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
        if shared.tables.blocks.get(&above).is_some_and(|b| !b.boxes.is_empty()) {
            continue;
        }
        if w.set_block(p, sculk, &shared.blocks, shared.air, shared.fallback_block) {
            out.broadcast(sessions, &pk::update_block(p, sculk), None);
            left -= 1;
        }
    }
    if dbg() {
        eprintln!("スカルク: 触媒が {:?} のまわりに広げた（経験値 {xp}・残り {left}）", base);
    }
}
