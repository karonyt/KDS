//! 荒廃したポータル（Java の RuinedPortalStructure・RuinedPortalPiece）。
//!
//! Java では箱の真ん中があるチャンクを飾るときに、型・ネザーラックの広がり・垂れ・ツタまで全部を 1 度に置く（チャンクの外にも書く）。
//! karo はチャンクごとに作るので、かかるチャンクのどれでも、真ん中のチャンクの飾りの乱数で全部を作り直して、このチャンクの分だけ残す。
//! チャンクの外へ書いたものは、読み直しのため手元（Overlay）に覚える。

use super::super::rand::Rng;
use super::scattered::{feature_seed, Gen};
use super::templ::{self, Info, Proc, Settings, Table, S};
use super::*;
use crate::worldgen::template as tp;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Place {
    OnLand,
    PartlyBuried,
    OnOcean,
    InMountain,
    Underground,
    InNether,
}

impl Place {
    fn of(s: &str) -> Place {
        match s {
            "partly_buried" => Place::PartlyBuried,
            "on_ocean_floor" => Place::OnOcean,
            "in_mountain" => Place::InMountain,
            "underground" => Place::Underground,
            "in_nether" => Place::InNether,
            _ => Place::OnLand,
        }
    }
    fn floor(self) -> bool {
        self == Place::OnOcean
    }
}

#[derive(Clone, Copy, Debug)]
struct Props {
    cold: bool,
    mossiness: f32,
    air_pocket: bool,
    overgrown: bool,
    vines: bool,
    blackstone: bool,
}

pub struct PPiece {
    /// 箱はネザーラックの広がり（真ん中から 14・下へ垂れる分）まで広げる（かかるチャンクでも作り直すため）
    core: Core,
    /// 型の箱
    tbb: BB,
    name: &'static str,
    pos: [i32; 3],
    set: Settings,
    place: Place,
    pr: Props,
    seed: i64,
    index: usize,
    step: usize,
}

const PORTALS: [&str; 10] = ["portal_1", "portal_2", "portal_3", "portal_4", "portal_5", "portal_6", "portal_7", "portal_8", "portal_9", "portal_10"];
const GIANT: [&str; 3] = ["giant_portal_1", "giant_portal_2", "giant_portal_3"];

/// Mth.randomBetweenInclusive
fn between(r: &mut dyn JRand, a: i32, b: i32) -> i32 {
    r.next_int(b - a + 1) + a
}

pub fn generate(g: &Gen, index: usize, step: usize) -> Option<(Vec<Box<dyn Piece>>, [i32; 3])> {
    let mut r = large_feature_rand(g.seed, g.cx, g.cz);
    let setups: Vec<&Value> = g.json["setups"].as_array()?.iter().collect();
    let w = |s: &Value| s["weight"].as_f64().unwrap_or(1.0) as f32;
    let setup = if setups.len() > 1 {
        let total: f32 = setups.iter().map(|s| w(s)).sum();
        let mut pick = r.next_float();
        let mut chosen = None;
        for s in &setups {
            pick -= w(s) / total;
            if pick < 0.0 {
                chosen = Some(*s);
                break;
            }
        }
        chosen?
    } else {
        setups.first()?
    };
    let f = |k: &str| setup[k].as_f64().unwrap_or(0.0) as f32;
    let b = |k: &str| setup[k].as_bool().unwrap_or(false);
    let place = Place::of(setup["placement"].as_str().unwrap_or(""));
    let ap = f("air_pocket_probability");
    let air_pocket = if ap == 0.0 { false } else if ap == 1.0 { true } else { r.next_float() < ap };
    let name = if r.next_float() < 0.05 { GIANT[r.next_int(3) as usize] } else { PORTALS[r.next_int(10) as usize] };
    let full = format!("minecraft:ruined_portal/{name}");
    let key: &'static str = tp::all().get_key_value(&full).map(|(k, _)| k.as_str())?;
    let t = tp::get(key)?;
    let rot = r.next_int(4) as u8;
    let mirror: u8 = if r.next_float() < 0.5 { 0 } else { 2 };
    let pivot = [t.size[0] / 2, 0, t.size[2] / 2];
    let base = [g.cx * 16, 0, g.cz * 16];
    let bb = templ::bounding_box(t.size, base, mirror, rot, pivot);
    let cen = bb.center();
    let surface = g.dim.base_height_hm(cen[0], cen[2], place.floor()) - 1;
    let y = suitable_y(&mut r, g, place, air_pocket, surface, bb.y_span(), &bb);
    let origin = [base[0], y, base[2]];
    let biome = biome_at(g.dim, origin[0], origin[1], origin[2]);
    let cold = b("can_be_cold") && g.dim.surface.cold_enough_to_snow(biome, origin[0], origin[1], origin[2]);
    let pr = Props { cold, mossiness: f("mossiness"), air_pocket, overgrown: b("overgrown"), vines: b("vines"), blackstone: b("replace_with_blackstone") };
    let set = Settings { rot, mirror, pivot, waterlog: true };
    let tbb = templ::bounding_box(t.size, origin, mirror, rot, pivot);
    let core = Core::new(tbb.inflate(16), None, 0);
    let p = PPiece { core, tbb, name: key, pos: origin, set, place, pr, seed: g.seed, index, step };
    Some((vec![Box::new(p)], origin))
}

/// findSuitableY
fn suitable_y(r: &mut Legacy, g: &Gen, place: Place, air_pocket: bool, surface: i32, yspan: i32, bb: &BB) -> i32 {
    let min_y = g.min_y + 15;
    let within = |r: &mut Legacy, a: i32, m: i32| if a < m { between(r, a, m) } else { m };
    let new_y = match place {
        Place::InNether => {
            if air_pocket {
                between(r, 32, 100)
            } else if r.next_float() < 0.5 {
                between(r, 27, 29)
            } else {
                between(r, 29, 100)
            }
        }
        Place::InMountain => within(r, 70, surface - yspan),
        Place::Underground => within(r, min_y, surface - yspan),
        Place::PartlyBuried => surface - yspan + between(r, 2, 8),
        _ => surface,
    };
    if new_y <= min_y {
        return new_y;
    }
    let corners = [(bb.x0, bb.z0), (bb.x1, bb.z0), (bb.x0, bb.z1), (bb.x1, bb.z1)];
    let cols: Vec<Vec<u16>> = corners.iter().map(|&(x, z)| g.dim.base_column(x, z, min_y, new_y)).collect();
    let floor = place.floor();
    let opaque = |b: u16| {
        use super::super::blocks::{LAVA, WATER};
        if floor { b != AIR && b != WATER && b != LAVA } else { b != AIR }
    };
    let mut y = new_y;
    while y > min_y {
        let mut n = 0;
        for c in &cols {
            let i = (y - min_y) as usize;
            if c.get(i).copied().is_some_and(opaque) {
                n += 1;
                if n == 3 {
                    return y;
                }
            }
        }
        y -= 1;
    }
    y
}

// ---- 状態 ----

fn is(s: &S, n: &str) -> bool {
    s.short() == n
}

/// BlockAgeProcessor・BlackstoneReplaceProcessor の行き先（起動時に登録する）
pub fn extra_states(s: &S) -> Vec<S> {
    let mut out = vec![];
    let n = s.short();
    if matches!(n, "stone_bricks" | "stone" | "chiseled_stone_bricks") {
        out.push(S::parse("minecraft:cracked_stone_bricks"));
        out.push(S::parse("minecraft:mossy_stone_bricks"));
        for st in ["stone_brick_stairs", "mossy_stone_brick_stairs"] {
            for f in ["north", "east", "south", "west"] {
                for h in ["top", "bottom"] {
                    out.push(stairs(st, f, h));
                }
            }
        }
    }
    if n.ends_with("_stairs") {
        out.push(S::new("minecraft:mossy_stone_brick_stairs", s.props.clone()));
        out.push(S::parse("minecraft:mossy_stone_brick_slab[type=bottom,waterlogged=false]"));
        out.push(S::parse("minecraft:stone_slab[type=bottom,waterlogged=false]"));
        out.push(S::parse("minecraft:stone_brick_slab[type=bottom,waterlogged=false]"));
    }
    if n.ends_with("_slab") {
        out.push(S::new("minecraft:mossy_stone_brick_slab", s.props.clone()));
    }
    if n.ends_with("_wall") {
        out.push(S::new("minecraft:mossy_stone_brick_wall", s.props.clone()));
    }
    if n == "obsidian" {
        out.push(S::parse("minecraft:crying_obsidian"));
    }
    let mut all = vec![s.clone()];
    all.extend(out.iter().cloned());
    for x in all {
        if let Some(b) = blackstone(&x) {
            out.push(b);
        }
    }
    out
}

pub fn fixed_states() -> &'static [&'static str] {
    &[
        "minecraft:magma_block",
        "minecraft:netherrack",
        "minecraft:lava[level=0]",
        "minecraft:jungle_leaves[distance=7,persistent=true,waterlogged=false]",
        "minecraft:vine[east=true,north=false,south=false,up=false,west=false]",
        "minecraft:vine[east=false,north=true,south=false,up=false,west=false]",
        "minecraft:vine[east=false,north=false,south=true,up=false,west=false]",
        "minecraft:vine[east=false,north=false,south=false,up=false,west=true]",
    ]
}

fn stairs(name: &str, facing: &str, half: &str) -> S {
    S::parse(&format!("minecraft:{name}[facing={facing},half={half},shape=straight,waterlogged=false]"))
}

/// BlackstoneReplaceProcessor（向き・上下・ハーフの形だけ写す。ほかは決まりの状態）
fn blackstone(s: &S) -> Option<S> {
    let to = match s.short() {
        "cobblestone" | "mossy_cobblestone" => "blackstone",
        "stone" => "polished_blackstone",
        "stone_bricks" | "mossy_stone_bricks" => "polished_blackstone_bricks",
        "cobblestone_stairs" | "mossy_cobblestone_stairs" => "blackstone_stairs",
        "stone_stairs" => "polished_blackstone_stairs",
        "stone_brick_stairs" | "mossy_stone_brick_stairs" => "polished_blackstone_brick_stairs",
        "cobblestone_slab" | "mossy_cobblestone_slab" => "blackstone_slab",
        "smooth_stone_slab" | "stone_slab" => "polished_blackstone_slab",
        "stone_brick_slab" | "mossy_stone_brick_slab" => "polished_blackstone_brick_slab",
        "stone_brick_wall" | "mossy_stone_brick_wall" => "polished_blackstone_brick_wall",
        "cobblestone_wall" | "mossy_cobblestone_wall" => "blackstone_wall",
        "chiseled_stone_bricks" => "chiseled_polished_blackstone",
        "cracked_stone_bricks" => "cracked_polished_blackstone_bricks",
        "iron_bars" => "iron_chain",
        _ => return None,
    };
    let mut p: Vec<(String, String)> = vec![];
    if to.ends_with("_stairs") {
        p = vec![("facing".into(), s.get("facing").unwrap_or("north").into()), ("half".into(), s.get("half").unwrap_or("bottom").into()), ("shape".into(), "straight".into()), ("waterlogged".into(), "false".into())];
    } else if to.ends_with("_slab") {
        p = vec![("type".into(), s.get("type").unwrap_or("bottom").into()), ("waterlogged".into(), "false".into())];
    } else if to.ends_with("_wall") {
        for k in ["east", "north", "south", "west"] {
            p.push((k.into(), "none".into()));
        }
        p.push(("up".into(), "true".into()));
        p.push(("waterlogged".into(), "false".into()));
    } else if to == "iron_chain" {
        p = vec![("axis".into(), "y".into()), ("waterlogged".into(), "false".into())];
    }
    Some(S::new(to, p))
}

/// FEATURES_CANNOT_REPLACE
fn cannot_replace(n: &str) -> bool {
    matches!(n, "minecraft:bedrock" | "minecraft:spawner" | "minecraft:chest" | "minecraft:end_portal_frame" | "minecraft:reinforced_deepslate" | "minecraft:trial_spawner" | "minecraft:vault")
}

/// 全面が詰まった形か（isShapeFullBlock・isFaceFull のかわり。名前で除く）
fn full_shape(lv: &dyn Level, b: u16) -> bool {
    let n = lv.reg().name(b);
    lv.is_solid(b)
        && !["_stairs", "_slab", "_wall", "_fence", "_bars", "chain", "_pane", "_door", "_trapdoor", "lantern", "chest", "_gate", "_button", "_plate", "torch", "leaves"].iter().any(|k| n.contains(k))
}

struct Rules {
    place: Place,
    cold: bool,
    air: usize,
    magma: usize,
    netherrack: usize,
    lava: usize,
}

impl Proc for Rules {
    fn process(&self, t: &Table, _lv: &dyn Level, _rel: [i32; 3], pos: [i32; 3], st: usize) -> Option<usize> {
        let s = &t.states[st];
        let mut r = Legacy::new(super::super::rand::pos_seed(pos[0], pos[1], pos[2]));
        // 金ブロック 3 割は空気
        if is(s, "gold_block") && r.next_float() < 0.3 {
            return Some(self.air);
        }
        if is(s, "lava") {
            if self.place == Place::OnOcean {
                return Some(self.magma);
            } else if self.cold {
                return Some(self.netherrack);
            } else if r.next_float() < 0.2 {
                return Some(self.magma);
            }
        }
        if !self.cold && is(s, "netherrack") && r.next_float() < 0.07 {
            return Some(self.magma);
        }
        let _ = self.lava;
        Some(st)
    }
}

struct Age(f32);

impl Proc for Age {
    fn process(&self, t: &Table, _lv: &dyn Level, _rel: [i32; 3], pos: [i32; 3], st: usize) -> Option<usize> {
        let s = &t.states[st];
        let n = s.short();
        let mut r = Legacy::new(super::super::rand::pos_seed(pos[0], pos[1], pos[2]));
        let find = |s: S| t.find(&s).unwrap_or(st);
        let rand_stairs = |r: &mut Legacy, name: &str| {
            let f = ["north", "east", "south", "west"][r.next_int(4) as usize];
            let h = ["top", "bottom"][r.next_int(2) as usize];
            stairs(name, f, h)
        };
        let out = if matches!(n, "stone_bricks" | "stone" | "chiseled_stone_bricks") {
            if r.next_float() >= 0.5 {
                return Some(st);
            }
            let non = [S::parse("minecraft:cracked_stone_bricks"), rand_stairs(&mut r, "stone_brick_stairs")];
            let mossy = [S::parse("minecraft:mossy_stone_bricks"), rand_stairs(&mut r, "mossy_stone_brick_stairs")];
            let arr = if r.next_float() < self.0 { mossy } else { non };
            arr[r.next_int(2) as usize].clone()
        } else if n.ends_with("_stairs") {
            if r.next_float() >= 0.5 {
                return Some(st);
            }
            let mossy = [S::new("minecraft:mossy_stone_brick_stairs", s.props.clone()), S::parse("minecraft:mossy_stone_brick_slab[type=bottom,waterlogged=false]")];
            let non = [S::parse("minecraft:stone_slab[type=bottom,waterlogged=false]"), S::parse("minecraft:stone_brick_slab[type=bottom,waterlogged=false]")];
            let arr = if r.next_float() < self.0 { mossy } else { non };
            arr[r.next_int(2) as usize].clone()
        } else if n.ends_with("_slab") {
            if r.next_float() < self.0 { S::new("minecraft:mossy_stone_brick_slab", s.props.clone()) } else { return Some(st) }
        } else if n.ends_with("_wall") {
            if r.next_float() < self.0 { S::new("minecraft:mossy_stone_brick_wall", s.props.clone()) } else { return Some(st) }
        } else if n == "obsidian" {
            if r.next_float() < 0.15 { S::parse("minecraft:crying_obsidian") } else { return Some(st) }
        } else {
            return Some(st);
        };
        Some(find(out))
    }
}

struct Protect;

impl Proc for Protect {
    fn process(&self, _t: &Table, lv: &dyn Level, _rel: [i32; 3], pos: [i32; 3], st: usize) -> Option<usize> {
        if cannot_replace(lv.reg().name(lv.get(pos[0], pos[1], pos[2]))) { None } else { Some(st) }
    }
}

struct LavaSub {
    lava: usize,
    full: Vec<bool>,
}

impl Proc for LavaSub {
    fn process(&self, _t: &Table, lv: &dyn Level, _rel: [i32; 3], pos: [i32; 3], st: usize) -> Option<usize> {
        let was_lava = lv.reg().name(lv.get(pos[0], pos[1], pos[2])) == "minecraft:lava";
        if was_lava && !self.full.get(st).copied().unwrap_or(false) { Some(self.lava) } else { Some(st) }
    }
}

struct Black;

impl Proc for Black {
    fn process(&self, t: &Table, _lv: &dyn Level, _rel: [i32; 3], _pos: [i32; 3], st: usize) -> Option<usize> {
        Some(blackstone(&t.states[st]).and_then(|b| t.find(&b)).unwrap_or(st))
    }
}

// ---- 書いたものを覚える ----
// 読むのはいつも「地形だけ + このポータルが書いたもの」。真ん中のチャンクから作っても、ほかのチャンクから作り直しても同じ結果になる
// （Java は真ん中のチャンクを飾るときの周りの様子で決まるが、それはチャンクを作る順で変わるので、つなぎ目が出ない方を取る）

struct Overlay<'a> {
    inner: &'a mut dyn Level,
    chunk: BB,
    extra: HashMap<[i32; 3], u16>,
}

impl Level for Overlay<'_> {
    fn get(&self, x: i32, y: i32, z: i32) -> u16 {
        if let Some(&b) = self.extra.get(&[x, y, z]) {
            return b;
        }
        self.inner.get_raw(x, y, z)
    }
    fn set(&mut self, x: i32, y: i32, z: i32, b: u16) {
        if self.chunk.inside(x, y, z) {
            self.inner.set(x, y, z, b);
        }
        self.extra.insert([x, y, z], b);
    }
    fn ocean_floor(&self, x: i32, z: i32) -> i32 {
        self.height(Heightmap::OceanFloor, x, z)
    }
    fn height(&self, hm: Heightmap, x: i32, z: i32) -> i32 {
        // 使うのは *_WG だけで、Java では地物の間は変わらない（置いたブロックを足さない）
        self.inner.height_far(hm, x, z)
    }
    fn get_far(&self, x: i32, y: i32, z: i32) -> u16 {
        self.get(x, y, z)
    }
    fn get_raw(&self, x: i32, y: i32, z: i32) -> u16 {
        self.get(x, y, z)
    }
    fn height_far(&self, hm: Heightmap, x: i32, z: i32) -> i32 {
        self.inner.height_far(hm, x, z)
    }
    fn add_entity(&mut self, e: Ent) {
        let p = [e.pos[0].floor() as i32, e.pos[1].floor() as i32, e.pos[2].floor() as i32];
        if self.chunk.inside(p[0], p[1], p[2]) {
            self.inner.add_entity(e);
        }
    }
    fn surface(&self, x: i32, z: i32) -> i32 {
        self.inner.surface(x, z)
    }
    fn remove_be(&mut self, p: [i32; 3]) {
        if self.chunk.inside(p[0], p[1], p[2]) {
            self.inner.remove_be(p);
        }
    }
    fn add_be(&mut self, p: [i32; 3], be: Be) {
        if self.chunk.inside(p[0], p[1], p[2]) {
            self.inner.add_be(p, be);
        }
    }
    fn reg(&self) -> &BlockReg {
        self.inner.reg()
    }
    fn is_air(&self, b: u16) -> bool {
        self.inner.is_air(b)
    }
    fn is_liquid(&self, b: u16) -> bool {
        self.inner.is_liquid(b)
    }
    fn is_solid(&self, b: u16) -> bool {
        self.inner.is_solid(b)
    }
    fn is_sturdy(&self, b: u16) -> bool {
        self.inner.is_sturdy(b)
    }
    fn is_falling(&self, b: u16) -> bool {
        self.inner.is_falling(b)
    }
    fn biome(&self, x: i32, y: i32, z: i32) -> u16 {
        self.inner.biome(x, y, z)
    }
}

impl Piece for PPiece {
    fn core(&self) -> &Core {
        &self.core
    }
    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn place(&self, p: &mut Put, _r: &mut Wg, _reference: [i32; 3]) {
        let t = &p.st.tpl;
        let tpl = tp::get(self.name).unwrap();
        let bb = self.tbb;
        let cen = bb.center();
        // 真ん中のチャンクを飾るときの乱数
        let (ccx, ccz) = (cen[0].div_euclid(16), cen[2].div_euclid(16));
        let mut r = Wg::from_seed(0);
        r.set_seed(feature_seed(self.seed, ccx, ccz, self.index, self.step));
        let chunk = p.chunk;
        let area = BB::new(ccx * 16, chunk.y0, ccz * 16, ccx * 16 + 15, chunk.y1, ccz * 16 + 15).encapsulate(&bb);
        let mut lv = Overlay { inner: &mut *p.lv, chunk, extra: HashMap::new() };
        let s = self.set;
        let find = |n: &str| t.find_str(n).unwrap_or(0);
        let rules = Rules { place: self.place, cold: self.pr.cold, air: find("minecraft:air"), magma: find("minecraft:magma_block"), netherrack: find("minecraft:netherrack"), lava: find("minecraft:lava[level=0]") };
        let full: Vec<bool> = (0..t.states.len()).map(|i| full_shape(&lv, t.id(i, 0, 0))).collect();
        let lavasub = LavaSub { lava: rules.lava, full };
        let age = Age(self.pr.mossiness);
        let ignore = if self.pr.air_pocket { templ::STRUCTURE_BLOCK } else { templ::STRUCTURE_AND_AIR };
        let mut procs: Vec<&dyn Proc> = vec![&ignore, &rules, &age, &Protect, &lavasub];
        if self.pr.blackstone {
            procs.push(&Black);
        }
        let list: Vec<Info> = templ::process(t, &lv, self.name, self.pos, &s, &procs, &area);
        templ::put_blocks(t, &mut lv, &area, &s, &list, tpl, &mut r);
        templ::jigsaws(t, &mut lv, tpl, self.pos, &s, &area);
        let ids = Ids { netherrack: t.id(rules.netherrack, 0, 0), magma: t.id(rules.magma, 0, 0), leaves: t.id(find("minecraft:jungle_leaves[distance=7,persistent=true,waterlogged=false]"), 0, 0) };
        self.spread(&mut r, &mut lv, &ids);
        // addNetherrackDripColumnsBelowPortal
        for x in bb.x0 + 1..bb.x1 {
            for z in bb.z0 + 1..bb.z1 {
                if lv.get(x, bb.y0, z) == ids.netherrack {
                    self.drip(&mut r, &mut lv, &ids, [x, bb.y0 - 1, z]);
                }
            }
        }
        if self.pr.vines || self.pr.overgrown {
            let vines = [
                find("minecraft:vine[east=false,north=false,south=true,up=false,west=false]"),
                find("minecraft:vine[east=false,north=false,south=false,up=false,west=true]"),
                find("minecraft:vine[east=false,north=true,south=false,up=false,west=false]"),
                find("minecraft:vine[east=true,north=false,south=false,up=false,west=false]"),
            ];
            for z in bb.z0..=bb.z1 {
                for y in bb.y0..=bb.y1 {
                    for x in bb.x0..=bb.x1 {
                        if self.pr.vines {
                            let b = lv.get(x, y, z);
                            if !lv.is_air(b) && lv.reg().name(b) != "minecraft:vine" {
                                // 北・東・南・西。ツタは反対の面につく
                                let d = r.next_int_bound(4) as usize;
                                let (dx, dz) = [(0, -1), (1, 0), (0, 1), (-1, 0)][d];
                                if lv.is_air(lv.get(x + dx, y, z + dz)) && full_shape(&lv, b) {
                                    let v = t.id(vines[d], 0, 0);
                                    lv.set(x + dx, y, z + dz, v);
                                }
                            }
                        }
                        if self.pr.overgrown {
                            self.leaves(&mut r, &mut lv, &ids, [x, y, z]);
                        }
                    }
                }
            }
        }
    }
}

struct Ids {
    netherrack: u16,
    magma: u16,
    leaves: u16,
}

impl PPiece {
    fn can_replace(&self, lv: &dyn Level, p: [i32; 3]) -> bool {
        let n = lv.reg().name(lv.get(p[0], p[1], p[2]));
        n != "minecraft:air" && n != "minecraft:cave_air" && n != "minecraft:obsidian" && !cannot_replace(n) && (self.place == Place::InNether || n != "minecraft:lava")
    }
    fn put_rack(&self, r: &mut Wg, lv: &mut dyn Level, ids: &Ids, p: [i32; 3]) {
        if self.can_replace(lv, p) {
            let b = if !self.pr.cold && r.next_float() < 0.07 { ids.magma } else { ids.netherrack };
            lv.set(p[0], p[1], p[2], b);
        }
    }
    fn drip(&self, r: &mut Wg, lv: &mut dyn Level, ids: &Ids, p: [i32; 3]) {
        let mut q = p;
        self.put_rack(r, lv, ids, q);
        let mut left = 8;
        while left > 0 && r.next_float() < 0.5 {
            q[1] -= 1;
            left -= 1;
            self.put_rack(r, lv, ids, q);
        }
    }
    fn leaves(&self, r: &mut Wg, lv: &mut dyn Level, ids: &Ids, p: [i32; 3]) {
        if r.next_float() < 0.5 && lv.get(p[0], p[1], p[2]) == ids.netherrack && lv.is_air(lv.get(p[0], p[1] + 1, p[2])) {
            lv.set(p[0], p[1] + 1, p[2], ids.leaves);
        }
    }
    /// spreadNetherrack
    fn spread(&self, r: &mut Wg, lv: &mut dyn Level, ids: &Ids) {
        let bb = self.tbb;
        let follow = matches!(self.place, Place::OnLand | Place::OnOcean);
        let c = bb.center();
        let prob = [1.0f64, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.9, 0.9, 0.8, 0.7, 0.6, 0.4, 0.2];
        let maxd = prob.len() as i32;
        let avg = (bb.x_span() + bb.z_span()) / 2;
        let adj = r.next_int_bound(1.max(8 - avg / 2));
        let hm = if self.place.floor() { Heightmap::OceanFloor } else { Heightmap::WorldSurface };
        for x in c[0] - maxd..=c[0] + maxd {
            for z in c[2] - maxd..=c[2] + maxd {
                let d = (x - c[0]).abs() + (z - c[2]).abs();
                let ad = 0.max(d + adj);
                if ad < maxd && r.next_double() < prob[ad as usize] {
                    let surf = lv.height(hm, x, z) - 1;
                    let y = if follow { surf } else { bb.y0.min(surf) };
                    if (y - bb.y0).abs() <= 3 && self.can_replace(lv, [x, y, z]) {
                        self.put_rack(r, lv, ids, [x, y, z]);
                        if self.pr.overgrown {
                            self.leaves(r, lv, ids, [x, y, z]);
                        }
                        self.drip(r, lv, ids, [x, y - 1, z]);
                    }
                }
            }
        }
    }
}

#[allow(dead_code)]
fn _unused(_: &dyn Rng) {}
