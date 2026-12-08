//! 密度関数（Java 版の data/minecraft/worldgen/density_function と noise_settings の noise_router）を木にして計算する。
//!
//! チャンクの中では Java の NoiseChunk と同じ扱いにする:
//! - flat_cache: チャンクの 5×5 のクォート位置（4 ブロックごと・y=0）の値。外は、その場で計算。
//! - interpolated: セル（横 4・縦 8）の角 8 つの値から 3 次元の線形補間（ブロックを埋めるときだけ）。
//! - cache_2d / cache_once / cache_all_in_cell: 値は変えない（計算を省くだけ）。

use super::noise::{clamped_map, Blended, Normal};
use super::rand::Positional;
use serde_json::Value;
use std::collections::HashMap;

pub type Id = u32;

#[derive(Clone, Debug)]
pub enum Node {
    Const(f64),
    Add(Id, Id),
    Mul(Id, Id),
    Min(Id, Id),
    Max(Id, Id),
    Abs(Id),
    Square(Id),
    Cube(Id),
    HalfNeg(Id),
    QuarterNeg(Id),
    Squeeze(Id),
    Invert(Id),
    Clamp(Id, f64, f64),
    YGrad { from_y: f64, to_y: f64, from_v: f64, to_v: f64 },
    Noise { noise: u32, xz: f64, y: f64 },
    Shifted { noise: u32, xz: f64, y: f64, sx: Id, sy: Id, sz: Id },
    ShiftA(u32),
    ShiftB(u32),
    Shift(u32),
    Range { input: Id, min: f64, max: f64, yes: Id, no: Id },
    Weird { input: Id, noise: u32, kind2: bool },
    Spline(u32),
    Blended,
    Interpolated(Id, u32),
    FlatCache(Id, u32),
    Cache2d(Id, u32),
    CacheOnce(Id, u32),
    TopSurface { density: Id, upper: Id, lower: i32, cell: i32 },
    EndIslands,
}

#[derive(Clone, Debug)]
pub enum SVal {
    C(f32),
    S(Box<Spline>),
}

#[derive(Clone, Debug)]
pub struct Spline {
    pub coord: Id,
    pub locs: Vec<f32>,
    pub vals: Vec<SVal>,
    pub ders: Vec<f32>,
}

/// 密度関数の木と、使うノイズ。
pub struct Graph {
    pub nodes: Vec<Node>,
    pub noises: Vec<Normal>,
    noise_names: Vec<String>,
    pub splines: Vec<Spline>,
    pub blended: Option<Blended>,
    named: HashMap<String, Id>,
    pub n_interp: u32,
    pub n_flat: u32,
    pub n_c2d: u32,
    pub n_once: u32,
    pub end_islands: Option<super::end::EndIslands>,
    /// セルの幅と高さ（noise の size_horizontal*4・size_vertical*4。地上とネザーは 4×8、エンドは 8×4）
    pub cell_w: i32,
    pub cell_h: i32,
    /// 各ノードの取りうる値の範囲（場所によらない。Java の minValue/maxValue と同じ使い方で計算を省く）
    pub sb: Vec<(f64, f64)>,
}

pub struct Source<'a> {
    pub dfs: &'a serde_json::Map<String, Value>,
    pub noise_params: &'a serde_json::Map<String, Value>,
    pub random: Positional,
    pub seed: i64,
    /// legacy_random_source（ネザー・エンド）
    pub legacy: bool,
}

impl Graph {
    pub fn new() -> Self {
        Graph { nodes: vec![], noises: vec![], noise_names: vec![], splines: vec![], blended: None, named: HashMap::new(), n_interp: 0, n_flat: 0, n_c2d: 0, n_once: 0, end_islands: None, cell_w: 4, cell_h: 8, sb: vec![] }
    }

    fn push(&mut self, n: Node) -> Id {
        self.nodes.push(n);
        (self.nodes.len() - 1) as Id
    }

    pub fn noise_id(&mut self, src: &Source, name: &str) -> u32 {
        let name = if name.contains(':') { name.to_string() } else { format!("minecraft:{name}") };
        if let Some(i) = self.noise_names.iter().position(|n| *n == name) {
            return i as u32;
        }
        let p = src.noise_params.get(&name).unwrap_or_else(|| panic!("ノイズ {name} が無い"));
        let first = p["firstOctave"].as_i64().unwrap() as i32;
        let amps: Vec<f64> = p["amplitudes"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
        // legacy_random_source のとき（RandomState）: 気温・植生は LegacyRandomSource(種+0/+1) の古い作り方（-7, [1, 1]）、ずらしは 0
        let n = match (src.legacy, name.as_str()) {
            (true, "minecraft:temperature") => Normal::create_legacy_nether(&mut super::rand::Legacy::new(src.seed), -7, &[1.0, 1.0]),
            (true, "minecraft:vegetation") => Normal::create_legacy_nether(&mut super::rand::Legacy::new(src.seed.wrapping_add(1)), -7, &[1.0, 1.0]),
            // Noises.SHIFT は "minecraft:offset"（shift_x・shift_z が使う）。legacy では振幅 0（ずらさない）
            (true, "minecraft:offset") => Normal::create(&mut src.random.from_hash(&name), 0, &[0.0]),
            _ => Normal::create(&mut src.random.from_hash(&name), first, &amps),
        };
        self.noises.push(n);
        self.noise_names.push(name);
        (self.noises.len() - 1) as u32
    }

    pub fn parse(&mut self, src: &Source, v: &Value) -> Id {
        match v {
            Value::Number(n) => self.push(Node::Const(n.as_f64().unwrap())),
            Value::String(s) => {
                if let Some(&id) = self.named.get(s) {
                    return id;
                }
                let def = src.dfs.get(s).unwrap_or_else(|| panic!("密度関数 {s} が無い"));
                let id = self.parse(src, def);
                self.named.insert(s.clone(), id);
                id
            }
            Value::Object(o) => {
                let t = o.get("type").and_then(|t| t.as_str()).unwrap_or("").trim_start_matches("minecraft:");
                let f = |k: &str| o.get(k).and_then(|x| x.as_f64()).unwrap_or(0.0);
                macro_rules! a {
                    ($k:expr) => {
                        self.parse(src, &o[$k])
                    };
                }
                let node = match t {
                    "constant" => Node::Const(f("argument")),
                    "add" => Node::Add(a!("argument1"), a!("argument2")),
                    "mul" => Node::Mul(a!("argument1"), a!("argument2")),
                    "min" => Node::Min(a!("argument1"), a!("argument2")),
                    "max" => Node::Max(a!("argument1"), a!("argument2")),
                    "abs" => Node::Abs(a!("argument")),
                    "square" => Node::Square(a!("argument")),
                    "cube" => Node::Cube(a!("argument")),
                    "half_negative" => Node::HalfNeg(a!("argument")),
                    "quarter_negative" => Node::QuarterNeg(a!("argument")),
                    "squeeze" => Node::Squeeze(a!("argument")),
                    "invert" => Node::Invert(a!("argument")),
                    "clamp" => Node::Clamp(a!("input"), f("min"), f("max")),
                    "y_clamped_gradient" => Node::YGrad { from_y: f("from_y"), to_y: f("to_y"), from_v: f("from_value"), to_v: f("to_value") },
                    "noise" => Node::Noise { noise: self.noise_id(src, o["noise"].as_str().unwrap()), xz: f("xz_scale"), y: f("y_scale") },
                    "shifted_noise" => {
                        let noise = self.noise_id(src, o["noise"].as_str().unwrap());
                        Node::Shifted { noise, xz: f("xz_scale"), y: f("y_scale"), sx: a!("shift_x"), sy: a!("shift_y"), sz: a!("shift_z") }
                    }
                    "shift_a" => Node::ShiftA(self.noise_id(src, o["argument"].as_str().unwrap())),
                    "shift_b" => Node::ShiftB(self.noise_id(src, o["argument"].as_str().unwrap())),
                    "shift" => Node::Shift(self.noise_id(src, o["argument"].as_str().unwrap())),
                    "range_choice" => Node::Range { input: a!("input"), min: f("min_inclusive"), max: f("max_exclusive"), yes: a!("when_in_range"), no: a!("when_out_of_range") },
                    "weird_scaled_sampler" => Node::Weird {
                        input: a!("input"),
                        noise: self.noise_id(src, o["noise"].as_str().unwrap()),
                        kind2: o["rarity_value_mapper"].as_str() == Some("type_2"),
                    },
                    "spline" => {
                        let s = self.parse_spline(src, &o["spline"]);
                        self.splines.push(s);
                        Node::Spline((self.splines.len() - 1) as u32)
                    }
                    "old_blended_noise" => {
                        if self.blended.is_none() {
                            // legacy_random_source なら LegacyRandomSource(種)、それ以外は名前から
                            let b = if src.legacy {
                                Blended::new(&mut super::rand::Legacy::new(src.seed), f("xz_scale"), f("y_scale"), f("xz_factor"), f("y_factor"), f("smear_scale_multiplier"))
                            } else {
                                Blended::new(&mut src.random.from_hash("minecraft:terrain"), f("xz_scale"), f("y_scale"), f("xz_factor"), f("y_factor"), f("smear_scale_multiplier"))
                            };
                            self.blended = Some(b);
                        }
                        Node::Blended
                    }
                    "interpolated" => {
                        let i = a!("argument");
                        self.n_interp += 1;
                        Node::Interpolated(i, self.n_interp - 1)
                    }
                    "flat_cache" => {
                        let i = a!("argument");
                        self.n_flat += 1;
                        Node::FlatCache(i, self.n_flat - 1)
                    }
                    "cache_2d" => {
                        let i = a!("argument");
                        self.n_c2d += 1;
                        Node::Cache2d(i, self.n_c2d - 1)
                    }
                    "cache_once" | "cache_all_in_cell" => {
                        let i = a!("argument");
                        self.n_once += 1;
                        Node::CacheOnce(i, self.n_once - 1)
                    }
                    "blend_alpha" => Node::Const(1.0),
                    "blend_offset" | "beardifier" => Node::Const(0.0),
                    "blend_density" => return a!("argument"),
                    "find_top_surface" => Node::TopSurface { density: a!("density"), upper: a!("upper_bound"), lower: o["lower_bound"].as_i64().unwrap() as i32, cell: o["cell_height"].as_i64().unwrap() as i32 },
                    "end_islands" => {
                        if self.end_islands.is_none() {
                            self.end_islands = Some(super::end::EndIslands::new(src.seed));
                        }
                        Node::EndIslands
                    }
                    other => panic!("密度関数の種類 {other} を知らない"),
                };
                self.push(node)
            }
            _ => panic!("密度関数を読めない: {v}"),
        }
    }

    /// 全部のノードの範囲を求める（parse のあと 1 回）
    pub fn compute_bounds(&mut self) {
        const ALL: (f64, f64) = (f64::NEG_INFINITY, f64::INFINITY);
        let mut sb = vec![ALL; self.nodes.len()];
        // 子は親より前に作られている（parse は子から push する）ので、前から順に求められる
        for i in 0..self.nodes.len() {
            let b = |k: &Id| sb[*k as usize];
            let v = match &self.nodes[i] {
                Node::Const(c) => (*c, *c),
                Node::Add(a, c) => (b(a).0 + b(c).0, b(a).1 + b(c).1),
                Node::Mul(a, c) => {
                    let (x, y) = (b(a), b(c));
                    if x.0.is_finite() && x.1.is_finite() && y.0.is_finite() && y.1.is_finite() {
                        let p = [x.0 * y.0, x.0 * y.1, x.1 * y.0, x.1 * y.1];
                        (p.iter().cloned().fold(f64::INFINITY, f64::min), p.iter().cloned().fold(f64::NEG_INFINITY, f64::max))
                    } else {
                        ALL
                    }
                }
                Node::Min(a, c) => (b(a).0.min(b(c).0), b(a).1.min(b(c).1)),
                Node::Max(a, c) => (b(a).0.max(b(c).0), b(a).1.max(b(c).1)),
                Node::Abs(a) => {
                    let x = b(a);
                    (if x.0 >= 0.0 { x.0 } else if x.1 <= 0.0 { -x.1 } else { 0.0 }, x.0.abs().max(x.1.abs()))
                }
                Node::Square(a) => {
                    let x = b(a);
                    let m = x.0.abs().max(x.1.abs());
                    (if x.0 >= 0.0 { x.0 * x.0 } else if x.1 <= 0.0 { x.1 * x.1 } else { 0.0 }, m * m)
                }
                Node::Cube(a) => {
                    let x = b(a);
                    (x.0 * x.0 * x.0, x.1 * x.1 * x.1)
                }
                Node::HalfNeg(a) => {
                    let x = b(a);
                    let f = |d: f64| if d > 0.0 { d } else { d * 0.5 };
                    (f(x.0), f(x.1))
                }
                Node::QuarterNeg(a) => {
                    let x = b(a);
                    let f = |d: f64| if d > 0.0 { d } else { d * 0.25 };
                    (f(x.0), f(x.1))
                }
                Node::Squeeze(a) => {
                    let x = b(a);
                    let f = |d: f64| {
                        let e = d.clamp(-1.0, 1.0);
                        e / 2.0 - e * e * e / 24.0
                    };
                    (f(x.0), f(x.1))
                }
                Node::Clamp(a, lo, hi) => (b(a).0.clamp(*lo, *hi), b(a).1.clamp(*lo, *hi)),
                Node::YGrad { from_v, to_v, .. } => (from_v.min(*to_v), from_v.max(*to_v)),
                Node::Noise { noise, .. } | Node::Shifted { noise, .. } => {
                    let m = self.noises[*noise as usize].max_value();
                    (-m, m)
                }
                Node::ShiftA(n) | Node::ShiftB(n) | Node::Shift(n) => {
                    let m = self.noises[*n as usize].max_value() * 4.0;
                    (-m, m)
                }
                Node::Range { yes, no, .. } => (b(yes).0.min(b(no).0), b(yes).1.max(b(no).1)),
                Node::Weird { noise, kind2, .. } => {
                    let m = self.noises[*noise as usize].max_value() * if *kind2 { 3.0 } else { 2.0 };
                    (0.0, m)
                }
                Node::Interpolated(a, _) | Node::FlatCache(a, _) | Node::Cache2d(a, _) | Node::CacheOnce(a, _) => b(a),
                Node::Invert(_) | Node::Spline(_) | Node::Blended | Node::TopSurface { .. } | Node::EndIslands => ALL,
            };
            sb[i] = (v.0 - 1e-9 * v.0.abs(), v.1 + 1e-9 * v.1.abs());
        }
        self.sb = sb;
    }

    fn parse_spline(&mut self, src: &Source, v: &Value) -> Spline {
        let coord = self.parse(src, &v["coordinate"]);
        let mut s = Spline { coord, locs: vec![], vals: vec![], ders: vec![] };
        for p in v["points"].as_array().unwrap() {
            s.locs.push(p["location"].as_f64().unwrap() as f32);
            s.ders.push(p["derivative"].as_f64().unwrap() as f32);
            let val = &p["value"];
            s.vals.push(if val.is_number() { SVal::C(val.as_f64().unwrap() as f32) } else { SVal::S(Box::new(self.parse_spline(src, val))) });
        }
        s
    }
}

impl Default for Graph {
    fn default() -> Self {
        Self::new()
    }
}

/// 角を埋めるのにかかった時間（マイクロ秒、試験用）
pub static FILL_US: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// チャンク 1 つの計算の場（NoiseChunk にあたる）。
pub struct Ctx<'g> {
    pub g: &'g Graph,
    /// チャンクの最小のブロック座標
    pub x0: i32,
    pub z0: i32,
    pub min_y: i32,
    pub cells_y: usize,
    /// flat_cache の 5×5（無ければまだ）
    flat: Vec<Option<Box<[f64; 25]>>>,
    /// interpolated の角（5×(cells_y+1)×5）
    interp: Vec<Option<Vec<f64>>>,
    c2d: Vec<(i32, i32, f64)>,
    once: Vec<(i32, i32, i32, f64)>,
    /// ブロックを埋めている最中のセルと端数（無ければ補間しない）
    pub cell: Option<CellPos>,
    pub filling_corner: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct CellPos {
    pub cx: usize,
    pub cy: usize,
    pub cz: usize,
    pub fx: f64,
    pub fy: f64,
    pub fz: f64,
}

impl<'g> Ctx<'g> {
    pub fn new(g: &'g Graph, x0: i32, z0: i32, min_y: i32, height: i32) -> Self {
        Ctx {
            g,
            x0,
            z0,
            min_y,
            cells_y: (height / g.cell_h) as usize,
            flat: vec![None; g.n_flat as usize],
            interp: vec![None; g.n_interp as usize],
            c2d: vec![(i32::MIN, i32::MIN, 0.0); g.n_c2d as usize],
            once: vec![(i32::MIN, i32::MIN, i32::MIN, 0.0); g.n_once as usize],
            cell: None,
            filling_corner: false,
        }
    }

    pub fn eval(&mut self, id: Id, x: i32, y: i32, z: i32) -> f64 {
        let g = self.g;
        match &g.nodes[id as usize] {
            Node::Const(c) => *c,
            Node::Add(a, b) => self.eval(*a, x, y, z) + self.eval(*b, x, y, z),
            Node::Mul(a, b) => {
                let d = self.eval(*a, x, y, z);
                if d == 0.0 { 0.0 } else { d * self.eval(*b, x, y, z) }
            }
            Node::Min(a, b) => {
                let d = self.eval(*a, x, y, z);
                if d < g.sb[*b as usize].0 { d } else { d.min(self.eval(*b, x, y, z)) }
            }
            Node::Max(a, b) => {
                let d = self.eval(*a, x, y, z);
                if d > g.sb[*b as usize].1 { d } else { d.max(self.eval(*b, x, y, z)) }
            }
            Node::Abs(a) => self.eval(*a, x, y, z).abs(),
            Node::Square(a) => {
                let d = self.eval(*a, x, y, z);
                d * d
            }
            Node::Cube(a) => {
                let d = self.eval(*a, x, y, z);
                d * d * d
            }
            Node::HalfNeg(a) => {
                let d = self.eval(*a, x, y, z);
                if d > 0.0 { d } else { d * 0.5 }
            }
            Node::QuarterNeg(a) => {
                let d = self.eval(*a, x, y, z);
                if d > 0.0 { d } else { d * 0.25 }
            }
            Node::Squeeze(a) => {
                let e = self.eval(*a, x, y, z).clamp(-1.0, 1.0);
                e / 2.0 - e * e * e / 24.0
            }
            Node::Invert(a) => 1.0 / self.eval(*a, x, y, z),
            Node::Clamp(a, lo, hi) => self.eval(*a, x, y, z).clamp(*lo, *hi),
            Node::YGrad { from_y, to_y, from_v, to_v } => clamped_map(y as f64, *from_y, *to_y, *from_v, *to_v),
            Node::Noise { noise, xz, y: ys } => g.noises[*noise as usize].get(x as f64 * xz, y as f64 * ys, z as f64 * xz),
            Node::Shifted { noise, xz, y: ys, sx, sy, sz } => {
                let d = x as f64 * xz + self.eval(*sx, x, y, z);
                let e = y as f64 * ys + self.eval(*sy, x, y, z);
                let f = z as f64 * xz + self.eval(*sz, x, y, z);
                g.noises[*noise as usize].get(d, e, f)
            }
            Node::ShiftA(n) => g.noises[*n as usize].get(x as f64 * 0.25, 0.0, z as f64 * 0.25) * 4.0,
            Node::ShiftB(n) => g.noises[*n as usize].get(z as f64 * 0.25, x as f64 * 0.25, 0.0) * 4.0,
            Node::Shift(n) => g.noises[*n as usize].get(x as f64 * 0.25, y as f64 * 0.25, z as f64 * 0.25) * 4.0,
            Node::Range { input, min, max, yes, no } => {
                let d = self.eval(*input, x, y, z);
                if d >= *min && d < *max { self.eval(*yes, x, y, z) } else { self.eval(*no, x, y, z) }
            }
            Node::Weird { input, noise, kind2 } => {
                let v = self.eval(*input, x, y, z);
                let d = if *kind2 {
                    if v < -0.75 {
                        0.5
                    } else if v < -0.5 {
                        0.75
                    } else if v < 0.5 {
                        1.0
                    } else if v < 0.75 {
                        2.0
                    } else {
                        3.0
                    }
                } else if v < -0.5 {
                    0.75
                } else if v < 0.0 {
                    1.0
                } else if v < 0.5 {
                    1.5
                } else {
                    2.0
                };
                d * g.noises[*noise as usize].get(x as f64 / d, y as f64 / d, z as f64 / d).abs()
            }
            Node::Spline(s) => self.spline(&g.splines[*s as usize], x, y, z) as f64,
            Node::Blended => g.blended.as_ref().unwrap().get(x, y, z),
            Node::Interpolated(inner, slot) => {
                if self.filling_corner {
                    return self.eval(*inner, x, y, z);
                }
                let Some(c) = self.cell else { return self.eval(*inner, x, y, z) };
                if self.interp[*slot as usize].is_none() {
                    self.fill_interp(*inner, *slot);
                }
                let v = self.interp[*slot as usize].as_ref().unwrap();
                let ny = self.cells_y + 1;
                let nz = (16 / g.cell_w) as usize + 1;
                let at = |i: usize, j: usize, k: usize| v[(i * ny + j) * nz + k];
                let (i, j, k) = (c.cx, c.cy, c.cz);
                let l = |t: f64, a: f64, b: f64| a + t * (b - a);
                let n00 = l(c.fy, at(i, j, k), at(i, j + 1, k));
                let n10 = l(c.fy, at(i + 1, j, k), at(i + 1, j + 1, k));
                let n01 = l(c.fy, at(i, j, k + 1), at(i, j + 1, k + 1));
                let n11 = l(c.fy, at(i + 1, j, k + 1), at(i + 1, j + 1, k + 1));
                let v0 = l(c.fx, n00, n10);
                let v1 = l(c.fx, n01, n11);
                l(c.fz, v0, v1)
            }
            Node::FlatCache(inner, slot) => {
                let (qx, qz) = ((x >> 2) - (self.x0 >> 2), (z >> 2) - (self.z0 >> 2));
                if !(0..=4).contains(&qx) || !(0..=4).contains(&qz) {
                    return self.eval(*inner, x, y, z);
                }
                if self.flat[*slot as usize].is_none() {
                    let mut arr = Box::new([0f64; 25]);
                    for i in 0..5 {
                        for j in 0..5 {
                            arr[i * 5 + j] = self.eval(*inner, self.x0 + (i as i32) * 4, 0, self.z0 + (j as i32) * 4);
                        }
                    }
                    self.flat[*slot as usize] = Some(arr);
                }
                self.flat[*slot as usize].as_ref().unwrap()[(qx * 5 + qz) as usize]
            }
            Node::Cache2d(inner, slot) => {
                let c = self.c2d[*slot as usize];
                if c.0 == x && c.1 == z {
                    return c.2;
                }
                let v = self.eval(*inner, x, y, z);
                self.c2d[*slot as usize] = (x, z, v);
                v
            }
            Node::CacheOnce(inner, slot) => {
                let c = self.once[*slot as usize];
                if c.0 == x && c.1 == y && c.2 == z {
                    return c.3;
                }
                let v = self.eval(*inner, x, y, z);
                self.once[*slot as usize] = (x, y, z, v);
                v
            }
            Node::TopSurface { density, upper, lower, cell } => {
                let up = self.eval(*upper, x, y, z);
                let top = (up / *cell as f64).floor() as i32 * cell;
                if top <= *lower {
                    return *lower as f64;
                }
                let mut yy = top;
                while yy >= *lower {
                    if self.eval(*density, x, yy, z) > 0.0 {
                        return yy as f64;
                    }
                    yy -= cell;
                }
                *lower as f64
            }
            Node::EndIslands => g.end_islands.as_ref().unwrap().get(x / 8, z / 8),
        }
    }

    /// 今のセル（self.cell）の中で取りうる値の範囲（下限, 上限）。分からない所は無限。
    /// 補間した値は角の値の間にあることを使う（セルごとに、全部が岩・全部が空の所を 1 つずつ計算せずに済ませる）。
    pub fn bounds(&mut self, id: Id, y_lo: i32, y_hi: i32) -> (f64, f64) {
        const ALL: (f64, f64) = (f64::NEG_INFINITY, f64::INFINITY);
        let g = self.g;
        match &g.nodes[id as usize] {
            Node::Const(c) => (*c, *c),
            Node::Add(a, b) => {
                let (a, b) = (self.bounds(*a, y_lo, y_hi), self.bounds(*b, y_lo, y_hi));
                (a.0 + b.0, a.1 + b.1)
            }
            Node::Mul(a, b) => {
                let (a, b) = (self.bounds(*a, y_lo, y_hi), self.bounds(*b, y_lo, y_hi));
                if !(a.0.is_finite() && a.1.is_finite() && b.0.is_finite() && b.1.is_finite()) {
                    return ALL;
                }
                let c = [a.0 * b.0, a.0 * b.1, a.1 * b.0, a.1 * b.1];
                (c.iter().cloned().fold(f64::INFINITY, f64::min), c.iter().cloned().fold(f64::NEG_INFINITY, f64::max))
            }
            Node::Min(a, b) => {
                let (a, b) = (self.bounds(*a, y_lo, y_hi), self.bounds(*b, y_lo, y_hi));
                (a.0.min(b.0), a.1.min(b.1))
            }
            Node::Max(a, b) => {
                let (a, b) = (self.bounds(*a, y_lo, y_hi), self.bounds(*b, y_lo, y_hi));
                (a.0.max(b.0), a.1.max(b.1))
            }
            Node::Abs(a) => {
                let a = self.bounds(*a, y_lo, y_hi);
                if a.0 >= 0.0 {
                    a
                } else if a.1 <= 0.0 {
                    (-a.1, -a.0)
                } else {
                    (0.0, (-a.0).max(a.1))
                }
            }
            Node::Square(a) => {
                let a = self.bounds(*a, y_lo, y_hi);
                if a.0 >= 0.0 {
                    (a.0 * a.0, a.1 * a.1)
                } else if a.1 <= 0.0 {
                    (a.1 * a.1, a.0 * a.0)
                } else {
                    (0.0, (a.0 * a.0).max(a.1 * a.1))
                }
            }
            Node::Cube(a) => {
                let a = self.bounds(*a, y_lo, y_hi);
                (a.0 * a.0 * a.0, a.1 * a.1 * a.1)
            }
            Node::HalfNeg(a) => {
                let a = self.bounds(*a, y_lo, y_hi);
                let f = |d: f64| if d > 0.0 { d } else { d * 0.5 };
                (f(a.0), f(a.1))
            }
            Node::QuarterNeg(a) => {
                let a = self.bounds(*a, y_lo, y_hi);
                let f = |d: f64| if d > 0.0 { d } else { d * 0.25 };
                (f(a.0), f(a.1))
            }
            Node::Squeeze(a) => {
                let a = self.bounds(*a, y_lo, y_hi);
                let f = |d: f64| {
                    let e = d.clamp(-1.0, 1.0);
                    e / 2.0 - e * e * e / 24.0
                };
                (f(a.0), f(a.1))
            }
            Node::Clamp(a, lo, hi) => {
                let a = self.bounds(*a, y_lo, y_hi);
                (a.0.clamp(*lo, *hi), a.1.clamp(*lo, *hi))
            }
            Node::YGrad { from_y, to_y, from_v, to_v } => {
                let a = clamped_map(y_lo as f64, *from_y, *to_y, *from_v, *to_v);
                let b = clamped_map(y_hi as f64, *from_y, *to_y, *from_v, *to_v);
                (a.min(b), a.max(b))
            }
            Node::Range { input, min, max, yes, no } => {
                let i = self.bounds(*input, y_lo, y_hi);
                if i.0 >= *min && i.1 < *max {
                    self.bounds(*yes, y_lo, y_hi)
                } else if i.1 < *min || i.0 >= *max {
                    self.bounds(*no, y_lo, y_hi)
                } else {
                    let (a, b) = (self.bounds(*yes, y_lo, y_hi), self.bounds(*no, y_lo, y_hi));
                    (a.0.min(b.0), a.1.max(b.1))
                }
            }
            Node::Interpolated(inner, slot) => {
                let Some(c) = self.cell else { return ALL };
                if self.interp[*slot as usize].is_none() {
                    self.fill_interp(*inner, *slot);
                }
                let v = self.interp[*slot as usize].as_ref().unwrap();
                let ny = self.cells_y + 1;
                let nz = (16 / self.g.cell_w) as usize + 1;
                let mut lo = f64::INFINITY;
                let mut hi = f64::NEG_INFINITY;
                for i in 0..2 {
                    for j in 0..2 {
                        for k in 0..2 {
                            let x = v[((c.cx + i) * ny + c.cy + j) * nz + c.cz + k];
                            lo = lo.min(x);
                            hi = hi.max(x);
                        }
                    }
                }
                // 補間の丸めの分だけ広げる
                let m = (hi.abs().max(lo.abs())) * 1e-12 + 1e-12;
                (lo - m, hi + m)
            }
            _ => g.sb.get(id as usize).copied().unwrap_or(ALL),
        }
    }

    fn spline(&mut self, s: &Spline, x: i32, y: i32, z: i32) -> f32 {
        let f = self.eval(s.coord, x, y, z) as f32;
        // locations のうち f < loc となる最初の番号 - 1
        let n = s.locs.len();
        let mut lo = 0usize;
        let mut hi = n;
        while lo < hi {
            let mid = (lo + hi) / 2;
            if f < s.locs[mid] {
                hi = mid;
            } else {
                lo = mid + 1;
            }
        }
        let i = lo as isize - 1;
        let j = n - 1;
        let val = |c: &mut Self, k: usize| -> f32 {
            match &s.vals[k] {
                SVal::C(v) => *v,
                SVal::S(sp) => c.spline(sp, x, y, z),
            }
        };
        if i < 0 {
            let v = val(self, 0);
            let d = s.ders[0];
            return if d == 0.0 { v } else { v + d * (f - s.locs[0]) };
        }
        let i = i as usize;
        if i == j {
            let v = val(self, j);
            let d = s.ders[j];
            return if d == 0.0 { v } else { v + d * (f - s.locs[j]) };
        }
        let g = s.locs[i];
        let h = s.locs[i + 1];
        let k = (f - g) / (h - g);
        let l = val(self, i);
        let m = val(self, i + 1);
        let n_ = s.ders[i];
        let o = s.ders[i + 1];
        let p = n_ * (h - g) - (m - l);
        let q = -o * (h - g) + (m - l);
        (l + k * (m - l)) + k * (1.0 - k) * (p + k * (q - p))
    }

    fn fill_interp(&mut self, inner: Id, slot: u32) {
        let t = std::time::Instant::now();
        let ny = self.cells_y + 1;
        let (cw, ch) = (self.g.cell_w, self.g.cell_h);
        let n = (16 / cw) as usize + 1;
        let mut v = vec![0f64; n * ny * n];
        let saved = self.filling_corner;
        self.filling_corner = true;
        for i in 0..n {
            for k in 0..n {
                for j in 0..ny {
                    let x = self.x0 + i as i32 * cw;
                    let z = self.z0 + k as i32 * cw;
                    let y = self.min_y + j as i32 * ch;
                    v[(i * ny + j) * n + k] = self.eval(inner, x, y, z);
                }
            }
        }
        self.filling_corner = saved;
        self.interp[slot as usize] = Some(v);
        if !saved {
            FILL_US.fetch_add(t.elapsed().as_micros() as u64, std::sync::atomic::Ordering::Relaxed);
        }
    }
}
