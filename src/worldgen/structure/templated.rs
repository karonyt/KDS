//! 型を置く構造物（Java の IglooPieces・ShipwreckPieces・OceanRuinPieces・NetherFossilPieces・RuinedPortalPiece）。置き方の共通部分は templ.rs。

use super::super::rand::Positional;
use super::scattered::Gen;
use super::templ::{self, Info, Proc, Settings, Table, S};
use super::*;
use crate::worldgen::template as tp;

/// 型の部品の種類
enum TK {
    Igloo { top: bool },
    Shipwreck { beached: bool },
    OceanRuin { large: bool, integrity: f32, warm: bool },
    /// ネザーの化石（型の箱の全部を、その部品を置くチャンクから書く: chunkBB.encapsulate）
    NetherFossil,
}

pub struct TPiece {
    core: Core,
    name: &'static str,
    /// templatePosition（高さは置くときに決める）
    pos: [i32; 3],
    set: Settings,
    k: TK,
    fseed: i64,
    seed: i64,
    sea_level: i32,
}

fn key(name: &str) -> &'static str {
    tp::all().get_key_value(&format!("minecraft:{name}")).map(|(k, _)| k.as_str()).unwrap_or("")
}

impl TPiece {
    fn new(name: &str, pos: [i32; 3], set: Settings, k: TK, g: &Gen) -> Option<TPiece> {
        let name = key(name);
        let t = tp::get(name)?;
        let bb = templ::bounding_box(t.size, pos, set.mirror, set.rot, set.pivot);
        Some(TPiece { core: Core::new(bb, None, 0), name, pos, set, k, fseed: g.fseed, seed: g.seed, sea_level: g.sea_level })
    }
    fn tpl(&self) -> &'static tp::Template {
        tp::get(self.name).unwrap()
    }
    fn start_rand(&self) -> Wg {
        let mut r = Wg::from_seed(0);
        r.set_seed(self.fseed);
        r
    }
}

/// Rotation.getRandom
fn rot(r: &mut dyn JRand) -> u8 {
    r.next_int(4) as u8
}

/// Mth.nextInt(random, a, b)
fn between(r: &mut dyn JRand, a: i32, b: i32) -> i32 {
    if a >= b { a } else { r.next_int(b - a + 1) + a }
}

/// NetherFossilStructure.findGenerationPoint・NetherFossilPieces.addPieces
pub fn nether_fossil(g: &Gen) -> Option<(Vec<Box<dyn Piece>>, [i32; 3])> {
    let mut r = large_feature_rand(g.seed, g.cx, g.cz);
    let x = g.cx * 16 + r.next_int(16);
    let z = g.cz * 16 + r.next_int(16);
    // height: uniform（absolute 32 〜 below_top 2）。below_top は minY + genDepth − 1 − n
    let h = &g.json["height"];
    let anchor = |v: &Value| -> i32 {
        if let Some(a) = v["absolute"].as_i64() {
            a as i32
        } else if let Some(b) = v["below_top"].as_i64() {
            g.dim.min_y + g.dim.height - 1 - b as i32
        } else {
            g.dim.min_y + v["above_bottom"].as_i64().unwrap_or(0) as i32
        }
    };
    let (lo, hi) = (anchor(&h["min_inclusive"]), anchor(&h["max_inclusive"]));
    let mut y = between(&mut r, lo, hi);
    // 上が空気で、下がソウルサンドか上の面が固いブロック（基本の列なのでネザーラックなど、溶岩・空気でないもの）
    let col = g.dim.base_column(x, z, g.dim.min_y, y);
    let at = |yy: i32| col.get((yy - g.dim.min_y) as usize).copied().unwrap_or(AIR);
    while y > g.sea_level {
        let cur = at(y);
        y -= 1;
        let below = at(y);
        use super::super::blocks::{LAVA, WATER};
        if cur == AIR && below != AIR && below != LAVA && below != WATER {
            break;
        }
    }
    if y <= g.sea_level {
        return None;
    }
    let pos = [x, y, z];
    let ro = rot(&mut r);
    let name = format!("nether_fossils/fossil_{}", r.next_int(14) + 1);
    let set = Settings { rot: ro, mirror: 0, pivot: [0, 0, 0], waterlog: false };
    let p = TPiece::new(&name, pos, set, TK::NetherFossil, g)?;
    Some((vec![Box::new(p)], pos))
}

pub fn igloo(g: &Gen) -> Option<(Vec<Box<dyn Piece>>, [i32; 3])> {
    let (x0, z0) = (g.cx * 16, g.cz * 16);
    let stub = [x0 + 8, g.dim.base_height(x0 + 8, z0 + 8) - 1, z0 + 8];
    let mut r = large_feature_rand(g.seed, g.cx, g.cz);
    let ro = rot(&mut r);
    let mk = |name: &str, off: [i32; 3], pivot: [i32; 3], depth: i32, top: bool| {
        let set = Settings { rot: ro, mirror: 0, pivot, waterlog: false };
        TPiece::new(name, [x0 + off[0], 90 + off[1] - depth, z0 + off[2]], set, TK::Igloo { top }, g)
    };
    let mut out: Vec<Box<dyn Piece>> = vec![];
    if r.next_double() < 0.5 {
        let depth = r.next_int(8) + 4;
        out.push(Box::new(mk("igloo/bottom", [0, -3, -2], [3, 6, 7], depth * 3, false)?));
        for i in 0..depth - 1 {
            out.push(Box::new(mk("igloo/middle", [2, -3, 4], [1, 3, 1], i * 3, false)?));
        }
    }
    out.push(Box::new(mk("igloo/top", [0, 0, 0], [3, 5, 5], 0, true)?));
    Some((out, stub))
}

const SHIP_BEACHED: [&str; 11] = [
    "with_mast",
    "sideways_full",
    "sideways_fronthalf",
    "sideways_backhalf",
    "rightsideup_full",
    "rightsideup_fronthalf",
    "rightsideup_backhalf",
    "with_mast_degraded",
    "rightsideup_full_degraded",
    "rightsideup_fronthalf_degraded",
    "rightsideup_backhalf_degraded",
];
const SHIP_OCEAN: [&str; 20] = [
    "with_mast",
    "upsidedown_full",
    "upsidedown_fronthalf",
    "upsidedown_backhalf",
    "sideways_full",
    "sideways_fronthalf",
    "sideways_backhalf",
    "rightsideup_full",
    "rightsideup_fronthalf",
    "rightsideup_backhalf",
    "with_mast_degraded",
    "upsidedown_full_degraded",
    "upsidedown_fronthalf_degraded",
    "upsidedown_backhalf_degraded",
    "sideways_full_degraded",
    "sideways_fronthalf_degraded",
    "sideways_backhalf_degraded",
    "rightsideup_full_degraded",
    "rightsideup_fronthalf_degraded",
    "rightsideup_backhalf_degraded",
];

pub fn shipwreck(g: &Gen) -> Option<(Vec<Box<dyn Piece>>, [i32; 3])> {
    let beached = g.json["is_beached"].as_bool().unwrap_or(false);
    let (x0, z0) = (g.cx * 16, g.cz * 16);
    let stub = [x0 + 8, g.dim.base_height_hm(x0 + 8, z0 + 8, !beached) - 1, z0 + 8];
    let mut r = large_feature_rand(g.seed, g.cx, g.cz);
    let ro = rot(&mut r);
    let list: &[&str] = if beached { &SHIP_BEACHED } else { &SHIP_OCEAN };
    let name = format!("shipwreck/{}", list[r.next_int(list.len() as i32) as usize]);
    let set = Settings { rot: ro, mirror: 0, pivot: [4, 0, 15], waterlog: true };
    let p = TPiece::new(&name, [x0, 90, z0], set, TK::Shipwreck { beached }, g)?;
    Some((vec![Box::new(p)], stub))
}

const WARM_RUINS: [&str; 8] = ["warm_1", "warm_2", "warm_3", "warm_4", "warm_5", "warm_6", "warm_7", "warm_8"];
const BIG_WARM: [&str; 4] = ["big_warm_4", "big_warm_5", "big_warm_6", "big_warm_7"];
const COLD_N: [&str; 8] = ["1", "2", "3", "4", "5", "6", "7", "8"];
const BIG_COLD_N: [&str; 4] = ["1", "2", "3", "8"];

pub fn ocean_ruin(g: &Gen) -> Option<(Vec<Box<dyn Piece>>, [i32; 3])> {
    let warm = g.json["biome_temp"].as_str() == Some("warm");
    let large_p = g.json["large_probability"].as_f64().unwrap_or(0.3) as f32;
    let cluster_p = g.json["cluster_probability"].as_f64().unwrap_or(0.9) as f32;
    let (x0, z0) = (g.cx * 16, g.cz * 16);
    let stub = [x0 + 8, g.dim.base_height_hm(x0 + 8, z0 + 8, true) - 1, z0 + 8];
    let mut r = large_feature_rand(g.seed, g.cx, g.cz);
    let pos = [x0, 90, z0];
    let ro = rot(&mut r);
    let mut out: Vec<Box<dyn Piece>> = vec![];
    let large = r.next_float() <= large_p;
    let integrity = if large { 0.9 } else { 0.8 };
    ruin_piece(&mut out, &mut r, g, pos, ro, warm, large, integrity)?;
    if large && r.next_float() <= cluster_p {
        // addClusterRuins
        let corner = templ::transform([15, 0, 15], 0, ro, [0, 0, 0]);
        let pc = [corner[0] + pos[0], 90, corner[2] + pos[2]];
        let parent = BB::new(pos[0], 90, pos[2], pc[0], 90, pc[2]);
        let o = [pos[0].min(pc[0]), 90, pos[2].min(pc[2])];
        let mut all: Vec<[i32; 3]> = vec![];
        let ranges = [((-16, 1, 8), (16, 1, 7)), ((-16, 1, 8), (0, 1, 7)), ((-16, 1, 8), (-16, 4, 8)), ((0, 1, 7), (16, 1, 7)), ((0, 1, 7), (-16, 4, 6)), ((16, 1, 7), (16, 3, 8)), ((16, 1, 7), (0, 1, 7)), ((16, 1, 7), (-16, 4, 8))];
        for ((bx, ax, bxx), (bz, az, bzz)) in ranges {
            let dx = bx + between(&mut r, ax, bxx);
            let dz = bz + between(&mut r, az, bzz);
            all.push([o[0] + dx, 90, o[2] + dz]);
        }
        let n = between(&mut r, 4, 8);
        for _ in 0..n {
            if all.is_empty() {
                continue;
            }
            let idx = r.next_int(all.len() as i32) as usize;
            let p = all.remove(idx);
            let nr = rot(&mut r);
            let c = templ::transform([5, 0, 6], 0, nr, [0, 0, 0]);
            let next = BB::new(p[0], p[1], p[2], c[0] + p[0], c[1] + p[1], c[2] + p[2]);
            if !next.intersects(&parent) {
                ruin_piece(&mut out, &mut r, g, p, nr, warm, false, 0.8)?;
            }
        }
    }
    Some((out, stub))
}

#[allow(clippy::too_many_arguments)]
fn ruin_piece(out: &mut Vec<Box<dyn Piece>>, r: &mut Legacy, g: &Gen, pos: [i32; 3], ro: u8, warm: bool, large: bool, integrity: f32) -> Option<()> {
    let set = Settings { rot: ro, mirror: 0, pivot: [0, 0, 0], waterlog: true };
    let mk = |name: String, integ: f32| TPiece::new(&name, pos, set, TK::OceanRuin { large, integrity: integ, warm }, g);
    if warm {
        let name = if large { BIG_WARM[r.next_int(4) as usize] } else { WARM_RUINS[r.next_int(8) as usize] };
        out.push(Box::new(mk(format!("underwater_ruin/{name}"), integrity)?));
    } else {
        let n: &[&str] = if large { &BIG_COLD_N } else { &COLD_N };
        let i = n[r.next_int(n.len() as i32) as usize];
        let b = if large { "big_" } else { "" };
        out.push(Box::new(mk(format!("underwater_ruin/{b}brick_{i}"), integrity)?));
        out.push(Box::new(mk(format!("underwater_ruin/{b}cracked_{i}"), 0.7)?));
        out.push(Box::new(mk(format!("underwater_ruin/{b}mossy_{i}"), 0.5)?));
    }
    Some(())
}

/// 処理で変わる先（起動時に登録する）
pub fn extra_states(s: &S) -> Vec<S> {
    super::portal::extra_states(s)
}

/// 処理・印で置く決まった状態（起動時に登録する）
pub fn fixed_states() -> Vec<&'static str> {
    let mut v: Vec<&'static str> = super::portal::fixed_states().to_vec();
    v.extend_from_slice(&[
        "minecraft:air",
        "minecraft:water[level=0]",
        "minecraft:snow_block",
        "minecraft:suspicious_sand[dusted=0]",
        "minecraft:suspicious_gravel[dusted=0]",
        "minecraft:chest[facing=north,type=single,waterlogged=false]",
        "minecraft:chest[facing=north,type=single,waterlogged=true]",
        // ネザーの化石の乾いたガスト（向きは乱数）
        "minecraft:dried_ghast[facing=north,hydration=0,waterlogged=false]",
        "minecraft:dried_ghast[facing=east,hydration=0,waterlogged=false]",
        "minecraft:dried_ghast[facing=south,hydration=0,waterlogged=false]",
        "minecraft:dried_ghast[facing=west,hydration=0,waterlogged=false]",
    ]);
    v
}

/// BlockRotProcessor（位置の乱数で integrity より大きければ置かない）
struct Rot(f32);

impl Proc for Rot {
    fn process(&self, _t: &Table, _lv: &dyn Level, _rel: [i32; 3], pos: [i32; 3], st: usize) -> Option<usize> {
        let mut r = Legacy::new(super::super::rand::pos_seed(pos[0], pos[1], pos[2]));
        if r.next_float() <= self.0 { Some(st) } else { None }
    }
}

/// CappedProcessor(RuleProcessor(砂 → 怪しげな砂), 5)。どれを変えるかは型の位置の乱数で混ぜて決める
struct Archy {
    from: &'static str,
    to: usize,
    seed: i64,
}

impl Proc for Archy {
    fn process(&self, _t: &Table, _lv: &dyn Level, _rel: [i32; 3], _pos: [i32; 3], st: usize) -> Option<usize> {
        Some(st)
    }
    fn whole(&self) -> bool {
        true
    }
    fn finalize(&self, t: &Table, _lv: &dyn Level, origin: [i32; 3], list: &mut [Info], _tpl: &tp::Template) {
        if list.is_empty() {
            return;
        }
        let mut r = Positional::from_seed_legacy(self.seed).at(origin[0], origin[1], origin[2]);
        let max = 5.min(list.len());
        let mut idx: Vec<usize> = (0..list.len()).collect();
        for i in (2..=idx.len()).rev() {
            let j = JRand::next_int(&mut r, i as i32) as usize;
            idx.swap(i - 1, j);
        }
        let mut n = 0;
        for i in idx {
            if n >= max {
                break;
            }
            if t.states[list[i].state].name == self.from {
                list[i].state = self.to;
                n += 1;
            }
        }
    }
}

impl Piece for TPiece {
    fn core(&self) -> &Core {
        &self.core
    }
    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn place(&self, p: &mut Put, r: &mut Wg, _reference: [i32; 3]) {
        let t = &p.st.tpl;
        let tpl = self.tpl();
        let chunk = p.chunk;
        let mut pos = self.pos;
        let s = self.set;
        match self.k {
            TK::Igloo { top } => {
                let off = if top { [0, 0, 0] } else if self.name.ends_with("middle") { [2, -3, 4] } else { [0, -3, -2] };
                let e = templ::transform([3 - off[0], 0, -off[2]], 0, s.rot, s.pivot);
                let h = p.lv.height_far(Heightmap::WorldSurface, pos[0] + e[0], pos[2] + e[2]);
                pos[1] += h - 90 - 1;
                let list = templ::process(t, &*p.lv, self.name, pos, &s, &[&templ::STRUCTURE_BLOCK], &chunk);
                templ::put_blocks(t, p.lv, &chunk, &s, &list, tpl, r);
                // 型のエンティティ（地下室の村人・村人ゾンビ）。placeEntities: このチャンクの中だけ
                for te in &tpl.entities {
                    let id = &te.id;
                    // チャンクの中かはブロックの位置を回して見る（Java と同じ）。置く位置は細かい位置を回す
                    let bp = templ::transform(te.block, s.mirror, s.rot, s.pivot);
                    let f = templ::transform_f(te.pos, s.mirror, s.rot, s.pivot);
                    let w = [f[0] + pos[0] as f64, f[1] + pos[1] as f64, f[2] + pos[2] as f64];
                    // 向き: Entity.rotate（イグルーは鏡写しにしない）
                    let yaw = (te.yaw + (s.rot & 3) as f32 * 90.0).rem_euclid(360.0);
                    if chunk.inside(bp[0] + pos[0], bp[1] + pos[1], bp[2] + pos[2]) {
                        let id: &'static str = match id.as_str() {
                            "minecraft:villager" => "minecraft:villager_v2",
                            "minecraft:zombie_villager" => "minecraft:zombie_villager_v2",
                            _ => continue,
                        };
                        p.lv.add_entity(Ent { id, pos: [w[0] as f32, w[1] as f32, w[2] as f32], yaw, loot: None, extra: None });
                    }
                }
                for (m, meta) in templ::data_markers(tpl, pos, &s, &chunk) {
                    if meta == "chest" {
                        p.lv.set(m[0], m[1], m[2], AIR);
                        if p.lv.reg().name(p.lv.get(m[0], m[1] - 1, m[2])) == "minecraft:chest" {
                            let seed = r.next_long();
                            p.lv.add_be([m[0], m[1] - 1, m[2]], Be::Chest { loot: "loot_tables/chests/igloo_chest.json", seed });
                        }
                    }
                }
                templ::jigsaws(t, p.lv, tpl, pos, &s, &chunk);
                if top {
                    let d = templ::transform([3, 0, 5], 0, s.rot, s.pivot);
                    let tdp = [pos[0] + d[0], pos[1] + d[1], pos[2] + d[2]];
                    let below = p.lv.get(tdp[0], tdp[1] - 1, tdp[2]);
                    if !p.lv.is_air(below) && p.lv.reg().name(below) != "minecraft:ladder" && chunk.inside(tdp[0], tdp[1], tdp[2]) {
                        let snow = t.find_str("minecraft:snow_block").map(|i| t.id(i, 0, 0)).unwrap_or(AIR);
                        p.lv.set(tdp[0], tdp[1], tdp[2], snow);
                    }
                }
            }
            TK::Shipwreck { beached } => {
                let hm = if beached { Heightmap::WorldSurface } else { Heightmap::OceanFloor };
                let (sx, sz) = (tpl.size[0], tpl.size[2]);
                let (mut min_y, mut mean) = (i32::MAX, 0i64);
                for z in pos[2]..pos[2] + sz {
                    for x in pos[0]..pos[0] + sx {
                        let h = p.lv.height_far(hm, x, z);
                        mean += h as i64;
                        min_y = min_y.min(h);
                    }
                }
                mean /= (sx * sz).max(1) as i64;
                // 浜の難破船は高さを乱数で下げる（最初に飾ったチャンクの乱数。始まりのチャンクとする）
                pos[1] = if beached { min_y - tpl.size[1] / 2 - self.start_rand().next_int_bound(3) } else { mean as i32 };
                let list = templ::process(t, &*p.lv, self.name, pos, &s, &[&templ::STRUCTURE_AND_AIR], &chunk);
                templ::put_blocks(t, p.lv, &chunk, &s, &list, tpl, r);
                for (m, meta) in templ::data_markers(tpl, pos, &s, &chunk) {
                    let loot = match meta.as_str() {
                        "map_chest" => "loot_tables/chests/shipwreck.json",
                        "treasure_chest" => "loot_tables/chests/shipwrecktreasure.json",
                        "supply_chest" => "loot_tables/chests/shipwrecksupply.json",
                        _ => continue,
                    };
                    let b = [m[0], m[1] - 1, m[2]];
                    if p.lv.reg().name(p.lv.get(b[0], b[1], b[2])).ends_with("chest") {
                        let seed = r.next_long();
                        p.lv.add_be(b, Be::Chest { loot, seed });
                    }
                }
            }
            TK::NetherFossil => {
                // BlockIgnoreProcessor.STRUCTURE_AND_AIR。型の全部を書くが、残るのはこのチャンクの分だけ
                let list = templ::process(t, &*p.lv, self.name, pos, &s, &[&templ::STRUCTURE_AND_AIR], &chunk);
                templ::put_blocks(t, p.lv, &chunk, &s, &list, tpl, r);
                // placeDriedGhast: 種の位置の乱数（型の箱の真ん中）で半分の確率、箱の底の空気に
                let bb = self.core.bb;
                let c = bb.center();
                let mut pr = Positional::from_seed_legacy(self.seed).at(c[0], c[1], c[2]);
                if pr.next_float() < 0.5 {
                    let x = bb.x0 + pr.next_int(bb.x1 - bb.x0 + 1);
                    let y = bb.y0;
                    let z = bb.z0 + pr.next_int(bb.z1 - bb.z0 + 1);
                    if chunk.inside(x, y, z) && p.lv.is_air(p.lv.get(x, y, z)) {
                        let face = ["north", "east", "south", "west"][pr.next_int(4) as usize];
                        if let Some(i) = t.find_str(&format!("minecraft:dried_ghast[facing={face},hydration=0,waterlogged=false]")) {
                            p.lv.set(x, y, z, t.id(i, 0, 0));
                        }
                    }
                }
            }
            TK::OceanRuin { large, integrity, warm } => {
                pos[1] = p.lv.height_far(Heightmap::OceanFloor, pos[0], pos[2]);
                let c = templ::transform([tpl.size[0] - 1, 0, tpl.size[2] - 1], 0, s.rot, [0, 0, 0]);
                let corner = [c[0] + pos[0], pos[1], c[2] + pos[2]];
                pos[1] = ruin_height(&*p.lv, pos, corner, chunk.y0 - 1);
                let (from, to, loot) = if warm {
                    ("minecraft:sand", "minecraft:suspicious_sand[dusted=0]", "loot_tables/entities/warm_ocean_ruins_brushable_block.json")
                } else {
                    ("minecraft:gravel", "minecraft:suspicious_gravel[dusted=0]", "loot_tables/entities/cold_ocean_ruins_brushable_block.json")
                };
                let to = t.find_str(to).unwrap_or(0);
                let archy = Archy { from, to, seed: self.seed };
                let list = templ::process(t, &*p.lv, self.name, pos, &s, &[&Rot(integrity), &templ::STRUCTURE_AND_AIR, &archy], &chunk);
                templ::put_blocks(t, p.lv, &chunk, &s, &list, tpl, r);
                for inf in &list {
                    if inf.state == to && chunk.inside(inf.pos[0], inf.pos[1], inf.pos[2]) {
                        let mut lr = Legacy::new(super::super::rand::pos_seed(inf.pos[0], inf.pos[1], inf.pos[2]));
                        p.lv.add_be(inf.pos, Be::Loot { id: "BrushableBlock", loot, seed: lr.next_long() });
                    }
                }
                for (m, meta) in templ::data_markers(tpl, pos, &s, &chunk) {
                    if meta == "chest" {
                        let here = p.lv.get(m[0], m[1], m[2]);
                        let wet = p.lv.reg().name(here) == "minecraft:water" || p.lv.reg().prop(here, "waterlogged") == Some("true");
                        let st = t.find_str(if wet { "minecraft:chest[facing=north,type=single,waterlogged=true]" } else { "minecraft:chest[facing=north,type=single,waterlogged=false]" }).unwrap_or(0);
                        p.lv.set(m[0], m[1], m[2], t.id(st, 0, 0));
                        let seed = r.next_long();
                        let loot = if large { "loot_tables/chests/underwater_ruin_big.json" } else { "loot_tables/chests/underwater_ruin_small.json" };
                        p.lv.add_be(m, Be::Chest { loot, seed });
                    } else if meta == "drowned" {
                        let b = if m[1] > self.sea_level { AIR } else { super::super::blocks::WATER };
                        p.lv.set(m[0], m[1], m[2], b);
                    }
                }
            }
        }
    }
}

/// OceanRuinPiece.getHeight（下が空気・水・氷のあいだ下がって、低い所が多ければ下げる）
fn ruin_height(lv: &dyn Level, pos: [i32; 3], corner: [i32; 3], min_y: i32) -> i32 {
    let mut new_y = pos[1];
    let mut lowest = 512;
    let top = new_y - 1;
    let mut area = 0;
    let (x0, x1) = (pos[0].min(corner[0]), pos[0].max(corner[0]));
    let (z0, z1) = (pos[2].min(corner[2]), pos[2].max(corner[2]));
    for x in x0..=x1 {
        for z in z0..=z1 {
            let mut fy = pos[1] - 1;
            loop {
                let b = lv.get_far(x, fy, z);
                let nm = lv.reg().name(b);
                let open = lv.is_air(b) || nm == "minecraft:water" || lv.reg().prop(b, "waterlogged") == Some("true") || matches!(nm, "minecraft:ice" | "minecraft:packed_ice" | "minecraft:blue_ice" | "minecraft:frosted_ice");
                if !(open && fy > min_y + 1) {
                    break;
                }
                fy -= 1;
            }
            lowest = lowest.min(fy);
            if fy < top - 2 {
                area += 1;
            }
        }
    }
    let width = (pos[0] - corner[0]).abs();
    if top - lowest > 2 && area > width - 2 {
        new_y = lowest + 1;
    }
    new_y
}
