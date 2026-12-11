//! エンチャントの表と、作業ブロック（エンチャントテーブル・金床・砥石）の計算。
//! 番号・最大レベル・費用・珍しさ・付けられる道具・両立しない組は dragonfly の item/enchantment（MIT）と
//! バニラ（Java/統合版）の値にそろえる（dragonfly に無い聖なる力・虫特効・ドロップ増加・宝釣り・入れ食い・
//! 氷渡り・束縛の呪い・串刺し・激流・忠誠・召雷はバニラの値）。
//! NBT は BDS と同じ: tag.ench = [{id: Short, lvl: Short}]・tag.RepairCost（Int）・tag.display.Name・tag.Damage。

use super::items::{Rng, Stack, Tables};
use crate::proto::nbt::{Compound, Value};

/// 付けられる道具の種類（ビット）
pub mod cat {
    pub const SWORD: u32 = 1;
    pub const AXE: u32 = 2;
    pub const PICKAXE: u32 = 4;
    pub const SHOVEL: u32 = 8;
    pub const HOE: u32 = 16;
    pub const BOW: u32 = 32;
    pub const CROSSBOW: u32 = 64;
    pub const TRIDENT: u32 = 128;
    pub const ROD: u32 = 256;
    pub const HEAD: u32 = 512;
    pub const CHEST: u32 = 1024;
    pub const LEGS: u32 = 2048;
    pub const FEET: u32 = 4096;
    /// 耐久のある物ぜんぶ（ハサミ・火打石・盾・エリトラなども）
    pub const DURABLE: u32 = 8192;
    pub const MACE: u32 = 16384;
    /// 槍（1.26.x。剣と同じ攻撃のエンチャントと「突進」）
    pub const SPEAR: u32 = 32768;
    /// 身に着けられるが防具でない物（エリトラ・くり抜いたカボチャ・頭）: 束縛の呪い・消滅の呪いだけ
    pub const WEARABLE: u32 = 65536;
    /// コンパス類: 消滅の呪いだけ
    pub const COMPASS: u32 = 131072;
    pub const SHEARS: u32 = 262144;
    pub const ARMOUR: u32 = HEAD | CHEST | LEGS | FEET;
    pub const DIGGER: u32 = AXE | PICKAXE | SHOVEL | HOE;
}

/// エンチャント 1 種類。
pub struct Def {
    pub id: i32,
    pub name: &'static str,
    pub max: i32,
    /// 珍しさ: 10 ふつう・5 少し珍しい・2 珍しい・1 とても珍しい
    pub weight: i32,
    /// 付けられる道具（cat のビット）
    pub items: u32,
    /// テーブルでは出ない（宝）
    pub treasure: bool,
    pub curse: bool,
    /// 両立しない組（同じ番号の組どうしは並べられない。0 = 組なし）
    pub group: u8,
    /// レベルごとの (最小, 最大) の費用
    cost: fn(i32) -> (i32, i32),
}

impl Def {
    pub fn cost(&self, lvl: i32) -> (i32, i32) {
        (self.cost)(lvl)
    }
    /// 金床で付けるときの 1 レベルあたりの費用（珍しさから。本からなら半分）
    pub fn anvil_cost(&self) -> i32 {
        match self.weight {
            10 => 1,
            5 => 2,
            2 => 4,
            _ => 8,
        }
    }
}

macro_rules! def {
    ($id:expr, $n:expr, $max:expr, $w:expr, $items:expr, $tr:expr, $cu:expr, $g:expr, $c:expr) => {
        Def { id: $id, name: $n, max: $max, weight: $w, items: $items, treasure: $tr, curse: $cu, group: $g, cost: $c }
    };
}

use cat::*;

/// 統合版の番号の順（commands.rs の ENCHANTS と同じ）
pub static DEFS: &[Def] = &[
    def!(0, "protection", 4, 10, ARMOUR, false, false, 1, |l| (1 + (l - 1) * 11, 12 + (l - 1) * 11)),
    def!(1, "fire_protection", 4, 5, ARMOUR, false, false, 1, |l| (10 + (l - 1) * 8, 18 + (l - 1) * 8)),
    def!(2, "feather_falling", 4, 5, FEET, false, false, 0, |l| (5 + (l - 1) * 6, 11 + (l - 1) * 6)),
    def!(3, "blast_protection", 4, 2, ARMOUR, false, false, 1, |l| (5 + (l - 1) * 8, 13 + (l - 1) * 8)),
    def!(4, "projectile_protection", 4, 5, ARMOUR, false, false, 1, |l| (3 + (l - 1) * 6, 9 + (l - 1) * 6)),
    def!(5, "thorns", 3, 1, ARMOUR, false, false, 0, |l| (10 + 20 * (l - 1), 60 + 20 * (l - 1))),
    def!(6, "respiration", 3, 2, HEAD, false, false, 0, |l| (10 * l, 10 * l + 30)),
    def!(7, "depth_strider", 3, 2, FEET, false, false, 2, |l| (10 * l, 10 * l + 15)),
    def!(8, "aqua_affinity", 1, 2, HEAD, false, false, 0, |_| (1, 41)),
    def!(9, "sharpness", 5, 10, SWORD | AXE | SPEAR, false, false, 3, |l| (1 + (l - 1) * 11, 21 + (l - 1) * 11)),
    def!(10, "smite", 5, 5, SWORD | AXE | MACE | SPEAR, false, false, 3, |l| (5 + (l - 1) * 8, 25 + (l - 1) * 8)),
    def!(11, "bane_of_arthropods", 5, 5, SWORD | AXE | MACE | SPEAR, false, false, 3, |l| (5 + (l - 1) * 8, 25 + (l - 1) * 8)),
    def!(12, "knockback", 2, 5, SWORD | SPEAR, false, false, 0, |l| (5 + (l - 1) * 20, 55 + (l - 1) * 20)),
    def!(13, "fire_aspect", 2, 2, SWORD | MACE | SPEAR, false, false, 0, |l| (10 + (l - 1) * 20, 60 + (l - 1) * 20)),
    def!(14, "looting", 3, 2, SWORD | SPEAR, false, false, 0, |l| (15 + (l - 1) * 9, 65 + (l - 1) * 9)),
    def!(15, "efficiency", 5, 10, DIGGER | SHEARS, false, false, 0, |l| (1 + 10 * (l - 1), 51 + 10 * (l - 1))),
    def!(16, "silk_touch", 1, 1, DIGGER | SHEARS, false, false, 4, |_| (15, 65)),
    def!(17, "unbreaking", 3, 5, DURABLE, false, false, 0, |l| (5 + 8 * (l - 1), 55 + 8 * (l - 1))),
    def!(18, "fortune", 3, 2, DIGGER, false, false, 4, |l| (15 + (l - 1) * 9, 65 + (l - 1) * 9 + l)),
    def!(19, "power", 5, 10, BOW, false, false, 0, |l| (1 + (l - 1) * 10, 16 + (l - 1) * 10)),
    def!(20, "punch", 2, 2, BOW, false, false, 0, |l| (12 + (l - 1) * 20, 37 + (l - 1) * 20)),
    def!(21, "flame", 1, 2, BOW, false, false, 0, |_| (20, 50)),
    def!(22, "infinity", 1, 1, BOW, false, false, 5, |_| (20, 50)),
    def!(23, "luck_of_the_sea", 3, 2, ROD, false, false, 0, |l| (15 + (l - 1) * 9, 65 + (l - 1) * 9)),
    def!(24, "lure", 3, 2, ROD, false, false, 0, |l| (15 + (l - 1) * 9, 65 + (l - 1) * 9)),
    def!(25, "frost_walker", 2, 2, FEET, true, false, 2, |l| (10 * l, 10 * l + 15)),
    def!(26, "mending", 1, 2, DURABLE, true, false, 5, |l| (25 * l, 25 * l + 50)),
    def!(27, "binding", 1, 1, ARMOUR | WEARABLE, true, true, 0, |_| (25, 50)),
    def!(28, "vanishing", 1, 1, DURABLE | ARMOUR | WEARABLE | COMPASS, true, true, 0, |_| (25, 50)),
    def!(29, "impaling", 5, 2, TRIDENT, false, false, 0, |l| (1 + (l - 1) * 8, 21 + (l - 1) * 8)),
    def!(30, "riptide", 3, 2, TRIDENT, false, false, 6, |l| (10 + l * 7, 50)),
    def!(31, "loyalty", 3, 5, TRIDENT, false, false, 6, |l| (5 + l * 7, 50)),
    def!(32, "channeling", 1, 1, TRIDENT, false, false, 0, |_| (25, 50)),
    def!(33, "multishot", 1, 2, CROSSBOW, false, false, 7, |_| (20, 50)),
    def!(34, "piercing", 4, 10, CROSSBOW, false, false, 7, |l| (1 + (l - 1) * 10, 50)),
    def!(35, "quick_charge", 3, 5, CROSSBOW, false, false, 0, |l| (12 + (l - 1) * 20, 50)),
    def!(36, "soul_speed", 3, 1, FEET, true, false, 0, |l| (10 * l, 10 * l + 15)),
    def!(37, "swift_sneak", 3, 1, LEGS, true, false, 0, |l| (25 * l, 25 * l + 50)),
    def!(38, "wind_burst", 3, 2, MACE, true, false, 0, |l| (15 + (l - 1) * 9, 65 + (l - 1) * 9)),
    def!(39, "density", 5, 5, MACE, false, false, 3, |l| (5 + (l - 1) * 8, 25 + (l - 1) * 8)),
    def!(40, "breach", 4, 5, MACE, false, false, 3, |l| (15 + (l - 1) * 9, 65 + (l - 1) * 9)),
    // 突進（槍。1.26.x。番号は BDS 1.26.70.3 の EnchantmentTypes の並びから。費用は Java の値）
    def!(41, "lunge", 3, 5, SPEAR, false, false, 0, |l| (5 + (l - 1) * 8, 25 + (l - 1) * 8)),
];

pub fn def(id: i32) -> Option<&'static Def> {
    DEFS.get(id as usize).filter(|d| d.id == id)
}

/// 2 つが並べられるか（同じ種類どうしは「並べられる」とする）。
pub fn compatible(a: i32, b: i32) -> bool {
    if a == b {
        return true;
    }
    let (Some(x), Some(y)) = (def(a), def(b)) else { return true };
    // 激流は忠誠・召雷と両立しない（忠誠と召雷は両立する）
    if (a == 30 && b == 32) || (a == 32 && b == 30) {
        return false;
    }
    if (a == 31 && b == 32) || (a == 32 && b == 31) {
        return true;
    }
    x.group == 0 || x.group != y.group
}

/// アイテムの種類（cat のビット）。本は 0（どれでも付けられる扱いは呼ぶ側で）。
pub fn category(t: &Tables, id: i16) -> u32 {
    let Some(info) = t.info(id) else { return 0 };
    let n = info.name.trim_start_matches("minecraft:");
    let mut c = 0;
    // 行動パックの enchantable（slot）
    if let Some((slot, _)) = crate::game::bp::item::get(&info.name).and_then(|x| x.enchant.as_ref()) {
        c |= crate::game::bp::item::enchant_bits(slot);
        // enchantable を書いた物は耐久が無くても修繕・耐久力・消滅が付く（BDS 1.26.70.3: durability の無い mc:mod_boots・mod_sanctions_sword）
        c |= DURABLE;
    }
    if let Some((tool, _)) = &info.tool {
        c |= match tool.as_str() {
            "sword" => SWORD,
            "axe" => AXE,
            "pickaxe" => PICKAXE,
            "shovel" => SHOVEL,
            "hoe" => HOE,
            _ => 0,
        };
    }
    c |= match info.armour.as_deref() {
        Some("head") => HEAD,
        Some("chest") => CHEST,
        Some("legs") => LEGS,
        Some("feet") => FEET,
        _ => 0,
    };
    c |= match n {
        "bow" => BOW,
        "crossbow" => CROSSBOW,
        "trident" => TRIDENT,
        "fishing_rod" => ROD,
        "mace" => MACE,
        "shears" => SHEARS,
        // 12/11 BDS 1.26.70.3 の canAddEnchantment で測った（tools/use-cmp/item-probe）
        "turtle_helmet" => HEAD,
        "elytra" | "carved_pumpkin" | "skeleton_skull" | "wither_skeleton_skull" | "zombie_head" | "player_head" | "creeper_head" | "dragon_head" | "piglin_head" => WEARABLE,
        "compass" | "lodestone_compass" | "recovery_compass" => COMPASS,
        _ if n.ends_with("_spear") => SPEAR,
        _ => 0,
    };
    if info.durability > 0 {
        c |= DURABLE;
    }
    // 狼の鎧にはエンチャントが付かない（BDS: enchantable の部品が無い）
    if n == "wolf_armor" {
        c = 0;
    }
    c
}

/// エンチャントのしやすさ（素材ごと。0 = テーブルで付けられない）
pub fn enchant_value(t: &Tables, id: i16) -> i32 {
    if let Some((_, v)) = crate::game::bp::item::get(t.name(id)).and_then(|x| x.enchant.as_ref()) {
        return *v;
    }
    let n = t.name(id).trim_start_matches("minecraft:");
    if n == "book" {
        return 1;
    }
    let c = category(t, id);
    if c & (BOW | CROSSBOW | TRIDENT | ROD) != 0 {
        return 1;
    }
    if c & MACE != 0 {
        return 15;
    }
    if c & ARMOUR != 0 {
        return match n.split('_').next().unwrap_or("") {
            "leather" => 15,
            "chainmail" => 12,
            "iron" => 9,
            "golden" => 25,
            "diamond" => 10,
            "netherite" => 15,
            "turtle" => 9,
            "copper" => 8,
            _ => 0,
        };
    }
    if c & (SWORD | DIGGER) != 0 {
        return match n.split('_').next().unwrap_or("") {
            "wooden" => 15,
            "stone" => 5,
            "iron" => 14,
            "golden" => 22,
            "diamond" => 10,
            "netherite" => 15,
            "copper" => 13,
            _ => 0,
        };
    }
    0
}

/// エンチャント（NBT の ench: id・lvl）。
pub fn list(st: &Stack) -> Vec<(i32, i32)> {
    match st.nbt.as_ref().and_then(|n| n.get("ench")) {
        Some(Value::List(_, l)) => l.iter().filter_map(|e| if let Value::Compound(c) = e { Some((c.int("id")? as i32, c.int("lvl").unwrap_or(1) as i32)) } else { None }).collect(),
        _ => vec![],
    }
}

pub fn level(st: &Stack, id: i32) -> i32 {
    list(st).iter().find(|e| e.0 == id).map(|e| e.1).unwrap_or(0)
}

/// エンチャントを書き直す（空なら ench を消す）。
pub fn set_list(st: &mut Stack, l: &[(i32, i32)]) {
    let mut tag = st.nbt.clone().unwrap_or_default();
    if l.is_empty() {
        tag.0.retain(|(k, _)| k != "ench");
    } else {
        let v = l.iter().map(|&(id, lvl)| Value::Compound(Compound::new().with("id", Value::Short(id as i16)).with("lvl", Value::Short(lvl as i16)))).collect();
        tag.insert("ench", Value::List(10, v));
    }
    st.nbt = (!tag.0.is_empty()).then_some(tag);
}

fn tag_int(st: &Stack, k: &str) -> i32 {
    st.nbt.as_ref().and_then(|n| n.int(k)).unwrap_or(0) as i32
}

fn set_tag_int(st: &mut Stack, k: &str, v: i32) {
    let mut tag = st.nbt.clone().unwrap_or_default();
    if v == 0 {
        tag.0.retain(|(x, _)| x != k);
    } else {
        tag.insert(k, Value::Int(v));
    }
    st.nbt = (!tag.0.is_empty()).then_some(tag);
}

pub fn repair_cost(st: &Stack) -> i32 {
    tag_int(st, "RepairCost")
}

pub fn damage(st: &Stack) -> i32 {
    tag_int(st, "Damage")
}

pub fn set_damage(st: &mut Stack, d: i32) {
    set_tag_int(st, "Damage", d.max(0));
}

/// 名前を付ける（空なら消す。BDS: tag.display.Name）
pub fn set_name(st: &mut Stack, name: &str) {
    let mut tag = st.nbt.clone().unwrap_or_default();
    let mut disp = tag.compound("display").cloned().unwrap_or_default();
    if name.is_empty() {
        disp.0.retain(|(k, _)| k != "Name");
    } else {
        disp.insert("Name", Value::String(name.to_string()));
    }
    if disp.0.is_empty() {
        tag.0.retain(|(k, _)| k != "display");
    } else {
        tag.insert("display", Value::Compound(disp));
    }
    st.nbt = (!tag.0.is_empty()).then_some(tag);
}

pub fn custom_name(st: &Stack) -> Option<String> {
    match st.nbt.as_ref()?.compound("display")?.get("Name") {
        Some(Value::String(s)) => Some(s.clone()),
        _ => None,
    }
}

// ---- エンチャントテーブル（dragonfly の session/handler_enchanting.go） ----

/// 3 つの候補（必要なレベル・付くエンチャント）。付けられない物なら None。
pub fn table_options(t: &Tables, item: &Stack, seed: u32, bookshelves: i32) -> Option<[(i32, Vec<(i32, i32)>); 3]> {
    let value = enchant_value(t, item.id);
    if value <= 0 || !list(item).is_empty() {
        return None;
    }
    let mut r = Rng::seeded(seed as u64 ^ 0x9e37_79b9_7f4a_7c15);
    let b = bookshelves.clamp(0, 15);
    let base = r.below(8) + 1 + (b >> 1) + r.below(b + 1);
    let costs = [(base / 3).max(1), base * 2 / 3 + 1, base.max(b * 2)];
    let book = t.name(item.id) == "minecraft:book";
    let cat = category(t, item.id);
    let mk = |r: &mut Rng, lvl: i32| -> Vec<(i32, i32)> {
        let bonus = (r.f32() + r.f32() - 1.0) * 0.15;
        let mut cost = lvl + 1 + r.below(value / 4 + 1) + r.below(value / 4 + 1);
        cost = ((cost as f32 + cost as f32 * bonus).round() as i32).max(1);
        let mut avail: Vec<(i32, i32)> = vec![];
        for d in DEFS {
            if d.treasure || (!book && d.items & cat == 0) {
                continue;
            }
            for l in (1..=d.max).rev() {
                let (lo, hi) = d.cost(l);
                if cost >= lo && cost <= hi {
                    avail.push((d.id, l));
                    break;
                }
            }
        }
        let mut out = vec![];
        let pick = |r: &mut Rng, avail: &mut Vec<(i32, i32)>| -> Option<(i32, i32)> {
            let total: i32 = avail.iter().map(|e| def(e.0).map(|d| d.weight).unwrap_or(1)).sum();
            if total <= 0 {
                return None;
            }
            let mut x = r.below(total);
            for i in 0..avail.len() {
                x -= def(avail[i].0).map(|d| d.weight).unwrap_or(1);
                if x < 0 {
                    return Some(avail.remove(i));
                }
            }
            None
        };
        let Some(first) = pick(r, &mut avail) else { return out };
        out.push(first);
        while r.below(50) <= cost {
            let last = out.last().unwrap().0;
            avail.retain(|e| compatible(last, e.0) && e.0 != last);
            let Some(e) = pick(r, &mut avail) else { break };
            out.push(e);
            cost /= 2;
        }
        // 本は 2 つ以上選ばれたら 1 つ落とす（Java の EnchantmentHelper と同じ）
        if book && out.len() > 1 {
            let i = r.below(out.len() as i32) as usize;
            out.remove(i);
        }
        out
    };
    let o0 = mk(&mut r, costs[0]);
    let o1 = mk(&mut r, costs[1]);
    let o2 = mk(&mut r, costs[2]);
    if o0.is_empty() && o1.is_empty() && o2.is_empty() {
        return None;
    }
    Some([(costs[0], o0), (costs[1], o1), (costs[2], o2)])
}

/// 決まったレベルで付ける（ドロップ表の enchant_with_levels: 釣りの宝の弓・釣り竿・本）。
/// 選び方はテーブルと同じ（Java の EnchantmentHelper.selectEnchantment）。treasure なら宝（修繕・呪いなど）も出る。本はエンチャントの本になる。
pub fn enchant_with_levels(t: &Tables, item: &Stack, levels: i32, treasure: bool, r: &mut Rng) -> Stack {
    let value = enchant_value(t, item.id).max(1);
    let book = t.name(item.id) == "minecraft:book";
    let cat = category(t, item.id);
    let bonus = (r.f32() + r.f32() - 1.0) * 0.15;
    let mut cost = levels.max(1) + 1 + r.below(value / 4 + 1) + r.below(value / 4 + 1);
    cost = ((cost as f32 + cost as f32 * bonus).round() as i32).max(1);
    let mut avail: Vec<(i32, i32)> = vec![];
    for d in DEFS {
        if (d.treasure && !treasure) || (!book && d.items & cat == 0) {
            continue;
        }
        for l in (1..=d.max).rev() {
            let (lo, hi) = d.cost(l);
            if cost >= lo && cost <= hi {
                avail.push((d.id, l));
                break;
            }
        }
    }
    let pick = |r: &mut Rng, avail: &mut Vec<(i32, i32)>| -> Option<(i32, i32)> {
        let total: i32 = avail.iter().map(|e| def(e.0).map(|d| d.weight).unwrap_or(1)).sum();
        if total <= 0 {
            return None;
        }
        let mut x = r.below(total);
        for i in 0..avail.len() {
            x -= def(avail[i].0).map(|d| d.weight).unwrap_or(1);
            if x < 0 {
                return Some(avail.remove(i));
            }
        }
        None
    };
    let mut out = vec![];
    if let Some(first) = pick(r, &mut avail) {
        out.push(first);
        while r.below(50) <= cost {
            let last = out.last().unwrap().0;
            avail.retain(|e| compatible(last, e.0) && e.0 != last);
            let Some(e) = pick(r, &mut avail) else { break };
            out.push(e);
            cost /= 2;
        }
    }
    if out.is_empty() {
        return item.clone();
    }
    apply_table(t, item, &out)
}

/// テーブルで付けた物（本はエンチャントの本になる）。
pub fn apply_table(t: &Tables, item: &Stack, ench: &[(i32, i32)]) -> Stack {
    let mut out = item.clone();
    out.count = 1;
    if t.name(item.id) == "minecraft:book" {
        if let Some(b) = t.by_name("minecraft:enchanted_book") {
            out.id = b.id;
            out.meta = 0;
            out.block_rid = 0;
        }
    }
    set_list(&mut out, ench);
    out
}

// ---- 金床（dragonfly の session/handler_anvil.go） ----

/// 直す材料（道具の素材）
pub fn repair_material(t: &Tables, item: i16, material: i16) -> bool {
    // 行動パックの repairable（自分自身は合わせる方で扱う）
    if let Some(x) = crate::game::bp::item::get(t.name(item)).filter(|x| !x.repair.is_empty()) {
        return item != material && x.repair.iter().any(|r| r == t.name(material));
    }
    let n = t.name(item).trim_start_matches("minecraft:");
    let m = t.name(material).trim_start_matches("minecraft:");
    let want: &[&str] = match n.split('_').next().unwrap_or("") {
        _ if n == "elytra" => &["phantom_membrane"],
        _ if n == "turtle_helmet" => &["turtle_scute", "scute"],
        _ if n == "shield" => &["oak_planks", "spruce_planks", "birch_planks", "jungle_planks", "acacia_planks", "dark_oak_planks", "mangrove_planks", "cherry_planks", "bamboo_planks", "crimson_planks", "warped_planks", "pale_oak_planks", "planks"],
        _ if n == "mace" => &["breeze_rod"],
        "wooden" => &["oak_planks", "spruce_planks", "birch_planks", "jungle_planks", "acacia_planks", "dark_oak_planks", "mangrove_planks", "cherry_planks", "bamboo_planks", "crimson_planks", "warped_planks", "pale_oak_planks", "planks"],
        "stone" => &["cobblestone", "cobbled_deepslate", "blackstone"],
        "iron" | "chainmail" => &["iron_ingot"],
        "golden" => &["gold_ingot"],
        "diamond" => &["diamond"],
        "netherite" => &["netherite_ingot"],
        "leather" => &["leather"],
        "copper" => &["copper_ingot"],
        _ => &[],
    };
    want.contains(&m)
}

/// 金床の結果: (できた物, 経験値のレベル, 材料を使う数（0 = 全部）)。Err は作れない。
pub fn anvil(t: &Tables, input: &Stack, material: Option<&Stack>, rename: Option<&str>, creative: bool) -> Result<(Stack, i32, u8), String> {
    let mut result = input.clone();
    let durability = t.info(input.id).map(|i| i.durability).unwrap_or(-1);
    let mut anvil_cost = repair_cost(input);
    if let Some(m) = material {
        anvil_cost += repair_cost(m);
    }
    let (mut action, mut rename_cost, mut used) = (0i32, 0i32, 0u8);
    if let Some(m) = material {
        let book = t.name(m.id) == "minecraft:enchanted_book" && !list(m).is_empty();
        if durability > 0 && repair_material(t, input.id, m.id) {
            // 材料 1 個で最大耐久の 1/4 ずつ直す
            let mut d = damage(&result);
            if d <= 0 {
                return Err("もう直っている".into());
            }
            while d > 0 && (used as u32) < m.count as u32 {
                d -= durability / 4;
                used += 1;
                action += 1;
            }
            set_damage(&mut result, d.max(0));
        } else {
            let durable = durability > 0;
            if !book && (m.id != input.id || !durable) {
                return Err("直せない組み合わせ".into());
            }
            if durable && !book {
                // 同じ道具どうし: 残りの耐久を足して 12% おまけ
                let left = (durability - damage(input)) + (durability - damage(m)) + durability * 12 / 100;
                let nd = (durability - left).max(0);
                if nd < damage(input) {
                    set_damage(&mut result, nd);
                    action += 2;
                }
            }
            let in_book = t.name(input.id) == "minecraft:enchanted_book";
            let cat = category(t, input.id);
            let mut ench = list(&result);
            let (mut ok_any, mut bad_any) = (false, false);
            for (id, lvl) in list(m) {
                let Some(d) = def(id) else { continue };
                let mut compat = in_book || d.items & cat != 0;
                for (other, _) in list(input) {
                    if other != id && !compatible(id, other) {
                        compat = false;
                        action += 1;
                    }
                }
                if !compat {
                    bad_any = true;
                    continue;
                }
                ok_any = true;
                let mut new_lvl = lvl;
                let mut lvl_cost = lvl;
                if let Some(&(_, have)) = list(input).iter().find(|e| e.0 == id) {
                    if have > lvl || (have == lvl && lvl >= d.max) {
                        bad_any = true;
                        continue;
                    }
                    if have == lvl {
                        new_lvl += 1;
                    }
                    lvl_cost = new_lvl - have;
                }
                let rc = if book { (d.anvil_cost() / 2).max(1) } else { d.anvil_cost() };
                ench.retain(|e| e.0 != id);
                ench.push((id, new_lvl));
                action += rc * lvl_cost;
                if input.count > 1 {
                    action = 40;
                }
            }
            if !durable && bad_any && !ok_any {
                return Err("付けられるエンチャントが無い".into());
            }
            set_list(&mut result, &ench);
        }
    }
    if let Some(name) = rename {
        if custom_name(input).as_deref().unwrap_or("") != name {
            rename_cost = 1;
            action += 1;
            set_name(&mut result, name);
        }
    }
    let mut cost = action + anvil_cost;
    if action <= 0 {
        return Err("何もしていない".into());
    }
    if rename_cost == action && rename_cost > 0 && cost >= 40 {
        cost = 39;
    }
    if cost >= 40 && !creative {
        return Err("高すぎる".into());
    }
    // 次の費用（名前だけなら上げない）
    let mut next = repair_cost(&result);
    if let Some(m) = material {
        next = next.max(repair_cost(m));
    }
    if rename_cost != action || rename_cost == 0 {
        next = next * 2 + 1;
    }
    set_tag_int(&mut result, "RepairCost", next);
    Ok((result, cost, used))
}

// ---- 砥石（dragonfly の session/handler_grindstone.go） ----

/// 砥石の結果と、出る経験値。
pub fn grindstone(t: &Tables, a: Option<&Stack>, b: Option<&Stack>, rng: &mut Rng) -> Result<(Stack, i32), String> {
    let (first, second) = match (a, b) {
        (Some(x), Some(y)) => (x, Some(y)),
        (Some(x), None) | (None, Some(x)) => (x, None),
        (None, None) => return Err("何も入っていない".into()),
    };
    if first.count > 1 || second.is_some_and(|s| s.count > 1) {
        return Err("1 個ずつ".into());
    }
    let mut result = first.clone();
    let mut all = list(first);
    if let Some(s) = second {
        if s.id != first.id || s.meta != first.meta {
            return Err("違う物".into());
        }
        let durability = t.info(first.id).map(|i| i.durability).unwrap_or(-1);
        if durability <= 0 {
            return Err("耐久の無い物".into());
        }
        all.extend(list(s));
        let left = (durability - damage(first)) + (durability - damage(s)) + durability * 5 / 100;
        set_damage(&mut result, (durability - left).max(0));
    }
    let mut total = 0;
    for &(id, lvl) in &all {
        if let Some(d) = def(id) {
            if !d.curse {
                total += d.cost(lvl).0;
            }
        }
    }
    let xp = if total > 0 {
        let m = (total + 1) / 2;
        m + rng.below(m.max(1))
    } else {
        0
    };
    let keep: Vec<(i32, i32)> = list(&result).into_iter().filter(|e| def(e.0).is_some_and(|d| d.curse)).collect();
    set_list(&mut result, &keep);
    set_tag_int(&mut result, "RepairCost", 0);
    // 呪いの無いエンチャントの本は、ただの本へ
    if keep.is_empty() && t.name(result.id) == "minecraft:enchanted_book" {
        if let Some(b) = t.by_name("minecraft:book") {
            result.id = b.id;
        }
    }
    Ok((result, xp))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups() {
        assert!(!compatible(0, 1));
        assert!(compatible(0, 5));
        assert!(!compatible(9, 10));
        assert!(!compatible(16, 18));
        assert!(!compatible(30, 31));
        assert!(!compatible(30, 32));
        assert!(compatible(31, 32));
        assert!(!compatible(33, 34));
        for (i, d) in DEFS.iter().enumerate() {
            assert_eq!(d.id as usize, i, "{}", d.name);
        }
    }
}
