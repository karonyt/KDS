//! 構造物（Java の StructureSet・StructurePlacement・Structure・StructureStart・StructurePiece と同じ計算）。
//!
//! - 置く場所: random_spread（格子ごとに 1 つ）と concentric_rings（要塞の輪）。ChunkGenerator.createStructures と同じ選び方。
//! - 中身: 構造物の種類ごと（stronghold.rs など）。部品（Piece）の並びは種と位置だけで決まる（高さを使うものは地形のノイズから）。
//! - 置き方: 地物の段（Decoration）ごとに、地物より先に置く（ChunkGenerator.applyBiomeDecoration）。乱数は
//!   setFeatureSeed(装飾の種, その段の構造物の番号, 段)。部品はチャンクの範囲だけに書く（となりのチャンクは、そのチャンクを作るときに書く）。
//! - 地形への影響（terrain_adaptation: 要塞の bury など）は Beardifier と同じ計算で、1 段目（岩）の濃さに足す。
//! - 部品の状態は、Java のブロックの状態を書いた文字列（名前[性質=値]）で書く。起動時にこのフォルダの .rs から、それを囲む st(…) を拾って、
//!   向き 4 つ（鏡写し・回転）を先に登録する（生成中は表を増やせないため）。

pub mod endcity;
pub mod fortress;
pub mod jigsaw;
pub mod mansion;
pub mod mineshaft;
pub mod monument;
pub mod outpost;
pub mod scattered;
pub mod stronghold;
pub mod portal;
pub mod templ;
pub mod templated;

use super::biome::q;
use super::blocks::{BlockReg, AIR};
use super::density::Ctx;
use super::rand::{Legacy, Wg};
use super::terrain::Dimension;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

// ---- 乱数（LegacyRandomSource / WorldgenRandom の両方で使う） ----

pub trait JRand {
    fn next_int(&mut self, bound: i32) -> i32;
    fn next_float(&mut self) -> f32;
    fn next_bool(&mut self) -> bool;
    fn next_long(&mut self) -> i64;
    fn next_double(&mut self) -> f64;
}

impl JRand for Legacy {
    fn next_int(&mut self, bound: i32) -> i32 {
        Legacy::next_int(self, bound)
    }
    fn next_float(&mut self) -> f32 {
        Legacy::next_float(self)
    }
    fn next_bool(&mut self) -> bool {
        Legacy::next_bool(self)
    }
    fn next_long(&mut self) -> i64 {
        Legacy::next_long(self)
    }
    fn next_double(&mut self) -> f64 {
        Legacy::next_double(self)
    }
}

impl JRand for Wg {
    fn next_int(&mut self, bound: i32) -> i32 {
        Wg::next_int_bound(self, bound)
    }
    fn next_float(&mut self) -> f32 {
        Wg::next_float(self)
    }
    fn next_bool(&mut self) -> bool {
        Wg::next_bool(self)
    }
    fn next_long(&mut self) -> i64 {
        Wg::next_long(self)
    }
    fn next_double(&mut self) -> f64 {
        Wg::next_double(self)
    }
}

/// WorldgenRandom.setLargeFeatureSeed（LegacyRandomSource の上）
pub fn large_feature_rand(seed: i64, cx: i32, cz: i32) -> Legacy {
    let mut r = Legacy::new(seed);
    let a = r.next_long();
    let b = r.next_long();
    let s = (cx as i64).wrapping_mul(a) ^ (cz as i64).wrapping_mul(b) ^ seed;
    Legacy::new(s)
}

/// WorldgenRandom.setLargeFeatureWithSalt
pub fn salted_rand(seed: i64, x: i32, z: i32, salt: i32) -> Legacy {
    let s = (x as i64).wrapping_mul(341873128712).wrapping_add((z as i64).wrapping_mul(132897987541)).wrapping_add(seed).wrapping_add(salt as i64);
    Legacy::new(s)
}

// ---- 向きと箱 ----

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Dir {
    N,
    E,
    S,
    W,
}

impl Dir {
    /// Direction.Plane.HORIZONTAL の順
    pub const HORIZONTAL: [Dir; 4] = [Dir::N, Dir::E, Dir::S, Dir::W];
    pub fn random(r: &mut dyn JRand) -> Dir {
        Self::HORIZONTAL[r.next_int(4) as usize]
    }
    pub fn axis_z(self) -> bool {
        matches!(self, Dir::N | Dir::S)
    }
    pub fn name(self) -> &'static str {
        match self {
            Dir::N => "north",
            Dir::E => "east",
            Dir::S => "south",
            Dir::W => "west",
        }
    }
    pub fn opposite(self) -> Dir {
        match self {
            Dir::N => Dir::S,
            Dir::E => Dir::W,
            Dir::S => Dir::N,
            Dir::W => Dir::E,
        }
    }
    pub fn cw(self) -> Dir {
        match self {
            Dir::N => Dir::E,
            Dir::E => Dir::S,
            Dir::S => Dir::W,
            Dir::W => Dir::N,
        }
    }
    pub fn ccw(self) -> Dir {
        match self {
            Dir::N => Dir::W,
            Dir::W => Dir::S,
            Dir::S => Dir::E,
            Dir::E => Dir::N,
        }
    }
    /// 部品の向き → 状態の変え方の番号（StructurePiece.setOrientation: 北 そのまま・南 左右の鏡・西 鏡+時計回り・東 時計回り）
    pub fn variant(self) -> usize {
        match self {
            Dir::N => 0,
            Dir::S => 1,
            Dir::W => 2,
            Dir::E => 3,
        }
    }
    pub fn step(self) -> (i32, i32) {
        match self {
            Dir::N => (0, -1),
            Dir::E => (1, 0),
            Dir::S => (0, 1),
            Dir::W => (-1, 0),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct BB {
    pub x0: i32,
    pub y0: i32,
    pub z0: i32,
    pub x1: i32,
    pub y1: i32,
    pub z1: i32,
}

impl BB {
    pub fn new(x0: i32, y0: i32, z0: i32, x1: i32, y1: i32, z1: i32) -> BB {
        BB { x0: x0.min(x1), y0: y0.min(y1), z0: z0.min(z1), x1: x0.max(x1), y1: y0.max(y1), z1: z0.max(z1) }
    }
    /// BoundingBox.orientBox
    #[allow(clippy::too_many_arguments)]
    pub fn orient(fx: i32, fy: i32, fz: i32, ox: i32, oy: i32, oz: i32, w: i32, h: i32, d: i32, dir: Dir) -> BB {
        match dir {
            Dir::N => BB::new(fx + ox, fy + oy, fz - d + 1 + oz, fx + w - 1 + ox, fy + h - 1 + oy, fz + oz),
            Dir::W => BB::new(fx - d + 1 + oz, fy + oy, fz + ox, fx + oz, fy + h - 1 + oy, fz + w - 1 + ox),
            Dir::E => BB::new(fx + oz, fy + oy, fz + ox, fx + d - 1 + oz, fy + h - 1 + oy, fz + w - 1 + ox),
            Dir::S => BB::new(fx + ox, fy + oy, fz + oz, fx + w - 1 + ox, fy + h - 1 + oy, fz + d - 1 + oz),
        }
    }
    /// StructurePiece.makeBoundingBox
    pub fn make(x: i32, y: i32, z: i32, dir: Dir, w: i32, h: i32, d: i32) -> BB {
        if dir.axis_z() {
            BB::new(x, y, z, x + w - 1, y + h - 1, z + d - 1)
        } else {
            BB::new(x, y, z, x + d - 1, y + h - 1, z + w - 1)
        }
    }
    pub fn intersects(&self, o: &BB) -> bool {
        self.x1 >= o.x0 && self.x0 <= o.x1 && self.z1 >= o.z0 && self.z0 <= o.z1 && self.y1 >= o.y0 && self.y0 <= o.y1
    }
    pub fn intersects_xz(&self, x0: i32, z0: i32, x1: i32, z1: i32) -> bool {
        self.x1 >= x0 && self.x0 <= x1 && self.z1 >= z0 && self.z0 <= z1
    }
    pub fn inside(&self, x: i32, y: i32, z: i32) -> bool {
        x >= self.x0 && x <= self.x1 && z >= self.z0 && z <= self.z1 && y >= self.y0 && y <= self.y1
    }
    pub fn center(&self) -> [i32; 3] {
        [self.x0 + (self.x1 - self.x0 + 1) / 2, self.y0 + (self.y1 - self.y0 + 1) / 2, self.z0 + (self.z1 - self.z0 + 1) / 2]
    }
    pub fn mv(&mut self, dx: i32, dy: i32, dz: i32) {
        self.x0 += dx;
        self.x1 += dx;
        self.y0 += dy;
        self.y1 += dy;
        self.z0 += dz;
        self.z1 += dz;
    }
    pub fn encapsulate(&self, o: &BB) -> BB {
        BB { x0: self.x0.min(o.x0), y0: self.y0.min(o.y0), z0: self.z0.min(o.z0), x1: self.x1.max(o.x1), y1: self.y1.max(o.y1), z1: self.z1.max(o.z1) }
    }
    pub fn inflate(&self, n: i32) -> BB {
        BB { x0: self.x0 - n, y0: self.y0 - n, z0: self.z0 - n, x1: self.x1 + n, y1: self.y1 + n, z1: self.z1 + n }
    }
    pub fn y_span(&self) -> i32 {
        self.y1 - self.y0 + 1
    }
    pub fn x_span(&self) -> i32 {
        self.x1 - self.x0 + 1
    }
    pub fn z_span(&self) -> i32 {
        self.z1 - self.z0 + 1
    }
}

// ---- 状態（向き 4 つを先に登録） ----

const HOR: [&str; 4] = ["north", "east", "south", "west"];

fn rot_name(d: &str, k: usize) -> String {
    match HOR.iter().position(|&h| h == d) {
        Some(i) => HOR[(i + k) % 4].to_string(),
        None => d.to_string(),
    }
}

/// Mirror.LEFT_RIGHT（北と南を入れ替える）。BlockState.mirror と同じ（扉は蝶番も逆に）
fn mirror_lr(name: &str, props: &[(String, String)]) -> Vec<(String, String)> {
    let is_door = name.ends_with("_door");
    props
        .iter()
        .map(|(p, v)| {
            // 北・南の性質は名前ごと入れ替える（一部の向きだけ書いた状態でも。12/7）
            match p.as_str() {
                "north" => return ("south".to_string(), v.clone()),
                "south" => return ("north".to_string(), v.clone()),
                _ => {}
            }
            let nv = match p.as_str() {
                "facing" | "horizontal_facing" => match v.as_str() {
                    "north" => "south".into(),
                    "south" => "north".into(),
                    o => o.into(),
                },
                "hinge" if is_door => if v == "left" { "right".into() } else { "left".into() },
                "rotation" => v.parse::<i32>().map(|r| {
                    // Mirror.mirror(rotation, 16)
                    let c = if r > 8 { r - 16 } else { r };
                    ((8 - c + 16) % 16).to_string()
                }).unwrap_or(v.clone()),
                "shape" => match v.as_str() {
                    "ascending_north" => "ascending_south".into(),
                    "ascending_south" => "ascending_north".into(),
                    "south_east" => "north_east".into(),
                    "north_east" => "south_east".into(),
                    "south_west" => "north_west".into(),
                    "north_west" => "south_west".into(),
                    o => o.into(),
                },
                _ => v.clone(),
            };
            (p.clone(), nv)
        })
        .collect()
}

/// 状態の文字列 "名前[k=v,...]" を、向き 4 つ（北・南・西・東の部品）の番号にする
pub struct States {
    map: HashMap<&'static str, [u16; 4]>,
    pub air: u16,
    pub cave_air: u16,
    /// 型（.nbt）の状態の表（templ.rs）
    pub tpl: templ::Table,
}

impl States {
    fn new(reg: &mut BlockReg, sources: &[&'static str]) -> Self {
        let mut map = HashMap::new();
        for src in sources {
            let mut rest: &'static str = src;
            while let Some(i) = rest.find("st(\"") {
                rest = &rest[i + 4..];
                let Some(j) = rest.find('"') else { break };
                let s: &'static str = &rest[..j];
                rest = &rest[j..];
                if !map.contains_key(s) {
                    map.insert(s, Self::variants(reg, s));
                }
            }
        }
        let air = reg.id("air", &[]);
        let cave_air = reg.id("cave_air", &[]);
        States { map, air, cave_air, tpl: templ::Table::new(reg) }
    }

    /// 北（そのまま）・南（左右の鏡）・西（鏡のあと時計回り）・東（時計回り）
    fn variants(reg: &mut BlockReg, s: &str) -> [u16; 4] {
        let (name, props) = super::template::parse_state(s);
        let name = if name.contains(':') { name } else { format!("minecraft:{name}") };
        // 地形の水・溶岩は level=0 で登録してある（blocks.rs）。性質なしだと別の番号になり、== FILL_BLOCK の判定が外れる
        let props = if props.is_empty() && (name == "minecraft:water" || name == "minecraft:lava") { vec![("level".to_string(), "0".to_string())] } else { props };
        let mut out = [0u16; 4];
        for (i, slot) in out.iter_mut().enumerate() {
            let p = match i {
                1 => mirror_lr(&name, &props),
                2 => super::template::rotate_props(&mirror_lr(&name, &props), 1),
                3 => super::template::rotate_props(&props, 1),
                _ => props.clone(),
            };
            let pr: Vec<(&str, &str)> = p.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
            *slot = reg.id(&name, &pr);
        }
        out
    }

    pub fn get(&self, s: &'static str, v: usize) -> u16 {
        match self.map.get(s) {
            Some(a) => a[v],
            None => {
                static WARNED: OnceLock<Mutex<std::collections::HashSet<&'static str>>> = OnceLock::new();
                if WARNED.get_or_init(Default::default).lock().unwrap().insert(s) {
                    eprintln!("構造物: 登録していない状態 {s}");
                }
                self.air
            }
        }
    }
}

/// 回転だけ（ジグソーの部品など）。回転なしの状態から
pub fn rot_id(reg: &mut BlockReg, name: &str, props: &[(String, String)], rot: u8) -> u16 {
    let p = super::template::rotate_props(props, rot);
    let pr: Vec<(&str, &str)> = p.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let _ = rot_name;
    reg.id(name, &pr)
}

// ---- 書く先 ----

/// 箱の中身（宝箱の表・スポナーの種類）。統合版のブロックエンティティにする
#[derive(Clone, Debug)]
pub enum Be {
    /// 宝箱。表は統合版の loot_tables/ からの道筋（例 "loot_tables/chests/stronghold_corridor.json"）
    Chest { loot: &'static str, seed: i64 },
    /// スポナー（統合版の名前 minecraft:silverfish など）
    Spawner { mob: &'static str },
    /// 宝の表つきの箱で、宝箱でないもの（id は統合版のブロックエンティティの名前: Dispenser・BrushableBlock）
    Loot { id: &'static str, loot: &'static str, seed: i64 },
    /// そのままの中身（統合版の形。id・LootTable など。x・y・z は書くときに足す）
    Raw(crate::proto::nbt::Compound),
}

/// 高さの地図（Heightmap.Types）
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Heightmap {
    WorldSurface,
    OceanFloor,
    MotionBlocking,
    MotionNoLeaves,
}

/// 構造物が置くエンティティ（トロッコ・魔女・村人など）。統合版の 0x32 の記録にする
#[derive(Clone, Debug)]
pub struct Ent {
    pub id: &'static str,
    pub pos: [f32; 3],
    pub yaw: f32,
    /// 宝の表と種（宝箱つきトロッコ）
    pub loot: Option<(&'static str, i64)>,
    /// 統合版のエンティティの NBT に足す値（IsBaby・Variant・MarkVariant など）
    pub extra: Option<crate::proto::nbt::Compound>,
}

/// 部品を書く先（地物の Region）
pub trait Level {
    /// エンティティを置く（真ん中のチャンクの分だけ残る）
    fn add_entity(&mut self, e: Ent);
    fn get(&self, x: i32, y: i32, z: i32) -> u16;
    fn set(&mut self, x: i32, y: i32, z: i32, b: u16);
    /// OCEAN_FLOOR_WG の高さ（いちばん上の動きを止めるブロックの y+1）
    fn ocean_floor(&self, x: i32, z: i32) -> i32;
    /// 高さの地図（いちばん上の当てはまるブロックの y+1）
    fn height(&self, hm: Heightmap, x: i32, z: i32) -> i32;
    /// 書く先の外（地物の 3×3 チャンクの外）も、地形だけのブロックで読む（荒廃したポータル・難破船の高さ。Java は別のチャンクから作るため）
    fn get_far(&self, x: i32, y: i32, z: i32) -> u16 {
        self.get(x, y, z)
    }
    /// 地形だけのブロック（このチャンクの地物・構造物を入れる前）。外も読む
    fn get_raw(&self, x: i32, y: i32, z: i32) -> u16 {
        self.get_far(x, y, z)
    }
    /// height の外も読む版（*_WG は地形のときの高さ）
    fn height_far(&self, hm: Heightmap, x: i32, z: i32) -> i32 {
        self.height(hm, x, z)
    }
    /// WORLD_SURFACE の高さ（空気でないいちばん上の y+1）
    fn surface(&self, x: i32, z: i32) -> i32;
    fn add_be(&mut self, p: [i32; 3], be: Be);
    /// ブロックを置き換えたときに、そこの箱の中身を消す（setBlock でブロックエンティティが消えるのと同じ）
    fn remove_be(&mut self, _p: [i32; 3]) {}
    /// 名前の地物を置く（ジグソーの feature_pool_element。置けるのは地物を持つ Region だけ）
    fn place_feature(&mut self, _name: &str, _pos: [i32; 3], _r: &mut Wg) -> bool {
        false
    }
    fn reg(&self) -> &BlockReg;
    fn is_air(&self, b: u16) -> bool;
    /// 液体（水・溶岩）
    fn is_liquid(&self, b: u16) -> bool;
    /// 全面が詰まったブロック（isSolidRender のかわり）
    fn is_solid(&self, b: u16) -> bool;
    /// 上の面で物を支えられる（isFaceSturdy のかわり。柵・レール・たいまつ・下付きハーフなどは false）
    fn is_sturdy(&self, b: u16) -> bool;
    /// 落ちるブロック（砂・砂利など。FallingBlock）
    fn is_falling(&self, b: u16) -> bool;
    /// その位置のバイオーム（Java の番号）
    fn biome(&self, x: i32, y: i32, z: i32) -> u16;
}

/// 部品の位置と向き（StructurePiece の共通部分）
#[derive(Clone, Debug)]
pub struct Core {
    pub bb: BB,
    pub orient: Option<Dir>,
    pub depth: i32,
}

impl Core {
    pub fn new(bb: BB, orient: Option<Dir>, depth: i32) -> Self {
        Core { bb, orient, depth }
    }
    pub fn wx(&self, x: i32, z: i32) -> i32 {
        match self.orient {
            None => x,
            Some(Dir::N | Dir::S) => self.bb.x0 + x,
            Some(Dir::W) => self.bb.x1 - z,
            Some(Dir::E) => self.bb.x0 + z,
        }
    }
    pub fn wy(&self, y: i32) -> i32 {
        if self.orient.is_none() { y } else { y + self.bb.y0 }
    }
    pub fn wz(&self, x: i32, z: i32) -> i32 {
        match self.orient {
            None => z,
            Some(Dir::N) => self.bb.z1 - z,
            Some(Dir::S) => self.bb.z0 + z,
            Some(Dir::W | Dir::E) => self.bb.z0 + x,
        }
    }
    pub fn world(&self, x: i32, y: i32, z: i32) -> [i32; 3] {
        [self.wx(x, z), self.wy(y), self.wz(x, z)]
    }
    pub fn variant(&self) -> usize {
        self.orient.map(|d| d.variant()).unwrap_or(0)
    }
}

/// 部品を書くときの道具（StructurePiece の placeBlock・generateBox など）
pub struct Put<'a> {
    pub c: &'a Core,
    pub lv: &'a mut dyn Level,
    pub chunk: BB,
    pub st: &'a States,
    /// placeBlock で上書きしないブロックの名前（canBeReplaced。廃坑の板・丸太・柵・鎖）
    pub keep: &'static [&'static str],
}

impl Put<'_> {
    pub fn s(&self, s: &'static str) -> u16 {
        self.st.get(s, self.c.variant())
    }
    /// 向きで変えない状態（そのまま）
    pub fn raw(&self, s: &'static str) -> u16 {
        self.st.get(s, 0)
    }
    pub fn inside(&self, x: i32, y: i32, z: i32) -> bool {
        let [a, b, c] = self.c.world(x, y, z);
        self.chunk.inside(a, b, c)
    }
    /// placeBlock（状態は向きに合わせたもの）
    pub fn put_id(&mut self, b: u16, x: i32, y: i32, z: i32) {
        let [a, yy, c] = self.c.world(x, y, z);
        if self.chunk.inside(a, yy, c) {
            if !self.keep.is_empty() && self.keep.contains(&self.lv.reg().name(self.lv.get(a, yy, c))) {
                return;
            }
            self.lv.set(a, yy, c, b);
        }
    }
    pub fn put(&mut self, s: &'static str, x: i32, y: i32, z: i32) {
        let b = self.s(s);
        self.put_id(b, x, y, z);
    }
    /// getBlock（範囲の外は空気）
    pub fn get(&self, x: i32, y: i32, z: i32) -> u16 {
        let [a, yy, c] = self.c.world(x, y, z);
        if self.chunk.inside(a, yy, c) { self.lv.get(a, yy, c) } else { AIR }
    }
    pub fn is_air_at(&self, x: i32, y: i32, z: i32) -> bool {
        self.lv.is_air(self.get(x, y, z))
    }
    /// isInterior
    pub fn interior(&self, x: i32, y: i32, z: i32) -> bool {
        let [a, yy, c] = self.c.world(x, y + 1, z);
        self.chunk.inside(a, yy, c) && yy < self.lv.ocean_floor(a, c)
    }
    /// generateBox（縁と中）
    #[allow(clippy::too_many_arguments)]
    pub fn fill(&mut self, x0: i32, y0: i32, z0: i32, x1: i32, y1: i32, z1: i32, edge: &'static str, fill: &'static str, skip_air: bool) {
        let (e, f) = (self.s(edge), self.s(fill));
        self.fill_id(x0, y0, z0, x1, y1, z1, e, f, skip_air);
    }
    #[allow(clippy::too_many_arguments)]
    pub fn fill_id(&mut self, x0: i32, y0: i32, z0: i32, x1: i32, y1: i32, z1: i32, e: u16, f: u16, skip_air: bool) {
        for y in y0..=y1 {
            for x in x0..=x1 {
                for z in z0..=z1 {
                    if !skip_air || !self.is_air_at(x, y, z) {
                        let edge = y == y0 || y == y1 || x == x0 || x == x1 || z == z0 || z == z1;
                        self.put_id(if edge { e } else { f }, x, y, z);
                    }
                }
            }
        }
    }
    /// generateBox（BlockSelector で選ぶ）。sel は (乱数, 縁か) → 状態
    #[allow(clippy::too_many_arguments)]
    pub fn fill_sel(&mut self, x0: i32, y0: i32, z0: i32, x1: i32, y1: i32, z1: i32, skip_air: bool, r: &mut dyn JRand, sel: &dyn Fn(&mut dyn JRand, bool) -> &'static str) {
        for y in y0..=y1 {
            for x in x0..=x1 {
                for z in z0..=z1 {
                    if !skip_air || !self.is_air_at(x, y, z) {
                        let edge = y == y0 || y == y1 || x == x0 || x == x1 || z == z0 || z == z1;
                        let s = sel(r, edge);
                        self.put(s, x, y, z);
                    }
                }
            }
        }
    }
    /// generateMaybeBox
    #[allow(clippy::too_many_arguments)]
    pub fn fill_maybe(&mut self, r: &mut dyn JRand, p: f32, x0: i32, y0: i32, z0: i32, x1: i32, y1: i32, z1: i32, edge: &'static str, fill: &'static str, skip_air: bool, inside: bool) {
        for y in y0..=y1 {
            for x in x0..=x1 {
                for z in z0..=z1 {
                    if !(r.next_float() > p) && (!skip_air || !self.is_air_at(x, y, z)) && (!inside || self.interior(x, y, z)) {
                        let e = y == y0 || y == y1 || x == x0 || x == x1 || z == z0 || z == z1;
                        self.put(if e { edge } else { fill }, x, y, z);
                    }
                }
            }
        }
    }
    /// maybeGenerateBlock
    pub fn maybe(&mut self, r: &mut dyn JRand, p: f32, x: i32, y: i32, z: i32, s: &'static str) {
        if r.next_float() < p {
            self.put(s, x, y, z);
        }
    }
    /// fillColumnDown（空気・液体・ヒカリゴケ・海草のあいだ下へ）
    pub fn column_down(&mut self, s: &'static str, x: i32, y: i32, z: i32) {
        let b = self.s(s);
        let [a, mut yy, c] = self.c.world(x, y, z);
        if !self.chunk.inside(a, yy, c) {
            return;
        }
        let min_y = self.chunk.y0 - 1;
        loop {
            let cur = self.lv.get(a, yy, c);
            let nm = self.lv.reg().name(cur);
            let repl = self.lv.is_air(cur) || self.lv.is_liquid(cur) || matches!(nm, "minecraft:glow_lichen" | "minecraft:seagrass" | "minecraft:tall_seagrass");
            if !(repl && yy > min_y + 1) {
                break;
            }
            self.lv.set(a, yy, c, b);
            yy -= 1;
        }
    }
    /// createChest（向きはまわりの塞がりで決める: StructurePiece.reorient）。置いたら true
    pub fn chest(&mut self, r: &mut dyn JRand, x: i32, y: i32, z: i32, loot: &'static str) -> bool {
        let [a, yy, c] = self.c.world(x, y, z);
        self.chest_at(r, [a, yy, c], loot, None)
    }
    pub fn chest_at(&mut self, r: &mut dyn JRand, p: [i32; 3], loot: &'static str, state: Option<u16>) -> bool {
        let [a, yy, c] = p;
        if !self.chunk.inside(a, yy, c) || self.lv.reg().name(self.lv.get(a, yy, c)) == "minecraft:chest" {
            return false;
        }
        let b = state.unwrap_or_else(|| {
            let f = self.reorient(p);
            self.st.get(CHEST[f.variant_index()], 0)
        });
        self.lv.set(a, yy, c, b);
        let seed = r.next_long();
        self.lv.add_be(p, Be::Chest { loot, seed });
        true
    }
    fn reorient(&self, p: [i32; 3]) -> Dir {
        let solid = |d: Dir| {
            let (dx, dz) = d.step();
            let b = self.lv.get(p[0] + dx, p[1], p[2] + dz);
            self.lv.is_solid(b)
        };
        let mut one: Option<Dir> = None;
        for d in Dir::HORIZONTAL {
            let (dx, dz) = d.step();
            let b = self.lv.get(p[0] + dx, p[1], p[2] + dz);
            if self.lv.reg().name(b) == "minecraft:chest" {
                return Dir::N;
            }
            if self.lv.is_solid(b) {
                if one.is_some() {
                    one = None;
                    break;
                }
                one = Some(d);
            }
        }
        if let Some(d) = one {
            return d.opposite();
        }
        let mut f = Dir::N;
        if solid(f) {
            f = f.opposite();
        }
        if solid(f) {
            f = f.cw();
        }
        if solid(f) {
            f = f.opposite();
        }
        f
    }
    /// スポナー（setBlock でそのまま置く。向きなし）
    pub fn spawner(&mut self, x: i32, y: i32, z: i32, mob: &'static str) {
        let [a, yy, c] = self.c.world(x, y, z);
        if self.chunk.inside(a, yy, c) {
            let b = self.st.get("spawner", 0);
            self.lv.set(a, yy, c, b);
            self.lv.add_be([a, yy, c], Be::Spawner { mob });
        }
    }
}

/// 宝箱の向き（北・東・南・西）
const CHEST: [&str; 4] = ["chest[facing=north]", "chest[facing=east]", "chest[facing=south]", "chest[facing=west]"];
#[allow(dead_code)]
const CHEST_STATES: &str = r#"st("chest[facing=north]") st("chest[facing=east]") st("chest[facing=south]") st("chest[facing=west]") st("spawner")"#;

impl Dir {
    fn variant_index(self) -> usize {
        match self {
            Dir::N => 0,
            Dir::E => 1,
            Dir::S => 2,
            Dir::W => 3,
        }
    }
}

/// 構造物の部品
pub trait Piece: Send + Sync {
    fn core(&self) -> &Core;
    fn core_mut(&mut self) -> &mut Core;
    /// postProcess（チャンクの範囲だけ書く）。reference は最初の部品の中心の下（StructureStart.placeInChunk）
    fn place(&self, p: &mut Put, r: &mut Wg, reference: [i32; 3]);
    /// Beardifier の地面の高さのずれ（PoolElementStructurePiece.groundLevelDelta）。ジグソーで固い部品だけ Some
    fn rigid_ground_delta(&self) -> Option<i32> {
        Some(0)
    }
    /// placeBlock で上書きしないブロック（canBeReplaced）
    fn keep(&self) -> &'static [&'static str] {
        &[]
    }
    /// ジグソーのつなぎ目（x, 地面の y, z）。Beardifier が使う
    fn junctions(&self) -> Vec<[i32; 3]> {
        vec![]
    }
    /// 調べる道具用の名前（ジグソーは型の名前）
    fn label(&self) -> String {
        String::new()
    }
}

/// 1 つの構造物の始まり（StructureStart）
pub struct Start {
    pub structure: usize,
    pub chunk: (i32, i32),
    pub pieces: Vec<Box<dyn Piece>>,
    pub bb: BB,
}

impl Start {
    fn new(structure: usize, chunk: (i32, i32), pieces: Vec<Box<dyn Piece>>) -> Option<Self> {
        let first = pieces.first()?.core().bb;
        let bb = pieces.iter().fold(first, |a, p| a.encapsulate(&p.core().bb));
        Some(Start { structure, chunk, pieces, bb })
    }

    /// placeInChunk
    pub fn place(&self, lv: &mut dyn Level, st: &States, r: &mut Wg, chunk: BB) {
        let c0 = self.pieces[0].core().bb;
        let cen = c0.center();
        let reference = [cen[0], c0.y0, cen[2]];
        for p in &self.pieces {
            if p.core().bb.intersects(&chunk) {
                let mut put = Put { c: p.core(), lv, chunk, st, keep: p.keep() };
                p.place(&mut put, r, reference);
            }
        }
    }
}

// ---- 置き方 ----

#[derive(Clone, Copy, PartialEq, Debug)]
enum Adapt {
    None,
    Bury,
    BeardThin,
    BeardBox,
    Encapsulate,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Stronghold,
    /// 廃坑（true は荒野の型）
    Mineshaft(bool),
    /// 1 つの部品の構造物など（scattered.rs）
    Scattered(scattered::Ty),
    Monument,
    /// ジグソー（トライアルチャンバー・古代都市・村など）
    Jigsaw,
    Fortress,
    EndCity,
    Mansion,
    /// まだ作れない種類
    Other,
}

struct Struct {
    key: String,
    kind: Kind,
    /// バイオーム番号 → 置ける
    biomes: Vec<bool>,
    step: usize,
    adapt: Adapt,
    /// 構造物の設定（JSON のまま。海底遺跡の温度など）
    json: Value,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Freq {
    Default,
    Legacy1,
    Legacy2,
    Legacy3,
}

enum Placement {
    Random { spacing: i32, separation: i32, triangular: bool, salt: i32, mt: bool, frequency: f32, freq: Freq, exclusion: Option<(String, i32)> },
    Rings { distance: i32, count: i32, spread: i32, preferred: Vec<bool> },
}

struct Set {
    key: String,
    placement: Placement,
    entries: Vec<(usize, i32)>,
    /// locate_offset（地図・locate の位置）
    locate: [i32; 3],
}

/// 1 つの次元の構造物
pub struct Structures {
    seed: i64,
    structs: Vec<Struct>,
    sets: Vec<Set>,
    /// 段（Decoration）ごとの、登録順（名前順）の構造物の番号
    by_step: Vec<Vec<usize>>,
    pub states: States,
    rings: OnceLock<Vec<Ring>>,
    cache: Mutex<StartCache>,
    sea_level: i32,
    min_y: i32,
    /// 構造物を置かない（KARO_STRUCTURES=0）
    off: bool,
    /// mineshaft_blocking のバイオーム
    mineshaft_blocking: Arc<Vec<bool>>,
    /// required_ocean_monument_surrounding のバイオーム
    monument_around: Vec<bool>,
    /// ジグソーの型と池
    jigsaw: Arc<jigsaw::Jigsaw>,
}

/// 要塞の輪の 1 つ（最初の位置・寄せる乱数の種・寄せた位置）
struct Ring {
    init: (i32, i32),
    fork: i64,
    resolved: OnceLock<(i32, i32)>,
}

#[derive(Default)]
struct StartCache {
    map: HashMap<(usize, i32, i32), Option<Arc<Start>>>,
    order: std::collections::VecDeque<(usize, i32, i32)>,
}

const STEPS: [&str; 11] = [
    "raw_generation",
    "lakes",
    "local_modifications",
    "underground_structures",
    "surface_structures",
    "strongholds",
    "underground_ores",
    "underground_decoration",
    "fluid_springs",
    "vegetal_decoration",
    "top_layer_modification",
];

/// 部品の状態の文字列を拾うもと（このフォルダの .rs）
const SOURCES: &[&str] = &[include_str!("mod.rs"), include_str!("stronghold.rs"), include_str!("mineshaft.rs"), include_str!("monument.rs"), include_str!("scattered.rs"), include_str!("fortress.rs"), include_str!("endcity.rs"), include_str!("mansion.rs")];

impl Structures {
    pub fn new(data: &Value, dim: &Dimension, reg: &mut BlockReg, seed: i64, kind: i32) -> Self {
        let states = States::new(reg, SOURCES);
        let off = std::env::var("KARO_STRUCTURES").map(|v| v == "0").unwrap_or(false);
        let n_biomes = dim.biomes.names.len();
        let tags = &data["biome_tags"];
        let biome_set = |v: &Value| -> Vec<bool> {
            let mut out = vec![false; n_biomes];
            let mut add = |name: &str| {
                if let Some(i) = dim.biomes.id_of(name.trim_start_matches("minecraft:")) {
                    out[i as usize] = true;
                }
            };
            match v {
                Value::String(s) if s.starts_with('#') => {
                    for b in tags[&s[1..]].as_array().into_iter().flatten() {
                        add(b.as_str().unwrap_or(""));
                    }
                }
                Value::String(s) => add(s),
                Value::Array(a) => {
                    for b in a {
                        add(b.as_str().unwrap_or(""));
                    }
                }
                _ => {}
            }
            out
        };
        let mineshaft_blocking = Arc::new(biome_set(&Value::String("#minecraft:mineshaft_blocking".into())));
        let monument_around = biome_set(&Value::String("#minecraft:required_ocean_monument_surrounding".into()));
        // 登録順（データパックは名前順に読む）
        let mut keys: Vec<&String> = data["structure"].as_object().map(|o| o.keys().collect()).unwrap_or_default();
        keys.sort();
        let mut structs = vec![];
        for k in keys {
            let s = &data["structure"][k];
            let ty = s["type"].as_str().unwrap_or("").trim_start_matches("minecraft:");
            let kind = match ty {
                "stronghold" => Kind::Stronghold,
                "mineshaft" => Kind::Mineshaft(s["mineshaft_type"].as_str() == Some("mesa")),
                "ocean_monument" => Kind::Monument,
                "jigsaw" => Kind::Jigsaw,
                "fortress" => Kind::Fortress,
                "end_city" => Kind::EndCity,
                "woodland_mansion" => Kind::Mansion,
                t => scattered::Ty::of(t).map(Kind::Scattered).unwrap_or(Kind::Other),
            };
            let step = STEPS.iter().position(|&x| Some(x) == s["step"].as_str()).unwrap_or(4);
            let adapt = match s["terrain_adaptation"].as_str().unwrap_or("none") {
                "bury" => Adapt::Bury,
                "beard_thin" => Adapt::BeardThin,
                "beard_box" => Adapt::BeardBox,
                "encapsulate" => Adapt::Encapsulate,
                _ => Adapt::None,
            };
            let mut sbiomes = biome_set(&s["biomes"]);
            // 統合版の埋もれた宝は石の岸（stony_shore）にもある（BDS の /locate 44 か所のうち 3 か所）
            if k.ends_with("buried_treasure") {
                if let Some(i) = dim.biomes.id_of("stony_shore") {
                    sbiomes[i as usize] = true;
                }
            }
            // 統合版のジャングルの神殿は竹ジャングルに建てない（BDS の /locate で竹ジャングルの 2 か所が飛ばされた）
            if k.ends_with("jungle_pyramid") {
                if let Some(i) = dim.biomes.id_of("bamboo_jungle") {
                    sbiomes[i as usize] = false;
                }
            }
            structs.push(Struct { key: k.clone(), kind, biomes: sbiomes, step, adapt, json: s.clone() });
        }
        // この次元にあるジグソーの構造物だけ、池と型を読む
        let jkeys: Vec<String> = structs.iter().filter(|s| s.kind == Kind::Jigsaw && !off && s.biomes.iter().any(|&b| b)).map(|s| s.key.clone()).collect();
        let mut jigsaw = jigsaw::Jigsaw::new(data, reg, &jkeys);
        // バイオーム → 村人の種類（Java の VillagerType.byBiome。値は統合版の MarkVariant）
        jigsaw.vtype = (0..n_biomes).map(|i| jigsaw::villager_type(&dim.biomes.names[i])).collect();
        jigsaw.seed = seed;
        let jigsaw = Arc::new(jigsaw);
        let mut by_step = vec![vec![]; STEPS.len()];
        for (i, s) in structs.iter().enumerate() {
            by_step[s.step].push(i);
        }
        // この次元のバイオームが 1 つでも合う構造物の組だけ（ChunkGeneratorStructureState.createForNormal）
        let present: Vec<bool> = (0..n_biomes).map(|_| true).collect();
        let mut sets = vec![];
        let mut skeys: Vec<&String> = data["structure_set"].as_object().map(|o| o.keys().collect()).unwrap_or_default();
        skeys.sort();
        for k in skeys {
            let v = &data["structure_set"][k];
            let entries: Vec<(usize, i32)> = v["structures"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|e| {
                    let name = e["structure"].as_str()?;
                    let i = structs.iter().position(|s| s.key == name)?;
                    Some((i, e["weight"].as_i64().unwrap_or(1) as i32))
                })
                .collect();
            if !entries.iter().any(|&(i, _)| structs[i].biomes.iter().zip(&present).any(|(a, b)| *a && *b)) {
                continue;
            }
            let p = &v["placement"];
            let placement = match p["type"].as_str().unwrap_or("").trim_start_matches("minecraft:") {
                "random_spread" => {
                    // 統合版（BDS 1.26.70.3 の /locate と突き合わせた 2026-12-14）: 置き方の乱数は MT19937（データで置く跡地・試練の間・野営地だけ Java と同じ線形合同）。
                    // 村と古代都市は三角の散らばり、前哨基地は 80/24 の三角（Java の 32/8 とは別物）。
                    let name = k.trim_start_matches("minecraft:");
                    let mt = !matches!(name, "trail_ruins" | "trial_chambers" | "abandoned_camp");
                    let (sp, sep, tri) = match name {
                        "pillager_outposts" if mt => (80, 24, true),
                        // 統合版の埋もれた宝は 4 チャンクごとの枠に 1 つの三角の散らし（塩 16842397）で、あとはバイオーム（浜）だけ。1% の抽選は無い（BDS の /locate 44 か所で確かめた 2026-12-15）
                        "buried_treasures" | "buried_treasure" if mt => (4, 2, true),
                        // 統合版の廃墟ポータルは Java と同じ 40/15 の線形（散らしは三角でない）で塩だけ違う 40552231（BDS 64 か所の置き場所から逆算した 2026-12-15）
                        "ruined_portals" | "ruined_portal" if mt => (40, 15, false),
                        "villages" | "ancient_cities" if mt => (p["spacing"].as_i64().unwrap_or(1) as i32, p["separation"].as_i64().unwrap_or(0) as i32, true),
                        _ => (p["spacing"].as_i64().unwrap_or(1) as i32, p["separation"].as_i64().unwrap_or(0) as i32, p["spread_type"].as_str() == Some("triangular")),
                    };
                    // 統合版の前哨基地は Java の「5 つに 1 つ」の間引きに合わない（BDS で見つかった 5 か所が全部、間引きの前の候補の位置だった）ので間引かない
                    let outpost_all = (name == "pillager_outposts" || name.starts_with("buried_treasure")) && mt;
                    let bt = name.starts_with("buried_treasure") && mt;
                    Placement::Random {
                    spacing: sp,
                    separation: sep,
                    triangular: tri,
                    mt,
                    salt: if bt { 16842397 } else if name.starts_with("ruined_portal") && mt { 40552231 } else if matches!(name, "desert_pyramids" | "igloos" | "jungle_temples" | "swamp_huts") && mt { 14357617 /* 統合版は 4 種とも同じ置き場所（砂漠の神殿の塩）で、種類はバイオームで決まる（BDS の /locate 5 か所で確かめた） */ } else { p["salt"].as_i64().unwrap_or(0) as i32 },
                    frequency: if outpost_all { 1.0 } else { p["frequency"].as_f64().unwrap_or(1.0) as f32 },
                    freq: match p["frequency_reduction_method"].as_str().unwrap_or("default") {
                        "legacy_type_1" => Freq::Legacy1,
                        "legacy_type_2" => Freq::Legacy2,
                        "legacy_type_3" => Freq::Legacy3,
                        _ => Freq::Default,
                    },
                    // 統合版の前哨基地は村の近くにも建ち（BDS の 40 か所のうち 12 か所は村の枠から 10 チャンク以内）、1/5 の間引きも無い（バイオームが合う 28 か所が全部ある）
                    exclusion: if outpost_all { None } else { p.get("exclusion_zone").and_then(|e| Some((e["other_set"].as_str()?.to_string(), e["chunk_count"].as_i64()? as i32))) },
                    }
                }
                "concentric_rings" => Placement::Rings {
                    distance: p["distance"].as_i64().unwrap_or(32) as i32,
                    count: p["count"].as_i64().unwrap_or(0) as i32,
                    spread: p["spread"].as_i64().unwrap_or(3) as i32,
                    preferred: biome_set(&p["preferred_biomes"]),
                },
                _ => continue,
            };
            let lo = &p["locate_offset"];
            let mut locate = [0, 1, 2].map(|i| lo[i].as_i64().unwrap_or(0) as i32);
            // 統合版の埋もれた宝の /locate・地図の印はチャンクの (8, 8)＝宝箱の位置（BDS 1.26.70.3 で 25 か所。Java は (9, 9)）
            if k.trim_start_matches("minecraft:").starts_with("buried_treasure") {
                locate = [8, locate[1], 8];
            }
            sets.push(Set { key: k.clone(), placement, entries, locate });
        }
        // 地上だけ: ネザー・エンドは今は要塞などの組を持たない（バイオームの番号が別なので上の判定で落ちる）
        let _ = kind;
        Structures {
            seed,
            structs,
            sets,
            by_step,
            states,
            rings: OnceLock::new(),
            cache: Mutex::new(StartCache::default()),
            sea_level: dim.sea_level,
            min_y: dim.min_y,
            off,
            mineshaft_blocking,
            monument_around,
            jigsaw,
        }
    }

    /// RandomSpreadStructurePlacement.getPotentialStructureChunk
    fn potential(&self, spacing: i32, separation: i32, triangular: bool, salt: i32, mt: bool, cx: i32, cz: i32) -> (i32, i32) {
        let gx = cx.div_euclid(spacing);
        let gz = cz.div_euclid(spacing);
        let limit = spacing - separation;
        if mt {
            // 統合版: MT19937 を (gx*341873128712 + gz*132897987541 + 種 + salt) の下位 32 ビットで起こし、1 つずつ 割った余り（三角なら 2 つの平均）
            let s = (gx as i64).wrapping_mul(341873128712).wrapping_add((gz as i64).wrapping_mul(132897987541)).wrapping_add(self.seed).wrapping_add(salt as i64);
            let mut r = crate::worldgen::rand::Mt19937::new(s as u32);
            let lim = limit.max(1) as u32;
            let mut ev = || if triangular { ((r.next_u32() % lim + r.next_u32() % lim) / 2) as i32 } else { (r.next_u32() % lim) as i32 };
            let sx = ev();
            let sz = ev();
            return (gx * spacing + sx, gz * spacing + sz);
        }
        let mut r = salted_rand(self.seed, gx, gz, salt);
        let ev = |r: &mut Legacy| if triangular { (r.next_int(limit) + r.next_int(limit)) / 2 } else { r.next_int(limit) };
        let sx = ev(&mut r);
        let sz = ev(&mut r);
        (gx * spacing + sx, gz * spacing + sz)
    }

    /// findNearestMapStructure（random_spread の組だけ）。宝の地図・探検家の地図の行き先。
    /// structure は構造物の名前（minecraft:buried_treasure など）。見つかれば getLocatePos（チャンクの角 + locate_offset）。
    /// Java の skip_existing_chunks（1 つの構造物を 1 枚の地図だけが指す）は覚えていないので見ない
    /// 探検家の地図の行き先（findNearestMapStructure・skip_existing_chunks）。skip(始まりのチャンク) が true の始まりは
    /// もう別の地図が指している（Java の references が maxReferences 1 に達した）ので飛ばして探し続ける。
    /// 戻り値は (位置, 始まりのチャンク)
    pub fn locate_map(&self, dim: &Dimension, structure: &str, x: i32, z: i32, radius: i32, skip: &dyn Fn(i32, i32) -> bool) -> Option<([i32; 3], (i32, i32))> {
        let si = self.structs.iter().position(|s| s.key == structure)?;
        self.locate_any(dim, &[si], x, z, radius, skip, None).map(|(p, c, _)| (p, c))
    }

    /// 構造物の名前（minecraft:village_plains など）の番号。無ければ入れない
    pub fn struct_ids(&self, keys: &[&str]) -> Vec<usize> {
        keys.iter().filter_map(|k| self.structs.iter().position(|s| s.key == *k)).collect()
    }

    /// locate_map の元。sis のどれかの構造物を探す（/locate structure。村は 5 種類のどれでもよい）。戻り値は (位置, 始まりのチャンク, 始まり)
    pub fn locate_any(&self, dim: &Dimension, sis: &[usize], x: i32, z: i32, radius: i32, skip: &dyn Fn(i32, i32) -> bool, deadline: Option<std::time::Instant>) -> Option<([i32; 3], (i32, i32), Arc<Start>)> {
        if self.off {
            return None;
        }
        let sets: Vec<usize> = (0..self.sets.len()).filter(|&i| self.sets[i].entries.iter().any(|e| sis.contains(&e.0)) && matches!(self.sets[i].placement, Placement::Random { .. })).collect();
        if sets.is_empty() {
            return None;
        }
        let (ox, oz) = (x.div_euclid(16), z.div_euclid(16));
        let dist = |p: [i32; 3]| {
            let (dx, dz) = ((p[0] - x) as f64, (p[2] - z) as f64);
            dx * dx + dz * dz
        };
        let mut best: Option<(([i32; 3], (i32, i32), Arc<Start>), f64)> = None;
        let max_rings = radius;
        let mut stop_at: Option<i32> = None;
        // BDS は Java と同じく、輪の中で最初に見つけた物を返し、その輪で止まる（BDS の /locate: 村 9/9・神殿 11/12・海底神殿 5/9・難破船 5/9。前の「いちばん近い物」は 神殿が 0/12 になる）
        let first_mode = true;
        for radius in 0..=radius.max(100) {
            let mut found = false;
            for &set in &sets {
                let Placement::Random { spacing, separation, triangular, salt, mt, .. } = self.sets[set].placement else { continue };
                // 間隔の狭い組（埋もれた宝・坑道）は輪を細かく刻むので、輪の数を多くして同じ広さを探す
                if spacing >= 8 && radius > max_rings {
                    continue;
                }
                let hit = {
                    let mut hit: Option<([i32; 3], (i32, i32), Arc<Start>)> = None;
                    for dx in -radius..=radius {
                        let xe = dx == -radius || dx == radius;
                        for dz in -radius..=radius {
                            if !(xe || dz == -radius || dz == radius) {
                                continue;
                            }
                            let (cx, cz) = self.potential(spacing, separation, triangular, salt, mt, ox + spacing * dx, oz + spacing * dz);
                            if skip(cx, cz) || deadline.is_some_and(|d| std::time::Instant::now() > d) {
                                continue;
                            }
                            if !self.is_structure_chunk(set, dim, cx, cz) {
                                continue;
                            }
                            // 本物の始まり（部品まで作る。重い）の前に、始まりのチャンクの真ん中のバイオームで落とす
                            let (mx, mz) = (cx * 16 + 8, cz * 16 + 8);
                            let my = dim.ocean_floor_height(mx, mz) - 1;
                            let b = biome_at(dim, mx, my, mz) as usize;
                            // 地下の構造物（古代都市・試練の間）は地表のバイオームでは決まらない
                            let underground = self.sets[set].key.contains("ancient") || self.sets[set].key.contains("trial");
                            if !underground && !self.sets[set].entries.iter().any(|e| sis.contains(&e.0) && self.structs[e.0].biomes.get(b).copied().unwrap_or(false)) {
                                continue;
                            }
                            if let Some(st) = self.start(set, dim, cx, cz) {
                                if sis.contains(&st.structure) {
                                    let l = self.sets[set].locate;
                                    let pp = [cx * 16 + l[0], l[1], cz * 16 + l[2]];
                                    if hit.is_none() || (spacing >= 8 && !first_mode && dist(pp) < dist(hit.as_ref().unwrap().0)) {
                                        hit = Some((pp, (cx, cz), st));
                                    }
                                }
                            }
                        }
                    }
                    hit
                };
                if let Some(p) = hit {
                    found = true;
                    let d = dist(p.0);
                    if best.as_ref().is_none_or(|b| d < b.1) {
                        best = Some((p, d));
                    }
                }
            }
            // Java は見つかった輪で止めるが、BDS は本当にいちばん近いものを返す（輪の角の遠い所に別の組の近い所がある）ので、あと 2 輪見る
            if found && stop_at.is_none() {
                stop_at = Some(if first_mode { radius } else { radius + 2 });
            }
            if stop_at.is_some_and(|e| radius >= e) {
                break;
            }
        }
        best.map(|b| b.0)
    }

    /// isStructureChunk（置き方だけ。バイオームは見ない）
    fn is_structure_chunk(&self, set: usize, dim: &Dimension, cx: i32, cz: i32) -> bool {
        match &self.sets[set].placement {
            Placement::Random { spacing, separation, triangular, salt, mt, frequency, freq, exclusion } => {
                if self.potential(*spacing, *separation, *triangular, *salt, *mt, cx, cz) != (cx, cz) {
                    return false;
                }
                if *frequency < 1.0 && !freq_ok(*freq, self.seed, *salt, cx, cz, *frequency) {
                    return false;
                }
                if let Some((other, n)) = exclusion {
                    if let Some(o) = self.sets.iter().position(|s| &s.key == other) {
                        for x in cx - n..=cx + n {
                            for z in cz - n..=cz + n {
                                if self.is_structure_chunk(o, dim, x, z) {
                                    return false;
                                }
                            }
                        }
                    }
                }
                true
            }
            Placement::Rings { .. } => self.ring_positions(set, dim, Some((cx, cz))).contains(&(cx, cz)),
        }
    }

    /// 要塞の輪の位置（ChunkGeneratorStructureState.generateRingPositions）。
    /// 輪の最初の位置と、バイオームで寄せる乱数の種は安く決まる（寄せた結果は次の輪に響かない）。寄せる探し（1 つ 0.2 秒ほど）は、
    /// 近くを作るときに 1 つずつする（near が Some なら、最初の位置がそこから 16 チャンク以内のものだけ）
    pub fn ring_positions(&self, set: usize, dim: &Dimension, near: Option<(i32, i32)>) -> Vec<(i32, i32)> {
        let Placement::Rings { preferred, .. } = &self.sets[set].placement else { return vec![] };
        let rings = self.ring_seeds(set);
        let mut out = vec![];
        for rg in rings {
            if let Some((x, z)) = near {
                if (rg.init.0 - x).abs() > 16 || (rg.init.1 - z).abs() > 16 {
                    continue;
                }
            }
            let p = *rg.resolved.get_or_init(|| {
                let mut ctx = Ctx::new(&dim.graph, 1 << 28, 1 << 28, dim.min_y, dim.noise_height);
                let mut fork = Legacy::new(rg.fork);
                let (ix, iz) = rg.init;
                match find_biome_horizontal(dim, &mut ctx, (ix << 4) + 8, 0, (iz << 4) + 8, 112, preferred, &mut fork) {
                    Some((bx, bz)) => (bx >> 4, bz >> 4),
                    None => (ix, iz),
                }
            });
            out.push(p);
        }
        out
    }

    fn ring_seeds(&self, set: usize) -> &[Ring] {
        self.rings.get_or_init(|| {
            let Placement::Rings { distance, count, spread, .. } = &self.sets[set].placement else { return vec![] };
            let (distance, count) = (*distance, *count);
            let mut spread = *spread;
            let mut r = Legacy::new(self.seed);
            let mut angle = r.next_double() * std::f64::consts::PI * 2.0;
            let (mut pos_in_circle, mut circle) = (0, 0);
            let mut out = vec![];
            for i in 0..count {
                let dist = (4 * distance + distance * circle * 6) as f64 + (r.next_double() - 0.5) * (distance as f64 * 2.5);
                let ix = java_round(angle.cos() * dist) as i32;
                let iz = java_round(angle.sin() * dist) as i32;
                out.push(Ring { init: (ix, iz), fork: r.next_long(), resolved: OnceLock::new() });
                angle += std::f64::consts::PI * 2.0 / spread as f64;
                pos_in_circle += 1;
                if pos_in_circle == spread {
                    circle += 1;
                    pos_in_circle = 0;
                    spread += 2 * spread / (circle + 1);
                    spread = spread.min(count - i);
                    angle += r.next_double() * std::f64::consts::PI * 2.0;
                }
            }
            out
        })
    }

    /// 要塞の輪の最初の位置（バイオームで寄せる前）。試験用
    pub fn ring_starts(&self) -> Vec<(i32, i32)> {
        let Some(set) = self.sets.iter().position(|s| matches!(s.placement, Placement::Rings { .. })) else { return vec![] };
        self.ring_seeds(set).iter().map(|r| r.init).collect()
    }

    /// 要塞の場所（エンダーアイの行き先）。[x, y, z]（ポータルの部屋の枠の真ん中）
    pub fn strongholds(&self, dim: &Dimension) -> Vec<([i32; 3], (i32, i32))> {
        let Some(set) = self.sets.iter().position(|s| matches!(s.placement, Placement::Rings { .. })) else { return vec![] };
        let pos: Vec<(i32, i32)> = self.ring_positions(set, dim, None);
        let mut out = vec![];
        for (cx, cz) in pos {
            if let Some(s) = self.start(set, dim, cx, cz) {
                if let Some(p) = s.pieces.iter().find_map(|p| stronghold::portal_center(p.as_ref())) {
                    out.push((p, (cx, cz)));
                }
            }
        }
        out
    }

    /// チャンク (cx, cz) を始まりとする、組 set の構造物（無ければ None）。覚えておく
    /// 調べる道具用: チャンク (x0,z0)〜(x1,z1) に始まりがある構造物（置き方が Random の組だけ）。
    /// (構造物の名前, 始まりのチャンク, 部品の名前)
    pub fn starts_in(&self, dim: &Dimension, x0: i32, z0: i32, x1: i32, z1: i32, only: Option<&str>) -> Vec<(String, (i32, i32), Vec<String>)> {
        let mut out = vec![];
        for set in 0..self.sets.len() {
            if only.is_some_and(|w| !self.sets[set].entries.iter().any(|e| self.structs[e.0].key.contains(w))) {
                continue;
            }
            let Placement::Random { spacing, separation, triangular, salt, mt, .. } = self.sets[set].placement else { continue };
            let mut seen = std::collections::HashSet::new();
            for gx in x0.div_euclid(spacing)..=x1.div_euclid(spacing) {
                for gz in z0.div_euclid(spacing)..=z1.div_euclid(spacing) {
                    let (cx, cz) = self.potential(spacing, separation, triangular, salt, mt, gx * spacing, gz * spacing);
                    if cx < x0 || cx > x1 || cz < z0 || cz > z1 || !seen.insert((cx, cz)) {
                        continue;
                    }
                    if let Some(st) = self.start(set, dim, cx, cz) {
                        out.push((self.structs[st.structure].key.clone(), (cx, cz), st.pieces.iter().map(|p| p.label()).collect()));
                    }
                }
            }
        }
        out
    }

    fn start(&self, set: usize, dim: &Dimension, cx: i32, cz: i32) -> Option<Arc<Start>> {
        let key = (set, cx, cz);
        if let Some(v) = self.cache.lock().unwrap().map.get(&key) {
            return v.clone();
        }
        let v = self.make_start(set, dim, cx, cz).map(Arc::new);
        let mut c = self.cache.lock().unwrap();
        if c.map.insert(key, v.clone()).is_none() {
            c.order.push_back(key);
            while c.order.len() > 4096 {
                if let Some(k) = c.order.pop_front() {
                    c.map.remove(&k);
                }
            }
        }
        v
    }

    /// ChunkGenerator.createStructures の 1 つの組
    fn make_start(&self, set: usize, dim: &Dimension, cx: i32, cz: i32) -> Option<Start> {
        if !self.is_structure_chunk(set, dim, cx, cz) {
            return None;
        }
        let entries = &self.sets[set].entries;
        if entries.len() == 1 {
            return self.try_structure(entries[0].0, dim, cx, cz);
        }
        let mut opts: Vec<(usize, i32)> = entries.clone();
        let mut r = large_feature_rand(self.seed, cx, cz);
        let mut total: i32 = opts.iter().map(|o| o.1).sum();
        while !opts.is_empty() {
            let mut choice = r.next_int(total);
            let mut idx = 0;
            for o in &opts {
                choice -= o.1;
                if choice < 0 {
                    break;
                }
                idx += 1;
            }
            let idx = idx.min(opts.len() - 1);
            let (s, w) = opts[idx];
            if let Some(st) = self.try_structure(s, dim, cx, cz) {
                return Some(st);
            }
            opts.remove(idx);
            total -= w;
        }
        None
    }

    /// Structure.generate（作れない種類は None）
    fn try_structure(&self, s: usize, dim: &Dimension, cx: i32, cz: i32) -> Option<Start> {
        let st = &self.structs[s];
        // isValidBiome: 始まりの位置（findGenerationPoint）のバイオーム。部品はそのあとで作る
        let ok = |p: [i32; 3]| st.biomes.get(biome_at(dim, p[0], p[1], p[2]) as usize).copied().unwrap_or(false);
        let pieces = match st.kind {
            Kind::Stronghold => {
                if !ok([cx * 16, 0, cz * 16]) {
                    return None;
                }
                stronghold::generate(self.seed, cx, cz, self.sea_level, self.min_y)
            }
            Kind::Mineshaft(mesa) => {
                let (pieces, stub) = mineshaft::generate(self.seed, cx, cz, mesa, self.sea_level, self.min_y, dim, self.mineshaft_blocking.clone());
                if !ok(stub) {
                    return None;
                }
                pieces
            }
            Kind::Scattered(t) => {
                let index = self.by_step[st.step].iter().position(|&i| i == s).unwrap_or(0);
                let g = scattered::Gen { seed: self.seed, cx, cz, sea_level: self.sea_level, min_y: self.min_y, dim, json: &st.json, fseed: scattered::feature_seed(self.seed, cx, cz, index, st.step), index, step: st.step };
                let (pieces, stub) = scattered::generate(t, &g)?;
                if !ok(stub) {
                    return None;
                }
                pieces
            }
            Kind::Monument => {
                // getBiomesWithin(チャンクの 9, 海面, 9, 29) がすべて囲むバイオーム
                let (x, y, z) = (cx * 16 + 9, self.sea_level, cz * 16 + 9);
                let mut ctx = Ctx::new(&dim.graph, 1 << 28, 1 << 28, dim.min_y, dim.noise_height);
                for qz in (z - 29) >> 2..=(z + 29) >> 2 {
                    for qx in (x - 29) >> 2..=(x + 29) >> 2 {
                        for qy in (y - 29) >> 2..=(y + 29) >> 2 {
                            if !self.monument_around.get(biome_q(dim, &mut ctx, qx, qy, qz) as usize).copied().unwrap_or(false) {
                                return None;
                            }
                        }
                    }
                }
                // onTopOfChunkCenter(OCEAN_FLOOR_WG)
                let (mx, mz) = (cx * 16 + 8, cz * 16 + 8);
                if !ok([mx, dim.ocean_floor_height(mx, mz) - 1, mz]) {
                    return None;
                }
                let mut r = large_feature_rand(self.seed, cx, cz);
                let dir = Dir::random(&mut r);
                let b = monument::Building::new(&mut r, cx * 16 - 29, cz * 16 - 29, dir, self.sea_level);
                vec![Box::new(b) as Box<dyn Piece>]
            }
            Kind::Mansion => {
                let (x, z) = (cx * 16 + 7, cz * 16 + 7);
                let mut r = large_feature_rand(self.seed, cx, cz);
                let rot = r.next_int(4) as u8;
                let y = endcity::start_y(dim, x, z, rot);
                if y < 60 || !ok([x, y, z]) {
                    return None;
                }
                mansion::generate(&mut r, [x, y, z], rot)
            }
            Kind::EndCity => {
                let (x, z) = (cx * 16 + 7, cz * 16 + 7);
                let mut r = large_feature_rand(self.seed, cx, cz);
                let rot = r.next_int(4) as u8;
                let y = endcity::start_y(dim, x, z, rot);
                if y < 60 || !ok([x, y, z]) {
                    return None;
                }
                endcity::generate(&mut r, [x, y, z], rot)
            }
            Kind::Fortress => {
                // 始まりの位置（チャンクの角, 64）のバイオーム
                if !ok([cx * 16, 64, cz * 16]) {
                    return None;
                }
                fortress::generate(self.seed, cx, cz)
            }
            Kind::Jigsaw => jigsaw::generate(&self.jigsaw, &st.key, self.seed, cx, cz, dim, &ok)?,
            Kind::Other => return None,
        };
        Start::new(s, (cx, cz), pieces)
    }

    /// チャンクにかかる構造物（StructureManager.startsForStructure: 8 チャンク以内の始まりで、全体の箱がチャンクにかかるもの）
    /// 始まりの構造物の名前（調べる道具用）
    pub fn key_of(&self, s: &Start) -> &str {
        &self.structs[s.structure].key
    }

    pub fn starts_in_chunk(&self, dim: &Dimension, cx: i32, cz: i32) -> Vec<Arc<Start>> {
        self.starts_in_chunk_of(dim, cx, cz, &|_| true)
    }

    /// starts_in_chunk のうち、want に合う構造物（minecraft:monument など）だけ。それを含まない組は見ない。
    /// 本体のスレッドで「ここは海底神殿か」を聞くのに全部の組を見ると、近くの要塞の輪の位置（バイオーム探し）・試練の間・
    /// 古代都市などの部品まで初めての所で組み立て、1 回で数百 ms〜4 秒止まる（12/23 試験鯖・資源鯖の「湧く」）。組どうしは影響しないので結果は同じ
    pub fn starts_in_chunk_of(&self, dim: &Dimension, cx: i32, cz: i32, want: &dyn Fn(&str) -> bool) -> Vec<Arc<Start>> {
        if self.off {
            return vec![];
        }
        let (bx0, bz0) = (cx * 16, cz * 16);
        let mut out = vec![];
        for (si, set) in self.sets.iter().enumerate() {
            if !set.entries.iter().any(|e| want(&self.structs[e.0].key)) {
                continue;
            }
            let mut cands: Vec<(i32, i32)> = vec![];
            match &set.placement {
                Placement::Random { spacing, separation, triangular, salt, mt, .. } => {
                    let (g0, g1) = ((cx - 8).div_euclid(*spacing), (cx + 8).div_euclid(*spacing));
                    let (h0, h1) = ((cz - 8).div_euclid(*spacing), (cz + 8).div_euclid(*spacing));
                    for gx in g0..=g1 {
                        for gz in h0..=h1 {
                            let p = self.potential(*spacing, *separation, *triangular, *salt, *mt, gx * spacing, gz * spacing);
                            if (p.0 - cx).abs() <= 8 && (p.1 - cz).abs() <= 8 {
                                cands.push(p);
                            }
                        }
                    }
                }
                Placement::Rings { .. } => {
                    for p in self.ring_positions(si, dim, Some((cx, cz))) {
                        if (p.0 - cx).abs() <= 8 && (p.1 - cz).abs() <= 8 {
                            cands.push(p);
                        }
                    }
                }
            }
            for (x, z) in cands {
                if let Some(s) = self.start(si, dim, x, z) {
                    if s.bb.intersects_xz(bx0, bz0, bx0 + 15, bz0 + 15) && want(self.key_of(&s)) {
                        out.push(s);
                    }
                }
            }
        }
        out
    }

    /// 段 step の構造物を置く（applyBiomeDecoration の構造物の部分）。dseed は装飾の種
    pub fn place_step(&self, step: usize, lv: &mut dyn Level, starts: &[Arc<Start>], chunk: BB, dseed: i64, r: &mut Wg) {
        if starts.is_empty() {
            return;
        }
        let Some(list) = self.by_step.get(step) else { return };
        for (index, &s) in list.iter().enumerate() {
            let mine: Vec<&Arc<Start>> = starts.iter().filter(|st| st.structure == s).collect();
            if mine.is_empty() {
                continue;
            }
            r.set_seed(dseed.wrapping_add(index as i64).wrapping_add(10000 * step as i64));
            for st in mine {
                st.place(lv, &self.states, r, chunk);
            }
        }
    }

    /// Beardifier.forStructuresInChunk（地形を構造物に合わせる。無ければ None）
    pub fn beard(&self, dim: &Dimension, cx: i32, cz: i32) -> Option<Beard> {
        let starts = self.starts_in_chunk(dim, cx, cz);
        let (bx0, bz0) = (cx * 16, cz * 16);
        let mut rigids = vec![];
        let mut junctions = vec![];
        let mut any: Option<BB> = None;
        for s in &starts {
            let adapt = self.structs[s.structure].adapt;
            if adapt == Adapt::None {
                continue;
            }
            for p in &s.pieces {
                let bb = p.core().bb;
                if bb.intersects_xz(bx0 - 12, bz0 - 12, bx0 + 15 + 12, bz0 + 15 + 12) {
                    if let Some(delta) = p.rigid_ground_delta() {
                        rigids.push((bb, adapt, delta));
                        any = Some(any.map_or(bb, |a| a.encapsulate(&bb)));
                    }
                    for [jx, jy, jz] in p.junctions() {
                        if jx > bx0 - 12 && jz > bz0 - 12 && jx < bx0 + 15 + 12 && jz < bz0 + 15 + 12 {
                            junctions.push([jx, jy, jz]);
                            let jb = BB::new(jx, jy, jz, jx, jy, jz);
                            any = Some(any.map_or(jb, |a| a.encapsulate(&jb)));
                        }
                    }
                }
            }
        }
        let affected = any?.inflate(24);
        Some(Beard { rigids, junctions, affected })
    }
}

fn freq_ok(f: Freq, seed: i64, salt: i32, cx: i32, cz: i32, p: f32) -> bool {
    match f {
        // probabilityReducer: setLargeFeatureWithSalt(seed, salt, x, z)（引数の順は Java のまま）
        Freq::Default => salted_rand(seed, salt, cx, cz).next_float() < p,
        Freq::Legacy1 => {
            let (x, z) = (cx >> 4, cz >> 4);
            let mut r = Legacy::new((x ^ (z << 4)) as i64 ^ seed);
            r.next_i32();
            r.next_int((1.0 / p) as i32) == 0
        }
        Freq::Legacy2 => salted_rand(seed, cx, cz, 10387320).next_float() < p,
        Freq::Legacy3 => large_feature_rand(seed, cx, cz).next_double() < p as f64,
    }
}

/// Math.round(double)
fn java_round(v: f64) -> i64 {
    (v + 0.5).floor() as i64
}

/// その位置のバイオーム（getNoiseBiome(QuartPos.fromBlock(x), ...)）
pub fn biome_at(dim: &Dimension, x: i32, y: i32, z: i32) -> u16 {
    let mut ctx = Ctx::new(&dim.graph, 1 << 28, 1 << 28, dim.min_y, dim.noise_height);
    biome_q(dim, &mut ctx, x >> 2, y >> 2, z >> 2)
}

/// 点ごとのバイオーム（同じ Ctx を使い回す。探検家の地図の下書き maps.rs 用）
pub fn biomes_at(dim: &Dimension, y: i32, pts: &[(i32, i32)]) -> Vec<u16> {
    let mut ctx = Ctx::new(&dim.graph, 1 << 28, 1 << 28, dim.min_y, dim.noise_height);
    pts.iter().map(|&(x, z)| biome_q(dim, &mut ctx, x >> 2, y >> 2, z >> 2)).collect()
}

fn biome_q(dim: &Dimension, ctx: &mut Ctx, qx: i32, qy: i32, qz: i32) -> u16 {
    if dim.end {
        let mut out = vec![];
        let mut scratch = vec![];
        dim.biome_column(ctx, qx << 2, qz << 2, &mut out, &mut scratch);
        return out.first().copied().unwrap_or(0);
    }
    let r = dim.roots;
    let (bx, by, bz) = (qx << 2, qy << 2, qz << 2);
    let climate = [
        q(ctx.eval(r.temperature, bx, by, bz)),
        q(ctx.eval(r.vegetation, bx, by, bz)),
        q(ctx.eval(r.continents, bx, by, bz)),
        q(ctx.eval(r.erosion, bx, by, bz)),
        q(ctx.eval(r.ridges, bx, by, bz)),
    ];
    let depth = [q(ctx.eval(r.depth, bx, by, bz))];
    let mut out = vec![];
    let mut scratch = vec![];
    dim.biomes.column(climate, &depth, &mut out, &mut scratch);
    out[0]
}

/// BiomeSource.findBiomeHorizontal（findClosest なし・1 ずつ）。合う所から乱数で 1 つ選ぶ
#[allow(clippy::too_many_arguments)]
fn find_biome_horizontal(dim: &Dimension, ctx: &mut Ctx, x: i32, y: i32, z: i32, radius: i32, ok: &[bool], r: &mut Legacy) -> Option<(i32, i32)> {
    let (ncx, ncz, nr, ny) = (x >> 2, z >> 2, radius >> 2, y >> 2);
    let mut result = None;
    let mut found = 0;
    for dz in -nr..=nr {
        for dx in -nr..=nr {
            let (nx, nz) = (ncx + dx, ncz + dz);
            let b = biome_q(dim, ctx, nx, ny, nz);
            if ok.get(b as usize).copied().unwrap_or(false) {
                if result.is_none() || r.next_int(found + 1) == 0 {
                    result = Some((nx << 2, nz << 2));
                }
                found += 1;
            }
        }
    }
    result
}

// ---- 地形を構造物に合わせる（Beardifier） ----

pub struct Beard {
    rigids: Vec<(BB, Adapt, i32)>,
    junctions: Vec<[i32; 3]>,
    pub affected: BB,
}

fn beard_kernel() -> &'static [f32] {
    static K: OnceLock<Vec<f32>> = OnceLock::new();
    K.get_or_init(|| {
        let mut k = vec![0f32; 24 * 24 * 24];
        for zi in 0..24 {
            for xi in 0..24 {
                for yi in 0..24 {
                    let (dx, dy, dz) = ((xi - 12) as f64, (yi - 12) as f64 + 0.5, (zi - 12) as f64);
                    let d2 = dx * dx + dy * dy + dz * dz;
                    k[(zi * 24 * 24 + xi * 24 + yi) as usize] = (-d2 / 16.0).exp() as f32;
                }
            }
        }
        k
    })
}

/// Mth.fastInvSqrt
fn fast_inv_sqrt(x: f64) -> f64 {
    let xhalf = 0.5 * x;
    let mut i = x.to_bits() as i64;
    i = 6910469410427058090 - (i >> 1);
    let mut x = f64::from_bits(i as u64);
    x *= 1.5 - xhalf * x * x;
    x
}

fn bury(dx: f32, dy: f32, dz: f32) -> f32 {
    let d2 = dx * dx + dy * dy + dz * dz;
    if d2 >= 36.0 { 0.0 } else { 1.0 - d2.sqrt() / 6.0 }
}

fn beard_c(dx: i32, dy: i32, dz: i32, to_ground: i32) -> f32 {
    let (xi, yi, zi) = (dx + 12, dy + 12, dz + 12);
    if !((0..24).contains(&xi) && (0..24).contains(&yi) && (0..24).contains(&zi)) {
        return 0.0;
    }
    let dyo = to_ground as f32 + 0.5;
    let d2 = (dx * dx) as f32 + dyo * dyo + (dz * dz) as f32;
    let v = -dyo * fast_inv_sqrt((d2 / 2.0) as f64) as f32 / 2.0;
    v * beard_kernel()[(zi * 24 * 24 + xi * 24 + yi) as usize]
}

impl Beard {
    /// sampleValue（範囲の外は 0）
    pub fn sample(&self, x: i32, y: i32, z: i32) -> f32 {
        if !self.affected.inside(x, y, z) {
            return 0.0;
        }
        let mut v = 0f32;
        for &(bb, adapt, delta) in &self.rigids {
            let dx = 0.max((bb.x0 - x).max(x - bb.x1));
            let dz = 0.max((bb.z0 - z).max(z - bb.z1));
            let ground = bb.y0 + delta;
            let to_ground = y - ground;
            let dy = match adapt {
                Adapt::None => 0,
                Adapt::Bury | Adapt::BeardThin => to_ground,
                Adapt::BeardBox => 0.max((ground - y).max(y - bb.y1)),
                Adapt::Encapsulate => 0.max((bb.y0 - y).max(y - bb.y1)),
            };
            v += match adapt {
                Adapt::None => 0.0,
                Adapt::Bury => bury(dx as f32, dy as f32 / 2.0, dz as f32),
                Adapt::BeardThin | Adapt::BeardBox => beard_c(dx, dy, dz, to_ground) * 0.8,
                Adapt::Encapsulate => bury(dx as f32 / 2.0, dy as f32 / 2.0, dz as f32 / 2.0) * 0.8,
            };
        }
        for &[jx, jy, jz] in &self.junctions {
            let (dx, dy, dz) = (x - jx, y - jy, z - jz);
            v += beard_c(dx, dy, dz, dy) * 0.4;
        }
        v
    }
    /// 箱 [y0, y1] の柱 (x0..x1, z0..z1) にかかるか
    pub fn touches(&self, x0: i32, y0: i32, z0: i32, x1: i32, y1: i32, z1: i32) -> bool {
        self.affected.intersects(&BB { x0, y0, z0, x1, y1, z1 })
    }
}
