//! 地物（鉱石・木・草花・海草・雪と氷）。Java の placed_feature / configured_feature を読んで置く。
//!
//! - チャンクの仕上げでは、となり 8 チャンクの地物も 1 段目の上に置き直し、真ん中のチャンクに入る所だけ使う
//!   （はみ出す木や鉱石が、どちらのチャンクにも同じに置かれる。地形の 1 段目だけを見るので、作る順に関係しない）。
//! - 位置の決め方（count・in_square・height_range・heightmap・biome・rarity など）と、鉱石・木の形は Java の手順に沿う。
//!   乱数の流れは Java と同じではない（統合版の地物はそもそも Java と違う）。数と高さの分布を合わせるのが目当て。
//! - 無い種類（晶洞・化石・鍾乳石・苔・湖・泉など）は置かない。

use super::blocks::{BlockReg, AIR, WATER};
use super::end::Simplex;
use super::rand::{Legacy, Wg};
use super::terrain::{Dimension, Proto};
use super::{Generated, Overworld};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::f32::consts::PI;
use std::sync::Arc;

#[path = "sculk.rs"]
mod sculk;
#[path = "feature_more.rs"]
mod more;
#[path = "feature_tree.rs"]
mod tree2;
#[path = "feature_live.rs"]
mod live;
pub use live::Live;

// ---- 数の決め方 ----

#[derive(Clone, Debug)]
enum IntP {
    C(i32),
    Uniform(i32, i32),
    Biased(i32, i32),
    Clamped(Box<IntP>, i32, i32),
    Weighted(Vec<(IntP, i32)>, i32),
    Normal { mean: f32, dev: f32, min: i32, max: i32 },
    Trapezoid { min: i32, max: i32, plateau: i32 },
}

fn between(r: &mut Wg, a: i32, b: i32) -> i32 {
    if b <= a { a } else { r.next_int_bound(b - a + 1) + a }
}

impl IntP {
    fn parse(v: &Value) -> IntP {
        if let Some(n) = v.as_i64() {
            return IntP::C(n as i32);
        }
        let i = |k: &str| v[k].as_i64().unwrap_or(0) as i32;
        match v["type"].as_str().unwrap_or("").trim_start_matches("minecraft:") {
            "constant" => IntP::C(i("value")),
            "uniform" => IntP::Uniform(i("min_inclusive"), i("max_inclusive")),
            "biased_to_bottom" => IntP::Biased(i("min_inclusive"), i("max_inclusive")),
            "clamped" => IntP::Clamped(Box::new(IntP::parse(&v["source"])), i("min_inclusive"), i("max_inclusive")),
            "weighted_list" => {
                let list: Vec<(IntP, i32)> = v["distribution"].as_array().map(|a| a.iter().map(|e| (IntP::parse(&e["data"]), e["weight"].as_i64().unwrap_or(1) as i32)).collect()).unwrap_or_default();
                let total = list.iter().map(|e| e.1).sum();
                IntP::Weighted(list, total)
            }
            "clamped_normal" => IntP::Normal { mean: v["mean"].as_f64().unwrap_or(0.0) as f32, dev: v["deviation"].as_f64().unwrap_or(1.0) as f32, min: i("min_inclusive"), max: i("max_inclusive") },
            "trapezoid" => IntP::Trapezoid { min: i("min"), max: i("max"), plateau: i("plateau") },
            _ => IntP::C(0),
        }
    }
    fn sample(&self, r: &mut Wg) -> i32 {
        match self {
            IntP::C(c) => *c,
            IntP::Uniform(a, b) => between(r, *a, *b),
            IntP::Biased(a, b) => {
                let k = r.next_int_bound(b - a + 1) + 1;
                a + r.next_int_bound(k)
            }
            IntP::Clamped(s, a, b) => s.sample(r).clamp(*a, *b),
            IntP::Weighted(list, total) => {
                if *total <= 0 {
                    return 0;
                }
                let mut k = r.next_int_bound(*total);
                for (p, w) in list {
                    k -= w;
                    if k < 0 {
                        return p.sample(r);
                    }
                }
                0
            }
            IntP::Normal { mean, dev, min, max } => {
                // ボックス・ミュラー
                let u1 = r.next_double().max(1e-12);
                let u2 = r.next_double();
                let g = (-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos();
                ((*mean as f64 + g * *dev as f64) as f32).clamp(*min as f32, *max as f32) as i32
            }
            IntP::Trapezoid { min, max, plateau } => {
                let i = max - min;
                let j = (i - plateau) / 2;
                let k = i - j;
                min + between(r, 0, k) + between(r, 0, j)
            }
        }
    }
}

fn anchor(v: &Value, min_y: i32, height: i32) -> i32 {
    if let Some(n) = v.get("absolute") {
        n.as_i64().unwrap_or(0) as i32
    } else if let Some(n) = v.get("above_bottom") {
        min_y + n.as_i64().unwrap_or(0) as i32
    } else if let Some(n) = v.get("below_top") {
        min_y + height - 1 - n.as_i64().unwrap_or(0) as i32
    } else {
        0
    }
}

#[derive(Clone, Debug)]
enum HeightP {
    C(i32),
    Uniform(i32, i32),
    Trapezoid(i32, i32, i32),
    Biased(i32, i32, i32),
    VeryBiased(i32, i32, i32),
}

impl HeightP {
    fn parse(v: &Value, min_y: i32, h: i32) -> HeightP {
        let a = |k: &str| anchor(&v[k], min_y, h);
        let inner = v["inner"].as_i64().unwrap_or(1) as i32;
        match v["type"].as_str().unwrap_or("").trim_start_matches("minecraft:") {
            "uniform" => HeightP::Uniform(a("min_inclusive"), a("max_inclusive")),
            "trapezoid" => HeightP::Trapezoid(a("min_inclusive"), a("max_inclusive"), v["plateau"].as_i64().unwrap_or(0) as i32),
            "biased_to_bottom" => HeightP::Biased(a("min_inclusive"), a("max_inclusive"), inner),
            "very_biased_to_bottom" => HeightP::VeryBiased(a("min_inclusive"), a("max_inclusive"), inner),
            "constant" => HeightP::C(anchor(&v["value"], min_y, h)),
            _ => HeightP::C(anchor(v, min_y, h)),
        }
    }
    fn sample(&self, r: &mut Wg) -> Option<i32> {
        Some(match *self {
            HeightP::C(c) => c,
            HeightP::Uniform(a, b) => {
                if a > b {
                    return None;
                }
                between(r, a, b)
            }
            HeightP::Trapezoid(i, j, p) => {
                if i > j {
                    return None;
                }
                let k = j - i;
                if p >= k {
                    between(r, i, j)
                } else {
                    let l = (k - p) / 2;
                    let m = k - l;
                    i + between(r, 0, m) + between(r, 0, l)
                }
            }
            HeightP::Biased(i, j, inner) => {
                if j - i - inner + 1 <= 0 {
                    return None;
                }
                let k = r.next_int_bound(j - i - inner + 1);
                r.next_int_bound(k + inner) + i
            }
            HeightP::VeryBiased(i, j, inner) => {
                if j - i - inner + 1 <= 0 {
                    return None;
                }
                let k = between(r, i + inner, j);
                let l = between(r, i, k - 1);
                between(r, i, l - 1 + inner)
            }
        })
    }
}

// ---- ブロックの性質 ----

/// 番号ごとの性質（表は Features::new の終わりに固まる）
struct Cls {
    air: Vec<bool>,
    water: Vec<bool>,
    lava: Vec<bool>,
    motion: Vec<bool>,
    leaves: Vec<bool>,
    logs: Vec<bool>,
    tree_ok: Vec<bool>,
    replaceable: Vec<bool>,
    dirt: Vec<bool>,
    sand: Vec<bool>,
    survive: Vec<Survive>,
    upper: Vec<Option<u16>>,
    snowy: Vec<Option<u16>>,
    bedrock: Vec<bool>,
    kelp: Vec<bool>,
    /// 水の流体を持つ（海草・背の高い海草・昆布・waterlogged=true）。Java の getFluidState が水源
    wet: Vec<bool>,
    ice: Vec<bool>,
    nether_soil: Vec<bool>,
    /// 上の面で支えられる（isFaceSturdy の近似）
    sturdy: Vec<bool>,
    /// 落ちるブロック
    falling: Vec<bool>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Survive {
    Any,
    Plant,
    DeadBush,
    Cactus,
    SugarCane,
    Mushroom,
    LilyPad,
    Water,
    Snow,
    OnSolid,
    /// 深紅・歪んだ根・キノコ・ネザースプラウト（NYLIUM・菌糸・ソウルソイル・土の上）
    Nether,
}

// ---- 判定 ----

#[derive(Clone, Debug)]
enum Pred {
    True,
    Not(Box<Pred>),
    All(Vec<Pred>),
    Any(Vec<Pred>),
    Set([i32; 3], usize),
    Fluid([i32; 3], bool, bool),
    Survive([i32; 3], u16),
    Solid([i32; 3]),
    Replaceable([i32; 3]),
    InBounds([i32; 3]),
    /// 26.x の height_range（y の範囲）
    YRange(i32, i32),
    /// volume_match（箱の中すべてで当てはまる）
    Volume([i32; 3], [i32; 3], Box<Pred>),    /// 26.4 の below_heightmap（y が高さ地図より下）
    BelowHm(Hm),
}

#[derive(Clone, Debug)]
enum RuleT {
    Always,
    Set(usize),
    State(u16),
    RandomSet(usize, f32),
    /// 26.3: any_of・all_of・not・height_match（鉱石の tuff の高さの条件）
    Any(Vec<RuleT>),
    All(Vec<RuleT>),
    Not(Box<RuleT>),
    Height(i32, i32),
}

// ---- 置くブロック ----

#[derive(Clone, Debug)]
enum StateP {
    S(u16),
    Weighted(Vec<(u16, i32)>, i32),
    #[allow(dead_code)]
    Pick(Vec<u16>),
    Threshold { def: u16, low: Vec<u16>, high: Vec<u16>, chance: f32, threshold: f64, scale: f64 },
    Noise(Vec<u16>, f64),
    Rotated([u16; 3]),
    Rules(Vec<(Pred, StateP)>, Box<StateP>),
    /// randomized_int（[値ごとの状態, 重み]・重みの和（0 なら引かない）・値の引き方）
    RandInt(Vec<(Vec<u16>, i32)>, i32, IntP),
}

// ---- 地物 ----

#[derive(Clone, Debug)]
enum Hm {
    WorldSurface,
    OceanFloor,
    /// *_WG: 地形ができたときの高さ（地物が置いたブロックを数えない。Java 26.3 は地物の間チャンクの状態が TERRAIN で、
    /// ProtoChunk.setBlockState は TERRAIN の heightmapsAfter＝FINAL の 4 つしか更新しない）
    WorldSurfaceWg,
    OceanFloorWg,
    Motion,
    MotionNoLeaves,
}

#[derive(Clone, Debug)]
enum Mod {
    Count(IntP),
    InSquare,
    Height(HeightP),
    Heightmap(Hm),
    Biome,
    Rarity(f32),
    WaterDepth(i32),
    Pred(Pred),
    Scan { up: bool, steps: i32, target: Pred, allowed: Pred },
    Offset(IntP, IntP, IntP),
    EveryLayer(IntP),
    NoiseThreshold { level: f64, below: i32, above: i32 },
    NoiseBased { ratio: f64, factor: f64, offset: f64 },
    SurfaceRel { hm: Hm, min: i32, max: i32 },
    /// fixed_placement: 決まった位置（このチャンクの中のものだけ）
    Fixed(Vec<(i32, i32, i32)>),
    /// 26.x の cuboid（箱の面・中の位置）
    Cuboid { xz: IntP, y: IntP, edges: bool, interior: bool },
    /// 26.x の randomly_selected（1 つを選んで使う）
    OneOf(Vec<Mod>),
    Never,
}

struct Placed {
    conf: usize,
    mods: Vec<Mod>,
}

#[derive(Clone, Copy, Debug)]
enum TrunkK {
    Straight,
    Forking,
    Fancy,
    Giant,
    DarkOak,
    MegaJungle,
    /// 26.3 の幹（feature_tree.rs。値は Tree の tx）
    More,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum FolK {
    Blob,
    Fancy,
    Spruce,
    Pine,
    MegaPine,
    Acacia,
    DarkOak,
    Jungle,
    RandomSpread,
    Bush,
    /// 桜・ポプラ（feature_tree.rs。値は Tree の fx）
    Cherry,
    Poplar,
}

struct Multiface {
    /// 面の組（下 上 北 南 西 東 のビット）＋ 水浸し（64）→ 状態
    states: Vec<u16>,
    name: String,
    dirs: Vec<usize>,
    on: usize,
    range: i32,
    spread: f32,
    /// スカルクの脈（SculkVeinSpreaderConfig）
    sculk: bool,
}

struct Tree {
    /// 26.3 の ignore_vines。false（大きいジャングル・トウヒ・ツツジ・沼のオークなど）はつるがあると空きの高さがそこまで
    ignore_vines: bool,
    trunk: StateP,
    foliage: StateP,
    dirt: StateP,
    force_dirt: bool,
    tk: TrunkK,
    base: i32,
    ra: i32,
    rb: i32,
    fk: FolK,
    radius: IntP,
    offset: IntP,
    fheight: IntP,
    extra: IntP,
    attempts: i32,
    size: (i32, i32, i32, i32, i32, bool, Option<i32>),
    decos: Vec<Deco>,
    /// 26.3 の幹の値
    tx: Option<Box<tree2::TrunkX>>,
    /// 葉の値（桜: 下の段の穴・角の穴・垂れる葉・その下、ポプラ: 横の穴）
    fx: [f32; 5],
    /// 根（マングローブ）
    root: Option<Box<tree2::RootP>>,
    /// 幹の下を土にしないブロック（cannot_replace_below_tree_trunk）
    keep_below: usize,
}

/// 木の飾り（TreeDecorator）
enum Deco {
    TrunkVine,
    LeaveVine(f32),
    Cocoa(f32),
    Beehive(f32),
    AlterGround(StateP),
    AttachedToLeaves { prob: f32, ex_xz: i32, ex_y: i32, req: i32, dirs: Vec<(i32, i32, i32)>, block: StateP },
    PlaceOnGround { tries: i32, radius: i32, height: i32, block: StateP },
    /// PaleMossDecorator（地面の苔の地物・垂れ苔 [先でない, 先]）
    PaleMoss { leaves: f32, trunk: f32, ground: f32, patch: usize, hang: [u16; 2] },
    /// CreakingHeartDecorator（眠っている自然のきしむ心臓）
    CreakingHeart(f32, u16),
    /// ShelfMushroomDecorator（[年齢][北 東 南 西] の棚キノコ・置き換えられるブロックの集合）
    ShelfMushroom(f32, [[u16; 4]; 2], usize),
}

/// 小数の値（FloatProvider）
#[derive(Clone, Debug)]
enum FloatP {
    C(f32),
    Uniform(f32, f32),
    Normal { mean: f32, dev: f32, min: f32, max: f32 },
}

fn gaussian(r: &mut Wg) -> f64 {
    r.next_gaussian()
}

impl FloatP {
    fn parse(v: &Value) -> FloatP {
        if let Some(n) = v.as_f64() {
            return FloatP::C(n as f32);
        }
        let f = |k: &str| v[k].as_f64().unwrap_or(0.0) as f32;
        match v["type"].as_str().unwrap_or("").trim_start_matches("minecraft:") {
            "uniform" => FloatP::Uniform(f("min_inclusive"), f("max_exclusive")),
            "clamped_normal" => FloatP::Normal { mean: f("mean"), dev: f("deviation"), min: f("min"), max: f("max") },
            _ => FloatP::C(f("value")),
        }
    }
    fn sample(&self, r: &mut Wg) -> f32 {
        match *self {
            FloatP::C(c) => c,
            FloatP::Uniform(a, b) => r.next_float() * (b - a) + a,
            FloatP::Normal { mean, dev, min, max } => (mean + gaussian(r) as f32 * dev).clamp(min, max),
        }
    }
}

/// Mth.sin / Mth.cos（表引き）
fn mth_sin(a: f64) -> f32 {
    let i = ((a * 10430.378350470453) as i64 & 65535) as f64;
    (i / 10430.378350470453).sin() as f32
}
fn mth_cos(a: f64) -> f32 {
    let i = ((a * 10430.378350470453 + 16384.0) as i64 & 65535) as f64;
    (i / 10430.378350470453).sin() as f32
}

/// 鍾乳石のブロック（DripstoneUtils）
struct Drip {
    block: u16,
    /// [上向き 0 / 下向き 1][tip_merge tip frustum middle base]
    pointed: [[u16; 5]; 2],
    /// dripstone_replaceable_blocks
    rep: usize,
    /// base_stone_overworld
    stone: usize,
    /// 根元を attached=true にしたもの（26.4 の base_block_transformer: set_attached。つらら）
    att: Option<[[u16; 5]; 2]>,
}

struct DripCluster {
    d: Drip,
    range: i32,
    height: IntP,
    radius: IntP,
    max_diff: i32,
    dev: i32,
    thick: IntP,
    density: FloatP,
    wetness: FloatP,
    chance_max: f32,
    edge_max: i32,
    center_max: i32,
    /// 26.4 の placement_options: 0 = 床と天井・1 = 床だけ・2 = 天井だけ
    mode: u8,
    /// allow_water_placement（false なら空気の所だけ）
    water: bool,
}

struct LargeDrip {
    d: Drip,
    range: i32,
    rmin: i32,
    rmax: i32,
    scale: FloatP,
    ratio: f32,
    blunt_down: FloatP,
    blunt_up: FloatP,
    wind: FloatP,
    wind_r: i32,
    wind_b: f32,
}

/// 置かない（26.x の rule_based で当てはまる規則が無いとき）
const NONE: u16 = u16::MAX;

/// stepped_column_cluster（玄武岩の柱の群れ）
struct Stepped {
    block: StateP,
    cont: Pred,
    can: Pred,
    cannot_on: usize,
    reach: IntP,
    count: IntP,
    col_reach: IntP,
    height: IntP,
}

/// huge_fungus（巨大キノコ）
struct Fungus {
    stem: u16,
    hat: u16,
    decor: u16,
    base: u16,
    planted: bool,
    repl: Pred,
    /// 枝垂れツタ（先 age 23〜25・茎）
    vine: [u16; 3],
    vine_plant: u16,
    wart: u16,
}

/// BlockPos.withinBoxByManhattanDistance（近い順）。距離 lim まで
fn manhattan_box(rx: i32, ry: i32, rz: i32, lim: i32) -> Vec<(i32, i32, i32)> {
    let mut v = vec![];
    for d in 0..=(rx + ry + rz).min(lim) {
        for dx in -rx..=rx {
            for dy in -ry..=ry {
                let rest = d - dx.abs() - dy.abs();
                if rest < 0 || rest > rz {
                    continue;
                }
                v.push((dx, dy, rest));
                if rest != 0 {
                    v.push((dx, dy, -rest));
                }
            }
        }
    }
    v
}

/// EndSpikeFeature の柱 10 本 (中心 x, z, 半径, 高さ, 檻)。Java: RandomSource(種).nextLong() & 65535 を種に 0〜9 を混ぜる
pub fn end_spikes(seed: i64) -> Vec<(i32, i32, i32, i32, bool)> {
    let key = Legacy::new(seed).next_long() & 65535;
    let mut sizes: Vec<i32> = (0..10).collect();
    let mut r = Legacy::new(key);
    for i in (2..=sizes.len()).rev() {
        let j = r.next_int(i as i32) as usize;
        sizes.swap(i - 1, j);
    }
    (0..10)
        .map(|i| {
            let a = 2.0 * (-std::f64::consts::PI + std::f64::consts::PI / 10.0 * i as f64);
            let x = (42.0 * a.cos()).floor() as i32;
            let z = (42.0 * a.sin()).floor() as i32;
            let size = sizes[i as usize];
            (x, z, 2 + size / 3, 76 + size * 3, size == 1 || size == 2)
        })
        .collect()
}

/// 型のブロック（回転 0〜3 ごとの番号）
struct TplB {
    pos: [i32; 3],
    ids: [u16; 4],
}

struct Tpl {
    size: [i32; 3],
    blocks: Vec<TplB>,
}

/// 型を置くときの加工（StructureProcessor のうち地物で使うもの）
enum Proc {
    /// block_rot: 残る割合（rottable_blocks があればその中だけ）
    Rot { integrity: f32, only: Option<usize> },
    /// protected_blocks: 今そこにあるブロックがこの集まりなら置かない
    Protect(usize),
    /// rule: (入力の集まり, 出力)
    Rule(Vec<(usize, u16)>),
}

struct Fossil {
    bases: Vec<Tpl>,
    overlays: Vec<Tpl>,
    base_proc: Vec<Proc>,
    over_proc: Vec<Proc>,
    max_empty: i32,
}

/// 晶洞（GeodeFeature）
struct Geode {
    filling: StateP,
    inner: StateP,
    alt_inner: StateP,
    middle: StateP,
    outer: StateP,
    /// 中に生える結晶（向き 下 上 北 南 西 東 ごと）
    crystals: Vec<[u16; 6]>,
    cannot_replace: usize,
    invalid: usize,
    layers: [f64; 4],
    crack_chance: f32,
    base_crack: f64,
    crack_offset: i32,
    points: IntP,
    point_offset: IntP,
    outer_wall: IntP,
    outer_wall_max: i32,
    min_off: i32,
    max_off: i32,
    noise_mult: f64,
    invalid_threshold: i32,
    alt_chance: f32,
    require_alt: bool,
    potential_chance: f32,
}

/// vegetation_patch / waterlogged_vegetation_patch
struct VegPatch {
    replaceable: usize,
    ground: StateP,
    veg: usize,
    ceiling: bool,
    depth: IntP,
    extra_bottom: f32,
    vrange: i32,
    veg_chance: f32,
    xz: IntP,
    edge: f32,
    water: bool,
}

enum Conf {
    /// BlockPileFeature（干し草・スイカ・カボチャ・雪・氷の山）。2 つ目は土の道
    BlockPile(StateP, u16),
    /// 順に置き、1 つでも置けなければやめる（26.x の sequence）
    Sequence(Vec<usize>),
    /// スカルクの広がり（sculk.rs）
    Sculk(sculk::Cfg),
    Ore { size: i32, discard: f32, targets: Vec<(RuleT, u16)>, scattered: bool },
    RandomSel(Vec<(f32, usize)>, usize),
    SimpleRandom(Vec<usize>),
    RandomBool(usize, usize),
    Patch { tries: i32, xz: i32, y: i32, feature: usize },
    SimpleBlock(StateP),
    Column { layers: Vec<(IntP, StateP)>, up: bool, allowed: Pred, tip: bool },
    Tree(Box<Tree>),
    Freeze,
    /// MonsterRoomFeature（ダンジョン）。[洞窟の空気, 丸石, 苔石, スポナー]・宝箱の向き（北東南西）
    MonsterRoom { no_replace: usize, ids: [u16; 4], chest: [u16; 4] },
    Seagrass(f64),
    Kelp,
    Disk { state: StateP, target: Pred, radius: IntP, half: i32 },
    Vines,
    VegPatch(Box<VegPatch>),
    /// SpringFeature（泉・溶岩の湧き口）
    Spring { state: u16, below: bool, rock: i32, hole: i32, valid: usize },
    /// MultifaceGrowthFeature（ヒカリゴケ・スカルクの脈）。置いたあと chance_of_spreading で MultifaceSpreader の広がり
    Multiface(Box<Multiface>),
    Geode(Box<Geode>),
    /// FossilFeature（化石）
    Fossil(Box<Fossil>),
    // ---- ネザー（26.3 の書き方のものも） ----
    RandNeighbor { block: StateP, accepted: usize, attempts: IntP, can: Pred, xz: IntP, y: IntP },
    Overlay(Vec<usize>),
    /// BonusChestFeature（ボーナスチェスト。feature_live.rs）
    BonusChest,
    Pillar { block: StateP, can: Pred, up: bool, chance: f32, cap: Option<usize> },
    Patchy { block: StateP, through: Pred, size: IntP, maxh: i32 },
    Stepped(Box<Stepped>),
    WeightedSel(Vec<(usize, i32)>, i32),
    Delta { contents: u16, rim: u16, rim_size: IntP, size: IntP, cannot: usize },
    Blobs { target: u16, state: u16, radius: IntP },
    Fungus(Box<Fungus>),
    // ---- エンド ----
    EndSpike { obsidian: u16, bars: u16, bedrock: u16, fire: u16 },
    EndGateway { gateway: u16, bedrock: u16 },
    Chorus { plant: u16, flower: u16, support: usize, plants: Box<[u16; 64]> },
    EndIsland(u16),
    EndPlatform(u16),
    /// pointed_dripstone（1.21.11。26.x の speleothem と同じ）
    Pointed { d: Drip, taller: f32, spread: f32, r2: f32, r3: f32 },
    DripCluster(Box<DripCluster>),
    LargeDrip(Box<LargeDrip>),
    /// LakeFeature（溶岩の池）
    Lake { fluid: StateP, barrier: StateP, no_replace: usize, no_barrier: usize },
    /// 26.3 のクラスで書いた残り（feature_more.rs）
    More(Box<more::More>),
    Nothing,
}

pub struct Features {
    placed: Vec<Placed>,
    conf: Vec<Conf>,
    /// 段ごとの、上の地物（placed の番号）の並び
    steps: Vec<Vec<usize>>,
    /// バイオームごとの、持っている上の地物（placed の番号）
    biome_has: Vec<HashSet<usize>>,
    sets: Vec<Vec<bool>>,
    cls: Cls,
    info: Simplex,
    seed: i64,
    min_y: i32,
    height: i32,
    ice: u16,
    snow: u16,
    kelp: u16,
    kelp_plant: u16,
    seagrass: u16,
    tall_seagrass: u16,
    /// 北・東・南・西・上 に付いたツタ
    vine: [u16; 5],
    /// 晶洞の殻のゆがみ（GeodeFeature の NOISE_PARAMETERS: 最初のオクターブ -4・振幅 [1.0]）。
    /// Java は LegacyRandomSource(世界の種) で作るが、ここは Xoroshiro（形がわずかに違うだけ）
    geode_noise: super::noise::Normal,
    /// ココア [年][向き 北東南西]
    cocoa: [[u16; 4]; 3],
    bee_nest: u16,
    /// スカルクの状態と性質
    sculk: sculk::Sculk,
    /// ジグソーの部品（feature_pool_element）が名前で呼ぶ地物
    pool_features: HashMap<String, usize>,
    /// 骨粉・ボーナスチェストが名前で呼ぶ地物（feature_live.rs）
    live: live::LiveTable,
}

/// 読むあいだの道具
struct Parser<'a> {
    data: &'a Value,
    reg: &'a mut BlockReg,
    tags: &'a Value,
    min_y: i32,
    height: i32,
    sea_level: i32,
    placed: Vec<Placed>,
    conf: Vec<Conf>,
    placed_by_name: HashMap<String, usize>,
    conf_by_name: HashMap<String, usize>,
    set_names: Vec<HashSet<String>>,
    set_by_key: HashMap<String, usize>,
}

fn offs(v: &Value) -> [i32; 3] {
    let a = v["offset"].as_array();
    match a {
        Some(a) if a.len() == 3 => [a[0].as_i64().unwrap_or(0) as i32, a[1].as_i64().unwrap_or(0) as i32, a[2].as_i64().unwrap_or(0) as i32],
        _ => [0, 0, 0],
    }
}

/// 向きの名前 → (dx, dy, dz)
fn dir_of(s: &str) -> (i32, i32, i32) {
    match s {
        "down" => (0, -1, 0),
        "up" => (0, 1, 0),
        "north" => (0, 0, -1),
        "south" => (0, 0, 1),
        "west" => (-1, 0, 0),
        _ => (1, 0, 0),
    }
}

/// Util.shuffle
/// Direction の順（下 上 北 南 西 東）の 1 歩
const MF_D: [(i32, i32, i32); 6] = [(0, -1, 0), (0, 1, 0), (0, 0, -1), (0, 0, 1), (-1, 0, 0), (1, 0, 0)];

fn shuffle<T>(v: &mut [T], r: &mut Wg) {
    let mut i = v.len();
    while i > 1 {
        let j = r.next_int_bound(i as i32) as usize;
        v.swap(i - 1, j);
        i -= 1;
    }
}

fn hm_of(s: &str) -> Hm {
    match s {
        "WORLD_SURFACE" => Hm::WorldSurface,
        "WORLD_SURFACE_WG" => Hm::WorldSurfaceWg,
        "OCEAN_FLOOR" => Hm::OceanFloor,
        "OCEAN_FLOOR_WG" => Hm::OceanFloorWg,
        "MOTION_BLOCKING_NO_LEAVES" => Hm::MotionNoLeaves,
        _ => Hm::Motion,
    }
}

impl Parser<'_> {
    fn set_of_names(&mut self, key: String, names: Vec<String>) -> usize {
        if let Some(&i) = self.set_by_key.get(&key) {
            return i;
        }
        self.set_names.push(names.into_iter().collect());
        let i = self.set_names.len() - 1;
        self.set_by_key.insert(key, i);
        i
    }
    /// 型を読み、回転ごとの番号を登録する
    fn tpl(&mut self, name: &str) -> Option<Tpl> {
        let t = super::template::get(name)?;
        let pal = t.palettes.first()?;
        let ids: Vec<[u16; 4]> = pal
            .iter()
            .map(|(n, props)| {
                [0u8, 1, 2, 3].map(|k| {
                    let pr = super::template::rotate_props(props, k);
                    let pr: Vec<(&str, &str)> = pr.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
                    self.reg.id(n.trim_start_matches("minecraft:"), &pr)
                })
            })
            .collect();
        Some(Tpl { size: t.size, blocks: t.blocks().filter(|b| (b.state as usize) < ids.len()).map(|b| TplB { pos: b.pos, ids: ids[b.state as usize] }).collect() })
    }
    /// processor_list を読む（地物で使う block_rot・protected_blocks・rule の block_match だけ）
    fn procs(&mut self, name: &str) -> Vec<Proc> {
        let v = self.data["processor_list"][name]["processors"].clone();
        let mut out = vec![];
        for e in v.as_array().into_iter().flatten() {
            match e["processor_type"].as_str().unwrap_or("").trim_start_matches("minecraft:") {
                "block_rot" => {
                    let only = e.get("rottable_blocks").map(|b| self.blocks_set(b));
                    out.push(Proc::Rot { integrity: e["integrity"].as_f64().unwrap_or(1.0) as f32, only });
                }
                "protected_blocks" => {
                    let t = e["value"].as_str().unwrap_or("").trim_start_matches('#').to_string();
                    out.push(Proc::Protect(self.tag_set(&t)));
                }
                "rule" => {
                    let mut rules = vec![];
                    for r in e["rules"].as_array().into_iter().flatten() {
                        let ip = &r["input_predicate"];
                        if ip["predicate_type"].as_str() == Some("minecraft:block_match") && r["location_predicate"]["predicate_type"].as_str() == Some("minecraft:always_true") {
                            let set = self.blocks_set(&ip["block"]);
                            rules.push((set, self.reg.from_json(&r["output_state"])));
                        }
                    }
                    out.push(Proc::Rule(rules));
                }
                _ => {}
            }
        }
        out
    }
    fn drip(&mut self) -> Drip {
        let th = ["tip_merge", "tip", "frustum", "middle", "base"];
        let pointed = ["up", "down"].map(|d| th.map(|t| self.reg.id("pointed_dripstone", &[("vertical_direction", d), ("thickness", t), ("waterlogged", "false")])));
        Drip { block: self.reg.id("dripstone_block", &[]), pointed, rep: self.tag_set("dripstone_replaceable_blocks"), stone: self.tag_set("base_stone_overworld"), att: None }
    }
    fn tag_set(&mut self, tag: &str) -> usize {
        let tag = if tag.contains(':') { tag.to_string() } else { format!("minecraft:{tag}") };
        let names: Vec<String> = self.tags[&tag].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
        self.set_of_names(format!("#{tag}"), names)
    }
    fn blocks_set(&mut self, v: &Value) -> usize {
        let names: Vec<String> = match v {
            Value::String(s) => vec![s.clone()],
            Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
            _ => vec![],
        };
        if let Some(s) = names.first().filter(|s| s.starts_with('#')) {
            let s = s[1..].to_string();
            return self.tag_set(&s);
        }
        let mut key = names.clone();
        key.sort();
        self.set_of_names(key.join(","), names)
    }

    fn pred(&mut self, v: &Value) -> Pred {
        let o = offs(v);
        match v["type"].as_str().unwrap_or("").trim_start_matches("minecraft:") {
            "true" => Pred::True,
            "not" => Pred::Not(Box::new(self.pred(&v["predicate"]))),
            "all_of" => Pred::All(v["predicates"].as_array().map(|a| a.iter().map(|p| self.pred(p)).collect()).unwrap_or_default()),
            "any_of" => Pred::Any(v["predicates"].as_array().map(|a| a.iter().map(|p| self.pred(p)).collect()).unwrap_or_default()),
            "matching_blocks" => Pred::Set(o, self.blocks_set(&v["blocks"])),
            "matching_block_tag" => Pred::Set(o, self.tag_set(v["tag"].as_str().unwrap_or(""))),
            "matching_fluids" => {
                let names: Vec<String> = match &v["fluids"] {
                    Value::String(s) => vec![s.clone()],
                    Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
                    _ => vec![],
                };
                Pred::Fluid(o, names.iter().any(|n| n.contains("water")), names.iter().any(|n| n.contains("lava")))
            }
            "would_survive" => Pred::Survive(o, self.reg.from_json(&v["state"])),
            "solid" | "has_sturdy_face" => Pred::Solid(o),
            "replaceable" => Pred::Replaceable(o),
            "inside_world_bounds" => Pred::InBounds(o),
            "volume_match" => {
                let v3 = |k: &str| {
                    let a = v[k].as_array();
                    let g = |i: usize| a.and_then(|a| a.get(i)).and_then(|x| x.as_i64()).unwrap_or(0) as i32;
                    [g(0), g(1), g(2)]
                };
                Pred::Volume(v3("min"), v3("max"), Box::new(self.pred(&v["match"])))
            }
            "height_range" => {
                let a = |p: &Self, k: &Value| -> i32 {
                    if let Some(n) = k.get("relative_to_sea_level") {
                        p.sea_level + n.as_i64().unwrap_or(0) as i32
                    } else {
                        anchor(k, p.min_y, p.height)
                    }
                };
                Pred::YRange(a(self, &v["min_inclusive"]), a(self, &v["max_inclusive"]))
            }
            "below_heightmap" => Pred::BelowHm(hm_of(v["heightmap"].as_str().unwrap_or(""))),
            other => {
                eprintln!("地形生成: 読めない条件 {other:?}（いつも当たるものとして扱う）");
                Pred::True
            }
        }
    }

    /// randomized_int(_state_provider): 元の状態を引いてから、性質 property を values で引いた値にする（値は 0〜31）
    fn rand_int(&mut self, v: &Value) -> StateP {
        let src = self.state(&v["source"]);
        let prop = v["property"].as_str().unwrap_or("").to_string();
        let tab = |p: &mut Self, base: u16| -> Vec<u16> { (0..32).map(|i| p.reg.with(base, &prop, &i.to_string())).collect() };
        let vals = IntP::parse(&v["values"]);
        match src {
            StateP::S(base) => StateP::RandInt(vec![(tab(self, base), 1)], 0, vals),
            StateP::Weighted(list, total) => {
                let l = list.into_iter().map(|(b, wt)| (tab(self, b), wt)).collect();
                StateP::RandInt(l, total, vals)
            }
            o => o,
        }
    }

    fn state(&mut self, v: &Value) -> StateP {
        // 26.x: "minecraft:x"・{"id"}・weighted・randomized_int・rule_based（fallback なしは置かない）
        // 26.3: 名前の付いた選び方（block_state_provider。soil_beneath_tree・flower_plain・cave_vines_body など）
        if let Some(n) = v.as_str() {
            let named = &self.data["block_state_provider"][n];
            if !named.is_null() {
                let named = named.clone();
                return self.state(&named);
            }
        }
        if v.is_string() || (v.get("id").is_some() && v.get("type").is_none()) {
            return StateP::S(self.reg.from_json(v));
        }
        match v["type"].as_str().unwrap_or("").trim_start_matches("minecraft:") {
            "weighted" => {
                let e: Vec<(u16, i32)> = v["entries"].as_array().map(|a| a.iter().map(|e| (self.reg.from_json(&e["data"]), e["weight"].as_i64().unwrap_or(1) as i32)).collect()).unwrap_or_default();
                let t = e.iter().map(|x| x.1).sum();
                return StateP::Weighted(e, t);
            }
            "randomized_int" => return self.rand_int(v),
            // random_block: 集まりから 1 つ（HolderSet の並び）
            "random_block" => {
                let names: Vec<String> = match &v["blocks"] {
                    Value::String(s) if s.starts_with('#') => self.tags[&s[1..]].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default(),
                    Value::String(s) => vec![s.clone()],
                    Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
                    _ => vec![],
                };
                return StateP::Pick(names.iter().map(|n| self.reg.id(n, &[])).collect());
            }
            // rotated（向きが決まったものだけ。facing を変える）
            "rotated" if v["direction"].is_string() => {
                let d = v["direction"].as_str().unwrap_or("north").to_string();
                let inner = self.state(&v["state"]);
                let rot = |p: &mut Self, s: u16| if s == NONE || s == AIR { s } else { p.reg.with(s, "facing", &d) };
                return match inner {
                    StateP::S(s) => StateP::S(rot(self, s)),
                    StateP::Pick(l) => StateP::Pick(l.into_iter().map(|s| rot(self, s)).collect()),
                    o => o,
                };
            }
            "rule_based" => {
                let rules: Vec<(Pred, StateP)> = v["rules"].as_array().map(|a| a.iter().map(|r| (self.pred(&r["if_true"]), self.state(&r["then"]))).collect()).unwrap_or_default();
                let fb = if v["fallback"].is_null() { StateP::S(NONE) } else { self.state(&v["fallback"]) };
                return StateP::Rules(rules, Box::new(fb));
            }
            _ => {}
        }
        let list = |p: &mut Self, k: &str| -> Vec<u16> { v[k].as_array().map(|a| a.iter().map(|s| p.reg.from_json(s)).collect()).unwrap_or_default() };
        match v["type"].as_str().unwrap_or("").trim_start_matches("minecraft:") {
            "simple_state_provider" => StateP::S(self.reg.from_json(&v["state"])),
            "weighted_state_provider" => {
                let e: Vec<(u16, i32)> = v["entries"].as_array().map(|a| a.iter().map(|e| (self.reg.from_json(&e["data"]), e["weight"].as_i64().unwrap_or(1) as i32)).collect()).unwrap_or_default();
                let t = e.iter().map(|x| x.1).sum();
                StateP::Weighted(e, t)
            }
            "randomized_int_state_provider" => self.rand_int(v),
            "rotated_block_provider" | "rotated" => {
                let b = self.reg.from_json(&v["state"]);
                StateP::Rotated([self.reg.with(b, "axis", "x"), self.reg.with(b, "axis", "y"), self.reg.with(b, "axis", "z")])
            }
            "noise_threshold_provider" | "noise_threshold" => StateP::Threshold {
                def: self.reg.from_json(&v["default_state"]),
                low: list(self, "low_states"),
                high: list(self, "high_states"),
                chance: v["high_chance"].as_f64().unwrap_or(0.0) as f32,
                threshold: v["threshold"].as_f64().unwrap_or(0.0),
                scale: v["scale"].as_f64().unwrap_or(1.0),
            },
            "noise_provider" | "dual_noise_provider" | "noise" | "dual_noise" => StateP::Noise(list(self, "states"), v["scale"].as_f64().unwrap_or(1.0)),
            _ => {
                if v.get("rules").is_some() {
                    let rules: Vec<(Pred, StateP)> = v["rules"].as_array().map(|a| a.iter().map(|r| (self.pred(&r["if_true"]), self.state(&r["then"]))).collect()).unwrap_or_default();
                    let fb = if v["fallback"].is_null() { StateP::S(AIR) } else { self.state(&v["fallback"]) };
                    StateP::Rules(rules, Box::new(fb))
                } else if v.get("Name").is_some() {
                    StateP::S(self.reg.from_json(v))
                } else {
                    eprintln!("地形生成: 読めないブロックの選び方 {}", v["type"]);
                    StateP::S(AIR)
                }
            }
        }
    }

    fn placed_ref(&mut self, v: &Value) -> usize {
        if let Some(name) = v.as_str() {
            if let Some(&i) = self.placed_by_name.get(name) {
                return i;
            }
            let pv = self.data["placed_feature"][name].clone();
            let i = if pv.is_null() {
                // 配置なしの名前（configured を直接）
                let c = self.conf_ref(&Value::String(name.to_string()));
                self.placed.push(Placed { conf: c, mods: vec![] });
                self.placed.len() - 1
            } else {
                self.placed_obj(&pv)
            };
            self.placed_by_name.insert(name.to_string(), i);
            return i;
        }
        self.placed_obj(v)
    }

    fn placed_obj(&mut self, v: &Value) -> usize {
        // {"feature": .., "placement": [..]} か、configured そのもの
        if v.get("placement").is_none() && v.get("type").is_some() {
            let c = self.conf_obj(v);
            self.placed.push(Placed { conf: c, mods: vec![] });
            return self.placed.len() - 1;
        }
        let c = self.conf_ref(&v["feature"]);
        let mods: Vec<Mod> = v["placement"].as_array().map(|a| a.iter().map(|m| self.modifier(m)).collect()).unwrap_or_default();
        self.placed.push(Placed { conf: c, mods });
        self.placed.len() - 1
    }

    fn modifier(&mut self, m: &Value) -> Mod {
        let (min_y, h) = (self.min_y, self.height);
        match m["type"].as_str().unwrap_or("").trim_start_matches("minecraft:") {
            "count" => Mod::Count(IntP::parse(&m["count"])),
            "in_square" => Mod::InSquare,
            "height_range" => Mod::Height(HeightP::parse(&m["height"], min_y, h)),
            "heightmap" => Mod::Heightmap(hm_of(m["heightmap"].as_str().unwrap_or(""))),
            "biome" => Mod::Biome,
            "rarity_filter" => Mod::Rarity(1.0 / m["chance"].as_f64().unwrap_or(1.0) as f32),
            // 26.x の random_chance（nextFloat() < chance）
            "random_chance" => Mod::Rarity(m["chance"].as_f64().unwrap_or(1.0) as f32),
            "surface_water_depth_filter" => Mod::WaterDepth(m["max_water_depth"].as_i64().unwrap_or(0) as i32),
            "block_predicate_filter" => Mod::Pred(self.pred(&m["predicate"])),
            "environment_scan" => Mod::Scan {
                up: m["direction_of_search"].as_str() == Some("up"),
                steps: m["max_steps"].as_i64().unwrap_or(1) as i32,
                target: self.pred(&m["target_condition"]),
                allowed: if m["allowed_search_condition"].is_null() { Pred::True } else { self.pred(&m["allowed_search_condition"]) },
            },
            "random_offset" => Mod::Offset(IntP::parse(&m["xz_spread"]), IntP::parse(&m["y_spread"]), IntP::parse(&m["xz_spread"])),
            "offset" => Mod::Offset(IntP::parse(&m["x"]), IntP::parse(&m["y"]), IntP::parse(&m["z"])),
            "count_on_every_layer" => Mod::EveryLayer(IntP::parse(&m["count"])),
            "fixed_placement" => Mod::Fixed(m["positions"].as_array().map(|a| a.iter().map(|p| (p[0].as_i64().unwrap_or(0) as i32, p[1].as_i64().unwrap_or(0) as i32, p[2].as_i64().unwrap_or(0) as i32)).collect()).unwrap_or_default()),
            "noise_threshold_count" => Mod::NoiseThreshold { level: m["noise_level"].as_f64().unwrap_or(0.0), below: m["below_noise"].as_i64().unwrap_or(0) as i32, above: m["above_noise"].as_i64().unwrap_or(0) as i32 },
            "noise_based_count" => Mod::NoiseBased { ratio: m["noise_to_count_ratio"].as_f64().unwrap_or(0.0), factor: m["noise_factor"].as_f64().unwrap_or(1.0), offset: m["noise_offset"].as_f64().unwrap_or(0.0) },
            "surface_relative_threshold_filter" => Mod::SurfaceRel {
                hm: hm_of(m["heightmap"].as_str().unwrap_or("")),
                min: m["min_inclusive"].as_i64().map(|x| x as i32).unwrap_or(i32::MIN / 2),
                max: m["max_inclusive"].as_i64().map(|x| x as i32).unwrap_or(i32::MAX / 2),
            },
            "cuboid" => Mod::Cuboid {
                xz: IntP::parse(&m["xz_size"]),
                y: IntP::parse(&m["y_size"]),
                edges: m["include_edges"].as_bool().unwrap_or(true),
                interior: m["include_interior"].as_bool().unwrap_or(true),
            },
            "randomly_selected" => Mod::OneOf(m["placements"].as_array().map(|a| a.iter().map(|x| self.modifier(x)).collect()).unwrap_or_default()),
            other => {
                eprintln!("地形生成: 読めない置き方 {other:?}（置かない）");
                Mod::Never
            }
        }
    }

    fn conf_ref(&mut self, v: &Value) -> usize {
        if let Some(name) = v.as_str() {
            if let Some(&i) = self.conf_by_name.get(name) {
                return i;
            }
            let cv = self.data["configured_feature"][name].clone();
            let i = if cv.is_null() {
                eprintln!("地形生成: 無い地物 {name}（置かない）");
                self.conf.push(Conf::Nothing);
                self.conf.len() - 1
            } else {
                self.conf_obj(&cv)
            };
            self.conf_by_name.insert(name.to_string(), i);
            return i;
        }
        self.conf_obj(v)
    }

    fn rule_test(&mut self, v: &Value) -> RuleT {
        match v["predicate_type"].as_str().unwrap_or("").trim_start_matches("minecraft:") {
            "tag_match" => RuleT::Set(self.tag_set(v["tag"].as_str().unwrap_or(""))),
            "block_match" => RuleT::Set(self.blocks_set(&v["block"])),
            "blockstate_match" => RuleT::State(self.reg.from_json(&v["block_state"])),
            "random_block_match" => RuleT::RandomSet(self.blocks_set(&v["block"]), v["probability"].as_f64().unwrap_or(0.0) as f32),
            "any_of" => RuleT::Any(v["rules"].as_array().into_iter().flatten().map(|x| self.rule_test(x)).collect()),
            "all_of" => RuleT::All(v["rules"].as_array().into_iter().flatten().map(|x| self.rule_test(x)).collect()),
            "not" => RuleT::Not(Box::new(self.rule_test(&v["rule"]))),
            "height_match" => RuleT::Height(v["min_inclusive"].as_i64().unwrap_or(i64::from(i32::MIN)) as i32, v["max_inclusive"].as_i64().unwrap_or(i64::from(i32::MAX)) as i32),
            "always_true" => RuleT::Always,
            other => {
                // 読めない規則は起動時に知らせる（何にでも当たるものとして扱う）
                eprintln!("地形生成: 読めない鉱石などの規則 {other:?}（何にでも当たるものとして扱う）");
                RuleT::Always
            }
        }
    }

    fn conf_obj(&mut self, v: &Value) -> usize {
        // 1.21.11 は {"type", "config": {..}}、26.x は {"type", ..} にそのまま
        let c = if v.get("config").is_some() { &v["config"] } else { v };
        let ty = v["type"].as_str().unwrap_or("").trim_start_matches("minecraft:").to_string();
        let conf = match ty.as_str() {
            "ore" | "scattered_ore" => {
                let targets: Vec<(RuleT, u16)> = c["targets"].as_array().map(|a| a.iter().map(|t| (self.rule_test(&t["target"]), self.reg.from_json(&t["state"]))).collect()).unwrap_or_default();
                Conf::Ore { size: c["size"].as_i64().unwrap_or(0) as i32, discard: c["discard_chance_on_air_exposure"].as_f64().unwrap_or(0.0) as f32, targets, scattered: ty == "scattered_ore" }
            }
            "random_selector" => {
                let e: Vec<(f32, usize)> = c["features"].as_array().map(|a| a.iter().map(|e| (e["chance"].as_f64().unwrap_or(0.0) as f32, self.placed_ref(&e["feature"]))).collect()).unwrap_or_default();
                let d = self.placed_ref(&c["default"]);
                Conf::RandomSel(e, d)
            }
            "simple_random_selector" => Conf::SimpleRandom(c["features"].as_array().map(|a| a.iter().map(|e| self.placed_ref(e)).collect()).unwrap_or_default()),
            "random_boolean_selector" => {
                let t = self.placed_ref(&c["feature_true"]);
                let f = self.placed_ref(&c["feature_false"]);
                Conf::RandomBool(t, f)
            }
            "random_patch" | "flower" | "no_bonemeal_flower" => Conf::Patch {
                tries: c["tries"].as_i64().unwrap_or(128) as i32,
                xz: c["xz_spread"].as_i64().unwrap_or(7) as i32,
                y: c["y_spread"].as_i64().unwrap_or(3) as i32,
                feature: self.placed_ref(&c["feature"]),
            },
            "simple_block" => Conf::SimpleBlock(self.state(&c["to_place"])),
            "block_column" => Conf::Column {
                layers: c["layers"].as_array().map(|a| a.iter().map(|l| (IntP::parse(&l["height"]), self.state(&l["provider"]))).collect()).unwrap_or_default(),
                up: c["direction"].as_str() != Some("down"),
                allowed: self.pred(&c["allowed_placement"]),
                tip: c["prioritize_tip"].as_bool().unwrap_or(false),
            },
            "tree" => self.tree(c),
            "freeze_top_layer" => Conf::Freeze,
            "monster_room" => Conf::MonsterRoom {
                no_replace: self.tag_set("features_cannot_replace"),
                ids: [self.reg.id("cave_air", &[]), self.reg.id("cobblestone", &[]), self.reg.id("mossy_cobblestone", &[]), self.reg.id("spawner", &[])],
                chest: ["north", "east", "south", "west"].map(|f| self.reg.id("chest", &[("facing", f), ("type", "single"), ("waterlogged", "false")])),
            },
            "seagrass" => Conf::Seagrass(c["probability"].as_f64().unwrap_or(0.0)),
            "kelp" => Conf::Kelp,
            "vines" => Conf::Vines,
            "spring_feature" => Conf::Spring {
                state: self.reg.from_json(&c["state"]),
                below: c["requires_block_below"].as_bool().unwrap_or(true),
                rock: c["rock_count"].as_i64().unwrap_or(4) as i32,
                hole: c["hole_count"].as_i64().unwrap_or(1) as i32,
                valid: self.blocks_set(&c["valid_blocks"]),
            },
            "multiface_growth" => {
                let name = c["block"].as_str().unwrap_or("minecraft:glow_lichen").to_string();
                // 面の順: 下 上 北 南 西 東（Direction の番号）
                // 面の組と水浸しのすべての状態を先に登録する（置くとき・広がるときに面を足す）
                let fnames = ["down", "up", "north", "south", "west", "east"];
                let states: Vec<u16> = (0..128u32)
                    .map(|m| {
                        let props: Vec<(&str, &str)> = fnames.iter().enumerate().map(|(i, f)| (*f, if m >> i & 1 == 1 { "true" } else { "false" })).chain([("waterlogged", if m & 64 != 0 { "true" } else { "false" })]).collect();
                        self.reg.id(&name, &props)
                    })
                    .collect();
                let mut dirs = vec![];
                if c["can_place_on_ceiling"].as_bool().unwrap_or(false) {
                    dirs.push(1);
                }
                if c["can_place_on_floor"].as_bool().unwrap_or(false) {
                    dirs.push(0);
                }
                if c["can_place_on_wall"].as_bool().unwrap_or(false) {
                    // Plane.HORIZONTAL: 北 東 南 西
                    dirs.extend([2, 5, 3, 4]);
                }
                Conf::Multiface(Box::new(Multiface {
                    states,
                    sculk: name == "minecraft:sculk_vein",
                    name,
                    dirs,
                    on: self.blocks_set(&c["can_be_placed_on"]),
                    range: c["search_range"].as_i64().unwrap_or(10) as i32,
                    spread: c["chance_of_spreading"].as_f64().unwrap_or(0.5) as f32,
                }))
            }
            "random_neighbor_spread" => Conf::RandNeighbor {
                block: self.state(&c["block"]),
                accepted: self.blocks_set(&c["accepted_neighbors"]),
                attempts: IntP::parse(&c["attempts"]),
                can: if c["can_replace"].is_null() { Pred::True } else { self.pred(&c["can_replace"]) },
                xz: IntP::parse(&c["xz_offset"]),
                y: IntP::parse(&c["y_offset"]),
            },
            "bonus_chest" => Conf::BonusChest,
            // features は並びか、1 つだけのときはそのもの（26.3 の nylium_bonemeal の赤い方）
            "overlay" => Conf::Overlay(match &c["features"] {
                Value::Array(a) => a.iter().map(|f| self.placed_ref(f)).collect(),
                Value::Null => vec![],
                f => vec![self.placed_ref(f)],
            }),
            "block_pile" => Conf::BlockPile(self.state(&c["state_provider"]), self.reg.id("minecraft:dirt_path", &[])),
            "sequence" => Conf::Sequence(c["features"].as_array().map(|a| a.iter().map(|f| self.placed_ref(f)).collect()).unwrap_or_default()),
            "sculk_patch" => Conf::Sculk(sculk::Cfg::parse(c)),
            "single_block_pillar" => Conf::Pillar {
                block: self.state(&c["block"]),
                can: if c["can_replace"].is_null() { Pred::True } else { self.pred(&c["can_replace"]) },
                up: c["direction"].as_str() != Some("down"),
                chance: c["chance_to_continue"].as_f64().unwrap_or(1.0) as f32,
                cap: if c["cap_feature"].is_null() { None } else { Some(self.placed_ref(&c["cap_feature"])) },
            },
            "projected_random_patchy_square" => Conf::Patchy {
                block: self.state(&c["block"]),
                through: self.pred(&c["project_through"]),
                size: IntP::parse(&c["size"]),
                maxh: c["max_projection_height"].as_i64().unwrap_or(0) as i32,
            },
            "stepped_column_cluster" => Conf::Stepped(Box::new(Stepped {
                block: self.state(&c["block"]),
                cont: self.pred(&c["continue_through"]),
                can: self.pred(&c["can_replace"]),
                cannot_on: self.blocks_set(&c["cannot_place_on"]),
                reach: IntP::parse(&c["cluster_reach"]),
                count: IntP::parse(&c["column_count"]),
                col_reach: IntP::parse(&c["column_reach"]),
                height: IntP::parse(&c["height"]),
            })),
            "weighted_random_selector" => {
                let list: Vec<(usize, i32)> = c["features"].as_array().map(|a| a.iter().map(|e| (self.placed_ref(&e["data"]), e["weight"].as_i64().unwrap_or(1) as i32)).collect()).unwrap_or_default();
                let t = list.iter().map(|e| e.1).sum();
                Conf::WeightedSel(list, t)
            }
            "delta_feature" => {
                // DeltaFeature.CANNOT_REPLACE
                let cannot = self.blocks_set(&Value::Array(
                    ["minecraft:bedrock", "minecraft:nether_bricks", "minecraft:nether_brick_fence", "minecraft:nether_brick_stairs", "minecraft:nether_wart", "minecraft:chest", "minecraft:spawner"].iter().map(|s| Value::String(s.to_string())).collect(),
                ));
                Conf::Delta { contents: self.reg.from_json(&c["contents"]), rim: self.reg.from_json(&c["rim"]), rim_size: IntP::parse(&c["rim_size"]), size: IntP::parse(&c["size"]), cannot }
            }
            "netherrack_replace_blobs" => Conf::Blobs { target: self.reg.from_json(&c["target"]), state: self.reg.from_json(&c["state"]), radius: IntP::parse(&c["radius"]) },
            "huge_fungus" => Conf::Fungus(Box::new(Fungus {
                stem: self.reg.from_json(&c["stem_state"]),
                hat: self.reg.from_json(&c["hat_state"]),
                decor: self.reg.from_json(&c["decor_state"]),
                base: self.reg.from_json(&c["valid_base_block"]),
                planted: c["planted"].as_bool().unwrap_or(false),
                repl: self.pred(&c["replaceable_blocks"]),
                vine: ["23", "24", "25"].map(|a| self.reg.id("weeping_vines", &[("age", a)])),
                vine_plant: self.reg.id("weeping_vines_plant", &[]),
                wart: self.reg.id("nether_wart_block", &[]),
            })),
            "end_spike" => Conf::EndSpike { obsidian: self.reg.id("obsidian", &[]), bars: self.reg.id("iron_bars", &[]), bedrock: self.reg.id("bedrock", &[]), fire: self.reg.id("fire", &[("age", "0")]) },
            "end_gateway" => Conf::EndGateway { gateway: self.reg.id("end_gateway", &[]), bedrock: self.reg.id("bedrock", &[]) },
            "chorus_plant" => Conf::Chorus { plant: self.reg.id("chorus_plant", &[]), plants: Box::new(std::array::from_fn(|m| { let b = |i: usize| if m >> i & 1 == 1 { "true" } else { "false" }; self.reg.id("chorus_plant", &[("down", b(0)), ("up", b(1)), ("north", b(2)), ("south", b(3)), ("west", b(4)), ("east", b(5))]) })), flower: self.reg.id("chorus_flower", &[("age", "5")]), support: self.blocks_set(&Value::String("minecraft:end_stone".into())) },
            "end_island" => Conf::EndIsland(self.reg.id("end_stone", &[])),
            "end_platform" => Conf::EndPlatform(self.reg.id("obsidian", &[])),
            "pointed_dripstone" => Conf::Pointed {
                d: self.drip(),
                taller: c["chance_of_taller_dripstone"].as_f64().unwrap_or(0.2) as f32,
                spread: c["chance_of_directional_spread"].as_f64().unwrap_or(0.7) as f32,
                r2: c["chance_of_spread_radius2"].as_f64().unwrap_or(0.5) as f32,
                r3: c["chance_of_spread_radius3"].as_f64().unwrap_or(0.5) as f32,
            },
            "dripstone_cluster" => Conf::DripCluster(Box::new(DripCluster {
                d: self.drip(),
                range: c["floor_to_ceiling_search_range"].as_i64().unwrap_or(12) as i32,
                height: IntP::parse(&c["height"]),
                radius: IntP::parse(&c["radius"]),
                max_diff: c["max_stalagmite_stalactite_height_diff"].as_i64().unwrap_or(1) as i32,
                dev: c["height_deviation"].as_i64().unwrap_or(3) as i32,
                thick: IntP::parse(&c["dripstone_block_layer_thickness"]),
                density: FloatP::parse(&c["density"]),
                wetness: FloatP::parse(&c["wetness"]),
                chance_max: c["chance_of_dripstone_column_at_max_distance_from_center"].as_f64().unwrap_or(0.1) as f32,
                edge_max: c["max_distance_from_edge_affecting_chance_of_dripstone_column"].as_i64().unwrap_or(3) as i32,
                center_max: c["max_distance_from_center_affecting_height_bias"].as_i64().unwrap_or(8) as i32,
                mode: 0,
                water: true,
            })),
            "large_dripstone" => {
                let cr = &c["column_radius"];
                let (rmin, rmax) = if cr["type"].as_str().unwrap_or("").ends_with("clamped") { (&cr["min_inclusive"], &cr["max_inclusive"]) } else { (&cr["min_inclusive"], &cr["max_inclusive"]) };
                Conf::LargeDrip(Box::new(LargeDrip {
                    d: self.drip(),
                    range: c["floor_to_ceiling_search_range"].as_i64().unwrap_or(30) as i32,
                    rmin: rmin.as_i64().unwrap_or(3) as i32,
                    rmax: rmax.as_i64().unwrap_or(19) as i32,
                    scale: FloatP::parse(&c["height_scale"]),
                    ratio: c["max_column_radius_to_cave_height_ratio"].as_f64().unwrap_or(0.33) as f32,
                    blunt_down: FloatP::parse(&c["stalactite_bluntness"]),
                    blunt_up: FloatP::parse(&c["stalagmite_bluntness"]),
                    wind: FloatP::parse(&c["wind_speed"]),
                    wind_r: c["min_radius_for_wind"].as_i64().unwrap_or(4) as i32,
                    wind_b: c["min_bluntness_for_wind"].as_f64().unwrap_or(0.6) as f32,
                }))
            }
            "fossil" => {
                let list = |p: &mut Self, k: &str| -> Vec<Tpl> { c[k].as_array().into_iter().flatten().filter_map(|n| p.tpl(n.as_str().unwrap_or(""))).collect() };
                let bases = list(self, "fossil_structures");
                let overlays = list(self, "overlay_structures");
                let base_proc = self.procs(c["fossil_processors"].as_str().unwrap_or(""));
                let over_proc = self.procs(c["overlay_processors"].as_str().unwrap_or(""));
                if bases.is_empty() || bases.len() != overlays.len() {
                    Conf::Nothing
                } else {
                    Conf::Fossil(Box::new(Fossil { bases, overlays, base_proc, over_proc, max_empty: c["max_empty_corners_allowed"].as_i64().unwrap_or(4) as i32 }))
                }
            }
            "geode" => {
                let b = &c["blocks"];
                let l = &c["layers"];
                let k = &c["crack"];
                let crystals = b["inner_placements"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .map(|v| {
                                let s0 = self.reg.from_json(v);
                                ["down", "up", "north", "south", "west", "east"].map(|f| self.reg.with(s0, "facing", f))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let ow = IntP::parse(&c["outer_wall_distance"]);
                let ow_max = c["outer_wall_distance"]["max_inclusive"].as_i64().unwrap_or(6) as i32;
                let tag = |p: &mut Self, v: &Value| p.tag_set(v.as_str().unwrap_or("").trim_start_matches('#'));
                Conf::Geode(Box::new(Geode {
                    filling: self.state(&b["filling_provider"]),
                    inner: self.state(&b["inner_layer_provider"]),
                    alt_inner: self.state(&b["alternate_inner_layer_provider"]),
                    middle: self.state(&b["middle_layer_provider"]),
                    outer: self.state(&b["outer_layer_provider"]),
                    crystals,
                    cannot_replace: tag(self, &b["cannot_replace"]),
                    invalid: tag(self, &b["invalid_blocks"]),
                    // 26.3 は既定の値を書かない（GeodeLayerSettings の既定 1.7・2.2・3.2・4.2）
                    layers: [("filling", 1.7), ("inner_layer", 2.2), ("middle_layer", 3.2), ("outer_layer", 4.2)].map(|(n, d)| l[n].as_f64().unwrap_or(d)),
                    crack_chance: k["generate_crack_chance"].as_f64().unwrap_or(1.0) as f32,
                    base_crack: k["base_crack_size"].as_f64().unwrap_or(2.0),
                    crack_offset: k["crack_point_offset"].as_i64().unwrap_or(2) as i32,
                    // 既定は UniformInt(3, 4)・(1, 2)（GeodeConfiguration）
                    points: if c["distribution_points"].is_null() { IntP::Uniform(3, 4) } else { IntP::parse(&c["distribution_points"]) },
                    point_offset: if c["point_offset"].is_null() { IntP::Uniform(1, 2) } else { IntP::parse(&c["point_offset"]) },
                    outer_wall: ow,
                    outer_wall_max: ow_max,
                    min_off: c["min_gen_offset"].as_i64().unwrap_or(-16) as i32,
                    max_off: c["max_gen_offset"].as_i64().unwrap_or(16) as i32,
                    noise_mult: c["noise_multiplier"].as_f64().unwrap_or(0.05),
                    invalid_threshold: c["invalid_blocks_threshold"].as_i64().unwrap_or(0) as i32,
                    alt_chance: c["use_alternate_layer0_chance"].as_f64().unwrap_or(0.0) as f32,
                    require_alt: c["placements_require_layer0_alternate"].as_bool().unwrap_or(true),
                    potential_chance: c["use_potential_placements_chance"].as_f64().unwrap_or(0.35) as f32,
                }))
            }
            "lake" => Conf::Lake {
                fluid: self.state(&c["fluid"]),
                barrier: self.state(&c["barrier"]),
                no_replace: self.tag_set("features_cannot_replace"),
                no_barrier: self.tag_set("lava_pool_stone_cannot_replace"),
            },
            "vegetation_patch" | "waterlogged_vegetation_patch" => {
                let rep = c["replaceable"].as_str().unwrap_or("").trim_start_matches('#').to_string();
                Conf::VegPatch(Box::new(VegPatch {
                    replaceable: self.tag_set(&rep),
                    ground: self.state(&c["ground_state"]),
                    veg: self.placed_ref(&c["vegetation_feature"]),
                    ceiling: c["surface"].as_str() == Some("ceiling"),
                    depth: IntP::parse(&c["depth"]),
                    extra_bottom: c["extra_bottom_block_chance"].as_f64().unwrap_or(0.0) as f32,
                    vrange: c["vertical_range"].as_i64().unwrap_or(1) as i32,
                    veg_chance: c["vegetation_chance"].as_f64().unwrap_or(0.0) as f32,
                    xz: IntP::parse(&c["xz_radius"]),
                    edge: c["extra_edge_column_chance"].as_f64().unwrap_or(0.0) as f32,
                    water: ty == "waterlogged_vegetation_patch",
                }))
            }
            "disk" => Conf::Disk { state: self.state(&c["state_provider"]), target: self.pred(&c["target"]), radius: IntP::parse(&c["radius"]), half: c["half_height"].as_i64().unwrap_or(1) as i32 },
            _ => self.conf_more(&ty, c).unwrap_or_else(|| {
                // 読めない地物の種類は起動時に知らせる（no_op は何もしない地物なので黙る）
                if ty != "no_op" {
                    eprintln!("地形生成: 読めない地物の種類 {ty:?}（置かない）");
                }
                Conf::Nothing
            }),
        };
        self.conf.push(conf);
        self.conf.len() - 1
    }

    fn tree(&mut self, c: &Value) -> Conf {
        let tp = &c["trunk_placer"];
        let fp = &c["foliage_placer"];
        let tk = match tp["type"].as_str().unwrap_or("").trim_start_matches("minecraft:") {
            "forking_trunk_placer" => TrunkK::Forking,
            "fancy_trunk_placer" => TrunkK::Fancy,
            "giant_trunk_placer" => TrunkK::Giant,
            "dark_oak_trunk_placer" => TrunkK::DarkOak,
            "mega_jungle_trunk_placer" => TrunkK::MegaJungle,
            "bending_trunk_placer" | "cherry_trunk_placer" | "upwards_branching_trunk_placer" | "poplar_trunk_placer" => TrunkK::More,
            _ => TrunkK::Straight,
        };
        let fty = fp["type"].as_str().unwrap_or("").trim_start_matches("minecraft:");
        let fk = match fty {
            "fancy_foliage_placer" => FolK::Fancy,
            "spruce_foliage_placer" => FolK::Spruce,
            "pine_foliage_placer" => FolK::Pine,
            "mega_pine_foliage_placer" => FolK::MegaPine,
            "acacia_foliage_placer" => FolK::Acacia,
            "dark_oak_foliage_placer" => FolK::DarkOak,
            "jungle_foliage_placer" => FolK::Jungle,
            "random_spread_foliage_placer" => FolK::RandomSpread,
            "bush_foliage_placer" => FolK::Bush,
            "cherry_foliage_placer" => FolK::Cherry,
            "poplar_foliage_placer" => FolK::Poplar,
            _ => FolK::Blob,
        };
        let fheight = if !fp["height"].is_null() {
            IntP::parse(&fp["height"])
        } else if !fp["foliage_height"].is_null() {
            IntP::parse(&fp["foliage_height"])
        } else {
            IntP::C(match fty {
                "cherry_foliage_placer" => 4,
                _ => 3,
            })
        };
        let extra = if !fp["trunk_height"].is_null() {
            IntP::parse(&fp["trunk_height"])
        } else if !fp["crown_height"].is_null() {
            IntP::parse(&fp["crown_height"])
        } else {
            IntP::C(0)
        };
        let ms = &c["minimum_size"];
        let three = ms["type"].as_str() == Some("minecraft:three_layers_feature_size");
        let gi = |k: &str, d: i64| ms[k].as_i64().unwrap_or(d) as i32;
        let size = if three {
            (gi("limit", 1), gi("upper_limit", 1), gi("lower_size", 0), gi("middle_size", 1), gi("upper_size", 1), true, ms["min_clipped_height"].as_i64().map(|x| x as i32))
        } else {
            (gi("limit", 1), 0, gi("lower_size", 0), 0, gi("upper_size", 1), false, ms["min_clipped_height"].as_i64().map(|x| x as i32))
        };
        let mut decos = vec![];
        for d in c["decorators"].as_array().into_iter().flatten() {
            let f = |k: &str| d[k].as_f64().unwrap_or(0.0) as f32;
            let i = |k: &str, def: i64| d[k].as_i64().unwrap_or(def) as i32;
            decos.push(match d["type"].as_str().unwrap_or("").trim_start_matches("minecraft:") {
                "trunk_vine" => Deco::TrunkVine,
                "leave_vine" => Deco::LeaveVine(f("probability")),
                "cocoa" => Deco::Cocoa(f("probability")),
                "beehive" => Deco::Beehive(f("probability")),
                "alter_ground" => Deco::AlterGround(self.state(&d["provider"])),
                "attached_to_leaves" => Deco::AttachedToLeaves {
                    prob: f("probability"),
                    ex_xz: i("exclusion_radius_xz", 0),
                    ex_y: i("exclusion_radius_y", 0),
                    req: i("required_empty_blocks", 1),
                    dirs: d["directions"].as_array().map(|a| a.iter().filter_map(|x| x.as_str()).map(dir_of).collect()).unwrap_or_default(),
                    block: self.state(&d["block_provider"]),
                },
                "place_on_ground" => Deco::PlaceOnGround { tries: i("tries", 128), radius: i("radius", 2), height: i("height", 1), block: self.state(&d["block_state_provider"]) },
                "pale_moss" | "creaking_heart" | "shelf_mushroom" => self.deco_more(d),
                _ => continue,
            });
        }
        let radius = IntP::parse(&fp["radius"]);
        let (tx, fx, root) = self.tree_more(c);
        // 幹の下: 1.21.11 は dirt_provider・force_dirt、26.3 は below_trunk_provider（soil_beneath_tree は土、ほかは必ず置く）
        let (dirt, force_dirt) = match &c["below_trunk_provider"] {
            Value::String(_) => (StateP::S(self.reg.id("dirt", &[])), false),
            Value::Null => (self.state(&c["dirt_provider"]), c["force_dirt"].as_bool().unwrap_or(false)),
            v => (self.state(v), true),
        };
        Conf::Tree(Box::new(Tree {
            ignore_vines: c["ignore_vines"].as_bool().unwrap_or(false),
            trunk: self.state(&c["trunk_provider"]),
            foliage: self.state(&c["foliage_provider"]),
            dirt,
            force_dirt,
            tk,
            base: tp["base_height"].as_i64().unwrap_or(4) as i32,
            ra: tp["height_rand_a"].as_i64().unwrap_or(0) as i32,
            rb: tp["height_rand_b"].as_i64().unwrap_or(0) as i32,
            fk,
            radius,
            offset: IntP::parse(&fp["offset"]),
            fheight,
            extra,
            attempts: fp["leaf_placement_attempts"].as_i64().unwrap_or(128) as i32,
            size,
            decos,
            tx,
            fx,
            root,
            keep_below: self.tag_set("cannot_replace_below_tree_trunk"),
        }))
    }
}

impl Features {
    pub fn new(data: &Value, dim: &Dimension, reg: &mut BlockReg, seed: i64) -> Self {
        let empty = Value::Object(Default::default());
        let tags = data.get("block_tags").unwrap_or(&empty);
        let mut sculk = sculk::Sculk::register(reg);
        let mut p = Parser {
            data,
            reg,
            tags,
            min_y: dim.min_y,
            height: dim.height,
            sea_level: dim.sea_level,
            placed: vec![],
            conf: vec![],
            placed_by_name: HashMap::new(),
            conf_by_name: HashMap::new(),
            set_names: vec![],
            set_by_key: HashMap::new(),
        };
        // ジグソーの部品が使う地物（村の木・古代都市のスカルクなど）を先に読む
        let mut pool_features: HashMap<String, usize> = HashMap::new();
        for pool in data["template_pool"].as_object().into_iter().flatten().map(|(_, v)| v) {
            let mut todo: Vec<&Value> = pool["elements"].as_array().into_iter().flatten().map(|e| &e["element"]).collect();
            while let Some(e) = todo.pop() {
                if let Some(l) = e["elements"].as_array() {
                    todo.extend(l.iter());
                }
                if let Some(f) = e["feature"].as_str() {
                    if !pool_features.contains_key(f) {
                        let i = p.placed_ref(&Value::String(f.to_string()));
                        pool_features.insert(f.to_string(), i);
                    }
                }
            }
        }
        let live = live::LiveTable::read(&mut p, data, dim);
        // 段ごとの並び（バイオームの名前順に、初めて出た順）と、バイオームごとの持ち物
        let mut steps: Vec<Vec<usize>> = vec![vec![]; 11];
        let mut biome_has: Vec<HashSet<usize>> = vec![HashSet::new(); dim.biomes.names.len()];
        // 地物の順番（飾りの種の番号）: Java の FeatureSorter.buildFeaturesPerStep と同じ。
        // その次元に出るバイオームを biomeSource.possibleBiomes の順（気候の表に初めて出た順・エンドは決まった順）に見て、
        // 地物に初めて出た順の番号を付け、バイオームごとの並びの前後を辺にして、(段, 番号) の順に深さ優先でたどり、逆順にする。
        let mut fidx: HashMap<usize, usize> = HashMap::new();
        let mut feat_of: HashMap<(usize, usize), usize> = HashMap::new();
        let mut edges: std::collections::BTreeMap<(usize, usize), std::collections::BTreeSet<(usize, usize)>> = Default::default();
        let bnames = dim.biomes.names.clone();
        for (bid, bname) in bnames.iter().enumerate() {
            let b = &data["biome"][format!("minecraft:{bname}")];
            let mut list: Vec<(usize, usize)> = vec![];
            if let Some(st) = b["features"].as_array() {
                for (si, l) in st.iter().enumerate() {
                    for f in l.as_array().into_iter().flatten() {
                        if f.as_str().is_none() {
                            continue;
                        }
                        let i = p.placed_ref(f);
                        let n = fidx.len();
                        let fi = *fidx.entry(i).or_insert(n);
                        feat_of.insert((si, fi), i);
                        list.push((si, fi));
                        biome_has[bid].insert(i);
                    }
                }
            }
            for k in 0..list.len() {
                let e = edges.entry(list[k]).or_default();
                if k + 1 < list.len() {
                    e.insert(list[k + 1]);
                }
            }
        }
        fn dfs(
            edges: &std::collections::BTreeMap<(usize, usize), std::collections::BTreeSet<(usize, usize)>>,
            done: &mut HashSet<(usize, usize)>,
            visiting: &mut HashSet<(usize, usize)>,
            out: &mut Vec<(usize, usize)>,
            n: (usize, usize),
        ) {
            if done.contains(&n) || visiting.contains(&n) {
                return;
            }
            visiting.insert(n);
            if let Some(next) = edges.get(&n) {
                for &m in next {
                    dfs(edges, done, visiting, out, m);
                }
            }
            visiting.remove(&n);
            done.insert(n);
            out.push(n);
        }
        let (mut done, mut visiting, mut sorted) = (HashSet::new(), HashSet::new(), vec![]);
        for &k in edges.keys() {
            dfs(&edges, &mut done, &mut visiting, &mut sorted, k);
        }
        sorted.reverse();
        for (si, fi) in sorted {
            if si < steps.len() {
                steps[si].push(feat_of[&(si, fi)]);
            }
        }
        if std::env::var("KARO_FEATURE_ORDER").is_ok() {
            for (si, l) in steps.iter().enumerate() {
                let names: Vec<&str> = l.iter().map(|i| p.placed_by_name.iter().find(|(_, v)| **v == *i).map(|(k, _)| k.trim_start_matches("minecraft:")).unwrap_or("?")).collect();
                eprintln!("{si} {names:?}");
            }
            eprintln!("バイオーム {:?}", bnames);
        }
        // 置くときに使う形を先に登録しておく（あとで表を固める）
        let reg = &mut *p.reg;
        let ice = reg.id("ice", &[]);
        let snow = reg.id("snow", &[("layers", "1")]);
        let kelp = reg.id("kelp", &[("age", "20")]);
        let kelp_plant = reg.id("kelp_plant", &[]);
        let seagrass = reg.id("seagrass", &[]);
        let tall_seagrass = reg.id("tall_seagrass", &[("half", "lower")]);
        let vine = ["north", "east", "south", "west", "up"].map(|d| reg.id("vine", &[(d, "true")]));
        let facings = ["north", "east", "south", "west"];
        let cocoa = ["0", "1", "2"].map(|a| facings.map(|f| reg.id("cocoa", &[("age", a), ("facing", f)])));
        let bee_nest = reg.id("bee_nest", &[("facing", "south")]);
        let n0 = reg.list.len();
        for i in 0..n0 as u16 {
            let s = reg.get(i).clone();
            if s.props.iter().any(|(k, v)| k == "half" && v == "lower") {
                reg.with(i, "half", "upper");
            }
            if s.props.iter().any(|(k, _)| k == "snowy") {
                reg.with(i, "snowy", "true");
            }
            if s.props.iter().any(|(k, _)| k == "waterlogged") {
                reg.with(i, "waterlogged", "true");
            }
            if s.props.iter().any(|(k, _)| k == "axis") && (s.name.ends_with("_log") || s.name.ends_with("_wood") || s.name.ends_with("_stem")) {
                reg.with(i, "axis", "x");
                reg.with(i, "axis", "z");
            }
        }
        for n in ["grass_block", "podzol", "mycelium"] {
            reg.id(n, &[("snowy", "true")]);
        }
        let n = reg.list.len();
        let set_names = std::mem::take(&mut p.set_names);
        let sets: Vec<Vec<bool>> = set_names.iter().map(|s| (0..n).map(|i| s.contains(&reg.list[i].name)).collect()).collect();
        let tag = |t: &str| -> HashSet<String> { tags[format!("minecraft:{t}")].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default() };
        let t_repl = tag("replaceable");
        let t_flowers = tag("flowers");
        let t_saplings = tag("saplings");
        let t_leaves = tag("leaves");
        let t_logs = tag("logs");
        let t_tree = tag("replaceable_by_trees");
        let t_dirt = tag("dirt");
        let mut t_sand = tag("sand");
        t_sand.extend(tag("terracotta"));
        let t_dead = tag("dead_bush_may_place_on");
        let t_mush = tag("mushroom_grow_block");
        let nonblock_extra = [
            "minecraft:sugar_cane", "minecraft:kelp", "minecraft:kelp_plant", "minecraft:brown_mushroom", "minecraft:red_mushroom", "minecraft:sweet_berry_bush", "minecraft:cave_vines", "minecraft:cave_vines_plant",
            "minecraft:pink_petals", "minecraft:wildflowers", "minecraft:leaf_litter", "minecraft:cactus_flower", "minecraft:snow", "minecraft:spore_blossom", "minecraft:small_dripleaf", "minecraft:big_dripleaf_stem",
            "minecraft:cobweb", "minecraft:sea_pickle", "minecraft:glow_lichen", "minecraft:sculk_vein", "minecraft:vine", "minecraft:hanging_roots", "minecraft:pitcher_plant", "minecraft:torchflower", "minecraft:firefly_bush", "minecraft:bush",
        ];
        let mut c = Cls {
            air: vec![false; n],
            water: vec![false; n],
            lava: vec![false; n],
            motion: vec![false; n],
            sturdy: vec![false; n],
            falling: vec![false; n],
            leaves: vec![false; n],
            logs: vec![false; n],
            tree_ok: vec![false; n],
            replaceable: vec![false; n],
            dirt: vec![false; n],
            sand: vec![false; n],
            survive: vec![Survive::Any; n],
            upper: vec![None; n],
            snowy: vec![None; n],
            bedrock: vec![false; n],
            kelp: vec![false; n],
            wet: vec![false; n],
            ice: vec![false; n],
            nether_soil: vec![false; n],
        };
        for i in 0..n {
            let s = reg.list[i].clone();
            let nm = s.name.as_str();
            let short = nm.trim_start_matches("minecraft:");
            c.air[i] = matches!(short, "air" | "cave_air" | "void_air");
            c.water[i] = short == "water";
            c.lava[i] = short == "lava";
            c.leaves[i] = t_leaves.contains(nm);
            c.logs[i] = t_logs.contains(nm);
            c.tree_ok[i] = c.air[i] || t_tree.contains(nm);
            c.replaceable[i] = c.air[i] || t_repl.contains(nm);
            c.dirt[i] = t_dirt.contains(nm) || short == "farmland";
            c.sand[i] = t_sand.contains(nm);
            c.bedrock[i] = short == "bedrock";
            c.kelp[i] = short == "kelp" || short == "kelp_plant";
            c.wet[i] = matches!(short, "seagrass" | "tall_seagrass" | "kelp" | "kelp_plant") || s.props.iter().any(|(k, v)| k == "waterlogged" && v == "true");
            c.ice[i] = matches!(short, "ice" | "packed_ice" | "blue_ice" | "barrier");
            c.nether_soil[i] = matches!(short, "crimson_nylium" | "warped_nylium" | "mycelium" | "soul_soil");
            // 小さいサンゴ・扇サンゴ（壁の扇も）は当たり判定が無く、動きを止めない（Java も同じ）。前は止めるものとして数えていたので、
            // その上に海草が生えていた（12/13 運営の報告）
            let small_coral = short.ends_with("_coral") || short.ends_with("_coral_fan") || short.ends_with("_coral_wall_fan");
            let plant = t_flowers.contains(nm) || t_saplings.contains(nm) || nonblock_extra.contains(&nm) || t_repl.contains(nm) || small_coral;
            c.motion[i] = !c.air[i] && !c.water[i] && !c.lava[i] && !plant;
            let prop = |k: &str| s.props.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str());
            const THIN: &[&str] = &[
                "fence", "wall", "rail", "torch", "cobweb", "chain", "bars", "pane", "door", "carpet", "sign", "ladder", "button", "lever", "pressure_plate",
                "pointed_dripstone", "chest", "lantern", "candle", "amethyst_cluster", "_bud", "lichen", "vine", "head", "skull", "flower_pot", "_bed",
                "banner", "end_rod", "lightning_rod", "scaffolding", "cake", "anvil", "bell", "campfire", "spawner_placeholder", "sea_pickle", "turtle_egg",
                "frogspawn", "trapdoor",
            ];
            c.sturdy[i] = c.motion[i]
                && !THIN.iter().any(|t| short.contains(t))
                && !(short.ends_with("_slab") && prop("type") == Some("bottom"))
                && !(short.ends_with("_stairs") && prop("half") == Some("bottom"))
                && !(short == "snow" && prop("layers") != Some("8"))
                && !matches!(short, "farmland" | "dirt_path" | "soul_sand" | "mud" | "honey_block" | "cactus" | "composter" | "hopper" | "cauldron" | "lava_cauldron" | "water_cauldron" | "powder_snow_cauldron" | "end_portal_frame" | "enchanting_table" | "stonecutter" | "daylight_detector" | "lectern" | "grindstone" | "brewing_stand" | "conduit" | "dragon_egg" | "decorated_pot" | "sniffer_egg" | "big_dripleaf" | "small_dripleaf" | "hanging_roots" | "spore_blossom" | "trapdoor");
            c.falling[i] = matches!(short, "sand" | "red_sand" | "gravel" | "suspicious_sand" | "suspicious_gravel" | "anvil" | "chipped_anvil" | "damaged_anvil" | "dragon_egg" | "scaffolding") || short.ends_with("concrete_powder");
            c.survive[i] = match short {
                // 乾いた草（26.x）は枯れ木と同じく砂・テラコッタ・土の上だけ（前は Any で、水の上の空中に浮いていた）
                "dead_bush" | "short_dry_grass" | "tall_dry_grass" => Survive::DeadBush,
                // 赤い低木（26.x の紅葉の森）は土の仲間の上だけ・水に入れない（統合版 red_shrub.block.json の bush_block と liquid_detection。
                // 前は Any で、川の中や水の上に生えていた。12/18 #1547 資源4 -286,63,-2527。乾いた草と同じ抜け）。一覧は下の Plant
                "cactus" => Survive::Cactus,
                "sugar_cane" => Survive::SugarCane,
                "brown_mushroom" | "red_mushroom" => Survive::Mushroom,
                "lily_pad" => Survive::LilyPad,
                "seagrass" | "tall_seagrass" | "kelp" | "kelp_plant" | "sea_pickle" => Survive::Water,
                "snow" => Survive::Snow,
                "cactus_flower" => Survive::OnSolid,
                "crimson_roots" | "warped_roots" | "nether_sprouts" | "crimson_fungus" | "warped_fungus" => Survive::Nether,
                _ if t_saplings.contains(nm) || t_flowers.contains(nm) || matches!(short, "short_grass" | "fern" | "tall_grass" | "large_fern" | "sweet_berry_bush" | "bush" | "firefly_bush" | "red_shrub" | "leaf_litter" | "pumpkin" | "melon") => Survive::Plant,
                _ => Survive::Any,
            };
            if s.props.iter().any(|(k, v)| k == "half" && v == "lower") {
                c.upper[i] = reg.list.iter().position(|o| o.name == s.name && o.props.iter().all(|(k, v)| if k == "half" { v == "upper" } else { s.props.contains(&(k.clone(), v.clone())) })).map(|x| x as u16);
            }
            if s.props.iter().any(|(k, _)| k == "snowy") {
                c.snowy[i] = reg.list.iter().position(|o| o.name == s.name && o.props.iter().all(|(k, v)| if k == "snowy" { v == "true" } else { s.props.contains(&(k.clone(), v.clone())) })).map(|x| x as u16);
            }
        }
        let _ = t_dead;
        sculk.finish(reg, &c, tags);
        // 統合版のネザーのキノコは、菌糸でなくても、不透明な丸ごとのブロックならどれにも生える（暗いので。BDS 1.26.70.3 の 5 つのバイオームで確かめた）
        let nether = dim.min_y == 0 && dim.height == 128;
        let mush: Vec<bool> = (0..n).map(|i| t_mush.contains(&reg.list[i].name) || nether && super::bds_tables::NETHER_FULL.contains(&reg.list[i].name.as_str())).collect();
        let mut sets = sets;
        sets.push(mush);
        Features {
            placed: p.placed,
            conf: p.conf,
            steps,
            biome_has,
            sets,
            cls: c,
            info: Simplex::new(&mut Legacy::new(2345)),
            seed,
            min_y: dim.min_y,
            height: dim.height,
            ice,
            snow,
            kelp,
            kelp_plant,
            seagrass,
            tall_seagrass,
            vine,
            cocoa,
            bee_nest,
            geode_noise: super::noise::Normal::create(&mut Legacy::new(seed), -4, &[1.0]),
            sculk,
            pool_features,
            live,
        }
    }

    /// around: まわり 5×5 のチャンクの 1 段目（dx -2..=2 の外側、dz の内側の順。12 番が真ん中）。
    ///
    /// 12/13 に作り方を変えた: 前は 3×3 を 1 つの場に並べ、9 つのチャンクの地物を順に置いていた。となりのチャンク K の地物は、
    /// K を真ん中にして作ったときには K のさらに外のチャンクの地物（木・葉・洞窟の苔など）も見て決まるのに、ここではそれが無いので、
    /// 木を置く・置かないが変わる。その違いがチャンク全体に広がり（5×5 にしても E の 930 ブロックが違った）、境目で葉がまっすぐ
    /// 切れていた（境目をまたいで葉が片側だけの組が、中の 3 倍）。
    /// いまは、チャンク K の地物を「K のまわり 3×3 の 1 段目だけ」の場で置き、その差分のうち真ん中 C に落ちた分を重ねる。
    /// K の差分は、どのチャンクを真ん中にしても同じなので、境目の両側が必ず合う。重ねる順は x の小さい順・同じなら z の小さい順で、
    /// 先に置いたものを後のものが上書きしない（ほかのチャンクの地物どうしは互いを見ない。重なると木が少し食い込むことがある）。
    /// fetch: 5×5 の外の地形が要るときに取る所（共有の写し）。None ならその場で作る
    pub fn finish(&self, ow: &Overworld, around: &[Arc<Proto>], fetch: Option<&dyn Fn((i32, i32)) -> Arc<Proto>>) -> Generated {
        assert_eq!(around.len(), 25, "around は 5×5");
        let at = |dx: i32, dz: i32| &around[((dx + 2) * 5 + (dz + 2)) as usize];
        let c = at(0, 0);
        let h = c.height as usize;
        let mut blocks = c.blocks.clone();
        // 地物が書いたかどうか（先に書いたものを残す）
        let mut touched = vec![false; blocks.len()];
        let mut bes: Vec<([i32; 3], super::structure::Be)> = vec![];
        let mut ents: Vec<super::structure::Ent> = vec![];
        // 3×3 の外の地形（far_proto）は、手元の 5×5 にあればそれを使う（12/21: 毎回作り直していて、1 チャンクに 1 段目を 4 回ほど余分に作っていた）
        let near: HashMap<(i32, i32), Arc<Proto>> = around.iter().map(|p| ((p.cx, p.cz), p.clone())).collect();
        for kx in -1..=1 {
            for kz in -1..=1 {
                // K = C + (kx, kz) のまわり 3×3
                let local: Vec<Arc<Proto>> = (-1..=1).flat_map(|dx| (-1..=1).map(move |dz| (dx, dz))).map(|(dx, dz)| at(kx + dx, kz + dz).clone()).collect();
                let k = &local[4];
                // C は K から見て (-kx, -kz)
                let cslot = ((1 - kx) * 3 + (1 - kz)) as usize;
                let mut reg = Region { ox: (k.cx - 1) * 16, oz: (k.cz - 1) * 16, n: 3, center: cslot, min_y: c.min_y, h: c.height, tops: fresh_tops(9), blocks: local.iter().map(|p| p.blocks.clone()).collect(), protos: &local, f: self, ow, track: None, bes: vec![], far: std::cell::RefCell::new(near.clone()), fetch, ents: vec![] };
                self.decorate(&mut reg, k, false);
                let before = &c.blocks;
                for (i, (&b, &o)) in reg.blocks[cslot].iter().zip(before.iter()).enumerate() {
                    if b != o && !touched[i] {
                        blocks[i] = b;
                        touched[i] = true;
                    }
                }
                for (p, be) in std::mem::take(&mut reg.bes) {
                    if !bes.iter().any(|(q, _)| *q == p) {
                        bes.push((p, be));
                    }
                }
                ents.extend(std::mem::take(&mut reg.ents));
            }
        }
        // 雪と氷（真ん中だけ。いちばん最後）
        {
            let local: Vec<Arc<Proto>> = (-1..=1).flat_map(|dx| (-1..=1).map(move |dz| (dx, dz))).map(|(dx, dz)| at(dx, dz).clone()).collect();
            let mut bl: Vec<Vec<u16>> = local.iter().map(|p| p.blocks.clone()).collect();
            bl[4] = blocks;
            let mut reg = Region { ox: (c.cx - 1) * 16, oz: (c.cz - 1) * 16, n: 3, center: 4, min_y: c.min_y, h: c.height, tops: fresh_tops(9), blocks: bl, protos: &local, f: self, ow, track: None, bes: vec![], far: std::cell::RefCell::new(near.clone()), fetch, ents: vec![] };
            if self.wants_freeze(c) {
                self.freeze(&mut reg, c.cx * 16, c.cz * 16);
            }
            blocks = std::mem::take(&mut reg.blocks[4]);
        }
        let mut heights = [0i16; 256];
        for (col, hv) in heights.iter_mut().enumerate() {
            let s = &blocks[col * h..(col + 1) * h];
            *hv = s.iter().rposition(|&b| b != AIR).map(|i| i as i32 + c.min_y + 1).unwrap_or(c.min_y) as i16;
        }
        Generated { cx: c.cx, cz: c.cz, min_y: c.min_y, height: c.height, blocks, water_layer: vec![], biomes: block_biomes(c), heights, block_entities: bes, entities: ents }
    }

    /// このチャンクのバイオームに雪と氷（freeze_top_layer）があるか
    fn wants_freeze(&self, p: &Proto) -> bool {
        let here: Vec<u16> = p.chunk_qbiomes().collect();
        self.steps.iter().flatten().any(|&pf| matches!(self.conf[self.placed[pf].conf], Conf::Freeze) && here.iter().any(|&bm| self.biome_has.get(bm as usize).is_some_and(|s| s.contains(&pf))))
    }

    fn decorate(&self, reg: &mut Region, p: &Proto, center: bool) {
        let (x0, z0) = (p.cx * 16, p.cz * 16);
        // ありうるバイオーム（Java: まわり 3×3 チャンクの 4 ブロックごとのバイオーム）
        let mut here: Vec<u16> = p.chunk_qbiomes().collect();
        here.sort_unstable();
        here.dedup();
        // WorldgenRandom.setDecorationSeed（1 つの乱数を、地物ごとに setFeatureSeed で種だけ変えて使い回す）
        let mut r = Wg::from_seed(self.seed);
        let a = r.next_long() | 1;
        let b = r.next_long() | 1;
        let dseed = (x0 as i64).wrapping_mul(a).wrapping_add((z0 as i64).wrapping_mul(b)) ^ self.seed;
        // 構造物（段ごとに地物より先。8 チャンク以内の始まりのうち、このチャンクにかかるもの）
        let ow = reg.ow;
        let starts = ow.structures.starts_in_chunk(&ow.dim, p.cx, p.cz);
        let cbb = super::structure::BB::new(x0, self.min_y + 1, z0, x0 + 15, self.min_y + p.height - 1, z0 + 15);
        let empty: Vec<usize> = vec![];
        for si in 0..self.steps.len().max(11) {
            ow.structures.place_step(si, reg, &starts, cbb, dseed, &mut r);
            let list = self.steps.get(si).unwrap_or(&empty);
            for (fi, &pf) in list.iter().enumerate() {
                if !here.iter().any(|&bm| self.biome_has.get(bm as usize).is_some_and(|s| s.contains(&pf))) {
                    continue;
                }
                if matches!(self.conf[self.placed[pf].conf], Conf::Freeze) {
                    if center {
                        self.freeze(reg, x0, z0);
                    }
                    continue;
                }
                r.set_seed(dseed.wrapping_add(fi as i64).wrapping_add(10000 * si as i64));
                self.place(reg, &mut r, pf, pf, (x0, self.min_y, z0), 0);
            }
        }
    }

    /// 置く（Java の PlacedFeature.placeWithContext と同じく、1 つの位置を修飾子の最後まで通して地物を置いてから次の位置へ。
    /// ストリームは遅延なので、乱数を引く順番は深さ優先になる）
    fn place(&self, w: &mut Region, r: &mut Wg, pf: usize, top: usize, pos: (i32, i32, i32), depth: u32) -> bool {
        if depth > 8 {
            return false;
        }
        self.place_from(w, r, pf, top, 0, pos, depth)
    }

    #[allow(clippy::too_many_arguments)]
    fn place_from(&self, w: &mut Region, r: &mut Wg, pf: usize, top: usize, mi: usize, pos: (i32, i32, i32), depth: u32) -> bool {
        let pl = &self.placed[pf];
        if mi == pl.mods.len() {
            return self.conf_place(w, r, pl.conf, top, pos, depth);
        }
        let next = self.mod_positions(w, r, &pl.mods[mi], top, pos);
        let mut any = false;
        for p in next {
            any |= self.place_from(w, r, pf, top, mi + 1, p, depth);
        }
        any
    }

    /// 1 つの修飾子が 1 つの位置から出す位置（乱数はここで引く）
    fn mod_positions(&self, w: &mut Region, r: &mut Wg, m: &Mod, top: usize, (x, y, z): (i32, i32, i32)) -> Vec<(i32, i32, i32)> {
        let mut next = Vec::new();
        match m {
            Mod::Count(n) => {
                let k = n.sample(r);
                for _ in 0..k.max(0) {
                    next.push((x, y, z));
                }
            }
            Mod::Fixed(list) => {
                for &(px, py, pz) in list {
                    if px >> 4 == x >> 4 && pz >> 4 == z >> 4 {
                        next.push((px, py, pz));
                    }
                }
            }
            Mod::InSquare => {
                let dx = r.next_int_bound(16);
                let dz = r.next_int_bound(16);
                next.push((x + dx, y, z + dz));
            }
            Mod::Height(hp) => {
                if let Some(ny) = hp.sample(r) {
                    next.push((x, ny, z));
                }
            }
            Mod::Heightmap(hm) => {
                let k = w.height(hm, x, z);
                if k > self.min_y {
                    next.push((x, k, z));
                }
            }
            Mod::Biome => {
                let bm = w.biome(x, y, z);
                if self.biome_has.get(bm as usize).is_some_and(|s| s.contains(&top)) {
                    next.push((x, y, z));
                }
            }
            Mod::Rarity(c) => {
                if r.next_float() < *c {
                    next.push((x, y, z));
                }
            }
            Mod::WaterDepth(d) => {
                let i = w.height(&Hm::OceanFloor, x, z);
                let j = w.height(&Hm::WorldSurface, x, z);
                if j - i <= *d {
                    next.push((x, y, z));
                }
            }
            Mod::Pred(pr) => {
                if self.test(w, pr, x, y, z, r) {
                    next.push((x, y, z));
                }
            }
            Mod::Scan { up, steps, target, allowed } => {
                // EnvironmentScanPlacement: 許された所を進み、目当てに当たればそこ。許されない所で止まったら、
                // 止まった所が目当てならそこ（洞窟の床・天井はこれで見つかる）
                let dy = if *up { 1 } else { -1 };
                let mut yy = y;
                if !self.test(w, allowed, x, yy, z, r) {
                    return next;
                }
                let mut found = None;
                let mut outside = false;
                for _ in 0..*steps {
                    if self.test(w, target, x, yy, z, r) {
                        found = Some(yy);
                        break;
                    }
                    yy += dy;
                    if yy < self.min_y || yy >= self.min_y + self.height {
                        outside = true;
                        break;
                    }
                    if !self.test(w, allowed, x, yy, z, r) {
                        break;
                    }
                }
                if found.is_none() && !outside && self.test(w, target, x, yy, z, r) {
                    found = Some(yy);
                }
                if let Some(yy) = found {
                    next.push((x, yy, z));
                }
            }
            Mod::Offset(a, b, c) => {
                let i = a.sample(r);
                let j = b.sample(r);
                let k = c.sample(r);
                next.push((x + i, y + j, z + k));
            }
            Mod::EveryLayer(n) => {
                let mut layer = 0;
                loop {
                    let mut any = false;
                    let cnt = n.sample(r);
                    for _ in 0..cnt {
                        let k = r.next_int_bound(16) + x;
                        let l = r.next_int_bound(16) + z;
                        let m = w.height(&Hm::Motion, k, l);
                        if let Some(ny) = w.on_ground(k, m, l, layer) {
                            next.push((k, ny, l));
                            any = true;
                        }
                    }
                    layer += 1;
                    if !any || layer > 32 {
                        break;
                    }
                }
            }
            Mod::NoiseThreshold { level, below, above } => {
                let d = self.info.get2(x as f64 / 200.0, z as f64 / 200.0);
                let k = if d < *level { *below } else { *above };
                for _ in 0..k.max(0) {
                    next.push((x, y, z));
                }
            }
            Mod::NoiseBased { ratio, factor, offset } => {
                let d = self.info.get2(x as f64 / factor, z as f64 / factor);
                let k = ((d + offset) * ratio).ceil() as i32;
                for _ in 0..k.max(0) {
                    next.push((x, y, z));
                }
            }
            Mod::SurfaceRel { hm, min, max } => {
                let i = w.height(hm, x, z);
                if i + min <= y && y <= i + max {
                    next.push((x, y, z));
                }
            }
            Mod::Cuboid { xz, y: ys, edges, interior } => {
                let height = ys.sample(r);
                let width = xz.sample(r);
                let length = xz.sample(r);
                for dx in 0..=width {
                    for dy in 0..=height {
                        for dz in 0..=length {
                            let (ex, ey, ez) = (dx == 0 || dx == width, dy == 0 || dy == height, dz == 0 || dz == length);
                            if (*edges || !ex || !ey) && (*edges || !ez || !ey) && (*edges || !ex || !ez) && (*interior || ex || ey || ez) {
                                next.push((x + dx, y + dy, z + dz));
                            }
                        }
                    }
                }
            }
            Mod::OneOf(list) => {
                if !list.is_empty() {
                    let i = r.next_int_bound(list.len() as i32) as usize;
                    return self.mod_positions(w, r, &list[i], top, (x, y, z));
                }
            }
            Mod::Never => {}
        }
        next
    }

    fn conf_place(&self, w: &mut Region, r: &mut Wg, ci: usize, top: usize, (x, y, z): (i32, i32, i32), depth: u32) -> bool {
        match &self.conf[ci] {
            Conf::Ore { size, discard, targets, scattered } => {
                if *scattered {
                    self.scattered_ore(w, r, *size, *discard, targets, x, y, z)
                } else {
                    self.ore(w, r, *size, *discard, targets, x, y, z)
                }
            }
            Conf::RandomSel(list, def) => {
                for (ch, f) in list {
                    if r.next_float() < *ch {
                        return self.place(w, r, *f, top, (x, y, z), depth + 1);
                    }
                }
                self.place(w, r, *def, top, (x, y, z), depth + 1)
            }
            Conf::SimpleRandom(list) => {
                if list.is_empty() {
                    return false;
                }
                let i = r.next_int_bound(list.len() as i32) as usize;
                self.place(w, r, list[i], top, (x, y, z), depth + 1)
            }
            Conf::RandomBool(t, f) => {
                let b = r.next_bool();
                self.place(w, r, if b { *t } else { *f }, top, (x, y, z), depth + 1)
            }
            Conf::Patch { tries, xz, y: ys, feature } => {
                let mut n = 0;
                let (j, k) = (xz + 1, ys + 1);
                for _ in 0..*tries {
                    let dx = r.next_int_bound(j) - r.next_int_bound(j);
                    let dy = r.next_int_bound(k) - r.next_int_bound(k);
                    let dz = r.next_int_bound(j) - r.next_int_bound(j);
                    if self.place(w, r, *feature, top, (x + dx, y + dy, z + dz), depth + 1) {
                        n += 1;
                    }
                }
                n > 0
            }
            Conf::SimpleBlock(sp) => {
                let s = self.pick(w, sp, r, x, y, z);
                if !self.survives(w, s, x, y, z) {
                    return false;
                }
                // 水に入れない植物（枯れ木など）を水の中に置かない（12/13 資源4 で浅い海の底に枯れ木が並んでいた）
                if self.cls.water[w.get(x, y, z) as usize] && !self.cls.wet[s as usize] {
                    return false;
                }
                if let Some(up) = self.cls.upper[s as usize] {
                    // SimpleBlockFeature（26.3）: 上が空気か、流体が同じで置き換えられるブロック（背の高い海草の上の水）。
                    // 12/13: 前は空気だけにしていたので、背の高い海草（seagrass_* の simple_block）が 1 本も生えていなかった
                    let above = w.get(x, y + 1, z);
                    if !self.cls.air[above as usize] && !(self.cls.wet[s as usize] && above == super::blocks::WATER) {
                        return false;
                    }
                    w.set(x, y, z, s);
                    w.set(x, y + 1, z, up);
                } else {
                    w.set(x, y, z, s);
                }
                true
            }
            Conf::Column { layers, up, allowed, tip } => {
                let mut hs: Vec<i32> = layers.iter().map(|(h, _)| h.sample(r).max(0)).collect();
                let total: i32 = hs.iter().sum();
                if total == 0 {
                    return false;
                }
                let d = if *up { 1 } else { -1 };
                let mut yy = y + d;
                for l in 0..total {
                    if !self.test(w, allowed, x, yy, z, r) {
                        let mut left = total - l;
                        let order: Vec<usize> = if *tip { (0..hs.len()).collect() } else { (0..hs.len()).rev().collect() };
                        for p in order {
                            if left <= 0 {
                                break;
                            }
                            let take = hs[p].min(left);
                            left -= take;
                            hs[p] -= take;
                        }
                        break;
                    }
                    yy += d;
                }
                let mut yy = y;
                for (i, (_, sp)) in layers.iter().enumerate() {
                    for _ in 0..hs[i] {
                        let s = self.pick(w, sp, r, x, yy, z);
                        w.set(x, yy, z, s);
                        yy += d;
                    }
                }
                true
            }
            Conf::Tree(t) => self.tree(w, r, t, x, y, z),
            Conf::Freeze => false,
            Conf::MonsterRoom { no_replace, ids, chest } => self.monster_room(w, r, *no_replace, *ids, *chest, x, y, z),
            Conf::Seagrass(prob) => {
                let i = r.next_int_bound(8) - r.next_int_bound(8);
                let j = r.next_int_bound(8) - r.next_int_bound(8);
                let (xx, zz) = (x + i, z + j);
                let k = w.height(&Hm::OceanFloor, xx, zz);
                if !self.cls.water[w.get(xx, k, zz) as usize] {
                    return false;
                }
                let tall = r.next_double() < *prob;
                let s = if tall { self.tall_seagrass } else { self.seagrass };
                if !self.survives(w, s, xx, k, zz) {
                    return false;
                }
                if tall {
                    if let Some(up) = self.cls.upper[s as usize] {
                        if self.cls.water[w.get(xx, k + 1, zz) as usize] {
                            w.set(xx, k, zz, s);
                            w.set(xx, k + 1, zz, up);
                        }
                    }
                } else {
                    w.set(xx, k, zz, s);
                }
                true
            }
            Conf::Kelp => {
                let k = w.height(&Hm::OceanFloor, x, z);
                if !self.cls.water[w.get(x, k, z) as usize] {
                    return false;
                }
                let (kelp, plant) = (self.kelp, self.kelp_plant);
                // 統合版の kelp_feature（中身はプログラム）は Java より長い: BDS の柱の長さは 2〜14 がほぼ平らで平均 8.3（Java は 2〜11）
                let l = 1 + r.next_int_bound(13);
                let mut yy = k;
                for m in 0..=l {
                    if self.cls.water[w.get(x, yy, z) as usize] && self.cls.water[w.get(x, yy + 1, z) as usize] && self.survives(w, plant, x, yy, z) {
                        if m == l {
                            r.next_int_bound(4);
                            w.set(x, yy, z, kelp);
                        } else {
                            w.set(x, yy, z, plant);
                        }
                    } else {
                        if m > 0 && !self.cls.kelp[w.get(x, yy - 2, z) as usize] {
                            r.next_int_bound(4);
                            w.set(x, yy - 1, z, kelp);
                        }
                        break;
                    }
                    yy += 1;
                }
                true
            }
            Conf::Disk { state, target, radius, half } => {
                let rr = radius.sample(r);
                let mut any = false;
                for xx in x - rr..=x + rr {
                    for zz in z - rr..=z + rr {
                        let (dx, dz) = (xx - x, zz - z);
                        if dx * dx + dz * dz > rr * rr {
                            continue;
                        }
                        for yy in (y - half..=y + half).rev() {
                            if self.test(w, target, xx, yy, zz, r) {
                                let s = self.pick(w, state, r, xx, yy, zz);
                                w.set(xx, yy, zz, s);
                                any = true;
                            }
                        }
                    }
                }
                any
            }
            Conf::Vines => {
                if !self.cls.air[w.get(x, y, z) as usize] {
                    return false;
                }
                // Direction.values() の順（DOWN は除く）: UP NORTH SOUTH WEST EAST
                for (d, (dx, dy, dz)) in [(4usize, (0, 1, 0)), (0, (0, 0, -1)), (2, (0, 0, 1)), (3, (-1, 0, 0)), (1, (1, 0, 0))] {
                    if self.cls.motion[w.get(x + dx, y + dy, z + dz) as usize] {
                        w.set(x, y, z, self.vine[d]);
                        return true;
                    }
                }
                false
            }
            Conf::VegPatch(v) => self.veg_patch(w, r, v, top, (x, y, z), depth),
            Conf::Spring { state, below, rock, hole, valid } => {
                let ok = |w: &Region, dx: i32, dy: i32, dz: i32| self.sets[*valid].get(w.get(x + dx, y + dy, z + dz) as usize).copied().unwrap_or(false);
                let air = |w: &Region, dx: i32, dy: i32, dz: i32| self.cls.air[w.get(x + dx, y + dy, z + dz) as usize];
                if !ok(w, 0, 1, 0) || (*below && !ok(w, 0, -1, 0)) {
                    return false;
                }
                if !air(w, 0, 0, 0) && !ok(w, 0, 0, 0) {
                    return false;
                }
                let sides = [(-1, 0, 0), (1, 0, 0), (0, 0, -1), (0, 0, 1), (0, -1, 0)];
                let rc = sides.iter().filter(|&&(a, b, c)| ok(w, a, b, c)).count() as i32;
                let hc = sides.iter().filter(|&&(a, b, c)| air(w, a, b, c)).count() as i32;
                if rc == *rock && hc == *hole {
                    w.set(x, y, z, *state);
                    return true;
                }
                false
            }
            Conf::Multiface(m) => self.multiface(w, r, m, x, y, z),
            Conf::Geode(g) => self.geode(w, r, g, x, y, z),
            Conf::RandNeighbor { block, accepted, attempts, can, xz, y: yo } => {
                let s = self.pick(w, block, r, x, y, z);
                w.set(x, y, z, s);
                let n = attempts.sample(r);
                const D: [(i32, i32, i32); 6] = [(0, -1, 0), (0, 1, 0), (0, 0, -1), (0, 0, 1), (-1, 0, 0), (1, 0, 0)];
                for _ in 0..n {
                    let (px, py, pz) = (x + xz.sample(r), y + yo.sample(r), z + xz.sample(r));
                    if self.test(w, can, px, py, pz, r) {
                        let mut k = 0;
                        for (dx, dy, dz) in D {
                            if self.is(w, *accepted, px + dx, py + dy, pz + dz) {
                                k += 1;
                            }
                            if k > 1 {
                                break;
                            }
                        }
                        if k == 1 {
                            let s = self.pick(w, block, r, px, py, pz);
                            w.set(px, py, pz, s);
                        }
                    }
                }
                true
            }
            Conf::BlockPile(sp, path) => {
                if y < w.min_y + 5 {
                    return false;
                }
                let xr = 2 + r.next_int_bound(2);
                let zr = 2 + r.next_int_bound(2);
                // betweenClosed: x がいちばん速く、次に y、最後に z
                for bz in z - zr..=z + zr {
                    for by in y..=y + 1 {
                        for bx in x - xr..=x + xr {
                            let (xd, zd) = (x - bx, z - bz);
                            let a = r.next_float();
                            let b = r.next_float();
                            let go = (xd * xd + zd * zd) as f32 <= a * 10.0 - b * 6.0 || r.next_float() < 0.031;
                            if go && self.cls.air[w.get(bx, by, bz) as usize] {
                                let below = w.get(bx, by - 1, bz);
                                let ok = if below == *path { r.next_bool() } else { self.cls.sturdy[below as usize] };
                                if ok {
                                    let st = self.pick(w, sp, r, bx, by, bz);
                                    w.set(bx, by, bz, st);
                                }
                            }
                        }
                    }
                }
                true
            }
            Conf::Sequence(list) => {
                for &f in list {
                    if !self.place(w, r, f, top, (x, y, z), depth + 1) {
                        return false;
                    }
                }
                true
            }
            Conf::Sculk(cfg) => self.sculk.patch(cfg, w as &mut dyn super::structure::Level, r, [x, y, z]),
            Conf::BonusChest => self.bonus_chest(w, r, x, z),
            Conf::Overlay(list) => {
                let mut any = false;
                for &f in list {
                    any |= self.place(w, r, f, top, (x, y, z), depth + 1);
                }
                any
            }
            Conf::Pillar { block, can, up, chance, cap } => {
                let dy = if *up { 1 } else { -1 };
                let mut py = y;
                while self.test(w, can, x, py, z, r) && r.next_float() < *chance && py >= self.min_y && py < self.min_y + self.height {
                    let s = self.pick(w, block, r, x, py, z);
                    w.set(x, py, z, s);
                    py += dy;
                }
                py -= dy;
                if let Some(c) = cap {
                    self.place(w, r, *c, top, (x, py, z), depth + 1);
                }
                true
            }
            Conf::Patchy { block, through, size, maxh } => {
                let sz = size.sample(r);
                let bound = sz * sz + 1;
                for dx in -sz..=sz {
                    for dz in -sz..=sz {
                        let pr = dx.abs() * dz.abs();
                        if r.next_int_bound(bound) < bound - pr {
                            let (px, pz) = (x + dx, z + dz);
                            let mut py = y;
                            let mut drop = *maxh;
                            while self.test(w, through, px, py - 1, pz, r) {
                                py -= 1;
                                drop -= 1;
                                if drop <= 0 {
                                    break;
                                }
                            }
                            let s = self.pick(w, block, r, px, py, pz);
                            if s != NONE {
                                w.set(px, py, pz, s);
                            }
                        }
                    }
                }
                true
            }
            Conf::Stepped(c) => self.stepped(w, r, c, x, y, z),
            Conf::WeightedSel(list, total) => {
                if *total <= 0 {
                    return false;
                }
                let mut k = r.next_int_bound(*total);
                for (f, wt) in list {
                    k -= wt;
                    if k < 0 {
                        return self.place(w, r, *f, top, (x, y, z), depth + 1);
                    }
                }
                false
            }
            Conf::Delta { contents, rim, rim_size, size, cannot } => self.delta(w, r, *contents, *rim, rim_size, size, *cannot, x, y, z),
            Conf::Blobs { target, state, radius } => {
                let mut cy = y.clamp(self.min_y + 1, self.min_y + self.height - 1);
                let tname = w.ow.reg.name(*target).to_string();
                let is_t = |w: &Region, px: i32, py: i32, pz: i32| w.ow.reg.name(w.get(px, py, pz)) == tname;
                while cy > self.min_y + 1 && !is_t(w, x, cy, z) {
                    cy -= 1;
                }
                if cy <= self.min_y + 1 {
                    return false;
                }
                let (rx, ry, rz) = (radius.sample(r), radius.sample(r), radius.sample(r));
                let lim = rx.max(ry).max(rz);
                let mut any = false;
                for (dx, dy, dz) in manhattan_box(rx, ry, rz, lim) {
                    if is_t(w, x + dx, cy + dy, z + dz) {
                        w.set(x + dx, cy + dy, z + dz, *state);
                        any = true;
                    }
                }
                any
            }
            Conf::Fungus(f) => self.fungus(w, r, f, x, y, z),
            Conf::EndSpike { obsidian, bars, bedrock, fire } => {
                for (cx, cz, rad, h, guarded) in end_spikes(self.seed) {
                    if cx >> 4 != x >> 4 || cz >> 4 != z >> 4 {
                        continue;
                    }
                    for px in cx - rad..=cx + rad {
                        for pz in cz - rad..=cz + rad {
                            let d2 = ((px - cx) * (px - cx) + (pz - cz) * (pz - cz)) as i64;
                            for py in self.min_y..=h + 10 {
                                if d2 <= (rad * rad + 1) as i64 && py < h {
                                    w.set(px, py, pz, *obsidian);
                                } else if py > 65 {
                                    w.set(px, py, pz, AIR);
                                }
                            }
                        }
                    }
                    if guarded {
                        for dx in -2..=2i32 {
                            for dz in -2..=2i32 {
                                for dy in 0..=3 {
                                    if dx.abs() == 2 || dz.abs() == 2 || dy == 3 {
                                        w.set(cx + dx, h + dy, cz + dz, *bars);
                                    }
                                }
                            }
                        }
                    }
                    // 水晶（エンティティ）はまだ出さない。下の岩盤と火だけ
                    w.set(cx, h, cz, *bedrock);
                    w.set(cx, h + 1, cz, *fire);
                }
                true
            }
            Conf::EndGateway { gateway, bedrock } => {
                for px in x - 1..=x + 1 {
                    for py in y - 2..=y + 2 {
                        for pz in z - 1..=z + 1 {
                            let (sx, sy, sz) = (px == x, py == y, pz == z);
                            let end = (py - y).abs() == 2;
                            let b = if sx && sy && sz {
                                *gateway
                            } else if sy {
                                AIR
                            } else if (end && sx && sz) || ((sx || sz) && !end) {
                                *bedrock
                            } else {
                                AIR
                            };
                            w.set(px, py, pz, b);
                        }
                    }
                }
                true
            }
            Conf::Chorus { plant, flower, support, plants } => {
                if self.cls.air[w.get(x, y, z) as usize] && self.is(w, *support, x, y - 1, z) {
                    w.set(x, y, z, *plant);
                    self.chorus(w, r, *plant, *flower, (x, y, z), (x, y, z), 8, 0);
                    // 統合版 26.70 の茎は 6 方向のつながりを状態で持つ（無いと玉が切れて見える）
                    let is_plant = |b: u16| b == *plant || plants.contains(&b);
                    for px in x - 8..=x + 8 {
                        for pz in z - 8..=z + 8 {
                            for py in y..y + 40 {
                                if !is_plant(w.get(px, py, pz)) {
                                    continue;
                                }
                                let c = |dx: i32, dy: i32, dz: i32| {
                                    let b = w.get(px + dx, py + dy, pz + dz);
                                    is_plant(b) || b == *flower || (dy < 0 && self.is(w, *support, px, py - 1, pz))
                                };
                                let m = [(0, -1, 0), (0, 1, 0), (0, 0, -1), (0, 0, 1), (-1, 0, 0), (1, 0, 0)].iter().enumerate().fold(0usize, |m, (i, &(dx, dy, dz))| if c(dx, dy, dz) { m | 1 << i } else { m });
                                w.set(px, py, pz, plants[m]);
                            }
                        }
                    }
                    true
                } else {
                    false
                }
            }
            Conf::EndIsland(stone) => {
                let mut size = r.next_int_bound(3) as f32 + 4.0;
                let mut dy = 0;
                while size > 0.5 {
                    for dx in size.floor() as i32 * -1..=size.ceil() as i32 {
                        let _ = dx;
                    }
                    let (lo, hi) = ((-size).floor() as i32, size.ceil() as i32);
                    for dx in lo..=hi {
                        for dz in lo..=hi {
                            if ((dx * dx + dz * dz) as f32) <= (size + 1.0) * (size + 1.0) {
                                w.set(x + dx, y + dy, z + dz, *stone);
                            }
                        }
                    }
                    size -= r.next_int_bound(2) as f32 + 0.5;
                    dy -= 1;
                }
                true
            }
            Conf::EndPlatform(obs) => {
                for dz in -2..=2 {
                    for dx in -2..=2 {
                        for dy in -1..3 {
                            w.set(x + dx, y + dy, z + dz, if dy == -1 { *obs } else { AIR });
                        }
                    }
                }
                true
            }
            Conf::Fossil(f) => self.fossil(w, r, f, x, y, z),
            Conf::Pointed { d, taller, spread, r2, r3 } => self.pointed(w, r, d, *taller, *spread, *r2, *r3, x, y, z),
            Conf::DripCluster(c) => self.drip_cluster(w, r, c, x, y, z),
            Conf::LargeDrip(c) => self.large_drip(w, r, c, x, y, z),
            Conf::Lake { fluid, barrier, no_replace, no_barrier } => self.lake(w, r, fluid, barrier, *no_replace, *no_barrier, x, y, z),
            Conf::More(m) => self.place_more(w, r, m, top, (x, y, z), depth),
            Conf::Nothing => false,
        }
    }

    // ---- ヒカリゴケ（MultifaceGrowthFeature。広がりは省く） ----

    #[allow(clippy::too_many_arguments)]
    fn multiface(&self, w: &mut Region, r: &mut Wg, m: &Multiface, x: i32, y: i32, z: i32) -> bool {
        let air_or_water = |w: &Region, x: i32, y: i32, z: i32| {
            let b = w.get(x, y, z) as usize;
            self.cls.air[b] || self.cls.water[b]
        };
        if !air_or_water(w, x, y, z) {
            return false;
        }
        // placeGrowthIfPossible: 並びの順に、隣が can_be_placed_on の面へ（getStateForPlacement が無理なら諦める）
        let try_place = |w: &mut Region, r: &mut Wg, p: (i32, i32, i32), list: &[usize]| -> bool {
            for &d in list {
                let (dx, dy, dz) = MF_D[d];
                if self.sets[m.on].get(w.get(p.0 + dx, p.1 + dy, p.2 + dz) as usize).copied().unwrap_or(false) {
                    let Some(s) = self.mf_state_for(w, m, p, d) else { return false };
                    w.set(p.0, p.1, p.2, s);
                    if r.next_float() < m.spread {
                        self.mf_spread(w, r, m, p, d);
                    }
                    return true;
                }
            }
            false
        };
        let mut list = m.dirs.clone();
        shuffle(&mut list, r);
        if try_place(w, r, (x, y, z), &list) {
            return true;
        }
        for &sd in &list {
            let mut l2: Vec<usize> = m.dirs.iter().copied().filter(|&d| d != sd ^ 1).collect();
            shuffle(&mut l2, r);
            // Java はここで毎回 origin + 向き（1 歩）を見る
            let (dx, dy, dz) = MF_D[sd];
            let p = (x + dx, y + dy, z + dz);
            for _ in 0..m.range {
                let b = w.get(p.0, p.1, p.2);
                if !air_or_water(w, p.0, p.1, p.2) && w.ow.reg.name(b) != m.name {
                    break;
                }
                if try_place(w, r, p, &l2) {
                    return true;
                }
            }
        }
        false
    }

    /// その状態の面の組（同じブロックでなければ None）
    fn mf_mask(&self, w: &Region, m: &Multiface, b: u16) -> Option<u32> {
        let reg = &w.ow.reg;
        if reg.name(b) != m.name {
            return None;
        }
        Some(["down", "up", "north", "south", "west", "east"].iter().enumerate().fold(0, |a, (i, f)| if reg.prop(b, f) == Some("true") { a | 1 << i } else { a }))
    }

    /// MultifaceBlock.getStateForPlacement: その面がまだ無く、隣の面が丸ごとなら、今の状態（同じブロック・水・空）に面を足したもの
    fn mf_state_for(&self, w: &Region, m: &Multiface, p: (i32, i32, i32), d: usize) -> Option<u16> {
        let old = w.get(p.0, p.1, p.2);
        let mask = self.mf_mask(w, m, old);
        if mask.is_some_and(|k| k >> d & 1 == 1) {
            return None;
        }
        let (dx, dy, dz) = MF_D[d];
        if !self.cls.sturdy[w.get(p.0 + dx, p.1 + dy, p.2 + dz) as usize] {
            return None;
        }
        let base = match mask {
            Some(k) => k | if w.ow.reg.prop(old, "waterlogged") == Some("true") { 64 } else { 0 },
            None if self.cls.water[old as usize] => 64,
            None => 0,
        };
        Some(m.states[(base | 1 << d) as usize])
    }

    /// MultifaceSpreader.spreadFromFaceTowardRandomDirection（Direction.allShuffled の順に、同じ位置・同じ面・回り込みの順で最初に置けた所）
    fn mf_spread(&self, w: &mut Region, r: &mut Wg, m: &Multiface, p: (i32, i32, i32), from: usize) {
        let mut dirs = [0usize, 1, 2, 3, 4, 5];
        shuffle(&mut dirs, r);
        let add = |a: (i32, i32, i32), d: usize| (a.0 + MF_D[d].0, a.1 + MF_D[d].1, a.2 + MF_D[d].2);
        for sd in dirs {
            if sd / 2 == from / 2 {
                continue;
            }
            // 広げる元: スカルクの脈は自分以外も元になれる（isOtherBlockValidAsSource）が、ここでは置いたばかりの脈なので
            // どちらも「from の面があり、sd の面が無い」
            let cur = self.mf_mask(w, m, w.get(p.0, p.1, p.2)).unwrap_or(0);
            if cur >> from & 1 == 0 || cur >> sd & 1 == 1 {
                continue;
            }
            for (q, face) in [(p, sd), (add(p, sd), from), (add(add(p, sd), from), sd ^ 1)] {
                if self.mf_can_spread_into(w, m, p, q, face) {
                    if let Some(s) = self.mf_state_for(w, m, q, face) {
                        w.set(q.0, q.1, q.2, s);
                        return;
                    }
                    break;
                }
            }
        }
    }

    /// SpreadConfig.canSpreadInto（stateCanBeReplaced と isValidStateForPlacement）
    fn mf_can_spread_into(&self, w: &Region, m: &Multiface, src: (i32, i32, i32), q: (i32, i32, i32), face: usize) -> bool {
        let old = w.get(q.0, q.1, q.2);
        let reg = &w.ow.reg;
        let ob = old as usize;
        let same = reg.name(old) == m.name;
        let default_ok = self.cls.air[ob] || same || self.cls.water[ob];
        let ok = if m.sculk {
            let (dx, dy, dz) = MF_D[face];
            let against = reg.name(w.get(q.0 + dx, q.1 + dy, q.2 + dz));
            if against == "minecraft:sculk" || against == "minecraft:sculk_catalyst" || against == "minecraft:moving_piston" {
                false
            } else if (src.0 - q.0).abs() + (src.1 - q.1).abs() + (src.2 - q.2).abs() == 2 && self.cls.sturdy[w.get(src.0 - dx, src.1 - dy, src.2 - dz) as usize] {
                false
            } else if self.cls.lava[ob] || reg.name(old).ends_with("fire") {
                false
            } else {
                self.cls.replaceable[ob] || default_ok
            }
        } else {
            default_ok
        };
        ok && self.mf_state_for(w, m, q, face).is_some()
    }

    // ---- 鍾乳石（PointedDripstone・DripstoneCluster・LargeDripstone、1.21.11） ----

    fn is(&self, w: &Region, set: usize, x: i32, y: i32, z: i32) -> bool {
        self.sets[set].get(w.get(x, y, z) as usize).copied().unwrap_or(false)
    }
    fn empty_or_water(&self, w: &Region, x: i32, y: i32, z: i32) -> bool {
        let b = w.get(x, y, z) as usize;
        self.cls.air[b] || self.cls.water[b]
    }
    fn drip_base(&self, w: &Region, d: &Drip, x: i32, y: i32, z: i32) -> bool {
        w.get(x, y, z) == d.block || self.is(w, d.rep, x, y, z)
    }
    fn place_base(&self, w: &mut Region, d: &Drip, x: i32, y: i32, z: i32) -> bool {
        if self.is(w, d.rep, x, y, z) {
            w.set(x, y, z, d.block);
            true
        } else {
            false
        }
    }
    /// growPointedDripstone: (x,y,z) から up（true=上向き）へ高さ h の鍾乳石
    #[allow(clippy::too_many_arguments)]
    fn grow_drip(&self, w: &mut Region, d: &Drip, x: i32, y: i32, z: i32, up: bool, h: i32, merge: bool) {
        let dy = if up { 1 } else { -1 };
        if !self.drip_base(w, d, x, y - dy, z) {
            return;
        }
        let p = &d.pointed[if up { 0 } else { 1 }];
        let mut list: Vec<u16> = vec![];
        if h >= 3 {
            list.push(p[4]);
            for _ in 0..h - 3 {
                list.push(p[3]);
            }
        }
        if h >= 2 {
            list.push(p[2]);
        }
        if h >= 1 {
            list.push(if merge { p[0] } else { p[1] });
        }
        // 根元（いちばん最初の 1 つ）を attached に（つらら）
        if let (Some(att), Some(first)) = (&d.att, list.first_mut()) {
            if let Some(k) = p.iter().position(|x| x == first) {
                *first = att[if up { 0 } else { 1 }][k];
            }
        }
        let mut cy = y;
        for s in list {
            let mut s = s;
            if self.cls.water[w.get(x, cy, z) as usize] {
                if let Some(wl) = self.waterlogged_of(w, s) {
                    s = wl;
                }
            }
            w.set(x, cy, z, s);
            cy += dy;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn pointed(&self, w: &mut Region, r: &mut Wg, d: &Drip, taller: f32, spread: f32, r2: f32, r3: f32, x: i32, y: i32, z: i32) -> bool {
        let above = self.drip_base(w, d, x, y + 1, z);
        let below = self.drip_base(w, d, x, y - 1, z);
        let up = if above && below {
            !r.next_bool()
        } else if above {
            false
        } else if below {
            true
        } else {
            return false;
        };
        // 根元（先の反対側）に滴石ブロックを散らす
        let ry = if up { y - 1 } else { y + 1 };
        self.place_base(w, d, x, ry, z);
        // Direction.values(): 下 上 北 南 西 東
        const D: [(i32, i32, i32); 6] = [(0, -1, 0), (0, 1, 0), (0, 0, -1), (0, 0, 1), (-1, 0, 0), (1, 0, 0)];
        for (hx, hz) in [(0, -1), (1, 0), (0, 1), (-1, 0)] {
            if r.next_float() > spread {
                continue;
            }
            let p1 = (x + hx, ry, z + hz);
            self.place_base(w, d, p1.0, p1.1, p1.2);
            if r.next_float() > r2 {
                continue;
            }
            let o = D[r.next_int_bound(6) as usize];
            let p2 = (p1.0 + o.0, p1.1 + o.1, p1.2 + o.2);
            self.place_base(w, d, p2.0, p2.1, p2.2);
            if r.next_float() > r3 {
                continue;
            }
            let o = D[r.next_int_bound(6) as usize];
            self.place_base(w, d, p2.0 + o.0, p2.1 + o.1, p2.2 + o.2);
        }
        let ty = if up { y + 1 } else { y - 1 };
        let h = if r.next_float() < taller && self.empty_or_water(w, x, ty, z) { 2 } else { 1 };
        self.grow_drip(w, d, x, y, z, up, h, false);
        true
    }

    /// Column.scan: (床, 天井)
    #[allow(clippy::too_many_arguments)]
    /// column_scan の、水の中は通らない版（allow_water_placement: false）
    fn column_scan_air(&self, w: &Region, x: i32, y: i32, z: i32, range: i32, edge: &dyn Fn(&Region, i32, i32, i32) -> bool) -> Option<(Option<i32>, Option<i32>)> {
        let air = |w: &Region, yy: i32| self.cls.air[w.get(x, yy, z) as usize];
        if !air(w, y) {
            return None;
        }
        let scan = |dy: i32| {
            let mut cy = y;
            let mut i = 1;
            while i < range && air(w, cy) {
                cy += dy;
                i += 1;
            }
            if edge(w, x, cy, z) { Some(cy) } else { None }
        };
        let ceil = scan(1);
        let floor = scan(-1);
        Some((floor, ceil))
    }

    fn column_scan(&self, w: &Region, x: i32, y: i32, z: i32, range: i32, edge: &dyn Fn(&Region, i32, i32, i32) -> bool) -> Option<(Option<i32>, Option<i32>)> {
        if !self.empty_or_water(w, x, y, z) {
            return None;
        }
        let scan = |dy: i32| {
            let mut cy = y;
            let mut i = 1;
            while i < range && self.empty_or_water(w, x, cy, z) {
                cy += dy;
                i += 1;
            }
            if edge(w, x, cy, z) { Some(cy) } else { None }
        };
        let ceil = scan(1);
        let floor = scan(-1);
        Some((floor, ceil))
    }

    fn drip_cluster(&self, w: &mut Region, r: &mut Wg, c: &DripCluster, x: i32, y: i32, z: i32) -> bool {
        if !self.empty_or_water(w, x, y, z) {
            return false;
        }
        let height = c.height.sample(r);
        let wet = c.wetness.sample(r);
        let density = c.density.sample(r);
        let xr = c.radius.sample(r);
        let zr = c.radius.sample(r);
        let d = &c.d;
        let nonempty = |w: &Region, x: i32, y: i32, z: i32| !self.empty_or_water(w, x, y, z);
        for dx in -xr..=xr {
            for dz in -zr..=zr {
                let edge_d = (xr - dx.abs()).min(zr - dz.abs());
                let chance = super::noise::clamped_map(edge_d as f64, 0.0, c.edge_max as f64, c.chance_max as f64, 1.0);
                let (px, pz) = (x + dx, z + dz);
                let can_place = |w: &Region, yy: i32| if c.water { self.empty_or_water(w, px, yy, pz) } else { self.cls.air[w.get(px, yy, pz) as usize] };
                if !can_place(w, y) {
                    continue;
                }
                let Some((floor_s, ceil_s)) = (if c.water { self.column_scan(w, px, y, pz, c.range, &nonempty) } else { self.column_scan_air(w, px, y, pz, c.range, &nonempty) }) else { continue };
                // 見つけた柱の高さ（26.4 の getMaxHeightForThisColumn 用）
                let scanned_h = match (ceil_s, floor_s) {
                    (Some(cy), Some(fy)) => Some(cy - fy - 1),
                    _ => None,
                };
                let floor0 = if c.mode != 2 { floor_s } else { None };
                let ceil = if c.mode != 1 { ceil_s } else { None };
                if floor0.is_none() && ceil.is_none() {
                    continue;
                }
                let max_h = |cluster: i32| match scanned_h {
                    Some(h) if c.mode != 0 => cluster.min(h),
                    _ => cluster,
                };
                let want_pool = r.next_float() < wet;
                let mut floor = floor0;
                if let Some(fy) = floor0 {
                    if want_pool && self.can_pool(w, d, px, fy, pz) {
                        floor = Some(fy - 1);
                        w.set(px, fy, pz, WATER);
                    }
                }
                let lava = |w: &Region, yy: i32| self.cls.lava[w.get(px, yy, pz) as usize];
                let drip_h = |r: &mut Wg, max: i32| -> i32 {
                    if r.next_float() > density {
                        return 0;
                    }
                    let dist = dx.abs() + dz.abs();
                    let mean = super::noise::clamped_map(dist as f64, 0.0, c.center_max as f64, max as f64 / 2.0, 0.0) as f32;
                    (mean + gaussian(r) as f32 * c.dev as f32).clamp(0.0, max as f32) as i32
                };
                let want_down = r.next_double() < chance;
                let down_h = match ceil {
                    Some(cy) if want_down && !lava(w, cy) => {
                        let t = c.thick.sample(r);
                        for i in 0..t {
                            if !self.place_base(w, d, px, cy + i, pz) {
                                break;
                            }
                        }
                        let max = match floor {
                            Some(fy) if c.mode == 0 => height.min(cy - fy),
                            _ => max_h(height),
                        };
                        drip_h(r, max)
                    }
                    _ => 0,
                };
                let want_up = r.next_double() < chance;
                let up_h = match floor {
                    Some(fy) if want_up && !lava(w, fy) => {
                        let t = c.thick.sample(r);
                        for i in 0..t {
                            if !self.place_base(w, d, px, fy - i, pz) {
                                break;
                            }
                        }
                        if ceil.is_some() { (down_h + r.next_int_bound(2 * c.max_diff + 1) - c.max_diff).max(0) } else { drip_h(r, max_h(height)) }
                    }
                    _ => 0,
                };
                let (mut ah_down, mut ah_up) = (down_h, up_h);
                if let (Some(cy), Some(fy)) = (ceil, floor) {
                    if cy - down_h <= fy + up_h {
                        let lo = (cy - down_h).max(fy + 1);
                        let hi = (fy + up_h).min(cy - 1);
                        let bottom = lo + r.next_int_bound((hi + 1 - lo + 1).max(1));
                        ah_down = cy - bottom;
                        ah_up = bottom - 1 - fy;
                    }
                }
                // 26.4 の getAvailableSpeleothemHeight: 置ける所が続くぶんだけ
                let avail = |w: &Region, from: i32, dy: i32, want: i32| {
                    let mut n = 0;
                    while n < want && can_place(w, from + dy * n) {
                        n += 1;
                    }
                    n
                };
                if let Some(cy) = ceil {
                    ah_down = avail(w, cy - 1, -1, ah_down);
                }
                if let Some(fy) = floor {
                    ah_up = avail(w, fy + 1, 1, ah_up);
                }
                let col_h = match (ceil, floor) {
                    (Some(cy), Some(fy)) => Some(cy - fy - 1),
                    _ => None,
                };
                let merge = r.next_bool() && ah_down > 0 && ah_up > 0 && col_h == Some(ah_down + ah_up);
                if let Some(cy) = ceil {
                    self.grow_drip(w, d, px, cy - 1, pz, false, ah_down, merge);
                }
                if let Some(fy) = floor {
                    self.grow_drip(w, d, px, fy + 1, pz, true, ah_up, merge);
                }
            }
        }
        true
    }

    fn can_pool(&self, w: &Region, d: &Drip, x: i32, y: i32, z: i32) -> bool {
        let b = w.get(x, y, z);
        if self.cls.water[b as usize] || b == d.block || d.pointed.iter().flatten().any(|&p| p == b) || self.cls.water[w.get(x, y + 1, z) as usize] {
            return false;
        }
        let ok = |dx: i32, dy: i32, dz: i32| self.is(w, d.stone, x + dx, y + dy, z + dz) || self.cls.water[w.get(x + dx, y + dy, z + dz) as usize];
        ok(0, 0, -1) && ok(1, 0, 0) && ok(0, 0, 1) && ok(-1, 0, 0) && ok(0, -1, 0)
    }

    fn large_drip(&self, w: &mut Region, r: &mut Wg, c: &LargeDrip, x: i32, y: i32, z: i32) -> bool {
        if !self.empty_or_water(w, x, y, z) {
            return false;
        }
        let d = &c.d;
        let edge = |w: &Region, x: i32, y: i32, z: i32| self.drip_base(w, d, x, y, z) || self.cls.lava[w.get(x, y, z) as usize];
        let Some((Some(floor), Some(ceil))) = self.column_scan(w, x, y, z, c.range, &edge) else { return false };
        let ch = ceil - floor - 1;
        if ch < 4 {
            return false;
        }
        let maxr = ((ch as f32 * c.ratio) as i32).clamp(c.rmin, c.rmax);
        let radius = c.rmin + r.next_int_bound(maxr - c.rmin + 1);
        // (根元, 上向き, 半径, 丸み, 高さの倍率)
        let mut down = ((x, ceil - 1, z), false, radius, c.blunt_down.sample(r) as f64, c.scale.sample(r) as f64);
        let mut up = ((x, floor + 1, z), true, radius, c.blunt_up.sample(r) as f64, c.scale.sample(r) as f64);
        let suit = |s: &((i32, i32, i32), bool, i32, f64, f64)| s.2 >= c.wind_r && s.3 >= c.wind_b as f64;
        let wind = if suit(&down) && suit(&up) {
            let sp = c.wind.sample(r);
            let dir = r.next_float() * std::f32::consts::PI;
            Some((y, mth_cos(dir as f64) as f64 * sp as f64, mth_sin(dir as f64) as f64 * sp as f64, 16 - radius))
        } else {
            None
        };
        let off = |(px, py, pz): (i32, i32, i32)| -> (i32, i32, i32) {
            match wind {
                None => (px, py, pz),
                Some((oy, wx, wz, m)) => {
                    let dy = (oy - py) as f64;
                    (px + ((wx * dy).floor() as i32).clamp(-m, m), py, pz + ((wz * dy).floor() as i32).clamp(-m, m))
                }
            }
        };
        let hgt = |rad: f64, radius: i32, scale: f64, blunt: f64| -> i32 {
            let rr = rad.max(blunt);
            let q = rr / radius as f64 * 0.384;
            let h = scale * (0.75 * q.powf(4.0 / 3.0) - q.powf(2.0 / 3.0) - q.ln() / 3.0);
            (h.max(0.0) / 0.384 * radius as f64) as i32
        };
        let ewl = |w: &Region, x: i32, y: i32, z: i32| {
            let b = w.get(x, y, z) as usize;
            self.cls.air[b] || self.cls.water[b] || self.cls.lava[b]
        };
        let embedded = |w: &Region, (cx, cy, cz): (i32, i32, i32), rad: i32| -> bool {
            if ewl(w, cx, cy, cz) {
                return false;
            }
            let inc = 6.0f32 / rad as f32;
            let mut a = 0.0f32;
            while a < std::f32::consts::PI * 2.0 {
                let dx = (mth_cos(a as f64) * rad as f32) as i32;
                let dz = (mth_sin(a as f64) * rad as f32) as i32;
                if ewl(w, cx + dx, cy, cz + dz) {
                    return false;
                }
                a += inc;
            }
            true
        };
        let mut place = [false; 2];
        for (k, s) in [&mut down, &mut up].into_iter().enumerate() {
            while s.2 > 1 {
                let mut root = s.0;
                let tries = 10.min(hgt(0.0, s.2, s.4, s.3));
                let mut found = false;
                let mut stop = false;
                for _ in 0..tries {
                    if self.cls.lava[w.get(root.0, root.1, root.2) as usize] {
                        stop = true;
                        break;
                    }
                    if embedded(w, off(root), s.2) {
                        s.0 = root;
                        found = true;
                        break;
                    }
                    root.1 += if s.1 { -1 } else { 1 };
                }
                if stop {
                    break;
                }
                if found {
                    place[k] = true;
                    break;
                }
                s.2 /= 2;
            }
        }
        for (k, s) in [down, up].into_iter().enumerate() {
            if !place[k] {
                continue;
            }
            let ((rx, ry, rz), pu, rad, blunt, scale) = s;
            for dx in -rad..=rad {
                for dz in -rad..=rad {
                    let cr = ((dx * dx + dz * dz) as f32).sqrt();
                    if cr > rad as f32 {
                        continue;
                    }
                    let mut h = hgt(cr as f64, rad, scale, blunt);
                    if h <= 0 {
                        continue;
                    }
                    if r.next_float() < 0.2 {
                        h = (h as f32 * (r.next_float() * 0.2 + 0.8)) as i32;
                    }
                    let (px, pz) = (rx + dx, rz + dz);
                    let mut py = ry;
                    let mut out = false;
                    let max_y = if pu { w.height(&Hm::WorldSurface, px, pz) } else { i32::MAX };
                    let mut i = 0;
                    while i < h && py < max_y {
                        let (ax, ay, az) = off((px, py, pz));
                        if ewl(w, ax, ay, az) {
                            out = true;
                            w.set(ax, ay, az, d.block);
                        } else if out && self.is(w, d.stone, ax, ay, az) {
                            break;
                        }
                        py += if pu { 1 } else { -1 };
                        i += 1;
                    }
                }
            }
        }
        true
    }

    // ---- ネザー ----

    fn stepped(&self, w: &mut Region, r: &mut Wg, c: &Stepped, x: i32, y: i32, z: i32) -> bool {
        let can_at = |w: &Region, r: &mut Wg, px: i32, py: i32, pz: i32| -> bool {
            if !self.test(w, &c.can, px, py, pz, r) {
                return false;
            }
            let b = w.get(px, py - 1, pz) as usize;
            !self.cls.air[b] && !self.sets[c.cannot_on].get(b).copied().unwrap_or(false)
        };
        if !can_at(w, r, x, y, z) {
            return false;
        }
        let ch = c.height.sample(r);
        let reach = ch.min(c.reach.sample(r));
        let count = c.count.sample(r);
        let mut placed = false;
        let mut cols = vec![];
        for _ in 0..count {
            let px = x - reach + r.next_int_bound(2 * reach + 1);
            let _ = r.next_int_bound(1);
            let pz = z - reach + r.next_int_bound(2 * reach + 1);
            cols.push((px, pz));
        }
        for (px, pz) in cols {
            let left = ch - ((px - x).abs() + (pz - z).abs());
            if left < 0 {
                continue;
            }
            let cr = c.col_reach.sample(r);
            for qx in px - cr..=px + cr {
                for qz in pz - cr..=pz + cr {
                    let step = (qx - px).abs() + (qz - pz).abs();
                    let mut limit = step;
                    let mut cy = y;
                    let found = if self.test(w, &c.can, qx, cy, qz, r) {
                        // findSurface
                        let mut f = None;
                        while cy > self.min_y + 1 && limit > 0 {
                            limit -= 1;
                            if can_at(w, r, qx, cy, qz) {
                                f = Some(cy);
                                break;
                            }
                            cy -= 1;
                        }
                        f
                    } else {
                        // findAir
                        let mut f = None;
                        while cy < self.min_y + self.height && limit > 0 {
                            limit -= 1;
                            let b = w.get(qx, cy, qz) as usize;
                            if self.sets[c.cannot_on].get(b).copied().unwrap_or(false) {
                                break;
                            }
                            if self.cls.air[b] {
                                f = Some(cy);
                                break;
                            }
                            cy += 1;
                        }
                        f
                    };
                    let Some(mut cy) = found else { continue };
                    let mut n = left - step / 2;
                    while n >= 0 {
                        if self.test(w, &c.can, qx, cy, qz, r) {
                            let s = self.pick(w, &c.block, r, qx, cy, qz);
                            w.set(qx, cy, qz, s);
                            cy += 1;
                            placed = true;
                        } else {
                            if !self.test(w, &c.cont, qx, cy, qz, r) {
                                break;
                            }
                            cy += 1;
                        }
                        n -= 1;
                    }
                }
            }
        }
        placed
    }

    #[allow(clippy::too_many_arguments)]
    fn delta(&self, w: &mut Region, r: &mut Wg, contents: u16, rim: u16, rim_size: &IntP, size: &IntP, cannot: usize, x: i32, y: i32, z: i32) -> bool {
        let spawn_rim = r.next_double() < 0.9;
        let rx = if spawn_rim { rim_size.sample(r) } else { 0 };
        let rz = if spawn_rim { rim_size.sample(r) } else { 0 };
        let has_rim = spawn_rim && rx != 0 && rz != 0;
        let (sx, sz) = (size.sample(r), size.sample(r));
        let lim = sx.max(sz);
        let clear = |w: &Region, px: i32, py: i32, pz: i32| -> bool {
            let b = w.get(px, py, pz);
            if b == contents || self.is(w, cannot, px, py, pz) {
                return false;
            }
            const D: [(i32, i32, i32); 6] = [(0, -1, 0), (0, 1, 0), (0, 0, -1), (0, 0, 1), (-1, 0, 0), (1, 0, 0)];
            for (dx, dy, dz) in D {
                let air = self.cls.air[w.get(px + dx, py + dy, pz + dz) as usize];
                if (air && dy != 1) || (!air && dy == 1) {
                    return false;
                }
            }
            true
        };
        let mut any = false;
        for (dx, _, dz) in manhattan_box(sx, 0, sz, lim) {
            let (px, pz) = (x + dx, z + dz);
            if clear(w, px, y, pz) {
                if has_rim {
                    any = true;
                    w.set(px, y, pz, rim);
                }
                if clear(w, px + rx, y, pz + rz) {
                    any = true;
                    w.set(px + rx, y, pz + rz, contents);
                }
            }
        }
        any
    }

    fn fungus(&self, w: &mut Region, r: &mut Wg, f: &Fungus, x: i32, y: i32, z: i32) -> bool {
        if w.get(x, y - 1, z) != f.base && w.ow.reg.name(w.get(x, y - 1, z)) != w.ow.reg.name(f.base) {
            return false;
        }
        let mut th = 4 + r.next_int_bound(10);
        if r.next_int_bound(12) == 0 {
            th *= 2;
        }
        if !f.planted && y + th + 1 >= self.min_y + self.height {
            return false;
        }
        let huge = !f.planted && r.next_float() < 0.06;
        w.set(x, y, z, AIR);
        let repl = |w: &Region, r: &mut Wg, px: i32, py: i32, pz: i32, plants: bool| -> bool {
            let b = w.get(px, py, pz) as usize;
            self.cls.air[b] || self.cls.replaceable[b] || (plants && self.test(w, &f.repl, px, py, pz, r))
        };
        // 幹
        let sr: i32 = if huge { 1 } else { 0 };
        for dx in -sr..=sr {
            for dz in -sr..=sr {
                let corner = huge && dx.abs() == sr && dz.abs() == sr;
                for dy in 0..th {
                    if repl(w, r, x + dx, y + dy, z + dz, true) {
                        if corner {
                            if r.next_float() < 0.1 {
                                w.set(x + dx, y + dy, z + dz, f.stem);
                            }
                        } else {
                            w.set(x + dx, y + dy, z + dz, f.stem);
                        }
                    }
                }
            }
        }
        // 傘
        let vines = f.hat == f.wart;
        let hh = (r.next_int_bound(1 + th / 3) + 5).min(th);
        let hs = th - hh;
        for dy in hs..=th {
            let mut rad = if dy < th - r.next_int_bound(3) { 2 } else { 1 };
            if hh > 8 && dy < hs + 4 {
                rad = 3;
            }
            if huge {
                rad += 1;
            }
            for dx in -rad..=rad {
                for dz in -rad..=rad {
                    let ex = dx == -rad || dx == rad;
                    let ez = dz == -rad || dz == rad;
                    let inside = !ex && !ez && dy != th;
                    let corner = ex && ez;
                    let bottom = dy < hs + 3;
                    let (px, py, pz) = (x + dx, y + dy, z + dz);
                    if !repl(w, r, px, py, pz, false) {
                        continue;
                    }
                    if bottom {
                        if !inside {
                            if w.get(px, py - 1, pz) == f.hat {
                                w.set(px, py, pz, f.hat);
                            } else if r.next_float() < 0.15 {
                                w.set(px, py, pz, f.hat);
                                if vines && r.next_int_bound(11) == 0 {
                                    self.fungus_vines(w, r, f, px, py, pz);
                                }
                            }
                        }
                    } else {
                        let (dp, hp, vp) = if inside {
                            (0.1, 0.2, if vines { 0.1 } else { 0.0 })
                        } else if corner {
                            (0.01, 0.7, if vines { 0.083 } else { 0.0 })
                        } else {
                            (5.0e-4, 0.98, if vines { 0.07 } else { 0.0 })
                        };
                        if r.next_float() < dp {
                            w.set(px, py, pz, f.decor);
                        } else if r.next_float() < hp {
                            w.set(px, py, pz, f.hat);
                            if r.next_float() < vp {
                                self.fungus_vines(w, r, f, px, py, pz);
                            }
                        }
                    }
                }
            }
        }
        true
    }

    fn fungus_vines(&self, w: &mut Region, r: &mut Wg, f: &Fungus, x: i32, y: i32, z: i32) {
        let mut py = y - 1;
        if !self.cls.air[w.get(x, py, z) as usize] {
            return;
        }
        let mut goal = 1 + r.next_int_bound(5);
        if r.next_int_bound(7) == 0 {
            goal *= 2;
        }
        for h in 0..=goal {
            if self.cls.air[w.get(x, py, z) as usize] {
                if h == goal || !self.cls.air[w.get(x, py - 1, z) as usize] {
                    w.set(x, py, z, f.vine[r.next_int_bound(3) as usize]);
                    break;
                }
                w.set(x, py, z, f.vine_plant);
            }
            py -= 1;
        }
    }

    // ---- エンド ----

    #[allow(clippy::too_many_arguments)]
    fn chorus(&self, w: &mut Region, r: &mut Wg, plant: u16, flower: u16, cur: (i32, i32, i32), start: (i32, i32, i32), spread: i32, depth: i32) {
        let empty = |w: &Region, x: i32, y: i32, z: i32| self.cls.air[w.get(x, y, z) as usize];
        // Plane.HORIZONTAL: 北 東 南 西
        const H: [(i32, i32); 4] = [(0, -1), (1, 0), (0, 1), (-1, 0)];
        let all_empty = |w: &Region, x: i32, y: i32, z: i32, ignore: Option<usize>| H.iter().enumerate().all(|(i, &(dx, dz))| Some(i) == ignore || empty(w, x + dx, y, z + dz));
        let mut h = r.next_int_bound(4) + 1;
        if depth == 0 {
            h += 1;
        }
        for i in 0..h {
            let ty = cur.1 + i + 1;
            if !all_empty(w, cur.0, ty, cur.2, None) {
                return;
            }
            w.set(cur.0, ty, cur.2, plant);
            w.set(cur.0, ty - 1, cur.2, plant);
        }
        let mut placed = false;
        if depth < 4 {
            let mut stems = r.next_int_bound(4);
            if depth == 0 {
                stems += 1;
            }
            for _ in 0..stems {
                let d = r.next_int_bound(4) as usize;
                let (dx, dz) = H[d];
                let t = (cur.0 + dx, cur.1 + h, cur.2 + dz);
                if (t.0 - start.0).abs() < spread && (t.2 - start.2).abs() < spread && empty(w, t.0, t.1, t.2) && empty(w, t.0, t.1 - 1, t.2) && all_empty(w, t.0, t.1, t.2, Some((d + 2) % 4)) {
                    placed = true;
                    w.set(t.0, t.1, t.2, plant);
                    w.set(t.0 - dx, t.1, t.2 - dz, plant);
                    self.chorus(w, r, plant, flower, t, start, spread, depth + 1);
                }
            }
        }
        if !placed {
            w.set(cur.0, cur.1 + h, cur.2, flower);
        }
    }

    // ---- 化石（FossilFeature） ----

    fn fossil(&self, w: &mut Region, r: &mut Wg, f: &Fossil, x: i32, y: i32, z: i32) -> bool {
        use super::template::{rotate_pos, rotated_size, zero_pos};
        let rot = r.next_int_bound(4) as u8;
        let i = r.next_int_bound(f.bases.len() as i32) as usize;
        let base = &f.bases[i];
        let size = rotated_size(base.size, rot);
        let low = (x - size[0] / 2, z - size[2] / 2);
        let mut lowest = y;
        for sx in 0..size[0] {
            for sz in 0..size[2] {
                lowest = lowest.min(w.height(&Hm::OceanFloor, low.0 + sx, low.1 + sz));
            }
        }
        let ty = (lowest - 15 - r.next_int_bound(10)).max(self.min_y + 10);
        let origin = zero_pos([low.0, ty, low.1], base.size, rot);
        // 回した型の箱の 8 隅
        let a = rotate_pos([base.size[0] - 1, base.size[1] - 1, base.size[2] - 1], rot);
        let (x0, x1) = (origin[0].min(origin[0] + a[0]), origin[0].max(origin[0] + a[0]));
        let (z0, z1) = (origin[2].min(origin[2] + a[2]), origin[2].max(origin[2] + a[2]));
        let (y0, y1) = (ty, ty + base.size[1] - 1);
        let mut empty = 0;
        for cx in [x0, x1] {
            for cy in [y0, y1] {
                for cz in [z0, z1] {
                    let b = w.get(cx, cy, cz) as usize;
                    if self.cls.air[b] || self.cls.lava[b] || self.cls.water[b] {
                        empty += 1;
                    }
                }
            }
        }
        if empty > f.max_empty {
            return false;
        }
        self.place_tpl(w, r, base, &f.base_proc, origin, rot);
        self.place_tpl(w, r, &f.overlays[i], &f.over_proc, origin, rot);
        true
    }

    /// 型を置く（加工を先に全部当ててから置く。Java の processBlockInfos → placeInWorld と同じ順）
    fn place_tpl(&self, w: &mut Region, r: &mut Wg, t: &Tpl, procs: &[Proc], origin: [i32; 3], rot: u8) {
        let mut out = Vec::with_capacity(t.blocks.len());
        'b: for b in &t.blocks {
            let p = super::template::rotate_pos(b.pos, rot);
            let (px, py, pz) = (origin[0] + p[0], origin[1] + p[1], origin[2] + p[2]);
            let mut id = b.ids[rot as usize];
            for pr in procs {
                match pr {
                    Proc::Rot { integrity, only } => {
                        let rottable = only.is_none_or(|s| self.sets[s].get(id as usize).copied().unwrap_or(false));
                        if rottable && r.next_float() > *integrity {
                            continue 'b;
                        }
                    }
                    Proc::Protect(s) => {
                        if self.is(w, *s, px, py, pz) {
                            continue 'b;
                        }
                    }
                    Proc::Rule(rules) => {
                        if let Some(&(_, o)) = rules.iter().find(|(s, _)| self.sets[*s].get(id as usize).copied().unwrap_or(false)) {
                            id = o;
                        }
                    }
                }
            }
            out.push((px, py, pz, id));
        }
        for (px, py, pz, id) in out {
            w.set(px, py, pz, id);
        }
    }

    // ---- 晶洞（GeodeFeature） ----

    fn geode(&self, w: &mut Region, r: &mut Wg, g: &Geode, x: i32, y: i32, z: i32) -> bool {
        let n = g.points.sample(r);
        let adj = n as f64 / g.outer_wall_max as f64;
        let inner_air = 1.0 / g.layers[0].sqrt();
        let innermost = 1.0 / (g.layers[1] + adj).sqrt();
        let inner_crust = 1.0 / (g.layers[2] + adj).sqrt();
        let outer_crust = 1.0 / (g.layers[3] + adj).sqrt();
        let crack_size = 1.0 / (g.base_crack + r.next_double() / 2.0 + if n > 3 { adj } else { 0.0 }).sqrt();
        let crack = r.next_float() < g.crack_chance;
        let mut bad = 0;
        let mut pts: Vec<((i32, i32, i32), i32)> = vec![];
        for _ in 0..n {
            let (dx, dy, dz) = (g.outer_wall.sample(r), g.outer_wall.sample(r), g.outer_wall.sample(r));
            let p = (x + dx, y + dy, z + dz);
            let b = w.get(p.0, p.1, p.2) as usize;
            if self.cls.air[b] || self.sets[g.invalid].get(b).copied().unwrap_or(false) {
                bad += 1;
                if bad > g.invalid_threshold {
                    return false;
                }
            }
            pts.push((p, g.point_offset.sample(r)));
        }
        let mut cracks = vec![];
        if crack {
            let k = r.next_int_bound(4);
            let o = n * 2 + 1;
            let (cx, cz) = match k {
                0 => (o, 0),
                1 => (0, o),
                2 => (o, o),
                _ => (0, 0),
            };
            for cy in [7, 5, 1] {
                cracks.push((x + cx, y + cy, z + cz));
            }
        }
        let can = |w: &Region, px: i32, py: i32, pz: i32| !self.sets[g.cannot_replace].get(w.get(px, py, pz) as usize).copied().unwrap_or(false);
        let d2 = |a: (i32, i32, i32), b: (i32, i32, i32)| ((a.0 - b.0).pow(2) + (a.1 - b.1).pow(2) + (a.2 - b.2).pow(2)) as f64;
        let mut potential = vec![];
        // BlockPos.betweenClosed の順（x がいちばん速く、次に y、z がいちばん外）。乱数（内側の層の芽・置き場所）を使う順が変わるので合わせる
        for pz in z + g.min_off..=z + g.max_off {
            for py in y + g.min_off..=y + g.max_off {
                for px in x + g.min_off..=x + g.max_off {
                    let p = (px, py, pz);
                    let no = self.geode_noise.get(px as f64, py as f64, pz as f64) * g.noise_mult;
                    let shell: f64 = pts.iter().map(|&(q, off)| 1.0 / (d2(p, q) + off as f64).sqrt() + no).sum();
                    if shell < outer_crust {
                        continue;
                    }
                    let set = |w: &mut Region, sp: &StateP, r: &mut Wg| {
                        let s = self.pick(w, sp, r, px, py, pz);
                        if can(w, px, py, pz) {
                            w.set(px, py, pz, s);
                        }
                    };
                    if shell >= inner_air {
                        set(w, &g.filling, r);
                        continue;
                    }
                    let cr: f64 = cracks.iter().map(|&q| 1.0 / (d2(p, q) + g.crack_offset as f64).sqrt() + no).sum();
                    if crack && cr >= crack_size {
                        if can(w, px, py, pz) {
                            w.set(px, py, pz, AIR);
                        }
                    } else if shell >= innermost {
                        let alt = r.next_float() < g.alt_chance;
                        set(w, if alt { &g.alt_inner } else { &g.inner }, r);
                        if (!g.require_alt || alt) && r.next_float() < g.potential_chance {
                            potential.push(p);
                        }
                    } else if shell >= inner_crust {
                        set(w, &g.middle, r);
                    } else {
                        set(w, &g.outer, r);
                    }
                }
            }
        }
        if g.crystals.is_empty() {
            return true;
        }
        // Direction.values(): 下 上 北 南 西 東
        const D: [(i32, i32, i32); 6] = [(0, -1, 0), (0, 1, 0), (0, 0, -1), (0, 0, 1), (-1, 0, 0), (1, 0, 0)];
        for (cx, cy, cz) in potential {
            let set = &g.crystals[r.next_int_bound(g.crystals.len() as i32) as usize];
            for (di, (dx, dy, dz)) in D.iter().enumerate() {
                let (px, py, pz) = (cx + dx, cy + dy, cz + dz);
                let b = w.get(px, py, pz);
                let water = self.cls.water[b as usize] && w.ow.reg.prop(b, "level").is_none_or(|l| l == "0");
                if self.cls.air[b as usize] || water {
                    let mut s = set[di];
                    if water {
                        if let Some(wl) = self.waterlogged_of(w, s) {
                            s = wl;
                        }
                    }
                    if can(w, px, py, pz) {
                        w.set(px, py, pz, s);
                    }
                    break;
                }
            }
        }
        true
    }

    // ---- 池（LakeFeature、1.21.11） ----

    #[allow(clippy::too_many_arguments)]
    fn lake(&self, w: &mut Region, r: &mut Wg, fluid: &StateP, barrier: &StateP, no_replace: usize, no_barrier: usize, x: i32, y: i32, z: i32) -> bool {
        if y <= self.min_y + 4 {
            return false;
        }
        let (ox, oy, oz) = (x - 8, y - 4, z - 8);
        let mut grid = vec![false; 2048];
        let spots = r.next_int_bound(4) + 4;
        for _ in 0..spots {
            let xr = r.next_double() * 6.0 + 3.0;
            let yr = r.next_double() * 4.0 + 2.0;
            let zr = r.next_double() * 6.0 + 3.0;
            let xp = r.next_double() * (16.0 - xr - 2.0) + 1.0 + xr / 2.0;
            let yp = r.next_double() * (8.0 - yr - 4.0) + 2.0 + yr / 2.0;
            let zp = r.next_double() * (16.0 - zr - 2.0) + 1.0 + zr / 2.0;
            for xx in 1..15 {
                for zz in 1..15 {
                    for yy in 1..7 {
                        let xd = (xx as f64 - xp) / (xr / 2.0);
                        let yd = (yy as f64 - yp) / (yr / 2.0);
                        let zd = (zz as f64 - zp) / (zr / 2.0);
                        if xd * xd + yd * yd + zd * zd < 1.0 {
                            grid[(xx * 16 + zz) * 8 + yy] = true;
                        }
                    }
                }
            }
        }
        let g = |xx: usize, zz: usize, yy: usize| grid[(xx * 16 + zz) * 8 + yy];
        let edge = |xx: usize, zz: usize, yy: usize| {
            !g(xx, zz, yy) && (xx < 15 && g(xx + 1, zz, yy) || xx > 0 && g(xx - 1, zz, yy) || zz < 15 && g(xx, zz + 1, yy) || zz > 0 && g(xx, zz - 1, yy) || yy < 7 && g(xx, zz, yy + 1) || yy > 0 && g(xx, zz, yy - 1))
        };
        let fl = self.pick(w, fluid, r, ox, oy, oz);
        let no = |w: &Region, s: usize, px: i32, py: i32, pz: i32| self.sets[s].get(w.get(px, py, pz) as usize).copied().unwrap_or(false);
        for xx in 0..16usize {
            for zz in 0..16usize {
                for yy in 0..8usize {
                    if edge(xx, zz, yy) {
                        let (px, py, pz) = (ox + xx as i32, oy + yy as i32, oz + zz as i32);
                        let b = w.get(px, py, pz) as usize;
                        let liquid = self.cls.water[b] || self.cls.lava[b];
                        if yy >= 4 && liquid {
                            return false;
                        }
                        if yy < 4 && !self.cls.motion[b] && b as u16 != fl {
                            return false;
                        }
                    }
                }
            }
        }
        for xx in 0..16usize {
            for zz in 0..16usize {
                for yy in 0..8usize {
                    if g(xx, zz, yy) {
                        let (px, py, pz) = (ox + xx as i32, oy + yy as i32, oz + zz as i32);
                        if !no(w, no_replace, px, py, pz) {
                            w.set(px, py, pz, if yy >= 4 { AIR } else { fl });
                        }
                    }
                }
            }
        }
        let bar = self.pick(w, barrier, r, ox, oy, oz);
        if !self.cls.air[bar as usize] {
            for xx in 0..16usize {
                for zz in 0..16usize {
                    for yy in 0..8usize {
                        if edge(xx, zz, yy) && (yy < 4 || r.next_int_bound(2) != 0) {
                            let (px, py, pz) = (ox + xx as i32, oy + yy as i32, oz + zz as i32);
                            if self.cls.motion[w.get(px, py, pz) as usize] && !no(w, no_barrier, px, py, pz) {
                                w.set(px, py, pz, bar);
                            }
                        }
                    }
                }
            }
        }
        true
    }

    // ---- 植生の敷物（VegetationPatchFeature） ----

    fn veg_patch(&self, w: &mut Region, r: &mut Wg, v: &VegPatch, top: usize, (x, y, z): (i32, i32, i32), depth: u32) -> bool {
        let xr = v.xz.sample(r) + 1;
        let zr = v.xz.sample(r) + 1;
        let (inward, outward) = if v.ceiling { (1, -1) } else { (-1, 1) };
        let air = |w: &Region, y: i32, x: i32, z: i32| self.cls.air[w.get(x, y, z) as usize];
        let mut surf: Vec<(i32, i32, i32)> = vec![];
        for dx in -xr..=xr {
            let xe = dx == -xr || dx == xr;
            for dz in -zr..=zr {
                let ze = dz == -zr || dz == zr;
                let corner = xe && ze;
                let edge_only = (xe || ze) && !corner;
                if corner || (edge_only && (v.edge == 0.0 || r.next_float() > v.edge)) {
                    continue;
                }
                let (px, pz) = (x + dx, z + dz);
                let mut py = y;
                let mut o = 0;
                while air(w, py, px, pz) && o < v.vrange {
                    py += inward;
                    o += 1;
                }
                o = 0;
                while !air(w, py, px, pz) && o < v.vrange {
                    py += outward;
                    o += 1;
                }
                let by = py + inward;
                if air(w, py, px, pz) && self.cls.motion[w.get(px, by, pz) as usize] {
                    let d = v.depth.sample(r) + if v.extra_bottom > 0.0 && r.next_float() < v.extra_bottom { 1 } else { 0 };
                    // placeGround
                    let mut gy = by;
                    let mut ok = true;
                    for i in 0..d {
                        let s = self.pick(w, &v.ground, r, px, gy, pz);
                        let b = w.get(px, gy, pz);
                        if w.ow.reg.name(s) != w.ow.reg.name(b) {
                            if !self.sets[v.replaceable].get(b as usize).copied().unwrap_or(false) {
                                ok = i != 0;
                                break;
                            }
                            w.set(px, gy, pz, s);
                            gy += inward;
                        }
                    }
                    if ok {
                        surf.push((px, by, pz));
                    }
                }
            }
        }
        if v.water {
            let exposed = |w: &Region, (sx, sy, sz): (i32, i32, i32)| [(0, 0, -1), (1, 0, 0), (0, 0, 1), (-1, 0, 0), (0, -1, 0)].iter().any(|(dx, dy, dz)| !self.cls.motion[w.get(sx + dx, sy + dy, sz + dz) as usize]);
            let keep: Vec<(i32, i32, i32)> = surf.iter().copied().filter(|&p| !exposed(w, p)).collect();
            for &(sx, sy, sz) in &keep {
                w.set(sx, sy, sz, WATER);
            }
            surf = keep;
        }
        for &(sx, sy, sz) in &surf {
            if v.veg_chance > 0.0 && r.next_float() < v.veg_chance {
                // 水たまりのときは水の中（surface の位置）に、そうでなければ外側に置く
                let py = if v.water { sy } else { sy + outward };
                if self.place(w, r, v.veg, top, (sx, py, sz), depth + 1) && v.water {
                    let b = w.get(sx, py, sz);
                    if w.ow.reg.prop(b, "waterlogged") == Some("false") {
                        if let Some(wl) = self.waterlogged_of(w, b) {
                            w.set(sx, py, sz, wl);
                        }
                    }
                }
            }
        }
        !surf.is_empty()
    }

    fn waterlogged_of(&self, w: &Region, b: u16) -> Option<u16> {
        let reg = &w.ow.reg;
        let st = reg.get(b);
        reg.list.iter().position(|o| o.name == st.name && o.props.iter().all(|(k, v)| if k == "waterlogged" { v == "true" } else { st.props.contains(&(k.clone(), v.clone())) })).map(|i| i as u16)
    }

    // ---- 木の飾り（TreeDecorator） ----

    fn decorate_tree(&self, w: &mut Region, r: &mut Wg, t: &Tree, logs: &[(i32, i32, i32)], leaves: &[(i32, i32, i32)]) {
        let air = |w: &Region, (x, y, z): (i32, i32, i32)| self.cls.air[w.get(x, y, z) as usize];
        // 西・東・北・南 の隣と、そこに付けるツタ（隣の木の側の面）
        const SIDES: [((i32, i32, i32), usize); 4] = [((-1, 0, 0), 1), ((1, 0, 0), 3), ((0, 0, -1), 2), ((0, 0, 1), 0)];
        for d in &t.decos {
            match d {
                Deco::TrunkVine => {
                    for &(x, y, z) in logs {
                        for ((dx, dy, dz), face) in SIDES {
                            if r.next_int_bound(3) > 0 {
                                let p = (x + dx, y + dy, z + dz);
                                if air(w, p) {
                                    w.set(p.0, p.1, p.2, self.vine[face]);
                                }
                            }
                        }
                    }
                }
                Deco::LeaveVine(prob) => {
                    for &(x, y, z) in leaves {
                        for ((dx, dy, dz), face) in SIDES {
                            if r.next_float() < *prob {
                                let p = (x + dx, y + dy, z + dz);
                                if air(w, p) {
                                    w.set(p.0, p.1, p.2, self.vine[face]);
                                    let mut yy = p.1 - 1;
                                    let mut n = 4;
                                    while air(w, (p.0, yy, p.2)) && n > 0 {
                                        w.set(p.0, yy, p.2, self.vine[face]);
                                        yy -= 1;
                                        n -= 1;
                                    }
                                }
                            }
                        }
                    }
                }
                Deco::Cocoa(prob) => {
                    if r.next_float() >= *prob || logs.is_empty() {
                        continue;
                    }
                    let ty = logs[0].1;
                    for &(x, y, z) in logs.iter().filter(|p| p.1 - ty <= 2) {
                        // Plane.HORIZONTAL: 北 東 南 西。向きの反対側に置き、向きは木の方
                        for (fi, (ox, oz)) in [(0usize, (0, 1)), (1, (-1, 0)), (2, (0, -1)), (3, (1, 0))] {
                            if r.next_float() <= 0.25 {
                                let p = (x + ox, y, z + oz);
                                if air(w, p) {
                                    let age = r.next_int_bound(3) as usize;
                                    w.set(p.0, p.1, p.2, self.cocoa[age][fi]);
                                }
                            }
                        }
                    }
                }
                Deco::Beehive(prob) => {
                    if logs.is_empty() || r.next_float() >= *prob {
                        continue;
                    }
                    let hy = if !leaves.is_empty() { (leaves[0].1 - 1).max(logs[0].1 + 1) } else { (logs[0].1 + 1 + r.next_int_bound(3)).min(logs[logs.len() - 1].1) };
                    // SPAWN_DIRECTIONS: 東 南 西
                    let mut cand: Vec<(i32, i32, i32)> = logs.iter().filter(|p| p.1 == hy).flat_map(|&(x, y, z)| [(x + 1, y, z), (x, y, z + 1), (x - 1, y, z)]).collect();
                    if cand.is_empty() {
                        continue;
                    }
                    shuffle(&mut cand, r);
                    if let Some(&p) = cand.iter().find(|&&p| air(w, p) && air(w, (p.0, p.1, p.2 + 1))) {
                        w.set(p.0, p.1, p.2, self.bee_nest);
                        // 中の蜂の数の乱数（2 + nextInt(2) 匹・それぞれ nextInt(599)）
                        let n = 2 + r.next_int_bound(2);
                        for _ in 0..n {
                            r.next_int_bound(599);
                        }
                    }
                }
                Deco::AlterGround(sp) => {
                    if logs.is_empty() {
                        continue;
                    }
                    let my = logs[0].1;
                    let base: Vec<(i32, i32, i32)> = logs.iter().copied().filter(|p| p.1 == my).collect();
                    for (x, y, z) in base {
                        let mut circles = vec![(x - 1, z - 1), (x + 2, z - 1), (x - 1, z + 2), (x + 2, z + 2)];
                        let mut extra = vec![];
                        for _ in 0..5 {
                            let k = r.next_int_bound(64);
                            let (xx, zz) = (k % 8, k / 8);
                            if xx == 0 || xx == 7 || zz == 0 || zz == 7 {
                                extra.push((x - 3 + xx, z - 3 + zz));
                            }
                        }
                        // Java は 4 つの円を先に置き、そのあと乱数ごとに円を置く（円を置くときにも乱数を使う）
                        let _ = &mut circles;
                        for (cx, cz) in circles {
                            self.alter_circle(w, r, sp, cx, y, cz);
                        }
                        for (cx, cz) in extra {
                            self.alter_circle(w, r, sp, cx, y, cz);
                        }
                    }
                }
                Deco::AttachedToLeaves { prob, ex_xz, ex_y, req, dirs, block } => {
                    if dirs.is_empty() {
                        continue;
                    }
                    let mut black: HashSet<(i32, i32, i32)> = HashSet::new();
                    let mut ls = leaves.to_vec();
                    shuffle(&mut ls, r);
                    for (x, y, z) in ls {
                        let (dx, dy, dz) = dirs[r.next_int_bound(dirs.len() as i32) as usize];
                        let p = (x + dx, y + dy, z + dz);
                        if black.contains(&p) || r.next_float() >= *prob {
                            continue;
                        }
                        if !(1..=*req).all(|i| air(w, (x + dx * i, y + dy * i, z + dz * i))) {
                            continue;
                        }
                        for ax in -ex_xz..=*ex_xz {
                            for ay in -ex_y..=*ex_y {
                                for az in -ex_xz..=*ex_xz {
                                    black.insert((p.0 + ax, p.1 + ay, p.2 + az));
                                }
                            }
                        }
                        let s = self.pick(w, block, r, p.0, p.1, p.2);
                        w.set(p.0, p.1, p.2, s);
                    }
                }
                Deco::PaleMoss { .. } | Deco::CreakingHeart(..) | Deco::ShelfMushroom(..) => self.deco_more_place(w, r, d, logs, leaves, 0),
                Deco::PlaceOnGround { tries, radius, height, block } => {
                    if logs.is_empty() {
                        continue;
                    }
                    let my = logs[0].1;
                    let (mut x0, mut x1, mut z0, mut z1) = (logs[0].0, logs[0].0, logs[0].2, logs[0].2);
                    for p in logs.iter().filter(|p| p.1 == my) {
                        x0 = x0.min(p.0);
                        x1 = x1.max(p.0);
                        z0 = z0.min(p.2);
                        z1 = z1.max(p.2);
                    }
                    let (ax, bx, ay, by, az, bz) = (x0 - radius, x1 + radius, my - height, my + height, z0 - radius, z1 + radius);
                    for _ in 0..*tries {
                        let x = ax + r.next_int_bound(bx - ax + 1);
                        let y = ay + r.next_int_bound(by - ay + 1);
                        let z = az + r.next_int_bound(bz - az + 1);
                        let above = w.get(x, y + 1, z);
                        let ok_above = self.cls.air[above as usize] || w.ow.reg.name(above) == "minecraft:vine";
                        let b = w.get(x, y, z) as usize;
                        if ok_above && self.cls.motion[b] && !self.cls.leaves[b] && w.height(&Hm::MotionNoLeaves, x, z) <= y + 1 {
                            let s = self.pick(w, block, r, x, y + 1, z);
                            w.set(x, y + 1, z, s);
                        }
                    }
                }
            }
        }
    }

    fn alter_circle(&self, w: &mut Region, r: &mut Wg, sp: &StateP, x: i32, y: i32, z: i32) {
        for dx in -2..=2i32 {
            for dz in -2..=2i32 {
                if dx.abs() == 2 && dz.abs() == 2 {
                    continue;
                }
                // 1.21.11: 上 2 から下 3 まで見て、草か土なら置き換える
                for dy in (-3..=2).rev() {
                    let (px, py, pz) = (x + dx, y + dy, z + dz);
                    let b = w.get(px, py, pz);
                    if self.cls.dirt[b as usize] {
                        let s = self.pick(w, sp, r, px, py, pz);
                        w.set(px, py, pz, s);
                        break;
                    }
                    if !self.cls.air[b as usize] && dy < 0 {
                        break;
                    }
                }
            }
        }
    }

    fn pick(&self, w: &Region, sp: &StateP, r: &mut Wg, x: i32, y: i32, z: i32) -> u16 {
        match sp {
            StateP::S(s) => *s,
            StateP::Weighted(list, total) => {
                if *total <= 0 {
                    return AIR;
                }
                let mut k = r.next_int_bound(*total);
                for (s, wt) in list {
                    k -= wt;
                    if k < 0 {
                        return *s;
                    }
                }
                list[0].0
            }
            StateP::Pick(list) => {
                if list.is_empty() {
                    AIR
                } else {
                    list[r.next_int_bound(list.len() as i32) as usize]
                }
            }
            StateP::Threshold { def, low, high, chance, threshold, scale } => {
                let d = self.info.get2(x as f64 * scale, z as f64 * scale);
                if d < *threshold && !low.is_empty() {
                    low[r.next_int_bound(low.len() as i32) as usize]
                } else if r.next_float() < *chance && !high.is_empty() {
                    high[r.next_int_bound(high.len() as i32) as usize]
                } else {
                    *def
                }
            }
            StateP::Noise(list, scale) => {
                if list.is_empty() {
                    return AIR;
                }
                let d = self.info.get2(x as f64 * scale, z as f64 * scale);
                let i = (((1.0 + d) / 2.0).clamp(0.0, 0.9999) * list.len() as f64) as usize;
                list[i]
            }
            StateP::Rotated(a) => a[r.next_int_bound(3) as usize],
            StateP::RandInt(list, total, vals) => {
                let mut ids = &list[0].0;
                if *total > 0 {
                    let mut k = r.next_int_bound(*total);
                    for (t, wt) in list {
                        k -= wt;
                        if k < 0 {
                            ids = t;
                            break;
                        }
                    }
                }
                ids[vals.sample(r).clamp(0, 31) as usize]
            }
            StateP::Rules(rules, fb) => {
                for (p, s) in rules {
                    if self.test(w, p, x, y, z, r) {
                        return self.pick(w, s, r, x, y, z);
                    }
                }
                self.pick(w, fb, r, x, y, z)
            }
        }
    }

    fn test(&self, w: &Region, p: &Pred, x: i32, y: i32, z: i32, r: &mut Wg) -> bool {
        let at = |o: &[i32; 3]| w.get(x + o[0], y + o[1], z + o[2]) as usize;
        match p {
            Pred::True => true,
            Pred::Not(q) => !self.test(w, q, x, y, z, r),
            Pred::All(l) => l.iter().all(|q| self.test(w, q, x, y, z, r)),
            Pred::Any(l) => l.iter().any(|q| self.test(w, q, x, y, z, r)),
            Pred::Set(o, s) => self.sets[*s].get(at(o)).copied().unwrap_or(false),
            Pred::Fluid(o, wa, la) => {
                let b = at(o);
                (*wa && (self.cls.water[b])) || (*la && self.cls.lava[b])
            }
            Pred::Survive(o, s) => self.survives(w, *s, x + o[0], y + o[1], z + o[2]),
            Pred::Solid(o) => self.cls.motion[at(o)],
            Pred::Replaceable(o) => self.cls.replaceable[at(o)],
            Pred::YRange(a, b) => (*a..=*b).contains(&y),
            Pred::BelowHm(hm) => y < w.height(hm, x, z),
            Pred::Volume(lo, hi, q) => {
                for ox in lo[0]..=hi[0] {
                    for oz in lo[2]..=hi[2] {
                        for oy in lo[1]..=hi[1] {
                            if !self.test(w, q, x + ox, y + oy, z + oz, r) {
                                return false;
                            }
                        }
                    }
                }
                true
            }
            Pred::InBounds(o) => {
                let yy = y + o[1];
                yy >= self.min_y && yy < self.min_y + self.height
            }
        }
    }

    fn survives(&self, w: &Region, s: u16, x: i32, y: i32, z: i32) -> bool {
        let below = w.get(x, y - 1, z) as usize;
        let c = &self.cls;
        match c.survive[s as usize] {
            Survive::Any => true,
            Survive::Plant => c.dirt[below],
            Survive::DeadBush => c.sand[below] || c.dirt[below],
            Survive::Cactus => {
                if !(c.sand[below] || w.ow.reg.name(below as u16) == "minecraft:cactus") {
                    return false;
                }
                [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().all(|(dx, dz)| !c.motion[w.get(x + dx, y, z + dz) as usize])
            }
            Survive::SugarCane => {
                if w.ow.reg.name(below as u16) == "minecraft:sugar_cane" {
                    return true;
                }
                if !(c.dirt[below] || c.sand[below]) {
                    return false;
                }
                [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|(dx, dz)| c.water[w.get(x + dx, y - 1, z + dz) as usize])
            }
            Survive::Mushroom => self.sets.last().and_then(|m| m.get(below).copied()).unwrap_or(false),
            Survive::LilyPad => c.water[below] && c.air[w.get(x, y, z) as usize],
            Survive::Water => c.water[w.get(x, y, z) as usize] && (c.motion[below] || c.kelp[below]),
            Survive::Snow => c.motion[below] && !c.ice[below],
            Survive::OnSolid => c.motion[below],
            Survive::Nether => c.nether_soil[below] || c.dirt[below],
        }
    }

    // ---- 鉱石 ----

    /// RuleTest.test（26.3 の any_of・all_of は前から順に、決まったところでやめる）
    fn rule_hit(&self, r: &mut Wg, t: &RuleT, b: u16, y: i32) -> bool {
        match t {
            RuleT::Always => true,
            RuleT::Set(s) => self.sets[*s].get(b as usize).copied().unwrap_or(false),
            RuleT::State(s) => *s == b,
            RuleT::RandomSet(s, p) => self.sets[*s].get(b as usize).copied().unwrap_or(false) && r.next_float() < *p,
            RuleT::Any(l) => l.iter().any(|x| self.rule_hit(r, x, b, y)),
            RuleT::All(l) => l.iter().all(|x| self.rule_hit(r, x, b, y)),
            RuleT::Not(x) => !self.rule_hit(r, x, b, y),
            RuleT::Height(a, c) => (*a..=*c).contains(&y),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn ore_ok(&self, w: &Region, r: &mut Wg, t: &RuleT, discard: f32, b: u16, x: i32, y: i32, z: i32) -> bool {
        if !self.rule_hit(r, t, b, y) {
            return false;
        }
        if discard <= 0.0 {
            return true;
        }
        if discard < 1.0 && r.next_float() >= discard {
            return true;
        }
        !w.next_to_air(x, y, z)
    }

    #[allow(clippy::too_many_arguments)]
    fn ore(&self, w: &mut Region, r: &mut Wg, size: i32, discard: f32, targets: &[(RuleT, u16)], px: i32, py: i32, pz: i32) -> bool {
        let f = r.next_float() * PI;
        let g = size as f32 / 8.0;
        let i = ((size as f32 / 16.0 * 2.0 + 1.0) / 2.0).ceil() as i32;
        // Java は Math.sin((double)dir) * spreadXY（倍精度）
        let d = px as f64 + (f as f64).sin() * g as f64;
        let e = px as f64 - (f as f64).sin() * g as f64;
        let h = pz as f64 + (f as f64).cos() * g as f64;
        let j = pz as f64 - (f as f64).cos() * g as f64;
        let l = (py + r.next_int_bound(3) - 2) as f64;
        let m = (py + r.next_int_bound(3) - 2) as f64;
        let n = px - g.ceil() as i32 - i;
        let o = py - 2 - i;
        let p = pz - g.ceil() as i32 - i;
        let q = 2 * (g.ceil() as i32 + i);
        let rr = 2 * (2 + i);
        let mut ok = false;
        'scan: for s in n..=n + q {
            for t in p..=p + q {
                if o <= w.height(&Hm::OceanFloor, s, t) {
                    ok = true;
                    break 'scan;
                }
            }
        }
        if !ok {
            return false;
        }
        // doPlace
        let sz = size as usize;
        let mut ds = vec![0f64; sz * 4];
        for qq in 0..sz {
            let rf = qq as f32 / size as f32;
            let s = d + (e - d) * rf as f64;
            let t = l + (m - l) * rf as f64;
            let u = h + (j - h) * rf as f64;
            let v = r.next_double() * size as f64 / 16.0;
            let ww = ((mth_sin((PI * rf) as f64) + 1.0) as f64 * v + 1.0) / 2.0;
            ds[qq * 4] = s;
            ds[qq * 4 + 1] = t;
            ds[qq * 4 + 2] = u;
            ds[qq * 4 + 3] = ww;
        }
        for qq in 0..sz.saturating_sub(1) {
            if ds[qq * 4 + 3] <= 0.0 {
                continue;
            }
            for r2 in qq + 1..sz {
                if ds[r2 * 4 + 3] <= 0.0 {
                    continue;
                }
                let s = ds[qq * 4] - ds[r2 * 4];
                let t = ds[qq * 4 + 1] - ds[r2 * 4 + 1];
                let u = ds[qq * 4 + 2] - ds[r2 * 4 + 2];
                let v = ds[qq * 4 + 3] - ds[r2 * 4 + 3];
                if v * v > s * s + t * t + u * u {
                    if v > 0.0 {
                        ds[r2 * 4 + 3] = -1.0;
                    } else {
                        ds[qq * 4 + 3] = -1.0;
                    }
                }
            }
        }
        let (bw, bh) = ((q + 1) as usize, (rr + 1) as usize);
        let mut bits = vec![false; bw * bh * bw];
        let mut placed = 0;
        for k in 0..sz {
            let s = ds[k * 4 + 3];
            if s < 0.0 {
                continue;
            }
            let (t, u, v) = (ds[k * 4], ds[k * 4 + 1], ds[k * 4 + 2]);
            let aa = ((t - s).floor() as i32).max(n);
            let ab = ((u - s).floor() as i32).max(o);
            let ac = ((v - s).floor() as i32).max(p);
            let ad = ((t + s).floor() as i32).max(aa);
            let ae = ((u + s).floor() as i32).max(ab);
            let af = ((v + s).floor() as i32).max(ac);
            for ag in aa..=ad {
                let ah = (ag as f64 + 0.5 - t) / s;
                if ah * ah >= 1.0 {
                    continue;
                }
                for ai in ab..=ae {
                    let aj = (ai as f64 + 0.5 - u) / s;
                    if ah * ah + aj * aj >= 1.0 {
                        continue;
                    }
                    for ak in ac..=af {
                        let al = (ak as f64 + 0.5 - v) / s;
                        if ah * ah + aj * aj + al * al >= 1.0 || ai < self.min_y || ai >= self.min_y + self.height {
                            continue;
                        }
                        let (bx, by, bz) = ((ag - n) as usize, (ai - o) as usize, (ak - p) as usize);
                        if bx >= bw || by >= bh || bz >= bw {
                            continue;
                        }
                        let am = bx + by * bw + bz * bw * bh;
                        if bits[am] {
                            continue;
                        }
                        bits[am] = true;
                        if !w.inside(ag, ak) {
                            continue;
                        }
                        let b = w.get(ag, ai, ak);
                        for (rt, st) in targets {
                            if self.ore_ok(w, r, rt, discard, b, ag, ai, ak) {
                                w.set(ag, ai, ak, *st);
                                placed += 1;
                                break;
                            }
                        }
                    }
                }
            }
        }
        placed > 0
    }

    /// 古代の残骸。統合版の散らし方は Java と違い、j 個目は、始めの場所から面の向きに 1 マスずつ 2j 回歩いた所
    /// （BDS 1.26.70.3 の土地の、2〜3 個組の形の割合と合う）
    #[allow(clippy::too_many_arguments)]
    fn scattered_ore(&self, w: &mut Region, r: &mut Wg, size: i32, discard: f32, targets: &[(RuleT, u16)], x: i32, y: i32, z: i32) -> bool {
        for j in 0..r.next_int_bound(size + 1) {
            let mut p = [x, y, z];
            for _ in 0..2 * j {
                let f = r.next_int_bound(6);
                p[(f / 2) as usize] += if f % 2 == 0 { 1 } else { -1 };
            }
            let [xx, yy, zz] = p;
            let b = w.get(xx, yy, zz);
            for (rt, st) in targets {
                if self.ore_ok(w, r, rt, discard, b, xx, yy, zz) {
                    w.set(xx, yy, zz, *st);
                    break;
                }
            }
        }
        true
    }

    // ---- 雪と氷 ----

    fn freeze(&self, w: &mut Region, x0: i32, z0: i32) {
        let surf = &w.ow.dim.surface;
        for i in 0..16 {
            for j in 0..16 {
                let (x, z) = (x0 + i, z0 + j);
                let k = w.height(&Hm::Motion, x, z);
                let bm = w.biome(x, k, z);
                let below = w.get(x, k - 1, z);
                if self.cls.water[below as usize] && w.ow.reg.prop(below, "level") == Some("0") && surf.cold_enough_to_snow(bm, x, k - 1, z) {
                    w.set(x, k - 1, z, self.ice);
                }
                if surf.cold_enough_to_snow(bm, x, k, z) && self.cls.air[w.get(x, k, z) as usize] && self.survives(w, self.snow, x, k, z) {
                    w.set(x, k, z, self.snow);
                    let b = w.get(x, k - 1, z);
                    if let Some(sn) = self.cls.snowy[b as usize] {
                        w.set(x, k - 1, z, sn);
                    }
                }
            }
        }
    }

    // ---- 木 ----

    fn tree_free(&self, w: &Region, x: i32, y: i32, z: i32) -> bool {
        let b = w.get(x, y, z) as usize;
        self.cls.tree_ok[b] || self.cls.logs[b]
    }

    fn size_at(&self, t: &Tree, height: i32, j: i32) -> i32 {
        let (limit, upper_limit, lower, middle, upper, three, _) = t.size;
        if three {
            if j < limit {
                lower
            } else if j >= height - upper_limit {
                upper
            } else {
                middle
            }
        } else if j < limit {
            lower
        } else {
            upper
        }
    }

    fn tree(&self, w: &mut Region, r: &mut Wg, t: &Tree, x: i32, y: i32, z: i32) -> bool {
        let height = t.base + r.next_int_bound(t.ra + 1) + r.next_int_bound(t.rb + 1);
        let fh = match t.fk {
            FolK::Spruce => (height - t.extra.sample(r)).max(4),
            // MegaPineFoliagePlacer.foliageHeight は crown_height（大きいトウヒ 13〜17・大きいマツ 3〜7）。
            // 前は height の欄（無いので 3）にしていて、葉が上の 4 段だけの平たい円盤になっていた（12/17 #1557 トウヒの大木）
            FolK::MegaPine => t.extra.sample(r),
            _ => t.fheight.sample(r),
        };
        let k = height - fh;
        let mut rad = t.radius.sample(r);
        if t.fk == FolK::Pine {
            rad += r.next_int_bound((k + 1).max(1));
        }
        // 根があれば幹は上へずらす（MangroveRootPlacer.getTrunkOrigin）
        let (ox, oy, oz) = (x, y, z);
        let y = match &t.root {
            Some(rp) => y + rp.offset_y(r),
            None => y,
        };
        if oy.min(y) < self.min_y + 1 || oy.max(y) + height + 1 > self.min_y + self.height {
            return false;
        }
        // 空きの高さ
        let mut free = height;
        'outer: for j in 0..=height + 1 {
            let s = self.size_at(t, height, j);
            for l in -s..=s {
                for m in -s..=s {
                    // TreeFeature.getMaxFreeTreeHeight: isFree でない、または ignore_vines でないときのつる
                    if !self.tree_free(w, x + l, y + j, z + m) || (!t.ignore_vines && w.ow.reg.name(w.get(x + l, y + j, z + m)) == "minecraft:vine") {
                        free = j - 2;
                        break 'outer;
                    }
                }
            }
        }
        if !(free >= height || t.size.6.is_some_and(|c| free >= c)) {
            return false;
        }
        if let Some(rp) = &t.root {
            if !self.roots(w, r, rp, (ox, oy, oz), (x, y, z)) {
                return false;
            }
        }
        // 桜の垂れる葉は、この木の葉かを見るので記録する
        let track = !t.decos.is_empty() || t.fk == FolK::Cherry;
        if track {
            w.track = Some((vec![], vec![]));
        }
        let atts = self.trunk(w, r, t, free, x, y, z);
        for (ax, ay, az, roff, dbl) in atts {
            self.foliage(w, r, t, free, fh, rad + roff, (ax, ay, az), dbl);
        }
        if let Some((mut logs, mut leaves)) = w.track.take() {
            // Java は HashSet に入れてから y で並べ替える（同じ y は HashSet の順）
            let dedup = |v: &mut Vec<(i32, i32, i32)>| {
                let mut seen = HashSet::new();
                v.retain(|p| seen.insert(*p));
                more::java_set_order(v);
                v.sort_by_key(|p| p.1);
            };
            dedup(&mut logs);
            dedup(&mut leaves);
            if !logs.is_empty() || !leaves.is_empty() {
                self.decorate_tree(w, r, t, &logs, &leaves);
            }
        }
        true
    }

    fn dirt_at(&self, w: &mut Region, r: &mut Wg, t: &Tree, x: i32, y: i32, z: i32) {
        // 26.3 の placeBelowTrunkBlock: cannot_replace_below_tree_trunk（土・草・ポドゾル・苔など）でなければ土にする。
        // 置いたブロックは幹として記録される（飾りの「いちばん下の丸太」がここになる）
        let b = w.get(x, y, z);
        if t.force_dirt || !self.sets[t.keep_below].get(b as usize).copied().unwrap_or(false) {
            let s = self.pick(w, &t.dirt, r, x, y, z);
            w.set(x, y, z, s);
            if let Some(tr) = w.track.as_mut() {
                tr.0.push((x, y, z));
            }
        }
    }

    fn log(&self, w: &mut Region, r: &mut Wg, t: &Tree, x: i32, y: i32, z: i32, axis: u8) -> bool {
        if !self.tree_free(w, x, y, z) {
            return false;
        }
        let mut s = self.pick(w, &t.trunk, r, x, y, z);
        if axis != 1 {
            let reg = &w.ow.reg;
            if reg.prop(s, "axis").is_some() {
                let want = if axis == 0 { "x" } else { "z" };
                let st = reg.get(s);
                if let Some(i) = reg.list.iter().position(|o| o.name == st.name && o.props.iter().all(|(k, v)| if k == "axis" { v == want } else { st.props.contains(&(k.clone(), v.clone())) })) {
                    s = i as u16;
                }
            }
        }
        w.set(x, y, z, s);
        if let Some(tr) = w.track.as_mut() {
            tr.0.push((x, y, z));
        }
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn trunk(&self, w: &mut Region, r: &mut Wg, t: &Tree, free: i32, x: i32, y: i32, z: i32) -> Vec<(i32, i32, i32, i32, bool)> {
        const DIRS: [(i32, i32); 4] = [(0, -1), (1, 0), (0, 1), (-1, 0)];
        let mut out = vec![];
        match t.tk {
            TrunkK::More => return self.trunk_more(w, r, t, free, x, y, z),
            TrunkK::Straight => {
                self.dirt_at(w, r, t, x, y - 1, z);
                for i in 0..free {
                    self.log(w, r, t, x, y + i, z, 1);
                }
                out.push((x, y + free, z, 0, false));
            }
            TrunkK::Forking => {
                self.dirt_at(w, r, t, x, y - 1, z);
                let d = DIRS[r.next_int_bound(4) as usize];
                let i = free - r.next_int_bound(4) - 1;
                let mut j = 3 - r.next_int_bound(3);
                let (mut k, mut l) = (x, z);
                let mut top = None;
                for m in 0..free {
                    let n = y + m;
                    if m >= i && j > 0 {
                        k += d.0;
                        l += d.1;
                        j -= 1;
                    }
                    if self.log(w, r, t, k, n, l, 1) {
                        top = Some(n + 1);
                    }
                }
                if let Some(ty) = top {
                    out.push((k, ty, l, 1, false));
                }
                let (mut k, mut l) = (x, z);
                let d2 = DIRS[r.next_int_bound(4) as usize];
                if d2 != d {
                    let n = i - r.next_int_bound(2) - 1;
                    let mut o = 1 + r.next_int_bound(3);
                    let mut top = None;
                    let mut p = n;
                    while p < free && o > 0 {
                        if p >= 1 {
                            let q = y + p;
                            k += d2.0;
                            l += d2.1;
                            if self.log(w, r, t, k, q, l, 1) {
                                top = Some(q + 1);
                            }
                        }
                        p += 1;
                        o -= 1;
                    }
                    if let Some(ty) = top {
                        out.push((k, ty, l, 0, false));
                    }
                }
            }
            TrunkK::Giant | TrunkK::MegaJungle => {
                for (dx, dz) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    self.dirt_at(w, r, t, x + dx, y - 1, z + dz);
                }
                for i in 0..free {
                    self.log(w, r, t, x, y + i, z, 1);
                    if i < free - 1 {
                        self.log(w, r, t, x + 1, y + i, z, 1);
                        self.log(w, r, t, x + 1, y + i, z + 1, 1);
                        self.log(w, r, t, x, y + i, z + 1, 1);
                    }
                }
                out.push((x, y + free, z, 0, true));
                if matches!(t.tk, TrunkK::MegaJungle) {
                    let mut i = free - 2 - r.next_int_bound(4);
                    while i > free / 2 {
                        let f = r.next_float() * PI * 2.0;
                        let (mut j, mut k) = (0, 0);
                        for l in 0..5 {
                            j = (1.5 + mth_cos(f as f64) * l as f32) as i32;
                            k = (1.5 + mth_sin(f as f64) * l as f32) as i32;
                            self.log(w, r, t, x + j, y + i - 3 + l / 2, z + k, 1);
                        }
                        out.push((x + j, y + i, z + k, -2, false));
                        i -= 2 + r.next_int_bound(4);
                    }
                }
            }
            TrunkK::DarkOak => {
                for (dx, dz) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    self.dirt_at(w, r, t, x + dx, y - 1, z + dz);
                }
                let d = DIRS[r.next_int_bound(4) as usize];
                let i = free - r.next_int_bound(4);
                let mut j = 2 - r.next_int_bound(3);
                let (mut n, mut o) = (x, z);
                let p = y + free - 1;
                for q in 0..free {
                    if q >= i && j > 0 {
                        n += d.0;
                        o += d.1;
                        j -= 1;
                    }
                    let ry = y + q;
                    let b = w.get(n, ry, o) as usize;
                    if self.cls.air[b] || self.cls.leaves[b] {
                        self.log(w, r, t, n, ry, o, 1);
                        self.log(w, r, t, n + 1, ry, o, 1);
                        self.log(w, r, t, n, ry, o + 1, 1);
                        self.log(w, r, t, n + 1, ry, o + 1, 1);
                    }
                }
                out.push((n, p, o, 0, true));
                for q in -1..=2 {
                    for rr in -1..=2 {
                        if (!(0..=1).contains(&q) || !(0..=1).contains(&rr)) && r.next_int_bound(3) == 0 {
                            let s = r.next_int_bound(3) + 2;
                            for tt in 0..s {
                                self.log(w, r, t, x + q, p - tt - 1, z + rr, 1);
                            }
                            out.push((x + q, p, z + rr, 0, false));
                        }
                    }
                }
            }
            TrunkK::Fancy => {
                let j = free + 2;
                let k = (j as f64 * 0.618).floor() as i32;
                self.dirt_at(w, r, t, x, y - 1, z);
                let l = 1.min((1.382 + (j as f64 / 13.0).powi(2)).floor() as i32);
                let m = y + k;
                let mut n = j - 5;
                let mut list: Vec<((i32, i32, i32), i32)> = vec![((x, y + n, z), m)];
                while n >= 0 {
                    let f = tree_shape(j, n);
                    if f >= 0.0 {
                        for _ in 0..l {
                            let e = f as f64 * (r.next_float() as f64 + 0.328);
                            let g = r.next_float() as f64 * 2.0 * std::f64::consts::PI;
                            let hh = e * g.sin() + 0.5;
                            let pp = e * g.cos() + 0.5;
                            let b1 = (x + hh.floor() as i32, y + n - 1, z + pp.floor() as i32);
                            let b2 = (b1.0, b1.1 + 5, b1.2);
                            if self.limb(w, r, t, b1, b2, false) {
                                let q = x - b1.0;
                                let rr = z - b1.2;
                                let s = b1.1 as f64 - ((q * q + rr * rr) as f64).sqrt() * 0.381;
                                let tt = if s > m as f64 { m } else { s as i32 };
                                let b3 = (x, tt, z);
                                if self.limb(w, r, t, b3, b1, false) {
                                    list.push((b1, tt));
                                }
                            }
                        }
                    }
                    n -= 1;
                }
                self.limb(w, r, t, (x, y, z), (x, y + k, z), true);
                for (pos, base) in &list {
                    let p2 = (x, *base, z);
                    if p2 != *pos && (*base - y) as f64 >= j as f64 * 0.2 {
                        self.limb(w, r, t, p2, *pos, true);
                    }
                }
                for (pos, base) in list {
                    if (base - y) as f64 >= j as f64 * 0.2 {
                        out.push((pos.0, pos.1, pos.2, 0, false));
                    }
                }
            }
        }
        out
    }

    fn limb(&self, w: &mut Region, r: &mut Wg, t: &Tree, a: (i32, i32, i32), b: (i32, i32, i32), make: bool) -> bool {
        let (dx, dy, dz) = (b.0 - a.0, b.1 - a.1, b.2 - a.2);
        let i = dx.abs().max(dy.abs()).max(dz.abs());
        if i == 0 {
            return true;
        }
        let (f, g, h) = (dx as f32 / i as f32, dy as f32 / i as f32, dz as f32 / i as f32);
        for j in 0..=i {
            let p = (a.0 + (0.5 + j as f32 * f).floor() as i32, a.1 + (0.5 + j as f32 * g).floor() as i32, a.2 + (0.5 + j as f32 * h).floor() as i32);
            if make {
                let ax = (p.0 - a.0).abs();
                let az = (p.2 - a.2).abs();
                let k = ax.max(az);
                let axis = if k > 0 && ax == k { 0 } else if k > 0 && az == k { 2 } else { 1 };
                self.log(w, r, t, p.0, p.1, p.2, axis);
            } else if !self.tree_free(w, p.0, p.1, p.2) {
                return false;
            }
        }
        true
    }

    fn leaf(&self, w: &mut Region, r: &mut Wg, t: &Tree, x: i32, y: i32, z: i32) {
        if self.cls.tree_ok[w.get(x, y, z) as usize] {
            let s = self.pick(w, &t.foliage, r, x, y, z);
            w.set(x, y, z, s);
            if let Some(tr) = w.track.as_mut() {
                tr.1.push((x, y, z));
            }
        }
    }

    fn skip(&self, r: &mut Wg, fk: FolK, i: i32, y: i32, k: i32, l: i32, dbl: bool) -> bool {
        match fk {
            FolK::Blob => i == l && k == l && (r.next_int_bound(2) == 0 || y == 0),
            FolK::Fancy => (i as f32 + 0.5).powi(2) + (k as f32 + 0.5).powi(2) > (l * l) as f32,
            FolK::Spruce | FolK::Pine => i == l && k == l && l > 0,
            FolK::MegaPine | FolK::Jungle => i + k >= 7 || i * i + k * k > l * l,
            FolK::Acacia => {
                if y == 0 {
                    (i > 1 || k > 1) && i != 0 && k != 0
                } else {
                    i == l && k == l && l > 0
                }
            }
            FolK::DarkOak => {
                if y == -1 && !dbl {
                    i == l && k == l
                } else if y == 1 {
                    i + k > l * 2 - 2
                } else {
                    false
                }
            }
            FolK::Bush => i == l && k == l && r.next_int_bound(2) == 0,
            FolK::RandomSpread | FolK::Cherry | FolK::Poplar => false,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn row(&self, w: &mut Region, r: &mut Wg, t: &Tree, (x, y, z): (i32, i32, i32), range: i32, ly: i32, dbl: bool) {
        let e = if dbl { 1 } else { 0 };
        for j in -range..=range + e {
            for k in -range..=range + e {
                let skip = if t.fk == FolK::DarkOak && ly == 0 && dbl && (j == -range || j >= range) && (k == -range || k >= range) {
                    true
                } else {
                    let (i2, k2) = if dbl { (j.abs().min((j - 1).abs()), k.abs().min((k - 1).abs())) } else { (j.abs(), k.abs()) };
                    self.skip(r, t.fk, i2, ly, k2, range, dbl)
                };
                if !skip {
                    self.leaf(w, r, t, x + j, y + ly, z + k);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn foliage(&self, w: &mut Region, r: &mut Wg, t: &Tree, _free: i32, fh: i32, rad: i32, pos: (i32, i32, i32), dbl: bool) {
        let offset = t.offset.sample(r);
        match t.fk {
            FolK::Cherry | FolK::Poplar => self.foliage_more(w, r, t, fh, rad, offset, pos, dbl),
            FolK::Blob => {
                let mut l = offset;
                while l >= offset - fh {
                    let j = (rad - 1 - l / 2).max(0);
                    self.row(w, r, t, pos, j, l, dbl);
                    l -= 1;
                }
            }
            FolK::Fancy => {
                let mut l = offset;
                while l >= offset - fh {
                    let j = rad + if l != offset && l != offset - fh { 1 } else { 0 };
                    self.row(w, r, t, pos, j, l, dbl);
                    l -= 1;
                }
            }
            FolK::Bush => {
                let mut l = offset;
                while l >= offset - fh {
                    self.row(w, r, t, pos, rad - 1 - l, l, dbl);
                    l -= 1;
                }
            }
            FolK::Spruce => {
                let mut m = r.next_int_bound(2);
                let mut n = 1;
                let mut o = 0;
                let mut p = offset;
                while p >= -fh {
                    self.row(w, r, t, pos, m, p, dbl);
                    if m >= n {
                        m = o;
                        o = 1;
                        n = (n + 1).min(rad);
                    } else {
                        m += 1;
                    }
                    p -= 1;
                }
            }
            FolK::Pine => {
                let mut m = 0;
                let mut n = offset;
                while n >= offset - fh {
                    self.row(w, r, t, pos, m, n, dbl);
                    if m >= 1 && n == offset - fh + 1 {
                        m -= 1;
                    } else if m < rad {
                        m += 1;
                    }
                    n -= 1;
                }
            }
            FolK::MegaPine => {
                // MegaPineFoliagePlacer.createFoliage: 半径は 上からの段 / 葉の高さ × 3.5 だけ広がる（crown_height は葉の高さで使い済み）
                let mut m = 0;
                for n in pos.1 - fh + offset..=pos.1 + offset {
                    let o = pos.1 - n;
                    let p = rad + (o as f32 / fh.max(1) as f32 * 3.5).floor() as i32;
                    let q = if o > 0 && p == m && (n & 1) == 0 { p + 1 } else { p };
                    self.row(w, r, t, (pos.0, n, pos.2), q, 0, dbl);
                    m = p;
                }
            }
            FolK::Acacia => {
                let p = (pos.0, pos.1 + offset, pos.2);
                self.row(w, r, t, p, rad, -1 - fh, dbl);
                self.row(w, r, t, p, rad - 1, -fh, dbl);
                self.row(w, r, t, p, rad - 1, 0, dbl);
            }
            FolK::DarkOak => {
                let p = (pos.0, pos.1 + offset, pos.2);
                if dbl {
                    self.row(w, r, t, p, rad + 2, -1, true);
                    self.row(w, r, t, p, rad + 3, 0, true);
                    self.row(w, r, t, p, rad + 2, 1, true);
                    if r.next_bool() {
                        self.row(w, r, t, p, rad, 2, true);
                    }
                } else {
                    self.row(w, r, t, p, rad + 2, -1, false);
                    self.row(w, r, t, p, rad + 1, 0, false);
                }
            }
            FolK::Jungle => {
                let m = if dbl { fh } else { 1 + r.next_int_bound(2) };
                let mut n = offset;
                while n >= offset - m {
                    let o = rad + 1 - n;
                    self.row(w, r, t, pos, o, n, dbl);
                    n -= 1;
                }
            }
            FolK::RandomSpread => {
                let rr = rad.max(1);
                let hh = fh.max(1);
                for _ in 0..t.attempts {
                    let dx = r.next_int_bound(rr) - r.next_int_bound(rr);
                    let dy = r.next_int_bound(hh) - r.next_int_bound(hh);
                    let dz = r.next_int_bound(rr) - r.next_int_bound(rr);
                    self.leaf(w, r, t, pos.0 + dx, pos.1 + dy, pos.2 + dz);
                }
            }
        }
    }
}

fn tree_shape(height: i32, y: i32) -> f32 {
    if (y as f32) < height as f32 * 0.3 {
        return -1.0;
    }
    let f = height as f32 / 2.0;
    let g = f - y as f32;
    let mut h = (f * f - g * g).sqrt();
    if g == 0.0 {
        h = f;
    } else if g.abs() >= f {
        return 0.0;
    }
    h * 0.5
}

/// 3×3 チャンクの写し（地物を置く場）
struct Region<'a> {
    ox: i32,
    oz: i32,
    /// 1 辺のチャンクの数（3 か 5）と、真ん中のスロットの番号
    n: i32,
    center: usize,
    min_y: i32,
    h: i32,
    blocks: Vec<Vec<u16>>,
    protos: &'a [Arc<Proto>],
    f: &'a Features,
    ow: &'a Overworld,
    /// 木を置くあいだ、置いた丸太と葉を記録する（飾りに使う）
    track: Option<(Vec<(i32, i32, i32)>, Vec<(i32, i32, i32)>)>,
    /// 構造物の箱の中身（真ん中のチャンクの分だけ）
    bes: Vec<([i32; 3], super::structure::Be)>,
    /// 3×3 の外の地形（構造物が get_far・height_far で読んだときだけ作る）
    far: std::cell::RefCell<HashMap<(i32, i32), Arc<Proto>>>,
    /// far に無い地形を取る所（作るスレッドの共有の写し）。無ければその場で作る
    fetch: Option<&'a dyn Fn((i32, i32)) -> Arc<Proto>>,
    /// 構造物のエンティティ（真ん中のチャンクの分だけ）
    ents: Vec<super::structure::Ent>,
    /// 柱ごとの「いちばん上の空気でないブロックの番号 + 1」の控え（-1 = まだ調べていない）。height が毎回 64 ブロック上から
    /// 空気をたどり直していて、地物の時間の 1 割近くを使っていた（12/9 に採った）。set で直す
    tops: Vec<Vec<std::cell::Cell<i16>>>,
}

/// Region の tops の初めの値（スロットの数 × 256 本、どれも「まだ調べていない」）
fn fresh_tops(slots: usize) -> Vec<Vec<std::cell::Cell<i16>>> {
    (0..slots).map(|_| (0..256).map(|_| std::cell::Cell::new(-1)).collect()).collect()
}

impl super::structure::Level for Region<'_> {
    fn add_entity(&mut self, e: super::structure::Ent) {
        if self.slot(e.pos[0].floor() as i32, e.pos[2].floor() as i32).is_some_and(|(s, _)| s == self.center) {
            self.ents.push(e);
        }
    }
    fn get(&self, x: i32, y: i32, z: i32) -> u16 {
        Region::get(self, x, y, z)
    }
    fn set(&mut self, x: i32, y: i32, z: i32, b: u16) {
        Region::set(self, x, y, z, b)
    }
    fn ocean_floor(&self, x: i32, z: i32) -> i32 {
        // OCEAN_FLOOR_WG（Region 自身の height は地物を足したあとの高さなので、trait の方を呼ぶ）
        super::structure::Level::height(self, super::structure::Heightmap::OceanFloor, x, z)
    }
    fn height(&self, hm: super::structure::Heightmap, x: i32, z: i32) -> i32 {
        use super::structure::Heightmap as H;
        // Java 26.3 は地物の間、チャンクの状態が TERRAIN のままなので、置いたブロックは FINAL の高さの地図にだけ入る。
        // *_WG（WORLD_SURFACE_WG・OCEAN_FLOOR_WG）は地形ができたときのまま（ProtoChunk.setBlockState）
        if matches!(hm, H::WorldSurface | H::OceanFloor) {
            let Some((s, c)) = self.slot(x, z) else { return self.min_y };
            let p = &self.protos[s];
            let top = p.surface_h[c] as i32;
            if hm == H::WorldSurface {
                return top;
            }
            let h = self.h as usize;
            let col = &p.blocks[c * h..(c + 1) * h];
            let start = ((top - self.min_y).max(0) as usize).min(h);
            for i in (0..start).rev() {
                if self.f.cls.motion[col[i] as usize] {
                    return i as i32 + self.min_y + 1;
                }
            }
            return self.min_y;
        }
        let hm = match hm {
            H::WorldSurface => Hm::WorldSurface,
            H::OceanFloor => Hm::OceanFloor,
            H::MotionBlocking => Hm::Motion,
            H::MotionNoLeaves => Hm::MotionNoLeaves,
        };
        Region::height(self, &hm, x, z)
    }
    fn get_raw(&self, x: i32, y: i32, z: i32) -> u16 {
        if y < self.min_y || y >= self.min_y + self.h {
            return AIR;
        }
        match self.slot(x, z) {
            Some((s, c)) => self.protos[s].blocks[c * self.h as usize + (y - self.min_y) as usize],
            None => {
                let p = self.far_proto(x, z);
                p.blocks[(((x - p.cx * 16) * 16 + (z - p.cz * 16)) * self.h + (y - self.min_y)) as usize]
            }
        }
    }
    fn remove_be(&mut self, p: [i32; 3]) {
        if !self.bes.is_empty() {
            self.bes.retain(|(q, _)| *q != p);
        }
    }
    fn get_far(&self, x: i32, y: i32, z: i32) -> u16 {
        if self.slot(x, z).is_some() || y < self.min_y || y >= self.min_y + self.h {
            return Region::get(self, x, y, z);
        }
        let p = self.far_proto(x, z);
        p.blocks[(((x - p.cx * 16) * 16 + (z - p.cz * 16)) * self.h + (y - self.min_y)) as usize]
    }
    fn height_far(&self, hm: super::structure::Heightmap, x: i32, z: i32) -> i32 {
        use super::structure::Heightmap as H;
        if self.slot(x, z).is_some() {
            return super::structure::Level::height(self, hm, x, z);
        }
        let p = self.far_proto(x, z);
        let c = ((x - p.cx * 16) * 16 + (z - p.cz * 16)) as usize;
        let top = p.surface_h[c] as i32;
        let h = self.h as usize;
        let col = &p.blocks[c * h..(c + 1) * h];
        let start = ((top - self.min_y).max(0) as usize).min(h);
        let cl = &self.f.cls;
        for i in (0..start).rev() {
            let b = col[i] as usize;
            let hit = match hm {
                H::WorldSurface => !cl.air[b],
                H::OceanFloor => cl.motion[b],
                H::MotionBlocking => cl.motion[b] || cl.water[b] || cl.lava[b],
                H::MotionNoLeaves => (cl.motion[b] || cl.water[b] || cl.lava[b]) && !cl.leaves[b],
            };
            if hit {
                return i as i32 + self.min_y + 1;
            }
        }
        self.min_y
    }
    fn surface(&self, x: i32, z: i32) -> i32 {
        // WORLD_SURFACE_WG（GravityProcessor）
        super::structure::Level::height(self, super::structure::Heightmap::WorldSurface, x, z)
    }
    fn add_be(&mut self, p: [i32; 3], be: super::structure::Be) {
        if self.slot(p[0], p[2]).is_some_and(|(s, _)| s == self.center) {
            self.bes.retain(|(q, _)| *q != p);
            self.bes.push((p, be));
        }
    }
    fn reg(&self) -> &BlockReg {
        &self.ow.reg
    }
    fn is_air(&self, b: u16) -> bool {
        self.f.cls.air[b as usize]
    }
    fn is_liquid(&self, b: u16) -> bool {
        self.f.cls.water[b as usize] || self.f.cls.lava[b as usize]
    }
    fn is_solid(&self, b: u16) -> bool {
        self.f.cls.motion[b as usize] && !self.f.cls.leaves[b as usize]
    }
    fn is_sturdy(&self, b: u16) -> bool {
        self.f.cls.sturdy[b as usize]
    }
    fn is_falling(&self, b: u16) -> bool {
        self.f.cls.falling[b as usize]
    }
    fn biome(&self, x: i32, y: i32, z: i32) -> u16 {
        Region::biome(self, x, y, z)
    }
    fn place_feature(&mut self, name: &str, pos: [i32; 3], r: &mut Wg) -> bool {
        let f = self.f;
        match f.pool_features.get(name) {
            Some(&i) => f.place(self, r, i, i, (pos[0], pos[1], pos[2]), 0),
            None => false,
        }
    }
}

impl Region<'_> {
    #[inline]
    /// 3×3 の外のチャンクの地形（作って覚える）
    fn far_proto(&self, x: i32, z: i32) -> Arc<Proto> {
        let k = (x.div_euclid(16), z.div_euclid(16));
        if let Some(p) = self.far.borrow().get(&k) {
            return p.clone();
        }
        let p = match self.fetch {
            Some(f) => f(k),
            None => Arc::new(self.ow.proto(k.0, k.1)),
        };
        self.far.borrow_mut().insert(k, p.clone());
        p
    }
    fn slot(&self, x: i32, z: i32) -> Option<(usize, usize)> {
        let (rx, rz) = (x - self.ox, z - self.oz);
        let side = self.n * 16;
        if !(0..side).contains(&rx) || !(0..side).contains(&rz) {
            return None;
        }
        Some((((rx / 16) * self.n + rz / 16) as usize, ((rx % 16) * 16 + rz % 16) as usize))
    }
    fn inside(&self, x: i32, z: i32) -> bool {
        self.slot(x, z).is_some()
    }
    #[inline]
    fn get(&self, x: i32, y: i32, z: i32) -> u16 {
        if y < self.min_y || y >= self.min_y + self.h {
            return AIR;
        }
        match self.slot(x, z) {
            Some((s, c)) => self.blocks[s][c * self.h as usize + (y - self.min_y) as usize],
            None => AIR,
        }
    }
    #[inline]
    fn set(&mut self, x: i32, y: i32, z: i32, b: u16) {
        if b == NONE || y < self.min_y || y >= self.min_y + self.h {
            return;
        }
        if let Some((s, c)) = self.slot(x, z) {
            let h = self.h as usize;
            let i = (y - self.min_y) as usize;
            self.blocks[s][c * h + i] = b;
            // 高さの控えを合わせる（height が見るのは「地形の高さ + 64」まで。それより上は前から数えていない）
            let t = self.tops[s][c].get();
            if t >= 0 {
                if self.f.cls.air[b as usize] {
                    if i as i16 + 1 == t {
                        self.tops[s][c].set(-1);
                    }
                } else if i as i16 + 1 > t && i < self.scan_start(s, c) {
                    self.tops[s][c].set(i as i16 + 1);
                }
            }
        }
    }
    /// height が上から見始める所（番号。これより下を見る）
    #[inline]
    fn scan_start(&self, s: usize, c: usize) -> usize {
        ((self.protos[s].surface_h[c] as i32 - self.min_y + 64) as usize).min(self.h as usize)
    }
    fn biome(&self, x: i32, y: i32, z: i32) -> u16 {
        let p = match self.slot(x, z) {
            Some((s, _)) => &self.protos[s],
            None => &self.protos[self.center],
        };
        p.jbiome(x, y, z)
    }
    /// いちばん上の、条件に合うブロックの y+1
    fn height(&self, hm: &Hm, x: i32, z: i32) -> i32 {
        // 12/13: 前は *_WG も置いたあとの高さを見ていたので、暖かい海のサンゴ（OCEAN_FLOOR_WG）が前のサンゴの上に積み重なり、
        // 柱になって水面近くまで届いていた（Java 26.3 の同じ種・同じ所: サンゴブロック 5212・柱の長さ最大 6・水面から 3 以内 0）
        match hm {
            Hm::OceanFloorWg => return super::structure::Level::height(self, super::structure::Heightmap::OceanFloor, x, z),
            Hm::WorldSurfaceWg => return super::structure::Level::height(self, super::structure::Heightmap::WorldSurface, x, z),
            _ => {}
        }
        let Some((s, c)) = self.slot(x, z) else { return self.min_y };
        let h = self.h as usize;
        let col = &self.blocks[s][c * h..(c + 1) * h];
        let cl = &self.f.cls;
        // いちばん上の空気でないブロックは控えから（無ければ今までどおり上からたどって覚える）
        let mut top = self.tops[s][c].get();
        if top < 0 {
            top = (0..self.scan_start(s, c)).rev().find(|&i| !cl.air[col[i] as usize]).map(|i| i as i16 + 1).unwrap_or(0);
            self.tops[s][c].set(top);
        }
        if matches!(hm, Hm::WorldSurface) {
            return top as i32 + self.min_y;
        }
        let start = top as usize;
        for i in (0..start).rev() {
            let b = col[i] as usize;
            let hit = match hm {
                Hm::WorldSurface | Hm::WorldSurfaceWg => !cl.air[b],
                Hm::OceanFloor | Hm::OceanFloorWg => cl.motion[b],
                Hm::Motion => cl.motion[b] || cl.water[b] || cl.lava[b],
                Hm::MotionNoLeaves => (cl.motion[b] || cl.water[b] || cl.lava[b]) && !cl.leaves[b],
            };
            if hit {
                return i as i32 + self.min_y + 1;
            }
        }
        self.min_y
    }
    fn next_to_air(&self, x: i32, y: i32, z: i32) -> bool {
        [(1, 0, 0), (-1, 0, 0), (0, 1, 0), (0, -1, 0), (0, 0, 1), (0, 0, -1)].iter().any(|(dx, dy, dz)| self.f.cls.air[self.get(x + dx, y + dy, z + dz) as usize])
    }
    fn on_ground(&self, x: i32, y: i32, z: i32, layer: i32) -> Option<i32> {
        let cl = &self.f.cls;
        let empty = |b: u16| cl.air[b as usize] || cl.water[b as usize] || cl.lava[b as usize];
        let mut j = 0;
        let mut s = self.get(x, y, z);
        let mut k = y;
        while k > self.min_y {
            let s2 = self.get(x, k - 1, z);
            if !empty(s2) && empty(s) && !cl.bedrock[s2 as usize] {
                if j == layer {
                    return Some(k);
                }
                j += 1;
            }
            s = s2;
            k -= 1;
        }
        None
    }
}

/// ブロックごとのバイオーム（(x*16+z)*height + y-min_y）
pub fn block_biomes(p: &Proto) -> Vec<u16> {
    let h = p.height as usize;
    let mut out = vec![0u16; 256 * h];
    for x in 0..16usize {
        for z in 0..16usize {
            for yi in 0..h {
                out[(x * 16 + z) * h + yi] = p.biome_at(p.cx * 16 + x as i32, p.min_y + yi as i32, p.cz * 16 + z as i32);
            }
        }
    }
    out
}

impl Features {
    /// MonsterRoomFeature.place（ダンジョン: 丸石の部屋・スポナー・宝箱 2 つまで）
    #[allow(clippy::too_many_arguments)]
    fn monster_room(&self, w: &mut Region, r: &mut Wg, no_replace: usize, ids: [u16; 4], chest: [u16; 4], x: i32, y: i32, z: i32) -> bool {
        let [cave_air, cobble, mossy, spawner] = ids;
        let solid = |w: &Region, x: i32, y: i32, z: i32| self.cls.motion[w.get(x, y, z) as usize];
        let empty = |w: &Region, x: i32, y: i32, z: i32| self.cls.air[w.get(x, y, z) as usize];
        let is_name = |w: &Region, x: i32, y: i32, z: i32, n: &str| w.ow.reg.get(w.get(x, y, z)).name == n;
        let safe = |w: &mut Region, x: i32, y: i32, z: i32, b: u16| {
            if !self.sets[no_replace].get(w.get(x, y, z) as usize).copied().unwrap_or(false) {
                w.set(x, y, z, b);
            }
        };
        let xr = r.next_int_bound(2) + 2;
        let (min_x, max_x) = (-xr - 1, xr + 1);
        let zr = r.next_int_bound(2) + 2;
        let (min_z, max_z) = (-zr - 1, zr + 1);
        let mut holes = 0;
        for dx in min_x..=max_x {
            for dy in -1..=4 {
                for dz in min_z..=max_z {
                    let (px, py, pz) = (x + dx, y + dy, z + dz);
                    let s = solid(w, px, py, pz);
                    if (dy == -1 || dy == 4) && !s {
                        return false;
                    }
                    if (dx == min_x || dx == max_x || dz == min_z || dz == max_z) && dy == 0 && empty(w, px, py, pz) && empty(w, px, py + 1, pz) {
                        holes += 1;
                    }
                }
            }
        }
        if !(1..=5).contains(&holes) {
            return false;
        }
        for dx in min_x..=max_x {
            for dy in (-1..=3).rev() {
                for dz in min_z..=max_z {
                    let (px, py, pz) = (x + dx, y + dy, z + dz);
                    let is_chest = is_name(w, px, py, pz, "minecraft:chest");
                    if dx == min_x || dy == -1 || dz == min_z || dx == max_x || dy == 4 || dz == max_z {
                        if py >= self.min_y && !solid(w, px, py - 1, pz) {
                            w.set(px, py, pz, cave_air);
                        } else if solid(w, px, py, pz) && !is_chest {
                            if dy == -1 && r.next_int_bound(4) != 0 {
                                safe(w, px, py, pz, mossy);
                            } else {
                                safe(w, px, py, pz, cobble);
                            }
                        }
                    } else if !is_chest && !is_name(w, px, py, pz, "minecraft:spawner") {
                        safe(w, px, py, pz, cave_air);
                    }
                }
            }
        }
        for _ in 0..2 {
            for _ in 0..3 {
                let xc = x + r.next_int_bound(xr * 2 + 1) - xr;
                let zc = z + r.next_int_bound(zr * 2 + 1) - zr;
                if !empty(w, xc, y, zc) {
                    continue;
                }
                let dirs = [(0, -1), (1, 0), (0, 1), (-1, 0)];
                let walls = dirs.iter().filter(|(dx, dz)| solid(w, xc + dx, y, zc + dz)).count();
                if walls == 1 {
                    // StructurePiece.reorient: 塞がった 1 面の反対を向く
                    let i = dirs.iter().position(|(dx, dz)| solid(w, xc + dx, y, zc + dz)).unwrap();
                    safe(w, xc, y, zc, chest[(i + 2) % 4]);
                    let seed = r.next_long();
                    w.bes.retain(|(q, _)| *q != [xc, y, zc]);
                    if w.slot(xc, zc).is_some_and(|(s, _)| s == w.center) {
                        w.bes.push(([xc, y, zc], super::structure::Be::Chest { loot: "loot_tables/chests/simple_dungeon.json", seed }));
                    }
                    break;
                }
            }
        }
        safe(w, x, y, z, spawner);
        const MOBS: [&str; 4] = ["minecraft:skeleton", "minecraft:zombie", "minecraft:zombie", "minecraft:spider"];
        let mob = MOBS[r.next_int_bound(4) as usize];
        if w.slot(x, z).is_some_and(|(s, _)| s == w.center) && is_name(w, x, y, z, "minecraft:spawner") {
            w.bes.retain(|(q, _)| *q != [x, y, z]);
            w.bes.push(([x, y, z], super::structure::Be::Spawner { mob }));
        }
        true
    }
}
