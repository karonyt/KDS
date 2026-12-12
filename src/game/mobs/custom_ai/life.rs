//! 独自モブの暮らしの振る舞い（bp/entity/life.rs の Life）を動かす（12/12）。
//!
//! - step（custom_ai::move_goal から）: 振る舞い 1 つ。動いたら true（下の優先のものは動かない）。
//!   考えの中ではモブ 1 体しか触れないので、物・ブロック・入れ物を触ることは LOp に溜めて world で行う。
//! - world（custom_ai::world_tick から）: LOp を行う・取引の窓を開いている人の一覧・印（FlagsTwo）の後始末。
//! - give（custom_ai::interact から）: interact の admire・barter で、手の物を 1 つ受け取る。
//! - heard（sculk.rs から）: 振動（音符ブロックも）を覚える（investigate_suspicious_location・音符ブロックへ届ける）。
//!
//! 値: 引数の既定は BDS の既定（bp/entity/life.rs）。印の番号は統合版の ActorFlags（Eating 63・Sleeping 76・TradeInterest 78・
//! Celebrating 93・Admiring 94・PlayingDead 98・Croaking 101・EatMob 102・Sniffing 105・Sneezing 65・LayingEgg 60）。
//! 動きの細かい所（間合い・待ち時間）は BDS と突き合わせていない（コメントに「見当」と書いたもの）。

use super::*;
use crate::game::bp::entity::life::Life;
use crate::game::bp::entity::EntType;
use crate::game::blocks::state;
use std::collections::HashMap as Map;

/// 世界を触ること（world で行う）
#[derive(Debug, Clone)]
pub(super) enum LOp {
    /// 手の物を表と換えて投げる（barter）
    Barter { rid: u64, table: String },
    /// 手の物（all なら持ち物も）を投げる
    Toss { rid: u64, to: [f32; 3], all: bool },
    /// 表を振って落とす
    Loot { at: [f32; 3], table: String },
    /// 持ち物の防具・武器を空いた場所へ
    Equip { rid: u64 },
    /// 手の物を 1 つ減らす
    Consume { rid: u64 },
    /// ブロックを置く（griefing: mobgriefing を見る）
    Place { at: [i32; 3], name: String, grief: bool },
    /// ブロックの数の状態を変える
    State { at: [i32; 3], key: &'static str, val: i32, grief: bool },
    /// 実った作物を取って植え直す（持ち物へ）
    Harvest { rid: u64, at: [i32; 3] },
    /// 骨粉で育てる（持ち物の骨粉を 1 つ使う）
    Fertilize { rid: u64, at: [i32; 3] },
    /// 跳ねる（くしゃみに驚く）
    Jump { rid: u64 },
    /// 入れ物から取る・入れる
    Transport { rid: u64, at: [i32; 3], take: bool, max: u32 },
    /// コンポスターに持ち物の種を入れる
    Compost { rid: u64, at: [i32; 3] },
}

/// 花を差し出しているモブ（前の tick の分・今の tick の分・受け取られた・始めた）
pub(super) struct Offers {
    prev: Vec<(u64, i32, [f32; 3])>,
    now: Vec<(u64, i32, [f32; 3])>,
    taken: Vec<u64>,
    started: Vec<u64>,
}

thread_local! {
    static LOPS: RefCell<Vec<LOp>> = const { RefCell::new(Vec::new()) };
    /// 振る舞いごとの覚え（モブ, 振る舞いの番号）→ 4 つの数
    static MEM: RefCell<Map<(u64, usize), [u64; 4]>> = RefCell::new(Map::new());
    /// 立てた印（モブ → (印, 最後に立てた age)）
    static FLAGS: RefCell<Map<u64, Vec<(u32, u64)>>> = RefCell::new(Map::new());
    /// 取引の窓を開いている人（モブ → 人）
    static TRADERS: RefCell<Map<u64, ConnId>> = RefCell::new(Map::new());
    /// 振動（次元, 場所, 音符ブロックか, tick）
    static HEARD: RefCell<Vec<(i32, [f32; 3], bool, u64)>> = const { RefCell::new(Vec::new()) };
    /// 花を差し出しているモブ（前の tick の分）・今の tick の分・受け取られたモブ
    static OFFERS: RefCell<Offers> = const { RefCell::new(Offers { prev: Vec::new(), now: Vec::new(), taken: Vec::new(), started: Vec::new() }) };
}

fn lop(o: LOp) {
    LOPS.with(|q| {
        let mut q = q.borrow_mut();
        if q.len() < 4096 {
            q.push(o);
        }
    });
}

fn mem(rid: u64, i: usize) -> [u64; 4] {
    MEM.with(|m| m.borrow().get(&(rid, i)).copied().unwrap_or_default())
}

fn set_mem(rid: u64, i: usize, v: [u64; 4]) {
    MEM.with(|m| {
        m.borrow_mut().insert((rid, i), v);
    });
}

/// 印を立てる（この tick だけ。次の tick に立て直さなければ world が下ろす）
fn flag_on(m: &mut Mob, bit: u32) {
    super::super::newmob::set_flag(m, bit, true);
    let (rid, age) = (m.rid, m.age);
    FLAGS.with(|f| {
        let mut f = f.borrow_mut();
        let v = f.entry(rid).or_default();
        match v.iter_mut().find(|x| x.0 == bit) {
            Some(x) => x.1 = age,
            None => v.push((bit, age)),
        }
    });
}

fn stand(m: &mut Mob) {
    m.ai.goal = None;
    m.ai.path.clear();
}

fn blk(p: [f32; 3]) -> [i32; 3] {
    [p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32]
}

fn mid(q: [i32; 3]) -> [f32; 3] {
    [q[0] as f32 + 0.5, q[1] as f32, q[2] as f32 + 0.5]
}

fn secs(rng: &mut Rng, r: (f32, f32)) -> u64 {
    ((r.0 + rng.f32() * (r.1 - r.0).max(0.0)) * 20.0).max(0.0) as u64
}

fn sound(m: &Mob, c: &mut Ctx, s: Option<&'static str>) {
    if let Some(name) = s {
        c.actions.push(Action::Sound { mob: m.rid, name });
    }
}

fn fire(m: &mut Mob, c: &mut Ctx, t: &Option<crate::game::bp::entity::Trig>) {
    if let Some(t) = t {
        let mut w = wd!(c);
        custom::fire_trig(m, t, c.rng, &mut w);
    }
}

fn pass(m: &mut Mob, c: &mut Ctx, f: &F) -> bool {
    if matches!(f, F::True) {
        return true;
    }
    let mut w = wd!(c);
    custom::check(m, f, c.rng, &mut w)
}

fn pass_other(m: &mut Mob, c: &mut Ctx, f: &F, o: &Snap) -> bool {
    let mut w = wd!(c);
    w.other = Some(o.clone());
    custom::check(m, f, c.rng, &mut w)
}

fn matches_types(m: &mut Mob, c: &mut Ctx, types: &[EntType], o: &Snap) -> bool {
    let dd = d2(o.pos, m.pos);
    types.iter().any(|t| dd <= t.max_dist * t.max_dist && t.fams.as_ref().is_none_or(|f| f.iter().any(|x| o.is_family(molang::sym_str(*x)))) && pass_other(m, c, &t.filters, o))
}

/// 1 日の時刻（0〜24000）
fn day_time(c: &Ctx) -> i64 {
    c.sh.time.load(std::sync::atomic::Ordering::Relaxed).rem_euclid(24000)
}

fn block_name<'a>(c: &mut Ctx<'a>, q: [i32; 3]) -> Option<(&'a str, u32)> {
    let sh: &'a Shared = c.sh;
    let h = c.t.block(sh, q);
    sh.blocks.by_hash(h).map(|b| (b.name.as_str(), h))
}

/// 近い順にブロックを探す（1 回 800 ブロックまで）
fn find_block<'a>(c: &mut Ctx<'a>, from: [f32; 3], r: i32, h: i32, mut ok: impl FnMut(&mut Ctx, [i32; 3], &str, u32) -> bool) -> Option<[i32; 3]> {
    let p = blk(from);
    let mut n = 0;
    for rr in 0..=r {
        for dx in -rr..=rr {
            for dz in -rr..=rr {
                if dx.abs() != rr && dz.abs() != rr {
                    continue;
                }
                for dy in -h..=h {
                    n += 1;
                    if n > 800 {
                        return None;
                    }
                    let q = [p[0] + dx, p[1] + dy, p[2] + dz];
                    let Some((name, hash)) = block_name(c, q) else { continue };
                    if ok(c, q, name, hash) {
                        return Some(q);
                    }
                }
            }
        }
    }
    None
}

fn hand_name(m: &Mob, c: &Ctx) -> Option<String> {
    m.equipment.as_ref().filter(|s| !s.is_empty()).map(|s| c.sh.tables.name(s.id).to_string())
}

fn inv_has(m: &Mob, c: &Ctx, name: &str) -> bool {
    m.inv.iter().flatten().flatten().any(|s| s.count > 0 && c.sh.tables.name(s.id) == name)
}

/// 作物の実り（名前, 状態の名前, 実りの値）
fn crop(name: &str) -> Option<(&'static str, i32)> {
    Some(match name {
        "minecraft:wheat" | "minecraft:carrots" | "minecraft:potatoes" => ("growth", 7),
        "minecraft:beetroot" => ("growth", 7),
        _ => return None,
    })
}

const WORKSTATIONS: &[&str] = &[
    "minecraft:composter", "minecraft:barrel", "minecraft:blast_furnace", "minecraft:brewing_stand", "minecraft:cartography_table", "minecraft:cauldron", "minecraft:fletching_table",
    "minecraft:grindstone", "minecraft:lectern", "minecraft:loom", "minecraft:smithing_table", "minecraft:smoker", "minecraft:stonecutter_block",
];

/// 振る舞い 1 つ。動いたら true
pub(super) fn step(m: &mut Mob, c: &mut Ctx, x: &X, g: &Life, i: usize, running: bool) -> bool {
    let age = m.age;
    let rid = m.rid;
    let d = m.def();
    match g {
        // 手の物を眺める（admire_item の duration 秒）。眺め終わると barter があれば換える
        Life::Admire { sound: s, interval, on_start, on_stop } => {
            let mut st = mem(rid, i);
            let hand = hand_name(m, c);
            let Some(hand) = hand else {
                if st[0] != 0 {
                    set_mem(rid, i, [0; 4]);
                }
                return false;
            };
            // st[0]: 終わりの age（0 = まだ・1 = この物は眺め終わった）
            if st[0] == 0 {
                let admired = x.shareables.as_ref().and_then(|sh| sh.find(&hand)).is_some_and(|s| s.admire) || st[3] == 1;
                let hurt_ok = x.life.admire.is_none_or(|(_, cd)| m.bpx.as_ref().is_none_or(|b| b.hurt_at == 0 || b.hurt_at + (cd * 20.0) as u64 <= age));
                if !admired || !hurt_ok {
                    return false;
                }
                let dur = x.life.admire.map(|a| a.0).unwrap_or(10.0);
                st = [age + (dur * 20.0) as u64, age, 0, 0];
                set_mem(rid, i, st);
                fire(m, c, on_start);
            }
            if st[0] == 1 {
                return false;
            }
            if age >= st[0] {
                set_mem(rid, i, [1, 0, 0, 0]);
                fire(m, c, on_stop);
                if x.goals.iter().any(|g| matches!(g.kind, GoalKind::Life(Life::Barter))) {
                    if let Some((table, _)) = x.life.barter.as_ref() {
                        lop(LOp::Barter { rid, table: table.clone() });
                    }
                }
                return false;
            }
            stand(m);
            flag_on(m, 94);
            if age >= st[1] {
                sound(m, c, *s);
                st[1] = age + secs(c.rng, *interval).max(20);
                set_mem(rid, i, st);
            }
            true
        }
        // 眺める振る舞いが無いとき: 交換の物を持ったらすぐ換える
        Life::Barter => {
            if x.goals.iter().any(|g| matches!(g.kind, GoalKind::Life(Life::Admire { .. }))) {
                return false;
            }
            let (Some(hand), Some((table, cd))) = (hand_name(m, c), x.life.barter.as_ref()) else { return false };
            let ok = x.shareables.as_ref().and_then(|sh| sh.find(&hand)).is_some_and(|s| s.barter) || mem(rid, i)[3] == 1;
            if !ok || m.bpx.as_ref().is_some_and(|b| b.hurt_at != 0 && b.hurt_at + (cd * 20.0) as u64 > age) {
                return false;
            }
            set_mem(rid, i, [0; 4]);
            lop(LOp::Barter { rid, table: table.clone() });
            true
        }
        // 祝う: 足されたら duration 秒、跳ねて鳴く。終わったら on_celebration_end_event
        Life::Celebrate { sound: s, duration, jump, sound_iv, fireworks, on_end } => {
            let mut st = mem(rid, i);
            if st[0] == 0 {
                st = [age + (*duration * 20.0) as u64, age + secs(c.rng, *jump), age + secs(c.rng, *sound_iv), age + fireworks.map(|f| secs(c.rng, f)).unwrap_or(u64::MAX)];
            }
            if age >= st[0] {
                set_mem(rid, i, [0; 4]);
                fire(m, c, on_end);
                return false;
            }
            stand(m);
            flag_on(m, 93);
            if age >= st[1] && m.on_ground {
                m.vel[1] = 0.42;
                st[1] = age + secs(c.rng, *jump).max(1);
            }
            if age >= st[2] {
                sound(m, c, *s);
                st[2] = age + secs(c.rng, *sound_iv).max(1);
            }
            if age >= st[3] {
                // 花火は打たない（音だけ）
                c.actions.push(Action::Sound { mob: rid, name: "launch" });
                st[3] = age + fireworks.map(|f| secs(c.rng, f)).unwrap_or(u64::MAX).max(1);
            }
            set_mem(rid, i, st);
            true
        }
        // 鳴く（interval ごとに duration のあいだ止まって Croaking）
        Life::Croak { duration, interval, filters } => {
            let mut st = mem(rid, i);
            if st[1] == 0 {
                st[1] = age + secs(c.rng, *interval);
                set_mem(rid, i, st);
            }
            if st[0] > age {
                stand(m);
                flag_on(m, 101);
                return true;
            }
            if age < st[1] || !m.on_ground || !pass(m, c, filters) {
                return false;
            }
            set_mem(rid, i, [age + secs(c.rng, *duration), age + secs(c.rng, *interval), 0, 0]);
            stand(m);
            flag_on(m, 101);
            true
        }
        // 牛乳を飲む（効果を消す）。飲む間は止まる（見当: 1.5 秒）
        Life::DrinkMilk { filters, cooldown } => {
            let st = mem(rid, i);
            if st[0] > age {
                stand(m);
                flag_on(m, 63);
                return true;
            }
            if st[0] != 0 && st[1] == 0 {
                m.effects = Default::default();
                m.meta_dirty = true;
                c.actions.push(Action::Sound { mob: rid, name: "drink" });
                set_mem(rid, i, [0, age + (*cooldown * 20.0) as u64, 0, 0]);
                return false;
            }
            if age < st[1] || (c.tick + rid) % 10 != 0 || !pass(m, c, filters) {
                return false;
            }
            set_mem(rid, i, [age + 30, 0, 0, 0]);
            true
        }
        // ポーションを飲む（filters の通った最初のものを chance で。飲む間 1.6 秒）
        Life::DrinkPotion { potions } => {
            let st = mem(rid, i);
            if st[0] > age {
                stand(m);
                flag_on(m, 4);
                return true;
            }
            if st[0] != 0 {
                let id = st[1] as u32;
                set_mem(rid, i, [0; 4]);
                for (eid, amp, ticks) in crate::game::effects::potion_effects(id) {
                    if eid == crate::game::effects::id_of("instant_health").unwrap_or(-1) {
                        m.health = (m.health + (4 << amp) as f32).min(d.health);
                    } else {
                        m.effects.add(crate::game::effects::Effect { id: eid, amplifier: amp, ticks, age: 0, particles: true, ambient: false });
                    }
                }
                super::super::newmob::set_flag(m, 4, false);
                c.actions.push(Action::Sound { mob: rid, name: "drink" });
                m.meta_dirty = true;
                return false;
            }
            if (c.tick + rid) % 10 != 0 {
                return false;
            }
            for (id, chance, f) in potions {
                if c.rng.f32() < *chance && pass(m, c, f) {
                    set_mem(rid, i, [age + 32, *id as u64, 0, 0]);
                    return true;
                }
            }
            false
        }
        // 時刻の間に、近くの相手のそばへ行って表の物を落とす（猫の贈り物）
        Life::DropItemFor { types, table, chance, cooldown, range, time, speed, radius, on_attempt } => {
            let st = mem(rid, i);
            let t = day_time(c) as f32 / 24000.0;
            if t < time.0 || t > time.1 || age < st[1] || table.is_empty() {
                return false;
            }
            let near: Vec<Snap> = nearby(m, c, range.max(1.0) + 6.0);
            let Some(to) = near.into_iter().find(|o| matches_types(m, c, types, o)) else { return false };
            if d2(to.pos, m.pos) > (radius + 1.5).powi(2) {
                go(m, c, to.pos, *speed);
                return true;
            }
            set_mem(rid, i, [0, age + (*cooldown * 20.0).max(20.0) as u64 + 24000 / 2, 0, 0]);
            fire(m, c, on_attempt);
            if c.rng.f32() < *chance {
                lop(LOp::Loot { at: m.pos, table: table.clone() });
            }
            false
        }
        // 手の食べ物を delay tick 後に食べる（体力 + 食べ物の値。見当）
        Life::EatCarried { delay } => {
            let Some(h) = m.equipment.as_ref().filter(|s| !s.is_empty()) else {
                set_mem(rid, i, [0; 4]);
                return false;
            };
            let Some(food) = c.sh.body.foods.by_id.get(&h.id).map(|f| f.nutrition) else { return false };
            let st = mem(rid, i);
            if st[0] == 0 {
                set_mem(rid, i, [age + *delay as u64, 0, 0, 0]);
                return false;
            }
            if age < st[0] {
                return false;
            }
            if age < st[0] + 40 {
                flag_on(m, 63);
                if (age - st[0]) % 8 == 0 {
                    c.actions.push(Action::Sound { mob: rid, name: "eat" });
                }
                return false;
            }
            m.health = (m.health + food as f32).min(d.health);
            lop(LOp::Consume { rid });
            set_mem(rid, i, [0; 4]);
            false
        }
        // 狙っているモブへ走り、届いたら食べる（消して表を振る）
        Life::EatMob { speed, anim, reach, sound: s, table } => {
            let Some(prey) = m.bpx.as_ref().and_then(|b| b.prey) else { return false };
            let Some(pp) = SNAPS.with(|s| s.borrow().iter().find(|x| x.id == Id::M(prey)).map(|x| x.pos)) else { return false };
            let st = mem(rid, i);
            if st[0] != 0 {
                stand(m);
                flag_on(m, 102);
                if age >= st[0] {
                    set_mem(rid, i, [0; 4]);
                    sound(m, c, *s);
                    op(Op::Despawn { rid: prey });
                    if let Some(t) = table {
                        lop(LOp::Loot { at: pp, table: t.clone() });
                    }
                    let mut b = m.bpx.take().unwrap_or_default();
                    set_target(m, &mut b, None);
                    m.bpx = Some(b);
                    return false;
                }
                return true;
            }
            m.ai.look_at = Some(pp);
            if d2(pp, m.pos) <= reach * reach {
                set_mem(rid, i, [age + (*anim * 20.0).max(1.0) as u64, 0, 0, 0]);
                stand(m);
                return true;
            }
            go(m, c, pp, *speed);
            true
        }
        // 持ち物の防具・武器を空いた場所に着ける（20 tick ごと）
        Life::EquipItem => {
            if (c.tick + rid) % 20 == 0 && m.inv.as_ref().is_some_and(|v| v.iter().flatten().any(|s| s.count > 0)) {
                lop(LOp::Equip { rid });
            }
            false
        }
        // 骨粉を持っていれば、育ち切っていない作物へ行って使う
        Life::Fertilize { range, height, speed, radius, max_use } => {
            if !inv_has(m, c, "minecraft:bone_meal") {
                return false;
            }
            let mut st = mem(rid, i);
            if st[0] == 0 {
                if age < st[2] || (c.tick + rid) % 40 != 0 {
                    return false;
                }
                let sh: &Shared = c.sh;
                let blocks = &sh.blocks;
                let Some(q) = find_block(c, m.pos, *range, *height, |_, _, n, h| crop(n).is_some_and(|(k, max)| state::get_i(blocks, h, k).is_some_and(|v| v < max))) else {
                    st[2] = age + 200;
                    set_mem(rid, i, st);
                    return false;
                };
                st = [pack(q), 0, 0, 0];
                set_mem(rid, i, st);
            }
            let q = unpack(st[0]);
            if d2(mid(q), m.pos) <= (radius + 1.0).powi(2) {
                lop(LOp::Fertilize { rid, at: q });
                let used = st[1] + 1;
                set_mem(rid, i, [0, if used >= (*max_use).max(1) as u64 { 0 } else { used }, age + 200, 0]);
                return false;
            }
            go(m, c, mid(q), *speed);
            true
        }
        // 海の宝（埋もれた宝・難破船）は探さない: 水の中を遠くへ泳ぐだけ（見当）
        Life::Treasure { range, speed, stop } => {
            let st = mem(rid, i);
            if st[0] == 0 || age > st[0] + 600 {
                if (c.tick + rid) % 200 != 0 || *range <= 0.0 {
                    return false;
                }
                let a = c.rng.f32() * std::f32::consts::TAU;
                let r = range.min(*stop);
                let to = [m.pos[0] + a.cos() * r, m.pos[1], m.pos[2] + a.sin() * r];
                set_mem(rid, i, [age, pack(blk(to)), 0, 0]);
                go(m, c, to, *speed);
                return true;
            }
            if running && m.ai.goal.is_some() {
                return true;
            }
            go(m, c, mid(unpack(st[1])), *speed);
            running
        }
        // 手の物を飼い主（owner）か、30 秒以内に鳴った音符ブロックへ届けて投げる
        Life::GiveItems { noteblock, speed, sound: s, on_throw } => {
            if m.equipment.as_ref().is_none_or(|s| s.is_empty()) {
                return false;
            }
            let dest = if *noteblock {
                let (dim, pos, tick) = (m.dim, m.pos, c.tick);
                HEARD.with(|h| h.borrow().iter().rev().find(|e| e.2 && e.0 == dim && tick < e.3 + 600 && d2(e.1, pos) < 32.0 * 32.0).map(|e| e.1))
            } else {
                m.owner.and_then(|o| c.players.iter().find(|p| p.rid as i64 == o && p.dim == m.dim)).map(|p| p.feet)
            };
            let Some(to) = dest else { return false };
            let st = mem(rid, i);
            if age < st[0] {
                return false;
            }
            if d2(to, m.pos) <= 3.0 * 3.0 {
                lop(LOp::Toss { rid, to, all: false });
                sound(m, c, *s);
                fire(m, c, on_throw);
                set_mem(rid, i, [age + 60, 0, 0, 0]);
                return false;
            }
            go(m, c, to, *speed);
            true
        }
        Life::StayNoteblock { speed, start, stop } => {
            let (dim, pos, tick) = (m.dim, m.pos, c.tick);
            let Some(nb) = HEARD.with(|h| h.borrow().iter().rev().find(|e| e.2 && e.0 == dim && tick < e.3 + 600 && d2(e.1, pos) < 64.0 * 64.0).map(|e| e.1)) else { return false };
            let dd = d2(nb, m.pos).sqrt();
            if dd <= *stop || (!running && dd < *start) {
                return false;
            }
            go(m, c, nb, *speed);
            true
        }
        // 実った作物（小麦・ニンジン・ジャガイモ・ビートルート）へ行って取り、植え直す
        Life::Harvest { speed, range, height } => {
            let mut st = mem(rid, i);
            if st[0] == 0 {
                if age < st[2] || (c.tick + rid) % 40 != 0 {
                    return false;
                }
                let sh: &Shared = c.sh;
                let blocks = &sh.blocks;
                let Some(q) = find_block(c, m.pos, *range, *height, |_, _, n, h| crop(n).is_some_and(|(k, max)| state::get_i(blocks, h, k).is_some_and(|v| v >= max))) else {
                    st[2] = age + 200;
                    set_mem(rid, i, st);
                    return false;
                };
                st = [pack(q), age, 0, 0];
                set_mem(rid, i, st);
            }
            let q = unpack(st[0]);
            if d2(mid(q), m.pos) <= 2.0 * 2.0 {
                lop(LOp::Harvest { rid, at: q });
                set_mem(rid, i, [0, 0, age + 100, 0]);
                return false;
            }
            if age > st[1] + 600 {
                set_mem(rid, i, [0, 0, age + 200, 0]);
                return false;
            }
            go(m, c, mid(q), *speed);
            true
        }
        // 本棚のそばへ行ってしばらく見る（見当: 3 秒）
        Life::InspectBookshelf { range, height, speed, radius } => {
            let mut st = mem(rid, i);
            if st[0] == 0 {
                if (c.tick + rid) % 200 != 0 || c.rng.next() % 4 != 0 {
                    return false;
                }
                let Some(q) = find_block(c, m.pos, *range, *height, |_, _, n, _| n == "minecraft:bookshelf" || n == "minecraft:chiseled_bookshelf") else { return false };
                st = [pack(q), age, 0, 0];
                set_mem(rid, i, st);
            }
            let q = unpack(st[0]);
            let c3 = mid(q);
            if st[2] != 0 {
                stand(m);
                m.ai.look_at = Some([c3[0], c3[1] + 0.5, c3[2]]);
                if age >= st[2] {
                    set_mem(rid, i, [0; 4]);
                    return false;
                }
                return true;
            }
            if d2(c3, m.pos) <= (radius + 1.5).powi(2) || age > st[1] + 400 {
                st[2] = age + 60;
                set_mem(rid, i, st);
                return true;
            }
            go(m, c, c3, *speed);
            true
        }
        // 16 以内で感じた振動（人のしたこと）の場所へ見に行く
        Life::Investigate { speed, radius } => {
            let (dim, pos, tick) = (m.dim, m.pos, c.tick);
            let st = mem(rid, i);
            let spot = HEARD.with(|h| h.borrow().iter().rev().find(|e| e.0 == dim && e.3 > st[1] && tick < e.3 + 200 && d2(e.1, pos) < 16.0 * 16.0).map(|e| (e.1, e.3)));
            let Some((to, at)) = spot.or_else(|| (st[0] != 0).then(|| (mid(unpack(st[0])), st[2]))) else { return false };
            if d2(to, m.pos) <= (radius + 0.5).powi(2) {
                set_mem(rid, i, [0, at, 0, 0]);
                return false;
            }
            set_mem(rid, i, [pack(blk(to)), st[1], at, 0]);
            go(m, c, to, *speed);
            true
        }
        // 身ごもっている（is_pregnant）と、上が空いた target_blocks へ行って卵を置く
        Life::LayEgg { egg, targets, above, range, height, radius, speed, secs: lay, on_lay, sound: s } => {
            let preg = molang::sym("minecraft:is_pregnant");
            if !x.comps.contains(&preg) {
                return false;
            }
            let mut st = mem(rid, i);
            if st[0] == 0 {
                if (c.tick + rid) % 20 != 0 {
                    return false;
                }
                let above: Vec<String> = above.clone();
                let Some(q) = find_block(c, m.pos, *range, *height, |c, q, n, _| {
                    targets.iter().any(|t| t == n) && {
                        let up = [q[0], q[1] + 1, q[2]];
                        let un = block_name(c, up).map(|b| b.0).unwrap_or("minecraft:air");
                        above.is_empty() || above.iter().any(|a| un.trim_start_matches("minecraft:") == a.trim_start_matches("minecraft:") || (a == "air" && un == "minecraft:air"))
                    }
                }) else {
                    return false;
                };
                st = [pack(q), 0, age, 0];
                set_mem(rid, i, st);
            }
            let q = unpack(st[0]);
            let up = [q[0] as f32 + 0.5, q[1] as f32 + 1.0, q[2] as f32 + 0.5];
            if st[1] != 0 {
                stand(m);
                flag_on(m, 60);
                if age >= st[1] {
                    lop(LOp::Place { at: [q[0], q[1] + 1, q[2]], name: egg.clone(), grief: false });
                    sound(m, c, *s);
                    set_mem(rid, i, [0; 4]);
                    fire(m, c, on_lay);
                    return false;
                }
                return true;
            }
            if d2(up, m.pos) <= (radius + 1.0).powi(2) {
                st[1] = age + (*lay * 20.0) as u64;
                set_mem(rid, i, st);
                return true;
            }
            if age > st[2] + 600 {
                set_mem(rid, i, [0; 4]);
                return false;
            }
            go(m, c, up, *speed);
            true
        }
        // 昼寝: filters が通り、まわり（dist・height）に起こす相手がいなければ横になる。いれば起きて cooldown
        Life::Nap { cd, dist, height, filters, wake_except } => {
            let st = mem(rid, i);
            let disturb = |m: &mut Mob, c: &mut Ctx| {
                let near = nearby(m, c, *dist);
                near.into_iter().any(|o| (o.pos[1] - m.pos[1]).abs() <= *height && o.id != Id::M(m.rid) && matches!(o.id, Id::P(_)) && !pass_other(m, c, wake_except, &o))
            };
            if st[0] == 1 {
                if (c.tick + rid) % 10 == 0 && (disturb(m, c) || !pass(m, c, filters)) {
                    set_mem(rid, i, [0, age + secs(c.rng, *cd), 0, 0]);
                    return false;
                }
                stand(m);
                flag_on(m, 76);
                return true;
            }
            if age < st[1] || (c.tick + rid) % 20 != 0 || !pass(m, c, filters) || disturb(m, c) {
                return false;
            }
            set_mem(rid, i, [1, 0, 0, 0]);
            stand(m);
            flag_on(m, 76);
            true
        }
        // 花を差し出す（chance で始め 400 tick。near の子供のモブがいるときだけ。ActorEvent は world で）
        Life::OfferFlower { filters, chance, area } => {
            let st = mem(rid, i);
            let taken = OFFERS.with(|o| o.borrow().taken.contains(&rid));
            if st[0] > age && !taken {
                stand(m);
                OFFERS.with(|o| o.borrow_mut().now.push((rid, m.dim, m.pos)));
                return true;
            }
            if st[0] != 0 {
                set_mem(rid, i, [0; 4]);
                return false;
            }
            if c.rng.f32() >= *chance || !pass(m, c, filters) {
                return false;
            }
            let (dim, pos) = (m.dim, m.pos);
            let baby = SNAPS.with(|s| s.borrow().iter().any(|o| o.dim == dim && o.baby && (o.pos[0] - pos[0]).abs() <= area[0] && (o.pos[1] - pos[1]).abs() <= area[1] && (o.pos[2] - pos[2]).abs() <= area[2]));
            if !baby {
                return false;
            }
            set_mem(rid, i, [age + 400, 0, 0, 0]);
            OFFERS.with(|o| {
                let mut o = o.borrow_mut();
                o.now.push((rid, m.dim, m.pos));
                o.started.push(rid); // world が ActorEvent 19 を送る
            });
            true
        }
        // まわり（xz_range・y_range）の空いた所へブロックを置く（手のブロックか randomly_placeable_blocks の filter の通ったもの）
        Life::PlaceBlock { blocks, carried, chance, xz, y, griefing, on_place } => {
            if c.rng.f32() >= *chance {
                return false;
            }
            let mut name = None;
            if *carried {
                if let Some(h) = m.equipment.as_ref().filter(|s| !s.is_empty() && s.block_rid != 0) {
                    name = Some(c.sh.tables.name(h.id).to_string());
                }
            }
            if name.is_none() {
                for (b, f) in blocks {
                    if pass(m, c, f) {
                        name = Some(b.clone());
                        break;
                    }
                }
            }
            let Some(name) = name else { return false };
            let p = blk(m.pos);
            let q = [p[0] + c.rng.range(-*xz, *xz), p[1] + c.rng.range(-*y, *y), p[2] + c.rng.range(-*xz, *xz)];
            let here = block_name(c, q).map(|b| b.0);
            let below = block_name(c, [q[0], q[1] - 1, q[2]]).map(|b| b.0);
            if here != Some("minecraft:air") || below.is_none_or(|b| b == "minecraft:air" || b.contains("water") || b.contains("lava")) {
                return false;
            }
            if *carried && m.equipment.as_ref().is_some_and(|s| s.block_rid != 0) {
                lop(LOp::Consume { rid });
            }
            lop(LOp::Place { at: q, name, grief: *griefing });
            fire(m, c, on_place);
            true
        }
        // 子供が友だち（friend_types）を追いかけて遊ぶ（見当: 1 回 10 秒）
        Life::Play { speed, chance, follow, friends, range } => {
            if !m.is_baby() {
                return false;
            }
            let st = mem(rid, i);
            if st[0] > age {
                let fr = st[1];
                let to = SNAPS.with(|s| s.borrow().iter().find(|o| o.id == Id::M(fr)).map(|o| o.pos));
                match to {
                    Some(p) if d2(p, m.pos) > follow * follow => go(m, c, p, *speed),
                    Some(_) => {}
                    None => {
                        if m.ai.goal.is_none() {
                            if let Some(p) = ai::random_spot(m, c, (*range).min(16), 4) {
                                go(m, c, p, *speed);
                            }
                        }
                    }
                }
                return true;
            }
            if c.rng.f32() >= chance.max(0.0025) || (c.tick + rid) % 20 != 0 {
                return false;
            }
            let near: Vec<Snap> = SNAPS.with(|s| s.borrow().iter().filter(|o| o.dim == m.dim && o.id != Id::M(rid) && d2(o.pos, m.pos) < 256.0).cloned().collect());
            let fr = near.into_iter().find(|o| if friends.is_empty() { o.baby } else { matches_types(m, c, friends, o) });
            let fr = fr.and_then(|o| if let Id::M(r) = o.id { Some(r) } else { None }).unwrap_or(0);
            set_mem(rid, i, [age + 200, fr, 0, 0]);
            true
        }
        // 死んだふり: damage_sources の傷を受け、体力が force_below_health 未満か random_start_chance で duration 秒動かない（再生）
        Life::PlayDead { duration, below, chance, dmg: _, causes, regen, filters } => {
            let st = mem(rid, i);
            if st[0] > age {
                stand(m);
                flag_on(m, 98);
                return true;
            }
            let Some(b) = m.bpx.as_ref() else { return false };
            if b.hurt_at == 0 || b.hurt_at + 1 < age || st[1] == b.hurt_at {
                return false;
            }
            let (hurt_at, cause) = (b.hurt_at, b.last_cause);
            set_mem(rid, i, [0, hurt_at, 0, 0]);
            if !causes.is_empty() && !causes.iter().any(|c| c == cause) {
                return false;
            }
            if !pass(m, c, filters) || !(m.health < *below || c.rng.f32() < *chance) {
                return false;
            }
            let t = (*duration * 20.0) as u64;
            set_mem(rid, i, [age + t, hurt_at, 0, 0]);
            if *regen {
                if let Some(id) = crate::game::effects::id_of("regeneration") {
                    m.effects.add(crate::game::effects::Effect { id, amplifier: 0, ticks: t as i32, age: 0, particles: true, ambient: false });
                }
            }
            let mut bb = m.bpx.take().unwrap_or_default();
            set_target(m, &mut bb, None);
            m.bpx = Some(bb);
            stand(m);
            flag_on(m, 98);
            true
        }
        // 実のなった茂み・ツタへ行って実を食べる
        Life::RaidGarden { blocks, range, height, radius, speed, max_eat, delay } => {
            let mut st = mem(rid, i);
            if *max_eat > 0 && st[3] >= *max_eat as u64 {
                return false;
            }
            if st[0] == 0 {
                if age < st[2] || (c.tick + rid) % 40 != 0 {
                    return false;
                }
                let sh: &Shared = c.sh;
                let found = find_block(c, m.pos, *range, *height, |_, _, n, h| blocks.iter().any(|b| b == n) && (n != "minecraft:sweet_berry_bush" || state::get_i(&sh.blocks, h, "growth").is_some_and(|g| g >= 2)));
                let Some(q) = found else {
                    st[2] = age + 200;
                    set_mem(rid, i, st);
                    return false;
                };
                st[0] = pack(q);
                st[1] = age;
                set_mem(rid, i, st);
            }
            let q = unpack(st[0]);
            if d2(mid(q), m.pos) <= (radius + 1.2).powi(2) {
                if age < st[1] + (*delay * 20.0) as u64 {
                    stand(m);
                    return true;
                }
                if let Some((n, _)) = block_name(c, q) {
                    if n == "minecraft:sweet_berry_bush" {
                        lop(LOp::State { at: q, key: "growth", val: 1, grief: true });
                    } else if let Some(base) = n.strip_suffix("_with_berries") {
                        lop(LOp::Place { at: q, name: if base.ends_with("head") { "minecraft:cave_vines".into() } else { "minecraft:cave_vines".into() }, grief: true });
                    }
                }
                c.actions.push(Action::Sound { mob: rid, name: "eat" });
                set_mem(rid, i, [0, 0, age + 40, st[3] + 1]);
                return false;
            }
            if age > st[1] + 600 {
                set_mem(rid, i, [0, 0, age + 200, st[3]]);
                return false;
            }
            go(m, c, mid(q), *speed);
            true
        }
        // 恋の相手が寄ってくる間、止まって相手を見る（breed・make_love が近づく側）
        Life::ReceiveLove => {
            if m.love <= 0 {
                return false;
            }
            let Some(mate) = m.bpx.as_ref().and_then(|b| b.mate) else { return false };
            let Some(pp) = SNAPS.with(|s| s.borrow().iter().find(|x| x.id == Id::M(mate)).map(|x| x.pos)) else { return false };
            if d2(pp, m.pos) > 9.0 {
                return false;
            }
            stand(m);
            m.ai.look_at = Some(pp);
            true
        }
        // 余った物（shareables の surplus_amount を超えた分）を、近くの相手へ投げる
        Life::ShareItems { types, max_dist, radius, speed } => {
            let Some(sh) = x.shareables.as_ref() else { return false };
            if (c.tick + rid) % 20 != 0 && !running {
                return false;
            }
            let surplus = m.inv.iter().flatten().flatten().any(|s| sh.find(c.sh.tables.name(s.id)).is_some_and(|w| w.surplus > 0 && s.count as i32 > w.surplus));
            if !surplus {
                return false;
            }
            let near = nearby(m, c, max_dist.max(1.0) + 8.0);
            let Some(to) = near.into_iter().find(|o| matches!(o.id, Id::M(_)) && matches_types(m, c, types, o)) else { return false };
            if d2(to.pos, m.pos) <= (radius + 1.0).powi(2) {
                lop(LOp::Toss { rid, to: to.pos, all: true });
                return false;
            }
            go(m, c, to.pos, *speed);
            true
        }
        // 夜にベッドへ行って眠る（16 以内のベッド。朝・殴られたら起きる）
        Life::Sleep { speed, cooldown } => {
            let t = day_time(c);
            let night = (12000..23000).contains(&t);
            let mut st = mem(rid, i);
            let hurt = m.bpx.as_ref().is_some_and(|b| b.hurt_at != 0 && b.hurt_at + 2 >= age);
            if st[2] == 1 {
                if !night || hurt {
                    set_mem(rid, i, [0, age + (*cooldown * 20.0) as u64, 0, 0]);
                    return false;
                }
                stand(m);
                flag_on(m, 76);
                return true;
            }
            if !night || age < st[1] {
                return false;
            }
            if st[0] == 0 {
                if (c.tick + rid) % 40 != 0 {
                    return false;
                }
                let Some(q) = find_block(c, m.pos, 16, 2, |_, _, n, _| n == "minecraft:bed") else {
                    st[1] = age + 200;
                    set_mem(rid, i, st);
                    return false;
                };
                st = [pack(q), 0, 0, age];
                set_mem(rid, i, st);
            }
            let q = unpack(st[0]);
            let b = [q[0] as f32 + 0.5, q[1] as f32 + 0.5625, q[2] as f32 + 0.5];
            if d2(b, m.pos) <= 1.5 * 1.5 {
                m.pos = b;
                st[2] = 1;
                set_mem(rid, i, st);
                stand(m);
                flag_on(m, 76);
                return true;
            }
            if age > st[3] + 600 {
                set_mem(rid, i, [0, age + (*cooldown * 20.0) as u64, 0, 0]);
                return false;
            }
            go(m, c, b, *speed);
            true
        }
        // 手に items の物があれば座って食べる（cooldown ごとに音・stop_chance でやめる）
        Life::Snacking { items, cd, cd_min, stop } => {
            let Some(h) = hand_name(m, c) else { return false };
            if !items.iter().any(|i| *i == h) {
                return false;
            }
            let mut st = mem(rid, i);
            if age < st[1] {
                return false;
            }
            if c.rng.f32() < *stop {
                set_mem(rid, i, [0, age + (cd_min * 20.0) as u64 + (c.rng.f32() * (cd - cd_min).max(0.0) * 20.0) as u64, 0, 0]);
                return false;
            }
            stand(m);
            flag_on(m, 63);
            if age >= st[0] {
                c.actions.push(Action::Sound { mob: rid, name: "eat" });
                st[0] = age + 20 + c.rng.next() % 20;
                set_mem(rid, i, st);
            }
            true
        }
        // くしゃみ: probability で始め prepare_time 秒ためて鳴き、drop_item_chance で表を落とす。まわりの entity_types が跳ねる
        Life::Sneeze { prob, cooldown, radius, types, drop, table, prep_sound, prep, sound: s } => {
            let st = mem(rid, i);
            if st[0] != 0 {
                stand(m);
                flag_on(m, 65);
                if age >= st[0] {
                    sound(m, c, *s);
                    if let Some(t) = table {
                        if c.rng.f32() < *drop {
                            lop(LOp::Loot { at: m.pos, table: t.clone() });
                        }
                    }
                    for o in nearby(m, c, *radius) {
                        if let Id::M(r) = o.id {
                            if matches_types(m, c, types, &o) {
                                lop(LOp::Jump { rid: r });
                            }
                        }
                    }
                    set_mem(rid, i, [0, age + (*cooldown * 20.0) as u64, 0, 0]);
                    return false;
                }
                return true;
            }
            if age < st[1] || c.rng.f32() >= *prob {
                return false;
            }
            sound(m, c, *prep_sound);
            set_mem(rid, i, [age + (*prep * 20.0).max(1.0) as u64, 0, 0, 0]);
            true
        }
        // 嗅ぐ: cooldown ごとに duration 秒止まり、終わりに suspicion の範囲の人を狙う
        Life::Sniff { duration, radius, h, v, cd } => {
            let st = mem(rid, i);
            if st[0] > age {
                stand(m);
                flag_on(m, 105);
                return true;
            }
            if st[0] != 0 {
                set_mem(rid, i, [0, age + secs(c.rng, *cd), 0, 0]);
                let p = c.players.iter().filter(|p| p.targetable && p.dim == m.dim && d2(p.feet, m.pos) <= radius * radius).find(|p| ((p.feet[0] - m.pos[0]).powi(2) + (p.feet[2] - m.pos[2]).powi(2)).sqrt() <= *h && (p.feet[1] - m.pos[1]).abs() <= *v).map(|p| p.id);
                if let Some(pid) = p {
                    if m.ai.target.is_none() {
                        m.ai.target = Some(pid);
                    }
                }
                return false;
            }
            if age < st[1] || m.ai.target.is_some() {
                return false;
            }
            set_mem(rid, i, [age + (*duration * 20.0) as u64, 0, 0, 0]);
            c.actions.push(Action::Sound { mob: rid, name: "sniff" });
            true
        }
        // 花を差し出しているモブ（offer_flower）へ行って受け取る
        Life::TakeFlower { filters, on_take, area } => {
            if (c.tick + rid) % 10 != 0 && !running {
                return false;
            }
            let (dim, pos) = (m.dim, m.pos);
            let off = OFFERS.with(|o| o.borrow().prev.iter().find(|e| e.1 == dim && (e.2[0] - pos[0]).abs() <= area[0] * 2.0 && (e.2[1] - pos[1]).abs() <= area[1] * 2.0 && (e.2[2] - pos[2]).abs() <= area[2] * 2.0).copied());
            let Some((golem, _, gp)) = off else { return false };
            if !pass(m, c, filters) {
                return false;
            }
            if d2(gp, m.pos) <= 2.0 * 2.0 {
                OFFERS.with(|o| o.borrow_mut().taken.push(golem));
                fire(m, c, on_take);
                return false;
            }
            go(m, c, gp, 0.5);
            true
        }
        // 取引に使う物を持った人が近くにいると、見つめる（TradeInterest。interest_time 秒まで・終わったら cooldown）
        Life::TradeInterest { radius, time, cd } => {
            let st = mem(rid, i);
            if age < st[1] {
                return false;
            }
            let wants: Vec<String> = m.trade.as_ref().map(|t| t.offers.iter().flat_map(|o| std::iter::once(&o.a).chain(o.b.iter())).map(|s| c.sh.tables.name(s.id).to_string()).collect()).unwrap_or_default();
            if wants.is_empty() || (c.tick + rid) % 5 != 0 && !running {
                return running && st[0] > age;
            }
            let p = c.players.iter().filter(|p| p.dim == m.dim && !p.held.is_empty() && wants.contains(&p.held) && d2(p.eye, m.eye()) <= radius * radius).min_by(|a, b| d2(a.eye, m.pos).total_cmp(&d2(b.eye, m.pos))).cloned();
            let Some(p) = p else {
                if st[0] != 0 {
                    set_mem(rid, i, [0, age + (*cd * 20.0) as u64, 0, 0]);
                }
                return false;
            };
            if st[0] == 0 {
                set_mem(rid, i, [age + (*time * 20.0) as u64, 0, 0, 0]);
            } else if age >= st[0] {
                set_mem(rid, i, [0, age + (*cd * 20.0) as u64, 0, 0]);
                return false;
            }
            stand(m);
            m.ai.look_at = Some(p.eye);
            flag_on(m, 78);
            true
        }
        // 取引の窓を開いている人がいる間、止まってその人を見る
        Life::TradeWithPlayer { filters } => {
            let Some(pid) = TRADERS.with(|t| t.borrow().get(&rid).copied()) else { return false };
            let Some(p) = c.players.iter().find(|p| p.id == pid).cloned() else { return false };
            if !pass(m, c, filters) {
                return false;
            }
            stand(m);
            m.ai.look_at = Some(p.eye);
            true
        }
        // 運ぶ: 手が空なら近くの source の入れ物へ行って取り、持っていれば destination の入れ物へ入れる
        Life::Transport { src, dst, range, max, cd } => {
            let holding = m.equipment.as_ref().is_some_and(|s| !s.is_empty());
            let mut st = mem(rid, i);
            if st[0] == 0 {
                if age < st[2] || (c.tick + rid) % 20 != 0 {
                    return false;
                }
                let list = if holding { dst } else { src };
                let Some(q) = find_block(c, m.pos, range.0.min(12), range.1.min(4), |_, _, n, _| list.iter().any(|b| b == n)) else {
                    st[2] = age + (*cd * 20.0) as u64;
                    set_mem(rid, i, st);
                    return false;
                };
                st = [pack(q), age, 0, holding as u64];
                set_mem(rid, i, st);
            }
            let q = unpack(st[0]);
            if d2(mid(q), m.pos) <= 2.2 * 2.2 {
                lop(LOp::Transport { rid, at: q, take: st[3] == 0, max: *max });
                set_mem(rid, i, [0, 0, age + 40, 0]);
                return false;
            }
            if age > st[1] + 600 {
                set_mem(rid, i, [0, 0, age + (*cd * 20.0) as u64, 0]);
                return false;
            }
            go(m, c, mid(q), 1.0);
            true
        }
        // 仕事場（work_composter はコンポスター）へ行き、active_time のあいだ働く。着いたら on_arrival。goal_cooldown tick 休む
        Life::Work { composter, active, speed, cooldown, rain, on_arrival } => {
            let mut st = mem(rid, i);
            if !rain && c.sh.ws.weather.lock().is_ok_and(|w| w.rain) && st[2] == 0 {
                return false;
            }
            if st[2] != 0 {
                let q = unpack(st[0]);
                stand(m);
                m.ai.look_at = Some([q[0] as f32 + 0.5, q[1] as f32 + 0.5, q[2] as f32 + 0.5]);
                if age >= st[2] {
                    set_mem(rid, i, [0, age + (*cooldown as u64).max(20), 0, 0]);
                    return false;
                }
                return true;
            }
            if st[0] == 0 {
                if age < st[1] || (c.tick + rid) % 40 != 0 {
                    return false;
                }
                let Some(q) = find_block(c, m.pos, 16, 3, |_, _, n, _| if *composter { n == "minecraft:composter" } else { WORKSTATIONS.contains(&n) }) else {
                    st[1] = age + 200;
                    set_mem(rid, i, st);
                    return false;
                };
                st = [pack(q), age, 0, 0];
                set_mem(rid, i, st);
            }
            let q = unpack(st[0]);
            if d2(mid(q), m.pos) <= 2.0 * 2.0 {
                st[2] = age + (*active as u64).max(20);
                set_mem(rid, i, st);
                fire(m, c, on_arrival);
                if *composter {
                    lop(LOp::Compost { rid, at: q });
                }
                return true;
            }
            if age > st[1] + 600 {
                set_mem(rid, i, [0, age + 200, 0, 0]);
                return false;
            }
            go(m, c, mid(q), *speed);
            true
        }
    }
}

/// interact の admire・barter: 人の手の物を 1 つ受け取って手に持つ（あとで眺める・換える）
pub(super) fn give(x: &mut Mob, held: &Stack, out: &mut Outbox, t: &crate::game::items::Tables) -> bool {
    if x.equipment.as_ref().is_some_and(|s| !s.is_empty()) {
        return false;
    }
    let mut one = held.clone();
    one.count = 1;
    x.equipment = Some(one);
    x.persistent = true;
    // 渡された物は shareables に admire/barter が無くても眺める・換える
    let goals = x.def().bpx.as_ref().map(|b| b.goals.clone()).unwrap_or_default();
    for (i, g) in goals.iter().enumerate() {
        if matches!(g.kind, GoalKind::Life(Life::Admire { .. } | Life::Barter)) {
            let mut v = mem(x.rid, i);
            v[3] = 1;
            set_mem(x.rid, i, v);
        }
    }
    send_to(out, &x.viewers, &crate::game::inventory::mob_equipment(x.rid, &x.equipment, 0, 0, t));
    true
}

/// 振動を覚える（sculk.rs から。30 秒）
pub fn heard(dim: i32, pos: [f32; 3], note: bool, tick: u64) {
    HEARD.with(|h| {
        let mut h = h.borrow_mut();
        h.retain(|e| e.3 + 600 > tick);
        if h.len() < 256 {
            h.push((dim, pos, note, tick));
        }
    });
}

fn equip_send(x: &Mob, out: &mut Outbox, t: &crate::game::items::Tables) {
    send_to(out, &x.viewers, &crate::game::inventory::mob_equipment(x.rid, &x.equipment, 0, 0, t));
}

fn toss_vel(from: [f32; 3], to: [f32; 3]) -> [f32; 3] {
    let (dx, dz) = (to[0] - from[0], to[2] - from[2]);
    let l = (dx * dx + dz * dz).sqrt().max(0.01);
    let s = (l * 0.1).clamp(0.1, 0.3);
    [dx / l * s, 0.3, dz / l * s]
}

/// world_tick から: 溜まったことを行う・取引の窓の一覧・印の後始末
pub(super) fn world(m: &mut Mobs, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, players: &[PlayerView]) {
    let t = &shared.tables;
    TRADERS.with(|tr| {
        let mut tr = tr.borrow_mut();
        tr.clear();
        for (id, s) in sessions.iter() {
            if let Some(o) = &s.trading {
                tr.insert(o.villager, *id);
            }
        }
    });
    // 花を差し出す（始めた tick に ActorEvent 19）
    OFFERS.with(|o| {
        let mut o = o.borrow_mut();
        for r in std::mem::take(&mut o.started) {
            if let Some(x) = m.list.get(&r) {
                send_to(out, &x.viewers, &pk::actor_event(r, 19, 0));
            }
        }
        let now = std::mem::take(&mut o.now);
        // 受け取られた・やめた: 差し出しをやめる（ActorEvent 20）。受け取られた印は、差し出しが終わるまで残す
        for (r, _, _) in o.prev.iter() {
            if !now.iter().any(|e| e.0 == *r) {
                if let Some(x) = m.list.get(r) {
                    send_to(out, &x.viewers, &pk::actor_event(*r, 20, 0));
                }
            }
        }
        let taken = std::mem::take(&mut o.taken);
        o.taken = taken.into_iter().filter(|r| m.list.contains_key(r) && now.iter().any(|e| e.0 == *r) || o.prev.iter().any(|e| e.0 == *r)).collect();
        o.prev = now.into_iter().filter(|e| !o.taken.contains(&e.0)).collect();
    });
    // 印を下ろす
    FLAGS.with(|f| {
        let mut f = f.borrow_mut();
        f.retain(|rid, v| {
            let Some(x) = m.list.get_mut(rid) else { return false };
            let age = x.age;
            v.retain(|(bit, at)| {
                if *at + 1 < age {
                    super::super::newmob::set_flag(x, *bit, false);
                    false
                } else {
                    true
                }
            });
            !v.is_empty()
        });
    });
    if m.tick % 200 == 0 {
        MEM.with(|mm| mm.borrow_mut().retain(|k, _| m.list.contains_key(&k.0)));
    }
    let ops: Vec<LOp> = LOPS.with(|q| std::mem::take(&mut *q.borrow_mut()));
    for o in ops {
        do_lop(m, shared, ents, sessions, out, rng, players, t, o);
    }
}

fn set_block(shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, at: [i32; 3], b: u32) {
    let Some(w) = shared.world() else { return };
    if w.set_block(at, b, &shared.blocks, shared.air, shared.fallback_block) {
        out.broadcast(sessions, &pk::update_block(at, b), None);
    }
}

fn add_inv(x: &mut Mob, st: Stack, t: &crate::game::items::Tables) -> Option<Stack> {
    let size = x.def().bpx.as_ref().and_then(|b| b.inventory).map(|i| i.0 as usize).unwrap_or(0);
    if size == 0 {
        return Some(st);
    }
    let inv = x.inv.get_or_insert_with(|| vec![None; size]);
    inv.resize(inv.len().max(size), None);
    let mut left = st.count as u32;
    for q in inv.iter_mut().flatten() {
        if q.same_kind(&st) && left > 0 {
            let add = (t.max_count(q.id) as u32).saturating_sub(q.count as u32).min(left);
            q.count += add as u8;
            left -= add;
        }
    }
    if left > 0 {
        if let Some(slot) = inv.iter_mut().find(|q| q.is_none()) {
            let mut s = st.clone();
            s.count = left as u8;
            *slot = Some(s);
            left = 0;
        }
    }
    (left > 0).then(|| {
        let mut s = st;
        s.count = left as u8;
        s
    })
}

fn take_inv(x: &mut Mob, name: &str, t: &crate::game::items::Tables) -> bool {
    let Some(inv) = x.inv.as_mut() else { return false };
    for q in inv.iter_mut() {
        if q.as_ref().is_some_and(|s| s.count > 0 && t.name(s.id) == name) {
            let s = q.as_mut().unwrap();
            s.count -= 1;
            if s.count == 0 {
                *q = None;
            }
            return true;
        }
    }
    false
}

fn item(t: &crate::game::items::Tables, name: &str, count: u8) -> Option<Stack> {
    t.by_name(name).map(|i| Stack { id: i.id, meta: 0, count, block_rid: 0, nbt: None, stack_id: 0 })
}

#[allow(clippy::too_many_arguments)]
fn do_lop(m: &mut Mobs, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, players: &[PlayerView], t: &crate::game::items::Tables, o: LOp) {
    let grief = || shared.body.gamerules.bool("mobgriefing");
    match o {
        LOp::Barter { rid, table } => {
            let Some(x) = m.list.get_mut(&rid) else { return };
            if x.equipment.take().is_none() {
                return;
            }
            equip_send(x, out, t);
            let (c, dim) = (x.center(), x.dim);
            let to = players.iter().filter(|p| p.dim == dim && d2(p.feet, c) < 16.0 * 16.0).min_by(|a, b| d2(a.feet, c).total_cmp(&d2(b.feet, c))).map(|p| p.feet).unwrap_or([c[0] + 1.0, c[1], c[2]]);
            let ctx = defs::LootCtx { killed_by_player: false, looting: 0, on_fire: false, color: 0, difficulty: shared.body.difficulty(), luck: 0 };
            let _d = crate::game::dim::enter(dim);
            for st in tables().roll(&table, &ctx, t, rng) {
                ents.spawn_item(shared, sessions, out, st, c, toss_vel(c, to), 40);
            }
        }
        LOp::Toss { rid, to, all } => {
            let Some(x) = m.list.get_mut(&rid) else { return };
            let mut items: Vec<Stack> = x.equipment.take().into_iter().filter(|s| !s.is_empty()).collect();
            if all {
                // 余った分だけ（shareables の surplus_amount を超えた数）
                let sh = x.def().bpx.as_ref().and_then(|b| b.shareables.clone());
                if let (Some(sh), Some(inv)) = (sh, x.inv.as_mut()) {
                    for q in inv.iter_mut() {
                        let Some(s) = q.as_mut() else { continue };
                        let Some(w) = sh.find(t.name(s.id)) else { continue };
                        if w.surplus > 0 && s.count as i32 > w.surplus {
                            let n = s.count as i32 - w.surplus;
                            let mut give = s.clone();
                            give.count = n as u8;
                            s.count = w.surplus as u8;
                            items.push(give);
                        }
                    }
                }
            }
            equip_send(x, out, t);
            let (c, dim) = (x.center(), x.dim);
            let _d = crate::game::dim::enter(dim);
            for st in items {
                ents.spawn_item(shared, sessions, out, st, c, toss_vel(c, to), 40);
            }
        }
        LOp::Loot { at, table } => {
            let ctx = defs::LootCtx { killed_by_player: false, looting: 0, on_fire: false, color: 0, difficulty: shared.body.difficulty(), luck: 0 };
            for st in tables().roll(&table, &ctx, t, rng) {
                ents.spawn_item(shared, sessions, out, st, [at[0], at[1] + 0.5, at[2]], [0.0, 0.2, 0.0], 10);
            }
        }
        LOp::Equip { rid } => {
            let Some(x) = m.list.get_mut(&rid) else { return };
            let Some(inv) = x.inv.clone() else { return };
            let mut changed = false;
            let mut inv = inv;
            for q in inv.iter_mut() {
                let Some(s) = q.as_ref() else { continue };
                let slot = super::super::gear::slot_of(s, t);
                let armour = slot != super::super::gear::MAIN;
                let weapon = t.info(s.id).is_some_and(|i| i.attack > 1);
                if (armour || weapon) && x.slot(slot).is_none() {
                    let mut one = s.clone();
                    one.count = 1;
                    x.set_slot(slot, Some(one));
                    let s = q.as_mut().unwrap();
                    s.count -= 1;
                    if s.count == 0 {
                        *q = None;
                    }
                    changed = true;
                }
            }
            if changed {
                x.inv = Some(inv);
                super::super::gear::refresh(x, t);
                super::super::gear::send(x, out, t);
                equip_send(x, out, t);
            }
        }
        LOp::Consume { rid } => {
            let Some(x) = m.list.get_mut(&rid) else { return };
            if let Some(s) = x.equipment.as_mut() {
                s.count = s.count.saturating_sub(1);
                if s.count == 0 {
                    x.equipment = None;
                }
                equip_send(x, out, t);
            }
        }
        LOp::Place { at, name, grief: g } => {
            if g && !grief() {
                return;
            }
            let Some(b) = shared.blocks.default_of(&name).map(|b| b.network_hash) else { return };
            set_block(shared, sessions, out, at, b);
        }
        LOp::State { at, key, val, grief: g } => {
            if g && !grief() {
                return;
            }
            let Some(w) = shared.world() else { return };
            let Some(h) = w.block_at(at, &shared.blocks, shared.air, shared.fallback_block) else { return };
            let b = state::set(&shared.blocks, h, &[(key, state::V::I(val))]);
            if b != h {
                set_block(shared, sessions, out, at, b);
            }
        }
        LOp::Harvest { rid, at } => {
            if !grief() {
                return;
            }
            let Some(w) = shared.world() else { return };
            let Some(h) = w.block_at(at, &shared.blocks, shared.air, shared.fallback_block) else { return };
            let name = state::name(&shared.blocks, h).to_string();
            let Some((k, max)) = crop(&name) else { return };
            if state::get_i(&shared.blocks, h, k).is_none_or(|v| v < max) {
                return;
            }
            let got: Vec<Stack> = match name.as_str() {
                "minecraft:wheat" => [item(t, "minecraft:wheat", 1), item(t, "minecraft:wheat_seeds", rng.range(0, 3) as u8)].into_iter().flatten().collect(),
                "minecraft:carrots" => item(t, "minecraft:carrot", rng.range(1, 4) as u8).into_iter().collect(),
                "minecraft:potatoes" => item(t, "minecraft:potato", rng.range(1, 4) as u8).into_iter().collect(),
                "minecraft:beetroot" => [item(t, "minecraft:beetroot", 1), item(t, "minecraft:beetroot_seeds", rng.range(0, 3) as u8)].into_iter().flatten().collect(),
                _ => vec![],
            };
            let b = state::set(&shared.blocks, h, &[(k, state::V::I(0))]);
            set_block(shared, sessions, out, at, b);
            let Some(x) = m.list.get_mut(&rid) else { return };
            let c = x.center();
            for st in got.into_iter().filter(|s| s.count > 0) {
                if let Some(left) = add_inv(x, st, t) {
                    ents.spawn_item(shared, sessions, out, left, c, [0.0, 0.2, 0.0], 10);
                }
            }
        }
        LOp::Fertilize { rid, at } => {
            let Some(x) = m.list.get_mut(&rid) else { return };
            let Some(w) = shared.world() else { return };
            let Some(h) = w.block_at(at, &shared.blocks, shared.air, shared.fallback_block) else { return };
            let name = state::name(&shared.blocks, h).to_string();
            let Some((k, max)) = crop(&name) else { return };
            let Some(v) = state::get_i(&shared.blocks, h, k) else { return };
            if v >= max || !take_inv(x, "minecraft:bone_meal", t) {
                return;
            }
            let b = state::set(&shared.blocks, h, &[(k, state::V::I((v + rng.range(2, 5)).min(max)))]);
            set_block(shared, sessions, out, at, b);
            out.broadcast(sessions, &crate::game::blocks::sound("item.bone_meal.use", at, -1), None);
        }
        LOp::Jump { rid } => {
            if let Some(x) = m.list.get_mut(&rid) {
                if x.on_ground {
                    x.vel[1] = 0.42;
                }
            }
        }
        LOp::Transport { rid, at, take, max } => {
            let Some(x) = m.list.get_mut(&rid) else { return };
            let mut hand = x.equipment.take();
            let max = max.max(1) as u8;
            let ok = super::super::more2::with_container(shared, sessions, out, at, |items| {
                if take {
                    if let Some(k) = items.iter().position(|q| q.as_ref().is_some_and(|y| !y.is_empty())) {
                        let y = items[k].as_mut().unwrap();
                        let n = y.count.min(max);
                        let mut got = y.clone();
                        got.count = n;
                        y.count -= n;
                        if y.count == 0 {
                            items[k] = None;
                        }
                        hand = Some(got);
                        return true;
                    }
                    false
                } else {
                    let Some(h) = hand.as_mut() else { return false };
                    for q in items.iter_mut() {
                        match q {
                            Some(y) if !y.is_empty() && y.same_kind(h) => {
                                let room = (t.max_count(y.id) as u8).saturating_sub(y.count).min(h.count);
                                y.count += room;
                                h.count -= room;
                            }
                            _ => {}
                        }
                        if h.count == 0 {
                            break;
                        }
                    }
                    if h.count > 0 {
                        if let Some(q) = items.iter_mut().find(|q| q.as_ref().is_none_or(|y| y.is_empty())) {
                            *q = Some(h.clone());
                            h.count = 0;
                        }
                    }
                    if h.count == 0 {
                        hand = None;
                    }
                    true
                }
            });
            let _ = ok;
            let x = m.list.get_mut(&rid).unwrap();
            x.equipment = hand;
            equip_send(x, out, t);
        }
        LOp::Compost { rid, at } => {
            if !grief() {
                return;
            }
            let Some(x) = m.list.get_mut(&rid) else { return };
            let Some(w) = shared.world() else { return };
            let Some(h) = w.block_at(at, &shared.blocks, shared.air, shared.fallback_block) else { return };
            let Some(lv) = state::get_i(&shared.blocks, h, "composter_fill_level") else { return };
            if lv >= 7 {
                return;
            }
            // 種（小麦・ビートルート・カボチャ・スイカ）を 1 つ（30%）
            let seeds = ["minecraft:wheat_seeds", "minecraft:beetroot_seeds", "minecraft:pumpkin_seeds", "minecraft:melon_seeds"];
            if !seeds.iter().any(|s| take_inv(x, s, t)) {
                return;
            }
            if rng.f32() < 0.3 {
                let b = state::set(&shared.blocks, h, &[("composter_fill_level", state::V::I(lv + 1))]);
                set_block(shared, sessions, out, at, b);
            }
        }
    }
}
