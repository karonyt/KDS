//! 地上（と、同じ作りのネザー）の 1 段目: 密度関数で岩と空気を分け、帯水層（水・溶岩）と鉱脈を入れ、バイオームを決める。

use super::biome::{q, BiomeList};
use super::blocks::{BlockReg, AIR, LAVA, STONE, WATER};
use super::density::{CellPos, Ctx, Graph, Id, Source};
use super::rand::Positional;
use super::surface::Surface;
use serde_json::Value;
use std::collections::HashMap;

mod qbio;

/// 密度関数の出口（noise_router）
#[derive(Clone, Copy, Debug)]
pub struct Roots {
    pub final_density: Id,
    pub temperature: Id,
    pub vegetation: Id,
    pub continents: Id,
    pub erosion: Id,
    pub depth: Id,
    pub ridges: Id,
    pub barrier: Id,
    pub flood: Id,
    pub spread: Id,
    pub lava: Id,
    pub vein_toggle: Id,
    pub vein_ridged: Id,
    pub vein_gap: Id,
    pub prelim: Id,
}

pub struct Dimension {
    pub graph: Graph,
    pub roots: Roots,
    pub biomes: BiomeList,
    pub min_y: i32,
    /// BiomeManager の biomeZoomSeed
    pub zoom_seed: i64,
    /// ワールドの高さ（Proto の高さ。エンドは 256）
    pub height: i32,
    /// 地形のノイズを埋める高さ（noise_settings の height。エンドは 128。上は空気）
    pub noise_height: i32,
    pub sea_level: i32,
    pub aquifers: bool,
    pub veins: bool,
    pub default_block: u16,
    pub default_fluid: u16,
    pub aquifer_rand: Positional,
    pub ore_rand: Positional,
    pub random: Positional,
    pub surface: Surface,
    pub vein: [u16; 6],
    /// エンド（バイオームは TheEndBiomeSource: 中心 64 チャンクは the_end、外は島の高さで 4 つ）
    pub end: bool,
}

/// 時間の合計（マイクロ秒）: バイオーム・岩と流体・地表・数
pub static PROF: [std::sync::atomic::AtomicU64; 4] = [const { std::sync::atomic::AtomicU64::new(0) }; 4];

/// 1 段目の結果（チャンク 1 つ）。
pub struct Proto {
    pub cx: i32,
    pub cz: i32,
    pub min_y: i32,
    pub height: i32,
    /// (x*16+z)*height + (y-min_y)
    pub blocks: Vec<u16>,
    /// 柱ごと・高さ 4 ごとの Java バイオーム番号（(x*16+z)*(height/4) + (y-min_y)/4）。
    /// BDS はブロックの柱ごとに気候を読む（Java のぼかしは使わない。BDS と比べて地表のバイオームの一致が 91.6%→94.7%）
    pub biomes: Vec<u16>,
    /// 空気でないいちばん上の y + 1（WORLD_SURFACE_WG）
    pub surface_h: [i16; 256],
    /// Java の地形生成が見るバイオーム: 4 ブロックごとの getNoiseBiome を、まわり 3×3 チャンク分（x・z は cx*4-4 .. cx*4+7 の 12 個、
    /// y は height/4）。((qx-(cx*4-4))*12 + (qz-(cz*4-4)))*(height/4) + qy
    pub qbiomes: Vec<u16>,
    /// BiomeManager の biomeZoomSeed（obfuscateSeed(世界の種)）
    pub zoom_seed: i64,
}

/// LinearCongruentialGenerator.next
fn lcg(r: i64, c: i64) -> i64 {
    r.wrapping_mul(r.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407)).wrapping_add(c)
}

/// BiomeManager.getFiddledDistance の、角ごとの揺らし（fx, fy, fz）。角（4 ブロックごとの格子の点）と種だけで決まる
fn fiddle_of(seed: i64, x: i32, y: i32, z: i32) -> [f64; 3] {
    let mut r = seed;
    for c in [x, y, z, x, y, z] {
        r = lcg(r, c as i64);
    }
    let fiddle = |r: i64| ((r >> 24).rem_euclid(1024) as f64 / 1024.0 - 0.5) * 0.9;
    let fx = fiddle(r);
    r = lcg(r, seed);
    let fy = fiddle(r);
    r = lcg(r, seed);
    let fz = fiddle(r);
    [fx, fy, fz]
}

/// 角の揺らしの控え（スレッドごと・場所で決まる 1 か所に置くだけ）。地表の規則は同じ柱を下から上へたどるので、
/// 同じ角を何度も引く。毎回計算すると地形生成の 14% をここで使っていた（12/9 に採った）
const FIDDLE_SLOTS: usize = 8192;
struct Fiddles {
    tab: Vec<(bool, i64, [i32; 3], [f64; 3])>,
    /// 直前に引いたマス（種・4 ブロックごとの格子の位置）と、その 8 つの角の揺らし
    last_key: Option<(i64, [i32; 3])>,
    last: [[f64; 3]; 8],
}
thread_local! {
    static FIDDLES: std::cell::RefCell<Fiddles> = std::cell::RefCell::new(Fiddles { tab: vec![(false, 0, [0; 3], [0.0; 3]); FIDDLE_SLOTS], last_key: None, last: [[0.0; 3]; 8] });
}

#[inline]
fn fiddle_cached(tab: &mut [(bool, i64, [i32; 3], [f64; 3])], seed: i64, x: i32, y: i32, z: i32) -> [f64; 3] {
    let h = (x as u32).wrapping_mul(73856093) ^ (y as u32).wrapping_mul(19349663) ^ (z as u32).wrapping_mul(83492791);
    let e = &mut tab[(h ^ (h >> 13)) as usize & (FIDDLE_SLOTS - 1)];
    if !(e.0 && e.1 == seed && e.2 == [x, y, z]) {
        *e = (true, seed, [x, y, z], fiddle_of(seed, x, y, z));
    }
    e.3
}

/// BiomeManager.obfuscateSeed: SHA-256(種の 8 バイト・小さい桁から) の先頭 8 バイト（小さい桁から）
pub fn obfuscate_seed(seed: i64) -> i64 {
    use sha2::{Digest, Sha256};
    let h = Sha256::digest(seed.to_le_bytes());
    i64::from_le_bytes(h[..8].try_into().unwrap())
}

impl Proto {
    #[inline]
    pub fn idx(&self, x: usize, y: i32, z: usize) -> usize {
        (x * 16 + z) * self.height as usize + (y - self.min_y) as usize
    }
    #[inline]
    pub fn get(&self, x: usize, y: i32, z: usize) -> u16 {
        if y < self.min_y || y >= self.min_y + self.height {
            return AIR;
        }
        self.blocks[self.idx(x, y, z)]
    }
    #[inline]
    pub fn set(&mut self, x: usize, y: i32, z: usize, b: u16) {
        if y < self.min_y || y >= self.min_y + self.height {
            return;
        }
        let i = self.idx(x, y, z);
        self.blocks[i] = b;
    }
    /// ブロックの位置のバイオーム（チャンクの外はいちばん近い柱）
    #[inline]
    pub fn biome_at(&self, x: i32, y: i32, z: i32) -> u16 {
        let ny = self.height / 4;
        let lx = (x - self.cx * 16).clamp(0, 15) as usize;
        let lz = (z - self.cz * 16).clamp(0, 15) as usize;
        let qy = ((y - self.min_y) >> 2).clamp(0, ny - 1) as usize;
        self.biomes[(lx * 16 + lz) * ny as usize + qy]
    }
    /// まわり 3×3 チャンクの 4 ブロックごとの Java バイオーム（getNoiseBiome）。地物を置くときの「ありうるバイオーム」
    /// （ChunkGenerator.applyBiomeDecoration の ChunkPos.rangeClosed(チャンク, 1) の区切りのバイオーム）
    /// （qbiomes を持たない Proto（遊んでいる世界で地物を置くときなど）は柱ごとの biomes）
    pub fn chunk_qbiomes(&self) -> impl Iterator<Item = u16> + '_ {
        if self.qbiomes.is_empty() { self.biomes.iter() } else { self.qbiomes.iter() }.copied()
    }

    /// Java の BiomeManager.getBiome（ぼかし: 種で揺らした近い角の 4 ブロックごとのバイオーム）。
    /// 地表の規則・地物の置き場所の判定はこちら（biome_at は BDS に合わせた保存・送信用）。チャンクの外はいちばん近い柱
    pub fn jbiome(&self, x: i32, y: i32, z: i32) -> u16 {
        if self.qbiomes.is_empty() {
            return self.biome_at(x, y, z);
        }
        let (ax, ay, az) = (x - 2, y - 2, z - 2);
        let (px, py, pz) = (ax >> 2, ay >> 2, az >> 2);
        let (fx, fy, fz) = ((ax & 3) as f64 / 4.0, (ay & 3) as f64 / 4.0, (az & 3) as f64 / 4.0);
        let mut min_i = 0;
        let mut min_d = f64::INFINITY;
        FIDDLES.with(|t| {
            let mut t = t.borrow_mut();
            let t = &mut *t;
            // 同じ柱を上へたどると 4 回つづけて同じマスに当たる: 8 つの角をまとめて覚えておく
            let key = (self.zoom_seed, [px, py, pz]);
            if t.last_key != Some(key) {
                for i in 0..8 {
                    let (cx, cy, cz) = (if i & 4 == 0 { px } else { px + 1 }, if i & 2 == 0 { py } else { py + 1 }, if i & 1 == 0 { pz } else { pz + 1 });
                    t.last[i] = fiddle_cached(&mut t.tab, self.zoom_seed, cx, cy, cz);
                }
                t.last_key = Some(key);
            }
            for i in 0..8 {
                let (xe, ye, ze) = (i & 4 == 0, i & 2 == 0, i & 1 == 0);
                let (dx, dy, dz) = (if xe { fx } else { fx - 1.0 }, if ye { fy } else { fy - 1.0 }, if ze { fz } else { fz - 1.0 });
                let [ox, oy, oz] = t.last[i];
                // BiomeManager.getFiddledDistance と同じ足し方の順
                let d = (dz + oz) * (dz + oz) + (dy + oy) * (dy + oy) + (dx + ox) * (dx + ox);
                if min_d > d {
                    min_i = i;
                    min_d = d;
                }
            }
        });
        let bx = if min_i & 4 == 0 { px } else { px + 1 };
        let by = if min_i & 2 == 0 { py } else { py + 1 };
        let bz = if min_i & 1 == 0 { pz } else { pz + 1 };
        let ny = self.height / 4;
        let i = (bx - (self.cx * 4 - 4)).clamp(0, 11) as usize;
        let j = (bz - (self.cz * 4 - 4)).clamp(0, 11) as usize;
        // チャンクの持つバイオームは高さの範囲に寄せる（ChunkAccess.getNoiseBiome）
        let k = (by - (self.min_y >> 2)).clamp(0, ny - 1) as usize;
        self.qbiomes[(i * 12 + j) * ny as usize + k]
    }

    pub fn recompute_heights(&mut self) {
        let h = self.height as usize;
        for c in 0..256 {
            let col = &self.blocks[c * h..(c + 1) * h];
            let top = col.iter().rposition(|&b| b != AIR).map(|i| i as i32 + self.min_y + 1).unwrap_or(self.min_y);
            self.surface_h[c] = top as i16;
        }
    }
}

/// ネザーの底の締まり方を統合版に合わせる。
///
/// Java 版（26.x）は y 24 から下だけを固くするので、溶岩の海が y 24 までまっすぐ深い。統合版（BDS 1.26.70.3）は海の底が y 31 から
/// ゆるく上がる: 岩でないマスの割合は y 31・28・24・22・20 で 46・38・27・12・4%（種 12345、281 チャンク）、Java の式だと
/// 50・49・46・16・9%（洞窟込み）。8 段ごとの節に 10・80・270・640（÷128）を足す形（y 24・16・8・0）にすると、BDS と同じ傾きになる。
/// 上の締まり方（天井）は変えていない。
fn bedrock_nether_bottom(fd: &mut Value) {
    // squeeze(0.64 × interpolated(blend_density(2.5 + 傾き(-8..24) × (-2.5 + 中身)))) の「中身」を取り出して、足す形に組み直す
    let Some(slide) = fd.pointer_mut("/argument/argument2/argument/argument") else { return };
    let Some(mut body) = slide.pointer("/argument2/argument2/argument2").cloned() else { return };
    // 節（y 24・16・8・0）の値 10・80・270・640 の、上の節との差
    for (y, add) in [(24, 10.0), (16, 70.0), (8, 190.0), (0, 370.0)] {
        body = serde_json::json!({
            "type": "minecraft:add",
            "argument1": { "type": "minecraft:y_clamped_gradient", "from_y": y, "from_value": add / 128.0, "to_y": y + 8, "to_value": 0.0 },
            "argument2": body
        });
    }
    *slide = body;
}

impl Dimension {
    /// noise_settings（overworld / nether）とバイオームの範囲から作る。
    pub fn new(data: &Value, settings_key: &str, params_key: &str, seed: i64, reg: &mut BlockReg) -> Self {
        let settings = &data["noise_settings"][settings_key];
        let legacy = settings["legacy_random_source"].as_bool().unwrap_or(false);
        let random = if legacy { Positional::from_seed_legacy(seed) } else { Positional::from_seed(seed) };
        let src = Source { dfs: data["density_function"].as_object().unwrap(), noise_params: data["noise"].as_object().unwrap(), random, seed, legacy };
        let mut graph = Graph::new();
        graph.cell_w = settings["noise"]["size_horizontal"].as_i64().unwrap_or(1) as i32 * 4;
        graph.cell_h = settings["noise"]["size_vertical"].as_i64().unwrap_or(2) as i32 * 4;
        let mut router = settings["noise_router"].clone();
        if settings_key == "minecraft:nether" {
            bedrock_nether_bottom(&mut router["final_density"]);
        }
        let r = &router;
        let mut p = |k: &str| graph.parse(&src, &r[k]);
        let roots = Roots {
            final_density: p("final_density"),
            temperature: p("temperature"),
            vegetation: p("vegetation"),
            continents: p("continents"),
            erosion: p("erosion"),
            depth: p("depth"),
            ridges: p("ridges"),
            barrier: p("barrier"),
            flood: p("fluid_level_floodedness"),
            spread: p("fluid_level_spread"),
            lava: p("lava"),
            vein_toggle: p("vein_toggle"),
            vein_ridged: p("vein_ridged"),
            vein_gap: p("vein_gap"),
            prelim: p("preliminary_surface_level"),
        };
        graph.compute_bounds();
        let end = data["biome_parameters"][params_key].is_null();
        let biomes = if end {
            BiomeList::named(&["the_end", "end_highlands", "end_midlands", "small_end_islands", "end_barrens"])
        } else {
            BiomeList::load(data["biome_parameters"][params_key].as_array().unwrap())
        };
        let n = &settings["noise"];
        let min_y = n["min_y"].as_i64().unwrap() as i32;
        let height = n["height"].as_i64().unwrap() as i32;
        let default_block = reg.from_json(&settings["default_block"]);
        let default_fluid = reg.from_json(&settings["default_fluid"]);
        let vein = [
            reg.id("copper_ore", &[]),
            reg.id("raw_copper_block", &[]),
            reg.id("granite", &[]),
            reg.id("deepslate_iron_ore", &[]),
            reg.id("raw_iron_block", &[]),
            reg.id("tuff", &[]),
        ];
        let surface = Surface::new(data, &settings["surface_rule"], &src, &mut graph, &biomes, reg, min_y, height, settings["sea_level"].as_i64().unwrap() as i32);
        Dimension {
            aquifer_rand: random.from_hash("minecraft:aquifer").fork_positional(),
            ore_rand: random.from_hash("minecraft:ore").fork_positional(),
            random,
            graph,
            roots,
            biomes,
            min_y,
            // エンドのワールドの高さは 256（Java の dimension_type the_end・統合版も 0〜256）。ネザーは統合版に合わせて 128 のまま
            height: if end { height.max(256) } else { height },
            noise_height: height,
            zoom_seed: obfuscate_seed(seed),
            sea_level: settings["sea_level"].as_i64().unwrap() as i32,
            aquifers: settings["aquifers_enabled"].as_bool().unwrap_or(false),
            veins: settings["ore_veins_enabled"].as_bool().unwrap_or(false),
            default_block,
            default_fluid,
            surface,
            vein,
            end,
        }
    }

    /// (bx, bz) の柱のバイオーム（高さ 4 ごと）。ctx は flat_cache の効かない、チャンクから遠い所に置いたもの
    pub fn biome_column(&self, ctx: &mut Ctx, bx: i32, bz: i32, out: &mut Vec<u16>, scratch: &mut Vec<(i64, u32)>) {
        let r = self.roots;
        if self.end {
            // TheEndBiomeSource.getNoiseBiome: チャンクの中心で島の高さ（erosion）を見る。高さによらない
            let (cx, cz) = (bx >> 4, bz >> 4);
            let b = if (cx as i64) * (cx as i64) + (cz as i64) * (cz as i64) <= 4096 {
                0
            } else {
                let v = ctx.eval(r.erosion, (cx * 2 + 1) * 8, 0, (cz * 2 + 1) * 8);
                if v > 0.25 {
                    1
                } else if v >= -0.0625 {
                    2
                } else if v < -0.21875 {
                    3
                } else {
                    4
                }
            };
            out.clear();
            out.resize((self.height / 4) as usize, b);
            return;
        }
        let climate = [
            q(ctx.eval(r.temperature, bx, 0, bz)),
            q(ctx.eval(r.vegetation, bx, 0, bz)),
            q(ctx.eval(r.continents, bx, 0, bz)),
            q(ctx.eval(r.erosion, bx, 0, bz)),
            q(ctx.eval(r.ridges, bx, 0, bz)),
        ];
        let ny = self.height / 4;
        let depths: Vec<i64> = (0..ny).map(|qy| q(ctx.eval(r.depth, bx, self.min_y + qy * 4, bz))).collect();
        self.biomes.column(climate, &depths, out, scratch);
    }

    /// 1 段目: 岩・水・溶岩・鉱脈とバイオーム、地表の規則まで。
    pub fn proto(&self, cx: i32, cz: i32) -> Proto {
        self.proto_with(cx, cz, None)
    }

    /// 地表のあとに hook（洞窟を掘る）を呼ぶ
    pub fn proto_with(&self, cx: i32, cz: i32, hook: Option<&dyn Fn(&Dimension, &mut Ctx, &mut Aquifer, &mut Proto)>) -> Proto {
        self.proto_beard(cx, cz, hook, None)
    }

    /// beard: 構造物に合わせて濃さに足すもの（Beardifier。最後の濃さに 1 ブロックごとに足す）
    pub fn proto_beard(&self, cx: i32, cz: i32, hook: Option<&dyn Fn(&Dimension, &mut Ctx, &mut Aquifer, &mut Proto)>, beard: Option<&super::structure::Beard>) -> Proto {
        let x0 = cx * 16;
        let z0 = cz * 16;
        let mut ctx = Ctx::new(&self.graph, x0, z0, self.min_y, self.noise_height);
        let h = self.height as usize;
        let mut p = Proto { cx, cz, min_y: self.min_y, height: self.height, blocks: vec![AIR; 256 * h], biomes: vec![0; 256 * h / 4], surface_h: [0; 256], qbiomes: vec![], zoom_seed: self.zoom_seed };
        let t0 = std::time::Instant::now();
        // バイオーム
        let mut col = vec![];
        let mut scratch = vec![];
        {
            let mut bctx = Ctx::new(&self.graph, 1 << 28, 1 << 28, self.min_y, self.noise_height);
            for x in 0..16i32 {
                for z in 0..16i32 {
                    self.biome_column(&mut bctx, x0 + x, z0 + z, &mut col, &mut scratch);
                    let base = ((x * 16 + z) as usize) * (h / 4);
                    p.biomes[base..base + h / 4].copy_from_slice(&col);
                }
            }
            // Java の getNoiseBiome（4 ブロックごと・まわり 3×3 チャンク分）
            p.qbiomes = self.java_qbiomes(&mut bctx, cx, cz);
        }
        let t1 = std::time::Instant::now();
        // 岩と流体
        let mut aq = Aquifer::new(self, cx, cz);
        let (cw, ch) = (self.graph.cell_w as usize, self.graph.cell_h as usize);
        let cells_y = self.noise_height as usize / ch;
        let cells_x = 16 / cw;
        for cxi in 0..cells_x {
            for czi in 0..cells_x {
                for cyi in (0..cells_y).rev() {
                    // セル全体が確かに岩なら、1 つずつ計算しない（鉱脈の起こりうる所だけは見る）
                    let ylo = self.min_y + (cyi * ch) as i32;
                    ctx.cell = Some(CellPos { cx: cxi, cy: cyi, cz: czi, fx: 0.0, fy: 0.0, fz: 0.0 });
                    let fb = ctx.bounds(self.roots.final_density, ylo, ylo + ch as i32 - 1);
                    // 構造物の Beardifier がかかるセルは、ブロックごとに計算する
                    let bx = x0 + (cxi * cw) as i32;
                    let bz = z0 + (czi * cw) as i32;
                    let bd = beard.filter(|b| b.touches(bx, ylo, bz, bx + cw as i32 - 1, ylo + ch as i32 - 1, bz + cw as i32 - 1));
                    if fb.0 > 0.0 && bd.is_none() {
                        let veins_possible = self.veins && ylo + ch as i32 - 1 >= -60 && ylo <= 50 && {
                            let t = ctx.bounds(self.roots.vein_toggle, ylo, ylo + ch as i32 - 1);
                            t.0.abs().max(t.1.abs()) >= 0.39
                        };
                        for yy in 0..ch {
                            let y = ylo + yy as i32;
                            for xx in 0..cw {
                                for zz in 0..cw {
                                    let b = if veins_possible {
                                        let x = x0 + (cxi * cw + xx) as i32;
                                        let z = z0 + (czi * cw + zz) as i32;
                                        ctx.cell = Some(CellPos { cx: cxi, cy: cyi, cz: czi, fx: xx as f64 / cw as f64, fy: yy as f64 / ch as f64, fz: zz as f64 / cw as f64 });
                                        self.vein(&mut ctx, x, y, z).unwrap_or(self.default_block)
                                    } else {
                                        self.default_block
                                    };
                                    let i = ((cxi * cw + xx) * 16 + czi * cw + zz) * h + (y - self.min_y) as usize;
                                    p.blocks[i] = b;
                                }
                            }
                        }
                        continue;
                    }
                    // セル全体が確かに空（岩でない）なら、帯水層が濃さを使わずに決まる所は計算しない
                    let all_open = fb.1 <= 0.0 && self.aquifers && bd.is_none();
                    for yy in (0..ch).rev() {
                        let y = self.min_y + (cyi * ch + yy) as i32;
                        for xx in 0..cw {
                            for zz in 0..cw {
                                let x = x0 + (cxi * cw + xx) as i32;
                                let z = z0 + (czi * cw + zz) as i32;
                                ctx.cell = Some(CellPos { cx: cxi, cy: cyi, cz: czi, fx: xx as f64 / cw as f64, fy: yy as f64 / ch as f64, fz: zz as f64 / cw as f64 });
                                if all_open {
                                    if let Some(b) = aq.quick(self, &mut ctx, x, y, z) {
                                        let i = ((cxi * cw + xx) * 16 + czi * cw + zz) * h + (y - self.min_y) as usize;
                                        p.blocks[i] = b;
                                        continue;
                                    }
                                }
                                let mut d = ctx.eval(self.roots.final_density, x, y, z);
                                if let Some(b) = bd {
                                    d += b.sample(x, y, z) as f64;
                                }
                                let mut b = if self.aquifers { aq.compute(self, &mut ctx, x, y, z, d) } else if d > 0.0 { None } else { Some(self.global_fluid(y)) };
                                if b.is_none() && self.veins {
                                    b = self.vein(&mut ctx, x, y, z);
                                }
                                let b = b.unwrap_or(self.default_block);
                                let i = ((cxi * cw + xx) * 16 + czi * cw + zz) * h + (y - self.min_y) as usize;
                                p.blocks[i] = b;
                            }
                        }
                    }
                }
            }
        }
        ctx.cell = None;
        p.recompute_heights();
        let t2 = std::time::Instant::now();
        self.surface.build(self, &mut ctx, &mut aq.prelim, &mut p);
        if let Some(h) = hook {
            h(self, &mut ctx, &mut aq, &mut p);
            p.recompute_heights();
        }
        let t3 = std::time::Instant::now();
        use std::sync::atomic::Ordering::Relaxed;
        PROF[0].fetch_add((t1 - t0).as_micros() as u64, Relaxed);
        PROF[1].fetch_add((t2 - t1).as_micros() as u64, Relaxed);
        PROF[2].fetch_add((t3 - t2).as_micros() as u64, Relaxed);
        PROF[3].fetch_add(1, Relaxed);
        p
    }

    pub fn global_fluid(&self, y: i32) -> u16 {
        if y < (-54).min(self.sea_level) {
            LAVA
        } else if y < self.sea_level {
            self.default_fluid
        } else {
            AIR
        }
    }

    fn vein(&self, ctx: &mut Ctx, x: i32, y: i32, z: i32) -> Option<u16> {
        let r = self.roots;
        let d = ctx.eval(r.vein_toggle, x, y, z);
        let copper = d > 0.0;
        let (min_y, max_y, ore, raw, filler) = if copper { (0, 50, self.vein[0], self.vein[1], self.vein[2]) } else { (-60, -8, self.vein[3], self.vein[4], self.vein[5]) };
        let e = d.abs();
        let j = max_y - y;
        let k = y - min_y;
        if k < 0 || j < 0 {
            return None;
        }
        let l = j.min(k);
        let f = super::noise::clamped_map(l as f64, 0.0, 20.0, -0.2, 0.0);
        if e + f < 0.4f32 as f64 {
            return None;
        }
        let mut rs = self.ore_rand.at(x, y, z);
        if rs.next_float() > 0.7 {
            return None;
        }
        if ctx.eval(r.vein_ridged, x, y, z) >= 0.0 {
            return None;
        }
        let g = super::noise::clamped_map(e, 0.4f32 as f64, 0.6f32 as f64, 0.1f32 as f64, 0.3f32 as f64);
        if (rs.next_float() as f64) < g && ctx.eval(r.vein_gap, x, y, z) > -0.3f32 as f64 {
            Some(if rs.next_float() < 0.02 { raw } else { ore })
        } else {
            Some(filler)
        }
    }

    /// 柱 (x, z) の WORLD_SURFACE_WG の高さ（空気でないいちばん上の y + 1。水も数える）。
    /// NoiseBasedChunkGenerator.getBaseHeight（iterateNoiseColumn）と同じく、上から濃さと帯水層を見ていく。構造物の高さ合わせに使う
    pub fn base_height(&self, x: i32, z: i32) -> i32 {
        self.height_wg(x, z, false)
    }

    /// OCEAN_FLOOR_WG の高さ（水・空気でない、いちばん上の y + 1）
    pub fn ocean_floor_height(&self, x: i32, z: i32) -> i32 {
        self.height_wg(x, z, true)
    }

    pub fn base_height_hm(&self, x: i32, z: i32, floor: bool) -> i32 {
        self.height_wg(x, z, floor)
    }

    fn height_wg(&self, x: i32, z: i32, floor: bool) -> i32 {
        let (cx, cz) = (x.div_euclid(16), z.div_euclid(16));
        let (x0, z0) = (cx * 16, cz * 16);
        let mut ctx = Ctx::new(&self.graph, x0, z0, self.min_y, self.noise_height);
        let mut aq = Aquifer::new(self, cx, cz);
        let (cw, ch) = (self.graph.cell_w as usize, self.graph.cell_h as usize);
        let (lx, lz) = ((x - x0) as usize, (z - z0) as usize);
        let (cxi, czi) = (lx / cw, lz / cw);
        let (fx, fz) = ((lx % cw) as f64 / cw as f64, (lz % cw) as f64 / cw as f64);
        let cells_y = self.noise_height as usize / ch;
        for cyi in (0..cells_y).rev() {
            let ylo = self.min_y + (cyi * ch) as i32;
            ctx.cell = Some(CellPos { cx: cxi, cy: cyi, cz: czi, fx: 0.0, fy: 0.0, fz: 0.0 });
            let fb = ctx.bounds(self.roots.final_density, ylo, ylo + ch as i32 - 1);
            if fb.0 > 0.0 {
                return ylo + ch as i32;
            }
            let all_open = fb.1 <= 0.0 && self.aquifers;
            for yy in (0..ch).rev() {
                let y = ylo + yy as i32;
                ctx.cell = Some(CellPos { cx: cxi, cy: cyi, cz: czi, fx, fy: yy as f64 / ch as f64, fz });
                let quick = if all_open { aq.quick(self, &mut ctx, x, y, z) } else { None };
                let b = match quick {
                    Some(b) => Some(b),
                    None => {
                        let d = ctx.eval(self.roots.final_density, x, y, z);
                        if self.aquifers { aq.compute(self, &mut ctx, x, y, z, d) } else if d > 0.0 { None } else { Some(self.global_fluid(y)) }
                    }
                };
                if if floor { b.is_none() } else { b != Some(AIR) } {
                    return y + 1;
                }
            }
        }
        self.min_y
    }

    /// 柱 (x, z) の y0..=y1 の地形だけのブロック（getBaseColumn。岩は STONE・水・溶岩・空気）。荒廃したポータルの高さ探しに使う
    pub fn base_column(&self, x: i32, z: i32, y0: i32, y1: i32) -> Vec<u16> {
        let (y0, y1) = (y0.max(self.min_y), y1.min(self.min_y + self.height - 1));
        let mut out = vec![AIR; (y1 - y0 + 1).max(0) as usize];
        if y1 < y0 {
            return out;
        }
        let (cx, cz) = (x.div_euclid(16), z.div_euclid(16));
        let (x0, z0) = (cx * 16, cz * 16);
        let mut ctx = Ctx::new(&self.graph, x0, z0, self.min_y, self.noise_height);
        let mut aq = Aquifer::new(self, cx, cz);
        let (cw, ch) = (self.graph.cell_w as usize, self.graph.cell_h as usize);
        let (lx, lz) = ((x - x0) as usize, (z - z0) as usize);
        let (cxi, czi) = (lx / cw, lz / cw);
        let (fx, fz) = ((lx % cw) as f64 / cw as f64, (lz % cw) as f64 / cw as f64);
        let cells_y = self.noise_height as usize / ch;
        for cyi in 0..cells_y {
            let ylo = self.min_y + (cyi * ch) as i32;
            let yhi = ylo + ch as i32 - 1;
            if yhi < y0 || ylo > y1 {
                continue;
            }
            ctx.cell = Some(CellPos { cx: cxi, cy: cyi, cz: czi, fx: 0.0, fy: 0.0, fz: 0.0 });
            let fb = ctx.bounds(self.roots.final_density, ylo, yhi);
            let all_open = fb.1 <= 0.0 && self.aquifers;
            for yy in 0..ch {
                let y = ylo + yy as i32;
                if y < y0 || y > y1 {
                    continue;
                }
                let b = if fb.0 > 0.0 {
                    None
                } else {
                    ctx.cell = Some(CellPos { cx: cxi, cy: cyi, cz: czi, fx, fy: yy as f64 / ch as f64, fz });
                    let quick = if all_open { aq.quick(self, &mut ctx, x, y, z) } else { None };
                    match quick {
                        Some(b) => Some(b),
                        None => {
                            let d = ctx.eval(self.roots.final_density, x, y, z);
                            if self.aquifers { aq.compute(self, &mut ctx, x, y, z, d) } else if d > 0.0 { None } else { Some(self.global_fluid(y)) }
                        }
                    }
                };
                out[(y - y0) as usize] = b.unwrap_or(STONE);
            }
        }
        out
    }

    /// 地表の高さの見込み（preliminary_surface_level。4 ブロックごとに丸めて覚える）
    pub fn prelim_surface(&self, ctx: &mut Ctx, cache: &mut HashMap<(i32, i32), i32>, x: i32, z: i32) -> i32 {
        let k = x & !3;
        let l = z & !3;
        if let Some(&v) = cache.get(&(k, l)) {
            return v;
        }
        let saved = ctx.cell.take();
        let v = ctx.eval(self.roots.prelim, k, 0, l).floor() as i32;
        ctx.cell = saved;
        cache.insert((k, l), v);
        v
    }
}

/// 帯水層（NoiseBasedAquifer）
pub struct Aquifer {
    min_gx: i32,
    min_gy: i32,
    min_gz: i32,
    size_x: i32,
    size_z: i32,
    loc: Vec<Option<(i32, i32, i32)>>,
    status: Vec<Option<(i32, u16)>>,
    /// 近くの 12 点の流体が全部同じなら、その流体（0 まだ・1 違う・2 同じ）
    uniform: Vec<(u8, (i32, u16))>,
    pub prelim: HashMap<(i32, i32), i32>,
}

const WAY_BELOW: i32 = -32512;
const OFFSETS: [(i32, i32); 13] = [(0, 0), (-2, -1), (-1, -1), (0, -1), (1, -1), (-3, 0), (-2, 0), (-1, 0), (1, 0), (-2, 1), (-1, 1), (0, 1), (1, 1)];

fn gx(x: i32) -> i32 {
    x.div_euclid(16)
}
fn gy(y: i32) -> i32 {
    y.div_euclid(12)
}

impl Aquifer {
    pub fn new(d: &Dimension, cx: i32, cz: i32) -> Self {
        let min_gx = gx(cx * 16) - 1;
        let max_gx = gx(cx * 16 + 15) + 1;
        let size_x = max_gx - min_gx + 1;
        let min_gy = gy(d.min_y) - 1;
        let max_gy = gy(d.min_y + d.noise_height) + 1;
        let size_y = max_gy - min_gy + 1;
        let min_gz = gx(cz * 16) - 1;
        let max_gz = gx(cz * 16 + 15) + 1;
        let size_z = max_gz - min_gz + 1;
        let n = (size_x * size_y * size_z) as usize;
        Aquifer { min_gx, min_gy, min_gz, size_x, size_z, loc: vec![None; n], status: vec![None; n], uniform: vec![(0, (0, 0)); n], prelim: HashMap::new() }
    }

    fn index(&self, x: i32, y: i32, z: i32) -> usize {
        (((y - self.min_gy) * self.size_z + (z - self.min_gz)) * self.size_x + (x - self.min_gx)) as usize
    }

    /// 濃さが 0 以下と分かっているとき、濃さを使わずに決まるなら答える（溶岩の層・近くの 12 点が同じ流体）
    pub fn quick(&mut self, d: &Dimension, ctx: &mut Ctx, i: i32, j: i32, k: i32) -> Option<u16> {
        let gf = global(d, j);
        if at(gf, j) == LAVA {
            return Some(LAVA);
        }
        let ui = self.uniform_at(d, ctx, gx(i - 5), gy(j + 1), gx(k - 5));
        if self.uniform[ui].0 == 2 {
            return Some(at(self.uniform[ui].1, j));
        }
        None
    }

    fn uniform_at(&mut self, d: &Dimension, ctx: &mut Ctx, l: i32, m: i32, n: i32) -> usize {
        let ui = self.index(l, m, n);
        if self.uniform[ui].0 == 0 {
            let mut first: Option<(i32, u16)> = None;
            let mut same = true;
            for w in 0..=1 {
                for x in -1..=1 {
                    for y in 0..=1 {
                        let pos = self.location(d, l + w, m + x, n + y);
                        let st = self.status(d, ctx, pos);
                        match first {
                            None => first = Some(st),
                            Some(f) if f != st => same = false,
                            _ => {}
                        }
                    }
                }
            }
            self.uniform[ui] = if same { (2, first.unwrap()) } else { (1, (0, 0)) };
        }
        ui
    }

    #[allow(clippy::too_many_arguments)]
    pub fn compute(&mut self, d: &Dimension, ctx: &mut Ctx, i: i32, j: i32, k: i32, substance: f64) -> Option<u16> {
        if substance > 0.0 {
            return None;
        }
        let gf = global(d, j);
        if at(gf, j) == LAVA {
            return Some(LAVA);
        }
        let l = gx(i - 5);
        let m = gy(j + 1);
        let n = gx(k - 5);
        // 近くの 12 点の流体が全部同じなら、押し合いは 0 で、答えはその流体（計算を省く。結果は同じ）
        let ui = self.uniform_at(d, ctx, l, m, n);
        if self.uniform[ui].0 == 2 {
            return Some(at(self.uniform[ui].1, j));
        }
        let (mut o, mut p, mut qq) = (i32::MAX, i32::MAX, i32::MAX);
        let (mut s, mut t, mut u) = ((0, 0, 0), (0, 0, 0), (0, 0, 0));
        for w in 0..=1 {
            for x in -1..=1 {
                for y in 0..=1 {
                    let z = l + w;
                    let aa = m + x;
                    let ab = n + y;
                    let pos = self.location(d, z, aa, ab);
                    let af = pos.0 - i;
                    let ag = pos.1 - j;
                    let ah = pos.2 - k;
                    let ai = af * af + ag * ag + ah * ah;
                    if o >= ai {
                        u = t;
                        t = s;
                        s = pos;
                        qq = p;
                        p = o;
                        o = ai;
                    } else if p >= ai {
                        u = t;
                        t = pos;
                        qq = p;
                        p = ai;
                    } else if qq >= ai {
                        u = pos;
                        qq = ai;
                    }
                }
            }
        }
        let fs2 = self.status(d, ctx, s);
        let dd = similarity(o, p);
        let state = at(fs2, j);
        if dd <= 0.0 {
            return Some(state);
        }
        if state == d.default_fluid && at(global(d, j - 1), j - 1) == LAVA {
            return Some(state);
        }
        let mut barrier = f64::NAN;
        let fs3 = self.status(d, ctx, t);
        let e = dd * pressure(d, ctx, &mut barrier, i, j, k, fs2, fs3);
        if substance + e > 0.0 {
            return None;
        }
        let fs4 = self.status(d, ctx, u);
        let f = similarity(o, qq);
        if f > 0.0 {
            let g = dd * f * pressure(d, ctx, &mut barrier, i, j, k, fs2, fs4);
            if substance + g > 0.0 {
                return None;
            }
        }
        let g = similarity(p, qq);
        if g > 0.0 {
            let h = dd * g * pressure(d, ctx, &mut barrier, i, j, k, fs3, fs4);
            if substance + h > 0.0 {
                return None;
            }
        }
        Some(state)
    }

    fn location(&mut self, d: &Dimension, z: i32, aa: i32, ab: i32) -> (i32, i32, i32) {
        let ac = self.index(z, aa, ab);
        match self.loc[ac] {
            Some(v) => v,
            None => {
                let mut rs = d.aquifer_rand.at(z, aa, ab);
                let v = (z * 16 + rs.next_int_bound(10), aa * 12 + rs.next_int_bound(9), ab * 16 + rs.next_int_bound(10));
                self.loc[ac] = Some(v);
                v
            }
        }
    }

    fn status(&mut self, d: &Dimension, ctx: &mut Ctx, pos: (i32, i32, i32)) -> (i32, u16) {
        let idx = self.index(gx(pos.0), gy(pos.1), gx(pos.2));
        if let Some(v) = self.status[idx] {
            return v;
        }
        let v = self.compute_fluid(d, ctx, pos.0, pos.1, pos.2);
        self.status[idx] = Some(v);
        v
    }

    fn compute_fluid(&mut self, d: &Dimension, ctx: &mut Ctx, i: i32, j: i32, k: i32) -> (i32, u16) {
        let fs = global(d, j);
        let mut l = i32::MAX;
        let m = j + 12;
        let n = j - 12;
        let mut bl = false;
        for &(ox, oz) in OFFSETS.iter() {
            let o = i + ox * 16;
            let p = k + oz * 16;
            let qv = d.prelim_surface(ctx, &mut self.prelim, o, p);
            let r = qv + 8;
            let center = ox == 0 && oz == 0;
            if center && n > r {
                return fs;
            }
            let above = m > r;
            if above || center {
                let fs2 = global(d, r);
                if at(fs2, r) != AIR {
                    if center {
                        bl = true;
                    }
                    if above {
                        return fs2;
                    }
                }
            }
            l = l.min(qv);
        }
        let s = self.surface_level(d, ctx, i, j, k, fs, l, bl);
        (s, self.fluid_type(d, ctx, i, j, k, fs, s))
    }

    #[allow(clippy::too_many_arguments)]
    fn surface_level(&mut self, d: &Dimension, ctx: &mut Ctx, i: i32, j: i32, k: i32, fs: (i32, u16), l: i32, bl: bool) -> i32 {
        let saved = ctx.cell.take();
        let r = d.roots;
        let deep_dark = ctx.eval(r.erosion, i, j, k) < -0.225f32 as f64 && ctx.eval(r.depth, i, j, k) > 0.9f32 as f64;
        let (dd, e) = if deep_dark {
            (-1.0, -1.0)
        } else {
            let m = l + 8 - j;
            let f = if bl { super::noise::clamped_map(m as f64, 0.0, 64.0, 1.0, 0.0) } else { 0.0 };
            let g = ctx.eval(r.flood, i, j, k).clamp(-1.0, 1.0);
            let h = super::noise::map(f, 1.0, 0.0, -0.3, 0.8);
            let n = super::noise::map(f, 1.0, 0.0, -0.8, 0.4);
            (g - n, g - h)
        };
        let res = if e > 0.0 {
            fs.0
        } else if dd > 0.0 {
            let o = i.div_euclid(16);
            let p = j.div_euclid(40);
            let qz = k.div_euclid(16);
            let rr = p * 40 + 20;
            let v = ctx.eval(r.spread, o, p, qz) * 10.0;
            let s = (v / 3.0).floor() as i32 * 3;
            l.min(rr + s)
        } else {
            WAY_BELOW
        };
        ctx.cell = saved;
        res
    }

    #[allow(clippy::too_many_arguments)]
    fn fluid_type(&mut self, d: &Dimension, ctx: &mut Ctx, i: i32, j: i32, k: i32, fs: (i32, u16), l: i32) -> u16 {
        let mut b = fs.1;
        if l <= -10 && l != WAY_BELOW && fs.1 != LAVA {
            let saved = ctx.cell.take();
            let v = ctx.eval(d.roots.lava, i.div_euclid(64), j.div_euclid(40), k.div_euclid(64));
            ctx.cell = saved;
            if v.abs() > 0.3 {
                b = LAVA;
            }
        }
        b
    }
}

fn global(d: &Dimension, y: i32) -> (i32, u16) {
    if y < (-54).min(d.sea_level) { (-54, LAVA) } else { (d.sea_level, d.default_fluid) }
}

#[inline]
fn at(fs: (i32, u16), y: i32) -> u16 {
    if y < fs.0 { fs.1 } else { AIR }
}

fn similarity(i: i32, j: i32) -> f64 {
    1.0 - (j - i).abs() as f64 / 25.0
}

#[allow(clippy::too_many_arguments)]
fn pressure(d: &Dimension, ctx: &mut Ctx, barrier: &mut f64, x: i32, y: i32, z: i32, a: (i32, u16), b: (i32, u16)) -> f64 {
    let bs = at(a, y);
    let bs2 = at(b, y);
    let water = d.default_fluid;
    if (bs == LAVA && bs2 == water) || (bs == water && bs2 == LAVA) {
        return 2.0;
    }
    let j = (a.0 - b.0).abs();
    if j == 0 {
        return 0.0;
    }
    let dd = 0.5 * (a.0 + b.0) as f64;
    let e = y as f64 + 0.5 - dd;
    let f = j as f64 / 2.0;
    let o = f - e.abs();
    let qv = if e > 0.0 {
        let p = o;
        if p > 0.0 { p / 1.5 } else { p / 2.5 }
    } else {
        let p = 3.0 + o;
        if p > 0.0 { p / 3.0 } else { p / 10.0 }
    };
    let r = if (-2.0..=2.0).contains(&qv) {
        if barrier.is_nan() {
            let saved = ctx.cell;
            ctx.cell = saved;
            *barrier = ctx.eval(d.roots.barrier, x, y, z);
        }
        *barrier
    } else {
        0.0
    };
    2.0 * (r + qv)
}

#[allow(dead_code)]
fn _unused() -> (u16, u16) {
    (STONE, WATER)
}

#[cfg(test)]
mod fiddle_tests {
    use super::*;
    /// 控えを通しても、角の揺らしは毎回計算したものと同じ（置き場所がぶつかっても）
    #[test]
    fn cached_fiddle_is_exact() {
        let mut tab = vec![(false, 0i64, [0i32; 3], [0.0f64; 3]); FIDDLE_SLOTS];
        let mut s = 0x1234_5678_9abc_def1u64;
        let mut rnd = || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            s
        };
        for n in 0..200_000 {
            let seed = [7i64, -99, 0x5DEECE66D][n % 3];
            let (x, y, z) = ((rnd() % 64) as i32 - 32, (rnd() % 100) as i32 - 20, (rnd() % 64) as i32 - 32);
            assert_eq!(fiddle_cached(&mut tab, seed, x, y, z), fiddle_of(seed, x, y, z));
        }
    }
}
