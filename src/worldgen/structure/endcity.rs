//! エンドシティ（Java 26.3 の EndCityStructure・EndCityPieces と同じ計算）。
//! 部品は型（end_city/*）。並べ方は種とチャンクだけで決まる（高さは始まりの 5×5 の 4 隅のいちばん低い所）。

use super::templ::{self, Settings};
use super::*;
use crate::worldgen::template as tp;

/// 状態の文字列（起動時に拾って登録する目印）
const fn st(s: &'static str) -> &'static str {
    s
}

/// 額縁（エリトラ）。統合版の facing_direction: 2 北・3 南・4 西・5 東
const FRAMES: [&str; 4] = [st("frame[facing_direction=3]"), st("frame[facing_direction=4]"), st("frame[facing_direction=2]"), st("frame[facing_direction=5]")];

/// 並べるあいだの部品（genDepth は印に使う）
#[derive(Clone, Copy, Debug)]
struct EP {
    bb: BB,
    depth: i32,
    name: &'static str,
    /// templatePosition
    pos: [i32; 3],
    rot: u8,
    /// true は STRUCTURE_BLOCK だけ無視（空気も置く）、false は STRUCTURE_AND_AIR
    ow: bool,
}

fn key(name: &str) -> &'static str {
    tp::all().get_key_value(&format!("minecraft:end_city/{name}")).map(|(k, _)| k.as_str()).unwrap_or("")
}

/// 置く部品
pub struct EPiece {
    core: Core,
    name: &'static str,
    pos: [i32; 3],
    rot: u8,
    ow: bool,
}

impl EP {
    fn new(name: &str, pos: [i32; 3], rot: u8, ow: bool) -> EP {
        let name = key(name);
        let size = tp::get(name).map(|t| t.size).unwrap_or([1, 1, 1]);
        let bb = templ::bounding_box(size, pos, 0, rot, [0, 0, 0]);
        EP { bb, depth: 0, name, pos, rot, ow }
    }
}

/// addPiece: 親の型の位置から、親の回し方で回した offset だけ動かす（calculateConnectedPosition）
fn add_piece(parent: &EP, offset: [i32; 3], name: &str, rot: u8, ow: bool) -> EP {
    let o = templ::transform(offset, 0, parent.rot, [0, 0, 0]);
    EP::new(name, [parent.pos[0] + o[0], parent.pos[1] + o[1], parent.pos[2] + o[2]], rot, ow)
}

#[derive(Clone, Copy, PartialEq)]
enum G {
    HouseTower,
    Tower,
    TowerBridge,
    FatTower,
}

/// TOWER_BRIDGES・FAT_TOWER_BRIDGES（回し方: 0 なし・1 時計回り 90・2 180・3 反時計回り 90）
const TOWER_BRIDGES: [(u8, [i32; 3]); 4] = [(0, [1, -1, 0]), (1, [6, -1, 1]), (3, [0, -1, 5]), (2, [5, -1, 6])];
const FAT_TOWER_BRIDGES: [(u8, [i32; 3]); 4] = [(0, [4, -1, 0]), (1, [12, -1, 4]), (3, [0, -1, 8]), (2, [8, -1, 12])];

struct Gen {
    ship_created: bool,
}

impl Gen {
    /// recursiveChildren（pieces は呼んだ側の並び。ぶつかりはその中だけで見る）
    fn recursive(&mut self, g: G, depth: i32, parent: &EP, offset: Option<[i32; 3]>, pieces: &mut Vec<EP>, r: &mut Legacy) -> bool {
        if depth > 8 {
            return false;
        }
        let mut child = vec![];
        if self.generate(g, depth, parent, offset, &mut child, r) {
            let mut collision = false;
            let tag = r.next_i32();
            for c in child.iter_mut() {
                c.depth = tag;
                if let Some(cp) = pieces.iter().find(|p| p.bb.intersects(&c.bb)) {
                    if cp.depth != parent.depth {
                        collision = true;
                        break;
                    }
                }
            }
            if !collision {
                pieces.extend(child);
                return true;
            }
        }
        false
    }

    fn generate(&mut self, g: G, depth: i32, parent: &EP, offset: Option<[i32; 3]>, pieces: &mut Vec<EP>, r: &mut Legacy) -> bool {
        let rot = parent.rot;
        let push = |pieces: &mut Vec<EP>, p: EP| -> usize {
            pieces.push(p);
            pieces.len() - 1
        };
        match g {
            G::HouseTower => {
                if depth > 8 {
                    return false;
                }
                let mut last = push(pieces, add_piece(parent, offset.unwrap_or([0, 0, 0]), "base_floor", rot, true));
                match r.next_int(3) {
                    0 => {
                        push(pieces, add_piece(&pieces[last].clone(), [-1, 4, -1], "base_roof", rot, true));
                    }
                    1 => {
                        last = push(pieces, add_piece(&pieces[last].clone(), [-1, 0, -1], "second_floor_2", rot, false));
                        last = push(pieces, add_piece(&pieces[last].clone(), [-1, 8, -1], "second_roof", rot, false));
                        let lp = pieces[last];
                        self.recursive(G::Tower, depth + 1, &lp, None, pieces, r);
                    }
                    _ => {
                        last = push(pieces, add_piece(&pieces[last].clone(), [-1, 0, -1], "second_floor_2", rot, false));
                        last = push(pieces, add_piece(&pieces[last].clone(), [-1, 4, -1], "third_floor_2", rot, false));
                        last = push(pieces, add_piece(&pieces[last].clone(), [-1, 8, -1], "third_roof", rot, true));
                        let lp = pieces[last];
                        self.recursive(G::Tower, depth + 1, &lp, None, pieces, r);
                    }
                }
                true
            }
            G::Tower => {
                let ox = 3 + r.next_int(2);
                let oz = 3 + r.next_int(2);
                let mut last = add_piece(parent, [ox, -3, oz], "tower_base", rot, true);
                pieces.push(last);
                last = add_piece(&last, [0, 7, 0], "tower_piece", rot, true);
                pieces.push(last);
                let mut bridge = if r.next_int(3) == 0 { Some(last) } else { None };
                let height = 1 + r.next_int(3);
                for i in 0..height {
                    last = add_piece(&last, [0, 4, 0], "tower_piece", rot, true);
                    pieces.push(last);
                    if i < height - 1 && r.next_bool() {
                        bridge = Some(last);
                    }
                }
                if let Some(bp) = bridge {
                    for (br, off) in TOWER_BRIDGES {
                        if r.next_bool() {
                            let bs = add_piece(&bp, off, "bridge_end", (rot + br) & 3, true);
                            pieces.push(bs);
                            self.recursive(G::TowerBridge, depth + 1, &bs, None, pieces, r);
                        }
                    }
                    pieces.push(add_piece(&last, [-1, 4, -1], "tower_top", rot, true));
                } else {
                    if depth != 7 {
                        return self.recursive(G::FatTower, depth + 1, &last, None, pieces, r);
                    }
                    pieces.push(add_piece(&last, [-1, 4, -1], "tower_top", rot, true));
                }
                true
            }
            G::TowerBridge => {
                let len = r.next_int(4) + 1;
                let mut last = push(pieces, add_piece(parent, [0, 0, -4], "bridge_piece", rot, true));
                pieces[last].depth = -1;
                let mut next_y = 0;
                for _ in 0..len {
                    let lp = pieces[last];
                    if r.next_bool() {
                        last = push(pieces, add_piece(&lp, [0, next_y, -4], "bridge_piece", rot, true));
                        next_y = 0;
                    } else {
                        if r.next_bool() {
                            last = push(pieces, add_piece(&lp, [0, next_y, -4], "bridge_steep_stairs", rot, true));
                        } else {
                            last = push(pieces, add_piece(&lp, [0, next_y, -8], "bridge_gentle_stairs", rot, true));
                        }
                        next_y = 4;
                    }
                }
                let lp = pieces[last];
                if !self.ship_created && r.next_int(10 - depth) == 0 {
                    let sx = -8 + r.next_int(8);
                    let sz = -70 + r.next_int(10);
                    push(pieces, add_piece(&lp, [sx, next_y, sz], "ship", rot, true));
                    self.ship_created = true;
                } else if !self.recursive(G::HouseTower, depth + 1, &lp, Some([-3, next_y + 1, -11]), pieces, r) {
                    return false;
                }
                let e = push(pieces, add_piece(&lp, [4, next_y, 0], "bridge_end", (rot + 2) & 3, true));
                pieces[e].depth = -1;
                true
            }
            G::FatTower => {
                let mut last = add_piece(parent, [-3, 4, -3], "fat_tower_base", rot, true);
                pieces.push(last);
                last = add_piece(&last, [0, 4, 0], "fat_tower_middle", rot, true);
                pieces.push(last);
                let mut i = 0;
                while i < 2 && r.next_int(3) != 0 {
                    last = add_piece(&last, [0, 8, 0], "fat_tower_middle", rot, true);
                    pieces.push(last);
                    for (br, off) in FAT_TOWER_BRIDGES {
                        if r.next_bool() {
                            let bs = add_piece(&last, off, "bridge_end", (rot + br) & 3, true);
                            pieces.push(bs);
                            self.recursive(G::TowerBridge, depth + 1, &bs, None, pieces, r);
                        }
                    }
                    i += 1;
                }
                pieces.push(add_piece(&last, [-2, 8, -2], "fat_tower_top", rot, true));
                true
            }
        }
    }
}

/// EndCityPieces.startHouseTower（r は始まりの回し方を引いたあとの乱数）
pub fn generate(r: &mut Legacy, origin: [i32; 3], rot: u8) -> Vec<Box<dyn Piece>> {
    let mut g = Gen { ship_created: false };
    let mut pieces = vec![];
    let mut last = EP::new("base_floor", origin, rot, true);
    pieces.push(last);
    last = add_piece(&last, [-1, 0, -1], "second_floor_1", rot, false);
    pieces.push(last);
    last = add_piece(&last, [-1, 4, -1], "third_floor_1", rot, false);
    pieces.push(last);
    last = add_piece(&last, [-1, 8, -1], "third_roof", rot, true);
    pieces.push(last);
    g.recursive(G::Tower, 1, &last, None, &mut pieces, r);
    pieces.into_iter().filter(|p| !p.name.is_empty()).map(|p| Box::new(EPiece { core: Core::new(p.bb, None, 0), name: p.name, pos: p.pos, rot: p.rot, ow: p.ow }) as Box<dyn Piece>).collect()
}

/// EndCityStructure.findGenerationPoint の高さ（getLowestYIn5by5Box）
pub fn start_y(dim: &Dimension, x: i32, z: i32, rot: u8) -> i32 {
    let (ox, oz) = match rot & 3 {
        1 => (-5, 5),
        2 => (-5, -5),
        3 => (5, -5),
        _ => (5, 5),
    };
    // getFirstOccupiedHeight(WORLD_SURFACE_WG) = 高さ - 1
    [(x, z), (x, z + oz), (x + ox, z), (x + ox, z + oz)].iter().map(|&(a, b)| dim.base_height(a, b) - 1).min().unwrap()
}

impl Piece for EPiece {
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
        let s = Settings { rot: self.rot, mirror: 0, pivot: [0, 0, 0], waterlog: true };
        let ign = if self.ow { &templ::STRUCTURE_BLOCK } else { &templ::STRUCTURE_AND_AIR };
        let list = templ::process(t, &*p.lv, self.name, self.pos, &s, &[ign], &chunk);
        templ::put_blocks(t, p.lv, &chunk, &s, &list, tpl, r);
        // handleDataMarker
        for (m, meta) in templ::data_markers(tpl, self.pos, &s, &chunk) {
            if meta.starts_with("Chest") {
                let b = [m[0], m[1] - 1, m[2]];
                if chunk.inside(b[0], b[1], b[2]) && p.lv.reg().name(p.lv.get(b[0], b[1], b[2])).ends_with("chest") {
                    let seed = r.next_long();
                    p.lv.add_be(b, Be::Chest { loot: "loot_tables/chests/end_city_treasure.json", seed });
                }
            } else if meta.starts_with("Sentry") {
                p.lv.add_entity(Ent { id: "minecraft:shulker", pos: [m[0] as f32 + 0.5, m[1] as f32, m[2] as f32 + 0.5], yaw: 0.0, loot: None, extra: None });
            } else if meta.starts_with("Elytra") {
                // Java は額縁のエンティティ（向きは南を回したもの）。統合版の額縁はブロックとブロックエンティティ
                let f = p.st.get(FRAMES[(self.rot & 3) as usize], 0);
                p.lv.set(m[0], m[1], m[2], f);
                let mut item = crate::proto::nbt::Compound::new();
                item.insert("Name", crate::proto::nbt::Value::String("minecraft:elytra".into()));
                item.insert("Count", crate::proto::nbt::Value::Byte(1));
                item.insert("Damage", crate::proto::nbt::Value::Short(0));
                let mut c = crate::proto::nbt::Compound::new();
                c.insert("id", crate::proto::nbt::Value::String("ItemFrame".into()));
                c.insert("Item", crate::proto::nbt::Value::Compound(item));
                c.insert("ItemRotation", crate::proto::nbt::Value::Float(0.0));
                c.insert("ItemDropChance", crate::proto::nbt::Value::Float(1.0));
                p.lv.add_be(m, Be::Raw(c));
            }
        }
    }
}
