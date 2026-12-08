//! 森の洋館（Java 26.3 の WoodlandMansionStructure・WoodlandMansionPieces と同じ計算）。
//! 11×11 の升目に廊下と部屋を決め、型（woodland_mansion/*）を並べる。最後に建物の下を丸石で埋める（afterPlace）。

use super::templ::{self, Mirror, Settings};
use super::*;
use crate::worldgen::template as tp;

/// 状態の文字列（起動時に拾って登録する目印）
const fn st(s: &'static str) -> &'static str {
    s
}

const COBBLE: &str = st("cobblestone");

// 向き: 0 北・1 東・2 南・3 西（Plane.HORIZONTAL の順）。4 は上（隠し部屋の印）
const N: i32 = 0;
const E: i32 = 1;
const S: i32 = 2;
const W: i32 = 3;
const UP: i32 = 4;

fn step(d: i32) -> (i32, i32) {
    match d {
        0 => (0, -1),
        1 => (1, 0),
        2 => (0, 1),
        _ => (-1, 0),
    }
}
fn cw(d: i32) -> i32 {
    (d + 1) & 3
}
fn ccw(d: i32) -> i32 {
    (d + 3) & 3
}
fn opp(d: i32) -> i32 {
    (d + 2) & 3
}
/// Direction.from2DDataValue（0 南・1 西・2 北・3 東）
fn from_2d(i: i32) -> i32 {
    [S, W, N, E][(i & 3) as usize]
}
/// Rotation.rotate（回し方 rot は時計回りの 90 度の数）
fn rotd(rot: u8, d: i32) -> i32 {
    (d + rot as i32) & 3
}
fn rel(p: [i32; 3], d: i32, n: i32) -> [i32; 3] {
    let (dx, dz) = step(d);
    [p[0] + dx * n, p[1], p[2] + dz * n]
}
fn above(p: [i32; 3], n: i32) -> [i32; 3] {
    [p[0], p[1] + n, p[2]]
}

/// SimpleGrid
#[derive(Clone)]
struct Grid {
    g: Vec<i32>,
    w: i32,
    h: i32,
    outside: i32,
}

impl Grid {
    fn new(w: i32, h: i32, outside: i32) -> Grid {
        Grid { g: vec![0; (w * h) as usize], w, h, outside }
    }
    fn set(&mut self, x: i32, y: i32, v: i32) {
        if x >= 0 && x < self.w && y >= 0 && y < self.h {
            self.g[(x * self.h + y) as usize] = v;
        }
    }
    fn set_box(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, v: i32) {
        for y in y0..=y1 {
            for x in x0..=x1 {
                self.set(x, y, v);
            }
        }
    }
    fn get(&self, x: i32, y: i32) -> i32 {
        if x >= 0 && x < self.w && y >= 0 && y < self.h { self.g[(x * self.h + y) as usize] } else { self.outside }
    }
    fn setif(&mut self, x: i32, y: i32, ifv: i32, v: i32) {
        if self.get(x, y) == ifv {
            self.set(x, y, v);
        }
    }
    fn edges_to(&self, x: i32, y: i32, v: i32) -> bool {
        self.get(x - 1, y) == v || self.get(x + 1, y) == v || self.get(x, y + 1) == v || self.get(x, y - 1) == v
    }
}

fn is_house(g: &Grid, x: i32, y: i32) -> bool {
    matches!(g.get(x, y), 1..=4)
}

/// MansionGrid
struct MGrid {
    base: Grid,
    third: Grid,
    rooms: [Grid; 3],
    ex: i32,
    ey: i32,
}

fn shuffle<T>(v: &mut [T], r: &mut Legacy) {
    for i in (2..=v.len()).rev() {
        let j = r.next_int(i as i32) as usize;
        v.swap(i - 1, j);
    }
}

impl MGrid {
    fn new(r: &mut Legacy) -> MGrid {
        let (ex, ey) = (7, 4);
        let mut base = Grid::new(11, 11, 5);
        base.set_box(ex, ey, ex + 1, ey + 1, 3);
        base.set_box(ex - 1, ey, ex - 1, ey + 1, 2);
        base.set_box(ex + 2, ey - 2, ex + 3, ey + 3, 5);
        base.set_box(ex + 1, ey - 2, ex + 1, ey - 1, 1);
        base.set_box(ex + 1, ey + 2, ex + 1, ey + 3, 1);
        base.set(ex - 1, ey - 1, 1);
        base.set(ex - 1, ey + 2, 1);
        base.set_box(0, 0, 11, 1, 5);
        base.set_box(0, 9, 11, 11, 5);
        corridor(&mut base, ex, ey - 2, W, 6, r);
        corridor(&mut base, ex, ey + 3, W, 6, r);
        corridor(&mut base, ex - 2, ey - 1, W, 3, r);
        corridor(&mut base, ex - 2, ey + 2, W, 3, r);
        while clean_edges(&mut base) {}
        let mut m = MGrid { third: Grid::new(11, 11, 5), rooms: [Grid::new(11, 11, 5), Grid::new(11, 11, 5), Grid::new(11, 11, 5)], base, ex, ey };
        identify(&m.base, &mut m.rooms[0], r);
        identify(&m.base, &mut m.rooms[1], r);
        m.rooms[0].set_box(ex + 1, ey, ex + 1, ey + 1, 8388608);
        m.rooms[1].set_box(ex + 1, ey, ex + 1, ey + 1, 8388608);
        m.third = Grid::new(m.base.w, m.base.h, 5);
        m.setup_third(r);
        let third = m.third.clone();
        identify(&third, &mut m.rooms[2], r);
        m
    }

    fn is_room_id(&self, x: i32, y: i32, floor: usize, id: i32) -> bool {
        (self.rooms[floor].get(x, y) & 65535) == id
    }

    fn room_dir_1x2(&self, x: i32, y: i32, floor: usize, id: i32) -> Option<i32> {
        (0..4).find(|&d| {
            let (dx, dz) = step(d);
            self.is_room_id(x + dx, y + dz, floor, id)
        })
    }

    fn setup_third(&mut self, r: &mut Legacy) {
        let mut cand = vec![];
        for y in 0..self.third.h {
            for x in 0..self.third.w {
                let d = self.rooms[1].get(x, y);
                if d & 983040 == 131072 && d & 2097152 == 2097152 {
                    cand.push((x, y));
                }
            }
        }
        let (w, h) = (self.third.w, self.third.h);
        if cand.is_empty() {
            self.third.set_box(0, 0, w, h, 5);
            return;
        }
        let (rx, ry) = cand[r.next_int(cand.len() as i32) as usize];
        let data = self.rooms[1].get(rx, ry);
        self.rooms[1].set(rx, ry, data | 4194304);
        let rd = self.room_dir_1x2(rx, ry, 1, data & 65535).unwrap_or(N);
        let (dx, dz) = step(rd);
        let (ex, ey) = (rx + dx, ry + dz);
        for y in 0..h {
            for x in 0..w {
                if !is_house(&self.base, x, y) {
                    self.third.set(x, y, 5);
                } else if x == rx && y == ry {
                    self.third.set(x, y, 3);
                } else if x == ex && y == ey {
                    self.third.set(x, y, 3);
                    self.rooms[2].set(x, y, 8388608);
                }
            }
        }
        let dirs: Vec<i32> = (0..4)
            .filter(|&d| {
                let (a, b) = step(d);
                self.third.get(ex + a, ey + b) == 0
            })
            .collect();
        if dirs.is_empty() {
            self.third.set_box(0, 0, w, h, 5);
            self.rooms[1].set(rx, ry, data);
        } else {
            let cd = dirs[r.next_int(dirs.len() as i32) as usize];
            let (a, b) = step(cd);
            corridor(&mut self.third, ex + a, ey + b, cd, 4, r);
            while clean_edges(&mut self.third) {}
        }
    }
}

/// recursiveCorridor
fn corridor(g: &mut Grid, x: i32, y: i32, heading: i32, depth: i32, r: &mut Legacy) {
    if depth <= 0 {
        return;
    }
    let (hx, hz) = step(heading);
    g.set(x, y, 1);
    g.setif(x + hx, y + hz, 0, 1);
    for _ in 0..8 {
        let nd = from_2d(r.next_int(4));
        if nd != opp(heading) && (nd != E || !r.next_bool()) {
            let (nx, ny) = (x + hx, y + hz);
            let (dx, dz) = step(nd);
            if g.get(nx + dx, ny + dz) == 0 && g.get(nx + dx * 2, ny + dz * 2) == 0 {
                corridor(g, x + hx + dx, y + hz + dz, nd, depth - 1, r);
                break;
            }
        }
    }
    let (cx, cz) = step(cw(heading));
    let (ax, az) = step(ccw(heading));
    g.setif(x + cx, y + cz, 0, 2);
    g.setif(x + ax, y + az, 0, 2);
    g.setif(x + hx + cx, y + hz + cz, 0, 2);
    g.setif(x + hx + ax, y + hz + az, 0, 2);
    g.setif(x + hx * 2, y + hz * 2, 0, 2);
    g.setif(x + cx * 2, y + cz * 2, 0, 2);
    g.setif(x + ax * 2, y + az * 2, 0, 2);
}

fn clean_edges(g: &mut Grid) -> bool {
    let mut touched = false;
    for y in 0..g.h {
        for x in 0..g.w {
            if g.get(x, y) == 0 {
                let n = [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().filter(|&&(a, b)| is_house(g, x + a, y + b)).count();
                if n >= 3 {
                    g.set(x, y, 2);
                    touched = true;
                } else if n == 2 {
                    let d = [(1, 1), (-1, 1), (1, -1), (-1, -1)].iter().filter(|&&(a, b)| is_house(g, x + a, y + b)).count();
                    if d <= 1 {
                        g.set(x, y, 2);
                        touched = true;
                    }
                }
            }
        }
    }
    touched
}

/// identifyRooms
fn identify(from: &Grid, rg: &mut Grid, r: &mut Legacy) {
    let mut pos = vec![];
    for y in 0..from.h {
        for x in 0..from.w {
            if from.get(x, y) == 2 {
                pos.push((x, y));
            }
        }
    }
    shuffle(&mut pos, r);
    let mut id = 10;
    for (x, y) in pos {
        if rg.get(x, y) != 0 {
            continue;
        }
        let (mut x0, mut x1, mut y0, mut y1) = (x, x, y, y);
        let mut ty = 65536;
        let free = |rg: &Grid, a: i32, b: i32| rg.get(a, b) == 0 && from.get(a, b) == 2;
        if rg.get(x + 1, y) == 0 && rg.get(x, y + 1) == 0 && rg.get(x + 1, y + 1) == 0 && from.get(x + 1, y) == 2 && from.get(x, y + 1) == 2 && from.get(x + 1, y + 1) == 2 {
            x1 += 1;
            y1 += 1;
            ty = 262144;
        } else if rg.get(x - 1, y) == 0 && rg.get(x, y + 1) == 0 && rg.get(x - 1, y + 1) == 0 && from.get(x - 1, y) == 2 && from.get(x, y + 1) == 2 && from.get(x - 1, y + 1) == 2 {
            x0 -= 1;
            y1 += 1;
            ty = 262144;
        } else if rg.get(x - 1, y) == 0 && rg.get(x, y - 1) == 0 && rg.get(x - 1, y - 1) == 0 && from.get(x - 1, y) == 2 && from.get(x, y - 1) == 2 && from.get(x - 1, y - 1) == 2 {
            x0 -= 1;
            y0 -= 1;
            ty = 262144;
        } else if free(rg, x + 1, y) {
            x1 += 1;
            ty = 131072;
        } else if free(rg, x, y + 1) {
            y1 += 1;
            ty = 131072;
        } else if free(rg, x - 1, y) {
            x0 -= 1;
            ty = 131072;
        } else if free(rg, x, y - 1) {
            y0 -= 1;
            ty = 131072;
        }
        let mut dx = if r.next_bool() { x0 } else { x1 };
        let mut dy = if r.next_bool() { y0 } else { y1 };
        let mut flag = 2097152;
        if !from.edges_to(dx, dy, 1) {
            dx = if dx == x0 { x1 } else { x0 };
            dy = if dy == y0 { y1 } else { y0 };
            if !from.edges_to(dx, dy, 1) {
                dy = if dy == y0 { y1 } else { y0 };
                if !from.edges_to(dx, dy, 1) {
                    dx = if dx == x0 { x1 } else { x0 };
                    dy = if dy == y0 { y1 } else { y0 };
                    if !from.edges_to(dx, dy, 1) {
                        flag = 0;
                        dx = x0;
                        dy = y0;
                    }
                }
            }
        }
        for ry in y0..=y1 {
            for rx in x0..=x1 {
                if rx == dx && ry == dy {
                    rg.set(rx, ry, 1048576 | flag | ty | id);
                } else {
                    rg.set(rx, ry, ty | id);
                }
            }
        }
        id += 1;
    }
}

/// 部屋の型の名前（FloorRoomCollection。1 階と 2・3 階）
fn name_1x1(f: usize, r: &mut Legacy) -> String {
    if f == 0 { format!("1x1_a{}", r.next_int(5) + 1) } else { format!("1x1_b{}", r.next_int(5) + 1) }
}
fn name_1x1_secret(r: &mut Legacy) -> String {
    format!("1x1_as{}", r.next_int(4) + 1)
}
fn name_1x2_side(f: usize, r: &mut Legacy, stairs: bool) -> String {
    if f == 0 {
        format!("1x2_a{}", r.next_int(9) + 1)
    } else if stairs {
        "1x2_c_stairs".into()
    } else {
        format!("1x2_c{}", r.next_int(4) + 1)
    }
}
fn name_1x2_front(f: usize, r: &mut Legacy, stairs: bool) -> String {
    if f == 0 {
        format!("1x2_b{}", r.next_int(5) + 1)
    } else if stairs {
        "1x2_d_stairs".into()
    } else {
        format!("1x2_d{}", r.next_int(5) + 1)
    }
}
fn name_1x2_secret(f: usize, r: &mut Legacy) -> String {
    if f == 0 { format!("1x2_s{}", r.next_int(2) + 1) } else { format!("1x2_se{}", r.next_int(1) + 1) }
}
fn name_2x2(f: usize, r: &mut Legacy) -> String {
    if f == 0 { format!("2x2_a{}", r.next_int(4) + 1) } else { format!("2x2_b{}", r.next_int(5) + 1) }
}

/// 並べるあいだの部品
#[derive(Clone, Debug)]
struct MP {
    name: &'static str,
    pos: [i32; 3],
    rot: u8,
    mirror: Mirror,
}

fn key(name: &str) -> &'static str {
    tp::all().get_key_value(&format!("minecraft:woodland_mansion/{name}")).map(|(k, _)| k.as_str()).unwrap_or("")
}

struct PD {
    rot: u8,
    pos: [i32; 3],
    wall: &'static str,
}

struct Placer<'a> {
    r: &'a mut Legacy,
    sx: i32,
    sy: i32,
    out: Vec<MP>,
}

impl Placer<'_> {
    fn add(&mut self, name: &str, pos: [i32; 3], rot: u8, mirror: Mirror) {
        self.out.push(MP { name: key(name), pos, rot: rot & 3, mirror });
    }
    fn wall(&mut self, d: &mut PD) {
        let p = rel(d.pos, rotd(d.rot, E), 7);
        self.add(d.wall, p, d.rot, 0);
        d.pos = rel(d.pos, rotd(d.rot, S), 8);
    }
    fn turn(&mut self, d: &mut PD) {
        d.pos = rel(d.pos, rotd(d.rot, S), -1);
        self.add("wall_corner", d.pos, d.rot, 0);
        d.pos = rel(d.pos, rotd(d.rot, S), -7);
        d.pos = rel(d.pos, rotd(d.rot, W), -6);
        d.rot = (d.rot + 1) & 3;
    }
    fn inner_turn(&mut self, d: &mut PD) {
        d.pos = rel(d.pos, rotd(d.rot, S), 6);
        d.pos = rel(d.pos, rotd(d.rot, E), 8);
        d.rot = (d.rot + 3) & 3;
    }
    #[allow(clippy::too_many_arguments)]
    fn outer_walls(&mut self, d: &mut PD, g: &Grid, mut dir: i32, sx: i32, sy: i32, ex: i32, ey: i32) {
        let (mut gx, mut gy) = (sx, sy);
        let start = dir;
        loop {
            let (a, b) = step(dir);
            let (c, e) = step(ccw(dir));
            if !is_house(g, gx + a, gy + b) {
                self.turn(d);
                dir = cw(dir);
                if gx != ex || gy != ey || start != dir {
                    self.wall(d);
                }
            } else if is_house(g, gx + a + c, gy + b + e) {
                self.inner_turn(d);
                gx += a;
                gy += b;
                dir = ccw(dir);
            } else {
                gx += a;
                gy += b;
                if gx != ex || gy != ey || start != dir {
                    self.wall(d);
                }
            }
            if !(gx != ex || gy != ey || start != dir) {
                break;
            }
        }
    }
    fn cell(&self, origin: [i32; 3], rot: u8, x: i32, y: i32) -> [i32; 3] {
        let p = rel(origin, rotd(rot, S), 8 + (y - self.sy) * 8);
        rel(p, rotd(rot, E), (x - self.sx) * 8)
    }
    fn roof(&mut self, origin: [i32; 3], rot: u8, g: &Grid, above_g: Option<&Grid>) {
        let h = |gg: &Grid, x: i32, y: i32| is_house(gg, x, y);
        for y in 0..g.h {
            for x in 0..g.w {
                let p = self.cell(origin, rot, x, y);
                let ab = above_g.is_some_and(|a| h(a, x, y));
                if h(g, x, y) && !ab {
                    self.add("roof", above(p, 3), rot, 0);
                    if !h(g, x + 1, y) {
                        self.add("roof_front", rel(p, rotd(rot, E), 6), rot, 0);
                    }
                    if !h(g, x - 1, y) {
                        let q = rel(rel(p, rotd(rot, E), 0), rotd(rot, S), 7);
                        self.add("roof_front", q, rot + 2, 0);
                    }
                    if !h(g, x, y - 1) {
                        self.add("roof_front", rel(p, rotd(rot, W), 1), rot + 3, 0);
                    }
                    if !h(g, x, y + 1) {
                        let q = rel(rel(p, rotd(rot, E), 6), rotd(rot, S), 6);
                        self.add("roof_front", q, rot + 1, 0);
                    }
                }
            }
        }
        if let Some(a) = above_g {
            for y in 0..g.h {
                for x in 0..g.w {
                    let p = self.cell(origin, rot, x, y);
                    if h(g, x, y) && h(a, x, y) {
                        if !h(g, x + 1, y) {
                            self.add("small_wall", rel(p, rotd(rot, E), 7), rot, 0);
                        }
                        if !h(g, x - 1, y) {
                            let q = rel(rel(p, rotd(rot, W), 1), rotd(rot, S), 6);
                            self.add("small_wall", q, rot + 2, 0);
                        }
                        if !h(g, x, y - 1) {
                            let q = rel(rel(p, rotd(rot, W), 0), rotd(rot, N), 1);
                            self.add("small_wall", q, rot + 3, 0);
                        }
                        if !h(g, x, y + 1) {
                            let q = rel(rel(p, rotd(rot, E), 6), rotd(rot, S), 7);
                            self.add("small_wall", q, rot + 1, 0);
                        }
                        if !h(g, x + 1, y) {
                            if !h(g, x, y - 1) {
                                let q = rel(rel(p, rotd(rot, E), 7), rotd(rot, N), 2);
                                self.add("small_wall_corner", q, rot, 0);
                            }
                            if !h(g, x, y + 1) {
                                let q = rel(rel(p, rotd(rot, E), 8), rotd(rot, S), 7);
                                self.add("small_wall_corner", q, rot + 1, 0);
                            }
                        }
                        if !h(g, x - 1, y) {
                            if !h(g, x, y - 1) {
                                let q = rel(rel(p, rotd(rot, W), 2), rotd(rot, N), 1);
                                self.add("small_wall_corner", q, rot + 3, 0);
                            }
                            if !h(g, x, y + 1) {
                                let q = rel(rel(p, rotd(rot, W), 1), rotd(rot, S), 8);
                                self.add("small_wall_corner", q, rot + 2, 0);
                            }
                        }
                    }
                }
            }
        }
        for y in 0..g.h {
            for x in 0..g.w {
                let p = self.cell(origin, rot, x, y);
                let ab = above_g.is_some_and(|a| h(a, x, y));
                if h(g, x, y) && !ab {
                    if !h(g, x + 1, y) {
                        let p2 = rel(p, rotd(rot, E), 6);
                        if !h(g, x, y + 1) {
                            self.add("roof_corner", rel(p2, rotd(rot, S), 6), rot, 0);
                        } else if h(g, x + 1, y + 1) {
                            self.add("roof_inner_corner", rel(p2, rotd(rot, S), 5), rot, 0);
                        }
                        if !h(g, x, y - 1) {
                            self.add("roof_corner", p2, rot + 3, 0);
                        } else if h(g, x + 1, y - 1) {
                            let q = rel(rel(p, rotd(rot, E), 9), rotd(rot, N), 2);
                            self.add("roof_inner_corner", q, rot + 1, 0);
                        }
                    }
                    if !h(g, x - 1, y) {
                        let p2 = rel(rel(p, rotd(rot, E), 0), rotd(rot, S), 0);
                        if !h(g, x, y + 1) {
                            self.add("roof_corner", rel(p2, rotd(rot, S), 6), rot + 1, 0);
                        } else if h(g, x - 1, y + 1) {
                            let q = rel(rel(p2, rotd(rot, S), 8), rotd(rot, W), 3);
                            self.add("roof_inner_corner", q, rot + 3, 0);
                        }
                        if !h(g, x, y - 1) {
                            self.add("roof_corner", p2, rot + 2, 0);
                        } else if h(g, x - 1, y - 1) {
                            self.add("roof_inner_corner", rel(p2, rotd(rot, S), 1), rot + 2, 0);
                        }
                    }
                }
            }
        }
    }

    fn room_1x1(&mut self, room: [i32; 3], rot: u8, door: Option<i32>, f: usize) {
        let mut pr: u8 = 0;
        let mut name = name_1x1(f, self.r);
        if door != Some(E) {
            match door {
                Some(N) => pr = 3,
                Some(W) => pr = 2,
                Some(S) => pr = 1,
                _ => name = name_1x1_secret(self.r),
            }
        }
        // getZeroPositionWithTransform((1,0,0), なし, pr, 7, 7)
        let (sx, sz) = (6, 6);
        let o = match pr {
            3 => [1, 0, sx],
            1 => [1 + sz, 0, 0],
            2 => [1 + sx, 0, sz],
            _ => [1, 0, 0],
        };
        let pr = (pr + rot) & 3;
        // BlockPos.rotate
        let o = match rot & 3 {
            1 => [-o[2], 0, o[0]],
            2 => [-o[0], 0, -o[2]],
            3 => [o[2], 0, -o[0]],
            _ => o,
        };
        self.add(&name, [room[0] + o[0], room[1], room[2] + o[2]], pr, 0);
    }

    #[allow(clippy::too_many_arguments)]
    fn room_1x2(&mut self, room: [i32; 3], rot: u8, rd: i32, door: i32, f: usize, stairs: bool) {
        let e = |n: i32| rel(room, rotd(rot, E), n);
        let side = |s: &mut Self| name_1x2_side(f, s.r, stairs);
        let front = |s: &mut Self| name_1x2_front(f, s.r, stairs);
        match (door, rd) {
            (E, S) => {
                let n = side(self);
                self.add(&n, e(1), rot, 0);
            }
            (E, N) => {
                let n = side(self);
                self.add(&n, rel(e(1), rotd(rot, S), 6), rot, 1);
            }
            (W, N) => {
                let n = side(self);
                self.add(&n, rel(e(7), rotd(rot, S), 6), rot + 2, 0);
            }
            (W, S) => {
                let n = side(self);
                self.add(&n, e(7), rot, 2);
            }
            (S, E) => {
                let n = side(self);
                self.add(&n, e(1), rot + 1, 1);
            }
            (S, W) => {
                let n = side(self);
                self.add(&n, e(7), rot + 1, 0);
            }
            (N, W) => {
                let n = side(self);
                self.add(&n, rel(e(7), rotd(rot, S), 6), rot + 1, 2);
            }
            (N, E) => {
                let n = side(self);
                self.add(&n, rel(e(1), rotd(rot, S), 6), rot + 3, 0);
            }
            (S, N) => {
                let n = front(self);
                self.add(&n, rel(e(1), rotd(rot, N), 8), rot, 0);
            }
            (N, S) => {
                let n = front(self);
                self.add(&n, rel(e(7), rotd(rot, S), 14), rot + 2, 0);
            }
            (W, E) => {
                let n = front(self);
                self.add(&n, e(15), rot + 1, 0);
            }
            (E, W) => {
                let n = front(self);
                self.add(&n, rel(rel(room, rotd(rot, W), 7), rotd(rot, S), 6), rot + 3, 0);
            }
            (UP, E) => {
                let n = name_1x2_secret(f, self.r);
                self.add(&n, e(15), rot + 1, 0);
            }
            (UP, S) => {
                let n = name_1x2_secret(f, self.r);
                self.add(&n, rel(e(1), rotd(rot, N), 0), rot, 0);
            }
            _ => {}
        }
    }

    fn room_2x2(&mut self, room: [i32; 3], rot: u8, rd: i32, door: i32, f: usize) {
        let (mut east, mut south, mut r2, mut m) = (0, 0, rot, 0u8);
        match (door, rd) {
            (E, S) => east = -7,
            (E, N) => {
                east = -7;
                south = 6;
                m = 1;
            }
            (N, E) => {
                east = 1;
                south = 14;
                r2 = rot + 3;
            }
            (N, W) => {
                east = 7;
                south = 14;
                r2 = rot + 3;
                m = 1;
            }
            (S, W) => {
                east = 7;
                south = -8;
                r2 = rot + 1;
            }
            (S, E) => {
                east = 1;
                south = -8;
                r2 = rot + 1;
                m = 1;
            }
            (W, N) => {
                east = 15;
                south = 6;
                r2 = rot + 2;
            }
            (W, S) => {
                east = 15;
                m = 2;
            }
            _ => {}
        }
        let p = rel(rel(room, rotd(rot, E), east), rotd(rot, S), south);
        let n = name_2x2(f, self.r);
        self.add(&n, p, r2, m);
    }

    fn create(&mut self, origin: [i32; 3], rot: u8, m: &MGrid) {
        let mut d = PD { rot, pos: origin, wall: "wall_flat" };
        // entrance
        let west = rotd(rot, W);
        self.add("entrance", rel(d.pos, west, 9), rot, 0);
        d.pos = rel(d.pos, rotd(rot, S), 16);
        let mut d2 = PD { rot, pos: above(d.pos, 8), wall: "wall_window" };
        self.sx = m.ex + 1;
        self.sy = m.ey + 1;
        let (ex, ey) = (m.ex + 1, m.ey);
        let (sx, sy) = (self.sx, self.sy);
        self.outer_walls(&mut d, &m.base, S, sx, sy, ex, ey);
        self.outer_walls(&mut d2, &m.base, S, sx, sy, ex, ey);
        let mut d3 = PD { rot, pos: above(d.pos, 19), wall: "wall_window" };
        'outer: for y in 0..m.third.h {
            for x in (0..m.third.w).rev() {
                if is_house(&m.third, x, y) {
                    d3.pos = rel(d3.pos, rotd(rot, S), 8 + (y - self.sy) * 8);
                    d3.pos = rel(d3.pos, rotd(rot, E), (x - self.sx) * 8);
                    self.wall(&mut d3);
                    self.outer_walls(&mut d3, &m.third, S, x, y, x, y);
                    break 'outer;
                }
            }
        }
        self.roof(above(origin, 16), rot, &m.base, Some(&m.third));
        self.roof(above(origin, 27), rot, &m.third, None);
        for f in 0..3usize {
            let fo = above(origin, 8 * f as i32 + if f == 2 { 3 } else { 0 });
            let rooms = &m.rooms[f];
            let g = if f == 2 { &m.third } else { &m.base };
            let south = if f == 0 { "carpet_south_1" } else { "carpet_south_2" };
            let westp = if f == 0 { "carpet_west_1" } else { "carpet_west_2" };
            for y in 0..g.h {
                for x in 0..g.w {
                    if g.get(x, y) == 1 {
                        let pos = self.cell(fo, rot, x, y);
                        self.add("corridor_floor", pos, rot, 0);
                        if g.get(x, y - 1) == 1 || rooms.get(x, y - 1) & 8388608 == 8388608 {
                            self.add("carpet_north", above(rel(pos, rotd(rot, E), 1), 1), rot, 0);
                        }
                        if g.get(x + 1, y) == 1 || rooms.get(x + 1, y) & 8388608 == 8388608 {
                            self.add("carpet_east", above(rel(rel(pos, rotd(rot, S), 1), rotd(rot, E), 5), 1), rot, 0);
                        }
                        if g.get(x, y + 1) == 1 || rooms.get(x, y + 1) & 8388608 == 8388608 {
                            self.add(south, rel(rel(pos, rotd(rot, S), 5), rotd(rot, W), 1), rot, 0);
                        }
                        if g.get(x - 1, y) == 1 || rooms.get(x - 1, y) & 8388608 == 8388608 {
                            self.add(westp, rel(rel(pos, rotd(rot, W), 1), rotd(rot, N), 1), rot, 0);
                        }
                    }
                }
            }
            let wallp = if f == 0 { "indoors_wall_1" } else { "indoors_wall_2" };
            let doorp = if f == 0 { "indoors_door_1" } else { "indoors_door_2" };
            for y in 0..g.h {
                for x in 0..g.w {
                    let mut third_start = f == 2 && g.get(x, y) == 3;
                    if g.get(x, y) != 2 && !third_start {
                        continue;
                    }
                    let data = rooms.get(x, y);
                    let ty = data & 983040;
                    let id = data & 65535;
                    third_start = third_start && data & 8388608 == 8388608;
                    let mut dirs = vec![];
                    if data & 2097152 == 2097152 {
                        for dd in 0..4 {
                            let (a, b) = step(dd);
                            if g.get(x + a, y + b) == 1 {
                                dirs.push(dd);
                            }
                        }
                    }
                    let door = if !dirs.is_empty() {
                        Some(dirs[self.r.next_int(dirs.len() as i32) as usize])
                    } else if data & 1048576 == 1048576 {
                        Some(UP)
                    } else {
                        None
                    };
                    let room = rel(rel(fo, rotd(rot, S), 8 + (y - self.sy) * 8), rotd(rot, E), -1 + (x - self.sx) * 8);
                    if is_house(g, x - 1, y) && !m.is_room_id(x - 1, y, f, id) {
                        self.add(if door == Some(W) { doorp } else { wallp }, room, rot, 0);
                    }
                    if g.get(x + 1, y) == 1 && !third_start {
                        self.add(if door == Some(E) { doorp } else { wallp }, rel(room, rotd(rot, E), 8), rot, 0);
                    }
                    if is_house(g, x, y + 1) && !m.is_room_id(x, y + 1, f, id) {
                        let p = rel(rel(room, rotd(rot, S), 7), rotd(rot, E), 7);
                        self.add(if door == Some(S) { doorp } else { wallp }, p, rot + 1, 0);
                    }
                    if g.get(x, y - 1) == 1 && !third_start {
                        let p = rel(rel(room, rotd(rot, N), 1), rotd(rot, E), 7);
                        self.add(if door == Some(N) { doorp } else { wallp }, p, rot + 1, 0);
                    }
                    if ty == 65536 {
                        self.room_1x1(room, rot, door, f);
                    } else if ty == 131072 && door.is_some() {
                        let rd = m.room_dir_1x2(x, y, f, id).unwrap_or(N);
                        let stairs = data & 4194304 == 4194304;
                        self.room_1x2(room, rot, rd, door.unwrap(), f, stairs);
                    } else if ty == 262144 && door.is_some() && door != Some(UP) {
                        let dd = door.unwrap();
                        let mut rd = cw(dd);
                        let (a, b) = step(rd);
                        if !m.is_room_id(x + a, y + b, f, id) {
                            rd = opp(rd);
                        }
                        self.room_2x2(room, rot, rd, dd, f);
                    } else if ty == 262144 && door == Some(UP) {
                        let n = "2x2_s1";
                        self.add(n, rel(room, rotd(rot, E), 1), rot, 0);
                    }
                }
            }
        }
    }
}

/// 置く部品
pub struct MPiece {
    core: Core,
    name: &'static str,
    pos: [i32; 3],
    rot: u8,
    mirror: Mirror,
}

/// afterPlace（建物の下を丸石で埋める）。全体の箱を持ち、どのチャンクでも最後に呼ばれる
pub struct MAfter {
    core: Core,
    boxes: Vec<BB>,
}

/// WoodlandMansionStructure.findGenerationPoint のあと（r は回し方を引いたあとの乱数）
pub fn generate(r: &mut Legacy, origin: [i32; 3], rot: u8) -> Vec<Box<dyn Piece>> {
    let m = MGrid::new(r);
    let mut pl = Placer { r, sx: 0, sy: 0, out: vec![] };
    pl.create(origin, rot, &m);
    let mut out: Vec<Box<dyn Piece>> = vec![];
    let mut boxes = vec![];
    for p in pl.out {
        if p.name.is_empty() {
            continue;
        }
        let Some(t) = tp::get(p.name) else { continue };
        let bb = templ::bounding_box(t.size, p.pos, p.mirror, p.rot, [0, 0, 0]);
        boxes.push(bb);
        out.push(Box::new(MPiece { core: Core::new(bb, None, 0), name: p.name, pos: p.pos, rot: p.rot, mirror: p.mirror }));
    }
    if let Some(&first) = boxes.first() {
        let all = boxes.iter().fold(first, |a, b| a.encapsulate(b));
        out.push(Box::new(MAfter { core: Core::new(all, None, 0), boxes }));
    }
    out
}

impl Piece for MPiece {
    fn core(&self) -> &Core {
        &self.core
    }
    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }
    fn place(&self, p: &mut Put, r: &mut Wg, _reference: [i32; 3]) {
        let t = &p.st.tpl;
        let Some(tpl) = tp::get(self.name) else { return };
        let chunk = p.chunk;
        let s = Settings { rot: self.rot, mirror: self.mirror, pivot: [0, 0, 0], waterlog: true };
        let list = templ::process(t, &*p.lv, self.name, self.pos, &s, &[&templ::STRUCTURE_BLOCK], &chunk);
        templ::put_blocks(t, p.lv, &chunk, &s, &list, tpl, r);
        for (m, meta) in templ::data_markers(tpl, self.pos, &s, &chunk) {
            if meta.starts_with("Chest") {
                let f = match meta.as_str() {
                    "ChestWest" => rotd(self.rot, W),
                    "ChestEast" => rotd(self.rot, E),
                    "ChestSouth" => rotd(self.rot, S),
                    "ChestNorth" => rotd(self.rot, N),
                    _ => N,
                };
                let state = p.st.get(CHESTS[f as usize], 0);
                p.chest_at(r, m, "loot_tables/chests/woodland_mansion.json", Some(state));
            } else {
                let ids: Vec<&'static str> = match meta.as_str() {
                    "Mage" => vec!["minecraft:evocation_illager"],
                    "Warrior" => vec!["minecraft:vindicator"],
                    // Java はワールドの乱数で 1〜3 体。ここでは位置の乱数
                    "Group of Allays" => {
                        let mut lr = Legacy::new(super::super::rand::pos_seed(m[0], m[1], m[2]));
                        vec!["minecraft:allay"; (lr.next_int(3) + 1) as usize]
                    }
                    _ => continue,
                };
                for id in ids {
                    // Java は moveTo(BlockPos) でブロックの真ん中（x+0.5・z+0.5）
                    p.lv.add_entity(Ent { id, pos: [m[0] as f32 + 0.5, m[1] as f32, m[2] as f32 + 0.5], yaw: 0.0, loot: None, extra: None });
                }
                p.lv.set(m[0], m[1], m[2], AIR);
            }
        }
    }
}

/// 宝箱の向き（北・東・南・西）
const CHESTS: [&str; 4] = [st("chest[facing=north,type=single,waterlogged=false]"), st("chest[facing=east,type=single,waterlogged=false]"), st("chest[facing=south,type=single,waterlogged=false]"), st("chest[facing=west,type=single,waterlogged=false]")];

impl Piece for MAfter {
    fn core(&self) -> &Core {
        &self.core
    }
    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }
    fn place(&self, p: &mut Put, _r: &mut Wg, _reference: [i32; 3]) {
        let ch = p.chunk;
        let bb = self.core.bb;
        let y0 = bb.y0;
        let cob = p.s(COBBLE);
        let min_y = ch.y0 - 1;
        for x in ch.x0..=ch.x1 {
            for z in ch.z0..=ch.z1 {
                let b = p.lv.get(x, y0, z);
                if p.lv.is_air(b) || !bb.inside(x, y0, z) || !self.boxes.iter().any(|q| q.inside(x, y0, z)) {
                    continue;
                }
                let mut y = y0 - 1;
                while y > min_y {
                    let c = p.lv.get(x, y, z);
                    if !p.lv.is_air(c) && !p.lv.is_liquid(c) {
                        break;
                    }
                    p.lv.set(x, y, z, cob);
                    y -= 1;
                }
            }
        }
    }
}
