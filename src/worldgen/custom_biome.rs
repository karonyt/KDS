//! 行動パックの独自バイオーム（biomes/*.json）の生成: minecraft:replace_biomes と minecraft:surface_builder。
//!
//! BDS の置き換えの式は公開されていない。そこで 12/8 に BDS 1.26.66・seed 1・Earth の 8 つで地図を写し（4 ブロックごと）、
//! 数と形を合わせた（場所は合わない）。写しで分かったこと:
//! - 置き換わるのは、統合版のバイオームが targets のどれかと同じ所だけ（plains は置き換わり、sunflower_plains は置き換わらない）。
//! - 1 つの置き換えは、対象のバイオームの 6〜9% を占める（amount 0.18 のとき。平均 7.5%）。
//!   同じ対象を 2 つが置き換えるとき（plains を chalk_downs と crystal_moor）も、それぞれ 8〜9%。
//! - 形は小さなかたまり。4 ブロックごとに数えて平均 15 個・中央 14〜15 個・大きいもので 65 個（noise_frequency_scale 16）。
//!
//! karo の作り方:
//! - 置き換えごとに、種とバイオームの名前から作った Perlin（1 オクターブ）を 4 ブロックごとの位置で引く。
//! - 値が上から amount × COVER の割合に入る所を置き換える。順は all() の順で、先に置き換わった所は後のものが見ない。
//! - 地表（surface_builder）: 置き換えた柱の、上から見て最初の固いブロックを top_material に、
//!   その下の土（dirt など）を mid_material にする。水の下は sea_floor_material を sea_floor_depth まで。
//!   細かい深さは BDS の写しの柱に合わせる（下の SURF_*）。

use super::noise::Improved;
use super::rand::Legacy;

/// amount に掛ける割合（写しの平均 7.5% / 0.18）
const COVER: f64 = 0.42;
/// 4 ブロックごとの位置に掛ける周波数（noise_frequency_scale 16 のとき）。写しの大きさに合わせた
const FREQ_PER_SCALE: f64 = 0.12 / 16.0;

pub struct Repl {
    /// 置き換えたあとのバイオームの番号
    pub id: u32,
    /// 置き換える統合版のバイオームの番号
    pub targets: Vec<u32>,
    noise: Improved,
    freq: f64,
    /// Perlin の値がこれより大きい所を置き換える
    threshold: f64,
}

pub struct Surf {
    pub id: u32,
    pub top: u32,
    pub mid: u32,
    pub sea_floor: u32,
    pub sea_floor_depth: i32,
}

pub struct Custom {
    pub repls: Vec<Repl>,
    pub surfs: Vec<Surf>,
}

/// 1 オクターブの Perlin（Improved）の値の分布から、上から p の割合になる値（写しを作らずに、格子で数える）
fn quantile(n: &Improved, freq: f64, p: f64) -> f64 {
    let mut v: Vec<f64> = Vec::with_capacity(160 * 160);
    for i in 0..160 {
        for j in 0..160 {
            v.push(n.noise(i as f64 * 7.13 * freq + 0.37, 0.0, j as f64 * 7.13 * freq + 0.71, 0.0, 0.0));
        }
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[((1.0 - p).clamp(0.0, 1.0) * (v.len() - 1) as f64) as usize]
}

fn name_seed(seed: i64, name: &str) -> i64 {
    // 名前の FNV-1a（64 ビット）と種を混ぜる
    let mut h: u64 = 0xcbf29ce484222325;
    for b in name.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    seed ^ h as i64
}

impl Custom {
    /// 独自バイオームが無ければ None。bedrock_id は統合版のバイオームの名前（minecraft: なし）→ 番号、block は独自ブロックの名前 → 番号
    pub fn load(seed: i64, bedrock_id: &dyn Fn(&str) -> Option<u32>, block: &dyn Fn(&str) -> Option<u32>) -> Option<Custom> {
        Self::from_defs(crate::game::bp::biome::all(), seed, bedrock_id, block)
    }

    pub fn from_defs(defs: &[crate::game::bp::biome::Def], seed: i64, bedrock_id: &dyn Fn(&str) -> Option<u32>, block: &dyn Fn(&str) -> Option<u32>) -> Option<Custom> {
        let mut repls = vec![];
        let mut surfs = vec![];
        for d in defs {
            for r in &d.replace {
                if r.dimension.trim_start_matches("minecraft:") != "overworld" {
                    continue;
                }
                let targets: Vec<u32> = r.targets.iter().filter_map(|t| bedrock_id(t.trim_start_matches("minecraft:"))).collect();
                if targets.is_empty() {
                    continue;
                }
                let noise = Improved::new(&mut Legacy::new(name_seed(seed, &d.name)));
                let freq = FREQ_PER_SCALE * r.noise_frequency_scale.max(0.01) as f64;
                let threshold = quantile(&noise, freq, (r.amount as f64 * COVER).clamp(0.0, 1.0));
                repls.push(Repl { id: d.id as u32, targets, noise, freq, threshold });
            }
            if let Some(s) = &d.surface {
                let (Some(top), Some(mid)) = (block(&s.top), block(&s.mid)) else { continue };
                let sea_floor = block(&s.sea_floor).unwrap_or(mid);
                surfs.push(Surf { id: d.id as u32, top, mid, sea_floor, sea_floor_depth: s.sea_floor_depth });
            }
        }
        if repls.is_empty() {
            return None;
        }
        Some(Custom { repls, surfs })
    }

    /// (qx, qz) は 4 ブロックごとの位置。base は統合版のバイオームの番号
    pub fn biome(&self, base: u32, qx: i32, qz: i32) -> u32 {
        for r in &self.repls {
            if r.targets.contains(&base) && r.noise.noise(qx as f64 * r.freq, 0.0, qz as f64 * r.freq, 0.0, 0.0) > r.threshold {
                return r.id;
            }
        }
        base
    }

    pub fn surf(&self, id: u32) -> Option<&Surf> {
        self.surfs.iter().find(|s| s.id == id)
    }

    /// 1 本の柱の、地表の置き換え: col は生成ブロック番号（下から）、kinds は番号 → 種類。返すのは (柱の中の位置, 統合版のハッシュ)
    pub fn surface_col(&self, s: &Surf, col: &[u16], kinds: &[u8], top: usize, air: u32, out: &mut Vec<(usize, u32)>) {
        let mut y = top.min(col.len().saturating_sub(1)) as i64;
        let lo = (y - 48).max(0);
        let mut water = false;
        // いちばん上の地面を探す
        while y >= lo {
            match kinds[col[y as usize] as usize] {
                K_TOP | K_MID => break,
                K_STOP => return,
                K_WATER => water = true,
                // 独自バイオームには草花が生えない（BDS の写しで、柱のいちばん上が top_material だった）
                K_PLANT => out.push((y as usize, air)),
                _ => {}
            }
            y -= 1;
        }
        if y < lo {
            return;
        }
        if water {
            // 水の下: sea_floor_material を sea_floor_depth まで（土・砂・砂利だけ）
            let mut d = 0;
            while y >= 0 && d < s.sea_floor_depth.max(1) && matches!(kinds[col[y as usize] as usize], K_TOP | K_MID) {
                out.push((y as usize, s.sea_floor));
                y -= 1;
                d += 1;
            }
            return;
        }
        out.push((y as usize, s.top));
        y -= 1;
        while y >= 0 && matches!(kinds[col[y as usize] as usize], K_TOP | K_MID) {
            out.push((y as usize, s.mid));
            y -= 1;
        }
    }
}

/// 地表を置き換えるときの、生成ブロックの種類（kinds の値）
pub const K_PASS: u8 = 0; // 空気・水草・植物・木など（下へ進む）
pub const K_TOP: u8 = 1; // 草・菌糸など（いちばん上を top にする）
pub const K_MID: u8 = 2; // 土・砂・砂岩・粘土（top の下を mid にする）
pub const K_STOP: u8 = 3; // 石など（ここで止める）
pub const K_WATER: u8 = 4;
pub const K_PLANT: u8 = 5; // 草・花・シダなど（消す）

/// 生成ブロックの名前（minecraft: つき）→ 種類
pub fn kind_of(name: &str) -> u8 {
    let n = name.trim_start_matches("minecraft:");
    match n {
        "grass_block" | "podzol" | "mycelium" | "dirt_path" | "snow_block" => K_TOP,
        "dirt" | "coarse_dirt" | "rooted_dirt" | "sand" | "red_sand" | "gravel" | "sandstone" | "red_sandstone" | "clay" | "mud" => K_MID,
        "water" => K_WATER,
        "short_grass" | "tall_grass" | "fern" | "large_fern" | "dandelion" | "poppy" | "blue_orchid" | "allium" | "azure_bluet" | "red_tulip" | "orange_tulip" | "white_tulip"
        | "pink_tulip" | "oxeye_daisy" | "cornflower" | "lily_of_the_valley" | "sunflower" | "lilac" | "rose_bush" | "peony" | "sweet_berry_bush" | "bush" | "firefly_bush"
        | "short_dry_grass" | "tall_dry_grass" | "dead_bush" | "leaf_litter" | "wildflowers" | "pink_petals" | "brown_mushroom" | "red_mushroom" => K_PLANT,
        _ if n.contains("leaves") || n.ends_with("_log") || n.ends_with("_wood") || n == "air" || n == "cave_air" || n == "snow" => K_PASS,
        _ if n.contains("stone") || n.contains("deepslate") || n.contains("terracotta") || n.contains("ice") || n.ends_with("_ore") => K_STOP,
        "granite" | "diorite" | "andesite" | "tuff" | "calcite" | "bedrock" | "obsidian" | "lava" | "magma_block" => K_STOP,
        _ => K_PASS,
    }
}
