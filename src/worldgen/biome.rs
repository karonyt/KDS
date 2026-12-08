//! 多重ノイズのバイオーム: 気候 6 つ（温度・湿度・大陸性・浸食・深さ・奇妙さ）の値に、いちばん近い範囲のバイオームを選ぶ。
//! 範囲は Java 版のデータ生成の報告（biome_parameters/overworld.json）から。

use serde_json::Value;

mod tie;
pub use tie::TIE;

/// 気候の値（Java の Climate.quantizeCoord と同じく 10000 倍の整数）
pub fn q(v: f64) -> i64 {
    ((v as f32) * 10000.0f32) as i64
}

#[derive(Clone, Debug)]
pub struct Entry {
    /// [温度, 湿度, 大陸性, 浸食, 深さ, 奇妙さ] の (min, max)
    pub r: [(i64, i64); 6],
    pub offset: i64,
    pub biome: u16,
}

pub struct BiomeList {
    pub entries: Vec<Entry>,
    /// 深さの範囲の種類と、各項目がどれか
    depth_groups: Vec<(i64, i64)>,
    group_of: Vec<u8>,
    /// バイオームの名前（Java の名前、minecraft: を取ったもの）
    pub names: Vec<String>,
    /// Java の R 木の葉の順（同点のときに使う。tie.rs）
    rank: std::sync::OnceLock<Vec<u32>>,
}

#[inline]
fn dist(r: (i64, i64), v: i64) -> i64 {
    let l = v - r.1;
    let m = r.0 - v;
    if l > 0 { l } else { m.max(0) }
}

impl BiomeList {
    /// 名前だけの表（エンド: TheEndBiomeSource で選ぶので範囲は無い）
    pub fn named(names: &[&str]) -> Self {
        Self { entries: vec![], depth_groups: vec![], group_of: vec![], names: names.iter().map(|n| n.to_string()).collect(), rank: Default::default() }
    }

    pub fn load(list: &[Value]) -> Self {
        let mut names: Vec<String> = vec![];
        let mut entries = vec![];
        for e in list {
            let name = e["biome"].as_str().unwrap().trim_start_matches("minecraft:").to_string();
            let id = match names.iter().position(|n| *n == name) {
                Some(i) => i,
                None => {
                    names.push(name);
                    names.len() - 1
                }
            } as u16;
            let p = &e["parameters"];
            let rng = |k: &str| -> (i64, i64) {
                match &p[k] {
                    Value::Array(a) => (q(a[0].as_f64().unwrap()), q(a[1].as_f64().unwrap())),
                    v => {
                        let x = q(v.as_f64().unwrap());
                        (x, x)
                    }
                }
            };
            entries.push(Entry {
                r: [rng("temperature"), rng("humidity"), rng("continentalness"), rng("erosion"), rng("depth"), rng("weirdness")],
                offset: q(p["offset"].as_f64().unwrap()),
                biome: id,
            });
        }
        let mut depth_groups: Vec<(i64, i64)> = vec![];
        let mut group_of = vec![];
        for e in &entries {
            let g = match depth_groups.iter().position(|g| *g == e.r[4]) {
                Some(g) => g,
                None => {
                    depth_groups.push(e.r[4]);
                    depth_groups.len() - 1
                }
            };
            group_of.push(g as u8);
        }
        Self { entries, depth_groups, group_of, names, rank: Default::default() }
    }

    pub fn id_of(&self, name: &str) -> Option<u16> {
        self.names.iter().position(|n| n == name).map(|i| i as u16)
    }

    /// 1 本の柱（深さ以外が同じ）の、深さごとのバイオームを選ぶ。
    /// climate = [温度, 湿度, 大陸性, 浸食, 奇妙さ]、depths = 各高さの深さ。out に入れる。
    pub fn column(&self, climate: [i64; 5], depths: &[i64], out: &mut Vec<u16>, scratch: &mut Vec<(i64, u32)>) {
        // 深さの範囲は数種類しかない。範囲ごとに、深さ以外の近さがいちばん近いもの（同じなら番号の小さいもの）を選んでおき、
        // 高さごとに「その近さ + 深さの近さ」の小さい範囲を選ぶ（全部を見るのと同じ結果）
        let groups = &self.depth_groups;
        scratch.clear();
        scratch.resize(groups.len(), (i64::MAX, 0));
        for (i, e) in self.entries.iter().enumerate() {
            let d0 = dist(e.r[0], climate[0]);
            let d1 = dist(e.r[1], climate[1]);
            let d2 = dist(e.r[2], climate[2]);
            let d3 = dist(e.r[3], climate[3]);
            let d5 = dist(e.r[5], climate[4]);
            let part = d0 * d0 + d1 * d1 + d2 * d2 + d3 * d3 + d5 * d5 + e.offset * e.offset;
            let g = self.group_of[i] as usize;
            if part < scratch[g].0 {
                scratch[g] = (part, i as u32);
            }
        }
        out.clear();
        for &d in depths {
            let mut best = i64::MAX;
            let mut bi = u32::MAX;
            for (g, &(part, i)) in scratch.iter().enumerate() {
                if part == i64::MAX {
                    continue;
                }
                let dd = dist(groups[g], d);
                let t = part + dd * dd;
                if t < best || (t == best && i < bi) {
                    best = t;
                    bi = i;
                }
            }
            out.push(self.entries[bi as usize].biome);
        }
    }
}

/// Java のバイオーム名 → 統合版の名前
pub fn bedrock_name(java: &str) -> &str {
    match java {
        "badlands" => "mesa",
        "dark_forest" => "roofed_forest",
        "eroded_badlands" => "mesa_bryce",
        "ice_spikes" => "ice_plains_spikes",
        "mushroom_fields" => "mushroom_island",
        "old_growth_birch_forest" => "birch_forest_mutated",
        "old_growth_pine_taiga" => "mega_taiga",
        "old_growth_spruce_taiga" => "redwood_taiga_mutated",
        "snowy_beach" => "cold_beach",
        "snowy_plains" => "ice_plains",
        "snowy_taiga" => "cold_taiga",
        "sparse_jungle" => "jungle_edge",
        "stony_shore" => "stone_beach",
        "swamp" => "swampland",
        "windswept_forest" => "extreme_hills_plus_trees",
        "windswept_gravelly_hills" => "extreme_hills_mutated",
        "windswept_hills" => "extreme_hills",
        "windswept_savanna" => "savanna_mutated",
        "wooded_badlands" => "mesa_plateau_stone",
        "nether_wastes" => "hell",
        "soul_sand_valley" => "soulsand_valley",
        "the_end" | "end_highlands" | "end_midlands" | "small_end_islands" | "end_barrens" => "the_end",
        other => other,
    }
}
