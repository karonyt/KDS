//! ブロックの種類の表（起動後の初回に 1 度だけ作って使い回す）。
//! どのブロックが流れる・落ちる・育つか、水を含めるか（統合版の 2 層目）、水に流されるか。
//! 名前の一覧は dragonfly の block/*.go（sourceWaterDisplacer・flowingWaterDisplacer・LiquidRemovable・RandomTicker）から写した。

use crate::game::blocks::state;
use crate::game::session::Shared;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Liq {
    Water,
    Lava,
}

/// 木の形（苗木の種類）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tree {
    Oak,
    Birch,
    Spruce,
    Jungle,
    Acacia,
    DarkOak,
    Cherry,
    PaleOak,
    Poplar,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum K {
    None,
    /// 液体（depth 1〜8、8 が水源。falling は上から落ちてきたもの、still は minecraft:water / lava）
    Liquid { t: Liq, depth: i32, falling: bool, still: bool },
    /// 下が空くと落ちる（砂・砂利・金床・ドラゴンの卵など）
    Falling,
    /// コンクリートパウダー（水に触れると固まる。中身は固まったブロック）
    Powder(u32),
    /// 小麦・にんじん・じゃがいも・ビートルート（beet）・トーチフラワー
    Crop { beet: bool },
    /// カボチャ・スイカの茎
    Stem { melon: bool },
    Cane,
    Cactus,
    Bamboo,
    BambooSapling,
    Kelp,
    /// 足場（安定度・底の板。scaffold.rs）
    Scaffold,
    Wart,
    Cocoa,
    Berry,
    Sapling(Tree),
    Grass,
    Mycelium,
    Leaves,
    Ice,
    /// 薄氷（氷渡りで出来る。frost.rs）
    FrostedIce,
    Snow,
    Fire,
    SoulFire,
    Farmland,
    /// 土の道（上に固い物が来たら土に）
    Path,
    /// 生きたサンゴ（水が無いと死んだサンゴに。true = ブロック）
    Coral(bool),
    /// 光っているレッドストーン鉱石（中身は消えたときのブロック）
    LitOre(u32),
    Vine,
    /// 洞窟のツタ・垂れるツタ（下へ伸びる）・ねじれツタ（上へ伸びる）
    Tendril { up: bool },
    /// つらら（1.26.70。明るい所・マグマの上・ネザーでとける）
    Icicle,
    /// 鍾乳石（下がっている根元の 2 つ上が水・溶岩なら、先の下の大釜にたまる）
    Dripstone,
    /// 大釜（雨・雪がたまる。cauldron.rs）
    Cauldron,
    /// 濃い硫黄（1.26.70。上の水と下の熱で状態が変わり、蒸気を噴く。sulfur.rs）
    Sulfur,
    /// ネザーゲート（地上でゾンビピグリンが湧く。portal.rs）
    Portal,
    /// 大きなドリップリーフの葉（big_dripleaf_head = 1。傾く。dripleaf.rs）
    Dripleaf,
    /// キノコ（広がる）・コーラスの花・ナイリウム・目玉の花・カメの卵・乾いたガスト・マングローブの芽・乾いたスポンジ（plants.rs）
    Mushroom,
    /// ピッチャーの作物（grow.rs）
    Pitcher,
    ChorusFlower,
    Nylium,
    Eyeblossom,
    Turtle,
    Ghast,
    Propagule,
    Sponge,
    /// 泡の柱（bubble.rs）
    Bubble,
    /// きしむ心臓（plants.rs）
    Heart,
    /// 芽生えたアメジスト（まわりにアメジストの芽が生えて育つ。grow.rs budding_random）
    Budding,
}

#[derive(Clone, Copy, Debug)]
pub struct Info {
    pub k: K,
    /// 水を含められるか: 0 いいえ・1 静かな水源だけ・2 流れる水も・3 ハーフ（上下どちらでも水源だけ）
    pub disp: u8,
    /// 液体に流されるか: 0 いいえ・1 流される（落とし物なし）・2 流されて落とし物
    pub removable: u8,
    /// ランダム tick で動くか
    pub random: bool,
    /// 6 面とも固い（支えの確かめが要らない）
    pub full: bool,
    /// 光（0〜15）
    pub light: u8,
    /// 光の通しにくさ（15 = 通さない）
    pub diffuse: u8,
    /// 置き換えられる（草・水・火など）
    pub replaceable: bool,
    /// 燃えやすさ（燃え広がり, 燃え尽き, 溶岩で火がつく）
    pub flame: Option<[i32; 3]>,
    /// 当たり判定が無い（砂がすり抜ける）
    pub no_box: bool,
    /// 上に置くと草・菌糸・ナイリウムが枯れる
    pub smother: bool,
}

const NONE: Info = Info { k: K::None, disp: 0, removable: 0, random: false, full: true, light: 0, diffuse: 15, replaceable: false, flame: None, no_box: false, smother: true };

pub struct Kinds {
    pub map: crate::game::redstone::kind::Map<u32, Info>,
    pub air: u32,
    /// 液体: [水/溶岩][still][liquid_depth 0〜15]
    pub liquid: [[[u32; 16]; 2]; 2],
    pub stone: u32,
    pub cobblestone: u32,
    pub obsidian: u32,
    pub basalt: u32,
    pub dirt: u32,
    pub grass: u32,
    pub fire: u32,
    pub ice: u32,
}

impl Kinds {
    #[inline]
    pub fn get(&self, rid: u32) -> &Info {
        self.map.get(&rid).unwrap_or(&NONE)
    }
    pub fn liq(&self, rid: u32) -> Option<(Liq, i32, bool, bool)> {
        match self.get(rid).k {
            K::Liquid { t, depth, falling, still } => Some((t, depth, falling, still)),
            _ => None,
        }
    }
    pub fn liquid_rid(&self, t: Liq, depth: i32, falling: bool, still: bool) -> u32 {
        let v = (8 - depth.clamp(1, 8)) as usize + if falling { 8 } else { 0 };
        self.liquid[(t == Liq::Lava) as usize][still as usize][v]
    }
}

fn displacer(n: &str) -> u8 {
    if n == "end_rod" || n == "lever" || n.starts_with("light_block") {
        return 2;
    }
    // 流れる水も入る（BDS 1.26.70.3: 横から流れてきた水で水を含み、そのまま先へ流れた。tools/eye-water/flow.py）
    if matches!(n, "bubble_column" | "seagrass" | "kelp" | "sea_pickle" | "unpowered_comparator" | "powered_comparator" | "unpowered_repeater" | "powered_repeater" | "tripwire_hook" | "trip_wire" | "big_dripleaf" | "small_dripleaf_block")
        // 生きた壁のサンゴのファンも流されない（BDS 1.26.70.3。12/22 par-loot）
        || ((n.ends_with("_coral_fan") || n.ends_with("_coral_wall_fan")) && !n.starts_with("dead_"))
    {
        return 2;
    }
    if n.ends_with("_slab") && !n.contains("double_") {
        return 3;
    }
    const EXACT: &[&str] = &[
        "beacon", "bed", "chest", "trapped_chest", "cake", "brewing_stand", "decorated_pot", "dragon_egg", "glass_pane", "iron_bars", "iron_chain", "lantern",
        "soul_lantern", "kelp", "sea_pickle", "seagrass", "campfire", "soul_campfire", "deadbush", "enchanting_table", "barrier", "frame", "glow_frame", "vine",
        "composter", "ender_chest", "hopper", "ladder", "lectern", "nether_brick_fence", "conduit", "hard_glass_pane",
    ];
    if EXACT.contains(&n)
        || n.ends_with("candle")
        || n.ends_with("candle_cake")
        || n.ends_with("_carpet")
        || n.contains("copper_bars")
        || n.contains("copper_lantern")
        || n.contains("copper_golem_statue")
        || (n.contains("coral") && !n.ends_with("_block"))
        || n.ends_with("glass_pane")
        || n.ends_with("leaves")
        || n == "azalea_leaves_flowered"
        || n.ends_with("shulker_box")
        || n.ends_with("_sign")
        || n.ends_with("_door")
        || n.ends_with("trapdoor")
        || n.ends_with("_wall")
        || n.contains("copper_grate")
        || n.contains("copper_chain")
        || n.ends_with("fence_gate")
        || n.ends_with("_fence")
        || n.ends_with("_skull")
        || n.ends_with("_head")
        || n.ends_with("_stairs")
        // BDS 1.26.70.3 で水の中に置いて水を含んだ物（12/13 tools/eye-water で全数を測った。前はこれらを置くと水が消えた）
        || WATERLOGGABLE_MORE.contains(&n)
        || n.ends_with("_button")
        || n.ends_with("pressure_plate")
        || n.ends_with("_shelf")
        || n.ends_with("lightning_rod")
        || n.ends_with("copper_chest")
        || n.ends_with("anvil")
        || n.ends_with("amethyst_bud")
    {
        return 1;
    }
    0
}

/// 水を含める物の追加分（BDS 1.26.70.3 の実測。ボタン・感圧板・棚・避雷針・銅のチェスト・金床・アメジストの芽は上の名前の形で）
const WATERLOGGABLE_MORE: &[&str] = &[
    "activator_rail", "amethyst_cluster", "bell", "big_dripleaf", "cactus", "calibrated_sculk_sensor", "cocoa", "daylight_detector",
    "daylight_detector_inverted", "detector_rail", "dried_ghast", "end_portal_frame", "flower_pot", "frog_spawn", "glow_lichen", "golden_rail",
    "grindstone", "hanging_roots", "heavy_core", "ice_crystal", "icicle", "leaf_litter", "mangrove_propagule", "pink_petals", "pointed_dripstone",
    "powered_comparator", "rail", "resin_clump", "scaffolding", "sculk_sensor", "sculk_shrieker", "sculk_vein", "small_dripleaf_block",
    "snow_layer", "standing_banner", "stonecutter_block", "straw_bed", "sulfur_spike", "trip_wire", "tripwire_hook", "turtle_egg",
    "unpowered_comparator", "unpowered_repeater", "powered_repeater", "web", "wildflowers",
];

/// 上にあると下の草・菌糸・ナイリウムが枯れるか（表に無い物＝アドオンの物は、光を通さない物だけ）
fn smothers(n: &str, diffuse: u8) -> bool {
    static T: std::sync::OnceLock<std::collections::HashSet<&'static str>> = std::sync::OnceLock::new();
    let keep = T.get_or_init(|| include_str!("../../../data/vanilla/1.26.70/grass_survives.tsv").lines().filter(|l| !l.starts_with('#')).collect());
    if n.contains(':') { diffuse >= 15 } else { !keep.contains(n) }
}

fn removable(n: &str) -> u8 {
    // サンゴは流れる水で流される（生きた床のサンゴのファンは流れる水も入る物なので、流されずに水を含む。liquid::flow_into）
    if matches!(n, "fire" | "soul_fire" | "end_portal" | "portal" | "water" | "flowing_water" | "lava" | "flowing_lava") || (n.contains("coral") && !n.ends_with("_block")) {
        return 1;
    }
    // 流れる水で消えて何も落とさない（BDS 1.26.70.3 で横から水を流した。12/22 par-loot）
    if matches!(n, "snow_layer" | "powder_snow" | "straw_bed" | "chorus_flower") {
        return 1;
    }
    const EXACT: &[&str] = &[
        "wheat", "carrots", "potatoes", "beetroot", "melon_stem", "pumpkin_stem", "torchflower_crop", "pitcher_crop", "pitcher_plant", "cocoa", "web", "torch",
        "soul_torch", "redstone_torch", "unlit_redstone_torch", "copper_torch", "underwater_torch", "sunflower", "lilac", "rose_bush", "peony", "tall_grass",
        "large_fern", "tall_dry_grass", "short_dry_grass", "dandelion", "golden_dandelion", "poppy", "blue_orchid", "allium", "azure_bluet", "oxeye_daisy",
        "cornflower", "lily_of_the_valley", "wither_rose", "torchflower", "closed_eyeblossom", "open_eyeblossom", "pink_petals", "wildflowers", "short_grass",
        "fern", "deadbush", "bush", "firefly_bush", "nether_sprouts", "crimson_roots", "warped_roots", "nether_wart", "redstone_wire", "sea_pickle",
        "shelf_mushroom", "spore_blossom", "trip_wire", "reeds", "vine", "waterlily", "sweet_berry_bush", "brown_mushroom", "red_mushroom", "cactus_flower",
        // 12/22 par-loot（BDS 1.26.70.3 で横から水を流した）
        "azalea", "flowering_azalea", "crimson_fungus", "warped_fungus", "red_shrub", "twisting_vines", "chorus_plant",
    ];
    if EXACT.contains(&n)
        || n.ends_with("_sapling")
        || n.ends_with("_tulip")
        || n.ends_with("_carpet")
        // レール・植木鉢・落ち葉は流れる水で外れて自分を落とす（BDS 1.26.70.3。水の中に置けば水を含む）
        || matches!(n, "rail" | "golden_rail" | "detector_rail" | "activator_rail" | "flower_pot" | "leaf_litter")
        || n.starts_with("colored_torch")
        || n.ends_with("_skull")
        || (n.ends_with("_head") && !n.contains("piston"))
    {
        return 2;
    }
    0
}

fn tree_of(n: &str) -> Option<Tree> {
    Some(match n {
        "oak_sapling" => Tree::Oak,
        "birch_sapling" => Tree::Birch,
        "spruce_sapling" => Tree::Spruce,
        "jungle_sapling" => Tree::Jungle,
        "acacia_sapling" => Tree::Acacia,
        "dark_oak_sapling" => Tree::DarkOak,
        "cherry_sapling" => Tree::Cherry,
        "pale_oak_sapling" => Tree::PaleOak,
        "poplar_sapling" => Tree::Poplar,
        _ => return None,
    })
}

impl Tree {
    /// (原木, 葉)
    pub fn blocks(self) -> (&'static str, &'static str) {
        match self {
            Tree::Oak => ("oak_log", "oak_leaves"),
            Tree::Birch => ("birch_log", "birch_leaves"),
            Tree::Spruce => ("spruce_log", "spruce_leaves"),
            Tree::Jungle => ("jungle_log", "jungle_leaves"),
            Tree::Acacia => ("acacia_log", "acacia_leaves"),
            Tree::DarkOak => ("dark_oak_log", "dark_oak_leaves"),
            Tree::Cherry => ("cherry_log", "cherry_leaves"),
            Tree::PaleOak => ("pale_oak_log", "pale_oak_leaves"),
            Tree::Poplar => ("poplar_log", "yellow_poplar_leaves"),
        }
    }
}

fn gi_of(b: &crate::data::Blocks, rid: u32, k: &str) -> i32 {
    state::get_i(b, rid, k).unwrap_or(0)
}

fn kind_of(shared: &Shared, n: &str, rid: u32) -> K {
    let b = &shared.blocks;
    let gi = |k: &str| state::get_i(b, rid, k).unwrap_or(0);
    match n {
        "water" | "flowing_water" | "lava" | "flowing_lava" => {
            let v = gi("liquid_depth");
            let t = if n.ends_with("lava") { Liq::Lava } else { Liq::Water };
            return K::Liquid { t, depth: 8 - (v & 7), falling: v & 8 != 0, still: !n.starts_with("flowing") };
        }
        "sand" | "red_sand" | "gravel" | "suspicious_sand" | "suspicious_gravel" | "anvil" | "chipped_anvil" | "damaged_anvil" | "dragon_egg" => return K::Falling,
        "wheat" | "carrots" | "potatoes" | "torchflower_crop" => return K::Crop { beet: false },
        "beetroot" => return K::Crop { beet: true },
        "melon_stem" => return K::Stem { melon: true },
        "pumpkin_stem" => return K::Stem { melon: false },
        "reeds" => return K::Cane,
        "cactus" => return K::Cactus,
        "bamboo" => return K::Bamboo,
        "bamboo_sapling" => return K::BambooSapling,
        "kelp" => return K::Kelp,
        "scaffolding" => return K::Scaffold,
        "nether_wart" => return K::Wart,
        "cocoa" => return K::Cocoa,
        "sweet_berry_bush" => return K::Berry,
        "cave_vines" | "cave_vines_body_with_berries" | "cave_vines_head_with_berries" | "weeping_vines" => return K::Tendril { up: false },
        "twisting_vines" => return K::Tendril { up: true },
        "grass_block" => return K::Grass,
        "mycelium" => return K::Mycelium,
        "ice" => return K::Ice,
        "frosted_ice" => return K::FrostedIce,
        "snow_layer" => return K::Snow,
        "fire" => return K::Fire,
        "soul_fire" => return K::SoulFire,
        "farmland" => return K::Farmland,
        "grass_path" => return K::Path,
        _ if !n.starts_with("dead_") && n.contains("_coral") && ["brain", "bubble", "fire", "horn", "tube"].iter().any(|c| n.starts_with(c)) => return K::Coral(n.ends_with("_block")),
        "lit_redstone_ore" | "lit_deepslate_redstone_ore" => {
            if let Some(s) = b.default_of(&format!("minecraft:{}", n.trim_start_matches("lit_"))) {
                return K::LitOre(s.network_hash);
            }
        }
        "vine" => return K::Vine,
        "icicle" => return K::Icicle,
        "pointed_dripstone" => return K::Dripstone,
        "cauldron" => return K::Cauldron,
        "potent_sulfur" => return K::Sulfur,
        "budding_amethyst" => return K::Budding,
        "portal" => return K::Portal,
        "brown_mushroom" | "red_mushroom" => return K::Mushroom,
        "chorus_flower" => return K::ChorusFlower,
        "crimson_nylium" | "warped_nylium" => return K::Nylium,
        "open_eyeblossom" | "closed_eyeblossom" => return K::Eyeblossom,
        "turtle_egg" => return K::Turtle,
        "dried_ghast" => return K::Ghast,
        "mangrove_propagule" => return K::Propagule,
        "pitcher_crop" => return K::Pitcher,
        "sponge" => return K::Sponge,
        "creaking_heart" => return K::Heart,
        "bubble_column" => return K::Bubble,
        "big_dripleaf" if gi("big_dripleaf_head") != 0 => return K::Dripleaf,
        _ => {}
    }
    if let Some(c) = n.strip_suffix("_concrete_powder") {
        if let Some(s) = b.default_of(&format!("minecraft:{c}_concrete")) {
            return K::Powder(s.network_hash);
        }
    }
    if let Some(t) = tree_of(n) {
        return K::Sapling(t);
    }
    if n.ends_with("leaves") || n == "azalea_leaves_flowered" {
        return K::Leaves;
    }
    K::None
}

pub fn kinds(shared: &Shared) -> &'static Kinds {
    static K: std::sync::OnceLock<Kinds> = std::sync::OnceLock::new();
    K.get_or_init(|| build(shared))
}

fn build(shared: &Shared) -> Kinds {
    let b = &shared.blocks;
    let mut map = HashMap::new();
    for s in &b.states {
        let rid = s.network_hash;
        let n = s.name.strip_prefix("minecraft:").unwrap_or(&s.name);
        let k = kind_of(shared, n, rid);
        let props = shared.tables.blocks.get(&rid);
        let mut info = Info {
            k,
            disp: displacer(n),
            removable: removable(n),
            random: false,
            // 6 面とも固くても、下が無くなると落ちる物は支えを見る（ツツジ・コーラスの花。12/22 まで浮いて残った）
            full: props.map(|p| p.solid.iter().all(|x| *x)).unwrap_or(true) && !matches!(n, "azalea" | "flowering_azalea" | "chorus_flower"),
            light: props.map(|p| p.light).unwrap_or(0),
            diffuse: props.map(|p| p.diffuse.unwrap_or(15)).unwrap_or(15),
            replaceable: props.is_some_and(|p| p.replaceable),
            // 木のボタンは、溶岩の隣で燃える（BDS 1.26.70.3 で測った: 木・桜・竹・ペールオーク。石のボタンは燃えない。表（dragonfly）に無い）
            flame: props.and_then(|p| p.flame).or_else(|| lava_only_flame(n)),
            no_box: props.is_some_and(|p| p.boxes.is_empty()),
            smother: smothers(n, props.map(|p| p.diffuse.unwrap_or(15)).unwrap_or(15)),
        };
        info.random = match k {
            K::Crop { .. } | K::Stem { .. } | K::Cane | K::Cactus | K::Bamboo | K::BambooSapling | K::Kelp | K::Wart | K::Cocoa | K::Berry | K::Sapling(_) | K::Tendril { .. } => true,
            K::Grass | K::Mycelium | K::Ice | K::FrostedIce | K::Snow | K::Fire | K::Farmland | K::Vine | K::LitOre(_) => true,
            // つらら: 根元（attached_bit）でなければとける
            K::Icicle => true,
            // 濃い硫黄: 生成された物・前から置いてあった物にも状態と予約を入れる
            K::Sulfur => true,
            // ネザーゲート: 地上でゾンビピグリンが湧く
            K::Portal => true,
            // 芽生えたアメジスト: 芽が生えて育つ（前はランダム tick を受けず、芽が生えなかった。12/21）
            K::Budding => true,
            K::Heart | K::Mushroom | K::Nylium | K::Eyeblossom | K::Turtle => true,
            K::ChorusFlower => gi_of(b, rid, "age") < 5,
            K::Ghast => true,
            K::Pitcher => gi_of(b, rid, "growth") < 4 && gi_of(b, rid, "upper_block_bit") == 0,
            K::Propagule => gi_of(b, rid, "hanging") == 0 || gi_of(b, rid, "propagule_stage") < 4,
            K::Cauldron => state::get_i(b, rid, "fill_level") != Some(6),
            // 下がっている鍾乳石: しずくが大釜にたまる
            K::Dripstone => state::get_i(b, rid, "hanging") == Some(1),
            K::Leaves => state::get_i(b, rid, "persistent_bit") != Some(1) && state::get_i(b, rid, "update_bit") == Some(1),
            K::Liquid { t: Liq::Lava, .. } => true,
            // 銅（蝋の無い・酸化しきっていないもの。copper.rs）
            _ => super::copper::ages(shared, rid),
        };
        if rid == shared.air {
            info.full = false;
            info.diffuse = 0;
            info.replaceable = true;
            info.no_box = true;
            info.smother = false;
        }
        if info.k != K::None || info.random || info.disp != 0 || info.removable != 0 || !info.full || info.light > 0 || info.diffuse != 15 || info.replaceable || info.flame.is_some() || !info.smother {
            map.insert(rid, info);
        }
    }
    let by = |n: &str| b.default_of(&format!("minecraft:{n}")).map(|s| s.network_hash).unwrap_or(shared.air);
    let mut liquid = [[[shared.air; 16]; 2]; 2];
    for (ti, base) in ["water", "lava"].iter().enumerate() {
        for still in 0..2 {
            let name = if still == 1 { format!("minecraft:{base}") } else { format!("minecraft:flowing_{base}") };
            for v in 0..16 {
                if let Some(r) = state::of(b, &name, &[("liquid_depth", state::V::I(v))]) {
                    liquid[ti][still][v as usize] = r;
                }
            }
        }
    }
    let basalt = state::of(b, "minecraft:basalt", &[("pillar_axis", state::V::S("y"))]).unwrap_or(shared.air);
    let k = Kinds {
        map: map.into_iter().collect(),
        air: shared.air,
        liquid,
        stone: by("stone"),
        cobblestone: by("cobblestone"),
        obsidian: by("obsidian"),
        basalt,
        dirt: by("dirt"),
        grass: by("grass_block"),
        fire: by("fire"),
        ice: by("ice"),
    };
    eprintln!("ブロックの更新: 種類の表 {} 件", k.map.len());
    k
}

/// 表（dragonfly）に燃えやすさが無いが、バニラでは溶岩で火がつくブロック（12/17 運営 #1564「溶岩の横の作業台が燃えずネザーゲートが着火しない」）。
/// minecraft.wiki Fire の Non-flammable blocks（溶岩で火がつく・燃え尽きない）: 作業台・製図台・矢細工台・鍛冶台・機織り機・ジュークボックス・
/// 音符ブロック・日照センサー・トラップチェスト・模様入り本棚・オーバーワールドの木の感圧板と看板・旗・焚き火。
/// Flammable blocks（燃え尽きる）のうち表に無いもの: 書見台（30・20）・ミツバチの巣と巣箱（5・20）。
/// 木のボタンは BDS 1.26.70.3 で測った（木・桜・竹・ペールオーク。石のボタンは燃えない）。ネザーの木（真紅・歪んだ）は入れない
fn lava_only_flame(n: &str) -> Option<[i32; 3]> {
    let nether = n.starts_with("crimson_") || n.starts_with("warped_");
    match n {
        "lectern" => Some([30, 20, 1]),
        "beehive" | "bee_nest" => Some([5, 20, 1]),
        // 棚・ペールモス（BDS 1.26.70.3 で火打石の火が上に残る 12/22。数は minecraft.wiki Fire）
        "pale_moss_block" | "pale_moss_carpet" | "pale_hanging_moss" => Some([5, 100, 1]),
        _ if !nether && n.ends_with("_shelf") => Some([30, 20, 1]),
        "crafting_table" | "cartography_table" | "fletching_table" | "smithing_table" | "loom" | "jukebox" | "noteblock" | "daylight_detector"
        | "daylight_detector_inverted" | "trapped_chest" | "chiseled_bookshelf" | "standing_banner" | "wall_banner" | "campfire" | "soul_campfire"
        | "wooden_pressure_plate" | "wall_sign" => Some([0, 0, 1]),
        _ if !nether && (n.ends_with("_button") || n.ends_with("_pressure_plate") || n.ends_with("_wall_sign") || n.ends_with("_hanging_sign"))
            && !n.contains("stone") && !n.contains("weighted") && !n.contains("blackstone") => Some([0, 0, 1]),
        _ => None,
    }
}
