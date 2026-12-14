//! 置く向き・置ける場所・隣に合わせて変わる形（階段の角・柵/板ガラス/塀のつながり）・支えが無くなったら壊れるもの。
//! 手本は dragonfly の block/*.go の UseOnBlock・NeighbourUpdateTick・DeriveState（MIT）。
//! 面の番号は統合版と同じ（0 下・1 上・2 北・3 南・4 西・5 東）。

use super::state::{self, V};
use crate::game::session::Shared;
use crate::proto::nbt::{Compound, Value};
use crate::world::source::KwfWorld;

/// 水平の向き（dragonfly の cube.Direction と同じ番号: 北 0・南 1・西 2・東 3）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    N = 0,
    S = 1,
    W = 2,
    E = 3,
}

impl Dir {
    pub const ALL: [Dir; 4] = [Dir::N, Dir::E, Dir::S, Dir::W];

    /// プレイヤーの向いている方角（yaw。dragonfly の Rotation.Direction）。
    pub fn from_yaw(yaw: f32) -> Dir {
        let mut y = (yaw + 180.0).rem_euclid(360.0) - 180.0;
        if y == -180.0 {
            y = 180.0;
        }
        if y > 45.0 && y <= 135.0 {
            Dir::W
        } else if y > -45.0 && y <= 45.0 {
            Dir::S
        } else if y > -135.0 && y <= -45.0 {
            Dir::E
        } else {
            Dir::N
        }
    }
    pub fn from_i(i: i32) -> Dir {
        match i & 3 {
            0 => Dir::N,
            1 => Dir::S,
            2 => Dir::W,
            _ => Dir::E,
        }
    }
    /// 面から（上下は北）
    pub fn from_face(f: u8) -> Dir {
        match f {
            3 => Dir::S,
            4 => Dir::W,
            5 => Dir::E,
            _ => Dir::N,
        }
    }
    pub fn from_name(s: &str) -> Option<Dir> {
        Some(match s {
            "north" => Dir::N,
            "south" => Dir::S,
            "west" => Dir::W,
            "east" => Dir::E,
            _ => return None,
        })
    }
    pub fn opposite(self) -> Dir {
        match self {
            Dir::N => Dir::S,
            Dir::S => Dir::N,
            Dir::W => Dir::E,
            Dir::E => Dir::W,
        }
    }
    pub fn right(self) -> Dir {
        match self {
            Dir::N => Dir::E,
            Dir::E => Dir::S,
            Dir::S => Dir::W,
            Dir::W => Dir::N,
        }
    }
    pub fn left(self) -> Dir {
        match self {
            Dir::N => Dir::W,
            Dir::E => Dir::N,
            Dir::S => Dir::E,
            Dir::W => Dir::S,
        }
    }
    pub fn face(self) -> u8 {
        self as u8 + 2
    }
    pub fn name(self) -> &'static str {
        match self {
            Dir::N => "north",
            Dir::S => "south",
            Dir::W => "west",
            Dir::E => "east",
        }
    }
    /// 統合版の "direction"（南 0・西 1・北 2・東 3。dragonfly の horizontalDirection）
    pub fn horizontal(self) -> i32 {
        match self {
            Dir::S => 0,
            Dir::W => 1,
            Dir::N => 2,
            Dir::E => 3,
        }
    }
    pub fn from_horizontal(v: i32) -> Dir {
        match v & 3 {
            0 => Dir::S,
            1 => Dir::W,
            2 => Dir::N,
            _ => Dir::E,
        }
    }
}

pub const FACE_NAMES: [&str; 6] = ["down", "up", "north", "south", "west", "east"];

pub fn opposite_face(f: u8) -> u8 {
    f ^ 1
}

pub fn face_axis(f: u8) -> char {
    match f {
        0 | 1 => 'y',
        2 | 3 => 'z',
        _ => 'x',
    }
}

pub fn side(p: [i32; 3], f: u8) -> [i32; 3] {
    match f {
        0 => [p[0], p[1] - 1, p[2]],
        1 => [p[0], p[1] + 1, p[2]],
        2 => [p[0], p[1], p[2] - 1],
        3 => [p[0], p[1], p[2] + 1],
        4 => [p[0] - 1, p[1], p[2]],
        _ => [p[0] + 1, p[1], p[2]],
    }
}

/// 16 方位（看板・旗・頭。dragonfly の Orientation）
pub fn orientation(yaw: f32) -> i32 {
    ((yaw.rem_euclid(360.0) / 22.5).round() as i32).rem_euclid(16)
}

/// ワールドを読むための小さな道具。
pub struct Ctx<'a> {
    pub shared: &'a Shared,
    pub w: &'a KwfWorld,
}

impl<'a> Ctx<'a> {
    pub fn new(shared: &'a Shared) -> Option<Self> {
        Some(Self { shared, w: shared.world()? })
    }
    pub fn get(&self, p: [i32; 3]) -> u32 {
        let s = self.shared;
        if !crate::world::terrain_gen::y_in(p[1]) {
            return s.air;
        }
        self.w.block_at(p, &s.blocks, s.air, s.fallback_block).unwrap_or(s.air)
    }
    /// そのマスに水があるか（第 1 層の水・流れる水・海草などの水の中の植物、または第 2 層の水＝水を含むブロック）
    pub fn has_water(&self, p: [i32; 3]) -> bool {
        let s = self.shared;
        if !crate::world::terrain_gen::y_in(p[1]) {
            return false;
        }
        let Some((l0, l1)) = self.w.layers_at(p, &s.blocks, s.air, s.fallback_block) else { return false };
        let water = |r: u32| matches!(self.name(r), "water" | "flowing_water");
        water(l0) || water(l1) || matches!(self.name(l0), "seagrass" | "kelp" | "bubble_column")
    }
    pub fn name(&self, rid: u32) -> &'a str {
        state::short(&self.shared.blocks, rid)
    }
    pub fn is_air(&self, rid: u32) -> bool {
        rid == self.shared.air
    }
    /// その面が固いか（dragonfly の Model().FaceSolid）
    pub fn solid(&self, p: [i32; 3], face: u8) -> bool {
        let rid = self.get(p);
        self.solid_rid(rid, face)
    }
    pub fn solid_rid(&self, rid: u32, face: u8) -> bool {
        if self.is_air(rid) {
            return false;
        }
        if self.shared.tables.blocks.get(&rid).map(|b| b.solid[face as usize]).unwrap_or(true) {
            return true;
        }
        // 伸びたピストンの頭は支えになる（BDS 1.26.70.3: ろうそく・レール・カーペット・カカオを押し上げても壊れない。
        // 12/10 までは支えにならず、押した先で壊れていた）
        // （上向きの頭の上の面だけ。横の面は支えにならない: 横に付いた松明・レバー・はしご・ボタンは落ちる）
        face == 1 && self.name(rid).ends_with("piston_arm_collision") && super::state::get_i(&self.shared.blocks, rid, "facing_direction") == Some(1)
    }
    pub fn replaceable(&self, p: [i32; 3]) -> bool {
        if !crate::world::terrain_gen::y_in(p[1]) {
            return false;
        }
        let rid = self.get(p);
        // 雪の層は、満たない（height 0〜6）あいだは置き換えられる（BDS 1.26.70.3: 石を雪の層の上面・横面に使うと雪の所に置く。
        // 8 枚そろった height 7 は置き換えない。12/14: 前は上に置いて二段になり、画面だけ置き換わったまま壊しても落ちなかった）
        if self.name(rid) == "snow_layer" {
            return self.i(rid, "height").is_some_and(|h| h < 7);
        }
        self.is_air(rid) || self.shared.tables.blocks.get(&rid).is_some_and(|b| b.replaceable)
    }
    /// 6 面とも固いか
    fn full(&self, rid: u32) -> bool {
        (0..6).all(|f| self.solid_rid(rid, f))
    }
    /// 光を通さないか（diffuse が無い＝ふつうの不透明ブロック、または 15）
    fn opaque(&self, rid: u32) -> bool {
        !self.is_air(rid) && self.shared.tables.blocks.get(&rid).map(|b| b.diffuse.unwrap_or(15) == 15).unwrap_or(true)
    }
    pub(super) fn i(&self, rid: u32, k: &str) -> Option<i32> {
        state::get_i(&self.shared.blocks, rid, k)
    }
    pub(super) fn s(&self, rid: u32, k: &str) -> Option<&'a str> {
        state::get_s(&self.shared.blocks, rid, k)
    }
    pub(super) fn set(&self, rid: u32, ch: &[(&str, V)]) -> u32 {
        state::set(&self.shared.blocks, rid, ch)
    }
    fn of(&self, name: &str, ch: &[(&str, V)]) -> Option<u32> {
        state::of(&self.shared.blocks, &format!("minecraft:{name}"), ch)
    }
}

/// 右クリックで当てた情報
pub struct UseOn {
    pub pos: [i32; 3],
    pub face: u8,
    pub click: [f32; 3],
    pub yaw: f32,
    pub pitch: f32,
    /// 目の位置
    pub eye: [f32; 3],
}

/// 置く計画（置くブロック・ブロックエンティティ・看板を開くか）
#[derive(Default)]
pub struct Plan {
    pub sets: Vec<([i32; 3], u32)>,
    pub bes: Vec<([i32; 3], Compound)>,
    pub open_sign: Option<[i32; 3]>,
    /// 当たり判定を見ない（ドア・ベッドは自分の足元にも置ける）
    pub ignore_bbox: bool,
    /// 置いた音を替える（名前・位置・data）。同じブロックに足したとき（ろうそく・シーピクルス・カメの卵・雪）
    pub sound: Option<(&'static str, [f32; 3], i32)>,
}

/// 手に持つ物から置くブロック（ブロックでないアイテム＝ドア・看板・ベッド・種なども）。
pub fn block_for_item(shared: &Shared, item_name: &str, block_rid: u32) -> Option<u32> {
    let n = item_name.strip_prefix("minecraft:").unwrap_or(item_name);
    let b = &shared.blocks;
    let by = |s: &str| b.default_of(&format!("minecraft:{s}")).map(|x| x.network_hash);
    // 看板: oak_sign → standing_sign、dark_oak_sign → darkoak_standing_sign
    if let Some(w) = n.strip_suffix("_sign") {
        if !w.ends_with("_hanging") {
            let w = match w {
                "oak" => String::new(),
                "dark_oak" => "darkoak_".into(),
                o => format!("{o}_"),
            };
            return by(&format!("{w}standing_sign"));
        }
    }
    let mapped = match n {
        "banner" => Some("standing_banner"),
        "sugar_cane" => Some("reeds"),
        "redstone" => Some("redstone_wire"),
        "wheat_seeds" => Some("wheat"),
        "carrot" => Some("carrots"),
        "potato" => Some("potatoes"),
        "beetroot_seeds" => Some("beetroot"),
        "melon_seeds" => Some("melon_stem"),
        "pumpkin_seeds" => Some("pumpkin_stem"),
        "string" => Some("trip_wire"),
        "repeater" => Some("unpowered_repeater"),
        "comparator" => Some("unpowered_comparator"),
        "sweet_berries" => Some("sweet_berry_bush"),
        "cocoa_beans" => Some("cocoa"),
        "glow_berries" => Some("cave_vines"),
        "torchflower_seeds" => Some("torchflower_crop"),
        "pitcher_pod" => Some("pitcher_crop"),
        _ => None,
    };
    if let Some(m) = mapped {
        return by(m);
    }
    if block_rid != 0 {
        return Some(block_rid);
    }
    // 行動パックの block_placer（mc:rice_seed → mc:rice_crop など。block_rid の付いていない物）
    if item_name.contains(':') && !item_name.starts_with("minecraft:") {
        let r = shared.tables.item_block(item_name, 0);
        if r != 0 {
            return Some(r);
        }
    }
    // ドア・ベッド・大釜など、アイテムとブロックが同じ名前のもの
    by(n)
}

pub(super) fn is_door(n: &str) -> bool {
    n.ends_with("_door") || n == "wooden_door"
}

fn is_slab(n: &str) -> bool {
    n.ends_with("_slab") && !n.ends_with("double_slab")
}

/// 片方のハーフから、2 枚重ねのハーフの名前
fn double_slab(c: &Ctx, n: &str) -> Option<String> {
    let base = n.strip_suffix("_slab")?;
    let cand = format!("{base}_double_slab");
    c.shared.blocks.default_of(&format!("minecraft:{cand}")).map(|_| cand)
}

/// 置く計画を作る。置けなければ None。
pub fn plan(c: &Ctx, u: &UseOn, block: u32, item_meta: u32, item_nbt: Option<&Compound>) -> Option<Plan> {
    let blocks = &c.shared.blocks;
    let mut n = c.name(block).to_string();
    let dir = Dir::from_yaw(u.yaw);
    let clicked = c.get(u.pos);
    let mut out = Plan::default();

    // ハーフ: 同じハーフの上（下）に重ねると 2 枚に
    if is_slab(&n) {
        if let Some(dn) = double_slab(c, &n) {
            let cn = c.name(clicked);
            let top = c.s(clicked, "minecraft:vertical_half") == Some("top");
            if cn == n && ((u.face == 1 && !top) || (u.face == 0 && top)) {
                let r = c.of(&dn, &[("minecraft:vertical_half", V::S(if top { "top" } else { "bottom" }))])?;
                out.sets.push((u.pos, r));
                return Some(out);
            }
            let sp = side(u.pos, u.face);
            let sr = c.get(sp);
            if c.name(sr) == n && !c.replaceable(u.pos) {
                // 隣のマスに同じハーフがあるとき: 置くはずの半分（当てた面・当てた高さ）が空いている側なら 2 枚に、同じ側なら置けない
                // （12/13 前は当てた高さを見ずにいつも 2 枚にしていて、ハーフの横に当てるとフルブロックになった）
                let top = c.s(sr, "minecraft:vertical_half") == Some("top");
                let new_top = u.face == 0 || (u.click[1] > 0.5 && u.face != 1);
                if new_top == top {
                    return None;
                }
                let r = c.of(&dn, &[("minecraft:vertical_half", V::S(if top { "top" } else { "bottom" }))])?;
                out.sets.push((sp, r));
                return Some(out);
            }
        }
    }

    // 同じブロックに足す（BDS 1.26.70.3: ろうそく・シーピクルスは item.use.on＝置くはずだった所の中心・data は足した後の番号。
    // カメの卵は place＝そのブロックの中心・足した後の番号。雪は place＝そのブロックの中心・data は置く雪（height 0）の番号）。
    // いっぱいのときは、ふつうの置き方へ（ろうそく・シーピクルスの上には支えが無くて置けない）
    {
        let cn = c.name(clicked);
        let centre = |p: [i32; 3]| [p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5];
        let more = if cn != n {
            None
        } else if cn == "candle" || cn.ends_with("_candle") {
            c.i(clicked, "candles").filter(|&k| k < 3).map(|k| (c.set(clicked, &[("candles", V::I(k + 1))]), "item.use.on", side(u.pos, u.face), true))
        } else if cn == "sea_pickle" {
            c.i(clicked, "cluster_count").filter(|&k| k < 3).map(|k| (c.set(clicked, &[("cluster_count", V::I(k + 1))]), "item.use.on", side(u.pos, u.face), true))
        } else if cn == "turtle_egg" {
            let next = match c.s(clicked, "turtle_egg_count") {
                Some("one_egg") => Some("two_egg"),
                Some("two_egg") => Some("three_egg"),
                Some("three_egg") => Some("four_egg"),
                _ => None,
            };
            next.map(|k| (c.set(clicked, &[("turtle_egg_count", V::S(k))]), "place", u.pos, true))
        } else if matches!(cn, "leaf_litter" | "pink_petals" | "wildflowers") {
            // 落ち葉・ピンクの花びら・野の花は 4 枚まで足す（growth 0〜3。12/12 資源4: 1 つしか置けない・落ち葉が重なった）
            c.i(clicked, "growth").filter(|&k| k < 3).map(|k| (c.set(clicked, &[("growth", V::I(k + 1))]), "place", u.pos, false))
        } else if cn == "snow_layer" {
            c.i(clicked, "height").filter(|&k| k < 7).map(|k| (c.set(clicked, &[("height", V::I(k + 1))]), "place", u.pos, false))
        } else {
            None
        };
        if let Some((r, snd, at, new_data)) = more {
            out.sets.push((u.pos, r));
            out.ignore_bbox = true;
            out.sound = Some((snd, centre(at), if new_data { r as i32 } else { block as i32 }));
            return Some(out);
        }
    }

    // 置く場所（当てたブロックが草などなら、そこを置き換える。面は上とみなす）
    // スイレン・カエルの卵は水を当てても水の上に置く（水を置き換えない）
    let on_water = matches!(n.as_str(), "waterlily" | "frog_spawn") && matches!(c.name(clicked), "water" | "flowing_water");
    // 同じ物（4 枚そろった落ち葉など）は置き換えない（12/12 資源4: 落ち葉の上に落ち葉を使うと、変わらないまま無限に使えた）
    let same = c.name(clicked) == n.as_str();
    // 火（fire）に使っても何も置かない（BDS 1.26.70.3: 石を火の上面・横面に使うと、手の物は減らず何も置かれない。魂の火は置き換わる）
    if c.name(clicked) == "fire" {
        return None;
    }
    let (pos, face) = if c.replaceable(u.pos) && clicked != block && !on_water && !same {
        (u.pos, 1u8)
    } else {
        let mut s = side(u.pos, u.face);
        // 足場の上の面に足場を使うと、その柱のてっぺんに積む（BDS 1.26.70.3。横の面はふつうに隣へ置き、ふさがっていれば何もしない）
        if n == "scaffolding" && u.face == 1 && c.name(clicked) == "scaffolding" {
            let mut k = 0;
            while k < 64 && c.name(c.get(s)) == "scaffolding" {
                s[1] += 1;
                k += 1;
            }
        }
        if !c.replaceable(s) {
            return None;
        }
        (s, u.face)
    };
    let top_half = face == 0 || (u.click[1] > 0.5 && face != 1);
    let has = |k: &str| state::has(blocks, block, k);
    let mut rid = block;

    if super::speleothem::is(&n) {
        // 鍾乳石・つらら: 下面に当てたら下げる。置けない向きなら逆、どちらも駄目なら置けない（speleothem.rs）
        rid = super::speleothem::placed(c, pos, rid, face, false)?;
    } else if has("weirdo_direction") {
        // 階段: 向きはプレイヤーの向き、下面か上半分に当てたら逆さ
        rid = c.set(rid, &[("weirdo_direction", V::I(3 - dir as i32)), ("upside_down_bit", V::B(top_half))]);
    } else if is_slab(&n) {
        rid = c.set(rid, &[("minecraft:vertical_half", V::S(if top_half { "top" } else { "bottom" }))]);
    } else if super::rail::is_rail_name(&n) {
        // レール: 置く人の向きによらず南北。隣とのつながりは置いたあとに決める（rail.rs）
        rid = c.set(rid, &[("rail_direction", V::I(super::rail::INITIAL_SHAPE))]);
    } else if has("pillar_axis") {
        let a = match face_axis(face) {
            'x' => "x",
            'z' => "z",
            _ => "y",
        };
        rid = c.set(rid, &[("pillar_axis", V::S(a))]);
    } else if is_door(&n) {
        // ドア: 上面に置く・上も空いている・下の上面が固い。向きは他より 90 度ずれる（右回り）
        let up = side(pos, 1);
        if face != 1 || !c.replaceable(up) || !c.solid(side(pos, 0), 1) {
            return None;
        }
        let right = door_hinge_right(c, pos, dir);
        let base = c.set(rid, &[("minecraft:cardinal_direction", V::S(dir.right().name())), ("door_hinge_bit", V::B(right)), ("open_bit", V::B(false))]);
        out.sets.push((pos, c.set(base, &[("upper_block_bit", V::B(false))])));
        out.sets.push((up, c.set(base, &[("upper_block_bit", V::B(true))])));
        out.ignore_bbox = true;
        return Some(out);
    } else if n == "straw_bed" {
        // わらのベッド（1.26.50〜）: ふつうのベッドと同じ並び（足元側に置き、頭は向いている方の 1 マス先）。
        // 向きは minecraft:cardinal_direction・ブロックエンティティは無い・音は足元の角（BDS 1.26.70.3）
        let head = side(pos, dir.face());
        if !c.solid(side(pos, 0), 1) || !c.replaceable(head) || !c.solid(side(head, 0), 1) {
            return None;
        }
        let base = c.set(rid, &[("minecraft:cardinal_direction", V::S(dir.name())), ("occupied_bit", V::B(false))]);
        let foot = c.set(base, &[("head_piece_bit", V::B(false))]);
        out.sets.push((pos, foot));
        out.sets.push((head, c.set(base, &[("head_piece_bit", V::B(true))])));
        out.sound = Some(("place", [pos[0] as f32, pos[1] as f32, pos[2] as f32], foot as i32));
        // ふつうのベッドと違い、足元・頭のどちらかに人が立っていると置けない（BDS 1.26.70.3）
        return Some(out);
    } else if n == "bed" {
        // ベッド: 足元側に置き、頭は向いている方の 1 マス先
        let head = side(pos, dir.face());
        if !c.solid(side(pos, 0), 1) || !c.replaceable(head) || !c.solid(side(head, 0), 1) {
            return None;
        }
        let base = c.set(rid, &[("direction", V::I(dir.horizontal())), ("occupied_bit", V::B(false))]);
        out.sets.push((pos, c.set(base, &[("head_piece_bit", V::B(false))])));
        out.sets.push((head, c.set(base, &[("head_piece_bit", V::B(true))])));
        for p in [pos, head] {
            let mut be = Compound::new();
            be.insert("id", Value::String("Bed".into()));
            be.insert("color", Value::Byte(item_meta as i8));
            out.bes.push((p, be));
        }
        // 音は頭の側の角から（BDS 1.26.70.3）
        out.sound = Some(("place", [head[0] as f32, head[1] as f32, head[2] as f32], c.set(base, &[("head_piece_bit", V::B(false))]) as i32));
        out.ignore_bbox = true;
        return Some(out);
    } else if has("upper_block_bit") && n != "pale_moss_carpet" {
        // 2 マスの草花（ヒマワリ・ライラック・背の高い草など）。ペールモスのカーペットは状態を持つだけで 1 段（BDS 1.26.70.3）
        let up = side(pos, 1);
        if !c.replaceable(up) {
            return None;
        }
        out.sets.push((pos, c.set(rid, &[("upper_block_bit", V::B(false))])));
        out.sets.push((up, c.set(rid, &[("upper_block_bit", V::B(true))])));
        if !can_stay(c, pos, out.sets[0].1) {
            return None;
        }
        return Some(out);
    } else if has("torch_facing_direction") {
        // たいまつ: 当てた面の反対（支え）が固くなければ、ほかの面を探す
        if face == 0 {
            return None;
        }
        let mut f = face;
        let sup = side(pos, opposite_face(f));
        if !c.solid(sup, f) {
            let mut found = false;
            for i in [3u8, 4, 2, 5, 0] {
                if c.solid(side(pos, i), opposite_face(i)) {
                    f = opposite_face(i);
                    found = true;
                    break;
                }
            }
            if !found {
                return None;
            }
        }
        let facing = opposite_face(f); // 支えの方
        let v = if facing == 0 { "top" } else { FACE_NAMES[facing as usize] };
        rid = c.set(rid, &[("torch_facing_direction", V::S(v))]);
    } else if n.ends_with("standing_sign") || n == "standing_banner" {
        if face == 0 {
            return None;
        }
        if face == 1 {
            let o = (orientation(u.yaw) + 8) % 16;
            rid = c.set(rid, &[("ground_sign_direction", V::I(o))]);
        } else {
            let wall = if n == "standing_banner" { "wall_banner".to_string() } else { n.replace("standing_sign", "wall_sign") };
            rid = c.of(&wall, &[("facing_direction", V::I(face as i32))])?;
        }
        n = c.name(rid).to_string();
        if n.ends_with("_sign") {
            out.bes.push((pos, new_sign()));
            out.open_sign = Some(pos);
        } else {
            let mut be = Compound::new();
            be.insert("id", Value::String("Banner".into()));
            // 色は meta、模様（Patterns: Color・Pattern）と種類（Type 1 = 不吉な旗）はアイテムの tag から
            be.insert("Base", Value::Int(item_meta as i32));
            let pats = match item_nbt.and_then(|t| t.get("Patterns")) {
                Some(Value::List(_, l)) => l.clone(),
                _ => vec![],
            };
            be.insert("Patterns", Value::List(10, pats));
            be.insert("Type", Value::Int(item_nbt.and_then(|t| t.int("Type")).unwrap_or(0) as i32));
            out.bes.push((pos, be));
        }
    } else if n.ends_with("hanging_sign") {
        // 吊り看板: 下面に当てたら吊る（向きはプレイヤーの反対）、横の面なら壁に付ける
        if face == 1 {
            return None;
        }
        if face == 0 {
            let o = (orientation(u.yaw) + 8) % 16;
            rid = c.set(rid, &[("hanging", V::B(true)), ("attached_bit", V::B(false)), ("facing_direction", V::I(dir.opposite().face() as i32)), ("ground_sign_direction", V::I(o))]);
        } else {
            rid = c.set(rid, &[("hanging", V::B(false)), ("attached_bit", V::B(false)), ("facing_direction", V::I(Dir::from_face(face).right().face() as i32))]);
        }
        let mut be = new_sign();
        be.insert("id", Value::String("HangingSign".into()));
        out.bes.push((pos, be));
        out.open_sign = Some(pos);
    } else if n.ends_with("_button") {
        rid = c.set(rid, &[("facing_direction", V::I(face as i32)), ("button_pressed_bit", V::B(false))]);
    } else if n == "lever" {
        if !c.solid(side(pos, opposite_face(face)), face) {
            return None;
        }
        let mut v = FACE_NAMES[face as usize].to_string();
        if face <= 1 {
            v += if face_axis(dir.face()) == 'x' { "_east_west" } else { "_north_south" };
        }
        rid = c.set(rid, &[("lever_direction", V::S(&v)), ("open_bit", V::B(false))]);
    } else if n == "shelf_mushroom" {
        // 棚きのこ: ブロックの横の面にだけ付く。向きはクリックした面（BDS 1.26.70.3）
        if face <= 1 {
            return None;
        }
        rid = c.set(rid, &[("minecraft:cardinal_direction", V::S(FACE_NAMES[face as usize]))]);
    } else if n == "pale_hanging_moss" {
        // ペールの垂れ苔: 置いた物が先っぽ（tip）。上の苔は check_one の見直しで tip でなくなる
        rid = c.set(rid, &[("tip", V::B(true))]);
} else if n == "ladder" {
        if face <= 1 {
            return None;
        }
        let mut f = face;
        if !c.opaque(c.get(side(pos, opposite_face(f)))) {
            let mut found = false;
            for i in [3u8, 2, 5, 4] {
                if c.opaque(c.get(side(pos, i))) {
                    f = opposite_face(i);
                    found = true;
                    break;
                }
            }
            if !found {
                return None;
            }
        }
        rid = c.set(rid, &[("facing_direction", V::I(f as i32))]);
    } else if n.ends_with("trapdoor") {
        let facing = dir.opposite();
        rid = c.set(rid, &[("direction", V::I((facing as i32 - 3).abs())), ("upside_down_bit", V::B(top_half)), ("open_bit", V::B(false))]);
    } else if n.ends_with("fence_gate") {
        // BDS 1.26.70.3: 南を向いて置くと north（ほかの向きのあるブロックと同じで、手前を向く）
        rid = c.set(rid, &[("minecraft:cardinal_direction", V::S(dir.opposite().name())), ("open_bit", V::B(false))]);
    } else if n == "crafter" {
        // クラフター（BDS 1.26.70.3 で 294 場面を測った）: 前はディスペンサーと同じ（立つ位置で上/下、ほかは置いた人の方。
        // 見下ろす角度・クリックした面は見ない）。後ろ半分は、横向きなら up、上/下向きなら置いた人の方（向いている方の逆）
        let f = calculate_face(u, pos, dir);
        let o = if f <= 1 { format!("{}_{}", FACE_NAMES[f as usize], dir.opposite().name()) } else { format!("{}_up", FACE_NAMES[f as usize]) };
        rid = c.set(rid, &[("orientation", V::S(&o))]);
    } else if has("persistent_bit") {
        // 人が置いた葉は枯れない（BDS 1.26.70.3: 置いた葉は persistent_bit=1）
        rid = c.set(rid, &[("persistent_bit", V::B(true))]);
    } else if has("minecraft:cardinal_direction") {
        // アドオンの独自ブロック（placement_direction）は、プレイヤーの向いている方そのもの（BDS・クライアントの予測と同じ）
        // 焚き火は置いた人の向きそのまま（BDS 1.26.70.3: 南を向いて置くと south）
        // 調律されたスカルクセンサーは置いた人の方を向く（BDS 1.26.70.3: 北を向いて置くと south）
        let d = if n.contains(':') || n.ends_with("campfire") || n == "calibrated_sculk_sensor" {
            dir
        } else if n.contains("anvil") {
            dir.left()
        } else {
            dir.opposite()
        };
        rid = c.set(rid, &[("minecraft:cardinal_direction", V::S(d.name()))]);
    } else if n == "cocoa" {
        // カカオ: ジャングルの原木・木（皮をはいだ物も）の横だけ（BDS 1.26.70.3: オークは不可・上の面は不可）
        if face <= 1 || !matches!(c.name(c.get(side(pos, opposite_face(face)))), "jungle_log" | "jungle_wood" | "stripped_jungle_log" | "stripped_jungle_wood") {
            return None;
        }
        rid = c.set(rid, &[("direction", V::I(Dir::from_face(opposite_face(face)).horizontal())), ("age", V::I(0))]);
        // 自分の立っているマスにも置ける（BDS: 原木の前に立って、その原木の面に置けた）
        out.ignore_bbox = true;
    } else if n == "grindstone" {
        let (att, d) = match face {
            0 => ("hanging", dir.opposite()),
            1 => ("standing", dir.opposite()),
            f => ("side", Dir::from_face(f)),
        };
        rid = c.set(rid, &[("attachment", V::S(att)), ("direction", V::I(d.horizontal()))]);
    } else if n == "bell" {
        // 鐘: 統合版の direction は北 0・東 1・南 2・西 3（ほかのブロックと違う。Geyser の対応表で確かめた）。
        // 床・天井はプレイヤーの向き、壁は壁の方（Java の BellBlock）。両側に壁があれば multiple
        let bd = |d: Dir| match d { Dir::N => 0, Dir::E => 1, Dir::S => 2, Dir::W => 3 };
        let (att, d) = match face {
            0 => ("hanging", dir),
            1 => ("standing", dir),
            f => {
                let toward = Dir::from_face(opposite_face(f));
                let both = !c.replaceable(side(pos, f));
                (if both { "multiple" } else { "side" }, toward)
            }
        };
        rid = c.set(rid, &[("attachment", V::S(att)), ("direction", V::I(bd(d)))]);
    } else if has("direction") {
        rid = c.set(rid, &[("direction", V::I(dir.opposite().horizontal()))]);
    } else if has("facing_direction") {
        let f: i32 = if n.ends_with("glazed_terracotta") {
            dir.opposite().face() as i32
        } else if n == "hopper" {
            if face == 0 { 0 } else { opposite_face(face) as i32 }
        } else if n == "end_rod" {
            let mut f = face;
            let o = c.get(side(pos, opposite_face(face)));
            if c.name(o) == "end_rod" {
                let of = c.i(o, "facing_direction").unwrap_or(1) as u8;
                let of = if of <= 1 { of } else { opposite_face(of) };
                if of == face {
                    f = opposite_face(face);
                }
            }
            if f <= 1 { f as i32 } else { opposite_face(f) as i32 }
        } else if n.ends_with("_skull") || n.ends_with("_head") {
            if face == 0 {
                return None;
            }
            let mut be = Compound::new();
            be.insert("id", Value::String("Skull".into()));
            be.insert("SkullType", Value::Byte(-1));
            be.insert("DoingAnimation", Value::Byte(0));
            be.insert("MouthTickCount", Value::Int(0));
            let rot = if face == 1 { orientation(u.yaw) as f32 * 22.5 } else { 0.0 };
            be.insert("Rotation", Value::Float(rot));
            out.bes.push((pos, be));
            if face == 1 { 1 } else { face as i32 }
        } else if matches!(n.as_str(), "piston" | "sticky_piston") {
            // ピストンの facing_direction は横向きの番号がほかと逆（redstone/kind.rs の piston_state）。押す面はプレイヤーの方
            crate::game::redstone::kind::piston_state(calculate_face(u, pos, dir))
        } else if matches!(n.as_str(), "barrel" | "dispenser" | "dropper" | "command_block" | "chain_command_block" | "repeating_command_block") {
            calculate_face(u, pos, dir) as i32
        } else if matches!(n.as_str(), "frame" | "glow_frame") {
            if c.is_air(c.get(side(pos, opposite_face(face)))) {
                return None;
            }
            // 額縁のブロックエンティティ（空のときは id だけ。BDS 1.26.70.3。ItemDropChance・ItemRotation は物を入れたときから）
            let mut be = Compound::new();
            be.insert("id", Value::String(if n == "glow_frame" { "GlowItemFrame" } else { "ItemFrame" }.into()));
            out.bes.push((pos, be));
            face as i32
        } else {
            face as i32
        };
        rid = c.set(rid, &[("facing_direction", V::I(f))]);
    } else if has("minecraft:facing_direction") {
        // 観察者: 顔はプレイヤーから見て奥（見ている方）を向く
        let f = if n.contains(':') { calculate_face(u, pos, dir) } else { opposite_face(calculate_face(u, pos, dir)) };
        rid = c.set(rid, &[("minecraft:facing_direction", V::S(FACE_NAMES[f as usize]))]);
    } else if has("minecraft:block_face") {
        rid = c.set(rid, &[("minecraft:block_face", V::S(FACE_NAMES[face as usize]))]);
    } else if has("hanging") && (n.ends_with("lantern")) {
        let mut f = face;
        if f == 0 {
            let up = side(pos, 1);
            if !c.name(c.get(up)).ends_with("chain") && !c.solid(up, 0) {
                f = 1;
            }
        }
        if f != 0 && !c.solid(side(pos, 0), 1) {
            return None;
        }
        rid = c.set(rid, &[("hanging", V::B(f == 0))]);
    } else if has("multi_face_direction_bits") || has("vine_direction_bits") {
        // グロウライケン・スカルクヴェイン・樹脂のかたまり・ツタ: 付く面（当てた面の反対）の印を立てる
        // （BDS 1.26.70.3: 南の面に当てて置くと北に付く＝グロウライケン 16・ツタ 4）
        let to = opposite_face(face);
        if has("multi_face_direction_bits") {
            // 下 1・上 2・南 4・西 8・北 16・東 32
            let bit = match to {
                0 => 1,
                1 => 2,
                3 => 4,
                4 => 8,
                2 => 16,
                _ => 32,
            };
            rid = c.set(rid, &[("multi_face_direction_bits", V::I(bit))]);
        } else {
            // 南 1・西 2・北 4・東 8。上下の面に当てたときは置けない（BDS 1.26.70.3: 石の床の上には置けない）
            let bit = match to {
                3 => 1,
                4 => 2,
                2 => 4,
                5 => 8,
                _ => return None,
            };
            rid = c.set(rid, &[("vine_direction_bits", V::I(bit))]);
        }
    }

    // 行動パックのブロック: 特性（placement_direction・placement_position）の状態を全部入れる・y_rotation_offset・placement_filter
    if n.contains(':') {
        let bx = crate::game::bp::block::get(&n);
        let mut d = dir;
        for _ in 0..bx.map_or(0, |x| x.y_quarters) {
            d = d.right();
        }
        let mut st: Vec<(&str, V)> = vec![];
        if has("minecraft:cardinal_direction") {
            st.push(("minecraft:cardinal_direction", V::S(d.name())));
        }
        if has("minecraft:corner_and_cardinal_direction") {
            st.push(("minecraft:corner_and_cardinal_direction", V::S(d.name())));
        }
        if has("minecraft:block_face") {
            st.push(("minecraft:block_face", V::S(FACE_NAMES[face as usize])));
        }
        if has("minecraft:vertical_half") {
            st.push(("minecraft:vertical_half", V::S(if top_half { "top" } else { "bottom" })));
        }
        if !st.is_empty() {
            rid = c.set(rid, &st);
        }
        if let Some(x) = bx {
            if !crate::game::bp::block::fits(x, face, c.name(c.get(side(pos, opposite_face(face))))) {
                return None;
            }
        }
    }
    // 入れ物などのブロックエンティティ
    if let Some(be) = new_block_entity(c, &n, rid, item_nbt, face) {
        out.bes.push((pos, be));
    }
    // 足場: 置いたときから安定度と底の板が入る（BDS 1.26.70.3。stability_check はあとで 1 になる。ticking/scaffold.rs と同じ決まり）
    if n == "scaffolding" {
        let below = c.get(side(pos, 0));
        let (st, bottom) = if c.name(below) == "scaffolding" {
            (c.i(below, "stability").unwrap_or(0), false)
        } else if c.solid(side(pos, 0), 1) {
            (0, false)
        } else {
            let near = (2..6u8).filter_map(|f| {
                let r = c.get(side(pos, f));
                (c.name(r) == "scaffolding").then(|| c.i(r, "stability").unwrap_or(0) + 1)
            });
            (near.min().unwrap_or(7).min(7), true)
        };
        rid = c.set(rid, &[("stability", V::I(st)), ("bottom", V::B(bottom)), ("stability_check", V::B(false))]);
    }
    // 竹: 地面に置くとタケノコ。竹（タケノコ）の上に置くと、伸びたときと同じ葉の付き方になる
    // （BDS 1.26.70.3: 竹の上に置いた 2 段めは small_leaves。並びは ticking/grow.rs の bamboo_grow と同じ）
    let mut more: Vec<([i32; 3], u32)> = vec![];
    if n == "bamboo" {
        let mut h = 0;
        while h < 16 && matches!(c.name(c.get([pos[0], pos[1] - 1 - h, pos[2]])), "bamboo" | "bamboo_sapling") {
            h += 1;
        }
        if h == 0 {
            if let Some(s) = state::of(&c.shared.blocks, "minecraft:bamboo_sapling", &[]) {
                rid = s;
                // BDS: タケノコの音は block.bamboo_sapling.place（ブロックの角・data -1）
                out.sound = Some(("block.bamboo_sapling.place", [pos[0] as f32, pos[1] as f32, pos[2] as f32], -1));
            }
        } else {
            let nh = h + 1;
            let thick = nh >= 4 || c.s(c.get(side(pos, 0)), "bamboo_stalk_thickness") == Some("thick");
            let layout: &[&str] = match nh {
                2 => &["small_leaves", "no_leaves"],
                3 => &["small_leaves", "small_leaves"],
                4 => &["large_leaves", "small_leaves", "no_leaves", "no_leaves"],
                _ => &["large_leaves", "large_leaves", "small_leaves", "no_leaves"],
            };
            for (i, l) in layout.iter().enumerate() {
                let r = c.set(rid, &[("bamboo_stalk_thickness", V::S(if thick { "thick" } else { "thin" })), ("bamboo_leaf_size", V::S(l)), ("age_bit", V::B(false))]);
                if i == 0 {
                    rid = r;
                } else {
                    let q = [pos[0], pos[1] - i as i32, pos[2]];
                    // 2 段めのとき、下がタケノコなら竹にする。竹ならそのまま（BDS: 下の段は変わらない）
                    if nh > 2 || c.name(c.get(q)) == "bamboo_sapling" {
                        more.push((q, r));
                    }
                }
            }
        }
    }
    // 糸は置いたときから suspended_bit=1・シーピクルスは水の中でなければ dead_bit=1（BDS 1.26.70.3）
    if n == "trip_wire" {
        rid = c.set(rid, &[("suspended_bit", V::B(true))]);
    }
    if n == "sea_pickle" {
        rid = c.set(rid, &[("dead_bit", V::B(!matches!(c.name(c.get(pos)), "water" | "flowing_water")))]);
    }
    // トリップワイヤーフックは横の面だけ（BDS 1.26.70.3: 床の上には置けない）
    if n == "tripwire_hook" && face < 2 {
        return None;
    }
    // 昆布・海草は水の中にしか置けない（BDS 1.26.70.3: 空中の石の上には置けない）
    if matches!(n.as_str(), "kelp" | "seagrass") && !matches!(c.name(c.get(pos)), "water" | "flowing_water") {
        return None;
    }
    // サンゴの扇: 向きは置いた人の向きの軸（南北 = 1）。水に触れていなければ、置いたときから死んだサンゴ（BDS 1.26.70.3）
    let mut rid = rid;
    if n.ends_with("_coral_fan") && has("coral_fan_direction") {
        rid = c.set(rid, &[("coral_fan_direction", V::I(matches!(dir, Dir::N | Dir::S) as i32))]);
        let wet = |q: [i32; 3]| matches!(c.name(c.get(q)), "water" | "flowing_water");
        if !n.starts_with("dead_") && !wet(pos) && !(0u8..6).any(|f| wet(side(pos, f))) {
            if let Some(dead) = c.of(&format!("dead_{n}"), &[("coral_fan_direction", V::I(matches!(dir, Dir::N | Dir::S) as i32))]) {
                rid = dead;
            }
        }
    }
    if !can_stay(c, pos, rid) {
        return None;
    }
    // ストラクチャーブロックは置いたときから save（BDS と同じ。game/structure_block.rs）
    let rid = if crate::game::structure_block::is_name(&n) { state::set(&c.shared.blocks, rid, &[("structure_block_type", V::S("save"))]) } else { rid };
    out.sets.push((pos, rid));
    out.sets.extend(more);
    Some(out)
}

fn new_sign() -> Compound {
    let side = || {
        let mut t = Compound::new();
        t.insert("SignTextColor", Value::Int(-16777216));
        t.insert("IgnoreLighting", Value::Byte(0));
        t.insert("HideGlowOutline", Value::Byte(0));
        t.insert("PersistFormatting", Value::Byte(1));
        t.insert("Text", Value::String(String::new()));
        t.insert("TextOwner", Value::String(String::new()));
        t.insert("FilteredText", Value::String(String::new()));
        t
    };
    let mut c = Compound::new();
    c.insert("id", Value::String("Sign".into()));
    c.insert("IsWaxed", Value::Byte(0));
    c.insert("FrontText", Value::Compound(side()));
    c.insert("BackText", Value::Compound(side()));
    c
}

/// 置いたときにクライアントへ送る、保存したブロックエンティティの姿（BDS 1.26.70.3 を型つきで測った。tools/use-cmp/place.py）。
/// None は送らない（かまど・醸造台・ディスペンサー・ドロッパー・ホッパー）。false は x・y・z を付けない（クラフター）。
/// チェスト・樽は id だけ。看板は置いた人の番号（LockedForEditingBy）が付く。旗の空の模様は付けない。
pub(super) fn shown_on_place(be: &Compound, placer: i64) -> Option<(Compound, bool)> {
    let id = be.str("id").unwrap_or("");
    let mut c = Compound::new();
    c.insert("BlockEntityVersion", Value::Int(0));
    match id {
        "Furnace" | "BlastFurnace" | "Smoker" | "BrewingStand" | "Dispenser" | "Dropper" | "Hopper" => return None,
        // 巣・養蜂箱も送らない（BDS 1.26.70.3 で置いて見た。中のハチの SaveData を配らない）
        "Beehive" => return None,
        "Chest" | "Barrel" => {
            // 中身つきで置いた物（シュルカーボックスのような NBT つき）は、そのまま送る
            if matches!(be.get("Items"), Some(Value::List(_, l)) if !l.is_empty()) {
                return Some((be.clone(), true));
            }
            c.insert("id", Value::String(id.into()));
        }
        "Crafter" => {
            let mut c = Compound::new();
            c.insert("crafting_ticks_remaining", Value::Int(0));
            c.insert("disabled_slots", Value::Short(0));
            return Some((c, false));
        }
        "Sign" | "HangingSign" => {
            let mut b = be.clone();
            b.insert("BlockEntityVersion", Value::Int(0));
            b.insert("LockedForEditingBy", Value::Long(placer));
            return Some((b, true));
        }
        "Banner" => {
            let mut b = be.clone();
            if matches!(b.get("Patterns"), Some(Value::List(_, l)) if l.is_empty()) {
                b.0.retain(|(k, _)| k != "Patterns");
            }
            b.insert("BlockEntityVersion", Value::Int(0));
            return Some((b, true));
        }
        _ => {
            let mut b = be.clone();
            if b.get("BlockEntityVersion").is_none() {
                b.insert("BlockEntityVersion", Value::Int(0));
            }
            return Some((b, true));
        }
    }
    Some((c, true))
}

/// 中身を保存せずに置くブロックで、BDS が置いたときに送るブロックエンティティ（BDS 1.26.70.3 を型つきで測った）。
/// クライアントの見た目のための最初の姿で、KDS は保存しない（中身ができたときに、それぞれの処理が保存する）。
pub(super) fn first_shown(n: &str) -> Vec<Compound> {
    let base = |id: &str| {
        let mut c = Compound::new();
        c.insert("BlockEntityVersion", Value::Int(0));
        c.insert("id", Value::String(id.into()));
        c
    };
    let empty_item = || {
        let mut i = Compound::new();
        i.insert("Count", Value::Byte(0));
        i.insert("Damage", Value::Short(0));
        i.insert("Name", Value::String(String::new()));
        i.insert("WasPickedUp", Value::Byte(0));
        i
    };
    let mut c = match n {
        n if n.ends_with("_shelf") => base("Shelf"),
        "beacon" => {
            let mut c = base("Beacon");
            c.insert("primary", Value::Int(0));
            c.insert("secondary", Value::Int(0));
            c
        }
        "bell" => {
            let mut c = base("Bell");
            c.insert("Direction", Value::Int(255));
            c.insert("Ringing", Value::Byte(0));
            c.insert("Ticks", Value::Int(0));
            c
        }
        "campfire" | "soul_campfire" => {
            let mut c = base("Campfire");
            for k in ["ItemTime1", "ItemTime2", "ItemTime3", "ItemTime4"] {
                c.insert(k, Value::Int(0));
            }
            c
        }
        "cauldron" => {
            let mut c = base("Cauldron");
            c.insert("Items", Value::List(10, vec![]));
            c.insert("PotionId", Value::Short(-1));
            c.insert("PotionType", Value::Short(-1));
            c
        }
        "chiseled_bookshelf" => base("ChiseledBookshelf"),
        "conduit" => {
            let mut c = base("Conduit");
            c.insert("Active", Value::Byte(0));
            c.insert("Target", Value::Long(-1));
            c
        }
        "decorated_pot" => {
            let mut c = base("DecoratedPot");
            c.insert("animation", Value::Byte(0));
            c.insert("item", Value::Compound(empty_item()));
            c
        }
        "enchanting_table" => {
            let mut c = base("EnchantTable");
            c.insert("rott", Value::Float(0.0));
            c
        }
        "ender_chest" => base("EnderChest"),
        "flower_pot" => base("FlowerPot"),
        "lectern" => base("Lectern"),
        "lodestone" => base("Lodestone"),
        "jukebox" => {
            let mut c = base("Jukebox");
            c.insert("FinishedRecording", Value::Byte(1));
            c.insert("TicksPlaying", Value::Long(0));
            c
        }
        "mob_spawner" => {
            let mut c = base("MobSpawner");
            c.insert("Delay", Value::Short(20));
            c.insert("DisplayEntityHeight", Value::Float(1.8));
            c.insert("DisplayEntityScale", Value::Float(1.0));
            c.insert("DisplayEntityWidth", Value::Float(0.8));
            c.insert("EntityIdentifier", Value::String(String::new()));
            c.insert("MaxNearbyEntities", Value::Short(6));
            c.insert("MaxSpawnDelay", Value::Short(800));
            c.insert("MinSpawnDelay", Value::Short(200));
            c.insert("RequiredPlayerRange", Value::Short(16));
            c.insert("SpawnCount", Value::Short(4));
            c.insert("SpawnRange", Value::Short(4));
            c
        }
        "piston" | "sticky_piston" => {
            let mut c = base("PistonArm");
            c.insert("AttachedBlocks", Value::List(0, vec![]));
            c.insert("BreakBlocks", Value::List(0, vec![]));
            c.insert("LastProgress", Value::Float(0.0));
            c.insert("NewState", Value::Byte(0));
            c.insert("Progress", Value::Float(0.0));
            c.insert("State", Value::Byte(0));
            c.insert("Sticky", Value::Byte((n == "sticky_piston") as i8));
            c.insert("isMovable", Value::Byte(1));
            c
        }
        _ => return vec![],
    };
    if n == "jukebox" {
        // BDS は 2 回送る（1 回めは FinishedRecording 0）
        let mut first = c.clone();
        first.insert("FinishedRecording", Value::Byte(0));
        c.insert("FinishedRecording", Value::Byte(1));
        return vec![first, c];
    }
    vec![c]
}

/// 置いたときに作るブロックエンティティ（チェスト・樽・かまど・シュルカーボックス）。
fn new_block_entity(_c: &Ctx, n: &str, _rid: u32, item_nbt: Option<&Compound>, face: u8) -> Option<Compound> {
    // 銅のゴーレムの像: BDS 1.26.66 の BlockActorData（setblock で撮った）は
    // {Actor {ActorIdentifier "minecraft:copper_golem<>", SaveData {}}, BlockEntityVersion 0, Pose 0（int）, id CopperGolemStatue}
    if n.ends_with("copper_golem_statue") {
        let mut actor = Compound::new();
        actor.insert("ActorIdentifier", Value::String("minecraft:copper_golem<>".into()));
        actor.insert("SaveData", Value::Compound(Compound::new()));
        let mut be = Compound::new();
        be.insert("Actor", Value::Compound(actor));
        be.insert("BlockEntityVersion", Value::Int(0));
        be.insert("Pose", Value::Int(0));
        be.insert("id", Value::String("CopperGolemStatue".into()));
        return Some(be);
    }
    if crate::game::structure_block::is_name(n) {
        return Some(crate::game::structure_block::default_nbt([0; 3]));
    }
    // 怪しげな砂・砂利は、空の表が付く（BDS 1.26.70.3。blocks/brush.rs）
    if super::brush::is_brushable(n) {
        return Some(super::brush::placed_be(n));
    }
    // 巣・養蜂箱: BDS 1.26.70.3 と同じ {BlockEntityVersion 0, ShouldSpawnBees 0b, id Beehive}。
    // シルクタッチで取ったアイテムなら中のハチ（tag の Occupants）も戻す（時間が来たら出てくる。mobs/hive.rs）
    if crate::game::mobs::hive::is_hive(n) {
        return Some(crate::game::mobs::hive::new_be(item_nbt.and_then(|t| t.get("Occupants"))));
    }
    let id = super::entity::be_id(n)?;
    let mut be = Compound::new();
    be.insert("id", Value::String(super::entity::saved_id(id).into()));
    // シュルカーボックスは中身ごと（アイテムの tag の Items）
    if let Some(Value::List(_, items)) = item_nbt.and_then(|t| t.get("Items")) {
        be.insert("Items", Value::List(10, items.clone()));
    } else if super::entity::container_size(id) > 0 {
        be.insert("Items", Value::List(10, vec![]));
    }
    if id == "Chest" || id == "Barrel" || id == "ShulkerBox" {
        be.insert("Findable", Value::Byte(0));
    }
    // 名前つきのアイテム（tag の display.Name）なら、入れ物に名前（CustomName）を付ける。壊すと名前つきで戻る（blocks/mod.rs の after_remove）
    if super::entity::container_size(id) > 0 {
        if let Some(Value::Compound(d)) = item_nbt.and_then(|t| t.get("display")) {
            if let Some(name) = d.str("Name").filter(|n| !n.is_empty()) {
                be.insert("CustomName", Value::String(name.to_string()));
            }
        }
    }
    if id == "ShulkerBox" {
        // 当てた面の向きに開く
        be.insert("facing", Value::Byte(face as i8));
    }
    Some(be)
}

/// 樽・ディスペンサーの向き（dragonfly の calculateFace）。近くの上下からならその向き、ほかはプレイヤーの方。
fn calculate_face(u: &UseOn, place: [i32; 3], dir: Dir) -> u8 {
    let feet = [u.eye[0].floor() as i32, (u.eye[1] - 1.62).floor() as i32, u.eye[2].floor() as i32];
    if (feet[0] - place[0]).abs() < 2 && (feet[2] - place[2]).abs() < 2 {
        let y = u.eye[1];
        if y - place[1] as f32 > 2.0 {
            return 1;
        } else if place[1] as f32 - y > 0.0 {
            return 0;
        }
    }
    dir.opposite().face()
}

/// ドアの蝶番を右にするか（dragonfly の doorHingeRight）
fn door_hinge_right(c: &Ctx, pos: [i32; 3], facing: Dir) -> bool {
    let (lc, ld) = hinge_side(c, side(pos, facing.left().face()));
    let (rc, rd) = hinge_side(c, side(pos, facing.right().face()));
    (ld && !rd) || rc > lc
}

fn hinge_side(c: &Ctx, p: [i32; 3]) -> (i32, bool) {
    let mut solid = 0;
    let mut door = false;
    for q in [p, side(p, 1)] {
        let b = c.get(q);
        if is_door(c.name(b)) {
            door = true;
        }
        if !c.opaque(b) {
            continue;
        }
        if c.full(b) {
            solid += 1;
        }
    }
    (solid, door)
}

// ---- 支え ----

const SOIL: &[&str] = &[
    "grass_block", "dirt", "coarse_dirt", "podzol", "mycelium", "rooted_dirt", "moss_block", "pale_moss_block", "farmland", "mud", "muddy_mangrove_roots", "dirt_with_roots",
];

fn is_plant(n: &str) -> bool {
    n.ends_with("_sapling")
        || n.ends_with("_tulip")
        || matches!(
            n,
            "dandelion" | "poppy" | "blue_orchid" | "allium" | "azure_bluet" | "oxeye_daisy" | "cornflower" | "lily_of_the_valley" | "wither_rose" | "torchflower"
                | "short_grass" | "fern" | "tall_grass" | "large_fern" | "sunflower" | "lilac" | "rose_bush" | "peony" | "pitcher_plant" | "dead_bush"
                | "pink_petals" | "wildflowers" | "sweet_berry_bush" | "open_eyeblossom" | "closed_eyeblossom" | "short_dry_grass" | "tall_dry_grass" | "bush"
                | "firefly_bush" | "azalea" | "flowering_azalea" | "deadbush" | "golden_dandelion" | "red_shrub"
        )
}

/// たいまつ（ふつう・銅・レッドストーン）がそのブロックの上（top = true）・横に付くか。BDS 1.26.70.3 で 1 つずつ置いて、隣を変えて見直させて測った表
/// （tools/use-cmp/torchsup.py → data/vanilla/1.26.66/torch_support.tsv。yes / no / - は表で決めない）。
/// 向きで形が変わるもの（階段・ハーフ・トラップドアなど）・面ごとに違ったものは「-」で、面の固さで決める
pub(crate) fn torch_support(n: &str, top: bool) -> Option<bool> {
    type M = std::collections::HashMap<&'static str, (Option<bool>, Option<bool>)>;
    static T: std::sync::OnceLock<M> = std::sync::OnceLock::new();
    let v = |x: &str| match x {
        "yes" => Some(true),
        "no" => Some(false),
        _ => None,
    };
    let e = T
        .get_or_init(|| {
            include_str!("../../../data/vanilla/1.26.66/torch_support.tsv")
                .lines()
                .filter(|l| !l.starts_with('#'))
                .filter_map(|l| {
                    let mut it = l.split('\t');
                    Some((it.next()?, (v(it.next()?), v(it.next()?))))
                })
                .collect()
        })
        .get(n)?;
    if top { e.1 } else { e.0 }
}

pub(super) fn is_crop(n: &str) -> bool {
    matches!(n, "wheat" | "carrots" | "potatoes" | "beetroot" | "melon_stem" | "pumpkin_stem" | "torchflower_crop" | "pitcher_crop")
}

/// 下の上面が固くなければならないもの
fn needs_floor(n: &str) -> bool {
    n.ends_with("_carpet")
        || n == "carpet"
        || n.ends_with("pressure_plate")
        || n.ends_with("rail")
        || n == "leaf_litter"
        || n.ends_with("standing_sign")
        || n == "standing_banner"
        || matches!(n, "redstone_wire" | "unpowered_repeater" | "powered_repeater" | "unpowered_comparator" | "powered_comparator" | "snow_layer" | "cake" | "flower_pot")
}

/// その場所に、そのブロックがいられるか（支えがあるか）。
pub fn can_stay(c: &Ctx, p: [i32; 3], rid: u32) -> bool {
    let n = c.name(rid);
    if n.contains(':') {
        // 行動パックの placement_filter（どれかの面の支えで合えば残る）
        if let Some(x) = crate::game::bp::block::get(n).filter(|x| !x.filter.is_empty()) {
            return crate::game::bp::block::stays(x, |f| c.name(c.get(side(p, opposite_face(f)))).to_string());
        }
    }
    if super::speleothem::is(n) {
        return super::speleothem::can_stay(c, p, rid);
    }
    // アメジストの塊・芽、氷の結晶（1.26.70）: 付いている面のブロックが固くなければ壊れる
    if matches!(n, "amethyst_cluster" | "small_amethyst_bud" | "medium_amethyst_bud" | "large_amethyst_bud" | "ice_crystal") {
        if let Some(f) = c.s(rid, "minecraft:block_face").and_then(|t| FACE_NAMES.iter().position(|x| *x == t)) {
            let f = f as u8;
            return c.solid(side(p, opposite_face(f)), f);
        }
    }
    let below = side(p, 0);
    if n == "portal" {
        // ネザーゲート: 軸の両隣と上下が、ゲートか黒曜石でなければ消える（1 か所壊すと連鎖して全部消える）
        let horiz: [u8; 2] = if c.s(rid, "portal_axis") == Some("z") { [2, 3] } else { [4, 5] };
        return [0u8, 1, horiz[0], horiz[1]].iter().all(|&f| matches!(c.name(c.get(side(p, f))), "portal" | "obsidian"));
    }
    if is_door(n) {
        if c.i(rid, "upper_block_bit") == Some(1) {
            return is_door(c.name(c.get(below)));
        }
        return c.solid(below, 1);
    }
    if state::has(&c.shared.blocks, rid, "upper_block_bit") && c.i(rid, "upper_block_bit") == Some(1) {
        // 2 マスの草花の上: 下に同じものがあればよい
        return c.name(c.get(below)) == n;
    }
    if let Some(t) = c.s(rid, "torch_facing_direction") {
        let f = match t {
            "top" => 0u8,
            "unknown" => return true,
            o => match FACE_NAMES.iter().position(|x| *x == o) {
                Some(i) => i as u8,
                None => return true,
            },
        };
        // 支えの表（BDS 1.26.70.3 で測った。葉・土の道・耕地・壁や柵の横・チェストなどには付かない）。表に無い・向きで形が変わるものは面の固さで
        // ハチミツブロックは当たり判定が少し小さいが、たいまつは付く（表にもある。de345ee）
        let q = side(p, f);
        let rq = c.get(q);
        if let Some(ok) = torch_support(c.name(rq), f == 0) {
            return ok;
        }
        return c.solid(q, opposite_face(f)) || c.name(rq) == "honey_block";
    }
    if n == "ladder" || n.ends_with("wall_sign") || n == "wall_banner" || ((n.ends_with("_skull") || n.ends_with("_head")) && c.i(rid, "facing_direction").unwrap_or(1) > 1) {
        let f = c.i(rid, "facing_direction").unwrap_or(2) as u8;
        if f <= 1 {
            return true;
        }
        let s = c.get(side(p, opposite_face(f)));
        // ピストンの頭は支えにならない（BDS 1.26.70.3: 押し上げた石の横のはしご・ボタンは落ちた）
        return !c.is_air(s) && !c.name(s).ends_with("piston_arm_collision");
    }
    if n == "frame" || n == "glow_frame" {
        // 掛けてあるブロック（facing_direction の向きの裏）が無くなると落ちる
        let f = c.i(rid, "facing_direction").unwrap_or(1).clamp(0, 5) as u8;
        return !c.is_air(c.get(side(p, opposite_face(f))));
    }
    if n.ends_with("_button") {
        let f = c.i(rid, "facing_direction").unwrap_or(1) as u8;
        let s = c.get(side(p, opposite_face(f.min(5))));
        return !c.is_air(s) && !c.name(s).ends_with("piston_arm_collision");
    }
    if n == "lever" {
        let v = c.s(rid, "lever_direction").unwrap_or("up_north_south");
        let f = FACE_NAMES.iter().position(|x| v.starts_with(x)).unwrap_or(1) as u8;
        return c.solid(side(p, opposite_face(f)), f);
    }
    if n.ends_with("hanging_sign") && c.i(rid, "hanging") == Some(1) {
        return !c.is_air(c.get(side(p, 1)));
    }
    if n.ends_with("lantern") && c.i(rid, "hanging") == Some(1) {
        let up = side(p, 1);
        return c.solid(up, 0) || c.name(c.get(up)).ends_with("chain");
    }
    // ベッドは、置いたあとは下が無くても残る（BDS 1.26.70.3: 下の石を消しても浮いたまま。わらのベッドも）
    if is_crop(n) {
        return c.name(c.get(below)) == "farmland";
    }
    // 水の植物: 昆布は下が昆布か上の面が固いブロック、海草・シーピクルス・サンゴは上の面が固いブロック
    // 洞窟のツタ・垂れるツタは上に、ねじれツタは下に、同じツタか固い面（BDS 1.26.70.3: 横の面・逆の面には置けない）
    if n.starts_with("cave_vines") || n == "weeping_vines" {
        let up = side(p, 1);
        let un = c.name(c.get(up));
        return un == n || (n.starts_with("cave_vines") && un.starts_with("cave_vines")) || c.solid(up, 0);
    }
    if n == "twisting_vines" {
        return c.name(c.get(below)) == n || c.solid(below, 1);
    }
    // ろうそく: 下に当たり判定のあるブロック（ろうそくの上・空中・草の上は不可。BDS: ろうそくの上には置けない）
    if n == "candle" || n.ends_with("_candle") {
        let b = c.get(below);
        let bn = c.name(b);
        return !(bn == "candle" || bn.ends_with("_candle")) && (c.shared.tables.blocks.get(&b).is_some_and(|p| !p.boxes.is_empty()) || bn.ends_with("piston_arm_collision"));
    }
    if n == "kelp" {
        return c.name(c.get(below)) == "kelp" || c.solid(below, 1);
    }
    if n == "seagrass" {
        return match c.s(rid, "sea_grass_type") {
            Some("double_top") => c.name(c.get(below)) == "seagrass",
            _ => c.solid(below, 1),
        };
    }
    if n == "sea_pickle" || ((n.ends_with("_coral") || n.ends_with("_coral_fan")) && !n.contains("block")) {
        return c.solid(below, 1);
    }
    if n == "cactus" {
        let b = c.name(c.get(below));
        return b == "cactus" || b == "sand" || b == "red_sand";
    }
    // 胞子の花は天井・スイレンの葉は水の上・小さなドリップリーフは粘土か苔の上（水の中なら土でもよい）
    // （BDS 1.26.70.3: どれも石の床の上には置けない。細かい決まりは Java 26.4 から）
    if n == "spore_blossom" {
        return c.solid(side(p, 1), 0);
    }
    if n == "waterlily" {
        return matches!(c.name(c.get(below)), "water" | "flowing_water" | "ice" | "frosted_ice");
    }
    if n == "small_dripleaf_block" {
        if c.i(rid, "upper_block_bit") == Some(1) {
            return c.name(c.get(below)) == "small_dripleaf_block";
        }
        let b = c.name(c.get(below));
        let wet = matches!(c.name(c.get(p)), "water" | "flowing_water" | "small_dripleaf_block");
        return matches!(b, "clay" | "moss_block" | "pale_moss_block") || (wet && SOIL.contains(&b));
    }
    if n == "nether_wart" {
        return c.name(c.get(below)) == "soul_sand";
    }
    if n == "reeds" {
        let b = c.name(c.get(below));
        if b == "reeds" {
            return true;
        }
        if !(SOIL.contains(&b) || b == "sand" || b == "red_sand" || b == "suspicious_sand") {
            return false;
        }
        // 下のブロックの横に水（水を含むブロック＝第 2 層の水も。12/14 Earth「水の入ったハーフの横に植えられない」）。
        // BDS 1.26.70.3: 水を含むハーフ・階段・柵・壁・海草・昆布・薄氷の横は置ける。氷・氷塊・青氷は置けない
        return [2u8, 3, 4, 5].iter().any(|&f| {
            let q = side(below, f);
            c.has_water(q) || c.name(c.get(q)) == "frosted_ice"
        });
    }
    if is_plant(n) {
        let b = c.name(c.get(below));
        return SOIL.contains(&b) || (matches!(n, "dead_bush" | "deadbush") && (b.contains("sand") || b.contains("terracotta")));
    }
    // 以下は 12/10 に全アイテムを石の上に置いて BDS 1.26.70.3 と比べて足した（BDS は石の上に置けない）
    // ネザーのキノコ・根・芽: ナイリウム・ソウルソイル・土の仲間
    if matches!(n, "crimson_fungus" | "warped_fungus" | "crimson_roots" | "warped_roots" | "nether_sprouts") {
        let b = c.name(c.get(below));
        return SOIL.contains(&b) || b.ends_with("_nylium") || b == "soul_soil";
    }
    // 大きなドリップリーフ: 同じ物の上か、粘土・土の仲間
    if n == "big_dripleaf" {
        let b = c.name(c.get(below));
        return b == "big_dripleaf" || b == "clay" || SOIL.contains(&b);
    }
    // コーラス: 花はエンドストーンか茎の上、茎はそれに加えて横に茎
    if n == "chorus_flower" || n == "chorus_plant" {
        let b = c.name(c.get(below));
        return b == "end_stone" || b == "chorus_plant" || (n == "chorus_plant" && [2u8, 3, 4, 5].iter().any(|&f| c.name(c.get(side(p, f))) == "chorus_plant"));
    }
    // 垂れ根: 上に固い面
    if n == "hanging_roots" {
        return c.solid(side(p, 1), 0);
    }
    // ペールの垂れ苔: 上に同じ苔か、固い面か、葉（BDS 1.26.70.3: 床の上・横の面には置けない）
    if n == "pale_hanging_moss" {
        let up = side(p, 1);
        let un = c.name(c.get(up));
        return un == n || un.ends_with("_leaves") || c.solid(up, 0);
    }
    // 棚きのこ: 向きの逆側に固い面（BDS 1.26.70.3: 葉・耕地の横には付かない）
    if n == "shelf_mushroom" {
        let f = match c.s(rid, "minecraft:cardinal_direction") {
            Some("north") => 2u8,
            Some("south") => 3,
            Some("west") => 4,
            _ => 5,
        };
        let back = side(p, opposite_face(f));
        return c.solid(back, f) && !matches!(c.name(c.get(back)), "farmland" | "grass_path");
    }
    // マングローブの芽: 立てる物は土の仲間か粘土の上。下がる物はマングローブの葉の下（BDS 1.26.70.3）
    if n == "mangrove_propagule" {
        if c.i(rid, "hanging") == Some(1) {
            return c.name(c.get(side(p, 1))) == "mangrove_leaves";
        }
        let b = c.name(c.get(below));
        return SOIL.contains(&b) || b == "clay";
    }
    // カエルの卵: 水の上だけ
    if n == "frog_spawn" {
        return matches!(c.name(c.get(below)), "water" | "flowing_water");
    }
    if n.ends_with("_mushroom") && !n.contains("block") {
        return c.solid(below, 1);
    }
    if needs_floor(n) {
        return if n.ends_with("carpet") { !c.is_air(c.get(below)) } else { c.solid(below, 1) };
    }
    true
}

/// 片方が壊れたら一緒に消える、もう片方（ドア・2 マスの草花・ベッド）。
pub fn other_half(c: &Ctx, p: [i32; 3], rid: u32) -> Option<[i32; 3]> {
    let n = c.name(rid);
    if let Some(u) = c.i(rid, "upper_block_bit") {
        let q = if u == 1 { side(p, 0) } else { side(p, 1) };
        return (c.name(c.get(q)) == n).then_some(q);
    }
    if n == "bed" {
        let d = Dir::from_horizontal(c.i(rid, "direction").unwrap_or(0));
        let head = c.i(rid, "head_piece_bit") == Some(1);
        let q = side(p, if head { d.opposite().face() } else { d.face() });
        return (c.name(c.get(q)) == "bed").then_some(q);
    }
    if n == "straw_bed" {
        let d = Dir::from_name(c.s(rid, "minecraft:cardinal_direction").unwrap_or("south")).unwrap_or(Dir::S);
        let head = c.i(rid, "head_piece_bit") == Some(1);
        let q = side(p, if head { d.opposite().face() } else { d.face() });
        return (c.name(c.get(q)) == "straw_bed").then_some(q);
    }
    None
}

// ---- 隣に合わせて変わる形 ----

fn stairs(c: &Ctx, rid: u32) -> Option<(Dir, bool)> {
    let w = c.i(rid, "weirdo_direction")?;
    Some((Dir::from_i(3 - w), c.i(rid, "upside_down_bit") == Some(1)))
}

fn stairs_corner(c: &Ctx, p: [i32; 3], rid: u32) -> &'static str {
    let Some((facing, ud)) = stairs(c, rid) else { return "none" };
    let n = c.name(rid);
    let (left, right) = (facing.left(), facing.right());
    let continued = |d: Dir| {
        let b = c.get(side(p, d.face()));
        stairs(c, b).is_some_and(|(f, u)| f == facing && u == ud) && c.name(b) == n
    };
    if let Some((ff, fu)) = stairs(c, c.get(side(p, facing.face()))) {
        if fu == ud {
            if ff == left && !continued(right) {
                return "outer_left";
            } else if ff == right && !continued(left) {
                return "outer_right";
            }
        }
    }
    if let Some((bf, bu)) = stairs(c, c.get(side(p, facing.opposite().face()))) {
        if bu == ud {
            if bf == left && !continued(left) {
                return "inner_left";
            } else if bf == right && !continued(right) {
                return "inner_right";
            }
        }
    }
    "none"
}

fn is_fence(n: &str) -> bool {
    n.ends_with("_fence") || n == "fence"
}
fn is_wall(c: &Ctx, rid: u32) -> bool {
    state::has(&c.shared.blocks, rid, "wall_post_bit")
}
fn is_thin(c: &Ctx, rid: u32) -> bool {
    let n = c.name(rid);
    state::has(&c.shared.blocks, rid, "minecraft:connection_north") && !is_fence(n) && !matches!(n, "fire" | "soul_fire" | "chorus_plant")
}

/// 柵・板ガラス・塀・階段・柵のゲートの、隣で決まる状態を計算し直す。
pub fn derive(c: &Ctx, p: [i32; 3], rid: u32) -> u32 {
    let blocks = &c.shared.blocks;
    let n = c.name(rid);
    if super::speleothem::is(n) {
        return super::speleothem::derive(c, p, rid);
    }
    // ペールの垂れ苔: 下に同じ苔が無いものが先っぽ
    if n == "pale_hanging_moss" {
        let tip = c.name(c.get(side(p, 0))) != n;
        return c.set(rid, &[("tip", V::B(tip))]);
    }
    if state::has(blocks, rid, "minecraft:corner") {
        return c.set(rid, &[("minecraft:corner", V::S(stairs_corner(c, p, rid)))]);
    }
    // コーラスの茎: 26.70 から 6 方向のつながりが状態になった（茎・花へ、下はエンドストーンへも）
    if n == "chorus_plant" {
        let mut ch: Vec<(&str, V)> = vec![];
        for (k, f) in [("minecraft:connection_down", 0u8), ("minecraft:connection_up", 1), ("minecraft:connection_north", 2), ("minecraft:connection_south", 3), ("minecraft:connection_west", 4), ("minecraft:connection_east", 5)] {
            let sn = c.name(c.get(side(p, f)));
            ch.push((k, V::B(sn == "chorus_plant" || sn == "chorus_flower" || (f == 0 && sn == "end_stone"))));
        }
        return c.set(rid, &ch);
    }
    let fence = is_fence(n);
    let thin = !fence && is_thin(c, rid);
    if fence || thin {
        let wooden = n != "nether_brick_fence";
        let mut ch: Vec<(&str, V)> = vec![];
        for (k, f) in [("minecraft:connection_north", 2u8), ("minecraft:connection_east", 5), ("minecraft:connection_south", 3), ("minecraft:connection_west", 4)] {
            let sp = side(p, f);
            let sb = c.get(sp);
            let sn = c.name(sb);
            let on = if fence {
                (is_fence(sn) && (sn != "nether_brick_fence") == wooden) || c.solid_rid(sb, opposite_face(f)) || sn.ends_with("fence_gate")
            } else {
                is_thin(c, sb) || is_wall(c, sb) || c.solid_rid(sb, opposite_face(f))
            };
            ch.push((k, V::B(on)));
        }
        return c.set(rid, &ch);
    }
    if is_wall(c, rid) {
        return wall_state(c, p, rid);
    }
    if n.ends_with("fence_gate") {
        let facing = Dir::from_name(c.s(rid, "minecraft:cardinal_direction").unwrap_or("north")).unwrap_or(Dir::N);
        let l = side(p, facing.left().face());
        let r = side(p, facing.right().face());
        let low = is_wall(c, c.get(l)) || is_wall(c, c.get(r));
        return c.set(rid, &[("in_wall_bit", V::B(low))]);
    }
    rid
}

/// 塀のつながりと柱（dragonfly の Wall.calculateConnections・calculatePost）。
fn wall_state(c: &Ctx, p: [i32; 3], rid: u32) -> u32 {
    let above_p = side(p, 1);
    let above = c.get(above_p);
    let boxes = c.shared.tables.boxes(above, c.shared.air);
    let mut conn = [0u8; 4]; // north east south west: 0 none 1 short 2 tall
    for (i, f) in [2u8, 5, 3, 4].into_iter().enumerate() {
        let sb = c.get(side(p, f));
        let mut on = c.solid_rid(sb, opposite_face(f));
        if !on {
            let sn = c.name(sb);
            if is_wall(c, sb) || is_thin(c, sb) {
                on = true;
            } else if sn.ends_with("fence_gate") {
                let gf = Dir::from_name(c.s(sb, "minecraft:cardinal_direction").unwrap_or("north")).unwrap_or(Dir::N);
                on = face_axis(gf.face()) != face_axis(f);
            }
        }
        if on {
            conn[i] = 1;
            for b in &boxes {
                if b[1] != 0.0 {
                    continue;
                }
                let xo = b[0] < 0.75 && b[3] > 0.25;
                let zo = b[2] < 0.75 && b[5] > 0.25;
                let tall = match f {
                    2 => xo && b[5] > 0.75,
                    5 => b[0] < 0.25 && zo,
                    3 => xo && b[2] < 0.25,
                    _ => b[3] > 0.75 && zo,
                };
                if tall {
                    conn[i] = 2;
                    break;
                }
            }
        }
    }
    let an = c.name(above);
    let mut post = false;
    if an.ends_with("lantern") {
        post = c.i(above, "hanging") != Some(1);
    } else if an.ends_with("standing_sign") {
        post = true;
    } else if c.s(above, "torch_facing_direction") == Some("top") {
        post = true;
    } else if is_wall(c, above) {
        post = c.i(above, "wall_post_bit") == Some(1);
    } else if an.ends_with("trapdoor") && c.i(above, "open_bit") == Some(1) {
        // 開いたトラップドアの向き（direction = |向き-3|）
        let facing = Dir::from_i(3 - c.i(above, "direction").unwrap_or(0));
        let idx = match facing {
            Dir::N => 0,
            Dir::E => 1,
            Dir::S => 2,
            Dir::W => 3,
        };
        post = conn[idx] != 0;
    }
    if !post {
        let count = conn.iter().filter(|&&x| x != 0).count();
        if count < 2 {
            post = true;
        } else if conn[0] != 0 && conn[2] != 0 {
            post = conn[1] != 0 || conn[3] != 0;
        } else if conn[1] != 0 && conn[3] != 0 {
            post = conn[0] != 0 || conn[2] != 0;
        } else {
            post = true;
        }
    }
    let t = |x: u8| match x {
        0 => "none",
        1 => "short",
        _ => "tall",
    };
    c.set(
        rid,
        &[
            ("wall_connection_type_north", V::S(t(conn[0]))),
            ("wall_connection_type_east", V::S(t(conn[1]))),
            ("wall_connection_type_south", V::S(t(conn[2]))),
            ("wall_connection_type_west", V::S(t(conn[3]))),
            ("wall_post_bit", V::B(post)),
        ],
    )
}

/// 壊れたあとに残るもの（水の中の植物は水、ほかは空気）
pub fn left_after(c: &Ctx, rid: u32) -> u32 {
    let n = c.name(rid);
    if matches!(n, "kelp" | "seagrass") {
        if let Some(w) = state::of(&c.shared.blocks, "minecraft:water", &[("liquid_depth", state::V::I(0))]) {
            return w;
        }
    }
    c.shared.air
}

#[cfg(test)]
mod torch_tests {
    use super::torch_support;

    /// BDS 1.26.70.3 で測った表（tools/use-cmp/torchsup.py）
    #[test]
    fn torch_support_table() {
        for (n, side, top) in [("stone", true, true), ("glass", true, true), ("honey_block", true, true), ("acacia_leaves", false, false), ("grass_path", false, false), ("farmland", false, false), ("cobblestone_wall", false, true), ("oak_fence", false, true), ("chest", false, false), ("hopper", false, true)] {
            assert_eq!(torch_support(n, false), Some(side), "{n} の横");
            assert_eq!(torch_support(n, true), Some(top), "{n} の上");
        }
        // 向きで形が変わるものは表で決めない
        assert_eq!(torch_support("oak_stairs", false), None);
        assert_eq!(torch_support("oak_slab", true), None);
    }
}
