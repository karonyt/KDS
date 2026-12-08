//! 海底神殿（Java の OceanMonumentStructure・OceanMonumentPieces をそのまま移したもの）。
//! 部屋の組み立て（5×5×3 の格子・つながりを閉じる・部屋の形を当てはめる）と、各部屋の postProcess。
//! エルダーガーディアンは 3 体（翼の部屋 2 つ・屋上の部屋）をエンティティとして置く。ガーディアンは Java でも構造物の湧き（spawn_overrides）なので、ここでは置かない。
//! 部屋の中身の書き方は Java の文をほぼ機械的に移した（変数名も Java のまま）。
#![allow(non_snake_case, unused_mut, unused_variables, unused_assignments, clippy::all)]

use super::*;

/// 部品の状態（States が拾う）
#[allow(dead_code)]
const MON_STATES: &str = r#"st("prismarine") st("prismarine_bricks") st("dark_prismarine") st("sea_lantern") st("gold_block") st("wet_sponge") st("water") st("air")"#;

// Direction.get3DDataValue（下・上・北・南・西・東）
const D: usize = 0;
const U: usize = 1;
const N: usize = 2;
const S: usize = 3;
const W: usize = 4;
const E: usize = 5;
const STEP: [(i32, i32, i32); 6] = [(0, -1, 0), (0, 1, 0), (0, 0, -1), (0, 0, 1), (-1, 0, 0), (1, 0, 0)];
fn opp(f: usize) -> usize {
    f ^ 1
}

/// RoomDefinition
#[derive(Clone, Default)]
pub struct Room {
    index: i32,
    conn: [Option<usize>; 6],
    open: [bool; 6],
    claimed: bool,
    is_source: bool,
    scan: i32,
}

impl Room {
    fn count_openings(&self) -> i32 {
        self.open.iter().filter(|&&o| o).count() as i32
    }
    fn is_special(&self) -> bool {
        self.index >= 75
    }
}

pub struct Rooms(Vec<Room>);

impl Rooms {
    fn at(&self, i: Option<usize>) -> &Room {
        &self.0[i.expect("海底神殿: つながりが無い")]
    }
}

fn set_conn(rs: &mut [Room], a: usize, f: usize, b: usize) {
    rs[a].conn[f] = Some(b);
    rs[b].conn[opp(f)] = Some(a);
}

fn find_source(rs: &mut [Room], i: usize, scan: i32) -> bool {
    if rs[i].is_source {
        return true;
    }
    rs[i].scan = scan;
    for f in 0..6 {
        if let Some(c) = rs[i].conn[f] {
            if rs[i].open[f] && rs[c].scan != scan && find_source(rs, c, scan) {
                return true;
            }
        }
    }
    false
}

fn room_index(x: i32, y: i32, z: i32) -> i32 {
    y * 25 + z * 5 + x
}

#[derive(Clone, Copy, Debug)]
enum K {
    Core,
    DoubleX,
    DoubleXY,
    DoubleY,
    DoubleYZ,
    DoubleZ,
    Entry,
    Penthouse,
    Simple,
    SimpleTop,
    Wing,
}

/// 部屋の部品
struct Child {
    core: Core,
    k: K,
    room: usize,
    design: i32,
}

/// 部屋の箱（OceanMonumentPiece.makeBoundingBox）
fn room_bb(dir: Dir, index: i32, w: i32, h: i32, d: i32) -> BB {
    let (rx, rz, ry) = (index % 5, index / 5 % 5, index / 25);
    let mut bb = BB::make(0, 0, 0, dir, w * 8, h * 4, d * 8);
    match dir {
        Dir::N => bb.mv(rx * 8, ry * 4, -(rz + d) * 8 + 1),
        Dir::S => bb.mv(rx * 8, ry * 4, rz * 8),
        Dir::W => bb.mv(-(rz + d) * 8 + 1, ry * 4, rx * 8),
        Dir::E => bb.mv(rz * 8, ry * 4, rx * 8),
    }
    bb
}

/// 海底神殿の建物（MonumentBuilding）
pub struct Building {
    core: Core,
    children: Vec<Child>,
    rooms: Rooms,
    sea: i32,
}

impl Building {
    pub fn new(r: &mut Legacy, west: i32, north: i32, dir: Dir, sea: i32) -> Building {
        let core = Core::new(BB::make(west, 39, north, dir, 58, 23, 58), Some(dir), 0);
        // generateRoomGraph
        let mut rs: Vec<Room> = vec![];
        let mut grid: [Option<usize>; 75] = [None; 75];
        let mut add = |rs: &mut Vec<Room>, idx: i32| {
            rs.push(Room { index: idx, ..Default::default() });
            rs.len() - 1
        };
        for x in 0..5 {
            for z in 0..4 {
                let p = room_index(x, 0, z);
                grid[p as usize] = Some(add(&mut rs, p));
            }
        }
        for x in 0..5 {
            for z in 0..4 {
                let p = room_index(x, 1, z);
                grid[p as usize] = Some(add(&mut rs, p));
            }
        }
        for x in 1..4 {
            for z in 0..2 {
                let p = room_index(x, 2, z);
                grid[p as usize] = Some(add(&mut rs, p));
            }
        }
        let source = grid[room_index(2, 0, 0) as usize].unwrap();
        for x in 0..5 {
            for z in 0..5 {
                for y in 0..3 {
                    let Some(a) = grid[room_index(x, y, z) as usize] else { continue };
                    for (f, &(sx, sy, sz)) in STEP.iter().enumerate() {
                        let (nx, ny, nz) = (x + sx, y + sy, z + sz);
                        if (0..5).contains(&nx) && (0..5).contains(&nz) && (0..3).contains(&ny) {
                            if let Some(b) = grid[room_index(nx, ny, nz) as usize] {
                                if nz == z {
                                    set_conn(&mut rs, a, f, b);
                                } else {
                                    set_conn(&mut rs, a, opp(f), b);
                                }
                            }
                        }
                    }
                }
            }
        }
        let roof = add(&mut rs, 1003);
        let left = add(&mut rs, 1001);
        let right = add(&mut rs, 1002);
        set_conn(&mut rs, grid[room_index(2, 2, 0) as usize].unwrap(), U, roof);
        set_conn(&mut rs, grid[room_index(0, 1, 0) as usize].unwrap(), S, left);
        set_conn(&mut rs, grid[room_index(4, 1, 0) as usize].unwrap(), S, right);
        rs[roof].claimed = true;
        rs[left].claimed = true;
        rs[right].claimed = true;
        rs[source].is_source = true;
        let core_room = grid[room_index(JRand::next_int(r, 4), 0, 2) as usize].unwrap();
        let c = |rs: &Vec<Room>, i: usize, f: usize| rs[i].conn[f].unwrap();
        rs[core_room].claimed = true;
        let e = c(&rs, core_room, E);
        let n = c(&rs, core_room, N);
        let en = c(&rs, e, N);
        let u = c(&rs, core_room, U);
        let eu = c(&rs, e, U);
        let nu = c(&rs, n, U);
        let enu = c(&rs, en, U);
        for i in [e, n, en, u, eu, nu, enu] {
            rs[i].claimed = true;
        }
        let mut defs: Vec<usize> = vec![];
        for g in grid.iter().flatten() {
            let i = *g;
            for f in 0..6 {
                rs[i].open[f] = rs[i].conn[f].is_some();
            }
            defs.push(i);
        }
        for f in 0..6 {
            rs[roof].open[f] = rs[roof].conn[f].is_some();
        }
        // Util.shuffle
        let mut i = defs.len();
        while i > 1 {
            let to = JRand::next_int(r, i as i32) as usize;
            defs.swap(i - 1, to);
            i -= 1;
        }
        let mut scan = 1;
        for &d in &defs {
            let (mut close, mut attempts) = (0, 0);
            while close < 2 && attempts < 5 {
                attempts += 1;
                let f = JRand::next_int(r, 6) as usize;
                if rs[d].open[f] {
                    let of = opp(f);
                    let o = rs[d].conn[f].unwrap();
                    rs[d].open[f] = false;
                    rs[o].open[of] = false;
                    let a = find_source(&mut rs, d, scan);
                    scan += 1;
                    let ok = a && {
                        let b = find_source(&mut rs, o, scan);
                        scan += 1;
                        b
                    };
                    if ok {
                        close += 1;
                    } else {
                        rs[d].open[f] = true;
                        rs[o].open[of] = true;
                    }
                }
            }
        }
        defs.push(roof);
        defs.push(left);
        defs.push(right);
        // 部屋を当てはめる
        rs[source].claimed = true;
        let mut kids: Vec<(K, usize, i32, i32, i32, i32)> = vec![(K::Entry, source, 1, 1, 1, 0), (K::Core, core_room, 2, 2, 2, 0)];
        for &d in &defs {
            if rs[d].claimed || rs[d].is_special() {
                continue;
            }
            let free = |rs: &Vec<Room>, i: usize, f: usize| rs[i].open[f] && !rs[rs[i].conn[f].unwrap()].claimed;
            let up_free = |rs: &Vec<Room>, i: usize| rs[i].open[U] && !rs[rs[i].conn[U].unwrap()].claimed;
            if free(&rs, d, E) && free(&rs, d, U) && up_free(&rs, rs[d].conn[E].unwrap()) {
                // FitDoubleXYRoom
                let e = rs[d].conn[E].unwrap();
                let u = rs[d].conn[U].unwrap();
                let eu = rs[e].conn[U].unwrap();
                for i in [d, e, u, eu] {
                    rs[i].claimed = true;
                }
                kids.push((K::DoubleXY, d, 2, 2, 1, 0));
            } else if free(&rs, d, N) && free(&rs, d, U) && up_free(&rs, rs[d].conn[N].unwrap()) {
                // FitDoubleYZRoom
                let n = rs[d].conn[N].unwrap();
                let u = rs[d].conn[U].unwrap();
                let nu = rs[n].conn[U].unwrap();
                for i in [d, n, u, nu] {
                    rs[i].claimed = true;
                }
                kids.push((K::DoubleYZ, d, 1, 2, 2, 0));
            } else if free(&rs, d, N) {
                // FitDoubleZRoom（fits が通るので source はいつも d）
                let n = rs[d].conn[N].unwrap();
                rs[d].claimed = true;
                rs[n].claimed = true;
                kids.push((K::DoubleZ, d, 1, 1, 2, 0));
            } else if free(&rs, d, E) {
                let e = rs[d].conn[E].unwrap();
                rs[d].claimed = true;
                rs[e].claimed = true;
                kids.push((K::DoubleX, d, 2, 1, 1, 0));
            } else if free(&rs, d, U) {
                let u = rs[d].conn[U].unwrap();
                rs[d].claimed = true;
                rs[u].claimed = true;
                kids.push((K::DoubleY, d, 1, 2, 1, 0));
            } else if !rs[d].open[W] && !rs[d].open[E] && !rs[d].open[N] && !rs[d].open[S] && !rs[d].open[U] {
                rs[d].claimed = true;
                kids.push((K::SimpleTop, d, 1, 1, 1, 0));
            } else {
                rs[d].claimed = true;
                let design = JRand::next_int(r, 3);
                kids.push((K::Simple, d, 1, 1, 1, design));
            }
        }
        let off = core.world(9, 0, 22);
        let mut children: Vec<Child> = kids
            .into_iter()
            .map(|(k, room, w, h, d, design)| {
                let mut bb = room_bb(dir, rs[room].index, w, h, d);
                bb.mv(off[0], off[1], off[2]);
                Child { core: Core::new(bb, Some(dir), 1), k, room, design }
            })
            .collect();
        let corners = |a: [i32; 3], b: [i32; 3]| BB::new(a[0], a[1], a[2], b[0], b[1], b[2]);
        let left_wing = corners(core.world(1, 1, 1), core.world(23, 8, 21));
        let right_wing = corners(core.world(34, 1, 1), core.world(56, 8, 21));
        let penthouse = corners(core.world(22, 13, 22), core.world(35, 17, 35));
        let mut wing_random = r.next_i32();
        children.push(Child { core: Core::new(left_wing, Some(dir), 1), k: K::Wing, room: 0, design: wing_random & 1 });
        wing_random = wing_random.wrapping_add(1);
        children.push(Child { core: Core::new(right_wing, Some(dir), 1), k: K::Wing, room: 0, design: wing_random & 1 });
        children.push(Child { core: Core::new(penthouse, Some(dir), 1), k: K::Penthouse, room: 0, design: 0 });
        Building { core, children, rooms: Rooms(rs), sea }
    }
}

impl Piece for Building {
    fn core(&self) -> &Core {
        &self.core
    }
    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }
    fn place(&self, p: &mut Put, r: &mut Wg, _reference: [i32; 3]) {
        let sea = self.sea;
        let (gray, light, black, lamp) = (p.s("prismarine"), p.s("prismarine_bricks"), p.s("dark_prismarine"), p.s("sea_lantern"));
        let waterHeight = sea.max(64) - self.core.bb.y0;
        water_box(p, sea, 0, 0, 0, 58, waterHeight, 58);
        generateWing(p, sea, false, 0);
        generateWing(p, sea, true, 33);
        generateEntranceArchs(p, sea);
        generateEntranceWall(p, sea);
        generateRoofPiece(p, sea);
        generateLowerWall(p, sea);
        generateMiddleWall(p, sea);
        generateUpperWall(p, sea);
        for pillarX in 0..7 {
            let mut pillarZ = 0;
            while pillarZ < 7 {
                if pillarZ == 0 && pillarX == 3 {
                    pillarZ = 6;
                }
                let (bx, bz) = (pillarX * 9, pillarZ * 9);
                for w in 0..4 {
                    for d in 0..4 {
                        p.put_id(light, bx + w, 0, bz + d);
                        p.column_down("prismarine_bricks", bx + w, -1, bz + d);
                    }
                }
                if pillarX != 0 && pillarX != 6 {
                    pillarZ += 6;
                } else {
                    pillarZ += 1;
                }
            }
        }
        for i in 0..5 {
            water_box(p, sea, -1 - i, i * 2, -1 - i, -1 - i, 23, 58 + i);
            water_box(p, sea, 58 + i, i * 2, -1 - i, 58 + i, 23, 58 + i);
            water_box(p, sea, -i, i * 2, -1 - i, 57 + i, 23, -1 - i);
            water_box(p, sea, -i, i * 2, 58 + i, 57 + i, 23, 58 + i);
        }
        for c in &self.children {
            if c.core.bb.intersects(&p.chunk) {
                let mut q = Put { c: &c.core, lv: &mut *p.lv, chunk: p.chunk, st: p.st, keep: &[] };
                c.place(&mut q, r, &self.rooms, sea);
            }
        }
    }
}

// ---- OceanMonumentPiece の道具 ----

/// generateWaterBox（氷・水はそのまま。海面より上は空気）
#[allow(clippy::too_many_arguments)]
fn water_box(p: &mut Put, sea: i32, x0: i32, y0: i32, z0: i32, x1: i32, y1: i32, z1: i32) {
    let (water, air) = (p.raw("water"), p.st.air);
    for y in y0..=y1 {
        for x in x0..=x1 {
            for z in z0..=z1 {
                let b = p.get(x, y, z);
                let name = p.lv.reg().name(b);
                if matches!(name, "minecraft:ice" | "minecraft:packed_ice" | "minecraft:blue_ice" | "minecraft:water" | "minecraft:flowing_water") {
                    continue;
                }
                if p.c.wy(y) >= sea {
                    p.put_id(air, x, y, z);
                } else {
                    p.put_id(water, x, y, z);
                }
            }
        }
    }
}

/// generateBoxOnFillOnly（水のところだけ）
#[allow(clippy::too_many_arguments)]
fn fill_only(p: &mut Put, x0: i32, y0: i32, z0: i32, x1: i32, y1: i32, z1: i32, b: u16) {
    let water = p.raw("water");
    for y in y0..=y1 {
        for x in x0..=x1 {
            for z in z0..=z1 {
                if p.get(x, y, z) == water {
                    p.put_id(b, x, y, z);
                }
            }
        }
    }
}

/// generateDefaultFloor
fn default_floor(p: &mut Put, xOff: i32, zOff: i32, down: bool) {
    let (gray, light) = (p.s("prismarine"), p.s("prismarine_bricks"));
    if down {
        p.fill_id(xOff, 0, zOff, xOff + 2, 0, zOff + 7, gray, gray, false);
        p.fill_id(xOff + 5, 0, zOff, xOff + 7, 0, zOff + 7, gray, gray, false);
        p.fill_id(xOff + 3, 0, zOff, xOff + 4, 0, zOff + 2, gray, gray, false);
        p.fill_id(xOff + 3, 0, zOff + 5, xOff + 4, 0, zOff + 7, gray, gray, false);
        p.fill_id(xOff + 3, 0, zOff + 2, xOff + 4, 0, zOff + 2, light, light, false);
        p.fill_id(xOff + 3, 0, zOff + 5, xOff + 4, 0, zOff + 5, light, light, false);
        p.fill_id(xOff + 2, 0, zOff + 3, xOff + 2, 0, zOff + 4, light, light, false);
        p.fill_id(xOff + 5, 0, zOff + 3, xOff + 5, 0, zOff + 4, light, light, false);
    } else {
        p.fill_id(xOff, 0, zOff, xOff + 7, 0, zOff + 7, gray, gray, false);
    }
}

/// chunkIntersects
fn ci(p: &Put, x0: i32, z0: i32, x1: i32, z1: i32) -> bool {
    let (a, b) = (p.c.wx(x0, z0), p.c.wz(x0, z0));
    let (c, d) = (p.c.wx(x1, z1), p.c.wz(x1, z1));
    p.chunk.intersects_xz(a.min(c), b.min(d), a.max(c), b.max(d))
}

/// spawnElder
fn elder(p: &mut Put, x: i32, y: i32, z: i32) {
    let [a, b, c] = p.c.world(x, y, z);
    if p.chunk.inside(a, b, c) {
        p.lv.add_entity(Ent { id: "minecraft:elder_guardian", pos: [a as f32 + 0.5, b as f32, c as f32 + 0.5], yaw: 0.0, loot: None, extra: None });
    }
}

impl Child {
    fn place(&self, p: &mut Put, r: &mut Wg, rs: &Rooms, sea: i32) {
        let me = &rs.0[self.room];
        match self.k {
            K::Core => Core(self, p, r, rs, me, sea),
            K::DoubleX => DoubleX(self, p, r, rs, me, sea),
            K::DoubleXY => DoubleXY(self, p, r, rs, me, sea),
            K::DoubleY => DoubleY(self, p, r, rs, me, sea),
            K::DoubleYZ => DoubleYZ(self, p, r, rs, me, sea),
            K::DoubleZ => DoubleZ(self, p, r, rs, me, sea),
            K::Entry => Entry(self, p, r, rs, me, sea),
            K::Penthouse => Penthouse(self, p, r, rs, me, sea),
            K::Simple => Simple(self, p, r, rs, me, sea),
            K::SimpleTop => SimpleTop(self, p, r, rs, me, sea),
            K::Wing => Wing(self, p, r, rs, me, sea),
        }
    }
}

/// OceanMonumentCoreRoom.postProcess
fn Core(this: &Child, p: &mut Put, r: &mut Wg, rs: &Rooms, me: &Room, sea: i32) {
    let (gray, light, black, lamp, gold, sponge) = (p.s("prismarine"), p.s("prismarine_bricks"), p.s("dark_prismarine"), p.s("sea_lantern"), p.s("gold_block"), p.s("wet_sponge"));
    let _ = (this, rs, me);

         fill_only(p, 1, 8, 0, 14, 8, 14, gray);
         let mut y = 7;
         let mut block = light;
         p.fill_id(0, 7, 0, 0, 7, 15, block, block, false);
         p.fill_id(15, 7, 0, 15, 7, 15, block, block, false);
         p.fill_id(1, 7, 0, 15, 7, 0, block, block, false);
         p.fill_id(1, 7, 15, 14, 7, 15, block, block, false);

         for yx in 1..=6 {
            block = light;
            if yx == 2 || yx == 6 {
               block = gray;
            }

            for x in (0..=15).step_by(15) {
               p.fill_id(x, yx, 0, x, yx, 1, block, block, false);
               p.fill_id(x, yx, 6, x, yx, 9, block, block, false);
               p.fill_id(x, yx, 14, x, yx, 15, block, block, false);
            }

            p.fill_id(1, yx, 0, 1, yx, 0, block, block, false);
            p.fill_id(6, yx, 0, 9, yx, 0, block, block, false);
            p.fill_id(14, yx, 0, 14, yx, 0, block, block, false);
            p.fill_id(1, yx, 15, 14, yx, 15, block, block, false);
         }

         p.fill_id(6, 3, 6, 9, 6, 9, black, black, false);
         p.fill_id(7, 4, 7, 8, 5, 8, gold, gold, false);

         for yx in (3..=6).step_by(3) {
            for x in (6..=9).step_by(3) {
               p.put_id(lamp, x, yx, 6);
               p.put_id(lamp, x, yx, 9);
            }
         }

         p.fill_id(5, 1, 6, 5, 2, 6, light, light, false);
         p.fill_id(5, 1, 9, 5, 2, 9, light, light, false);
         p.fill_id(10, 1, 6, 10, 2, 6, light, light, false);
         p.fill_id(10, 1, 9, 10, 2, 9, light, light, false);
         p.fill_id(6, 1, 5, 6, 2, 5, light, light, false);
         p.fill_id(9, 1, 5, 9, 2, 5, light, light, false);
         p.fill_id(6, 1, 10, 6, 2, 10, light, light, false);
         p.fill_id(9, 1, 10, 9, 2, 10, light, light, false);
         p.fill_id(5, 2, 5, 5, 6, 5, light, light, false);
         p.fill_id(5, 2, 10, 5, 6, 10, light, light, false);
         p.fill_id(10, 2, 5, 10, 6, 5, light, light, false);
         p.fill_id(10, 2, 10, 10, 6, 10, light, light, false);
         p.fill_id(5, 7, 1, 5, 7, 6, light, light, false);
         p.fill_id(10, 7, 1, 10, 7, 6, light, light, false);
         p.fill_id(5, 7, 9, 5, 7, 14, light, light, false);
         p.fill_id(10, 7, 9, 10, 7, 14, light, light, false);
         p.fill_id(1, 7, 5, 6, 7, 5, light, light, false);
         p.fill_id(1, 7, 10, 6, 7, 10, light, light, false);
         p.fill_id(9, 7, 5, 14, 7, 5, light, light, false);
         p.fill_id(9, 7, 10, 14, 7, 10, light, light, false);
         p.fill_id(2, 1, 2, 2, 1, 3, light, light, false);
         p.fill_id(3, 1, 2, 3, 1, 2, light, light, false);
         p.fill_id(13, 1, 2, 13, 1, 3, light, light, false);
         p.fill_id(12, 1, 2, 12, 1, 2, light, light, false);
         p.fill_id(2, 1, 12, 2, 1, 13, light, light, false);
         p.fill_id(3, 1, 13, 3, 1, 13, light, light, false);
         p.fill_id(13, 1, 12, 13, 1, 13, light, light, false);
         p.fill_id(12, 1, 13, 12, 1, 13, light, light, false);
      

}

/// OceanMonumentDoubleXRoom.postProcess
fn DoubleX(this: &Child, p: &mut Put, r: &mut Wg, rs: &Rooms, me: &Room, sea: i32) {
    let (gray, light, black, lamp, gold, sponge) = (p.s("prismarine"), p.s("prismarine_bricks"), p.s("dark_prismarine"), p.s("sea_lantern"), p.s("gold_block"), p.s("wet_sponge"));
    let _ = (this, rs, me);

         let mut east = rs.at(me.conn[E]);
         let mut west = me;
         if me.index / 25 > 0 {
            default_floor(p, 8, 0, east.open[D]);
            default_floor(p, 0, 0, west.open[D]);
         }

         if west.conn[U].is_none() {
            fill_only(p, 1, 4, 1, 7, 4, 6, gray);
         }

         if east.conn[U].is_none() {
            fill_only(p, 8, 4, 1, 14, 4, 6, gray);
         }

         p.fill_id(0, 3, 0, 0, 3, 7, light, light, false);
         p.fill_id(15, 3, 0, 15, 3, 7, light, light, false);
         p.fill_id(1, 3, 0, 15, 3, 0, light, light, false);
         p.fill_id(1, 3, 7, 14, 3, 7, light, light, false);
         p.fill_id(0, 2, 0, 0, 2, 7, gray, gray, false);
         p.fill_id(15, 2, 0, 15, 2, 7, gray, gray, false);
         p.fill_id(1, 2, 0, 15, 2, 0, gray, gray, false);
         p.fill_id(1, 2, 7, 14, 2, 7, gray, gray, false);
         p.fill_id(0, 1, 0, 0, 1, 7, light, light, false);
         p.fill_id(15, 1, 0, 15, 1, 7, light, light, false);
         p.fill_id(1, 1, 0, 15, 1, 0, light, light, false);
         p.fill_id(1, 1, 7, 14, 1, 7, light, light, false);
         p.fill_id(5, 1, 0, 10, 1, 4, light, light, false);
         p.fill_id(6, 2, 0, 9, 2, 3, gray, gray, false);
         p.fill_id(5, 3, 0, 10, 3, 4, light, light, false);
         p.put_id(lamp, 6, 2, 3);
         p.put_id(lamp, 9, 2, 3);
         if west.open[S] {
            water_box(p, sea, 3, 1, 0, 4, 2, 0);
         }

         if west.open[N] {
            water_box(p, sea, 3, 1, 7, 4, 2, 7);
         }

         if west.open[W] {
            water_box(p, sea, 0, 1, 3, 0, 2, 4);
         }

         if east.open[S] {
            water_box(p, sea, 11, 1, 0, 12, 2, 0);
         }

         if east.open[N] {
            water_box(p, sea, 11, 1, 7, 12, 2, 7);
         }

         if east.open[E] {
            water_box(p, sea, 15, 1, 3, 15, 2, 4);
         }
      

}

/// OceanMonumentDoubleXYRoom.postProcess
fn DoubleXY(this: &Child, p: &mut Put, r: &mut Wg, rs: &Rooms, me: &Room, sea: i32) {
    let (gray, light, black, lamp, gold, sponge) = (p.s("prismarine"), p.s("prismarine_bricks"), p.s("dark_prismarine"), p.s("sea_lantern"), p.s("gold_block"), p.s("wet_sponge"));
    let _ = (this, rs, me);

         let mut east = rs.at(me.conn[E]);
         let mut west = me;
         let mut westUp = rs.at(west.conn[U]);
         let mut eastUp = rs.at(east.conn[U]);
         if me.index / 25 > 0 {
            default_floor(p, 8, 0, east.open[D]);
            default_floor(p, 0, 0, west.open[D]);
         }

         if westUp.conn[U].is_none() {
            fill_only(p, 1, 8, 1, 7, 8, 6, gray);
         }

         if eastUp.conn[U].is_none() {
            fill_only(p, 8, 8, 1, 14, 8, 6, gray);
         }

         for y in 1..=7 {
            let mut block = light;
            if y == 2 || y == 6 {
               block = gray;
            }

            p.fill_id(0, y, 0, 0, y, 7, block, block, false);
            p.fill_id(15, y, 0, 15, y, 7, block, block, false);
            p.fill_id(1, y, 0, 15, y, 0, block, block, false);
            p.fill_id(1, y, 7, 14, y, 7, block, block, false);
         }

         p.fill_id(2, 1, 3, 2, 7, 4, light, light, false);
         p.fill_id(3, 1, 2, 4, 7, 2, light, light, false);
         p.fill_id(3, 1, 5, 4, 7, 5, light, light, false);
         p.fill_id(13, 1, 3, 13, 7, 4, light, light, false);
         p.fill_id(11, 1, 2, 12, 7, 2, light, light, false);
         p.fill_id(11, 1, 5, 12, 7, 5, light, light, false);
         p.fill_id(5, 1, 3, 5, 3, 4, light, light, false);
         p.fill_id(10, 1, 3, 10, 3, 4, light, light, false);
         p.fill_id(5, 7, 2, 10, 7, 5, light, light, false);
         p.fill_id(5, 5, 2, 5, 7, 2, light, light, false);
         p.fill_id(10, 5, 2, 10, 7, 2, light, light, false);
         p.fill_id(5, 5, 5, 5, 7, 5, light, light, false);
         p.fill_id(10, 5, 5, 10, 7, 5, light, light, false);
         p.put_id(light, 6, 6, 2);
         p.put_id(light, 9, 6, 2);
         p.put_id(light, 6, 6, 5);
         p.put_id(light, 9, 6, 5);
         p.fill_id(5, 4, 3, 6, 4, 4, light, light, false);
         p.fill_id(9, 4, 3, 10, 4, 4, light, light, false);
         p.put_id(lamp, 5, 4, 2);
         p.put_id(lamp, 5, 4, 5);
         p.put_id(lamp, 10, 4, 2);
         p.put_id(lamp, 10, 4, 5);
         if west.open[S] {
            water_box(p, sea, 3, 1, 0, 4, 2, 0);
         }

         if west.open[N] {
            water_box(p, sea, 3, 1, 7, 4, 2, 7);
         }

         if west.open[W] {
            water_box(p, sea, 0, 1, 3, 0, 2, 4);
         }

         if east.open[S] {
            water_box(p, sea, 11, 1, 0, 12, 2, 0);
         }

         if east.open[N] {
            water_box(p, sea, 11, 1, 7, 12, 2, 7);
         }

         if east.open[E] {
            water_box(p, sea, 15, 1, 3, 15, 2, 4);
         }

         if westUp.open[S] {
            water_box(p, sea, 3, 5, 0, 4, 6, 0);
         }

         if westUp.open[N] {
            water_box(p, sea, 3, 5, 7, 4, 6, 7);
         }

         if westUp.open[W] {
            water_box(p, sea, 0, 5, 3, 0, 6, 4);
         }

         if eastUp.open[S] {
            water_box(p, sea, 11, 5, 0, 12, 6, 0);
         }

         if eastUp.open[N] {
            water_box(p, sea, 11, 5, 7, 12, 6, 7);
         }

         if eastUp.open[E] {
            water_box(p, sea, 15, 5, 3, 15, 6, 4);
         }
      

}

/// OceanMonumentDoubleYRoom.postProcess
fn DoubleY(this: &Child, p: &mut Put, r: &mut Wg, rs: &Rooms, me: &Room, sea: i32) {
    let (gray, light, black, lamp, gold, sponge) = (p.s("prismarine"), p.s("prismarine_bricks"), p.s("dark_prismarine"), p.s("sea_lantern"), p.s("gold_block"), p.s("wet_sponge"));
    let _ = (this, rs, me);

         if me.index / 25 > 0 {
            default_floor(p, 0, 0, me.open[D]);
         }

         let mut above = rs.at(me.conn[U]);
         if above.conn[U].is_none() {
            fill_only(p, 1, 8, 1, 6, 8, 6, gray);
         }

         p.fill_id(0, 4, 0, 0, 4, 7, light, light, false);
         p.fill_id(7, 4, 0, 7, 4, 7, light, light, false);
         p.fill_id(1, 4, 0, 6, 4, 0, light, light, false);
         p.fill_id(1, 4, 7, 6, 4, 7, light, light, false);
         p.fill_id(2, 4, 1, 2, 4, 2, light, light, false);
         p.fill_id(1, 4, 2, 1, 4, 2, light, light, false);
         p.fill_id(5, 4, 1, 5, 4, 2, light, light, false);
         p.fill_id(6, 4, 2, 6, 4, 2, light, light, false);
         p.fill_id(2, 4, 5, 2, 4, 6, light, light, false);
         p.fill_id(1, 4, 5, 1, 4, 5, light, light, false);
         p.fill_id(5, 4, 5, 5, 4, 6, light, light, false);
         p.fill_id(6, 4, 5, 6, 4, 5, light, light, false);
         let mut definition = me;

         for y in (1..=5).step_by(4) {
            let mut z = 0;
            if definition.open[S] {
               p.fill_id(2, y, z, 2, y + 2, z, light, light, false);
               p.fill_id(5, y, z, 5, y + 2, z, light, light, false);
               p.fill_id(3, y + 2, z, 4, y + 2, z, light, light, false);
            } else {
               p.fill_id(0, y, z, 7, y + 2, z, light, light, false);
               p.fill_id(0, y + 1, z, 7, y + 1, z, gray, gray, false);
            }

            let mut var13 = 7;
            if definition.open[N] {
               p.fill_id(2, y, var13, 2, y + 2, var13, light, light, false);
               p.fill_id(5, y, var13, 5, y + 2, var13, light, light, false);
               p.fill_id(3, y + 2, var13, 4, y + 2, var13, light, light, false);
            } else {
               p.fill_id(0, y, var13, 7, y + 2, var13, light, light, false);
               p.fill_id(0, y + 1, var13, 7, y + 1, var13, gray, gray, false);
            }

            let mut x = 0;
            if definition.open[W] {
               p.fill_id(x, y, 2, x, y + 2, 2, light, light, false);
               p.fill_id(x, y, 5, x, y + 2, 5, light, light, false);
               p.fill_id(x, y + 2, 3, x, y + 2, 4, light, light, false);
            } else {
               p.fill_id(x, y, 0, x, y + 2, 7, light, light, false);
               p.fill_id(x, y + 1, 0, x, y + 1, 7, gray, gray, false);
            }

            let mut var14 = 7;
            if definition.open[E] {
               p.fill_id(var14, y, 2, var14, y + 2, 2, light, light, false);
               p.fill_id(var14, y, 5, var14, y + 2, 5, light, light, false);
               p.fill_id(var14, y + 2, 3, var14, y + 2, 4, light, light, false);
            } else {
               p.fill_id(var14, y, 0, var14, y + 2, 7, light, light, false);
               p.fill_id(var14, y + 1, 0, var14, y + 1, 7, gray, gray, false);
            }

            definition = above;
         }
      

}

/// OceanMonumentDoubleYZRoom.postProcess
fn DoubleYZ(this: &Child, p: &mut Put, r: &mut Wg, rs: &Rooms, me: &Room, sea: i32) {
    let (gray, light, black, lamp, gold, sponge) = (p.s("prismarine"), p.s("prismarine_bricks"), p.s("dark_prismarine"), p.s("sea_lantern"), p.s("gold_block"), p.s("wet_sponge"));
    let _ = (this, rs, me);

         let mut north = rs.at(me.conn[N]);
         let mut south = me;
         let mut northUp = rs.at(north.conn[U]);
         let mut southUp = rs.at(south.conn[U]);
         if me.index / 25 > 0 {
            default_floor(p, 0, 8, north.open[D]);
            default_floor(p, 0, 0, south.open[D]);
         }

         if southUp.conn[U].is_none() {
            fill_only(p, 1, 8, 1, 6, 8, 7, gray);
         }

         if northUp.conn[U].is_none() {
            fill_only(p, 1, 8, 8, 6, 8, 14, gray);
         }

         for y in 1..=7 {
            let mut block = light;
            if y == 2 || y == 6 {
               block = gray;
            }

            p.fill_id(0, y, 0, 0, y, 15, block, block, false);
            p.fill_id(7, y, 0, 7, y, 15, block, block, false);
            p.fill_id(1, y, 0, 6, y, 0, block, block, false);
            p.fill_id(1, y, 15, 6, y, 15, block, block, false);
         }

         for y in 1..=7 {
            let mut block = black;
            if y == 2 || y == 6 {
               block = lamp;
            }

            p.fill_id(3, y, 7, 4, y, 8, block, block, false);
         }

         if south.open[S] {
            water_box(p, sea, 3, 1, 0, 4, 2, 0);
         }

         if south.open[E] {
            water_box(p, sea, 7, 1, 3, 7, 2, 4);
         }

         if south.open[W] {
            water_box(p, sea, 0, 1, 3, 0, 2, 4);
         }

         if north.open[N] {
            water_box(p, sea, 3, 1, 15, 4, 2, 15);
         }

         if north.open[W] {
            water_box(p, sea, 0, 1, 11, 0, 2, 12);
         }

         if north.open[E] {
            water_box(p, sea, 7, 1, 11, 7, 2, 12);
         }

         if southUp.open[S] {
            water_box(p, sea, 3, 5, 0, 4, 6, 0);
         }

         if southUp.open[E] {
            water_box(p, sea, 7, 5, 3, 7, 6, 4);
            p.fill_id(5, 4, 2, 6, 4, 5, light, light, false);
            p.fill_id(6, 1, 2, 6, 3, 2, light, light, false);
            p.fill_id(6, 1, 5, 6, 3, 5, light, light, false);
         }

         if southUp.open[W] {
            water_box(p, sea, 0, 5, 3, 0, 6, 4);
            p.fill_id(1, 4, 2, 2, 4, 5, light, light, false);
            p.fill_id(1, 1, 2, 1, 3, 2, light, light, false);
            p.fill_id(1, 1, 5, 1, 3, 5, light, light, false);
         }

         if northUp.open[N] {
            water_box(p, sea, 3, 5, 15, 4, 6, 15);
         }

         if northUp.open[W] {
            water_box(p, sea, 0, 5, 11, 0, 6, 12);
            p.fill_id(1, 4, 10, 2, 4, 13, light, light, false);
            p.fill_id(1, 1, 10, 1, 3, 10, light, light, false);
            p.fill_id(1, 1, 13, 1, 3, 13, light, light, false);
         }

         if northUp.open[E] {
            water_box(p, sea, 7, 5, 11, 7, 6, 12);
            p.fill_id(5, 4, 10, 6, 4, 13, light, light, false);
            p.fill_id(6, 1, 10, 6, 3, 10, light, light, false);
            p.fill_id(6, 1, 13, 6, 3, 13, light, light, false);
         }
      

}

/// OceanMonumentDoubleZRoom.postProcess
fn DoubleZ(this: &Child, p: &mut Put, r: &mut Wg, rs: &Rooms, me: &Room, sea: i32) {
    let (gray, light, black, lamp, gold, sponge) = (p.s("prismarine"), p.s("prismarine_bricks"), p.s("dark_prismarine"), p.s("sea_lantern"), p.s("gold_block"), p.s("wet_sponge"));
    let _ = (this, rs, me);

         let mut north = rs.at(me.conn[N]);
         let mut south = me;
         if me.index / 25 > 0 {
            default_floor(p, 0, 8, north.open[D]);
            default_floor(p, 0, 0, south.open[D]);
         }

         if south.conn[U].is_none() {
            fill_only(p, 1, 4, 1, 6, 4, 7, gray);
         }

         if north.conn[U].is_none() {
            fill_only(p, 1, 4, 8, 6, 4, 14, gray);
         }

         p.fill_id(0, 3, 0, 0, 3, 15, light, light, false);
         p.fill_id(7, 3, 0, 7, 3, 15, light, light, false);
         p.fill_id(1, 3, 0, 7, 3, 0, light, light, false);
         p.fill_id(1, 3, 15, 6, 3, 15, light, light, false);
         p.fill_id(0, 2, 0, 0, 2, 15, gray, gray, false);
         p.fill_id(7, 2, 0, 7, 2, 15, gray, gray, false);
         p.fill_id(1, 2, 0, 7, 2, 0, gray, gray, false);
         p.fill_id(1, 2, 15, 6, 2, 15, gray, gray, false);
         p.fill_id(0, 1, 0, 0, 1, 15, light, light, false);
         p.fill_id(7, 1, 0, 7, 1, 15, light, light, false);
         p.fill_id(1, 1, 0, 7, 1, 0, light, light, false);
         p.fill_id(1, 1, 15, 6, 1, 15, light, light, false);
         p.fill_id(1, 1, 1, 1, 1, 2, light, light, false);
         p.fill_id(6, 1, 1, 6, 1, 2, light, light, false);
         p.fill_id(1, 3, 1, 1, 3, 2, light, light, false);
         p.fill_id(6, 3, 1, 6, 3, 2, light, light, false);
         p.fill_id(1, 1, 13, 1, 1, 14, light, light, false);
         p.fill_id(6, 1, 13, 6, 1, 14, light, light, false);
         p.fill_id(1, 3, 13, 1, 3, 14, light, light, false);
         p.fill_id(6, 3, 13, 6, 3, 14, light, light, false);
         p.fill_id(2, 1, 6, 2, 3, 6, light, light, false);
         p.fill_id(5, 1, 6, 5, 3, 6, light, light, false);
         p.fill_id(2, 1, 9, 2, 3, 9, light, light, false);
         p.fill_id(5, 1, 9, 5, 3, 9, light, light, false);
         p.fill_id(3, 2, 6, 4, 2, 6, light, light, false);
         p.fill_id(3, 2, 9, 4, 2, 9, light, light, false);
         p.fill_id(2, 2, 7, 2, 2, 8, light, light, false);
         p.fill_id(5, 2, 7, 5, 2, 8, light, light, false);
         p.put_id(lamp, 2, 2, 5);
         p.put_id(lamp, 5, 2, 5);
         p.put_id(lamp, 2, 2, 10);
         p.put_id(lamp, 5, 2, 10);
         p.put_id(light, 2, 3, 5);
         p.put_id(light, 5, 3, 5);
         p.put_id(light, 2, 3, 10);
         p.put_id(light, 5, 3, 10);
         if south.open[S] {
            water_box(p, sea, 3, 1, 0, 4, 2, 0);
         }

         if south.open[E] {
            water_box(p, sea, 7, 1, 3, 7, 2, 4);
         }

         if south.open[W] {
            water_box(p, sea, 0, 1, 3, 0, 2, 4);
         }

         if north.open[N] {
            water_box(p, sea, 3, 1, 15, 4, 2, 15);
         }

         if north.open[W] {
            water_box(p, sea, 0, 1, 11, 0, 2, 12);
         }

         if north.open[E] {
            water_box(p, sea, 7, 1, 11, 7, 2, 12);
         }
      

}

/// OceanMonumentEntryRoom.postProcess
fn Entry(this: &Child, p: &mut Put, r: &mut Wg, rs: &Rooms, me: &Room, sea: i32) {
    let (gray, light, black, lamp, gold, sponge) = (p.s("prismarine"), p.s("prismarine_bricks"), p.s("dark_prismarine"), p.s("sea_lantern"), p.s("gold_block"), p.s("wet_sponge"));
    let _ = (this, rs, me);

         p.fill_id(0, 3, 0, 2, 3, 7, light, light, false);
         p.fill_id(5, 3, 0, 7, 3, 7, light, light, false);
         p.fill_id(0, 2, 0, 1, 2, 7, light, light, false);
         p.fill_id(6, 2, 0, 7, 2, 7, light, light, false);
         p.fill_id(0, 1, 0, 0, 1, 7, light, light, false);
         p.fill_id(7, 1, 0, 7, 1, 7, light, light, false);
         p.fill_id(0, 1, 7, 7, 3, 7, light, light, false);
         p.fill_id(1, 1, 0, 2, 3, 0, light, light, false);
         p.fill_id(5, 1, 0, 6, 3, 0, light, light, false);
         if me.open[N] {
            water_box(p, sea, 3, 1, 7, 4, 2, 7);
         }

         if me.open[W] {
            water_box(p, sea, 0, 1, 3, 1, 2, 4);
         }

         if me.open[E] {
            water_box(p, sea, 6, 1, 3, 7, 2, 4);
         }
      

}

/// OceanMonumentPenthouse.postProcess
fn Penthouse(this: &Child, p: &mut Put, r: &mut Wg, rs: &Rooms, me: &Room, sea: i32) {
    let (gray, light, black, lamp, gold, sponge) = (p.s("prismarine"), p.s("prismarine_bricks"), p.s("dark_prismarine"), p.s("sea_lantern"), p.s("gold_block"), p.s("wet_sponge"));
    let _ = (this, rs, me);

         p.fill_id(2, -1, 2, 11, -1, 11, light, light, false);
         p.fill_id(0, -1, 0, 1, -1, 11, gray, gray, false);
         p.fill_id(12, -1, 0, 13, -1, 11, gray, gray, false);
         p.fill_id(2, -1, 0, 11, -1, 1, gray, gray, false);
         p.fill_id(2, -1, 12, 11, -1, 13, gray, gray, false);
         p.fill_id(0, 0, 0, 0, 0, 13, light, light, false);
         p.fill_id(13, 0, 0, 13, 0, 13, light, light, false);
         p.fill_id(1, 0, 0, 12, 0, 0, light, light, false);
         p.fill_id(1, 0, 13, 12, 0, 13, light, light, false);

         for i in (2..=11).step_by(3) {
            p.put_id(lamp, 0, 0, i);
            p.put_id(lamp, 13, 0, i);
            p.put_id(lamp, i, 0, 0);
         }

         p.fill_id(2, 0, 3, 4, 0, 9, light, light, false);
         p.fill_id(9, 0, 3, 11, 0, 9, light, light, false);
         p.fill_id(4, 0, 9, 9, 0, 11, light, light, false);
         p.put_id(light, 5, 0, 8);
         p.put_id(light, 8, 0, 8);
         p.put_id(light, 10, 0, 10);
         p.put_id(light, 3, 0, 10);
         p.fill_id(3, 0, 3, 3, 0, 7, black, black, false);
         p.fill_id(10, 0, 3, 10, 0, 7, black, black, false);
         p.fill_id(6, 0, 10, 7, 0, 10, black, black, false);
         let mut x = 3;

         for i in 0..2 {
            for z in (2..=8).step_by(3) {
               p.fill_id(x, 0, z, x, 2, z, light, light, false);
            }

            x = 10;
         }

         p.fill_id(5, 0, 10, 5, 2, 10, light, light, false);
         p.fill_id(8, 0, 10, 8, 2, 10, light, light, false);
         p.fill_id(6, -1, 7, 7, -1, 8, black, black, false);
         water_box(p, sea, 6, -1, 3, 7, -1, 4);
         elder(p, 6, 1, 6);
      

}

/// OceanMonumentSimpleRoom.postProcess
fn Simple(this: &Child, p: &mut Put, r: &mut Wg, rs: &Rooms, me: &Room, sea: i32) {
    let (gray, light, black, lamp, gold, sponge) = (p.s("prismarine"), p.s("prismarine_bricks"), p.s("dark_prismarine"), p.s("sea_lantern"), p.s("gold_block"), p.s("wet_sponge"));
    let _ = (this, rs, me);

         if me.index / 25 > 0 {
            default_floor(p, 0, 0, me.open[D]);
         }

         if me.conn[U].is_none() {
            fill_only(p, 1, 4, 1, 6, 4, 6, gray);
         }

         let centerPillar = this.design != 0
            && JRand::next_bool(r)
            && !me.open[D]
            && !me.open[U]
            && me.count_openings() > 1;
         if this.design == 0 {
            p.fill_id(0, 1, 0, 2, 1, 2, light, light, false);
            p.fill_id(0, 3, 0, 2, 3, 2, light, light, false);
            p.fill_id(0, 2, 0, 0, 2, 2, gray, gray, false);
            p.fill_id(1, 2, 0, 2, 2, 0, gray, gray, false);
            p.put_id(lamp, 1, 2, 1);
            p.fill_id(5, 1, 0, 7, 1, 2, light, light, false);
            p.fill_id(5, 3, 0, 7, 3, 2, light, light, false);
            p.fill_id(7, 2, 0, 7, 2, 2, gray, gray, false);
            p.fill_id(5, 2, 0, 6, 2, 0, gray, gray, false);
            p.put_id(lamp, 6, 2, 1);
            p.fill_id(0, 1, 5, 2, 1, 7, light, light, false);
            p.fill_id(0, 3, 5, 2, 3, 7, light, light, false);
            p.fill_id(0, 2, 5, 0, 2, 7, gray, gray, false);
            p.fill_id(1, 2, 7, 2, 2, 7, gray, gray, false);
            p.put_id(lamp, 1, 2, 6);
            p.fill_id(5, 1, 5, 7, 1, 7, light, light, false);
            p.fill_id(5, 3, 5, 7, 3, 7, light, light, false);
            p.fill_id(7, 2, 5, 7, 2, 7, gray, gray, false);
            p.fill_id(5, 2, 7, 6, 2, 7, gray, gray, false);
            p.put_id(lamp, 6, 2, 6);
            if me.open[S] {
               p.fill_id(3, 3, 0, 4, 3, 0, light, light, false);
            } else {
               p.fill_id(3, 3, 0, 4, 3, 1, light, light, false);
               p.fill_id(3, 2, 0, 4, 2, 0, gray, gray, false);
               p.fill_id(3, 1, 0, 4, 1, 1, light, light, false);
            }

            if me.open[N] {
               p.fill_id(3, 3, 7, 4, 3, 7, light, light, false);
            } else {
               p.fill_id(3, 3, 6, 4, 3, 7, light, light, false);
               p.fill_id(3, 2, 7, 4, 2, 7, gray, gray, false);
               p.fill_id(3, 1, 6, 4, 1, 7, light, light, false);
            }

            if me.open[W] {
               p.fill_id(0, 3, 3, 0, 3, 4, light, light, false);
            } else {
               p.fill_id(0, 3, 3, 1, 3, 4, light, light, false);
               p.fill_id(0, 2, 3, 0, 2, 4, gray, gray, false);
               p.fill_id(0, 1, 3, 1, 1, 4, light, light, false);
            }

            if me.open[E] {
               p.fill_id(7, 3, 3, 7, 3, 4, light, light, false);
            } else {
               p.fill_id(6, 3, 3, 7, 3, 4, light, light, false);
               p.fill_id(7, 2, 3, 7, 2, 4, gray, gray, false);
               p.fill_id(6, 1, 3, 7, 1, 4, light, light, false);
            }
         } else if this.design == 1 {
            p.fill_id(2, 1, 2, 2, 3, 2, light, light, false);
            p.fill_id(2, 1, 5, 2, 3, 5, light, light, false);
            p.fill_id(5, 1, 5, 5, 3, 5, light, light, false);
            p.fill_id(5, 1, 2, 5, 3, 2, light, light, false);
            p.put_id(lamp, 2, 2, 2);
            p.put_id(lamp, 2, 2, 5);
            p.put_id(lamp, 5, 2, 5);
            p.put_id(lamp, 5, 2, 2);
            p.fill_id(0, 1, 0, 1, 3, 0, light, light, false);
            p.fill_id(0, 1, 1, 0, 3, 1, light, light, false);
            p.fill_id(0, 1, 7, 1, 3, 7, light, light, false);
            p.fill_id(0, 1, 6, 0, 3, 6, light, light, false);
            p.fill_id(6, 1, 7, 7, 3, 7, light, light, false);
            p.fill_id(7, 1, 6, 7, 3, 6, light, light, false);
            p.fill_id(6, 1, 0, 7, 3, 0, light, light, false);
            p.fill_id(7, 1, 1, 7, 3, 1, light, light, false);
            p.put_id(gray, 1, 2, 0);
            p.put_id(gray, 0, 2, 1);
            p.put_id(gray, 1, 2, 7);
            p.put_id(gray, 0, 2, 6);
            p.put_id(gray, 6, 2, 7);
            p.put_id(gray, 7, 2, 6);
            p.put_id(gray, 6, 2, 0);
            p.put_id(gray, 7, 2, 1);
            if !me.open[S] {
               p.fill_id(1, 3, 0, 6, 3, 0, light, light, false);
               p.fill_id(1, 2, 0, 6, 2, 0, gray, gray, false);
               p.fill_id(1, 1, 0, 6, 1, 0, light, light, false);
            }

            if !me.open[N] {
               p.fill_id(1, 3, 7, 6, 3, 7, light, light, false);
               p.fill_id(1, 2, 7, 6, 2, 7, gray, gray, false);
               p.fill_id(1, 1, 7, 6, 1, 7, light, light, false);
            }

            if !me.open[W] {
               p.fill_id(0, 3, 1, 0, 3, 6, light, light, false);
               p.fill_id(0, 2, 1, 0, 2, 6, gray, gray, false);
               p.fill_id(0, 1, 1, 0, 1, 6, light, light, false);
            }

            if !me.open[E] {
               p.fill_id(7, 3, 1, 7, 3, 6, light, light, false);
               p.fill_id(7, 2, 1, 7, 2, 6, gray, gray, false);
               p.fill_id(7, 1, 1, 7, 1, 6, light, light, false);
            }
         } else if this.design == 2 {
            p.fill_id(0, 1, 0, 0, 1, 7, light, light, false);
            p.fill_id(7, 1, 0, 7, 1, 7, light, light, false);
            p.fill_id(1, 1, 0, 6, 1, 0, light, light, false);
            p.fill_id(1, 1, 7, 6, 1, 7, light, light, false);
            p.fill_id(0, 2, 0, 0, 2, 7, black, black, false);
            p.fill_id(7, 2, 0, 7, 2, 7, black, black, false);
            p.fill_id(1, 2, 0, 6, 2, 0, black, black, false);
            p.fill_id(1, 2, 7, 6, 2, 7, black, black, false);
            p.fill_id(0, 3, 0, 0, 3, 7, light, light, false);
            p.fill_id(7, 3, 0, 7, 3, 7, light, light, false);
            p.fill_id(1, 3, 0, 6, 3, 0, light, light, false);
            p.fill_id(1, 3, 7, 6, 3, 7, light, light, false);
            p.fill_id(0, 1, 3, 0, 2, 4, black, black, false);
            p.fill_id(7, 1, 3, 7, 2, 4, black, black, false);
            p.fill_id(3, 1, 0, 4, 2, 0, black, black, false);
            p.fill_id(3, 1, 7, 4, 2, 7, black, black, false);
            if me.open[S] {
               water_box(p, sea, 3, 1, 0, 4, 2, 0);
            }

            if me.open[N] {
               water_box(p, sea, 3, 1, 7, 4, 2, 7);
            }

            if me.open[W] {
               water_box(p, sea, 0, 1, 3, 0, 2, 4);
            }

            if me.open[E] {
               water_box(p, sea, 7, 1, 3, 7, 2, 4);
            }
         }

         if centerPillar {
            p.fill_id(3, 1, 3, 4, 1, 4, light, light, false);
            p.fill_id(3, 2, 3, 4, 2, 4, gray, gray, false);
            p.fill_id(3, 3, 3, 4, 3, 4, light, light, false);
         }
      

}

/// OceanMonumentSimpleTopRoom.postProcess
fn SimpleTop(this: &Child, p: &mut Put, r: &mut Wg, rs: &Rooms, me: &Room, sea: i32) {
    let (gray, light, black, lamp, gold, sponge) = (p.s("prismarine"), p.s("prismarine_bricks"), p.s("dark_prismarine"), p.s("sea_lantern"), p.s("gold_block"), p.s("wet_sponge"));
    let _ = (this, rs, me);

         if me.index / 25 > 0 {
            default_floor(p, 0, 0, me.open[D]);
         }

         if me.conn[U].is_none() {
            fill_only(p, 1, 4, 1, 6, 4, 6, gray);
         }

         for x in 1..=6 {
            for z in 1..=6 {
               if JRand::next_int(r, 3) != 0 {
                  let mut y0 = 2 + (if JRand::next_int(r, 4) == 0 { 0 } else { 1 });
                  let mut wetSponge = sponge;
                  p.fill_id(x, y0, z, x, 3, z, wetSponge, wetSponge, false);
               }
            }
         }

         p.fill_id(0, 1, 0, 0, 1, 7, light, light, false);
         p.fill_id(7, 1, 0, 7, 1, 7, light, light, false);
         p.fill_id(1, 1, 0, 6, 1, 0, light, light, false);
         p.fill_id(1, 1, 7, 6, 1, 7, light, light, false);
         p.fill_id(0, 2, 0, 0, 2, 7, black, black, false);
         p.fill_id(7, 2, 0, 7, 2, 7, black, black, false);
         p.fill_id(1, 2, 0, 6, 2, 0, black, black, false);
         p.fill_id(1, 2, 7, 6, 2, 7, black, black, false);
         p.fill_id(0, 3, 0, 0, 3, 7, light, light, false);
         p.fill_id(7, 3, 0, 7, 3, 7, light, light, false);
         p.fill_id(1, 3, 0, 6, 3, 0, light, light, false);
         p.fill_id(1, 3, 7, 6, 3, 7, light, light, false);
         p.fill_id(0, 1, 3, 0, 2, 4, black, black, false);
         p.fill_id(7, 1, 3, 7, 2, 4, black, black, false);
         p.fill_id(3, 1, 0, 4, 2, 0, black, black, false);
         p.fill_id(3, 1, 7, 4, 2, 7, black, black, false);
         if me.open[S] {
            water_box(p, sea, 3, 1, 0, 4, 2, 0);
         }
      

}

/// OceanMonumentWingRoom.postProcess
fn Wing(this: &Child, p: &mut Put, r: &mut Wg, rs: &Rooms, me: &Room, sea: i32) {
    let (gray, light, black, lamp, gold, sponge) = (p.s("prismarine"), p.s("prismarine_bricks"), p.s("dark_prismarine"), p.s("sea_lantern"), p.s("gold_block"), p.s("wet_sponge"));
    let _ = (this, rs, me);

         if this.design == 0 {
            for i in 0..4 {
               p.fill_id(10 - i, 3 - i, 20 - i, 12 + i, 3 - i, 20, light, light, false);
            }

            p.fill_id(7, 0, 6, 15, 0, 16, light, light, false);
            p.fill_id(6, 0, 6, 6, 3, 20, light, light, false);
            p.fill_id(16, 0, 6, 16, 3, 20, light, light, false);
            p.fill_id(7, 1, 7, 7, 1, 20, light, light, false);
            p.fill_id(15, 1, 7, 15, 1, 20, light, light, false);
            p.fill_id(7, 1, 6, 9, 3, 6, light, light, false);
            p.fill_id(13, 1, 6, 15, 3, 6, light, light, false);
            p.fill_id(8, 1, 7, 9, 1, 7, light, light, false);
            p.fill_id(13, 1, 7, 14, 1, 7, light, light, false);
            p.fill_id(9, 0, 5, 13, 0, 5, light, light, false);
            p.fill_id(10, 0, 7, 12, 0, 7, black, black, false);
            p.fill_id(8, 0, 10, 8, 0, 12, black, black, false);
            p.fill_id(14, 0, 10, 14, 0, 12, black, black, false);

            for z in (7..=18).rev().step_by(3) {
               p.put_id(lamp, 6, 3, z);
               p.put_id(lamp, 16, 3, z);
            }

            p.put_id(lamp, 10, 0, 10);
            p.put_id(lamp, 12, 0, 10);
            p.put_id(lamp, 10, 0, 12);
            p.put_id(lamp, 12, 0, 12);
            p.put_id(lamp, 8, 3, 6);
            p.put_id(lamp, 14, 3, 6);
            p.put_id(light, 4, 2, 4);
            p.put_id(lamp, 4, 1, 4);
            p.put_id(light, 4, 0, 4);
            p.put_id(light, 18, 2, 4);
            p.put_id(lamp, 18, 1, 4);
            p.put_id(light, 18, 0, 4);
            p.put_id(light, 4, 2, 18);
            p.put_id(lamp, 4, 1, 18);
            p.put_id(light, 4, 0, 18);
            p.put_id(light, 18, 2, 18);
            p.put_id(lamp, 18, 1, 18);
            p.put_id(light, 18, 0, 18);
            p.put_id(light, 9, 7, 20);
            p.put_id(light, 13, 7, 20);
            p.fill_id(6, 0, 21, 7, 4, 21, light, light, false);
            p.fill_id(15, 0, 21, 16, 4, 21, light, light, false);
            elder(p, 11, 2, 16);
         } else if this.design == 1 {
            p.fill_id(9, 3, 18, 13, 3, 20, light, light, false);
            p.fill_id(9, 0, 18, 9, 2, 18, light, light, false);
            p.fill_id(13, 0, 18, 13, 2, 18, light, light, false);
            let mut x = 9;
            let mut z = 20;
            let mut y = 5;

            for i in 0..2 {
               p.put_id(light, x, 6, 20);
               p.put_id(lamp, x, 5, 20);
               p.put_id(light, x, 4, 20);
               x = 13;
            }

            p.fill_id(7, 3, 7, 15, 3, 14, light, light, false);
            let mut var14 = 10;

            for i in 0..2 {
               p.fill_id(var14, 0, 10, var14, 6, 10, light, light, false);
               p.fill_id(var14, 0, 12, var14, 6, 12, light, light, false);
               p.put_id(lamp, var14, 0, 10);
               p.put_id(lamp, var14, 0, 12);
               p.put_id(lamp, var14, 4, 10);
               p.put_id(lamp, var14, 4, 12);
               var14 = 12;
            }

            var14 = 8;

            for i in 0..2 {
               p.fill_id(var14, 0, 7, var14, 2, 7, light, light, false);
               p.fill_id(var14, 0, 14, var14, 2, 14, light, light, false);
               var14 = 14;
            }

            p.fill_id(8, 3, 8, 8, 3, 13, black, black, false);
            p.fill_id(14, 3, 8, 14, 3, 13, black, black, false);
            elder(p, 11, 5, 13);
         }
      

}

fn generateWing(p: &mut Put, sea: i32, isFlipped: bool, xoff: i32) {
    let (gray, light, black, lamp) = (p.s("prismarine"), p.s("prismarine_bricks"), p.s("dark_prismarine"), p.s("sea_lantern"));

         let mut sectionWidth = 24;
         if ci(p, xoff, 0, xoff + 23, 20) {
            p.fill_id(xoff + 0, 0, 0, xoff + 24, 0, 20, gray, gray, false);
            water_box(p, sea, xoff + 0, 1, 0, xoff + 24, 10, 20);

            for i in 0..4 {
               p.fill_id(xoff + i, i + 1, i, xoff + i, i + 1, 20, light, light, false);
               p.fill_id(xoff + i + 7, i + 5, i + 7, xoff + i + 7, i + 5, 20, light, light, false);
               p.fill_id(xoff + 17 - i, i + 5, i + 7, xoff + 17 - i, i + 5, 20, light, light, false);
               p.fill_id(xoff + 24 - i, i + 1, i, xoff + 24 - i, i + 1, 20, light, light, false);
               p.fill_id(xoff + i + 1, i + 1, i, xoff + 23 - i, i + 1, i, light, light, false);
               p.fill_id(xoff + i + 8, i + 5, i + 7, xoff + 16 - i, i + 5, i + 7, light, light, false);
            }

            p.fill_id(xoff + 4, 4, 4, xoff + 6, 4, 20, gray, gray, false);
            p.fill_id(xoff + 7, 4, 4, xoff + 17, 4, 6, gray, gray, false);
            p.fill_id(xoff + 18, 4, 4, xoff + 20, 4, 20, gray, gray, false);
            p.fill_id(xoff + 11, 8, 11, xoff + 13, 8, 20, gray, gray, false);
            p.put_id(light, xoff + 12, 9, 12);
            p.put_id(light, xoff + 12, 9, 15);
            p.put_id(light, xoff + 12, 9, 18);
            let mut leftPos = xoff + (if isFlipped { 19 } else { 5 });
            let mut rightPos = xoff + (if isFlipped { 5 } else { 19 });

            for z in (5..=20).rev().step_by(3) {
               p.put_id(light, leftPos, 5, z);
            }

            for z in (7..=19).rev().step_by(3) {
               p.put_id(light, rightPos, 5, z);
            }

            for i in 0..4 {
               let mut pos = if isFlipped { xoff + 24 - (17 - i * 3) } else { xoff + 17 - i * 3 };
               p.put_id(light, pos, 5, 5);
            }

            p.put_id(light, rightPos, 5, 5);
            p.fill_id(xoff + 11, 1, 12, xoff + 13, 7, 12, gray, gray, false);
            p.fill_id(xoff + 12, 1, 11, xoff + 12, 7, 13, gray, gray, false);
         }
      

}

fn generateEntranceArchs(p: &mut Put, sea: i32) {
    let (gray, light, black, lamp) = (p.s("prismarine"), p.s("prismarine_bricks"), p.s("dark_prismarine"), p.s("sea_lantern"));

         if ci(p, 22, 5, 35, 17) {
            water_box(p, sea, 25, 0, 0, 32, 8, 20);

            for i in 0..4 {
               p.fill_id(24, 2, 5 + i * 4, 24, 4, 5 + i * 4, light, light, false);
               p.fill_id(22, 4, 5 + i * 4, 23, 4, 5 + i * 4, light, light, false);
               p.put_id(light, 25, 5, 5 + i * 4);
               p.put_id(light, 26, 6, 5 + i * 4);
               p.put_id(lamp, 26, 5, 5 + i * 4);
               p.fill_id(33, 2, 5 + i * 4, 33, 4, 5 + i * 4, light, light, false);
               p.fill_id(34, 4, 5 + i * 4, 35, 4, 5 + i * 4, light, light, false);
               p.put_id(light, 32, 5, 5 + i * 4);
               p.put_id(light, 31, 6, 5 + i * 4);
               p.put_id(lamp, 31, 5, 5 + i * 4);
               p.fill_id(27, 6, 5 + i * 4, 30, 6, 5 + i * 4, gray, gray, false);
            }
         }
      

}

fn generateEntranceWall(p: &mut Put, sea: i32) {
    let (gray, light, black, lamp) = (p.s("prismarine"), p.s("prismarine_bricks"), p.s("dark_prismarine"), p.s("sea_lantern"));

         if ci(p, 15, 20, 42, 21) {
            p.fill_id(15, 0, 21, 42, 0, 21, gray, gray, false);
            water_box(p, sea, 26, 1, 21, 31, 3, 21);
            p.fill_id(21, 12, 21, 36, 12, 21, gray, gray, false);
            p.fill_id(17, 11, 21, 40, 11, 21, gray, gray, false);
            p.fill_id(16, 10, 21, 41, 10, 21, gray, gray, false);
            p.fill_id(15, 7, 21, 42, 9, 21, gray, gray, false);
            p.fill_id(16, 6, 21, 41, 6, 21, gray, gray, false);
            p.fill_id(17, 5, 21, 40, 5, 21, gray, gray, false);
            p.fill_id(21, 4, 21, 36, 4, 21, gray, gray, false);
            p.fill_id(22, 3, 21, 26, 3, 21, gray, gray, false);
            p.fill_id(31, 3, 21, 35, 3, 21, gray, gray, false);
            p.fill_id(23, 2, 21, 25, 2, 21, gray, gray, false);
            p.fill_id(32, 2, 21, 34, 2, 21, gray, gray, false);
            p.fill_id(28, 4, 20, 29, 4, 21, light, light, false);
            p.put_id(light, 27, 3, 21);
            p.put_id(light, 30, 3, 21);
            p.put_id(light, 26, 2, 21);
            p.put_id(light, 31, 2, 21);
            p.put_id(light, 25, 1, 21);
            p.put_id(light, 32, 1, 21);

            for i in 0..7 {
               p.put_id(black, 28 - i, 6 + i, 21);
               p.put_id(black, 29 + i, 6 + i, 21);
            }

            for i in 0..4 {
               p.put_id(black, 28 - i, 9 + i, 21);
               p.put_id(black, 29 + i, 9 + i, 21);
            }

            p.put_id(black, 28, 12, 21);
            p.put_id(black, 29, 12, 21);

            for i in 0..3 {
               p.put_id(black, 22 - i * 2, 8, 21);
               p.put_id(black, 22 - i * 2, 9, 21);
               p.put_id(black, 35 + i * 2, 8, 21);
               p.put_id(black, 35 + i * 2, 9, 21);
            }

            water_box(p, sea, 15, 13, 21, 42, 15, 21);
            water_box(p, sea, 15, 1, 21, 15, 6, 21);
            water_box(p, sea, 16, 1, 21, 16, 5, 21);
            water_box(p, sea, 17, 1, 21, 20, 4, 21);
            water_box(p, sea, 21, 1, 21, 21, 3, 21);
            water_box(p, sea, 22, 1, 21, 22, 2, 21);
            water_box(p, sea, 23, 1, 21, 24, 1, 21);
            water_box(p, sea, 42, 1, 21, 42, 6, 21);
            water_box(p, sea, 41, 1, 21, 41, 5, 21);
            water_box(p, sea, 37, 1, 21, 40, 4, 21);
            water_box(p, sea, 36, 1, 21, 36, 3, 21);
            water_box(p, sea, 33, 1, 21, 34, 1, 21);
            water_box(p, sea, 35, 1, 21, 35, 2, 21);
         }
      

}

fn generateRoofPiece(p: &mut Put, sea: i32) {
    let (gray, light, black, lamp) = (p.s("prismarine"), p.s("prismarine_bricks"), p.s("dark_prismarine"), p.s("sea_lantern"));

         if ci(p, 21, 21, 36, 36) {
            p.fill_id(21, 0, 22, 36, 0, 36, gray, gray, false);
            water_box(p, sea, 21, 1, 22, 36, 23, 36);

            for i in 0..4 {
               p.fill_id(21 + i, 13 + i, 21 + i, 36 - i, 13 + i, 21 + i, light, light, false);
               p.fill_id(21 + i, 13 + i, 36 - i, 36 - i, 13 + i, 36 - i, light, light, false);
               p.fill_id(21 + i, 13 + i, 22 + i, 21 + i, 13 + i, 35 - i, light, light, false);
               p.fill_id(36 - i, 13 + i, 22 + i, 36 - i, 13 + i, 35 - i, light, light, false);
            }

            p.fill_id(25, 16, 25, 32, 16, 32, gray, gray, false);
            p.fill_id(25, 17, 25, 25, 19, 25, light, light, false);
            p.fill_id(32, 17, 25, 32, 19, 25, light, light, false);
            p.fill_id(25, 17, 32, 25, 19, 32, light, light, false);
            p.fill_id(32, 17, 32, 32, 19, 32, light, light, false);
            p.put_id(light, 26, 20, 26);
            p.put_id(light, 27, 21, 27);
            p.put_id(lamp, 27, 20, 27);
            p.put_id(light, 26, 20, 31);
            p.put_id(light, 27, 21, 30);
            p.put_id(lamp, 27, 20, 30);
            p.put_id(light, 31, 20, 31);
            p.put_id(light, 30, 21, 30);
            p.put_id(lamp, 30, 20, 30);
            p.put_id(light, 31, 20, 26);
            p.put_id(light, 30, 21, 27);
            p.put_id(lamp, 30, 20, 27);
            p.fill_id(28, 21, 27, 29, 21, 27, gray, gray, false);
            p.fill_id(27, 21, 28, 27, 21, 29, gray, gray, false);
            p.fill_id(28, 21, 30, 29, 21, 30, gray, gray, false);
            p.fill_id(30, 21, 28, 30, 21, 29, gray, gray, false);
         }
      

}

fn generateLowerWall(p: &mut Put, sea: i32) {
    let (gray, light, black, lamp) = (p.s("prismarine"), p.s("prismarine_bricks"), p.s("dark_prismarine"), p.s("sea_lantern"));

         if ci(p, 0, 21, 6, 58) {
            p.fill_id(0, 0, 21, 6, 0, 57, gray, gray, false);
            water_box(p, sea, 0, 1, 21, 6, 7, 57);
            p.fill_id(4, 4, 21, 6, 4, 53, gray, gray, false);

            for i in 0..4 {
               p.fill_id(i, i + 1, 21, i, i + 1, 57 - i, light, light, false);
            }

            for z in (23..53).step_by(3) {
               p.put_id(light, 5, 5, z);
            }

            p.put_id(light, 5, 5, 52);

            for i in 0..4 {
               p.fill_id(i, i + 1, 21, i, i + 1, 57 - i, light, light, false);
            }

            p.fill_id(4, 1, 52, 6, 3, 52, gray, gray, false);
            p.fill_id(5, 1, 51, 5, 3, 53, gray, gray, false);
         }

         if ci(p, 51, 21, 58, 58) {
            p.fill_id(51, 0, 21, 57, 0, 57, gray, gray, false);
            water_box(p, sea, 51, 1, 21, 57, 7, 57);
            p.fill_id(51, 4, 21, 53, 4, 53, gray, gray, false);

            for i in 0..4 {
               p.fill_id(57 - i, i + 1, 21, 57 - i, i + 1, 57 - i, light, light, false);
            }

            for z in (23..53).step_by(3) {
               p.put_id(light, 52, 5, z);
            }

            p.put_id(light, 52, 5, 52);
            p.fill_id(51, 1, 52, 53, 3, 52, gray, gray, false);
            p.fill_id(52, 1, 51, 52, 3, 53, gray, gray, false);
         }

         if ci(p, 0, 51, 57, 57) {
            p.fill_id(7, 0, 51, 50, 0, 57, gray, gray, false);
            water_box(p, sea, 7, 1, 51, 50, 10, 57);

            for i in 0..4 {
               p.fill_id(i + 1, i + 1, 57 - i, 56 - i, i + 1, 57 - i, light, light, false);
            }
         }
      

}

fn generateMiddleWall(p: &mut Put, sea: i32) {
    let (gray, light, black, lamp) = (p.s("prismarine"), p.s("prismarine_bricks"), p.s("dark_prismarine"), p.s("sea_lantern"));

         if ci(p, 7, 21, 13, 50) {
            p.fill_id(7, 0, 21, 13, 0, 50, gray, gray, false);
            water_box(p, sea, 7, 1, 21, 13, 10, 50);
            p.fill_id(11, 8, 21, 13, 8, 53, gray, gray, false);

            for i in 0..4 {
               p.fill_id(i + 7, i + 5, 21, i + 7, i + 5, 54, light, light, false);
            }

            for z in (21..=45).step_by(3) {
               p.put_id(light, 12, 9, z);
            }
         }

         if ci(p, 44, 21, 50, 54) {
            p.fill_id(44, 0, 21, 50, 0, 50, gray, gray, false);
            water_box(p, sea, 44, 1, 21, 50, 10, 50);
            p.fill_id(44, 8, 21, 46, 8, 53, gray, gray, false);

            for i in 0..4 {
               p.fill_id(50 - i, i + 5, 21, 50 - i, i + 5, 54, light, light, false);
            }

            for z in (21..=45).step_by(3) {
               p.put_id(light, 45, 9, z);
            }
         }

         if ci(p, 8, 44, 49, 54) {
            p.fill_id(14, 0, 44, 43, 0, 50, gray, gray, false);
            water_box(p, sea, 14, 1, 44, 43, 10, 50);

            for x in (12..=45).step_by(3) {
               p.put_id(light, x, 9, 45);
               p.put_id(light, x, 9, 52);
               if x == 12 || x == 18 || x == 24 || x == 33 || x == 39 || x == 45 {
                  p.put_id(light, x, 9, 47);
                  p.put_id(light, x, 9, 50);
                  p.put_id(light, x, 10, 45);
                  p.put_id(light, x, 10, 46);
                  p.put_id(light, x, 10, 51);
                  p.put_id(light, x, 10, 52);
                  p.put_id(light, x, 11, 47);
                  p.put_id(light, x, 11, 50);
                  p.put_id(light, x, 12, 48);
                  p.put_id(light, x, 12, 49);
               }
            }

            for i in 0..3 {
               p.fill_id(8 + i, 5 + i, 54, 49 - i, 5 + i, 54, gray, gray, false);
            }

            p.fill_id(11, 8, 54, 46, 8, 54, light, light, false);
            p.fill_id(14, 8, 44, 43, 8, 53, gray, gray, false);
         }
      

}

fn generateUpperWall(p: &mut Put, sea: i32) {
    let (gray, light, black, lamp) = (p.s("prismarine"), p.s("prismarine_bricks"), p.s("dark_prismarine"), p.s("sea_lantern"));

         if ci(p, 14, 21, 20, 43) {
            p.fill_id(14, 0, 21, 20, 0, 43, gray, gray, false);
            water_box(p, sea, 14, 1, 22, 20, 14, 43);
            p.fill_id(18, 12, 22, 20, 12, 39, gray, gray, false);
            p.fill_id(18, 12, 21, 20, 12, 21, light, light, false);

            for i in 0..4 {
               p.fill_id(i + 14, i + 9, 21, i + 14, i + 9, 43 - i, light, light, false);
            }

            for z in (23..=39).step_by(3) {
               p.put_id(light, 19, 13, z);
            }
         }

         if ci(p, 37, 21, 43, 43) {
            p.fill_id(37, 0, 21, 43, 0, 43, gray, gray, false);
            water_box(p, sea, 37, 1, 22, 43, 14, 43);
            p.fill_id(37, 12, 22, 39, 12, 39, gray, gray, false);
            p.fill_id(37, 12, 21, 39, 12, 21, light, light, false);

            for i in 0..4 {
               p.fill_id(43 - i, i + 9, 21, 43 - i, i + 9, 43 - i, light, light, false);
            }

            for z in (23..=39).step_by(3) {
               p.put_id(light, 38, 13, z);
            }
         }

         if ci(p, 15, 37, 42, 43) {
            p.fill_id(21, 0, 37, 36, 0, 43, gray, gray, false);
            water_box(p, sea, 21, 1, 37, 36, 14, 43);
            p.fill_id(21, 12, 37, 36, 12, 39, gray, gray, false);

            for i in 0..4 {
               p.fill_id(15 + i, i + 9, 43 - i, 42 - i, i + 9, 43 - i, light, light, false);
            }

            for x in (21..=36).step_by(3) {
               p.put_id(light, x, 13, 38);
            }
         }
      
}

