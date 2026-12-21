//! 地図（白紙の地図 → 描いた地図）。
//!
//! - 白紙の地図（minecraft:empty_map。meta 2 は位置つき）を使う → 描いた地図（minecraft:filled_map）。
//!   tag: map_uuid（Long）・map_name_index（BDS 1.26.70.3 と同じ。縮尺 map_scale・位置の印 map_display_players は 0 でない時だけ。12/13 まで付けていた map_is_init と 0 の値は、持ち物を見る時に外す）。
//!   中心はバニラと同じ升目（幅 128 × 2^縮尺 の升の真ん中）。
//! - クライアントは手に持った地図の MapInfoRequest（68）を送る → ClientBoundMapItemData（67）で 128×128 の全体を返す。
//!   形は gophertunnel v1.63 の client_bound_map_item_data.go（任意の欄は bool つき・画素は BE の ARGB）。
//! - 描く: 持っている人の近く（半径 128 ブロックと見えるチャンクの範囲の小さい方）だけ、16×16 画素の区画を
//!   1 人 1 tick に 1 つ（全体で 4 つまで）。同じ区画は 5 秒に 1 回まで。変わった区画だけを、その地図を見た人へ送る。
//! - 色: ブロックの名前からバニラの地図の色（62 色）を決める。高さの陰（北の隣と比べる）と水の深さの陰は
//!   バニラ（Java の MapItem.update）と同じ式。ネザーは天井があるので、バニラと同じく土と石のまだら。
//! - 位置の印: 持っている地図の tag に map_display_players があれば、5 tick ごとに同じ次元の人の印を送る（TrackedObjects と Decorations を 1 対 1。形は BDS 1.26.66 に合わせた。player_decos）。
//! - 地図製作台: 広げる（map_is_scaling）と固定（map_is_locked）は、手に持ったときに新しい地図を作って
//!   tag の map_uuid を付け替える（BDS と同じ持ち方。inventory.rs の cartography は tag の印だけ付ける）。
//!   写す（clone）は同じ map_uuid のまま 2 枚になる。固定した地図は描き直さない。
//! - 額縁の地図: クライアントは額縁の中の地図も MapInfoRequest で頼む → 手に持っていなくても全体を返し、見た人（subs）として覚えて、
//!   だれかが持って描いた区画も送る。BDS から来たワールドの地図（globals の map_<id>）は、知らない番号を頼まれたときに
//!   1 度だけ別スレッドで maps/ へ写してから送る（start_import）。
//! - 保存: BDS の LevelDB の map_<id> と同じ中身（colors は RGBA 65536 バイト）を
//!   <ワールド>/maps/map_<id>.dat（LittleEndian NBT。プレイヤーのデータと同じ書き方）に、ワールドの保存（30 秒ごと・/save・止める）のときに書く。

use super::items::{Stack, Tables};
use super::players::Outbox;
use super::session::{Event, Session, Shared, State};
use crate::nethernet::server::ConnId;
use crate::proto::io::Writer;
use crate::proto::nbt::{self, Compound, Value};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};

pub const ID_DATA: u32 = 67;
pub const ID_INFO_REQUEST: u32 = 68;

/// 1 tick に描く区画の数（全体）
const TILES_PER_TICK: usize = 4;
/// 同じ区画を描き直すまでの tick
const TILE_REFRESH: u64 = 100;

/// バニラの地図の色（MapColor の番号順。0 は描かない）
const BASE: [[u8; 3]; 62] = [
    [0, 0, 0],
    [127, 178, 56],
    [247, 233, 163],
    [199, 199, 199],
    [255, 0, 0],
    [160, 160, 255],
    [167, 167, 167],
    [0, 124, 0],
    [255, 255, 255],
    [164, 168, 184],
    [151, 109, 77],
    [112, 112, 112],
    [64, 64, 255],
    [143, 119, 72],
    [255, 252, 245],
    [216, 127, 51],
    [178, 76, 216],
    [102, 153, 216],
    [229, 229, 51],
    [127, 204, 25],
    [242, 127, 165],
    [76, 76, 76],
    [153, 153, 153],
    [76, 127, 153],
    [127, 63, 178],
    [51, 76, 178],
    [102, 76, 51],
    [102, 127, 51],
    [153, 51, 51],
    [25, 25, 25],
    [250, 238, 77],
    [92, 219, 213],
    [74, 128, 255],
    [0, 217, 58],
    [129, 86, 49],
    [112, 2, 0],
    [209, 177, 161],
    [159, 82, 36],
    [149, 87, 108],
    [112, 108, 138],
    [186, 133, 36],
    [103, 117, 53],
    [160, 77, 78],
    [57, 41, 35],
    [135, 107, 98],
    [87, 92, 92],
    [122, 73, 88],
    [76, 62, 92],
    [76, 50, 35],
    [76, 82, 42],
    [142, 60, 46],
    [37, 22, 16],
    [189, 48, 49],
    [148, 61, 98],
    [92, 25, 29],
    [22, 126, 134],
    [58, 142, 140],
    [86, 44, 62],
    [20, 180, 133],
    [100, 100, 100],
    [216, 175, 147],
    [127, 167, 150],
];
const WATER: u8 = 12;
const NOT_KNOWN: u8 = 255;

/// 1 枚の地図の中身
struct MapData {
    id: i64,
    parent: i64,
    dim: i32,
    scale: u8,
    cx: i32,
    cz: i32,
    locked: bool,
    /// 画素（R | G<<8 | B<<16 | A<<24。BDS の colors と同じ並び）
    colors: Vec<u32>,
    /// 区画（8×8）ごとの最後に描いた tick（0 は未だ）
    tile_at: [u64; 64],
    /// 保存がいる
    dirty: bool,
    /// 画素が変わった回数（Java の入口 java/maps.rs が送り直しの判断に使う）
    rev: u64,
    /// ブロックの位置に付いた印（宝の地図の × など。BDS の decorations と同じく保存する）
    marks: Vec<Mark>,
    /// ほかの karo から持ち物と一緒に来た地図の出どころ（"<ワールド ID>:<番号>"。karoOrigin として保存。BDS は読まない）
    origin: Option<String>,
    /// 写せない印（マップアートを守る。karo.maps.setCopyLocked）。中は持ち主（スクリプトの Player.id。持ち主だけ写せる）。
    /// karoNoCopy・karoNoCopyOwner として保存（BDS は読まない）
    nocopy: Option<Option<String>>,
    /// 遠くても人の印を出す（BDS の unlimitedTracking。探検家の地図・宝の地図は 1。BDS 1.26 の資源1 の宝の地図 map_-10007273732583 などで確かめた）。
    /// 地図の外 320 画素より遠い人は、ふつうの地図では出さず、これが立っていれば小さい印（統合版の種類 13 = player_off_limits）を縁に出す
    unlimited: bool,
}

/// ブロックの位置に付いた印。BDS 1.26.66 の宝の地図（map_<id> の decorations）で確かめた形:
/// {data: {type: 4, rot: 8, x, y}, key: {type: 1, blockX, blockY, blockZ}}。x・y は人の印と同じ 2×(位置−中心)/縮尺
#[derive(Clone, Copy)]
struct Mark {
    pos: [i32; 3],
    kind: u8,
    rot: u8,
    x: i8,
    y: i8,
}

/// 印の種類: 宝の地図の × （統合版 4。Java では red_x）
pub const KIND_TREASURE_X: u8 = 4;
/// 印の種類: 地図のずっと外の人（統合版 13。Java では player_off_limits）
pub const KIND_OFF_LIMITS: u8 = 13;

/// 探検家の地図の下書き（Java の MapItem.renderBiomePreviewMap と同じ決め方）。water は画素ごとの水の印（r*128 + c）。
/// minecraft.wiki の Explorer Map: 「陸と水の輪郭を描き、水はオレンジの縞、陸は白紙のまま。地図の範囲に入るとふつうの地図のように描かれる」。
/// BDS 1.26 の宝の地図（資源1 の map_-10007273732583 など。世界から写したもの）の画素も、オレンジ 4 段と茶色 2 段だけで同じ形だった。
/// 色: 水 = オレンジ（MapColor 15）、水に面した陸 = 茶色（26）。明るさは shade の段（0 LOW・1 NORMAL・2 HIGH・3 LOWEST）
pub fn outline(water: &[bool]) -> Vec<u32> {
    const ORANGE: u8 = 15;
    const BROWN: u8 = 26;
    let at = |r: i32, c: i32| -> bool { (0..128).contains(&r) && (0..128).contains(&c) && water[(r * 128 + c) as usize] };
    let mut out = vec![0u32; 128 * 128];
    for r in 1..127i32 {
        for c in 1..127i32 {
            let mut k = 0;
            for dr in -1..=1 {
                for dc in -1..=1 {
                    if (dr != 0 || dc != 0) && at(r + dr, c + dc) {
                        k += 1;
                    }
                }
            }
            let mut level = 3u8;
            let colour = if at(r, c) {
                if k > 7 && c % 2 == 0 {
                    level = match (r + ((c as f32).sin() * 7.0) as i32) / 8 % 5 {
                        0 | 4 => 0,
                        1 | 3 => 1,
                        _ => 2,
                    };
                    ORANGE
                } else if k > 7 {
                    0
                } else {
                    if k > 5 {
                        level = 1;
                    } else if k > 1 {
                        level = 0;
                    }
                    ORANGE
                }
            } else if k > 0 {
                level = if k > 3 { 1 } else { 3 };
                BROWN
            } else {
                0
            };
            if colour != 0 {
                out[(r * 128 + c) as usize] = shade(colour, level, &[]);
            }
        }
    }
    out
}

/// 地図 m の下書き（地形生成が無い・ネザーなどは None）
fn outline_for(dim: i32, scale: u8, cx: i32, cz: i32) -> Option<Vec<u32>> {
    let s = 1i32 << scale;
    let water = crate::worldgen::server::map_water(dim, cx - 64 * s, cz - 64 * s, s)?;
    Some(outline(&water))
}

/// 下書きを付けた（付けている）地図（同じ地図を何度も描かない）
static OUTLINED: LazyLock<Mutex<HashSet<i64>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

impl MapData {
    fn new(id: i64, dim: i32, scale: u8, x: i32, z: i32) -> Self {
        let size = 128i32 << scale;
        let c = |v: i32| (v + 64).div_euclid(size) * size + size / 2 - 64;
        Self { id, parent: -1, dim, scale, cx: c(x), cz: c(z), locked: false, colors: vec![0; 128 * 128], tile_at: [0; 64], dirty: true, rev: 1, marks: vec![], origin: None, nocopy: None, unlimited: false }
    }

    /// ブロックの位置 pos に印を付ける（Java の MapItemSavedData.addTargetDecoration と同じ位置の決め方:
    /// f = (位置 − 中心) / 縮尺、値は (int)(2f + 0.5)。地図の外（−63〜63 を越える）なら付けない）
    fn add_mark(&mut self, pos: [i32; 3], kind: u8, rot: u8) {
        let s = (1i32 << self.scale) as f32;
        let v = |p: i32, c: i32| -> Option<i8> {
            let f = (p - c) as f32 / s;
            (-63.0..=63.0).contains(&f).then(|| (f * 2.0 + 0.5) as i32 as i8)
        };
        let (Some(x), Some(y)) = (v(pos[0], self.cx), v(pos[2], self.cz)) else { return };
        self.marks.push(Mark { pos, kind, rot, x, y });
        self.dirty = true;
    }

    /// 印の一覧（パケット用）
    fn mark_decos(&self) -> Vec<Deco> {
        self.marks.iter().map(|k| Deco { uid: 0, kind: k.kind, x: k.x, y: k.y, color: 0xffff_ffff, rot: k.rot, pos: Some(k.pos) }).collect()
    }

    /// BDS の map_<id> と同じ形
    fn to_nbt(&self) -> Compound {
        let mut c = self.to_nbt_bds();
        if let Some(o) = &self.origin {
            c.insert("karoOrigin", Value::String(o.clone()));
        }
        if let Some(owner) = &self.nocopy {
            c.insert("karoNoCopy", Value::Byte(1));
            if let Some(o) = owner {
                c.insert("karoNoCopyOwner", Value::String(o.clone()));
            }
        }
        c
    }

    fn to_nbt_bds(&self) -> Compound {
        let mut bytes = Vec::with_capacity(65536);
        for c in &self.colors {
            bytes.extend_from_slice(&c.to_le_bytes());
        }
        Compound::new()
            .with("colors", Value::ByteArray(bytes))
            .with(
                "decorations",
                Value::List(
                    10,
                    self.marks
                        .iter()
                        .map(|k| {
                            Value::Compound(
                                Compound::new()
                                    .with("data", Value::Compound(Compound::new().with("rot", Value::Int(k.rot as i32)).with("type", Value::Int(k.kind as i32)).with("x", Value::Int(k.x as i32)).with("y", Value::Int(k.y as i32))))
                                    .with("key", Value::Compound(Compound::new().with("blockX", Value::Int(k.pos[0])).with("blockY", Value::Int(k.pos[1])).with("blockZ", Value::Int(k.pos[2])).with("type", Value::Int(1)))),
                            )
                        })
                        .collect(),
                ),
            )
            .with("dimension", Value::Byte(self.dim as i8))
            .with("fullyExplored", Value::Byte(0))
            .with("height", Value::Short(128))
            .with("mapId", Value::Long(self.id))
            .with("mapLocked", Value::Byte(self.locked as i8))
            .with("parentMapId", Value::Long(self.parent))
            .with("scale", Value::Byte(self.scale as i8))
            .with("unlimitedTracking", Value::Byte(self.unlimited as i8))
            .with("width", Value::Short(128))
            .with("xCenter", Value::Int(self.cx))
            .with("zCenter", Value::Int(self.cz))
    }

    fn from_nbt(c: &Compound) -> Option<Self> {
        let id = c.int("mapId")?;
        let mut m = Self::new(id, c.int("dimension").unwrap_or(0) as i32, c.int("scale").unwrap_or(0).clamp(0, 4) as u8, 0, 0);
        m.cx = c.int("xCenter").unwrap_or(0) as i32;
        m.cz = c.int("zCenter").unwrap_or(0) as i32;
        m.parent = c.int("parentMapId").unwrap_or(-1);
        m.locked = c.int("mapLocked").unwrap_or(0) != 0;
        if let Some(Value::ByteArray(b)) = c.get("colors") {
            for (i, px) in b.chunks_exact(4).take(128 * 128).enumerate() {
                m.colors[i] = u32::from_le_bytes([px[0], px[1], px[2], px[3]]);
            }
        }
        // 印（BDS から来た地図も同じ形。key の type 1 = ブロックの位置だけ読む。人の印は保存されない）
        if let Some(Value::List(_, l)) = c.get("decorations") {
            for v in l {
                let Value::Compound(d) = v else { continue };
                let (Some(data), Some(key)) = (d.compound("data"), d.compound("key")) else { continue };
                if key.int("type") != Some(1) {
                    continue;
                }
                let g = |c: &Compound, k: &str| c.int(k).unwrap_or(0);
                m.marks.push(Mark {
                    pos: [g(key, "blockX") as i32, g(key, "blockY") as i32, g(key, "blockZ") as i32],
                    kind: g(data, "type") as u8,
                    rot: g(data, "rot") as u8,
                    x: g(data, "x") as i8,
                    y: g(data, "y") as i8,
                });
            }
        }
        // 行き先の印がある地図は探検家の地図（遠い人も縁の小さい丸で出す。前は読み直すと落ちていた）
        m.unlimited = !m.marks.is_empty();
        // 前の KDS が作った探検家の地図は 0 で保存していた。行き先の印（ブロックの位置の印）は探検家の地図にしか付かないので、印があれば立てる
        m.unlimited = c.int("unlimitedTracking").unwrap_or(0) != 0 || !m.marks.is_empty();
        m.origin = c.str("karoOrigin").map(|s| s.to_string());
        if c.int("karoNoCopy").unwrap_or(0) != 0 {
            m.nocopy = Some(c.str("karoNoCopyOwner").map(|s| s.to_string()));
        }
        m.dirty = false;
        Some(m)
    }
}

#[derive(Default)]
struct Store {
    root: Option<PathBuf>,
    inited: bool,
    maps: HashMap<i64, MapData>,
    /// 読めなかった番号（何度も読みに行かない）
    missing: HashSet<i64>,
    next_id: i64,
    /// ブロック → 地図の色の番号
    colours: HashMap<u32, u8>,
    /// 行動パックの map_color（番号 BASE.len() から）
    extra: Vec<[u8; 3]>,
    /// 地図を見た人（MapInfoRequest を送ってきた runtime id）
    subs: HashMap<i64, HashSet<u64>>,
    /// 白紙の地図を同じ tick に 2 度使わない（runtime id → tick）
    last_use: HashMap<u64, u64>,
    /// BDS のワールドの map_<id>（globals）を maps/ へ写し終えた → 頼まれていた地図を送り直す
    resend: bool,
    /// 探検家の地図が指した構造物の始まり（構造物の名前 → (次元, チャンク x, z)）。Java の StructureStart の references。
    /// maps/structure_refs.txt に 1 行 1 つ（名前 次元 x z）で残す。None はまだ読んでいない
    refs: Option<HashMap<String, HashSet<(i32, i32, i32)>>>,
    /// このワールドの印（maps/karo-world-id。鯖をまたいで運ぶ地図の出どころに使う）
    world_id: Option<String>,
    /// ほかの karo から来た地図: 出どころ → この鯖の番号（maps/karo-origins.txt に 1 行 1 つ）。None はまだ読んでいない
    origins: Option<HashMap<String, i64>>,
    /// 書く係（WRITER）に渡してまだ書き終わっていない地図（番号 → 件数）。save はこれを飛ばす（古い写しで新しい絵を消さない）
    queued: HashMap<i64, u32>,
}

// ---- 書く係（鯖移動で来た地図の保存を tick の外へ） ----
// 鯖移動で地図を多く持った人が来ると、行き先の読み込み（スクリプトの setDynamicProperty → carry_in）が地図 1 枚ごとに
// map_<id>.dat と karo-origins.txt を書いて fsync を待ち、地図 50 枚で 17 秒止まった（12/13 carry-real の試験。HDD）。
// 送り元の口から絵を取る fetch_into も、STORE を持ったまま書いていた。その 2 つは中身の写しだけ作って、ここで別のスレッドが書く。
// 同じファイルは最後の写しだけを書く（まとめて書く）。止めるときと /save hold は save_forced が書き終わりを待ってから書く。

/// 書く物（地図の番号・ファイル・中身）。番号の無いものは karo-origins.txt
type Write = (Option<i64>, PathBuf, Vec<u8>);
/// 渡してまだ書いていない件数
static WRITE_PENDING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static WRITER: LazyLock<Mutex<Option<std::sync::mpsc::Sender<Write>>>> = LazyLock::new(|| {
    let (tx, rx) = std::sync::mpsc::channel::<Write>();
    let ok = std::thread::Builder::new()
        .name("map-writer".into())
        .spawn(move || {
            while let Ok(first) = rx.recv() {
                // 今たまっている物をまとめる（同じファイルは最後の写しだけ）
                let mut batch = vec![first];
                while let Ok(x) = rx.try_recv() {
                    batch.push(x);
                }
                let n = batch.len();
                let mut ids: HashMap<i64, u32> = HashMap::new();
                let mut last: HashMap<PathBuf, (usize, Vec<u8>)> = HashMap::new();
                for (i, (id, p, d)) in batch.into_iter().enumerate() {
                    if let Some(id) = id {
                        *ids.entry(id).or_default() += 1;
                    }
                    last.insert(p, (i, d));
                }
                let mut files: Vec<(PathBuf, (usize, Vec<u8>))> = last.into_iter().collect();
                files.sort_by_key(|(_, (i, _))| *i);
                for (p, (_, d)) in files {
                    if let Some(dir) = p.parent() {
                        let _ = std::fs::create_dir_all(dir);
                    }
                    if let Err(e) = crate::config::write_atomic(&p, &d) {
                        eprintln!("地図: {} を書けない: {e}", p.display());
                    }
                }
                {
                    let mut g = STORE.lock().unwrap();
                    for (id, k) in ids {
                        if let Some(c) = g.queued.get_mut(&id) {
                            *c = c.saturating_sub(k);
                            if *c == 0 {
                                g.queued.remove(&id);
                            }
                        }
                    }
                }
                WRITE_PENDING.fetch_sub(n, std::sync::atomic::Ordering::SeqCst);
            }
        })
        .is_ok();
    Mutex::new(ok.then_some(tx))
});

/// 書く係が渡した物を書き終えるまで待つ（長くても 30 秒）。STORE を持たずに呼ぶ
fn wait_writer() {
    let t = std::time::Instant::now();
    while WRITE_PENDING.load(std::sync::atomic::Ordering::SeqCst) > 0 && t.elapsed() < std::time::Duration::from_secs(30) {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// globals の map_<id> の写し（0 まだ・1 写している・2 済み）
static IMPORT: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// BDS から来たワールド（KWF の globals.kwg に LevelDB の map_<id> がある）の地図を、初めて知らない番号を頼まれたときに
/// 別スレッドで 1 度だけ globals を流し読みし、maps/map_<id>.dat に無いものだけ写す（中身は同じ LittleEndian の NBT）。
/// 済んだら読めなかった番号を忘れ、頼んでいた人へ送り直す（tick）。
fn start_import(world_root: PathBuf, dir: PathBuf) {
    use std::sync::atomic::Ordering;
    if IMPORT.compare_exchange(0, 1, Ordering::SeqCst, Ordering::SeqCst).is_err() {
        return;
    }
    std::thread::spawn(move || {
        let t0 = std::time::Instant::now();
        let (mut seen, mut wrote) = (0, 0);
        if let Ok(mut r) = crate::world::kwf::GlobalsReader::open(&world_root) {
            while let Ok(Some((k, v))) = r.next_entry() {
                let Some(id) = k.strip_prefix(b"map_").and_then(|x| std::str::from_utf8(x).ok()).and_then(|x| x.parse::<i64>().ok()) else { continue };
                seen += 1;
                let path = dir.join(format!("map_{id}.dat"));
                if path.exists() {
                    continue;
                }
                let _ = std::fs::create_dir_all(&dir);
                match crate::config::write_atomic(&path, &v) {
                    Ok(()) => wrote += 1,
                    Err(e) => eprintln!("地図: map_{id} を写せない: {e}"),
                }
            }
        }
        IMPORT.store(2, Ordering::SeqCst);
        let mut g = STORE.lock().unwrap();
        g.missing.clear();
        g.resend = true;
        eprintln!("地図: ワールドの map_ {seen} 枚を見て {wrote} 枚を maps/ へ写した（{:.1} 秒）", t0.elapsed().as_secs_f32());
    });
}

static STORE: LazyLock<Mutex<Store>> = LazyLock::new(|| Mutex::new(Store::default()));

/// 書く係へ渡す（渡せたら true）
fn send_write(w: Write) -> bool {
    let g = WRITER.lock().unwrap();
    let Some(tx) = g.as_ref() else { return false };
    WRITE_PENDING.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    if tx.send(w).is_err() {
        WRITE_PENDING.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        return false;
    }
    true
}

impl Store {
    fn init(&mut self, shared: &Shared) {
        if self.inited {
            return;
        }
        self.inited = true;
        self.root = shared.world().is_some().then(|| shared.players_dir.parent().map(|p| p.join("maps"))).flatten();
        // 番号はある地図のいちばん大きい番号の次から（BDS から来た負の番号とはぶつからない）
        let mut max = 0i64;
        if let Some(dir) = &self.root {
            for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let n = e.file_name().to_string_lossy().to_string();
                if let Some(v) = n.strip_prefix("map_").and_then(|r| r.strip_suffix(".dat")).and_then(|v| v.parse::<i64>().ok()) {
                    max = max.max(v);
                }
            }
        }
        self.next_id = max + 1;
    }

    fn load_refs(&mut self) -> &mut HashMap<String, HashSet<(i32, i32, i32)>> {
        if self.refs.is_none() {
            let mut m: HashMap<String, HashSet<(i32, i32, i32)>> = HashMap::new();
            let text = self.root.as_ref().and_then(|r| std::fs::read_to_string(r.join("structure_refs.txt")).ok()).unwrap_or_default();
            for line in text.lines() {
                let f: Vec<&str> = line.split_whitespace().collect();
                if let [name, d, x, z] = f[..] {
                    if let (Ok(d), Ok(x), Ok(z)) = (d.parse(), x.parse(), z.parse()) {
                        m.entry(name.to_string()).or_default().insert((d, x, z));
                    }
                }
            }
            self.refs = Some(m);
        }
        self.refs.as_mut().unwrap()
    }

    fn refs_for(&mut self, structure: &str) -> HashSet<(i32, i32, i32)> {
        self.load_refs().get(structure).cloned().unwrap_or_default()
    }

    /// 始まりを指したと残す（すぐ書く。地図より先に消えると同じ宝を 2 枚が指すので）
    fn add_ref(&mut self, structure: &str, dim: i32, cx: i32, cz: i32) {
        if !self.load_refs().entry(structure.to_string()).or_default().insert((dim, cx, cz)) {
            return;
        }
        let Some(dir) = self.root.clone() else { return };
        let mut text = String::new();
        let refs = self.refs.as_ref().unwrap();
        let mut names: Vec<&String> = refs.keys().collect();
        names.sort();
        for n in names {
            let mut v: Vec<&(i32, i32, i32)> = refs[n].iter().collect();
            v.sort();
            for (d, x, z) in v {
                text.push_str(&format!("{n} {d} {x} {z}\n"));
            }
        }
        let _ = std::fs::create_dir_all(&dir);
        let _ = crate::config::write_atomic(&dir.join("structure_refs.txt"), text.as_bytes());
    }

    /// このワールドの印。無ければ作って maps/karo-world-id に残す（ワールドを写すと同じ印になるが、写したワールドどうしは同じ地図を持っている）
    fn world_id(&mut self) -> String {
        if let Some(w) = &self.world_id {
            return w.clone();
        }
        let file = self.root.as_ref().map(|r| r.join("karo-world-id"));
        let read = file.as_ref().and_then(|f| std::fs::read_to_string(f).ok()).map(|s| s.trim().to_string()).filter(|s| !s.is_empty() && !s.contains(':'));
        let w = read.unwrap_or_else(|| {
            use std::hash::{BuildHasher, Hasher};
            let mut h = std::collections::hash_map::RandomState::new().build_hasher();
            h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
            h.write_u32(std::process::id());
            let w = format!("{:016x}", h.finish());
            if let Some(f) = &file {
                let _ = std::fs::create_dir_all(f.parent().unwrap());
                let _ = crate::config::write_atomic(f, w.as_bytes());
            }
            w
        });
        self.world_id = Some(w.clone());
        w
    }

    fn load_origins(&mut self) -> &mut HashMap<String, i64> {
        if self.origins.is_none() {
            let text = self.root.as_ref().and_then(|r| std::fs::read_to_string(r.join("karo-origins.txt")).ok()).unwrap_or_default();
            let m = text.lines().filter_map(|l| l.split_once(' ').and_then(|(o, id)| Some((o.to_string(), id.trim().parse::<i64>().ok()?)))).collect();
            self.origins = Some(m);
        }
        self.origins.as_mut().unwrap()
    }

    fn save_origins(&mut self) {
        let Some(dir) = self.root.clone() else { return };
        let mut l: Vec<String> = self.load_origins().iter().map(|(o, id)| format!("{o} {id}")).collect();
        l.sort();
        let _ = std::fs::create_dir_all(&dir);
        let _ = crate::config::write_atomic(&dir.join("karo-origins.txt"), (l.join("\n") + "\n").as_bytes());
    }

    fn path(&self, id: i64) -> Option<PathBuf> {
        self.root.as_ref().map(|r| r.join(format!("map_{id}.dat")))
    }

    fn get(&mut self, id: i64) -> Option<&mut MapData> {
        if !self.maps.contains_key(&id) {
            if self.missing.contains(&id) {
                return None;
            }
            let loaded = self.path(id).and_then(|p| std::fs::read(p).ok()).and_then(|b| nbt::read_compound(&mut crate::proto::io::Reader::new(&b), nbt::Enc::LittleEndian).ok()).and_then(|c| MapData::from_nbt(&c));
            match loaded {
                Some(m) => {
                    self.maps.insert(id, m);
                }
                None => {
                    self.missing.insert(id);
                    if let Some(dir) = self.root.clone() {
                        if let Some(w) = dir.parent() {
                            start_import(w.to_path_buf(), dir);
                        }
                    }
                    return None;
                }
            }
        }
        self.maps.get_mut(&id)
    }

    fn create(&mut self, dim: i32, scale: u8, x: i32, z: i32) -> i64 {
        let id = self.next_id;
        self.next_id += 1;
        self.missing.remove(&id);
        self.maps.insert(id, MapData::new(id, dim, scale, x, z));
        // すぐ書く: 30 秒ごとの保存の前に落ちると、持ち物（1 分ごと）に残った番号の地図が無くなり（統合版で「不明な地図」）、
        // 起き直したときの next_id（ある地図のいちばん大きい番号 + 1）が同じ番号をもう一度配ってしまう
        self.save_one(id);
        id
    }

    /// 地図 id の今の中身を書く係に渡す（ここでは待たない）。渡せなければその場で書く
    fn queue_one(&mut self, id: i64) {
        let Some(dir) = self.root.clone() else { return };
        let Some(m) = self.maps.get_mut(&id) else { return };
        let data = nbt::to_bytes(nbt::Enc::LittleEndian, &m.to_nbt());
        m.dirty = false;
        if !send_write((Some(id), dir.join(format!("map_{id}.dat")), data)) {
            self.maps.get_mut(&id).unwrap().dirty = true;
            self.save_one(id);
            return;
        }
        *self.queued.entry(id).or_default() += 1;
    }

    /// karo-origins.txt を書く係に渡す。渡せなければその場で書く
    fn queue_origins(&mut self) {
        let Some(dir) = self.root.clone() else { return };
        let mut l: Vec<String> = self.load_origins().iter().map(|(o, id)| format!("{o} {id}")).collect();
        l.sort();
        if !send_write((None, dir.join("karo-origins.txt"), (l.join("\n") + "\n").into_bytes())) {
            self.save_origins();
        }
    }

    fn save_one(&mut self, id: i64) {
        let Some(dir) = self.root.clone() else { return };
        let Some(m) = self.maps.get_mut(&id) else { return };
        let _ = std::fs::create_dir_all(&dir);
        let data = nbt::to_bytes(nbt::Enc::LittleEndian, &m.to_nbt());
        match crate::config::write_atomic(&dir.join(format!("map_{id}.dat")), &data) {
            Ok(()) => m.dirty = false,
            Err(e) => eprintln!("地図: map_{id} を書けない: {e}"),
        }
    }

    fn save(&mut self) -> usize {
        let Some(dir) = self.root.clone() else { return 0 };
        let mut n = 0;
        let queued = std::mem::take(&mut self.queued);
        // 書く係に渡してまだの地図は飛ばす（その後の変わりは次の保存で書く）
        for m in self.maps.values_mut().filter(|m| m.dirty && !queued.contains_key(&m.id)) {
            let _ = std::fs::create_dir_all(&dir);
            let data = nbt::to_bytes(nbt::Enc::LittleEndian, &m.to_nbt());
            match crate::config::write_atomic(&dir.join(format!("map_{}.dat", m.id)), &data) {
                Ok(()) => {
                    m.dirty = false;
                    n += 1;
                }
                Err(e) => eprintln!("地図: map_{} を書けない: {e}", m.id),
            }
        }
        self.queued = queued;
        n
    }

    fn colour_of(&mut self, shared: &Shared, rid: u32) -> u8 {
        if let Some(&c) = self.colours.get(&rid) {
            return c;
        }
        let name = shared.blocks.by_hash(rid).map(|b| b.name.as_str()).unwrap_or("");
        let mut c = name.strip_prefix("minecraft:").map(colour_by_name).unwrap_or(NOT_KNOWN);
        // 行動パックのブロックの minecraft:map_color（BDS はその色をそのまま描く）
        if let Some(rgb) = (!name.starts_with("minecraft:")).then(|| crate::game::bp::block::get(name).and_then(|x| x.map_color)).flatten() {
            let i = self.extra.iter().position(|x| *x == rgb).unwrap_or_else(|| {
                self.extra.push(rgb);
                self.extra.len() - 1
            });
            if BASE.len() + i < NOT_KNOWN as usize {
                c = (BASE.len() + i) as u8;
            }
        }
        if c == NOT_KNOWN {
            // 名前で決まらない物: 当たりの箱があれば石の色、無ければ描かない
            c = if shared.tables.blocks.get(&rid).is_some_and(|b| !b.boxes.is_empty()) { 11 } else { 0 };
        }
        self.colours.insert(rid, c);
        c
    }
}

/// ブロックの名前（minecraft: を外したもの）→ 地図の色の番号。決まらなければ NOT_KNOWN。
fn colour_by_name(n: &str) -> u8 {
    const DYES: [&str; 16] = ["white", "orange", "magenta", "light_blue", "yellow", "lime", "pink", "gray", "light_gray", "cyan", "purple", "blue", "brown", "green", "red", "black"];
    let n = n.strip_prefix("waxed_").unwrap_or(n);
    let has = |xs: &[&str]| xs.iter().any(|x| n.contains(x));
    // 描かない（下を見る）
    if n.ends_with("air") || has(&["torch", "rail", "button", "lever", "tripwire", "redstone_wire", "light_block", "barrier", "structure_void", "end_rod", "string"]) {
        return 0;
    }
    if (n == "glass" || n == "glass_pane") || (n.contains("glass") && !n.contains("stained") && !n.contains("tinted")) {
        return 0;
    }
    if matches!(n, "water" | "flowing_water" | "bubble_column" | "seagrass" | "kelp" | "tall_seagrass") {
        return WATER;
    }
    if matches!(n, "lava" | "flowing_lava" | "fire" | "tnt" | "redstone_block") {
        return 4;
    }
    if n == "grass_block" || n == "slime" {
        return 1;
    }
    // 草花・作物・葉
    if has(&[
        "leaves", "sapling", "flower", "tulip", "short_grass", "tall_grass", "fern", "vine", "bush", "cactus", "sugar_cane", "reeds", "waterlily", "lily_pad", "wheat", "carrots", "potatoes", "beetroot", "_stem",
        "dandelion", "poppy", "orchid", "allium", "bluet", "houstonia", "oxeye", "cornflower", "lily_of_the_valley", "wither_rose", "sunflower", "lilac", "rose_bush", "peony", "pink_petals", "azalea",
        "dripleaf", "spore_blossom", "cocoa", "pitcher", "propagule", "deadbush", "dead_bush", "leaf_litter", "wildflowers",
    ]) && !n.contains("mushroom_stem")
        && !n.contains("crimson_stem")
        && !n.contains("warped_stem")
    {
        return 7;
    }
    if n == "bamboo" || n == "bamboo_sapling" {
        return 7;
    }
    // 先に決める名前（色の前置きとぶつかるもの）
    match n {
        "red_sand" | "red_sandstone" | "cut_red_sandstone" | "chiseled_red_sandstone" | "smooth_red_sandstone" => return 15,
        "red_nether_brick" | "red_nether_bricks" => return 35,
        "brown_mushroom_block" | "brown_mushroom" => return 10,
        "blue_ice" => return 5,
        "mushroom_stem" => return 3,
        _ => {}
    }
    if n.starts_with("red_sandstone") || n.starts_with("smooth_red_sandstone") || n.starts_with("red_nether_brick") {
        return if n.starts_with("red_nether") { 35 } else { 15 };
    }
    // 16 色
    for (i, d) in DYES.iter().enumerate() {
        if let Some(rest) = n.strip_prefix(d).and_then(|r| r.strip_prefix('_')) {
            if rest == "terracotta" {
                return 36 + i as u8;
            }
            return if i == 0 { 8 } else { 14 + i as u8 };
        }
    }
    if n.contains("deepslate") {
        return 59;
    }
    // 銅の錆
    if n.contains("copper") {
        return if n.starts_with("exposed_") {
            44
        } else if n.starts_with("weathered_") {
            56
        } else if n.starts_with("oxidized_") {
            55
        } else {
            15
        };
    }
    match n {
        "dirt" | "coarse_dirt" | "farmland" | "dirt_path" | "grass_path" | "rooted_dirt" | "granite" | "polished_granite" | "packed_mud" | "jukebox" | "hanging_roots" => return 10,
        "podzol" | "mangrove_roots" | "muddy_mangrove_roots" | "campfire" | "soul_campfire" => return 34,
        "mycelium" | "amethyst_block" | "budding_amethyst" | "chorus_plant" | "chorus_flower" | "shulker_box" => return 24,
        "mud" => return 45,
        "mud_bricks" => return 44,
        "sand" | "suspicious_sand" | "end_stone" | "end_bricks" | "glowstone" | "bone_block" | "scaffolding" | "turtle_egg" => return 2,
        "snow" | "snow_layer" | "powder_snow" => return 8,
        "ice" | "packed_ice" | "frosted_ice" => return 5,
        "clay" => return 9,
        "tuff" | "polished_tuff" | "tuff_bricks" | "chiseled_tuff" => return 43,
        "calcite" => return 36,
        "dripstone_block" | "pointed_dripstone" => return 48,
        "netherrack" | "nether_brick" | "nether_bricks" | "nether_gold_ore" | "quartz_ore" | "magma" | "nether_brick_fence" => return 35,
        "nether_wart_block" | "shroomlight" | "brick_block" | "bricks" | "nether_wart" => return 28,
        "crimson_nylium" => return 52,
        "crimson_hyphae" | "stripped_crimson_hyphae" => return 54,
        "warped_nylium" => return 55,
        "warped_hyphae" | "stripped_warped_hyphae" => return 57,
        "warped_wart_block" => return 58,
        "soul_sand" | "soul_soil" => return 26,
        "obsidian" | "crying_obsidian" | "coal_block" | "ancient_debris" | "netherite_block" | "basalt" | "polished_basalt" | "smooth_basalt" | "sculk" | "dragon_egg" | "ender_chest" | "respawn_anchor" => return 29,
        "diorite" | "polished_diorite" | "sea_lantern" | "quartz_block" | "smooth_quartz" | "quartz_bricks" | "quartz_pillar" | "chiseled_quartz_block" | "target" => return 14,
        "iron_block" | "iron_bars" | "iron_door" | "iron_trapdoor" | "anvil" | "chipped_anvil" | "damaged_anvil" | "cauldron" | "hopper" | "lantern" | "soul_lantern" | "chain" | "iron_chain" | "brewing_stand" | "heavy_weighted_pressure_plate" | "grindstone" => return 6,
        "gold_block" | "light_weighted_pressure_plate" | "bell" | "raw_gold_block" => return 30,
        "diamond_block" | "prismarine_bricks" | "dark_prismarine" | "beacon" => return 31,
        "prismarine" => return 23,
        "lapis_block" => return 32,
        "emerald_block" => return 33,
        "raw_iron_block" => return 60,
        "glow_lichen" => return 61,
        "moss_block" | "moss_carpet" | "pale_moss_block" | "pale_moss_carpet" => return 27,
        "melon_block" | "melon" => return 19,
        "hay_block" | "sponge" | "wet_sponge" | "bamboo_block" | "bamboo_planks" | "bamboo_mosaic" | "bee_nest" | "beehive" | "honey_block" | "honeycomb_block" => return 18,
        "pumpkin" | "carved_pumpkin" | "lit_pumpkin" | "terracotta" | "hardened_clay" => return 15,
        "web" | "cobweb" => return 3,
        "gravel" | "bedrock" | "stone" | "cobblestone" => return 11,
        _ => {}
    }
    if n.contains("blackstone") {
        return 29;
    }
    if n.contains("purpur") {
        return 16;
    }
    if n.contains("sandstone") {
        return 2;
    }
    if n.contains("prismarine") {
        return 23;
    }
    if n.contains("quartz") {
        return 14;
    }
    if n.contains("brick") && !n.contains("stone") && !n.contains("mud") && !n.contains("end_") {
        return 28;
    }
    // 木の種類（板・原木・階段・柵など）
    let wood = n.trim_start_matches("stripped_");
    for (p, c) in [
        ("dark_oak", 26u8),
        ("pale_oak", 14),
        ("oak", 13),
        ("spruce", 34),
        ("birch", 2),
        ("jungle", 10),
        ("acacia", 15),
        ("cherry", 36),
        ("mangrove", 28),
        ("bamboo", 18),
        ("crimson", 53),
        ("warped", 56),
    ] {
        if wood.starts_with(p) {
            return c;
        }
    }
    if has(&["planks", "log", "wood", "chest", "crafting_table", "bookshelf", "barrel", "noteblock", "note_block", "composter", "lectern", "loom", "fletching_table", "cartography_table", "smithing_table", "ladder", "sign", "door", "fence", "trapdoor"]) {
        return 13;
    }
    if has(&["stone", "ore", "andesite", "furnace", "dispenser", "dropper", "observer", "piston", "cobble"]) {
        return 11;
    }
    NOT_KNOWN
}

/// 陰を付けた色（RGBA）
fn shade(idx: u8, level: u8, extra: &[[u8; 3]]) -> u32 {
    let b = match idx as usize {
        0 => return 0,
        i if i < BASE.len() => BASE[i],
        i => match extra.get(i - BASE.len()) {
            Some(x) => *x,
            None => return 0,
        },
    };
    let m = [180u32, 220, 255, 135][level as usize];
    let f = |v: u8| (v as u32 * m / 255) & 0xff;
    f(b[0]) | (f(b[1]) << 8) | (f(b[2]) << 16) | (0xff << 24)
}

/// 列のいちばん上の描くブロック（色・高さ・水の深さ）。col は下から上の順。
fn scan(st: &mut Store, shared: &Shared, col: &[u32], lo: i32) -> (u8, i32, i32) {
    for i in (0..col.len()).rev() {
        let c = st.colour_of(shared, col[i]);
        if c == 0 {
            continue;
        }
        let mut depth = 0;
        if c == WATER {
            let mut j = i;
            while j > 0 && depth < 32 && st.colour_of(shared, col[j]) == WATER {
                depth += 1;
                j -= 1;
            }
        }
        return (c, lo + i as i32, depth);
    }
    (0, lo, 0)
}

/// 区画（0〜63）を描く。画素が変わったら true。
fn render_tile(st: &mut Store, shared: &Shared, id: i64, tile: usize) -> bool {
    let Some(m) = st.maps.get(&id) else { return false };
    let (dim, scale, cx, cz) = (m.dim, m.scale, m.cx, m.cz);
    let s = 1i32 << scale;
    let (tx, tz) = ((tile % 8) as i32, (tile / 8) as i32);
    let (ox, oz) = (cx - 64 * s, cz - 64 * s);
    // 17 行（0 行目は北の隣。陰に使う）× 16 列の (色, 高さ, 水の深さ)
    let mut cols = [[(0u8, 0i32, 0i32); 16]; 17];
    if dim == 1 {
        // ネザー: 天井があるので土と石のまだら（バニラと同じ）
        for (row, line) in cols.iter_mut().enumerate() {
            for (dx, v) in line.iter_mut().enumerate() {
                let xw = ox + (tx * 16 + dx as i32) * s;
                let zw = oz + (tz * 16 + row as i32 - 1) * s;
                let mut l = xw.wrapping_add(zw.wrapping_mul(231871));
                l = l.wrapping_mul(l).wrapping_mul(31287121).wrapping_add(l.wrapping_mul(11));
                *v = (if (l >> 20) & 1 == 0 { 10 } else { 11 }, 100, 0);
            }
        }
    } else {
        let Some(w) = shared.world_in(dim) else { return false };
        let (lo, hi) = crate::world::terrain_gen::y_range(dim);
        let sy = (hi - lo) as usize;
        if s == 1 {
            let (x0, z0) = (ox + tx * 16, oz + tz * 16 - 1);
            let ids = w.read_box([x0, lo, z0], [x0 + 15, hi - 1, z0 + 16], &shared.blocks, shared.air, shared.fallback_block);
            for dx in 0..16 {
                for row in 0..17 {
                    let o = (dx * 17 + row) * sy;
                    cols[row][dx] = scan(st, shared, &ids[o..o + sy], lo);
                }
            }
        } else {
            // 縮尺 1 以上（Java の MapItem.update と同じ考え）: 升（s×s 列）の中でいちばん多い色・高さと水の深さは平均。
            // 軽さのため升の中は最大 4×4 列を等間隔に見る（縮尺 1 は 2×2 全部・2 は 4×4 全部・3 以上は間引く）
            let k = s.min(4);
            let step = s / k;
            for row in 0..17 {
                for dx in 0..16 {
                    let bx = ox + (tx * 16 + dx as i32) * s;
                    let bz = oz + (tz * 16 + row as i32 - 1) * s;
                    let mut count: [u16; 64] = [0; 64];
                    let (mut hsum, mut dsum, mut n) = (0i64, 0i32, 0i32);
                    for i in 0..k {
                        for j in 0..k {
                            let (xw, zw) = (bx + i * step + step / 2, bz + j * step + step / 2);
                            let ids = w.read_box([xw, lo, zw], [xw, hi - 1, zw], &shared.blocks, shared.air, shared.fallback_block);
                            let (c, h, d) = scan(st, shared, &ids, lo);
                            if c == 0 {
                                continue;
                            }
                            count[(c as usize).min(63)] += 1;
                            hsum += h as i64;
                            dsum += d;
                            n += 1;
                        }
                    }
                    if n == 0 {
                        continue;
                    }
                    // 同じ数なら番号の小さい色（決まった結果にする）
                    let best = (1..64).max_by_key(|&c| (count[c], std::cmp::Reverse(c))).unwrap_or(0) as u8;
                    cols[row][dx] = (best, (hsum / n as i64) as i32, dsum / n);
                }
            }
        }
    }
    let mut changed = false;
    let m = st.maps.get_mut(&id).unwrap();
    for row in 1..17 {
        for dx in 0..16 {
            let (c, h, depth) = cols[row][dx];
            let px = tx * 16 + dx as i32;
            let pz = tz * 16 + row as i32 - 1;
            let odd = ((px + pz) & 1) as f64;
            let level = if c == WATER {
                let d = depth as f64 * 0.1 + odd * 0.2;
                if d < 0.5 {
                    2
                } else if d > 0.9 {
                    0
                } else {
                    1
                }
            } else {
                let hn = if cols[row - 1][dx].0 == 0 { h } else { cols[row - 1][dx].1 };
                let d = (h - hn) as f64 * 4.0 / (s + 4) as f64 + (odd - 0.5) * 0.4;
                if d > 0.6 {
                    2
                } else if d < -0.6 {
                    0
                } else {
                    1
                }
            };
            let v = shade(c, level, &st.extra);
            let i = (pz * 128 + px) as usize;
            // 描けなかった所（チャンクが無いなど）は前の色を残す
            if v != 0 && m.colors[i] != v {
                m.colors[i] = v;
                changed = true;
            }
        }
    }
    if changed {
        m.dirty = true;
        m.rev += 1;
    }
    changed
}

/// 画素を送る形（BE の int32: A | R<<8 | G<<16 | B<<24）
fn put_pixel(w: &mut Writer, c: u32) {
    // バイトの並びは R・G・B・A（12/7 実機: B・G・R・A で送ると水の青が赤に見えた）
    let [r, g, b, a] = c.to_le_bytes();
    let v = (r as u32) | ((g as u32) << 8) | ((b as u32) << 16) | ((a as u32) << 24);
    w.be_i32(v.swap_bytes() as i32);
}

/// 地図の印（1 つ）。BDS 1.26.66 と同じく、人の印は TrackedObjects（その人の unique id）と 1 対 1 で並べる。
/// 向き・名前は送らない（BDS は Rotation 0・Label 空。向きは統合版が追っている人から描く）。
pub struct Deco {
    pub uid: i64,
    pub kind: u8,
    pub x: i8,
    pub y: i8,
    pub color: u32,
    /// 向き（0〜15、16 分の 1 周。南が 0）。12/7 実機: いつも 0 で全員同じ向きだった
    pub rot: u8,
    /// ブロックの位置に付いた印なら、その位置（TrackedObjects は Block の種類で送る）
    pub pos: Option<[i32; 3]>,
}

/// ClientBoundMapItemData。
/// included: 含まれる地図の一覧だけ（BDS は MapInfoRequest に、一覧だけの物と、画素・印の物を分けて返す）。
/// rect = (x, y, 幅, 高さ) の画素。decos があれば TrackedObjects と Decorations を同じ数だけ付ける。
fn data_packet(m: &MapData, included: bool, rect: Option<(i32, i32, i32, i32)>, decos: Option<&[Deco]>) -> Vec<u8> {
    crate::proto::packets::packet(ID_DATA, |w| {
        // Origin の y は BDS では 0
        w.vari64(m.id).u8(m.dim as u8).bool(m.locked).block_pos([m.cx, 0, m.cz]);
        // MapsIncludedIn
        w.bool(included);
        if included {
            w.varu32(1).vari64(m.id);
        }
        // Scale
        w.bool(true).u8(m.scale);
        // TrackedObjects・Decorations
        match decos {
            Some(list) => {
                w.bool(true).varu32(list.len() as u32);
                for x in list {
                    match x.pos {
                        // Type 1（Block）・EntityUniqueID なし・BlockPosition あり
                        Some(p) => {
                            w.i32(1).bool(false).bool(true).block_pos(p);
                        }
                        // Type 0（Entity）・EntityUniqueID あり・BlockPosition なし
                        None => {
                            w.i32(0).bool(true).vari64(x.uid).bool(false);
                        }
                    }
                }
                w.bool(true).varu32(list.len() as u32);
                for x in list {
                    w.u8(x.kind).u8(x.rot).u8(x.x as u8).u8(x.y as u8).string("");
                    put_pixel(w, x.color);
                }
            }
            None => {
                w.bool(false).bool(false);
            }
        }
        match rect {
            Some((x, y, wd, ht)) => {
                w.bool(true).vari32(wd).bool(true).vari32(ht).bool(true).vari32(x).bool(true).vari32(y);
                w.bool(true).varu32((wd * ht) as u32);
                for row in y..y + ht {
                    for col in x..x + wd {
                        put_pixel(w, m.colors[(row * 128 + col) as usize]);
                    }
                }
            }
            None => {
                w.bool(false).bool(false).bool(false).bool(false).bool(false);
            }
        }
    })
}

/// Java の入口（java/maps.rs）に見せる地図の中身
pub struct View {
    pub dim: i32,
    pub scale: u8,
    pub locked: bool,
    pub cx: i32,
    pub cz: i32,
    pub rev: u64,
    /// 画素（RGBA）。rev が since と同じとき・since が u64::MAX のときは None（写さない）
    pub colors: Option<Vec<u32>>,
}

/// 地図の中身を見る（無ければ None。知らない番号は統合版と同じく BDS のワールドからの写しを始める）
pub fn view(shared: &Shared, id: i64, since: u64) -> Option<View> {
    let mut g = STORE.lock().unwrap();
    g.init(shared);
    let m = g.get(id)?;
    Some(View { dim: m.dim, scale: m.scale, locked: m.locked, cx: m.cx, cz: m.cz, rev: m.rev, colors: (m.rev != since && since != u64::MAX).then(|| m.colors.clone()) })
}

/// 地図の全体（BDS と同じ 2 つ: 含まれる地図の一覧だけ → 128×128 の画素と、空の TrackedObjects・Decorations）
fn full_packets(m: &MapData) -> Vec<Vec<u8>> {
    vec![data_packet(m, true, None, None), data_packet(m, false, Some((0, 0, 128, 128)), Some(&m.mark_decos()))]
}

/// ほかの人の印の色（R | G<<8 | B<<16 | A<<24）。runtime id を 6 で割った余りで選ぶ。
/// Java の入口（java/maps.rs）は同じ並びで、リソースパックで色を付けた印の種類に当てる。
pub const OTHER_COLOURS: [u32; 6] = [0xffff_ff54, 0xffed_eded, 0xff54_ff54, 0xff54_54ff, 0xff54_ffff, 0xffff_54ff];

/// 地図 id の人の印（見る人 viewer の分。統合版と同じ決め方）。Java の入口から使う。地図が無ければ None
pub fn player_marks(shared: &Shared, id: i64, viewer: u64, sessions: &HashMap<ConnId, Session>) -> Option<Vec<Deco>> {
    let mut g = STORE.lock().unwrap();
    g.init(shared);
    let m = g.get(id)?;
    Some(player_decos(m, viewer, sessions))
}

/// 地図 m に出す人の印（見る人 viewer の分）。BDS 1.26.66 で確かめた決まり:
/// - 位置 f = (人の位置 − 中心) / 縮尺。r = f の四捨五入（0.5 は 0 から遠い方）
/// - r が −64〜63 なら種類 0（白い矢印）。外なら種類 6（縁の丸）で、はみ出た向きを 127 / −128 に寄せる
/// - |r| が 320 以上なら出さない（TrackedObjects からも外す）
/// - 値は 2r。ただし 2f が 126 を超えれば 127、−126 を下回れば −128
/// - 見る人自身は白、ほかの人は色付き（BDS の色の決め方は分かっていない。番号から決める）
fn player_decos(m: &MapData, viewer: u64, sessions: &HashMap<ConnId, Session>) -> Vec<Deco> {
    const OTHERS: [u32; 6] = OTHER_COLOURS;
    let s = (1i32 << m.scale) as f32;
    let mut ps: Vec<&Session> = sessions.values().filter(|p| p.state == State::InGame && p.dim == m.dim && !p.dead).collect();
    ps.sort_by_key(|p| (p.runtime_id != viewer, p.runtime_id));
    // ブロックの位置の印（宝の地図の × など）が先、人の印があと（BDS 1.26.70.3 の探検家の地図を持ったときの並び。12/14 撮った）
    let mut out = m.mark_decos();
    for p in ps {
        let fx = (p.position[0] - m.cx as f32) / s;
        let fz = (p.position[2] - m.cz as f32) / s;
        let (rx, rz) = (fx.round(), fz.round());
        let far = rx.abs() >= 320.0 || rz.abs() >= 320.0;
        if far && !m.unlimited {
            continue;
        }
        let inside = (-64.0..=63.0).contains(&rx) && (-64.0..=63.0).contains(&rz);
        let v = |f: f32, r: f32| -> i8 {
            if 2.0 * f > 126.0 {
                127
            } else if 2.0 * f < -126.0 {
                -128
            } else {
                (2.0 * r) as i8
            }
        };
        let color = if p.runtime_id == viewer { 0xffff_ffff } else { OTHERS[(p.runtime_id % OTHERS.len() as u64) as usize] };
        let rot = if inside { ((p.yaw.rem_euclid(360.0) * 16.0 / 360.0 + 0.5) as i32 & 15) as u8 } else { 0 };
        // 地図の外: 近ければ縁の丸（6）、遠い（探検家の地図だけ）は小さい丸（統合版 13 = player_off_limits。minecraft.wiki の Map の印の表）
        let kind = if inside { 0 } else if far { KIND_OFF_LIMITS } else { 6 };
        out.push(Deco { uid: p.runtime_id as i64, kind, x: v(fx, rx), y: v(fz, rz), color, rot, pos: None });
    }
    out
}

/// 地図の番号（tag の map_uuid）
pub fn uuid_of(s: &Stack) -> Option<i64> {
    s.nbt.as_ref()?.int("map_uuid")
}

fn is_filled(t: &Tables, s: &Stack) -> bool {
    t.name(s.id) == "minecraft:filled_map"
}

/// 前の KDS が描いた地図に付けていた、BDS に無い tag を外した物（外す物が無ければ None）
fn bds_tag(s: &Stack) -> Option<Stack> {
    let tag = s.nbt.as_ref()?;
    let zero = |k: &str| tag.get(k).is_some() && tag.int(k).unwrap_or(0) == 0;
    if tag.get("map_is_init").is_none() && !zero("map_scale") && !zero("map_display_players") {
        return None;
    }
    let mut n = s.clone();
    let t = n.nbt.as_mut().unwrap();
    let drop: Vec<String> = t.0.iter().map(|(k, _)| k.clone()).filter(|k| k == "map_is_init" || ((k == "map_scale" || k == "map_display_players") && tag.int(k).unwrap_or(0) == 0)).collect();
    t.0.retain(|(k, _)| !drop.contains(k));
    Some(n)
}

/// 描いた地図のアイテム
fn filled_item(t: &Tables, id: i64, scale: u8, players: bool) -> Option<Stack> {
    let info = t.by_name("minecraft:filled_map")?;
    // BDS 1.26.70.3 が白紙の地図から作る地図の tag は map_name_index と map_uuid だけ（12/13 gt-join mapcl で撮った）。
    // 縮尺・位置の印は 0 でないときだけ足す（無ければ 0 として読む）。map_is_init は付けない
    let mut tag = Compound::new().with("map_name_index", Value::Int(id as i32)).with("map_uuid", Value::Long(id));
    if scale > 0 {
        tag.insert("map_scale", Value::Int(scale as i32));
    }
    if players {
        tag.insert("map_display_players", Value::Byte(1));
    }
    Some(Stack { id: info.id, meta: if players { 2 } else { 0 }, count: 1, block_rid: 0, nbt: Some(tag), stack_id: 0 })
}

/// 地図の行き先の名前（統合版）→ (探す構造物の名前, 探す半径（チャンク）, アイテムの値 meta, 印の種類)。
/// meta・印の種類は BDS 1.26.70.3 で /loot の exploration_map を全部の行き先で出して撮った（12/14）。
/// meta がクライアントの名前（item.map.exploration.<行き先>.name）を決める
pub fn explorer_dest(dest: &str) -> (&str, i32, u32, u8) {
    let dest = dest.trim_start_matches("minecraft:");
    match dest {
        "buriedtreasure" | "buried_treasure" | "on_treasure_maps" => ("minecraft:buried_treasure", 50, 5u32, KIND_TREASURE_X),
        "monument" | "on_ocean_explorer_maps" => ("minecraft:monument", 100, 3, 15),
        "mansion" | "on_woodland_explorer_maps" => ("minecraft:mansion", 100, 4, 14),
        "village_snowy" => ("minecraft:village_snowy", 100, 7, 20),
        "village_taiga" => ("minecraft:village_taiga", 100, 8, 21),
        "village_plains" => ("minecraft:village_plains", 100, 9, 18),
        "village_savanna" => ("minecraft:village_savanna", 100, 10, 19),
        "village_desert" => ("minecraft:village_desert", 100, 11, 17),
        "jungle_temple" => ("minecraft:jungle_pyramid", 50, 12, 22),
        "swamp_hut" => ("minecraft:swamp_hut", 100, 13, 23),
        "trial_chambers" => ("minecraft:trial_chambers", 50, 14, 24),
        // 統合版だけの野営地。地形生成の表では野営地はバイオームごとの構造物（abandoned_camp_<Java のバイオーム名>）なので、
        // 行き先の統合版のバイオーム名をその名前に読み替えて探す（前は無い名前 minecraft:abandoned_camp を探していて、
        // 印の無い今いる所の地図になっていた。12/17 #1557 廃キャンプの地図に目的地が無い）
        "abandoned_camp_bamboo_jungle" => ("minecraft:abandoned_camp_bamboo_jungle", 100, 15, 25),
        "abandoned_camp_birch_forest" => ("minecraft:abandoned_camp_birch_forest", 100, 16, 25),
        "abandoned_camp_cherry_grove" => ("minecraft:abandoned_camp_cherry_grove", 100, 17, 25),
        "abandoned_camp_dappled_forest" => ("minecraft:abandoned_camp_dappled_forest", 100, 18, 25),
        "abandoned_camp_extreme_hills_plus_trees" => ("minecraft:abandoned_camp_windswept_forest", 100, 19, 25),
        "abandoned_camp_flower_forest" => ("minecraft:abandoned_camp_flower_forest", 100, 20, 25),
        "abandoned_camp_pale_garden" => ("minecraft:abandoned_camp_pale_garden", 100, 21, 25),
        "abandoned_camp_swampland" => ("minecraft:abandoned_camp_swamp", 100, 22, 25),
        "buried_ancient_city" => ("minecraft:ancient_city", 100, 23, 26),
        "buried_mineshaft" => ("minecraft:mineshaft", 100, 24, 27),
        "desert_pyramid" => ("minecraft:desert_pyramid", 50, 25, 28),
        "warm_ocean_ruins" => ("minecraft:ocean_ruin_warm", 50, 26, 29),
        d => (d, 100, 0, 25),
    }
}

/// 探検家の地図・宝の地図（trade.rs の exploration_map・箱の中身の exploration_map）。
/// 行き先の構造物を地形生成で探して（埋もれた宝は 50 チャンク・ほかは 100 チャンクの輪まで）、そこを中心にした地図にする。
/// 見つからない・地形生成が無いときは、pos のまわりの地図。行き先の印（赤い ×）はまだ付けない。
pub fn explorer_map(shared: &Shared, dim: i32, pos: [f32; 3], dest: &str) -> Option<Stack> {
    let (x, z) = (pos[0].floor() as i32, pos[2].floor() as i32);
    let (structure, radius, meta, deco) = explorer_dest(dest);
    // 縮尺はどれも 2
    let scale = 2u8;
    let structure = if structure.contains(':') { structure.to_string() } else { format!("minecraft:{structure}") };
    // skip_existing_chunks（Java の既定）: 別の地図がもう指している始まりは飛ばす。見つけた始まりは指したことを残す
    let mut g = STORE.lock().unwrap();
    g.init(shared);
    let used = g.refs_for(&structure);
    drop(g);
    // 行き先を探すのは重い（1 回 0.6〜2.6 秒。12/11 資源ワールドの予行で、箱を読んだ tick が止まった）。
    // 先に今いる所を中心にした地図を渡し、探すのは別のスレッドで。見つかったら中心を移して印を付ける
    // （見つからなければそのまま = 前と同じ）。試験（cfg(test)）と KARO_MAP_LOCATE_SYNC=1 ではその場で探す
    let id = {
        let mut g = STORE.lock().unwrap();
        let id = g.create(dim, scale, x, z);
        if let Some(m) = g.maps.get_mut(&id) {
            m.unlimited = true;
        }
        id
    };
    OUTLINED.lock().unwrap().insert(id);
    let finish = move || {
        let t = std::time::Instant::now();
        let keys = map_keys(&structure);
        let found = crate::worldgen::server::locate_map(dim, &keys, x, z, radius, &|cx, cz| used.contains(&(dim, cx, cz)));
        let Some((p, (cx, cz))) = found else {
            eprintln!("地図: map_{id} の行き先（{structure}）は見つからなかった（{} ms）。今いる所の地図のまま", t.elapsed().as_millis());
            return;
        };
        eprintln!("地図: map_{id} の行き先 {structure} [{}, {}]（{} ms）", p[0], p[2], t.elapsed().as_millis());
        // 陸と水の下書き（重いので、ロックの外で）
        let fresh = MapData::new(id, dim, scale, p[0], p[2]);
        let drawn = outline_for(dim, scale, fresh.cx, fresh.cz);
        let mut g = STORE.lock().unwrap();
        g.add_ref(&structure, dim, cx, cz);
        if let Some(m) = g.maps.get_mut(&id) {
            m.cx = fresh.cx;
            m.cz = fresh.cz;
            m.colors = drawn.unwrap_or(fresh.colors);
            m.unlimited = true;
            m.tile_at = [0; 64];
            m.rev += 1;
            m.dirty = true;
            // 行き先の印（BDS は行き先ごとに種類が違う。meta と同じく撮った）。TrackedObjects の Block の位置も同じ所
            m.add_mark(p, deco, 8);
        }
        // 中心が移ったので、もう見ている人へ全体を送り直す
        g.resend = true;
        g.save_one(id);
    };
    if cfg!(test) || std::env::var_os("KARO_MAP_LOCATE_SYNC").is_some() {
        finish();
    } else {
        let _ = std::thread::Builder::new().name("map-locate".into()).spawn(finish);
    }
    // BDS の探検家の地図の tag は map_display_players と map_uuid だけ（map_name_index も名前も付かない。名前は meta からクライアントが決める）
    let info = shared.tables.by_name("minecraft:filled_map")?;
    let tag = Compound::new().with("map_display_players", Value::Byte(1)).with("map_uuid", Value::Long(id));
    Some(Stack { id: info.id, meta, count: 1, block_rid: 0, nbt: Some(tag), stack_id: 0 })
}

/// 地図の行き先の名前 → 探す構造物の名前（地形生成の表の名前）。白樺の森の野営地は、白樺の森の 2 種類（ふつう・巨木）のどちらでもよい
pub fn map_keys(structure: &str) -> Vec<&str> {
    match structure {
        "minecraft:abandoned_camp_birch_forest" => vec![structure, "minecraft:abandoned_camp_old_growth_birch_forest"],
        _ => vec![structure],
    }
}

/// 白紙の地図を使った（何もない所・ブロックへ）。描いた地図に替える。使ったら true。
pub fn use_empty(s: &mut Session, shared: &Shared) -> bool {
    if s.dead || s.game_mode == 6 {
        return false;
    }
    let Some(held) = s.inv.held().cloned() else { return false };
    if shared.tables.name(held.id) != "minecraft:empty_map" {
        return false;
    }
    let mut g = STORE.lock().unwrap();
    g.init(shared);
    if g.last_use.get(&s.runtime_id) == Some(&s.tick) {
        return true;
    }
    g.last_use.insert(s.runtime_id, s.tick);
    let players = held.meta == 2;
    let id = g.create(s.dim, 0, s.position[0].floor() as i32, s.position[2].floor() as i32);
    drop(g);
    let Some(item) = filled_item(&shared.tables, id, 0, players) else { return false };
    let slot = s.inv.held_slot as usize;
    if s.game_mode != 1 && held.count == 1 {
        s.inv.set(super::inventory::Inv::Main, slot, Some(item));
        s.resend_slot(slot);
    } else {
        if s.game_mode != 1 {
            let mut h = held;
            h.count -= 1;
            s.inv.set(super::inventory::Inv::Main, slot, Some(h));
            s.resend_slot(slot);
        }
        let (rest, touched) = s.inv.add(item, &shared.tables);
        for i in touched {
            s.resend_slot(i);
        }
        if let Some(r) = rest {
            s.events.push(Event::Drop(vec![r]));
        }
    }
    s.events.push(Event::Equipment);
    eprintln!("地図: {} が地図 {id} を作った（中心 {:?}）", s.identity.display_name, STORE.lock().unwrap().maps.get(&id).map(|m| (m.cx, m.cz)));
    true
}

/// MapInfoRequest: 地図の全体を返す（知らない番号なら何も返さない）
pub fn on_request(s: &Session, shared: &Shared, id: i64) -> Option<Vec<Vec<u8>>> {
    let mut g = STORE.lock().unwrap();
    g.init(shared);
    g.subs.entry(id).or_default().insert(s.runtime_id);
    let m = g.get(id)?;
    Some(full_packets(m))
}

/// 地図製作台で付けた印（広げる・固定）を、新しい地図に替える。替えたら新しい物。
fn fixup(st: &mut Store, s: &Stack) -> Option<Stack> {
    let tag = s.nbt.as_ref()?;
    let id = tag.int("map_uuid")?;
    let scaling = tag.int("map_is_scaling").unwrap_or(0) != 0;
    let want_lock = tag.int("map_is_locked").unwrap_or(0) != 0;
    let (dim, scale, cx, cz, locked) = {
        let m = st.get(id)?;
        (m.dim, m.scale, m.cx, m.cz, m.locked)
    };
    if scaling {
        // 広げる: 縮尺 +1 の新しい地図（中心は升目に合わせ直す）。元の絵を縮めて写す
        let new_scale = (tag.int("map_scale").unwrap_or(scale as i64 + 1) as u8).clamp(scale + 1, 4);
        let nid = st.create(dim, new_scale, cx, cz);
        let old: Vec<u32> = st.maps[&id].colors.clone();
        let n = st.maps.get_mut(&nid).unwrap();
        n.parent = id;
        let (so, sn) = (1i32 << scale, 1i32 << new_scale);
        for pz in 0..128 {
            for px in 0..128 {
                let c = old[(pz * 128 + px) as usize];
                if c == 0 {
                    continue;
                }
                let xw = cx - 64 * so + px * so;
                let zw = cz - 64 * so + pz * so;
                let (nx, nz) = ((xw - (n.cx - 64 * sn)).div_euclid(sn), (zw - (n.cz - 64 * sn)).div_euclid(sn));
                if (0..128).contains(&nx) && (0..128).contains(&nz) {
                    n.colors[(nz * 128 + nx) as usize] = c;
                }
            }
        }
        let mut out = s.clone();
        let t = out.nbt.as_mut().unwrap();
        t.insert("map_uuid", Value::Long(nid));
        t.insert("map_name_index", Value::Int(nid as i32));
        t.insert("map_scale", Value::Int(new_scale as i32));
        t.insert("map_is_scaling", Value::Byte(0));
        eprintln!("地図: {id} を広げて {nid}（縮尺 {new_scale}）");
        return Some(out);
    }
    if want_lock && !locked {
        // 固定: 同じ絵の固定された写し
        let nid = st.create(dim, scale, cx, cz);
        let old = st.maps[&id].colors.clone();
        let n = st.maps.get_mut(&nid).unwrap();
        n.cx = cx;
        n.cz = cz;
        n.colors = old;
        n.locked = true;
        n.parent = id;
        let mut out = s.clone();
        let t = out.nbt.as_mut().unwrap();
        t.insert("map_uuid", Value::Long(nid));
        t.insert("map_name_index", Value::Int(nid as i32));
        eprintln!("地図: {id} を固定した写し {nid}");
        return Some(out);
    }
    None
}

/// 毎 tick: 持っている人の近くを描いて、変わった区画と印を送る。1 分ごとに保存する。
pub fn tick(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, tick: u64) {
    let mut g = STORE.lock().unwrap();
    let st = &mut *g;
    st.init(shared);
    // 持っている人（手・左手）: (接続, 地図, 位置, 次元, 見える距離, 印を出すか)
    let mut holders: Vec<(ConnId, i64, [f32; 3], i32, i32, bool)> = vec![];
    for (&cid, s) in sessions.iter_mut() {
        if s.state != State::InGame || s.dead {
            continue;
        }
        let slot = s.inv.held_slot as usize;
        // 番号の無い描いた地図（/give filled_map・スクリプトの ItemStack など）: BDS と同じく、その場所の新しい地図にする。
        // 手はいつも、ほかの枠は 20 tick ごとに見る
        for i in 0..s.inv.slots(super::inventory::Inv::Main).len() {
            if i != slot && (tick + s.runtime_id) % 20 != 0 {
                continue;
            }
            // 前の KDS が付けていた BDS に無い tag（map_is_init・0 の map_scale / map_display_players）を外す
            if let Some(n) = s.inv.get(super::inventory::Inv::Main, i).filter(|h| is_filled(&shared.tables, h)).and_then(bds_tag) {
                s.inv.set(super::inventory::Inv::Main, i, Some(n));
                s.resend_slot(i);
                if i == slot {
                    s.events.push(Event::Equipment);
                }
            }
            let Some(h) = s.inv.get(super::inventory::Inv::Main, i).filter(|h| is_filled(&shared.tables, h) && uuid_of(h).is_none()).cloned() else { continue };
            let tag = h.nbt.clone().unwrap_or_default();
            let scale = tag.int("map_scale").unwrap_or(0).clamp(0, 4) as u8;
            let players = h.meta == 2 || tag.int("map_display_players").unwrap_or(0) != 0;
            let id = st.create(s.dim, scale, s.position[0].floor() as i32, s.position[2].floor() as i32);
            let Some(mut item) = filled_item(&shared.tables, id, scale, players) else { continue };
            item.count = h.count;
            // 名前・説明などほかの tag は残す
            if let (Some(old), Some(new)) = (h.nbt.as_ref(), item.nbt.as_mut()) {
                for (k, v) in old.0.iter() {
                    if new.get(k).is_none() {
                        new.insert(k, v.clone());
                    }
                }
            }
            s.inv.set(super::inventory::Inv::Main, i, Some(item));
            s.resend_slot(i);
            if i == slot {
                s.events.push(Event::Equipment);
            }
            eprintln!("地図: {} の番号の無い地図（枠 {i}）を地図 {id} にした", s.identity.display_name);
        }
        if let Some(h) = s.inv.held().filter(|h| is_filled(&shared.tables, h)).cloned() {
            if let Some(n) = fixup(st, &h) {
                s.inv.set(super::inventory::Inv::Main, slot, Some(n));
                s.resend_slot(slot);
                s.events.push(Event::Equipment);
            }
        }
        let range = (s.chunk_radius * 16).clamp(16, 128);
        for it in [s.inv.held(), s.inv.get(super::inventory::Inv::Offhand, 0)].into_iter().flatten() {
            if is_filled(&shared.tables, it) {
                if let Some(id) = uuid_of(it) {
                    let players = it.nbt.as_ref().and_then(|t| t.int("map_display_players")).unwrap_or(0) != 0;
                    holders.push((cid, id, s.position, s.dim, range, players));
                }
            }
        }
    }
    // ワールドの地図を写し終えた: 頼んでいた人へ全体を送る（額縁の地図など、手に持っていない地図も）
    if st.resend {
        st.resend = false;
        // 読み込み画面の間（Spawning）に頼んだ人にも送る（入り直した人の持ち物・額縁の地図）
        let conns: HashMap<u64, ConnId> = sessions.iter().filter(|(_, s)| matches!(s.state, State::InGame | State::Spawning)).map(|(&c, s)| (s.runtime_id, c)).collect();
        let want: Vec<(i64, Vec<u64>)> = st.subs.iter().map(|(&id, v)| (id, v.iter().copied().collect())).collect();
        for (id, rids) in want {
            let Some(m) = st.get(id) else { continue };
            let ps = full_packets(m);
            for r in rids {
                if let Some(&c) = conns.get(&r) {
                    for p in &ps {
                        out.push(c, p.clone());
                    }
                }
            }
        }
    }
    if holders.is_empty() && tick % 1200 != 0 {
        return;
    }
    // 前の KDS が作った探検家の地図（行き先の印があり、真っ白のまま）: 陸と水の下書きを付ける（重いので別のスレッドで。1 枚 1 回）
    for h in &holders {
        let id = h.1;
        let Some(m) = st.get(id) else { continue };
        if m.marks.is_empty() || m.locked || m.colors.iter().any(|&c| c != 0) || !OUTLINED.lock().unwrap().insert(id) {
            continue;
        }
        let (dim, scale, cx, cz) = (m.dim, m.scale, m.cx, m.cz);
        let _ = std::thread::Builder::new().name("map-outline".into()).spawn(move || {
            let Some(c) = outline_for(dim, scale, cx, cz) else { return };
            let mut g = STORE.lock().unwrap();
            if let Some(m) = g.maps.get_mut(&id) {
                // 描けた所（色のある画素）は残す
                for (d, v) in m.colors.iter_mut().zip(c) {
                    if *d == 0 {
                        *d = v;
                    }
                }
                m.unlimited = true;
                m.rev += 1;
                m.dirty = true;
            }
            g.resend = true;
            g.save_one(id);
            eprintln!("地図: 探検家の地図 map_{id} に陸と水の下書きを付けた");
        });
    }
    // 描く（1 人 1 区画・全体で TILES_PER_TICK まで。人の順は tick ごとに回す）
    let mut changed: Vec<(i64, usize)> = vec![];
    let mut budget = TILES_PER_TICK;
    let n = holders.len();
    for k in 0..n {
        if budget == 0 {
            break;
        }
        let (_, id, pos, dim, range, _) = holders[(k + tick as usize) % n];
        let Some(m) = st.get(id) else { continue };
        if m.locked || m.dim != dim {
            continue;
        }
        let s = 1i32 << m.scale;
        let (ox, oz) = (m.cx - 64 * s, m.cz - 64 * s);
        let half = 8.0 * s as f32;
        let mut best: Option<(u64, f32, usize)> = None;
        for t in 0..64 {
            let at = m.tile_at[t];
            if at != 0 && at + TILE_REFRESH > tick {
                continue;
            }
            let (tcx, tcz) = (ox as f32 + ((t % 8) as f32 * 16.0 + 8.0) * s as f32, oz as f32 + ((t / 8) as f32 * 16.0 + 8.0) * s as f32);
            let (dx, dz) = ((tcx - pos[0]).abs(), (tcz - pos[2]).abs());
            if dx > range as f32 + half || dz > range as f32 + half {
                continue;
            }
            let d = dx * dx + dz * dz;
            let key = (at, d, t);
            if best.is_none_or(|b| (key.0, key.1) < (b.0, b.1)) {
                best = Some(key);
            }
        }
        let Some((_, _, t)) = best else { continue };
        st.maps.get_mut(&id).unwrap().tile_at[t] = tick.max(1);
        budget -= 1;
        if render_tile(st, shared, id, t) {
            changed.push((id, t));
        }
    }
    // 送る先（runtime id → 接続）
    let to_conn = || -> HashMap<u64, ConnId> { sessions.iter().filter(|(_, s)| s.state == State::InGame).map(|(&c, s)| (s.runtime_id, c)).collect() };
    if !changed.is_empty() {
        let conns = to_conn();
        for (id, t) in changed {
            let Some(m) = st.maps.get(&id) else { continue };
            let rect = Some(((t % 8) as i32 * 16, (t / 8) as i32 * 16, 16, 16));
            let p = data_packet(m, false, rect, None);
            let mut sent: HashSet<ConnId> = HashSet::new();
            // 持っている人へ（BDS は画素の区画にも、その人に見える印を付けて送る）
            for h in holders.iter().filter(|h| h.1 == id) {
                if sent.insert(h.0) {
                    let pk = match (h.5, sessions.get(&h.0)) {
                        (true, Some(v)) => data_packet(m, false, rect, Some(&player_decos(m, v.runtime_id, sessions))),
                        _ => p.clone(),
                    };
                    out.push(h.0, pk);
                }
            }
            for rid in st.subs.get(&id).into_iter().flatten() {
                if let Some(&c) = conns.get(rid) {
                    if sent.insert(c) {
                        out.push(c, p.clone());
                    }
                }
            }
        }
    }
    // 位置の印（BDS と同じく 5 tick ごと。印を出す地図を持っている人へ、その人から見た印）
    if tick % 5 == 0 {
        let mut sent: HashSet<(ConnId, i64)> = HashSet::new();
        for h in holders.iter().filter(|h| h.5) {
            if !sent.insert((h.0, h.1)) {
                continue;
            }
            let (Some(m), Some(v)) = (st.get(h.1), sessions.get(&h.0)) else { continue };
            out.push(h.0, data_packet(m, false, None, Some(&player_decos(m, v.runtime_id, sessions))));
        }
    }
    // 1 分ごとに、見た人の一覧から抜けた人を外す（保存は main.rs の save_world が 30 秒ごとに save を呼ぶ）
    if tick % 1200 == 0 {
        let online: HashSet<u64> = sessions.values().map(|s| s.runtime_id).collect();
        for v in st.subs.values_mut() {
            v.retain(|r| online.contains(r));
        }
        st.subs.retain(|_, v| !v.is_empty());
        st.last_use.retain(|r, _| online.contains(r));
    }
}

/// 今すぐ保存する（止める・/save のとき）
pub fn save(shared: &Shared) {
    if shared.ws.save_hold.load(std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    save_forced(shared);
}

/// /save hold の写しを作るとき（hold を見ない）
pub fn save_forced(shared: &Shared) {
    // 書く係に渡した物を先に書き終える（/save hold の写し・止めるときに残さない）
    wait_writer();
    let mut g = STORE.lock().unwrap();
    g.init(shared);
    let n = g.save();
    if n > 0 {
        eprintln!("地図: {n} 枚を保存");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centre_like_vanilla() {
        // 縮尺 0: -64〜63 が 1 枚目（中心 0）、64〜191 が次（中心 128）
        assert_eq!(MapData::new(1, 0, 0, 0, 0).cx, 0);
        assert_eq!(MapData::new(1, 0, 0, 63, 0).cx, 0);
        assert_eq!(MapData::new(1, 0, 0, 64, 0).cx, 128);
        assert_eq!(MapData::new(1, 0, 0, -65, 0).cx, -128);
        // 縮尺 1: 幅 256、中心 64
        assert_eq!(MapData::new(1, 0, 1, 10, 0).cx, 64);
    }

    #[test]
    fn colours_by_name() {
        assert_eq!(colour_by_name("grass_block"), 1);
        assert_eq!(colour_by_name("water"), WATER);
        assert_eq!(colour_by_name("white_wool"), 8);
        assert_eq!(colour_by_name("red_wool"), 28);
        assert_eq!(colour_by_name("black_terracotta"), 51);
        assert_eq!(colour_by_name("light_blue_concrete"), 17);
        assert_eq!(colour_by_name("red_sand"), 15);
        assert_eq!(colour_by_name("oak_planks"), 13);
        assert_eq!(colour_by_name("spruce_log"), 34);
        assert_eq!(colour_by_name("oak_leaves"), 7);
        assert_eq!(colour_by_name("torch"), 0);
        assert_eq!(colour_by_name("gold_block"), 30);
        assert_eq!(colour_by_name("deepslate_iron_ore"), 59);
        assert_eq!(colour_by_name("stone_bricks"), 11);
        assert_eq!(colour_by_name("pink_tulip"), 7);
    }

    #[test]
    fn outline_like_java() {
        // 左半分が水・右半分が陸: 水の真ん中はオレンジ（縞の列は奇数の列が空く）、境の陸は茶色、遠い陸は白紙
        let water: Vec<bool> = (0..128 * 128).map(|i| i % 128 < 64).collect();
        let c = outline(&water);
        let orange = |l| shade(15, l, &[]);
        let brown = |l| shade(26, l, &[]);
        // 縁（0 と 127）は描かない
        assert_eq!(c[0], 0);
        assert_eq!(c[127 * 128 + 5], 0);
        // 水の中: 偶数の列は縞（オレンジのどれか）、奇数の列は空き
        assert!([orange(0), orange(1), orange(2)].contains(&c[10 * 128 + 10]));
        assert_eq!(c[10 * 128 + 11], 0);
        // 境の水（陸に面する）: まわり 5 マスが水 → LOW
        assert_eq!(c[10 * 128 + 63], orange(0));
        // 境の陸: まわり 3 マスが水 → LOWEST の茶色
        assert_eq!(c[10 * 128 + 64], brown(3));
        // 陸の奥は白紙
        assert_eq!(c[10 * 128 + 100], 0);
        // BDS の宝の地図の色と同じ（オレンジ 216,127,51 の段・茶色 102,76,51 の段）
        assert_eq!(orange(1) & 0xffffff, 0x2c6dba);
        assert_eq!(brown(3) & 0xffffff, 0x1b2836);
    }

    #[test]
    fn far_player_on_explorer_map() {
        let mut m = MapData::new(7, 0, 2, 0, 0);
        assert!(!m.unlimited);
        let nbt = m.to_nbt_bds();
        assert_eq!(nbt.int("unlimitedTracking"), Some(0));
        m.unlimited = true;
        m.add_mark([10, 64, 10], KIND_TREASURE_X, 8);
        let back = MapData::from_nbt(&m.to_nbt_bds()).unwrap();
        assert!(back.unlimited);
        // 前の KDS の探検家の地図（unlimitedTracking 0 で保存・行き先の印あり）も遠くの人を出す
        let mut old = m.to_nbt_bds();
        old.insert("unlimitedTracking", Value::Byte(0));
        assert!(MapData::from_nbt(&old).unwrap().unlimited);
    }

    #[test]
    fn nbt_round_trip() {
        let mut m = MapData::new(7, 0, 2, 1000, -1000);
        m.colors[5] = 0xff11_2233;
        m.locked = true;
        let b = nbt::to_bytes(nbt::Enc::LittleEndian, &m.to_nbt());
        let c = nbt::read_compound(&mut crate::proto::io::Reader::new(&b), nbt::Enc::LittleEndian).unwrap();
        let n = MapData::from_nbt(&c).unwrap();
        assert_eq!((n.id, n.scale, n.cx, n.cz, n.locked, n.colors[5]), (7, 2, m.cx, m.cz, true, 0xff11_2233));
    }
}

/// スクリプトの BlockMapColorComponent（src/script/host/world1.rs）: 名前 → 地図の色（[r, g, b]。陰なし）。描かないものは None
pub(crate) fn map_rgb(name: &str) -> Option<[u8; 3]> {
    let i = colour_by_name(name.strip_prefix("minecraft:").unwrap_or(name));
    (i != 0 && (i as usize) < BASE.len()).then(|| BASE[i as usize])
}

/// 鯖移動で持ち物と一緒に運ぶ地図の札（script/host/inventory.rs の karo:carry）。中身（絵）は入れない
/// （アドオンの保存には 1 品 12 万字・全体 40 万字の上限がある）。行き先の karo が src の口（KARO_PEER_URL）から取る。
pub struct CarryRef {
    /// 出どころ（"<ワールド ID>:<番号>"。ほかの karo から来た地図は来たときの出どころのまま。Earth → ダンジョン → Earth で元の番号へ戻る）
    pub origin: String,
    /// 今いる鯖の番号と、その鯖の口（無ければ中身は取れず、形だけの白い地図になる）
    pub src_id: i64,
    pub src_url: Option<String>,
    pub dim: i32,
    pub scale: u8,
    pub cx: i32,
    pub cz: i32,
    pub locked: bool,
}

/// この karo のほかの karo への口（KARO_PEER_URL、例 http://127.0.0.1:19134）と合言葉（KARO_PEER_TOKEN）。両方あるときだけ使う
fn peer() -> Option<(String, String)> {
    let u = std::env::var("KARO_PEER_URL").ok().filter(|v| !v.trim().is_empty())?;
    let t = std::env::var("KARO_PEER_TOKEN").ok().filter(|v| !v.trim().is_empty())?;
    Some((u.trim().trim_end_matches('/').to_string(), t.trim().to_string()))
}

pub fn carry_out(shared: &Shared, id: i64) -> Option<CarryRef> {
    let mut g = STORE.lock().unwrap();
    g.init(shared);
    let wid = g.world_id();
    let m = g.get(id)?;
    Some(CarryRef {
        origin: m.origin.clone().unwrap_or_else(|| format!("{wid}:{id}")),
        src_id: id,
        src_url: peer().map(|p| p.0),
        dim: m.dim,
        scale: m.scale,
        cx: m.cx,
        cz: m.cz,
        locked: m.locked,
    })
}

/// 運ばれてきた地図の札をこの鯖の番号にする。
/// - 出どころがこの鯖: その番号（無くなっていれば、その番号で形だけ作り直す）
/// - 前にも来た出どころ: そのとき振った番号
/// - 初めて: 新しい番号（ほかの鯖の番号とはぶつけない）で、形（次元・縮尺・中心・固定）だけの白い地図を作る
/// 送り元の口があれば、別のスレッドで中身を取り、描いてある所を重ねる（後で埋まる。固定した地図は、白いときだけ埋める）
pub fn carry_in(shared: &Shared, r: &CarryRef) -> Option<i64> {
    let mut g = STORE.lock().unwrap();
    g.init(shared);
    let wid = g.world_id();
    let own = r.origin.strip_prefix(&format!("{wid}:")).and_then(|v| v.parse::<i64>().ok());
    let known = match own {
        Some(id) => Some(id),
        None => g.load_origins().get(&r.origin).copied(),
    };
    let id = match known.filter(|&id| g.get(id).is_some()) {
        Some(id) => id,
        None => {
            let id = match known {
                Some(id) => id,
                None => {
                    let id = g.next_id;
                    g.next_id += 1;
                    id
                }
            };
            let mut m = MapData::new(id, r.dim, r.scale.min(4), 0, 0);
            (m.cx, m.cz, m.locked) = (r.cx, r.cz, r.locked);
            m.origin = own.is_none().then(|| r.origin.clone());
            g.next_id = g.next_id.max(id + 1);
            g.missing.remove(&id);
            g.maps.insert(id, m);
            // 書く係へ（tick で fsync を待たない。番号を後で配り直さないことは next_id が持つ）
            g.queue_one(id);
            if own.is_none() {
                g.load_origins().insert(r.origin.clone(), id);
                g.queue_origins();
            }
            eprintln!("地図: ほかの鯖から来た地図 {} を地図 {id} にした", r.origin);
            id
        }
    };
    drop(g);
    // 中身を取る（送り元がこの鯖なら要らない）
    if let (Some(url), Some((me, token))) = (r.src_url.clone(), peer()) {
        if url != me {
            let src = r.src_id;
            std::thread::spawn(move || fetch_into(&url, &token, src, id));
        }
    }
    Some(id)
}

/// 前の形（k1: 絵ごと運んだ地図。12/13 14:31〜 本番の ba610d5 が Core に残したもの）を受ける。
/// 形（次元・縮尺・中心・固定）で carry_in と同じく番号を決め、運んできた絵を重ねる（固定した地図は白いときだけ）
pub fn carry_in_data(shared: &Shared, origin: &str, data: &Compound) -> Option<i64> {
    let incoming = MapData::from_nbt(data)?;
    let r = CarryRef { origin: origin.to_string(), src_id: incoming.id, src_url: None, dim: incoming.dim, scale: incoming.scale, cx: incoming.cx, cz: incoming.cz, locked: incoming.locked };
    let id = carry_in(shared, &r)?;
    let mut g = STORE.lock().unwrap();
    merge_into(&mut g, id, &incoming);
    Some(id)
}

/// 地図 id に incoming の描いてある所を重ねる（固定した地図は白いときだけ）。変われば保存して送り直す
fn merge_into(g: &mut Store, id: i64, incoming: &MapData) -> bool {
    let Some(m) = g.maps.get_mut(&id) else { return false };
    let blank = m.colors.iter().all(|&c| c == 0);
    if m.locked && !blank {
        return false;
    }
    let mut changed = false;
    // 行き先の印（探検家の地図の × など）も運ぶ。前は絵だけを重ねていて、ほかの鯖へ持っていくと印が消えていた
    if m.marks.is_empty() && !incoming.marks.is_empty() {
        m.marks = incoming.marks.clone();
        m.unlimited = true;
        changed = true;
    }
    for (a, b) in m.colors.iter_mut().zip(&incoming.colors) {
        if *b != 0 && *a != *b {
            *a = *b;
            changed = true;
        }
    }
    if changed {
        m.rev += 1;
        m.dirty = true;
        // 書く係へ（fetch_into のスレッドが STORE を持ったまま fsync を待たない）
        g.queue_one(id);
        g.resend = true;
    }
    changed
}

/// 送り元の karo の口から地図 src の中身を取り、この鯖の地図 id に重ねる
fn fetch_into(url: &str, token: &str, src: i64, id: i64) {
    let got = ureq::get(&format!("{url}/karo/map/{src}"))
        .header("X-Karo-Token", token)
        .header("User-Agent", "karo-server")
        .config()
        .timeout_global(Some(std::time::Duration::from_secs(10)))
        .build()
        .call()
        .map_err(|e| e.to_string())
        .and_then(|mut r| r.body_mut().with_config().limit(1 << 20).read_to_vec().map_err(|e| e.to_string()));
    let c = match got.as_ref().ok().and_then(|b| nbt::read_compound(&mut crate::proto::io::Reader::new(b), nbt::Enc::LittleEndian).ok()) {
        Some(c) => c,
        None => {
            eprintln!("地図: {url} の地図 {src} の中身を取れない（地図 {id} は白いまま）: {}", got.err().unwrap_or_else(|| "読めない".into()));
            return;
        }
    };
    let Some(incoming) = MapData::from_nbt(&c) else { return };
    let mut g = STORE.lock().unwrap();
    // もう頼んできた人へ送り直す（merge_into の resend）
    if merge_into(&mut g, id, &incoming) {
        eprintln!("地図: {url} の地図 {src} の中身を地図 {id} に入れた");
    }
}

/// ほかの karo の口（nethernet/http.rs の GET /karo/map/<番号>）。合言葉が合えば地図の中身（map_<id> の形の NBT）
pub fn peer_serve(id: i64, token: Option<&str>) -> Option<Vec<u8>> {
    let (_, t) = peer()?;
    if token != Some(t.as_str()) {
        return None;
    }
    let g = STORE.lock().unwrap();
    if let Some(m) = g.maps.get(&id) {
        return Some(nbt::to_bytes(nbt::Enc::LittleEndian, &m.to_nbt_bds()));
    }
    let root = g.root.clone().or_else(|| std::env::var("KARO_WORLD").ok().map(|w| PathBuf::from(w).join("maps")))?;
    drop(g);
    std::fs::read(root.join(format!("map_{id}.dat"))).ok()
}

// ==== F: 地図（jfx） ここから ====
// 地図を写せないようにする（マップアートを守る）。止めるのはサバイバルの道だけ: 作業台（描いた地図 + 白紙の地図）と製図台の写し。
// クリエイティブの複製・コマンド（/give・/clone・ストラクチャー）は止めない（運営の決め 12/8）。
// - server.properties の karo-map-copy=false（既定 true）: どの地図も写せない
// - 1 枚ごとの印（karo.maps.setCopyLocked）: 印のある地図は写せない。持ち主を付ければ持ち主だけ写せる
// - karo-map-copy-lock（既定 false）: 印を付けるときにその地図を固定する（固定しないと、元の場所を描き直して同じ絵を写せる）
// 写そうとしたときは karo.beforeEvents.mapCopy（取消できる）・写したら karo.afterEvents.mapCopy（script/kevents_maps.rs）

struct CopyCfg {
    copy: bool,
    lock: bool,
}

static COPY_CFG: std::sync::OnceLock<CopyCfg> = std::sync::OnceLock::new();

fn copy_cfg(shared: &Shared) -> &'static CopyCfg {
    COPY_CFG.get_or_init(|| {
        let p = &shared.config.props;
        let on = |k: &str, def: bool| p.get(k).map(|v| v.trim() == "true").unwrap_or(def);
        CopyCfg { copy: on("karo-map-copy", true), lock: on("karo-map-copy-lock", false) }
    })
}

/// 設定と地図の置き場を読んでおく（持ち物の要求は Shared を持たないので、要求の前に script/kevents_maps.rs の who が呼ぶ）
pub fn prime(shared: &Shared) {
    copy_cfg(shared);
    STORE.lock().unwrap().init(shared);
}

/// 写せない理由（"server": karo-map-copy=false・"mark": 印があって持ち主ではない）。写せるなら None。先に prime
pub fn copy_block_reason(id: i64, who: Option<&str>) -> Option<&'static str> {
    if COPY_CFG.get().is_some_and(|c| !c.copy) {
        return Some("server");
    }
    let mut g = STORE.lock().unwrap();
    match &g.get(id)?.nocopy {
        Some(Some(owner)) if who == Some(owner.as_str()) => None,
        Some(_) => Some("mark"),
        None => None,
    }
}

/// 印（写せない・持ち主）。地図が無ければ None
pub fn copy_lock_get(shared: &Shared, id: i64) -> Option<(bool, Option<String>)> {
    let mut g = STORE.lock().unwrap();
    g.init(shared);
    let m = g.get(id)?;
    Some((m.nocopy.is_some(), m.nocopy.clone().flatten()))
}

/// 印を付ける・外す。付けるとき karo-map-copy-lock なら地図を固定する。地図が無ければ false
pub fn copy_lock_set(shared: &Shared, id: i64, on: bool, owner: Option<String>) -> bool {
    let lock = copy_cfg(shared).lock;
    let mut g = STORE.lock().unwrap();
    g.init(shared);
    let Some(m) = g.get(id) else { return false };
    m.nocopy = on.then_some(owner);
    if on && lock {
        m.locked = true;
    }
    m.dirty = true;
    g.save_one(id);
    true
}

/// 物の地図の番号（描いた地図だけ）
pub fn item_map_id(t: &Tables, s: &Stack) -> Option<i64> {
    is_filled(t, s).then(|| uuid_of(s)).flatten()
}
// ==== F ここまで ====

#[cfg(test)]
mod bds_tag_tests {
    use super::*;

    /// 描いた地図の tag は BDS 1.26.70.3 と同じ（map_name_index・map_uuid だけ）。前の KDS の余分な tag は外す
    #[test]
    fn filled_map_tag_like_bds() {
        let t = Tables::load(&crate::data::vanilla_items());
        let it = filled_item(&t, 5, 0, false).expect("地図");
        let mut keys: Vec<&str> = it.nbt.as_ref().unwrap().0.iter().map(|(k, _)| k.as_str()).collect();
        keys.sort();
        assert_eq!(keys, ["map_name_index", "map_uuid"]);
        let big = filled_item(&t, 6, 2, true).expect("地図");
        assert_eq!(big.nbt.as_ref().unwrap().int("map_scale"), Some(2));
        assert_eq!(big.nbt.as_ref().unwrap().int("map_display_players"), Some(1));
        assert!(bds_tag(&it).is_none());
        // 前の KDS の形
        let mut old = it.clone();
        let tg = old.nbt.as_mut().unwrap();
        tg.insert("map_scale", Value::Int(0));
        tg.insert("map_display_players", Value::Byte(0));
        tg.insert("map_is_init", Value::Byte(1));
        tg.insert("display", Value::Compound(Compound::new().with("Name", Value::String("x".into()))));
        let n = bds_tag(&old).expect("外す");
        let mut keys: Vec<&str> = n.nbt.as_ref().unwrap().0.iter().map(|(k, _)| k.as_str()).collect();
        keys.sort();
        assert_eq!(keys, ["display", "map_name_index", "map_uuid"]);
        assert!(bds_tag(&big).is_none());
    }
}
