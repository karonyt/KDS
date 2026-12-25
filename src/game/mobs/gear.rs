//! モブ（防具立て以外）の防具と、拾って装備する（BDS の minecraft:equipment・behavior.pickup_items・shareables）。
//!
//! - 湧いたとき: equipment の表（zombie_equipment.json など）を振る。防具は頭・胴・脚・足へ、ほかは手へ。
//!   防具の確率は表の条件（random_difficulty_chance・random_regional_difficulty_chance）と tiers で決まる（defs.rs）。
//! - 拾う: pickup_items のあるモブ。pickup_based_on_chance なら湧いたときに 0.55 × 地域の難しさで拾えるかが決まる（Java の Zombie と同じ）。
//!   shareables の priority が小さいほど良い物。空いている場所か、今の物より良い物だけ拾い、前の物は落とす。拾った物は死んだら必ず落とす。
//! - 死んだとき: 場所ごとに slot_drop_chance（書いていなければ 8.5%）＋ ドロップ増加 1 レベルあたり 1%。人に倒されたときだけ。
//!   拾った物でない物は耐久をランダムに減らして落とす（Java の dropCustomDeathLoot）。
//! - 見せる: MobArmorEquipment（統合版）・SET_EQUIPMENT（Java。src/java/ents.rs）。
//! - 防具の防御点でダメージを減らす（ride.rs の armor_formula）。頭に何かかぶっていれば日に当たっても燃えず、かぶり物が傷む。
use super::Mob;
use crate::game::entities::Entities;
use crate::game::items::{Rng, Stack, Tables};
use crate::game::players::Outbox;
use crate::game::session::{Session, Shared};
use crate::nethernet::server::ConnId;
use serde_json::Value;
use std::collections::HashMap;

/// 場所: 0 頭・1 胴・2 脚・3 足・4 手
pub const MAIN: usize = 4;

/// 表から読む決まり（mobs.json の slot_drop・pickup）
#[derive(Clone, Debug, Default)]
pub struct GearDef {
    /// 頭・胴・脚・足・手の落とす確率
    pub drop: [f32; 5],
    pub pickup: Option<Pickup>,
}

#[derive(Clone, Debug, Default)]
pub struct Pickup {
    /// shareables に無い物も手に持つ
    pub any: bool,
    /// 拾えるかを湧いたときの運で決める
    pub chance: bool,
    pub excluded: Vec<String>,
    /// (名前, meta（無ければ None）, priority)
    pub items: Vec<(String, Option<u32>, i32)>,
}

/// モブが着ている物
#[derive(Clone, Debug, Default)]
pub struct Gear {
    pub armor: [Option<Stack>; 4],
    /// 左手（/replaceitem entity … slot.weapon.offhand と BDS の記録から。防具立ては armor_stand.rs）
    pub off: Option<Stack>,
    /// 拾った物（死んだら必ず落とす）: 0〜3 防具・4 手
    pub picked: u8,
    pub can_pick: bool,
    /// 防具の防御点（ItemInfo.defence の合計。refresh で付け直す）
    pub pts: f32,
    /// 防具の丈夫さの合計（ダイヤ 2・ネザライト 3。人と同じ＝survival::toughness）
    pub tough: f32,
}

const SLOTS: [&str; 5] = ["slot.armor.head", "slot.armor.chest", "slot.armor.legs", "slot.armor.feet", "slot.weapon.mainhand"];

pub fn parse_def(v: &Value) -> Option<Box<GearDef>> {
    let sd = v.get("slot_drop");
    let pk = v.get("pickup");
    if sd.is_none() && pk.is_none() {
        return None;
    }
    let mut d = GearDef { drop: [0.085; 5], pickup: None };
    if let Some(o) = sd.and_then(|x| x.as_object()) {
        for (k, c) in o {
            if let Some(i) = SLOTS.iter().position(|s| s == k) {
                d.drop[i] = c.as_f64().unwrap_or(0.085) as f32;
            }
        }
    }
    if let Some(p) = pk {
        let items = p["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| {
                let n = x.get(0)?.as_str()?;
                let pr = x.get(1).and_then(|y| y.as_i64()).unwrap_or(0) as i32;
                // minecraft:skull:1 のような meta つき
                let (name, meta) = match n.rsplit_once(':') {
                    Some((a, b)) if a.contains(':') && b.parse::<u32>().is_ok() => (a.to_string(), b.parse().ok()),
                    _ => (n.to_string(), None),
                };
                Some((name, meta, pr))
            })
            .collect();
        d.pickup = Some(Pickup {
            any: p["any"].as_bool().unwrap_or(false),
            chance: p["chance"].as_bool().unwrap_or(false),
            excluded: p["excluded"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect(),
            items,
        });
    }
    Some(Box::new(d))
}

/// 拾う動きを自分で持つモブ（newmob.rs などが別に扱う）。ここでは拾わない
fn own_pickup(id: &str) -> bool {
    matches!(id, "minecraft:fox" | "minecraft:piglin" | "minecraft:allay" | "minecraft:sulfur_cube" | "minecraft:pillager" | "minecraft:vindicator" | "minecraft:evocation_illager" | "minecraft:villager_v2" | "minecraft:villager")
}

/// 物を入れる場所（防具なら頭〜足、かぼちゃ・頭は頭、ほかは手）
pub fn slot_of(st: &Stack, t: &Tables) -> usize {
    let info = t.info(st.id);
    match info.and_then(|i| i.armour.as_deref()) {
        Some("head") | Some("helmet") => 0,
        Some("chest") | Some("chestplate") => 1,
        Some("legs") | Some("leggings") => 2,
        Some("feet") | Some("boots") => 3,
        _ => {
            let n = t.name(st.id);
            if n == "minecraft:carved_pumpkin" || n.ends_with("_skull") || n.ends_with("_head") || n == "minecraft:skull" {
                0
            } else {
                MAIN
            }
        }
    }
}

impl Mob {
    pub fn armor(&self) -> &[Option<Stack>] {
        match self.gear.as_ref() {
            Some(g) => &g.armor,
            None => &[],
        }
    }

    pub fn has_armor(&self) -> bool {
        self.armor().iter().any(|a| a.is_some())
    }

    pub fn gear_mut(&mut self) -> &mut Gear {
        self.gear.get_or_insert_with(Default::default)
    }

    /// 場所に入れる（0〜3 防具・4 手）
    pub fn set_slot(&mut self, slot: usize, st: Option<Stack>) {
        if slot == MAIN {
            self.equipment = st;
        } else {
            self.gear_mut().armor[slot] = st;
        }
    }

    pub fn slot(&self, slot: usize) -> Option<&Stack> {
        if slot == MAIN {
            self.equipment.as_ref()
        } else {
            self.armor().get(slot).and_then(|x| x.as_ref())
        }
    }
}

/// 湧いたとき: 表を振った物を場所へ分ける。拾えるかも決める
pub fn on_spawn(m: &mut Mob, rolled: Vec<Stack>, t: &Tables, rng: &mut Rng, regional: f32) {
    for st in rolled {
        let slot = slot_of(&st, t);
        if m.slot(slot).is_none() {
            let mut one = st;
            one.count = one.count.max(1);
            m.set_slot(slot, Some(one));
        }
    }
    refresh(m, t);
    let d = m.def();
    if let Some(p) = d.gear.as_ref().and_then(|g| g.pickup.as_ref()) {
        if !own_pickup(&d.id) {
            // Java の Zombie.finalizeSpawn: setCanPickUpLoot(random < 0.55 × 地域の難しさ)
            let can = !p.chance || rng.f32() < 0.55 * regional;
            if can {
                m.gear_mut().can_pick = true;
            }
        }
    }
}

/// 統合版の MobArmorEquipment（頭・胴・脚・足・体）。隊長の旗・馬の鎧も一緒に。何も無ければ None
pub fn armor_packet(m: &Mob, t: &Tables) -> Option<Vec<u8>> {
    if !m.has_armor() {
        return None;
    }
    let mut a: Vec<Option<Stack>> = m.armor().to_vec();
    if a[0].is_none() && m.captain {
        a[0] = super::raid::ominous_banner(t);
    }
    Some(crate::proto::packets::packet(32, |w| {
        w.varu64(m.rid);
        for s in &a {
            crate::game::inventory::write_instance(w, s, t);
        }
        crate::game::inventory::write_instance(w, &super::ride::body_item(m), t);
    }))
}

/// 着ている物を見ている人へ送り直す
/// 防具立てが手に持つ物（ディスペンサーから。BDS 1.26.70.3: 剣・つるはし・棒は持った。石・弓・トーテム・旗は落とした）
fn hand_held(n: &str) -> bool {
    HAND_HELD.contains(&n) || ["_sword", "_pickaxe", "_axe", "_shovel", "_hoe", "_spear"].iter().any(|x| n.ends_with(x))
}

// BDS 1.26.70.3 で防具立てに 1 つずつ: 持った = 剣・つるはし・斧・シャベル・クワ・槍・棒・骨・ブレイズロッド・ブリーズロッド・釣り竿・
// ニンジン付きの棒・歪んだキノコ付きの棒・メイス・クロスボウ。落とした = 石・弓・トーテム・旗・望遠鏡・リード・竹・松明・羊毛
const HAND_HELD: [&str; 9] = ["stick", "bone", "blaze_rod", "breeze_rod", "fishing_rod", "carrot_on_a_stick", "warped_fungus_on_a_stick", "mace", "crossbow"];

/// ディスペンサーが前のモブ・防具立てに着せる・持たせる（その場所が空いているときだけ）。できたら true。
/// BDS 1.26.70.3: 防具は素材ごとの armor.equip_*（頭は高さの 0.85・足は足元・ほかは真ん中。ent はそのモブ）・手に持たせる物は音なし
pub fn dispense_onto(m: &mut Mob, one: Stack, t: &Tables, out: &mut Outbox) -> bool {
    use super::armor_stand::{self as stand, Slot};
    if m.dead.is_some() {
        return false;
    }
    let name = t.name(one.id).to_string();
    let n = name.trim_start_matches("minecraft:");
    let slot = match stand::slot_of(&name, t.info(one.id)) {
        Some(i) => Slot::Armor(i),
        None if n == "shield" => Slot::Off,
        None if hand_held(n) => Slot::Main,
        None => return false,
    };
    if m.stand.is_some() {
        return stand::replace(m, slot, Some(one), true, t, out).is_ok();
    }
    if !wears(m) {
        return false;
    }
    let snd = stand::equip_sound(&name, t.info(one.id), slot);
    match slot {
        Slot::Armor(i) => {
            if m.slot(i).is_some() {
                return false;
            }
            m.set_slot(i, Some(one));
            m.gear_mut().picked |= 1 << i;
            refresh(m, t);
            send(m, out, t);
        }
        Slot::Main => {
            if m.equipment.is_some() {
                return false;
            }
            m.set_slot(MAIN, Some(one));
            m.gear_mut().picked |= 1 << MAIN;
            super::send_to(out, &m.viewers, &crate::game::inventory::mob_equipment(m.rid, &m.equipment, 0, 0, t));
        }
        // モブの左手は持っていない（BDS はゾンビに盾を持たせる）
        Slot::Off => return false,
    }
    m.persistent = true;
    if let Some((snd, y)) = snd {
        let h = m.size().1;
        super::send_to(out, &m.viewers, &super::said(m, snd, [m.pos[0], m.pos[1] + h * y, m.pos[2]]));
    }
    true
}

/// ディスペンサーから着せられるモブか。BDS 1.26.70.3 で鉄のヘルメットを 1 回ずつ:
/// 着た = ゾンビ・ハスク・ドラウンド・村人ゾンビ・ゾンビピグリン・スケルトン・ストレイ・沼地のスケルトン・ピグリン・ピグリンブルート・ウィッチ・エヴォーカー。
/// 落とした = ウィザースケルトン・ピリジャー・ヴィンディケーター・エンダーマン・キツネ・アレイ・牛・豚・村人
/// （定義の equip_item の有無とは合わない。1 回ずつなので、運で決まっている分があるかもしれない）
fn wears(m: &Mob) -> bool {
    matches!(
        m.def().id.trim_start_matches("minecraft:"),
        "zombie" | "husk" | "drowned" | "zombie_villager" | "zombie_villager_v2" | "zombie_pigman" | "skeleton" | "stray" | "bogged" | "piglin" | "piglin_brute" | "witch" | "evocation_illager"
    )
}

pub fn send(m: &Mob, out: &mut Outbox, t: &Tables) {
    let pk = armor_packet(m, t).unwrap_or_else(|| crate::game::inventory::mob_armor(m.rid, &[], t));
    super::send_to(out, &m.viewers, &pk);
}

/// 左手の物を見ている人へ
pub fn send_off(m: &Mob, out: &mut Outbox, t: &Tables) {
    let off = m.gear.as_ref().map(|g| g.off.clone()).unwrap_or_default();
    super::send_to(out, &m.viewers, &crate::game::inventory::mob_equipment(m.rid, &off, 1, 0, t));
}

/// 着ている物が変わったら呼ぶ（防御点を数え直す）
pub fn refresh(m: &mut Mob, t: &Tables) {
    if let Some(g) = m.gear.as_mut() {
        g.pts = g.armor.iter().flatten().filter_map(|a| t.info(a.id)).map(|i| i.defence).sum();
        g.tough = g.armor.iter().flatten().map(|a| crate::game::survival::toughness(t.name(a.id))).sum();
    }
}

/// 生まれつきの防御点（Java の Zombie の ARMOR 2.0。ハスク・ドラウンド・ゾンビ村人・ゾンビピグリンも同じ）。
/// BDS 1.26.66 で、裸のゾンビに /damage 5 entity_attack が 4 回でなく 5 回かかるので確かめた（20 − 4 × 4.92 > 0）
fn base_points(m: &Mob) -> f32 {
    let d = m.def();
    if d.families.iter().any(|f| f == "zombie") || matches!(d.id.as_str(), "minecraft:zombie_villager" | "minecraft:zombie_villager_v2" | "minecraft:zombie_pigman" | "minecraft:evocation_illager") {
        // エヴォーカーも 3 の傷が 2.94（BDS 1.26.70.3 12/22）
        2.0
    } else if d.id == "minecraft:shulker" {
        // 閉じている時だけ 20（BDS 1.26.70.3: 殴る 4 が、閉じていると 1.12・開いていると 4。12/26 bp/KaroDup2。12/22 に 3 が 0.78 だったのも
        // 閉じた物）。前は開いていても 20 で、仲間の弾の傷が 4 でなく 1.12 だった（#1545）
        if m.ai.x.shk.peek == 0 { 20.0 } else { 0.0 }
    } else if d.id == "minecraft:magma_cube" {
        // 大きさ 1・2・4 で 3・6・12（BDS で 3 の傷が 2.46・1.74）
        3.0 * m.variant.clamp(1, 4) as f32
    } else {
        0.0
    }
}

/// 防具でダメージを減らす（落下・火・魔法などは減らさない。ride.rs と同じ）
pub fn reduce(m: &Mob, dmg: f32, cause: &str) -> f32 {
    let pts = m.gear.as_ref().map(|g| g.pts).unwrap_or(0.0) + base_points(m);
    if pts <= 0.0 || matches!(cause, "fall" | "fire_tick" | "magic" | "starve" | "drowning" | "void" | "suffocation" | "wither" | "freezing" | "stalagmite" | "sonic_boom" | "override" | "self_destruct" | "fly_into_wall") {
        return dmg;
    }
    // BDS 1.26.70.3（12/22、ダイヤの防具 4 点のゾンビ）: 6 → 1.56・9 → 2.61 ＝ 防御 20（生まれつきの 2 を足しても 20 まで）・丈夫さ 8。
    // メイスのブリーチも効く（6 が III で 4.26・IV で 5.16 ＝ 1 段で減る割合が 15 ポイント下がる）。式は survival.rs の armour_reduction と同じ
    let tough = m.gear.as_ref().map(|g| g.tough).unwrap_or(0.0);
    let pts = pts.min(20.0);
    let cut = 0.04 * (pts * 0.2).max(pts - dmg / (2.0 + tough / 4.0)) - 0.15 * crate::game::survival::breach() as f32;
    let r = dmg * (1.0 - cut.max(0.0));
    if super::dbg() {
        eprintln!("モブ: 防具 {} {} 点 {cause} {dmg} → {r}（体力 {}）", m.def().id, pts, m.health);
    }
    r
}

/// 日に当たる: 頭に何かあれば燃えず、かぶり物が 0〜1 傷む（壊れたら消える）。燃えないなら true
pub fn sun_blocked(m: &mut Mob, out: &mut Outbox, t: &Tables, rng: &mut Rng) -> bool {
    let Some(g) = m.gear.as_mut() else { return false };
    let Some(h) = g.armor[0].as_mut() else { return false };
    let max = t.info(h.id).map(|i| i.durability).unwrap_or(-1);
    if max > 0 {
        let d = crate::game::enchant::damage(h) + rng.below(2);
        if d >= max {
            g.armor[0] = None;
            refresh(m, t);
            send(m, out, t);
        } else {
            crate::game::enchant::set_damage(h, d);
        }
    }
    true
}

/// 拾って身に着けた物だけを取り出す（倒されたピグリンの子が落とす分）
pub fn picked_drops(m: &mut Mob) -> Vec<Stack> {
    let picked = m.gear.as_ref().map(|g| g.picked).unwrap_or(0);
    (0..5).filter(|s| picked & (1 << s) != 0).filter_map(|s| if s == MAIN { m.equipment.take() } else { m.gear.as_mut().and_then(|g| g.armor[s].take()) }).collect()
}

/// 死んだときに落とす物（人に倒されたときだけ。拾った物は必ず）
pub fn drops(m: &mut Mob, by_player: bool, looting: i32, t: &Tables, rng: &mut Rng) -> Vec<Stack> {
    let d = m.def();
    // 行動パックのモブは equipment の slot_drop_chance（bp_gear.rs）
    let rates = d.gear.as_ref().map(|g| g.drop).or_else(|| super::bp_gear::rates(d)).unwrap_or([0.085; 5]);
    let picked = m.gear.as_ref().map(|g| g.picked).unwrap_or(0);
    let mut v = vec![];
    for slot in 0..5 {
        let sure = picked & (1 << slot) != 0;
        let Some(st) = (if slot == MAIN { m.equipment.take() } else { m.gear.as_mut().and_then(|g| g.armor[slot].take()) }) else { continue };
        let rate = rates[slot];
        // 1.0 以上の場所は殺した相手を問わず落とす（Java の dropCustomDeathLoot の f > 1・BDS の /kill でも落ちた: gt-join bpcap）
        if !(sure || rate >= 1.0 || (by_player && rng.f32() < rate + 0.01 * looting as f32)) {
            continue;
        }
        let mut st = st;
        // 拾った物・必ず落とす場所（1.0 以上）でなければ、耐久をランダムに（Java: max − random(1 + random(max(max − 3, 1)))）
        let max = t.info(st.id).map(|i| i.durability).unwrap_or(-1);
        if !sure && rate < 1.0 && max > 0 {
            let r = rng.below((max - 3).max(1));
            let left = rng.below(1 + r);
            crate::game::enchant::set_damage(&mut st, (max - left).clamp(0, max - 1));
        }
        v.push(st);
    }
    v
}

/// 今の物より良いか（priority が小さいほど良い。表に無い物は 99）
fn priority(p: &Pickup, st: &Stack, t: &Tables) -> Option<i32> {
    let n = t.name(st.id);
    p.items.iter().find(|(name, meta, _)| name == n && meta.is_none_or(|m| m == st.meta)).map(|x| x.2)
}

fn excluded(p: &Pickup, st: &Stack, t: &Tables) -> bool {
    let n = t.name(st.id);
    p.excluded.iter().any(|e| e == n || (e == "tag:is_spear" && n.ends_with("_spear")))
}

/// 拾う（0.5 秒ごと）: 近くの落ちている物で、空いている場所か今より良い物を拾う
pub fn pickup_tick(m: &mut super::Mobs, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng) {
    if ents.items.is_empty() {
        return;
    }
    let now = m.tick;
    let pickers: Vec<u64> = m.list.values().filter(|x| x.gear.as_ref().is_some_and(|g| g.can_pick) && x.dead.is_none() && (now + x.rid) % 10 == 3 && !x.viewers.is_empty()).map(|x| x.rid).collect();
    let t = &shared.tables;
    for rid in pickers {
        let mb = &m.list[&rid];
        let d = mb.def();
        let Some(p) = d.gear.as_ref().and_then(|g| g.pickup.as_ref()) else { continue };
        if mb.is_baby() && d.id.contains("villager") {
            continue;
        }
        let (pos, dim) = (mb.pos, mb.dim);
        // 3 ブロック以内で、欲しい物のいちばん近いもの
        let want = |st: &Stack, mb: &Mob| -> bool {
            if excluded(p, st, t) {
                return false;
            }
            let slot = slot_of(st, t);
            let pr = priority(p, st, t);
            match mb.slot(slot) {
                None => pr.is_some() || (p.any && slot == MAIN),
                Some(cur) => match (pr, priority(p, cur, t)) {
                    (Some(a), Some(b)) => a < b,
                    (Some(_), None) => true,
                    _ => false,
                },
            }
        };
        let near = ents
            .items
            .values()
            .filter(|it| it.dim == dim && it.pickup_delay == 0 && d2(it.pos, pos) < 3.0 * 3.0 && want(&it.stack, mb))
            .min_by(|a, b| d2(a.pos, pos).total_cmp(&d2(b.pos, pos)))
            .map(|it| (it.rid, it.pos));
        let Some((irid, ipos)) = near else { continue };
        let mb = m.list.get_mut(&rid).unwrap();
        if d2(ipos, pos) > 1.6 * 1.6 {
            // 寄っていく（追っている相手がいなければ）
            if mb.ai.target.is_none() {
                mb.ai.goal = Some((ipos, 1.0));
                mb.ai.path.clear();
            }
            continue;
        }
        let Some(it) = ents.items.remove(&irid) else { continue };
        crate::script::events::owner_gone(irid);
        let mut one = it.stack.clone();
        one.count = 1;
        one.stack_id = 0;
        let slot = slot_of(&one, t);
        let old = mb.slot(slot).cloned();
        let was_picked = mb.gear.as_ref().is_some_and(|g| g.picked & (1 << slot) != 0);
        mb.set_slot(slot, Some(one));
        mb.gear_mut().picked |= 1 << slot;
        refresh(mb, t);
        mb.persistent = true;
        out.broadcast(sessions, &crate::game::entities::take_item_actor(irid, rid), None);
        out.broadcast(sessions, &crate::proto::packets::remove_actor(irid as i64), None);
        if slot == MAIN {
            super::send_to(out, &mb.viewers, &crate::game::inventory::mob_equipment(rid, &mb.equipment, 0, 0, t));
        } else {
            send(mb, out, t);
        }
        let c = mb.center();
        if super::dbg() {
            eprintln!("モブ: {} {rid} が {} を拾った（場所 {slot}）", d.id, t.name(it.stack.id));
        }
        // 残り・前の物を落とす（前の物は拾った物か、落とす確率で）
        if it.stack.count > 1 {
            let mut rest = it.stack.clone();
            rest.count -= 1;
            ents.spawn_item(shared, sessions, out, rest, it.pos, [0.0; 3], 0);
        }
        if let Some(o) = old {
            let rate = d.gear.as_ref().map(|g| g.drop[slot]).unwrap_or(0.085);
            if was_picked || rng.f32() < rate {
                ents.spawn_item(shared, sessions, out, o, c, [0.0, 0.2, 0.0], 10);
            }
        }
    }
}

fn d2(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)
}

// ---- 保存（BDS と同じ名前: Armor 4・Mainhand 1） ----

pub fn save(m: &Mob, c: &mut crate::proto::nbt::Compound, t: &Tables, blocks: &crate::data::Blocks) {
    if m.stand.is_some() {
        return;
    }
    if m.has_armor() {
        c.insert("Armor", super::armor_stand::item_list(m.armor(), t, blocks));
    }
    if m.equipment.is_some() {
        c.insert("Mainhand", super::armor_stand::item_list(std::slice::from_ref(&m.equipment), t, blocks));
    }
    let g = m.gear.as_ref();
    if let Some(g) = g.filter(|g| g.off.is_some()) {
        c.insert("Offhand", super::armor_stand::item_list(std::slice::from_ref(&g.off), t, blocks));
    }
    if g.is_some_and(|g| g.can_pick) {
        c.insert("CanPickUpLoot", crate::proto::nbt::Value::Byte(1));
    }
    if let Some(g) = g.filter(|g| g.picked != 0) {
        c.insert("KaroPicked", crate::proto::nbt::Value::Byte(g.picked as i8));
    }
}

pub fn load(m: &mut Mob, c: &crate::proto::nbt::Compound, t: &Tables) {
    if m.stand.is_some() {
        return;
    }
    // 読み込みでは表を振らない（spawn_ex の event が None）。保存した物だけ
    for (i, a) in super::armor_stand::read_list(c, "Armor", t).into_iter().take(4).enumerate() {
        if a.is_some() {
            m.gear_mut().armor[i] = a;
        }
    }
    if let Some(h) = super::armor_stand::read_list(c, "Mainhand", t).into_iter().next().flatten() {
        m.equipment = Some(h);
    }
    if let Some(h) = super::armor_stand::read_list(c, "Offhand", t).into_iter().next().flatten() {
        m.gear_mut().off = Some(h);
    }
    if c.int("CanPickUpLoot") == Some(1) {
        m.gear_mut().can_pick = true;
    }
    if let Some(p) = c.int("KaroPicked").filter(|&p| p != 0) {
        m.gear_mut().picked = p as u8;
    }
    refresh(m, t);
}
