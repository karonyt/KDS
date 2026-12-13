//! Java の名前・状態 → 統合版のブロック（名前と状態）。統合版の表（data::Blocks）で番号（ネットワークのハッシュ）に直す。

use super::biome::{bedrock_name, BiomeList};
use super::blocks::JState;
use crate::proto::nbt::{Compound, Value};

#[derive(Clone, Debug, PartialEq)]
pub enum BVal {
    S(String),
    I(i32),
    B(bool),
}

fn rename(n: &str) -> &str {
    match n {
        "snow_block" => "snow",
        "snow" => "snow_layer",
        "magma_block" => "magma",
        "terracotta" => "hardened_clay",
        "dirt_path" => "grass_path",
        "rooted_dirt" => "dirt_with_roots",
        "dead_bush" => "deadbush",
        "sugar_cane" => "reeds",
        "lily_pad" => "waterlily",
        "melon" => "melon_block",
        "tall_seagrass" => "seagrass",
        "kelp_plant" => "kelp",
        "cave_air" | "void_air" => "air",
        "note_block" => "noteblock",
        "spawner" => "mob_spawner",
        "cobweb" => "web",
        "jack_o_lantern" => "lit_pumpkin",
        "slime_block" => "slime",
        "nether_quartz_ore" => "quartz_ore",
        "cave_vines_plant" => "cave_vines",
        // 統合版は茎と先が同じブロック（age だけ）。小さい・大きいドリップリーフは名前が違う
        "weeping_vines_plant" => "weeping_vines",
        "twisting_vines_plant" => "twisting_vines",
        "small_dripleaf" => "small_dripleaf_block",
        "big_dripleaf_stem" => "big_dripleaf",
        "flowering_azalea_leaves" => "azalea_leaves_flowered",
        other => other,
    }
}

/// 統合版の名前（minecraft: つき）と、分かっている状態
pub fn to_bedrock(j: &JState) -> (String, Vec<(String, BVal)>) {
    let short = j.name.trim_start_matches("minecraft:");
    let mut name = rename(short).to_string();
    // 実のなる洞窟のツタは統合版では別の名前
    if j.props.iter().any(|(k, v)| k == "berries" && v == "true") {
        name = if short == "cave_vines" { "cave_vines_head_with_berries" } else { "cave_vines_body_with_berries" }.to_string();
    }
    let name = name.as_str();
    let p = |k: &str| j.props.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str());
    let mut st: Vec<(String, BVal)> = vec![];
    if let Some(a) = p("axis") {
        st.push(("pillar_axis".into(), BVal::S(a.into())));
    }
    if name.ends_with("_leaves") || name == "azalea_leaves_flowered" {
        st.push(("persistent_bit".into(), BVal::B(false)));
        st.push(("update_bit".into(), BVal::B(false)));
    }
    if matches!(short, "tall_grass" | "large_fern" | "sunflower" | "lilac" | "rose_bush" | "peony" | "tall_dry_grass_x") {
        st.push(("upper_block_bit".into(), BVal::B(p("half") == Some("upper"))));
    }
    if short == "tall_seagrass" {
        st.push(("sea_grass_type".into(), BVal::S(if p("half") == Some("upper") { "double_top" } else { "double_bot" }.into())));
    } else if short == "seagrass" {
        st.push(("sea_grass_type".into(), BVal::S("default".into())));
    }
    if matches!(short, "water" | "lava") {
        st.push(("liquid_depth".into(), BVal::I(p("level").and_then(|v| v.parse().ok()).unwrap_or(0))));
    }
    if short == "frame" || short == "glow_frame" {
        st.push(("facing_direction".into(), BVal::I(p("facing_direction").and_then(|v| v.parse().ok()).unwrap_or(0))));
    }
    if short == "snow" {
        st.push(("height".into(), BVal::I(p("layers").and_then(|v| v.parse::<i32>().ok()).unwrap_or(1) - 1)));
    }
    if short == "sweet_berry_bush" {
        st.push(("growth".into(), BVal::I(p("age").and_then(|v| v.parse().ok()).unwrap_or(0))));
    }
    if short == "kelp" {
        st.push(("kelp_age".into(), BVal::I(p("age").and_then(|v| v.parse().ok()).unwrap_or(0).min(15))));
    }
    if short == "cactus" || short == "sugar_cane" {
        st.push(("age".into(), BVal::I(0)));
    }
    if matches!(short, "pink_petals" | "wildflowers" | "leaf_litter") {
        let n = p("flower_amount").or(p("segment_amount")).and_then(|v| v.parse::<i32>().ok()).unwrap_or(1);
        st.push(("growth".into(), BVal::I((n - 1).clamp(0, 3))));
    }
    if short == "vine" {
        let mut bits = 0;
        for (k, b) in [("south", 1), ("west", 2), ("north", 4), ("east", 8)] {
            if p(k) == Some("true") {
                bits |= b;
            }
        }
        st.push(("vine_direction_bits".into(), BVal::I(bits)));
    }
    if short == "glow_lichen" {
        let mut bits = 0;
        for (k, b) in [("down", 1), ("up", 2), ("south", 4), ("west", 8), ("north", 16), ("east", 32)] {
            if p(k) == Some("true") {
                bits |= b;
            }
        }
        st.push(("multi_face_direction_bits".into(), BVal::I(bits)));
    }
    if short == "chorus_plant" {
        for k in ["down", "up", "north", "south", "west", "east"] {
            st.push((format!("minecraft:connection_{k}"), BVal::B(p(k) == Some("true"))));
        }
    }
    if matches!(short, "brown_mushroom_block"| "red_mushroom_block" | "mushroom_stem") {
        // 上と横が皮（14 = 全面の皮、15 = 全面の柄、10 = 柄）
        let bits = if short == "mushroom_stem" { 10 } else { 14 };
        st.push(("huge_mushroom_bits".into(), BVal::I(bits)));
    }
    // 26.4 / 統合版 1.26.70: つらら（鍾乳石と同じ形 + 根元の attached_bit）・氷の結晶（アメジストと同じ向き）
    if short == "icicle" {
        st.push(("attached_bit".into(), BVal::B(p("attached") == Some("true"))));
    }
    if short == "ice_crystal" {
        st.push(("minecraft:block_face".into(), BVal::S(p("facing").unwrap_or("up").into())));
    }
    if short == "brittle_ice" {
        st.push(("age".into(), BVal::I(p("age").and_then(|v| v.parse().ok()).unwrap_or(0))));
    }
    if short == "pointed_dripstone" || short == "icicle" {
        let th = match p("thickness") {
            Some("tip") => "tip",
            Some("frustum") => "frustum",
            Some("middle") => "middle",
            Some("base") => "base",
            Some("tip_merge") => "merge",
            _ => "tip",
        };
        st.push(("dripstone_thickness".into(), BVal::S(th.into())));
        st.push(("hanging".into(), BVal::B(p("vertical_direction") == Some("down"))));
    }
    // 向き（統合版の direction は 南 0・西 1・北 2・東 3）。ココアは木の側、巣は南（BDS のワールドで確かめた）
    let dir = |f: Option<&str>| match f {
        Some("west") => 1,
        Some("north") => 2,
        Some("east") => 3,
        _ => 0,
    };
    if short.ends_with("amethyst_bud") || short == "amethyst_cluster" {
        st.push(("minecraft:block_face".into(), BVal::S(p("facing").unwrap_or("up").into())));
    }
    if short == "cocoa" {
        st.push(("age".into(), BVal::I(p("age").and_then(|v| v.parse().ok()).unwrap_or(0))));
        st.push(("direction".into(), BVal::I(dir(p("facing")))));
    }
    // 枝垂れ・ねじれツタ（茎は age 0、先は Java の age）
    if matches!(short, "weeping_vines" | "weeping_vines_plant" | "twisting_vines" | "twisting_vines_plant") {
        let k = if short.starts_with("weeping") { "weeping_vines_age" } else { "twisting_vines_age" };
        // 統合版の age は 0〜25（生成の表には 31 まであるが、使われるのは 25 まで）
        st.push((k.into(), BVal::I(p("age").and_then(|v| v.parse::<i32>().ok()).unwrap_or(0).min(25))));
    }
    // ドリップリーフ（統合版は minecraft:cardinal_direction。大きいものは頭かどうかと傾き）
    if short == "small_dripleaf" {
        st.push(("upper_block_bit".into(), BVal::B(p("half") == Some("upper"))));
        st.push(("minecraft:cardinal_direction".into(), BVal::S(p("facing").unwrap_or("south").into())));
    }
    if short == "big_dripleaf" || short == "big_dripleaf_stem" {
        st.push(("big_dripleaf_head".into(), BVal::B(short == "big_dripleaf")));
        let tilt = match p("tilt") {
            Some("unstable") => "unstable",
            Some("partial") => "partial_tilt",
            Some("full") => "full_tilt",
            _ => "none",
        };
        st.push(("big_dripleaf_tilt".into(), BVal::S(tilt.into())));
        st.push(("minecraft:cardinal_direction".into(), BVal::S(p("facing").unwrap_or("south").into())));
    }
    if short == "bee_nest" {
        st.push(("honey_level".into(), BVal::I(0)));
        st.push(("direction".into(), BVal::I(dir(p("facing")))));
    }
    (format!("minecraft:{name}"), st)
}

/// 統合版の表から番号を引く: 名前が同じで、分かっている状態が全部合うもの（ほかの状態は表の最初のもの）
pub fn resolve(blocks: &crate::data::Blocks, j: &JState) -> Option<u32> {
    let (name, st) = to_bedrock(j);
    // 状態つきで、上の書き換えに無いもの（階段・扉・たいまつ・半ブロックなど。構造物で使う）は Geyser の表で引く
    if st.is_empty() {
        if let Some(h) = resolve_geyser(blocks, j) {
            return Some(h);
        }
    }
    let mut best: Option<&crate::data::BlockState> = None;
    for s in blocks.states.iter().filter(|s| s.name == name) {
        let ok = st.iter().all(|(k, v)| match (s.states.0.iter().find(|(a, _)| a == k).map(|(_, x)| x), v) {
            (Some(Value::String(a)), BVal::S(b)) => a == b,
            (Some(Value::Int(a)), BVal::I(b)) => a == b,
            (Some(Value::Byte(a)), BVal::B(b)) => (*a != 0) == *b,
            (Some(Value::Byte(a)), BVal::I(b)) => *a as i32 == *b,
            (None, _) => true,
            _ => false,
        });
        if ok {
            best = Some(s);
            break;
        }
    }
    best.map(|s| s.network_hash)
}

/// 統合版のバイオームの番号（Java のバイオーム番号の順）
pub fn biome_ids(list: &BiomeList) -> Vec<u32> {
    let raw: &[u8] = include_bytes!("../../data/vanilla/1.26.66/biomes.json");
    let v: serde_json::Value = serde_json::from_slice(raw).unwrap();
    list.names
        .iter()
        .map(|n| {
            let b = bedrock_name(n);
            v.get(b).and_then(|e| e[0].as_u64()).map(|x| x as u32).unwrap_or_else(|| extra_biome_id(b).unwrap_or(1))
        })
        .collect()
}

/// biomes.json に無い新しいバイオームの番号（BDS 1.26.66 で作ったワールドの Data3D で確かめたもの）
fn extra_biome_id(name: &str) -> Option<u32> {
    match name {
        _ => None,
    }
}

/// 地図の色（試験用）
pub fn map_color(name: &str, h: i32) -> (u8, u8, u8) {
    let n = name.trim_start_matches("minecraft:");
    let base: (f32, f32, f32) = match n {
        "grass_block" => (90.0, 160.0, 60.0),
        "water" => (40.0, 80.0, 200.0),
        "sand" => (220.0, 210.0, 150.0),
        "red_sand" => (190.0, 100.0, 40.0),
        "snow_layer" | "snow" | "powder_snow" => (240.0, 240.0, 250.0),
        "ice" | "packed_ice" | "blue_ice" => (160.0, 190.0, 250.0),
        "gravel" => (130.0, 125.0, 120.0),
        "stone" | "andesite" | "tuff" => (120.0, 120.0, 120.0),
        "dirt" | "coarse_dirt" | "podzol" => (130.0, 90.0, 60.0),
        "mycelium" => (110.0, 90.0, 110.0),
        "calcite" => (220.0, 220.0, 215.0),
        "mud" => (70.0, 60.0, 60.0),
        _ if n.contains("terracotta") || n == "hardened_clay" => (170.0, 90.0, 60.0),
        _ if n.contains("leaves") => (40.0, 110.0, 30.0),
        _ => (150.0, 150.0, 150.0),
    };
    let f = (0.6 + (h as f32 - 40.0) / 200.0).clamp(0.4, 1.4);
    ((base.0 * f).min(255.0) as u8, (base.1 * f).min(255.0) as u8, (base.2 * f).min(255.0) as u8)
}

/// 状態を NBT の Compound に（保存用）
pub fn states_compound(st: &[(String, BVal)]) -> Compound {
    Compound(
        st.iter()
            .map(|(k, v)| {
                (
                    k.clone(),
                    match v {
                        BVal::S(s) => Value::String(s.clone()),
                        BVal::I(i) => Value::Int(*i),
                        BVal::B(b) => Value::Byte(*b as i8),
                    },
                )
            })
            .collect(),
    )
}

/// Geyser の表（data/java/26.3/blocks.tsv.gz: Java の状態ごとの統合版の名前と状態）。名前 → (既定の性質, 性質の並び → 統合版)
type GeyserMap = std::collections::HashMap<String, (Vec<(String, String)>, std::collections::HashMap<String, (String, String)>)>;

fn geyser() -> &'static GeyserMap {
    static G: std::sync::OnceLock<GeyserMap> = std::sync::OnceLock::new();
    G.get_or_init(|| {
        use std::io::Read;
        let mut raw = String::new();
        let gz: &[u8] = include_bytes!("../../data/java/26.3/blocks.tsv.gz");
        let _ = flate2::read::GzDecoder::new(gz).read_to_string(&mut raw);
        let info: &str = include_str!("../../data/java/26.3/block_info.tsv");
        let lines: Vec<Vec<&str>> = raw.lines().map(|l| l.split('\t').collect()).collect();
        let parse = |s: &str| -> Vec<(String, String)> { s.split(',').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (k.to_string(), v.to_string())).collect() };
        let mut by_name = GeyserMap::new();
        for f in info.lines().map(|l| l.split('\t').collect::<Vec<_>>()) {
            if f.len() < 5 {
                continue;
            }
            let (Ok(min), Ok(max), Ok(def)) = (f[2].parse::<usize>(), f[3].parse::<usize>(), f[4].parse::<usize>()) else { continue };
            let dprops = parse(lines.get(def).and_then(|l| l.get(1)).copied().unwrap_or(""));
            let mut m = std::collections::HashMap::new();
            for l in lines.iter().take(max + 1).skip(min) {
                let props = l.get(1).copied().unwrap_or("").to_string();
                let bn = l.get(2).copied().unwrap_or("");
                let bn = if bn.contains(':') { bn.to_string() } else { format!("minecraft:{bn}") };
                m.insert(props, (bn, l.get(3).copied().unwrap_or("").to_string()));
            }
            by_name.insert(format!("minecraft:{}", f[1]), (dprops, m));
        }
        by_name
    })
}

/// Java の状態（足りない性質は既定）→ Geyser の表の統合版の状態
pub fn resolve_geyser(blocks: &crate::data::Blocks, j: &JState) -> Option<u32> {
    let (def, m) = geyser().get(&j.name)?;
    let key: Vec<String> = def.iter().map(|(k, v)| format!("{k}={}", j.props.iter().find(|(a, _)| a == k).map(|(_, x)| x).unwrap_or(v))).collect();
    let (bn, bst) = m.get(&key.join(","))?;
    let mut c = Compound::new();
    for kv in bst.split(',').filter(|x| !x.is_empty()) {
        let Some((k, v)) = kv.split_once('=') else { continue };
        let (t, v) = v.split_at(1);
        let val = match t {
            "b" => Value::Byte(v.parse().unwrap_or(0)),
            "s" => Value::Short(v.parse().unwrap_or(0)),
            "i" => Value::Int(v.parse().unwrap_or(0)),
            _ => Value::String(v.into()),
        };
        c.insert(k.to_string(), val);
    }
    if let Some(b) = blocks.find(bn, &c) {
        return Some(b.network_hash);
    }
    // Geyser の表より後の版で増えた状態（26.70 のリピーターの locked など）は、表にある状態が全部合う最初のもの（既定の値）にする
    blocks
        .states
        .iter()
        .filter(|s| s.name == *bn)
        .find(|s| c.0.iter().all(|(k, v)| s.states.0.iter().any(|(a, x)| a == k && x == v)))
        .map(|s| s.network_hash)
}
