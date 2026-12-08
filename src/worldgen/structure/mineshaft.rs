//! 廃坑（Java の MineshaftStructure・MineshaftPieces と同じ計算）。
//! 部品は 部屋（始まり）・通路・交差点・階段。通路の宝箱はトロッコ（エンティティ。宝の表つき）。

use super::*;
use std::sync::atomic::{AtomicI64, Ordering};

/// 状態の文字列（起動時に拾って登録する目印）
const fn st(s: &'static str) -> &'static str {
    s
}

const CAVE_AIR: &str = st("cave_air");
const COBWEB: &str = st("cobweb");

/// 木の種類（normal: オーク・mesa: ダークオーク）
struct Wood {
    planks: &'static str,
    log: &'static str,
    fence: &'static str,
    fence_w: &'static str,
    fence_e: &'static str,
    keep: &'static [&'static str],
}

const OAK: Wood = Wood {
    planks: st("oak_planks"),
    log: st("oak_log[axis=y]"),
    fence: st("oak_fence[east=false,north=false,south=false,west=false]"),
    fence_w: st("oak_fence[east=false,north=false,south=false,west=true]"),
    fence_e: st("oak_fence[east=true,north=false,south=false,west=false]"),
    keep: &["minecraft:oak_planks", "minecraft:oak_log", "minecraft:oak_fence", "minecraft:iron_chain"],
};
const DARK: Wood = Wood {
    planks: st("dark_oak_planks"),
    log: st("dark_oak_log[axis=y]"),
    fence: st("dark_oak_fence[east=false,north=false,south=false,west=false]"),
    fence_w: st("dark_oak_fence[east=false,north=false,south=false,west=true]"),
    fence_e: st("dark_oak_fence[east=true,north=false,south=false,west=false]"),
    keep: &["minecraft:dark_oak_planks", "minecraft:dark_oak_log", "minecraft:dark_oak_fence", "minecraft:iron_chain"],
};
const CHAIN: &str = st("iron_chain[axis=y]");
const RAIL_NS: &str = st("rail[shape=north_south]");
const RAIL_EW: &str = st("rail[shape=east_west]");
const TORCH_S: &str = st("wall_torch[facing=south]");
const TORCH_N: &str = st("wall_torch[facing=north]");

enum K {
    Room { entrances: Vec<BB> },
    /// placed_spider: 蜘蛛のスポナーを置いたチャンク（x0・z0 を詰めた値。0 はまだ）
    Corridor { rails: bool, spider: bool, sections: i32, placed_spider: AtomicI64 },
    Crossing { dir: Dir, two: bool },
    Stairs,
}

pub struct MPiece {
    core: Core,
    mesa: bool,
    k: K,
    /// mineshaft_blocking のバイオーム（深いダーク）
    blocking: Arc<Vec<bool>>,
}

struct Gen {
    pieces: Vec<MPiece>,
    start_x0: i32,
    start_z0: i32,
    mesa: bool,
    blocking: Arc<Vec<bool>>,
}

impl Gen {
    fn collides(&self, b: &BB) -> bool {
        self.pieces.iter().any(|p| p.core.bb.intersects(b))
    }

    fn piece(&self, bb: BB, orient: Option<Dir>, depth: i32, k: K) -> MPiece {
        MPiece { core: Core::new(bb, orient, depth), mesa: self.mesa, k, blocking: self.blocking.clone() }
    }

    /// createRandomShaftPiece
    fn random_piece(&self, r: &mut Legacy, fx: i32, fy: i32, fz: i32, d: Dir, depth: i32) -> Option<MPiece> {
        let sel = r.next_int(100);
        if sel >= 80 {
            let y1 = if r.next_int(4) == 0 { 6 } else { 2 };
            let mut b = match d {
                Dir::N => BB::new(-1, 0, -4, 3, y1, 0),
                Dir::S => BB::new(-1, 0, 0, 3, y1, 4),
                Dir::W => BB::new(-4, 0, -1, 0, y1, 3),
                Dir::E => BB::new(0, 0, -1, 4, y1, 3),
            };
            b.mv(fx, fy, fz);
            if self.collides(&b) {
                return None;
            }
            Some(self.piece(b, None, depth, K::Crossing { dir: d, two: b.y_span() > 3 }))
        } else if sel >= 70 {
            let mut b = match d {
                Dir::N => BB::new(0, -5, -8, 2, 2, 0),
                Dir::S => BB::new(0, -5, 0, 2, 2, 8),
                Dir::W => BB::new(-8, -5, 0, 0, 2, 2),
                Dir::E => BB::new(0, -5, 0, 8, 2, 2),
            };
            b.mv(fx, fy, fz);
            if self.collides(&b) {
                return None;
            }
            Some(self.piece(b, Some(d), depth, K::Stairs))
        } else {
            let mut len = r.next_int(3) + 2;
            while len > 0 {
                let bl = len * 5;
                let mut b = match d {
                    Dir::N => BB::new(0, 0, -(bl - 1), 2, 2, 0),
                    Dir::S => BB::new(0, 0, 0, 2, 2, bl - 1),
                    Dir::W => BB::new(-(bl - 1), 0, 0, 0, 2, 2),
                    Dir::E => BB::new(0, 0, 0, bl - 1, 2, 2),
                };
                b.mv(fx, fy, fz);
                if !self.collides(&b) {
                    let rails = r.next_int(3) == 0;
                    let spider = !rails && r.next_int(23) == 0;
                    let sections = if d.axis_z() { b.z_span() / 5 } else { b.x_span() / 5 };
                    return Some(self.piece(b, Some(d), depth, K::Corridor { rails, spider, sections, placed_spider: AtomicI64::new(0) }));
                }
                len -= 1;
            }
            None
        }
    }

    /// generateAndAddPiece。足した部品の番号
    fn add(&mut self, r: &mut Legacy, fx: i32, fy: i32, fz: i32, d: Dir, depth: i32) -> Option<usize> {
        if depth > 8 {
            return None;
        }
        if (fx - self.start_x0).abs() > 80 || (fz - self.start_z0).abs() > 80 {
            return None;
        }
        let p = self.random_piece(r, fx, fy, fz, d, depth + 1)?;
        self.pieces.push(p);
        let i = self.pieces.len() - 1;
        self.children(i, r);
        Some(i)
    }

    fn children(&mut self, i: usize, r: &mut Legacy) {
        let bb = self.pieces[i].core.bb;
        let depth = self.pieces[i].core.depth;
        let orient = self.pieces[i].core.orient;
        match &self.pieces[i].k {
            K::Room { .. } => self.room_children(i, r),
            K::Corridor { .. } => {
                let end = r.next_int(4);
                let o = orient.unwrap_or(Dir::N);
                let y = |r: &mut Legacy| bb.y0 - 1 + r.next_int(3);
                match o {
                    Dir::N => {
                        if end <= 1 {
                            let yy = y(r);
                            self.add(r, bb.x0, yy, bb.z0 - 1, o, depth);
                        } else if end == 2 {
                            let yy = y(r);
                            self.add(r, bb.x0 - 1, yy, bb.z0, Dir::W, depth);
                        } else {
                            let yy = y(r);
                            self.add(r, bb.x1 + 1, yy, bb.z0, Dir::E, depth);
                        }
                    }
                    Dir::S => {
                        if end <= 1 {
                            let yy = y(r);
                            self.add(r, bb.x0, yy, bb.z1 + 1, o, depth);
                        } else if end == 2 {
                            let yy = y(r);
                            self.add(r, bb.x0 - 1, yy, bb.z1 - 3, Dir::W, depth);
                        } else {
                            let yy = y(r);
                            self.add(r, bb.x1 + 1, yy, bb.z1 - 3, Dir::E, depth);
                        }
                    }
                    Dir::W => {
                        if end <= 1 {
                            let yy = y(r);
                            self.add(r, bb.x0 - 1, yy, bb.z0, o, depth);
                        } else if end == 2 {
                            let yy = y(r);
                            self.add(r, bb.x0, yy, bb.z0 - 1, Dir::N, depth);
                        } else {
                            let yy = y(r);
                            self.add(r, bb.x0, yy, bb.z1 + 1, Dir::S, depth);
                        }
                    }
                    Dir::E => {
                        if end <= 1 {
                            let yy = y(r);
                            self.add(r, bb.x1 + 1, yy, bb.z0, o, depth);
                        } else if end == 2 {
                            let yy = y(r);
                            self.add(r, bb.x1 - 3, yy, bb.z0 - 1, Dir::N, depth);
                        } else {
                            let yy = y(r);
                            self.add(r, bb.x1 - 3, yy, bb.z1 + 1, Dir::S, depth);
                        }
                    }
                }
                if depth < 8 {
                    if !o.axis_z() {
                        let mut x = bb.x0 + 3;
                        while x + 3 <= bb.x1 {
                            let sel = r.next_int(5);
                            if sel == 0 {
                                self.add(r, x, bb.y0, bb.z0 - 1, Dir::N, depth + 1);
                            } else if sel == 1 {
                                self.add(r, x, bb.y0, bb.z1 + 1, Dir::S, depth + 1);
                            }
                            x += 5;
                        }
                    } else {
                        let mut z = bb.z0 + 3;
                        while z + 3 <= bb.z1 {
                            let sel = r.next_int(5);
                            if sel == 0 {
                                self.add(r, bb.x0 - 1, bb.y0, z, Dir::W, depth + 1);
                            } else if sel == 1 {
                                self.add(r, bb.x1 + 1, bb.y0, z, Dir::E, depth + 1);
                            }
                            z += 5;
                        }
                    }
                }
            }
            K::Crossing { dir, two } => {
                let (dir, two) = (*dir, *two);
                match dir {
                    Dir::N => {
                        self.add(r, bb.x0 + 1, bb.y0, bb.z0 - 1, Dir::N, depth);
                        self.add(r, bb.x0 - 1, bb.y0, bb.z0 + 1, Dir::W, depth);
                        self.add(r, bb.x1 + 1, bb.y0, bb.z0 + 1, Dir::E, depth);
                    }
                    Dir::S => {
                        self.add(r, bb.x0 + 1, bb.y0, bb.z1 + 1, Dir::S, depth);
                        self.add(r, bb.x0 - 1, bb.y0, bb.z0 + 1, Dir::W, depth);
                        self.add(r, bb.x1 + 1, bb.y0, bb.z0 + 1, Dir::E, depth);
                    }
                    Dir::W => {
                        self.add(r, bb.x0 + 1, bb.y0, bb.z0 - 1, Dir::N, depth);
                        self.add(r, bb.x0 + 1, bb.y0, bb.z1 + 1, Dir::S, depth);
                        self.add(r, bb.x0 - 1, bb.y0, bb.z0 + 1, Dir::W, depth);
                    }
                    Dir::E => {
                        self.add(r, bb.x0 + 1, bb.y0, bb.z0 - 1, Dir::N, depth);
                        self.add(r, bb.x0 + 1, bb.y0, bb.z1 + 1, Dir::S, depth);
                        self.add(r, bb.x1 + 1, bb.y0, bb.z0 + 1, Dir::E, depth);
                    }
                }
                if two {
                    if r.next_bool() {
                        self.add(r, bb.x0 + 1, bb.y0 + 3 + 1, bb.z0 - 1, Dir::N, depth);
                    }
                    if r.next_bool() {
                        self.add(r, bb.x0 - 1, bb.y0 + 3 + 1, bb.z0 + 1, Dir::W, depth);
                    }
                    if r.next_bool() {
                        self.add(r, bb.x1 + 1, bb.y0 + 3 + 1, bb.z0 + 1, Dir::E, depth);
                    }
                    if r.next_bool() {
                        self.add(r, bb.x0 + 1, bb.y0 + 3 + 1, bb.z1 + 1, Dir::S, depth);
                    }
                }
            }
            K::Stairs => match orient.unwrap_or(Dir::N) {
                Dir::N => {
                    self.add(r, bb.x0, bb.y0, bb.z0 - 1, Dir::N, depth);
                }
                Dir::S => {
                    self.add(r, bb.x0, bb.y0, bb.z1 + 1, Dir::S, depth);
                }
                Dir::W => {
                    self.add(r, bb.x0 - 1, bb.y0, bb.z0, Dir::W, depth);
                }
                Dir::E => {
                    self.add(r, bb.x1 + 1, bb.y0, bb.z0, Dir::E, depth);
                }
            },
        }
    }

    /// MineShaftRoom.addChildren
    fn room_children(&mut self, i: usize, r: &mut Legacy) {
        let bb = self.pieces[i].core.bb;
        let depth = self.pieces[i].core.depth;
        let hs = (bb.y_span() - 3 - 1).max(1);
        let mut ents = vec![];
        // 北・南（x にそって）、西・東（z にそって）
        for side in 0..4 {
            let span = if side < 2 { bb.x_span() } else { bb.z_span() };
            let mut pos = 0;
            while pos < span {
                pos += r.next_int(span);
                if pos + 3 > span {
                    break;
                }
                let y = bb.y0 + r.next_int(hs) + 1;
                let child = match side {
                    0 => self.add(r, bb.x0 + pos, y, bb.z0 - 1, Dir::N, depth),
                    1 => self.add(r, bb.x0 + pos, y, bb.z1 + 1, Dir::S, depth),
                    2 => self.add(r, bb.x0 - 1, y, bb.z0 + pos, Dir::W, depth),
                    _ => self.add(r, bb.x1 + 1, y, bb.z0 + pos, Dir::E, depth),
                };
                if let Some(c) = child {
                    let cb = self.pieces[c].core.bb;
                    ents.push(match side {
                        0 => BB::new(cb.x0, cb.y0, bb.z0, cb.x1, cb.y1, bb.z0 + 1),
                        1 => BB::new(cb.x0, cb.y0, bb.z1 - 1, cb.x1, cb.y1, bb.z1),
                        2 => BB::new(bb.x0, cb.y0, cb.z0, bb.x0 + 1, cb.y1, cb.z1),
                        _ => BB::new(bb.x1 - 1, cb.y0, cb.z0, bb.x1, cb.y1, cb.z1),
                    });
                }
                pos += 4;
            }
        }
        if let K::Room { entrances } = &mut self.pieces[i].k {
            entrances.extend(ents);
        }
    }
}

/// MineshaftStructure.findGenerationPoint。部品と、バイオームを見る位置
pub fn generate(seed: i64, cx: i32, cz: i32, mesa: bool, sea_level: i32, min_y: i32, dim: &Dimension, blocking: Arc<Vec<bool>>) -> (Vec<Box<dyn Piece>>, [i32; 3]) {
    let mut r = large_feature_rand(seed, cx, cz);
    r.next_double();
    let (west, north) = (cx * 16 + 2, cz * 16 + 2);
    let x1 = west + 7 + r.next_int(6);
    let y1 = 54 + r.next_int(6);
    let z1 = north + 7 + r.next_int(6);
    let room = MPiece { core: Core::new(BB::new(west, 50, north, x1, y1, z1), None, 0), mesa, k: K::Room { entrances: vec![] }, blocking: blocking.clone() };
    let mut g = Gen { start_x0: west, start_z0: north, pieces: vec![room], mesa, blocking };
    g.children(0, &mut r);
    let bb = g.pieces.iter().skip(1).fold(g.pieces[0].core.bb, |a, p| a.encapsulate(&p.core.bb));
    let dy = if mesa {
        let c = bb.center();
        let surface = dim.base_height(c[0], c[2]);
        let target = if surface <= sea_level { sea_level } else { r.next_int(surface - sea_level + 1) + sea_level };
        target - c[1]
    } else {
        // moveBelowSeaLevel(海面, 下, 乱数, 10)
        let max_y = sea_level - 10;
        let mut y1 = bb.y_span() + min_y + 1;
        if y1 < max_y {
            y1 += r.next_int(max_y - y1);
        }
        y1 - bb.y1
    };
    for p in g.pieces.iter_mut() {
        p.core.bb.mv(0, dy, 0);
        if let K::Room { entrances } = &mut p.k {
            for e in entrances.iter_mut() {
                e.mv(0, dy, 0);
            }
        }
    }
    let stub = [cx * 16 + 8, 50 + dy, cz * 16];
    (g.pieces.into_iter().map(|p| Box::new(p) as Box<dyn Piece>).collect(), stub)
}

fn replaceable_by_structures(p: &Put, b: u16) -> bool {
    p.lv.is_air(b) || p.lv.is_liquid(b) || matches!(p.lv.reg().name(b), "minecraft:glow_lichen" | "minecraft:seagrass" | "minecraft:tall_seagrass")
}

impl MPiece {
    fn wood(&self) -> &'static Wood {
        if self.mesa { &DARK } else { &OAK }
    }

    /// isInInvalidLocation（深いダークの中・まわりに液体）
    fn invalid(&self, p: &Put) -> bool {
        let (bb, ch) = (self.core.bb, p.chunk);
        let x0 = (bb.x0 - 1).max(ch.x0);
        let y0 = (bb.y0 - 1).max(ch.y0);
        let z0 = (bb.z0 - 1).max(ch.z0);
        let x1 = (bb.x1 + 1).min(ch.x1);
        let y1 = (bb.y1 + 1).min(ch.y1);
        let z1 = (bb.z1 + 1).min(ch.z1);
        let b = p.lv.biome((x0 + x1) / 2, (y0 + y1) / 2, (z0 + z1) / 2);
        if self.blocking.get(b as usize).copied().unwrap_or(false) {
            return true;
        }
        let liq = |x: i32, y: i32, z: i32| p.lv.is_liquid(p.lv.get(x, y, z));
        for x in x0..=x1 {
            for z in z0..=z1 {
                if liq(x, y0, z) || liq(x, y1, z) {
                    return true;
                }
            }
        }
        for x in x0..=x1 {
            for y in y0..=y1 {
                if liq(x, y, z0) || liq(x, y, z1) {
                    return true;
                }
            }
        }
        for z in z0..=z1 {
            for y in y0..=y1 {
                if liq(x0, y, z) || liq(x1, y, z) {
                    return true;
                }
            }
        }
        false
    }

    /// setPlanksBlock（中にあって、下が支えられないときだけ板）
    fn set_planks(&self, p: &mut Put, x: i32, y: i32, z: i32) {
        if p.interior(x, y, z) {
            let [a, yy, c] = self.core.world(x, y, z);
            let cur = p.lv.get(a, yy, c);
            if !p.lv.is_sturdy(cur) {
                let b = p.raw(self.wood().planks);
                p.lv.set(a, yy, c, b);
            }
        }
    }

    /// isSupportingBox
    fn supporting(&self, p: &Put, x0: i32, x1: i32, y1: i32, z: i32) -> bool {
        (x0..=x1).all(|x| !p.is_air_at(x, y1 + 1, z))
    }

    /// placeSupport（柵 2 本と板の梁。たまにたいまつ）
    #[allow(clippy::too_many_arguments)]
    fn support(&self, p: &mut Put, x0: i32, y0: i32, z: i32, y1: i32, x1: i32, r: &mut Wg) {
        if !self.supporting(p, x0, x1, y1, z) {
            return;
        }
        let w = self.wood();
        p.fill(x0, y0, z, x0, y1 - 1, z, w.fence_w, CAVE_AIR, false);
        p.fill(x1, y0, z, x1, y1 - 1, z, w.fence_e, CAVE_AIR, false);
        if r.next_int_bound(4) == 0 {
            p.fill(x0, y1, z, x0, y1, z, w.planks, CAVE_AIR, false);
            p.fill(x1, y1, z, x1, y1, z, w.planks, CAVE_AIR, false);
        } else {
            p.fill(x0, y1, z, x1, y1, z, w.planks, CAVE_AIR, false);
            p.maybe(r, 0.05, x0 + 1, y1, z - 1, TORCH_S);
            p.maybe(r, 0.05, x0 + 1, y1, z + 1, TORCH_N);
        }
    }

    /// maybePlaceCobWeb
    fn cobweb(&self, p: &mut Put, r: &mut Wg, prob: f32, x: i32, y: i32, z: i32) {
        if p.interior(x, y, z) && r.next_float() < prob && self.sturdy_neighbours(p, x, y, z, 2) {
            p.put(COBWEB, x, y, z);
        }
    }

    fn sturdy_neighbours(&self, p: &Put, x: i32, y: i32, z: i32, count: i32) -> bool {
        let [a, b, c] = self.core.world(x, y, z);
        let mut n = 0;
        for (dx, dy, dz) in [(0, -1, 0), (0, 1, 0), (0, 0, -1), (0, 0, 1), (-1, 0, 0), (1, 0, 0)] {
            let (q0, q1, q2) = (a + dx, b + dy, c + dz);
            if p.chunk.inside(q0, q1, q2) && p.lv.is_sturdy(p.lv.get(q0, q1, q2)) {
                n += 1;
                if n >= count {
                    return true;
                }
            }
        }
        false
    }

    /// 通路の createChest（レールと、宝箱つきトロッコ）
    fn minecart_chest(&self, p: &mut Put, r: &mut Wg, x: i32, y: i32, z: i32) {
        let [a, b, c] = self.core.world(x, y, z);
        if p.chunk.inside(a, b, c) && p.lv.is_air(p.lv.get(a, b, c)) && !p.lv.is_air(p.lv.get(a, b - 1, c)) {
            let s = if r.next_bool() { RAIL_NS } else { RAIL_EW };
            p.put(s, x, y, z);
            let seed = r.next_long();
            p.lv.add_entity(Ent { id: "minecraft:chest_minecart", pos: [a as f32 + 0.5, b as f32 + 0.5, c as f32 + 0.5], yaw: 0.0, loot: Some(("loot_tables/chests/abandoned_mineshaft.json", seed)), extra: None });
        }
    }

    /// placeDoubleLowerOrUpperSupport
    fn double_support(&self, p: &mut Put, x: i32, y: i32, z: i32) {
        let planks_name = self.wood().keep[0];
        for xx in [x, x + 2] {
            if p.lv.reg().name(p.get(xx, y, z)) == planks_name {
                self.pillar_or_chain(p, xx, y, z);
            }
        }
    }

    /// fillPillarDownOrChainUp（下の支えまで丸太、無ければ上から柵と鎖で吊る）
    fn pillar_or_chain(&self, p: &mut Put, x: i32, y: i32, z: i32) {
        let [a, wy, c] = self.core.world(x, y, z);
        if !p.chunk.inside(a, wy, c) {
            return;
        }
        let (min_y, max_y) = (p.chunk.y0 - 1, p.chunk.y1);
        let w = self.wood();
        let mut dist = 1;
        let (mut below, mut above) = (true, true);
        while below || above {
            if below {
                let y = wy - dist;
                let b = p.lv.get(a, y, c);
                let empty = replaceable_by_structures(p, b) && p.lv.reg().name(b) != "minecraft:lava";
                if !empty && p.lv.is_sturdy(b) {
                    let log = p.raw(w.log);
                    for yy in (wy - dist + 1)..wy {
                        p.lv.set(a, yy, c, log);
                    }
                    return;
                }
                below = dist <= 20 && empty && y > min_y + 1;
            }
            if above {
                let y = wy + dist;
                let b = p.lv.get(a, y, c);
                let empty = replaceable_by_structures(p, b);
                if !empty && p.lv.is_sturdy(b) && !p.lv.is_falling(b) {
                    let (fence, chain) = (p.raw(w.fence), p.raw(CHAIN));
                    p.lv.set(a, wy + 1, c, fence);
                    for yy in (wy + 2)..(wy + dist) {
                        p.lv.set(a, yy, c, chain);
                    }
                    return;
                }
                above = dist <= 50 && empty && y < max_y;
            }
            dist += 1;
        }
    }

    fn corridor(&self, p: &mut Put, r: &mut Wg, rails: bool, spider: bool, sections: i32, placed: &AtomicI64) {
        let len = sections * 5 - 1;
        let w = self.wood();
        p.fill(0, 0, 0, 2, 1, len, CAVE_AIR, CAVE_AIR, false);
        p.fill_maybe(r, 0.8, 0, 2, 0, 2, 2, len, CAVE_AIR, CAVE_AIR, false, false);
        if spider {
            p.fill_maybe(r, 0.6, 0, 0, 0, 2, 1, len, COBWEB, CAVE_AIR, false, true);
        }
        // この作りで 1 個置いたら、残りの区間では置かない（Java の hasPlacedSpider）
        let mut placed_now = false;
        for section in 0..sections {
            let z = 2 + section * 5;
            self.support(p, 0, 0, z, 2, 2, r);
            self.cobweb(p, r, 0.1, 0, 2, z - 1);
            self.cobweb(p, r, 0.1, 2, 2, z - 1);
            self.cobweb(p, r, 0.1, 0, 2, z + 1);
            self.cobweb(p, r, 0.1, 2, 2, z + 1);
            self.cobweb(p, r, 0.05, 0, 2, z - 2);
            self.cobweb(p, r, 0.05, 2, 2, z - 2);
            self.cobweb(p, r, 0.05, 0, 2, z + 2);
            self.cobweb(p, r, 0.05, 2, 2, z + 2);
            if r.next_int_bound(100) == 0 {
                self.minecart_chest(p, r, 2, 0, z - 1);
            }
            if r.next_int_bound(100) == 0 {
                self.minecart_chest(p, r, 0, 0, z + 1);
            }
            // hasPlacedSpider。karo は同じチャンクを作り直すことがある（まわりの地物のため等）ので、
            // 置いたのがこのチャンクなら、作り直しでも置く（Java は 1 回しか作らない）
            let me = ((p.chunk.x0 as i64) << 32 | (p.chunk.z0 as i64 & 0xffff_ffff)) | 1 << 62;
            // 始まりの写しは捨てて作り直すことがある（4096 個まで）ので、置いたチャンクは部品の箱の角で全体の表に覚える
            let was = placed.load(Ordering::Relaxed);
            let key = [self.core.bb.x0, self.core.bb.y0, self.core.bb.z0];
            let was = if was != 0 { was } else { SPIDER_PLACED.lock().unwrap().get(&key).copied().unwrap_or(0) };
            if spider && !placed_now && (was == 0 || was == me) {
                let nz = z - 1 + r.next_int_bound(3);
                let [a, b, c] = self.core.world(1, 0, nz);
                if p.chunk.inside(a, b, c) && p.interior(1, 0, nz) {
                    placed.store(me, Ordering::Relaxed);
                    placed_now = true;
                    SPIDER_PLACED.lock().unwrap().insert(key, me);
                    p.spawner(1, 0, nz, "minecraft:cave_spider");
                }
            }
        }
        for x in 0..=2 {
            for z in 0..=len {
                self.set_planks(p, x, -1, z);
            }
        }
        self.double_support(p, 0, -1, 2);
        if sections > 1 {
            self.double_support(p, 0, -1, len - 2);
        }
        if rails {
            for z in 0..=len {
                let floor = p.get(1, -1, z);
                if !p.lv.is_air(floor) && p.lv.is_solid(floor) {
                    let prob = if p.interior(1, 0, z) { 0.7 } else { 0.9 };
                    p.maybe(r, prob, 1, 0, z, RAIL_NS);
                }
            }
        }
        let _ = w;
    }

    fn crossing(&self, p: &mut Put, two: bool) {
        let b = self.core.bb;
        if two {
            p.fill(b.x0 + 1, b.y0, b.z0, b.x1 - 1, b.y0 + 3 - 1, b.z1, CAVE_AIR, CAVE_AIR, false);
            p.fill(b.x0, b.y0, b.z0 + 1, b.x1, b.y0 + 3 - 1, b.z1 - 1, CAVE_AIR, CAVE_AIR, false);
            p.fill(b.x0 + 1, b.y1 - 2, b.z0, b.x1 - 1, b.y1, b.z1, CAVE_AIR, CAVE_AIR, false);
            p.fill(b.x0, b.y1 - 2, b.z0 + 1, b.x1, b.y1, b.z1 - 1, CAVE_AIR, CAVE_AIR, false);
            p.fill(b.x0 + 1, b.y0 + 3, b.z0 + 1, b.x1 - 1, b.y0 + 3, b.z1 - 1, CAVE_AIR, CAVE_AIR, false);
        } else {
            p.fill(b.x0 + 1, b.y0, b.z0, b.x1 - 1, b.y1, b.z1, CAVE_AIR, CAVE_AIR, false);
            p.fill(b.x0, b.y0, b.z0 + 1, b.x1, b.y1, b.z1 - 1, CAVE_AIR, CAVE_AIR, false);
        }
        let planks = self.wood().planks;
        for (x, z) in [(b.x0 + 1, b.z0 + 1), (b.x0 + 1, b.z1 - 1), (b.x1 - 1, b.z0 + 1), (b.x1 - 1, b.z1 - 1)] {
            if !p.is_air_at(x, b.y1 + 1, z) {
                p.fill(x, b.y0, z, x, b.y1, z, planks, CAVE_AIR, false);
            }
        }
        let y = b.y0 - 1;
        for x in b.x0..=b.x1 {
            for z in b.z0..=b.z1 {
                self.set_planks(p, x, y, z);
            }
        }
    }

    fn room(&self, p: &mut Put, entrances: &[BB]) {
        let b = self.core.bb;
        p.fill(b.x0, b.y0 + 1, b.z0, b.x1, (b.y0 + 3).min(b.y1), b.z1, CAVE_AIR, CAVE_AIR, false);
        for e in entrances {
            p.fill(e.x0, e.y1 - 2, e.z0, e.x1, e.y1, e.z1, CAVE_AIR, CAVE_AIR, false);
        }
        // generateUpperHalfSphere
        let (x0, y0, z0, x1, y1, z1) = (b.x0, b.y0 + 4, b.z0, b.x1, b.y1, b.z1);
        let (dx, dy, dz) = ((x1 - x0 + 1) as f32, (y1 - y0 + 1) as f32, (z1 - z0 + 1) as f32);
        let (cx, cz) = (x0 as f32 + dx / 2.0, z0 as f32 + dz / 2.0);
        let ca = p.s(CAVE_AIR);
        for y in y0..=y1 {
            let ny = (y - y0) as f32 / dy;
            for x in x0..=x1 {
                let nx = (x as f32 - cx) / (dx * 0.5);
                for z in z0..=z1 {
                    let nz = (z as f32 - cz) / (dz * 0.5);
                    if nx * nx + ny * ny + nz * nz <= 1.05 {
                        p.put_id(ca, x, y, z);
                    }
                }
            }
        }
    }

    fn stairs(&self, p: &mut Put) {
        p.fill(0, 5, 0, 2, 7, 1, CAVE_AIR, CAVE_AIR, false);
        p.fill(0, 0, 7, 2, 2, 8, CAVE_AIR, CAVE_AIR, false);
        for i in 0..5 {
            p.fill(0, 5 - i - if i < 4 { 1 } else { 0 }, 2 + i, 2, 7 - i, 2 + i, CAVE_AIR, CAVE_AIR, false);
        }
    }
}

impl Piece for MPiece {
    fn core(&self) -> &Core {
        &self.core
    }
    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }
    fn keep(&self) -> &'static [&'static str] {
        self.wood().keep
    }
    fn place(&self, p: &mut Put, r: &mut Wg, _reference: [i32; 3]) {
        if self.invalid(p) {
            return;
        }
        match &self.k {
            K::Room { entrances } => self.room(p, entrances),
            K::Corridor { rails, spider, sections, placed_spider } => self.corridor(p, r, *rails, *spider, *sections, placed_spider),
            K::Crossing { two, .. } => self.crossing(p, *two),
            K::Stairs => self.stairs(p),
        }
    }
}

/// 蜘蛛のスポナーを置いた通路（部品の箱の角 → 置いたチャンク）。始まりの写しを作り直しても 2 個目を置かない
static SPIDER_PLACED: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<[i32; 3], i64>>> = std::sync::LazyLock::new(Default::default);
