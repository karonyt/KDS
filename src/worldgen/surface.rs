//! 地表の規則（noise_settings の surface_rule）: 草・土・砂・雪・テラコッタ・深層岩・岩盤など、岩（既定のブロック）を置き換える。
//! Java の SurfaceSystem.buildSurface と同じ順に柱を上から見る。

use super::biome::BiomeList;
use super::blocks::{BlockReg, AIR, WATER};
use super::density::{Ctx, Graph, Source};
use super::end::Simplex;
use super::terrain::{Dimension, Proto};
use super::rand::{Legacy, Positional};
use serde_json::Value;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug)]
enum Anchor {
    Abs(i32),
    AboveBottom(i32),
    BelowTop(i32),
}

impl Anchor {
    fn parse(v: &Value) -> Anchor {
        if let Some(n) = v.get("absolute") {
            Anchor::Abs(n.as_i64().unwrap() as i32)
        } else if let Some(n) = v.get("above_bottom") {
            Anchor::AboveBottom(n.as_i64().unwrap() as i32)
        } else if let Some(n) = v.get("below_top") {
            Anchor::BelowTop(n.as_i64().unwrap() as i32)
        } else {
            Anchor::Abs(0)
        }
    }
    fn y(&self, min_y: i32, height: i32) -> i32 {
        match *self {
            Anchor::Abs(n) => n,
            Anchor::AboveBottom(n) => min_y + n,
            Anchor::BelowTop(n) => height - 1 + min_y - n,
        }
    }
}

enum Cond {
    Biome(Vec<bool>),
    /// is_3d は (x, y, z) で引く（26.3。硫黄の洞窟の縞）
    Noise { noise: u32, min: f64, max: f64, d3: bool },
    VGrad { rand: Positional, lo: i32, hi: i32 },
    YAbove { y: i32, mult: i32, add_stone: bool },
    Water { offset: i32, mult: i32, add_stone: bool },
    Temperature,
    Steep,
    Not(Box<Cond>),
    Hole,
    AbovePrelim,
    StoneDepth { offset: i32, add_surface: bool, secondary: i32, ceiling: bool },
    True,
}

enum Rule {
    Block(u16),
    Seq(Vec<Rule>),
    If(Cond, Box<Rule>),
    Bandlands,
}

/// バイオームの気温（雪が積もるかの判定）
#[derive(Clone, Copy, Debug, Default)]
pub struct BiomeClimate {
    pub temperature: f32,
    pub frozen: bool,
    pub precipitation: bool,
}

pub struct Surface {
    rule: Option<Rule>,
    surface_noise: u32,
    secondary_noise: u32,
    band_noise: u32,
    bands: Vec<u16>,
    random: Positional,
    pub climate: Vec<BiomeClimate>,
    temp_noise: Simplex,
    /// Biome.FROZEN_TEMPERATURE_NOISE（26.3）: 同じ乱数から 3 つの SimplexNoise を、周波数 1・0.5・0.25 と重み 1/7・2/7・4/7 で足す
    frozen_noise: [Simplex; 3],
    info_noise: Simplex,
    min_y: i32,
    height: i32,
    sea_level: i32,
    ext: Ext,
}

/// 地表の規則のほかに Java の MaterialSystem（旧 SurfaceSystem）が柱ごとにやること:
/// 荒れた荒野の柱（erodedBadlandsExtension）と凍った海の氷山（frozenOceanExtension）
struct Ext {
    eroded_badlands: Option<u16>,
    frozen_ocean: [Option<u16>; 2],
    badlands_pillar: u32,
    badlands_pillar_roof: u32,
    badlands_surface: u32,
    iceberg_pillar: u32,
    iceberg_pillar_roof: u32,
    iceberg_surface: u32,
    snow_block: u16,
    packed_ice: u16,
}

/// 柱 1 本を見ている間の値
struct Col {
    x: i32,
    z: i32,
    lx: usize,
    lz: usize,
    surface_depth: i32,
    secondary: Option<f64>,
    min_surface: i32,
    y: i32,
    water_height: i32,
    stone_above: i32,
    stone_below: i32,
    biome: u16,
    noise_cache: Vec<Option<f64>>,
}

impl Surface {
    #[allow(clippy::too_many_arguments)]
    pub fn new(data: &Value, rule: &Value, src: &Source, graph: &mut Graph, biomes: &BiomeList, reg: &mut BlockReg, min_y: i32, height: i32, sea_level: i32) -> Self {
        let surface_noise = graph.noise_id(src, "minecraft:surface");
        let secondary_noise = graph.noise_id(src, "minecraft:surface_secondary");
        let band_noise = graph.noise_id(src, "minecraft:clay_bands_offset");
        let ext = Ext {
            eroded_badlands: biomes.id_of("eroded_badlands"),
            frozen_ocean: [biomes.id_of("frozen_ocean"), biomes.id_of("deep_frozen_ocean")],
            badlands_pillar: graph.noise_id(src, "minecraft:badlands_pillar"),
            badlands_pillar_roof: graph.noise_id(src, "minecraft:badlands_pillar_roof"),
            badlands_surface: graph.noise_id(src, "minecraft:badlands_surface"),
            iceberg_pillar: graph.noise_id(src, "minecraft:iceberg_pillar"),
            iceberg_pillar_roof: graph.noise_id(src, "minecraft:iceberg_pillar_roof"),
            iceberg_surface: graph.noise_id(src, "minecraft:iceberg_surface"),
            snow_block: reg.id("minecraft:snow_block", &[]),
            packed_ice: reg.id("minecraft:packed_ice", &[]),
        };
        let mut s = Surface {
            rule: None,
            surface_noise,
            secondary_noise,
            band_noise,
            bands: vec![],
            random: src.random,
            climate: vec![],
            temp_noise: Simplex::new(&mut Legacy::new(1234)),
            frozen_noise: {
                let mut r = Legacy::new(3456);
                [Simplex::new(&mut r), Simplex::new(&mut r), Simplex::new(&mut r)]
            },
            info_noise: Simplex::new(&mut Legacy::new(2345)),
            min_y,
            height,
            sea_level,
            ext,
        };
        s.bands = make_bands(&mut src.random.from_hash("minecraft:clay_bands"), reg);
        for name in &biomes.names {
            let b = &data["biome"][format!("minecraft:{name}")];
            s.climate.push(BiomeClimate {
                temperature: b["temperature"].as_f64().unwrap_or(0.5) as f32,
                frozen: b["temperature_modifier"].as_str() == Some("frozen"),
                precipitation: b["has_precipitation"].as_bool().unwrap_or(true),
            });
        }
        s.rule = Some(s.parse_rule(rule, src, graph, biomes, reg));
        s
    }

    fn parse_rule(&self, v: &Value, src: &Source, graph: &mut Graph, biomes: &BiomeList, reg: &mut BlockReg) -> Rule {
        let t = v["type"].as_str().unwrap_or("").trim_start_matches("minecraft:");
        match t {
            "block" => Rule::Block(reg.from_json(&v["result_state"])),
            "sequence" => Rule::Seq(v["sequence"].as_array().unwrap().iter().map(|r| self.parse_rule(r, src, graph, biomes, reg)).collect()),
            "condition" => Rule::If(self.parse_cond(&v["if_true"], src, graph, biomes), Box::new(self.parse_rule(&v["then_run"], src, graph, biomes, reg))),
            "bandlands" => Rule::Bandlands,
            other => panic!("地表の規則 {other} を知らない"),
        }
    }

    fn parse_cond(&self, v: &Value, src: &Source, graph: &mut Graph, biomes: &BiomeList) -> Cond {
        let t = v["type"].as_str().unwrap_or("").trim_start_matches("minecraft:");
        let i = |k: &str| v[k].as_i64().unwrap_or(0) as i32;
        let b = |k: &str| v[k].as_bool().unwrap_or(false);
        match t {
            "biome" => {
                let mut set = vec![false; biomes.names.len()];
                for n in v["biome_is"].as_array().unwrap() {
                    if let Some(id) = biomes.id_of(n.as_str().unwrap().trim_start_matches("minecraft:")) {
                        set[id as usize] = true;
                    }
                }
                Cond::Biome(set)
            }
            "noise_threshold" => Cond::Noise { noise: graph.noise_id(src, v["noise"].as_str().unwrap()), min: v["min_threshold"].as_f64().unwrap(), max: v["max_threshold"].as_f64().unwrap(), d3: b("is_3d") },
            "vertical_gradient" => Cond::VGrad {
                rand: src.random.from_hash(v["random_name"].as_str().unwrap()).fork_positional(),
                lo: Anchor::parse(&v["true_at_and_below"]).y(self.min_y, self.height),
                hi: Anchor::parse(&v["false_at_and_above"]).y(self.min_y, self.height),
            },
            "y_above" => Cond::YAbove { y: Anchor::parse(&v["anchor"]).y(self.min_y, self.height), mult: i("surface_depth_multiplier"), add_stone: b("add_stone_depth") },
            "water" => Cond::Water { offset: i("offset"), mult: i("surface_depth_multiplier"), add_stone: b("add_stone_depth") },
            "temperature" => Cond::Temperature,
            "steep" => Cond::Steep,
            "not" => Cond::Not(Box::new(self.parse_cond(&v["invert"], src, graph, biomes))),
            "hole" => Cond::Hole,
            "above_preliminary_surface" => Cond::AbovePrelim,
            "stone_depth" => Cond::StoneDepth { offset: i("offset"), add_surface: b("add_surface_depth"), secondary: i("secondary_depth_range"), ceiling: v["surface_type"].as_str() == Some("ceiling") },
            _ => Cond::True,
        }
    }

    /// 高さを考えた気温（Biome.getHeightAdjustedTemperature）
    pub fn temperature_at(&self, biome: u16, x: i32, y: i32, z: i32) -> f32 {
        let c = self.climate.get(biome as usize).copied().unwrap_or_default();
        let mut f = c.temperature;
        if c.frozen {
            // NoiseStack.get と SimplexNoise.get は float で返す（26.3）
            let (fx, fz) = (x as f64 * 0.05, z as f64 * 0.05);
            let mut v = 0f32;
            for (n, (freq, amp)) in self.frozen_noise.iter().zip([(1.0, 0.14285715f32), (0.5, 0.2857143f32), (0.25, 0.5714286f32)]) {
                v += amp * n.get2(fx * freq, fz * freq) as f32;
            }
            let d = (v * 7.0f32) as f64;
            let e = self.info_noise.get2(x as f64 * 0.2, z as f64 * 0.2) as f32 as f64;
            if d + e < 0.3 && (self.info_noise.get2(x as f64 * 0.09, z as f64 * 0.09) as f32 as f64) < 0.8 {
                f = 0.2;
            }
        }
        if y > self.sea_level + 17 {
            let g = self.temp_noise.get2((x as f32 / 8.0) as f64, (z as f32 / 8.0) as f64) as f32 * 8.0;
            return f - (g + y as f32 - 80.0) * 0.05 / 40.0;
        }
        f
    }

    pub fn cold_enough_to_snow(&self, biome: u16, x: i32, y: i32, z: i32) -> bool {
        self.temperature_at(biome, x, y, z) < 0.15
    }

    fn surface_depth(&self, g: &Graph, x: i32, z: i32) -> i32 {
        let d = g.noises[self.surface_noise as usize].get(x as f64, 0.0, z as f64);
        (d * 2.75 + 3.0 + self.random.at(x, 0, z).next_double() * 0.25) as i32
    }

    /// 地表を作る（p は 1 段目の岩・流体が入ったもの）
    pub fn build(&self, d: &Dimension, ctx: &mut Ctx, prelim: &mut HashMap<(i32, i32), i32>, p: &mut Proto) {
        let Some(rule) = &self.rule else { return };
        let g = ctx.g;
        let x0 = p.cx * 16;
        let z0 = p.cz * 16;
        let mut heights = p.surface_h;
        let corners = [
            d.prelim_surface(ctx, prelim, x0, z0),
            d.prelim_surface(ctx, prelim, x0 + 16, z0),
            d.prelim_surface(ctx, prelim, x0, z0 + 16),
            d.prelim_surface(ctx, prelim, x0 + 16, z0 + 16),
        ];
        let n_noise = g.noises.len();
        for lx in 0..16usize {
            for lz in 0..16usize {
                let x = x0 + lx as i32;
                let z = z0 + lz as i32;
                let sd = self.surface_depth(g, x, z);
                let tx = (x & 15) as f64 / 16.0;
                let tz = (z & 15) as f64 / 16.0;
                let l0 = corners[0] as f64 + tx * (corners[1] - corners[0]) as f64;
                let l1 = corners[2] as f64 + tx * (corners[3] - corners[2]) as f64;
                let min_surface = (l0 + tz * (l1 - l0) + sd as f64 - 8.0).floor() as i32;
                let mut col = Col {
                    x,
                    z,
                    lx,
                    lz,
                    surface_depth: sd,
                    secondary: None,
                    min_surface,
                    y: 0,
                    water_height: i32::MIN,
                    stone_above: 0,
                    stone_below: 0,
                    biome: 0,
                    noise_cache: vec![None; n_noise],
                };
                // startingHeight の位置のバイオームで、荒れた荒野の柱を先に立てる
                let start_h = heights[lx * 16 + lz] as i32;
                let sbiome = p.jbiome(x, start_h, z);
                if Some(sbiome) == self.ext.eroded_badlands {
                    self.eroded_badlands_ext(d, g, p, lx, lz, start_h, &mut heights);
                }
                let top = heights[lx * 16 + lz] as i32;
                let bottom = p.min_y;
                let mut q = 0;
                let mut r = i32::MIN;
                let mut s = i32::MAX;
                let mut u = top;
                while u >= bottom {
                    let b = p.get(lx, u, lz);
                    if b == AIR {
                        q = 0;
                        r = i32::MIN;
                        u -= 1;
                        continue;
                    }
                    if is_fluid(b) {
                        if r == i32::MIN {
                            r = u + 1;
                        }
                        u -= 1;
                        continue;
                    }
                    if s >= u {
                        s = super::gen_way_below();
                        let mut v = u - 1;
                        while v >= bottom - 1 {
                            let b2 = p.get(lx, v, lz);
                            if b2 == AIR || is_fluid(b2) {
                                s = v + 1;
                                break;
                            }
                            v -= 1;
                        }
                    }
                    q += 1;
                    let v = u - s + 1;
                    col.y = u;
                    col.water_height = r;
                    col.stone_below = v;
                    col.stone_above = q;
                    col.biome = u16::MAX;
                    if b == d.default_block {
                        if let Some(nb) = self.apply(rule, g, &mut col, &heights, p) {
                            p.set(lx, u, lz, nb);
                        }
                    }
                    u -= 1;
                }
                if self.ext.frozen_ocean.contains(&Some(sbiome)) {
                    self.frozen_ocean_ext(g, p, lx, lz, sbiome, col.min_surface, start_h, &mut heights);
                }
            }
        }
    }

    /// MaterialSystem.erodedBadlandsExtension
    #[allow(clippy::too_many_arguments)]
    fn eroded_badlands_ext(&self, d: &Dimension, g: &Graph, p: &mut Proto, lx: usize, lz: usize, height: i32, hs: &mut [i16; 256]) {
        let (x, z) = ((p.cx * 16 + lx as i32) as f64, (p.cz * 16 + lz as i32) as f64);
        let n = |id: u32, a: f64, b: f64| g.noises[id as usize].get(a, 0.0, b);
        let buffer = (n(self.ext.badlands_surface, x, z) * 8.25).abs().min(n(self.ext.badlands_pillar, x * 0.2, z * 0.2) * 15.0);
        if buffer <= 0.0 || buffer.is_nan() {
            return;
        }
        let floor = (n(self.ext.badlands_pillar_roof, x * 0.75, z * 0.75) * 1.5).abs();
        let top = 64.0 + (buffer * buffer * 2.5).min((floor * 50.0).ceil() + 24.0);
        let start = top.floor() as i32;
        if height > start {
            return;
        }
        let mut y = start;
        while y >= p.min_y {
            let b = p.get(lx, y, lz);
            if b == d.default_block {
                break;
            }
            if b == WATER {
                return;
            }
            y -= 1;
        }
        let mut y = start;
        while y >= p.min_y && p.get(lx, y, lz) == AIR {
            p.set(lx, y, lz, d.default_block);
            y -= 1;
        }
        if y < start {
            let c = lx * 16 + lz;
            hs[c] = hs[c].max((start + 1) as i16);
        }
    }

    /// MaterialSystem.frozenOceanExtension（地表の規則のあと）
    #[allow(clippy::too_many_arguments)]
    fn frozen_ocean_ext(&self, g: &Graph, p: &mut Proto, lx: usize, lz: usize, biome: u16, min_surface: i32, height: i32, hs: &mut [i16; 256]) {
        let (xi, zi) = (p.cx * 16 + lx as i32, p.cz * 16 + lz as i32);
        let (x, z) = (xi as f64, zi as f64);
        let n = |id: u32, a: f64, b: f64| g.noises[id as usize].get(a, 0.0, b);
        let iceberg = (n(self.ext.iceberg_surface, x, z) * 8.25).abs().min(n(self.ext.iceberg_pillar, x * 1.28, z * 1.28) * 15.0);
        if iceberg <= 1.8 || iceberg.is_nan() {
            return;
        }
        let roof = (n(self.ext.iceberg_pillar_roof, x * 1.17, z * 1.17) * 1.5).abs();
        let mut top = (iceberg * iceberg * 1.2).min((roof * 40.0).ceil() + 14.0);
        // Biome.shouldMeltFrozenOceanIcebergSlightly(海面の高さ): getTemperature > 0.1
        if self.temperature_at(biome, xi, self.sea_level, zi) > 0.1 {
            top -= 2.0;
        }
        if top <= 2.0 {
            return;
        }
        let sea = self.sea_level;
        let bottom = (sea as f64 - top - 7.0) as i32;
        let ext_top = (top + sea as f64) as i32;
        let mut r = self.random.at(xi, 0, zi);
        let max_snow = 2 + r.next_int_bound(4);
        let min_snow_h = sea + 18 + r.next_int_bound(10);
        let mut depth = 0;
        let mut y = height.max(ext_top + 1);
        let mut high = i32::MIN;
        while y >= min_surface {
            let b = p.get(lx, y, lz);
            if (b == AIR && y < ext_top && r.next_double() > 0.01) || (b == WATER && y > bottom && y < sea && r.next_double() > 0.15) {
                if depth <= max_snow && y > min_snow_h {
                    p.set(lx, y, lz, self.ext.snow_block);
                    depth += 1;
                } else {
                    p.set(lx, y, lz, self.ext.packed_ice);
                }
                high = high.max(y);
            }
            y -= 1;
        }
        if high != i32::MIN {
            let c = lx * 16 + lz;
            hs[c] = hs[c].max((high + 1) as i16);
        }
    }

    fn apply(&self, r: &Rule, g: &Graph, c: &mut Col, h: &[i16; 256], pr: &Proto) -> Option<u16> {
        match r {
            Rule::Block(b) => Some(*b),
            Rule::Seq(v) => {
                for x in v {
                    if let Some(b) = self.apply(x, g, c, h, pr) {
                        return Some(b);
                    }
                }
                None
            }
            Rule::If(cond, then) => {
                if self.test(cond, g, c, h, pr) {
                    self.apply(then, g, c, h, pr)
                } else {
                    None
                }
            }
            Rule::Bandlands => {
                let i = (g.noises[self.band_noise as usize].get(c.x as f64, 0.0, c.z as f64) * 4.0).round() as i32;
                let n = self.bands.len() as i32;
                Some(self.bands[((c.y + i + n).rem_euclid(n)) as usize])
            }
        }
    }

    fn test(&self, cond: &Cond, g: &Graph, c: &mut Col, h: &[i16; 256], pr: &Proto) -> bool {
        match cond {
            Cond::True => true,
            Cond::Biome(set) => {
                if c.biome == u16::MAX {
                    c.biome = pr.jbiome(c.x, c.y, c.z);
                }
                set.get(c.biome as usize).copied().unwrap_or(false)
            }
            Cond::Noise { noise, min, max, d3: true } => {
                let v = g.noises[*noise as usize].get(c.x as f64, c.y as f64, c.z as f64);
                v >= *min && v <= *max
            }
            Cond::Noise { noise, min, max, d3: false } => {
                let v = match c.noise_cache[*noise as usize] {
                    Some(v) => v,
                    None => {
                        let v = g.noises[*noise as usize].get(c.x as f64, 0.0, c.z as f64);
                        c.noise_cache[*noise as usize] = Some(v);
                        v
                    }
                };
                v >= *min && v <= *max
            }
            Cond::VGrad { rand, lo, hi } => {
                let k = c.y;
                if k <= *lo {
                    return true;
                }
                if k >= *hi {
                    return false;
                }
                let d = super::noise::map(k as f64, *lo as f64, *hi as f64, 1.0, 0.0);
                (rand.at(c.x, k, c.z).next_float() as f64) < d
            }
            Cond::YAbove { y, mult, add_stone } => c.y + if *add_stone { c.stone_above } else { 0 } >= y + c.surface_depth * mult,
            Cond::Water { offset, mult, add_stone } => c.water_height == i32::MIN || c.y + if *add_stone { c.stone_above } else { 0 } >= c.water_height + offset + c.surface_depth * mult,
            Cond::Temperature => {
                if c.biome == u16::MAX {
                    c.biome = pr.jbiome(c.x, c.y, c.z);
                }
                self.cold_enough_to_snow(c.biome, c.x, c.y, c.z)
            }
            Cond::Steep => {
                let (i, j) = (c.lx as i32, c.lz as i32);
                let ht = |x: i32, z: i32| h[(x * 16 + z) as usize] as i32 - 1;
                let k = (j - 1).max(0);
                let l = (j + 1).min(15);
                if ht(i, l) >= ht(i, k) + 4 {
                    return true;
                }
                let o = (i - 1).max(0);
                let p = (i + 1).min(15);
                ht(o, j) >= ht(p, j) + 4
            }
            Cond::Not(x) => !self.test(x, g, c, h, pr),
            Cond::Hole => c.surface_depth <= 0,
            Cond::AbovePrelim => c.y >= c.min_surface,
            Cond::StoneDepth { offset, add_surface, secondary, ceiling } => {
                let i = if *ceiling { c.stone_below } else { c.stone_above };
                let j = if *add_surface { c.surface_depth } else { 0 };
                let k = if *secondary == 0 {
                    0
                } else {
                    let s = match c.secondary {
                        Some(s) => s,
                        None => {
                            let s = g.noises[self.secondary_noise as usize].get(c.x as f64, 0.0, c.z as f64);
                            c.secondary = Some(s);
                            s
                        }
                    };
                    super::noise::map(s, -1.0, 1.0, 0.0, *secondary as f64) as i32
                };
                i <= 1 + offset + j + k
            }
        }
    }
}

fn is_fluid(b: u16) -> bool {
    b == super::blocks::WATER || b == super::blocks::LAVA
}

/// 悪地のテラコッタの縞（SurfaceSystem.generateBands）
fn make_bands<R: super::rand::Rng>(r: &mut R, reg: &mut BlockReg) -> Vec<u16> {
    let terracotta = reg.id("terracotta", &[]);
    let orange = reg.id("orange_terracotta", &[]);
    let yellow = reg.id("yellow_terracotta", &[]);
    let brown = reg.id("brown_terracotta", &[]);
    let red = reg.id("red_terracotta", &[]);
    let white = reg.id("white_terracotta", &[]);
    let light_gray = reg.id("light_gray_terracotta", &[]);
    let mut bs = vec![terracotta; 192];
    let mut i = 0usize;
    while i < bs.len() {
        i += r.next_int_bound(5) as usize + 1;
        if i < bs.len() {
            bs[i] = orange;
        }
        i += 1;
    }
    make_band(r, &mut bs, 1, yellow);
    make_band(r, &mut bs, 2, brown);
    make_band(r, &mut bs, 1, red);
    let j = r.next_int_bound(7) + 9;
    let mut k = 0;
    let mut l = 0usize;
    while k < j && l < bs.len() {
        bs[l] = white;
        if l >= 2 && r.next_bool() {
            bs[l - 1] = light_gray;
        }
        if l + 1 < bs.len() && r.next_bool() {
            bs[l + 1] = light_gray;
        }
        k += 1;
        l += r.next_int_bound(16) as usize + 4;
    }
    bs
}

fn make_band<R: super::rand::Rng>(r: &mut R, out: &mut [u16], min_width: i32, state: u16) {
    let i = r.next_int_bound(10) + 6;
    for _ in 0..i {
        let k = min_width + r.next_int_bound(3);
        let l = r.next_int_bound(out.len() as i32) as usize;
        let mut m = 0;
        while l + m < out.len() && m < k as usize {
            out[l + m] = state;
            m += 1;
        }
    }
}
