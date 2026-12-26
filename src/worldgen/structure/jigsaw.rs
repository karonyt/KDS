//! ジグソーの構造物（Java の JigsawStructure・JigsawPlacement・StructureTemplatePool・SinglePoolElement・
//! StructureTemplate.placeInWorld と、使う StructureProcessor を移したもの）。トライアルチャンバー・古代都市・村・前哨基地など。
//!
//! - 部品の組み立て（Placer）は Java と同じ順に乱数を使う: 回転・型の選び方・ジグソーの混ぜ方・優先度の順・空き場所（VoxelShape）の引き算。
//!   空き場所は「外の箱 − 使った箱の集まり」で持つ（箱はみな整数なので VoxelShape の和・差と同じ答えになる）。
//! - 置くとき: 型のブロック（Java の buildInfoList と同じく、中身を持つものはあとで y・x・z の順）に加工（processor）を当ててから置く。
//!   rule・block_rot は位置から作る乱数（Mth.getSeed）なので順に依らない。宝箱の LootTableSeed だけ置く順に構造物の乱数を使う。
//! - 型の中のエンティティは置く（placeEntities・finalizeSpawn: 村人の種類はバイオーム、子ども・ニートは型の名前から）。
//!   capped は型の全部を加工してから当てる（evaluatesEntirePieceState。その型だけチャンクの外も加工する）。

use super::*;
use crate::worldgen::template;
use serde_json::Value;
use std::collections::{BTreeMap, HashSet, VecDeque};

// ---- 向き（Direction） ----

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum D6 {
    Down,
    Up,
    N,
    S,
    W,
    E,
}

impl D6 {
    fn parse(s: &str) -> D6 {
        match s {
            "down" => D6::Down,
            "up" => D6::Up,
            "north" => D6::N,
            "south" => D6::S,
            "west" => D6::W,
            _ => D6::E,
        }
    }
    fn step(self) -> [i32; 3] {
        match self {
            D6::Down => [0, -1, 0],
            D6::Up => [0, 1, 0],
            D6::N => [0, 0, -1],
            D6::S => [0, 0, 1],
            D6::W => [-1, 0, 0],
            D6::E => [1, 0, 0],
        }
    }
    fn opp(self) -> D6 {
        match self {
            D6::Down => D6::Up,
            D6::Up => D6::Down,
            D6::N => D6::S,
            D6::S => D6::N,
            D6::W => D6::E,
            D6::E => D6::W,
        }
    }
    /// Rotation.rotate（時計回りに rot 回）
    fn rot(self, rot: u8) -> D6 {
        let hor = [D6::N, D6::E, D6::S, D6::W];
        match hor.iter().position(|&d| d == self) {
            Some(i) => hor[(i + rot as usize) & 3],
            None => self,
        }
    }
}

fn add(a: [i32; 3], b: [i32; 3]) -> [i32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn sub(a: [i32; 3], b: [i32; 3]) -> [i32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// Mth.getSeed
pub fn pos_seed(x: i32, y: i32, z: i32) -> i64 {
    let mut s = (x.wrapping_mul(3129871) as i64) ^ (z as i64).wrapping_mul(116129781) ^ (y as i64);
    s = s.wrapping_mul(s).wrapping_mul(42317861).wrapping_add(s.wrapping_mul(11));
    s >> 16
}

/// Util.shuffle
fn shuffle<T>(v: &mut [T], r: &mut dyn JRand) {
    let mut i = v.len();
    while i > 1 {
        let to = r.next_int(i as i32) as usize;
        v.swap(i - 1, to);
        i -= 1;
    }
}

// ---- 型 ----

/// ジグソーのブロック（StructureTemplate.JigsawBlockInfo）
#[derive(Clone, Debug)]
pub struct Jig {
    pub pos: [i32; 3],
    front: D6,
    top: D6,
    rollable: bool,
    /// None は地物の部品（どれにでもつながる）
    name: Option<String>,
    pool: String,
    target: String,
    place_prio: i32,
    sel_prio: i32,
}

impl Jig {
    fn rotated(&self, rot: u8, at: [i32; 3]) -> Jig {
        let mut j = self.clone();
        j.pos = add(template::rotate_pos(self.pos, rot), at);
        j.front = self.front.rot(rot);
        j.top = self.top.rot(rot);
        j
    }
}

/// 型（StructureTemplate）。ブロックは共通の型（template）をそのまま見る（写さない: メモリ）
pub struct Tpl {
    size: [i32; 3],
    t: Option<&'static template::Template>,
    /// buildInfoList の順（中身なし → 中身あり。それぞれ y・x・z の順）の、型のブロックの番号
    order: Vec<u32>,
    /// パレットごとの、パレットの番号 → StTab の番号
    ids: Vec<Vec<u32>>,
    /// パレットごとのジグソー
    jigs: Vec<Vec<Jig>>,
    /// 型のエンティティ
    ents: Vec<TEnt>,
    /// 型の名前
    name: String,
}

impl Tpl {
    fn palette(&self, at: [i32; 3]) -> usize {
        if self.ids.len() <= 1 {
            return 0;
        }
        // getRandomPalette: RandomSource.create(Mth.getSeed(pos)).nextInt(n)
        Legacy::new(pos_seed(at[0], at[1], at[2])).next_int(self.ids.len() as i32) as usize
    }
    fn bb(&self, at: [i32; 3], rot: u8) -> BB {
        let a = template::rotate_pos([0, 0, 0], rot);
        let b = template::rotate_pos([self.size[0] - 1, self.size[1] - 1, self.size[2] - 1], rot);
        BB::new(a[0] + at[0], a[1] + at[1], a[2] + at[2], b[0] + at[0], b[1] + at[1], b[2] + at[2])
    }
}

/// 状態の表（型・規則の出力の状態を、回転 4 つと「水に浸かった」版まで先に登録する）
pub struct StTab {
    pub names: Vec<String>,
    pub props: Vec<Vec<(String, String)>>,
    /// 回転ごとの番号
    pub ids: Vec<[u16; 4]>,
    /// waterlogged=true にしたもの（性質が無ければ ids と同じ）
    pub wet: Vec<[u16; 4]>,
    by_key: HashMap<String, u32>,
}

impl StTab {
    fn get(&mut self, reg: &mut BlockReg, name: &str, props: &[(String, String)]) -> u32 {
        let name = if name.contains(':') { name.to_string() } else { format!("minecraft:{name}") };
        let mut ps = props.to_vec();
        ps.sort();
        let key = format!("{name}{ps:?}");
        if let Some(&i) = self.by_key.get(&key) {
            return i;
        }
        let mk = |reg: &mut BlockReg, ps: &[(String, String)], k: u8| {
            let pr = template::rotate_props(ps, k);
            let pr: Vec<(&str, &str)> = pr.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
            reg.id(&name, &pr)
        };
        let ids = [0u8, 1, 2, 3].map(|k| mk(reg, &ps, k));
        let wet = if ps.iter().any(|(k, _)| k == "waterlogged") {
            let w: Vec<(String, String)> = ps.iter().map(|(k, v)| (k.clone(), if k == "waterlogged" { "true".into() } else { v.clone() })).collect();
            [0u8, 1, 2, 3].map(|k| mk(reg, &w, k))
        } else {
            ids
        };
        self.names.push(name);
        self.props.push(ps);
        self.ids.push(ids);
        self.wet.push(wet);
        let i = (self.names.len() - 1) as u32;
        self.by_key.insert(key, i);
        i
    }
    fn parse(&mut self, reg: &mut BlockReg, s: &str) -> u32 {
        let (n, p) = template::parse_state(s);
        self.get(reg, &n, &p)
    }
    fn from_json(&mut self, reg: &mut BlockReg, v: &Value) -> u32 {
        if let Some(s) = v.as_str() {
            return self.parse(reg, s);
        }
        // Name/Properties（NBT の形）と id/properties（コーデックの形）の両方がある
        let name = v["Name"].as_str().or(v["id"].as_str()).unwrap_or("minecraft:air");
        let props: Vec<(String, String)> = v
            .get("Properties")
            .or(v.get("properties"))
            .and_then(|p| p.as_object())
            .map(|o| o.iter().map(|(k, v)| (k.clone(), v.as_str().map(String::from).unwrap_or_else(|| v.to_string()))).collect())
            .unwrap_or_default();
        self.get(reg, name, &props)
    }
}

// ---- 加工（StructureProcessor） ----

#[derive(Clone, Debug)]
enum Test {
    Always,
    /// block_match・tag_match（名前の集まり）
    Names(Arc<HashSet<String>>),
    /// blockstate_match（状態の番号）
    State(u32),
    RandomNames(Arc<HashSet<String>>, f32),
    RandomState(u32, f32),
}

#[derive(Clone, Debug)]
enum PosTest {
    Always,
    /// axis_aligned_linear_pos
    Axis { min_chance: f32, max_chance: f32, min_dist: i32, max_dist: i32, axis: usize },
}

#[derive(Clone, Debug)]
enum Bem {
    Pass,
    Clear,
    Loot(String),
    Static(Value),
}

#[derive(Clone, Debug)]
struct Rule {
    input: Test,
    loc: Test,
    pos: PosTest,
    out: u32,
    bem: Bem,
}

#[derive(Clone, Debug)]
enum Proc {
    /// block_ignore（名前の集まり）
    Ignore(Vec<String>),
    JigsawReplace,
    Rule(Vec<Rule>),
    Rot { integrity: f32, only: Option<Arc<HashSet<String>>> },
    Protect(Arc<HashSet<String>>),
    /// gravity（true は海底）
    Gravity { floor: bool, offset: i32 },
    /// capped（CappedProcessor）: 型の全部を加工したあと、型の位置の乱数で並べ替えて limit 個まで中の rule を当てる。
    /// limit は (最小, 最大)（constant は同じ値）
    Capped { limit: (i32, i32), rules: Vec<Rule> },
}

// ---- 部品の種類（StructurePoolElement） ----

enum Elem {
    Empty,
    Single { tpl: Arc<Tpl>, procs: Arc<Vec<Proc>>, rigid: bool, legacy: bool, waterlog: Option<bool> },
    List { elems: Vec<Arc<Elem>>, rigid: bool },
    Feature { name: String, rigid: bool },
}

impl Elem {
    fn rigid(&self) -> bool {
        match self {
            Elem::Empty => true,
            Elem::Single { rigid, .. } | Elem::List { rigid, .. } | Elem::Feature { rigid, .. } => *rigid,
        }
    }
    /// getShuffledJigsawBlocks
    fn jigsaws(&self, at: [i32; 3], rot: u8, r: &mut dyn JRand) -> Vec<Jig> {
        match self {
            Elem::Empty => vec![],
            Elem::Single { tpl, .. } => {
                let p = tpl.palette(at);
                let mut v: Vec<Jig> = tpl.jigs[p].iter().map(|j| j.rotated(rot, at)).collect();
                shuffle(&mut v, r);
                // 選ぶ優先度の高い順（安定）
                v.sort_by_key(|j| -j.sel_prio);
                v
            }
            Elem::List { elems, .. } => elems[0].jigsaws(at, rot, r),
            Elem::Feature { .. } => vec![Jig {
                pos: at,
                front: D6::Down,
                top: D6::S,
                rollable: true,
                name: None,
                pool: "minecraft:empty".into(),
                target: "minecraft:empty".into(),
                place_prio: 0,
                sel_prio: 0,
            }],
        }
    }
    /// getBoundingBox
    fn bb(&self, at: [i32; 3], rot: u8) -> BB {
        match self {
            Elem::Empty => BB::new(at[0], at[1], at[2], at[0], at[1], at[2]),
            Elem::Single { tpl, .. } => tpl.bb(at, rot),
            Elem::List { elems, .. } => {
                let mut it = elems.iter().filter(|e| !matches!(***e, Elem::Empty)).map(|e| e.bb(at, rot));
                let first = it.next().unwrap_or(BB::new(at[0], at[1], at[2], at[0], at[1], at[2]));
                it.fold(first, |a, b| a.encapsulate(&b))
            }
            Elem::Feature { .. } => BB::new(at[0], at[1], at[2], at[0], at[1], at[2]),
        }
    }
}

struct Pool {
    list: Vec<Arc<Elem>>,
    fallback: String,
}

impl Pool {
    fn shuffled(&self, r: &mut dyn JRand) -> Vec<Arc<Elem>> {
        let mut v = self.list.clone();
        shuffle(&mut v, r);
        v
    }
}

// ---- 構造物の設定（JigsawStructure） ----

#[derive(Clone, Debug)]
enum Anchor {
    Abs(i32),
    Bottom(i32),
    Top(i32),
}

#[derive(Clone, Debug)]
enum HeightP {
    Const(Anchor),
    Uniform(Anchor, Anchor),
}

#[derive(Clone, Debug)]
enum Alias {
    Direct(String, String),
    Random(String, Vec<(String, i32)>),
    Group(Vec<(Vec<Alias>, i32)>),
}

pub struct JigsawDef {
    start_pool: String,
    start_jigsaw: Option<String>,
    max_depth: i32,
    height: HeightP,
    hack: bool,
    /// project_start_to_heightmap（Some(true) は海底）
    project: Option<bool>,
    max_h: i32,
    max_v: i32,
    aliases: Vec<Alias>,
    pad: (i32, i32),
    waterlog: bool,
}

/// ジグソーの型・池・加工の全部（次元ごとに 1 つ）
pub struct Jigsaw {
    pools: HashMap<String, Pool>,
    pub st: StTab,
    pub defs: HashMap<String, JigsawDef>,
    max_size: Mutex<HashMap<String, i32>>,
    /// バイオームの番号 → 村人の種類（統合版の MarkVariant）。Structures::new が入れる
    pub vtype: Vec<u8>,
    /// ワールドの種（capped の位置の乱数）。Structures::new が入れる
    pub seed: i64,
}

/// Java の VillagerType.byBiome（26.3）→ 統合版の MarkVariant（0 平原・1 砂漠・2 ジャングル・3 サバンナ・4 雪・5 沼・6 タイガ）
pub fn villager_type(biome: &str) -> u8 {
    match biome.trim_start_matches("minecraft:") {
        "badlands" | "desert" | "eroded_badlands" | "wooded_badlands" => 1,
        "bamboo_jungle" | "jungle" | "sparse_jungle" => 2,
        "savanna_plateau" | "savanna" | "windswept_savanna" => 3,
        "deep_frozen_ocean" | "frozen_ocean" | "frozen_river" | "ice_spikes" | "snowy_beach" | "snowy_taiga" | "snowy_plains" | "grove" | "snowy_slopes" | "frozen_peaks" | "jagged_peaks" => 4,
        "swamp" | "mangrove_swamp" => 5,
        "old_growth_spruce_taiga" | "old_growth_pine_taiga" | "windswept_gravelly_hills" | "windswept_hills" | "taiga" | "windswept_forest" => 6,
        _ => 0,
    }
}

/// 型のエンティティ（統合版の id と、型の名前から分かること）
pub struct TEnt {
    /// 型の中のブロックの位置（チャンクの中か見る）・細かい位置・向き
    pos: [i32; 3],
    exact: [f64; 3],
    yaw: f32,
    id: &'static str,
    /// 村人・村人ゾンビ（種類をバイオームから）
    villager: bool,
    baby: bool,
    nitwit: bool,
    /// 前哨基地の略奪者（true = 隊長）。位置は型の角の数そのまま（ブロックの角）を回す
    guard: Option<bool>,
}

/// 前哨基地の塔に、できた時から居る略奪者（型の中の位置・隊長か）。統合版の型（structures/pillageroutpost/watchtower.nbt・watchtower_overgrown.nbt）の
/// data の印 pillager・captain の位置で、Java の型には無い。BDS 1.26.70.3 に作らせた 5 基（向き 3 通り）の 40 体と全部合う（12/26 bp/KaroOp9）:
/// ブロックの角（+0.5 しない）に向き 0 で立ち、角の柱に当たる分だけ押し出される。8 体とも残り（Persistent）、隊長は 1 体。
/// domobspawning が false の間にできた基地には居ない（server.rs の install_entities）
const GUARDS: [([i32; 3], bool); 8] = [([7, 1, 7], false), ([4, 6, 4], false), ([10, 6, 4], false), ([7, 6, 7], false), ([10, 6, 10], false), ([8, 10, 7], false), ([7, 14, 3], false), ([7, 14, 11], true)];

/// Java の id → 統合版の id（置かないものは None）
fn bedrock_entity(id: &str) -> Option<&'static str> {
    Some(match id.trim_start_matches("minecraft:") {
        "villager" => "minecraft:villager_v2",
        "zombie_villager" => "minecraft:zombie_villager_v2",
        "iron_golem" => "minecraft:iron_golem",
        "cat" => "minecraft:cat",
        "cow" => "minecraft:cow",
        "pig" => "minecraft:pig",
        "sheep" => "minecraft:sheep",
        "horse" => "minecraft:horse",
        "chicken" => "minecraft:chicken",
        "pillager" => "minecraft:pillager",
        "allay" => "minecraft:allay",
        "witch" => "minecraft:witch",
        "vindicator" => "minecraft:vindicator",
        "evoker" => "minecraft:evocation_illager",
        "piglin" => "minecraft:piglin",
        "piglin_brute" => "minecraft:piglin_brute",
        "hoglin" => "minecraft:hoglin",
        "camel" => "minecraft:camel",
        "armor_stand" => "minecraft:armor_stand",
        _ => return None,
    })
}

fn anchor(v: &Value) -> Anchor {
    if let Some(a) = v["absolute"].as_i64() {
        Anchor::Abs(a as i32)
    } else if let Some(a) = v["above_bottom"].as_i64() {
        Anchor::Bottom(a as i32)
    } else if let Some(a) = v["below_top"].as_i64() {
        Anchor::Top(a as i32)
    } else {
        Anchor::Abs(0)
    }
}

fn alias(v: &Value) -> Option<Alias> {
    let ty = v["type"].as_str()?.trim_start_matches("minecraft:");
    Some(match ty {
        "direct" => Alias::Direct(v["alias"].as_str()?.into(), v["target"].as_str()?.into()),
        "random" => Alias::Random(
            v["alias"].as_str()?.into(),
            v["targets"].as_array()?.iter().filter_map(|t| Some((t["data"].as_str()?.to_string(), t["weight"].as_i64().unwrap_or(1) as i32))).collect(),
        ),
        "random_group" => Alias::Group(
            v["groups"]
                .as_array()?
                .iter()
                .map(|g| (g["data"].as_array().into_iter().flatten().filter_map(alias).collect(), g["weight"].as_i64().unwrap_or(1) as i32))
                .collect(),
        ),
        _ => return None,
    })
}

/// 重みつきで選ぶ（WeightedList.getRandomOrThrow）
fn weighted<'a, T>(l: &'a [(T, i32)], r: &mut dyn JRand) -> Option<&'a T> {
    let total: i32 = l.iter().map(|x| x.1).sum();
    if total <= 0 {
        return None;
    }
    let mut k = r.next_int(total);
    for (v, w) in l {
        k -= w;
        if k < 0 {
            return Some(v);
        }
    }
    None
}

fn resolve(a: &Alias, r: &mut dyn JRand, out: &mut HashMap<String, String>) {
    match a {
        Alias::Direct(k, v) => {
            out.insert(k.clone(), v.clone());
        }
        Alias::Random(k, l) => {
            if let Some(v) = weighted(l, r) {
                out.insert(k.clone(), v.clone());
            }
        }
        Alias::Group(g) => {
            if let Some(list) = weighted(g, r) {
                for b in list {
                    resolve(b, r, out);
                }
            }
        }
    }
}

impl Jigsaw {
    /// structure の中のジグソーの構造物と、そこから届く池・型を読む
    pub fn new(data: &Value, reg: &mut BlockReg, keys: &[String]) -> Jigsaw {
        let mut j = Jigsaw { pools: HashMap::new(), st: StTab { names: vec![], props: vec![], ids: vec![], wet: vec![], by_key: HashMap::new() }, defs: HashMap::new(), max_size: Mutex::new(HashMap::new()), vtype: vec![], seed: 0 };
        let tags = &data["block_tags"];
        let mut tag_cache: HashMap<String, Arc<HashSet<String>>> = HashMap::new();
        let mut names_of = |v: &Value| -> Arc<HashSet<String>> {
            let list: Vec<String> = match v {
                Value::String(s) => vec![s.clone()],
                Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
                _ => vec![],
            };
            let key = list.join(",");
            if let Some(s) = tag_cache.get(&key) {
                return s.clone();
            }
            let mut set = HashSet::new();
            for n in &list {
                if let Some(t) = n.strip_prefix('#') {
                    let t = if t.contains(':') { t.to_string() } else { format!("minecraft:{t}") };
                    for b in tags[&t].as_array().into_iter().flatten() {
                        if let Some(b) = b.as_str() {
                            set.insert(b.to_string());
                        }
                    }
                } else {
                    set.insert(if n.contains(':') { n.clone() } else { format!("minecraft:{n}") });
                }
            }
            let a = Arc::new(set);
            tag_cache.insert(key, a.clone());
            a
        };
        let mut todo: Vec<String> = vec![];
        for k in keys {
            let s = &data["structure"][k];
            let md = &s["max_distance_from_center"];
            let (max_h, max_v) = match md {
                Value::Number(n) => (n.as_i64().unwrap_or(80) as i32, n.as_i64().unwrap_or(80) as i32),
                Value::Object(_) => (md["horizontal"].as_i64().unwrap_or(80) as i32, md["vertical"].as_i64().unwrap_or(4064) as i32),
                _ => (80, 80),
            };
            let sh = &s["start_height"];
            let height = if sh["type"].as_str().map(|t| t.ends_with("uniform")).unwrap_or(false) {
                HeightP::Uniform(anchor(&sh["min_inclusive"]), anchor(&sh["max_inclusive"]))
            } else if sh.get("type").is_some() && sh.get("value").is_some() {
                HeightP::Const(anchor(&sh["value"]))
            } else {
                if sh.get("type").is_some() {
                    eprintln!("ジグソー: 高さの種類 {} はまだ（{k}）", sh["type"]);
                }
                HeightP::Const(anchor(sh))
            };
            let pad = match &s["dimension_padding"] {
                Value::Number(n) => (n.as_i64().unwrap_or(0) as i32, n.as_i64().unwrap_or(0) as i32),
                Value::Object(o) => (o.get("bottom").and_then(|v| v.as_i64()).unwrap_or(0) as i32, o.get("top").and_then(|v| v.as_i64()).unwrap_or(0) as i32),
                _ => (0, 0),
            };
            let def = JigsawDef {
                start_pool: s["start_pool"].as_str().unwrap_or("minecraft:empty").into(),
                start_jigsaw: s["start_jigsaw_name"].as_str().map(String::from),
                max_depth: s["size"].as_i64().unwrap_or(0) as i32,
                height,
                hack: s["use_expansion_hack"].as_bool().unwrap_or(false),
                project: s["project_start_to_heightmap"].as_str().map(|h| h.contains("OCEAN_FLOOR")),
                max_h,
                max_v,
                aliases: s["pool_aliases"].as_array().into_iter().flatten().filter_map(alias).collect(),
                pad,
                waterlog: s["liquid_settings"].as_str() != Some("ignore_waterlogging"),
            };
            todo.push(def.start_pool.clone());
            fn targets(a: &Alias, out: &mut Vec<String>) {
                match a {
                    Alias::Direct(_, t) => out.push(t.clone()),
                    Alias::Random(_, l) => out.extend(l.iter().map(|x| x.0.clone())),
                    Alias::Group(g) => {
                        for (l, _) in g {
                            for b in l {
                                targets(b, out);
                            }
                        }
                    }
                }
            }
            for a in &def.aliases {
                targets(a, &mut todo);
            }
            j.defs.insert(k.clone(), def);
        }
        // 池を、ジグソーのつなぎ先・予備（fallback）をたどって読む
        let mut tpls: HashMap<String, Arc<Tpl>> = HashMap::new();
        let mut procs_cache: HashMap<String, Arc<Vec<Proc>>> = HashMap::new();
        while let Some(name) = todo.pop() {
            if j.pools.contains_key(&name) {
                continue;
            }
            let pv = &data["template_pool"][&name];
            if pv.is_null() {
                j.pools.insert(name.clone(), Pool { list: vec![], fallback: "minecraft:empty".into() });
                continue;
            }
            let fallback = pv["fallback"].as_str().unwrap_or("minecraft:empty").to_string();
            todo.push(fallback.clone());
            let mut list = vec![];
            for e in pv["elements"].as_array().into_iter().flatten() {
                let el = j.elem(data, reg, &e["element"], &mut tpls, &mut procs_cache, &mut names_of, &mut todo, None);
                for _ in 0..e["weight"].as_i64().unwrap_or(1) {
                    list.push(el.clone());
                }
            }
            j.pools.insert(name, Pool { list, fallback });
        }
        j
    }

    #[allow(clippy::too_many_arguments)]
    fn elem(
        &mut self,
        data: &Value,
        reg: &mut BlockReg,
        v: &Value,
        tpls: &mut HashMap<String, Arc<Tpl>>,
        procs_cache: &mut HashMap<String, Arc<Vec<Proc>>>,
        names_of: &mut dyn FnMut(&Value) -> Arc<HashSet<String>>,
        todo: &mut Vec<String>,
        proj: Option<bool>,
    ) -> Arc<Elem> {
        let ty = v["element_type"].as_str().unwrap_or("").trim_start_matches("minecraft:");
        let rigid = proj.unwrap_or(v["projection"].as_str() != Some("terrain_matching"));
        Arc::new(match ty {
            "single_pool_element" | "legacy_single_pool_element" => {
                let loc = v["location"].as_str().unwrap_or("");
                let tpl = match tpls.get(loc) {
                    Some(t) => t.clone(),
                    None => {
                        let t = Arc::new(self.load_tpl(reg, loc, todo));
                        tpls.insert(loc.to_string(), t.clone());
                        t
                    }
                };
                let procs = match &v["processors"] {
                    Value::String(s) => match procs_cache.get(s) {
                        Some(p) => p.clone(),
                        None => {
                            let p = Arc::new(self.procs(reg, &data["processor_list"][s]["processors"], names_of));
                            procs_cache.insert(s.clone(), p.clone());
                            p
                        }
                    },
                    o => Arc::new(self.procs(reg, &o["processors"], names_of)),
                };
                let waterlog = v["override_liquid_settings"].as_str().map(|s| s != "ignore_waterlogging");
                Elem::Single { tpl, procs, rigid, legacy: ty.starts_with("legacy"), waterlog }
            }
            "list_pool_element" => {
                let elems = v["elements"].as_array().into_iter().flatten().map(|e| self.elem(data, reg, e, tpls, procs_cache, names_of, todo, Some(rigid))).collect();
                Elem::List { elems, rigid }
            }
            "feature_pool_element" => Elem::Feature { name: v["feature"].as_str().unwrap_or("").into(), rigid },
            _ => Elem::Empty,
        })
    }

    fn load_tpl(&mut self, reg: &mut BlockReg, name: &str, todo: &mut Vec<String>) -> Tpl {
        let Some(t) = template::get(name) else {
            eprintln!("ジグソー: 型が無い {name}");
            return Tpl { size: [1, 1, 1], t: None, order: vec![], ids: vec![vec![]], jigs: vec![vec![]], ents: vec![], name: name.to_string() };
        };
        let key = |i: &u32| {
            let b = t.block(*i as usize);
            (b.pos[1], b.pos[0], b.pos[2])
        };
        let mut plain: Vec<u32> = (0..t.len() as u32).filter(|&i| t.block(i as usize).nbt.is_none()).collect();
        let mut with: Vec<u32> = (0..t.len() as u32).filter(|&i| t.block(i as usize).nbt.is_some()).collect();
        // StructureTemplate.buildInfoList: 丸ごとのブロック（isCollisionShapeFullBlock）→ ほか → NBT 付き。
        // それぞれ y・x・z の順（capped が並びの番号で選ぶので、この順が Java と同じでないと選ぶ位置がずれる）
        if let Some(pal0) = t.palettes.first() {
            let full: Vec<bool> = pal0.iter().map(|(n, p)| java_full_block(n, p)).collect();
            plain.sort_by_key(|i| {
                let b = t.block(*i as usize);
                (!full.get(b.state as usize).copied().unwrap_or(false), key(i))
            });
        } else {
            plain.sort_by_key(key);
        }
        with.sort_by_key(key);
        let mut all_ids = vec![];
        let mut jigs = vec![];
        for pal in &t.palettes {
            let ids: Vec<u32> = pal.iter().map(|(n, p)| self.st.get(reg, n, p)).collect();
            let mut js = vec![];
            for &i in &with {
                let b = t.block(i as usize);
                let Some(&st) = ids.get(b.state as usize) else { continue };
                if self.st.names[st as usize] != "minecraft:jigsaw" {
                    continue;
                }
                let n = b.nbt.unwrap();
                let orient = self.st.props[st as usize].iter().find(|(k, _)| k == "orientation").map(|(_, v)| v.clone()).unwrap_or("north_up".into());
                let (f, tp) = orient.split_once('_').unwrap_or(("north", "up"));
                let front = D6::parse(f);
                let joint = n["joint"].as_str().map(|s| s == "rollable").unwrap_or(matches!(front, D6::Up | D6::Down));
                let pool = n["pool"].as_str().unwrap_or("minecraft:empty").to_string();
                todo.push(pool.clone());
                if let Some(fs) = n["final_state"].as_str() {
                    self.st.parse(reg, fs);
                }
                js.push(Jig {
                    pos: b.pos,
                    front,
                    top: D6::parse(tp),
                    rollable: joint,
                    name: Some(n["name"].as_str().unwrap_or("minecraft:empty").to_string()),
                    pool,
                    target: n["target"].as_str().unwrap_or("minecraft:empty").to_string(),
                    place_prio: n["placement_priority"].as_i64().unwrap_or(0) as i32,
                    sel_prio: n["selection_priority"].as_i64().unwrap_or(0) as i32,
                });
            }
            all_ids.push(ids);
            jigs.push(js);
        }
        plain.extend(with);
        // 型のエンティティ。structures.json は NBT を持たないので、子ども（Age）・ニート（VillagerData）は型の名前から
        // （village/*/villagers/baby・nitwit、zombie/villagers/nitwit）。猫・羊の色は finalizeSpawn が選び直すので持たない
        let short = name.rsplit('/').next().unwrap_or("");
        let guards = if name.ends_with("pillager_outpost/watchtower") { &GUARDS[..] } else { &[] };
        let ents = t
            .entities
            .iter()
            .filter_map(|te| {
                let bid = bedrock_entity(&te.id)?;
                let villager = bid.ends_with("villager_v2");
                Some(TEnt { pos: te.block, exact: te.pos, yaw: te.yaw, id: bid, villager, baby: villager && short == "baby", nitwit: villager && short == "nitwit", guard: None })
            })
            .chain(guards.iter().map(|&(pos, captain)| TEnt { pos, exact: pos.map(f64::from), yaw: 0.0, id: "minecraft:pillager", villager: false, baby: false, nitwit: false, guard: Some(captain) }))
            .collect();
        Tpl { size: t.size, t: Some(t), order: plain, ids: all_ids, jigs, ents, name: name.to_string() }
    }

    fn test(&mut self, reg: &mut BlockReg, v: &Value, names_of: &mut dyn FnMut(&Value) -> Arc<HashSet<String>>) -> Test {
        match v["predicate_type"].as_str().unwrap_or("").trim_start_matches("minecraft:") {
            "block_match" => Test::Names(names_of(&v["block"])),
            "tag_match" => Test::Names(names_of(&Value::String(format!("#{}", v["tag"].as_str().unwrap_or(""))))),
            "blockstate_match" => Test::State(self.st.from_json(reg, &v["block_state"])),
            "random_block_match" => Test::RandomNames(names_of(&v["block"]), v["probability"].as_f64().unwrap_or(1.0) as f32),
            "random_blockstate_match" => Test::RandomState(self.st.from_json(reg, &v["block_state"]), v["probability"].as_f64().unwrap_or(1.0) as f32),
            "always_true" => Test::Always,
            o => {
                eprintln!("ジグソー: 判定 {o} はまだ");
                Test::Always
            }
        }
    }

    fn procs(&mut self, reg: &mut BlockReg, v: &Value, names_of: &mut dyn FnMut(&Value) -> Arc<HashSet<String>>) -> Vec<Proc> {
        let mut out = vec![];
        for e in v.as_array().into_iter().flatten() {
            match e["processor_type"].as_str().unwrap_or("").trim_start_matches("minecraft:") {
                "rule" => {
                    let rules = self.rules(reg, e, names_of);
                    out.push(Proc::Rule(rules));
                }
                "capped" => {
                    let d = &e["delegate"];
                    if d["processor_type"].as_str().unwrap_or("").trim_start_matches("minecraft:") != "rule" {
                        eprintln!("ジグソー: capped の中の加工 {:?} はまだ", d["processor_type"]);
                        continue;
                    }
                    let l = &e["limit"];
                    let limit = if let Some(n) = l.as_i64() {
                        (n as i32, n as i32)
                    } else if l["type"].as_str().is_some_and(|t| t.ends_with("constant")) {
                        let n = l["value"].as_i64().unwrap_or(0) as i32;
                        (n, n)
                    } else {
                        (l["min_inclusive"].as_i64().unwrap_or(0) as i32, l["max_inclusive"].as_i64().unwrap_or(0) as i32)
                    };
                    let rules = self.rules(reg, d, names_of);
                    out.push(Proc::Capped { limit, rules });
                }
                "block_rot" => out.push(Proc::Rot { integrity: e["integrity"].as_f64().unwrap_or(1.0) as f32, only: e.get("rottable_blocks").map(|b| names_of(b)) }),
                "protected_blocks" => out.push(Proc::Protect(names_of(&e["value"]))),
                "gravity" => out.push(Proc::Gravity { floor: e["heightmap"].as_str().map(|h| h.contains("OCEAN_FLOOR")).unwrap_or(false), offset: e["offset"].as_i64().unwrap_or(0) as i32 }),
                "block_ignore" => out.push(Proc::Ignore(e["blocks"].as_array().into_iter().flatten().filter_map(|b| b["Name"].as_str().map(String::from)).collect())),
                "nop" => {}
                o => eprintln!("ジグソー: 加工 {o} はまだ"),
            }
        }
        out
    }

    /// rule 加工の規則の並び
    fn rules(&mut self, reg: &mut BlockReg, e: &Value, names_of: &mut dyn FnMut(&Value) -> Arc<HashSet<String>>) -> Vec<Rule> {
                    let mut rules = vec![];
                    for r in e["rules"].as_array().into_iter().flatten() {
                        let input = self.test(reg, &r["input_predicate"], names_of);
                        let loc = self.test(reg, &r["location_predicate"], names_of);
                        let pp = &r["position_predicate"];
                        let pos = if pp["predicate_type"].as_str().map(|s| s.ends_with("axis_aligned_linear_pos")).unwrap_or(false) {
                            PosTest::Axis {
                                min_chance: pp["min_chance"].as_f64().unwrap_or(0.0) as f32,
                                max_chance: pp["max_chance"].as_f64().unwrap_or(0.0) as f32,
                                min_dist: pp["min_dist"].as_i64().unwrap_or(0) as i32,
                                max_dist: pp["max_dist"].as_i64().unwrap_or(0) as i32,
                                axis: match pp["axis"].as_str().unwrap_or("y") {
                                    "x" => 0,
                                    "z" => 2,
                                    _ => 1,
                                },
                            }
                        } else {
                            PosTest::Always
                        };
                        let out_st = self.st.from_json(reg, &r["output_state"]);
                        let bm = &r["block_entity_modifier"];
                        let bem = match bm["type"].as_str().unwrap_or("").trim_start_matches("minecraft:") {
                            "append_loot" => Bem::Loot(bm["loot_table"].as_str().unwrap_or("").into()),
                            "clear" => Bem::Clear,
                            "append_static" => Bem::Static(bm["data"].clone()),
                            _ => Bem::Pass,
                        };
                        rules.push(Rule { input, loc, pos, out: out_st, bem });
                    }
                    rules
    }

    fn pool(&self, name: &str) -> Option<&Pool> {
        self.pools.get(name)
    }

    /// StructureTemplatePool.getMaxSize
    fn max_size(&self, name: &str) -> i32 {
        if let Some(&v) = self.max_size.lock().unwrap().get(name) {
            return v;
        }
        let v = self.pool(name).map(|p| p.list.iter().filter(|e| !matches!(***e, Elem::Empty)).map(|e| e.bb([0, 0, 0], 0).y_span()).max().unwrap_or(0)).unwrap_or(0);
        self.max_size.lock().unwrap().insert(name.to_string(), v);
        v
    }
}

// ---- 組み立て（JigsawPlacement） ----

/// 部品の当てはまり先（JigsawJunction。Beardifier が使う）
#[derive(Clone, Debug)]
pub struct Junction {
    pub x: i32,
    pub ground_y: i32,
    pub z: i32,
    pub delta_y: i32,
    pub dest_rigid: bool,
}

/// PoolElementStructurePiece
pub struct JPiece {
    core: Core,
    elem: Arc<Elem>,
    pos: [i32; 3],
    rot: u8,
    ground_delta: i32,
    pub junctions: Vec<Junction>,
    jig: Arc<Jigsaw>,
    waterlog: bool,
}

/// 空き場所（外の箱 [min, max) − 使った箱）
struct Free {
    min: [i32; 3],
    max: [i32; 3],
    used: Vec<BB>,
}

impl Free {
    fn fits(&self, b: &BB) -> bool {
        b.x0 >= self.min[0] && b.y0 >= self.min[1] && b.z0 >= self.min[2] && b.x1 < self.max[0] && b.y1 < self.max[1] && b.z1 < self.max[2] && !self.used.iter().any(|u| u.intersects(b))
    }
}

/// SequencedPriorityIterator（優先度の高い順、同じなら入れた順）
#[derive(Default)]
struct Queue {
    q: BTreeMap<i32, VecDeque<(usize, usize, i32)>>,
}

impl Queue {
    fn add(&mut self, v: (usize, usize, i32), prio: i32) {
        self.q.entry(prio).or_default().push_back(v);
    }
    fn next(&mut self) -> Option<(usize, usize, i32)> {
        loop {
            let mut e = self.q.last_entry()?;
            if let Some(v) = e.get_mut().pop_front() {
                return Some(v);
            }
            e.remove();
        }
    }
}

struct Placer<'a> {
    jig: &'a Arc<Jigsaw>,
    dim: &'a Dimension,
    max_depth: i32,
    pieces: Vec<JPiece>,
    frees: Vec<Free>,
    queue: Queue,
    alias: &'a HashMap<String, String>,
    hack: bool,
    waterlog: bool,
}

impl Placer<'_> {
    fn lookup<'b>(&'b self, p: &'b str) -> &'b str {
        self.alias.get(p).map(|s| s.as_str()).unwrap_or(p)
    }

    /// tryPlacingChildren
    fn children(&mut self, src: usize, ctx_free: usize, depth: i32, r: &mut Legacy) {
        let (sel, spos, srot, sbb) = {
            let s = &self.pieces[src];
            (s.elem.clone(), s.pos, s.rot, s.core.bb)
        };
        let src_rigid = sel.rigid();
        let mut src_free: Option<usize> = None;
        let sbox_y = sbb.y0;
        'outer: for sj in sel.jigsaws(spos, srot, r) {
            let sdir = sj.front;
            let sjpos = sj.pos;
            let tpos = add(sjpos, sdir.step());
            let sj_local_y = sjpos[1] - sbox_y;
            let mut base_h = i32::MIN;
            let pool_name = self.lookup(&sj.pool).to_string();
            let Some(tpool) = self.jig.pool(&pool_name) else {
                continue;
            };
            if tpool.list.is_empty() && pool_name != "minecraft:empty" {
                continue;
            }
            let fb_name = tpool.fallback.clone();
            let Some(fpool) = self.jig.pool(&fb_name) else { continue };
            if fpool.list.is_empty() && fb_name != "minecraft:empty" {
                continue;
            }
            let inside = sbb.inside(tpos[0], tpos[1], tpos[2]);
            let child_free = if inside {
                *src_free.get_or_insert_with(|| {
                    self.frees.push(Free { min: [sbb.x0, sbb.y0, sbb.z0], max: [sbb.x1 + 1, sbb.y1 + 1, sbb.z1 + 1], used: vec![] });
                    self.frees.len() - 1
                })
            } else {
                ctx_free
            };
            let mut targets: Vec<Arc<Elem>> = vec![];
            if depth != self.max_depth {
                targets.extend(tpool.shuffled(r));
            }
            targets.extend(fpool.shuffled(r));
            let place_prio = sj.place_prio;
            for te in targets {
                if matches!(*te, Elem::Empty) {
                    break;
                }
                let mut rots = [0u8, 1, 2, 3];
                shuffle(&mut rots, r);
                for trot in rots {
                    let tjs = te.jigsaws([0, 0, 0], trot, r);
                    let hack_box = te.bb([0, 0, 0], trot);
                    let expand = if self.hack && hack_box.y_span() <= 16 {
                        tjs.iter()
                            .map(|tj| {
                                let q = add(tj.pos, tj.front.step());
                                if !hack_box.inside(q[0], q[1], q[2]) {
                                    return 0;
                                }
                                let cp = self.lookup(&tj.pool).to_string();
                                let a = self.jig.max_size(&cp);
                                let b = self.jig.pool(&cp).map(|p| self.jig.max_size(&p.fallback)).unwrap_or(0);
                                a.max(b)
                            })
                            .max()
                            .unwrap_or(0)
                    } else {
                        0
                    };
                    for tj in &tjs {
                        // canAttach
                        if !(sj.front == tj.front.opp() && (sj.rollable || sj.top == tj.top) && tj.name.as_ref().is_none_or(|n| *n == sj.target)) {
                            continue;
                        }
                        let tj_local = tj.pos;
                        let raw_pos = sub(tpos, tj_local);
                        let raw_bb = te.bb(raw_pos, trot);
                        let raw_y = raw_bb.y0;
                        let t_rigid = te.rigid();
                        let tj_local_y = tj_local[1];
                        let delta_y = sj_local_y - tj_local_y + sdir.step()[1];
                        let tbox_y = if src_rigid && t_rigid {
                            sbox_y + delta_y
                        } else {
                            if base_h == i32::MIN {
                                base_h = self.dim.base_height(sjpos[0], sjpos[2]);
                            }
                            base_h - tj_local_y
                        };
                        let yoff = tbox_y - raw_y;
                        let mut tbb = raw_bb;
                        tbb.mv(0, yoff, 0);
                        let tpos2 = add(raw_pos, [0, yoff, 0]);
                        if expand > 0 {
                            let ns = (expand + 1).max(tbb.y1 - tbb.y0);
                            tbb = tbb.encapsulate(&BB::new(tbb.x0, tbb.y0 + ns, tbb.z0, tbb.x0, tbb.y0 + ns, tbb.z0));
                        }
                        if !self.frees[child_free].fits(&tbb) {
                            continue;
                        }
                        self.frees[child_free].used.push(tbb);
                        let s_gd = self.pieces[src].ground_delta;
                        let t_gd = if t_rigid { s_gd - delta_y } else { 1 };
                        let jy = if src_rigid {
                            sbox_y + sj_local_y
                        } else if t_rigid {
                            tbox_y + tj_local_y
                        } else {
                            if base_h == i32::MIN {
                                base_h = self.dim.base_height(sjpos[0], sjpos[2]);
                            }
                            base_h + delta_y / 2
                        };
                        self.pieces[src].junctions.push(Junction { x: tpos[0], ground_y: jy - sj_local_y + s_gd, z: tpos[2], delta_y, dest_rigid: t_rigid });
                        let mut tp = JPiece { core: Core::new(tbb, None, 0), elem: te.clone(), pos: tpos2, rot: trot, ground_delta: t_gd, junctions: vec![], jig: self.jig.clone(), waterlog: self.waterlog };
                        tp.junctions.push(Junction { x: sjpos[0], ground_y: jy - tj_local_y + t_gd, z: sjpos[2], delta_y: -delta_y, dest_rigid: src_rigid });
                        self.pieces.push(tp);
                        if depth < self.max_depth {
                            let i = self.pieces.len() - 1;
                            self.queue.add((i, child_free, depth + 1), place_prio);
                        }
                        continue 'outer;
                    }
                }
            }
        }
    }
}

/// JigsawStructure.findGenerationPoint ＋ 部品（無ければ None）。返すのは (部品, 始まりの位置)
pub fn generate(jig: &Arc<Jigsaw>, key: &str, seed: i64, cx: i32, cz: i32, dim: &Dimension, valid: &dyn Fn([i32; 3]) -> bool) -> Option<Vec<Box<dyn Piece>>> {
    let def = jig.defs.get(key)?;
    let mut r = large_feature_rand(seed, cx, cz);
    let max_y = dim.min_y + dim.height - 1;
    let resolve_a = |a: &Anchor| match *a {
        Anchor::Abs(v) => v,
        Anchor::Bottom(v) => dim.min_y + v,
        Anchor::Top(v) => max_y - v,
    };
    let h = match &def.height {
        HeightP::Const(a) => resolve_a(a),
        HeightP::Uniform(a, b) => {
            let (lo, hi) = (resolve_a(a), resolve_a(b));
            if lo > hi { lo } else { r.next_int(hi - lo + 1) + lo }
        }
    };
    let start = [cx * 16, h, cz * 16];
    // PoolAliasLookup.create
    let mut alias = HashMap::new();
    if !def.aliases.is_empty() {
        let mut ar = Legacy::new(seed);
        let fork = ar.next_long();
        let mut pr = Legacy::new(pos_seed(start[0], start[1], start[2]) ^ fork);
        for a in &def.aliases {
            resolve(a, &mut pr, &mut alias);
        }
    }
    let lookup = |p: &str| alias.get(p).cloned().unwrap_or_else(|| p.to_string());
    let rot = r.next_int(4) as u8;
    let pool = jig.pool(&lookup(&def.start_pool))?;
    if pool.list.is_empty() {
        return None;
    }
    let center = pool.list[r.next_int(pool.list.len() as i32) as usize].clone();
    if matches!(*center, Elem::Empty) {
        return None;
    }
    let anchor = match &def.start_jigsaw {
        Some(n) => center.jigsaws(start, rot, &mut r).into_iter().find(|j| j.name.as_deref() == Some(n.as_str()))?.pos,
        None => start,
    };
    let local = sub(anchor, start);
    let adjusted = sub(start, local);
    let mut bb = center.bb(adjusted, rot);
    let gd = 1;
    let cxm = (bb.x1 + bb.x0) / 2;
    let czm = (bb.z1 + bb.z0) / 2;
    let bottom = match def.project {
        None => adjusted[1],
        Some(floor) => {
            // couldStructureExistInColumn
            let mut ok = false;
            for qy in (dim.min_y >> 2)..=(max_y >> 2) {
                if valid([cxm, qy << 2, czm]) {
                    ok = true;
                    break;
                }
            }
            if !ok {
                return None;
            }
            start[1] + if floor { dim.ocean_floor_height(cxm, czm) } else { dim.base_height(cxm, czm) }
        }
    };
    let dy = bottom - (bb.y0 + gd);
    bb.mv(0, dy, 0);
    let cpos = add(adjusted, [0, dy, 0]);
    if (def.pad.0 != 0 || def.pad.1 != 0) && (bb.y0 < dim.min_y + def.pad.0 || bb.y1 > max_y - def.pad.1) {
        return None;
    }
    let cy = bottom + local[1];
    if !valid([cxm, cy, czm]) {
        return None;
    }
    let waterlog = def.waterlog;
    let mut pl = Placer { jig, dim, max_depth: def.max_depth, pieces: vec![], frees: vec![], queue: Queue::default(), alias: &alias, hack: def.hack, waterlog };
    pl.pieces.push(JPiece { core: Core::new(bb, None, 0), elem: center, pos: cpos, rot, ground_delta: gd, junctions: vec![], jig: jig.clone(), waterlog });
    if def.max_depth > 0 {
        let min = [cxm - def.max_h, (cy - def.max_v).max(dim.min_y + def.pad.0), czm - def.max_h];
        let max = [cxm + def.max_h + 1, (cy + def.max_v + 1).min(max_y + 1 - def.pad.1), czm + def.max_h + 1];
        pl.frees.push(Free { min, max, used: vec![bb] });
        pl.children(0, 0, 0, &mut r);
        while let Some((p, f, d)) = pl.queue.next() {
            pl.children(p, f, d, &mut r);
        }
    }
    let mut pieces: Vec<Box<dyn Piece>> = vec![];
    if key == "minecraft:pillager_outpost" {
        // 塔だけ残し、まわりの建物は統合版の置き方で（outpost.rs）
        let tower = [pl.pieces[0].core.bb.x0, pl.pieces[0].core.bb.z0];
        for (i, p) in pl.pieces.into_iter().enumerate() {
            if i == 0 || p.label().contains("watchtower") {
                pieces.push(Box::new(p));
            }
        }
        let mut kinds: Vec<(String, Arc<Elem>)> = vec![];
        for e in jig.pool("minecraft:pillager_outpost/features").map_or(&[][..], |p| &p.list[..]) {
            if let Elem::Single { tpl, .. } = &**e {
                if !kinds.iter().any(|k| k.0 == tpl.name) {
                    kinds.push((tpl.name.clone(), e.clone()));
                }
            }
        }
        kinds.sort_by(|a, b| a.0.cmp(&b.0));
        let names: Vec<String> = kinds.iter().map(|k| k.0.clone()).collect();
        let plank = jig.st.by_key.get("minecraft:dark_oak_planks[]").map_or(0, |&i| jig.st.ids[i as usize][0]);
        let make = |k: usize, pos: [i32; 3], rot: u8| JPiece { core: Core::new(kinds[k].1.bb(pos, rot), None, 0), elem: kinds[k].1.clone(), pos, rot, ground_delta: 0, junctions: vec![], jig: jig.clone(), waterlog: false };
        let mut fr = large_feature_rand(seed ^ 0x6f75_7470, cx, cz);
        for f in super::outpost::features(&mut fr, tower, &names, plank, &make, &|x, z| (dim.base_height(x, z), dim.ocean_floor_height(x, z))) {
            pieces.push(Box::new(f));
        }
        return Some(pieces);
    }
    pieces.extend(pl.pieces.into_iter().map(|p| Box::new(p) as Box<dyn Piece>));
    Some(pieces)
}

// ---- 置く（SinglePoolElement.place → StructureTemplate.placeInWorld） ----

/// 加工の途中のブロック
struct Info {
    pos: [i32; 3],
    st: u32,
    nbt: Option<Value>,
}

/// Java の宝の表の名前 → 統合版の loot_tables の道
pub fn bds_loot(java: &str) -> String {
    let p = java.trim_start_matches("minecraft:");
    let cand = format!("loot_tables/{p}.json");
    if crate::game::loot::TABLES.iter().any(|(k, _)| *k == cand) {
        return cand;
    }
    // 統合版は最後の名前の _ を詰めたもの（shipwreck_supply → shipwrecksupply など）
    if let Some((dir, last)) = p.rsplit_once('/') {
        let c2 = format!("loot_tables/{dir}/{}.json", last.replace('_', ""));
        if crate::game::loot::TABLES.iter().any(|(k, _)| *k == c2) {
            return c2;
        }
    }
    cand
}

/// トライアルスポナーの設定の名前 → モブ（trial_chamber/melee/zombie → minecraft:zombie）
fn trial_mob(cfg: &str) -> &'static str {
    // 最後は normal・ominous なので、その前の名前
    let last = cfg.rsplit('/').find(|s| *s != "normal" && *s != "ominous").unwrap_or("");
    match last {
        "zombie" | "baby_zombie" => "minecraft:zombie",
        "husk" => "minecraft:husk",
        "spider" => "minecraft:spider",
        "cave_spider" => "minecraft:cave_spider",
        "slime" => "minecraft:slime",
        "silverfish" => "minecraft:silverfish",
        "skeleton" => "minecraft:skeleton",
        "stray" => "minecraft:stray",
        "poison_skeleton" => "minecraft:bogged",
        "breeze" => "minecraft:breeze",
        _ => "minecraft:zombie",
    }
}

/// 中身のあるブロック → 統合版のブロックエンティティ
fn be_of(name: &str, nbt: &Value, seed: Option<i64>) -> Option<Be> {
    use crate::proto::nbt::{Compound, Value as N};
    let n = name.trim_start_matches("minecraft:");
    let id = match n {
        "chest" | "trapped_chest" => "Chest",
        "barrel" => "Barrel",
        "dispenser" => "Dispenser",
        "dropper" => "Dropper",
        "hopper" => "Hopper",
        "decorated_pot" => "DecoratedPot",
        "trial_spawner" => "TrialSpawner",
        "vault" => "Vault",
        "suspicious_sand" | "suspicious_gravel" => "BrushableBlock",
        "sculk_shrieker" => "SculkShrieker",
        "sculk_sensor" => "SculkSensor",
        "calibrated_sculk_sensor" => "CalibratedSculkSensor",
        "sculk_catalyst" => "SculkCatalyst",
        "spawner" => "MobSpawner",
        "lectern" => "Lectern",
        "crafter" => "Crafter",
        "furnace" | "blast_furnace" | "smoker" => return None,
        n if n.ends_with("shulker_box") => "ShulkerBox",
        n if n.ends_with("_sign") || n == "sign" => return None,
        _ => return None,
    };
    let mut c = Compound::new();
    c.insert("id", N::String(id.into()));
    if let Some(l) = nbt["LootTable"].as_str() {
        c.insert("LootTable", N::String(bds_loot(l)));
        let s = seed.or(nbt["LootTableSeed"].as_i64()).unwrap_or(0);
        c.insert("LootTableSeed", N::Int(s as i32));
    }
    match id {
        "TrialSpawner" => {
            let cfg = nbt["normal_config"].as_str().unwrap_or("");
            c.insert("karo_config", N::String(cfg.into()));
            if let Some(o) = nbt["ominous_config"].as_str() {
                c.insert("karo_ominous_config", N::String(o.into()));
            }
            let mut sd = Compound::new();
            sd.insert("TypeId", N::String(trial_mob(cfg).into()));
            c.insert("spawn_data", N::Compound(sd));
        }
        "Vault" => {
            if let Some(l) = nbt["config"]["loot_table"].as_str() {
                c.insert("karo_loot", N::String(bds_loot(l)));
            }
        }
        "MobSpawner" => {
            if let Some(e) = nbt["SpawnData"]["entity"]["id"].as_str() {
                c.insert("EntityIdentifier", N::String(e.into()));
            }
        }
        _ => {}
    }
    Some(Be::Raw(c))
}

const CONTAINERS: &[&str] = &["chest", "trapped_chest", "barrel", "dispenser", "dropper", "hopper", "decorated_pot", "crafter"];

impl JPiece {
    fn place_single(&self, p: &mut Put, r: &mut Wg, e: &Elem, reference: [i32; 3]) {
        let Elem::Single { tpl, procs, rigid, legacy, waterlog } = e else {
            if let Elem::List { elems, .. } = e {
                for x in elems {
                    self.place_single(p, r, x, reference);
                }
            }
            return;
        };
        let j = &self.jig;
        let st = &j.st;
        let chunk = p.chunk;
        let pal = tpl.palette(self.pos);
        let wl = waterlog.unwrap_or(self.waterlog);
        // 加工の並び（SinglePoolElement.getSettings）
        let mut list: Vec<Proc> = vec![];
        if !legacy {
            list.push(Proc::Ignore(vec!["minecraft:structure_block".into()]));
        }
        list.push(Proc::JigsawReplace);
        list.extend(procs.iter().cloned());
        if !rigid {
            list.push(Proc::Gravity { floor: false, offset: -1 });
        }
        if *legacy {
            list.push(Proc::Ignore(vec!["minecraft:structure_block".into(), "minecraft:air".into()]));
        }
        let name = |s: u32| st.names[s as usize].as_str();
        // processBlockInfos（チャンクの中だけ）
        let mut out: Vec<Info> = vec![];
        // evaluatesEntirePieceState（capped）があれば、チャンクの外も加工する
        let whole = list.iter().any(|p| matches!(p, Proc::Capped { .. }));
        let Some(t) = tpl.t else { return };
        let ids = &tpl.ids[pal];
        'b: for &bi in &tpl.order {
            let b = t.block(bi as usize);
            let Some(&bst) = ids.get(b.state as usize) else { continue };
            let wp = add(template::rotate_pos(b.pos, self.rot), self.pos);
            if !whole && !chunk.inside(wp[0], wp[1], wp[2]) {
                continue;
            }
            let mut info = Info { pos: wp, st: bst, nbt: b.nbt.cloned() };
            for pr in &list {
                match pr {
                    Proc::Ignore(ns) => {
                        if ns.iter().any(|n| n == name(info.st)) {
                            continue 'b;
                        }
                    }
                    Proc::JigsawReplace => {
                        if name(info.st) == "minecraft:jigsaw" {
                            let Some(n) = info.nbt.as_ref() else { continue };
                            let fs = n["final_state"].as_str().unwrap_or("minecraft:air");
                            let (fname, fprops) = template::parse_state(fs);
                            let fname = if fname.contains(':') { fname } else { format!("minecraft:{fname}") };
                            if fname == "minecraft:structure_void" {
                                continue 'b;
                            }
                            let mut fp = fprops;
                            fp.sort();
                            let key = format!("{fname}{fp:?}");
                            match st.by_key.get(&key) {
                                Some(&s) => info.st = s,
                                None => continue 'b,
                            }
                            info.nbt = None;
                        }
                    }
                    Proc::Rule(rules) => {
                        apply_rules(rules, st, &*p.lv, reference, &mut info);
                    }
                    Proc::Capped { .. } => {}
                    Proc::Rot { integrity, only } => {
                        let rottable = only.as_ref().is_none_or(|s| s.contains(name(info.st)));
                        let mut rr = Legacy::new(pos_seed(info.pos[0], info.pos[1], info.pos[2]));
                        if rottable && rr.next_float() > *integrity {
                            continue 'b;
                        }
                    }
                    Proc::Protect(set) => {
                        let w = p.lv.get(info.pos[0], info.pos[1], info.pos[2]);
                        if set.contains(p.lv.reg().name(w)) {
                            continue 'b;
                        }
                    }
                    Proc::Gravity { floor, offset } => {
                        let h = if *floor { p.lv.ocean_floor(info.pos[0], info.pos[2]) } else { p.lv.surface(info.pos[0], info.pos[2]) };
                        info.pos[1] = h + offset + b.pos[1];
                    }
                }
            }
            out.push(info);
        }
        // finalizeProcessing（capped）: 型の位置の乱数（createThreadLocalInstance(seed).forkPositional().at(位置)）で
        // limit を選び、全部の番号を並べ替えて、前から rule を当て、変わったものを limit 個まで数える
        for pr in &list {
            let Proc::Capped { limit, rules } = pr else { continue };
            if limit.1 == 0 || out.is_empty() {
                continue;
            }
            let mut rr = crate::worldgen::rand::Positional::from_seed_legacy(j.seed).at(self.pos[0], self.pos[1], self.pos[2]);
            let n = if limit.0 >= limit.1 { limit.0 } else { rr.next_int(limit.1 - limit.0 + 1) + limit.0 };
            let max = n.min(out.len() as i32);
            if max < 1 {
                continue;
            }
            let mut idx: Vec<usize> = (0..out.len()).collect();
            shuffle(&mut idx, &mut rr);
            let mut done = 0;
            for i in idx {
                if done >= max {
                    break;
                }
                if apply_rules(rules, st, &*p.lv, reference, &mut out[i]) {
                    done += 1;
                }
            }
        }
        // placeInWorld
        for info in out {
            let [x, y, z] = info.pos;
            if !chunk.inside(x, y, z) {
                continue;
            }
            let before = p.lv.get(x, y, z);
            let wet = wl && {
                let bs = p.lv.reg().get(before);
                (bs.name == "minecraft:water" && bs.props.iter().any(|(k, v)| k == "level" && v == "0")) || bs.props.iter().any(|(k, v)| k == "waterlogged" && v == "true")
            };
            let s = info.st as usize;
            let id = if wet { st.wet[s][self.rot as usize] } else { st.ids[s][self.rot as usize] };
            p.lv.set(x, y, z, id);
            if let Some(n) = &info.nbt {
                let nm = name(info.st);
                let seed = if CONTAINERS.contains(&nm.trim_start_matches("minecraft:")) { Some(JRand::next_long(r)) } else { None };
                if let Some(be) = be_of(nm, n, seed) {
                    p.lv.add_be(info.pos, be);
                }
            }
        }
        // placeEntities（ブロックの位置がこのチャンクの中のものだけ。位置は型の中の位置 +0.5 を回して足す）
        for e in &tpl.ents {
            let bp = add(template::rotate_pos(e.pos, self.rot), self.pos);
            if !chunk.inside(bp[0], bp[1], bp[2]) {
                continue;
            }
            if let Some(captain) = e.guard {
                use crate::proto::nbt::{Compound, Value};
                let extra = captain.then(|| Compound::new().with("IsIllagerCaptain", Value::Byte(1)));
                p.lv.add_entity(Ent { id: e.id, pos: bp.map(|v| v as f32), yaw: 0.0, loot: None, extra });
                continue;
            }
            let f = e.exact;
            // StructureTemplate.transform(Vec3)（軸 0,0,0）: 位置の数は +1 が付く（ブロックの真ん中は真ん中へ）
            let rf = match self.rot & 3 {
                1 => [1.0 - f[2], f[1], f[0]],
                2 => [1.0 - f[0], f[1], 1.0 - f[2]],
                3 => [f[2], f[1], 1.0 - f[0]],
                _ => f,
            };
            let pos = [(rf[0] + self.pos[0] as f64) as f32, (rf[1] + self.pos[1] as f64) as f32, (rf[2] + self.pos[2] as f64) as f32];
            let extra = e.villager.then(|| {
                use crate::proto::nbt::{Compound, Value};
                let b = p.lv.biome(pos[0].floor() as i32, pos[1].floor() as i32, pos[2].floor() as i32);
                let mut c = Compound::new().with("MarkVariant", Value::Int(j.vtype.get(b as usize).copied().unwrap_or(0) as i32));
                // 職業: ニート 14・ほかは無職 0（統合版の villager_v2 の Variant）
                c.insert("Variant", Value::Int(if e.nitwit { 14 } else { 0 }));
                if e.baby {
                    c.insert("IsBaby", Value::Byte(1));
                    c.insert("Age", Value::Int(-24000));
                }
                c
            });
            // 向き: Entity.rotate（CLOCKWISE_90 は +90・180 は +180・COUNTERCLOCKWISE_90 は +270）。0〜360 にそろえる
            let yaw = (e.yaw + (self.rot & 3) as f32 * 90.0).rem_euclid(360.0);
            p.lv.add_entity(Ent { id: e.id, pos, yaw, loot: None, extra });
        }
    }
}

/// RuleProcessor.processBlock: 位置の乱数（Mth.getSeed）で規則を前から試し、当たった 1 つの出力にする。変わったら true
fn apply_rules(rules: &[Rule], st: &StTab, lv: &dyn Level, reference: [i32; 3], info: &mut Info) -> bool {
    let mut rr = Legacy::new(pos_seed(info.pos[0], info.pos[1], info.pos[2]));
    let world = lv.get(info.pos[0], info.pos[1], info.pos[2]);
    let wname = lv.reg().name(world).to_string();
    for rule in rules {
        let ok = test(&rule.input, st, Some(info.st), &wname, &mut rr) && test(&rule.loc, st, None, &wname, &mut rr) && pos_test(&rule.pos, reference, info.pos, &mut rr);
        if ok {
            let before = (info.st, info.nbt.clone());
            info.st = rule.out;
            info.nbt = match &rule.bem {
                Bem::Pass => info.nbt.take(),
                Bem::Clear => Some(Value::Object(Default::default())),
                Bem::Loot(l) => {
                    let mut o = info.nbt.take().unwrap_or(Value::Object(Default::default()));
                    o["LootTable"] = Value::String(l.clone());
                    o["LootTableSeed"] = Value::from(rr.next_long());
                    Some(o)
                }
                Bem::Static(d) => {
                    let mut o = info.nbt.take().unwrap_or(Value::Object(Default::default()));
                    if let (Some(o2), Some(d2)) = (o.as_object_mut(), d.as_object()) {
                        for (k, v) in d2 {
                            o2.insert(k.clone(), v.clone());
                        }
                    }
                    Some(o)
                }
            };
            return before != (info.st, info.nbt.clone());
        }
    }
    false
}

fn test(t: &Test, st: &StTab, state: Option<u32>, world: &str, r: &mut Legacy) -> bool {
    // 入力の判定は型の状態、場所の判定は今ある世界のブロック
    let nm = match state {
        Some(s) => st.names[s as usize].as_str(),
        None => world,
    };
    match t {
        Test::Always => true,
        Test::Names(s) => s.contains(nm),
        Test::State(x) => state == Some(*x),
        Test::RandomNames(s, pr) => s.contains(nm) && r.next_float() < *pr,
        Test::RandomState(x, pr) => state == Some(*x) && r.next_float() < *pr,
    }
}

/// AxisAlignedLinearPosTest
fn pos_test(t: &PosTest, reference: [i32; 3], world: [i32; 3], r: &mut Legacy) -> bool {
    match *t {
        PosTest::Always => true,
        PosTest::Axis { min_chance, max_chance, min_dist, max_dist, axis } => {
            let d = (world[axis] - reference[axis]).abs();
            let f = r.next_float();
            let t = ((d - min_dist) as f32 / (max_dist - min_dist) as f32).clamp(0.0, 1.0);
            f <= min_chance + (max_chance - min_chance) * t
        }
    }
}

impl Piece for JPiece {
    fn core(&self) -> &Core {
        &self.core
    }
    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }
    fn place(&self, p: &mut Put, r: &mut Wg, reference: [i32; 3]) {
        let e = self.elem.clone();
        match &*e {
            // FeaturePoolElement.place（部品の位置に、構造物の乱数で）
            Elem::Feature { name, .. } => {
                p.lv.place_feature(name, self.pos, r);
            }
            Elem::Empty => {}
            _ => self.place_single(p, r, &e, reference),
        }
    }
    fn rigid_ground_delta(&self) -> Option<i32> {
        if self.elem.rigid() { Some(self.ground_delta) } else { None }
    }
    fn label(&self) -> String {
        match &*self.elem {
            Elem::Single { tpl, .. } => tpl.name.clone(),
            Elem::List { elems, .. } => elems.iter().filter_map(|e| if let Elem::Single { tpl, .. } = &**e { Some(tpl.name.clone()) } else { None }).collect::<Vec<_>>().join("+"),
            Elem::Feature { name, .. } => format!("feature:{name}"),
            Elem::Empty => "empty".into(),
        }
    }

    fn junctions(&self) -> Vec<[i32; 3]> {
        self.junctions.iter().map(|j| [j.x, j.ground_y, j.z]).collect()
    }
}

/// BlockState.isCollisionShapeFullBlock（と hasDynamicShape でないこと）の近似。名前と状態で見る（型のブロックの並びに使う）
fn java_full_block(name: &str, props: &[(String, String)]) -> bool {
    let n = name.trim_start_matches("minecraft:");
    let prop = |k: &str| props.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str());
    if n.ends_with("_slab") {
        return prop("type") == Some("double");
    }
    if n == "snow" {
        return prop("layers") == Some("8");
    }
    // 名前そのもので丸ごとでないもの
    const EXACT: &[&str] = &[
        "air", "cave_air", "void_air", "structure_void", "water", "lava", "bubble_column", "cobweb", "chain", "ladder", "lever", "pointed_dripstone", "chest", "trapped_chest",
        "ender_chest", "lantern", "soul_lantern", "candle", "amethyst_cluster", "end_rod", "lightning_rod", "scaffolding", "cake", "anvil", "chipped_anvil", "damaged_anvil",
        "bell", "campfire", "soul_campfire", "sea_pickle", "turtle_egg", "frogspawn", "farmland", "dirt_path", "soul_sand", "mud", "honey_block", "cactus", "composter",
        "hopper", "cauldron", "water_cauldron", "lava_cauldron", "powder_snow_cauldron", "end_portal_frame", "enchanting_table", "stonecutter", "daylight_detector", "lectern",
        "grindstone", "brewing_stand", "conduit", "dragon_egg", "decorated_pot", "sniffer_egg", "big_dripleaf", "big_dripleaf_stem", "small_dripleaf", "hanging_roots",
        "spore_blossom", "short_grass", "tall_grass", "fern", "large_fern", "dead_bush", "bush", "seagrass", "tall_seagrass", "kelp", "kelp_plant", "nether_sprouts",
        "nether_wart", "wheat", "carrots", "potatoes", "beetroots", "sugar_cane", "bamboo", "bamboo_sapling", "sweet_berry_bush", "mangrove_propagule", "azalea",
        "flowering_azalea", "pink_petals", "leaf_litter", "wildflowers", "sculk_vein", "glow_lichen", "torchflower", "torchflower_crop", "pitcher_plant", "pitcher_crop",
        "weeping_vines", "weeping_vines_plant", "twisting_vines", "twisting_vines_plant", "cave_vines", "cave_vines_plant", "vine", "moss_carpet", "pale_moss_carpet",
        "pale_hanging_moss", "piston_head", "moving_piston", "repeater", "comparator", "redstone_wire", "tripwire", "tripwire_hook", "creaking_heart", "dried_ghast",
        "firefly_bush", "open_eyeblossom", "closed_eyeblossom", "cactus_flower", "fire", "soul_fire", "nether_portal", "end_portal", "end_gateway", "light", "heavy_core",
        "flower_pot", "brown_mushroom", "red_mushroom", "crimson_fungus", "warped_fungus", "crimson_roots", "warped_roots", "lily_pad", "short_dry_grass", "tall_dry_grass",
        "sunflower", "lilac", "rose_bush", "peony", "dandelion", "poppy", "blue_orchid", "allium", "azure_bluet", "oxeye_daisy", "cornflower", "lily_of_the_valley",
        "wither_rose", "melon_stem", "pumpkin_stem", "attached_melon_stem", "attached_pumpkin_stem", "cocoa", "redstone_torch", "redstone_wall_torch", "torch", "wall_torch",
        "soul_torch", "soul_wall_torch", "copper_torch", "copper_wall_torch", "beacon", "bed", "iron_bars", "glass_pane",
    ];
    // 名前の終わりで丸ごとでないもの
    const SUFFIX: &[&str] = &[
        "_stairs", "_fence", "_fence_gate", "_wall", "_rail", "rail", "_pane", "_bars", "_chain", "_door", "_trapdoor", "_carpet", "_sign", "_hanging_sign", "_wall_sign",
        "_button", "_pressure_plate", "_candle", "_candle_cake", "_bud", "_head", "_wall_head", "_skull", "_wall_skull", "_bed", "_banner", "_wall_banner", "_sapling",
        "_tulip", "_coral", "_coral_fan", "_coral_wall_fan", "_shulker_box", "shulker_box", "_lantern", "_bulb_off", "_lightning_rod", "potted_", "_flower_pot",
    ];
    if EXACT.contains(&n) {
        return false;
    }
    if n.starts_with("potted_") {
        return false;
    }
    // 銅の電球・海のランタンなどは丸ごと（_lantern の例外）
    if n == "sea_lantern" || n.ends_with("copper_bulb") {
        return true;
    }
    !SUFFIX.iter().any(|k| n.ends_with(k))
}
