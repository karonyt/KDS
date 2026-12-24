//! ネザーの飾りの表を、統合版（BDS 1.26.70.3）に合わせて書き換える（12/24）。
//!
//! worldgen.json.gz は Java 版の表で、ネザーの飾りの数・置き方・表面の決まりが統合版と違う所がある。違う所だけを、読んだときに書き換える（data()）。
//! 数は、BDS と同じ種の土地（種 2 つ・どちらも 500 チャンク以上）を並べて数えて決めた。鉱石の数と高さは minecraft.wiki の Ore・Magma Block・Gravel・Blackstone・
//! Ancient Debris（統合版の欄）とも合う。地形の形（密度）は変えない。

use serde_json::{json, Value as J};

const BIOMES: [&str; 5] = ["nether_wastes", "soul_sand_valley", "crimson_forest", "warped_forest", "basalt_deltas"];

/// 統合版で不透明な丸ごとのブロックのうち、ネザーの床になる物（キノコが生える。feature.rs）
pub const NETHER_FULL: &[&str] = &[
    "minecraft:netherrack", "minecraft:crimson_nylium", "minecraft:warped_nylium", "minecraft:nether_wart_block", "minecraft:warped_wart_block", "minecraft:basalt", "minecraft:blackstone",
    "minecraft:soul_sand", "minecraft:soul_soil", "minecraft:magma_block", "minecraft:gravel", "minecraft:glowstone", "minecraft:bedrock", "minecraft:nether_quartz_ore", "minecraft:nether_gold_ore",
];

pub fn patch(d: &mut J) {
    let placed = &mut d["placed_feature"];
    // 1 チャンクに試す回数
    for (n, c) in [("ore_ancient_debris_large", 2), ("ore_debris_small", 3), ("ore_quartz_deltas", 16), ("ore_gold_deltas", 10), ("ore_magma", 9), ("spring_closed", 24), ("spring_closed_double", 24), ("weeping_vines", 3)] {
        let p = list(&mut placed[id(n)]["placement"]);
        p.retain(|m| m["type"] != "minecraft:count");
        p.insert(0, json!({"type": "minecraft:count", "count": c}));
    }
    // 床の 1 段ごとに試す回数
    for (n, c) in [("delta", 20), ("crimson_fungi", 3), ("warped_fungi", 3), ("nether_sprouts", 8), ("warped_forest_vegetation", 3)] {
        for m in list(&mut placed[id(n)]["placement"]) {
            if m["type"] == "minecraft:count_on_every_layer" {
                m["count"] = json!(c);
            }
        }
    }
    // 高さ
    for (n, lo, hi) in [("ore_ancient_debris_large", 8, 23), ("ore_magma", 23, 36), ("ore_gravel_nether", 5, 36), ("ore_blackstone", 5, 36)] {
        for m in list(&mut placed[id(n)]["placement"]) {
            if m["type"] == "minecraft:height_range" {
                m["height"] = uniform(lo, hi);
            }
        }
    }
    // 玄武岩の柱は、床を探さずに高さを決めて、当たった所だけ。大きい柱と、玄武岩・ブラックストーンの玉は無い
    placed[id("small_basalt_columns")]["placement"] = json!([
        {"type": "minecraft:count", "count": 5}, {"type": "minecraft:in_square"}, {"type": "minecraft:height_range", "height": uniform(0, 123)}, {"type": "minecraft:biome"},
    ]);
    let magma = placed[id("ore_magma")]["feature"].as_str().unwrap_or_default().to_string();
    d["configured_feature"][magma.as_str()]["size"] = json!(28);
    for b in BIOMES {
        let steps = list(&mut d["biome"][id(b)]["features"]);
        for s in steps.iter_mut() {
            list(s).retain(|f| !["large_basalt_columns", "basalt_blobs", "blackstone_blobs", "brown_mushroom_normal", "red_mushroom_normal"].iter().any(|n| *f == id(n)));
        }
        // 鉱石のある段に、キノコ（どのバイオームにも生える）と、デルタの砂利
        if let Some(s) = steps.iter_mut().map(list).find(|s| s.iter().any(|f| *f == id("ore_magma"))) {
            for n in ["brown_mushroom_nether", "red_mushroom_nether", "ore_gravel_nether"] {
                if !s.iter().any(|f| *f == id(n)) {
                    s.insert(0, json!(id(n)));
                }
            }
        }
    }
    surface(&mut d["noise_settings"]["minecraft:nether"]["surface_rule"]);
}

/// 表面の決まり: 場所で厚さの変わる層（デルタの玄武岩・ソウルサンドの谷）は 1 段薄い。溶岩の海の岸のソウルサンドは少ない
fn surface(x: &mut J) {
    match x {
        J::Object(m) => {
            if m.get("type").is_some_and(|t| t == "minecraft:stone_depth") && m.get("add_surface_depth").is_some_and(|v| v == true) {
                m["offset"] = json!(m["offset"].as_i64().unwrap_or(0) - 1);
            }
            if m.get("noise").is_some_and(|n| n == "minecraft:soul_sand_layer") {
                m.insert("min_threshold".into(), json!(0.55));
            }
            m.values_mut().for_each(surface);
        }
        J::Array(v) => v.iter_mut().for_each(surface),
        _ => {}
    }
}

fn id(n: &str) -> String {
    format!("minecraft:{n}")
}

fn uniform(lo: i32, hi: i32) -> J {
    json!({"type": "minecraft:uniform", "min_inclusive": {"absolute": lo}, "max_inclusive": {"absolute": hi}})
}

fn list(v: &mut J) -> &mut Vec<J> {
    if !v.is_array() {
        *v = json!([]);
    }
    v.as_array_mut().unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 書き換える名前が表にちゃんとあること（表を作り直して名前が変わると、書き換えが黙って効かなくなる）。地上とエンドの表は変わらない
    #[test]
    fn patch_hits_the_nether_tables() {
        let raw = super::super::raw_data(None);
        let mut d = raw.clone();
        patch(&mut d);
        let count = |d: &J, n: &str| d["placed_feature"][id(n)]["placement"][0]["count"].as_i64();
        for (n, was, now) in [("ore_magma", 4, 9), ("spring_closed", 16, 24), ("spring_closed_double", 32, 24), ("delta", 40, 20), ("crimson_fungi", 8, 3), ("weeping_vines", 10, 3), ("small_basalt_columns", 4, 5)] {
            assert_eq!((count(&raw, n), count(&d, n)), (Some(was), Some(now)), "{n}");
        }
        let has = |d: &J, b: &str, n: &str| d["biome"][id(b)]["features"].as_array().unwrap().iter().flat_map(|s| s.as_array().unwrap()).filter(|f| **f == id(n)).count();
        for b in BIOMES {
            for n in ["brown_mushroom_nether", "red_mushroom_nether", "ore_gravel_nether", "ore_magma"] {
                assert_eq!(has(&d, b, n), 1, "{b} {n}");
            }
        }
        assert_eq!((has(&raw, "basalt_deltas", "basalt_blobs"), has(&d, "basalt_deltas", "basalt_blobs"), has(&d, "basalt_deltas", "large_basalt_columns")), (1, 0, 0));
        let sr = d["noise_settings"]["minecraft:nether"]["surface_rule"].to_string();
        assert!(sr.contains("0.55") && sr.contains("\"offset\":-1") && !raw["noise_settings"]["minecraft:nether"]["surface_rule"].to_string().contains("\"offset\":-1"));
        // 変わったのは、ネザーの物だけ
        for (n, v) in raw["noise_settings"].as_object().unwrap() {
            assert!(n == "minecraft:nether" || *v == d["noise_settings"][n], "{n}");
        }
        for (n, v) in raw["biome"].as_object().unwrap() {
            assert!(BIOMES.iter().any(|b| *n == id(b)) || *v == d["biome"][n], "{n}");
        }
        let used: Vec<&str> = raw["biome"].as_object().unwrap().iter().filter(|(n, _)| !BIOMES.iter().any(|b| **n == id(b))).flat_map(|(_, b)| b["features"].as_array().unwrap()).flat_map(|s| s.as_array().unwrap()).filter_map(|f| f.as_str()).collect();
        for n in used {
            assert_eq!(raw["placed_feature"][n], d["placed_feature"][n], "{n}（地上・エンドでも使う物）");
        }
    }
}
