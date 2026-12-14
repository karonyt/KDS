//! 動物の暮らし: 繁殖（恋をする・相手を探す・子を産む）・子供の成長・親に付いて行く・リード・
//! 触ったときの動き（毛刈り・乳しぼり・きのこシチュー・染める・名札・鞍・餌・飼い慣らし）。
//! 値は BDS の entities/*.json（minecraft:breedable・ageable・tempt・tameable。tools/mobs-from-bp.py）。
//!
//! BDS と同じ数:
//! - 恋は 30 秒（600 tick）、8 ブロック以内の相手へ歩き、届けば子を産む。親は 5 分（6000 tick）繁殖できない。経験値 1〜7。
//! - 子供は ageable の duration 秒（1200 = 20 分）で大人。餌を食べると残りの growth（既定 10%）だけ早まる。
//! - 子供は 20 tick ごとに親（いなければ近くの同じ種類の大人）を探し、3 ブロックより離れたら付いて行く。

use super::{defs, mob_sound, send_to, Mob, Mobs};
use crate::game::entities::Entities;
use crate::game::inventory::Inv;
use crate::game::items::{Rng, Stack};
use crate::game::players::Outbox;
use crate::game::session::{Session, Shared};
use crate::nethernet::server::ConnId;
use crate::proto::packets as pk;
use std::collections::HashMap;

pub const LOVE_TICKS: i32 = 600;
pub const BREED_COOLDOWN: i32 = 6000;

const DYES: [&str; 16] = [
    "white", "orange", "magenta", "light_blue", "yellow", "lime", "pink", "gray", "light_gray", "cyan", "purple", "blue", "brown", "green", "red", "black",
];

/// 染料の名前 → 羊の色（0 白〜15 黒）。古い minecraft:dye の meta は 15 - 色（ink_sac=0 黒・bone_meal=15 白）。
pub fn dye_colour(name: &str, meta: u32) -> Option<i32> {
    let n = name.trim_start_matches("minecraft:");
    if let Some(c) = n.strip_suffix("_dye") {
        return DYES.iter().position(|d| *d == c).map(|i| i as i32);
    }
    match n {
        "ink_sac" => Some(15),
        "bone_meal" => Some(0),
        "lapis_lazuli" => Some(11),
        "cocoa_beans" => Some(12),
        "dye" => Some(15 - (meta as i32 & 15)),
        _ => None,
    }
}

impl Mob {
    pub fn is_baby(&self) -> bool {
        self.baby_ticks > 0
    }
    /// 大きさ（子供は ageable の scale）
    pub fn scale(&self) -> f32 {
        // オタマジャクシは育つ間も小さくしない（ageable だけで is_baby ではない）
        if self.is_baby() && self.def().special != super::newmob::Special::Tadpole {
            self.def().baby.as_ref().map(|b| b.scale).unwrap_or(0.5)
        } else {
            1.0
        }
    }
}

/// 毎 tick の数え（動かしているモブだけ。mod.rs の tick から）。
pub fn per_tick(m: &mut Mob, out: &mut Outbox) {
    if m.baby_ticks > 0 {
        m.baby_ticks -= 1;
        if m.baby_ticks == 0 {
            // 大人になった
            m.parent = None;
            m.ai.follow = None;
            m.meta_dirty = true;
            send_to(out, &m.viewers, &pk::actor_event(m.rid, 76, 0));
            super::newmob::grew_up(m);
        }
    }
    if m.love > 0 {
        m.love -= 1;
        // ハートの粒（BDS も恋の間ときどき出す）
        if m.love % 20 == 0 {
            send_to(out, &m.viewers, &pk::actor_event(m.rid, 21, 0));
        }
        if m.love == 0 {
            m.ai.mate = None;
            m.ai.goal = None;
            m.meta_dirty = true;
        }
    }
    if m.breed_cd > 0 {
        m.breed_cd -= 1;
    }
}

/// 繁殖・親を追う・リード（Mobs の tick の終わりに 1 回。恋をしている・子供・つながれているモブだけを見る）。
pub fn tick(m: &mut Mobs, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng) {
    let now = m.tick;
    // 恋をしているモブ（相手探しは 10 tick ごと）
    let lovers: Vec<(u64, usize, [f32; 3], i32)> = m.list.values().filter(|x| x.love > 0 && x.dead.is_none() && x.rider.is_none()).map(|x| (x.rid, x.def, x.pos, x.dim)).collect();
    if lovers.len() >= 2 {
        let mut used = std::collections::HashSet::new();
        for &(a, da, pa, dm) in &lovers {
            if used.contains(&a) {
                continue;
            }
            let def_a = &super::tables().defs[da];
            let Some(br) = def_a.breed.as_ref() else { continue };
            // いちばん近い、組める相手（8 ブロック以内）
            let mut best: Option<(u64, f32)> = None;
            for &(b, db, pb, dmb) in &lovers {
                // 相手は同じ次元だけ
                if b == a || used.contains(&b) || dmb != dm {
                    continue;
                }
                let def_b = &super::tables().defs[db];
                if db != da && !br.with.iter().any(|w| *w == def_b.id) {
                    continue;
                }
                let d2: f32 = (0..3).map(|i| (pa[i] - pb[i]).powi(2)).sum();
                if d2 < 64.0 && best.is_none_or(|x| d2 < x.1) {
                    best = Some((b, d2));
                }
            }
            let Some((b, d2)) = best else { continue };
            // 2.75 ブロックまで寄れば子ができる。BDS 1.26.70.3 で動けなくした（slowness 255）豚 2 頭で測ると、2.5 は生まれ 2.9 は生まれない（12/14）。
            // 前は 2 で、体の幅が 1.9 のスニッファーは押し合って 2.4 で止まり、恋のまま子が生まれなかった（12/14 運営）
            if d2 < 2.75 * 2.75 {
                used.insert(a);
                used.insert(b);
                breed(m, shared, ents, sessions, out, rng, a, b);
            } else if (now + a) % 10 == 0 {
                let pb = m.list[&b].pos;
                let pa2 = m.list[&a].pos;
                for (x, to) in [(a, pb), (b, pa2)] {
                    if let Some(mb) = m.list.get_mut(&x) {
                        mb.ai.mate = Some(if x == a { b } else { a });
                        mb.ai.goal = Some((to, 1.0));
                        mb.ai.path.clear();
                    }
                }
            }
        }
    }
    // 子供は親に付いて行く（20 tick ごと）
    if now % 20 == 7 {
        let babies: Vec<u64> = m.list.values().filter(|x| x.is_baby() && x.dead.is_none() && x.def().brain == defs::Brain::Animal).map(|x| x.rid).collect();
        for rid in babies {
            let (def, pos, parent) = {
                let b = &m.list[&rid];
                (b.def, b.pos, b.parent)
            };
            let parent_pos = parent.and_then(|p| m.list.get(&p)).filter(|p| p.dead.is_none()).map(|p| p.pos).or_else(|| {
                // 親がいなければ近くの同じ種類の大人
                m.list
                    .values()
                    .filter(|x| x.def == def && !x.is_baby() && x.dead.is_none())
                    .map(|x| (x.pos, (0..3).map(|i| (x.pos[i] - pos[i]).powi(2)).sum::<f32>()))
                    .filter(|x| x.1 < 16.0 * 16.0)
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|x| x.0)
            });
            let b = m.list.get_mut(&rid).unwrap();
            match parent_pos {
                Some(pp) if (0..3).map(|i| (pp[i] - pos[i]).powi(2)).sum::<f32>() > 9.0 => {
                    b.ai.follow = Some(pp);
                    if b.ai.panic_until <= b.age && b.ai.tempted.is_none() {
                        b.ai.goal = Some((pp, 1.1));
                    }
                }
                _ => b.ai.follow = None,
            }
        }
    }
    // リード: 持っている人へ引く（4 ブロックより離れたら歩く、10 ブロックで切れる）
    if now % 5 == 0 {
        let leashed: Vec<u64> = m.list.values().filter(|x| x.leash.is_some()).map(|x| x.rid).collect();
        for rid in leashed {
            let mb = m.list.get_mut(&rid).unwrap();
            let (holder, _) = mb.leash.unwrap();
            let Some(s) = sessions.get(&holder).filter(|s| !s.dead) else {
                if unleash(mb, out) {
                    let c = mb.center();
                    drop_lead(ents, shared, sessions, out, c);
                }
                continue;
            };
            let feet = [s.position[0], s.position[1] - 1.62, s.position[2]];
            let d2: f32 = (0..3).map(|i| (feet[i] - mb.pos[i]).powi(2)).sum();
            if d2 > 10.0 * 10.0 {
                // 離れすぎて切れる（BDS 1.26.70.3: LeashDestroyed 1・音 lead.break・リードを落とす）
                if unleash_why(mb, out, 1) {
                    send_to(out, &mb.viewers, &mob_sound("lead.break", mb.center(), ""));
                    let c = lead_drop_at(mb);
                    drop_lead(ents, shared, sessions, out, c);
                }
            } else if d2 > 4.0 * 4.0 {
                let (dx, dz) = (feet[0] - mb.pos[0], feet[2] - mb.pos[2]);
                let l = (dx * dx + dz * dz).sqrt().max(0.01);
                // 引っぱる（歩くより強く）
                mb.vel[0] = dx / l * 0.25;
                mb.vel[2] = dz / l * 0.25;
                mb.ai.goal = Some((feet, 1.2));
            }
        }
    }
}

/// リードを外す。つないでいたら true（呼んだ側がリードを落とす）。
pub fn unleash(mb: &mut Mob, out: &mut Outbox) -> bool {
    unleash_why(mb, out, 0)
}

/// リードを外す（why: BDS 1.26.70.3 の LeashDestroyed の data。0 = 外した・死んだ・消えた、1 = 離れすぎて切れた）
pub fn unleash_why(mb: &mut Mob, out: &mut Outbox, why: i32) -> bool {
    let player = mb.leash.take().is_some();
    let knot = mb.knot.take().is_some() | mb.knot_wait.take().is_some();
    if !player && !knot {
        return false;
    }
    mb.meta_dirty = true;
    send_to(out, &mb.viewers, &pk::actor_event(mb.rid, 63, why)); // LeashDestroyed
    true
}

/// リードを落とす所（BDS 1.26.70.3: モブの足元 + 1.125）
pub fn lead_drop_at(mb: &Mob) -> [f32; 3] {
    [mb.pos[0], mb.pos[1] + 1.125, mb.pos[2]]
}

/// リードでつなげるモブ（バニラの entities/*.json に minecraft:leashable がある 43 種。1.26.66）
pub const LEASHABLE: [&str; 43] = [
    "allay", "armadillo", "axolotl", "bee", "boat", "camel", "camel_husk", "cat", "chest_boat", "chicken", "copper_golem", "cow", "dolphin", "donkey", "fox", "frog", "glow_squid", "goat", "happy_ghast", "hoglin", "horse", "iron_golem", "llama", "mooshroom", "mule",
    "nautilus", "ocelot", "parrot", "pig", "polar_bear", "rabbit", "sheep", "skeleton_horse", "sniffer", "snow_golem", "squid", "strider", "sulfur_cube", "trader_llama", "wolf", "zoglin", "zombie_horse", "zombie_nautilus",
];

pub fn leashable(m: &Mob) -> bool {
    let d = m.def();
    if d.custom.is_some() {
        // 行動パックの独自モブは前のまま（動物の頭）
        return d.brain == defs::Brain::Animal;
    }
    d.id.strip_prefix("minecraft:").is_some_and(|n| LEASHABLE.contains(&n))
}

/// 触る文字（リードを持って触れる相手は action.interact.leash、自分がつないでいる相手は unleash）
pub fn leash_text(m: &Mob, id: ConnId, holding_lead: bool) -> Option<&'static str> {
    if m.leash.is_some_and(|l| l.0 == id) {
        return Some("action.interact.unleash");
    }
    (holding_lead && m.leash.is_none() && m.knot.is_none() && leashable(m)).then_some("action.interact.leash")
}

/// リードでつなぐ・外す（player_interact の先のほうで。BDS 1.26.70.3 ではアレイ・馬なども、ほかの触り方よりリードが先）。
/// 外すのは素手でも何を持っていてもよい（音 lead.unleash・LeashDestroyed 0・リードを落とす）。つなぐと lead.leash・持っているリードが 1 減る。
pub fn leash_interact(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, target: u64, out: &mut Outbox) -> bool {
    let Some(s) = sessions.get(&id) else { return false };
    let creative = s.game_mode == 1;
    let player_uid = s.runtime_id as i64;
    let lead = s.inv.held().is_some_and(|h| shared.tables.name(h.id) == "minecraft:lead");
    let Some(m) = ents.mobs.list.get_mut(&target) else { return false };
    if m.dead.is_some() {
        return false;
    }
    if m.leash.is_some_and(|l| l.0 == id) {
        unleash(m, out);
        send_to(out, &m.viewers, &mob_sound("lead.unleash", m.center(), ""));
        let at = lead_drop_at(m);
        if !creative {
            drop_lead(ents, shared, sessions, out, at);
        }
        return true;
    }
    if !lead || m.leash.is_some() || m.knot.is_some() || !leashable(m) {
        return false;
    }
    m.leash = Some((id, player_uid as u64));
    m.persistent = true;
    m.meta_dirty = true;
    send_to(out, &m.viewers, &mob_sound("lead.leash", m.center(), ""));
    use_held(sessions, shared, id, None, out);
    true
}

/// リードを落とす。
pub fn drop_lead(ents: &mut Entities, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, at: [f32; 3]) {
    if let Some(st) = stack_of(shared, "minecraft:lead", 0) {
        ents.spawn_item(shared, sessions, out, st, at, [0.0, 0.2, 0.0], 10);
    }
}

/// 2 体が子を作る。
#[allow(clippy::too_many_arguments)]
fn breed(m: &mut Mobs, shared: &Shared, ents: &mut Entities, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, a: u64, b: u64) {
    // 親の次元に子を産む（src/game/dim.rs）
    let _dim = crate::game::dim::enter(m.list[&a].dim);
    let (da, db, pos, yaw, cause) = {
        let x = &m.list[&a];
        let y = &m.list[&b];
        (x.def, y.def, x.pos, x.yaw, x.love_cause.or(y.love_cause))
    };
    let ta = &super::tables().defs[da];
    let tb = &super::tables().defs[db];
    // 馬とロバ → ラバ（BDS の決まり。表には書かれていない）
    let child_id = match (ta.id.as_str(), tb.id.as_str()) {
        ("minecraft:horse", "minecraft:donkey") | ("minecraft:donkey", "minecraft:horse") => "minecraft:mule",
        ("minecraft:trader_llama", _) | (_, "minecraft:trader_llama") => "minecraft:llama",
        _ => ta.id.as_str(),
    };
    // 行動パックのモブ: breedable の breeds_with の baby_type（相手の種類が合うもの）・offspring の offspring_pairs（あれば優先）
    let bp_child = ta.bpx.as_deref().and_then(|x| {
        x.offspring
            .as_ref()
            .and_then(|o| o.iter().find(|p| p.0 == tb.id))
            .map(|p| p.1.clone())
            .or_else(|| x.breedable.as_ref().and_then(|b| b.with.iter().find(|w| (w.0 == tb.id || w.0.is_empty()) && !w.1.is_empty())).map(|w| w.1.clone()))
    });
    let child_id = bp_child.as_deref().unwrap_or(child_id);
    let Some(child_def) = super::tables().find(child_id) else { return };
    for x in [a, b] {
        if let Some(p) = m.list.get_mut(&x) {
            p.love = 0;
            p.love_cause = None;
            p.breed_cd = BREED_COOLDOWN;
            p.ai.mate = None;
            p.ai.goal = None;
            p.meta_dirty = true;
        }
    }
    // カエルは身ごもる・スニッファーは卵（newmob.rs）
    if super::newmob::breed(m, shared, ents, sessions, out, a) {
        if cause.is_some() {
            let xp = rng.range(1, 7);
            ents.orbs.spawn(shared, sessions, out, pos, xp, rng);
        }
        return;
    }
    // karo の entitySpawn（before）: 取消すると子は生まれない（親の恋は終わる。script/kevents_dmg.rs）
    if crate::script::kevents_dmg::spawn_before(child_def, pos, crate::game::dim::current(), "Born") {
        return;
    }
    let rid = m.spawn(shared, child_def, pos, yaw, true);
    let dur = super::tables().defs[child_def].baby.as_ref().map(|x| x.duration).unwrap_or(1200);
    if let Some(c) = m.list.get_mut(&rid) {
        c.baby_ticks = (dur * 20).max(1);
        c.parent = Some(a);
        // 羊の子は親の色（どちらか）
        if super::tables().defs[child_def].shear.is_some() {
            let pc = if rng.next() % 2 == 0 { m.list[&a].color } else { m.list[&b].color };
            if let Some(c) = m.list.get_mut(&rid) {
                c.color = pc;
            }
        }
    }
    // 行動パックの genetics: 子は親それぞれから 1 つずつ受け継ぐ（main は親 a・hidden は親 b から。mutation_rate で範囲の中から選び直す。
    // どちらの親の値を main にするかは推測）
    if let Some(gn) = super::tables().defs[child_def].bpx.as_deref().and_then(|x| x.genetics.clone()) {
        let pg = |r: u64| m.list.get(&r).and_then(|x| x.bpx.as_ref()).map(|s| s.genes.clone()).unwrap_or_default();
        let (ga, gb) = (pg(a), pg(b));
        if ga.len() == gn.genes.len() && gb.len() == gn.genes.len() {
            let genes: Vec<(i32, i32)> = gn
                .genes
                .iter()
                .enumerate()
                .map(|(i, g)| {
                    let mut pick = |p: (i32, i32)| {
                        let v = if rng.next() % 2 == 0 { p.0 } else { p.1 };
                        if rng.f32() < gn.mutation { rng.range(g.range.0, g.range.1) } else { v }
                    };
                    (pick(ga[i]), pick(gb[i]))
                })
                .collect();
            if let Some(cm) = m.list.get_mut(&rid) {
                cm.bpx.get_or_insert_with(Default::default).genes = genes;
            }
        }
    }
    // trust: 繁殖させた人を信じる（BDS のキツネ。love_cause の人）
    if super::tables().defs[child_def].bpx.as_deref().is_some_and(|x| x.flags & crate::game::bp::entity::flag::TRUST != 0) {
        if let Some(rt) = cause.and_then(|c| sessions.get(&c)).map(|s| s.runtime_id as i64) {
            if let Some(cm) = m.list.get_mut(&rid) {
                cm.bpx.get_or_insert_with(Default::default).trusted.push(rt);
            }
        }
    }
    // 飼っている親の子は飼われて生まれる（entity_born → spawn_tame_baby。tame.rs）
    super::tame::born(m, rid, a, b);
    // 生まれた音: 子の目の高さで born（子の種類）。BDS 1.26.70.3 で撮った（牛: 出た所 +0.5525 = 高さ 1.3 × 子の大きさ 0.5 × 0.85）。
    // 子は出たばかりで、まだだれにも見せていない（AddActor のあとに鳴らす = first_sounds）。前は親の ambient.baby で、生まれたのが分からなかった（12/14 実機）
    if let Some(c) = m.list.get_mut(&rid) {
        let h = c.def().height * c.scale();
        let at = [c.pos[0], c.pos[1] + h * 0.85, c.pos[2]];
        c.first_sounds.push(("born", at));
    }
    if super::dbg() {
        eprintln!("モブ: {} {a} と {b} から子 {child_id} {rid}（{} tick で大人）", ta.id, dur * 20);
    }
    // 経験値 1〜7（domobloot に関わらず。BDS と同じ）
    if cause.is_some() {
        let xp = rng.range(1, 7);
        ents.orbs.spawn(shared, sessions, out, pos, xp, rng);
    }
}

/// 手に持つ物を 1 つ使う（クリエイティブは減らさない）。into があれば、その物に替える（バケツ → 牛乳）。
pub fn use_held(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, into: Option<Stack>, out: &mut Outbox) {
    let Some(s) = sessions.get_mut(&id) else { return };
    if s.game_mode == 1 && into.is_none() {
        return;
    }
    let slot = s.inv.held_slot as usize;
    let cur = s.inv.main[slot].clone();
    let Some(mut cur) = cur else { return };
    if s.game_mode != 1 {
        cur.count = cur.count.saturating_sub(1);
    }
    let left = (cur.count > 0).then_some(cur);
    match (left, into) {
        (None, Some(n)) => {
            s.inv.set(Inv::Main, slot, Some(n));
        }
        (left, Some(n)) => {
            s.inv.set(Inv::Main, slot, left);
            let (rest, touched) = s.inv.add(n, &shared.tables);
            for t in touched {
                s.resend_slot(t);
            }
            if let Some(r) = rest {
                s.events.push(crate::game::session::Event::Drop(vec![r]));
            }
        }
        (left, None) => {
            s.inv.set(Inv::Main, slot, left);
        }
    }
    s.resend_slot(slot);
    s.events.push(crate::game::session::Event::Equipment);
    let _ = out;
}

fn stack_of(shared: &Shared, name: &str, meta: u32) -> Option<Stack> {
    let info = shared.tables.by_name(name)?;
    Some(Stack { id: info.id, meta, count: 1, block_rid: shared.tables.item_block(name, meta), nbt: None, stack_id: 0 })
}

/// 名札の名前（アイテムの display.Name）
fn custom_name(h: &Stack) -> Option<String> {
    h.nbt.as_ref()?.compound("display")?.str("Name").map(String::from).filter(|n| !n.is_empty())
}

/// 毛を刈る（ハサミ・ディスペンサー共通）。刈れたら true（ハサミの耐久は呼ぶ側）。
pub fn shear(ents: &mut Entities, sessions: &HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, rng: &mut Rng, target: u64) -> bool {
    shear_at(ents, sessions, shared, out, rng, target, None)
}

/// 毛を刈る。`at` があれば音はその場所で（ディスペンサー: 出す所で ent なし。BDS 1.26.70.3）
#[allow(clippy::too_many_arguments)]
pub fn shear_at(ents: &mut Entities, sessions: &HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, rng: &mut Rng, target: u64, at: Option<[f32; 3]>) -> bool {
    let Some(m) = ents.mobs.list.get_mut(&target) else { return false };
    let d = m.def();
    let Some(table) = d.shear.as_ref() else { return false };
    // 銅のゴーレムは花を持っているときだけ切れる（more2.rs。BDS 1.26.70.3: 花が無ければ何も起きない）
    if m.dead.is_some() || m.sheared || m.is_baby() || d.id == "minecraft:copper_golem" {
        return false;
    }
    m.sheared = true;
    m.meta_dirty = true;
    let c = m.center();
    let ctx = defs::LootCtx { killed_by_player: true, looting: 0, on_fire: false, color: m.color, difficulty: shared.body.difficulty(), luck: 0 };
    let drops = super::tables().roll(table, &ctx, &shared.tables, rng);
    match at {
        Some(p) => send_to(out, &m.viewers, &mob_sound("shear", p, "")),
        None => send_to(out, &m.viewers, &mob_sound("shear", c, &d.id)),
    }
    for st in drops {
        let v = [(rng.f32() - 0.5) * 0.2, 0.3, (rng.f32() - 0.5) * 0.2];
        ents.spawn_item(shared, sessions, out, st, c, v, 10);
    }
    true
}

/// ムーシュルームの毛刈り: きのこを 5 つ落として牛になる（BDS 1.26.70.3: 出来事 2009・音 shear・きのこは 1 つずつ 5 個）。
pub fn shear_mooshroom(ents: &mut Entities, sessions: &HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, rng: &mut Rng, target: u64) -> bool {
    shear_mooshroom_at(ents, sessions, shared, out, rng, target, None)
}

/// ムーシュルームの毛刈り。`at` があれば音はその場所で・粒は体の真ん中（ディスペンサー。BDS 1.26.70.3: 2009 は y + 0.65）
#[allow(clippy::too_many_arguments)]
pub fn shear_mooshroom_at(ents: &mut Entities, sessions: &HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, rng: &mut Rng, target: u64, at: Option<[f32; 3]>) -> bool {
    let Some(m) = ents.mobs.list.get(&target) else { return false };
    if m.dead.is_some() || m.is_baby() || m.def().id != "minecraft:mooshroom" {
        return false;
    }
    let Some(cow) = super::tables().find("minecraft:cow") else { return false };
    let (pos, yaw, name, health, brown) = (m.pos, m.yaw, m.name.clone(), m.health, m.variant == 1);
    let c = m.center();
    match at {
        Some(p) => {
            send_to(out, &m.viewers, &pk::level_event(2009, c, 16));
            send_to(out, &m.viewers, &mob_sound("shear", p, ""));
        }
        None => {
            send_to(out, &m.viewers, &pk::level_event(2009, [pos[0], pos[1] + 1.1, pos[2]], 16));
            send_to(out, &m.viewers, &mob_sound("shear", c, "minecraft:mooshroom"));
        }
    }
    if let Some(st) = stack_of(shared, if brown { "minecraft:brown_mushroom" } else { "minecraft:red_mushroom" }, 0) {
        for _ in 0..5 {
            let v = [(rng.f32() - 0.5) * 0.2, 0.2 + rng.f32() * 0.05, (rng.f32() - 0.5) * 0.25];
            ents.spawn_item(shared, sessions, out, st.clone(), [pos[0], pos[1] + 1.125, pos[2]], v, 10);
        }
    }
    ents.mobs.remove(shared, target, out);
    let rid = ents.mobs.spawn_ex(shared, cow, pos, yaw, true, None);
    if let Some(n) = ents.mobs.list.get_mut(&rid) {
        n.name = name;
        n.health = health.min(n.health);
        n.persistent = true;
    }
    true
}

/// 鞍を付ける（触る・ディスペンサー共通）。付けたら true。
pub fn saddle(m: &mut Mob, out: &mut Outbox) -> bool {
    if !saddle_quiet(m) {
        return false;
    }
    send_to(out, &m.viewers, &mob_sound("saddle", m.center(), &m.def().id));
    true
}

/// 鞍を付ける（音は呼ぶ側で）
pub fn saddle_quiet(m: &mut Mob) -> bool {
    let d = m.def();
    if m.dead.is_some() || m.is_baby() || m.saddled {
        return false;
    }
    let Some(r) = d.ride.as_ref() else { return false };
    if !(r.saddle && (r.control != defs::Control::Ground || m.tamed || d.special == super::newmob::Special::Camel)) {
        return false;
    }
    m.saddled = true;
    m.persistent = true;
    m.meta_dirty = true;
    true
}

/// 触ったときの動き（乗る・取引より前に見る）。何かしたら true。
pub fn interact(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, target: u64, out: &mut Outbox, rng: &mut Rng) -> bool {
    let Some(s) = sessions.get(&id) else { return false };
    let creative = s.game_mode == 1;
    let sneaking = s.body.sneaking;
    let player_uid = s.runtime_id as i64;
    let Some(h) = s.inv.held().cloned() else {
        return false;
    };
    let item = shared.tables.name(h.id).to_string();
    // 水入りバケツで魚・ウーパールーパー・オタマジャクシをすくう（bucket.rs）
    if item == "minecraft:water_bucket" && super::bucket::catch(ents, sessions, shared, id, target, out) {
        return true;
    }
    let Some(m) = ents.mobs.list.get_mut(&target) else { return false };
    if m.dead.is_some() {
        return false;
    }
    let d = m.def();
    let c = m.center();
    let adult = !m.is_baby();
    // 名札
    if item == "minecraft:name_tag" {
        let Some(n) = custom_name(&h) else { return false };
        let prev = m.name.replace(n);
        m.persistent = true;
        m.meta_dirty = true;
        if let Some(s) = sessions.get(&id) {
            crate::script::events::name_tag(s, m, prev.as_deref());
        }
        use_held(sessions, shared, id, None, out);
        return true;
    }
    // 火打石でクリーパーに火を付ける（BDS の creeper.json の interact: flint_and_steel・耐久 1）
    if item == "minecraft:flint_and_steel" && d.brain == defs::Brain::Exploder && d.id == "minecraft:creeper" {
        if m.ai.lit {
            return false;
        }
        m.ai.lit = true;
        m.ai.fuse = m.ai.fuse.max(0);
        m.meta_dirty = true;
        send_to(out, &m.viewers, &mob_sound("fuse", c, &d.id));
        if !creative {
            let s = sessions.get_mut(&id).unwrap();
            if let Some(i) = shared.tables.info(h.id) {
                let slot = s.inv.held_slot as usize;
                s.inv.set(Inv::Main, slot, crate::game::survival::damage_stack(h, 1, i.durability));
                s.resend_slot(slot);
            }
        }
        return true;
    }
    // ハサミ（羊の毛）
    if item == "minecraft:shears" {
        if !shear_mooshroom(ents, sessions, shared, out, rng, target) && !shear(ents, sessions, shared, out, rng, target) {
            return false;
        }
        // ハサミの耐久
        let s = sessions.get_mut(&id).unwrap();
        if !creative {
            if let Some(i) = shared.tables.info(h.id) {
                let slot = s.inv.held_slot as usize;
                s.inv.set(Inv::Main, slot, crate::game::survival::damage_stack(h, 1, i.durability));
                s.resend_slot(slot);
            }
        }
        return true;
    }
    // 乳しぼり（牛・ムーシュルーム・ヤギ）
    // （BDS 1.26.70.3: ヤギの音は milk_suspiciously。ムーシュルームの仲間の名前は mushroomcow）
    if item == "minecraft:bucket" && h.meta == 0 && adult && (d.families.iter().any(|f| f == "cow" || f == "mushroomcow") || d.id == "minecraft:goat") {
        send_to(out, &m.viewers, &mob_sound(if d.id == "minecraft:goat" { "milk_suspiciously" } else { "milk" }, c, &d.id));
        if let Some(milk) = stack_of(shared, "minecraft:milk_bucket", 0) {
            use_held(sessions, shared, id, Some(milk), out);
        }
        return true;
    }
    // きのこシチュー（ムーシュルーム）
    if item == "minecraft:bowl" && adult && d.id == "minecraft:mooshroom" {
        send_to(out, &m.viewers, &mob_sound("milk_suspiciously", c, &d.id));
        if let Some(stew) = stack_of(shared, "minecraft:mushroom_stew", 0) {
            use_held(sessions, shared, id, Some(stew), out);
        }
        return true;
    }
    // イルカに魚（BDS 1.26.70.3: 1 つ減って出来事 72）
    if d.id == "minecraft:dolphin" && matches!(item.as_str(), "minecraft:cod" | "minecraft:salmon") {
        send_to(out, &m.viewers, &pk::actor_event(target, 72, 0));
        use_held(sessions, shared, id, None, out);
        return true;
    }
    // 染める（羊）
    if d.shear.is_some() {
        if let Some(col) = dye_colour(&item, h.meta) {
            if m.color != col {
                m.color = col;
                m.meta_dirty = true;
                // BDS 1.26.70.3: 染めた音の出来事 1065（足元）
                send_to(out, &m.viewers, &pk::level_event(1065, m.pos, 0));
                use_held(sessions, shared, id, None, out);
                return true;
            }
            return false;
        }
    }
    // 鞍（ブタ・ストライダー・飼い慣らした馬）
    if item == "minecraft:saddle" && saddle(m, out) {
        use_held(sessions, shared, id, None, out);
        return true;
    }
    // 飼い慣らす（オオカミの骨など）
    if let Some((items, chance)) = d.tame.as_ref() {
        if !m.tamed && items.iter().any(|i| *i == item) {
            use_held(sessions, shared, id, None, out);
            let m = ents.mobs.list.get_mut(&target).unwrap();
            if rng.f32() < *chance && crate::script::events::tamed_before(m, sessions.get(&id)) {
                m.tamed = true;
                m.owner = Some(player_uid);
                // 首輪は赤（BDS: wolf の on_tame_collar_color・cat の cat_tame が minecraft:color 14）
                if d.id == "minecraft:wolf" || d.id == "minecraft:cat" {
                    m.color = 14;
                }
                m.persistent = true;
                m.meta_dirty = true;
                crate::script::events::tamed(m, sessions.get(&id));
                send_to(out, &m.viewers, &pk::actor_event(target, 7, 0)); // TamingSucceeded
            } else {
                send_to(out, &m.viewers, &pk::actor_event(target, 6, 0)); // TamingFailed
            }
            return true;
        }
    }
    // 子供に餌（育つのが早まる）
    if !adult {
        if let Some(b) = d.baby.as_ref() {
            if let Some((_, g)) = b.feed.iter().find(|(n, _)| *n == item) {
                let cut = ((m.baby_ticks as f32) * g).ceil() as i32;
                m.baby_ticks = (m.baby_ticks - cut).max(1);
                // BDS 1.26.70.3: 子供に食べさせると出来事 60（育つ粒）だけ（大人の 21・57 は出ない）
                send_to(out, &m.viewers, &pk::actor_event(target, 60, 0));
                use_held(sessions, shared, id, None, out);
                return true;
            }
        }
        return false;
    }
    // 大人に餌 → 恋をする
    if let Some(br) = d.breed.as_ref() {
        if br.items.iter().any(|i| *i == item) && !sneaking {
            if m.love > 0 || m.breed_cd > 0 || (br.tame && !m.tamed) {
                return false;
            }
            m.love = LOVE_TICKS;
            m.love_cause = Some(id);
            m.persistent = true;
            m.meta_dirty = true;
            send_to(out, &m.viewers, &pk::actor_event(target, 21, 0));
            send_to(out, &m.viewers, &pk::actor_event(target, 57, ((h.id as i32) << 16) | h.meta as i32));
            if super::dbg() {
                eprintln!("モブ: {} {target} が恋をした", d.id);
            }
            // ウーパールーパーに熱帯魚入りバケツ: 水入りバケツが残る
            let into = if item.ends_with("_bucket") { stack_of(shared, "minecraft:water_bucket", 0) } else { None };
            use_held(sessions, shared, id, into, out);
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dyes() {
        assert_eq!(dye_colour("minecraft:red_dye", 0), Some(14));
        assert_eq!(dye_colour("minecraft:white_dye", 0), Some(0));
        assert_eq!(dye_colour("minecraft:light_blue_dye", 0), Some(3));
        assert_eq!(dye_colour("minecraft:ink_sac", 0), Some(15));
        assert_eq!(dye_colour("minecraft:dye", 1), Some(14));
        assert_eq!(dye_colour("minecraft:stone", 0), None);
    }
}
