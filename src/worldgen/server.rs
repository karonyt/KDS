//! サーバーとのつなぎ: 地上のまだ無いチャンクを別スレッドで作り、ワールド（KWF）へ入れる。
//!
//! - KARO_WORLD のワールドで、保存されていない地上のチャンクだけを作る（保存済みのチャンクは変えない）。
//! - 種は level.dat の RandomSeed。KARO_WORLDGEN=0 で止める。スレッドの数は KARO_WORLDGEN_THREADS（既定 CPU の数−1・上限なし・0 か負の数で CPU を全部）。
//! - 作ったチャンクは編集と同じ道（source.rs の edited）に入り、保存で書かれる。2 度目は作らない。
//! - 地形の種類は level.dat の Generator（BDS 1.26.66 で確かめた値: level-type=DEFAULT→1、FLAT→2、LEGACY→0。VOID は BDS が受け付けず 1）。
//!   1 はバニラの地形、2 はフラット（FlatWorldLayers の層どおり）、ほかは作らない（今までどおり空のまま）。
//! - フラットの層（BDS で確かめた）: block_layers を y の下から積む。world_version が "version.post_1_18" なら y=-64 から、
//!   無ければ y=0 から（下は空気）。層の書き方が無い・読めないときは 岩盤 1・土 2・草 1、バイオームは 1（平原）。
//!   biome_id は統合版のバイオーム番号。空気 1 層なら空気だけのチャンク（BDS も高さ 0・サブチャンク無し）。

use super::pool::{Pool, Shared};
use super::{Generated, Overworld};
use std::sync::{Arc, OnceLock};

/// サブチャンク（y, 1 層目 4096, 2 層目（水））
pub type Subs = Vec<(i8, Vec<u32>, Option<Vec<u32>>)>;

pub enum Server {
    Vanilla {
        pool: Pool,
        shared: Arc<Shared>,
        /// 生成ブロック番号 → 統合版のハッシュ
        hashes: Vec<u32>,
        /// 生成ブロック番号 → 水の中にある（統合版は 2 層目に水を置く）
        in_water: Vec<bool>,
        water: u32,
        air: u32,
        /// Java バイオーム番号 → 統合版のバイオーム番号
        biome_ids: Vec<u32>,
        /// 行動パックの独自バイオーム（custom_biome.rs）と、生成ブロック番号 → 地表の種類
        custom: Option<(super::custom_biome::Custom, Vec<u8>)>,
        /// 行動パックの生成ルール（鉱石・野生の作物。pack_feature.rs）
        feats: Option<super::pack_feature::PackFeat>,
    },
    /// どのチャンクも同じ
    Flat { subs: Subs, data3d: Vec<u8> },
}

static SERVER: OnceLock<Server> = OnceLock::new();
/// ネザー（1）とエンド（2）。バニラの地形のワールドだけ
static OTHER: OnceLock<Vec<(i32, Server)>> = OnceLock::new();

pub fn get() -> Option<&'static Server> {
    SERVER.get()
}

/// 地図の行き先の構造物を探す（findNearestMapStructure。keys は minecraft:buried_treasure など。どれか 1 つでよい。radius はチャンクの輪の数）
pub fn locate_map(dim: i32, keys: &[&str], x: i32, z: i32, radius: i32, skip: &dyn Fn(i32, i32) -> bool) -> Option<([i32; 3], (i32, i32))> {
    let Some(Server::Vanilla { shared, .. }) = get_dim(dim) else { return None };
    let st = &shared.ow.structures;
    let ids = st.struct_ids(keys);
    if ids.is_empty() {
        eprintln!("地図: 行き先の構造物 {keys:?} が地形生成の表に無い");
        return None;
    }
    st.locate_any(&shared.ow.dim, &ids, x, z, radius, skip, None).map(|(p, c, _)| (p, c))
}

/// 探検家の地図の下書き（Java の MapItem.renderBiomePreviewMap）: 地図の画素ごとに、水の印のバイオーム
/// （バイオームの印 #water_on_map_outlines = 海・川・沼・マングローブの沼）か。
/// 画素 (列 c, 行 r) は (x0 + c*step, 0, z0 + r*step) のバイオーム（Java と同じく y = 0）。並びは r*128 + c。
pub fn map_water(dim: i32, x0: i32, z0: i32, step: i32) -> Option<Vec<bool>> {
    let Some(Server::Vanilla { shared, .. }) = get_dim(dim) else { return None };
    let d = &shared.ow.dim;
    let pts: Vec<(i32, i32)> = (0..128).flat_map(|r| (0..128).map(move |c| (x0 + c * step, z0 + r * step))).collect();
    let ids = super::structure::biomes_at(d, 0, &pts);
    Some(ids.iter().map(|&b| d.biomes.names.get(b as usize).is_some_and(|n| water_on_map(n))).collect())
}

/// バイオームの印 #water_on_map_outlines（Java: #is_ocean・#is_river・swamp・mangrove_swamp）
pub fn water_on_map(name: &str) -> bool {
    let n = name.trim_start_matches("minecraft:");
    n.contains("ocean") || n.contains("river") || n == "swamp" || n == "mangrove_swamp"
}

/// /locate structure: keys のどれかの構造物のうち、(x, z) にいちばん近いもの。
/// 戻り値は (位置, 始まりのチャンク, 始まりの箱 [x0, z0, x1, z1])。要塞は輪の位置から（位置はポータルの部屋）
pub fn locate_structure(dim: i32, keys: &[&str], x: i32, z: i32, radius: i32, budget: std::time::Duration) -> Option<([i32; 3], (i32, i32), [i32; 4])> {
    let Some(Server::Vanilla { shared, .. }) = get_dim(dim) else { return None };
    let st = &shared.ow.structures;
    if keys.len() == 1 && keys[0] == "minecraft:stronghold" {
        let d = |p: &[i32; 3]| ((p[0] - x) as f64).powi(2) + ((p[2] - z) as f64).powi(2);
        let (p, c) = st.strongholds(&shared.ow.dim).into_iter().min_by(|a, b| d(&a.0).total_cmp(&d(&b.0)))?;
        return Some((p, c, [p[0], p[2], p[0], p[2]]));
    }
    let ids = st.struct_ids(keys);
    if ids.is_empty() {
        return None;
    }
    st.locate_any(&shared.ow.dim, &ids, x, z, radius, &|_, _| false, Some(std::time::Instant::now() + budget)).map(|(p, c, s)| {
        // 始まりの箱の代わりに最初の部品の箱（跡地・試練の間の /locate はこの真ん中を返す。BDS で 18 か所確かめた）
        let b = s.pieces.first().map(|q| q.core().bb).unwrap_or(s.bb);
        (p, c, [b.x0, b.z0, b.x1, b.z1])
    })
}

/// /locate biome: 生成の仕組み（気候の雑音）から探す。まだ作っていない所・洞窟のバイオームも見つかる（BDS と同じ）。
/// want は統合版のバイオーム番号。(x, z) から四角の輪で外へ step ブロックおき、radius ブロックまで。
pub fn locate_biome(dim: i32, want: u32, x: i32, z: i32, radius: i32, step: i32) -> Option<[i32; 3]> {
    let Some(Server::Vanilla { shared, biome_ids, .. }) = get_dim(dim) else { return None };
    let d = &shared.ow.dim;
    if !biome_ids.contains(&want) {
        return None;
    }
    let mut ctx = super::density::Ctx::new(&d.graph, 1 << 28, 1 << 28, d.min_y, d.noise_height);
    let (mut col, mut scratch) = (vec![], vec![]);
    for r in 0..=(radius / step.max(1)) {
        for i in -r..=r {
            let ring: [(i32, i32); 4] = [(i, -r), (i, r), (-r, i), (r, i)];
            for (k, (dx, dz)) in ring.into_iter().enumerate() {
                if r == 0 && k > 0 || (k >= 2 && (i == -r || i == r)) {
                    continue;
                }
                let (bx, bz) = (x + dx * step, z + dz * step);
                d.biome_column(&mut ctx, bx & !3, bz & !3, &mut col, &mut scratch);
                let hit: Vec<usize> = col.iter().enumerate().filter(|(_, b)| biome_ids.get(**b as usize) == Some(&want)).map(|(q, _)| q).collect();
                if hit.is_empty() {
                    continue;
                }
                // 地表のバイオームは海面の高さ、洞窟のバイオームは当たった範囲のまん中
                let sea = ((63 - d.min_y) / 4) as usize;
                let q = if hit.contains(&sea) { sea } else { hit[hit.len() / 2] };
                return Some([bx, d.min_y + q as i32 * 4, bz]);
            }
        }
    }
    None
}

/// その位置を箱に含む構造物の名前（Java の名前。ScriptAPI の getGeneratedStructures 用）
pub fn structures_at(dim: i32, x: i32, y: i32, z: i32) -> Vec<String> {
    let Some(Server::Vanilla { shared, .. }) = get_dim(dim) else { return vec![] };
    let st = &shared.ow.structures;
    st.starts_in_chunk(&shared.ow.dim, x.div_euclid(16), z.div_euclid(16))
        .iter()
        .filter(|s| s.bb.inside(x, y, z))
        .map(|s| st.key_of(s).to_string())
        .collect()
}

/// チャンクごとの構造物の答えを、別のスレッドで作って覚えておく（湧きの判定用）。
/// 構造物の始まりを初めて組み立てる所は 1 回で数百 ms かかることがあり、本体のスレッドで作るとその tick が止まる（12/23）。
/// まだ無ければ None を返して作り始める。湧きは 10 tick ごとに何度も試すので、その回は湧かないだけで次から答えがある
pub struct Later<T: 'static> {
    done: std::sync::Mutex<std::collections::HashMap<(i32, i32), Option<Vec<T>>>>,
    make: fn(i32, i32) -> Vec<T>,
}

impl<T: Clone + Send> Later<T> {
    fn new(make: fn(i32, i32) -> Vec<T>) -> Self {
        Self { done: Default::default(), make }
    }

    pub fn get(&'static self, cx: i32, cz: i32) -> Option<Vec<T>> {
        type Job = Box<dyn FnOnce() + Send>;
        static WORKER: OnceLock<std::sync::mpsc::Sender<Job>> = OnceLock::new();
        let mut g = self.done.lock().unwrap();
        if let Some(v) = g.get(&(cx, cz)) {
            return v.clone();
        }
        // 1 チャンク数十バイト。歩き回って増え続けないように、ときどき捨てる
        if g.len() >= 50_000 {
            g.clear();
        }
        g.insert((cx, cz), None);
        drop(g);
        let tx = WORKER.get_or_init(|| {
            let (tx, rx) = std::sync::mpsc::channel::<Job>();
            let _ = std::thread::Builder::new().name("spawn-structs".into()).spawn(move || rx.into_iter().for_each(|j| {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(j));
            }));
            tx
        });
        let _ = tx.send(Box::new(move || {
            let v = (self.make)(cx, cz);
            self.done.lock().unwrap().insert((cx, cz), Some(v));
        }));
        None
    }
}

/// 海底神殿の箱（小さい角・大きい角）のうち、このチャンクにかかるもの
pub static MONUMENTS: std::sync::LazyLock<Later<[i32; 6]>> = std::sync::LazyLock::new(|| {
    Later::new(|cx, cz| {
        let Some(Server::Vanilla { shared, .. }) = get_dim(0) else { return vec![] };
        let v = shared.ow.structures.starts_in_chunk_of(&shared.ow.dim, cx, cz, &|k| k == "minecraft:monument");
        v.iter().map(|s| [s.bb.x0, s.bb.y0, s.bb.z0, s.bb.x1, s.bb.y1, s.bb.z1]).collect()
    })
});
pub static HUT_SPOTS: std::sync::LazyLock<Later<[i32; 4]>> = std::sync::LazyLock::new(|| Later::new(hut_spots_in_chunk));
pub static OUTPOST_SPOTS: std::sync::LazyLock<Later<[i32; 4]>> = std::sync::LazyLock::new(|| Later::new(outpost_spots_in_chunk));
pub static FORTRESS_SPOTS: std::sync::LazyLock<Later<[i32; 4]>> = std::sync::LazyLock::new(|| Later::new(fortress_spots_in_chunk));

/// このチャンクにある、地形生成が作ったネザー要塞の湧き場所（x, z, 下の y, 上の y）。
/// 統合版の要塞の湧き（構造物の湧き）は、要塞の部品の箱をチャンクで切った箱ごとに 1 列: x・z は切った箱の真ん中
/// （(小 + 大) / 2。合計が奇数なら大きい方。12/26 BDS 1.26.70.3 bp/KaroFo1: 正と負の座標の 47 か所が全部合った。前は 0 の方へ切り捨てで、
/// 正の座標では 1 マス小さい方へずれていた）、高さは箱の下から上。12/19 BDS 1.26.70.3 で、資源1 の古い要塞の 6 か所の湧き場所が
/// 19 マスの橋の箱をチャンクで切った真ん中と合った（推測の形。BDS の要塞の部品そのものは読めないので、6 か所で確かめただけ）。
/// 出典: minecraft.wiki Mob_spawning（Bedrock: "Structure spawn attempts occur at specific relative X and Z coordinates"）・
/// Nether_Fortress（Bedrock: 湧く所は 4〜11 マスおきの列・"structure spawns occur in the northwest corner of blocks"）
fn fortress_spots_in_chunk(cx: i32, cz: i32) -> Vec<[i32; 4]> {
    let Some(Server::Vanilla { shared, .. }) = get_dim(1) else { return vec![] };
    let st = &shared.ow.structures;
    let (bx0, bz0, bx1, bz1) = (cx * 16, cz * 16, cx * 16 + 15, cz * 16 + 15);
    let mut out = vec![];
    for s in st.starts_in_chunk_of(&shared.ow.dim, cx, cz, &|k| k.ends_with("fortress")) {
        for p in &s.pieces {
            let b = p.core().bb;
            let (x0, x1, z0, z1) = (b.x0.max(bx0), b.x1.min(bx1), b.z0.max(bz0), b.z1.min(bz1));
            if x0 > x1 || z0 > z1 {
                continue;
            }
            let spot = [(x0 + x1 + 1) >> 1, (z0 + z1 + 1) >> 1, b.y0, b.y1];
            if !out.contains(&spot) {
                out.push(spot);
            }
        }
    }
    out
}

/// このチャンクにある、地形生成が作った沼の小屋の湧き場所（x, z, 下の y, 上の y。12/25）。
/// 統合版は小屋に 1 マスだけ: 床の上、作業台の 2 つ手前（minecraft.wiki Swamp_Hut）。作業台は部品の中の (3, 2, 6)・床は y 1 なので、
/// (3, 2, 4) = 小屋の箱（7×7×9）の真ん中。高さは置くときに箱の中の地面の高さの平均へ動く（scattered.rs の average_ground）ので、
/// 同じ平均を地形の計算から出し、床の上の 1 段と、ずれたときのために上下 1 を返す（屋根の上には届かない）
fn hut_spots_in_chunk(cx: i32, cz: i32) -> Vec<[i32; 4]> {
    let Some(Server::Vanilla { shared, .. }) = get_dim(0) else { return vec![] };
    let dim = &shared.ow.dim;
    let mut out = vec![];
    for s in shared.ow.structures.starts_in_chunk_of(dim, cx, cz, &|k| k.ends_with("swamp_hut")) {
        for p in &s.pieces {
            let b = p.core().bb;
            let cols: Vec<i32> = (b.x0..=b.x1).flat_map(|x| (b.z0..=b.z1).map(move |z| (x, z))).map(|(x, z)| dim.base_height_hm(x, z, false)).collect();
            let y0 = cols.iter().sum::<i32>() / (cols.len() as i32).max(1);
            out.push([(b.x0 + b.x1) / 2, (b.z0 + b.z1) / 2, y0 + 1, y0 + 3]);
        }
    }
    out
}

/// このチャンクにある、地形生成が作った前哨基地の湧き場所（x, z, 下の y, 上の y。12/20）。
/// 統合版は塔と建物の箱をチャンクで切った箱ごとに 1 列（structure/outpost.rs の spots）。12/25 までは Java の板（feature_plate）の箱からも
/// 列を出していて、塔でも建物でもない所に湧いていた（#1560）
fn outpost_spots_in_chunk(cx: i32, cz: i32) -> Vec<[i32; 4]> {
    let Some(Server::Vanilla { shared, .. }) = get_dim(0) else { return vec![] };
    let v = shared.ow.structures.starts_in_chunk_of(&shared.ow.dim, cx, cz, &|k| k.ends_with("pillager_outpost"));
    v.iter().flat_map(|s| super::structure::outpost::spots(&s.pieces, cx, cz)).collect()
}

/// 次元ごと（0 地上・1 ネザー・2 エンド）
pub fn get_dim(dim: i32) -> Option<&'static Server> {
    if dim == 0 {
        return get();
    }
    OTHER.get()?.iter().find(|(d, _)| *d == dim).map(|(_, s)| s)
}

/// その次元に当てる行動パックの生成ルール（できているチャンクへ鉱石をあとから足すのにも使う。world/backfill.rs）
pub fn pack_feats(dim: i32) -> Option<&'static super::pack_feature::PackFeat> {
    match get_dim(dim)? {
        Server::Vanilla { feats, .. } => feats.as_ref(),
        Server::Flat { .. } => None,
    }
}

/// バニラの地形生成のエンドの柱 10 本 (x, z, 半径, 高さ)。エンドを作っていなければ None
pub fn end_spikes() -> Option<[(i32, i32, i32, i32); 10]> {
    let Server::Vanilla { shared, .. } = get_dim(2)? else { return None };
    let v = super::feature::end_spikes(shared.ow.seed);
    let mut out = [(0, 0, 0, 0); 10];
    for (o, &(x, z, r, h, _)) in out.iter_mut().zip(v.iter()) {
        *o = (x, z, r, h);
    }
    Some(out)
}

/// 統合版の次元の高さ（ブロック）。ネザー 0〜128、エンド 0〜256
fn dim_height(dim: i32) -> i32 {
    match dim {
        1 => 128,
        2 => 256,
        _ => 384,
    }
}

/// バニラの地形の、1 つの次元のつなぎを作る（karo-worldgen packores も使う）
pub fn vanilla(seed: i64, kind: i32, blocks: &crate::data::Blocks, fallback: u32, air: u32, threads: usize) -> Server {
    let ow = Arc::new(Overworld::new_dim(seed, kind));
    let mut missing = vec![];
    let hashes: Vec<u32> = ow
        .reg
        .list
        .iter()
        .map(|j| {
            super::bedrock::resolve(blocks, j).unwrap_or_else(|| {
                missing.push(format!("{}{:?}", j.name, j.props));
                fallback
            })
        })
        .collect();
    if !missing.is_empty() {
        eprintln!("地形生成: 次元 {kind} で統合版に見つからないブロック {missing:?}");
    }
    // 12/13: waterlogged を書いていない状態は Java の既定の状態。サンゴ（生きているもの・死んだもの）・サンゴの扇・壁のサンゴの扇・シーピクルスは
    // 既定が waterlogged=true なので水の層を付ける（地物の random_block #corals・rotated #wall_corals は名前だけで、前は水が被っていなかった）
    let default_wet = |n: &str| n.ends_with("_coral") || n.ends_with("_coral_fan") || n.ends_with("_coral_wall_fan") || n == "minecraft:sea_pickle";
    let in_water: Vec<bool> = ow
        .reg
        .list
        .iter()
        .map(|j| match j.props.iter().find(|(k, _)| k == "waterlogged") {
            Some((_, v)) => v == "true",
            None => matches!(j.name.as_str(), "minecraft:seagrass" | "minecraft:tall_seagrass" | "minecraft:kelp" | "minecraft:kelp_plant") || default_wet(&j.name),
        })
        .collect();
    let water = hashes[super::blocks::WATER as usize];
    let biome_ids = super::bedrock::biome_ids(&ow.dim.biomes);
    // 1 段目の写しの数（1 つ約 245KB。12/7 160→48: 約 39MB→12MB。KARO_PROTO_CACHE で変えられる）
    // 12/11: スレッドが多いと 48 では足りず、同じ 1 段目を何度も作り直していた（7 スレッドで毎秒 28 個 → 160 で 58 個）。
    // 12/13 から 1 つ作るのにまわり 5×5（25 個）を使うので、スレッド 1 本につき 40 個ぶん持つ（10 スレッドで 400 個・約 100MB）。
    // 12/21: 24 個ぶんでは足りず、1 チャンクに 1 段目を 4〜9 回作っていた（karo-worldgen gen の「1 段目」）
    let cap = std::env::var("KARO_PROTO_CACHE").ok().and_then(|v| v.parse().ok()).unwrap_or((threads * 40).max(100));
    let shared = Arc::new(Shared::new(ow, cap));
    let pool = Pool::start(shared.clone(), threads, kind);
    let custom = if kind == 0 { custom_of(seed, &shared.ow, blocks) } else { None };
    // 生成ルールはどの次元にも当てる（出る所はバイオームの条件で決まる）。ネザー・エンドは出るバイオームが決まっているので、
    // 当たらないルールを先に外す。地上は独自バイオームに置き換わる所もあるので、全部持つ
    let feats = super::pack_feature::PackFeat::load(seed, blocks, air, (kind != 0).then_some(&biome_ids[..]));
    if let Some(f) = &feats {
        eprintln!("地形生成: 行動パックの生成ルール {} 個{}", f.len(), ["", "（ネザー）", "（エンド）"][kind.clamp(0, 2) as usize]);
    }
    Server::Vanilla { pool, shared, hashes, in_water, water, air, biome_ids, custom, feats }
}

/// 独自バイオーム（行動パックの biomes/*.json）。無ければ None
fn custom_of(seed: i64, ow: &Overworld, blocks: &crate::data::Blocks) -> Option<(super::custom_biome::Custom, Vec<u8>)> {
    let raw: &[u8] = include_bytes!("../../data/vanilla/1.26.66/biomes.json");
    let v: serde_json::Value = serde_json::from_slice(raw).ok()?;
    let bid = |n: &str| v.get(n).and_then(|e| e[0].as_u64()).map(|x| x as u32);
    let block = |n: &str| blocks.default_of(n).map(|b| b.network_hash);
    let c = super::custom_biome::Custom::load(seed, &bid, &block)?;
    eprintln!("地形生成: 独自バイオームの置き換え {} 個・地表 {} 個", c.repls.len(), c.surfs.len());
    let kinds = ow.reg.list.iter().map(|j| super::custom_biome::kind_of(&j.name)).collect();
    Some((c, kinds))
}

/// level.dat の RandomSeed
pub fn seed_of(root: &std::path::Path) -> Option<i64> {
    let ld = std::fs::read(root.join("level.dat")).ok()?;
    if ld.len() <= 8 {
        return None;
    }
    let c = crate::proto::nbt::read_compound(&mut crate::proto::io::Reader::new(&ld[8..]), crate::proto::nbt::Enc::LittleEndian).ok()?;
    c.0.iter().find(|(k, _)| k == "RandomSeed").and_then(|(_, v)| match v {
        crate::proto::nbt::Value::Long(l) => Some(*l),
        crate::proto::nbt::Value::Int(i) => Some(*i as i64),
        _ => None,
    })
}

/// level.dat の Generator と FlatWorldLayers
pub fn generator_of(root: &std::path::Path) -> (Option<i32>, Option<String>) {
    let Ok(ld) = std::fs::read(root.join("level.dat")) else { return (None, None) };
    if ld.len() <= 8 {
        return (None, None);
    }
    let Ok(c) = crate::proto::nbt::read_compound(&mut crate::proto::io::Reader::new(&ld[8..]), crate::proto::nbt::Enc::LittleEndian) else { return (None, None) };
    let g = c.0.iter().find(|(k, _)| k == "Generator").and_then(|(_, v)| match v {
        crate::proto::nbt::Value::Int(i) => Some(*i),
        crate::proto::nbt::Value::Long(l) => Some(*l as i32),
        crate::proto::nbt::Value::Byte(b) => Some(*b as i32),
        _ => None,
    });
    // level.dat はあるのに Generator が無い = 12/8 までの KDS が新しく作ったワールド（書き忘れ）。BDS の既定（DEFAULT=1）として扱う
    let g = g.or(Some(1));
    (g, c.str("FlatWorldLayers").map(String::from))
}

/// フラットの層 → (下の y, [(統合版の名前, 数)], バイオーム番号)
pub fn flat_layers(js: Option<&str>) -> (i32, Vec<(String, i32)>, u32) {
    let default = vec![("minecraft:bedrock".to_string(), 1), ("minecraft:dirt".to_string(), 2), ("minecraft:grass_block".to_string(), 1)];
    let v: serde_json::Value = js.and_then(|s| serde_json::from_str(s.trim()).ok()).unwrap_or_default();
    let layers: Option<Vec<(String, i32)>> = v["block_layers"].as_array().map(|a| {
        a.iter()
            .map(|l| {
                let n = l["block_name"].as_str().unwrap_or("minecraft:air");
                let n = if n.contains(':') { n.to_string() } else { format!("minecraft:{n}") };
                (n, l["count"].as_i64().unwrap_or(1) as i32)
            })
            .collect()
    });
    match layers {
        Some(l) => {
            let bottom = if v["world_version"].as_str() == Some("version.post_1_18") { -64 } else { 0 };
            (bottom, l, v["biome_id"].as_u64().unwrap_or(1) as u32)
        }
        None => (-64, default, 1),
    }
}

/// フラットのチャンク（どれも同じ）を作る
pub fn flat_chunk(layers: &(i32, Vec<(String, i32)>, u32), blocks: &crate::data::Blocks, air: u32, fallback: u32) -> (Subs, Vec<u8>) {
    let (bottom, list, biome) = layers;
    let (min_y, n_subs) = (-64i32, 24usize);
    let mut col: Vec<u32> = vec![air; 384];
    let mut y = *bottom;
    for (name, count) in list {
        let h = blocks.default_of(name).map(|b| b.network_hash).unwrap_or_else(|| {
            eprintln!("地形生成: フラットの層のブロック {name} が無い");
            fallback
        });
        for _ in 0..*count {
            if (min_y..min_y + 384).contains(&y) {
                col[(y - min_y) as usize] = h;
            }
            y += 1;
        }
    }
    let top = col.iter().rposition(|&b| b != air).map(|i| i as i16 + 1).unwrap_or(0);
    let mut subs = vec![];
    for si in 0..n_subs {
        let part = &col[si * 16..si * 16 + 16];
        if part.iter().all(|&b| b == air) {
            continue;
        }
        let mut v = vec![air; 4096];
        for xz in 0..256usize {
            for (ly, &b) in part.iter().enumerate() {
                v[(xz << 4) | ly] = b;
            }
        }
        subs.push(((min_y / 16 + si as i32) as i8, v, None));
    }
    let mut d = Vec::with_capacity(512 + n_subs * 5);
    for _ in 0..256 {
        d.extend_from_slice(&top.to_le_bytes());
    }
    for _ in 0..n_subs {
        d.push(0);
        d.extend_from_slice(&biome.to_le_bytes());
    }
    (subs, d)
}

/// 始める（use_world から 1 回）。止められている・作れない種類なら何もしない。
pub fn start(root: &std::path::Path, blocks: &crate::data::Blocks, fallback: u32) {
    if std::env::var("KARO_WORLDGEN").map(|v| v == "0").unwrap_or(false) {
        eprintln!("地形生成: 止めている（KARO_WORLDGEN=0）");
        return;
    }
    let air = blocks.default_of("minecraft:air").map(|b| b.network_hash).unwrap_or(fallback);
    let (generator, flat) = generator_of(root);
    match generator {
        Some(1) => {}
        Some(2) => {
            let layers = flat_layers(flat.as_deref());
            eprintln!("地形生成: 種類 2（フラット）・下の y {}・層 {:?}・バイオーム {}", layers.0, layers.1, layers.2);
            let (subs, data3d) = flat_chunk(&layers, blocks, air, fallback);
            let _ = SERVER.set(Server::Flat { subs, data3d });
            return;
        }
        other => {
            eprintln!("地形生成: 種類 {other:?} なので作らない");
            return;
        }
    }
    let seed = seed_of(root).unwrap_or(0);
    // 0 か負の数（-1 など）なら CPU を全部使う
    let all = || std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
    let threads: usize = match std::env::var("KARO_WORLDGEN_THREADS").ok().and_then(|v| v.trim().parse::<i64>().ok()) {
        Some(n) if n <= 0 => all(),
        Some(n) => n as usize,
        None => super::pool::default_threads(),
    };
    let t = std::time::Instant::now();
    let _ = SERVER.set(vanilla(seed, 0, blocks, fallback, air, threads));
    // ネザーとエンド（KARO_WORLDGEN_DIMS=0 で作らない）。行く人は少ないのでスレッドは 1 つずつ
    if std::env::var("KARO_WORLDGEN_DIMS").map(|v| v != "0").unwrap_or(true) {
        let _ = OTHER.set(vec![(1, vanilla(seed, 1, blocks, fallback, air, 1)), (2, vanilla(seed, 2, blocks, fallback, air, 1))]);
    }
    // 要塞の場所（エンダーアイの行き先。mobs/eye.rs が <ワールド>/strongholds.json を読む）。無いときだけ書く
    let sj = root.join("strongholds.json");
    if !sj.exists() {
        std::thread::spawn(move || {
            let Some(Server::Vanilla { shared, .. }) = get() else { return };
            let list = shared.ow.structures.strongholds(&shared.ow.dim);
            if list.is_empty() {
                return;
            }
            let json = format!("[{}]\n", list.iter().map(|(p, _)| format!("[{},{},{}]", p[0], p[1], p[2])).collect::<Vec<_>>().join(","));
            match std::fs::write(&sj, json) {
                Ok(()) => eprintln!("地形生成: 要塞 {} 個の場所を strongholds.json に書いた", list.len()),
                Err(e) => eprintln!("地形生成: strongholds.json を書けない: {e}"),
            }
        });
    }
    eprintln!("地形生成: 種類 1（バニラ）・種 {seed}・スレッド {threads}・ネザーとエンドも {}・用意 {:?}", OTHER.get().is_some(), t.elapsed());
}

/// 作ったものを、サブチャンク（y, x<<8|z<<4|y の 4096 個のハッシュ）と Data3D にする
pub fn to_parts(s: &Server, g: &Generated) -> (Subs, Vec<u8>) {
    let Server::Vanilla { hashes, in_water, water, air, biome_ids, shared, custom, feats, .. } = s else { return (vec![], vec![]) };
    let h = g.height as usize;
    // 独自バイオーム: 4 ブロックごとの置き換えと、地表のブロック（柱ごとの (位置, ハッシュ)）
    let cbio = |x: usize, z: usize, b: u32| match custom {
        Some((c, _)) => c.biome(b, (g.cx * 16 + x as i32) >> 2, (g.cz * 16 + z as i32) >> 2),
        None => b,
    };
    let mut over: Vec<Vec<(usize, u32)>> = vec![];
    if let Some((c, kinds)) = custom {
        over = vec![vec![]; 256];
        for x in 0..16usize {
            for z in 0..16usize {
                let col = &g.blocks[(x * 16 + z) * h..(x * 16 + z + 1) * h];
                let top = (g.heights[x * 16 + z] as i32 - g.min_y - 1).max(0) as usize;
                let b = cbio(x, z, biome_ids[g.biomes[(x * 16 + z) * h + top.min(h - 1)] as usize]);
                if let Some(sf) = c.surf(b) {
                    c.surface_col(sf, col, kinds, top, *air, &mut over[x * 16 + z]);
                }
            }
        }
    }
    let n_subs = h / 16;
    let min_sub = g.min_y >> 4;
    // Data3D の区切りの数は統合版の次元の高さ（エンドは生成が 0〜128 で、統合版は 0〜256。上は空気・バイオームは一番上と同じ）
    let bedrock_subs = (dim_height(shared.ow.kind) / 16) as usize;
    let mut subs = vec![];
    for si in 0..n_subs {
        let mut v = vec![0u32; 4096];
        let mut wl: Option<Vec<u32>> = None;
        let mut any = false;
        for x in 0..16usize {
            for z in 0..16usize {
                let base = (x * 16 + z) * h + si * 16;
                for y in 0..16usize {
                    let b = g.blocks[base + y];
                    if b != super::blocks::AIR {
                        any = true;
                    }
                    let i = (x << 8) | (z << 4) | y;
                    v[i] = hashes[b as usize];
                    if let Some(&(_, hh)) = over.get(x * 16 + z).and_then(|o| o.iter().find(|(yy, _)| *yy == si * 16 + y)) {
                        v[i] = hh;
                    }
                    if in_water[b as usize] {
                        wl.get_or_insert_with(|| vec![*air; 4096])[i] = *water;
                    }
                }
            }
        }
        if any {
            subs.push(((min_sub + si as i32) as i8, v, wl));
        }
    }
    if let Some(f) = feats {
        // 独自バイオームの地表（top・mid に塗った所）は、生成ルールの鉱石も目印も触らない（painted）。
        // BDS 1.26.70.3（MakeCountry・種 1）で独自の地表の柱 8614 本を数えた（karo-worldgen surfcheck）: 地表の鉱石 0・1〜2 段下 12・36、
        // 目印（mc:borax_crystal_block など）は全体で 1 個。前の KDS は同じ種の 14352 本で 1〜2 段下 70・116、目印 29 個。
        // 直したあとは 4・32（どれもバニラの鉱石）・目印 0。作物も BDS は独自の地表の上に 0（/place feature なら目印は置ける）。
        // 前は塗ったあとに鉱石を当てていたので、may_replace にある mineral_moss などが鉱石になって地表に出ていた（12/18 #1547 資源4）
        let painted = |x: usize, z: usize, yi: usize| over.get(x * 16 + z).is_some_and(|o| o.iter().any(|(yy, _)| *yy == yi));
        f.apply(g, &mut subs, &|x, z, yi| cbio(x, z, biome_ids[g.biomes[(x * 16 + z) * h + yi.min(h - 1)] as usize]), &painted);
    }
    // Data3D: 高さ 256 個（i16）+ サブチャンクごとのバイオーム
    let mut d = Vec::with_capacity(512 + n_subs * 600);
    for z in 0..16usize {
        for x in 0..16usize {
            let top = (g.heights[x * 16 + z] as i32 - g.min_y).max(0) as i16;
            d.extend_from_slice(&top.to_le_bytes());
        }
    }
    for si in 0..n_subs.max(bedrock_subs) {
        if si >= n_subs {
            // 生成の外（エンドの上半分）: 1 つ下と同じ（統合版の「前と同じ」0x7f… は使わず、1 色で書く）
            let top = biome_ids[g.biomes[n_subs * 16 - 1] as usize];
            d.push(0);
            d.extend_from_slice(&top.to_le_bytes());
            continue;
        }
        let mut pal: Vec<u32> = vec![];
        let mut idx = vec![0u16; 4096];
        for x in 0..16usize {
            for z in 0..16usize {
                for y in 0..16usize {
                    let b = cbio(x, z, biome_ids[g.biomes[(x * 16 + z) * h + si * 16 + y] as usize]);
                    let i = match pal.iter().position(|&p| p == b) {
                        Some(i) => i,
                        None => {
                            pal.push(b);
                            pal.len() - 1
                        }
                    };
                    idx[(x << 8) | (z << 4) | y] = i as u16;
                }
            }
        }
        if pal.len() == 1 {
            d.push(0);
            d.extend_from_slice(&pal[0].to_le_bytes());
            continue;
        }
        let bits = [1u8, 2, 3, 4, 5, 6, 8, 16].into_iter().find(|&b| (1usize << b) >= pal.len()).unwrap();
        d.push(bits << 1);
        let per = 32 / bits as usize;
        let mut words = vec![0u32; 4096usize.div_ceil(per)];
        for (i, &v) in idx.iter().enumerate() {
            words[i / per] |= (v as u32) << ((i % per) * bits as usize);
        }
        for w in words {
            d.extend_from_slice(&w.to_le_bytes());
        }
        d.extend_from_slice(&(pal.len() as u32).to_le_bytes());
        for p in pal {
            d.extend_from_slice(&p.to_le_bytes());
        }
    }
    (subs, d)
}

/// 地上のチャンク (x, z) を作るよう頼む。できたらワールドへ入れて done を呼ぶ（作るスレッドの上で）。
/// 地形生成を使っていなければ false。
pub fn request(sh: &Arc<crate::game::session::Shared>, x: i32, z: i32, done: Box<dyn FnOnce(bool) + Send>) -> bool {
    request_dim(sh, 0, x, z, done)
}

/// 次元つき（0 地上・1 ネザー・2 エンド）。その次元を作っていなければ false
/// done(true) = 作って入れた・done(false) = だれの近くでもなくなったので取りやめた（作っていない）
pub fn request_dim(sh: &Arc<crate::game::session::Shared>, dim: i32, x: i32, z: i32, done: Box<dyn FnOnce(bool) + Send>) -> bool {
    let Some(s) = get_dim(dim) else { return false };
    let pool = match s {
        Server::Flat { subs, data3d } => {
            // 軽いので、その場で入れる
            if let Some(w) = sh.world_in(dim) {
                w.install_generated(crate::world::bedrock::ChunkPos { x, z, dim }, subs.clone(), data3d.clone(), &sh.blocks, sh.fallback_block);
            }
            done(true);
            return true;
        }
        Server::Vanilla { pool, .. } => pool,
    };
    let sh = sh.clone();
    pool.request(
        x,
        z,
        Box::new(move |g: Option<Generated>| {
            let Some(g) = g else { return done(false) };
            if let (Some(s), Some(w)) = (get_dim(dim), sh.world_in(dim)) {
                let (subs, d3) = to_parts(s, &g);
                let pos = crate::world::bedrock::ChunkPos { x, z, dim };
                if w.install_generated(pos, subs, d3, &sh.blocks, sh.fallback_block) {
                    install_bes(w, &g, &sh.blocks, sh.fallback_block);
                    install_entities(w, &g, &sh.blocks, sh.fallback_block);
                }
            }
            done(true);
        }),
    );
    true
}

/// 本体の共有データ（main.rs が起動のときに入れる）。tick の中から裏の生成を頼むために使う
static MAIN: std::sync::OnceLock<std::sync::Weak<crate::game::session::Shared>> = std::sync::OnceLock::new();
pub fn set_main(sh: &Arc<crate::game::session::Shared>) {
    let _ = MAIN.set(Arc::downgrade(sh));
}

/// /tickingarea のチャンクを裏で作るよう頼む（tick の中から。待たない）。できたら次に見たとき has_chunk が true になる。
/// 人のいない所の頼みは取りやめになる（pool.rs の prune）ので、そのチャンクだけを「見ている」ことにしておく（10 秒で消える。残っていれば頼み直す）
pub fn request_ticking(dim: i32, x: i32, z: i32) -> bool {
    let Some(sh) = MAIN.get().and_then(|w| w.upgrade()) else { return false };
    let who = 1u64 << 63 | ((dim as u64 & 3) << 56) | ((x as u32 as u64 & 0xfff_ffff) << 28) | (z as u32 as u64 & 0xfff_ffff);
    super::pool::set_focus(who, dim, x, z, 0);
    request_dim(&sh, dim, x, z, Box::new(|_| {}))
}

/// 出現地点のまわりを先に作っておく（KARO_PREGEN=<半径（チャンク）>。起動時・人が入る前）。
/// 資源ワールドを作り直した直後は、入ってきた人の分（1 人で 200 チャンクほど）を一度に作ることになるので、先に済ませておく。
/// もうあるチャンクは飛ばす。作った数を返す
pub fn pregen(w: &crate::world::source::KwfWorld, blocks: &crate::data::Blocks, fallback: u32, cx: i32, cz: i32, radius: i32) -> usize {
    let Some(s @ Server::Vanilla { shared, .. }) = get() else { return 0 };
    let mut list: Vec<(i32, i32)> = vec![];
    for dx in -radius..=radius {
        for dz in -radius..=radius {
            let (x, z) = (cx + dx, cz + dz);
            if !w.has_chunk(crate::world::bedrock::ChunkPos { x, z, dim: 0 }, blocks, fallback) {
                list.push((x, z));
            }
        }
    }
    if list.is_empty() {
        return 0;
    }
    // 8×8 チャンクのかたまりごとに、出現地点に近いかたまりから作る（近い順に 1 つずつだと、遠くなるほど輪の上をばらばらに
    // 回ることになり、1 段目の写しを使い回せず 4 倍遅かった。12/11 半径 32 で毎秒 15 個）
    list.sort_by_key(|&(x, z)| {
        let (tx, tz) = ((x - cx + radius).div_euclid(8), (z - cz + radius).div_euclid(8));
        let (mx, mz) = (tx * 8 + 4 - radius, tz * 8 + 4 - radius);
        (mx * mx + mz * mz, tx, tz, x, z)
    });
    let threads = match std::env::var("KARO_WORLDGEN_THREADS").ok().and_then(|v| v.trim().parse::<i64>().ok()) {
        Some(n) if n > 0 => n as usize,
        _ => super::pool::default_threads(),
    };
    let t = std::time::Instant::now();
    eprintln!("地形生成: 出現地点のまわり 半径 {radius} チャンクを先に作る（{} 個・スレッド {threads}）", list.len());
    let next = std::sync::atomic::AtomicUsize::new(0);
    let made = std::sync::atomic::AtomicUsize::new(0);
    // かかった時間の内訳（地形・仕上げ・ワールドへ入れる。マイクロ秒の合計）
    let spent = [const { std::sync::atomic::AtomicU64::new(0) }; 3];
    std::thread::scope(|sc| {
        for _ in 0..threads {
            sc.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(&(x, z)) = list.get(i) else { break };
                let t0 = std::time::Instant::now();
                let g = shared.generate(x, z);
                let t1 = std::time::Instant::now();
                let (subs, d3) = to_parts(s, &g);
                let t2 = std::time::Instant::now();
                let ok = w.install_generated(crate::world::bedrock::ChunkPos { x, z, dim: 0 }, subs, d3, blocks, fallback);
                if ok {
                    install_bes(w, &g, blocks, fallback);
                    install_entities(w, &g, blocks, fallback);
                }
                for (i, d) in [t1 - t0, t2 - t1, t2.elapsed()].into_iter().enumerate() {
                    spent[i].fetch_add(d.as_micros() as u64, std::sync::atomic::Ordering::Relaxed);
                }
                if ok {
                    let n = made.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                    if n % 500 == 0 {
                        eprintln!("地形生成: 先に作る {n}/{}（{:.0} 秒）", list.len(), t.elapsed().as_secs_f64());
                    }
                }
            });
        }
    });
    let n = made.load(std::sync::atomic::Ordering::Relaxed);
    let ms = |i: usize| spent[i].load(std::sync::atomic::Ordering::Relaxed) as f64 / 1000.0 / n.max(1) as f64;
    eprintln!(
        "地形生成: 先に作った {n} 個・{:.1} 秒（毎秒 {:.1} 個）・1 個あたり 地形 {:.0} ms・仕上げ {:.0} ms・入れる {:.0} ms",
        t.elapsed().as_secs_f64(),
        n as f64 / t.elapsed().as_secs_f64().max(0.001),
        ms(0),
        ms(1),
        ms(2)
    );
    n
}

/// その場で作って入れる（起動時の出現地点など。ゲームの tick からは呼ばない）
/// バニラの地形のとき、BDS が新しいワールドで選ぶのと同じ出現地点の (x, z)（level.dat に無いときに使う）。
/// BDS 1.26.66 で種 12345 → (103, -28)、種 3873541317896118737 → (29, 14) と一致することを確かめた。
pub fn noise_spawn() -> Option<(i32, i32)> {
    match get()? {
        Server::Vanilla { shared, .. } => Some(super::spawn::noise_spawn(&shared.ow.dim)),
        _ => None,
    }
}

pub fn generate_now(w: &crate::world::source::KwfWorld, blocks: &crate::data::Blocks, fallback: u32, x: i32, z: i32) -> bool {
    generate_now_dim(w, 0, blocks, fallback, x, z)
}

/// 次元つき（その次元を作っていなければ false）。まだ作っていないチャンクへ書き込む前にも使う（source.rs の set_blocks）
pub fn generate_now_dim(w: &crate::world::source::KwfWorld, dim: i32, blocks: &crate::data::Blocks, fallback: u32, x: i32, z: i32) -> bool {
    let Some(s) = get_dim(dim) else { return false };
    match s {
        Server::Flat { subs, data3d } => w.install_generated(crate::world::bedrock::ChunkPos { x, z, dim }, subs.clone(), data3d.clone(), blocks, fallback),
        Server::Vanilla { shared, .. } => {
            let g = shared.generate(x, z);
            let (subs, d3) = to_parts(s, &g);
            let ok = w.install_generated(crate::world::bedrock::ChunkPos { x, z, dim }, subs, d3, blocks, fallback);
            if ok {
                install_bes(w, &g, blocks, fallback);
                install_entities(w, &g, blocks, fallback);
            }
            ok
        }
    }
}

/// 生きているワールドで地物を 1 つ置く（骨粉・ボーナスチェスト。feature_live.rs）。
/// - kind: "grass"（草ブロックの骨粉）か worldgen.json.gz の "bonemeal" の名前
/// - read: その位置の統合版のブロック（0 層目）。読めなければ None
/// 返すのは、変わったブロック（位置, 0 層目, 水の中に置くか）と、箱の中身（x・y・z 入り）
pub struct LiveOut {
    pub set: Vec<([i32; 3], u32, bool)>,
    pub bes: Vec<([i32; 3], crate::proto::nbt::Compound)>,
}

pub fn place_live(dim: i32, kind: &str, pos: [i32; 3], seed: i64, span: (i32, i32, i32), whole_chunk: bool, read: &mut dyn FnMut([i32; 3]) -> Option<u32>) -> Option<LiveOut> {
    use crate::proto::nbt::{Compound, Value};
    let Server::Vanilla { shared, hashes, in_water, .. } = get_dim(dim)? else { return None };
    let ow = &shared.ow;
    // 統合版のハッシュ → 生成のブロック番号（水の中のものより、ふつうのものを先に）
    let mut back: std::collections::HashMap<u32, u16> = std::collections::HashMap::with_capacity(hashes.len());
    for (i, &h) in hashes.iter().enumerate() {
        match back.get(&h) {
            Some(&j) if !in_water[j as usize] || in_water[i] => {}
            _ => {
                back.insert(h, i as u16);
            }
        }
    }
    let biome = super::structure::biome_at(&ow.dim, pos[0], pos[1], pos[2]);
    let mut rd = |x: i32, y: i32, z: i32| read([x, y, z]).and_then(|h| back.get(&h).copied());
    let live = ow.features.place_live(ow, kind, pos, biome, seed, span, whole_chunk, &mut rd)?;
    let set = live.set.iter().map(|&(p, b)| (p, hashes[b as usize], in_water[b as usize])).collect();
    let bes = live
        .bes
        .iter()
        .filter_map(|(p, be)| match be {
            super::structure::Be::Chest { loot, seed } => {
                let mut c = Compound::new();
                c.insert("id", Value::String("Chest".into()));
                c.insert("LootTable", Value::String((*loot).into()));
                c.insert("LootTableSeed", Value::Int(*seed as i32));
                c.insert("Findable", Value::Byte(0));
                c.insert("isMovable", Value::Byte(1));
                c.insert("x", Value::Int(p[0]));
                c.insert("y", Value::Int(p[1]));
                c.insert("z", Value::Int(p[2]));
                Some((*p, c))
            }
            _ => None,
        })
        .collect();
    Some(LiveOut { set, bes })
}

/// ボーナスチェスト（level.dat の bonusChestEnabled が 1 で、bonusChestSpawned が 1 でないとき）。
/// Java の MinecraftServer.setInitialSpawn と同じく、出現地点のチャンクに BonusChestFeature を置く。
/// 呼ぶのは出現地点のチャンクをいま作ったときだけ（作ったチャンクは残るので 2 度は置かない。level.dat は書き換えない）
pub fn bonus_chest_once(root: &std::path::Path, w: &crate::world::source::KwfWorld, blocks: &crate::data::Blocks, fallback: u32, sx: i32, sz: i32) {
    use crate::proto::nbt::Enc;
    let Some(Server::Vanilla { air, water, .. }) = get() else { return };
    let path = root.join("level.dat");
    let Ok(ld) = std::fs::read(&path) else { return };
    if ld.len() < 8 {
        return;
    }
    let Ok(c) = crate::proto::nbt::read_compound(&mut crate::proto::io::Reader::new(&ld[8..]), Enc::LittleEndian) else { return };
    if c.int("bonusChestEnabled").unwrap_or(0) != 1 || c.int("bonusChestSpawned").unwrap_or(0) == 1 {
        return;
    }
    let top = w.top_y(sx, sz, blocks, *air, fallback).unwrap_or(64);
    let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as i64).unwrap_or(0);
    let mut read = |p: [i32; 3]| w.layers_at(p, blocks, *air, fallback).map(|v| v.0);
    let Some(out) = place_live(0, "minecraft:bonus_chest", [sx, top, sz], seed, (0, 48, 48), true, &mut read) else { return };
    if out.bes.is_empty() {
        eprintln!("ボーナスチェスト: 置ける所が無かった");
    }
    for &(p, h, wet) in &out.set {
        w.set_block_layer(p, 0, h, blocks, *air, fallback);
        if wet {
            w.set_block_layer(p, 1, *water, blocks, *air, fallback);
        }
    }
    if let Some((p, _)) = out.bes.first() {
        eprintln!("ボーナスチェスト: {p:?}");
    }
    w.set_block_entities(out.bes.into_iter().map(|(p, c)| (p, Some(c))).collect(), blocks, fallback);
}

/// 構造物の箱の中身（宝箱の表・スポナー）を統合版のブロックエンティティにして入れる
fn install_bes(w: &crate::world::source::KwfWorld, g: &Generated, blocks: &crate::data::Blocks, fallback: u32) {
    use crate::proto::nbt::{Compound, Value};
    if g.block_entities.is_empty() {
        return;
    }
    let items: Vec<([i32; 3], Option<Compound>)> = g
        .block_entities
        .iter()
        .map(|(p, be)| {
            let mut c = Compound::new();
            match be {
                super::structure::Be::Chest { loot, seed } => {
                    c.insert("id", Value::String("Chest".into()));
                    c.insert("LootTable", Value::String((*loot).into()));
                    c.insert("LootTableSeed", Value::Int(*seed as i32));
                    c.insert("Findable", Value::Byte(0));
                }
                super::structure::Be::Raw(r) => {
                    c = r.clone();
                }
                super::structure::Be::Spawner { mob } => {
                    c.insert("id", Value::String("MobSpawner".into()));
                    c.insert("EntityIdentifier", Value::String((*mob).into()));
                    c.insert("Delay", Value::Short(20));
                    c.insert("MinSpawnDelay", Value::Short(200));
                    c.insert("MaxSpawnDelay", Value::Short(800));
                    c.insert("SpawnCount", Value::Short(4));
                    c.insert("MaxNearbyEntities", Value::Short(6));
                    c.insert("RequiredPlayerRange", Value::Short(16));
                    c.insert("SpawnRange", Value::Short(4));
                }
                super::structure::Be::Loot { id, loot, seed } => {
                    c.insert("id", Value::String((*id).into()));
                    c.insert("LootTable", Value::String((*loot).into()));
                    c.insert("LootTableSeed", Value::Int(*seed as i32));
                    if *id == "BrushableBlock" {
                        let ty = if loot.contains("cold_ocean") { "minecraft:suspicious_gravel" } else { "minecraft:suspicious_sand" };
                        c.insert("type", Value::String(ty.into()));
                        c.insert("brush_count", Value::Int(0));
                        c.insert("brush_direction", Value::Byte(6));
                    }
                }
            }
            c.insert("isMovable", Value::Byte(1));
            c.insert("x", Value::Int(p[0]));
            c.insert("y", Value::Int(p[1]));
            c.insert("z", Value::Int(p[2]));
            (*p, Some(c))
        })
        .collect();
    w.set_block_entities(items, blocks, fallback);
}

/// 前哨基地を作る時に略奪者を居させるか（ゲームルール domobspawning。mobs::tick が毎 tick 入れる）。BDS 1.26.70.3 12/26 bp/KaroOp9: false の間に
/// できた 7 か所には 1 体も居ない
pub static GEN_RAIDERS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// 構造物のエンティティを、チャンクの 0x32 の記録（BDS の古い形。mobs の load_chunk が読む）にする
fn install_entities(w: &crate::world::source::KwfWorld, g: &Generated, blocks: &crate::data::Blocks, fallback: u32) {
    use crate::proto::nbt::{Compound, Value};
    let raiders = GEN_RAIDERS.load(std::sync::atomic::Ordering::Relaxed);
    let list: Vec<_> = g.entities.iter().filter(|e| raiders || e.id != "minecraft:pillager").collect();
    if list.is_empty() {
        return;
    }
    let mut wr = crate::proto::io::Writer::new();
    for e in list {
        let mut c = Compound::new();
        c.insert("identifier", Value::String(e.id.into()));
        c.insert("Pos", Value::List(5, e.pos.iter().map(|&v| Value::Float(v)).collect()));
        c.insert("Rotation", Value::List(5, vec![Value::Float(e.yaw), Value::Float(0.0)]));
        c.insert("Motion", Value::List(5, vec![Value::Float(0.0); 3]));
        c.insert("OnGround", Value::Byte(1));
        c.insert("Persistent", Value::Byte(1));
        c.insert("definitions", Value::List(8, vec![Value::String(format!("+{}", e.id))]));
        // 読む時に、湧いた時と同じ持ち物の表を振る（mobs の load）。前は木の館のヴィンディケーターが斧を持たずに出ていた
        if matches!(e.id, "minecraft:pillager" | "minecraft:vindicator") {
            c.insert("KaroNew", Value::Byte(1));
        }
        if let Some((loot, seed)) = e.loot {
            c.insert("LootTable", Value::String(loot.into()));
            c.insert("LootTableSeed", Value::Int(seed as i32));
        }
        if let Some(x) = &e.extra {
            for (k, v) in &x.0 {
                c.insert(k.clone(), v.clone());
            }
        }
        crate::proto::nbt::write_root(&mut wr, crate::proto::nbt::Enc::LittleEndian, "", &Value::Compound(c));
    }
    w.set_raw_record(g.cx, g.cz, 0x32, Some(wr.into_inner()), blocks, fallback);
}

#[cfg(test)]
mod tests {
    /// 欲しい構造物だけを見る starts_in_chunk_of が、全部を見てから選ぶのと同じ物を返すこと。かかる時間も出す（まっさらの覚えから、いちばん長い 1 回）。
    /// FT_SEED=<種> cargo test --lib only_wanted -- --ignored --nocapture
    #[test]
    #[ignore]
    fn only_wanted_structures_same_as_all() {
        let seed: i64 = std::env::var("FT_SEED").ok().and_then(|v| v.parse().ok()).unwrap_or(12345);
        let cells: Vec<(i32, i32)> = (-120..=120).step_by(5).flat_map(|x| (-120..=120).step_by(5).map(move |z| (x, z))).collect();
        for (kind, key) in [(0, "minecraft:monument"), (0, "minecraft:pillager_outpost"), (1, "minecraft:fortress")] {
            let run = |only: bool, cells: &[(i32, i32)]| {
                let ow = crate::worldgen::Overworld::new_dim(seed, kind);
                let st = &ow.structures;
                let mut times = vec![];
                let found: Vec<Vec<_>> = cells
                    .iter()
                    .map(|&(cx, cz)| {
                        let t = std::time::Instant::now();
                        let v = if only { st.starts_in_chunk_of(&ow.dim, cx, cz, &|k| k == key) } else { st.starts_in_chunk(&ow.dim, cx, cz) };
                        times.push(t.elapsed().as_secs_f64() * 1000.0);
                        v.iter().filter(|s| st.key_of(s) == key).map(|s| s.pieces.iter().map(|p| { let b = p.core().bb; (b.x0, b.y0, b.z0, b.x1, b.y1, b.z1) }).collect::<Vec<_>>()).collect()
                    })
                    .collect();
                (found, times.iter().cloned().fold(0.0, f64::max), times.iter().sum::<f64>())
            };
            // 広く探してから（絞るほうは軽い）、見つかった所と、間引いた所を、全部を見るほうと比べる
            let (wide, ..) = run(true, &cells);
            println!("  見つかった所: {:?}", cells.iter().zip(&wide).filter(|x| !x.1.is_empty()).map(|x| *x.0).take(12).collect::<Vec<_>>());
            let hits = cells.iter().zip(&wide).filter(|x| !x.1.is_empty()).map(|x| *x.0).take(30);
            let some: Vec<(i32, i32)> = hits.chain(cells.iter().copied().step_by(40)).collect();
            let (a, aw, asum) = run(false, &some);
            let (b, bw, bsum) = run(true, &some);
            assert!(a == b, "{key}: 違う");
            println!("種 {seed} {key}: {} チャンク中 {} チャンクで見つかる・同じ。1 回の最大 {aw:.1} → {bw:.1} ms・合計 {asum:.0} → {bsum:.0} ms", some.len(), a.iter().filter(|v| !v.is_empty()).count());
        }
    }
}
