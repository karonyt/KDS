//! クリーキングの心臓（creaking_heart）: 夜、両側をペールオークの原木で挟んだ心臓が、クリーキングを 1 体出す。人がそれに当てると、
//! 心臓のまわりの原木に樹脂の塊が付く。
//!
//! 値と順番は BDS 1.26.70.3（12/24 bp/KaroCh1）と行動パックの creaking.json。場所の探し方は Java 26.3 の SpawnUtil と
//! minecraft.wiki「Creaking Heart」:
//! - 心臓の状態（want）: 挟まれていなければ uprooted、地上の夜は awake、ほかは dormant。出している間は、原木を抜いても変わらない。
//! - 起きて 20 tick で、横 ±16 の床に 1 体。LevelEvent 2004 と音 creaking_heart_spawn（クリーキングと心臓の両方）。平和・domobspawning
//!   false では出さない。1 つの心臓に 1 体だけで、いなくなると 30 tick ほどで次を出す。
//! - 奈落のほかは傷つかない。人のしわざ（人の矢も）なら揺れて（creaking_swaying_ticks 1〜6）心臓へ知らせ、モブのしわざなら揺れるだけ。
//!   心臓は 100 tick の間、粒（LevelEventGeneric 9816）と音（block.creaking_heart.trail を 10 回）を出し、起きていれば樹脂を 2〜3 個付ける。
//!   その間にまた当てても、揺れるだけ。
//! - 崩れる（LevelEvent 16478 → 次の tick に音 death と creaking_state 4 → 消える）: 心臓から 34 より離れた・夜が終わった（この 2 つは
//!   名札つきなら残る）・心臓がもう無い。心臓を壊した時だけは、47 tick けいれんしてから（creaking_state 3）。
//! - コンパレーターは、クリーキングが近いほど強い（level）。
//!
//! 測っていない所: 出る所が無い時に次に探すまでの間・人がどこまで近ければ出すか（36 先の人では出た）・ネザーとエンドでの心臓の状態・
//! 矢やモブが当てた時・水の中。
//! 12/25 までの KDS は心臓の状態が替わるだけで、クリーキングは出ず、樹脂も取れず、スポーンエッグのクリーキングが殴ると揺れたままになった。

use super::more::{CR_CRUMBLING, CR_NEUTRAL, CR_TWITCHING, CR_UNOBSERVED, F_ROT_BLOCKED};
use super::newmob::{put_block, set_flag, Special};
use super::spots::{Kind, Spots, P};
use super::*;
use crate::data::Blocks;
use crate::game::blocks::state::{self, V};
use crate::script::kevents_blocks as kb;
use std::sync::RwLock;

/// 起きてから出すまで・出せなかった時に次に探すまで（tick）
const WAIT: u64 = 20;
/// いなくなってから次の 1 体まで（34 より離れて消えると 34 tick 以内・/kill では倒れてから約 50 tick 後に出た）
const AGAIN: u64 = 30;
/// 読み込んだ心臓が出すまで（前からいるクリーキングは、別のチャンクからあとで読まれることがある）
const LOADED: u64 = 60;
/// 1 回に試す場所の数・横と上下の広さ
const TRIES: i32 = 5;
const REACH: i32 = 16;
const TALL: i32 = 8;
/// 人がこれより近くにいる時だけ出す
const NEAR: f32 = 44.0;
/// 心臓からこれより離れると崩れる・歩く先はこの中だけ（creaking.json の home の restriction_radius）
const LEASH: f32 = 34.0;
const HOME: f32 = 32.0;
/// 心臓を壊されてからけいれんする長さ
pub const TWITCH: u64 = 47;
/// 粒と音を出している長さ（この間に当てても、樹脂は増えない）
const TRAIL: i32 = 100;
/// 音の ExtraData（(2f − 1) × 1000 の端数を捨てた値。f は trail_part）
const TRAIL_EXTRA: [i32; 10] = [-600, -440, -279, -120, 39, 200, 360, 520, 679, 840];

/// 出している心臓 → コンパレーターの強さ（赤石の計算と ticking から見る）
static LINKED: RwLock<Option<HashMap<(i32, P), u8>>> = RwLock::new(None);

fn linked(k: (i32, P)) -> Option<u8> {
    LINKED.read().ok()?.as_ref()?.get(&k).copied()
}

/// 強さを書く（None = もう出していない）。変わればコンパレーターへ知らせる
fn link(k: (i32, P), v: Option<u8>) {
    let Ok(mut m) = LINKED.write() else { return };
    let m = m.get_or_insert_with(HashMap::new);
    let old = match v {
        Some(v) => m.insert(k, v),
        None => m.remove(&k),
    };
    if old != v {
        crate::world::watch::note_be(k.0, k.1);
    }
}

/// コンパレーターが読む強さ（今の次元。出していなければ 0）
pub fn signal(p: P) -> u8 {
    linked((crate::game::dim::current(), p)).unwrap_or(0)
}

/// その心臓がクリーキングを出しているか
pub fn busy(dim: i32, p: P) -> bool {
    linked((dim, p)).is_some()
}

/// 心臓のマスの底の真ん中からクリーキングの足元までの遠さ → 強さ（3 で 14・6 で 13・9 で 11・12 で 10・15 で 8・18 で 7・21 で 6・24 で 4・
/// 27 で 3・30 で 1・32 から 0）
fn level(dist: f32) -> u8 {
    15 - (dist.clamp(0.0, 32.0) / 32.0 * 15.0) as u8
}

/// クリーキングが出ている・心臓が起きている時刻（minecraft.wiki「Creaking Heart」: 12600〜23400）
pub fn night(time: i64) -> bool {
    (12600..23401).contains(&time.rem_euclid(24000))
}

fn is_log(n: &str) -> bool {
    matches!(n, "pale_oak_log" | "stripped_pale_oak_log" | "pale_oak_wood" | "stripped_pale_oak_wood")
}

/// 心臓のなるはずの状態。軸の両側が同じ向きのペールオークの原木なら、active（地上の夜）は awake・ほかは dormant。合わなければ uprooted
/// （busy の間は抜かれても変わらない）。隣がまだ読めなければ None
pub fn want(blocks: &Blocks, rid: u32, p: P, mut at: impl FnMut(P) -> Option<u32>, active: bool, busy: bool) -> Option<&'static str> {
    let axis = state::get_s(blocks, rid, "pillar_axis").unwrap_or("y");
    let i = match axis {
        "x" => 0,
        "z" => 2,
        _ => 1,
    };
    let mut held = true;
    for s in [1, -1] {
        let mut q = p;
        q[i] += s;
        let r = at(q)?;
        held &= is_log(state::short(blocks, r)) && state::get_s(blocks, r, "pillar_axis") == Some(axis);
    }
    Some(if !held && !busy {
        "uprooted"
    } else if active {
        "awake"
    } else {
        "dormant"
    })
}

// ---- クリーキングの側 ----

/// 心臓から出たクリーキング（奈落のほかは傷つかない）
pub fn guarded(m: &Mob) -> bool {
    m.def().special == Special::Creaking && m.ai.x.home.is_some()
}

/// 動けないクリーキング（immobile の組: 見られている・けいれん・崩れる）。押されず、飛ばされず、水に浮かない
pub fn still(m: &Mob) -> bool {
    m.def().special == Special::Creaking && !matches!(m.ai.x.prop, CR_NEUTRAL | CR_UNOBSERVED)
}

/// 心臓から出たクリーキングに当たった: 人のしわざなら揺れて心臓へ知らせ、モブと飛び道具なら揺れるだけ、ほかは何も起きない
/// （damage_sensor。出来事 2・傷の声・吹き飛びも無い）
pub fn struck(m: &mut Mob, hit: &Hit) {
    let person = hit.player.is_some();
    if person || hit.cause == "projectile" || (hit.cause == "entity_attack" && hit.from.is_some()) {
        sway(m, person);
    }
}

/// 揺れる。tell なら心臓へ知らせる
pub fn sway(m: &mut Mob, tell: bool) {
    m.ai.x.props2[0] = (m.ai.x.props2[0] + 1).clamp(1, 6);
    m.ai.x.flag |= tell;
    m.meta_dirty = true;
}

fn base(p: P) -> [f32; 3] {
    [p[0] as f32 + 0.5, p[1] as f32, p[2] as f32 + 0.5]
}

fn far(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt()
}

/// 心臓から出たクリーキングの行き先にしてよいか（home の円の中）
pub fn in_home(m: &Mob, to: [f32; 3]) -> bool {
    !guarded(m) || m.ai.x.home.is_none_or(|h| far(to, base(h)) <= HOME)
}

/// 円の外の相手を追う時の行き先（円のふち）。円の中の相手なら None
pub fn edge(m: &Mob, to: [f32; 3]) -> Option<[f32; 3]> {
    if in_home(m, to) {
        return None;
    }
    let h = base(m.ai.x.home?);
    let k = (HOME - 1.0) / far(to, h).max(1.0);
    Some([h[0] + (to[0] - h[0]) * k, h[1] + (to[1] - h[1]) * k, h[2] + (to[2] - h[2]) * k])
}

/// その場で止める（向きも変えない）
fn halt(m: &mut Mob, state: i32) {
    m.ai.x.prop = state;
    set_flag(m, F_ROT_BLOCKED, true);
    m.ai.target = None;
    m.ai.goal = None;
    m.ai.path.clear();
    m.ai.look_at = None;
    m.vel[0] = 0.0;
    m.vel[2] = 0.0;
    m.meta_dirty = true;
}

/// けいれんを始め、ticks のあとに崩れる
pub fn twitch(m: &mut Mob, ticks: u64) {
    if !matches!(m.ai.x.prop, CR_TWITCHING | CR_CRUMBLING) {
        halt(m, CR_TWITCHING);
        m.ai.x.until = m.age + ticks;
    }
}

/// 毎 tick（newmob::mobs_tick から、クリーキング 1 体ずつ）: 揺れ・けいれん・崩れ・心臓とのつながり
pub fn creaking(m: &mut Mobs, sp: &Spots, hs: &mut Hearts, rid: u64, shared: &Shared, out: &mut Outbox) {
    let Some(mb) = m.list.get_mut(&rid) else { return };
    // 揺れ: 1 → 6 → 0 と毎 tick
    if mb.ai.x.props2[0] > 0 {
        mb.ai.x.props2[0] = if mb.ai.x.props2[0] > 5 { 0 } else { mb.ai.x.props2[0] + 1 };
        mb.meta_dirty = true;
    }
    match mb.ai.x.prop {
        CR_CRUMBLING => {
            if mb.age >= mb.ai.x.until {
                send_to(out, &mb.viewers, &said(mb, "death", mb.pos));
                m.remove(shared, rid, out);
            }
            return;
        }
        CR_TWITCHING if mb.age < mb.ai.x.until => return,
        _ => {}
    }
    let (dim, chunk, home, over) = (mb.dim, mb.chunk(), mb.ai.x.home, mb.ai.x.prop == CR_TWITCHING);
    let away = mb.name.is_none() && home.is_some_and(|h| far(mb.pos, base(h)) > LEASH || !night(shared.time.load(std::sync::atomic::Ordering::Relaxed)));
    let lost = home.is_some_and(|h| match sp.known(dim, h) {
        // まだ調べていないチャンク
        None => false,
        Some(Some(Kind::Heart)) => match hs.at.get_mut(&(dim, h)) {
            Some(x) if x.mob == Some(rid) => false,
            // 別の 1 体が先につながっている
            Some(x) if x.mob.is_some_and(|o| m.list.contains_key(&o)) => true,
            Some(x) => {
                (x.mob, x.chunk) = (Some(rid), chunk);
                false
            }
            None => false,
        },
        Some(_) => true,
    });
    if over || away || lost {
        let mb = m.list.get_mut(&rid).unwrap();
        send_to(out, &mb.viewers, &pk::level_event(16478, mb.center(), 0));
        halt(mb, CR_CRUMBLING);
        mb.ai.x.until = mb.age + 1;
    }
}

/// 記録へ書く（BDS と同じ形: HomePos は心臓のマス）。揺れと、人を狙っている間の状態は残さない
pub(super) fn save(m: &Mob, c: &mut Compound) {
    let mut p = Compound::new();
    p.insert("minecraft:creaking_state", Value::String("neutral".into()));
    p.insert("minecraft:creaking_swaying_ticks", Value::Int(0));
    c.insert("properties", Value::Compound(p));
    if let Some(h) = m.ai.x.home {
        c.insert("HomePos", f3(h.map(|v| v as f32)));
        c.insert("HomeDimensionId", Value::Int(m.dim));
        let groups = ["+minecraft:creaking", "+minecraft:spawned_by_creaking_heart", "+minecraft:neutral", "+minecraft:mobile"];
        c.insert("definitions", Value::List(8, groups.iter().map(|s| Value::String(s.to_string())).collect()));
    }
}

pub(super) fn load(m: &mut Mob, c: &Compound) {
    m.ai.x.home = float_list(c, "HomePos").filter(|v| v.len() == 3).map(|v| [v[0].floor() as i32, v[1].floor() as i32, v[2].floor() as i32]);
}

// ---- 心臓の側 ----

struct Heart {
    /// 出しているクリーキングと、それが最後にいたチャンク
    mob: Option<u64>,
    chunk: (i32, i32),
    /// 次に出す（場所を探す）時
    at: u64,
    awake: bool,
    /// 粒と音の残り（0 = 出していない）と、クリーキングの体の真ん中
    trail: i32,
    center: [f32; 3],
}

/// 覚えている心臓（人の近くだけ。spots.rs）
#[derive(Default)]
pub struct Hearts {
    at: HashMap<(i32, P), Heart>,
    night: Option<bool>,
}

/// 原木の 1 つの面の向こう
#[derive(Clone, Copy, PartialEq, Debug)]
enum Side {
    Log,
    /// 塊を付けられるマス（もう付いている面の印。空気と水源は 0）
    Free(i32),
    Shut,
}

/// 塊から見た、付いている原木の向きと、multi_face_direction_bits の印
const FACES: [(P, i32); 6] = [([0, -1, 0], 1), ([0, 1, 0], 2), ([0, 0, 1], 4), ([-1, 0, 0], 8), ([0, 0, -1], 16), ([1, 0, 0], 32)];

/// 樹脂の塊を付ける所を n 個: 心臓の隣の原木と、その隣の原木の、空いた面。向きの順（order）は 1 回の傷に 1 度だけ決まり、
/// 1 本の原木が埋まってから次の原木へ移る（BDS の 6 回とも。Java は 1 個ごとに順を選び直す）
fn resin(heart: P, order: &[usize; 6], n: usize, mut see: impl FnMut(P) -> Side) -> Vec<(P, i32)> {
    let mut put: Vec<(P, i32)> = vec![];
    let (mut logs, mut seen) = (vec![(heart, 0)], HashSet::from([heart]));
    let mut i = 0;
    while let Some(&(at, depth)) = logs.get(i) {
        i += 1;
        // 塊・次の原木は、付く向きの反対側
        let next = |k: usize| [at[0] - FACES[k].0[0], at[1] - FACES[k].0[1], at[2] - FACES[k].0[2]];
        for &k in order.iter().filter(|_| depth > 0) {
            if put.len() >= n {
                return put;
            }
            let q = next(k);
            if let Side::Free(has) = see(q) {
                let has = put.iter().filter(|x| x.0 == q).fold(has, |a, x| a | x.1);
                if has & FACES[k].1 == 0 {
                    put.push((q, FACES[k].1));
                }
            }
        }
        for &k in order.iter().filter(|_| depth < 2) {
            let q = next(k);
            if see(q) == Side::Log && seen.insert(q) {
                logs.push((q, depth + 1));
            }
        }
    }
    put.truncate(n);
    put
}

/// 樹脂の塊を付ける（今の次元）
fn grow(shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, p: P, heart: u32) {
    let b = &shared.blocks;
    let (Some(w), Some(clump)) = (shared.world(), b.default_of("minecraft:resin_clump").map(|x| x.network_hash)) else { return };
    const BITS: &str = "multi_face_direction_bits";
    let read = |q: P| w.block_at(q, b, shared.air, shared.fallback_block);
    let water = |r: u32| matches!(state::short(b, r), "water" | "flowing_water") && state::get_i(b, r, "liquid_depth") == Some(0);
    let see = |q: P| match read(q) {
        None => Side::Shut,
        Some(r) if r == shared.air || water(r) => Side::Free(0),
        Some(r) => match state::short(b, r) {
            "resin_clump" => Side::Free(state::get_i(b, r, BITS).unwrap_or(0)),
            n if is_log(n) => Side::Log,
            _ => Side::Shut,
        },
    };
    let mut order = [0, 1, 2, 3, 4, 5];
    for i in (1..6).rev() {
        order.swap(i, rng.below(i as i32 + 1) as usize);
    }
    let dim = crate::game::dim::current();
    for (q, bit) in resin(p, &order, rng.range(2, 3) as usize, see) {
        let Some(old) = read(q) else { continue };
        let has = state::get_i(b, old, BITS).filter(|_| state::short(b, old) == "resin_clump").unwrap_or(0);
        let new = state::set(b, clump, &[(BITS, V::I(has | bit))]);
        if kb::guard(shared, dim, q, new, kb::GROW, &|| kb::blk(dim, p, heart), || w.set_block(q, new, b, shared.air, shared.fallback_block)) != Some(true) {
            continue;
        }
        out.broadcast(sessions, &pk::update_block(q, new), None);
        // 水源のマスなら、水を含んだ塊
        if water(old) && w.set_block_layer(q, 1, old, b, shared.air, shared.fallback_block) {
            out.broadcast(sessions, &crate::game::ticking::update_block(q, old, 1), None);
        }
        out.broadcast(sessions, &mob_sound_x("place", q.map(|v| v as f32), new as i32, ""), None);
    }
}

/// k 回目（0〜9）の音の、クリーキングから心臓までの間の割合
fn trail_part(k: i32) -> f32 {
    0.2 + 0.08 * k as f32
}

/// 粒の知らせ: 心臓へ向かう灰色の数と、クリーキングへ向かう橙の数。クリーキングは体の真ん中、心臓はマスの角
fn dots(center: [f32; 3], p: P, to_heart: i32, to_mob: i32) -> Vec<u8> {
    let f = |v: f32| Value::Float(v);
    pk::level_event_generic(
        9816,
        &[
            ("CreakingAmount", Value::Int(to_mob)),
            ("CreakingX", f(center[0])),
            ("CreakingY", f(center[1])),
            ("CreakingZ", f(center[2])),
            ("HeartAmount", Value::Int(to_heart)),
            ("HeartX", f(p[0] as f32)),
            ("HeartY", f(p[1] as f32)),
            ("HeartZ", f(p[2] as f32)),
        ],
    )
}

/// 出る所。5 回まで、横 ±16 のマスを選び、心臓の 8 上から 8 下へ見て、床の上の空いたマスを探す。床は上の面が全部ある物で、葉は除く
/// （ガラス・足場はよい）。足元のマスに当たりが無ければよく（ボタンや粉はよい・じゅうたんはだめ）、水の中でも出る。体の箱は下の 2 マスだけ見る
fn place(t: &mut Terrain, sh: &Shared, p: P, rng: &mut Rng) -> Option<[f32; 3]> {
    (0..TRIES).find_map(|_| {
        let (x, z) = (p[0] + rng.range(-REACH, REACH), p[2] + rng.range(-REACH, REACH));
        let y = (-TALL..=TALL).rev().map(|k| p[1] + k).find(|&y| {
            let floor = [x, y - 1, z];
            t.walk_boxes(sh, [x, y, z]).is_empty() && t.boxes(sh, floor).iter().any(|c| c[4] >= 1.0 && c[0] <= 0.0 && c[2] <= 0.0 && c[3] >= 1.0 && c[5] >= 1.0) && {
                let b = t.block(sh, floor);
                !state::short(&sh.blocks, b).contains("leaves")
            }
        })?;
        let at = [x as f32 + 0.5, y as f32, z as f32 + 0.5];
        (!physics::in_lava(t, sh, at) && physics::box_free(t, sh, at, 0.9, 2.0)).then_some(at)
    })
}

/// 毎 tick（newmob::tick から。edits = watch::vib_take の変化）
#[allow(clippy::too_many_arguments)]
pub fn tick(m: &mut Mobs, sp: &Spots, hs: &mut Hearts, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, edits: &[(i32, P, u32, u32)], difficulty: i32) {
    let now = m.tick;
    // 無くなった心臓。チャンクを忘れただけなら、クリーキングはそのまま（記録の HomePos でつながり直す）
    let gone: Vec<(i32, P)> = hs.at.keys().filter(|k| sp.at.get(*k) != Some(&Kind::Heart)).copied().collect();
    for k in gone {
        link(k, None);
        let mob = hs.at.remove(&k).and_then(|h| h.mob);
        if sp.known(k.0, k.1).is_some() {
            if let Some(mb) = mob.and_then(|r| m.list.get_mut(&r)).filter(|x| x.dead.is_none()) {
                twitch(mb, TWITCH);
            }
        }
    }
    // 新しい心臓（spots.rs が調べるのは 20 tick に 1 回。置かれた物は edits で分かる）
    if now % 20 == 2 || edits.iter().any(|e| sp.at.get(&(e.0, e.1)) == Some(&Kind::Heart)) {
        for k in sp.all(Kind::Heart) {
            let placed = edits.iter().any(|e| (e.0, e.1) == k);
            hs.at.entry(k).or_insert(Heart { mob: None, chunk: (0, 0), at: now + if placed { WAIT } else { LOADED }, awake: false, trail: 0, center: [0.0; 3] });
        }
    }
    if hs.at.is_empty() {
        return;
    }
    let night = night(shared.time.load(std::sync::atomic::Ordering::Relaxed));
    let turned = hs.night.replace(night) != Some(night);
    let may = difficulty > 0 && shared.body.gamerules.bool("domobspawning");
    for (&(d, p), h) in hs.at.iter_mut() {
        let _dim = crate::game::dim::enter(d);
        let Some(w) = shared.world() else { continue };
        let read = |q: P| w.block_at(q, &shared.blocks, shared.air, shared.fallback_block);
        // 状態（夜と昼が替わった・心臓が替わった・1 秒に 1 回）。隣の原木の変化は ticking/plants.rs
        if turned || (now as i64 + (p[0] + p[1] + p[2]) as i64).rem_euclid(20) == 0 || edits.iter().any(|e| (e.0, e.1) == (d, p)) {
            let Some(rid) = read(p).filter(|&r| state::short(&shared.blocks, r) == "creaking_heart") else { continue };
            let is = state::get_s(&shared.blocks, rid, "creaking_heart_state");
            let to = want(&shared.blocks, rid, p, read, night && d == 0, h.mob.is_some()).or(is);
            if let Some(s) = to.filter(|_| to != is) {
                put_block(shared, sessions, out, p, state::set(&shared.blocks, rid, &[("creaking_heart_state", V::S(s))]));
            }
            let awake = to == Some("awake");
            if awake && !h.awake {
                h.at = h.at.max(now + WAIT);
            }
            h.awake = awake;
        }
        // 出しているクリーキング。遠くのチャンクと一緒に手放されただけなら、戻るのを待つ
        let mut hit = false;
        if let Some(r) = h.mob {
            if let Some(x) = m.list.get_mut(&r).filter(|x| x.dim == d && x.ai.x.home == Some(p)) {
                hit = std::mem::take(&mut x.ai.x.flag);
                (h.chunk, h.center) = (x.chunk(), x.center());
                let v = level(far(x.pos, base(p)));
                if linked((d, p)) != Some(v) {
                    link((d, p), Some(v));
                }
            } else if m.chunk_loaded(d, h.chunk) {
                (h.mob, h.at) = (None, now + AGAIN);
                link((d, p), None);
            }
        }
        // 1 体出す
        if h.mob.is_none() && h.awake && may && now >= h.at && super::spawner::someone_near(sessions, d, base(p), NEAR) {
            h.at = now + WAIT;
            let def = tables().find("minecraft:creaking");
            if let (Some(def), Some(at)) = (def, place(m.terrain_in(d), shared, p, rng)) {
                if !crate::script::kevents_dmg::spawn_before(def, at, d, "Spawner") {
                    let q = at.map(f32::floor);
                    out.broadcast(sessions, &pk::level_event(2004, q, 769), None);
                    let r = m.spawn_ex(shared, def, at, 0.0, true, Some("minecraft:entity_spawned_by_creaking_heart"));
                    if let Some(x) = m.list.get_mut(&r) {
                        x.ai.x.home = Some(p);
                        x.first_sounds.push(("creaking_heart_spawn", q));
                        (h.mob, h.chunk) = (Some(r), x.chunk());
                    }
                    out.broadcast(sessions, &mob_sound_x("creaking_heart_spawn", p.map(|v| v as f32), read(p).unwrap_or(0) as i32, ""), None);
                    if dbg() {
                        eprintln!("クリーキングの心臓: {p:?} が {at:?} に出した（tick {now}）");
                    }
                }
            }
        }
        // 傷の道: 当たった tick に灰色 20、次の tick から 50 回は両方に 1 つずつ、その次の tick から 10 tick ごとに音
        if h.trail > 0 {
            h.trail -= 1;
            if h.trail == TRAIL - 1 && h.awake {
                grow(shared, sessions, out, rng, p, read(p).unwrap_or(0));
            }
            if h.trail >= TRAIL / 2 {
                if let Some(x) = h.mob.and_then(|r| m.list.get(&r)) {
                    send_to(out, &x.viewers, &dots(h.center, p, 1, 1));
                }
            }
            if h.trail % 10 == 8 {
                let (k, c) = ((TRAIL - 2 - h.trail) / 10, base(p));
                let f = trail_part(k);
                let at = [h.center[0] + (c[0] - h.center[0]) * f, h.center[1] + (c[1] + 0.5 - h.center[1]) * f, h.center[2] + (c[2] - h.center[2]) * f];
                out.broadcast(sessions, &mob_sound_x("block.creaking_heart.trail", at, TRAIL_EXTRA[k as usize], ""), None);
            }
        } else if hit {
            h.trail = TRAIL;
            if let Some(x) = h.mob.and_then(|r| m.list.get(&r)) {
                send_to(out, &x.viewers, &dots(h.center, p, 20, 0));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comparator_like_bds() {
        // BDS 1.26.70.3（12/24 bp/KaroCh1）で、離して置いたクリーキングの強さ
        for (d, v) in [(3.0, 14), (6.0, 13), (9.0, 11), (12.0, 10), (15.0, 8), (18.0, 7), (21.0, 6), (24.0, 4), (27.0, 3), (30.0, 1), (32.0, 0), (33.0, 0)] {
            assert_eq!(level(d), v, "{d}");
        }
    }

    #[test]
    fn trail_numbers_follow_the_place() {
        for (k, &x) in TRAIL_EXTRA.iter().enumerate() {
            let f = trail_part(k as i32);
            assert!(((2.0 * f - 1.0) * 1000.0 - x as f32).abs() < 1.5, "{k}");
        }
        // 1 回の傷で、音は 10 回・粒は 50 回
        assert_eq!((0..TRAIL).filter(|t| t % 10 == 8).count(), TRAIL_EXTRA.len());
        assert_eq!((TRAIL / 2..TRAIL).count(), 50);
        assert_eq!((TRAIL - 2 - 98) / 10, 0);
        assert_eq!((TRAIL - 2 - 8) / 10, 9);
    }

    #[test]
    fn resin_fills_one_log_first() {
        let logs = [[0, 1, 0], [0, -1, 0], [0, 2, 0], [0, 3, 0]];
        let mut done: HashMap<P, i32> = HashMap::new();
        let see = |done: &HashMap<P, i32>, q: P| {
            if logs.contains(&q) {
                Side::Log
            } else if q == [0, 0, 0] {
                Side::Shut
            } else {
                Side::Free(done.get(&q).copied().unwrap_or(0))
            }
        };
        let order = [0, 1, 2, 3, 4, 5];
        // 上の原木の 4 つの面（北 4・東 8・南 16・西 32）が先
        let a = resin([0; 3], &order, 3, |q| see(&done, q));
        assert_eq!(a, vec![([0, 1, -1], 4), ([1, 1, 0], 8), ([0, 1, 1], 16)]);
        for (q, b) in a {
            *done.entry(q).or_insert(0) |= b;
        }
        // 次の傷: 残りの 1 面のあと、下の原木へ
        let b = resin([0; 3], &order, 2, |q| see(&done, q));
        assert_eq!(b[0], ([-1, 1, 0], 32));
        assert!(b[1].0[1] == -1 || b[1].0 == [0, -2, 0], "{b:?}");
        // 2 本先まで（心臓から 3 つ目の原木には付かない）
        let all = resin([0; 3], &order, 99, |q| see(&HashMap::new(), q));
        assert!(all.iter().all(|x| x.0[1] <= 2) && all.iter().any(|x| x.0[1] == 2), "{all:?}");
        // 原木が無ければ付かない
        assert!(resin([0; 3], &order, 3, |_| Side::Free(0)).is_empty());
    }

    #[test]
    fn states_by_logs_and_time() {
        let _ = crate::data::vanilla();
        let sh = crate::game::session::Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap());
        let b = &sh.blocks;
        let heart = state::of(b, "minecraft:creaking_heart", &[("pillar_axis", V::S("x"))]).unwrap();
        let log = |axis: &str, n: &str| state::of(b, n, &[("pillar_axis", V::S(axis))]).unwrap();
        let (x, z) = (log("x", "minecraft:pale_oak_log"), log("z", "minecraft:pale_oak_log"));
        let wood = log("x", "minecraft:stripped_pale_oak_wood");
        let two = |l: u32, r: u32| move |q: P| Some(if q == [1, 5, 0] { r } else if q == [-1, 5, 0] { l } else { 0 });
        let p = [0, 5, 0];
        assert_eq!(want(b, heart, p, two(x, wood), true, false), Some("awake"));
        assert_eq!(want(b, heart, p, two(x, wood), false, false), Some("dormant"));
        // 向きが合わない・片方が無い
        assert_eq!(want(b, heart, p, two(x, z), true, false), Some("uprooted"));
        assert_eq!(want(b, heart, p, two(x, sh.air), true, false), Some("uprooted"));
        // 出している間は、抜かれてもそのまま
        assert_eq!(want(b, heart, p, two(x, sh.air), true, true), Some("awake"));
        // 隣のチャンクがまだ無い
        assert_eq!(want(b, heart, p, |_| None, true, false), None);
        assert!(night(12600) && night(23400) && !night(12599) && !night(23401) && night(24000 * 3 + 18000));
    }
}
