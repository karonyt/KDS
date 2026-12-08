//! ネザー要塞（Java 26.3 の NetherFortressStructure・NetherFortressPieces と同じ計算）。
//! 部品の並びは種とチャンクだけで決まる。最後に全体を y 48〜70 の乱数の高さへ動かす（moveInsideHeights）。
//! 置き方（pp_*）は tools なしで Java の postProcess から機械で写したもの。

use super::{BB, Core, Dir, Piece, Put, large_feature_rand};
use crate::worldgen::rand::{Legacy, Wg};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Cls {
    BridgeStraight,
    BridgeCrossing,
    RoomCrossing,
    StairsRoom,
    MonsterThrone,
    CastleEntrance,
    SmallCorridor,
    CorridorCrossing,
    RightTurn,
    LeftTurn,
    CorridorStairs,
    TBalcony,
    StalkRoom,
}

#[derive(Clone, Copy, Debug)]
enum K {
    Std(Cls),
    EndFiller { seed: i32 },
    Turn { left: bool, chest: bool },
}

pub struct FPiece {
    core: Core,
    k: K,
}

/// BRIDGE_PIECE_WEIGHTS（0〜5）と CASTLE_PIECE_WEIGHTS（6〜12）: 種類・重み・上限・続けて置けるか
const WEIGHTS: [(Cls, i32, i32, bool); 13] = [
    (Cls::BridgeStraight, 30, 0, true),
    (Cls::BridgeCrossing, 10, 4, false),
    (Cls::RoomCrossing, 10, 4, false),
    (Cls::StairsRoom, 10, 3, false),
    (Cls::MonsterThrone, 5, 2, false),
    (Cls::CastleEntrance, 5, 1, false),
    (Cls::SmallCorridor, 25, 0, true),
    (Cls::CorridorCrossing, 15, 5, false),
    (Cls::RightTurn, 5, 10, false),
    (Cls::LeftTurn, 5, 10, false),
    (Cls::CorridorStairs, 10, 3, true),
    (Cls::TBalcony, 7, 2, false),
    (Cls::StalkRoom, 5, 2, false),
];

fn is_ok(b: &BB) -> bool {
    b.y0 > 10
}

struct Gen {
    pieces: Vec<FPiece>,
    bridge: Vec<usize>,
    castle: Vec<usize>,
    count: [i32; 13],
    previous: Option<usize>,
    pending: Vec<usize>,
    start_x0: i32,
    start_z0: i32,
}

impl Gen {
    fn free(&self, b: &BB) -> bool {
        is_ok(b) && !self.pieces.iter().any(|p| p.core.bb.intersects(b))
    }

    /// 部品の箱と、コンストラクタが引く乱数（findAndCreateBridgePieceFactory）
    #[allow(clippy::too_many_arguments)]
    fn create(&self, c: Cls, r: &mut Legacy, fx: i32, fy: i32, fz: i32, d: Dir, depth: i32) -> Option<FPiece> {
        let (ox, oy, w, h, dd) = match c {
            Cls::BridgeStraight => (-1, -3, 5, 10, 19),
            Cls::BridgeCrossing => (-8, -3, 19, 10, 19),
            Cls::RoomCrossing => (-2, 0, 7, 9, 7),
            Cls::StairsRoom => (-2, 0, 7, 11, 7),
            Cls::MonsterThrone => (-2, 0, 7, 8, 9),
            Cls::CastleEntrance | Cls::StalkRoom => (-5, -3, 13, 14, 13),
            Cls::SmallCorridor | Cls::CorridorCrossing | Cls::RightTurn | Cls::LeftTurn => (-1, 0, 5, 7, 5),
            Cls::CorridorStairs => (-1, -7, 5, 14, 10),
            Cls::TBalcony => (-3, 0, 9, 7, 9),
        };
        let bb = BB::orient(fx, fy, fz, ox, oy, 0, w, h, dd, d);
        if !self.free(&bb) {
            return None;
        }
        let k = match c {
            Cls::RightTurn | Cls::LeftTurn => K::Turn { left: c == Cls::LeftTurn, chest: r.next_int(3) == 0 },
            _ => K::Std(c),
        };
        Some(FPiece { core: Core::new(bb, Some(d), depth), k })
    }

    /// BridgeEndFiller.createPiece
    #[allow(clippy::too_many_arguments)]
    fn end_filler(&self, r: &mut Legacy, fx: i32, fy: i32, fz: i32, d: Dir, depth: i32) -> Option<FPiece> {
        let bb = BB::orient(fx, fy, fz, -1, -3, 0, 5, 10, 8, d);
        if !self.free(&bb) {
            return None;
        }
        let seed = r.next_i32();
        Some(FPiece { core: Core::new(bb, Some(d), depth), k: K::EndFiller { seed } })
    }

    /// generatePiece
    #[allow(clippy::too_many_arguments)]
    fn generate_piece(&mut self, castle: bool, r: &mut Legacy, fx: i32, fy: i32, fz: i32, d: Dir, depth: i32) -> Option<FPiece> {
        let list = if castle { &self.castle } else { &self.bridge };
        let mut any = false;
        let mut total = 0;
        for &w in list {
            let (_, wt, max, _) = WEIGHTS[w];
            if max > 0 && self.count[w] < max {
                any = true;
            }
            total += wt;
        }
        let total = if any { total } else { -1 };
        let go = total > 0 && depth <= 30;
        let mut attempts = 0;
        while attempts < 5 && go {
            attempts += 1;
            let mut sel = r.next_int(total);
            let list = if castle { self.castle.clone() } else { self.bridge.clone() };
            for (i, &w) in list.iter().enumerate() {
                let (c, wt, max, in_row) = WEIGHTS[w];
                sel -= wt;
                if sel < 0 {
                    let can = max == 0 || self.count[w] < max;
                    if !can || (Some(w) == self.previous && !in_row) {
                        break;
                    }
                    if let Some(p) = self.create(c, r, fx, fy, fz, d, depth) {
                        self.count[w] += 1;
                        self.previous = Some(w);
                        if !(max == 0 || self.count[w] < max) {
                            if castle {
                                self.castle.remove(i);
                            } else {
                                self.bridge.remove(i);
                            }
                        }
                        return Some(p);
                    }
                }
            }
        }
        self.end_filler(r, fx, fy, fz, d, depth)
    }

    /// generateAndAddPiece
    #[allow(clippy::too_many_arguments)]
    fn add(&mut self, r: &mut Legacy, fx: i32, fy: i32, fz: i32, d: Dir, depth: i32, castle: bool) {
        if (fx - self.start_x0).abs() <= 112 && (fz - self.start_z0).abs() <= 112 {
            if let Some(p) = self.generate_piece(castle, r, fx, fy, fz, d, depth + 1) {
                self.pieces.push(p);
                self.pending.push(self.pieces.len() - 1);
            }
        } else {
            // 作って返すだけで、足さない（乱数だけ進む）
            let _ = self.end_filler(r, fx, fy, fz, d, depth);
        }
    }

    fn forward(&mut self, i: usize, r: &mut Legacy, xo: i32, yo: i32, castle: bool) {
        let c = self.pieces[i].core.clone();
        let b = c.bb;
        let Some(o) = c.orient else { return };
        let (x, y, z) = match o {
            Dir::N => (b.x0 + xo, b.y0 + yo, b.z0 - 1),
            Dir::S => (b.x0 + xo, b.y0 + yo, b.z1 + 1),
            Dir::W => (b.x0 - 1, b.y0 + yo, b.z0 + xo),
            Dir::E => (b.x1 + 1, b.y0 + yo, b.z0 + xo),
        };
        self.add(r, x, y, z, o, c.depth, castle);
    }

    fn left(&mut self, i: usize, r: &mut Legacy, yo: i32, zo: i32, castle: bool) {
        let c = self.pieces[i].core.clone();
        let b = c.bb;
        let Some(o) = c.orient else { return };
        let (x, y, z, d) = match o {
            Dir::N | Dir::S => (b.x0 - 1, b.y0 + yo, b.z0 + zo, Dir::W),
            Dir::W | Dir::E => (b.x0 + zo, b.y0 + yo, b.z0 - 1, Dir::N),
        };
        self.add(r, x, y, z, d, c.depth, castle);
    }

    fn right(&mut self, i: usize, r: &mut Legacy, yo: i32, zo: i32, castle: bool) {
        let c = self.pieces[i].core.clone();
        let b = c.bb;
        let Some(o) = c.orient else { return };
        let (x, y, z, d) = match o {
            Dir::N | Dir::S => (b.x1 + 1, b.y0 + yo, b.z0 + zo, Dir::E),
            Dir::W | Dir::E => (b.x0 + zo, b.y0 + yo, b.z1 + 1, Dir::S),
        };
        self.add(r, x, y, z, d, c.depth, castle);
    }

    /// addChildren
    fn children(&mut self, i: usize, r: &mut Legacy) {
        let k = self.pieces[i].k;
        let o = self.pieces[i].core.orient;
        match k {
            K::Std(Cls::BridgeCrossing) => {
                self.forward(i, r, 8, 3, false);
                self.left(i, r, 3, 8, false);
                self.right(i, r, 3, 8, false);
            }
            K::Std(Cls::BridgeStraight) => self.forward(i, r, 1, 3, false),
            K::Std(Cls::CorridorStairs) | K::Std(Cls::SmallCorridor) => self.forward(i, r, 1, 0, true),
            K::Std(Cls::TBalcony) => {
                let zo = if o == Some(Dir::W) || o == Some(Dir::N) { 5 } else { 1 };
                let c = r.next_int(8) > 0;
                self.left(i, r, 0, zo, c);
                let c = r.next_int(8) > 0;
                self.right(i, r, 0, zo, c);
            }
            K::Std(Cls::CastleEntrance) => self.forward(i, r, 5, 3, true),
            K::Std(Cls::CorridorCrossing) => {
                self.forward(i, r, 1, 0, true);
                self.left(i, r, 0, 1, true);
                self.right(i, r, 0, 1, true);
            }
            K::Turn { left: true, .. } => self.left(i, r, 0, 1, true),
            K::Turn { left: false, .. } => self.right(i, r, 0, 1, true),
            K::Std(Cls::StalkRoom) => {
                self.forward(i, r, 5, 3, true);
                self.forward(i, r, 5, 11, true);
            }
            K::Std(Cls::RoomCrossing) => {
                self.forward(i, r, 2, 0, false);
                self.left(i, r, 0, 2, false);
                self.right(i, r, 0, 2, false);
            }
            K::Std(Cls::StairsRoom) => self.right(i, r, 6, 2, false),
            K::Std(Cls::MonsterThrone) | K::Std(Cls::LeftTurn) | K::Std(Cls::RightTurn) | K::EndFiller { .. } => {}
        }
    }
}

/// NetherFortressStructure.generatePieces
pub fn generate(seed: i64, cx: i32, cz: i32) -> Vec<Box<dyn Piece>> {
    let mut r = large_feature_rand(seed, cx, cz);
    let d = Dir::random(&mut r);
    let start = FPiece { core: Core::new(BB::make(cx * 16 + 2, 64, cz * 16 + 2, d, 19, 10, 19), Some(d), 0), k: K::Std(Cls::BridgeCrossing) };
    let mut g = Gen {
        start_x0: start.core.bb.x0,
        start_z0: start.core.bb.z0,
        pieces: vec![start],
        bridge: (0..6).collect(),
        castle: (6..13).collect(),
        count: [0; 13],
        previous: None,
        pending: vec![],
    };
    g.children(0, &mut r);
    while !g.pending.is_empty() {
        let pos = r.next_int(g.pending.len() as i32) as usize;
        let i = g.pending.remove(pos);
        g.children(i, &mut r);
    }
    // moveInsideHeights(乱数, 48, 70)
    let bb = g.pieces.iter().skip(1).fold(g.pieces[0].core.bb, |a, p| a.encapsulate(&p.core.bb));
    let span = 70 - 48 + 1 - bb.y_span();
    let y0 = if span > 1 { 48 + r.next_int(span) } else { 48 };
    let dy = y0 - bb.y0;
    for p in g.pieces.iter_mut() {
        p.core.bb.mv(0, dy, 0);
    }
    g.pieces.into_iter().map(|p| Box::new(p) as Box<dyn Piece>).collect()
}

/// 状態の文字列（起動時に拾って登録する目印）
const fn st(s: &'static str) -> &'static str {
    s
}

fn imax(a: i32, b: i32) -> i32 {
    a.max(b)
}

fn imin(a: i32, b: i32) -> i32 {
    a.min(b)
}

const LOOT: &str = "loot_tables/chests/nether_bridge.json";

impl Piece for FPiece {
    fn core(&self) -> &Core {
        &self.core
    }
    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }
    fn place(&self, p: &mut Put, r: &mut Wg, _reference: [i32; 3]) {
        match self.k {
            K::Std(Cls::BridgeCrossing) => pp_bridge_crossing(p, r),
            K::Std(Cls::BridgeStraight) => pp_bridge_straight(p, r),
            K::Std(Cls::RoomCrossing) => pp_room_crossing(p, r),
            K::Std(Cls::StairsRoom) => pp_stairs_room(p, r),
            K::Std(Cls::MonsterThrone) => pp_monster_throne(p, r),
            K::Std(Cls::CastleEntrance) => pp_castle_entrance(p, r),
            K::Std(Cls::SmallCorridor) => pp_castle_small_corridor_piece(p, r),
            K::Std(Cls::CorridorCrossing) => pp_castle_small_corridor_crossing_piece(p, r),
            K::Std(Cls::CorridorStairs) => pp_castle_corridor_stairs_piece(p, r),
            K::Std(Cls::TBalcony) => pp_castle_corridor_t_balcony_piece(p, r),
            K::Std(Cls::StalkRoom) => pp_castle_stalk_room(p, r),
            K::Turn { left: true, chest } => pp_castle_small_corridor_left_turn_piece(p, r, chest),
            K::Turn { left: false, chest } => pp_castle_small_corridor_right_turn_piece(p, r, chest),
            K::Std(Cls::LeftTurn) | K::Std(Cls::RightTurn) => {}
            K::EndFiller { seed } => pp_bridge_end_filler(p, seed),
        }
    }
}

/// BridgeCrossing.postProcess
fn pp_bridge_crossing(p: &mut Put, r: &mut Wg) {
    let _ = &r;
    p.fill(7, 3, 0, 11, 4, 18, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(0, 3, 7, 18, 4, 11, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(8, 5, 0, 10, 7, 18, st("air"), st("air"), false);
    p.fill(0, 5, 8, 18, 7, 10, st("air"), st("air"), false);
    p.fill(7, 5, 0, 7, 5, 7, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(7, 5, 11, 7, 5, 18, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(11, 5, 0, 11, 5, 7, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(11, 5, 11, 11, 5, 18, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(0, 5, 7, 7, 5, 7, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(11, 5, 7, 18, 5, 7, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(0, 5, 11, 7, 5, 11, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(11, 5, 11, 18, 5, 11, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(7, 2, 0, 11, 2, 5, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(7, 2, 13, 11, 2, 18, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(7, 0, 0, 11, 1, 3, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(7, 0, 15, 11, 1, 18, st("nether_bricks"), st("nether_bricks"), false);
    for x in 7..=11 {
        for z in 0..=2 {
            p.column_down(st("nether_bricks"), x, -1, z);
            p.column_down(st("nether_bricks"), x, -1, 18 - z);
        }
    }
    p.fill(0, 2, 7, 5, 2, 11, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(13, 2, 7, 18, 2, 11, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(0, 0, 7, 3, 1, 11, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(15, 0, 7, 18, 1, 11, st("nether_bricks"), st("nether_bricks"), false);
    for x in 0..=2 {
        for z in 7..=11 {
            p.column_down(st("nether_bricks"), x, -1, z);
            p.column_down(st("nether_bricks"), 18 - x, -1, z);
        }
    }
}

/// BridgeEndFiller.postProcess
fn pp_bridge_end_filler(p: &mut Put, seed: i32) {
    let mut sr = Legacy::new(seed as i64);
    for x in 0..=4 {
        for y in 3..=4 {
            let z = sr.next_int(8);
            p.fill(x, y, 0, x, y, z, st("nether_bricks"), st("nether_bricks"), false);
        }
    }
    let mut z = sr.next_int(8);
    p.fill(0, 5, 0, 0, 5, z, st("nether_bricks"), st("nether_bricks"), false);
    z = sr.next_int(8);
    p.fill(4, 5, 0, 4, 5, z, st("nether_bricks"), st("nether_bricks"), false);
    for x in 0..=4 {
        let zx = sr.next_int(5);
        p.fill(x, 2, 0, x, 2, zx, st("nether_bricks"), st("nether_bricks"), false);
    }
    for x in 0..=4 {
        for y in 0..=1 {
            let zx = sr.next_int(3);
            p.fill(x, y, 0, x, y, zx, st("nether_bricks"), st("nether_bricks"), false);
        }
    }
}

/// BridgeStraight.postProcess
fn pp_bridge_straight(p: &mut Put, r: &mut Wg) {
    let _ = &r;
    p.fill(0, 3, 0, 4, 4, 18, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(1, 5, 0, 3, 7, 18, st("air"), st("air"), false);
    p.fill(0, 5, 0, 0, 5, 18, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(4, 5, 0, 4, 5, 18, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(0, 2, 0, 4, 2, 5, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(0, 2, 13, 4, 2, 18, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(0, 0, 0, 4, 1, 3, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(0, 0, 15, 4, 1, 18, st("nether_bricks"), st("nether_bricks"), false);
    for x in 0..=4 {
        for z in 0..=2 {
            p.column_down(st("nether_bricks"), x, -1, z);
            p.column_down(st("nether_bricks"), x, -1, 18 - z);
        }
    }
    p.fill(0, 1, 1, 0, 4, 1, st("nether_brick_fence[east=true,north=true,south=true]"), st("nether_brick_fence[east=true,north=true,south=true]"), false);
    p.fill(0, 3, 4, 0, 4, 4, st("nether_brick_fence[east=true,north=true,south=true]"), st("nether_brick_fence[east=true,north=true,south=true]"), false);
    p.fill(0, 3, 14, 0, 4, 14, st("nether_brick_fence[east=true,north=true,south=true]"), st("nether_brick_fence[east=true,north=true,south=true]"), false);
    p.fill(0, 1, 17, 0, 4, 17, st("nether_brick_fence[east=true,north=true,south=true]"), st("nether_brick_fence[east=true,north=true,south=true]"), false);
    p.fill(4, 1, 1, 4, 4, 1, st("nether_brick_fence[north=true,south=true,west=true]"), st("nether_brick_fence[north=true,south=true,west=true]"), false);
    p.fill(4, 3, 4, 4, 4, 4, st("nether_brick_fence[north=true,south=true,west=true]"), st("nether_brick_fence[north=true,south=true,west=true]"), false);
    p.fill(4, 3, 14, 4, 4, 14, st("nether_brick_fence[north=true,south=true,west=true]"), st("nether_brick_fence[north=true,south=true,west=true]"), false);
    p.fill(4, 1, 17, 4, 4, 17, st("nether_brick_fence[north=true,south=true,west=true]"), st("nether_brick_fence[north=true,south=true,west=true]"), false);
}

/// CastleCorridorStairsPiece.postProcess
fn pp_castle_corridor_stairs_piece(p: &mut Put, r: &mut Wg) {
    let _ = &r;
    for step in 0..=9 {
        let floor = imax(1, 7 - step);
        let roof = imin(imax(floor + 5, 14 - step), 13);
        let z = step;
        p.fill(0, 0, z, 4, floor, z, st("nether_bricks"), st("nether_bricks"), false);
        p.fill(1, floor + 1, z, 3, roof - 1, z, st("air"), st("air"), false);
        if step <= 6 {
            p.put(st("nether_brick_stairs[facing=south]"), 1, floor + 1, z);
            p.put(st("nether_brick_stairs[facing=south]"), 2, floor + 1, z);
            p.put(st("nether_brick_stairs[facing=south]"), 3, floor + 1, z);
        }
        p.fill(0, roof, z, 4, roof, z, st("nether_bricks"), st("nether_bricks"), false);
        p.fill(0, floor + 1, z, 0, roof - 1, z, st("nether_bricks"), st("nether_bricks"), false);
        p.fill(4, floor + 1, z, 4, roof - 1, z, st("nether_bricks"), st("nether_bricks"), false);
        if (step & 1) == 0 {
            p.fill(0, floor + 2, z, 0, floor + 3, z, st("nether_brick_fence[north=true,south=true]"), st("nether_brick_fence[north=true,south=true]"), false);
            p.fill(4, floor + 2, z, 4, floor + 3, z, st("nether_brick_fence[north=true,south=true]"), st("nether_brick_fence[north=true,south=true]"), false);
        }
        for x in 0..=4 {
            p.column_down(st("nether_bricks"), x, -1, z);
        }
    }
}

/// CastleCorridorTBalconyPiece.postProcess
fn pp_castle_corridor_t_balcony_piece(p: &mut Put, r: &mut Wg) {
    let _ = &r;
    p.fill(0, 0, 0, 8, 1, 8, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(0, 2, 0, 8, 5, 8, st("air"), st("air"), false);
    p.fill(0, 6, 0, 8, 6, 5, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(0, 2, 0, 2, 5, 0, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(6, 2, 0, 8, 5, 0, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(1, 3, 0, 1, 4, 0, st("nether_brick_fence[east=true,west=true]"), st("nether_brick_fence[east=true,west=true]"), false);
    p.fill(7, 3, 0, 7, 4, 0, st("nether_brick_fence[east=true,west=true]"), st("nether_brick_fence[east=true,west=true]"), false);
    p.fill(0, 2, 4, 8, 2, 8, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(1, 1, 4, 2, 2, 4, st("air"), st("air"), false);
    p.fill(6, 1, 4, 7, 2, 4, st("air"), st("air"), false);
    p.fill(1, 3, 8, 7, 3, 8, st("nether_brick_fence[east=true,west=true]"), st("nether_brick_fence[east=true,west=true]"), false);
    p.put(st("nether_brick_fence[east=true,south=true]"), 0, 3, 8);
    p.put(st("nether_brick_fence[south=true,west=true]"), 8, 3, 8);
    p.fill(0, 3, 6, 0, 3, 7, st("nether_brick_fence[north=true,south=true]"), st("nether_brick_fence[north=true,south=true]"), false);
    p.fill(8, 3, 6, 8, 3, 7, st("nether_brick_fence[north=true,south=true]"), st("nether_brick_fence[north=true,south=true]"), false);
    p.fill(0, 3, 4, 0, 5, 5, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(8, 3, 4, 8, 5, 5, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(1, 3, 5, 2, 5, 5, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(6, 3, 5, 7, 5, 5, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(1, 4, 5, 1, 5, 5, st("nether_brick_fence[east=true,west=true]"), st("nether_brick_fence[east=true,west=true]"), false);
    p.fill(7, 4, 5, 7, 5, 5, st("nether_brick_fence[east=true,west=true]"), st("nether_brick_fence[east=true,west=true]"), false);
    for z in 0..=5 {
        for x in 0..=8 {
            p.column_down(st("nether_bricks"), x, -1, z);
        }
    }
}

/// CastleEntrance.postProcess
fn pp_castle_entrance(p: &mut Put, r: &mut Wg) {
    let _ = &r;
    p.fill(0, 3, 0, 12, 4, 12, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(0, 5, 0, 12, 13, 12, st("air"), st("air"), false);
    p.fill(0, 5, 0, 1, 12, 12, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(11, 5, 0, 12, 12, 12, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(2, 5, 11, 4, 12, 12, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(8, 5, 11, 10, 12, 12, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(5, 9, 11, 7, 12, 12, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(2, 5, 0, 4, 12, 1, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(8, 5, 0, 10, 12, 1, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(5, 9, 0, 7, 12, 1, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(2, 11, 2, 10, 12, 10, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(5, 8, 0, 7, 8, 0, st("nether_brick_fence"), st("nether_brick_fence"), false);
    for i in (1..=11).step_by(2) {
        p.fill(i, 10, 0, i, 11, 0, st("nether_brick_fence[east=true,west=true]"), st("nether_brick_fence[east=true,west=true]"), false);
        p.fill(i, 10, 12, i, 11, 12, st("nether_brick_fence[east=true,west=true]"), st("nether_brick_fence[east=true,west=true]"), false);
        p.fill(0, 10, i, 0, 11, i, st("nether_brick_fence[north=true,south=true]"), st("nether_brick_fence[north=true,south=true]"), false);
        p.fill(12, 10, i, 12, 11, i, st("nether_brick_fence[north=true,south=true]"), st("nether_brick_fence[north=true,south=true]"), false);
        p.put(st("nether_bricks"), i, 13, 0);
        p.put(st("nether_bricks"), i, 13, 12);
        p.put(st("nether_bricks"), 0, 13, i);
        p.put(st("nether_bricks"), 12, 13, i);
        if i != 11 {
            p.put(st("nether_brick_fence[east=true,west=true]"), i + 1, 13, 0);
            p.put(st("nether_brick_fence[east=true,west=true]"), i + 1, 13, 12);
            p.put(st("nether_brick_fence[north=true,south=true]"), 0, 13, i + 1);
            p.put(st("nether_brick_fence[north=true,south=true]"), 12, 13, i + 1);
        }
    }
    p.put(st("nether_brick_fence[east=true,north=true]"), 0, 13, 0);
    p.put(st("nether_brick_fence[east=true,south=true]"), 0, 13, 12);
    p.put(st("nether_brick_fence[south=true,west=true]"), 12, 13, 12);
    p.put(st("nether_brick_fence[north=true,west=true]"), 12, 13, 0);
    for z in (3..=9).step_by(2) {
        p.fill(1, 7, z, 1, 8, z, st("nether_brick_fence[north=true,south=true,west=true]"), st("nether_brick_fence[north=true,south=true,west=true]"), false);
        p.fill(11, 7, z, 11, 8, z, st("nether_brick_fence[east=true,north=true,south=true]"), st("nether_brick_fence[east=true,north=true,south=true]"), false);
    }
    p.fill(4, 2, 0, 8, 2, 12, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(0, 2, 4, 12, 2, 8, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(4, 0, 0, 8, 1, 3, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(4, 0, 9, 8, 1, 12, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(0, 0, 4, 3, 1, 8, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(9, 0, 4, 12, 1, 8, st("nether_bricks"), st("nether_bricks"), false);
    for x in 4..=8 {
        for z in 0..=2 {
            p.column_down(st("nether_bricks"), x, -1, z);
            p.column_down(st("nether_bricks"), x, -1, 12 - z);
        }
    }
    for x in 0..=2 {
        for z in 4..=8 {
            p.column_down(st("nether_bricks"), x, -1, z);
            p.column_down(st("nether_bricks"), 12 - x, -1, z);
        }
    }
    p.fill(5, 5, 5, 7, 5, 7, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(6, 1, 6, 6, 4, 6, st("air"), st("air"), false);
    p.put(st("nether_bricks"), 6, 0, 6);
    p.put(st("lava"), 6, 5, 6);
}

/// CastleSmallCorridorCrossingPiece.postProcess
fn pp_castle_small_corridor_crossing_piece(p: &mut Put, r: &mut Wg) {
    let _ = &r;
    p.fill(0, 0, 0, 4, 1, 4, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(0, 2, 0, 4, 5, 4, st("air"), st("air"), false);
    p.fill(0, 2, 0, 0, 5, 0, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(4, 2, 0, 4, 5, 0, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(0, 2, 4, 0, 5, 4, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(4, 2, 4, 4, 5, 4, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(0, 6, 0, 4, 6, 4, st("nether_bricks"), st("nether_bricks"), false);
    for x in 0..=4 {
        for z in 0..=4 {
            p.column_down(st("nether_bricks"), x, -1, z);
        }
    }
}

/// CastleSmallCorridorLeftTurnPiece.postProcess
fn pp_castle_small_corridor_left_turn_piece(p: &mut Put, r: &mut Wg, chest: bool) {
    let _ = &r;
    p.fill(0, 0, 0, 4, 1, 4, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(0, 2, 0, 4, 5, 4, st("air"), st("air"), false);
    p.fill(4, 2, 0, 4, 5, 4, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(4, 3, 1, 4, 4, 1, st("nether_brick_fence[north=true,south=true]"), st("nether_brick_fence[north=true,south=true]"), false);
    p.fill(4, 3, 3, 4, 4, 3, st("nether_brick_fence[north=true,south=true]"), st("nether_brick_fence[north=true,south=true]"), false);
    p.fill(0, 2, 0, 0, 5, 0, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(0, 2, 4, 3, 5, 4, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(1, 3, 4, 1, 4, 4, st("nether_brick_fence[east=true,west=true]"), st("nether_brick_fence[east=true,west=true]"), false);
    p.fill(3, 3, 4, 3, 4, 4, st("nether_brick_fence[east=true,west=true]"), st("nether_brick_fence[east=true,west=true]"), false);
    if chest {
        p.chest(r, 3, 2, 3, LOOT);
    }
    p.fill(0, 6, 0, 4, 6, 4, st("nether_bricks"), st("nether_bricks"), false);
    for x in 0..=4 {
        for z in 0..=4 {
            p.column_down(st("nether_bricks"), x, -1, z);
        }
    }
}

/// CastleSmallCorridorPiece.postProcess
fn pp_castle_small_corridor_piece(p: &mut Put, r: &mut Wg) {
    let _ = &r;
    p.fill(0, 0, 0, 4, 1, 4, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(0, 2, 0, 4, 5, 4, st("air"), st("air"), false);
    p.fill(0, 2, 0, 0, 5, 4, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(4, 2, 0, 4, 5, 4, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(0, 3, 1, 0, 4, 1, st("nether_brick_fence[north=true,south=true]"), st("nether_brick_fence[north=true,south=true]"), false);
    p.fill(0, 3, 3, 0, 4, 3, st("nether_brick_fence[north=true,south=true]"), st("nether_brick_fence[north=true,south=true]"), false);
    p.fill(4, 3, 1, 4, 4, 1, st("nether_brick_fence[north=true,south=true]"), st("nether_brick_fence[north=true,south=true]"), false);
    p.fill(4, 3, 3, 4, 4, 3, st("nether_brick_fence[north=true,south=true]"), st("nether_brick_fence[north=true,south=true]"), false);
    p.fill(0, 6, 0, 4, 6, 4, st("nether_bricks"), st("nether_bricks"), false);
    for x in 0..=4 {
        for z in 0..=4 {
            p.column_down(st("nether_bricks"), x, -1, z);
        }
    }
}

/// CastleSmallCorridorRightTurnPiece.postProcess
fn pp_castle_small_corridor_right_turn_piece(p: &mut Put, r: &mut Wg, chest: bool) {
    let _ = &r;
    p.fill(0, 0, 0, 4, 1, 4, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(0, 2, 0, 4, 5, 4, st("air"), st("air"), false);
    p.fill(0, 2, 0, 0, 5, 4, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(0, 3, 1, 0, 4, 1, st("nether_brick_fence[north=true,south=true]"), st("nether_brick_fence[north=true,south=true]"), false);
    p.fill(0, 3, 3, 0, 4, 3, st("nether_brick_fence[north=true,south=true]"), st("nether_brick_fence[north=true,south=true]"), false);
    p.fill(4, 2, 0, 4, 5, 0, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(1, 2, 4, 4, 5, 4, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(1, 3, 4, 1, 4, 4, st("nether_brick_fence[east=true,west=true]"), st("nether_brick_fence[east=true,west=true]"), false);
    p.fill(3, 3, 4, 3, 4, 4, st("nether_brick_fence[east=true,west=true]"), st("nether_brick_fence[east=true,west=true]"), false);
    if chest {
        p.chest(r, 1, 2, 3, LOOT);
    }
    p.fill(0, 6, 0, 4, 6, 4, st("nether_bricks"), st("nether_bricks"), false);
    for x in 0..=4 {
        for z in 0..=4 {
            p.column_down(st("nether_bricks"), x, -1, z);
        }
    }
}

/// CastleStalkRoom.postProcess
fn pp_castle_stalk_room(p: &mut Put, r: &mut Wg) {
    let _ = &r;
    p.fill(0, 3, 0, 12, 4, 12, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(0, 5, 0, 12, 13, 12, st("air"), st("air"), false);
    p.fill(0, 5, 0, 1, 12, 12, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(11, 5, 0, 12, 12, 12, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(2, 5, 11, 4, 12, 12, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(8, 5, 11, 10, 12, 12, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(5, 9, 11, 7, 12, 12, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(2, 5, 0, 4, 12, 1, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(8, 5, 0, 10, 12, 1, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(5, 9, 0, 7, 12, 1, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(2, 11, 2, 10, 12, 10, st("nether_bricks"), st("nether_bricks"), false);
    for i in (1..=11).step_by(2) {
        p.fill(i, 10, 0, i, 11, 0, st("nether_brick_fence[east=true,west=true]"), st("nether_brick_fence[east=true,west=true]"), false);
        p.fill(i, 10, 12, i, 11, 12, st("nether_brick_fence[east=true,west=true]"), st("nether_brick_fence[east=true,west=true]"), false);
        p.fill(0, 10, i, 0, 11, i, st("nether_brick_fence[north=true,south=true]"), st("nether_brick_fence[north=true,south=true]"), false);
        p.fill(12, 10, i, 12, 11, i, st("nether_brick_fence[north=true,south=true]"), st("nether_brick_fence[north=true,south=true]"), false);
        p.put(st("nether_bricks"), i, 13, 0);
        p.put(st("nether_bricks"), i, 13, 12);
        p.put(st("nether_bricks"), 0, 13, i);
        p.put(st("nether_bricks"), 12, 13, i);
        if i != 11 {
            p.put(st("nether_brick_fence[east=true,west=true]"), i + 1, 13, 0);
            p.put(st("nether_brick_fence[east=true,west=true]"), i + 1, 13, 12);
            p.put(st("nether_brick_fence[north=true,south=true]"), 0, 13, i + 1);
            p.put(st("nether_brick_fence[north=true,south=true]"), 12, 13, i + 1);
        }
    }
    p.put(st("nether_brick_fence[east=true,north=true]"), 0, 13, 0);
    p.put(st("nether_brick_fence[east=true,south=true]"), 0, 13, 12);
    p.put(st("nether_brick_fence[south=true,west=true]"), 12, 13, 12);
    p.put(st("nether_brick_fence[north=true,west=true]"), 12, 13, 0);
    for z in (3..=9).step_by(2) {
        p.fill(1, 7, z, 1, 8, z, st("nether_brick_fence[north=true,south=true,west=true]"), st("nether_brick_fence[north=true,south=true,west=true]"), false);
        p.fill(11, 7, z, 11, 8, z, st("nether_brick_fence[east=true,north=true,south=true]"), st("nether_brick_fence[east=true,north=true,south=true]"), false);
    }
    for i in 0..=6 {
        let z = i + 4;
        for x in 5..=7 {
            p.put(st("nether_brick_stairs[facing=north]"), x, 5 + i, z);
        }
        if z >= 5 && z <= 8 {
            p.fill(5, 5, z, 7, i + 4, z, st("nether_bricks"), st("nether_bricks"), false);
        } else if z >= 9 && z <= 10 {
            p.fill(5, 8, z, 7, i + 4, z, st("nether_bricks"), st("nether_bricks"), false);
        }
        if i >= 1 {
            p.fill(5, 6 + i, z, 7, 9 + i, z, st("air"), st("air"), false);
        }
    }
    for x in 5..=7 {
        p.put(st("nether_brick_stairs[facing=north]"), x, 12, 11);
    }
    p.fill(5, 6, 7, 5, 7, 7, st("nether_brick_fence[east=true,north=true,south=true]"), st("nether_brick_fence[east=true,north=true,south=true]"), false);
    p.fill(7, 6, 7, 7, 7, 7, st("nether_brick_fence[north=true,south=true,west=true]"), st("nether_brick_fence[north=true,south=true,west=true]"), false);
    p.fill(5, 13, 12, 7, 13, 12, st("air"), st("air"), false);
    p.fill(2, 5, 2, 3, 5, 3, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(2, 5, 9, 3, 5, 10, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(2, 5, 4, 2, 5, 8, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(9, 5, 2, 10, 5, 3, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(9, 5, 9, 10, 5, 10, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(10, 5, 4, 10, 5, 8, st("nether_bricks"), st("nether_bricks"), false);
    p.put(st("nether_brick_stairs[facing=west]"), 4, 5, 2);
    p.put(st("nether_brick_stairs[facing=west]"), 4, 5, 3);
    p.put(st("nether_brick_stairs[facing=west]"), 4, 5, 9);
    p.put(st("nether_brick_stairs[facing=west]"), 4, 5, 10);
    p.put(st("nether_brick_stairs[facing=east]"), 8, 5, 2);
    p.put(st("nether_brick_stairs[facing=east]"), 8, 5, 3);
    p.put(st("nether_brick_stairs[facing=east]"), 8, 5, 9);
    p.put(st("nether_brick_stairs[facing=east]"), 8, 5, 10);
    p.fill(3, 4, 4, 4, 4, 8, st("soul_sand"), st("soul_sand"), false);
    p.fill(8, 4, 4, 9, 4, 8, st("soul_sand"), st("soul_sand"), false);
    p.fill(3, 5, 4, 4, 5, 8, st("nether_wart"), st("nether_wart"), false);
    p.fill(8, 5, 4, 9, 5, 8, st("nether_wart"), st("nether_wart"), false);
    p.fill(4, 2, 0, 8, 2, 12, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(0, 2, 4, 12, 2, 8, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(4, 0, 0, 8, 1, 3, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(4, 0, 9, 8, 1, 12, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(0, 0, 4, 3, 1, 8, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(9, 0, 4, 12, 1, 8, st("nether_bricks"), st("nether_bricks"), false);
    for x in 4..=8 {
        for z in 0..=2 {
            p.column_down(st("nether_bricks"), x, -1, z);
            p.column_down(st("nether_bricks"), x, -1, 12 - z);
        }
    }
    for x in 0..=2 {
        for z in 4..=8 {
            p.column_down(st("nether_bricks"), x, -1, z);
            p.column_down(st("nether_bricks"), 12 - x, -1, z);
        }
    }
}

/// MonsterThrone.postProcess
fn pp_monster_throne(p: &mut Put, r: &mut Wg) {
    let _ = &r;
    p.fill(0, 2, 0, 6, 7, 7, st("air"), st("air"), false);
    p.fill(1, 0, 0, 5, 1, 7, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(1, 2, 1, 5, 2, 7, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(1, 3, 2, 5, 3, 7, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(1, 4, 3, 5, 4, 7, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(1, 2, 0, 1, 4, 2, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(5, 2, 0, 5, 4, 2, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(1, 5, 2, 1, 5, 3, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(5, 5, 2, 5, 5, 3, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(0, 5, 3, 0, 5, 8, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(6, 5, 3, 6, 5, 8, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(1, 5, 8, 5, 5, 8, st("nether_bricks"), st("nether_bricks"), false);
    p.put(st("nether_brick_fence[west=true]"), 1, 6, 3);
    p.put(st("nether_brick_fence[east=true]"), 5, 6, 3);
    p.put(st("nether_brick_fence[east=true,north=true]"), 0, 6, 3);
    p.put(st("nether_brick_fence[north=true,west=true]"), 6, 6, 3);
    p.fill(0, 6, 4, 0, 6, 7, st("nether_brick_fence[north=true,south=true]"), st("nether_brick_fence[north=true,south=true]"), false);
    p.fill(6, 6, 4, 6, 6, 7, st("nether_brick_fence[north=true,south=true]"), st("nether_brick_fence[north=true,south=true]"), false);
    p.put(st("nether_brick_fence[east=true,south=true]"), 0, 6, 8);
    p.put(st("nether_brick_fence[south=true,west=true]"), 6, 6, 8);
    p.fill(1, 6, 8, 5, 6, 8, st("nether_brick_fence[east=true,west=true]"), st("nether_brick_fence[east=true,west=true]"), false);
    p.put(st("nether_brick_fence[east=true]"), 1, 7, 8);
    p.fill(2, 7, 8, 4, 7, 8, st("nether_brick_fence[east=true,west=true]"), st("nether_brick_fence[east=true,west=true]"), false);
    p.put(st("nether_brick_fence[west=true]"), 5, 7, 8);
    p.put(st("nether_brick_fence[east=true]"), 2, 8, 8);
    p.put(st("nether_brick_fence[east=true,west=true]"), 3, 8, 8);
    p.put(st("nether_brick_fence[west=true]"), 4, 8, 8);
    p.spawner(3, 5, 5, "minecraft:blaze");
    for x in 0..=6 {
        for z in 0..=6 {
            p.column_down(st("nether_bricks"), x, -1, z);
        }
    }
}

/// RoomCrossing.postProcess
fn pp_room_crossing(p: &mut Put, r: &mut Wg) {
    let _ = &r;
    p.fill(0, 0, 0, 6, 1, 6, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(0, 2, 0, 6, 7, 6, st("air"), st("air"), false);
    p.fill(0, 2, 0, 1, 6, 0, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(0, 2, 6, 1, 6, 6, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(5, 2, 0, 6, 6, 0, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(5, 2, 6, 6, 6, 6, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(0, 2, 0, 0, 6, 1, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(0, 2, 5, 0, 6, 6, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(6, 2, 0, 6, 6, 1, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(6, 2, 5, 6, 6, 6, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(2, 6, 0, 4, 6, 0, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(2, 5, 0, 4, 5, 0, st("nether_brick_fence[east=true,west=true]"), st("nether_brick_fence[east=true,west=true]"), false);
    p.fill(2, 6, 6, 4, 6, 6, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(2, 5, 6, 4, 5, 6, st("nether_brick_fence[east=true,west=true]"), st("nether_brick_fence[east=true,west=true]"), false);
    p.fill(0, 6, 2, 0, 6, 4, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(0, 5, 2, 0, 5, 4, st("nether_brick_fence[north=true,south=true]"), st("nether_brick_fence[north=true,south=true]"), false);
    p.fill(6, 6, 2, 6, 6, 4, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(6, 5, 2, 6, 5, 4, st("nether_brick_fence[north=true,south=true]"), st("nether_brick_fence[north=true,south=true]"), false);
    for x in 0..=6 {
        for z in 0..=6 {
            p.column_down(st("nether_bricks"), x, -1, z);
        }
    }
}

/// StairsRoom.postProcess
fn pp_stairs_room(p: &mut Put, r: &mut Wg) {
    let _ = &r;
    p.fill(0, 0, 0, 6, 1, 6, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(0, 2, 0, 6, 10, 6, st("air"), st("air"), false);
    p.fill(0, 2, 0, 1, 8, 0, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(5, 2, 0, 6, 8, 0, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(0, 2, 1, 0, 8, 6, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(6, 2, 1, 6, 8, 6, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(1, 2, 6, 5, 8, 6, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(0, 3, 2, 0, 5, 4, st("nether_brick_fence[north=true,south=true]"), st("nether_brick_fence[north=true,south=true]"), false);
    p.fill(6, 3, 2, 6, 5, 2, st("nether_brick_fence[north=true,south=true]"), st("nether_brick_fence[north=true,south=true]"), false);
    p.fill(6, 3, 4, 6, 5, 4, st("nether_brick_fence[north=true,south=true]"), st("nether_brick_fence[north=true,south=true]"), false);
    p.put(st("nether_bricks"), 5, 2, 5);
    p.fill(4, 2, 5, 4, 3, 5, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(3, 2, 5, 3, 4, 5, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(2, 2, 5, 2, 5, 5, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(1, 2, 5, 1, 6, 5, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(1, 7, 1, 5, 7, 4, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(6, 8, 2, 6, 8, 4, st("air"), st("air"), false);
    p.fill(2, 6, 0, 4, 8, 0, st("nether_bricks"), st("nether_bricks"), false);
    p.fill(2, 5, 0, 4, 5, 0, st("nether_brick_fence[east=true,west=true]"), st("nether_brick_fence[east=true,west=true]"), false);
    for x in 0..=6 {
        for z in 0..=6 {
            p.column_down(st("nether_bricks"), x, -1, z);
        }
    }
}
