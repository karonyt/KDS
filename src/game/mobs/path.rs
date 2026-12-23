//! 軽い A*（ブロックの格子。4 方向・1 段登る・3 段まで下りる）。調べる数に上限があり、届かなければ近づけた所までの道を返す。

use super::physics::Terrain;
use crate::game::session::Shared;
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
    use crate::game::survival::Kind;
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

/// 道の 1 歩（足元のブロック）。nocut: 角を切って先へ進んではいけない所（扉・危ない所のそば。Java の canCutCorner）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Node {
    pub p: [i32; 3],
    pub nocut: bool,
}

/// 足を置ける所の見立て（Java の WalkNodeEvaluator の BlockPathTypes を簡単にしたもの）。
#[derive(Clone, Copy, PartialEq)]
enum Cell {
    /// 立てない（壁・柵の上・溶岩など）
    Blocked,
    /// 立てる。床の高さ（ブロックの下から。ふつう 0、ハーフの上なら 0.5）と費用の上乗せ（×100）
    Open { floor: f32, malus: u32, nocut: bool, water: bool },
    /// 体は入るが下が空いている（落ちる）
    Air,
}

/// 触れると傷つくだけの物（avoid_damage_blocks のモブだけが、そばも避ける）
fn prickly(t: &mut Terrain, sh: &Shared, p: [i32; 3]) -> bool {
    use crate::game::survival::Kind;
    match t.kind(sh, p) {
        Some(Kind::SweetBerry(_)) => !BERRY_OK.with(|b| b.get()),
        k => matches!(k, Some(Kind::Campfire(_) | Kind::Cactus)),
    }
}

/// 体の幅 wide の足場 p のそばに、触れると傷つく物があるか（同じ高さと 1 段下）
pub fn near_prickly(t: &mut Terrain, sh: &Shared, p: [i32; 3], wide: i32) -> bool {
    let (lo, hi) = ring(wide);
    (lo..=hi).any(|dx| (lo..=hi).any(|dz| prickly(t, sh, [p[0] + dx, p[1], p[2] + dz]) || prickly(t, sh, [p[0] + dx, p[1] - 1, p[2] + dz])))
}

/// 「そば」の広さ（道の点からのマス）。体の幅が 1 マスより広いモブは 1 マス多い。
/// 両側がベリーの通りの幅を 1〜7 マスに変えて BDS 1.26.70.3 で測った（12/23 bp/Karo1223MhK）: 牛（幅 0.9）は 3 マスから、
/// 馬・ゴーレム（幅 1.4 = 2 マス）は 5 マスから動き、4 マスまでは 1 歩も動かない。5・6・7 マスの通りで体の真ん中がいた所は
/// 通りの真ん中から 0〜0.5・0〜1・−0.5〜1.5 で、道の点の前後 2 マスを見るとちょうど合う（3 マス以上の幅は同じ形で広げた＝推測）
fn ring(wide: i32) -> (i32, i32) {
    if wide > 1 { (-2, wide) } else { (-1, 1) }
}

/// 歩き回りの行き先にしてよいか（ai::random_spot）: 立てる所。マグマの上も草と同じに選ぶ（下の cell と同じ測定）。
/// harm（avoid_damage_blocks）のモブは、ベリー・サボテン・焚き火のそばを選ばない（Java の LandRandomPos が、費用の上乗せのある点を外すのと同じ）
pub fn stroll_ok(t: &mut Terrain, sh: &Shared, p: [i32; 3], tall: i32, wide: i32, harm: bool) -> bool {
    use crate::game::survival::Kind;
    let magma = matches!(t.kind(sh, [p[0], p[1] - 1, p[2]]), Some(Kind::Magma));
    let ok = if magma { (0..tall).all(|dy| t.passable(sh, [p[0], p[1] + dy, p[2]])) } else { walkable(t, sh, p, tall, true) };
    // 行き先の体の真ん中は、このマスの真ん中
    ok && !(harm && near_prickly(t, sh, node_of([p[0] as f32 + 0.5, p[1] as f32, p[2] as f32 + 0.5], wide), wide))
}

/// 危ない（真上・中を通らない: 火・溶岩・サボテン・スイートベリー・焚き火）。
/// マグマは入らない: BDS 1.26.70.3 では avoid_damage_blocks が true の牛・ゴーレムも、草のマスと同じ割合でマグマの上を歩く
/// （12/23 bp/Karo1223MhA・MhJ: 1 m 歩くごとに踏む数は 牛 0.06・オオカミ 0.04・村人 0.05・羊 0.07・ニワトリ 0.04。
/// 前は通れない所にしていて、乗ってしまうと抜ける道も無く、立ったまま焼け死んだ）
fn dangerous(t: &mut Terrain, sh: &Shared, p: [i32; 3]) -> bool {
    use crate::game::survival::Kind;
    match t.kind(sh, p) {
        Some(Kind::Lava) => !opts().is_some_and(|o| o.lava),
        Some(Kind::SweetBerry(_)) => !BERRY_OK.with(|b| b.get()),
        k => matches!(k, Some(Kind::Fire(_) | Kind::Campfire(_) | Kind::Cactus)),
    }
}

/// ブロックの当たりの上面（0 は箱なし。柵・塀は 1.5）
fn top(t: &mut Terrain, sh: &Shared, p: [i32; 3]) -> f32 {
    t.walk_boxes(sh, p).iter().map(|b| b[4]).fold(0.0f32, f32::max)
}

fn cell(t: &mut Terrain, sh: &Shared, p: [i32; 3], tall: i32, avoid_water: bool) -> Cell {
    // 足の所に低い物（ハーフ・カーペット・雪）があれば、その上に立つ
    let low = if pass(t, sh, p) { 0.0 } else { top(t, sh, p) };
    if low > 0.6 {
        return Cell::Blocked;
    }
    let need = if low > 0.0 { ((low + tall as f32) - 0.01).ceil() as i32 } else { tall };
    for dy in if low > 0.0 { 1 } else { 0 }..need {
        if !pass(t, sh, [p[0], p[1] + dy, p[2]]) {
            return Cell::Blocked;
        }
    }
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
                if !pass(t, sh, q) && (top(t, sh, q) > low.max(0.0) + 0.6 || dangerous(t, sh, q)) {
                    return Cell::Blocked;
                }
                for dy in 1..need {
                    if !pass(t, sh, [q[0], q[1] + dy, q[2]]) {
                        return Cell::Blocked;
                    }
                }
            }
        }
    }
    use crate::game::survival::Kind;
    let water = matches!(t.kind(sh, p), Some(Kind::Water(_)));
    if water && avoid_water {
        return Cell::Blocked;
    }
    let o = opts();
    if let Some(o) = &o {
        if opt_blocked(t, sh, o, p) {
            return Cell::Blocked;
        }
    }
    // 柵・塀の上には道を作らない（Java の FENCE）
    let below = [p[0], p[1] - 1, p[2]];
    // 柵・塀の上に敷いたカーペット（低い物）も柵のまま（当たりは柵の 1.5 が上に出ている。BDS では越えない）。
    // 前は足の所に低い物があると下を見ず、牧場の柵＋カーペットの上を道にして越えていた（12/14 運営）
    if low > 0.0 && top(t, sh, below) > 1.0 {
        return Cell::Blocked;
    }
    if low == 0.0 && !water {
        let bt = top(t, sh, below);
        if bt > 1.0 {
            return Cell::Blocked;
        }
        if !t.standable(sh, below) && !matches!(t.kind(sh, below), Some(Kind::Magma)) {
            if t.is_water(sh, below) {
                if avoid_water {
                    return Cell::Blocked;
                }
                // can_path_over_water: 水面の上も道にする
                if o.is_some_and(|o| o.over_water) {
                    return Cell::Open { floor: 0.0, malus: 0, nocut: false, water: false };
                }
                // 水面の上は立つ所ではない（Java は下の水のブロックへ落として WATER の点にする）。
                // 前は水面の上を費用なしの道にしていたので、岸に上がってから水面の上を戻る道になり、岸で行ったり来たりした
                return Cell::Air;
            } else if o.is_some_and(|o| o.lava) && matches!(t.kind(sh, below), Some(Kind::Lava)) {
                // can_path_over_lava: 溶岩の上も道にする
                return Cell::Open { floor: 0.0, malus: 0, nocut: false, water: false };
            } else if dangerous(t, sh, below) {
                return Cell::Blocked; // 溶岩・焚き火の上
            } else {
                return Cell::Air;
            }
        }
    }
    // 費用: 水 8・危ない物のそば 8（Java の WATER / DANGER_FIRE / DANGER_OTHER）。
    // 溶岩・火のそばはどのモブも、ベリー・サボテン・焚き火のそばは avoid_damage_blocks のモブだけ（avoids_harm の測定）
    let mut malus = if water { 800 } else { 0 };
    let mut nocut = DOORS.with(|d| d.get()) && is_wood_door(sh, t.block(sh, p));
    let harm = HARM.with(|h| h.get());
    let near = |t: &mut Terrain, q: [i32; 3]| dangerous(t, sh, q) && (harm || !prickly(t, sh, q));
    'n: for dx in -1..=1 {
        for dz in -1..=1 {
            if (dx != 0 || dz != 0) && (near(t, [p[0] + dx, p[1], p[2] + dz]) || near(t, [p[0] + dx, p[1] - 1, p[2] + dz])) {
                malus += 800;
                nocut = true;
                break 'n;
            }
        }
    }
    if harm && wide > 1 && !nocut && near_prickly(t, sh, p, wide) {
        malus += 800;
        nocut = true;
    }
    Cell::Open { floor: low, malus, nocut, water }
}

struct Search<'a> {
    cells: &'a mut HashMap<[i32; 3], Cell>,
    tall: i32,
    avoid_water: bool,
}

impl Search<'_> {
    fn look(&mut self, t: &mut Terrain, sh: &Shared, p: [i32; 3]) -> Cell {
        if let Some(&c) = self.cells.get(&p) {
            return c;
        }
        let c = cell(t, sh, p, self.tall, self.avoid_water);
        self.cells.insert(p, c);
        c
    }

    /// cur から横へ 1 つ（dx,dz）動いた先の足の位置（登る・落ちるを含む）
    fn step(&mut self, t: &mut Terrain, sh: &Shared, cur: [i32; 3], cur_floor: f32, dx: i32, dz: i32) -> Option<([i32; 3], Cell)> {
        let np = [cur[0] + dx, cur[1], cur[2] + dz];
        match self.look(t, sh, np) {
            c @ Cell::Open { .. } => Some((np, c)),
            Cell::Blocked => {
                // can_jump が false なら登らない
                if opts().is_some_and(|o| !o.jump) {
                    return None;
                }
                // 1 段登る（跳ぶ）: 頭の上が空いていて、上の所が立てる。登る高さは 1.0 まで（Java は 1.125。BDS 1.26.70.3 は石＋カーペット 1.0625 の囲いから牛・羊・ニワトリが出ない 12/14）
                if !pass(t, sh, [cur[0], cur[1] + self.tall, cur[2]]) {
                    return None;
                }
                let up = [np[0], np[1] + 1, np[2]];
                match self.look(t, sh, up) {
                    c @ Cell::Open { floor, .. } if 1.0 + floor - cur_floor <= 1.0 + 1e-3 => Some((up, c)),
                    _ => None,
                }
            }
            Cell::Air => {
                // 落ちる（3 段まで。preferred_path の max_fall_blocks があればその段数）
                let fall = PREF.with(|d| d.get()).map_or(3, |p| p.max_fall.max(1));
                for dy in 1..=fall {
                    let q = [np[0], np[1] - dy, np[2]];
                    match self.look(t, sh, q) {
                        c @ Cell::Open { .. } => return Some((q, c)),
                        Cell::Air => continue,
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
/// 費用は 3 次元の距離 + 水/危ない所 8、見込みは目標までの距離×1.5。届かなければいちばん近づけた所まで。
pub fn find(t: &mut Terrain, sh: &Shared, start: [i32; 3], goal: [i32; 3], tall: i32, avoid_water: bool, max_nodes: usize) -> Vec<[i32; 3]> {
    find_nodes(t, sh, start, goal, tall, avoid_water, max_nodes).into_iter().map(|n| n.p).collect()
}

pub fn find_nodes(t: &mut Terrain, sh: &Shared, start: [i32; 3], goal: [i32; 3], tall: i32, avoid_water: bool, max_nodes: usize) -> Vec<Node> {
    let dist = |a: [i32; 3], b: [i32; 3]| {
        let (x, y, z) = ((a[0] - b[0]) as f32, (a[1] - b[1]) as f32, (a[2] - b[2]) as f32);
        (x * x + y * y + z * z).sqrt()
    };
    let h = |p: [i32; 3]| (dist(p, goal) * 150.0) as u32;
    // 見立ての覚え（同じ所を何度も調べない）
    let mut cells: HashMap<[i32; 3], Cell> = HashMap::default();
    let mut sx = Search { cells: &mut cells, tall, avoid_water };
    let mut open = BinaryHeap::new();
    // 場所 → (来た所, g, 床の高さ, nocut)
    let mut came: HashMap<[i32; 3], ([i32; 3], u32, f32, bool)> = HashMap::default();
    let mut closed: HashMap<[i32; 3], ()> = HashMap::default();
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
        // 斜め: 両隣（x と z）が通れて、どちらも今より高くない時だけ（Java の isDiagonalValid）
        for (dx, dz, ix, iz) in [(1, 1, 0, 2), (1, -1, 0, 3), (-1, 1, 1, 2), (-1, -1, 1, 3)] {
            let (Some(a), Some(b)) = (card[ix], card[iz]) else { continue };
            if a.0[1] > cur[1] || b.0[1] > cur[1] {
                continue;
            }
            // 斜めの先の頭の高さも、両隣で空いている（角をすり抜けない）
            if let Some(d) = sx.step(t, sh, cur, cur_floor, dx, dz) {
                if d.0[1] <= cur[1] || (pass(t, sh, [a.0[0], d.0[1] + tall - 1, a.0[2]]) && pass(t, sh, [b.0[0], d.0[1] + tall - 1, b.0[2]])) {
                    cands.push(d);
                }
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
        path.push(Node { p, nocut: c.3 });
        p = c.0;
        if path.len() > 256 {
            break;
        }
    }
    path.reverse();
    path
}
