//! 要塞（Java の StrongholdStructure・StrongholdPieces と同じ計算）。
//! 部品の並びは種とチャンクだけで決まる（高さを使わない）。最後に全体を海面より下の乱数の高さへ動かす。

use super::{BB, Core, Dir, JRand, Piece, Put, large_feature_rand};
use crate::worldgen::rand::{Legacy, Wg};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Door {
    Opening,
    Wood,
    Grates,
    Iron,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Cls {
    Straight,
    PrisonHall,
    LeftTurn,
    RightTurn,
    RoomCrossing,
    StraightStairsDown,
    StairsDown,
    FiveCrossing,
    ChestCorridor,
    Library,
    PortalRoom,
}

#[derive(Clone, Debug)]
enum K {
    Straight { left: bool, right: bool },
    PrisonHall,
    LeftTurn,
    RightTurn,
    RoomCrossing(i32),
    StraightStairsDown,
    StairsDown { source: bool },
    FiveCrossing { ll: bool, lh: bool, rl: bool, rh: bool },
    ChestCorridor,
    Library { tall: bool },
    PortalRoom,
    Filler { steps: i32 },
}

pub struct SPiece {
    core: Core,
    door: Door,
    k: K,
}

/// STRONGHOLD_PIECE_WEIGHTS（種類・重み・上限）
const WEIGHTS: [(Cls, i32, i32); 11] = [
    (Cls::Straight, 40, 0),
    (Cls::PrisonHall, 5, 5),
    (Cls::LeftTurn, 20, 0),
    (Cls::RightTurn, 20, 0),
    (Cls::RoomCrossing, 10, 6),
    (Cls::StraightStairsDown, 5, 5),
    (Cls::StairsDown, 5, 5),
    (Cls::FiveCrossing, 5, 4),
    (Cls::ChestCorridor, 5, 4),
    (Cls::Library, 10, 2),
    (Cls::PortalRoom, 20, 1),
];

struct Gen {
    pieces: Vec<SPiece>,
    /// 今の候補（WEIGHTS の番号）と置いた数
    current: Vec<usize>,
    count: [i32; 11],
    total: i32,
    imposed: Option<Cls>,
    previous: Option<usize>,
    portal: bool,
    pending: Vec<usize>,
    start_x0: i32,
    start_z0: i32,
}

fn do_place(w: usize, count: &[i32; 11], depth: i32) -> bool {
    let (c, _, max) = WEIGHTS[w];
    let base = max == 0 || count[w] < max;
    match c {
        Cls::Library => base && depth > 4,
        Cls::PortalRoom => base && depth > 5,
        _ => base,
    }
}

fn random_door(r: &mut Legacy) -> Door {
    match r.next_int(5) {
        2 => Door::Wood,
        3 => Door::Grates,
        4 => Door::Iron,
        _ => Door::Opening,
    }
}

fn is_ok(b: &BB) -> bool {
    b.y0 > 10
}

impl Gen {
    fn collides(&self, b: &BB) -> Option<usize> {
        self.pieces.iter().position(|p| p.core.bb.intersects(b))
    }

    fn update_weight(&mut self) -> bool {
        let mut any = false;
        self.total = 0;
        for &w in &self.current {
            let (_, wt, max) = WEIGHTS[w];
            if max > 0 && self.count[w] < max {
                any = true;
            }
            self.total += wt;
        }
        any
    }

    /// findAndCreatePieceFactory（作れなければ None。乱数は箱が空いているときだけ引く）
    #[allow(clippy::too_many_arguments)]
    fn create(&self, c: Cls, r: &mut Legacy, fx: i32, fy: i32, fz: i32, d: Dir, depth: i32) -> Option<SPiece> {
        let mk = |bb: BB| -> Option<BB> { if is_ok(&bb) && self.collides(&bb).is_none() { Some(bb) } else { None } };
        let core = |bb: BB| Core::new(bb, Some(d), depth);
        Some(match c {
            Cls::Straight => {
                let bb = mk(BB::orient(fx, fy, fz, -1, -1, 0, 5, 5, 7, d))?;
                let door = random_door(r);
                let left = r.next_int(2) == 0;
                let right = r.next_int(2) == 0;
                SPiece { core: core(bb), door, k: K::Straight { left, right } }
            }
            Cls::PrisonHall => {
                let bb = mk(BB::orient(fx, fy, fz, -1, -1, 0, 9, 5, 11, d))?;
                SPiece { core: core(bb), door: random_door(r), k: K::PrisonHall }
            }
            Cls::LeftTurn | Cls::RightTurn => {
                let bb = mk(BB::orient(fx, fy, fz, -1, -1, 0, 5, 5, 5, d))?;
                SPiece { core: core(bb), door: random_door(r), k: if c == Cls::LeftTurn { K::LeftTurn } else { K::RightTurn } }
            }
            Cls::RoomCrossing => {
                let bb = mk(BB::orient(fx, fy, fz, -4, -1, 0, 11, 7, 11, d))?;
                let door = random_door(r);
                let t = r.next_int(5);
                SPiece { core: core(bb), door, k: K::RoomCrossing(t) }
            }
            Cls::StraightStairsDown => {
                let bb = mk(BB::orient(fx, fy, fz, -1, -7, 0, 5, 11, 8, d))?;
                SPiece { core: core(bb), door: random_door(r), k: K::StraightStairsDown }
            }
            Cls::StairsDown => {
                let bb = mk(BB::orient(fx, fy, fz, -1, -7, 0, 5, 11, 5, d))?;
                SPiece { core: core(bb), door: random_door(r), k: K::StairsDown { source: false } }
            }
            Cls::FiveCrossing => {
                let bb = mk(BB::orient(fx, fy, fz, -4, -3, 0, 10, 9, 11, d))?;
                let door = random_door(r);
                let ll = r.next_bool();
                let lh = r.next_bool();
                let rl = r.next_bool();
                let rh = r.next_int(3) > 0;
                SPiece { core: core(bb), door, k: K::FiveCrossing { ll, lh, rl, rh } }
            }
            Cls::ChestCorridor => {
                let bb = mk(BB::orient(fx, fy, fz, -1, -1, 0, 5, 5, 7, d))?;
                SPiece { core: core(bb), door: random_door(r), k: K::ChestCorridor }
            }
            Cls::Library => {
                let bb = match mk(BB::orient(fx, fy, fz, -4, -1, 0, 14, 11, 15, d)) {
                    Some(b) => b,
                    None => mk(BB::orient(fx, fy, fz, -4, -1, 0, 14, 6, 15, d))?,
                };
                let door = random_door(r);
                SPiece { core: core(bb), door, k: K::Library { tall: bb.y_span() > 6 } }
            }
            Cls::PortalRoom => {
                let bb = mk(BB::orient(fx, fy, fz, -4, -1, 0, 11, 8, 16, d))?;
                SPiece { core: core(bb), door: Door::Opening, k: K::PortalRoom }
            }
        })
    }

    /// generatePieceFromSmallDoor
    #[allow(clippy::too_many_arguments)]
    fn from_small_door(&mut self, r: &mut Legacy, fx: i32, fy: i32, fz: i32, d: Dir, depth: i32) -> Option<SPiece> {
        if !self.update_weight() {
            return None;
        }
        if let Some(c) = self.imposed.take() {
            if let Some(p) = self.create(c, r, fx, fy, fz, d, depth) {
                return Some(p);
            }
        }
        let mut attempts = 0;
        while attempts < 5 {
            attempts += 1;
            let mut sel = r.next_int(self.total);
            let mut i = 0;
            while i < self.current.len() {
                let w = self.current[i];
                sel -= WEIGHTS[w].1;
                if sel < 0 {
                    if !do_place(w, &self.count, depth) || Some(w) == self.previous {
                        break;
                    }
                    if let Some(p) = self.create(WEIGHTS[w].0, r, fx, fy, fz, d, depth) {
                        self.count[w] += 1;
                        self.previous = Some(w);
                        let max = WEIGHTS[w].2;
                        if !(max == 0 || self.count[w] < max) {
                            self.current.remove(i);
                        }
                        return Some(p);
                    }
                }
                i += 1;
            }
        }
        // FillerCorridor.findPieceBox
        let bb = BB::orient(fx, fy, fz, -1, -1, 0, 5, 5, 4, d);
        let ci = self.collides(&bb)?;
        let cb = self.pieces[ci].core.bb;
        if cb.y0 != bb.y0 {
            return None;
        }
        for dd in (1..=2).rev() {
            let b = BB::orient(fx, fy, fz, -1, -1, 0, 5, 5, dd, d);
            if !cb.intersects(&b) {
                let fb = BB::orient(fx, fy, fz, -1, -1, 0, 5, 5, dd + 1, d);
                if fb.y0 > 1 {
                    let steps = if d.axis_z() { fb.z_span() } else { fb.x_span() };
                    return Some(SPiece { core: Core::new(fb, Some(d), depth), door: Door::Opening, k: K::Filler { steps } });
                }
                return None;
            }
        }
        None
    }

    /// generateAndAddPiece
    #[allow(clippy::too_many_arguments)]
    fn add(&mut self, r: &mut Legacy, fx: i32, fy: i32, fz: i32, d: Dir, depth: i32) {
        if depth > 50 {
            return;
        }
        if (fx - self.start_x0).abs() <= 112 && (fz - self.start_z0).abs() <= 112 {
            if let Some(p) = self.from_small_door(r, fx, fy, fz, d, depth + 1) {
                if matches!(p.k, K::PortalRoom) {
                    // PortalRoom.addChildren で印を付けるが、子を作るのは取り出したとき。ここでは数だけ
                }
                self.pieces.push(p);
                self.pending.push(self.pieces.len() - 1);
            }
        }
    }

    fn forward(&mut self, i: usize, r: &mut Legacy, xo: i32, yo: i32) {
        let c = self.pieces[i].core.clone();
        let b = c.bb;
        let Some(o) = c.orient else { return };
        let (x, y, z) = match o {
            Dir::N => (b.x0 + xo, b.y0 + yo, b.z0 - 1),
            Dir::S => (b.x0 + xo, b.y0 + yo, b.z1 + 1),
            Dir::W => (b.x0 - 1, b.y0 + yo, b.z0 + xo),
            Dir::E => (b.x1 + 1, b.y0 + yo, b.z0 + xo),
        };
        self.add(r, x, y, z, o, c.depth);
    }

    fn left(&mut self, i: usize, r: &mut Legacy, yo: i32, zo: i32) {
        let c = self.pieces[i].core.clone();
        let b = c.bb;
        let Some(o) = c.orient else { return };
        let (x, y, z, d) = match o {
            Dir::N | Dir::S => (b.x0 - 1, b.y0 + yo, b.z0 + zo, Dir::W),
            Dir::W | Dir::E => (b.x0 + zo, b.y0 + yo, b.z0 - 1, Dir::N),
        };
        self.add(r, x, y, z, d, c.depth);
    }

    fn right(&mut self, i: usize, r: &mut Legacy, yo: i32, zo: i32) {
        let c = self.pieces[i].core.clone();
        let b = c.bb;
        let Some(o) = c.orient else { return };
        let (x, y, z, d) = match o {
            Dir::N | Dir::S => (b.x1 + 1, b.y0 + yo, b.z0 + zo, Dir::E),
            Dir::W | Dir::E => (b.x0 + zo, b.y0 + yo, b.z1 + 1, Dir::S),
        };
        self.add(r, x, y, z, d, c.depth);
    }

    /// addChildren
    fn children(&mut self, i: usize, r: &mut Legacy) {
        let k = self.pieces[i].k.clone();
        let o = self.pieces[i].core.orient;
        match k {
            K::Straight { left, right } => {
                self.forward(i, r, 1, 1);
                if left {
                    self.left(i, r, 1, 2);
                }
                if right {
                    self.right(i, r, 1, 2);
                }
            }
            K::PrisonHall | K::ChestCorridor | K::StraightStairsDown => self.forward(i, r, 1, 1),
            K::LeftTurn => {
                if o != Some(Dir::N) && o != Some(Dir::E) {
                    self.right(i, r, 1, 1);
                } else {
                    self.left(i, r, 1, 1);
                }
            }
            K::RightTurn => {
                if o != Some(Dir::N) && o != Some(Dir::E) {
                    self.left(i, r, 1, 1);
                } else {
                    self.right(i, r, 1, 1);
                }
            }
            K::RoomCrossing(_) => {
                self.forward(i, r, 4, 1);
                self.left(i, r, 1, 4);
                self.right(i, r, 1, 4);
            }
            K::StairsDown { source } => {
                if source {
                    self.imposed = Some(Cls::FiveCrossing);
                }
                self.forward(i, r, 1, 1);
            }
            K::FiveCrossing { ll, lh, rl, rh } => {
                let (mut a, mut b) = (3, 5);
                if o == Some(Dir::W) || o == Some(Dir::N) {
                    a = 8 - a;
                    b = 8 - b;
                }
                self.forward(i, r, 5, 1);
                if ll {
                    self.left(i, r, a, 1);
                }
                if lh {
                    self.left(i, r, b, 7);
                }
                if rl {
                    self.right(i, r, a, 1);
                }
                if rh {
                    self.right(i, r, b, 7);
                }
            }
            K::PortalRoom => self.portal = true,
            K::Library { .. } | K::Filler { .. } => {}
        }
    }
}

/// StrongholdStructure.generatePieces
pub fn generate(seed: i64, cx: i32, cz: i32, sea_level: i32, min_y: i32) -> Vec<Box<dyn Piece>> {
    let mut tries: i64 = 0;
    loop {
        let mut r = large_feature_rand(seed.wrapping_add(tries), cx, cz);
        tries += 1;
        let d = Dir::random(&mut r);
        let (west, north) = (cx * 16 + 2, cz * 16 + 2);
        let start = SPiece { core: Core::new(BB::make(west, 64, north, d, 5, 11, 5), Some(d), 0), door: Door::Opening, k: K::StairsDown { source: true } };
        let mut g = Gen {
            start_x0: start.core.bb.x0,
            start_z0: start.core.bb.z0,
            pieces: vec![start],
            current: (0..WEIGHTS.len()).collect(),
            count: [0; 11],
            total: 0,
            imposed: None,
            previous: None,
            portal: false,
            pending: vec![],
        };
        g.children(0, &mut r);
        while !g.pending.is_empty() {
            let pos = r.next_int(g.pending.len() as i32) as usize;
            let i = g.pending.remove(pos);
            g.children(i, &mut r);
        }
        // moveBelowSeaLevel(海面, 下, 乱数, 10)
        let bb = g.pieces.iter().skip(1).fold(g.pieces[0].core.bb, |a, p| a.encapsulate(&p.core.bb));
        let max_y = sea_level - 10;
        let mut y1 = bb.y_span() + min_y + 1;
        if y1 < max_y {
            y1 += r.next_int(max_y - y1);
        }
        let dy = y1 - bb.y1;
        for p in g.pieces.iter_mut() {
            p.core.bb.mv(0, dy, 0);
        }
        if g.portal {
            return g.pieces.into_iter().map(|p| Box::new(p) as Box<dyn Piece>).collect();
        }
    }
}

/// ポータルの部屋なら、枠の真ん中（エンダーアイの行き先）
pub fn portal_center(p: &dyn Piece) -> Option<[i32; 3]> {
    let c = p.core();
    // 部屋は 11×8×16。枠の真ん中は部品の (5, 3, 10)
    if c.bb.x_span().min(c.bb.z_span()) == 11 && c.bb.x_span().max(c.bb.z_span()) == 16 && c.bb.y_span() == 8 {
        return Some(c.world(5, 3, 10));
    }
    None
}

/// SmoothStoneSelector
fn smooth(r: &mut dyn JRand, edge: bool) -> &'static str {
    if edge {
        let f = r.next_float();
        if f < 0.2 {
            st("cracked_stone_bricks")
        } else if f < 0.5 {
            st("mossy_stone_bricks")
        } else if f < 0.55 {
            st("infested_stone_bricks")
        } else {
            st("stone_bricks")
        }
    } else {
        st("cave_air")
    }
}

/// 状態の文字列（起動時に拾って登録する目印）
const fn st(s: &'static str) -> &'static str {
    s
}

const CAVE_AIR: &str = st("cave_air");
const BRICKS: &str = st("stone_bricks");
const SLAB: &str = st("smooth_stone_slab");

impl SPiece {
    /// generateSmallDoor
    fn small_door(p: &mut Put, door: Door, x: i32, y: i32, z: i32) {
        match door {
            Door::Opening => p.fill(x, y, z, x + 2, y + 2, z, CAVE_AIR, CAVE_AIR, false),
            Door::Wood | Door::Iron => {
                for (dx, dy) in [(0, 0), (0, 1), (0, 2), (1, 2), (2, 2), (2, 1), (2, 0)] {
                    p.put(BRICKS, x + dx, y + dy, z);
                }
                if door == Door::Wood {
                    p.put(st("oak_door[facing=north,half=lower,hinge=left,open=false]"), x + 1, y, z);
                    p.put(st("oak_door[facing=north,half=upper,hinge=left,open=false]"), x + 1, y + 1, z);
                } else {
                    p.put(st("iron_door[facing=north,half=lower,hinge=left,open=false]"), x + 1, y, z);
                    p.put(st("iron_door[facing=north,half=upper,hinge=left,open=false]"), x + 1, y + 1, z);
                    p.put(st("stone_button[face=wall,facing=north]"), x + 2, y + 1, z + 1);
                    p.put(st("stone_button[face=wall,facing=south]"), x + 2, y + 1, z - 1);
                }
            }
            Door::Grates => {
                p.put(CAVE_AIR, x + 1, y, z);
                p.put(CAVE_AIR, x + 1, y + 1, z);
                let w = st("iron_bars[east=false,north=false,south=false,west=true]");
                let ew = st("iron_bars[east=true,north=false,south=false,west=true]");
                let e = st("iron_bars[east=true,north=false,south=false,west=false]");
                p.put(w, x, y, z);
                p.put(w, x, y + 1, z);
                p.put(ew, x, y + 2, z);
                p.put(ew, x + 1, y + 2, z);
                p.put(ew, x + 2, y + 2, z);
                p.put(e, x + 2, y + 1, z);
                p.put(e, x + 2, y, z);
            }
        }
    }
}

impl Piece for SPiece {
    fn core(&self) -> &Core {
        &self.core
    }
    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn place(&self, p: &mut Put, r: &mut Wg, _reference: [i32; 3]) {
        let o = self.core.orient;
        match &self.k {
            K::ChestCorridor => {
                p.fill_sel(0, 0, 0, 4, 4, 6, true, r, &smooth);
                Self::small_door(p, self.door, 1, 1, 0);
                Self::small_door(p, Door::Opening, 1, 1, 6);
                p.fill(3, 1, 2, 3, 1, 4, BRICKS, BRICKS, false);
                let s = st("stone_brick_slab");
                p.put(s, 3, 1, 1);
                p.put(s, 3, 1, 5);
                p.put(s, 3, 2, 2);
                p.put(s, 3, 2, 4);
                for z in 2..=4 {
                    p.put(s, 2, 1, z);
                }
                if p.inside(3, 2, 3) {
                    p.chest(r, 3, 2, 3, "loot_tables/chests/stronghold_corridor.json");
                }
            }
            K::Filler { steps } => {
                for i in 0..*steps {
                    for x in 0..5 {
                        p.put(BRICKS, x, 0, i);
                        p.put(BRICKS, x, 4, i);
                    }
                    for y in 1..=3 {
                        p.put(BRICKS, 0, y, i);
                        p.put(CAVE_AIR, 1, y, i);
                        p.put(CAVE_AIR, 2, y, i);
                        p.put(CAVE_AIR, 3, y, i);
                        p.put(BRICKS, 4, y, i);
                    }
                }
            }
            K::FiveCrossing { ll, lh, rl, rh } => {
                p.fill_sel(0, 0, 0, 9, 8, 10, true, r, &smooth);
                Self::small_door(p, self.door, 4, 3, 0);
                if *ll {
                    p.fill(0, 3, 1, 0, 5, 3, CAVE_AIR, CAVE_AIR, false);
                }
                if *rl {
                    p.fill(9, 3, 1, 9, 5, 3, CAVE_AIR, CAVE_AIR, false);
                }
                if *lh {
                    p.fill(0, 5, 7, 0, 7, 9, CAVE_AIR, CAVE_AIR, false);
                }
                if *rh {
                    p.fill(9, 5, 7, 9, 7, 9, CAVE_AIR, CAVE_AIR, false);
                }
                p.fill(5, 1, 10, 7, 3, 10, CAVE_AIR, CAVE_AIR, false);
                p.fill_sel(1, 2, 1, 8, 2, 6, false, r, &smooth);
                p.fill_sel(4, 1, 5, 4, 4, 9, false, r, &smooth);
                p.fill_sel(8, 1, 5, 8, 4, 9, false, r, &smooth);
                p.fill_sel(1, 4, 7, 3, 4, 9, false, r, &smooth);
                p.fill_sel(1, 3, 5, 3, 3, 6, false, r, &smooth);
                p.fill(1, 3, 4, 3, 3, 4, SLAB, SLAB, false);
                p.fill(1, 4, 6, 3, 4, 6, SLAB, SLAB, false);
                p.fill_sel(5, 1, 7, 7, 1, 8, false, r, &smooth);
                p.fill(5, 1, 9, 7, 1, 9, SLAB, SLAB, false);
                p.fill(5, 2, 7, 7, 2, 7, SLAB, SLAB, false);
                p.fill(4, 5, 7, 4, 5, 9, SLAB, SLAB, false);
                p.fill(8, 5, 7, 8, 5, 9, SLAB, SLAB, false);
                let dbl = st("smooth_stone_slab[type=double]");
                p.fill(5, 5, 7, 7, 5, 9, dbl, dbl, false);
                p.put(st("wall_torch[facing=south]"), 6, 5, 6);
            }
            K::LeftTurn | K::RightTurn => {
                p.fill_sel(0, 0, 0, 4, 4, 4, true, r, &smooth);
                Self::small_door(p, self.door, 1, 1, 0);
                let ne = o == Some(Dir::N) || o == Some(Dir::E);
                let left = matches!(self.k, K::LeftTurn);
                if ne != left {
                    // 左折で北・東以外、右折で北・東
                    p.fill(4, 1, 1, 4, 3, 3, CAVE_AIR, CAVE_AIR, false);
                } else {
                    p.fill(0, 1, 1, 0, 3, 3, CAVE_AIR, CAVE_AIR, false);
                }
            }
            K::Library { tall } => self.library(p, r, *tall),
            K::PortalRoom => self.portal(p, r),
            K::PrisonHall => {
                p.fill_sel(0, 0, 0, 8, 4, 10, true, r, &smooth);
                Self::small_door(p, self.door, 1, 1, 0);
                p.fill(1, 1, 10, 3, 3, 10, CAVE_AIR, CAVE_AIR, false);
                p.fill_sel(4, 1, 1, 4, 3, 1, false, r, &smooth);
                p.fill_sel(4, 1, 3, 4, 3, 3, false, r, &smooth);
                p.fill_sel(4, 1, 7, 4, 3, 7, false, r, &smooth);
                p.fill_sel(4, 1, 9, 4, 3, 9, false, r, &smooth);
                let ns = st("iron_bars[east=false,north=true,south=true,west=false]");
                let nse = st("iron_bars[east=true,north=true,south=true,west=false]");
                let we = st("iron_bars[east=true,north=false,south=false,west=true]");
                for y in 1..=3 {
                    p.put(ns, 4, y, 4);
                    p.put(nse, 4, y, 5);
                    p.put(ns, 4, y, 6);
                    p.put(we, 5, y, 5);
                    p.put(we, 6, y, 5);
                    p.put(we, 7, y, 5);
                }
                p.put(ns, 4, 3, 2);
                p.put(ns, 4, 3, 8);
                let lo = st("iron_door[facing=west,half=lower,hinge=left,open=false]");
                let hi = st("iron_door[facing=west,half=upper,hinge=left,open=false]");
                p.put(lo, 4, 1, 2);
                p.put(hi, 4, 2, 2);
                p.put(lo, 4, 1, 8);
                p.put(hi, 4, 2, 8);
            }
            K::RoomCrossing(t) => self.room_crossing(p, r, *t),
            K::StairsDown { .. } => {
                p.fill_sel(0, 0, 0, 4, 10, 4, true, r, &smooth);
                Self::small_door(p, self.door, 1, 7, 0);
                Self::small_door(p, Door::Opening, 1, 1, 4);
                let list: [(&'static str, i32, i32, i32); 17] = [
                    (BRICKS, 2, 6, 1),
                    (BRICKS, 1, 5, 1),
                    (SLAB, 1, 6, 1),
                    (BRICKS, 1, 5, 2),
                    (BRICKS, 1, 4, 3),
                    (SLAB, 1, 5, 3),
                    (BRICKS, 2, 4, 3),
                    (BRICKS, 3, 3, 3),
                    (SLAB, 3, 4, 3),
                    (BRICKS, 3, 3, 2),
                    (BRICKS, 3, 2, 1),
                    (SLAB, 3, 3, 1),
                    (BRICKS, 2, 2, 1),
                    (BRICKS, 1, 1, 1),
                    (SLAB, 1, 2, 1),
                    (BRICKS, 1, 1, 2),
                    (SLAB, 1, 1, 3),
                ];
                for (s, x, y, z) in list {
                    p.put(s, x, y, z);
                }
            }
            K::Straight { left, right } => {
                p.fill_sel(0, 0, 0, 4, 4, 6, true, r, &smooth);
                Self::small_door(p, self.door, 1, 1, 0);
                Self::small_door(p, Door::Opening, 1, 1, 6);
                let e = st("wall_torch[facing=east]");
                let w = st("wall_torch[facing=west]");
                p.maybe(r, 0.1, 1, 2, 1, e);
                p.maybe(r, 0.1, 3, 2, 1, w);
                p.maybe(r, 0.1, 1, 2, 5, e);
                p.maybe(r, 0.1, 3, 2, 5, w);
                if *left {
                    p.fill(0, 1, 2, 0, 3, 4, CAVE_AIR, CAVE_AIR, false);
                }
                if *right {
                    p.fill(4, 1, 2, 4, 3, 4, CAVE_AIR, CAVE_AIR, false);
                }
            }
            K::StraightStairsDown => {
                p.fill_sel(0, 0, 0, 4, 10, 7, true, r, &smooth);
                Self::small_door(p, self.door, 1, 7, 0);
                Self::small_door(p, Door::Opening, 1, 1, 7);
                let s = st("cobblestone_stairs[facing=south]");
                for i in 0..6 {
                    for x in 1..=3 {
                        p.put(s, x, 6 - i, 1 + i);
                    }
                    if i < 5 {
                        for x in 1..=3 {
                            p.put(BRICKS, x, 5 - i, 1 + i);
                        }
                    }
                }
            }
        }
    }
}

impl SPiece {
    fn room_crossing(&self, p: &mut Put, r: &mut Wg, t: i32) {
        p.fill_sel(0, 0, 0, 10, 6, 10, true, r, &smooth);
        Self::small_door(p, self.door, 4, 1, 0);
        p.fill(4, 1, 10, 6, 3, 10, CAVE_AIR, CAVE_AIR, false);
        p.fill(0, 1, 4, 0, 3, 6, CAVE_AIR, CAVE_AIR, false);
        p.fill(10, 1, 4, 10, 3, 6, CAVE_AIR, CAVE_AIR, false);
        match t {
            0 => {
                p.put(BRICKS, 5, 1, 5);
                p.put(BRICKS, 5, 2, 5);
                p.put(BRICKS, 5, 3, 5);
                p.put(st("wall_torch[facing=west]"), 4, 3, 5);
                p.put(st("wall_torch[facing=east]"), 6, 3, 5);
                p.put(st("wall_torch[facing=south]"), 5, 3, 4);
                p.put(st("wall_torch[facing=north]"), 5, 3, 6);
                for (x, z) in [(4, 4), (4, 5), (4, 6), (6, 4), (6, 5), (6, 6), (5, 4), (5, 6)] {
                    p.put(SLAB, x, 1, z);
                }
            }
            1 => {
                for i in 0..5 {
                    p.put(BRICKS, 3, 1, 3 + i);
                    p.put(BRICKS, 7, 1, 3 + i);
                    p.put(BRICKS, 3 + i, 1, 3);
                    p.put(BRICKS, 3 + i, 1, 7);
                }
                p.put(BRICKS, 5, 1, 5);
                p.put(BRICKS, 5, 2, 5);
                p.put(BRICKS, 5, 3, 5);
                p.put(st("water"), 5, 4, 5);
            }
            2 => {
                let c = st("cobblestone");
                for z in 1..=9 {
                    p.put(c, 1, 3, z);
                    p.put(c, 9, 3, z);
                }
                for x in 1..=9 {
                    p.put(c, x, 3, 1);
                    p.put(c, x, 3, 9);
                }
                for (x, y, z) in [(5, 1, 4), (5, 1, 6), (5, 3, 4), (5, 3, 6), (4, 1, 5), (6, 1, 5), (4, 3, 5), (6, 3, 5)] {
                    p.put(c, x, y, z);
                }
                for y in 1..=3 {
                    p.put(c, 4, y, 4);
                    p.put(c, 6, y, 4);
                    p.put(c, 4, y, 6);
                    p.put(c, 6, y, 6);
                }
                p.put(st("wall_torch[facing=north]"), 5, 3, 5);
                let pl = st("oak_planks");
                for z in 2..=8 {
                    p.put(pl, 2, 3, z);
                    p.put(pl, 3, 3, z);
                    if z <= 3 || z >= 7 {
                        p.put(pl, 4, 3, z);
                        p.put(pl, 5, 3, z);
                        p.put(pl, 6, 3, z);
                    }
                    p.put(pl, 7, 3, z);
                    p.put(pl, 8, 3, z);
                }
                let l = st("ladder[facing=west]");
                p.put(l, 9, 1, 3);
                p.put(l, 9, 2, 3);
                p.put(l, 9, 3, 3);
                p.chest(r, 3, 4, 8, "loot_tables/chests/stronghold_crossing.json");
            }
            _ => {}
        }
    }

    fn library(&self, p: &mut Put, r: &mut Wg, tall: bool) {
        let h = if tall { 11 } else { 6 };
        p.fill_sel(0, 0, 0, 13, h - 1, 14, true, r, &smooth);
        Self::small_door(p, self.door, 4, 1, 0);
        let web = st("cobweb");
        p.fill_maybe(r, 0.07, 2, 1, 1, 11, 4, 13, web, web, false, false);
        let (pl, bs) = (st("oak_planks"), st("bookshelf"));
        for d in 1..=13 {
            if (d - 1) % 4 == 0 {
                p.fill(1, 1, d, 1, 4, d, pl, pl, false);
                p.fill(12, 1, d, 12, 4, d, pl, pl, false);
                p.put(st("wall_torch[facing=east]"), 2, 3, d);
                p.put(st("wall_torch[facing=west]"), 11, 3, d);
                if tall {
                    p.fill(1, 6, d, 1, 9, d, pl, pl, false);
                    p.fill(12, 6, d, 12, 9, d, pl, pl, false);
                }
            } else {
                p.fill(1, 1, d, 1, 4, d, bs, bs, false);
                p.fill(12, 1, d, 12, 4, d, bs, bs, false);
                if tall {
                    p.fill(1, 6, d, 1, 9, d, bs, bs, false);
                    p.fill(12, 6, d, 12, 9, d, bs, bs, false);
                }
            }
        }
        let mut d = 3;
        while d < 12 {
            p.fill(3, 1, d, 4, 3, d, bs, bs, false);
            p.fill(6, 1, d, 7, 3, d, bs, bs, false);
            p.fill(9, 1, d, 10, 3, d, bs, bs, false);
            d += 2;
        }
        if tall {
            p.fill(1, 5, 1, 3, 5, 13, pl, pl, false);
            p.fill(10, 5, 1, 12, 5, 13, pl, pl, false);
            p.fill(4, 5, 1, 9, 5, 2, pl, pl, false);
            p.fill(4, 5, 12, 9, 5, 13, pl, pl, false);
            p.put(pl, 9, 5, 11);
            p.put(pl, 8, 5, 11);
            p.put(pl, 9, 5, 10);
            let we = st("oak_fence[east=true,north=false,south=false,west=true]");
            let ns = st("oak_fence[east=false,north=true,south=true,west=false]");
            p.fill(3, 6, 3, 3, 6, 11, ns, ns, false);
            p.fill(10, 6, 3, 10, 6, 9, ns, ns, false);
            p.fill(4, 6, 2, 9, 6, 2, we, we, false);
            p.fill(4, 6, 12, 7, 6, 12, we, we, false);
            p.put(st("oak_fence[east=true,north=true,south=false,west=false]"), 3, 6, 2);
            p.put(st("oak_fence[east=true,north=false,south=true,west=false]"), 3, 6, 12);
            p.put(st("oak_fence[east=false,north=true,south=false,west=true]"), 10, 6, 2);
            for i in 0..=2 {
                p.put(st("oak_fence[east=false,north=false,south=true,west=true]"), 8 + i, 6, 12 - i);
                if i != 2 {
                    p.put(st("oak_fence[east=true,north=true,south=false,west=false]"), 8 + i, 6, 11 - i);
                }
            }
            let ladder = st("ladder[facing=south]");
            for y in 1..=7 {
                p.put(ladder, 10, y, 13);
            }
            let e = st("oak_fence[east=true,north=false,south=false,west=false]");
            let w = st("oak_fence[east=false,north=false,south=false,west=true]");
            p.put(e, 6, 9, 7);
            p.put(w, 7, 9, 7);
            p.put(e, 6, 8, 7);
            p.put(w, 7, 8, 7);
            let nswe = st("oak_fence[east=true,north=true,south=true,west=true]");
            p.put(nswe, 6, 7, 7);
            p.put(nswe, 7, 7, 7);
            p.put(e, 5, 7, 7);
            p.put(w, 8, 7, 7);
            p.put(st("oak_fence[east=true,north=true,south=false,west=false]"), 6, 7, 6);
            p.put(st("oak_fence[east=true,north=false,south=true,west=false]"), 6, 7, 8);
            p.put(st("oak_fence[east=false,north=true,south=false,west=true]"), 7, 7, 6);
            p.put(st("oak_fence[east=false,north=false,south=true,west=true]"), 7, 7, 8);
            let t = st("torch");
            for (x, z) in [(5, 7), (8, 7), (6, 6), (6, 8), (7, 6), (7, 8)] {
                p.put(t, x, 8, z);
            }
        }
        p.chest(r, 3, 3, 5, "loot_tables/chests/stronghold_library.json");
        if tall {
            p.put(CAVE_AIR, 12, 9, 1);
            p.chest(r, 12, 8, 1, "loot_tables/chests/stronghold_library.json");
        }
    }

    fn portal(&self, p: &mut Put, r: &mut Wg) {
        p.fill_sel(0, 0, 0, 10, 7, 15, false, r, &smooth);
        Self::small_door(p, Door::Grates, 4, 1, 0);
        p.fill_sel(1, 6, 1, 1, 6, 14, false, r, &smooth);
        p.fill_sel(9, 6, 1, 9, 6, 14, false, r, &smooth);
        p.fill_sel(2, 6, 1, 8, 6, 2, false, r, &smooth);
        p.fill_sel(2, 6, 14, 8, 6, 14, false, r, &smooth);
        p.fill_sel(1, 1, 1, 2, 1, 4, false, r, &smooth);
        p.fill_sel(8, 1, 1, 9, 1, 4, false, r, &smooth);
        let lava = st("lava");
        p.fill(1, 1, 1, 1, 1, 3, lava, lava, false);
        p.fill(9, 1, 1, 9, 1, 3, lava, lava, false);
        p.fill_sel(3, 1, 8, 7, 1, 12, false, r, &smooth);
        p.fill(4, 1, 9, 6, 1, 11, lava, lava, false);
        let ns = st("iron_bars[east=false,north=true,south=true,west=false]");
        let we = st("iron_bars[east=true,north=false,south=false,west=true]");
        let mut z = 3;
        while z < 14 {
            p.fill(0, 3, z, 0, 4, z, ns, ns, false);
            p.fill(10, 3, z, 10, 4, z, ns, ns, false);
            z += 2;
        }
        let mut x = 2;
        while x < 9 {
            p.fill(x, 3, 15, x, 4, 15, we, we, false);
            x += 2;
        }
        let stairs = st("stone_brick_stairs[facing=north]");
        p.fill_sel(4, 1, 5, 6, 1, 7, false, r, &smooth);
        p.fill_sel(4, 2, 6, 6, 2, 7, false, r, &smooth);
        p.fill_sel(4, 3, 7, 6, 3, 7, false, r, &smooth);
        for x in 4..=6 {
            p.put(stairs, x, 1, 4);
            p.put(stairs, x, 2, 5);
            p.put(stairs, x, 3, 6);
        }
        let mut eyes = [false; 12];
        let mut all = true;
        for e in eyes.iter_mut() {
            *e = r.next_float() > 0.9;
            all &= *e;
        }
        const FRAMES: [[&str; 2]; 4] = [
            [st("end_portal_frame[eye=false,facing=north]"), st("end_portal_frame[eye=true,facing=north]")],
            [st("end_portal_frame[eye=false,facing=south]"), st("end_portal_frame[eye=true,facing=south]")],
            [st("end_portal_frame[eye=false,facing=east]"), st("end_portal_frame[eye=true,facing=east]")],
            [st("end_portal_frame[eye=false,facing=west]"), st("end_portal_frame[eye=true,facing=west]")],
        ];
        let spots = [(0, 4, 8), (0, 5, 8), (0, 6, 8), (1, 4, 12), (1, 5, 12), (1, 6, 12), (2, 3, 9), (2, 3, 10), (2, 3, 11), (3, 7, 9), (3, 7, 10), (3, 7, 11)];
        for (i, (f, x, z)) in spots.into_iter().enumerate() {
            p.put(FRAMES[f][eyes[i] as usize], x, 3, z);
        }
        if all {
            let portal = st("end_portal");
            for x in 4..=6 {
                for z in 9..=11 {
                    p.put(portal, x, 3, z);
                }
            }
        }
        p.spawner(5, 3, 6, "minecraft:silverfish");
    }
}
