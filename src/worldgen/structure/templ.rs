//! 型（Java の structure/*.nbt。data/vanilla/1.26.66/structures.json.gz）を置く部品の共通部分
//! （TemplateStructurePiece・StructureTemplate.placeInWorld・StructurePlaceSettings）。
//!
//! - 状態は鏡写し（なし・LEFT_RIGHT・FRONT_BACK）×回転 4 の 12 通りを起動時に登録する（生成中は表を増やせないため）。
//!   処理（processor）で変わった先の状態も、使う構造物ごとに先に登録する（register_extra）。
//! - 水の中に置く水没できるブロックは waterlogged=true にする（LiquidSettings.APPLY_WATERLOGGING）。
//! - 形の直し（updateShapeAtEdge）はしない。

use super::*;
use std::collections::HashSet;
use crate::worldgen::template::{self as tp, Template};

/// Mirror（0 なし・1 LEFT_RIGHT（z を裏返す）・2 FRONT_BACK（x を裏返す））
pub type Mirror = u8;

/// StructureTemplate.transform（ブロックの位置）
pub fn transform(p: [i32; 3], mirror: Mirror, rot: u8, pivot: [i32; 3]) -> [i32; 3] {
    let [mut x, y, mut z] = p;
    match mirror {
        1 => z = -z,
        2 => x = -x,
        _ => {}
    }
    let (px, pz) = (pivot[0], pivot[2]);
    match rot & 3 {
        3 => [px - pz + z, y, px + pz - x],
        1 => [px + pz - z, y, pz - px + x],
        2 => [px + px - x, y, pz + pz - z],
        _ => [x, y, z],
    }
}

/// StructureTemplate.transform（エンティティの位置。小数）
pub fn transform_f(p: [f64; 3], mirror: Mirror, rot: u8, pivot: [i32; 3]) -> [f64; 3] {
    let [mut x, y, mut z] = p;
    match mirror {
        1 => z = 1.0 - z,
        2 => x = 1.0 - x,
        _ => {}
    }
    let (px, pz) = (pivot[0] as f64, pivot[2] as f64);
    match rot & 3 {
        3 => [px - pz + z, y, px + pz + 1.0 - x],
        1 => [px + pz + 1.0 - z, y, pz - px + x],
        2 => [px + px + 1.0 - x, y, pz + pz + 1.0 - z],
        _ => [x, y, z],
    }
}

/// StructureTemplate.getBoundingBox
pub fn bounding_box(size: [i32; 3], pos: [i32; 3], mirror: Mirror, rot: u8, pivot: [i32; 3]) -> BB {
    let a = transform([0, 0, 0], mirror, rot, pivot);
    let b = transform([size[0] - 1, size[1] - 1, size[2] - 1], mirror, rot, pivot);
    let mut bb = BB::new(a[0], a[1], a[2], b[0], b[1], b[2]);
    bb.mv(pos[0], pos[1], pos[2]);
    bb
}


/// BlockState.mirror（鏡写し）。階段の角は 180 度回して左右を入れ替える（StairBlock.mirror）
pub fn mirror_props(name: &str, props: &[(String, String)], m: Mirror) -> Vec<(String, String)> {
    if m == 0 {
        return props.to_vec();
    }
    // LEFT_RIGHT は北と南、FRONT_BACK は東と西
    let (a, b) = if m == 1 { ("north", "south") } else { ("east", "west") };
    let get = |k: &str| props.iter().find(|(p, _)| p == k).map(|(_, v)| v.clone());
    let facing = get("facing");
    let flips = facing.as_deref().is_some_and(|f| f == a || f == b);
    let stairs = name.ends_with("_stairs");
    let is_door = name.ends_with("_door");
    let is_chest = name.ends_with("chest");
    let sw = |v: &str| -> String {
        if v == a {
            b.into()
        } else if v == b {
            a.into()
        } else {
            v.into()
        }
    };
    props
        .iter()
        .map(|(p, v)| {
            let nv = match p.as_str() {
                "facing" | "horizontal_facing" => sw(v),
                k if k == a => get(b).unwrap_or(v.clone()),
                k if k == b => get(a).unwrap_or(v.clone()),
                "hinge" if is_door => if v == "left" { "right".into() } else { "left".into() },
                "type" if is_chest => match v.as_str() {
                    "left" => "right".into(),
                    "right" => "left".into(),
                    o => o.into(),
                },
                "shape" if stairs && flips => match v.as_str() {
                    "inner_left" => "inner_right".into(),
                    "inner_right" => "inner_left".into(),
                    "outer_left" => "outer_right".into(),
                    "outer_right" => "outer_left".into(),
                    o => o.into(),
                },
                "shape" => {
                    // レール: 鏡の向きの文字を入れ替える
                    if v.starts_with("ascending_") {
                        format!("ascending_{}", sw(&v[10..]))
                    } else if v.contains('_') && !v.starts_with("inner") && !v.starts_with("outer") && v != "straight" {
                        let mut parts: Vec<String> = v.split('_').map(&sw).collect();
                        // north_east などの順（北・南が先）を保つ
                        if parts.len() == 2 && (parts[1] == "north" || parts[1] == "south") {
                            parts.swap(0, 1);
                        }
                        parts.join("_")
                    } else {
                        v.clone()
                    }
                }
                "rotation" => v
                    .parse::<i32>()
                    .map(|r| {
                        // Mirror.mirror(rotation, 16)
                        let c = if r > 8 { r - 16 } else { r };
                        if m == 1 { (8 - c + 16) % 16 } else { (16 - c) % 16 }.to_string()
                    })
                    .unwrap_or(v.clone()),
                "orientation" => v.split('_').map(&sw).collect::<Vec<_>>().join("_"),
                _ => v.clone(),
            };
            (p.clone(), nv)
        })
        .collect()
}

/// 鏡写しのあと回す（placeInWorld: state.mirror(m).rotate(r)）
pub fn transform_props(name: &str, props: &[(String, String)], m: Mirror, rot: u8) -> Vec<(String, String)> {
    tp::rotate_props(&mirror_props(name, props, m), rot)
}

/// 1 つの状態
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct S {
    pub name: String,
    pub props: Vec<(String, String)>,
}

impl S {
    pub fn parse(s: &str) -> S {
        let (n, p) = tp::parse_state(s);
        S::new(&n, p)
    }
    pub fn new(name: &str, mut props: Vec<(String, String)>) -> S {
        let name = if name.contains(':') { name.to_string() } else { format!("minecraft:{name}") };
        props.sort();
        S { name, props }
    }
    pub fn short(&self) -> &str {
        self.name.trim_start_matches("minecraft:")
    }
    pub fn get(&self, k: &str) -> Option<&str> {
        self.props.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str())
    }
    pub fn with(&self, k: &str, v: &str) -> S {
        let mut p: Vec<(String, String)> = self.props.iter().filter(|(a, _)| a != k).cloned().collect();
        p.push((k.into(), v.into()));
        S::new(&self.name, p)
    }
    /// 別のブロックへ、同じ名前の性質だけ写す（withPropertiesOf のかわり。性質は呼ぶ側で選ぶ）
    pub fn renamed(&self, name: &str, keep: &[&str]) -> S {
        S::new(name, self.props.iter().filter(|(a, _)| keep.contains(&a.as_str())).cloned().collect())
    }
}

/// 状態の表。番号 → 12 通りの番号（と水没した 12 通り）
pub struct Table {
    pub states: Vec<S>,
    index: HashMap<S, usize>,
    ids: Vec<[u16; 12]>,
    wet: Vec<[u16; 12]>,
    /// 型の名前 → 色違いごとの状態の番号
    tpls: HashMap<&'static str, Vec<Vec<usize>>>,
}

/// 型を使う構造物（この前で始まる型を全部登録する）
const PREFIXES: [&str; 7] = ["minecraft:igloo/", "minecraft:shipwreck/", "minecraft:underwater_ruin/", "minecraft:ruined_portal/", "minecraft:nether_fossils/", "minecraft:end_city/", "minecraft:woodland_mansion/"];

impl Table {
    pub fn new(reg: &mut BlockReg) -> Table {
        let mut t = Table { states: vec![], index: HashMap::new(), ids: vec![], wet: vec![], tpls: HashMap::new() };
        let mut names: Vec<&'static String> = tp::all().keys().filter(|k| PREFIXES.iter().any(|p| k.starts_with(p))).collect();
        names.sort();
        for k in names {
            let tpl = &tp::all()[k];
            let pals: Vec<Vec<usize>> = tpl.palettes.iter().map(|pal| pal.iter().map(|(n, pr)| t.add(reg, S::new(n, pr.clone()))).collect()).collect();
            t.tpls.insert(k.as_str(), pals);
        }
        // 処理で変わる先
        let base: Vec<S> = t.states.clone();
        for s in base {
            for o in super::templated::extra_states(&s) {
                t.add(reg, o);
            }
        }
        for s in super::templated::fixed_states() {
            t.add(reg, S::parse(s));
        }
        // 形の直しの行き先
        let base: Vec<S> = t.states.clone();
        for s in base {
            for o in shape_variants(&s) {
                t.add(reg, o);
            }
        }
        t
    }

    pub fn add(&mut self, reg: &mut BlockReg, s: S) -> usize {
        if let Some(&i) = self.index.get(&s) {
            return i;
        }
        let mut ids = [0u16; 12];
        let mut wet = [0u16; 12];
        let has_wl = s.get("waterlogged").is_some();
        for m in 0..3u8 {
            for r in 0..4u8 {
                let p = transform_props(&s.name, &s.props, m, r);
                let pr: Vec<(&str, &str)> = p.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
                let k = (m * 4 + r) as usize;
                ids[k] = reg.id(&s.name, &pr);
                wet[k] = if has_wl {
                    let pw: Vec<(&str, &str)> = pr.iter().map(|&(a, b)| if a == "waterlogged" { (a, "true") } else { (a, b) }).collect();
                    reg.id(&s.name, &pw)
                } else {
                    ids[k]
                };
            }
        }
        self.states.push(s.clone());
        self.ids.push(ids);
        self.wet.push(wet);
        self.index.insert(s, self.states.len() - 1);
        self.states.len() - 1
    }

    /// 状態の番号（登録していなければ None）
    pub fn find(&self, s: &S) -> Option<usize> {
        self.index.get(s).copied()
    }
    pub fn find_str(&self, s: &str) -> Option<usize> {
        self.find(&S::parse(s))
    }
    pub fn id(&self, st: usize, m: Mirror, rot: u8) -> u16 {
        self.ids[st][(m * 4 + (rot & 3)) as usize]
    }
    pub fn wet_id(&self, st: usize, m: Mirror, rot: u8) -> u16 {
        self.wet[st][(m * 4 + (rot & 3)) as usize]
    }
    pub fn palette(&self, name: &str, i: usize) -> Option<&Vec<usize>> {
        self.tpls.get(name).and_then(|p| p.get(i))
    }
}

/// 置き方（StructurePlaceSettings のうち使うもの）
#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub rot: u8,
    pub mirror: Mirror,
    pub pivot: [i32; 3],
    /// 水の中で waterlogged にする
    pub waterlog: bool,
}

/// 処理を通したあとの 1 つのブロック
pub struct Info {
    pub pos: [i32; 3],
    pub state: usize,
    /// 型の中の番号（箱の中身などを読む）
    pub src: usize,
}

/// 型の 1 つのブロックを処理する（processBlock を順に。None で置かない）
pub trait Proc {
    /// rel は型の中の位置、pos は世界の位置
    fn process(&self, t: &Table, lv: &dyn Level, rel: [i32; 3], pos: [i32; 3], st: usize) -> Option<usize>;
    /// 全部の位置を処理するか（CappedProcessor など。evaluatesEntirePieceState）
    fn whole(&self) -> bool {
        false
    }
    /// finalizeProcessing（CappedProcessor）
    fn finalize(&self, _t: &Table, _lv: &dyn Level, _origin: [i32; 3], _list: &mut [Info], _tpl: &Template) {}
}

/// 型の色違いの選び方（getRandomPalette: 位置の乱数）
pub fn palette_index(tpl: &Template, pos: [i32; 3]) -> usize {
    let n = tpl.palettes.len();
    if n <= 1 {
        return 0;
    }
    let mut r = Legacy::new(super::super::rand::pos_seed(pos[0], pos[1], pos[2]));
    r.next_int(n as i32) as usize
}

/// processBlockInfos（chunk の外は、全部を見る処理が無ければ飛ばす）
pub fn process(t: &Table, lv: &dyn Level, name: &str, pos: [i32; 3], s: &Settings, procs: &[&dyn Proc], chunk: &BB) -> Vec<Info> {
    let Some(tpl) = tp::get(name) else { return vec![] };
    let pi = palette_index(tpl, pos);
    let Some(pal) = t.palette(name, pi) else { return vec![] };
    let whole = procs.iter().any(|p| p.whole());
    let mut out = vec![];
    for (i, b) in tpl.blocks().enumerate() {
        let Some(&st0) = pal.get(b.state as usize) else { continue };
        let r = transform(b.pos, s.mirror, s.rot, s.pivot);
        let w = [r[0] + pos[0], r[1] + pos[1], r[2] + pos[2]];
        if !whole && !chunk.inside(w[0], w[1], w[2]) {
            continue;
        }
        let mut st = Some(st0);
        for p in procs {
            let Some(x) = st else { break };
            st = p.process(t, lv, b.pos, w, x);
        }
        if let Some(x) = st {
            out.push(Info { pos: w, state: x, src: i });
        }
    }
    for p in procs {
        p.finalize(t, lv, pos, &mut out, tpl);
    }
    out
}

/// 箱の中身の宝の表（Java の名前 minecraft:chests/xxx → 統合版の道筋）
pub fn bedrock_loot(java: &str) -> &'static str {
    match java.trim_start_matches("minecraft:") {
        "chests/ruined_portal" => "loot_tables/chests/ruined_portal.json",
        "chests/shipwreck_map" => "loot_tables/chests/shipwreck.json",
        "chests/shipwreck_supply" => "loot_tables/chests/shipwrecksupply.json",
        "chests/shipwreck_treasure" => "loot_tables/chests/shipwrecktreasure.json",
        "chests/igloo_chest" => "loot_tables/chests/igloo_chest.json",
        "chests/underwater_ruin_big" => "loot_tables/chests/underwater_ruin_big.json",
        "chests/underwater_ruin_small" => "loot_tables/chests/underwater_ruin_small.json",
        _ => "",
    }
}

/// placeInWorld のブロックを置くところ。箱（宝箱）は (世界の位置, 型の中の番号) を返す（乱数はあとで呼ぶ側が引く）
pub fn put_blocks(t: &Table, lv: &mut dyn Level, chunk: &BB, s: &Settings, list: &[Info], tpl: &Template, r: &mut Wg) -> Vec<([i32; 3], usize)> {
    let mut boxes = vec![];
    // 水を入れる候補（水没できて、前が水源でなかった所）と、型が水源を置いた所
    let mut to_fill: Vec<([i32; 3], usize)> = vec![];
    let mut locked: HashSet<[i32; 3]> = HashSet::new();
    for inf in list {
        let [x, y, z] = inf.pos;
        if !chunk.inside(x, y, z) {
            continue;
        }
        let prev = lv.get(x, y, z);
        let src = s.waterlog && is_water_source(lv, prev);
        let id = if src { t.wet_id(inf.state, s.mirror, s.rot) } else { t.id(inf.state, s.mirror, s.rot) };
        lv.set(x, y, z, id);
        lv.remove_be(inf.pos);
        if s.waterlog {
            let st = &t.states[inf.state];
            if st.short() == "water" && st.get("level").is_none_or(|l| l == "0") || st.get("waterlogged") == Some("true") {
                locked.insert(inf.pos);
            } else if st.get("waterlogged").is_some() && !src {
                to_fill.push((inf.pos, inf.state));
            }
        }
        if let Some(nbt) = tpl.block(inf.src).nbt {
            let bid = nbt["id"].as_str().unwrap_or("");
            // RandomizableContainer（宝箱・樽など）は、宝の表が無くても LootTableSeed を 1 つ引く
            let name = t.states[inf.state].short();
            let container = matches!(name, "chest" | "trapped_chest" | "barrel" | "dispenser" | "dropper" | "hopper" | "decorated_pot") || name.ends_with("shulker_box");
            if container && bid.trim_start_matches("minecraft:") != "structure_block" {
                let seed = r.next_long();
                let loot = bedrock_loot(nbt["LootTable"].as_str().unwrap_or(""));
                if !loot.is_empty() {
                    lv.add_be(inf.pos, Be::Chest { loot, seed });
                }
                boxes.push((inf.pos, inf.src));
            }
        }
    }
    // まわりの水源（型が置いた水は除く）から水を入れる。入らなくなるまで繰り返す
    let mut filled = true;
    while filled && !to_fill.is_empty() {
        filled = false;
        to_fill.retain(|&(p, st)| {
            let [x, y, z] = p;
            let got = [(0, 1, 0), (0, 0, -1), (1, 0, 0), (0, 0, 1), (-1, 0, 0)].iter().any(|&(dx, dy, dz)| {
                let q = [x + dx, y + dy, z + dz];
                !locked.contains(&q) && is_water_source(&*lv, lv.get(q[0], q[1], q[2]))
            });
            if got {
                lv.set(x, y, z, t.wet_id(st, s.mirror, s.rot));
                filled = true;
            }
            !got
        });
    }
    update_shape_at_edge(t, lv, list, chunk);
    update_shapes(t, lv, list, chunk);
    boxes
}

fn is_water_source(lv: &dyn Level, b: u16) -> bool {
    let reg = lv.reg();
    reg.name(b) == "minecraft:water" && reg.prop(b, "level").is_none_or(|l| l == "0") || reg.prop(b, "waterlogged") == Some("true")
}

/// 型の中の印（構造ブロック・DATA）: (世界の位置, metadata)。チャンクの中だけ、型の順
pub fn data_markers(tpl: &Template, pos: [i32; 3], s: &Settings, chunk: &BB) -> Vec<([i32; 3], String)> {
    let mut out = vec![];
    for b in tpl.blocks() {
        let Some(nbt) = b.nbt else { continue };
        if nbt["id"].as_str() != Some("minecraft:structure_block") || nbt["mode"].as_str() != Some("DATA") {
            continue;
        }
        let r = transform(b.pos, s.mirror, s.rot, s.pivot);
        let w = [r[0] + pos[0], r[1] + pos[1], r[2] + pos[2]];
        if chunk.inside(w[0], w[1], w[2]) {
            out.push((w, nbt["metadata"].as_str().unwrap_or("").to_string()));
        }
    }
    out
}

/// 型の中のジグソーを final_state にする（TemplateStructurePiece.postProcess）
pub fn jigsaws(t: &Table, lv: &mut dyn Level, tpl: &Template, pos: [i32; 3], s: &Settings, chunk: &BB) {
    for b in tpl.blocks() {
        let Some(nbt) = b.nbt else { continue };
        if nbt["id"].as_str() != Some("minecraft:jigsaw") {
            continue;
        }
        let r = transform(b.pos, s.mirror, s.rot, s.pivot);
        let w = [r[0] + pos[0], r[1] + pos[1], r[2] + pos[2]];
        if chunk.inside(w[0], w[1], w[2]) {
            let fs = nbt["final_state"].as_str().unwrap_or("minecraft:air");
            let id = t.find_str(fs).map(|i| t.id(i, 0, 0)).unwrap_or(AIR);
            lv.set(w[0], w[1], w[2], id);
        }
    }
}

/// BlockIgnoreProcessor
pub struct Ignore(pub &'static [&'static str]);

impl Proc for Ignore {
    fn process(&self, t: &Table, _lv: &dyn Level, _rel: [i32; 3], _pos: [i32; 3], st: usize) -> Option<usize> {
        if self.0.contains(&t.states[st].name.as_str()) { None } else { Some(st) }
    }
}

pub const STRUCTURE_BLOCK: Ignore = Ignore(&["minecraft:structure_block"]);
pub const STRUCTURE_AND_AIR: Ignore = Ignore(&["minecraft:air", "minecraft:structure_block"]);

// ---- 置いたあとの形の直し（knownShape でない型: Block.updateFromNeighbourShapes） ----

const SIDES: [(&str, i32, i32); 4] = [("north", 0, -1), ("east", 1, 0), ("south", 0, 1), ("west", -1, 0)];

fn is_fence(n: &str) -> bool {
    n.ends_with("_fence")
}
fn is_bars(n: &str) -> bool {
    n.ends_with("_pane") || n.ends_with("_bars") || n == "minecraft:iron_bars"
}
fn is_wall(n: &str) -> bool {
    n.ends_with("_wall")
}
fn is_stairs(n: &str) -> bool {
    n.ends_with("_stairs")
}

/// 真ん中に幅 w・その向きの端から長さ l の長方形（16 分の 1 の升で x0,z0,x1,z1）。Block.boxZ を rotateHorizontal したもの
fn arm(d: &str, w: i32, l: i32) -> (i32, i32, i32, i32) {
    let (a, b) = (8 - w / 2, 8 + w / 2);
    match d {
        "north" => (a, 0, b, l),
        "south" => (a, 16 - l, b, 16),
        "west" => (0, a, l, b),
        _ => (16 - l, a, 16, b),
    }
}

/// 当たり判定の下の面（getCollisionShape().getFaceShape(DOWN)）を 16×16 の升で
fn down_face(o: &Nb) -> [bool; 256] {
    let mut m = [false; 256];
    let mut fill = |(x0, z0, x1, z1): (i32, i32, i32, i32)| {
        for x in x0..x1 {
            for z in z0..z1 {
                m[(x * 16 + z) as usize] = true;
            }
        }
    };
    let n = o.name.as_str();
    if is_wall(n) {
        // makeShapes(24, 24): 柱 column(8)・横 boxZ(6, 0, 24, 0, 11)
        if o.get("up") == Some("true") {
            fill((4, 4, 12, 12));
        }
        for (d, _, _) in SIDES {
            if o.get(d).is_some_and(|v| v != "none") {
                fill(arm(d, 6, 11));
            }
        }
    } else if is_fence(n) || is_bars(n) {
        // CrossCollisionBlock: 柵は柱 4・横 4、板ガラス・鉄格子は 2・2。横は端から 8
        let w = if is_fence(n) { 4 } else { 2 };
        fill((8 - w / 2, 8 - w / 2, 8 + w / 2, 8 + w / 2));
        for (d, _, _) in SIDES {
            if o.get(d) == Some("true") {
                fill(arm(d, w, 8));
            }
        }
    } else if n.ends_with("_slab") {
        if o.get("type") != Some("top") {
            fill((0, 0, 16, 16));
        }
    } else if is_stairs(n) {
        if o.get("half") == Some("top") {
            // 上付きの階段で下に届くのは段の側の半分（形の曲がりは見ない）
            fill(arm(o.get("facing").unwrap_or("north"), 16, 8));
        } else {
            fill((0, 0, 16, 16));
        }
    } else if o.solid {
        fill((0, 0, 16, 16));
    }
    m
}

fn covered(m: &[bool; 256], x0: i32, z0: i32, x1: i32, z1: i32) -> bool {
    (x0..x1).all(|x| (z0..z1).all(|z| m[(x * 16 + z) as usize]))
}

/// #minecraft:wall_post_override（data/vanilla の block_tags の中身: 感圧板・看板・旗・たいまつ・糸・サボテンの花。吊り看板・壁のたいまつは入らない）
fn wall_post_override(n: &str) -> bool {
    let n = n.trim_start_matches("minecraft:");
    n.ends_with("_pressure_plate")
        || (n.ends_with("_sign") && !n.contains("hanging"))
        || n.ends_with("_banner")
        || matches!(n, "torch" | "soul_torch" | "redstone_torch" | "copper_torch" | "tripwire" | "cactus_flower")
}

/// 形を直す相手の状態を先に登録する（Table::new から）
pub(crate) fn shape_variants(s: &S) -> Vec<S> {
    let n = s.name.as_str();
    let mut out = vec![];
    let wl: Vec<&str> = if s.get("waterlogged").is_some() { vec!["false", "true"] } else { vec![] };
    let with_wl = |p: Vec<(String, String)>, out: &mut Vec<S>| {
        if wl.is_empty() {
            out.push(S::new(n, p));
        } else {
            for w in &wl {
                let mut q = p.clone();
                q.push(("waterlogged".into(), (*w).into()));
                out.push(S::new(n, q));
            }
        }
    };
    if is_fence(n) || is_bars(n) {
        for m in 0..16 {
            let p: Vec<(String, String)> = SIDES.iter().enumerate().map(|(i, (d, _, _))| (d.to_string(), (m >> i & 1 == 1).to_string())).collect();
            with_wl(p, &mut out);
        }
    } else if is_wall(n) {
        for m in 0..81 {
            for up in ["false", "true"] {
                let mut p: Vec<(String, String)> = SIDES.iter().enumerate().map(|(i, (d, _, _))| (d.to_string(), ["none", "low", "tall"][(m / 3usize.pow(i as u32)) % 3].to_string())).collect();
                p.push(("up".into(), up.into()));
                with_wl(p, &mut out);
            }
        }
    } else if is_stairs(n) {
        for f in ["north", "east", "south", "west"] {
            for h in ["top", "bottom"] {
                for sh in ["straight", "inner_left", "inner_right", "outer_left", "outer_right"] {
                    let p = vec![("facing".to_string(), f.to_string()), ("half".to_string(), h.to_string()), ("shape".to_string(), sh.to_string())];
                    with_wl(p, &mut out);
                }
            }
        }
    }
    out
}

struct Nb {
    name: String,
    props: Vec<(String, String)>,
    solid: bool,
}

impl Nb {
    fn get(&self, k: &str) -> Option<&str> {
        self.props.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str())
    }
}

impl Nb {
    /// face の向きの面がしっかりしているか（isFaceSturdy のかわり。階段は背中の面・ハーフは上下の両方のときだけ）
    fn sturdy(&self, face: &str) -> bool {
        if is_stairs(&self.name) {
            return self.get("facing") == Some(face) && !self.get("shape").unwrap_or("straight").starts_with("outer");
        }
        if self.name.ends_with("_slab") {
            return self.get("type") == Some("double");
        }
        self.solid
    }
}

fn nb(lv: &dyn Level, x: i32, y: i32, z: i32) -> Nb {
    let b = lv.get(x, y, z);
    let js = lv.reg().get(b);
    Nb { name: js.name.clone(), props: js.props.clone(), solid: lv.is_solid(b) && !js.name.contains("leaves") && !js.name.contains("shulker_box") && !js.name.ends_with("carpet") }
}

fn ccw(d: &str) -> &'static str {
    match d {
        "north" => "west",
        "west" => "south",
        "south" => "east",
        _ => "north",
    }
}
fn opp(d: &str) -> &'static str {
    match d {
        "north" => "south",
        "south" => "north",
        "east" => "west",
        _ => "east",
    }
}
fn step(d: &str) -> (i32, i32) {
    match d {
        "north" => (0, -1),
        "south" => (0, 1),
        "east" => (1, 0),
        _ => (-1, 0),
    }
}
fn axis(d: &str) -> bool {
    d == "north" || d == "south"
}

/// FenceGateBlock.connectsToDirection
fn gate_connects(n: &Nb, d: &str) -> bool {
    n.name.ends_with("_fence_gate") && n.get("facing").is_some_and(|f| axis(f) != axis(d))
}

/// 1 つの状態を、まわりを見て直す（直さないものは None）
/// from: None は全部の向き（updateFromNeighbourShapes）、Some(向き) はその向きのとなりだけ（BlockState.updateShape。up は上・down は下）
fn updated(lv: &dyn Level, s: &S, p: [i32; 3], from: Option<&str>) -> Option<S> {
    let n = s.name.as_str();
    let [x, y, z] = p;
    let redo = |d: &str| from.is_none_or(|f| f == d);
    if is_fence(n) {
        let wooden = n != "minecraft:nether_brick_fence";
        let mut q = s.clone();
        for (d, dx, dz) in SIDES {
            if !redo(d) {
                continue;
            }
            let o = nb(lv, x + dx, y, z + dz);
            let same = is_fence(&o.name) && (o.name != "minecraft:nether_brick_fence") == wooden;
            q = q.with(d, if same || gate_connects(&o, d) || o.sturdy(opp(d)) { "true" } else { "false" });
        }
        return Some(q);
    }
    if is_bars(n) {
        let mut q = s.clone();
        for (d, dx, dz) in SIDES {
            if !redo(d) {
                continue;
            }
            let o = nb(lv, x + dx, y, z + dz);
            q = q.with(d, if is_bars(&o.name) || is_wall(&o.name) || o.sturdy(opp(d)) { "true" } else { "false" });
        }
        return Some(q);
    }
    if is_wall(n) {
        if from == Some("down") {
            return None;
        }
        // WallBlock.updateShape: 横の高さは上のブロックの当たり判定の下の面が試しの形を覆うか（TEST_SHAPES_WALL・TEST_SHAPE_POST）
        let above = nb(lv, x, y + 1, z);
        let face = down_face(&above);
        let mut q = s.clone();
        let mut side = ["none"; 4];
        for (i, (d, dx, dz)) in SIDES.iter().enumerate() {
            let c = if redo(d) {
                let o = nb(lv, x + dx, y, z + dz);
                is_wall(&o.name) || is_bars(&o.name) || gate_connects(&o, d) || o.sturdy(opp(d))
            } else {
                s.get(d).is_some_and(|v| v != "none")
            };
            let (a, b, e, f) = arm(d, 2, 9);
            side[i] = if !c { "none" } else if covered(&face, a, b, e, f) { "tall" } else { "low" };
            q = q.with(d, side[i]);
        }
        // shouldRaisePost
        let none = |i: usize| side[i] == "none";
        let up = if is_wall(&above.name) && above.get("up") == Some("true") {
            true
        } else if (none(0) && none(1) && none(2) && none(3)) || none(0) != none(2) || none(1) != none(3) {
            true
        } else if (side[0] == "tall" && side[2] == "tall") || (side[1] == "tall" && side[3] == "tall") {
            false
        } else {
            wall_post_override(&above.name) || covered(&face, 7, 7, 9, 9)
        };
        return Some(q.with("up", if up { "true" } else { "false" }));
    }
    if is_stairs(n) {
        if matches!(from, Some("up") | Some("down")) {
            return None;
        }
        let f = s.get("facing")?;
        let half = s.get("half")?;
        let is_st = |o: &Nb| is_stairs(&o.name);
        let at = |d: &str| {
            let (dx, dz) = step(d);
            nb(lv, x + dx, y, z + dz)
        };
        let can_take = |d: &str| {
            let o = at(d);
            !is_st(&o) || o.get("facing") != Some(f) || o.get("half") != Some(half)
        };
        let behind = at(f);
        if is_st(&behind) && behind.get("half") == Some(half) {
            let bf = behind.get("facing").unwrap_or("north");
            if axis(bf) != axis(f) && can_take(opp(bf)) {
                return Some(s.with("shape", if bf == ccw(f) { "outer_left" } else { "outer_right" }));
            }
        }
        let front = at(opp(f));
        if is_st(&front) && front.get("half") == Some(half) {
            let ff = front.get("facing").unwrap_or("north");
            if axis(ff) != axis(f) && can_take(ff) {
                return Some(s.with("shape", if ff == ccw(f) { "inner_left" } else { "inner_right" }));
            }
        }
        return Some(s.with("shape", "straight"));
    }
    None
}

/// StructureTemplate.updateShapeAtEdge: 置いた所の外側のとなり（チャンクの中）を、置いた側の向きだけ直す。
/// 置いた所の側の直しは、このあとの update_shapes が全部の向きでやり直すので省く
fn update_shape_at_edge(t: &Table, lv: &mut dyn Level, list: &[Info], chunk: &BB) {
    let placed: HashSet<[i32; 3]> = list.iter().filter(|i| chunk.inside(i.pos[0], i.pos[1], i.pos[2])).map(|i| i.pos).collect();
    // (となりへの差, となりから見た置いた所の向き)
    const DIRS: [([i32; 3], &str); 6] = [([-1, 0, 0], "east"), ([1, 0, 0], "west"), ([0, -1, 0], "up"), ([0, 1, 0], "down"), ([0, 0, -1], "south"), ([0, 0, 1], "north")];
    for inf in list {
        if !placed.contains(&inf.pos) {
            continue;
        }
        for (d, back) in DIRS {
            let q = [inf.pos[0] + d[0], inf.pos[1] + d[1], inf.pos[2] + d[2]];
            if placed.contains(&q) || !chunk.inside(q[0], q[1], q[2]) {
                continue;
            }
            let b = lv.get(q[0], q[1], q[2]);
            let js = lv.reg().get(b);
            let n = js.name.as_str();
            if !(is_fence(n) || is_bars(n) || is_wall(n) || is_stairs(n)) {
                continue;
            }
            let s = S::new(n, js.props.clone());
            if let Some(u) = updated(&*lv, &s, q, Some(back)) {
                if u != s {
                    if let Some(i) = t.find(&u) {
                        lv.set(q[0], q[1], q[2], t.id(i, 0, 0));
                    }
                }
            }
        }
    }
}

/// 置いた（チャンクの中の）ブロックの形を、置いた順に直す
pub fn update_shapes(t: &Table, lv: &mut dyn Level, list: &[Info], chunk: &BB) {
    for inf in list {
        let [x, y, z] = inf.pos;
        if !chunk.inside(x, y, z) {
            continue;
        }
        let b = lv.get(x, y, z);
        let js = lv.reg().get(b);
        let n = js.name.as_str();
        if !(is_fence(n) || is_bars(n) || is_wall(n) || is_stairs(n)) {
            continue;
        }
        let s = S::new(n, js.props.clone());
        if let Some(q) = updated(&*lv, &s, inf.pos, None) {
            if q != s {
                if let Some(i) = t.find(&q) {
                    lv.set(x, y, z, t.id(i, 0, 0));
                }
            }
        }
    }
}
