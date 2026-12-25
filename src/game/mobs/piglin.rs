//! ピグリン（piglin.json）: 金の防具の人を襲わない・箱や金のブロックを壊されると怒る・落ちている金や防具を拾う。
//! 金の延べ棒を手で渡す交換と、眺め終わったあとの投げ方は barter.rs。
//!
//! どれも前の KDS には無く、金を着けていても襲い、金を落としても見向きもしなかった。
//! BDS 1.26.70.3 で測った（12/24 bp/KaroPg1〜Pg3。大人は弩と剣を分けて）:
//! - 金の防具を 1 つでも着けた人は狙わない。追われている途中で着けてもすぐやめ、脱ぐと約 28 tick でまた傷を受ける。
//!   着けていても、箱（チェスト・罠のチェスト・エンダーチェスト・銅のチェスト）を開けている間は狙う。樽・シュルカーボックス・ホッパー・かまどなどでは狙わない
//! - 金を着けた人に殴られると、殴られた者も 11〜13 先の仲間も 22 tick から 20 tick おきに殴る。殴られた者は 1000 tick たってもやめない
//! - 人が金のブロック・金の鉱石・きらめくブラックストーン・箱・樽・シュルカーボックスを壊すと、16 以内の者が（壁の向こうでも・金を着けていても）襲う。
//!   ホッパー・金の感圧板・鐘・鉄鉱石・石では怒らない
//! - 拾う: 9.5 先へは行き 10.5 先へは行かない。速さ 0.8 倍・横 1.7 ほどで拾う。人を襲うより先。殴られてから 20 秒は拾わない。
//!   - 金の延べ棒は 1 つ左手に持って 160 tick 眺め、交換の品を投げる。続けて次を拾う（4 つなら 40・200・365・525 tick 目に拾った）。
//!     眺めている間に殴ると、その 1 つは戻らない。倒すと落とす
//!   - ほかの金の物（表は golden）も 1 つずつ 160 tick 眺めて、身に着けるか持ち物（8 枠）へしまう。金塊はあるだけしまい、豚肉はあるだけ食べる
//!   - 防具・剣は、今より良いとき（表は rank）だけその場で身に着ける
//!   - 子は交換しない。眺めた物は手に持ち、手がふさがると、しまえる防具と武器のほかは拾わない
//! - 拾った物は倒されると全部落とす（子も）
//! - 狩り（bp/KaroPg4）: 大人は、出てから 30〜120 秒たつと 16 以内の見えるホグリンの大人を襲う（剣は 5 回・弩は 10 回ほどで倒す）。
//!   休みの間と、相手が子のときは襲わない。ウィザースケルトンはいつでも襲う（mobfight.rs）

use super::ai::{self, Ctx};
use super::gear;
use super::*;
use crate::game::items::Tables;

pub const ID: &str = "minecraft:piglin";
/// 怒りの長さ（minecraft:angry の duration 30 秒）
const ANGRY: u64 = 600;
/// 殴られたあと物を拾わない長さ（cooldown_after_being_attacked 20 秒）
const HURT_COOLDOWN: u64 = 400;
/// 狩りの休み（attack_cooldown の 30〜120 秒）: いちばん短い長さと、足す幅
const REST: (u64, u64) = (600, 1801);
/// 物を見つける広さと、手が届く横の近さ
const SEE: f32 = 10.0;
const REACH: f32 = 1.7;
/// 取りに行くのをあきらめるまでと、あきらめてから次に探すまで（届かない所の物を追い続けない。BDS とは比べていない）
const GIVE_UP: u64 = 200;
/// 持ち物の枠（minecraft:inventory の inventory_size）
pub const SLOTS: usize = 8;
/// 眺める時間（admire_item の duration 8 秒）
const ADMIRE_TICKS: u64 = 160;
/// X.admire に入れる「殴られて、眺めるのをやめた」の印（始まりの age ではあり得ない小ささ）
pub(super) const STOPPED: u64 = 1;

/// ピグリンだけの状態（newmob.rs の X に 1 つ）
#[derive(Clone, Copy, Default, Debug)]
pub struct Pig {
    /// 殴られた。この age までは物を拾わず、交換もしない
    hurt_until: u64,
    /// 殴った人を狙い続けている（見失うまで）
    grudge: bool,
    /// 取りに行く物（落ちている物の番号・位置・歩き始めた age）
    to: Option<(u64, [f32; 3], u64)>,
    /// 取れなかった。この age までは探さない
    skip_until: u64,
    /// 狩りの休みが終わる age（0 = まだ決めていない）
    rest_until: u64,
    /// 怒っている間（この age まで）は、休みに入らず続けて狩る
    hot_until: u64,
    /// いまの相手: 自分で見つけて仲間へ知らせた・仲間に知らされた
    called: Called,
}

#[derive(Clone, Copy, Default, Debug, PartialEq)]
enum Called {
    #[default]
    No,
    Found,
    Told,
}

/// 人を狙い始めた者（番号・相手）。tick でまとめて仲間へ知らせる
static CALLS: std::sync::Mutex<Vec<(u64, ConnId)>> = std::sync::Mutex::new(Vec::new());

/// 知らせが届く広さ（minecraft:angry の broadcast_range 16。広げ方はゾンビピグリンで測った箱: critters::tick）
pub(super) fn near(a: [f32; 3], b: [f32; 3], r: f32) -> bool {
    (a[0] - b[0]).abs() <= r + 0.6 && (a[2] - b[2]).abs() <= r + 0.6 && (a[1] - b[1]).abs() <= r + 1.9
}

/// 怒っているか、仲間に知らされて向かっている（ai::lost: 16 より遠くても忘れない）
pub(super) fn stubborn(m: &Mob) -> bool {
    m.def().id == ID && (m.ai.angry_until > m.age || m.ai.x.pig.grudge || m.ai.x.pig.called == Called::Told)
}

/// 嫌いな相手から離れきった（avoid_mob_type の on_escape_event の become_calm_event: angry を外して、また狩りの休みに入る）
pub(super) fn calm_down(m: &mut Mob) {
    m.ai.target = None;
    m.ai.angry_until = 0;
    let p = &mut m.ai.x.pig;
    p.grudge = false;
    p.called = Called::No;
    p.hot_until = 0;
    p.rest_until = 0;
}

/// ホグリンを狩るところか（mobfight.rs から）
pub(super) fn hunts(m: &Mob) -> bool {
    let p = &m.ai.x.pig;
    !m.is_baby() && p.rest_until != 0 && (m.age < p.hot_until || m.age >= p.rest_until)
}

/// その人を狙ってよいか（ピグリンのほかはいつでも）
pub(super) fn may_hunt(m: &Mob, p: &PlayerView) -> bool {
    !p.gold || p.guarded || m.def().id != ID || m.ai.angry_until > m.age || (m.ai.x.pig.grudge && m.ai.target == Some(p.id))
}

/// 金の防具を 1 つでも着けているか（バニラの 4 つだけ。piglin.json の has_equipment）
pub(super) fn wears_gold(armor: &[Option<Stack>], t: &Tables) -> bool {
    const G: [&str; 4] = ["minecraft:golden_helmet", "minecraft:golden_chestplate", "minecraft:golden_leggings", "minecraft:golden_boots"];
    armor.iter().take(4).zip(G).any(|(a, n)| a.as_ref().is_some_and(|a| t.name(a.id) == n))
}

/// 開けているとピグリンが怒る箱か。名前が chest で終わるのは、チェスト・罠のチェスト・エンダーチェスト・銅のチェスト
pub(super) fn guarded_box(shared: &Shared, dim: i32, p: [i32; 3]) -> bool {
    let _dim = crate::game::dim::enter(dim);
    let Some(h) = shared.world().and_then(|w| w.block_at(p, &shared.blocks, shared.air, shared.fallback_block)) else { return false };
    shared.blocks.by_hash(h).is_some_and(|b| b.name.ends_with("chest"))
}

/// 物を取りに行く・殴られた子が逃げる（ai::think から）。人を襲うより先。動きを決めたら true
pub(super) fn think(m: &mut Mob, c: &mut Ctx) -> bool {
    match m.ai.target {
        None => {
            m.ai.x.pig.grudge = false;
            m.ai.x.pig.called = Called::No;
        }
        // 人を見つけた（on_target_acquired の become_angry_event）: 仲間へ知らせ、知らされた者もまた知らせる。
        // BDS 1.26.70.3（12/24 bp/KaroRg1・KaroPg4）: 人のまわり 9〜35 に並べた 14 体が、16 より遠い者もほとんど同じ時に向いた。前は見つけた者だけ
        Some(p) if m.ai.x.pig.called == Called::No && !m.is_baby() => {
            m.ai.x.pig.called = Called::Found;
            if let Ok(mut v) = CALLS.lock() {
                v.push((m.rid, p));
            }
        }
        _ => {}
    }
    // 狩りの休み。人でもモブでも、狙い始めると 30 秒怒り（on_target_acquired）、冷めるとまた休む（become_calm_event の attack_cooldown）
    let (age, p) = (m.age, &mut m.ai.x.pig);
    if p.rest_until == 0 {
        p.rest_until = age + REST.0 + c.rng.next() % REST.1;
    } else if m.ai.target.is_some() && age >= p.hot_until && age >= p.rest_until {
        p.hot_until = age + ANGRY;
        p.rest_until = p.hot_until + REST.0 + c.rng.next() % REST.1;
    }
    if m.is_baby() && m.ai.panic_until > m.age {
        // piglin_baby の behavior.panic（speed_multiplier 1.1）
        if m.ai.goal.is_none() {
            if let Some(pt) = ai::random_spot(m, c, 5, 4) {
                ai::stroll_to(m, c, pt, 1.1);
            }
        }
        return true;
    }
    let Some((_, to, _)) = m.ai.x.pig.to else { return false };
    m.ai.look_at = Some(to);
    ai::go_to(m, c, to, 0.8);
    true
}

/// 殴られた・撃たれた（Mob::hurt から。相手は問わない）
pub(super) fn attacked(m: &mut Mob) {
    m.ai.x.pig.hurt_until = m.age + HURT_COOLDOWN;
    m.ai.x.pig.to = None;
    if m.ai.x.admire != 0 {
        m.ai.x.admire = STOPPED;
    }
}

/// 殴られてから 20 秒たっていない（barter.rs: 渡された金も受け取らない）
pub(super) fn sore(m: &Mob) -> bool {
    m.age < m.ai.x.pig.hurt_until
}

/// 人に殴られた（ai::on_hurt から）: 大人は仲間と怒り、子は逃げる
pub(super) fn on_hurt(m: &mut Mob, by: Option<ConnId>, rng: &mut Rng) {
    if m.is_baby() {
        m.ai.target = None;
        m.ai.panic_until = m.age + 60 + (rng.next() % 40);
        m.ai.goal = None;
        m.ai.path.clear();
        return;
    }
    let Some(p) = by else { return };
    m.ai.angry_until = m.age + ANGRY;
    m.ai.x.pig.grudge = true;
    if m.health > 0.0 && m.dead.is_none() {
        super::critters::broadcast_anger(m.rid, p, 16.0, m.pos);
    }
}

/// 壊すと怒るブロックか（piglin.json の block_sensor）
fn precious(name: &str) -> bool {
    let n = name.trim_start_matches("minecraft:");
    matches!(n, "gold_block" | "gilded_blackstone" | "nether_gold_ore" | "deepslate_gold_ore" | "raw_gold_block" | "gold_ore" | "chest" | "trapped_chest" | "ender_chest" | "barrel")
        || n.ends_with("copper_chest")
        || n.ends_with("shulker_box")
}

/// 人がブロックを壊した（players.rs から）: 16 以内の大人が、いちばん近い人を襲う（見えていなくても）
pub fn broke(m: &mut Mobs, sessions: &HashMap<ConnId, Session>, name: &str, p: [i32; 3], dim: i32) {
    if !precious(name) {
        return;
    }
    let at = [p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5];
    let men: Vec<(ConnId, [f32; 3])> = sessions
        .iter()
        .filter(|(_, s)| s.state == State::InGame && s.dim == dim && !s.dead && s.health > 0.0 && matches!(s.game_mode, 0 | 2))
        .map(|(&id, s)| (id, s.position))
        .collect();
    for x in m.list.values_mut() {
        if x.dim != dim || x.dead.is_some() || x.def().id != ID || x.is_baby() || ai::dist2(x.pos, at) > 256.0 {
            continue;
        }
        let pos = x.pos;
        let who = men.iter().map(|q| (q.0, ai::dist2(q.1, pos))).filter(|q| q.1 <= 256.0).min_by(|a, b| a.1.total_cmp(&b.1));
        let Some((who, _)) = who else { continue };
        x.ai.angry_until = x.age + ANGRY;
        if x.ai.target != Some(who) {
            x.ai.target = Some(who);
            x.ai.attack_cd = x.ai.attack_cd.max(20);
            x.ai.goal = None;
        }
    }
}

// ---- 拾う ----

/// 眺める金の物（shareables の admire。金の延べ棒は別）
const GOLDEN: [&str; 27] = [
    "golden_sword",
    "golden_spear",
    "golden_axe",
    "golden_hoe",
    "golden_pickaxe",
    "golden_shovel",
    "golden_helmet",
    "golden_chestplate",
    "golden_leggings",
    "golden_boots",
    "golden_apple",
    "enchanted_golden_apple",
    "golden_carrot",
    "gold_block",
    "raw_gold",
    "gold_ore",
    "nether_gold_ore",
    "deepslate_gold_ore",
    "raw_gold_block",
    "gilded_blackstone",
    "golden_horse_armor",
    "golden_nautilus_armor",
    "bell",
    "clock",
    "glistering_melon_slice",
    "light_weighted_pressure_plate",
    "golden_dandelion",
];

/// 良さの順（shareables の priority。小さいほど良い）。拾わない物は None
fn rank(name: &str) -> Option<i32> {
    let n = name.trim_start_matches("minecraft:");
    if n == "gold_ingot" {
        return Some(1);
    }
    if n == "gold_nugget" || n == "crossbow" || GOLDEN.contains(&n) {
        return Some(2);
    }
    match n {
        "porkchop" | "cooked_porkchop" => return Some(3),
        "elytra" => return Some(8),
        "shield" | "carved_pumpkin" | "turtle_helmet" | "skeleton_skull" | "wither_skeleton_skull" | "zombie_head" | "player_head" | "creeper_head" | "dragon_head" => return Some(9),
        _ => {}
    }
    let (mat, kind) = n.split_once('_')?;
    let weapon = matches!(kind, "sword" | "spear");
    if !weapon && !matches!(kind, "helmet" | "chestplate" | "leggings" | "boots") {
        return None;
    }
    match (mat, weapon) {
        ("netherite", _) => Some(3),
        ("diamond", _) => Some(4),
        ("iron", _) => Some(5),
        ("chainmail", false) | ("copper", true) => Some(6),
        ("copper", false) | ("stone", true) => Some(7),
        ("leather", false) | ("wooden", true) => Some(8),
        _ => None,
    }
}

/// 拾うことのある物の番号（落ちている物をなめるとき、名前を比べない）
fn ids(t: &Tables) -> &'static HashSet<i16> {
    static IDS: std::sync::OnceLock<HashSet<i16>> = std::sync::OnceLock::new();
    IDS.get_or_init(|| {
        let mut v: Vec<String> = GOLDEN.iter().map(|n| n.to_string()).collect();
        v.extend(["gold_ingot", "gold_nugget", "crossbow", "porkchop", "cooked_porkchop", "elytra", "shield", "carved_pumpkin", "turtle_helmet"].map(String::from));
        v.extend(["skeleton_skull", "wither_skeleton_skull", "zombie_head", "player_head", "creeper_head", "dragon_head"].map(String::from));
        for mat in ["netherite", "diamond", "iron", "chainmail", "copper", "leather", "stone", "wooden"] {
            for kind in ["helmet", "chestplate", "leggings", "boots", "sword", "spear"] {
                v.push(format!("{mat}_{kind}"));
            }
        }
        v.iter().filter(|n| rank(n).is_some()).filter_map(|n| t.by_name(&format!("minecraft:{n}"))).map(|i| i.id).collect()
    })
}

/// 拾った物の扱い
#[derive(Clone, Copy, PartialEq, Debug)]
enum Want {
    /// 1 つ持って眺める（終わりは barter.rs）
    Admire,
    /// あるだけしまう（金塊）
    Keep,
    /// あるだけ食べる（豚肉）
    Eat,
    /// 1 つ身に着ける
    Wear,
}

/// 金の武器か（手がふさがっていても、しまうために拾う）
fn golden_weapon(n: &str) -> bool {
    matches!(n, "golden_sword" | "golden_spear" | "golden_axe" | "golden_hoe" | "golden_pickaxe" | "golden_shovel")
}

/// この物が欲しいか
fn wants(m: &Mob, st: &Stack, t: &Tables) -> Option<Want> {
    let name = t.name(st.id);
    let r = rank(name)?;
    let n = name.trim_start_matches("minecraft:");
    if matches!(n, "porkchop" | "cooked_porkchop") {
        return Some(Want::Eat);
    }
    let slot = gear::slot_of(st, t);
    let better = m.slot(slot).is_none_or(|c| rank(t.name(c.id)).is_none_or(|q| r < q));
    if n == "gold_ingot" && !m.is_baby() {
        return Some(Want::Admire);
    }
    if r <= 2 && n != "crossbow" {
        // 手がふさがった子は、武器と防具のほかを拾わない。しまう所が無ければ拾わない
        let hand_full = m.is_baby() && slot == gear::MAIN && !golden_weapon(n);
        if !better && (hand_full || !room(m, st, t)) {
            return None;
        }
        return Some(if n == "gold_nugget" { Want::Keep } else { Want::Admire });
    }
    better.then_some(Want::Wear)
}

/// 持ち物に入るか
fn room(m: &Mob, st: &Stack, t: &Tables) -> bool {
    let Some(v) = m.inv.as_ref() else { return true };
    v.len() < SLOTS || v.iter().any(|q| q.as_ref().is_none_or(|q| q.same_kind(st) && q.count < t.max_count(q.id)))
}

/// 持ち物へ入れる。返すのは入らなかった分
fn put(m: &mut Mob, mut st: Stack, t: &Tables) -> Option<Stack> {
    let v = m.inv.get_or_insert_with(Vec::new);
    if v.len() < SLOTS {
        v.resize(SLOTS, None);
    }
    for q in v.iter_mut().flatten() {
        if st.count > 0 && q.same_kind(&st) {
            let add = t.max_count(q.id).saturating_sub(q.count).min(st.count);
            q.count += add;
            st.count -= add;
        }
    }
    if st.count == 0 {
        return None;
    }
    match v.iter_mut().find(|q| q.is_none()) {
        Some(e) => {
            *e = Some(st);
            None
        }
        None => Some(st),
    }
}

/// 身に着けるか、持ち物へしまう。身に着けた物は倒されたら必ず落とす。返すのは足もとに落とす物（外した物・入らなかった分）
pub(super) fn store(m: &mut Mob, st: Stack, t: &Tables, out: &mut Outbox) -> Option<Stack> {
    let slot = gear::slot_of(&st, t);
    let r = rank(t.name(st.id)).unwrap_or(99);
    let old = m.slot(slot).cloned();
    if old.as_ref().is_some_and(|c| rank(t.name(c.id)).is_some_and(|q| r >= q)) {
        return put(m, st, t);
    }
    m.set_slot(slot, Some(st));
    m.gear_mut().picked |= 1 << slot;
    m.persistent = true;
    gear::refresh(m, t);
    if slot == gear::MAIN {
        send_to(out, &m.viewers, &crate::game::inventory::mob_equipment(m.rid, &m.equipment, 0, 0, t));
    } else {
        gear::send(m, out, t);
    }
    old
}

/// 左手に持って眺め始める（BDS: MobEquipment の slot 1・window 119。武器は持ったまま）
pub(super) fn admire(m: &mut Mob, st: Stack, shared: &Shared, out: &mut Outbox) {
    let some = Some(st);
    send_to(out, &m.viewers, &crate::game::inventory::mob_equipment(m.rid, &some, 1, 119, &shared.tables));
    send_to(out, &m.viewers, &said(m, "admire", m.eye()));
    m.gear_mut().off = some;
    m.ai.x.admire = m.age + ADMIRE_TICKS;
    m.ai.x.pig.to = None;
    m.ai.goal = None;
    m.ai.path.clear();
    super::barter::started();
}

/// 読み込んだピグリンが左手に物を持っていたら、眺め直す（眺めている途中で保存された）
pub(super) fn loaded(m: &mut Mob) {
    if m.def().id == ID && m.gear.as_ref().is_some_and(|g| g.off.is_some()) {
        m.ai.x.admire = m.age + ADMIRE_TICKS;
        super::barter::started();
    }
}

/// 倒された: 眺めていた物も落とす（持ち物と一緒に ride::drop_contents が落とす）
pub(super) fn died(m: &mut Mob) {
    m.ai.x.admire = 0;
    if let Some(o) = m.gear.as_mut().and_then(|g| g.off.take()) {
        m.inv.get_or_insert_with(Vec::new).push(Some(o));
    }
}

/// 落ちている物を拾う。先に wants を確かめてある
fn take(m: &mut Mob, irid: u64, shared: &Shared, ents: &mut Entities, sessions: &HashMap<ConnId, Session>, out: &mut Outbox) {
    let t = &shared.tables;
    let Some(w) = ents.items.get(&irid).and_then(|it| wants(m, &it.stack, t)) else { return };
    let Some(it) = ents.items.get_mut(&irid) else { return };
    let at = it.pos;
    let n = if matches!(w, Want::Keep | Want::Eat) { it.stack.count } else { 1 };
    let mut st = it.stack.clone();
    st.count = n;
    st.stack_id = 0;
    if it.stack.count > n {
        // 残りは同じ物のまま、数だけ減る（ActorEvent 69）
        it.stack.count -= n;
        let left = it.stack.count as i32;
        it.send_viewers(out, &pk::actor_event(irid, 69, left));
    } else {
        ents.items.remove(&irid);
        crate::script::events::owner_gone(irid);
        out.broadcast(sessions, &crate::game::entities::take_item_actor(irid, m.rid), None);
        out.broadcast(sessions, &pk::remove_actor(irid as i64), None);
    }
    if dbg() {
        eprintln!("ピグリン: {} が {} ×{n} を拾った（{w:?}）", m.rid, t.name(st.id));
    }
    let rest = match w {
        Want::Eat => None,
        Want::Admire => {
            admire(m, st, shared, out);
            None
        }
        Want::Keep | Want::Wear => store(m, st, t, out),
    };
    if let Some(r) = rest {
        ents.spawn_item(shared, sessions, out, r, at, [0.0, 0.2, 0.0], 10);
    }
}

/// 落ちている物を見つけて取りに行く・拾う（mod.rs の tick から。5 tick ごと）
/// 人を見つけた者から、16 以内の仲間へ（知らされた者からも）知らせる。もう誰かを狙っている者・子はそのまま
fn spread(m: &mut Mobs) {
    let mut calls = CALLS.lock().map(|mut v| std::mem::take(&mut *v)).unwrap_or_default();
    if calls.is_empty() {
        return;
    }
    let mut idle: Vec<(u64, [f32; 3], i32)> =
        m.list.values().filter(|x| x.def().id == ID && !x.is_baby() && x.dead.is_none() && x.health > 0.0 && x.ai.target.is_none()).map(|x| (x.rid, x.pos, x.dim)).collect();
    let mut n = 0;
    while let Some(&(from, p)) = calls.get(n) {
        n += 1;
        let Some((at, dim)) = m.list.get(&from).map(|f| (f.pos, f.dim)) else { continue };
        idle.retain(|&(rid, pos, d)| {
            if d != dim || !near(pos, at, 16.0) {
                return true;
            }
            if let Some(x) = m.list.get_mut(&rid) {
                x.ai.target = Some(p);
                x.ai.x.pig.called = Called::Told;
                x.ai.attack_cd = x.ai.attack_cd.max(20);
                x.ai.goal = None;
            }
            calls.push((rid, p));
            false
        });
    }
}

pub(super) fn tick(m: &mut Mobs, shared: &Shared, ents: &mut Entities, sessions: &HashMap<ConnId, Session>, out: &mut Outbox) {
    spread(m);
    if m.tick % 5 != 2 {
        return;
    }
    let t = &shared.tables;
    let want = ids(t);
    let lying: Vec<(u64, [f32; 3], i32)> = ents.items.values().filter(|it| it.pickup_delay == 0 && it.stack.count > 0 && want.contains(&it.stack.id)).map(|it| (it.rid, it.pos, it.dim)).collect();
    let pigs: Vec<u64> = m
        .list
        .values()
        .filter(|x| (!lying.is_empty() || x.ai.x.pig.to.is_some()) && x.dead.is_none() && x.health > 0.0 && x.def().id == ID)
        .map(|x| x.rid)
        .collect();
    for rid in pigs {
        let Some(x) = m.list.get(&rid) else { continue };
        let busy = x.ai.x.admire != 0 || sore(x) || x.age < x.ai.x.pig.skip_until || x.ai.x.flee_from.is_some() || x.rider.is_some() || x.mount.is_some() || x.viewers.is_empty();
        let near = lying
            .iter()
            .filter(|l| !busy && l.2 == x.dim && ai::dist2(l.1, x.pos) <= SEE * SEE)
            .filter(|l| ents.items.get(&l.0).is_some_and(|it| wants(x, &it.stack, t).is_some()))
            .min_by(|a, b| ai::dist2(a.1, x.pos).total_cmp(&ai::dist2(b.1, x.pos)))
            .copied();
        let Some(x) = m.list.get_mut(&rid) else { continue };
        let Some((irid, at, _)) = near else {
            if x.ai.x.pig.to.take().is_some() {
                x.ai.goal = None;
                x.ai.path.clear();
            }
            continue;
        };
        let (dx, dz) = (at[0] - x.pos[0], at[2] - x.pos[2]);
        if dx * dx + dz * dz <= REACH * REACH && (at[1] - x.pos[1]).abs() < 2.0 {
            x.ai.x.pig.to = None;
            x.ai.goal = None;
            x.ai.path.clear();
            let _dim = crate::game::dim::enter(x.dim);
            take(x, irid, shared, ents, sessions, out);
            continue;
        }
        let since = x.ai.x.pig.to.filter(|o| o.0 == irid).map_or(x.age, |o| o.2);
        if x.age > since + GIVE_UP {
            x.ai.x.pig.to = None;
            x.ai.x.pig.skip_until = x.age + GIVE_UP;
            x.ai.goal = None;
            x.ai.path.clear();
        } else {
            x.ai.x.pig.to = Some((irid, at, since));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rank_follows_piglin_json() {
        for (n, r) in [("gold_ingot", 1), ("gold_nugget", 2), ("clock", 2), ("golden_helmet", 2), ("netherite_sword", 3), ("diamond_boots", 4), ("chainmail_leggings", 6), ("copper_sword", 6), ("copper_helmet", 7), ("wooden_spear", 8), ("elytra", 8), ("dragon_head", 9)] {
            assert_eq!(rank(&format!("minecraft:{n}")), Some(r), "{n}");
        }
        for n in ["diamond", "iron_ingot", "iron_pickaxe", "stone", "chainmail_sword", "leather", "golden_rail", "piglin_head"] {
            assert_eq!(rank(&format!("minecraft:{n}")), None, "{n}");
        }
    }

    #[test]
    fn precious_blocks() {
        for n in ["gold_block", "barrel", "ender_chest", "waxed_oxidized_copper_chest", "undyed_shulker_box", "red_shulker_box"] {
            assert!(precious(&format!("minecraft:{n}")), "{n}");
        }
        for n in ["hopper", "bell", "light_weighted_pressure_plate", "iron_ore", "stone", "gold_wire"] {
            assert!(!precious(&format!("minecraft:{n}")), "{n}");
        }
    }
}
