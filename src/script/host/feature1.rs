//! Dimension.placeFeature・placeFeatureRule（受け持ち 1）。統合版のデータで書く地物（features/*.json・feature_rules/*.json）を、
//! 動いているワールドへ置く。読むのはアドオンの行動パック（後のものが勝つ）と、バニラの bp（data/vanilla/<版>/bp）。
//!
//! - 置けるもの: single_block・ore・scatter・aggregate・sequence・weighted_random・snap_to_surface・search・conditional_list・
//!   growing_plant・structure_template・tree（幹と葉の形は近いもの。枝・根・飾りは置かない）。
//! - 置けないもの（geode・vegetation_patch・cave_carver・fossil・legacy:* など）は false を返し、missing に数える。
//! - 座標: scatter などの x・y・z は入力の位置からのずれ（variable.worldx/y/z はそれまでに決まった軸の位置）。
//!   feature rule はそのチャンクの角（y は 0）から。conditions の minecraft:biome_filter（has_biome_tag・is_biome、any_of・all_of・
//!   none_of・並び）は置く位置のバイオーム（data/vanilla/…/biomes.json のタグ）で確かめ、合わなければ置かない（false）。
//! - 書くのは最後に 1 回（覚えておいて、まとめて set_block → send_changes）。1 回の呼び出しで 65536 ブロックまで・入れ子 16 段まで。

use super::*;
use crate::game::bp::molang::{self, Env, Q, Scope, V};
use crate::game::cmd_blocks::send_changes;
use serde_json::{json, Value as J};
use std::collections::HashMap;
use std::sync::OnceLock;

/// 名前 → (種類, 中身)。地物と地物の規則
struct Defs {
    feats: HashMap<String, (String, J)>,
    rules: HashMap<String, J>,
}

fn defs() -> &'static Defs {
    static D: OnceLock<Defs> = OnceLock::new();
    D.get_or_init(|| {
        let mut d = Defs { feats: HashMap::new(), rules: HashMap::new() };
        let mut dirs: Vec<std::path::PathBuf> = vec![];
        if let Some(bp) = crate::data::vanilla().bp_dir.as_ref() {
            dirs.push(bp.clone());
        } else {
            // 埋め込みのバニラ（KARO_VANILLA_DIR なし。本番）: data/vanilla/…/features.json.gz（bp の features・feature_rules をまとめたもの）
            use std::io::Read;
            let mut raw = String::new();
            let _ = flate2::read::GzDecoder::new(&include_bytes!("../../../data/vanilla/1.26.66/features.json.gz")[..]).read_to_string(&mut raw);
            let all: J = serde_json::from_str(&raw).unwrap_or_default();
            for (sub, rule) in [("features", false), ("feature_rules", true)] {
                for j in all[sub].as_array().into_iter().flatten() {
                    for (k, v) in j.as_object().into_iter().flatten() {
                        let Some(id) = v["description"]["identifier"].as_str() else { continue };
                        if rule {
                            d.rules.insert(id.to_string(), v.clone());
                        } else {
                            d.feats.insert(id.to_string(), (k.clone(), v.clone()));
                        }
                    }
                }
            }
        }
        if let Some(a) = crate::game::addon::get() {
            dirs.extend(a.packs.iter().map(|p| p.dir.clone()));
        }
        for dir in dirs {
            for (sub, rule) in [("features", false), ("feature_rules", true)] {
                let mut stack = vec![dir.join(sub)];
                while let Some(p) = stack.pop() {
                    let Ok(rd) = std::fs::read_dir(&p) else { continue };
                    for e in rd.flatten() {
                        let path = e.path();
                        if path.is_dir() {
                            stack.push(path);
                            continue;
                        }
                        let Some(j) = std::fs::read(&path).ok().and_then(|b| crate::game::addon::parse_json(&b)) else { continue };
                        let Some(o) = j.as_object() else { continue };
                        for (k, v) in o {
                            let Some(id) = v["description"]["identifier"].as_str() else { continue };
                            if rule {
                                d.rules.insert(id.to_string(), v.clone());
                            } else {
                                d.feats.insert(id.to_string(), (k.clone(), v.clone()));
                            }
                        }
                    }
                }
            }
        }
        d
    })
}

pub(super) fn known_feature(name: &str) -> bool {
    defs().feats.contains_key(name)
}
pub(super) fn known_rule(name: &str) -> bool {
    defs().rules.contains_key(name)
}

/// 置いている途中の状態（読むときは書く予定のものを先に見る）
struct F<'a, 'b> {
    w: &'a mut W<'b>,
    dim: i32,
    rng: u64,
    pend: HashMap<[i32; 3], u32>,
    order: Vec<[i32; 3]>,
    depth: u32,
    unsupported: Vec<String>,
    /// 置けなかった理由（BDS の「The following features had failures:」の行。"種類: 理由"）
    fails: Vec<String>,
}

const MAX_BLOCKS: usize = 65536;

impl F<'_, '_> {
    fn rand(&mut self) -> f32 {
        let mut x = self.rng | 1;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng = x;
        (x >> 40) as f32 / (1u64 << 24) as f32
    }
    fn rint(&mut self, lo: i32, hi: i32) -> i32 {
        if hi <= lo {
            return lo;
        }
        lo + (self.rand() * (hi - lo + 1) as f32).floor() as i32
    }
    fn air(&self) -> u32 {
        self.w.shared.air
    }
    fn get(&self, p: [i32; 3]) -> u32 {
        if let Some(&r) = self.pend.get(&p) {
            return r;
        }
        block::rid_at(self.w, self.dim, p).unwrap_or(self.w.shared.air)
    }
    fn name(&self, rid: u32) -> &str {
        crate::game::blocks::state::name(&self.w.shared.blocks, rid)
    }
    fn set(&mut self, p: [i32; 3], rid: u32) -> bool {
        let (lo, hi) = match self.dim {
            1 => (0, 127),
            2 => (0, 255),
            _ => (-64, 319),
        };
        if p[1] < lo || p[1] > hi || self.pend.len() >= MAX_BLOCKS {
            return false;
        }
        if self.pend.insert(p, rid).is_none() {
            self.order.push(p);
        }
        true
    }
    /// 上から見て最初の空気でないブロックの上（q.heightmap）
    fn height(&self, x: i32, z: i32, solid_only: bool) -> i32 {
        let top = match self.dim {
            1 => 127,
            2 => 255,
            _ => 319,
        };
        let lo = if self.dim == 0 { -64 } else { 0 };
        let mut y = top;
        while y >= lo {
            let r = self.get([x, y, z]);
            if r != self.air() {
                let n = self.name(r);
                if !solid_only || !(n.ends_with("water") || n.ends_with("lava") || n.contains("leaves")) {
                    return y + 1;
                }
            }
            y -= 1;
        }
        lo
    }
}

/// molang の環境（variable.worldx/y/z・originx/y/z と q.heightmap・q.above_top_solid）
struct ME<'x, 'a, 'b> {
    f: &'x F<'a, 'b>,
    rng: u64,
    world: [f32; 3],
    origin: [f32; 3],
}

impl Env for ME<'_, '_, '_> {
    fn query(&mut self, q: Q, a: &[V]) -> V {
        let xz = || (a.first().map(|v| v.n()).unwrap_or(0.0).floor() as i32, a.get(1).map(|v| v.n()).unwrap_or(0.0).floor() as i32);
        match q {
            Q::Heightmap => {
                let (x, z) = xz();
                V::N(self.f.height(x, z, false) as f32)
            }
            Q::AboveTopSolid => {
                let (x, z) = xz();
                V::N(self.f.height(x, z, true) as f32)
            }
            _ => V::N(0.0),
        }
    }
    fn var(&mut self, _s: Scope, n: molang::Sym) -> Option<V> {
        Some(V::N(match molang::sym_str(n) {
            "worldx" => self.world[0],
            "worldy" => self.world[1],
            "worldz" => self.world[2],
            "originx" => self.origin[0],
            "originy" => self.origin[1],
            "originz" => self.origin[2],
            _ => return None,
        }))
    }
    fn random(&mut self) -> f32 {
        let mut x = self.rng | 1;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng = x;
        (x >> 40) as f32 / (1u64 << 24) as f32
    }
}

fn eval(f: &mut F, e: &J, world: [f32; 3], origin: [f32; 3]) -> f32 {
    if let Some(n) = e.as_f64() {
        return n as f32;
    }
    let Some(x) = molang::from_json(e) else { return 0.0 };
    let mut env = ME { f, rng: 0, world, origin };
    env.rng = env.f.rng ^ 0x9e37_79b9_7f4a_7c15;
    let v = x.num(&mut env);
    let r = env.rng;
    f.rng ^= r.rotate_left(17);
    v
}

/// scatter_chance: {numerator, denominator} か、0〜100 の数・式（百分率）。無ければ必ず
fn chance(f: &mut F, j: &J, origin: [f32; 3]) -> bool {
    if j.is_null() {
        return true;
    }
    let p = match j["denominator"].as_f64() {
        Some(d) => j["numerator"].as_f64().unwrap_or(1.0) as f32 / d.max(1.0) as f32,
        None => eval(f, j, origin, origin) / 100.0,
    };
    f.rand() < p
}

/// 1 つのブロックの書き方 → rid（文字・{name, states}・重みつきの並び）
fn spec_rid(f: &mut F, j: &J) -> Option<u32> {
    match j {
        J::String(s) => resolve(f, s, None),
        J::Object(o) if o.contains_key("name") => resolve(f, o["name"].as_str()?, o.get("states")),
        J::Object(o) if o.contains_key("block") => spec_rid(f, &o["block"]),
        J::Array(a) if !a.is_empty() => {
            // [{block, weight}] か [[block, weight]]
            let ws: Vec<(J, f64)> = a
                .iter()
                .map(|e| match e {
                    J::Array(p) => (p.first().cloned().unwrap_or(J::Null), p.get(1).and_then(|w| w.as_f64()).unwrap_or(1.0)),
                    J::Object(o) if o.contains_key("block") => (o["block"].clone(), o.get("weight").and_then(|w| w.as_f64()).unwrap_or(1.0)),
                    other => (other.clone(), 1.0),
                })
                .collect();
            let total: f64 = ws.iter().map(|w| w.1).sum();
            let mut r = f.rand() as f64 * total;
            for (b, w) in &ws {
                if r < *w {
                    return spec_rid(f, b);
                }
                r -= w;
            }
            spec_rid(f, &ws.last()?.0)
        }
        _ => None,
    }
}

fn resolve(f: &F, name: &str, states: Option<&J>) -> Option<u32> {
    resolve_in(&f.w.shared.blocks, name, states)
}

/// 名前と状態（{名前: 値}）からブロックの rid（jigsaw1 の processors も使う）
pub(super) fn resolve_in(blocks: &crate::data::Blocks, name: &str, states: Option<&J>) -> Option<u32> {
    let name = if name.contains(':') { name.to_string() } else { format!("minecraft:{name}") };
    let base = blocks.default_of(&name)?;
    let Some(J::Object(st)) = states else { return Some(base.network_hash) };
    let mut c = base.states.clone();
    for (k, v) in st {
        use crate::proto::nbt::Value as Nbt;
        let Some(old) = c.get(k) else { continue };
        let nv = match old {
            Nbt::Byte(_) => Nbt::Byte(v.as_bool().map(|b| b as i8).or_else(|| v.as_i64().map(|n| n as i8))?),
            Nbt::Int(_) => Nbt::Int(v.as_bool().map(|b| b as i32).or_else(|| v.as_i64().map(|n| n as i32))?),
            Nbt::String(_) => Nbt::String(v.as_str()?.to_string()),
            _ => continue,
        };
        c.insert(k.clone(), nv);
    }
    blocks.find(&base.name, &c).map(|s| s.network_hash)
}

/// may_replace などの並び（名前・{name}・{tags: "query.any_tag('…')"}）に当たるか。並びが無ければ def
fn matches(f: &F, list: &J, rid: u32, def: bool) -> bool {
    let Some(a) = list.as_array() else {
        return match list {
            J::String(_) | J::Object(_) => matches(f, &J::Array(vec![list.clone()]), rid, def),
            _ => def,
        };
    };
    let n = f.name(rid);
    a.iter().any(|e| {
        let want = e.as_str().or_else(|| e["name"].as_str());
        if let Some(w) = want {
            let w = w.strip_prefix("minecraft:").unwrap_or(w);
            return n.strip_prefix("minecraft:").unwrap_or(n) == w;
        }
        if let Some(t) = e["tags"].as_str() {
            return tag_hit(n, t);
        }
        false
    })
}

/// ブロックのタグ（よく使うものだけ。名前で見る）
fn tag_hit(name: &str, expr: &str) -> bool {
    let n = name.strip_prefix("minecraft:").unwrap_or(name);
    expr.split('\'').skip(1).step_by(2).any(|t| {
        let t = t.strip_prefix("minecraft:").unwrap_or(t);
        match t {
            "dirt" => matches!(n, "dirt" | "grass_block" | "podzol" | "coarse_dirt" | "mycelium" | "rooted_dirt" | "moss_block" | "mud" | "muddy_mangrove_roots" | "dirt_with_roots" | "pale_moss_block"),
            "grass" => n == "grass_block",
            "leaves" => n.ends_with("leaves"),
            "log" | "logs" => n.ends_with("_log") || n.ends_with("_wood") || n.ends_with("_stem") || n.ends_with("_hyphae"),
            "stone" => matches!(n, "stone" | "granite" | "diorite" | "andesite" | "deepslate" | "tuff" | "calcite"),
            "sand" => n.ends_with("sand"),
            "gravel" => n == "gravel",
            "water" => n.ends_with("water"),
            "snow" => n.contains("snow"),
            "plant" => matches!(n, "short_grass" | "tall_grass" | "fern" | "large_fern" | "dandelion" | "poppy"),
            _ => false,
        }
    })
}

fn place_named(f: &mut F, name: &str, p: [i32; 3]) -> Option<[i32; 3]> {
    if f.depth >= 16 || f.pend.len() >= MAX_BLOCKS {
        return None;
    }
    // バニラの木は、地形生成と同じ Java の地物で置く（worldgen/feature_live.rs。バニラの地形の次元で、表にあるものだけ）
    if let Some(java) = java_tree(name) {
        if let Some(r) = place_java(f, java, p, (8, 10, 40)) {
            return r;
        }
    }
    if let Some((java, span)) = java_other(name) {
        if let Some(r) = place_java(f, java, p, span) {
            if r.is_none() {
                // BDS 1.26.66 は化石の失敗をこの行で書く（12/8 feat-probe）
                fail(f, "minecraft:feature: Feature could not be placed");
            }
            return r;
        }
    }
    if let Some(r) = builtin(f, name, p) {
        return r;
    }
    let Some((kind, j)) = defs().feats.get(name) else {
        let n = format!("placeFeature（{name}）");
        if !f.unsupported.contains(&n) {
            f.unsupported.push(n);
        }
        return None;
    };
    f.depth += 1;
    let r = place_def(f, kind, j, p);
    f.depth -= 1;
    r
}

/// 統合版のバニラの木の地物 → Java の configured feature
fn java_tree(name: &str) -> Option<&'static str> {
    Some(match name.strip_prefix("minecraft:")? {
        "oak_tree_feature" => "minecraft:oak",
        "fancy_oak_tree_feature" => "minecraft:fancy_oak",
        "birch_tree_feature" => "minecraft:birch",
        "super_birch_tree_feature" => "minecraft:birch_tall",
        "spruce_tree_feature" => "minecraft:spruce",
        "pine_tree_feature" => "minecraft:pine",
        "mega_spruce_tree_feature" => "minecraft:mega_spruce",
        "mega_pine_tree_feature" => "minecraft:mega_pine",
        "jungle_tree_feature" => "minecraft:jungle_tree",
        "undecorated_jungle_tree_feature" => "minecraft:jungle_tree_no_vine",
        "mega_jungle_tree_feature" => "minecraft:mega_jungle_tree",
        "savanna_tree_feature" => "minecraft:acacia",
        "roofed_tree_feature" => "minecraft:dark_oak",
        "cherry_tree_feature" => "minecraft:cherry",
        "mangrove_tree_feature" => "minecraft:mangrove",
        "tall_mangrove_tree_feature" => "minecraft:tall_mangrove",
        "azalea_tree_feature" => "minecraft:azalea_tree",
        "pale_oak_tree_feature" => "minecraft:pale_oak",
        "swamp_tree_feature" => "minecraft:swamp_oak",
        "fallen_oak_tree_feature" => "minecraft:fallen_oak_tree",
        "fallen_birch_tree_feature" => "minecraft:fallen_birch_tree",
        "fallen_super_birch_tree_feature" => "minecraft:fallen_super_birch_tree",
        "fallen_spruce_tree_feature" => "minecraft:fallen_spruce_tree",
        "fallen_jungle_tree_feature" => "minecraft:fallen_jungle_tree",
        _ => return None,
    })
}

/// 統合版のバニラの地物のうち、Java と同じ処理のもの → (Java の configured feature, 読む広さ (横, 下, 上))。
/// 統合版の JSON の種類（geode・fossil・sculk_patch）は Java の設定と同じ値なので、生成と同じコードで置く（worldgen/feature_live.rs が名前を登録）
fn java_other(name: &str) -> Option<(&'static str, (i32, i32, i32))> {
    Some(match name.strip_prefix("minecraft:")? {
        "deepslate_diamond_fossil_feature" => ("minecraft:fossil_diamonds", (16, 16, 16)),
        "diamond_fossil_feature" | "coal_fossil_feature" => ("minecraft:fossil_coal", (16, 16, 16)),
        _ => return None,
    })
}

/// Java の地物を place_live で置く。None = 置けない所（バニラの地形でない・表に無い）で、統合版の JSON で置き直す。
/// Some(None) = 置こうとしたが育たなかった（場所が無いなど）
fn place_java(f: &mut F, java: &str, p: [i32; 3], span: (i32, i32, i32)) -> Option<Option<[i32; 3]>> {
    let seed = f.rand().to_bits() as i64 ^ ((p[0] as i64) << 20) ^ (p[2] as i64);
    let out = {
        let ff: &F = f;
        // 読めない所（読み込んでいないチャンク）は None（feature_live は岩盤として扱う）
        let mut read = |q: [i32; 3]| ff.pend.get(&q).copied().or_else(|| block::rid_at(ff.w, ff.dim, q));
        crate::worldgen::server::place_live(f.dim, java, p, seed, span, false, &mut read)?
    };
    if out.set.is_empty() {
        return Some(None);
    }
    for (q, rid, _) in out.set {
        f.set(q, rid);
    }
    Some(Some(p))
}

/// places_feature などの値（名前か、その場に書いた地物）
fn place_ref(f: &mut F, j: &J, p: [i32; 3]) -> Option<[i32; 3]> {
    match j {
        J::String(s) => place_named(f, s, p),
        J::Object(o) => {
            let (k, v) = o.iter().find(|(k, _)| k.starts_with("minecraft:") && k.ends_with("feature"))?;
            place_def(f, k, v, p)
        }
        _ => None,
    }
}

fn fp(p: [i32; 3]) -> [f32; 3] {
    [p[0] as f32, p[1] as f32, p[2] as f32]
}

/// 散らす座標の 1 軸（式か {distribution, extent, step_size, grid_offset}）。grid は数え上げの番号 i を使う
fn coord(f: &mut F, j: &J, world: [f32; 3], origin: [f32; 3], i: u32) -> f32 {
    if let Some(dist) = j["distribution"].as_str().or_else(|| j.get("extent").map(|_| "uniform")) {
        let ext = &j["extent"];
        let a = eval(f, &ext[0], world, origin);
        let b = eval(f, &ext[1], world, origin);
        return match dist {
            "gaussian" => {
                let m = (f.rand() + f.rand() + f.rand() + f.rand()) / 4.0;
                (a + (b - a) * m).round()
            }
            "inverse_gaussian" => {
                let m = (f.rand() + f.rand() + f.rand() + f.rand()) / 4.0;
                let m = if m < 0.5 { 0.5 - m } else { 1.5 - m };
                (a + (b - a) * m).round()
            }
            "triangle" => (a + (b - a) * (f.rand() + f.rand()) / 2.0).round(),
            "fixed_grid" | "jittered_grid" => {
                let step = j["step_size"].as_f64().unwrap_or(1.0).max(1.0) as f32;
                let off = j["grid_offset"].as_f64().unwrap_or(0.0) as f32;
                let n = (((b - a) / step).floor() as u32 + 1).max(1);
                let mut v = a + off + (i % n) as f32 * step;
                if dist == "jittered_grid" {
                    v += (f.rand() * step).floor();
                }
                v.min(b)
            }
            _ => f.rint(a.round() as i32, b.round() as i32) as f32,
        };
    }
    eval(f, j, world, origin)
}

/// scatter_feature と feature rule の distribution（入力の位置 origin からのずれ）
fn scatter(f: &mut F, j: &J, origin: [i32; 3], feat: &J) -> Option<[i32; 3]> {
    let o = fp(origin);
    let iters = eval(f, j.get("iterations").unwrap_or(&J::from(1)), o, o).max(0.0).min(4096.0) as u32;
    let order: Vec<usize> = j["coordinate_eval_order"].as_str().unwrap_or("xzy").chars().map(|c| match c { 'x' => 0, 'y' => 1, _ => 2 }).collect();
    // 確率は 1 回だけ（全部置くか、1 つも置かないか）
    if !chance(f, &j["scatter_chance"], o) {
        return None;
    }
    let mut any = None;
    for i in 0..iters {
        let mut world = o;
        for &ax in &order {
            let key = ["x", "y", "z"][ax];
            let v = match j.get(key) {
                Some(e) => coord(f, e, world, o, i),
                None => 0.0,
            };
            world[ax] = o[ax] + v.floor();
        }
        let mut p = [world[0] as i32, world[1] as i32, world[2] as i32];
        if j["project_input_to_floor"].as_bool() == Some(true) {
            p[1] = f.height(p[0], p[2], true);
        }
        if let Some(r) = place_ref(f, feat, p) {
            any = Some(r);
        }
    }
    any
}

fn place_def(f: &mut F, kind: &str, j: &J, p: [i32; 3]) -> Option<[i32; 3]> {
    let k = kind.strip_prefix("minecraft:").unwrap_or(kind);
    match k {
        "single_block_feature" => {
            let here = f.get(p);
            let air = f.air();
            if !matches(f, &j["may_replace"], here, here == air) {
                return None;
            }
            // may_attach_to: 下（bottom）だけ見る
            if let Some(b) = j["may_attach_to"].get("bottom") {
                let below = f.get([p[0], p[1] - 1, p[2]]);
                if !matches(f, b, below, true) {
                    return None;
                }
            }
            let rid = spec_rid(f, &j["places_block"])?;
            f.set(p, rid).then_some(p)
        }
        "ore_feature" => {
            let count = j["count"].as_f64().unwrap_or(4.0).clamp(1.0, 256.0) as i32;
            let rules = j["replace_rules"].as_array().cloned().unwrap_or_default();
            let mut placed = 0;
            // 長さ count の線分の上に、太さの変わる球を並べる（Java の OreFeature と同じ考え方）
            let ang = f.rand() * std::f32::consts::PI;
            let len = count as f32 / 8.0;
            let (x0, x1) = (p[0] as f32 + ang.sin() * len, p[0] as f32 - ang.sin() * len);
            let (z0, z1) = (p[2] as f32 + ang.cos() * len, p[2] as f32 - ang.cos() * len);
            let (y0, y1) = (p[1] as f32 + f.rint(-1, 1) as f32, p[1] as f32 + f.rint(-1, 1) as f32);
            for i in 0..count {
                let t = i as f32 / count as f32;
                let (cx, cy, cz) = (x0 + (x1 - x0) * t, y0 + (y1 - y0) * t, z0 + (z1 - z0) * t);
                let r = (((std::f32::consts::PI * t).sin() + 1.0) * f.rand() * count as f32 / 16.0 + 1.0) / 2.0;
                let ri = r.ceil() as i32;
                for dx in -ri..=ri {
                    for dy in -ri..=ri {
                        for dz in -ri..=ri {
                            let q = [(cx + dx as f32).floor() as i32, (cy + dy as f32).floor() as i32, (cz + dz as f32).floor() as i32];
                            let d = ((q[0] as f32 + 0.5 - cx) / r).powi(2) + ((q[1] as f32 + 0.5 - cy) / r).powi(2) + ((q[2] as f32 + 0.5 - cz) / r).powi(2);
                            if d >= 1.0 || placed >= count * 2 {
                                continue;
                            }
                            let here = f.get(q);
                            let air = f.air();
                            for rule in &rules {
                                if matches(f, &rule["may_replace"], here, here != air) {
                                    if let Some(rid) = spec_rid(f, &rule["places_block"]) {
                                        if f.set(q, rid) {
                                            placed += 1;
                                        }
                                    }
                                    break;
                                }
                            }
                        }
                    }
                }
            }
            (placed > 0).then_some(p)
        }
        "scatter_feature" => scatter(f, j, p, &j["places_feature"]),
        "aggregate_feature" => {
            let early = j["early_out"].as_str().unwrap_or("none");
            let mut any = None;
            for e in j["features"].as_array().cloned().unwrap_or_default() {
                let r = place_ref(f, &e, p);
                if r.is_some() {
                    any = r;
                    if early == "first_success" {
                        break;
                    }
                } else if early == "first_failure" {
                    break;
                }
            }
            any
        }
        "sequence_feature" => {
            let mut at = p;
            for e in j["features"].as_array().cloned().unwrap_or_default() {
                at = place_ref(f, &e, at)?;
            }
            Some(at)
        }
        "weighted_random_feature" => {
            let list = j["features"].as_array().cloned().unwrap_or_default();
            let total: f64 = list.iter().map(|e| e[1].as_f64().unwrap_or(1.0)).sum();
            let mut r = f.rand() as f64 * total;
            for e in &list {
                let w = e[1].as_f64().unwrap_or(1.0);
                if r < w {
                    return place_ref(f, &e[0], p);
                }
                r -= w;
            }
            None
        }
        "snap_to_surface_feature" => {
            let range = j["vertical_search_range"].as_i64().unwrap_or(16) as i32;
            let ceiling = j["surface"].as_str() == Some("ceiling");
            let air = f.air();
            let (mut y, step) = (p[1], if ceiling { 1 } else { -1 });
            let mut at = None;
            for _ in 0..=range {
                let here = f.get([p[0], y, p[2]]);
                let next = f.get([p[0], y + step, p[2]]);
                if (here == air || j["allow_air_placement"].as_bool() == Some(true) && here == air) && next != air {
                    at = Some([p[0], y, p[2]]);
                    break;
                }
                y += step;
            }
            place_ref(f, &j["feature_to_snap"], at?)
        }
        "search_feature" => {
            let lo = &j["search_volume"]["min"];
            let hi = &j["search_volume"]["max"];
            let need = j["required_successes"].as_i64().unwrap_or(1).max(1);
            let rd = |v: &J, i: usize| v[i].as_i64().unwrap_or(0) as i32;
            let mut ok = 0;
            let mut last = None;
            // 探す向き（search_axis）の順に、近い所から
            let mut cands = vec![];
            for dx in rd(lo, 0)..=rd(hi, 0) {
                for dy in rd(lo, 1)..=rd(hi, 1) {
                    for dz in rd(lo, 2)..=rd(hi, 2) {
                        cands.push([p[0] + dx, p[1] + dy, p[2] + dz]);
                    }
                }
            }
            cands.truncate(4096);
            for q in cands {
                if let Some(r) = place_ref(f, &j["places_feature"], q) {
                    ok += 1;
                    last = Some(r);
                    if ok >= need {
                        break;
                    }
                }
            }
            (ok >= need).then_some(()).and(last)
        }
        "conditional_list" => {
            let first = j["early_out_scheme"].as_str() != Some("placement_success");
            let o = fp(p);
            for c in j["conditional_features"].as_array().cloned().unwrap_or_default() {
                let cond = c.get("condition").cloned().unwrap_or(J::from(1));
                if eval(f, &cond, o, o) != 0.0 {
                    let r = place_ref(f, &c["places_feature"], p);
                    if first || r.is_some() {
                        return r;
                    }
                }
            }
            None
        }
        "growing_plant_feature" => {
            let hd = j["height_distribution"].as_array().cloned().unwrap_or_default();
            let total: f64 = hd.iter().map(|e| e[1].as_f64().unwrap_or(1.0)).sum();
            let mut r = f.rand() as f64 * total;
            let mut h = 1;
            for e in &hd {
                let w = e[1].as_f64().unwrap_or(1.0);
                if r < w {
                    h = match &e[0] {
                        J::Object(o) => f.rint(o.get("range_min").and_then(|v| v.as_i64()).unwrap_or(1) as i32, o.get("range_max").and_then(|v| v.as_i64()).unwrap_or(1) as i32 - 1),
                        v => v.as_i64().unwrap_or(1) as i32,
                    };
                    break;
                }
                r -= w;
            }
            let dir = if j["growth_direction"].as_str().map(|s| s.eq_ignore_ascii_case("down")).unwrap_or(false) { -1 } else { 1 };
            let air = f.air();
            let mut last = None;
            for i in 0..h.max(1) {
                let q = [p[0], p[1] + dir * i, p[2]];
                if f.get(q) != air {
                    break;
                }
                let blk = if i == h - 1 { &j["head_blocks"] } else { &j["body_blocks"] };
                if let Some(rid) = spec_rid(f, blk) {
                    f.set(q, rid);
                    last = Some(q);
                }
            }
            last
        }
        "structure_template_feature" => {
            let name = j["structure_name"].as_str()?;
            let rot = match j["facing_direction"].as_str().unwrap_or("random") {
                "north" => "0_degrees",
                "east" => "90_degrees",
                "south" => "180_degrees",
                "west" => "270_degrees",
                _ => ["0_degrees", "90_degrees", "180_degrees", "270_degrees"][f.rint(0, 3) as usize],
            };
            // 置く前に溜めたブロックを書いてから（構造物はコマンドで直に書く）
            commit(f);
            let line = format!("structure load \"{name}\" {} {} {} {rot}", p[0], p[1], p[2]);
            let mut o = crate::game::commands::Out::default();
            crate::game::commands::run_line(f.w, &server_ctx(f.dim), &line, &mut o);
            (o.success > 0).then_some(p)
        }
        "tree_feature" => tree(f, j, p),
        "vegetation_patch_feature" => veg_patch(f, j, p),
        "multiface_feature" => multiface(f, j, p),
        "surface_relative_threshold_feature" => {
            // 地表（q.heightmap）より minimum_distance_below_surface 以上下なら置く
            let need = j["minimum_distance_below_surface"].as_i64().unwrap_or(0) as i32;
            // 地表は地形生成の高さ（BDS 1.26.66: 平らな世界では、上に石を積んでも地下深くでも "Surface level could not be found"。12/8 feat-probe）。
            // バニラの地形は今のブロックの高さ（生成のままの所はほぼ同じ）、平らな世界は層の一番上
            let surface = match crate::worldgen::server::get_dim(f.dim) {
                Some(crate::worldgen::server::Server::Vanilla { .. }) => f.height(p[0], p[2], false),
                _ => f.w.shared.flat.last().map(|&(y, _)| y + 1).unwrap_or(-60),
            };
            if surface - 1 - p[1] < need {
                fail(f, "minecraft:surface_relative_threshold_feature: Surface level could not be found");
                return None;
            }
            place_ref(f, &j["feature_to_place"], p)
        }
        "partially_exposed_blob_feature" => blob(f, j, p),
        "geode_feature" => geode(f, j, p),
        // 化石は Java の生成と同じ処理（バニラの地形の世界だけ。java_other）。ほかでは置けない（BDS 1.26.66 も石の箱の中で失敗した）
        "fossil_feature" => {
            fail(f, "minecraft:feature: Feature could not be placed");
            None
        }
        "horizontal_tree_decoration_feature" => tree_deco(f, j, p),
        // 洞窟を掘る地物は、placeFeature では何も掘らずに成功を返す（BDS 1.26.66。12/8 feat-probe: ret=true・変化 0）
        "cave_carver_feature" | "nether_cave_carver_feature" | "underwater_cave_carver_feature" => Some(p),
        // 晶洞・化石・スカルクは Java と同じ処理（worldgen）で置く。統合版の名前で呼ばれたものだけ（place_named の java_other）
        _ => {
            let n = format!("placeFeature（{k}）");
            if !f.unsupported.contains(&n) {
                f.unsupported.push(n);
            }
            None
        }
    }
}

/// BDS に JSON の無い（中で作られている）地物。苔などの上の植物・ドリップリーフ（Java の CaveFeatures と同じ重み）
fn builtin(f: &mut F, name: &str, p: [i32; 3]) -> Option<Option<[i32; 3]>> {
    let pick = |f: &mut F, ws: &[(&str, u32)]| -> String {
        let total: u32 = ws.iter().map(|w| w.1).sum();
        let mut r = f.rint(0, total as i32 - 1) as u32;
        for (n, w) in ws {
            if r < *w {
                return n.to_string();
            }
            r -= w;
        }
        ws[0].0.to_string()
    };
    let plant = |f: &mut F, n: &str, p: [i32; 3]| -> Option<[i32; 3]> {
        if !is_air(f, p) {
            return None;
        }
        match n {
            "tall_grass" => {
                if !is_air(f, [p[0], p[1] + 1, p[2]]) {
                    return None;
                }
                let lo = resolve(f, "minecraft:tall_grass", Some(&json!({ "upper_block_bit": false })))?;
                let hi = resolve(f, "minecraft:tall_grass", Some(&json!({ "upper_block_bit": true })))?;
                f.set(p, lo);
                f.set([p[0], p[1] + 1, p[2]], hi);
            }
            _ => {
                let r = resolve(f, &format!("minecraft:{n}"), None)?;
                f.set(p, r);
            }
        }
        Some(p)
    };
    Some(match name {
        "minecraft:moss_vegetation_feature" => {
            let n = pick(f, &[("flowering_azalea", 4), ("azalea", 7), ("moss_carpet", 25), ("short_grass", 50), ("tall_grass", 10)]);
            plant(f, &n, p)
        }
        "minecraft:pale_moss_vegetation_feature" => {
            let n = pick(f, &[("pale_moss_carpet", 25), ("short_grass", 25), ("tall_grass", 10)]);
            plant(f, &n, p)
        }
        "minecraft:dripleaf_feature" => {
            // 小さいもの 4 向き・大きいもの 4 向き（big_dripleaf_*_feature）から 1 つ
            let k = f.rint(0, 7) as usize;
            let dirs = ["east", "north", "south", "west"];
            if k < 4 {
                let at_up = [p[0], p[1] + 1, p[2]];
                let wat = resolve(f, "minecraft:water", None);
                let open = |f: &F, q: [i32; 3]| is_air(f, q) || Some(f.get(q)) == wat;
                if !open(f, p) || !open(f, at_up) {
                    None
                } else {
                    let lo = resolve(f, "minecraft:small_dripleaf_block", Some(&json!({ "upper_block_bit": false, "minecraft:cardinal_direction": dirs[k] })));
                    let hi = resolve(f, "minecraft:small_dripleaf_block", Some(&json!({ "upper_block_bit": true, "minecraft:cardinal_direction": dirs[k] })));
                    match (lo, hi) {
                        (Some(lo), Some(hi)) => {
                            f.set(p, lo);
                            f.set(at_up, hi);
                            Some(p)
                        }
                        _ => None,
                    }
                }
            } else {
                place_named(f, &format!("minecraft:big_dripleaf_{}_feature", dirs[k - 4]), p)
            }
        }
        _ => return None,
    })
}

/// geode_feature（Java の GeodeFeature と同じ流れ。値は統合版の JSON。max_* は含まない、noise は弱い値の揺らぎで代える）
fn geode(f: &mut F, j: &J, p: [i32; 3]) -> Option<[i32; 3]> {
    let g = |k: &str, d: f64| j[k].as_f64().unwrap_or(d);
    let rng_i = |f: &mut F, lo: &str, hi: &str, dl: i32, dh: i32| {
        let a = j[lo].as_i64().unwrap_or(dl as i64) as i32;
        let b = j[hi].as_i64().unwrap_or(dh as i64) as i32;
        f.rint(a, (b - 1).max(a))
    };
    let filler = spec_rid(f, &j["filler"]).unwrap_or(f.air());
    let inner = spec_rid(f, &j["inner_layer"])?;
    let alt = spec_rid(f, &j["alternate_inner_layer"]).unwrap_or(inner);
    let middle = spec_rid(f, &j["middle_layer"])?;
    let outer = spec_rid(f, &j["outer_layer"])?;
    let crystals: Vec<String> = j["inner_placements"].as_array().into_iter().flatten().filter_map(|v| v["name"].as_str().or(v.as_str()).map(|s| s.to_string())).collect();
    let n = rng_i(f, "min_distribution_points", "max_distribution_points", 3, 5);
    let ow_max = (j["max_outer_wall_distance"].as_i64().unwrap_or(7) - 1) as f64;
    let adj = n as f64 / ow_max.max(1.0);
    let (l0, l1, l2, l3) = (1.7, 2.2, 3.2, 4.2);
    let inner_air = 1.0 / f64::sqrt(l0);
    let innermost = 1.0 / f64::sqrt(l1 + adj);
    let inner_crust = 1.0 / f64::sqrt(l2 + adj);
    let outer_crust = 1.0 / f64::sqrt(l3 + adj);
    let crack_size = 1.0 / f64::sqrt(g("base_crack_size", 2.0) + f.rand() as f64 / 2.0 + if n > 3 { adj } else { 0.0 });
    let crack = (f.rand() as f64) < g("generate_crack_chance", 1.0);
    let thr = j["invalid_blocks_threshold"].as_i64().unwrap_or(0) as i32;
    let invalid = |f: &F, q: [i32; 3]| {
        let r = f.get(q);
        if r == f.air() {
            return true;
        }
        let n = f.name(r);
        matches!(n, "minecraft:bedrock" | "minecraft:water" | "minecraft:flowing_water" | "minecraft:lava" | "minecraft:flowing_lava" | "minecraft:ice" | "minecraft:packed_ice" | "minecraft:blue_ice")
    };
    let cannot = |f: &F, q: [i32; 3]| matches!(f.name(f.get(q)), "minecraft:bedrock" | "minecraft:mob_spawner" | "minecraft:chest" | "minecraft:end_portal_frame" | "minecraft:reinforced_deepslate" | "minecraft:trial_spawner" | "minecraft:vault");
    let mut bad = 0;
    let mut pts = vec![];
    for _ in 0..n {
        let d = [rng_i(f, "min_outer_wall_distance", "max_outer_wall_distance", 4, 7), rng_i(f, "min_outer_wall_distance", "max_outer_wall_distance", 4, 7), rng_i(f, "min_outer_wall_distance", "max_outer_wall_distance", 4, 7)];
        let q = add3(p, d);
        if invalid(f, q) {
            bad += 1;
            if bad > thr {
                return None;
            }
        }
        let off = rng_i(f, "min_point_offset", "max_point_offset", 1, 3);
        pts.push((q, off));
    }
    let mut cracks = vec![];
    if crack {
        let o = n * 2 + 1;
        let (cx, cz) = [(o, 0), (0, o), (o, o), (0, 0)][f.rint(0, 3) as usize];
        for cy in [7, 5, 1] {
            cracks.push([p[0] + cx, p[1] + cy, p[2] + cz]);
        }
    }
    let crack_off = g("crack_point_offset", 2.0);
    let noise_mult = g("noise_multiplier", 0.05);
    let alt_chance = g("use_alternate_layer0_chance", 0.0) as f32;
    let req_alt = j["placements_require_layer0_alternate"].as_bool().unwrap_or(true);
    let pot_chance = g("use_potential_placements_chance", 0.35) as f32;
    let rad = j["max_radius"].as_i64().unwrap_or(16).clamp(1, 24) as i32;
    let d2 = |a: [i32; 3], b: [i32; 3]| ((a[0] - b[0]).pow(2) + (a[1] - b[1]).pow(2) + (a[2] - b[2]).pow(2)) as f64;
    let mut potential = vec![];
    for dz in -rad..=rad {
        for dy in -rad..=rad {
            for dx in -rad..=rad {
                let q = [p[0] + dx, p[1] + dy, p[2] + dz];
                // 揺らぎ（Java は NormalNoise。位置で決まる -1〜1 の値で代える）
                let h = (q[0].wrapping_mul(73_856_093) ^ q[1].wrapping_mul(19_349_663) ^ q[2].wrapping_mul(83_492_791)) as u32;
                let no = ((h % 2001) as f64 / 1000.0 - 1.0) * noise_mult;
                let shell: f64 = pts.iter().map(|&(c, off)| 1.0 / f64::sqrt(d2(q, c) + off as f64) + no).sum();
                if shell < outer_crust {
                    continue;
                }
                if cannot(f, q) {
                    continue;
                }
                if shell >= inner_air {
                    f.set(q, filler);
                    continue;
                }
                let cr: f64 = cracks.iter().map(|&c| 1.0 / f64::sqrt(d2(q, c) + crack_off) + no).sum();
                if crack && cr >= crack_size {
                    let a = f.air();
                    f.set(q, a);
                } else if shell >= innermost {
                    let use_alt = f.rand() < alt_chance;
                    f.set(q, if use_alt { alt } else { inner });
                    if (!req_alt || use_alt) && f.rand() < pot_chance {
                        potential.push(q);
                    }
                } else if shell >= inner_crust {
                    f.set(q, middle);
                } else {
                    f.set(q, outer);
                }
            }
        }
    }
    if !crystals.is_empty() {
        const FACE: [&str; 6] = ["down", "up", "north", "south", "west", "east"];
        let wat = resolve(f, "minecraft:water", None);
        for c in potential {
            let name = crystals[f.rint(0, crystals.len() as i32 - 1) as usize].clone();
            for (di, d) in DIRS6.iter().enumerate() {
                let q = add3(c, *d);
                let r = f.get(q);
                if r == f.air() || Some(r) == wat {
                    if !cannot(f, q) {
                        if let Some(rid) = resolve(f, &name, Some(&json!({ "minecraft:block_face": FACE[di] }))) {
                            f.set(q, rid);
                        }
                    }
                    break;
                }
            }
        }
    }
    Some(p)
}

/// {range_min, range_max}（max は含まない）か数
fn irange(f: &mut F, j: &J, d: i32) -> i32 {
    match j {
        J::Object(o) => {
            let lo = o.get("range_min").and_then(|v| v.as_i64()).unwrap_or(d as i64) as i32;
            let hi = o.get("range_max").and_then(|v| v.as_i64()).unwrap_or(lo as i64 + 1) as i32;
            f.rint(lo, (hi - 1).max(lo))
        }
        v => v.as_i64().map(|n| n as i32).unwrap_or(d),
    }
}

/// 面で支えられるか（空気・液体・葉・草花のような薄いものでない）
fn solid_at(f: &F, q: [i32; 3]) -> bool {
    let r = f.get(q);
    if r == f.air() {
        return false;
    }
    let n = f.name(r).strip_prefix("minecraft:").unwrap_or(f.name(r));
    !(n.ends_with("water") || n.ends_with("lava") || n.contains("leaves") || n.contains("vine") || n.contains("lichen") || n.contains("sculk_vein") || n.ends_with("grass") || n.contains("flower") || n.contains("carpet") || n.contains("dripleaf") || n.contains("moss_carpet") || n == "snow_layer")
}

fn is_air(f: &F, q: [i32; 3]) -> bool {
    f.get(q) == f.air()
}

/// 6 方向（下 上 北 南 西 東）
const DIRS6: [[i32; 3]; 6] = [[0, -1, 0], [0, 1, 0], [0, 0, -1], [0, 0, 1], [-1, 0, 0], [1, 0, 0]];
fn add3(a: [i32; 3], b: [i32; 3]) -> [i32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

/// vegetation_patch_feature（Java の VegetationPatchFeature・WaterloggedVegetationPatchFeature と同じ流れ）
fn veg_patch(f: &mut F, j: &J, p: [i32; 3]) -> Option<[i32; 3]> {
    let ceiling = j["surface"].as_str() == Some("ceiling");
    let dir = if ceiling { [0, 1, 0] } else { [0, -1, 0] };
    let vr = j["vertical_range"].as_i64().unwrap_or(1).max(1) as i32;
    let edge = j["extra_edge_column_chance"].as_f64().unwrap_or(0.0) as f32;
    let deep = j["extra_deep_block_chance"].as_f64().unwrap_or(0.0) as f32;
    let veg_chance = j["vegetation_chance"].as_f64().unwrap_or(0.0) as f32;
    let water = j["waterlogged"].as_bool().unwrap_or(false);
    let ground = spec_rid(f, &j["ground_block"])?;
    let xr = irange(f, &j["horizontal_radius"], 1) + 1;
    let zr = irange(f, &j["horizontal_radius"], 1) + 1;
    let repl = j["replaceable_blocks"].clone();
    let mut surface = vec![];
    for dx in -xr..=xr {
        for dz in -zr..=zr {
            let xe = dx == -xr || dx == xr;
            let ze = dz == -zr || dz == zr;
            if (xe && ze) || ((xe || ze) && (edge == 0.0 || f.rand() > edge)) {
                continue;
            }
            let mut q = [p[0] + dx, p[1], p[2] + dz];
            let mut i = 0;
            while i < vr && is_air(f, q) {
                q = add3(q, dir);
                i += 1;
            }
            i = 0;
            while i < vr && !is_air(f, q) {
                q = [q[0] - dir[0], q[1] - dir[1], q[2] - dir[2]];
                i += 1;
            }
            let inward = add3(q, dir);
            if !is_air(f, q) || !solid_at(f, inward) {
                continue;
            }
            let depth = irange(f, &j["depth"], 1) + if deep > 0.0 && f.rand() < deep { 1 } else { 0 };
            let mut b = inward;
            let mut placed = false;
            for _ in 0..depth.max(1) {
                let here = f.get(b);
                if !matches(f, &repl, here, false) {
                    break;
                }
                f.set(b, ground);
                placed = true;
                b = add3(b, dir);
            }
            if placed {
                surface.push(inward);
            }
        }
    }
    if surface.is_empty() {
        fail(f, "minecraft:vegetation_patch_feature: Vegetation could not be placed");
        return None;
    }
    // 水浸し: 横 4 つと下が埋まっている地面の一番上を水に（Java の WaterloggedVegetationPatchFeature）
    if water {
        let wat = resolve(f, "minecraft:water", None);
        let keep: Vec<[i32; 3]> = surface.iter().copied().filter(|&s| [[1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1], [0, -1, 0]].iter().all(|d| solid_at(f, add3(s, *d)) || f.get(add3(s, *d)) == wat.unwrap_or(u32::MAX))).collect();
        if let Some(w) = wat {
            for s in &keep {
                f.set(*s, w);
            }
        }
        surface = keep;
    }
    let veg = j["vegetation_feature"].clone();
    for s in surface.clone() {
        if veg_chance > 0.0 && f.rand() < veg_chance {
            // 水浸しの池は水にした地面そのものに、ほかは地面の上（下）に（BDS: 粘土の池は石だった所に big_dripleaf）
            let at = if water { s } else { [s[0] - dir[0], s[1] - dir[1], s[2] - dir[2]] };
            place_ref(f, &veg, at);
        }
    }
    Some(p)
}

/// multiface_feature（Java の MultifaceGrowthFeature）。面は multi_face_direction_bits（下 1・上 2・南 4・西 8・北 16・東 32）
fn multiface(f: &mut F, j: &J, p: [i32; 3]) -> Option<[i32; 3]> {
    let name = j["places_block"].as_str().unwrap_or("minecraft:glow_lichen").to_string();
    let wat = resolve(f, "minecraft:water", None);
    let open = |f: &F, q: [i32; 3]| {
        let r = f.get(q);
        r == f.air() || Some(r) == wat || f.name(r) == name
    };
    if !open(f, p) {
        return None;
    }
    // 調べる向き: 天井（上）・床（下）・壁（横 4 つ）
    let mut dirs: Vec<usize> = vec![];
    if j["can_place_on_ceiling"].as_bool().unwrap_or(false) {
        dirs.push(1);
    }
    if j["can_place_on_floor"].as_bool().unwrap_or(false) {
        dirs.push(0);
    }
    if j["can_place_on_wall"].as_bool().unwrap_or(false) {
        dirs.extend([2, 5, 3, 4]);
    }
    if dirs.is_empty() {
        return None;
    }
    let on = j["can_place_on"].clone();
    let range = j["search_range"].as_i64().unwrap_or(10).clamp(1, 64) as i32;
    let spread = j["chance_of_spreading"].as_f64().unwrap_or(0.5) as f32;
    // 面の番号 → ビット（下 上 北 南 西 東）
    const BIT: [i32; 6] = [1, 2, 16, 4, 8, 32];
    let try_at = |f: &mut F, q: [i32; 3], dirs: &[usize]| -> bool {
        for &d in dirs {
            let n = add3(q, DIRS6[d]);
            let nr = f.get(n);
            if !matches(f, &on, nr, false) {
                continue;
            }
            let Some(rid) = resolve(f, &name, Some(&json!({ "multi_face_direction_bits": BIT[d] }))) else { return false };
            f.set(q, rid);
            // 広がる: 同じ支えの面に沿って隣へ 1 つ（Java の spreadFromFaceTowardRandomDirection に近いもの）
            if f.rand() < spread {
                let mut ks: Vec<usize> = (0..6).filter(|&k| k != d && k != (d ^ 1)).collect();
                for i in (1..ks.len()).rev() {
                    let j = f.rint(0, i as i32) as usize;
                    ks.swap(i, j);
                }
                for k in ks {
                    let side = add3(q, DIRS6[k]);
                    let sup = add3(side, DIRS6[d]);
                    let sr = f.get(side);
                    let pr = f.get(sup);
                    if (sr == f.air() || Some(sr) == wat) && matches(f, &on, pr, false) {
                        if let Some(r2) = resolve(f, &name, Some(&json!({ "multi_face_direction_bits": BIT[d] }))) {
                            f.set(side, r2);
                        }
                        break;
                    }
                }
            }
            return true;
        }
        false
    };
    // 向きをまぜる。置く場所を探すのは下へだけ（BDS 1.26.66: 部屋の真ん中から glow_lichen は天井まで探さず失敗、sculk_vein は 1 つ下の床に付いた。12/8 feat-probe）
    for i in (1..dirs.len()).rev() {
        let k = f.rint(0, i as i32) as usize;
        dirs.swap(i, k);
    }
    let mut q = p;
    for _ in 0..=range {
        if !open(f, q) {
            break;
        }
        if try_at(f, q, &dirs) {
            return Some(q);
        }
        q = add3(q, DIRS6[0]);
    }
    fail(f, "minecraft:multiface_feature: No adjacent locations contain air or water");
    None
}

/// partially_exposed_blob_feature（統合版だけの地物。床のまわり placement_radius_around_floor の箱で、
/// 下が埋まっていて exposed_face の向きの面だけが空いている所に、確率で places_block を置く）
fn blob(f: &mut F, j: &J, p: [i32; 3]) -> Option<[i32; 3]> {
    let rid = spec_rid(f, &j["places_block"])?;
    let r = j["placement_radius_around_floor"].as_i64().unwrap_or(1).clamp(0, 8) as i32;
    let prob = j["placement_probability_per_valid_position"].as_f64().unwrap_or(1.0) as f32;
    let face = match j["exposed_face"].as_str().unwrap_or("up") {
        "down" => 0,
        "north" => 2,
        "south" => 3,
        "west" => 4,
        "east" => 5,
        _ => 1,
    };
    // 下へ床を探し、その床のまわり r を見る（BDS 1.26.66: 水の部屋の床から 2 上で呼んで、床の 3×3 に置いた。12/8 feat-probe）
    let mut c = p;
    let mut steps = 0;
    while !solid_at(f, c) && steps < 64 {
        c[1] -= 1;
        steps += 1;
    }
    if !solid_at(f, c) {
        return None;
    }
    let mut any = false;
    for dx in -r..=r {
        for dy in -r..=r {
            for dz in -r..=r {
                let q = [c[0] + dx, c[1] + dy, c[2] + dz];
                if !solid_at(f, q) {
                    continue;
                }
                // 決めた面以外の 5 つは埋まっている（露出は 1 面まで）
                let ok = !solid_at(f, add3(q, DIRS6[face])) && (0..6).filter(|&k| k != face).all(|k| solid_at(f, add3(q, DIRS6[k])));
                if ok && f.rand() < prob && f.set(q, rid) {
                    any = true;
                }
            }
        }
    }
    any.then_some(p)
}

/// horizontal_tree_decoration_feature（統合版だけの地物。棚のキノコ）: 置く位置の横 4 つの丸太の側面に 1 つ付ける。
/// bark_side_only は丸太の向き（pillar_axis）と直交する面だけ、allow_adjacent=false は同じものが隣にあれば置かない
fn tree_deco(f: &mut F, j: &J, p: [i32; 3]) -> Option<[i32; 3]> {
    let name = j["places_block"].as_str()?.to_string();
    let bark = j["bark_side_only"].as_bool().unwrap_or(true);
    let adj = j["allow_adjacent"].as_bool().unwrap_or(true);
    if !is_air(f, p) {
        return None;
    }
    if !adj && (0..6).any(|k| f.name(f.get(add3(p, DIRS6[k]))) == name) {
        return None;
    }
    // 横 4 つから 1 つをでたらめに選び、そこが丸太のときだけ付ける（BDS 1.26.66: 丸太の横で 9 回呼んで 1 回だけ置けた。
    // 失敗の行は無し。12/8 feat-probe）。向きは付いている丸太から離れる向き（推測。BDS の状態は撮っていない）
    let pick = f.rint(0, 3) as usize;
    for (k, facing) in [[(3usize, "north"), (4, "east"), (2, "south"), (5, "west")][pick]] {
        let log = add3(p, DIRS6[k]);
        let ln = f.name(f.get(log)).to_string();
        if !(ln.ends_with("_log") || ln.ends_with("_wood") || ln.ends_with("_stem")) {
            continue;
        }
        if bark {
            let st = f.w.shared.blocks.by_hash(f.get(log)).and_then(|b| b.states.get("pillar_axis").cloned());
            if let Some(crate::proto::nbt::Value::String(ax)) = st {
                let side_axis = if k == 2 || k == 3 { "z" } else { "x" };
                if ax == side_axis {
                    continue;
                }
            }
        }
        let rid = resolve(f, &name, Some(&json!({ "minecraft:cardinal_direction": facing }))).or_else(|| resolve(f, &name, None))?;
        return f.set(p, rid).then_some(p);
    }
    None
}

/// 木（幹 + 葉のかたまり。幹の高さ・ブロック・葉のブロックはデータのとおり、形は近いもの）
fn tree(f: &mut F, j: &J, p: [i32; 3]) -> Option<[i32; 3]> {
    let obj = j.as_object()?;
    let trunk = obj.iter().find(|(k, _)| k.ends_with("trunk")).map(|x| x.1.clone()).unwrap_or(J::Null);
    let canopy = obj.iter().find(|(k, _)| k.ends_with("canopy")).map(|x| x.1.clone()).or_else(|| trunk.get("canopy").cloned()).unwrap_or(J::Null);
    let th = &trunk["trunk_height"];
    let height = if let Some(n) = th.as_i64() {
        n as i32
    } else if th.get("range_min").is_some() {
        f.rint(th["range_min"].as_i64().unwrap_or(4) as i32, th["range_max"].as_i64().unwrap_or(6) as i32 - 1)
    } else {
        let mut h = th["base"].as_i64().unwrap_or(5) as i32;
        for iv in th["intervals"].as_array().into_iter().flatten() {
            h += f.rint(0, iv.as_i64().unwrap_or(0) as i32 - 1).max(0);
        }
        h
    }
    .clamp(1, 64);
    let width = trunk["trunk_width"].as_i64().unwrap_or(if obj.keys().any(|k| k.starts_with("mega")) { 2 } else { 1 }) as i32;
    let oak = J::from("minecraft:oak_log");
    let log = spec_rid(f, if trunk["trunk_block"].is_null() { &oak } else { &trunk["trunk_block"] })?;
    let leaf_spec = canopy.get("leaf_block").or_else(|| canopy.get("leaf_blocks")).cloned().unwrap_or(J::from("minecraft:oak_leaves"));
    let air = f.air();
    // 生える所（may_grow_on）
    let below = f.get([p[0], p[1] - 1, p[2]]);
    if !matches(f, &j["may_grow_on"], below, below != air) {
        return None;
    }
    // 幹の通り道（may_replace・may_grow_through）
    for dy in 0..height {
        for dx in 0..width {
            for dz in 0..width {
                let q = [p[0] + dx, p[1] + dy, p[2] + dz];
                let here = f.get(q);
                if here != air && !matches(f, &j["may_replace"], here, false) && !matches(f, &j["may_grow_through"], here, false) {
                    return None;
                }
            }
        }
    }
    if let Some(b) = j.get("base_block") {
        if let Some(rid) = spec_rid(f, b) {
            for dx in 0..width {
                for dz in 0..width {
                    f.set([p[0] + dx, p[1] - 1, p[2] + dz], rid);
                }
            }
        }
    }
    for dy in 0..height {
        for dx in 0..width {
            for dz in 0..width {
                f.set([p[0] + dx, p[1] + dy, p[2] + dz], log);
            }
        }
    }
    // 葉: canopy_offset（無ければ幹の上 4 段）の段ごとに、上ほど小さい四角（角は時々抜く）
    let top = p[1] + height;
    let (o0, o1) = (canopy["canopy_offset"]["min"].as_i64().unwrap_or(-3) as i32, canopy["canopy_offset"]["max"].as_i64().unwrap_or(0) as i32);
    let rad0 = canopy["canopy_radius"].as_i64().or_else(|| canopy["min_width"].as_i64()).unwrap_or(2).max(1) as i32 + (width - 1);
    for oy in o0..=o1 {
        let y = top + oy;
        let rad = if oy >= o1 - 1 { (rad0 - 1).max(1) } else { rad0 };
        for dx in -rad..=rad + width - 1 {
            for dz in -rad..=rad + width - 1 {
                let edge_x = dx == -rad || dx == rad + width - 1;
                let edge_z = dz == -rad || dz == rad + width - 1;
                if edge_x && edge_z && f.rand() < 0.5 {
                    continue;
                }
                let q = [p[0] + dx, y, p[2] + dz];
                let here = f.get(q);
                if here == air || matches(f, &j["may_replace"], here, false) {
                    if let Some(rid) = spec_rid(f, &leaf_spec) {
                        f.set(q, rid);
                    }
                }
            }
        }
    }
    Some(p)
}

/// 溜めたブロックを書いて、持っている人へ送る
fn commit(f: &mut F) {
    if f.order.is_empty() {
        return;
    }
    let _d = crate::game::dim::enter(f.dim);
    let sh = f.w.shared;
    let Some(world) = sh.world() else { return };
    let mut ch = Vec::with_capacity(f.order.len());
    for p in f.order.drain(..) {
        let Some(rid) = f.pend.remove(&p) else { continue };
        if world.set_block(p, rid, &sh.blocks, sh.air, sh.fallback_block) {
            ch.push((p, rid));
        }
    }
    f.pend.clear();
    send_changes(f.w, &ch);
}

/// バイオームの番号 → (名前, タグ)。data/vanilla/…/biomes.json（名前 → [番号, タグ]）
fn biome_info(id: u32) -> Option<(String, Vec<String>)> {
    static T: OnceLock<HashMap<u32, (String, Vec<String>)>> = OnceLock::new();
    T.get_or_init(|| {
        let j: J = serde_json::from_str(include_str!("../../../data/vanilla/1.26.66/biomes.json")).unwrap_or_default();
        let mut m = HashMap::new();
        for (n, v) in j.as_object().into_iter().flatten() {
            let Some(i) = v[0].as_u64() else { continue };
            let tags = v[1].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(|s| s.to_string())).collect();
            m.insert(i as u32, (n.clone(), tags));
        }
        m
    })
    .get(&id)
    .cloned()
}

/// minecraft:biome_filter（統合版のフィルター。並びは all_of。operator は ==・equals・is が同じ、!=・not が逆）
fn biome_ok(f: &J, name: &str, tags: &[String]) -> bool {
    match f {
        J::Array(a) => a.iter().all(|x| biome_ok(x, name, tags)),
        J::Object(o) => {
            if let Some(a) = o.get("all_of") {
                return a.as_array().into_iter().flatten().all(|x| biome_ok(x, name, tags));
            }
            if let Some(a) = o.get("any_of") {
                return a.as_array().into_iter().flatten().any(|x| biome_ok(x, name, tags));
            }
            if let Some(a) = o.get("none_of") {
                return !a.as_array().into_iter().flatten().any(|x| biome_ok(x, name, tags));
            }
            let v = o.get("value").and_then(|v| v.as_str()).unwrap_or("");
            let v = v.strip_prefix("minecraft:").unwrap_or(v);
            let hit = match o.get("test").and_then(|t| t.as_str()).unwrap_or("") {
                "has_biome_tag" => tags.iter().any(|t| t == v),
                "is_biome" => name == v,
                t => {
                    missing(&format!("feature rule の biome_filter の test {t}"));
                    true
                }
            };
            match o.get("operator").and_then(|x| x.as_str()).unwrap_or("==") {
                "!=" | "not" => !hit,
                _ => hit,
            }
        }
        _ => true,
    }
}

thread_local! {
    /// 最後の place の失敗の行（w1_feature_fail が読む）
    static FAILS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn fail(f: &mut F, line: &str) {
    if !f.fails.iter().any(|x| x == line) {
        f.fails.push(line.to_string());
    }
}

/// 地物（rule=false）か地物の規則（rule=true）を置く。返すのは (置けたか, 置けなかった種類)
pub(super) fn place(w: &mut W, dim: i32, name: &str, at: [i32; 3], rule: bool) -> (bool, Vec<String>) {
    let seed = (at[0] as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (at[2] as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F) ^ (at[1] as u64) ^ std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1);
    let mut f = F { w, dim, rng: seed | 1, pend: HashMap::new(), order: vec![], depth: 0, unsupported: vec![], fails: vec![] };
    let r = if rule {
        let Some(j) = defs().rules.get(name) else { return (false, vec![]) };
        let bf = &j["conditions"]["minecraft:biome_filter"];
        if !bf.is_null() {
            let b = {
                let _d = crate::game::dim::enter(dim);
                match dim {
                    1 => Some(8u32),
                    2 => Some(9u32),
                    _ => crate::game::mobs::spawn::biome_at(f.w.shared, at).map(|b| b as u32),
                }
            };
            let (bname, tags) = b.and_then(biome_info).unwrap_or_default();
            if !biome_ok(bf, &bname, &tags) {
                return (false, vec![]);
            }
        }
        let feat = j["description"]["places_feature"].clone();
        let origin = [at[0].div_euclid(16) * 16, 0, at[2].div_euclid(16) * 16];
        let dist = j.get("distribution").cloned().unwrap_or(json!({}));
        scatter(&mut f, &dist, origin, &feat)
    } else {
        place_named(&mut f, name, at)
    };
    commit(&mut f);
    FAILS.with(|c| *c.borrow_mut() = std::mem::take(&mut f.fails));
    (r.is_some(), f.unsupported)
}

pub(super) fn register<'js>(ctx: &Ctx<'js>, o: &Object<'js>, _p: &Pk) -> Result<()> {
    // 最後の placeFeature の失敗の行（"種類: 理由" の並び）
    o.set("w1_feature_fail", Function::new(ctx.clone(), || -> Vec<String> { FAILS.with(|c| c.borrow().clone()) })?)?;
    // placeFeature / placeFeatureRule。戻りは [置けたか(0/1), 名前を知っているか(0/1)]
    o.set(
        "w1_feature",
        Function::new(ctx.clone(), |dim: i32, name: String, x: f64, y: f64, z: f64, rule: bool| -> Vec<i32> {
            // sculk_patch_feature・sculk_patch_feature_ancient_city は JSON はあるが BDS 1.26.66 の表に無い（"cannot be found in the registry"。12/8 feat-probe）
            let known = if rule { known_rule(&name) } else { known_feature(&name) && !name.starts_with("minecraft:sculk_patch_feature") };
            if !known {
                return vec![0, 0];
            }
            let at = [x.floor() as i32, y.floor() as i32, z.floor() as i32];
            let (ok, uns) = with_w(|w| place(w, dim, &name, at, rule)).unwrap_or((false, vec![]));
            for u in uns {
                missing(&u);
            }
            vec![ok as i32, 1]
        })?,
    )?;
    Ok(())
}
