//! 1 つ（か少し）の部品の構造物（Java の SinglePieceStructure・ScatteredFeaturePiece と、その仲間）。
//!
//! - ピラミッド（DesertPyramidStructure・DesertPyramidPiece）: 置いたあとの怪しげな砂（afterPlace）も。
//! - ジャングルの寺院（JungleTempleStructure・JungleTemplePiece）: 発射装置の罠と隠し部屋。
//!
//! 高さ（heightPosition）は Java では最初に飾ったチャンクで決まり、部品に覚える。karo はチャンクを作る順が違うので、
//! 「始まりのチャンクを最初に飾った」として、始まりのチャンクの飾りの乱数で決める（同じ構造物がチャンクで食い違わない）。

use super::super::rand::{Positional, Rand, Rng};
use super::*;

/// 状態の文字列（起動時に拾って登録する目印）
const fn st(s: &'static str) -> &'static str {
    s
}

impl JRand for Rand {
    fn next_int(&mut self, bound: i32) -> i32 {
        Rng::next_int_bound(self, bound)
    }
    fn next_float(&mut self) -> f32 {
        Rng::next_float(self)
    }
    fn next_bool(&mut self) -> bool {
        Rng::next_bool(self)
    }
    fn next_long(&mut self) -> i64 {
        Rng::next_long(self)
    }
    fn next_double(&mut self) -> f64 {
        Rng::next_double(self)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ty {
    DesertPyramid,
    JungleTemple,
    SwampHut,
    BuriedTreasure,
    Igloo,
    Shipwreck,
    OceanRuin,
    RuinedPortal,
    NetherFossil,
}

impl Ty {
    /// 構造物の type（minecraft: なし）から
    pub fn of(t: &str) -> Option<Ty> {
        Some(match t {
            "desert_pyramid" => Ty::DesertPyramid,
            "jungle_temple" => Ty::JungleTemple,
            "swamp_hut" => Ty::SwampHut,
            "buried_treasure" => Ty::BuriedTreasure,
            "igloo" => Ty::Igloo,
            "shipwreck" => Ty::Shipwreck,
            "ocean_ruin" => Ty::OceanRuin,
            "ruined_portal" => Ty::RuinedPortal,
            "nether_fossil" => Ty::NetherFossil,
            _ => return None,
        })
    }
}

/// 始まりを作るときの材料（Structure.GenerationContext のうち使うもの）
pub struct Gen<'a> {
    pub seed: i64,
    pub cx: i32,
    pub cz: i32,
    pub sea_level: i32,
    pub min_y: i32,
    pub dim: &'a Dimension,
    pub json: &'a Value,
    /// 始まりのチャンクを飾るとき、この構造物に使う乱数の種（setFeatureSeed）
    pub fseed: i64,
    /// 段の中の番号と段（荒廃したポータルは真ん中のチャンクの種を作り直す）
    pub index: usize,
    pub step: usize,
}

impl Gen<'_> {
    /// getFirstOccupiedHeight（WORLD_SURFACE_WG）
    fn first_occupied(&self, x: i32, z: i32) -> i32 {
        self.dim.base_height(x, z) - 1
    }
    /// getLowestY（4 隅の WORLD_SURFACE_WG のいちばん低い所）
    fn lowest_y(&self, x0: i32, z0: i32, sx: i32, sz: i32) -> i32 {
        [(x0, z0), (x0, z0 + sz), (x0 + sx, z0), (x0 + sx, z0 + sz)].iter().map(|&(x, z)| self.first_occupied(x, z)).min().unwrap()
    }
    /// SinglePieceStructure.findGenerationPoint: 4 隅が海面より下なら作らない。始まりはチャンクの真ん中の地表
    fn single_piece(&self, w: i32, d: i32) -> Option<[i32; 3]> {
        let (x0, z0) = (self.cx * 16, self.cz * 16);
        if self.lowest_y(x0, z0, w, d) < self.sea_level {
            return None;
        }
        Some([x0 + 8, self.first_occupied(x0 + 8, z0 + 8), z0 + 8])
    }
}

/// 飾りの種（WorldgenRandom.setDecorationSeed）に、段と番号を足したもの（setFeatureSeed）
pub fn feature_seed(seed: i64, cx: i32, cz: i32, index: usize, step: usize) -> i64 {
    let mut r = Wg::from_seed(seed);
    let a = r.next_long() | 1;
    let b = r.next_long() | 1;
    let dseed = ((cx * 16) as i64).wrapping_mul(a).wrapping_add(((cz * 16) as i64).wrapping_mul(b)) ^ seed;
    dseed.wrapping_add(index as i64).wrapping_add(10000 * step as i64)
}

/// Structure.generate のうち、部品を作るところ。(部品, バイオームを確かめる位置)
pub fn generate(t: Ty, g: &Gen) -> Option<(Vec<Box<dyn Piece>>, [i32; 3])> {
    let mut r = large_feature_rand(g.seed, g.cx, g.cz);
    let (x0, z0) = (g.cx * 16, g.cz * 16);
    let _ = g.min_y;
    let _ = g.json;
    let one = |p: SPiece| -> Vec<Box<dyn Piece>> { vec![Box::new(p)] };
    match t {
        Ty::DesertPyramid => {
            let stub = g.single_piece(21, 21)?;
            let d = Dir::random(&mut r);
            Some((one(SPiece::new(BB::make(x0, 64, z0, d, 21, 15, 21), d, K::Pyramid, g)), stub))
        }
        Ty::JungleTemple => {
            let stub = g.single_piece(12, 15)?;
            let d = Dir::random(&mut r);
            Some((one(SPiece::new(BB::make(x0, 64, z0, d, 12, 10, 15), d, K::Jungle, g)), stub))
        }
        Ty::SwampHut => {
            // onTopOfChunkCenter（海面の確かめなし）
            let stub = [x0 + 8, g.first_occupied(x0 + 8, z0 + 8), z0 + 8];
            let d = Dir::random(&mut r);
            Some((one(SPiece::new(BB::make(x0, 64, z0, d, 7, 7, 9), d, K::SwampHut, g)), stub))
        }
        Ty::BuriedTreasure => {
            // onTopOfChunkCenter(OCEAN_FLOOR_WG)。宝箱は (9, 90, 9) から下へ探す
            let stub = [x0 + 8, g.dim.base_height_hm(x0 + 8, z0 + 8, true) - 1, z0 + 8];
            let (x, z) = (x0 + 9, z0 + 9);
            let p = SPiece { core: Core::new(BB::new(x, 90, z, x, 90, z), None, 0), k: K::Buried, seed: g.seed, fseed: g.fseed };
            Some((one(p), stub))
        }
        Ty::Igloo => super::templated::igloo(g),
        Ty::Shipwreck => super::templated::shipwreck(g),
        Ty::OceanRuin => super::templated::ocean_ruin(g),
        Ty::RuinedPortal => super::portal::generate(g, g.index, g.step),
        Ty::NetherFossil => super::templated::nether_fossil(g),
    }
}

enum K {
    Pyramid,
    Jungle,
    SwampHut,
    Buried,
}

pub struct SPiece {
    core: Core,
    k: K,
    seed: i64,
    fseed: i64,
}

impl SPiece {
    fn new(bb: BB, d: Dir, k: K, g: &Gen) -> Self {
        SPiece { core: Core::new(bb, Some(d), 0), k, seed: g.seed, fseed: g.fseed }
    }

    /// 始まりのチャンクを飾るときの乱数（その最初の数で高さのずれを決める）
    fn start_rand(&self) -> Wg {
        let mut r = Wg::from_seed(0);
        r.set_seed(self.fseed);
        r
    }

    /// updateHeightPositionToLowestGroundHeight: 箱の全部の柱の MOTION_BLOCKING_NO_LEAVES のいちばん低い所
    fn lowest_ground(&self, lv: &dyn Level) -> i32 {
        let bb = self.core.bb;
        let mut m = i32::MAX;
        for z in bb.z0..=bb.z1 {
            for x in bb.x0..=bb.x1 {
                m = m.min(lv.height(Heightmap::MotionNoLeaves, x, z));
            }
        }
        m
    }

    /// updateAverageGroundHeight: 箱のうちこのチャンクの柱の平均（無ければ置かない）
    fn average_ground(&self, lv: &dyn Level, chunk: &BB) -> Option<i32> {
        let bb = self.core.bb;
        let (mut total, mut count) = (0i32, 0i32);
        for z in bb.z0..=bb.z1 {
            for x in bb.x0..=bb.x1 {
                if chunk.inside(x, 64, z) {
                    total += lv.height(Heightmap::MotionNoLeaves, x, z);
                    count += 1;
                }
            }
        }
        if count == 0 { None } else { Some(total / count) }
    }

    /// 高さを合わせた部品の位置
    fn moved(&self, y0: i32) -> Core {
        let mut c = self.core.clone();
        let dy = y0 - c.bb.y0;
        c.bb.mv(0, dy, 0);
        c
    }
}

/// createDispenser
fn dispenser(p: &mut Put, r: &mut Wg, x: i32, y: i32, z: i32, s: &'static str, loot: &'static str) -> bool {
    let [a, b, c] = p.c.world(x, y, z);
    if !p.chunk.inside(a, b, c) || p.lv.reg().name(p.lv.get(a, b, c)) == "minecraft:dispenser" {
        return false;
    }
    p.put(s, x, y, z);
    let seed = r.next_long();
    p.lv.add_be([a, b, c], Be::Loot { id: "Dispenser", loot, seed });
    true
}

const AIR: &str = st("air");
const SAND: &str = st("sand");
const SANDSTONE: &str = st("sandstone");
const CUT: &str = st("cut_sandstone");
const CHISELED: &str = st("chiseled_sandstone");
const ORANGE: &str = st("orange_terracotta");
const BLUE: &str = st("blue_terracotta");
const SUS_SAND: &str = st("suspicious_sand");

impl Piece for SPiece {
    fn core(&self) -> &Core {
        &self.core
    }
    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn place(&self, p: &mut Put, r: &mut Wg, _reference: [i32; 3]) {
        match self.k {
            K::Pyramid => {
                // -random.nextInt(3) は毎回引く。高さは始まりのチャンクで引いた数で決める
                r.next_int_bound(3);
                let off = -self.start_rand().next_int_bound(3);
                let c = self.moved(self.lowest_ground(&*p.lv) + off);
                let mut q = Put { c: &c, lv: &mut *p.lv, chunk: p.chunk, st: p.st, keep: p.keep };
                self.pyramid(&mut q, r);
            }
            K::Jungle => {
                let Some(h) = self.average_ground(&*p.lv, &p.chunk) else { return };
                let c = self.moved(h);
                let mut q = Put { c: &c, lv: &mut *p.lv, chunk: p.chunk, st: p.st, keep: p.keep };
                jungle(&mut q, r);
            }
            K::SwampHut => {
                let Some(h) = self.average_ground(&*p.lv, &p.chunk) else { return };
                let c = self.moved(h);
                let mut q = Put { c: &c, lv: &mut *p.lv, chunk: p.chunk, st: p.st, keep: p.keep };
                swamp_hut(&mut q);
            }
            K::Buried => buried(p, r),
        }
    }
}

// ---- ピラミッド ----

impl SPiece {
    fn pyramid(&self, p: &mut Put, r: &mut Wg) {
        let (w, d) = (21, 21);
        // WorldGenRegion.getRandom()（飾るチャンクの位置から）
        let mut lr = Positional::from_seed(self.seed).from_hash("minecraft:worldgen_region_random").fork_positional().at(p.chunk.x0, 0, p.chunk.z0);
        p.fill(0, -4, 0, w - 1, 0, d - 1, SANDSTONE, SANDSTONE, false);
        for pos in 1..=9 {
            p.fill(pos, pos, pos, w - 1 - pos, pos, d - 1 - pos, SANDSTONE, SANDSTONE, false);
            p.fill(pos + 1, pos, pos + 1, w - 2 - pos, pos, d - 2 - pos, AIR, AIR, false);
        }
        for x in 0..w {
            for z in 0..d {
                p.column_down(SANDSTONE, x, -5, z);
            }
        }
        let north = st("sandstone_stairs[facing=north]");
        let south = st("sandstone_stairs[facing=south]");
        let east = st("sandstone_stairs[facing=east]");
        let west = st("sandstone_stairs[facing=west]");
        p.fill(0, 0, 0, 4, 9, 4, SANDSTONE, AIR, false);
        p.fill(1, 10, 1, 3, 10, 3, SANDSTONE, SANDSTONE, false);
        p.put(north, 2, 10, 0);
        p.put(south, 2, 10, 4);
        p.put(east, 0, 10, 2);
        p.put(west, 4, 10, 2);
        p.fill(w - 5, 0, 0, w - 1, 9, 4, SANDSTONE, AIR, false);
        p.fill(w - 4, 10, 1, w - 2, 10, 3, SANDSTONE, SANDSTONE, false);
        p.put(north, w - 3, 10, 0);
        p.put(south, w - 3, 10, 4);
        p.put(east, w - 5, 10, 2);
        p.put(west, w - 1, 10, 2);
        p.fill(8, 0, 0, 12, 4, 4, SANDSTONE, AIR, false);
        p.fill(9, 1, 0, 11, 3, 4, AIR, AIR, false);
        p.put(CUT, 9, 1, 1);
        p.put(CUT, 9, 2, 1);
        p.put(CUT, 9, 3, 1);
        p.put(CUT, 10, 3, 1);
        p.put(CUT, 11, 3, 1);
        p.put(CUT, 11, 2, 1);
        p.put(CUT, 11, 1, 1);
        p.fill(4, 1, 1, 8, 3, 3, SANDSTONE, AIR, false);
        p.fill(4, 1, 2, 8, 2, 2, AIR, AIR, false);
        p.fill(12, 1, 1, 16, 3, 3, SANDSTONE, AIR, false);
        p.fill(12, 1, 2, 16, 2, 2, AIR, AIR, false);
        p.fill(5, 4, 5, w - 6, 4, d - 6, SANDSTONE, SANDSTONE, false);
        p.fill(9, 4, 9, 11, 4, 11, AIR, AIR, false);
        p.fill(8, 1, 8, 8, 3, 8, CUT, CUT, false);
        p.fill(12, 1, 8, 12, 3, 8, CUT, CUT, false);
        p.fill(8, 1, 12, 8, 3, 12, CUT, CUT, false);
        p.fill(12, 1, 12, 12, 3, 12, CUT, CUT, false);
        p.fill(1, 1, 5, 4, 4, 11, SANDSTONE, SANDSTONE, false);
        p.fill(w - 5, 1, 5, w - 2, 4, 11, SANDSTONE, SANDSTONE, false);
        p.fill(6, 7, 9, 6, 7, 11, SANDSTONE, SANDSTONE, false);
        p.fill(w - 7, 7, 9, w - 7, 7, 11, SANDSTONE, SANDSTONE, false);
        p.fill(5, 5, 9, 5, 7, 11, CUT, CUT, false);
        p.fill(w - 6, 5, 9, w - 6, 7, 11, CUT, CUT, false);
        p.put(AIR, 5, 5, 10);
        p.put(AIR, 5, 6, 10);
        p.put(AIR, 6, 6, 10);
        p.put(AIR, w - 6, 5, 10);
        p.put(AIR, w - 6, 6, 10);
        p.put(AIR, w - 7, 6, 10);
        p.fill(2, 4, 4, 2, 6, 4, AIR, AIR, false);
        p.fill(w - 3, 4, 4, w - 3, 6, 4, AIR, AIR, false);
        p.put(north, 2, 4, 5);
        p.put(north, 2, 3, 4);
        p.put(north, w - 3, 4, 5);
        p.put(north, w - 3, 3, 4);
        p.fill(1, 1, 3, 2, 2, 3, SANDSTONE, SANDSTONE, false);
        p.fill(w - 3, 1, 3, w - 2, 2, 3, SANDSTONE, SANDSTONE, false);
        p.put(SANDSTONE, 1, 1, 2);
        p.put(SANDSTONE, w - 2, 1, 2);
        let slab = st("sandstone_slab[type=bottom]");
        p.put(slab, 1, 2, 2);
        p.put(slab, w - 2, 2, 2);
        p.put(west, 2, 1, 2);
        p.put(east, w - 3, 1, 2);
        p.fill(4, 3, 5, 4, 3, 17, SANDSTONE, SANDSTONE, false);
        p.fill(w - 5, 3, 5, w - 5, 3, 17, SANDSTONE, SANDSTONE, false);
        p.fill(3, 1, 5, 4, 2, 16, AIR, AIR, false);
        p.fill(w - 6, 1, 5, w - 5, 2, 16, AIR, AIR, false);
        for z in (5..=17).step_by(2) {
            p.put(CUT, 4, 1, z);
            p.put(CHISELED, 4, 2, z);
            p.put(CUT, w - 5, 1, z);
            p.put(CHISELED, w - 5, 2, z);
        }
        for (x, z) in [(10, 7), (10, 8), (9, 9), (11, 9), (8, 10), (12, 10), (7, 10), (13, 10), (9, 11), (11, 11), (10, 12), (10, 13)] {
            p.put(ORANGE, x, 0, z);
        }
        p.put(BLUE, 10, 0, 10);
        for x in [0, w - 1] {
            for (y, a, b, c) in [(2, CUT, ORANGE, CUT), (3, CUT, ORANGE, CUT), (4, ORANGE, CHISELED, ORANGE), (5, CUT, ORANGE, CUT), (6, ORANGE, CHISELED, ORANGE), (7, ORANGE, ORANGE, ORANGE), (8, CUT, CUT, CUT)] {
                p.put(a, x, y, 1);
                p.put(b, x, y, 2);
                p.put(c, x, y, 3);
            }
        }
        for x in [2, w - 3] {
            for (y, a, b, c) in [(2, CUT, ORANGE, CUT), (3, CUT, ORANGE, CUT), (4, ORANGE, CHISELED, ORANGE), (5, CUT, ORANGE, CUT), (6, ORANGE, CHISELED, ORANGE), (7, ORANGE, ORANGE, ORANGE), (8, CUT, CUT, CUT)] {
                p.put(a, x - 1, y, 0);
                p.put(b, x, y, 0);
                p.put(c, x + 1, y, 0);
            }
        }
        p.fill(8, 4, 0, 12, 6, 0, CUT, CUT, false);
        p.put(AIR, 8, 6, 0);
        p.put(AIR, 12, 6, 0);
        p.put(ORANGE, 9, 5, 0);
        p.put(CHISELED, 10, 5, 0);
        p.put(ORANGE, 11, 5, 0);
        p.fill(8, -14, 8, 12, -11, 12, CUT, CUT, false);
        p.fill(8, -10, 8, 12, -10, 12, CHISELED, CHISELED, false);
        p.fill(8, -9, 8, 12, -9, 12, CUT, CUT, false);
        p.fill(8, -8, 8, 12, -1, 12, SANDSTONE, SANDSTONE, false);
        p.fill(9, -11, 9, 11, -1, 11, AIR, AIR, false);
        p.put(st("stone_pressure_plate"), 10, -11, 10);
        p.fill(9, -13, 9, 11, -13, 11, st("tnt"), AIR, false);
        for (ax, az, cx, cz) in [(8, 10, 7, 10), (12, 10, 13, 10), (10, 8, 10, 7), (10, 12, 10, 13)] {
            p.put(AIR, ax, -11, az);
            p.put(AIR, ax, -10, az);
            p.put(CHISELED, cx, -10, cz);
            p.put(CUT, cx, -11, cz);
        }
        for dir in Dir::HORIZONTAL {
            let (sx, sz) = dir.step();
            p.chest(r, 10 + sx * 2, -11, 10 + sz * 2, "loot_tables/chests/desert_pyramid.json");
        }
        // addCellar（地下の部屋。真ん中 (16, -4, 13)）
        let (x, y, z) = (16, -4, 13);
        let ccw = st("sandstone_stairs[facing=west]");
        p.put(ccw, 13, -1, 17);
        p.put(ccw, 14, -2, 17);
        p.put(ccw, 15, -3, 17);
        let variant = Rng::next_bool(&mut lr);
        for dx in -4..=0 {
            p.put(SAND, x + dx, y + 4, z + 4);
        }
        p.put(SAND, x - 2, y + 3, z + 4);
        p.put(if variant { SAND } else { SANDSTONE }, x - 1, y + 3, z + 4);
        p.put(if !variant { SAND } else { SANDSTONE }, x, y + 3, z + 4);
        p.put(SAND, x - 1, y + 2, z + 4);
        p.put(SANDSTONE, x, y + 2, z + 4);
        p.put(SAND, x, y + 1, z + 4);
        // addCellarRoom
        for (yy, s) in [(y + 1, CUT), (y + 2, CHISELED), (-1, CUT)] {
            p.fill(x - 3, yy, z - 3, x - 3, yy, z + 2, s, s, true);
            p.fill(x + 3, yy, z - 3, x + 3, yy, z + 2, s, s, true);
            p.fill(x - 3, yy, z - 3, x + 3, yy, z - 2, s, s, true);
            p.fill(x - 3, yy, z + 3, x + 3, yy, z + 3, s, s, true);
        }
        let mut sand: Vec<[i32; 3]> = vec![];
        for yy in y + 1..=y + 3 {
            for xx in x - 2..=x + 2 {
                for zz in z - 2..=z + 2 {
                    sand.push(p.c.world(xx, yy, zz));
                }
            }
        }
        // placeCollapsedRoof（崩れた天井: 3 割が砂岩、ほかは砂）
        let (x0, y0, z0, x1, z1) = (x - 2, y + 4, z - 2, x + 2, z + 2);
        for xx in x0..=x1 {
            for zz in z0..=z1 {
                let s = if lr.next_float() < 0.33 { SANDSTONE } else { SAND };
                p.put(s, xx, y0, zz);
            }
        }
        let [wx, wy, wz] = p.c.world(x0, y0, z0);
        let mut pr = Positional::from_seed_legacy(self.seed).at(wx, wy, wz);
        let rx = pr.next_int(x1 - x0 + 1) + x0;
        let rz = pr.next_int(z1 - z0 + 1) + z0;
        let roof = p.c.world(rx, y0, rz);
        p.put(BLUE, x, y, z);
        for (dx, dz) in [(1, -1), (1, 1), (-1, -1), (-1, 1), (2, 0), (-2, 0), (0, 2), (0, -2)] {
            p.put(ORANGE, x + dx, y, z + dz);
        }
        p.put(ORANGE, x + 3, y, z);
        sand.push(p.c.world(x + 3, y + 1, z));
        sand.push(p.c.world(x + 3, y + 2, z));
        p.put(CUT, x + 4, y + 1, z);
        p.put(CHISELED, x + 4, y + 2, z);
        p.put(ORANGE, x - 3, y, z);
        sand.push(p.c.world(x - 3, y + 1, z));
        sand.push(p.c.world(x - 3, y + 2, z));
        p.put(CUT, x - 4, y + 1, z);
        p.put(CHISELED, x - 4, y + 2, z);
        p.put(ORANGE, x, y, z + 3);
        sand.push(p.c.world(x, y + 1, z + 3));
        sand.push(p.c.world(x, y + 2, z + 3));
        p.put(ORANGE, x, y, z - 3);
        sand.push(p.c.world(x, y + 1, z - 3));
        sand.push(p.c.world(x, y + 2, z - 3));
        p.put(CUT, x, y + 1, z - 4);
        p.put(CHISELED, x, -2, z - 4);

        // DesertPyramidStructure.afterPlace: 怪しげな砂を 5〜7 個（残りは砂）
        fn sus(p: &mut Put, q: [i32; 3]) {
            if p.chunk.inside(q[0], q[1], q[2]) {
                let b = p.raw(SUS_SAND);
                p.lv.set(q[0], q[1], q[2], b);
                p.lv.add_be(q, Be::Loot { id: "BrushableBlock", loot: "loot_tables/entities/desert_pyramid_brushable_block.json", seed: pos_long(q) });
            }
        }
        sus(p, roof);
        // SortedArraySet（Vec3i.compareTo: y・z・x の順）
        sand.sort_by_key(|q| (q[1], q[2], q[0]));
        sand.dedup();
        let cen = p.c.bb.center();
        let mut sr = Positional::from_seed_legacy(self.seed).at(cen[0], cen[1], cen[2]);
        for i in (2..=sand.len()).rev() {
            let j = sr.next_int(i as i32) as usize;
            sand.swap(i - 1, j);
        }
        let mut n = (sand.len() as i32).min(5 + sr.next_int(3));
        let sand_id = p.raw(SAND);
        for q in sand {
            if n > 0 {
                n -= 1;
                sus(p, q);
            } else if p.chunk.inside(q[0], q[1], q[2]) {
                p.lv.set(q[0], q[1], q[2], sand_id);
            }
        }
    }
}

/// BlockPos.asLong（怪しげな砂の宝の種）
fn pos_long(p: [i32; 3]) -> i64 {
    ((p[0] as i64 & 0x3FF_FFFF) << 38) | ((p[2] as i64 & 0x3FF_FFFF) << 12) | (p[1] as i64 & 0xFFF)
}

// ---- ジャングルの寺院 ----

const COBBLE: &str = st("cobblestone");
const MOSSY: &str = st("mossy_cobblestone");

/// MossStoneSelector
fn moss(r: &mut dyn JRand, _edge: bool) -> &'static str {
    if r.next_float() < 0.4 { COBBLE } else { MOSSY }
}

fn jungle(p: &mut Put, r: &mut Wg) {
    let (w, d) = (12, 15);
    #[allow(clippy::too_many_arguments)]
    fn bx(p: &mut Put, r: &mut Wg, x0: i32, y0: i32, z0: i32, x1: i32, y1: i32, z1: i32) {
        p.fill_sel(x0, y0, z0, x1, y1, z1, false, r, &moss)
    }
    fn air(p: &mut Put, x0: i32, y0: i32, z0: i32, x1: i32, y1: i32, z1: i32) {
        p.fill(x0, y0, z0, x1, y1, z1, AIR, AIR, false)
    }
    bx(p, r, 0, -4, 0, w - 1, 0, d - 1);
    bx(p, r, 2, 1, 2, 9, 2, 2);
    bx(p, r, 2, 1, 12, 9, 2, 12);
    bx(p, r, 2, 1, 3, 2, 2, 11);
    bx(p, r, 9, 1, 3, 9, 2, 11);
    bx(p, r, 1, 3, 1, 10, 6, 1);
    bx(p, r, 1, 3, 13, 10, 6, 13);
    bx(p, r, 1, 3, 2, 1, 6, 12);
    bx(p, r, 10, 3, 2, 10, 6, 12);
    bx(p, r, 2, 3, 2, 9, 3, 12);
    bx(p, r, 2, 6, 2, 9, 6, 12);
    bx(p, r, 3, 7, 3, 8, 7, 11);
    bx(p, r, 4, 8, 4, 7, 8, 10);
    air(p, 3, 1, 3, 8, 2, 11);
    air(p, 4, 3, 6, 7, 3, 9);
    air(p, 2, 4, 2, 9, 5, 12);
    air(p, 4, 6, 5, 7, 6, 9);
    air(p, 5, 7, 6, 6, 7, 8);
    air(p, 5, 1, 2, 6, 2, 2);
    air(p, 5, 2, 12, 6, 2, 12);
    air(p, 5, 5, 1, 6, 5, 1);
    air(p, 5, 5, 13, 6, 5, 13);
    p.put(AIR, 1, 5, 5);
    p.put(AIR, 10, 5, 5);
    p.put(AIR, 1, 5, 9);
    p.put(AIR, 10, 5, 9);
    for z in [0, 14] {
        for x in [2, 4, 7, 9] {
            bx(p, r, x, 4, z, x, 5, z);
        }
    }
    bx(p, r, 5, 6, 0, 6, 6, 0);
    for x in [0, 11] {
        for z in (2..=12).step_by(2) {
            bx(p, r, x, 4, z, x, 5, z);
        }
        bx(p, r, x, 6, 5, x, 6, 5);
        bx(p, r, x, 6, 9, x, 6, 9);
    }
    bx(p, r, 2, 7, 2, 2, 9, 2);
    bx(p, r, 9, 7, 2, 9, 9, 2);
    bx(p, r, 2, 7, 12, 2, 9, 12);
    bx(p, r, 9, 7, 12, 9, 9, 12);
    bx(p, r, 4, 9, 4, 4, 9, 4);
    bx(p, r, 7, 9, 4, 7, 9, 4);
    bx(p, r, 4, 9, 10, 4, 9, 10);
    bx(p, r, 7, 9, 10, 7, 9, 10);
    bx(p, r, 5, 9, 7, 6, 9, 7);
    let east = st("cobblestone_stairs[facing=east]");
    let west = st("cobblestone_stairs[facing=west]");
    let south = st("cobblestone_stairs[facing=south]");
    let north = st("cobblestone_stairs[facing=north]");
    p.put(north, 5, 9, 6);
    p.put(north, 6, 9, 6);
    p.put(south, 5, 9, 8);
    p.put(south, 6, 9, 8);
    for x in 4..=7 {
        p.put(north, x, 0, 0);
    }
    p.put(north, 4, 1, 8);
    p.put(north, 4, 2, 9);
    p.put(north, 4, 3, 10);
    p.put(north, 7, 1, 8);
    p.put(north, 7, 2, 9);
    p.put(north, 7, 3, 10);
    bx(p, r, 4, 1, 9, 4, 1, 9);
    bx(p, r, 7, 1, 9, 7, 1, 9);
    bx(p, r, 4, 1, 10, 7, 2, 10);
    bx(p, r, 5, 4, 5, 6, 4, 5);
    p.put(east, 4, 4, 5);
    p.put(west, 7, 4, 5);
    for i in 0..4 {
        p.put(south, 5, -i, 6 + i);
        p.put(south, 6, -i, 6 + i);
        air(p, 5, -i, 7 + i, 6, -i, 9 + i);
    }
    air(p, 1, -3, 12, 10, -1, 13);
    air(p, 1, -3, 1, 3, -1, 13);
    air(p, 1, -3, 1, 9, -1, 5);
    for z in (1..=13).step_by(2) {
        bx(p, r, 1, -3, z, 1, -2, z);
    }
    for z in (2..=12).step_by(2) {
        bx(p, r, 1, -1, z, 3, -1, z);
    }
    bx(p, r, 2, -2, 1, 5, -2, 1);
    bx(p, r, 7, -2, 1, 9, -2, 1);
    bx(p, r, 6, -3, 1, 6, -3, 1);
    bx(p, r, 6, -1, 1, 6, -1, 1);
    p.put(st("tripwire_hook[attached=true,facing=east]"), 1, -3, 8);
    p.put(st("tripwire_hook[attached=true,facing=west]"), 4, -3, 8);
    let tw_ew = st("tripwire[attached=true,disarmed=false,east=true,north=false,powered=false,south=false,west=true]");
    p.put(tw_ew, 2, -3, 8);
    p.put(tw_ew, 3, -3, 8);
    let ns = st("redstone_wire[east=none,north=side,power=0,south=side,west=none]");
    for z in 2..=7 {
        p.put(ns, 5, -3, z);
    }
    p.put(st("redstone_wire[east=none,north=side,power=0,south=none,west=side]"), 5, -3, 1);
    let ew = st("redstone_wire[east=side,north=none,power=0,south=none,west=side]");
    p.put(ew, 4, -3, 1);
    p.put(MOSSY, 3, -3, 1);
    let loot = "loot_tables/chests/dispenser_trap.json";
    dispenser(p, r, 3, -2, 1, st("dispenser[facing=north]"), loot);
    p.put(st("vine[east=false,north=false,south=true,up=false,west=false]"), 3, -2, 2);
    p.put(st("tripwire_hook[attached=true,facing=north]"), 7, -3, 1);
    p.put(st("tripwire_hook[attached=true,facing=south]"), 7, -3, 5);
    let tw_ns = st("tripwire[attached=true,disarmed=false,east=false,north=true,powered=false,south=true,west=false]");
    for z in 2..=4 {
        p.put(tw_ns, 7, -3, z);
    }
    p.put(ew, 8, -3, 6);
    p.put(st("redstone_wire[east=none,north=none,power=0,south=side,west=side]"), 9, -3, 6);
    p.put(st("redstone_wire[east=none,north=side,power=0,south=up,west=none]"), 9, -3, 5);
    p.put(MOSSY, 9, -3, 4);
    p.put(ns, 9, -2, 4);
    dispenser(p, r, 9, -2, 3, st("dispenser[facing=west]"), loot);
    let vine_e = st("vine[east=true,north=false,south=false,up=false,west=false]");
    p.put(vine_e, 8, -1, 3);
    p.put(vine_e, 8, -2, 3);
    p.chest(r, 8, -3, 3, "loot_tables/chests/jungle_temple.json");
    for (x, y, z) in [(9, -3, 2), (8, -3, 1), (4, -3, 5), (5, -2, 5), (5, -1, 5), (6, -3, 5), (7, -2, 5), (7, -1, 5), (8, -3, 5)] {
        p.put(MOSSY, x, y, z);
    }
    bx(p, r, 9, -1, 1, 9, -1, 5);
    air(p, 8, -3, 8, 10, -1, 10);
    let chis = st("chiseled_stone_bricks");
    p.put(chis, 8, -2, 11);
    p.put(chis, 9, -2, 11);
    p.put(chis, 10, -2, 11);
    let lever = st("lever[face=wall,facing=north]");
    p.put(lever, 8, -2, 12);
    p.put(lever, 9, -2, 12);
    p.put(lever, 10, -2, 12);
    bx(p, r, 8, -3, 8, 8, -3, 10);
    bx(p, r, 10, -3, 8, 10, -3, 10);
    p.put(MOSSY, 10, -2, 9);
    p.put(ns, 8, -2, 9);
    p.put(ns, 8, -2, 10);
    p.put(st("redstone_wire[east=side,north=side,power=0,south=side,west=side]"), 10, -1, 9);
    p.put(st("sticky_piston[facing=up]"), 9, -2, 8);
    let pw = st("sticky_piston[facing=west]");
    p.put(pw, 10, -2, 8);
    p.put(pw, 10, -1, 8);
    p.put(st("repeater[facing=north]"), 10, -2, 10);
    p.chest(r, 9, -3, 10, "loot_tables/chests/jungle_temple.json");
}

// ---- 魔女の小屋 ----

const SPRUCE: &str = st("spruce_planks");
const OAK_LOG: &str = st("oak_log[axis=y]");
const OAK_FENCE: &str = st("oak_fence[east=false,north=false,south=false,west=false]");

fn swamp_hut(p: &mut Put) {
    p.fill(1, 1, 1, 5, 1, 7, SPRUCE, SPRUCE, false);
    p.fill(1, 4, 2, 5, 4, 7, SPRUCE, SPRUCE, false);
    p.fill(2, 1, 0, 4, 1, 0, SPRUCE, SPRUCE, false);
    p.fill(2, 2, 2, 3, 3, 2, SPRUCE, SPRUCE, false);
    p.fill(1, 2, 3, 1, 3, 6, SPRUCE, SPRUCE, false);
    p.fill(5, 2, 3, 5, 3, 6, SPRUCE, SPRUCE, false);
    p.fill(2, 2, 7, 4, 3, 7, SPRUCE, SPRUCE, false);
    p.fill(1, 0, 2, 1, 3, 2, OAK_LOG, OAK_LOG, false);
    p.fill(5, 0, 2, 5, 3, 2, OAK_LOG, OAK_LOG, false);
    p.fill(1, 0, 7, 1, 3, 7, OAK_LOG, OAK_LOG, false);
    p.fill(5, 0, 7, 5, 3, 7, OAK_LOG, OAK_LOG, false);
    let mut fences = vec![];
    for (x, y, z) in [(2, 3, 2), (3, 3, 7)] {
        p.put(OAK_FENCE, x, y, z);
        fences.push((x, y, z));
    }
    p.put(AIR, 1, 3, 4);
    p.put(AIR, 5, 3, 4);
    p.put(AIR, 5, 3, 5);
    p.put(st("potted_red_mushroom"), 1, 3, 5);
    p.put(st("crafting_table"), 3, 2, 6);
    p.put(st("cauldron"), 4, 2, 6);
    for (x, y, z) in [(1, 2, 1), (5, 2, 1)] {
        p.put(OAK_FENCE, x, y, z);
        fences.push((x, y, z));
    }
    let north = st("spruce_stairs[facing=north]");
    let east = st("spruce_stairs[facing=east]");
    let west = st("spruce_stairs[facing=west]");
    let south = st("spruce_stairs[facing=south]");
    p.fill(0, 4, 1, 6, 4, 1, north, north, false);
    p.fill(0, 4, 2, 0, 4, 7, east, east, false);
    p.fill(6, 4, 2, 6, 4, 7, west, west, false);
    p.fill(0, 4, 8, 6, 4, 8, south, south, false);
    p.put(st("spruce_stairs[facing=north,shape=outer_right]"), 0, 4, 1);
    p.put(st("spruce_stairs[facing=north,shape=outer_left]"), 6, 4, 1);
    p.put(st("spruce_stairs[facing=south,shape=outer_left]"), 0, 4, 8);
    p.put(st("spruce_stairs[facing=south,shape=outer_right]"), 6, 4, 8);
    for z in [2, 7] {
        for x in [1, 5] {
            p.column_down(OAK_LOG, x, -1, z);
        }
    }
    // 柵はチャンクの仕上げで形が直る（markPosForPostprocessing）。となりの柵・全面のブロックにつなぐ
    for (x, y, z) in fences {
        fence_shape(p, x, y, z);
    }
    // spawnWitch・spawnCat: (2, 2, 5) がこのチャンクにあれば魔女と黒猫（Java は黒猫。統合版の猫の色は付けていない）
    let w = p.c.world(2, 2, 5);
    if p.chunk.inside(w[0], w[1], w[2]) {
        let pos = [w[0] as f32 + 0.5, w[1] as f32, w[2] as f32 + 0.5];
        p.lv.add_entity(Ent { id: "minecraft:witch", pos, yaw: 0.0, loot: None, extra: None });
        p.lv.add_entity(Ent { id: "minecraft:cat", pos, yaw: 0.0, loot: None, extra: None });
    }
}

const FENCES: [&str; 16] = [
    st("oak_fence[east=false,north=false,south=false,west=false]"),
    st("oak_fence[east=false,north=false,south=false,west=true]"),
    st("oak_fence[east=false,north=false,south=true,west=false]"),
    st("oak_fence[east=false,north=false,south=true,west=true]"),
    st("oak_fence[east=false,north=true,south=false,west=false]"),
    st("oak_fence[east=false,north=true,south=false,west=true]"),
    st("oak_fence[east=false,north=true,south=true,west=false]"),
    st("oak_fence[east=false,north=true,south=true,west=true]"),
    st("oak_fence[east=true,north=false,south=false,west=false]"),
    st("oak_fence[east=true,north=false,south=false,west=true]"),
    st("oak_fence[east=true,north=false,south=true,west=false]"),
    st("oak_fence[east=true,north=false,south=true,west=true]"),
    st("oak_fence[east=true,north=true,south=false,west=false]"),
    st("oak_fence[east=true,north=true,south=false,west=true]"),
    st("oak_fence[east=true,north=true,south=true,west=false]"),
    st("oak_fence[east=true,north=true,south=true,west=true]"),
];

/// FenceBlock.updateShape（世界の向きで、となりの柵と全面のブロックへつなぐ）
fn fence_shape(p: &mut Put, x: i32, y: i32, z: i32) {
    let [a, b, c] = p.c.world(x, y, z);
    if !p.chunk.inside(a, b, c) || !p.lv.reg().name(p.lv.get(a, b, c)).ends_with("_fence") {
        return;
    }
    let conn = |dx: i32, dz: i32| -> bool {
        let n = p.lv.get(a + dx, b, c + dz);
        p.lv.reg().name(n).ends_with("_fence") || p.lv.is_solid(n)
    };
    let i = (conn(1, 0) as usize) << 3 | (conn(0, -1) as usize) << 2 | (conn(0, 1) as usize) << 1 | conn(-1, 0) as usize;
    let id = p.raw(FENCES[i]);
    p.lv.set(a, b, c, id);
}

// ---- 埋もれた宝 ----

fn buried(p: &mut Put, r: &mut Wg) {
    let (x, z) = (p.c.bb.x0, p.c.bb.z0);
    if !p.chunk.inside(x, p.chunk.y0, z) {
        return;
    }
    let liquid = |lv: &dyn Level, b: u16| lv.is_liquid(b);
    let min_y = p.chunk.y0 - 1;
    let mut y = p.lv.height(Heightmap::OceanFloor, x, z);
    let sand = p.raw(SAND);
    while y > min_y {
        let cur = p.lv.get(x, y, z);
        let below = p.lv.get(x, y - 1, z);
        let bn = p.lv.reg().name(below);
        if matches!(bn, "minecraft:sandstone" | "minecraft:stone" | "minecraft:andesite" | "minecraft:granite" | "minecraft:diorite") {
            let soft = if !p.lv.is_air(cur) && !liquid(&*p.lv, cur) { cur } else { sand };
            // Direction.values(): 下・上・北・南・西・東
            for (dx, dy, dz, up) in [(0, -1, 0, false), (0, 1, 0, true), (0, 0, -1, false), (0, 0, 1, false), (-1, 0, 0, false), (1, 0, 0, false)] {
                let (rx, ry, rz) = (x + dx, y + dy, z + dz);
                let rs = p.lv.get(rx, ry, rz);
                if p.lv.is_air(rs) || liquid(&*p.lv, rs) {
                    let rb = p.lv.get(rx, ry - 1, rz);
                    let v = if (p.lv.is_air(rb) || liquid(&*p.lv, rb)) && !up { below } else { soft };
                    if p.chunk.inside(rx, ry, rz) {
                        p.lv.set(rx, ry, rz, v);
                    }
                }
            }
            p.chest_at(r, [x, y, z], "loot_tables/chests/buriedtreasure.json", None);
            return;
        }
        y -= 1;
    }
}
