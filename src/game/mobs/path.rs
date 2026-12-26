//! 軽い A*（ブロックの格子。8 方向・1 段登る・3 段まで下りる）。調べる数に上限があり、届かなければ近づけた所までの道を返す。

use super::physics::Terrain;
use crate::game::blocks::state;
use crate::game::session::Shared;
use crate::game::survival::Kind;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

/// 探した場所の表（速いハッシュ。引くだけで順には使わないので、結果は変わらない）
type HashMap<K, V> = crate::game::redstone::kind::Map<K, V>;

thread_local! {
    /// 木の扉を通れるものとして道を探す（村人。with_doors の間だけ）
    static DOORS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// 行動パックのモブの navigation の値（with_opts の間だけ。None = バニラのまま）
    static OPTS: std::cell::Cell<Option<Opts>> = const { std::cell::Cell::new(None) };
    /// 体の幅のマス数（with_wide の間だけ。1 = 今までどおり 1 列）
    static WIDE: std::cell::Cell<i32> = const { std::cell::Cell::new(1) };
    /// avoid_damage_blocks のモブか（with_harm の間だけ）
    static HARM: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// ベリーを草と同じに見るモブか（with_berry の間だけ）
    static BERRY_OK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// navigation の avoid_damage_blocks が true のバニラのモブ（BDS 1.26.70.3 の behavior_packs の entities 131 種を調べた）。
/// true のモブは、ベリー・サボテン・焚き火の隣のマスを行き先に選ばず、道も避ける。true でないモブ（羊・村人・ウサギ・クリーパーなど）は
/// 真上だけを通らず、隣は草地と同じに通って、端に触れると傷つく（12/23 bp/Karo1223MhJ: 隣のマスにいた割合は 牛 3%・羊 26〜34%・何も無い床 27〜31%）
pub fn avoids_harm(d: &super::defs::MobDef) -> bool {
    if let Some(x) = d.bpx.as_deref() {
        return x.navx.is_some_and(|n| n.avoid_damage_blocks);
    }
    matches!(
        d.id.strip_prefix("minecraft:").unwrap_or(""),
        "allay" | "armadillo" | "axolotl" | "bee" | "blaze" | "camel" | "camel_husk" | "cat" | "chicken" | "copper_golem" | "cow" | "creaking" | "donkey" | "fox" | "frog" | "goat" | "happy_ghast" | "hoglin"
            | "horse" | "iron_golem" | "llama" | "mooshroom" | "mule" | "ocelot" | "panda" | "pig" | "polar_bear" | "ravager" | "skeleton_horse" | "sniffer" | "tadpole" | "trader_llama" | "turtle" | "warden"
            | "wolf" | "zoglin" | "zombie_horse"
    )
}

/// avoid_damage_blocks のモブとして f の中の道を探す
pub fn with_harm<R>(on: bool, f: impl FnOnce() -> R) -> R {
    let prev = HARM.with(|d| d.replace(on));
    let r = f();
    HARM.with(|d| d.set(prev));
    r
}

/// ベリーの茂みを避けないモブ: キツネ（ベリーで傷つかない。fox.json の damage_sensor）。
/// BDS 1.26.70.3（12/23 bp/Karo1223MhX・24 体）: 茂みのマスにいた割合 7%・隣 29% は、茂みの無い部屋の同じマスの 8%・35% とほぼ同じ。
/// 避けると、茂みにはさまれた残りの通り道のマグマばかり踏んだ（傷 185 回・死 13。茂みの無い部屋は 76 回・死 1、BDS はどちらも 68〜69 回）
pub fn berry_ok(d: &super::defs::MobDef) -> bool {
    d.id == "minecraft:fox"
}

/// f の中で、ベリーを草と同じに見る
pub fn with_berry<R>(on: bool, f: impl FnOnce() -> R) -> R {
    let prev = BERRY_OK.with(|d| d.replace(on));
    let r = f();
    BERRY_OK.with(|d| d.set(prev));
    r
}

/// 体の幅のマス数（Java の WalkNodeEvaluator の entityWidth = floor(幅 + 1)）。1 マスより広いモブは、道の点（足元のマス）から
/// +x・+z へこの数のマスの四角が体の高さまで空いている所だけを通る（Java の getBlockPathTypes が足場の四角を全部見るのと同じ）。
/// 重さのため 4 まで（幅 3 以上のボス級。それより広いものも 4 列で見る）
pub fn wide_of(width: f32) -> i32 {
    ((width + 1.0).floor() as i32).clamp(1, 4)
}

/// 体の真ん中の位置 → 道の点（足元のマス）。幅 1 のモブは今までどおり floor
pub fn node_of(pos: [f32; 3], wide: i32) -> [i32; 3] {
    let o = (wide - 1) as f32 * 0.5;
    [(pos[0] - o).floor() as i32, (pos[1] + 0.01).floor() as i32, (pos[2] - o).floor() as i32]
}

/// 道の点 → 体の真ん中を置く位置（Java の Path.getEntityPosAtNode: 点 + (int)(幅 + 1) × 0.5。幅 1 なら +0.5）
pub fn center_of(p: [i32; 3], wide: i32) -> [f32; 3] {
    let o = wide as f32 * 0.5;
    [p[0] as f32 + o, p[1] as f32, p[2] as f32 + o]
}

/// 体の幅 wide のモブとして f の中の道を探す（ai.rs の go_to・golem.rs）
pub fn with_wide<R>(wide: i32, f: impl FnOnce() -> R) -> R {
    let prev = WIDE.with(|d| d.replace(wide.max(1)));
    let r = f();
    WIDE.with(|d| d.set(prev));
    r
}

/// 行動パックのモブの navigation.*（BDS の名前）で道の探し方を変える
#[derive(Clone, Copy, Debug, Default)]
pub struct Opts {
    /// avoid_damage_blocks: 傷を受けるブロック（火・溶岩・サボテン・ベリー・焚き火。マグマは入らない）の上と中を通らない
    pub avoid_damage: bool,
    /// avoid_sun（昼で、空が見える所を通らない。呼ぶ側が昼かを決める）
    pub avoid_sun: bool,
    /// can_path_over_water: 水面の上を道にする
    pub over_water: bool,
    /// can_swim・is_amphibious（水の中を通る）
    pub swim: bool,
    /// can_jump（1 段登る）
    pub jump: bool,
    /// can_path_over_lava・can_walk_in_lava
    pub lava: bool,
    /// avoid_portals
    pub avoid_portals: bool,
    /// blocks_to_avoid
    pub avoid: &'static [String],
}

impl Opts {
    pub fn of(n: &crate::game::bp::entity::Nav, day: bool) -> Self {
        Opts {
            avoid_damage: n.avoid_damage_blocks,
            avoid_sun: n.avoid_sun && day,
            over_water: n.can_path_over_water,
            swim: n.can_swim || n.is_amphibious,
            jump: n.can_jump,
            lava: n.can_path_over_lava || n.can_walk_in_lava,
            avoid_portals: n.avoid_portals,
            avoid: n.avoid,
        }
    }
}

thread_local! {
    /// preferred_path（行動パック。ブロックごとの費用・跳ぶ費用・落ちてよい段数）
    static PREF: std::cell::Cell<Option<&'static crate::game::bp::entity::parts::PrefPath>> = const { std::cell::Cell::new(None) };
}

/// preferred_path の費用で f を動かす（Bedrock の preferred_path: 道の下のブロックごとの cost、無いブロックは default_block_cost、
/// 1 段登るごとに jump_cost、落ちるのは max_fall_blocks 段まで。費用の単位は距離 1 = 1 として足す＝推測）
pub fn with_pref<R>(p: Option<&'static crate::game::bp::entity::parts::PrefPath>, f: impl FnOnce() -> R) -> R {
    let prev = PREF.with(|d| d.replace(p));
    let r = f();
    PREF.with(|d| d.set(prev));
    r
}

fn pref_cost(t: &mut Terrain, sh: &Shared, cur: [i32; 3], np: [i32; 3]) -> u32 {
    let Some(p) = PREF.with(|d| d.get()) else { return 0 };
    let below = t.block(sh, [np[0], np[1] - 1, np[2]]);
    let name = sh.blocks.by_hash(below).map(|b| b.name.as_str()).unwrap_or("");
    let c = p.blocks.iter().find(|(l, _)| l.iter().any(|n| n == name)).map(|x| x.1).unwrap_or(p.default_cost);
    let j = if np[1] > cur[1] { p.jump_cost } else { 0.0 };
    ((c + j).max(0.0) * 100.0) as u32
}

/// navigation の値で f を動かす
pub fn with_opts<R>(o: Option<Opts>, f: impl FnOnce() -> R) -> R {
    let prev = OPTS.with(|d| d.replace(o));
    let r = f();
    OPTS.with(|d| d.set(prev));
    r
}

fn opts() -> Option<Opts> {
    OPTS.with(|d| d.get())
}

/// opts で通れない所（足の所 p と下 b）
fn opt_blocked(t: &mut Terrain, sh: &Shared, o: &Opts, p: [i32; 3]) -> bool {
    let below = [p[0], p[1] - 1, p[2]];
    if o.avoid_damage && (dangerous(t, sh, p) || dangerous(t, sh, below)) {
        return true;
    }
    if o.avoid_sun && t.sky_top(sh, p[0], p[2]) < p[1] {
        return true;
    }
    if !o.swim && !o.over_water && matches!(t.kind(sh, p), Some(Kind::Water(_))) {
        return true;
    }
    if o.avoid_portals || !o.avoid.is_empty() {
        for q in [p, below] {
            let h = t.block(sh, q);
            if let Some(b) = sh.blocks.by_hash(h) {
                let n = b.name.as_str();
                if (o.avoid_portals && (n == "minecraft:portal" || n == "minecraft:end_portal")) || o.avoid.iter().any(|a| a == n) {
                    return true;
                }
            }
        }
    }
    false
}

/// 木の扉を通れるものとして f を動かす（村人の道探し。vdoor.rs が通る前に開ける）
pub fn with_doors<R>(on: bool, f: impl FnOnce() -> R) -> R {
    let prev = DOORS.with(|d| d.replace(on));
    let r = f();
    DOORS.with(|d| d.set(prev));
    r
}

/// 木の扉（鉄の扉は除く）か
pub fn is_wood_door(sh: &Shared, h: u32) -> bool {
    sh.blocks.by_hash(h).is_some_and(|b| {
        let n = b.name.as_str();
        (n.ends_with("_door") && n != "minecraft:iron_door") || n == "minecraft:wooden_door"
    })
}

/// 通れる（with_doors の間は木の扉も）
fn pass(t: &mut Terrain, sh: &Shared, p: [i32; 3]) -> bool {
    t.passable(sh, p) || (DOORS.with(|d| d.get()) && is_wood_door(sh, t.block(sh, p)))
}

/// 立てる場所か（足元と頭の高さが空いていて、下に立てる。水の中でも良い）。
pub fn walkable(t: &mut Terrain, sh: &Shared, p: [i32; 3], tall: i32, avoid_water: bool) -> bool {
    for dy in 0..tall {
        if !pass(t, sh, [p[0], p[1] + dy, p[2]]) {
            return false;
        }
    }
    let water = t.is_water(sh, p);
    if water {
        return !avoid_water;
    }
    let below = [p[0], p[1] - 1, p[2]];
    t.standable(sh, below) || (t.is_water(sh, below) && !avoid_water)
}

/// 道の 1 歩（足元のブロック）。nocut: 角を切って先へ進んではいけない所（扉・危ない所のそば・板を越える所。Java の canCutCorner）。
/// floor: 足の高さ（p の下の面から。ハーフの上は 0.5・土の道の上は −0.0625）
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Node {
    pub p: [i32; 3],
    pub nocut: bool,
    pub floor: f32,
}

// ---- モブごとの通れる物 ----
// BDS 1.26.70.3 で、幅 3 の通りに物を 1 つずつ置いて測った（12/24 bp/KaroStp3・4・5・7・10 = 追いかけと食べ物で誘う・約 150 種、
// bp/KaroStp6・8・9 = 歩き回り）。前は「箱が空のマスだけ通る・1.0 まで登る・マグマは草と同じ」で、
// トラップドアの付いた段・スイレン・足場・開いた扉の横を通れず、逆にマグマや溶岩のふちへ入っていた

/// 足のマスに置いた物に、跳ばずに乗れる高さ（ベッド 0.5625 まで歩いて乗る。0.625 からは 1 段として跳び越える）
const LOW: f32 = 0.6;
/// 登れる段: 今の床との高さの差。石＋雪 2 枚（1.125）・石＋閉じたトラップドア（1.1875）は登り、1.25 は登らない。
/// 低い床から測るので、土の道（−0.0625）・ソウルサンド（−0.125）からは 1.1875 の段が 1.25 を越えて登れない
const CLIMB: f32 = 1.1875;

/// モブごとの道の見方（with_gait の間だけ。既定は PLAIN）
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gait {
    /// 1 段上のカーペットへ上がる（両用のモブとウサギだけ。ほかは、同じ高さのカーペットは歩くのに段の上のカーペットへは上がらない）
    pub carpet: bool,
    /// 水の中を上下にも進む（is_amphibious で avoid_water でないモブ。深さ 2 の水を渡れる）
    pub deep: bool,
    /// 焚き火・マグマも通る（fire_immune か火への耐性の効果。avoid_damage_blocks のモブは火に強くても通らない）
    pub fireproof: bool,
    /// ふつうの火も通る（fireproof か、追いかけているゾンビ・ハスク・村人ゾンビ。歩き回りでは火の列を 1 度も渡らない）
    pub fire: bool,
    /// 魂の火も通る（avoid_damage_blocks でないモブは全員）
    pub soul_fire: bool,
    /// 溶岩の上も通る（can_path_over_lava・can_walk_in_lava。歩き回りでも使う）
    pub lava: bool,
    /// 粉雪の上を避ける（ヤギだけ。ほかは入って沈む）
    pub no_powder: bool,
    /// 登れる段の高さ
    pub climb: f32,
    /// 体の高さ（0 なら呼んだ側の tall のマス数）。牛（1.3）は頭の高さの上付きハーフの下（隙間 1.5）を通り、ゾンビは通らない
    pub height: f32,
}

impl Gait {
    pub const PLAIN: Gait = Gait { carpet: false, deep: false, fireproof: false, fire: false, soul_fire: false, lava: false, no_powder: false, climb: CLIMB, height: 0.0 };
}

/// navigation の is_amphibious が true のバニラのモブ（BDS 1.26.70.3 の behavior_packs の entities）。avoid_water でも水に入る
/// （スケルトンも追いかけ・歩き回りの両方で水を渡る）
pub fn amphibious(d: &super::defs::MobDef) -> bool {
    if let Some(x) = d.bpx.as_deref() {
        return x.navx.is_some_and(|n| n.is_amphibious);
    }
    matches!(
        d.id.strip_prefix("minecraft:").unwrap_or(""),
        "zombie" | "husk" | "frostbite" | "zombie_villager" | "zombie_villager_v2" | "drowned" | "skeleton" | "stray" | "bogged" | "parched" | "wither_skeleton" | "zombie_pigman" | "skeleton_horse" | "zoglin"
            | "guardian" | "elder_guardian" | "dolphin" | "turtle" | "axolotl" | "frog"
    )
}

/// 深さ 2 までの水の底から岸へ上がるモブ（is_amphibious で avoid_water でない物。ドラウンドは自分で泳ぐので除く）
pub fn fords(d: &super::defs::MobDef) -> bool {
    if let Some(x) = d.bpx.as_deref() {
        return x.navx.is_some_and(|n| n.is_amphibious && !n.avoid_water);
    }
    matches!(d.id.strip_prefix("minecraft:").unwrap_or(""), "zombie" | "husk" | "frostbite" | "zombie_villager" | "zombie_villager_v2")
}

/// モブの Gait。height = 体の高さ・fire_res = 火への耐性の効果がある・chasing = 相手を追いかけている
pub fn gait_of(d: &super::defs::MobDef, height: f32, fire_res: bool, chasing: bool) -> Gait {
    let id = d.id.strip_prefix("minecraft:").unwrap_or("");
    let harm = avoids_harm(d);
    let fireproof = (d.fire_immune || fire_res) && !harm;
    let nav = d.bpx.as_deref().and_then(|x| x.navx);
    let vanilla = d.bpx.is_none();
    Gait {
        carpet: amphibious(d) || (vanilla && id == "rabbit"),
        deep: fords(d),
        fireproof,
        fire: fireproof || (vanilla && chasing && matches!(id, "zombie" | "husk" | "zombie_villager" | "zombie_villager_v2")),
        soul_fire: !harm,
        lava: if vanilla { matches!(id, "strider" | "warden" | "wither_skeleton" | "zombie_pigman") } else { nav.is_some_and(|n| n.can_path_over_lava || n.can_walk_in_lava) },
        no_powder: vanilla && id == "goat",
        climb: if vanilla && id == "rabbit" { 1.125 } else { CLIMB },
        height: height.min(3.0),
    }
}

thread_local! {
    /// 道を探しているモブの見方（with_gait の間だけ）
    static GAIT: std::cell::Cell<Gait> = const { std::cell::Cell::new(Gait::PLAIN) };
}

/// モブの見方 g で f の中の道を探す
pub fn with_gait<R>(g: Gait, f: impl FnOnce() -> R) -> R {
    let prev = GAIT.with(|d| d.replace(g));
    let r = f();
    GAIT.with(|d| d.set(prev));
    r
}

fn gait() -> Gait {
    GAIT.with(|g| g.get())
}

/// 道を探すときの、モブごとの見方をまとめた物（ai.rs の ways が作る）
#[derive(Clone, Copy)]
pub struct Ways {
    pub pref: Option<&'static crate::game::bp::entity::parts::PrefPath>,
    pub opts: Option<Opts>,
    /// 木の扉を開けて（壊して）通る
    pub doors: bool,
    pub harm: bool,
    pub berry: bool,
    pub wide: i32,
    pub gait: Gait,
}

impl Ways {
    /// この見方で f を動かす
    pub fn run<R>(&self, f: impl FnOnce() -> R) -> R {
        with_pref(self.pref, || with_opts(self.opts, || with_doors(self.doors, || with_harm(self.harm, || with_berry(self.berry, || with_wide(self.wide, || with_gait(self.gait, f)))))))
    }
}

/// 立っている（on_ground の）体の位置 → 道の点。土の道・ソウルサンド・雪 7 枚などの上（端数が 0.6 より上）は、1 つ上のマスに立っていると見る
pub fn stand_node(pos: [f32; 3], wide: i32) -> [i32; 3] {
    let mut n = node_of(pos, wide);
    n[1] = (pos[1] + 0.399).floor() as i32;
    n
}

// ---- ブロックの性質（道だけで使う）----

/// 薄い板 1 枚（開いたトラップドア・開閉を問わず扉）。通れるかは、開閉ではなく進む向きで決まる:
/// 進む向きと平行な板は足の高さでも頭の高さでも素通り、垂直な板は、足の高さだけなら高さ 1.0 の段として跳び越え、頭の高さにあれば通れない
const PLATE: u16 = 1;
/// 箱があっても通り抜ける（はしご・足場・粉雪）
const THROUGH: u16 = 2;
/// 横からは素通り・上は床（足場・はしご・サンゴ・ポータル）。体が乗れるかは見ていない: サンゴの上へは踏み出して落ちる
const SCAFFOLD: u16 = 4;
const CARPET: u16 = 8;
/// 粉雪: 床として歩き、沈む
const POWDER: u16 = 16;
/// ソウルサンド: 床の高さは 0.875 と見る
const SINK: u16 = 32;
/// 逆さでない階段。上の 8 ビットは高い側の面
const STAIR: u16 = 64;
/// 上に立つ体の位置が、このブロックのマスの中になる床（土の道・耕地・雪の層）
const GROUND: u16 = 128;

/// 薄い板 1 枚の箱 → マスのどの面にあるか（−x 1・+x 2・−z 4・+z 8）。板でなければ 0
fn plate_face(b: &[[f32; 6]]) -> u16 {
    let Some(b) = b.first() else { return 0 };
    if b[3] - b[0] < 0.5 {
        if b[0] > 0.5 { 2 } else { 1 }
    } else if b[5] - b[2] < 0.5 {
        if b[2] > 0.5 { 8 } else { 4 }
    } else {
        0
    }
}

/// ブロックの性質（下の 8 ビット）と、板の面・階段の高い側（上の 8 ビット）
fn bits(sh: &Shared, h: u32) -> u16 {
    static T: std::sync::OnceLock<HashMap<u32, u16>> = std::sync::OnceLock::new();
    let t = T.get_or_init(|| {
        let mut m: HashMap<u32, u16> = HashMap::default();
        for b in &sh.blocks.states {
            let n = b.name.strip_prefix("minecraft:").unwrap_or("");
            let v = if n.ends_with("_door") || (n.ends_with("trapdoor") && b.states.int("open_bit") == Some(1)) {
                PLATE | (sh.tables.blocks.get(&b.network_hash).map_or(0, |p| plate_face(&p.boxes)) << 8)
            } else if n.ends_with("_stairs") && b.states.int("upside_down_bit") != Some(1) {
                // weirdo_direction（高い側）: 0 東・1 西・2 南・3 北
                let up: u16 = match b.states.int("weirdo_direction") {
                    Some(1) => 1,
                    Some(2) => 8,
                    Some(3) => 4,
                    _ => 2,
                };
                STAIR | (up << 8)
            } else if n.ends_with("_carpet") {
                CARPET
            } else if n.ends_with("_coral") || n.ends_with("_coral_fan") || n.ends_with("_coral_wall_fan") {
                SCAFFOLD
            } else {
                match n {
                    "scaffolding" | "ladder" => THROUGH | SCAFFOLD,
                    "portal" | "end_portal" => SCAFFOLD,
                    "powder_snow" => THROUGH | POWDER,
                    "soul_sand" => SINK,
                    "grass_path" | "farmland" | "snow_layer" => GROUND,
                    _ => continue,
                }
            };
            m.insert(b.network_hash, v);
        }
        m
    });
    t.get(&h).copied().unwrap_or(0)
}

/// 進む向き（dx, dz）に垂直な板の面
fn across(dx: i32, dz: i32) -> u8 {
    (if dx != 0 { 3 } else { 0 }) | (if dz != 0 { 12 } else { 0 })
}

/// 進む向き（dx, dz）の側の面
fn ahead(dx: i32, dz: i32) -> u8 {
    (if dx > 0 { 2 } else if dx < 0 { 1 } else { 0 }) | (if dz > 0 { 8 } else if dz < 0 { 4 } else { 0 })
}

/// 道の点 p（1 段上）へ、階段の低い側から上がるか。上がるなら跳ばない（0.5 ずつ歩いて上がる。BDS 1.26.70.3 12/24 bp/KaroStp10: 低い側からの
/// 階段だけ、体の高さが跳んだ時の 1.25 まで上がらない）
pub fn by_stairs(t: &mut Terrain, sh: &Shared, p: [i32; 3], dx: f32, dz: f32) -> bool {
    let v = bits(sh, t.block(sh, [p[0], p[1] - 1, p[2]]));
    let way = if dx.abs() > dz.abs() { ahead(dx.signum() as i32, 0) } else { ahead(0, dz.signum() as i32) };
    v & STAIR != 0 && (v >> 8) as u8 == way
}

/// 足を置ける所の見立て（Java の WalkNodeEvaluator の BlockPathTypes を簡単にしたもの）。foot・head は、足のマスとその上のマスの板の面
#[derive(Clone, Copy, PartialEq)]
enum Cell {
    /// 立てない（壁・柵の上・溶岩など）
    Blocked,
    /// 立てる。床の高さ（マスの下から。ふつう 0、ハーフの上なら 0.5、土の道の上なら −0.0625）と費用の上乗せ（×100）
    Open { floor: f32, malus: u32, nocut: bool, foot: u8, head: u8 },
    /// 体は入るが下が空いている（落ちる）
    Air { foot: u8, head: u8 },
}

impl Cell {
    /// 足と頭の高さの板の面
    fn plates(self) -> (u8, u8) {
        match self {
            Cell::Open { foot, head, .. } | Cell::Air { foot, head } => (foot, head),
            Cell::Blocked => (0, 0),
        }
    }
}

/// 触れると傷つくだけの物（avoid_damage_blocks のモブだけが、そばも避ける）
fn prickly(k: Kind) -> bool {
    match k {
        Kind::SweetBerry(_) => !BERRY_OK.with(|b| b.get()),
        Kind::Campfire(_) | Kind::Cactus => true,
        _ => false,
    }
}

/// avoid_damage_blocks のモブが、そばのマスにも入らない物（火も）
fn shunned(k: Kind) -> bool {
    prickly(k) || matches!(k, Kind::Fire(_))
}

/// 体の幅 wide の足場 p のそばに、触れると傷つく物があるか（同じ高さと 1 段下）。火も（BDS 1.26.70.3 12/24 bp/KaroStp10: 人を追うオオカミと
/// 食べ物に寄る牛は、火・魂の火・焚き火の 1 つ手前のマス〔奥 1.1〜1.4〕で止まる。マグマの床だけはふち〔2.1〕まで行く）
pub fn near_prickly(t: &mut Terrain, sh: &Shared, p: [i32; 3], wide: i32) -> bool {
    let (lo, hi) = ring(wide);
    let mut hot = |q: [i32; 3]| t.kind(sh, q).is_some_and(shunned);
    (lo..=hi).any(|dx| (lo..=hi).any(|dz| hot([p[0] + dx, p[1], p[2] + dz]) || hot([p[0] + dx, p[1] - 1, p[2] + dz])))
}

/// 「そば」の広さ（道の点からのマス）。体の幅が 1 マスより広いモブは 1 マス多い。
/// 両側がベリーの通りの幅を 1〜7 マスに変えて BDS 1.26.70.3 で測った（12/23 bp/Karo1223MhK）: 牛（幅 0.9）は 3 マスから、
/// 馬・ゴーレム（幅 1.4 = 2 マス）は 5 マスから動き、4 マスまでは 1 歩も動かない。5・6・7 マスの通りで体の真ん中がいた所は
/// 通りの真ん中から 0〜0.5・0〜1・−0.5〜1.5 で、道の点の前後 2 マスを見るとちょうど合う（3 マス以上の幅は同じ形で広げた＝推測）
fn ring(wide: i32) -> (i32, i32) {
    if wide > 1 { (-2, wide) } else { (-1, 1) }
}

/// 歩き回りの行き先の床に数えるブロック。ScriptAPI の Block.isSolid が BDS 1.26.70.3 で真の物（solid_blocks.txt。12/25 bp/KaroTr15 で全種を
/// 置いて読んだ）と、偽でも床に選ばれた FLOOR（bp/KaroTr23・KaroTr24: 土の道 236 対 256・耕地 93 対 105・ピストン 97 対 89・マングローブの根
/// 114 対 96。粘着ピストンは測らず、ピストンと同じと見た）。偽の物の残りは全部は測っていない。行動パックのブロックは、丸ごとの箱なら数える（測っていない）
fn solid(sh: &Shared, h: u32) -> bool {
    const FLOOR: [&str; 5] = ["grass_path", "farmland", "piston", "sticky_piston", "mangrove_roots"];
    static T: std::sync::OnceLock<std::collections::HashSet<u32>> = std::sync::OnceLock::new();
    let t = T.get_or_init(|| {
        let names: std::collections::HashSet<&str> = include_str!("solid_blocks.txt").split_whitespace().collect();
        let whole = |h: &u32| sh.tables.blocks.get(h).is_some_and(|p| matches!(p.boxes.as_slice(), [b] if b[..3].iter().all(|v| *v <= 0.0) && b[3..].iter().all(|v| *v >= 1.0)));
        let ok = |n: &str, h: &u32| n.strip_prefix("minecraft:").map_or_else(|| whole(h), |n| names.contains(n) || FLOOR.contains(&n));
        sh.blocks.states.iter().filter(|b| ok(&b.name, &b.network_hash)).map(|b| b.network_hash).collect()
    });
    t.contains(&h)
}

/// 歩き回りの行き先にしてよい床か（ai::random_spot）。よければ立つ高さ（p の下の面から）。
/// 床は solid のブロックだけ。BDS 1.26.70.3 12/25 bp/KaroTr21・23・24（真っ暗で、下にほかの床の無い箱。床の半分を物・半分を石にして、物の側 対
/// 石の側）: 石 94 対 113・石の上のカーペット 82 対 92。上付きハーフ 11 対 223・その上のカーペット 10 対 207・下付きハーフ 6 対 246・ガラス 7 対
/// 217・葉 6 対 204・チェスト 5 対 219・逆さ階段 4 対 222・ホッパー 17 対 98
/// 床に数えないブロックは素通しで、すぐ下の石の上（ハーフのマス）も選ぶ（bp/KaroTr5）。前は当たりの箱があればどれも床にしていて、
/// ハーフの足場の上を歩き回り、奥の床へまっすぐ行かなかった（#1560）。着けるかは見ない（12/24 bp/KaroWd1・2・KaroStp9）
pub fn stroll(t: &mut Terrain, sh: &Shared, p: [i32; 3], tall: i32, lava: bool) -> Option<f32> {
    with_gait(Gait { fireproof: true, lava, ..Gait::PLAIN }, || {
        let below = [p[0], p[1] - 1, p[2]];
        let on_lava = lava && matches!(t.kind(sh, below), Some(Kind::Lava));
        let (here, under_it) = (t.block(sh, p), t.block(sh, below));
        if !(on_lava || solid(sh, under_it)) || solid(sh, here) || dangerous(t, sh, p) {
            return None;
        }
        for dy in 1..tall {
            let q = [p[0], p[1] + dy, p[2]];
            let h = t.block(sh, q);
            if solid(sh, h) || !matches!(t.kind(sh, q), Some(Kind::Fire(_))) && dangerous(t, sh, q) {
                return None;
            }
        }
        // 足のマスに置いた 0.6 までの物は、その上
        let low = feet(t, sh, p).map_or(0.0, |f| f.0);
        Some(if low > 0.0 || on_lava { low } else { top(t, sh, below).min(1.0) - 1.0 })
    })
}

/// そこに立てる床か（ブリーズの跳ぶ先・歩く先）。よければ立つ高さ（p の下の面から）
pub fn spot(t: &mut Terrain, sh: &Shared, p: [i32; 3], tall: i32, lava: bool) -> Option<f32> {
    with_gait(Gait { fireproof: true, lava, ..Gait::PLAIN }, || {
        let (low, _) = feet(t, sh, p)?;
        let below = [p[0], p[1] - 1, p[2]];
        // 柵・塀の上と、床に見えるだけの物（はしご・サンゴ・ポータル）の上は、通り道にはなるが行き先には選ばない（選ぶかは BDS で測っていない）
        let h = t.block(sh, below);
        if top(t, sh, below) > 1.0 || (bits(sh, h) & SCAFFOLD != 0 && state::name(&sh.blocks, h) != "minecraft:scaffolding") {
            return None;
        }
        let floor = if low > 0.0 {
            low
        } else {
            match under(t, sh, below, false, true) {
                Under::Floor(f) => f,
                _ => return None,
            }
        };
        above(t, sh, p, floor, tall)?;
        Some(floor)
    })
}

/// 危ない（真上・中を通らない: 火・溶岩・サボテン・スイートベリー・焚き火）。火に強いモブなどの分は Gait。マグマは under で見る
fn hurts(k: Kind) -> bool {
    let g = gait();
    match k {
        Kind::Lava => !g.lava && !opts().is_some_and(|o| o.lava),
        Kind::Fire(n) => !g.fire && !(g.soul_fire && n > 1.5),
        Kind::Campfire(_) => !g.fireproof,
        // 育ち具合 0（苗）は傷つけないので、草と同じに通る（BDS 1.26.70.3 12/26 bp/KaroTrS7・KaroBer1: 底が茂みの溝に置いたスケルトンは、
        // 苗のマスへだけ歩いた。ゾンビ・村人も苗だけは渡る。
        // 牛・豚は苗も避ける〔prickly〕。前は誰もが苗も避けて、落ちた所から動かなかった）
        Kind::SweetBerry(g) => g > 0 && !BERRY_OK.with(|b| b.get()),
        Kind::Cactus => true,
        _ => false,
    }
}

fn dangerous(t: &mut Terrain, sh: &Shared, p: [i32; 3]) -> bool {
    t.kind(sh, p).is_some_and(hurts)
}

/// ブロックの当たりの上面（0 は箱なし。柵・塀は 1.5）
fn top(t: &mut Terrain, sh: &Shared, p: [i32; 3]) -> f32 {
    t.walk_boxes(sh, p).iter().map(|b| b[4]).fold(0.0f32, f32::max)
}

/// 板のブロック v（bits）の面。扉を開けて通るモブには、木の扉は無いのと同じ
fn plate(sh: &Shared, h: u32, v: u16) -> u8 {
    if DOORS.with(|d| d.get()) && is_wood_door(sh, h) { 0 } else { (v >> 8) as u8 }
}

/// 足のマスに体が入れるか。入れるなら（乗る高さ, 板の面）。床に置いた 0.6 までの物（ハーフ・カーペット・雪・ベッドなど）は、その上に立つ
fn feet(t: &mut Terrain, sh: &Shared, p: [i32; 3]) -> Option<(f32, u8)> {
    let h = t.block(sh, p);
    if h == sh.air {
        return Some((0.0, 0));
    }
    if dangerous(t, sh, p) {
        return None;
    }
    let v = bits(sh, h);
    if v & THROUGH != 0 {
        return Some((0.0, 0));
    }
    if v & PLATE != 0 {
        return Some((0.0, plate(sh, h, v)));
    }
    let low = top(t, sh, p);
    if low <= LOW { Some((low, 0)) } else { None }
}

/// 体の高さ
fn body(tall: i32) -> f32 {
    let h = gait().height;
    if h > 0.0 { h } else { tall as f32 }
}

/// 足のマスより上に、足の高さ floor の体が入るか。入るなら、そこの板の面。頭の高さの火は誰も避けない
fn above(t: &mut Terrain, sh: &Shared, p: [i32; 3], floor: f32, tall: i32) -> Option<u8> {
    let end = floor + body(tall) - 0.01;
    let mut faces = 0;
    let mut dy = 1;
    while (dy as f32) < end {
        let q = [p[0], p[1] + dy, p[2]];
        let h = t.block(sh, q);
        if h != sh.air {
            let v = bits(sh, h);
            if v & PLATE != 0 {
                faces |= plate(sh, h, v);
            } else if v & THROUGH == 0 {
                if !matches!(t.kind(sh, q), Some(Kind::Fire(_))) && dangerous(t, sh, q) {
                    return None;
                }
                let room = end - dy as f32;
                if t.walk_boxes(sh, q).iter().any(|b| b[1] < room) {
                    return None;
                }
            }
        }
        dy += 1;
    }
    Some(faces)
}

/// マスの中の高さ lo〜hi に、当たる箱が無い（板と通り抜ける物は数えない）
fn clear(t: &mut Terrain, sh: &Shared, q: [i32; 3], lo: f32, hi: f32) -> bool {
    let h = t.block(sh, q);
    h == sh.air || bits(sh, h) & (PLATE | THROUGH) != 0 || !t.walk_boxes(sh, q).iter().any(|b| b[4] > lo + 1e-3 && b[1] < hi)
}

/// 足のマスの下の見立て
enum Under {
    /// 立てないし、落ちもしない（溶岩・火の上など）
    No,
    /// 空いている（落ちる）
    Fall,
    /// 床。足の高さ（足のマスの下の面から）
    Floor(f32),
}

/// 足のマスの下 b が床か。
/// BDS 1.26.70.3 で、通路の床の 1 マスだけを約 110 種の物に替えて、村人を追うゾンビ・ウィザースケルトンが踏み出すかを見た（12/25 bp/KaroStp11）:
/// 当たりの箱のある物のほか、箱の無いサンゴ（生きた物・死んだ物・ファン）・ポータル・エンドポータル、はしごも床と見て踏み出す（乗れずに落ちる）。
/// 柵・塀・閉じたフェンスゲートの上も床（足の高さ 0.5）で、隣に 1 段か半段の足場があれば渡る（bp/KaroTrapA: 囲いの中で歩き回る牛も、
/// 足場が無ければ 1600 tick で 1 頭も出ず、柵の隣に 1 段・半段を置くと 100〜250 tick で出始めて全部出た）。
/// 看板・旗・松明・レバー・感圧板・糸・ツタ・クモの巣・草花・スカルクの筋・額縁・開いたフェンスゲートは穴と見て手前で止まる
fn under(t: &mut Terrain, sh: &Shared, b: [i32; 3], avoid_water: bool, magma: bool) -> Under {
    let h = t.block(sh, b);
    if h == sh.air {
        return Under::Fall;
    }
    let (g, o, v) = (gait(), opts(), bits(sh, h));
    // 水の中のサンゴは、水として見る
    if v & SCAFFOLD != 0 && (v & THROUGH != 0 || !t.is_water(sh, b)) {
        return Under::Floor(0.0);
    }
    if v & POWDER != 0 {
        return if g.no_powder { Under::No } else { Under::Floor(0.0) };
    }
    match t.kind(sh, b) {
        Some(Kind::Magma) if g.fireproof || magma => return Under::Floor(0.0),
        Some(Kind::Magma) => return Under::No,
        // can_path_over_lava: 溶岩の上も道にする
        Some(Kind::Lava) if !dangerous(t, sh, b) => return Under::Floor(0.0),
        _ => {}
    }
    if dangerous(t, sh, b) {
        return Under::No; // 溶岩・火・焚き火の上
    }
    // 柵・塀は 1.5。前は Java の FENCE と同じに「上には道を作らない」と見ていた。床からは 1.5 の段になるので、今も登れない
    let bt = if v & SINK != 0 { 0.875 } else { top(t, sh, b) };
    // 開いたトラップドア・扉の上は床ではない（進む向きに垂直な時だけ Search::step が床と見る）。
    // 0.6 までの物の上は、1 つ下のマスで「足のマスに置いた物」として見る
    if bt > LOW && v & (PLATE | THROUGH) == 0 {
        return Under::Floor(bt - 1.0);
    }
    if t.is_water(sh, b) {
        if avoid_water {
            return Under::No;
        }
        // can_path_over_water: 水面の上も道にする
        if o.is_some_and(|o| o.over_water) {
            return Under::Floor(0.0);
        }
        // 水面の上は立つ所ではない（Java は下の水のブロックへ落として WATER の点にする）。
        // 前は水面の上を費用なしの道にしていたので、岸に上がってから水面の上を戻る道になり、岸で行ったり来たりした
    }
    Under::Fall
}

/// p を足のマスにできるか。magma: マグマの上から歩き始めた（マグマの上も床）
fn cell(t: &mut Terrain, sh: &Shared, p: [i32; 3], tall: i32, avoid_water: bool, magma: bool) -> Cell {
    // 足の所に低い物（ハーフ・カーペット・雪）があれば、その上に立つ
    let Some((low, mut foot)) = feet(t, sh, p) else { return Cell::Blocked };
    let water = t.is_water(sh, p);
    if water && avoid_water {
        return Cell::Blocked;
    }
    if let Some(o) = opts() {
        if opt_blocked(t, sh, &o, p) {
            return Cell::Blocked;
        }
    }
    let below = [p[0], p[1] - 1, p[2]];
    let floor = if low > 0.0 {
        // 柵・塀の上に敷いたカーペット（低い物）: 当たりは柵の 1.5 が上に出ているので、立つ高さも柵の上。床からは登れず、
        // 隣に 1 段の足場があれば渡る（BDS 1.26.70.3 12/25 bp/KaroTrapA）。
        // 前は足の所に低い物があると下を見ず、牧場の柵＋カーペットの上を道にして越えていた（12/14 運営）
        let bt = top(t, sh, below);
        Some(if bt > 1.0 { low.max(bt - 1.0) } else { low })
    } else if water {
        Some(0.0)
    } else {
        match under(t, sh, below, avoid_water, magma) {
            Under::No => return Cell::Blocked,
            Under::Fall => None,
            Under::Floor(f) => Some(f),
        }
    };
    let at = floor.unwrap_or(0.0);
    let Some(mut head) = above(t, sh, p, at, tall) else { return Cell::Blocked };
    // 1 マスより広い体: 足場の四角の残りのマスも、体の高さまで空いている（足の高さは床の低い物 0.6 までなら乗れる）。
    // 前は幅を見ず、幅 1.6 の墓守（アドオンの大きいモンスター）やゴーレムが幅 1 の隙間を道にして入り込み、
    // 体の半分が両側のブロックに埋まったまま殴ってきた（12/20 #1545「ロードストーンと建造物に挟まれて連撃」）
    let wide = WIDE.with(|w| w.get());
    if wide > 1 {
        for ix in 0..wide {
            for iz in 0..wide {
                if ix == 0 && iz == 0 {
                    continue;
                }
                let q = [p[0] + ix, p[1], p[2] + iz];
                // 残りのマスも、ベリー・焚き火・火の中には入らない（箱が低いか無いので、前は幅 1.4 の馬・ゴーレムの半身が茂みを通った）
                match feet(t, sh, q) {
                    Some((_, f)) => foot |= f,
                    None if dangerous(t, sh, q) || top(t, sh, q) > at.max(0.0) + LOW => return Cell::Blocked,
                    None => {}
                }
                match above(t, sh, q, at, tall) {
                    Some(f) => head |= f,
                    None => return Cell::Blocked,
                }
            }
        }
        // 2 マス以上の体は、どちら向きの板にもつかえる
        if head != 0 {
            return Cell::Blocked;
        }
        if foot != 0 {
            foot = 15;
        }
    }
    let Some(floor) = floor else { return Cell::Air { foot, head } };
    // 費用: 水 8・溶岩と火のそば 8（Java の WATER / DANGER_FIRE）。ベリー・サボテン・焚き火のそばは、ふつうのモブには床と同じ（avoids_harm の測定）。
    // avoid_damage_blocks のモブは、触れると傷つく物のそばのマスには入らない（near_prickly の測り。前は費用を足すだけで、狭い所では通っていた）
    let harm = HARM.with(|h| h.get());
    let mut beside = false;
    let (lo, hi) = if harm { ring(wide) } else { (-1, 1) };
    for dx in lo..=hi {
        for dz in lo..=hi {
            for y in [p[1], p[1] - 1] {
                let Some(k) = t.kind(sh, [p[0] + dx, y, p[2] + dz]) else { continue };
                if harm && shunned(k) {
                    return Cell::Blocked;
                }
                beside |= (dx != 0 || dz != 0) && dx.abs() <= 1 && dz.abs() <= 1 && hurts(k) && !prickly(k);
            }
        }
    }
    let malus = 800 * (water as u32 + beside as u32);
    let nocut = beside || (DOORS.with(|d| d.get()) && is_wood_door(sh, t.block(sh, p)));
    Cell::Open { floor, malus, nocut, foot, head }
}

struct Search<'a> {
    cells: &'a mut HashMap<[i32; 3], Cell>,
    tall: i32,
    avoid_water: bool,
    /// マグマの上から始めた（Gait の fireproof でなくても、マグマの上を歩く）
    magma: bool,
}

impl Search<'_> {
    fn look(&mut self, t: &mut Terrain, sh: &Shared, p: [i32; 3]) -> Cell {
        if let Some(&c) = self.cells.get(&p) {
            return c;
        }
        let c = cell(t, sh, p, self.tall, self.avoid_water, self.magma);
        self.cells.insert(p, c);
        c
    }

    /// p が、1 マスより少し低い床（土の道・雪 7 枚など）のブロックそのものなら、その上のマス（node_of は土の道の上に立つ体を、土の道のマスと見る）
    fn settle(&mut self, t: &mut Terrain, sh: &Shared, p: [i32; 3]) -> [i32; 3] {
        let up = [p[0], p[1] + 1, p[2]];
        if self.look(t, sh, p) == Cell::Blocked && matches!(self.look(t, sh, up), Cell::Open { floor, .. } if floor < 0.0) { up } else { p }
    }

    /// cur（足の高さ cur_floor）から、足の高さ to（cur のマスの下の面から）へ跳んで上がれるか: 段の高さと、頭の上の空き
    fn rise(&self, t: &mut Terrain, sh: &Shared, cur: [i32; 3], cur_floor: f32, to: f32) -> bool {
        // can_jump が false なら登らない
        if opts().is_some_and(|o| !o.jump) || to - cur_floor > gait().climb + 1e-3 {
            return false;
        }
        let h = body(self.tall);
        let (lo, hi) = (cur_floor + h, to + h - 0.01);
        let mut dy = lo.floor() as i32;
        while (dy as f32) < hi {
            if !clear(t, sh, [cur[0], cur[1] + dy, cur[2]], lo - dy as f32, hi - dy as f32) {
                return false;
            }
            dy += 1;
        }
        true
    }

    /// cur から横へ 1 つ（dx,dz）動いた先の足の位置（登る・落ちるを含む）
    fn step(&mut self, t: &mut Terrain, sh: &Shared, cur: [i32; 3], cur_floor: f32, dx: i32, dz: i32) -> Option<([i32; 3], Cell)> {
        let np = [cur[0] + dx, cur[1], cur[2] + dz];
        let up = [np[0], np[1] + 1, np[2]];
        // 今のマスの、出て行く側の頭の高さに板がある（扉のマスから扉の側へは出られない）
        let here = self.look(t, sh, cur).plates();
        if here.1 & ahead(dx, dz) != 0 {
            return None;
        }
        let hit = across(dx, dz);
        let c = self.look(t, sh, np);
        let (foot, head) = c.plates();
        if head & hit != 0 {
            return None;
        }
        if foot & hit != 0 || here.0 & ahead(dx, dz) != 0 {
            // 進む向きをふさぐ板が足の高さだけ（開いたトラップドア）: 高さ 1.0 の段として跳び越える。上のマスの下は板なので、床の無い所
            let u = self.look(t, sh, up);
            let (f, h) = u.plates();
            if u == Cell::Blocked || (f | h) & hit != 0 || !self.rise(t, sh, cur, cur_floor, 1.0) {
                return None;
            }
            return Some((up, Cell::Open { floor: 0.0, malus: 0, nocut: true, foot: 0, head: 0 }));
        }
        match c {
            Cell::Open { .. } => Some((np, c)),
            Cell::Blocked => {
                // 1 段登る（跳ぶ）
                let u = self.look(t, sh, up);
                let Cell::Open { floor, foot, head, .. } = u else { return None };
                if (foot | head) & hit != 0 || !self.rise(t, sh, cur, cur_floor, 1.0 + floor) {
                    return None;
                }
                // 1 段上のカーペットへは、両用のモブとウサギだけが上がる（始めの床がハーフ・カーペットでも同じ）
                if !gait().carpet && bits(sh, t.block(sh, up)) & CARPET != 0 {
                    return None;
                }
                Some((up, u))
            }
            Cell::Air { .. } => {
                // 下が開いたトラップドアで、板が進む向きに垂直: 足の高さの板と同じ 1.0 の段の上と見て踏み出す（板が薄いので、たいてい落ちる）。
                // 平行な板は無いのと同じ（BDS 1.26.70.3 12/25 bp/KaroStp11・KaroTrapA: 床の穴の開いたトラップドアへ、垂直な 2 向きだけ踏み出し、平行な 2 向きは手前で止まる。上付き・下付きとも）
                if dx == 0 || dz == 0 {
                    let h = t.block(sh, [np[0], np[1] - 1, np[2]]);
                    let v = bits(sh, h);
                    if v & PLATE != 0 && (v >> 8) as u8 & hit != 0 && state::name(&sh.blocks, h).ends_with("trapdoor") {
                        return Some((np, Cell::Open { floor: 0.0, malus: 0, nocut: true, foot: 0, head: 0 }));
                    }
                }
                // 落ちる（3 段まで。preferred_path の max_fall_blocks があればその段数）
                let fall = PREF.with(|d| d.get()).map_or(3, |p| p.max_fall.max(1));
                for dy in 1..=fall {
                    let q = [np[0], np[1] - dy, np[2]];
                    match self.look(t, sh, q) {
                        c @ Cell::Open { .. } => return Some((q, c)),
                        Cell::Air { .. } => continue,
                        Cell::Blocked => return None,
                    }
                }
                None
            }
        }
    }
}

/// start から goal への道（足元のブロックの列。start は含まない）。
/// Java の PathFinder / WalkNodeEvaluator に合わせた A*: 8 方向（斜めは両隣が通れる時だけ）・1 段登る・3 段まで落ちる・
/// 費用は 3 次元の距離 + 水/危ない所 8、見込みは目標までの距離×1.5。届かなければいちばん近づけた所まで
/// （BDS 1.26.70.3 も同じ: 12/24 bp/KaroWd2 で、囲いの外の行き先へは、囲いの中で 3 次元の距離がいちばん近い所まで歩いた）。
pub fn find(t: &mut Terrain, sh: &Shared, start: [i32; 3], goal: [i32; 3], tall: i32, avoid_water: bool, max_nodes: usize) -> Vec<[i32; 3]> {
    find_nodes(t, sh, start, goal, tall, avoid_water, max_nodes).into_iter().map(|n| n.p).collect()
}

/// マグマの上に立っているか（足のマス p）。avoid_damage_blocks でないモブは、マグマの上から始めるとマグマの上を自由に歩く
/// （BDS 1.26.70.3 12/24 bp/KaroStp9: 5×16 のマグマの真ん中に置いたゾンビ・村人・クリーパー・羊・スケルトンなどは歩き回り、外へ出ると戻らない。
/// 牛・豚・オオカミ・アイアンゴーレムは 1 歩も動かない）
fn on_magma(t: &mut Terrain, sh: &Shared, p: [i32; 3]) -> bool {
    !HARM.with(|h| h.get()) && matches!(t.kind(sh, [p[0], p[1] - 1, p[2]]), Some(Kind::Magma))
}

pub fn find_nodes(t: &mut Terrain, sh: &Shared, start: [i32; 3], goal: [i32; 3], tall: i32, avoid_water: bool, max_nodes: usize) -> Vec<Node> {
    let dist = |a: [i32; 3], b: [i32; 3]| {
        let (x, y, z) = ((a[0] - b[0]) as f32, (a[1] - b[1]) as f32, (a[2] - b[2]) as f32);
        (x * x + y * y + z * z).sqrt()
    };
    // 見立ての覚え（同じ所を何度も調べない）
    // 初めから場所を取っておく（伸ばすたびの入れ直しをしない）
    let mut cells: HashMap<[i32; 3], Cell> = HashMap::with_capacity_and_hasher(200, Default::default());
    let magma = on_magma(t, sh, start);
    let mut sx = Search { cells: &mut cells, tall, avoid_water, magma };
    let start = sx.settle(t, sh, start);
    // 行き先は床のブロックだけ（仕事場の書見台・チェストなどは、上に乗らずに隣で止まる）
    let goal = if bits(sh, t.block(sh, goal)) & GROUND != 0 { sx.settle(t, sh, goal) } else { goal };
    let h = |p: [i32; 3]| (dist(p, goal) * 150.0) as u32;
    let mut open = BinaryHeap::new();
    // 場所 → (来た所, g, 床の高さ, nocut)
    let mut came: HashMap<[i32; 3], ([i32; 3], u32, f32, bool)> = HashMap::with_capacity_and_hasher(100, Default::default());
    let mut closed: HashMap<[i32; 3], ()> = HashMap::with_capacity_and_hasher(50, Default::default());
    let start_floor = match sx.look(t, sh, start) {
        Cell::Open { floor, .. } => floor,
        _ => 0.0,
    };
    came.insert(start, (start, 0, start_floor, false));
    open.push(Reverse((h(start), start)));
    let mut best = (h(start), 0u32, start);
    // 行き先が立てない所（仕事場のブロック・ベッドなど）: 隣（上下 1 段まで）に着いたら終わる。
    // 前は着けない行き先を max_nodes まで調べ尽くしてから一番近い所を返していた（結果はほぼ同じで、村人 50 体を出した直後に
    // 1 tick 3〜5ms かかった。#1545）
    let goal_open = matches!(sx.look(t, sh, goal), Cell::Open { .. });
    let deep = gait().deep;
    let mut n = 0;
    while let Some(Reverse((_, cur))) = open.pop() {
        if closed.insert(cur, ()).is_some() {
            continue;
        }
        if cur == goal {
            best = (0, 0, cur);
            break;
        }
        if !goal_open && cur != start && (cur[0] - goal[0]).abs() <= 1 && (cur[2] - goal[2]).abs() <= 1 && (cur[1] - goal[1]).abs() <= 1 {
            best = (h(cur), came[&cur].1, cur);
            break;
        }
        n += 1;
        if n > max_nodes {
            break;
        }
        let (_, g, cur_floor, _) = came[&cur];
        let mut card: [Option<([i32; 3], Cell)>; 4] = [None; 4];
        for (i, (dx, dz)) in [(1, 0), (-1, 0), (0, 1), (0, -1)].into_iter().enumerate() {
            card[i] = sx.step(t, sh, cur, cur_floor, dx, dz);
        }
        let mut cands: Vec<([i32; 3], Cell)> = card.iter().flatten().copied().collect();
        // 斜め: 両隣（x と z）が通れて、どちらも今より高くない時だけ（Java の isDiagonalValid）。板のあるマスのまわりは斜めに通らない
        let bare = sx.look(t, sh, cur).plates() == (0, 0);
        for (dx, dz, ix, iz) in [(1, 1, 0, 2), (1, -1, 0, 3), (-1, 1, 1, 2), (-1, -1, 1, 3)] {
            let (Some(a), Some(b)) = (card[ix], card[iz]) else { continue };
            if !bare || a.0[1] > cur[1] || b.0[1] > cur[1] || a.1.plates() != (0, 0) || b.1.plates() != (0, 0) {
                continue;
            }
            if sx.look(t, sh, [cur[0] + dx, cur[1], cur[2] + dz]).plates() != (0, 0) {
                continue;
            }
            // 斜めの先の頭の高さも、両隣で空いている（角をすり抜けない）
            if let Some(d) = sx.step(t, sh, cur, cur_floor, dx, dz) {
                if d.0[1] <= cur[1] || (pass(t, sh, [a.0[0], d.0[1] + tall - 1, a.0[2]]) && pass(t, sh, [b.0[0], d.0[1] + tall - 1, b.0[2]])) {
                    cands.push(d);
                }
            }
        }
        // 深さ 2 の水の底から水面のマスへ（Gait::deep。もっと深い所では沈んで底を歩く）
        if deep && t.is_water(sh, cur) && in_ford(t, sh, cur) {
            let q = [cur[0], cur[1] + 1, cur[2]];
            if t.is_water(sh, q) {
                let c = sx.look(t, sh, q);
                cands.push((q, c));
            }
        }
        for (np, c) in cands {
            let Cell::Open { floor, malus, nocut, .. } = c else { continue };
            if closed.contains_key(&np) {
                continue;
            }
            let ng = g + (dist(cur, np) * 100.0) as u32 + malus + pref_cost(t, sh, cur, np);
            if came.get(&np).is_none_or(|x| ng < x.1) {
                came.insert(np, (cur, ng, floor, nocut));
                let hn = h(np);
                open.push(Reverse((ng + hn, np)));
                // いちばん近づけた所（同じなら歩く距離の短い方）
                if hn < best.0 || (hn == best.0 && ng < best.1) {
                    best = (hn, ng, np);
                }
            }
        }
    }
    let mut path = vec![];
    let mut p = best.2;
    while p != start {
        let c = came[&p];
        path.push(Node { p, nocut: c.3, floor: c.2 });
        p = c.0;
        if path.len() > 256 {
            break;
        }
    }
    path.reverse();
    path
}

/// 深さ 2 までの水の中か（p は水のマス）。ゾンビの仲間は、ここでだけ水面のマスへ上がって岸に着く
/// （BDS 1.26.70.3 12/24 bp/KaroStp4: 幅 3・深さ 2 の水をゾンビは 192 tick で渡り、ウィザースケルトン・ゾンビピグリンは底で止まった）
pub fn in_ford(t: &mut Terrain, sh: &Shared, p: [i32; 3]) -> bool {
    let mut n = 1;
    for dy in [1, -1] {
        let mut y = p[1] + dy;
        while n <= 2 && t.is_water(sh, [p[0], y, p[2]]) {
            n += 1;
            y += dy;
        }
    }
    n <= 2
}

/// 近くの相手へ、道を使わずまっすぐ向かってよいか: start から goal の列まで（横 3 マスまで）、まっすぐの線の上のマスが同じ高さで続いていて、
/// 板・火・水・壁にさえぎられない。相手がブロックのふちに立っている（goal の列だけが宙）のはよい。高さの差は呼ぶ側が見る。
/// 前は 2 ブロック以内なら何があってもまっすぐ向かい、火やマグマへ入り、ガラスごしの相手へ跳ね続けた
/// （BDS 1.26.70.3 12/24 bp/KaroStp7: 壁の向こうの相手には、近づける所で止まって待つ。200 tick で跳んだ回数 0）
pub fn straight(t: &mut Terrain, sh: &Shared, start: [i32; 3], goal: [i32; 3], tall: i32) -> bool {
    let mut cells: HashMap<[i32; 3], Cell> = HashMap::default();
    let magma = on_magma(t, sh, start);
    let mut sx = Search { cells: &mut cells, tall, avoid_water: false, magma };
    let (mut cur, mut floor) = (sx.settle(t, sh, start), 0.0);
    if let Cell::Open { floor: f, .. } = sx.look(t, sh, cur) {
        floor = f;
    }
    for _ in 0..4 {
        let (dx, dz) = ((goal[0] - cur[0]).signum(), (goal[2] - cur[2]).signum());
        if dx == 0 && dz == 0 {
            return true;
        }
        // 斜めは、両隣も同じ高さで通れて板が無い時だけ
        if dx != 0 && dz != 0 {
            for (x, z) in [(dx, 0), (0, dz)] {
                match sx.step(t, sh, cur, floor, x, z) {
                    Some((q, c)) if q[1] == cur[1] && c.plates() == (0, 0) => {}
                    _ => return false,
                }
            }
        }
        let np = [cur[0] + dx, cur[1], cur[2] + dz];
        match sx.step(t, sh, cur, floor, dx, dz) {
            Some((q, Cell::Open { floor: f, .. })) if q == np => (cur, floor) = (np, f),
            _ => return (np[0], np[2]) == (goal[0], goal[2]) && sx.look(t, sh, np) == Cell::Air { foot: 0, head: 0 },
        }
    }
    false
}

/// 通り道に物を 1 つ置いた道（BDS 1.26.70.3 で測った表と同じか）。本物の Shared（バニラの表）の上で、Terrain の覚えにブロックを並べて試す
#[cfg(test)]
mod obstacle_tests {
    use super::*;
    use crate::game::blocks::state::V;

    fn shared() -> Shared {
        let _ = crate::data::vanilla();
        Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap())
    }
    fn b(sh: &Shared, name: &str, st: &[(&str, V)]) -> u32 {
        state::of(&sh.blocks, &format!("minecraft:{name}"), st).unwrap_or_else(|| panic!("{name} が無い"))
    }
    /// x = −4〜8・z = −4〜4 の石の床（y=199）。x < 2 の床は from、x = 2 の列は under（床）と col（200 から上）
    fn lane(sh: &Shared, from: u32, under: u32, col: &[u32]) -> Terrain {
        let stone = b(sh, "stone", &[]);
        let mut t = Terrain::default();
        for x in -4..=8 {
            for z in -4..=4 {
                t.memo.insert([x, 199, z], if x == 2 { under } else if x < 2 { from } else { stone });
                for y in 200..=207 {
                    t.memo.insert([x, y, z], if x == 2 { col.get((y - 200) as usize).copied().unwrap_or(sh.air) } else { sh.air });
                }
            }
        }
        t
    }
    const ZOMBIE: Gait = Gait { carpet: true, soul_fire: true, deep: true, height: 1.9, ..Gait::PLAIN };
    const CREEPER: Gait = Gait { soul_fire: true, height: 1.8, ..Gait::PLAIN };
    const COW: Gait = Gait { height: 1.3, ..Gait::PLAIN };
    const PIGMAN: Gait = Gait { carpet: true, soul_fire: true, fireproof: true, fire: true, lava: true, height: 1.9, ..Gait::PLAIN };

    /// (0,200,0) から (5,200,0) への道。着いたら道の点のいちばん高い y、着かなければ None
    fn go(t: &mut Terrain, sh: &Shared, g: Gait, avoid_water: bool) -> Option<i32> {
        let tall = g.height.ceil() as i32;
        let r = with_gait(g, || find(t, sh, [0, 200, 0], [5, 200, 0], tall, avoid_water, 2000));
        (r.last() == Some(&[5, 200, 0])).then(|| r.iter().map(|p| p[1]).max().unwrap())
    }

    #[test]
    fn steps() {
        let sh = shared();
        let stone = b(&sh, "stone", &[]);
        let snow = |h: i32| b(&sh, "snow_layer", &[("height", V::I(h))]);
        let lid = b(&sh, "trapdoor", &[]);
        let (path, soul) = (b(&sh, "grass_path", &[]), b(&sh, "soul_sand", &[]));
        // (始めの床, 段の上に置く物, 登るか)
        for (from, on, ok) in [
            (stone, sh.air, true),
            (stone, snow(1), true),  // 1.125
            (stone, lid, true),      // 1.1875
            (stone, snow(2), false), // 1.25
            (path, snow(1), true),   // 1.1875
            (path, lid, false),      // 1.25
            (soul, sh.air, true),    // 1.125
            (soul, snow(1), false),  // 1.25
        ] {
            let mut t = lane(&sh, from, stone, &[stone, on]);
            assert_eq!(go(&mut t, &sh, COW, true).is_some(), ok, "床 {} の上に {}", state::name(&sh.blocks, from), state::name(&sh.blocks, on));
        }
        // 1 段上のカーペットへは、両用のモブだけ。同じ高さのカーペットは誰でも
        let rug = b(&sh, "white_carpet", &[]);
        let mut t = lane(&sh, stone, stone, &[stone, rug]);
        assert_eq!((go(&mut t, &sh, COW, true), go(&mut t, &sh, ZOMBIE, true)), (None, Some(201)));
        let mut t = lane(&sh, stone, stone, &[rug]);
        assert_eq!(go(&mut t, &sh, COW, true), Some(200));
    }

    #[test]
    fn thin_plates() {
        let sh = shared();
        let stone = b(&sh, "stone", &[]);
        let trap = |d: i32| b(&sh, "trapdoor", &[("open_bit", V::I(1)), ("direction", V::I(d))]);
        let door = |d: &str, open: i32| b(&sh, "spruce_door", &[("minecraft:cardinal_direction", V::S(d)), ("open_bit", V::I(open))]);
        // 進む向きは +x。direction 0・1 の板は x の面（垂直）、2・3 は z の面（平行）
        for d in 0..4 {
            let up = if d < 2 { 201 } else { 200 };
            let mut t = lane(&sh, stone, stone, &[trap(d)]);
            assert_eq!(go(&mut t, &sh, ZOMBIE, true), Some(up), "トラップドア {d}");
            let mut t = lane(&sh, stone, stone, &[trap(d), trap(d)]);
            assert_eq!(go(&mut t, &sh, ZOMBIE, true), if d < 2 { None } else { Some(200) }, "2 段 {d}");
            // 頭の高さだけ
            let mut t = lane(&sh, stone, stone, &[sh.air, trap(d)]);
            assert_eq!(go(&mut t, &sh, ZOMBIE, true), if d < 2 { None } else { Some(200) }, "頭 {d}");
        }
        // 扉は開閉ではなく板の向き: 閉じた扉でも、平行なら通る
        for (d, open, ok) in [("south", 0, false), ("west", 0, true), ("south", 1, true), ("west", 1, false)] {
            let mut t = lane(&sh, stone, stone, &[door(d, open), door(d, open)]);
            assert_eq!(go(&mut t, &sh, ZOMBIE, true).is_some(), ok, "扉 {d} 開 {open}");
            assert!(with_doors(true, || go(&mut t, &sh, ZOMBIE, true)).is_some(), "扉を開けるモブ {d} 開 {open}");
        }
        // 穴の上の開いたトラップドア: 進む向きに垂直な板だけ床と見る
        for d in 0..4 {
            let mut t = lane(&sh, stone, trap(d), &[]);
            assert_eq!(go(&mut t, &sh, ZOMBIE, true), (d < 2).then_some(200), "床のトラップドア {d}");
        }
    }

    #[test]
    fn false_floors() {
        let sh = shared();
        let stone = b(&sh, "stone", &[]);
        // 床の 1 マスだけを替える → 踏み出すか
        for (names, ok) in [
            (&["dead_bubble_coral_wall_fan", "bubble_coral_wall_fan", "dead_tube_coral_fan", "dead_tube_coral", "tube_coral", "ladder", "portal", "end_portal"][..], true),
            (&["oak_fence", "cobblestone_wall", "stone_brick_wall", "fence_gate"][..], true),
            (&["torch", "wall_sign", "wall_banner", "lever", "stone_pressure_plate", "vine", "web", "short_grass", "trip_wire", "frame"][..], false),
        ] {
            for n in names {
                for g in [ZOMBIE, COW, PIGMAN] {
                    let mut t = lane(&sh, stone, b(&sh, n, &[]), &[]);
                    assert_eq!(go(&mut t, &sh, g, true), ok.then_some(200), "{n}");
                }
            }
        }
        // 床に立てた柵は（上にカーペットがあっても）越えない。隣に 1 段・半段の足場があれば越える
        let rug = b(&sh, "white_carpet", &[]);
        let slab = b(&sh, "smooth_stone_slab", &[("minecraft:vertical_half", V::S("bottom"))]);
        for n in ["oak_fence", "stone_brick_wall"] {
            let f = b(&sh, n, &[]);
            for col in [vec![f], vec![f, rug]] {
                for (step, ok) in [(sh.air, None), (stone, Some(201)), (slab, Some(201))] {
                    let mut t = lane(&sh, stone, stone, &col);
                    t.memo.insert([1, 200, 0], step);
                    assert_eq!(go(&mut t, &sh, ZOMBIE, true), ok, "{n} {} 足場 {}", col.len(), state::name(&sh.blocks, step));
                }
            }
        }
    }

    #[test]
    fn heat() {
        let sh = shared();
        let stone = b(&sh, "stone", &[]);
        let (fire, soul, magma, lava) = (b(&sh, "fire", &[]), b(&sh, "soul_fire", &[]), b(&sh, "magma", &[]), b(&sh, "lava", &[]));
        let camp = |out: i32| b(&sh, "campfire", &[("extinguished", V::I(out))]);
        let hunt = Gait { fire: true, ..ZOMBIE }; // 追いかけている間
        // 足のマスの物・床 → クリーパー・追いかけるゾンビ・ゾンビピグリン
        for (under, col, ok) in [
            (stone, vec![fire], [false, true, true]),
            (stone, vec![soul], [true, true, true]),
            (stone, vec![camp(0)], [false, false, true]),
            (stone, vec![camp(1)], [true, true, true]),
            (magma, vec![], [false, false, true]),
            (lava, vec![], [false, false, true]),
            // 頭の高さの火は誰も避けない
            (stone, vec![sh.air, fire], [true, true, true]),
        ] {
            let mut t = lane(&sh, stone, under, &col);
            let got = [CREEPER, hunt, PIGMAN].map(|g| go(&mut t, &sh, g, false).is_some());
            assert_eq!(got, ok, "床 {}・{:?}", state::name(&sh.blocks, under), col.iter().map(|&c| state::name(&sh.blocks, c)).collect::<Vec<_>>());
        }
        // avoid_damage_blocks のモブは、火の 1 つ手前のマスで止まる。マグマはふちまで
        for (under, col, end) in [(stone, vec![soul], 0), (stone, vec![camp(0)], 0), (magma, vec![], 1)] {
            let mut t = lane(&sh, stone, under, &col);
            let r = with_harm(true, || with_gait(COW, || find(&mut t, &sh, [-2, 200, 0], [5, 200, 0], 2, false, 2000)));
            assert_eq!(r.last().map(|p| p[0]), Some(end), "{r:?}");
        }
        // マグマの上から始めると、avoid_damage_blocks でないモブだけがマグマの上を歩く
        let mut t = lane(&sh, magma, magma, &[]);
        assert!(go(&mut t, &sh, CREEPER, false).is_some());
        assert_eq!(with_harm(true, || go(&mut t, &sh, COW, false)), None);
    }

    #[test]
    fn water_and_head_room() {
        let sh = shared();
        let stone = b(&sh, "stone", &[]);
        let water = b(&sh, "water", &[]);
        let mut t = lane(&sh, stone, water, &[]);
        assert_eq!((go(&mut t, &sh, COW, true), go(&mut t, &sh, COW, false)), (None, Some(200)));
        // 頭の高さの上付きハーフ（隙間 1.5）: 高さ 1.3 の牛は通り、1.9 のゾンビは通らない
        let slab = b(&sh, "smooth_stone_slab", &[("minecraft:vertical_half", V::S("top"))]);
        let mut t = lane(&sh, stone, stone, &[sh.air, slab]);
        assert_eq!((go(&mut t, &sh, COW, true), go(&mut t, &sh, ZOMBIE, true)), (Some(200), None));
        // 粉雪・足場は通り抜ける。粉雪の床は歩く（ヤギだけ避ける）
        for n in ["powder_snow", "scaffolding"] {
            let x = b(&sh, n, &[]);
            let mut t = lane(&sh, stone, stone, &[x, x]);
            assert_eq!(go(&mut t, &sh, ZOMBIE, true), Some(200), "{n}");
        }
        let mut t = lane(&sh, stone, b(&sh, "powder_snow", &[]), &[]);
        assert_eq!((go(&mut t, &sh, COW, true), go(&mut t, &sh, Gait { no_powder: true, ..COW }, true)), (Some(200), None));
    }

    #[test]
    fn straight_line() {
        let sh = shared();
        let stone = b(&sh, "stone", &[]);
        let glass = b(&sh, "glass", &[]);
        let mut open = lane(&sh, stone, stone, &[]);
        let mut wall = lane(&sh, stone, stone, &[glass, glass]);
        for g in [[3, 200, 0], [3, 200, 1], [1, 200, 0]] {
            assert!(with_gait(ZOMBIE, || straight(&mut open, &sh, [1, 200, 0], g, 2)), "{g:?}");
        }
        assert!(!with_gait(ZOMBIE, || straight(&mut wall, &sh, [1, 200, 0], [3, 200, 0], 2)));
        // 穴のふち: 穴の上にいる相手へは行き、穴の向こうの相手へは行かない
        let mut hole = lane(&sh, stone, sh.air, &[]);
        assert!(with_gait(ZOMBIE, || straight(&mut hole, &sh, [1, 200, 0], [2, 200, 0], 2)));
        assert!(!with_gait(ZOMBIE, || straight(&mut hole, &sh, [1, 200, 0], [3, 200, 0], 2)));
        // 道は、着けなければガラスの手前で終わる
        let r = with_gait(ZOMBIE, || find(&mut wall, &sh, [-1, 200, 0], [4, 200, 0], 2, false, 2000));
        assert_eq!(r.last(), Some(&[1, 200, 0]), "{r:?}");
    }

    #[test]
    fn stroll_spots() {
        let sh = shared();
        let stone = b(&sh, "stone", &[]);
        let (magma, path, fence, water) = (b(&sh, "magma", &[]), b(&sh, "grass_path", &[]), b(&sh, "oak_fence", &[]), b(&sh, "water", &[]));
        let at = |under: u32, col: &[u32]| {
            let mut t = lane(&sh, stone, under, col);
            stroll(&mut t, &sh, [2, 200, 0], 2, false)
        };
        assert_eq!(at(stone, &[]), Some(0.0));
        let (slab, carpet, glass, mud) = (b(&sh, "normal_stone_slab", &[("minecraft:vertical_half", V::S("top"))]), b(&sh, "white_carpet", &[]), b(&sh, "glass", &[]), b(&sh, "mud", &[]));
        assert_eq!(at(stone, &[carpet]), Some(0.0625));
        assert!(at(mud, &[]).is_some());
        assert_eq!(at(path, &[]), Some(0.9375 - 1.0));
        for h in [slab, glass] {
            assert_eq!(at(h, &[]), None);
            assert_eq!(at(h, &[carpet]), None);
        }
        assert_eq!(at(stone, &[slab]), Some(0.0));
        assert_eq!(at(magma, &[]), Some(0.0));
        assert_eq!(at(stone, &[water]), Some(0.0));
        assert_eq!(at(fence, &[]), None);
        assert_eq!(at(water, &[]), None);
        assert_eq!(at(stone, &[stone]), None);
    }
}
