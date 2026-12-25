//! ブロックエンティティ（チェスト・樽・かまど・シュルカーボックス・看板・ベッド・旗）の NBT と、かまどの精錬。
//! NBT のキーは BDS と同じ（id・Items（Slot・Name・Count・Damage・tag・Block）・x y z・Findable・pairx/pairz・pairlead・
//! BurnTime・CookTime・BurnDuration・StoredXPInt・facing）。精錬の進み方は dragonfly の block/smelter.go（MIT）。

use crate::game::items::{Stack, Tables};
use crate::proto::nbt::{Compound, Value};
use std::collections::HashMap;

/// ブロックの名前（minecraft: を除く）→ ブロックエンティティの id（入れ物と看板など）。
pub fn be_id(n: &str) -> Option<&'static str> {
    Some(match n {
        "chest" | "trapped_chest" => "Chest",
        // 銅のチェスト（錆び・ろう引きの 8 種）も BDS はブロックエンティティ Chest（setblock で撮った: {id Chest}）
        n if n.ends_with("copper_chest") => "Chest",
        "barrel" => "Barrel",
        "furnace" | "lit_furnace" => "Furnace",
        "blast_furnace" | "lit_blast_furnace" => "BlastFurnace",
        "smoker" | "lit_smoker" => "Smoker",
        "dispenser" => "Dispenser",
        "dropper" => "Dropper",
        "hopper" => "Hopper",
        "crafter" => "Crafter",
        "brewing_stand" => "BrewingStand",
        n if n.ends_with("shulker_box") => "ShulkerBox",
        // 独自ブロックの入れ物（block_entity の container）
        n if n.contains(':') => return custom_container_id(crate::game::addon_blocks::container_slots(n)?),
        _ => return None,
    })
}

/// ブロックエンティティの id → その入れ物の既定のブロックの名前（be_id の逆。向き・色・罠かどうかは id からは分からない）
pub fn block_of_be(id: &str) -> Option<&'static str> {
    Some(match id {
        "Chest" => "chest",
        "Barrel" => "barrel",
        "Furnace" => "furnace",
        "BlastFurnace" => "blast_furnace",
        "Smoker" => "smoker",
        "Dispenser" => "dispenser",
        "Dropper" => "dropper",
        "Hopper" => "hopper",
        "Crafter" => "crafter",
        "BrewingStand" => "brewing_stand",
        "ShulkerBox" => "undyed_shulker_box",
        _ => return None,
    })
}

/// ワールドに書く id（独自ブロックの入れ物は BDS 1.26.70.3 と同じ DataDriven。中では BlockContainer<数> で区別する）
pub fn saved_id(id: &str) -> &str {
    if id.starts_with("BlockContainer") {
        "DataDriven"
    } else {
        id
    }
}

/// 独自ブロックの入れ物の id（場所の数ごとに 1 つ。BlockContainer9 など）。BDS 1.26.70.3 は開くと窓の種類 37
fn custom_container_id(n: u8) -> Option<&'static str> {
    static IDS: std::sync::Mutex<Option<HashMap<u8, &'static str>>> = std::sync::Mutex::new(None);
    let mut g = IDS.lock().unwrap();
    Some(*g.get_or_insert_with(HashMap::new).entry(n).or_insert_with(|| Box::leak(format!("BlockContainer{n}").into_boxed_str())))
}

/// 入れ物の大きさ（入れ物でなければ 0）
pub fn container_size(id: &str) -> usize {
    if let Some(n) = id.strip_prefix("BlockContainer") {
        return n.parse().unwrap_or(0);
    }
    match id {
        "Chest" | "Barrel" | "ShulkerBox" => 27,
        "Furnace" | "BlastFurnace" | "Smoker" => 3,
        "Dispenser" | "Dropper" | "Crafter" => 9,
        "Hopper" => 5,
        // 材料 0・瓶 1〜3・燃料 4
        "BrewingStand" => 5,
        _ => 0,
    }
}

/// ContainerOpen の種類（gophertunnel protocol/container.go の ContainerType）
pub fn container_type(id: &str) -> u8 {
    if id.starts_with("BlockContainer") {
        return 37;
    }
    match id {
        "Furnace" => 2,
        "BlastFurnace" => 27,
        "Smoker" => 28,
        "Dispenser" => 6,
        "Dropper" => 7,
        "Hopper" => 8,
        // ContainerTypeCrafter
        "Crafter" => 36,
        "BrewingStand" => 4,
        _ => 0,
    }
}

pub fn is_smelter(id: &str) -> bool {
    matches!(id, "Furnace" | "BlastFurnace" | "Smoker")
}

/// Items リスト → 場所ごとの物
pub fn items_from_nbt(be: &Compound, size: usize, t: &Tables) -> Vec<Option<Stack>> {
    let mut v = vec![None; size];
    if let Some(Value::List(_, l)) = be.get("Items") {
        for e in l {
            if let Value::Compound(e) = e {
                if let Some((slot, s)) = crate::game::inventory::stack_from_nbt(e, t) {
                    if (slot as usize) < size && s.count > 0 {
                        v[slot as usize] = Some(s);
                    }
                }
            }
        }
    }
    v
}

/// 場所ごとの物 → Items リスト（空の場所は書かない。BDS と同じ）
pub fn items_to_nbt(items: &[Option<Stack>], t: &Tables, blocks: &crate::data::Blocks) -> Value {
    Value::List(
        10,
        items
            .iter()
            .enumerate()
            .filter_map(|(i, s)| s.as_ref().filter(|s| !s.is_empty()).map(|s| Value::Compound(crate::game::inventory::stack_to_nbt(s, i as u8, t, blocks))))
            .collect(),
    )
}

// ---- かまど ----

/// かまどの状態（tick）
#[derive(Clone, Debug, Default)]
pub struct Smelter {
    pub burn_time: i32,
    pub burn_duration: i32,
    pub cook_time: i32,
    /// ホッパーが抜いた分のたまった経験値（100 分の 1 の単位。BDS 1.26.70.3 の StoredXPInt: 金を 10 個抜くと 1000・ガラス 10 個で 100。
    /// 焼いただけでは増えない＝人が取ると、取った数と合わせて渡る）
    pub xp: i32,
    /// 前の tick の材料（id・値）。別の物に替わったら焼き直す（書き出さない）
    last: Option<(i16, u32)>,
}

impl Smelter {
    pub fn from_nbt(be: &Compound) -> Self {
        Smelter {
            burn_time: be.int("BurnTime").unwrap_or(0) as i32,
            burn_duration: be.int("BurnDuration").unwrap_or(0) as i32,
            cook_time: be.int("CookTime").unwrap_or(0) as i32,
            xp: be.int("StoredXPInt").unwrap_or(0) as i32,
            last: None,
        }
    }
    pub fn to_nbt(&self, be: &mut Compound) {
        be.insert("BurnTime", Value::Short(self.burn_time.clamp(0, i16::MAX as i32) as i16));
        be.insert("BurnDuration", Value::Short(self.burn_duration.clamp(0, i16::MAX as i32) as i16));
        be.insert("CookTime", Value::Short(self.cook_time.clamp(0, i16::MAX as i32) as i16));
        be.insert("StoredXPInt", Value::Short(self.xp.clamp(0, i16::MAX as i32) as i16));
    }
}

/// 精錬の表（材料の名前 → 焼き方）と燃料の表。バニラの表は data/vanilla/<版>/furnace.json（tools/furnace-recipes.py）。
pub struct SmeltTable {
    recipes: HashMap<String, Vec<crate::game::items::Smelt>>,
}

impl SmeltTable {
    pub fn load() -> Self {
        let raw: std::borrow::Cow<[u8]> = match std::env::var("KARO_VANILLA_DIR") {
            Ok(d) => std::fs::read(std::path::Path::new(&d).join("furnace.json")).map(Into::into).unwrap_or_else(|_| include_bytes!("../../../data/vanilla/1.26.66/furnace.json")[..].into()),
            Err(_) => include_bytes!("../../../data/vanilla/1.26.66/furnace.json")[..].into(),
        };
        let v: serde_json::Value = serde_json::from_slice(&raw).unwrap_or_default();
        let mut recipes: HashMap<String, Vec<_>> = HashMap::new();
        for r in v.as_array().into_iter().flatten() {
            let (Some(i), Some(o)) = (r["in"].as_str(), r["out"].as_str()) else { continue };
            let tags = r["tags"].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(String::from)).collect();
            recipes.entry(i.to_string()).or_default().push(crate::game::items::Smelt {
                id: r["id"].as_str().unwrap_or("").to_string(),
                in_meta: r["in_meta"].as_i64().unwrap_or(-1) as i32,
                out: o.to_string(),
                out_meta: r["out_meta"].as_u64().unwrap_or(0) as u32,
                count: r["count"].as_u64().unwrap_or(1) as u8,
                tags,
            });
        }
        SmeltTable { recipes }
    }

    pub fn len(&self) -> usize {
        self.recipes.values().map(|v| v.len()).sum()
    }

    /// 材料から、できる物（そのかまどで焼けなければ None）。
    /// 行動パックのレシピが先。パックが同じ identifier で上書きしたバニラのもの（tags が "delete" の furnace_beef など）は使わない。
    pub fn output(&self, input: &Stack, kind: &str, t: &Tables) -> Option<Stack> {
        let tag = match kind {
            "BlastFurnace" => "blast_furnace",
            "Smoker" => "smoker",
            "Campfire" => "campfire",
            "SoulCampfire" => "soul_campfire",
            _ => "furnace",
        };
        let name = t.name(input.id);
        let fits = |r: &&crate::game::items::Smelt| (r.in_meta < 0 || r.in_meta as u32 == input.meta) && r.tags.iter().any(|x| x == tag);
        let r = t.smelt_pack.get(name).and_then(|l| l.iter().find(fits)).or_else(|| {
            self.recipes.get(name)?.iter().filter(|r| r.id.is_empty() || !t.recipe_replaced.contains(&r.id)).find(fits)
        })?;
        let info = t.by_name(&r.out)?;
        Some(Stack { id: info.id, meta: r.out_meta, count: r.count, block_rid: t.item_block(&r.out, r.out_meta), nbt: None, stack_id: 0 })
    }
}

/// 燃料の時間（tick。溶鉱炉・燻製器はこの半分）と、燃えたあとに残る物の名前。
/// BDS 1.26.70.3 で全アイテムを 1 つずつかまどに入れて測った（12/22 par-craft KaroCrG。羊毛・カーペットは燃えない、木のハーフブロックは 300、
/// ボタンは 100 など Java と違う）。420 tick より長い物（溶岩入りバケツ・石炭・石炭ブロック・乾燥した昆布ブロック・ブレイズロッド）は minecraft.wiki Smelting の値
pub fn fuel(name: &str) -> Option<(i32, Option<&'static str>)> {
    // 行動パックの minecraft:fuel（秒）
    if let Some(d) = crate::game::bp::item::get(name).and_then(|x| x.fuel) {
        return (d > 0.0).then_some(((d * 20.0) as i32, None));
    }
    let n = name.strip_prefix("minecraft:").unwrap_or(name);
    const WOODS: &[&str] = &["oak", "spruce", "birch", "jungle", "acacia", "dark_oak", "mangrove", "cherry", "pale_oak", "poplar", "bamboo"];
    let wooden = |s: &str| {
        let s = s.strip_prefix("stripped_").unwrap_or(s);
        WOODS.iter().any(|w| s.strip_prefix(w).is_some_and(|r| r.starts_with('_')))
    };
    let t = match n {
        "lava_bucket" => return Some((20000, Some("minecraft:bucket"))),
        "coal_block" => 16000,
        "dried_kelp_block" => 4000,
        "blaze_rod" => 2400,
        "coal" | "charcoal" => 1600,
        "bow" | "crossbow" | "bowl" | "wooden_door" | "wooden_sword" | "wooden_pickaxe" | "wooden_axe" | "wooden_shovel" | "wooden_hoe" | "wooden_spear" => 200,
        "stick" | "wooden_button" | "azalea" | "flowering_azalea" | "mangrove_propagule" | "deadbush" | "leaf_litter" | "short_dry_grass" | "tall_dry_grass" => 100,
        "bamboo" | "scaffolding" => 50,
        "crafting_table" | "chest" | "trapped_chest" | "barrel" | "bookshelf" | "chiseled_bookshelf" | "lectern" | "loom" | "composter" | "jukebox"
        | "noteblock" | "fletching_table" | "cartography_table" | "smithing_table" | "ladder" | "banner" | "daylight_detector" | "fishing_rod"
        | "fence_gate" | "trapdoor" | "wooden_pressure_plate" | "mangrove_roots" => 300,
        _ if n.ends_with("_cushion") => 50,
        _ if n.ends_with("_sapling") => 100,
        _ if !wooden(n) => return None,
        _ if n.ends_with("_button") => 100,
        _ if n.ends_with("_hanging_sign") => 800,
        _ if n.ends_with("_boat") || n.ends_with("_raft") => 1200,
        _ if n.ends_with("_door") || n.ends_with("_sign") => 200,
        _ if ["_log", "_wood", "_planks", "_slab", "_fence", "_fence_gate", "_trapdoor", "_stairs", "_pressure_plate", "_shelf", "_block", "_mosaic"].iter().any(|s| n.ends_with(s)) => 300,
        _ => return None,
    };
    Some((t, None))
}

/// 醸造台の材料の枠に入る物。BDS 1.26.70.3 の全アイテムをホッパーで上から入れて測り（12/23）、画面の要求でも同じだった:
/// バニラの材料と、行動パックの醸造レシピの材料
pub fn brew_reagent(name: &str, t: &Tables) -> bool {
    BREW_REAGENTS.contains(&name.strip_prefix("minecraft:").unwrap_or(name))
        || t.brewing.iter().any(|b| t.name(b.reagent.0) == name)
        || t.brewing_containers.iter().any(|b| t.name(b.1) == name)
}
const BREW_REAGENTS: &[&str] = &[
    "blaze_powder", "breeze_rod", "dragon_breath", "fermented_spider_eye", "ghast_tear", "glistering_melon_slice", "glowstone_dust", "golden_carrot",
    "gunpowder", "ice_ball", "magma_cream", "nether_wart", "phantom_membrane", "pufferfish", "rabbit_foot", "redstone",
    "slime", "spider_eye", "stone", "sugar", "turtle_helmet", "web",
];

/// 醸造台の瓶の枠に入る物（画面の要求。空の瓶は BDS 1.26.70.3 でも断る）
pub fn brew_bottle(name: &str, t: &Tables) -> bool {
    matches!(name.strip_prefix("minecraft:").unwrap_or(name), "potion" | "splash_potion" | "lingering_potion")
        || t.brewing.iter().any(|b| t.name(b.input.0) == name)
        || t.brewing_containers.iter().any(|b| t.name(b.0) == name)
}

/// 画面から、その入れ物（id = opened_id）の slot 番へ新しく入れてよい物か。BDS 1.26.70.3 の画面の要求で測った（12/23）。
/// かまどの材料・できた物の枠は何でも入る（BDS も同じ）。燃料の枠は燃える物と空のバケツ。
pub fn slot_accepts(id: &str, slot: usize, name: &str, t: &Tables) -> bool {
    let n = name.strip_prefix("minecraft:").unwrap_or(name);
    match id {
        _ if is_smelter(id) => slot != 1 || n == "bucket" || fuel(name).is_some(),
        "BrewingStand" => match slot {
            0 => brew_reagent(name, t),
            1..=3 => brew_bottle(name, t),
            _ => n == "blaze_powder",
        },
        // シュルカーの中にシュルカーは入れない（色つきも全部。運営の了承 12/23）。すでに入っている物には触らない
        "ShulkerBox" => !n.ends_with("shulker_box"),
        _ => true,
    }
}

/// 焼いてできた物 1 個の経験値（100 分の 1 の単位）。
/// BDS 1.26.70.3 で、焼ける 163 種を 1 つずつ焼いてホッパーで抜き、かまどの StoredXPInt を読んだ（12/22）。
/// できた物で決まる。彩釉テラコッタ・ひび割れたネザーレンガ・ひび割れた磨かれたブラックストーンレンガは 0
pub fn smelt_xp(name: &str) -> i32 {
    match name.strip_prefix("minecraft:").unwrap_or(name) {
        "netherite_scrap" => 200,
        "gold_ingot" | "diamond" | "emerald" => 100,
        "iron_ingot" | "copper_ingot" | "redstone" => 70,
        "cooked_beef" | "cooked_chicken" | "cooked_cod" | "cooked_mutton" | "cooked_porkchop" | "cooked_rabbit" | "cooked_salmon" | "baked_potato" | "hardened_clay" => 35,
        "brick" => 30,
        "green_dye" | "lime_dye" | "lapis_lazuli" | "quartz" => 20,
        "charcoal" | "sponge" => 15,
        "coal" | "iron_nugget" | "gold_nugget" | "copper_nugget" | "stone" | "smooth_stone" | "deepslate" | "glass" | "smooth_sandstone" | "smooth_red_sandstone" | "smooth_quartz" | "smooth_basalt"
        | "netherbrick" | "resin_brick" | "popped_chorus_fruit" | "dried_kelp" | "leaf_litter" | "cracked_stone_bricks" | "cracked_deepslate_bricks" | "cracked_deepslate_tiles" => 10,
        _ => 0,
    }
}

/// たまった経験値（100 分の 1）を、渡す数にする。端数は確率（wiki の Smelting: 0.7 なら 70% で 1）
pub fn xp_points(h: i32, rng: &mut crate::game::items::Rng) -> i32 {
    h / 100 + ((rng.next() % 100) < (h % 100).max(0) as u64) as i32
}

/// 1 tick 進める（dragonfly の tickSmelting）。items は 0 材料・1 燃料・2 できた物。
/// 戻り値: (燃えているか, 変わった場所の番号)
pub fn tick_smelter(s: &mut Smelter, items: &mut [Option<Stack>], kind: &str, table: &SmeltTable, t: &Tables) -> (bool, Vec<usize>) {
    let (requirement, decrement) = if kind == "Furnace" { (200, 2) } else { (100, 4) };
    let mut changed = vec![];
    let input = items[0].clone().filter(|x| !x.is_empty());
    let product = items[2].clone().filter(|x| !x.is_empty());
    let out = input.as_ref().and_then(|i| table.output(i, kind, t));
    let can_smelt = match (&out, &product) {
        (Some(o), Some(p)) => p.same_kind(&Stack { stack_id: p.stack_id, ..o.clone() }) && p.count as u16 + o.count as u16 <= t.max_count(p.id) as u16,
        (Some(_), None) => true,
        _ => false,
    };
    // 途中で別の焼ける物に替えると、初めから焼き直す（BDS 1.26.70.3: 150 tick めに粗鉄を粗金に替えると、金は 350 tick めにできた。12/22）
    let now = input.as_ref().map(|i| (i.id, i.meta));
    if s.last.is_some() && now != s.last {
        s.cook_time = 0;
    }
    s.last = now;
    let mut lit = s.burn_time > 0;
    if s.burn_time <= 0 && can_smelt {
        if let Some(f) = items[1].clone().filter(|x| !x.is_empty()) {
            if let Some((dur, residue)) = fuel(t.name(f.id)) {
                // 溶鉱炉・燻製器は 2 倍の速さで焼き、燃料も半分の時間しか持たない（1 つで焼ける数はかまどと同じ）。
                // BDS 1.26.70.3 で測った（12/22）: 板 1 枚で かまど 300・溶鉱炉/燻製器 150 tick、棒 1 本で 100・50 tick
                let dur = if kind == "Furnace" { dur } else { (dur / 2).max(1) };
                s.burn_time = dur;
                s.burn_duration = dur;
                lit = true;
                items[1] = if f.count > 1 {
                    Some(Stack { count: f.count - 1, ..f })
                } else {
                    residue.and_then(|r| t.by_name(r)).map(|i| Stack { id: i.id, meta: 0, count: 1, block_rid: 0, nbt: None, stack_id: 0 })
                };
                changed.push(1);
            }
        }
    }
    if s.burn_time > 0 {
        s.burn_time -= 1;
        if can_smelt {
            s.cook_time += 1;
            if s.cook_time >= requirement {
                let o = out.unwrap();
                let i = input.unwrap();
                let i_id = i.id;
                items[0] = (i.count > 1).then(|| Stack { count: i.count - 1, ..i });
                items[2] = Some(match product {
                    Some(p) => Stack { count: p.count + o.count, ..p },
                    None => o,
                });
                s.cook_time -= requirement;
                // 濡れたスポンジを焼くと、燃料の場所の空のバケツに水が入る（BDS 1.26.70.3 で確かめた）
                if t.name(i_id) == "minecraft:wet_sponge" && items[1].as_ref().is_some_and(|f| f.count == 1 && t.name(f.id) == "minecraft:bucket") {
                    if let Some(w) = t.by_name("minecraft:water_bucket") {
                        items[1] = Some(Stack { id: w.id, meta: 0, count: 1, block_rid: 0, nbt: None, stack_id: 0 });
                        changed.push(1);
                    }
                }
                changed.push(0);
                changed.push(2);
            }
        } else if s.burn_time == 0 {
            s.burn_duration = 0;
        } else {
            s.cook_time = 0;
        }
    } else {
        s.burn_duration = 0;
        lit = false;
    }
    if s.cook_time > 0 && !lit {
        s.cook_time = (s.cook_time - decrement).max(0);
    }
    (lit, changed)
}

/// 動かす必要があるか（燃えている・焼いている途中・燃料と材料がそろっている）
pub fn smelter_active(s: &Smelter, items: &[Option<Stack>], kind: &str, table: &SmeltTable, t: &Tables) -> bool {
    if s.burn_time > 0 || s.cook_time > 0 {
        return true;
    }
    let has_fuel = items.get(1).and_then(|x| x.as_ref()).is_some_and(|f| fuel(t.name(f.id)).is_some());
    // できた物の置き場がふさがっていれば始まらない（前は材料と燃料だけを見ていたので、いっぱいのかまどをずっと読み込んだままにしていた）
    let can = || {
        let Some(o) = items.first().and_then(|x| x.as_ref()).and_then(|i| table.output(i, kind, t)) else { return false };
        match items.get(2).and_then(|x| x.as_ref()).filter(|x| !x.is_empty()) {
            Some(p) => p.same_kind(&Stack { stack_id: p.stack_id, ..o.clone() }) && p.count as u16 + o.count as u16 <= t.max_count(p.id) as u16,
            None => true,
        }
    };
    has_fuel && can()
}

// ---- 醸造台（dragonfly の block/brewer.go） ----

/// 醸造台の状態（tick）。NBT は BDS と同じ CookTime・FuelAmount・FuelTotal（Short）。
#[derive(Clone, Debug, Default)]
pub struct Brewer {
    /// 残りの醸造の時間（0 = 醸造していない。始めると 400 から減る）
    pub brew_time: i32,
    pub fuel: i32,
    pub fuel_total: i32,
    /// 醸造している材料（id・値。書き出さない）
    last: Option<(i16, u32)>,
}

impl Brewer {
    pub fn from_nbt(be: &Compound) -> Self {
        Brewer { brew_time: be.int("CookTime").unwrap_or(0) as i32, fuel: be.int("FuelAmount").unwrap_or(0) as i32, fuel_total: be.int("FuelTotal").unwrap_or(0) as i32, last: None }
    }
    pub fn to_nbt(&self, be: &mut Compound) {
        be.insert("CookTime", Value::Short(self.brew_time.clamp(0, 400) as i16));
        be.insert("FuelAmount", Value::Short(self.fuel.clamp(0, 20) as i16));
        be.insert("FuelTotal", Value::Short(self.fuel_total.clamp(0, 20) as i16));
    }
}

/// 瓶 1 本の醸造の結果（できなければ None）。名前の付いた瓶（ポーション・スプラッシュ・残留）と材料から。
pub fn brew_one(bottle: &Stack, reagent: &Stack, t: &Tables) -> Option<Stack> {
    for b in &t.brewing {
        if b.input == (bottle.id, bottle.meta) && b.reagent.0 == reagent.id && b.reagent.1 == reagent.meta {
            return Some(Stack { id: b.output.0, meta: b.output.1, count: 1, block_rid: 0, nbt: None, stack_id: 0 });
        }
    }
    for &(i, r, o) in &t.brewing_containers {
        if i == bottle.id && r == reagent.id {
            return Some(Stack { id: o, meta: bottle.meta, count: 1, block_rid: 0, nbt: None, stack_id: 0 });
        }
    }
    None
}

fn brewable(items: &[Option<Stack>], t: &Tables) -> bool {
    let Some(r) = items.first().and_then(|x| x.as_ref()) else { return false };
    (1..4).any(|i| items.get(i).and_then(|x| x.as_ref()).is_some_and(|b| brew_one(b, r, t).is_some()))
}

/// 1 tick 進める。戻り値: 変わった場所の番号・できあがった
pub fn tick_brewer(b: &mut Brewer, items: &mut [Option<Stack>], t: &Tables) -> (Vec<usize>, bool) {
    let mut changed = vec![];
    let blaze = t.by_name("minecraft:blaze_powder").map(|i| i.id);
    // 燃料が無くなったらブレイズパウダーを 1 つ使う（20 回分）。瓶や材料が無くても、置いたらすぐ減る（BDS 1.26.70.3 で確かめた。12/22）
    if b.fuel <= 0 {
        if let Some(f) = items[4].clone().filter(|f| Some(f.id) == blaze) {
            items[4] = (f.count > 1).then(|| Stack { count: f.count - 1, ..f });
            b.fuel = 20;
            b.fuel_total = 20;
            changed.push(4);
        }
    }
    if b.fuel <= 0 || !brewable(items, t) {
        b.brew_time = 0;
        if b.fuel <= 0 {
            b.fuel_total = 0;
        }
        return (changed, false);
    }
    // 始まった tick から 400 tick めにできる。途中で材料を替えると、次の tick から初めからやり直す（BDS 1.26.70.3: 材料を入れて 401・200 tick めに替えて 602。12/22）
    let now = items[0].as_ref().map(|r| (r.id, r.meta));
    let swapped = b.brew_time > 0 && b.last.is_some() && b.last != now;
    b.last = now;
    if swapped {
        b.brew_time = 0;
        return (changed, false);
    }
    if b.brew_time == 0 {
        b.brew_time = 400;
        return (changed, false);
    }
    b.brew_time -= 1;
    if b.brew_time > 0 {
        return (changed, false);
    }
    let r = items[0].clone().unwrap();
    for i in 1..4 {
        if let Some(out) = items[i].as_ref().and_then(|x| brew_one(x, &r, t)) {
            items[i] = Some(out);
            changed.push(i);
        }
    }
    // 材料を 1 つ使う（水入りバケツなどの残りは考えない）
    items[0] = (r.count > 1).then(|| Stack { count: r.count - 1, ..r });
    changed.push(0);
    b.fuel -= 1;
    b.brew_time = 0;
    (changed, true)
}

/// 動かす必要があるか（醸造の途中・材料と瓶と燃料がそろっている）
pub fn brewer_active(b: &Brewer, items: &[Option<Stack>], t: &Tables) -> bool {
    if b.brew_time > 0 {
        return true;
    }
    let blaze = t.by_name("minecraft:blaze_powder").map(|i| i.id);
    if b.fuel <= 0 {
        return items.get(4).and_then(|x| x.as_ref()).is_some_and(|f| Some(f.id) == blaze);
    }
    brewable(items, t)
}

#[cfg(test)]
mod smelt_names {
    use super::*;

    /// かまどの表の名前が、全部アイテム表にある（BDS のレシピには昔の名前が残っている: muttonRaw・fish・dye:4 など。
    /// tools/furnace-recipes.py が今の名前に直す。直っていないと、その物だけ黙って焼けない）
    #[test]
    fn every_name_is_an_item() {
        let t = Tables::load(&crate::data::vanilla_items());
        let table = SmeltTable::load();
        let mut bad = vec![];
        for (name, list) in &table.recipes {
            if t.by_name(name).is_none() {
                bad.push(name.clone());
            }
            for r in list {
                if t.by_name(&r.out).is_none() {
                    bad.push(r.out.clone());
                }
            }
        }
        bad.sort();
        bad.dedup();
        assert!(bad.is_empty(), "アイテム表に無い名前: {bad:?}");
    }

    #[test]
    fn campfire_cooks_the_nine() {
        let t = Tables::load(&crate::data::vanilla_items());
        let table = SmeltTable::load();
        for (raw, done) in [("beef", "cooked_beef"), ("chicken", "cooked_chicken"), ("cod", "cooked_cod"), ("salmon", "cooked_salmon"), ("mutton", "cooked_mutton"), ("porkchop", "cooked_porkchop"), ("rabbit", "cooked_rabbit"), ("potato", "baked_potato"), ("kelp", "dried_kelp")] {
            let i = t.by_name(&format!("minecraft:{raw}")).unwrap();
            let st = Stack { id: i.id, meta: 0, count: 1, block_rid: 0, nbt: None, stack_id: 0 };
            for kind in ["Campfire", "SoulCampfire", "Furnace", "Smoker"] {
                let out = table.output(&st, kind, &t).unwrap_or_else(|| panic!("{raw} が {kind} で焼けない"));
                assert_eq!(t.name(out.id), format!("minecraft:{done}"));
            }
            assert!(table.output(&st, "BlastFurnace", &t).is_none());
        }
        let stick = t.by_name("minecraft:stick").unwrap();
        assert!(table.output(&Stack { id: stick.id, meta: 0, count: 1, block_rid: 0, nbt: None, stack_id: 0 }, "Campfire", &t).is_none());
    }
}
