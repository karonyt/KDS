//! ゲームへ地形を渡す: KWF のチャンクを、クライアントへ送る LevelChunk の中身にする。

use super::bedrock::{self, ChunkPos};
use super::kwf::{self, Payload, Region};
use crate::data::Blocks;
use crate::proto::io::{Reader, Writer};
use crate::proto::nbt::{self, Enc};
use std::collections::HashMap;

/// 展開したチャンクの写しの上限（数）。1 つ数 KB〜数十 KB（Earth の地上で約 21KB）。
/// 12/12: 散らばった 200 人ではランダム tick の範囲だけで約 1 万チャンクあり、8192 では毎 tick 捨てては読み直していた
/// （本体の約 1 割がリージョンから展開し直すこと）。数は 32768 まで、大きさは MB の上限（KARO_CHUNK_CACHE_MB）で抑える。
/// Earth の地上で 200 人が散らばると 1 万 × 21KB ≈ 210MB 要る（128MB のままだと MB の上限で同じことが起きる）
const CACHE_CAP: usize = 32768;
/// 写しの上限（MB）の既定。KARO_CHUNK_CACHE_MB で変える。12/7: 数だけの上限では Earth の地上で 8192 × 21KB ≈ 170MB まで膨らむ
/// （試験サーバーは MemoryMax 1G）。ランダム tick は毎 tick 近くのチャンクを触るので、小さすぎると展開し直しが増えて重い
const CACHE_MB_DEFAULT: usize = 128;

fn cache_cap_bytes() -> usize {
    static V: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("KARO_CHUNK_CACHE_MB").ok().and_then(|v| v.parse().ok()).unwrap_or(CACHE_MB_DEFAULT) << 20)
}

/// チャンク 1 つが持つメモリの見積もり（中身の Vec と見出し）
fn chunk_bytes(c: &kwf::Chunk) -> usize {
    c.entries
        .iter()
        .map(|e| {
            48 + match &e.payload {
                Payload::Raw(v) => v.capacity(),
                Payload::Sub { layers, .. } => layers.iter().map(|l| 40 + l.1.capacity() * 4 + l.2.capacity() * 4).sum(),
            }
        })
        .sum::<usize>()
        + 64
}

/// 読んだチャンクの写し（数と MB の両方で上限）。値は（チャンク・最後に使った区切り・見積もりのバイト）
#[derive(Default)]
struct ChunkCache {
    map: FxMap<ChunkPos, (std::sync::Arc<kwf::Chunk>, u64, usize)>,
    bytes: usize,
}

impl ChunkCache {
    fn get(&self, p: &ChunkPos) -> Option<&(std::sync::Arc<kwf::Chunk>, u64, usize)> {
        self.map.get(p)
    }
    fn get_mut(&mut self, p: &ChunkPos) -> Option<&mut (std::sync::Arc<kwf::Chunk>, u64, usize)> {
        self.map.get_mut(p)
    }
    fn contains_key(&self, p: &ChunkPos) -> bool {
        self.map.contains_key(p)
    }
    fn len(&self) -> usize {
        self.map.len()
    }
    fn remove(&mut self, p: &ChunkPos) {
        if let Some(v) = self.map.remove(p) {
            self.bytes -= v.2;
        }
    }
    /// 入れる。上限を超えそうなら、最後に使ったのが古いものから捨てて 3/4 まで減らす（前は全部捨てていた）
    fn insert(&mut self, p: ChunkPos, c: std::sync::Arc<kwf::Chunk>, epoch: u64) {
        let b = chunk_bytes(&c);
        let cap = cache_cap_bytes();
        if self.map.len() >= CACHE_CAP || self.bytes + b > cap {
            let mut ages: Vec<u64> = self.map.values().map(|v| v.1).collect();
            // 残す数（数でも MB でも 3/4 に収まる数）
            let avg = (self.bytes / self.map.len().max(1)).max(1);
            let keep = (CACHE_CAP * 3 / 4).min(cap * 3 / 4 / avg);
            if keep < ages.len() {
                let cut = ages.len() - keep;
                let (_, &mut nth, _) = ages.select_nth_unstable(cut);
                // nth より古いものを捨てる（同じ区切りのものは残る）
                let mut freed = 0;
                self.map.retain(|_, v| {
                    let k = v.1 >= nth;
                    if !k {
                        freed += v.2;
                    }
                    k
                });
                self.bytes -= freed;
                // 全部が同じ区切り（1 tick に大量に読んだ）で減らなかったら全部捨てる
                if self.bytes + b > cap {
                    self.map.clear();
                    self.bytes = 0;
                }
            }
        }
        if let Some(old) = self.map.insert(p, (c, epoch, b)) {
            self.bytes -= old.2;
        }
        self.bytes += b;
    }
}
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub const OVERWORLD_MIN_SUB: i32 = -4;
pub const OVERWORLD_SUBS: usize = 24;

struct OpenRegion {
    region: Region,
    /// 状態表の番号 → ネットワークの block runtime id（ハッシュ）
    rids: std::sync::Arc<Vec<u32>>,
    /// 状態表の番号 → ランダム tick を受けるか（sample_random の want を前もって引いたもの。rids と同じく後ろへ足すだけ）
    random: std::sync::Arc<Vec<bool>>,
}

/// ランダム tick を引くチャンク 1 つ分（錠の中で集め、錠の外で調べる。sample_random_par）
#[derive(Clone)]
struct SampleJob {
    pos: ChunkPos,
    chunk: std::sync::Arc<kwf::Chunk>,
    rids: std::sync::Arc<Vec<u32>>,
    random: std::sync::Arc<Vec<bool>>,
    /// 前に調べた「受ける物があるサブチャンク」の印（変えていない写しのときだけ）
    known: Option<u64>,
    edited: bool,
}

impl SampleJob {
    /// サブチャンクごとに per_sub_x256 / 256 回（端数は確率で 1 回足す）引いて、受けるブロックを out へ。
    /// 調べたサブチャンクの印を返す（known があればそれを使う）
    fn sample(&self, per_sub_x256: u32, rnd: &mut dyn FnMut() -> u32, out: &mut Vec<([i32; 3], u32)>) -> u64 {
        let (cx, cz) = (self.pos.x, self.pos.z);
        let wants = |s: u32| self.random.get(s as usize).copied().unwrap_or(false);
        let mut mask = 0u64;
        for e in &self.chunk.entries {
            let (Some(sy), Payload::Sub { layers, .. }) = (e.sub, &e.payload) else { continue };
            if e.tag != bedrock::TAG_SUBCHUNK {
                continue;
            }
            let bit = 1u64 << ((sy as i32 + 32) & 63);
            if let Some(m) = self.known {
                if m & bit == 0 {
                    continue;
                }
            }
            let Some((h, words, pal)) = layers.first() else { continue };
            // 受ける物が palette に 1 つも無いサブチャンクは丸ごと飛ばす（乱数も引かない。前と同じ）
            if self.known.is_none() {
                if !pal.iter().any(|&s| wants(s)) {
                    continue;
                }
                mask |= bit;
            }
            // 回数は 1/256 単位（ticking/mod.rs RANDOM_TICK_X256。統合版は randomtickspeed 1 で約 2.5 回）。端数は乱数で 1 回足す。
            // 1 つの乱数（32 bit）から位置を 2 つ（12 bit ずつ）取る（回数が 2.5 倍になった分、乱数を引く回数を減らす）。
            // 初めの乱数の上の 8 bit は端数の判定に使う
            let mut v = rnd();
            let frac = per_sub_x256 & 255;
            let n = (per_sub_x256 >> 8) + u32::from(frac != 0 && (v >> 24) < frac);
            let mut left = 2;
            for _ in 0..n {
                if left == 0 {
                    v = rnd();
                    left = 2;
                }
                let q = v & 0xfff;
                v >>= 12;
                left -= 1;
                let (x, y, z) = ((q & 15) as i32, ((q >> 4) & 15) as i32, ((q >> 8) & 15) as i32);
                let idx = ((x as usize) << 8) | ((z as usize) << 4) | y as usize;
                let Some(&s) = pal.get(palette_index(h >> 1, words, idx)) else { continue };
                if wants(s) {
                    if let Some(&r) = self.rids.get(s as usize) {
                        out.push(([cx * 16 + x, sy as i32 * 16 + y, cz * 16 + z], r));
                    }
                }
            }
        }
        self.known.unwrap_or(mask)
    }
}

/// ランダム tick の写しの控え（sample_random_memo。12/13: 散らばった 200 人で、1 万チャンクの写し・リージョン・印を
/// 毎 tick 錠の中で引き直していた。本体の約 17%）。near と同じ並びで持つ（毎 tick ハッシュを引かない）。次元ごとに 1 つ
#[derive(Default)]
pub struct SampleMemo {
    keys: Vec<(i32, i32)>,
    slots: Vec<Slot>,
    era: u64,
    init: bool,
    /// keys が並んでいるか（書き換えた位置を二分探索で探す）
    sorted: bool,
}

#[derive(Default)]
enum Slot {
    #[default]
    Empty,
    /// 変えていないチャンクの写し（中身は変わらない。書き換えたら Edited.1 から捨てる）
    Job(SampleJob),
    /// 変えたチャンク（この tick だけ）
    Edited(SampleJob),
    /// 無かった（生成待ち）。区切りの番号
    Retry(u64),
}

impl SampleMemo {
    /// near に並びを合わせる（同じなら何もしない。両方並んでいれば突き合わせ、そうでなければ作り直す）
    fn sync(&mut self, near: &[(i32, i32)]) {
        if self.keys.as_slice() == near {
            return;
        }
        let sorted = |v: &[(i32, i32)]| v.windows(2).all(|w| w[0] < w[1]);
        let old_k = std::mem::take(&mut self.keys);
        let mut old_s = std::mem::take(&mut self.slots);
        let mut slots: Vec<Slot> = Vec::with_capacity(near.len());
        if sorted(&old_k) && sorted(near) {
            let mut i = 0;
            for k in near {
                while i < old_k.len() && old_k[i] < *k {
                    i += 1;
                }
                if i < old_k.len() && old_k[i] == *k {
                    slots.push(std::mem::take(&mut old_s[i]));
                    i += 1;
                } else {
                    slots.push(Slot::Empty);
                }
            }
        } else {
            let mut at: FxMap<(i32, i32), usize> = Default::default();
            for (i, k) in old_k.iter().enumerate() {
                at.insert(*k, i);
            }
            for k in near {
                slots.push(at.get(k).map(|&i| std::mem::take(&mut old_s[i])).unwrap_or_default());
            }
        }
        self.sorted = sorted(near);
        self.keys = near.to_vec();
        self.slots = slots;
    }

    fn forget(&mut self, k: (i32, i32)) {
        let i = if self.sorted { self.keys.binary_search(&k).ok() } else { self.keys.iter().position(|x| *x == k) };
        if let Some(i) = i {
            self.slots[i] = Slot::Empty;
        }
    }
}

/// 変えたチャンクの置き場（12/8）。中身は Arc で持つ: 保存は錠の中で Arc を写すだけ（前は全部を深く写していて、
/// 2000 チャンクで錠を 80〜255 ms 握り、本体の tick が止まっていた）。書き換えは Arc::make_mut（保存が写しを持っていれば別に写す）。
/// 保存し終えたときに「書いている間に変わっていないか」は、同じ Arc か（ptr_eq）で見る（前は中身を全部比べていた）。
/// 2 つ目は、書き換えた位置の控え（ランダム tick の写しの控え SampleMemo が、その位置だけ捨てるため。12/13）。
/// 溜まりすぎたら全部捨てて 3 つ目（番号）を進める（控えは番号が変わったら全部捨てる）
#[derive(Default)]
struct Edited(FxMap<ChunkPos, std::sync::Arc<kwf::Chunk>>, FxMap<ChunkPos, ()>, u64);

/// Edited.1 の上限
const DIRTY_CAP: usize = 1 << 16;

impl Edited {
    fn touch(&mut self, p: ChunkPos) {
        if self.1.len() >= DIRTY_CAP {
            self.1.clear();
            self.2 += 1;
        }
        self.1.insert(p, ());
    }
}

impl Edited {
    fn get(&self, p: &ChunkPos) -> Option<&kwf::Chunk> {
        self.0.get(p).map(|a| &**a)
    }
    fn get_arc(&self, p: &ChunkPos) -> Option<&std::sync::Arc<kwf::Chunk>> {
        self.0.get(p)
    }
    fn get_mut(&mut self, p: &ChunkPos) -> Option<&mut kwf::Chunk> {
        bump_chunk_gen(p.dim, p.x, p.z);
        self.touch(*p);
        self.0.get_mut(p).map(std::sync::Arc::make_mut)
    }
    fn insert(&mut self, p: ChunkPos, c: kwf::Chunk) {
        bump_chunk_gen(p.dim, p.x, p.z);
        self.touch(p);
        self.0.insert(p, std::sync::Arc::new(c));
    }
    fn contains_key(&self, p: &ChunkPos) -> bool {
        self.0.contains_key(p)
    }
    fn keys(&self) -> impl Iterator<Item = &ChunkPos> {
        self.0.keys()
    }
    fn values(&self) -> impl Iterator<Item = &kwf::Chunk> {
        self.0.values().map(|a| &**a)
    }
    fn len(&self) -> usize {
        self.0.len()
    }
    fn remove(&mut self, p: &ChunkPos) {
        bump_chunk_gen(p.dim, p.x, p.z);
        self.touch(*p);
        self.0.remove(p);
    }
}

/// チャンクの中身を変えるたびに進む番号（チャンクの位置を 65536 の箱に割ったもの。別のチャンクと同じ箱になると余分に進むだけで、
/// 進み忘れはない）。変えるのは Edited の get_mut・insert・remove だけ＝チャンクを変える道は全部ここを通る。
/// スクリプトが入れ物を読むときの写し（script/host/inventory.rs）が、tick をまたいで使ってよいかを見る（12/13 Earth: 毎 tick 読み直していた）
const CHUNK_GEN_SLOTS: usize = 1 << 16;
static CHUNK_GEN: [std::sync::atomic::AtomicU64; CHUNK_GEN_SLOTS] = [const { std::sync::atomic::AtomicU64::new(0) }; CHUNK_GEN_SLOTS];

#[inline]
fn chunk_gen_slot(dim: i32, cx: i32, cz: i32) -> usize {
    let h = (cx as u32 as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (cz as u32 as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F) ^ (dim as u32 as u64).wrapping_mul(0x1656_67B1_9E37_79F9);
    ((h ^ (h >> 29)) as usize) & (CHUNK_GEN_SLOTS - 1)
}

#[inline]
fn bump_chunk_gen(dim: i32, cx: i32, cz: i32) {
    CHUNK_GEN[chunk_gen_slot(dim, cx, cz)].fetch_add(1, std::sync::atomic::Ordering::Release);
}

/// そのチャンクの番号（chunk_gen が同じなら、その間にチャンクは変わっていない）
#[inline]
pub fn chunk_gen(dim: i32, cx: i32, cz: i32) -> u64 {
    CHUNK_GEN[chunk_gen_slot(dim, cx, cz)].load(std::sync::atomic::Ordering::Acquire)
}

impl std::ops::Index<&ChunkPos> for Edited {
    type Output = kwf::Chunk;
    fn index(&self, p: &ChunkPos) -> &kwf::Chunk {
        &self.0[p]
    }
}

#[derive(Default)]
struct Inner {
    regions: FxMap<(i32, i32, i32), Option<OpenRegion>>,
    /// 変えたチャンク（保存まで持つ）
    edited: Edited,
    /// ネットワークのハッシュ → ディスクの状態 NBT（表とワールドから集める）
    by_hash: HashMap<u32, Vec<u8>>,
    /// 読んだチャンクの写し（block_at を何度も呼ぶので、毎回ファイルから展開しない）。変えたチャンクは edited にある
    /// 写しと、最後に使った区切り（epoch）
    cache: ChunkCache,
    epoch: u64,
    /// 変わった位置の控え（モブの地形の覚え（src/game/mobs/physics.rs）が、そこだけ忘れるため）。番号・次元・位置・前と後のブロック
    recent: std::collections::VecDeque<(u64, i32, [i32; 3], u32, u32)>,
    seq: u64,
    /// 変わったブロック（ブロックの更新＝src/game/ticking が tick ごとに取り出して、まわりへ知らせる）。次元ごと
    changes: [Vec<Change>; crate::game::dim::SLOTS],
    /// ランダム tick を受けるブロックがあるサブチャンクの印（sample_random。ビット = サブチャンクの高さ + 32）。
    /// 写し（Arc）が同じ間だけ使う（Weak を持つので、同じ番地が別のチャンクに使い回されることはない）
    rmask: FxMap<ChunkPos, (std::sync::Weak<kwf::Chunk>, u64)>,
    /// ランダム tick で引こうとして、まだ無かった（地形生成の途中の）チャンクと、そのときの区切り（epoch）。
    /// MISSING_EPOCHS の間は読みに行かない（12/12: 散らばった 200 人では生成待ちのチャンクが数千あり、
    /// 毎 tick リージョンの目次を引き直していた。本体の約 1 割）
    missing: FxMap<ChunkPos, u64>,
}

/// 無かったチャンクを読み直すまでの区切りの数（ランダム tick は 1 tick に 1 つ進める）
const MISSING_EPOCHS: u64 = 20;

/// rmask の数の上限（超えたら全部捨てて作り直す）
const RMASK_CAP: usize = 65_536;

/// 変わったブロック 1 つ（位置・前のブロック・レイヤー）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change {
    pub pos: [i32; 3],
    pub old: u32,
    pub layer: u8,
}

/// 溜める変化の上限（取り出す側が止まっていても膨らまないように）。
const MAX_CHANGES: usize = 1 << 20;

/// 変わった位置の控えの上限（あふれたら、読む側は全部忘れる）
const MAX_RECENT: usize = 1 << 16;

type FxMap<K, V> = crate::game::redstone::kind::Map<K, V>;

fn note_recent(inner: &mut Inner, dim: i32, p: [i32; 3], old: u32, new: u32) {
    crate::script::block_dyp::note(dim, p, new);
    inner.seq += 1;
    let seq = inner.seq;
    inner.recent.push_back((seq, dim, p, old, new));
    if inner.recent.len() > MAX_RECENT {
        inner.recent.pop_front();
    }
}

/// KWF のワールドの「次元 1 つの見方」。中身（読んだリージョン・変えたチャンク・保存）は全部の次元で共通で、
/// in_dim で同じ中身の別の次元の見方を作る（ChunkPos の dim とリージョンの置き場 region/<dim> で分ける）。
pub struct KwfWorld {
    root: PathBuf,
    inner: Arc<Mutex<Inner>>,
    pub unknown_states: Arc<Mutex<HashMap<String, u64>>>,
    /// この見方の次元（0 地上・1 ネザー・2 エンド）
    pub dim: i32,
    /// ボーダーの柱の控え（border.rs。全部の次元で共通）
    border: Arc<super::border::Cache>,
}

/// ワールドの錠の待ち・持った時間を数える（KARO_LOCK_STATS=1 のときだけ。12/12 散らばった 200 人の調べ）。
/// 呼んだ所（ファイル:行）ごとに、回数・待った時間・持っていた時間（µs）を足す。lock_report で取り出して消す
pub mod lock_stats {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    pub fn on() -> bool {
        static V: OnceLock<bool> = OnceLock::new();
        *V.get_or_init(|| std::env::var_os("KARO_LOCK_STATS").is_some())
    }
    type Tab = HashMap<(&'static str, u32, bool), (u64, u64, u64)>;
    static T: Mutex<Option<Tab>> = Mutex::new(None);
    thread_local! {
        static MAIN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    /// 本体のスレッドだと印を付ける（main から 1 回）
    pub fn mark_main() {
        MAIN.with(|m| m.set(true));
    }
    pub fn add(loc: &'static std::panic::Location<'static>, wait_us: u64, hold_us: u64) {
        let main = MAIN.with(|m| m.get());
        let mut g = T.lock().unwrap_or_else(|e| e.into_inner());
        let e = g.get_or_insert_with(HashMap::new).entry((loc.file(), loc.line(), main)).or_default();
        e.0 += 1;
        e.1 += wait_us;
        e.2 += hold_us;
    }
    /// 待ちと持ちの多い順に（場所, 本体か, 回数, 待った µs, 持った µs）
    pub fn take() -> Vec<(String, bool, u64, u64, u64)> {
        let t = T.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_default();
        let mut v: Vec<_> = t.into_iter().map(|((f, l, m), (n, w, h))| (format!("{}:{l}", f.rsplit('/').next().unwrap_or(f)), m, n, w, h)).collect();
        v.sort_by_key(|x| std::cmp::Reverse(x.3.max(x.4)));
        v
    }
}

/// 錠の見張りつきの持ち手（KARO_LOCK_STATS が無ければふつうの MutexGuard と同じ）
struct Lk<'a> {
    g: std::sync::MutexGuard<'a, Inner>,
    t: Option<(std::time::Instant, u64, &'static std::panic::Location<'static>)>,
}

impl std::ops::Deref for Lk<'_> {
    type Target = Inner;
    fn deref(&self) -> &Inner {
        &self.g
    }
}
impl std::ops::DerefMut for Lk<'_> {
    fn deref_mut(&mut self) -> &mut Inner {
        &mut self.g
    }
}
impl Drop for Lk<'_> {
    fn drop(&mut self) {
        if let Some((t, w, loc)) = self.t {
            lock_stats::add(loc, w, t.elapsed().as_micros() as u64);
        }
    }
}

impl KwfWorld {
    #[track_caller]
    fn lk(&self) -> Lk<'_> {
        if !lock_stats::on() {
            return Lk { g: self.inner.lock().unwrap(), t: None };
        }
        let loc = std::panic::Location::caller();
        let t0 = std::time::Instant::now();
        let g = self.inner.lock().unwrap();
        let t1 = std::time::Instant::now();
        Lk { g, t: Some((t1, (t1 - t0).as_micros() as u64, loc)) }
    }
}

/// 次元の番号 → 次元ごとの配列の番号（src/game/dim.rs の idx）
pub fn dim_idx(dim: i32) -> usize {
    crate::game::dim::idx(dim)
}

pub struct NetChunk {
    pub payload: Vec<u8>,
    pub sub_count: u32,
}

/// ディスクの状態 NBT から、ネットワークのハッシュ（アドオンのブロックは None）。
fn hash_of_state_nbt(b: &[u8], blocks: &Blocks) -> Option<(u32, String)> {
    let c = nbt::read_compound(&mut Reader::new(b), Enc::LittleEndian).ok()?;
    let name = c.str("name").unwrap_or("").to_string();
    let mut states = c.compound("states").cloned().unwrap_or_default();
    let mut version = c.int("version").unwrap_or(0) as i32;
    // 1.13 より前のパレットは {name, val}（meta）。1.12 の表で状態にしてから読み替える
    if let (None, Some(nbt::Value::Short(m))) = (c.get("states"), c.get("val")) {
        if let Some(st) = super::upgrade::legacy_meta(&name, *m as u16) {
            states = st.clone();
            version = super::upgrade::legacy_version();
        }
    }
    if name.starts_with("minecraft:") {
        let h = crate::data::network_block_hash(&name, &states);
        // 表に無い古い名前・状態は今の版へ読み替える（src/world/upgrade.rs）。読み替えても無ければ、表より新しい版として元のまま
        if blocks.by_hash(h).is_none() && version <= super::upgrade::latest() {
            if let Some(b) = blocks.resolve_exact(&name, &states, version) {
                return Some((b.network_hash, b.name.clone()));
            }
            // 版が上がって状態が増えたブロック（26.70 のリピーターの locked・足場の bottom）: 足りない状態を既定で補う
            if let Some(k) = crate::data::added_state(&name).filter(|k| states.get(k).is_none()) {
                let mut s = states.clone();
                s.insert(k, nbt::Value::Byte(0));
                if let Some(b) = blocks.find(&name, &s) {
                    return Some((b.network_hash, b.name.clone()));
                }
            }
        }
        return Some((h, name));
    }
    blocks.resolve(&name, &states, version).map(|s| (s.network_hash, name))
}

impl KwfWorld {
    pub fn open(root: &Path, blocks: &Blocks) -> std::io::Result<Self> {
        if !root.join("kwf.json").exists() {
            return Err(std::io::Error::other(format!("{} は KWF でない", root.display())));
        }
        init_wet(blocks);
        // 前の保存の入れ替えの途中で落ちていたら終わらせる（kwf::commit_regions）
        if let Some(m) = kwf::recover(root)? {
            eprintln!("ワールド: {m}");
        }
        let mut inner = Inner::default();
        for s in &blocks.states {
            let c = nbt::Compound(vec![
                ("name".into(), nbt::Value::String(s.name.clone())),
                ("states".into(), nbt::Value::Compound(s.states.clone())),
                ("version".into(), nbt::Value::Int(s.version)),
            ]);
            inner.by_hash.insert(s.network_hash, nbt::to_bytes(Enc::LittleEndian, &c));
        }
        Ok(Self { root: root.into(), inner: Arc::new(Mutex::new(inner)), unknown_states: Arc::new(Mutex::new(HashMap::new())), dim: 0, border: Default::default() })
    }

    /// 同じ中身の、別の次元の見方。
    pub fn in_dim(&self, dim: i32) -> KwfWorld {
        KwfWorld { root: self.root.clone(), inner: self.inner.clone(), unknown_states: self.unknown_states.clone(), dim, border: self.border.clone() }
    }

    /// チャンクのボーダーの柱（border.rs。z ごとの x のビット）。無ければ None。控えは数秒で読み直す。まだ無いチャンクは作らない
    pub fn border_cols(&self, cx: i32, cz: i32, blocks: &Blocks, fallback: u32) -> Option<super::border::Cols> {
        let k = (self.dim, cx, cz);
        if let Some(v) = self.border.get(k) {
            return v;
        }
        let got = {
            let mut g = self.lk();
            self.peek(&mut g, ChunkPos { x: cx, z: cz, dim: self.dim }, blocks, fallback)
        };
        let v = got.ok().flatten().and_then(|(c, rids)| super::border::columns(&c, &rids, blocks));
        self.border.put(k, v);
        v
    }

    /// この次元の高さの中か。
    pub fn y_ok(&self, y: i32) -> bool {
        let (lo, hi) = super::terrain_gen::y_range(self.dim);
        (lo..hi).contains(&y)
    }

    fn map_states(&self, inner: &mut Inner, blocks: &Blocks, fallback: u32, list: &[Vec<u8>]) -> Vec<u32> {
        let mut unknown = self.unknown_states.lock().unwrap();
        list.iter()
            .map(|b| match hash_of_state_nbt(b, blocks) {
                Some((h, _)) => {
                    // ワールドに書かれた状態を正とする（表より新しい版のことがある）
                    inner.by_hash.insert(h, b.clone());
                    h
                }
                None => {
                    let name = nbt::read_compound(&mut Reader::new(b), Enc::LittleEndian)
                        .ok()
                        .and_then(|c| c.str("name").map(String::from))
                        .unwrap_or_default();
                    *unknown.entry(name).or_default() += 1;
                    fallback
                }
            })
            .collect()
    }

    fn region<'a>(&self, inner: &'a mut Inner, key: (i32, i32, i32), blocks: &Blocks, fallback: u32) -> std::io::Result<Option<&'a mut OpenRegion>> {
        if inner.regions.len() > 512 {
            // 変えたチャンクのあるリージョンは残す（状態表を足しているため）
            let keep: std::collections::HashSet<_> = inner.edited.keys().map(|p| (p.dim, p.region().0, p.region().1)).collect();
            inner.regions.retain(|k, _| keep.contains(k));
        }
        if !inner.regions.contains_key(&key) {
            let p = kwf::region_path(&self.root, key.0, key.1, key.2);
            let r = if p.exists() {
                let region = Region::open(&p)?;
                let list = region.states.list.clone();
                let rids = std::sync::Arc::new(self.map_states(inner, blocks, fallback, &list));
                Some(OpenRegion { region, rids, random: Default::default() })
            } else {
                None
            };
            inner.regions.insert(key, r);
        }
        Ok(inner.regions.get_mut(&key).and_then(|r| r.as_mut()))
    }

    /// チャンクを読み、ネットワークの形にする。無ければ None。
    /// ロックの中では読むだけにして、組み立てはロックの外で行う（読み出しのスレッドを並べられる）。
    pub fn network_chunk(&self, pos: ChunkPos, blocks: &Blocks, air: u32, fallback: u32) -> std::io::Result<Option<NetChunk>> {
        Ok(self.network_parts(pos, blocks, air, fallback, None, true)?.map(|p| p.full(air)))
    }

    /// network_chunk と同じだが、サブチャンクごとに分けた形で（要求方式。class があれば高さの地図も）。
    /// xray: アンチ X-ray で鉱石を隠すか（ブロックを送らない LevelChunk の枠だけなら要らない）
    pub fn network_parts(&self, pos: ChunkPos, blocks: &Blocks, air: u32, fallback: u32, class: Option<TopClass>, xray: bool) -> std::io::Result<Option<NetParts>> {
        let (rx, rz) = pos.region();
        // 変えたチャンクは写す・写し（cache）にあればそれを借りる・無ければ圧縮したまま読むだけ（展開はロックの外）
        enum Got {
            Own(kwf::Chunk),
            Shared(std::sync::Arc<kwf::Chunk>),
            Raw(kwf::RawChunk),
        }
        let (got, mut rids) = {
            let mut g = self.lk();
            let inner = &mut *g;
            let got = if let Some(c) = inner.edited.get(&pos) {
                Got::Own(c.clone())
            } else if let Some(c) = inner.cache.get(&pos) {
                Got::Shared(c.0.clone())
            } else {
                let read = match self.region(inner, (pos.dim, rx, rz), blocks, fallback)? {
                    Some(reg) => reg.region.read_raw(pos)?,
                    None => None,
                };
                match read {
                    Some(r) => Got::Raw(r),
                    // ネザー・エンドのデータの無い所は作る（edited に入る）
                    None => match self.generate(inner, pos, blocks, fallback) {
                        Some(c) => Got::Own(c),
                        None => return Ok(None),
                    },
                }
            };
            let Some(reg) = self.region(inner, (pos.dim, rx, rz), blocks, fallback)? else { return Ok(None) };
            (got, reg.rids.clone())
        };
        let shared_c;
        let own_c;
        let c: &kwf::Chunk = match got {
            Got::Own(c) => {
                own_c = c;
                &own_c
            }
            Got::Shared(c) => {
                shared_c = c;
                &shared_c
            }
            Got::Raw(r) => {
                let c = r.decode()?;
                // 前の作り方のチャンクは、鉱石を足してから送る（backfill.rs）。展開している間に変わっているかもしれないので、錠の中で読み直す
                if super::backfill::wanted(pos.dim, &c).is_some() {
                    let mut g = self.lk();
                    let inner = &mut *g;
                    if let Some(c) = self.chunk_arc(inner, pos, blocks, fallback) {
                        shared_c = c;
                        if let Some(reg) = self.region(inner, (pos.dim, rx, rz), blocks, fallback)? {
                            rids = reg.rids.clone();
                        }
                        &shared_c
                    } else {
                        own_c = c;
                        &own_c
                    }
                } else {
                    own_c = c;
                    &own_c
                }
            }
        };
        // 地形の記録が無いチャンク（BDS から取り込んだ箱などの記録だけ）は、無いものとして地形生成に作らせる（cached と同じ。
        // 12/13 資源4 (-25,110): ここで空のまま送っていたので、ブロックの読み書きは直っても見た目は空っぽのままだった）
        if ungenerated(c) && crate::worldgen::server::get_dim(pos.dim).is_some() {
            return Ok(None);
        }
        // ホッパーを探すため、チャンクを読んだら知らせる（watch.rs。次元ごと）
        super::watch::hop_loaded(pos.dim, pos.x, pos.z);
        // コマンドブロックなどの入ったチャンクを読んだら知らせる（watch.rs）
        if let Some(be) = c.entries.iter().find_map(|e| match (e.tag, &e.payload) {
            (bedrock::TAG_BLOCK_ENTITY, Payload::Raw(v)) => Some(v),
            _ => None,
        }) {
            super::watch::note_loaded(pos.dim, pos.x, pos.z, be, has_moving(c, &rids));
        }
        // アンチ X-ray: チャンクの外の隣は、隣のチャンクの縁を見て決める（鉱石が縁にあるときだけ）。
        // 隣は向きごとに 1 回だけ借りる（前は縁の鉱石 1 つごとにロックを取ってブロックを引いていた）
        let mut side: [Option<Option<Borrowed>>; 4] = Default::default();
        let mut edge = |lx: i32, y: i32, lz: i32| -> bool {
            let Some(x) = super::xray::get() else { return true };
            let (i, dx, dz) = if lx < 0 {
                (0, -1, 0)
            } else if lx > 15 {
                (1, 1, 0)
            } else if lz < 0 {
                (2, 0, -1)
            } else {
                (3, 0, 1)
            };
            match side[i].get_or_insert_with(|| self.borrow_chunk(ChunkPos { x: pos.x + dx, z: pos.z + dz, dim: pos.dim }, blocks, fallback)) {
                Some((c, rids)) => cell_of(c, rids, air, [lx & 15, y, lz & 15]).is_some_and(|r| x.hide.contains(&r)),
                // まだ作っていない隣は隠す側と見る。前は見せる側に倒していて、新しい土地では境の鉱石の 4 割がそのまま見えていた（12/24）
                None => true,
            }
        };
        let mut parts = encode_parts(c, &rids, air, pos.dim, xray.then_some(&mut edge as &mut dyn FnMut(i32, i32, i32) -> bool), class);
        // 実体（ブロックエンティティ）が無いと見えない・開かないブロック（エンダーチェスト）に、見た目の実体を足して送る
        parts.block_entities.extend(missing_shown_bes(c, &rids, blocks, pos));
        // ボーダーの柱（クライアントはこれで上下どこまでも続く壁を作る。border.rs）
        let cols = super::border::columns(c, &rids, blocks);
        self.border.put((pos.dim, pos.x, pos.z), cols);
        parts.set_border(cols.as_ref());
        Ok(Some(parts))
    }

    /// 読むだけのために、チャンクと「状態の番号 → ハッシュ」の表を借りる。無い・まだ作っていないなら None
    fn borrow_chunk(&self, pos: ChunkPos, blocks: &Blocks, fallback: u32) -> Option<Borrowed> {
        let mut g = self.lk();
        let inner = &mut *g;
        self.touch(inner, pos, blocks, fallback);
        let c = self.chunk_arc(inner, pos, blocks, fallback)?;
        let (rx, rz) = pos.region();
        let rids = self.region(inner, (pos.dim, rx, rz), blocks, fallback).ok()??.rids.clone();
        Some((c, rids))
    }

    /// 読むだけのとき: 写し（cache）のチャンクは clone せずに借りる（変えたチャンクだけ写す）
    fn chunk_arc(&self, inner: &mut Inner, pos: ChunkPos, blocks: &Blocks, fallback: u32) -> Option<std::sync::Arc<kwf::Chunk>> {
        if let Some(c) = inner.edited.get_arc(&pos) {
            return Some(c.clone());
        }
        self.cached(inner, pos, blocks, fallback)
    }

    /// チャンクの中身（KWF の形）と、状態表の番号 → ハッシュ。無ければ None（Java 版の入口 src/java が自分の形にする）。
    /// 読んだときの知らせ（ホッパー・コマンドブロック）は network_chunk と同じ。
    pub fn raw_chunk(&self, pos: ChunkPos, blocks: &Blocks, fallback: u32) -> std::io::Result<Option<(kwf::Chunk, std::sync::Arc<Vec<u32>>)>> {
        let (rx, rz) = pos.region();
        let (c, rids) = {
            let mut g = self.lk();
            let inner = &mut *g;
            let c = match inner.edited.get(&pos).cloned() {
                Some(c) => c,
                None => {
                    let read = match self.region(inner, (pos.dim, rx, rz), blocks, fallback)? {
                        Some(reg) => reg.region.read(pos)?,
                        None => None,
                    };
                    match read.or_else(|| self.generate(inner, pos, blocks, fallback)) {
                        Some(c) => self.backfill(inner, pos, &c, blocks, fallback).map(|b| (*b).clone()).unwrap_or(c),
                        None => return Ok(None),
                    }
                }
            };
            let Some(reg) = self.region(inner, (pos.dim, rx, rz), blocks, fallback)? else { return Ok(None) };
            (c, reg.rids.clone())
        };
        super::watch::hop_loaded(pos.dim, pos.x, pos.z);
        if let Some(be) = c.entries.iter().find_map(|e| match (e.tag, &e.payload) {
            (bedrock::TAG_BLOCK_ENTITY, Payload::Raw(v)) => Some(v),
            _ => None,
        }) {
            super::watch::note_loaded(pos.dim, pos.x, pos.z, be, has_moving(&c, &rids));
        }
        Ok(Some((c, rids)))
    }

    fn chunk(&self, inner: &mut Inner, pos: ChunkPos, blocks: &Blocks, fallback: u32) -> Option<kwf::Chunk> {
        if let Some(c) = inner.edited.get(&pos) {
            return Some(c.clone());
        }
        self.cached(inner, pos, blocks, fallback).map(|c| (*c).clone())
    }

    /// 変えていないチャンクを写しから（無ければ読んで写しに入れる）。写しは CACHE_CAP 個まで（ランダム tick で毎 tick 触るので、少ないと毎回展開し直して重い）。
    fn cached(&self, inner: &mut Inner, pos: ChunkPos, blocks: &Blocks, fallback: u32) -> Option<std::sync::Arc<kwf::Chunk>> {
        let epoch = inner.epoch;
        if let Some(c) = inner.cache.get_mut(&pos) {
            c.1 = epoch;
            return Some(c.0.clone());
        }
        let (rx, rz) = pos.region();
        let read = match self.region(inner, (pos.dim, rx, rz), blocks, fallback).ok()? {
            Some(reg) => reg.region.read(pos).ok()?,
            None => None,
        };
        let Some(c) = read else {
            // ネザー・エンドのデータの無い所は作る（edited に入るので写しには入れない）
            return self.generate(inner, pos, blocks, fallback).map(std::sync::Arc::new);
        };
        // BDS が地形を作る前に記録だけ書いたチャンク（FinalizedState などだけ・サブチャンクなし。読み込んだ所の外周に多い）は
        // 無いチャンクとして扱い、地形生成に作らせる（12/8: そのままだと地面の無い穴になり、BDS がそこに置いていた村人が
        // 奈落へ落ちて消えた。BDS は読み込むときに作るので、そこに立っていられる）
        if ungenerated(&c) && crate::worldgen::server::get_dim(pos.dim).is_some() {
            return None;
        }
        if let Some(c) = self.backfill(inner, pos, &c, blocks, fallback) {
            return Some(c);
        }
        let c = std::sync::Arc::new(c);
        inner.cache.insert(pos, c.clone(), epoch);
        Some(c)
    }

    /// 前の作り方の KDS のネザー・エンドなら、生成ルールの鉱石を足して edited に入れる（backfill.rs。保存で書かれる）。当てはまらなければ None
    fn backfill(&self, inner: &mut Inner, pos: ChunkPos, c: &kwf::Chunk, blocks: &Blocks, fallback: u32) -> Option<std::sync::Arc<kwf::Chunk>> {
        use super::backfill;
        let rules = backfill::wanted(pos.dim, c)?;
        let t = std::time::Instant::now();
        let air = blocks.default_of("minecraft:air").map(|b| b.network_hash)?;
        let (rx, rz) = pos.region();
        let rids = self.region(inner, (pos.dim, rx, rz), blocks, fallback).ok()??.rids.clone();
        let c = std::sync::Arc::new(c.clone());
        let list = backfill::ores(rules, pos, (c.clone(), rids), air, blocks, &mut |p| self.peek(inner, p, blocks, fallback));
        let mut c = std::sync::Arc::unwrap_or_clone(c);
        let mut st_of: Vec<(u32, u32)> = vec![];
        for &(_, _, b) in &list {
            if st_of.iter().all(|s| s.0 != b) {
                let nbt = inner.by_hash.get(&b).cloned()?;
                let reg = self.region(inner, (pos.dim, rx, rz), blocks, fallback).ok()??;
                let before = reg.region.states.list.len();
                let i = reg.region.states.intern(&nbt);
                if reg.region.states.list.len() > before {
                    std::sync::Arc::make_mut(&mut reg.rids).push(b);
                }
                st_of.push((b, i));
            }
        }
        for &(sy, i, b) in &list {
            let st = st_of.iter().find(|s| s.0 == b)?.1;
            if let Some(Payload::Sub { layers, .. }) = c.entries.iter_mut().find(|e| e.tag == bedrock::TAG_SUBCHUNK && e.sub == Some(sy)).map(|e| &mut e.payload) {
                if let Some(l) = layers.first_mut() {
                    set_in_layer(l, i, st);
                }
            }
        }
        backfill::mark(&mut c);
        inner.edited.insert(pos, c);
        backfill::note(list.len(), t);
        inner.edited.get_arc(&pos).cloned()
    }

    /// 隣のチャンクを見るだけ（作らない・鉱石も足さない・写しにも入れない）。無ければ None、あるのに読めなければ Err
    fn peek(&self, inner: &mut Inner, pos: ChunkPos, blocks: &Blocks, fallback: u32) -> std::io::Result<Option<super::backfill::Loaded>> {
        let key = (pos.dim, pos.region().0, pos.region().1);
        let c = match inner.edited.get_arc(&pos).cloned().or_else(|| inner.cache.get(&pos).map(|c| c.0.clone())) {
            Some(c) => Some(c),
            None => match self.region(inner, key, blocks, fallback)? {
                Some(reg) => reg.region.read(pos)?.map(std::sync::Arc::new),
                None => None,
            },
        };
        // 記録だけで地形の無いチャンクは、まだ無いのと同じ（cached と同じ）
        let Some(c) = c.filter(|c| !ungenerated(c)) else { return Ok(None) };
        Ok(self.region(inner, key, blocks, fallback)?.map(|reg| (c, reg.rids.clone())))
    }

    /// ネザー・エンドで、まだ無いチャンクなら先に作っておく（リージョンの番号表を引く前に呼ぶ）。
    fn touch(&self, inner: &mut Inner, pos: ChunkPos, blocks: &Blocks, fallback: u32) {
        if pos.dim != 0 && !inner.edited.contains_key(&pos) && !inner.cache.contains_key(&pos) {
            let _ = self.cached(inner, pos, blocks, fallback);
        }
    }

    /// ネザー・エンドの、データの無いチャンクを作る（src/world/terrain_gen.rs）。作ったものは edited に入れる（編集と同じく保存で書かれる）。
    fn generate(&self, inner: &mut Inner, pos: ChunkPos, blocks: &Blocks, fallback: u32) -> Option<kwf::Chunk> {
        // 独自の次元（registerCustomDimension）は void: 空のチャンク
        let custom = crate::game::dim::is_custom(pos.dim);
        if pos.dim != 1 && pos.dim != 2 && !custom {
            return None;
        }
        // バニラの地形生成（src/worldgen）がこの次元を作るなら、そちらに任せる（無いチャンクとして返す）
        if crate::worldgen::server::get_dim(pos.dim).is_some() {
            return None;
        }
        let h = |n: &str| blocks.default_of(n).map(|b| b.network_hash);
        let g = super::terrain_gen::GenBlocks {
            air: h("minecraft:air")?,
            bedrock: h("minecraft:bedrock")?,
            netherrack: h("minecraft:netherrack")?,
            lava: h("minecraft:lava")?,
            end_stone: h("minecraft:end_stone")?,
            obsidian: h("minecraft:obsidian")?,
            glowstone: h("minecraft:glowstone")?,
            soul_sand: h("minecraft:soul_sand")?,
        };
        let subs = if custom { vec![] } else if pos.dim == 1 { super::terrain_gen::nether(pos.x, pos.z, &g) } else { super::terrain_gen::end(pos.x, pos.z, &g) };
        let (rx, rz) = pos.region();
        let key = (pos.dim, rx, rz);
        if matches!(self.region(inner, key, blocks, fallback), Ok(None)) {
            let region = Region::empty(&kwf::region_path(&self.root, pos.dim, rx, rz)).ok()?;
            inner.regions.insert(key, Some(OpenRegion { region, rids: std::sync::Arc::new(vec![]), random: Default::default() }));
        }
        // 使うブロックの状態 NBT（表から）
        let mut uniq: Vec<u32> = vec![];
        for s in &subs {
            for &b in &s.blocks {
                if !uniq.contains(&b) {
                    uniq.push(b);
                }
            }
        }
        let nbts: Vec<(u32, Vec<u8>)> = uniq.iter().filter_map(|&b| inner.by_hash.get(&b).map(|n| (b, n.clone()))).collect();
        if nbts.len() != uniq.len() {
            return None;
        }
        let Ok(Some(reg)) = self.region(inner, key, blocks, fallback) else { return None };
        let mut st_of: HashMap<u32, u32> = HashMap::new();
        for (b, nbt) in &nbts {
            let before = reg.region.states.list.len();
            let i = reg.region.states.intern(nbt);
            if reg.region.states.list.len() > before {
                std::sync::Arc::make_mut(&mut reg.rids).push(*b);
            }
            st_of.insert(*b, i);
        }
        let mut c = kwf::Chunk {
            entries: vec![
                kwf::Entry { tag: bedrock::TAG_VERSION, sub: None, payload: Payload::Raw(vec![41]) },
                kwf::Entry { tag: 0x36, sub: None, payload: Payload::Raw(2i32.to_le_bytes().to_vec()) },
            ],
        };
        for s in subs {
            let mut pal: Vec<u32> = vec![];
            let idx: Vec<u16> = s
                .blocks
                .iter()
                .map(|b| {
                    let st = st_of[b];
                    match pal.iter().position(|&x| x == st) {
                        Some(i) => i as u16,
                        None => {
                            pal.push(st);
                            (pal.len() - 1) as u16
                        }
                    }
                })
                .collect();
            let bits = bits_for(pal.len());
            let words = pack(bits, &idx);
            c.entries.push(kwf::Entry { tag: bedrock::TAG_SUBCHUNK, sub: Some(s.y), payload: Payload::Sub { version: 9, y: Some(s.y), layers: vec![(bits << 1, words, pal)] } });
        }
        inner.edited.insert(pos, c.clone());
        Some(c)
    }

    /// 地形生成（src/worldgen）で作ったチャンクを入れる。地形の無い BDS の記録だけのチャンク（ungenerated）は上書きする。保存済み・変えたチャンクがある所には入れない（false）。
    /// subs は (サブチャンクの y, x<<8|z<<4|y の 4096 個のハッシュ, 2 層目（水）があればその 4096 個)、data3d は Data3D の中身。
    pub fn install_generated(&self, pos: ChunkPos, subs: Vec<(i8, Vec<u32>, Option<Vec<u32>>)>, data3d: Vec<u8>, blocks: &Blocks, fallback: u32) -> bool {
        // 重い所（ブロックの番号をパレットに詰める）はロックの外でやる。12/11: 全部をロックの中でやっていて、
        // 地形作りのスレッドが 7 本動くと、ゲームの tick が has_chunk の 1 回ごとに数 ms 待たされていた
        // （8 人が新しい場所へ着いた tick が 3 秒止まった）
        let mut uniq: Vec<u32> = vec![];
        let mut seen: HashMap<u32, ()> = HashMap::new();
        // (y, 層ごとの (bits<<1, 詰めた番号, パレット（ハッシュのまま）))
        let mut packed: Vec<(i8, Vec<(u8, Vec<u32>, Vec<u32>)>)> = Vec::with_capacity(subs.len());
        for (y, b, w) in subs {
            let mut layers = vec![];
            for l in std::iter::once(b).chain(w) {
                let mut pal: Vec<u32> = vec![];
                let mut at: HashMap<u32, u16> = HashMap::new();
                let mut last = (u32::MAX, 0u16, false);
                let idx: Vec<u16> = l
                    .iter()
                    .map(|&h| {
                        if last.2 && last.0 == h {
                            return last.1;
                        }
                        let i = *at.entry(h).or_insert_with(|| {
                            pal.push(h);
                            (pal.len() - 1) as u16
                        });
                        last = (h, i, true);
                        i
                    })
                    .collect();
                for &h in &pal {
                    if seen.insert(h, ()).is_none() {
                        uniq.push(h);
                    }
                }
                let bits = bits_for(pal.len());
                let words = pack(bits, &idx);
                layers.push((bits << 1, words, pal));
            }
            packed.push((y, layers));
        }
        let mut g = self.lk();
        let inner = &mut *g;
        if inner.edited.contains_key(&pos) || inner.cache.contains_key(&pos) {
            return false;
        }
        let (rx, rz) = pos.region();
        let key = (pos.dim, rx, rz);
        match self.region(inner, key, blocks, fallback) {
            Ok(Some(reg)) => {
                if matches!(reg.region.read(pos), Ok(Some(c)) if !ungenerated(&c)) {
                    return false;
                }
            }
            Ok(None) => {
                let Ok(region) = Region::empty(&kwf::region_path(&self.root, pos.dim, rx, rz)) else { return false };
                inner.regions.insert(key, Some(OpenRegion { region, rids: std::sync::Arc::new(vec![]), random: Default::default() }));
            }
            Err(_) => return false,
        }
        let nbts: Vec<(u32, Vec<u8>)> = uniq.iter().filter_map(|&b| inner.by_hash.get(&b).map(|n| (b, n.clone()))).collect();
        if nbts.len() != uniq.len() {
            return false;
        }
        let Ok(Some(reg)) = self.region(inner, key, blocks, fallback) else { return false };
        let mut st_of: HashMap<u32, u32> = HashMap::new();
        for (b, nbt) in &nbts {
            let before = reg.region.states.list.len();
            let i = reg.region.states.intern(nbt);
            if reg.region.states.list.len() > before {
                std::sync::Arc::make_mut(&mut reg.rids).push(*b);
            }
            st_of.insert(*b, i);
        }
        let mut c = kwf::Chunk {
            entries: vec![
                kwf::Entry { tag: bedrock::TAG_VERSION, sub: None, payload: Payload::Raw(vec![super::backfill::version_for(pos.dim)]) },
                kwf::Entry { tag: bedrock::TAG_DATA3D, sub: None, payload: Payload::Raw(data3d) },
                kwf::Entry { tag: 0x36, sub: None, payload: Payload::Raw(2i32.to_le_bytes().to_vec()) },
            ],
        };
        for (y, layers) in packed {
            // パレットをハッシュ → リージョンの状態の番号に（小さい）
            let layers = layers.into_iter().map(|(bits, words, pal)| (bits, words, pal.into_iter().map(|h| st_of[&h]).collect())).collect();
            c.entries.push(kwf::Entry { tag: bedrock::TAG_SUBCHUNK, sub: Some(y), payload: Payload::Sub { version: 9, y: Some(y), layers } });
        }
        inner.edited.insert(pos, c);
        drop(g);
        self.open_seams(pos, blocks, fallback);
        true
    }

    /// 新しく作ったチャンクの縁で開いた、隣のチャンクの鉱石を SEAM に積む（アンチ X-ray。隣を送ったときは、まだ無いこちら側を隠す側と見ていた）
    fn open_seams(&self, pos: ChunkPos, blocks: &Blocks, fallback: u32) {
        let (Some(x), Some(air)) = (super::xray::get(), blocks.default_of("minecraft:air").map(|b| b.network_hash)) else { return };
        let t0 = std::time::Instant::now();
        let Some((n, nr)) = self.borrow_chunk(pos, blocks, fallback) else { return };
        let mut open = vec![];
        for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let q = ChunkPos { x: pos.x + dx, z: pos.z + dz, dim: pos.dim };
            let Some((c, cr)) = self.borrow_chunk(q, blocks, fallback) else { continue };
            seam_ores(&c, &cr, (dx, dz), &x.ore, |p| cell_of(&n, &nr, air, p).is_some_and(|r| !x.hide.contains(&r)), |p| open.push((pos.dim, [q.x * 16 + p[0], p[1], q.z * 16 + p[2]])));
        }
        for (s, v) in super::xray::STAT_SEAM.iter().zip([1, t0.elapsed().as_nanos() as u64, open.len() as u64]) {
            s.fetch_add(v, std::sync::atomic::Ordering::Relaxed);
        }
        if !open.is_empty() {
            super::xray::SEAM.lock().unwrap().extend(open);
        }
    }

    /// seq より後にこの次元で変わった位置を out へ。戻り値は新しい番号。控えがあふれて分からなければ None（全部忘れること）
    pub fn edits_since(&self, seq: u64, out: &mut Vec<[i32; 3]>) -> Option<u64> {
        let g = self.lk();
        if let Some(&(first, ..)) = g.recent.front() {
            if first > seq + 1 {
                return None;
            }
        }
        for &(n, d, p, _, _) in g.recent.iter().rev() {
            if n <= seq {
                break;
            }
            if d == self.dim {
                out.push(p);
            }
        }
        Some(g.seq)
    }

    /// edits_since と同じで、前と後のブロックも（新しい順）
    pub fn edits_since_with(&self, seq: u64, out: &mut Vec<([i32; 3], u32, u32)>) -> Option<u64> {
        let g = self.lk();
        if let Some(&(first, ..)) = g.recent.front() {
            if first > seq + 1 {
                return None;
            }
        }
        for &(n, d, p, old, new) in g.recent.iter().rev() {
            if n <= seq {
                break;
            }
            if d == self.dim {
                out.push((p, old, new));
            }
        }
        Some(g.seq)
    }

    /// 最近（新しい n 件の中で）この位置のブロックが変わったか（チート対策: 壊した直後の所へ置く）
    pub fn recently_changed(&self, p: [i32; 3], n: usize) -> bool {
        let g = self.lk();
        g.recent.iter().rev().take(n).any(|&(_, d, q, _, _)| d == self.dim && q == p)
    }

    /// 今の番号（覚えを作り直したあと、ここから追う）
    pub fn edit_seq(&self) -> u64 {
        self.lk().seq
    }

    /// 区切りを進める（1 tick に 1 回。写しを捨てるときに、最近使ったかを見るため）
    pub fn next_epoch(&self) {
        self.lk().epoch += 1;
    }

    /// その位置のブロック（ネットワークのハッシュ）。
    pub fn block_at(&self, p: [i32; 3], blocks: &Blocks, air: u32, fallback: u32) -> Option<u32> {
        let pos = ChunkPos { x: p[0] >> 4, z: p[2] >> 4, dim: self.dim };
        let mut g = self.lk();
        let inner = &mut *g;
        self.touch(inner, pos, blocks, fallback);
        // 変えたチャンクは借りるだけ、変えていないチャンクは写しから（clone しない）
        let shared_c;
        let (rx, rz) = pos.region();
        let rids = self.region(inner, (self.dim, rx, rz), blocks, fallback).ok()??.rids.clone();
        let c: &kwf::Chunk = if inner.edited.contains_key(&pos) {
            &inner.edited[&pos]
        } else {
            shared_c = self.cached(inner, pos, blocks, fallback)?;
            &shared_c
        };
        cell_of(c, &rids, air, p)
    }

    /// ブロックを置き換える（layer 0）。置けたら true。
    pub fn set_block(&self, p: [i32; 3], rid: u32, blocks: &Blocks, air: u32, fallback: u32) -> bool {
        self.set_block_layer(p, 0, rid, blocks, air, fallback)
    }

    /// ブロックを置き換える（layer 0 = ふつうのブロック、layer 1 = 水を含むブロックの水。統合版の 2 層目）。置けたら true。
    /// チャンクはその場で書き換える（写しを作り直さない）。palette の幅に収まるときは 1 か所のビットだけ変える。
    /// 変わったら changes に積む（ブロックの更新が取り出す）。
    pub fn set_block_layer(&self, p: [i32; 3], layer: usize, rid: u32, blocks: &Blocks, air: u32, fallback: u32) -> bool {
        BE_GEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if !self.y_ok(p[1]) || layer > 1 {
            return false;
        }
        let pos = ChunkPos { x: p[0] >> 4, z: p[2] >> 4, dim: self.dim };
        self.generate_missing(pos, blocks, fallback);
        let mut g = self.lk();
        let inner = &mut *g;
        let (Some(state_nbt), Some(air_nbt)) = (inner.by_hash.get(&rid).cloned(), inner.by_hash.get(&air).cloned()) else {
            return false;
        };
        let (rx, rz) = pos.region();
        if !self.ensure_chunk(inner, pos, blocks, fallback) {
            return false;
        }
        let (st, a, rids) = {
            let Ok(Some(reg)) = self.region(inner, (self.dim, rx, rz), blocks, fallback) else { return false };
            let mut intern = |nbt: &[u8], h: u32| {
                let before = reg.region.states.list.len();
                let i = reg.region.states.intern(nbt);
                if reg.region.states.list.len() > before {
                    std::sync::Arc::make_mut(&mut reg.rids).push(h);
                }
                i
            };
            let st = intern(&state_nbt, rid);
            let a = intern(&air_nbt, air);
            (st, a, reg.rids.clone())
        };
        if !inner.edited.contains_key(&pos) {
            let Some(c) = self.cached(inner, pos, blocks, fallback) else { return false };
            let c = (*c).clone();
            inner.cache.remove(&pos);
            inner.edited.insert(pos, c);
        }
        let c = inner.edited.get_mut(&pos).unwrap();
        let sy = (p[1] >> 4) as i8;
        let ei = match c.entries.iter().position(|e| e.tag == bedrock::TAG_SUBCHUNK && e.sub == Some(sy)) {
            Some(i) => i,
            None => {
                if rid == air {
                    return true; // 空のサブチャンクに空気: 何も変わらない
                }
                c.entries.push(kwf::Entry {
                    tag: bedrock::TAG_SUBCHUNK,
                    sub: Some(sy),
                    payload: Payload::Sub { version: 9, y: Some(sy), layers: vec![(0, vec![], vec![a])] },
                });
                c.entries.len() - 1
            }
        };
        let Payload::Sub { layers, .. } = &mut c.entries[ei].payload else { return false };
        if layers.len() <= layer && rid == air {
            return true; // 2 層目が無いところへ空気
        }
        while layers.len() <= layer {
            layers.push((0, vec![], vec![a]));
        }
        let i = (((p[0] & 15) as usize) << 8) | (((p[2] & 15) as usize) << 4) | (p[1] & 15) as usize;
        let old_st = set_in_layer(&mut layers[layer], i, st);
        let old = rids.get(old_st as usize).copied().unwrap_or(air);
        let di = dim_idx(self.dim);
        if old != rid {
            note_recent(inner, self.dim, p, old, rid);
            if super::border::is_border(blocks, old) || super::border::is_border(blocks, rid) {
                super::border::seen(); // 起動後に初めて置いた時も、モブがすぐ見るように
                self.border.drop_chunk((self.dim, pos.x, pos.z));
            }
        }
        if old != rid && inner.changes[di].len() < MAX_CHANGES {
            inner.changes[di].push(Change { pos: p, old, layer: layer as u8 });
        }
        // コマンドブロック（地上だけ）・レッドストーン・ホッパーの見張り（watch.rs が次元で分ける）
        if layer == 0 {
            super::watch::note(self.dim, p, old, rid);
        }
        true
    }

    /// その位置の 2 つのレイヤー（ふつうのブロック, 2 層目）。チャンクが無ければ None。
    pub fn layers_at(&self, p: [i32; 3], blocks: &Blocks, air: u32, fallback: u32) -> Option<(u32, u32)> {
        let mut out = [(air, air)];
        if self.layers_many(&[p], &mut out, blocks, air, fallback) == 0 {
            return None;
        }
        Some(out[0])
    }

    /// 多くの位置の 2 つのレイヤーをまとめて読む（ロックは 1 回、チャンクは続く間は引き直さない）。
    /// 読めた数を返す（チャンクの無い位置は (空気, 空気) のまま）。
    pub fn layers_many(&self, ps: &[[i32; 3]], out: &mut [(u32, u32)], blocks: &Blocks, air: u32, fallback: u32) -> usize {
        let mut g = self.lk();
        let inner = &mut *g;
        let mut n = 0;
        // (チャンク, 変えていないチャンクの写し（変えたものは None）, 状態表の番号 → ハッシュ)
        let mut cur: Option<(ChunkPos, Option<std::sync::Arc<kwf::Chunk>>, std::sync::Arc<Vec<u32>>)> = None;
        for (k, p) in ps.iter().enumerate() {
            out[k] = (air, air);
            if !self.y_ok(p[1]) {
                continue;
            }
            let pos = ChunkPos { x: p[0] >> 4, z: p[2] >> 4, dim: self.dim };
            if cur.as_ref().map(|c| c.0) != Some(pos) {
                cur = None;
                self.touch(inner, pos, blocks, fallback);
                let (rx, rz) = pos.region();
                let Some(rids) = self.region(inner, (self.dim, rx, rz), blocks, fallback).ok().flatten().map(|r| r.rids.clone()) else { continue };
                if inner.edited.contains_key(&pos) {
                    cur = Some((pos, None, rids));
                } else {
                    let Some(c) = self.cached(inner, pos, blocks, fallback) else { continue };
                    cur = Some((pos, Some(c), rids));
                }
            }
            let Some((_, arc, rids)) = cur.as_ref() else { continue };
            let c: &kwf::Chunk = match arc {
                Some(a) => a,
                None => &inner.edited[&pos],
            };
            n += 1;
            let sy = (p[1] >> 4) as i8;
            let idx = (((p[0] & 15) as usize) << 8) | (((p[2] & 15) as usize) << 4) | (p[1] & 15) as usize;
            for e in &c.entries {
                if e.tag != bedrock::TAG_SUBCHUNK || e.sub != Some(sy) {
                    continue;
                }
                if let Payload::Sub { layers, .. } = &e.payload {
                    let get = |l: usize| {
                        layers.get(l).and_then(|(h, words, pal)| pal.get(palette_index(h >> 1, words, idx)).and_then(|&s| rids.get(s as usize)).copied()).unwrap_or(air)
                    };
                    out[k] = (get(0), get(1));
                }
                break;
            }
        }
        n
    }

    /// 溜まった変化を取り出す。
    pub fn take_changes(&self) -> Vec<Change> {
        std::mem::take(&mut self.lk().changes[dim_idx(self.dim)])
    }

    /// チャンクのその記録（サブチャンク以外の、読み解いていない記録）のバイト列。
    pub fn chunk_record(&self, pos: ChunkPos, tag: u8, blocks: &Blocks, fallback: u32) -> Option<Vec<u8>> {
        let mut g = self.lk();
        let inner = &mut *g;
        let find = |c: &kwf::Chunk| {
            c.entries.iter().find_map(|e| match (&e.payload, e.sub) {
                (Payload::Raw(v), None) if e.tag == tag => Some(v.clone()),
                _ => None,
            })
        };
        if let Some(c) = inner.edited.get(&pos) {
            return find(c);
        }
        let c = self.cached(inner, pos, blocks, fallback)?;
        find(&c)
    }

    /// チャンクがあるか。
    pub fn has_chunk(&self, pos: ChunkPos, blocks: &Blocks, fallback: u32) -> bool {
        let mut g = self.lk();
        let inner = &mut *g;
        inner.edited.contains_key(&pos) || self.cached(inner, pos, blocks, fallback).is_some()
    }

    /// チャンクの記録を入れる・置き換える（None なら消す）。チャンクが無ければ false。
    pub fn set_chunk_record(&self, pos: ChunkPos, tag: u8, value: Option<Vec<u8>>, blocks: &Blocks, fallback: u32) -> bool {
        let mut g = self.lk();
        let inner = &mut *g;
        if !inner.edited.contains_key(&pos) {
            let Some(c) = self.cached(inner, pos, blocks, fallback) else { return false };
            let has = c.entries.iter().any(|e| e.tag == tag && e.sub.is_none());
            if value.is_none() && !has {
                return true;
            }
            let c = (*c).clone();
            inner.cache.remove(&pos);
            inner.edited.insert(pos, c);
        }
        let c = inner.edited.get_mut(&pos).unwrap();
        let i = c.entries.iter().position(|e| e.tag == tag && e.sub.is_none() && matches!(e.payload, Payload::Raw(_)));
        match (i, value) {
            (Some(i), Some(v)) => c.entries[i].payload = Payload::Raw(v),
            (Some(i), None) => {
                c.entries.remove(i);
            }
            (None, Some(v)) => c.entries.push(kwf::Entry { tag, sub: None, payload: Payload::Raw(v) }),
            (None, None) => {}
        }
        true
    }

    /// ランダム tick の位置を選ぶ（dragonfly の tickBlocksRandomly と同じ選び方）。
    /// サブチャンクごとに per_sub_x256 / 256 回ランダムな位置を引き、want が true のブロックなら (位置, ブロック) を out へ。
    /// want に当たるブロックが palette に 1 つも無いサブチャンクは飛ばす。
    #[allow(clippy::too_many_arguments)]
    pub fn sample_random(&self, cx: i32, cz: i32, per_sub_x256: u32, rnd: &mut dyn FnMut() -> u32, want: &dyn Fn(u32) -> bool, out: &mut Vec<([i32; 3], u32)>, blocks: &Blocks, fallback: u32) {
        let mut g = self.lk();
        self.sample_one(&mut g, cx, cz, per_sub_x256, rnd, want, out, blocks, fallback);
    }

    /// sample_random をまとめて（チャンクの順に同じ乱数を引くので、1 つずつ呼んだのと同じ結果）。
    /// 錠は SAMPLE_BATCH チャンクごとに取り直す（12/12: 散らばった 200 人で 1 tick に 1 万回錠を取っていた。
    /// 長く持ちすぎると地形生成・チャンクを送るスレッドが待つので、区切って放す）
    pub fn sample_random_many(&self, chunks: &[(i32, i32)], per_sub_x256: u32, rnd: &mut dyn FnMut() -> u32, want: &dyn Fn(u32) -> bool, out: &mut Vec<([i32; 3], u32)>, blocks: &Blocks, fallback: u32) {
        const SAMPLE_BATCH: usize = 256;
        for part in chunks.chunks(SAMPLE_BATCH) {
            let mut g = self.lk();
            for &(cx, cz) in part {
                self.sample_one(&mut g, cx, cz, per_sub_x256, rnd, want, out, blocks, fallback);
            }
        }
    }

    /// ランダム tick を、控え（SampleMemo）を使って引く（12/13）。控えは near の並びと同じ並びで写しを持ち、
    /// 書き換えた位置（Edited.1）だけ捨てる。錠の中では、書き換えた位置を受け取るのと、控えに無いチャンクを集めるだけ。
    /// threads > 1 なら near を threads 本に分けて、錠の外で別のスレッドで引く（seeds は本ごとの乱数の種。
    /// threads が 1 なら rnd を使い、引く順は sample_random_many と同じ）。
    #[allow(clippy::too_many_arguments)]
    pub fn sample_random_memo(&self, memo: &mut SampleMemo, near: &[(i32, i32)], threads: usize, per_sub_x256: u32, rnd: &mut dyn FnMut() -> u32, seeds: &[u64], want: &dyn Fn(u32) -> bool, out: &mut Vec<([i32; 3], u32)>, blocks: &Blocks, fallback: u32) {
        memo.sync(near);
        // 1) 錠の中: 書き換えた位置を捨て、足りない写しを集める（区切って放す）
        {
            let mut g = self.lk();
            let inner = &mut *g;
            if memo.era != inner.edited.2 || !memo.init {
                memo.era = inner.edited.2;
                memo.init = true;
                memo.slots.iter_mut().for_each(|s| *s = Slot::Empty);
            }
            let dim = self.dim;
            let mut taken: Vec<(i32, i32)> = vec![];
            inner.edited.1.retain(|p, _| {
                if p.dim == dim {
                    taken.push((p.x, p.z));
                    false
                } else {
                    true
                }
            });
            for k in taken {
                memo.forget(k);
            }
        }
        let mut need: Vec<usize> = vec![];
        {
            let e = self.lk().epoch;
            for (i, s) in memo.slots.iter().enumerate() {
                match s {
                    Slot::Empty => need.push(i),
                    Slot::Retry(t) if e >= t + MISSING_EPOCHS => need.push(i),
                    _ => {}
                }
            }
        }
        for part in need.chunks(256) {
            let mut g = self.lk();
            let e = g.epoch;
            for &i in part {
                let (cx, cz) = memo.keys[i];
                memo.slots[i] = match self.sample_prep(&mut g, cx, cz, want, blocks, fallback) {
                    Some(j) if j.edited => Slot::Edited(j),
                    Some(j) => Slot::Job(j),
                    None => Slot::Retry(e),
                };
            }
        }
        // 2) 錠の外で引く。印（known）が無い写しは、引いたときの印を覚える
        let run = |slots: &mut [Slot], rnd: &mut dyn FnMut() -> u32, o: &mut Vec<([i32; 3], u32)>| {
            for s in slots.iter_mut() {
                match s {
                    Slot::Job(j) => {
                        let m = j.sample(per_sub_x256, rnd, o);
                        if j.known.is_none() {
                            j.known = Some(m);
                        }
                    }
                    Slot::Edited(j) => {
                        j.sample(per_sub_x256, rnd, o);
                        // 変えたチャンクは持ち続けない（持っていると、次の書き換えで make_mut が丸ごと写す）
                        *s = Slot::Empty;
                    }
                    _ => {}
                }
            }
        };
        let n = threads.max(1).min(memo.slots.len().max(1));
        if n <= 1 {
            run(&mut memo.slots, rnd, out);
            return;
        }
        let per = memo.slots.len().div_ceil(n);
        let got: Vec<Vec<([i32; 3], u32)>> = std::thread::scope(|sc| {
            let mut parts = memo.slots.chunks_mut(per).enumerate();
            let (_, first) = parts.next().unwrap();
            let hs: Vec<_> = parts
                .map(|(i, part)| {
                    let seed = seeds.get(i).copied().unwrap_or(i as u64);
                    sc.spawn(move || {
                        let mut st = seed | 1;
                        let mut r = || {
                            // xorshift64*
                            st ^= st >> 12;
                            st ^= st << 25;
                            st ^= st >> 27;
                            (st.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32) as u32
                        };
                        let mut o = vec![];
                        run(part, &mut r, &mut o);
                        o
                    })
                })
                .collect();
            let mut o0 = vec![];
            run(first, rnd, &mut o0);
            let mut v = vec![o0];
            v.extend(hs.into_iter().map(|h| h.join().unwrap_or_default()));
            v
        });
        for o in got {
            out.extend(o);
        }
    }

    /// sample_one の前半: 錠の中で、チャンクの写し（Arc）と表を取り出す（チャンクが無ければ None）
    fn sample_prep(&self, inner: &mut Inner, cx: i32, cz: i32, want: &dyn Fn(u32) -> bool, blocks: &Blocks, fallback: u32) -> Option<SampleJob> {
        let pos = ChunkPos { x: cx, z: cz, dim: self.dim };
        self.touch(inner, pos, blocks, fallback);
        let (rx, rz) = pos.region();
        let reg = self.region(inner, (self.dim, rx, rz), blocks, fallback).ok().flatten()?;
        // 状態表の番号ごとの want を前もって引いておく（毎 tick palette の 1 個ずつにハッシュを引かない）。
        // want はいつも同じ（ticking の「ランダム tick を受けるか」。表は起動時に決まる）なので、足りない分だけ足す
        if reg.random.len() < reg.rids.len() {
            let rids = reg.rids.clone();
            let t = std::sync::Arc::make_mut(&mut reg.random);
            for &r in &rids[t.len()..] {
                t.push(want(r));
            }
        }
        let (rids, random) = (reg.rids.clone(), reg.random.clone());
        // 変えたチャンクは印を使わない（make_mut がその場で書き換えると、同じ番地のまま中身が変わる）
        let (chunk, edited) = match inner.edited.get_arc(&pos) {
            Some(a) => (a.clone(), true),
            None => {
                if inner.missing.get(&pos).is_some_and(|&e| inner.epoch < e + MISSING_EPOCHS) {
                    return None;
                }
                match self.cached(inner, pos, blocks, fallback) {
                    Some(c) => {
                        inner.missing.remove(&pos);
                        (c, false)
                    }
                    None => {
                        if inner.missing.len() >= RMASK_CAP {
                            let e = inner.epoch;
                            inner.missing.retain(|_, v| e < *v + MISSING_EPOCHS);
                        }
                        let e = inner.epoch;
                        inner.missing.insert(pos, e);
                        return None;
                    }
                }
            }
        };
        // 写しのチャンクなら、前に調べた「受ける物があるサブチャンク」の印を使う（12/8: 200 人で本体の 9% が palette を毎 tick 調べ直すことだった）
        let known = if edited { None } else { inner.rmask.get(&pos).filter(|(w, _)| std::ptr::eq(w.as_ptr(), Arc::as_ptr(&chunk))).map(|&(_, m)| m) };
        Some(SampleJob { pos, chunk, rids, random, known, edited })
    }

    /// sample_one の後半で作った印を覚える（錠の中で）
    fn sample_done(inner: &mut Inner, job: &SampleJob, mask: u64) {
        if !job.edited && job.known.is_none() {
            if inner.rmask.len() >= RMASK_CAP {
                inner.rmask.clear();
            }
            inner.rmask.insert(job.pos, (Arc::downgrade(&job.chunk), mask));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn sample_one(&self, inner: &mut Inner, cx: i32, cz: i32, per_sub_x256: u32, rnd: &mut dyn FnMut() -> u32, want: &dyn Fn(u32) -> bool, out: &mut Vec<([i32; 3], u32)>, blocks: &Blocks, fallback: u32) {
        let Some(job) = self.sample_prep(inner, cx, cz, want, blocks, fallback) else { return };
        let mask = job.sample(per_sub_x256, rnd, out);
        Self::sample_done(inner, &job, mask);
    }

    /// チャンクの中の、want に当たるブロックの位置を全部 out へ（palette に無いサブチャンクは飛ばす。
    /// スカルクセンサー・トライアルスポナーなど、数の少ないブロックを見つけるため。mobs/spots.rs）。
    pub fn find_blocks(&self, cx: i32, cz: i32, want: &std::collections::HashSet<u32>, out: &mut Vec<([i32; 3], u32)>, blocks: &Blocks, fallback: u32) {
        let pos = ChunkPos { x: cx, z: cz, dim: self.dim };
        let mut g = self.lk();
        let inner = &mut *g;
        self.touch(inner, pos, blocks, fallback);
        let (rx, rz) = pos.region();
        let Some(rids) = self.region(inner, (self.dim, rx, rz), blocks, fallback).ok().flatten().map(|r| r.rids.clone()) else { return };
        let arc;
        let c: &kwf::Chunk = if inner.edited.contains_key(&pos) {
            &inner.edited[&pos]
        } else {
            match self.cached(inner, pos, blocks, fallback) {
                Some(c) => {
                    arc = c;
                    &arc
                }
                None => return,
            }
        };
        for e in &c.entries {
            let (Some(sy), Payload::Sub { layers, .. }) = (e.sub, &e.payload) else { continue };
            if e.tag != bedrock::TAG_SUBCHUNK {
                continue;
            }
            let Some((h, words, pal)) = layers.first() else { continue };
            if !pal.iter().any(|&s| rids.get(s as usize).is_some_and(|r| want.contains(r))) {
                continue;
            }
            for idx in 0..4096usize {
                let Some(&r) = pal.get(palette_index(h >> 1, words, idx)).and_then(|&s| rids.get(s as usize)) else { continue };
                if want.contains(&r) {
                    let (x, z, y) = ((idx >> 8) as i32, ((idx >> 4) & 15) as i32, (idx & 15) as i32);
                    out.push(([cx * 16 + x, sy as i32 * 16 + y, cz * 16 + z], r));
                }
            }
        }
    }

    /// その位置のブロックエンティティ（チャンクの BlockEntity 記録＝LittleEndian NBT の並びから x y z で探す）。
    pub fn block_entity(&self, p: [i32; 3], blocks: &Blocks, fallback: u32) -> Option<nbt::Compound> {
        let pos = ChunkPos { x: p[0] >> 4, z: p[2] >> 4, dim: self.dim };
        let mut g = self.lk();
        let inner = &mut *g;
        let shared_c;
        let c: &kwf::Chunk = if inner.edited.contains_key(&pos) {
            &inner.edited[&pos]
        } else {
            shared_c = self.cached(inner, pos, blocks, fallback)?;
            &shared_c
        };
        let raw = c.entries.iter().find_map(|e| match (e.tag, &e.payload) {
            (bedrock::TAG_BLOCK_ENTITY, Payload::Raw(v)) => Some(v),
            _ => None,
        })?;
        // 全部を読まず、位置だけ拾って当たった 1 つだけ読む
        let (_, range) = index_block_entities(raw).into_iter().find(|(q, _)| *q == Some(p))?;
        match nbt::read_root(&mut Reader::new(&raw[range]), Enc::LittleEndian) {
            Ok((_, nbt::Value::Compound(c))) => Some(c),
            _ => None,
        }
    }

    /// チャンクのブロックエンティティの生の並び（LittleEndian NBT の続き）。無ければ None。
    /// index_block_entities で位置ごとの範囲が取れる（読むのは要るものだけにできる）。
    pub fn block_entities_raw(&self, cx: i32, cz: i32, blocks: &Blocks, fallback: u32) -> Option<Vec<u8>> {
        let pos = ChunkPos { x: cx, z: cz, dim: self.dim };
        let mut g = self.lk();
        let inner = &mut *g;
        let shared_c;
        let c: &kwf::Chunk = if inner.edited.contains_key(&pos) {
            &inner.edited[&pos]
        } else {
            shared_c = self.cached(inner, pos, blocks, fallback)?;
            &shared_c
        };
        c.entries.iter().find_map(|e| match (e.tag, &e.payload) {
            (bedrock::TAG_BLOCK_ENTITY, Payload::Raw(v)) => Some(v.clone()),
            _ => None,
        })
    }

    /// チャンクのブロックエンティティを全部（無ければ空）。
    pub fn block_entities_in(&self, cx: i32, cz: i32, blocks: &Blocks, fallback: u32) -> Vec<nbt::Compound> {
        let pos = ChunkPos { x: cx, z: cz, dim: self.dim };
        let mut g = self.lk();
        let inner = &mut *g;
        let shared_c;
        let c: &kwf::Chunk = if inner.edited.contains_key(&pos) {
            &inner.edited[&pos]
        } else {
            match self.cached(inner, pos, blocks, fallback) {
                Some(x) => {
                    shared_c = x;
                    &shared_c
                }
                None => return vec![],
            }
        };
        c.entries
            .iter()
            .find_map(|e| match (e.tag, &e.payload) {
                (bedrock::TAG_BLOCK_ENTITY, Payload::Raw(v)) => Some(read_block_entities(v)),
                _ => None,
            })
            .unwrap_or_default()
    }

    /// ブロックエンティティを入れる・置き換える（None なら消す）。BDS と同じく x y z を持たせる。
    /// チャンクが無ければ false。
    pub fn set_block_entity(&self, p: [i32; 3], be: Option<nbt::Compound>, blocks: &Blocks, fallback: u32) -> bool {
        self.set_block_entities(vec![(p, be)], blocks, fallback) > 0
    }

    /// ブロックエンティティをまとめて書く（チャンクごとに 1 回だけ読み直して書く。写しも作らない）。書けた数を返す。
    pub fn set_block_entities(&self, items: Vec<([i32; 3], Option<nbt::Compound>)>, blocks: &Blocks, fallback: u32) -> usize {
        BE_GEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut by_chunk: HashMap<ChunkPos, Vec<([i32; 3], Option<nbt::Compound>)>> = HashMap::new();
        for (p, be) in items {
            by_chunk.entry(ChunkPos { x: p[0] >> 4, z: p[2] >> 4, dim: self.dim }).or_default().push((p, be));
        }
        let mut g = self.lk();
        let inner = &mut *g;
        let mut n = 0;
        for (pos, its) in by_chunk {
            if !inner.edited.contains_key(&pos) {
                let Some(c) = self.cached(inner, pos, blocks, fallback) else { continue };
                if !inner.edited.contains_key(&pos) {
                    inner.edited.insert(pos, (*c).clone());
                }
            }
            inner.cache.remove(&pos);
            let c = inner.edited.get_mut(&pos).unwrap();
            let idx = c.entries.iter().position(|e| e.tag == bedrock::TAG_BLOCK_ENTITY && matches!(e.payload, Payload::Raw(_)));
            // 生の並びのまま、置き換える位置のものだけ抜いて、新しいものを後ろへ（全部を読み直さない）
            let raw: &[u8] = match idx {
                Some(i) => match &c.entries[i].payload {
                    Payload::Raw(v) => v,
                    _ => &[],
                },
                None => &[],
            };
            let index = index_block_entities(raw);
            let parsed_all = index.iter().map(|x| x.1.end).max().unwrap_or(0) == raw.len();
            let mut changed = false;
            let mut drop_pos: std::collections::HashSet<[i32; 3]> = std::collections::HashSet::new();
            let mut add = Writer::new();
            for (p, be) in its {
                drop_pos.insert(p);
                if let Some(mut b) = be {
                    b.insert("x", nbt::Value::Int(p[0]));
                    b.insert("y", nbt::Value::Int(p[1]));
                    b.insert("z", nbt::Value::Int(p[2]));
                    nbt::write_root(&mut add, Enc::LittleEndian, "", &nbt::Value::Compound(b));
                    changed = true;
                }
                super::watch::note_be(self.dim, p);
                n += 1;
            }
            let mut w = Writer::new();
            for (q, range) in &index {
                if q.is_some_and(|q| drop_pos.contains(&q)) {
                    changed = true;
                    continue;
                }
                w.bytes(&raw[range.clone()]);
            }
            if !parsed_all {
                // 読めない後ろの部分は捨てる（これまでの読み直しと同じ。後ろへ足した物が読めなくならないように）
                changed = true;
            }
            if !changed {
                continue;
            }
            w.bytes(&add.into_inner());
            let bytes = w.into_inner();
            match (idx, bytes.is_empty()) {
                (Some(i), true) => {
                    c.entries.remove(i);
                }
                (Some(i), false) => c.entries[i].payload = Payload::Raw(bytes),
                (None, false) => c.entries.push(kwf::Entry { tag: bedrock::TAG_BLOCK_ENTITY, sub: None, payload: Payload::Raw(bytes) }),
                (None, true) => {}
            }
        }
        n
    }

    /// チャンクに、そのどれかのブロックが入っているか（サブチャンクの palette だけを見る。軽い）。
    /// チャンクが無ければ false。
    pub fn chunk_has_any(&self, cx: i32, cz: i32, rids: &std::collections::HashSet<u32>, blocks: &Blocks, fallback: u32) -> bool {
        let pos = ChunkPos { x: cx, z: cz, dim: self.dim };
        let mut g = self.lk();
        let inner = &mut *g;
        self.touch(inner, pos, blocks, fallback);
        let (rx, rz) = pos.region();
        let Some(table) = self.region(inner, (self.dim, rx, rz), blocks, fallback).ok().flatten().map(|r| r.rids.clone()) else { return false };
        let shared_c;
        let c: &kwf::Chunk = if inner.edited.contains_key(&pos) {
            &inner.edited[&pos]
        } else {
            match self.cached(inner, pos, blocks, fallback) {
                Some(x) => {
                    shared_c = x;
                    &shared_c
                }
                None => return false,
            }
        };
        c.entries.iter().any(|e| match &e.payload {
            Payload::Sub { layers, .. } => layers.first().is_some_and(|(_, _, pal)| pal.iter().any(|&s| table.get(s as usize).is_some_and(|h| rids.contains(h)))),
            _ => false,
        })
    }

    /// チャンクの中の、そのどれかのブロックの位置を全部（palette に無いサブチャンクは飛ばす）。チャンクが無ければ空。
    pub fn find_block_positions(&self, cx: i32, cz: i32, rids: &std::collections::HashSet<u32>, blocks: &Blocks, fallback: u32) -> Vec<[i32; 3]> {
        let pos = ChunkPos { x: cx, z: cz, dim: self.dim };
        let mut g = self.lk();
        let inner = &mut *g;
        self.touch(inner, pos, blocks, fallback);
        let (rx, rz) = pos.region();
        let Some(table) = self.region(inner, (self.dim, rx, rz), blocks, fallback).ok().flatten().map(|r| r.rids.clone()) else { return vec![] };
        let shared_c;
        let c: &kwf::Chunk = if inner.edited.contains_key(&pos) {
            &inner.edited[&pos]
        } else {
            match self.cached(inner, pos, blocks, fallback) {
                Some(x) => {
                    shared_c = x;
                    &shared_c
                }
                None => return vec![],
            }
        };
        let mut out = vec![];
        for e in &c.entries {
            let (Some(sy), Payload::Sub { layers, .. }) = (e.sub, &e.payload) else { continue };
            if e.tag != bedrock::TAG_SUBCHUNK {
                continue;
            }
            let Some((h, words, pal)) = layers.first() else { continue };
            let want: Vec<bool> = pal.iter().map(|&s| table.get(s as usize).is_some_and(|r| rids.contains(r))).collect();
            if !want.iter().any(|x| *x) {
                continue;
            }
            for idx in 0..4096usize {
                if want.get(palette_index(h >> 1, words, idx)).copied().unwrap_or(false) {
                    let (x, z, y) = ((idx >> 8) as i32, ((idx >> 4) & 15) as i32, (idx & 15) as i32);
                    out.push([cx * 16 + x, sy as i32 * 16 + y, cz * 16 + z]);
                }
            }
        }
        out
    }

    /// チャンクの 256 列（並びは (x & 15) * 16 + (z & 15)）それぞれで、stops が true になるいちばん上のブロックの y。
    /// 無い列は i16::MIN。サブチャンクを上から見て、palette に当たるものが無いサブチャンクは飛ばす（空の光の計算用）。
    /// チャンクが無ければ None。
    pub fn column_tops(&self, cx: i32, cz: i32, stops: &mut dyn FnMut(u32) -> bool, blocks: &Blocks, fallback: u32) -> Option<Box<[i16; 256]>> {
        let pos = ChunkPos { x: cx, z: cz, dim: self.dim };
        let mut g = self.lk();
        let inner = &mut *g;
        let c = self.chunk_arc(inner, pos, blocks, fallback)?;
        let (rx, rz) = pos.region();
        let table = self.region(inner, (self.dim, rx, rz), blocks, fallback).ok().flatten().map(|r| r.rids.clone())?;
        drop(g);
        let mut subs: Vec<(i32, &(u8, Vec<u32>, Vec<u32>))> = c
            .entries
            .iter()
            .filter(|e| e.tag == bedrock::TAG_SUBCHUNK)
            .filter_map(|e| match (e.sub, &e.payload) {
                (Some(sy), Payload::Sub { layers, .. }) => layers.first().map(|l| (sy as i32, l)),
                _ => None,
            })
            .collect();
        subs.sort_by_key(|s| -s.0);
        let mut out = Box::new([i16::MIN; 256]);
        let mut left = 256;
        for (sy, (h, words, pal)) in subs {
            let want: Vec<bool> = pal.iter().map(|&s| table.get(s as usize).is_some_and(|&r| stops(r))).collect();
            if !want.iter().any(|x| *x) {
                continue;
            }
            for (col, o) in out.iter_mut().enumerate() {
                if *o != i16::MIN {
                    continue;
                }
                for y in (0..16usize).rev() {
                    if want.get(palette_index(h >> 1, words, (col << 4) | y)).copied().unwrap_or(false) {
                        *o = (sy * 16 + y as i32) as i16;
                        left -= 1;
                        break;
                    }
                }
            }
            if left == 0 {
                break;
            }
        }
        Some(out)
    }

    /// チャンクの、サブチャンクを持たない記録（tag）の中身（エンティティの 0x32 など）。チャンクか記録が無ければ None。
    pub fn raw_record(&self, x: i32, z: i32, tag: u8, blocks: &Blocks, fallback: u32) -> Option<Vec<u8>> {
        let pos = ChunkPos { x, z, dim: self.dim };
        let mut g = self.lk();
        let inner = &mut *g;
        let shared_c;
        let c: &kwf::Chunk = if inner.edited.contains_key(&pos) {
            &inner.edited[&pos]
        } else {
            shared_c = self.cached(inner, pos, blocks, fallback)?;
            &shared_c
        };
        c.entries.iter().find_map(|e| match (&e.payload, e.sub) {
            (Payload::Raw(v), None) if e.tag == tag => Some(v.clone()),
            _ => None,
        })
    }

    /// KDS が作ったチャンクか（BDS だけが書く記録 0x3b〜0x40 が無い。backfill.rs と同じ見分け方）。チャンクが無ければ None
    pub fn made_by_kds(&self, x: i32, z: i32, blocks: &Blocks, fallback: u32) -> Option<bool> {
        let pos = ChunkPos { x, z, dim: self.dim };
        let mut g = self.lk();
        let inner = &mut *g;
        let shared_c;
        let c: &kwf::Chunk = if inner.edited.contains_key(&pos) {
            &inner.edited[&pos]
        } else {
            shared_c = self.cached(inner, pos, blocks, fallback)?;
            &shared_c
        };
        Some(super::backfill::made_by_kds(c))
    }

    /// 記録を入れる・置き換える（None か空なら消す）。チャンクが無ければ false。
    pub fn set_raw_record(&self, x: i32, z: i32, tag: u8, v: Option<Vec<u8>>, blocks: &Blocks, fallback: u32) -> bool {
        let pos = ChunkPos { x, z, dim: self.dim };
        let mut g = self.lk();
        let inner = &mut *g;
        let Some(mut c) = self.chunk(inner, pos, blocks, fallback) else { return false };
        let idx = c.entries.iter().position(|e| e.tag == tag && e.sub.is_none());
        match (idx, v.filter(|b| !b.is_empty())) {
            (Some(i), None) => {
                c.entries.remove(i);
            }
            (Some(i), Some(b)) => {
                if matches!(&c.entries[i].payload, Payload::Raw(o) if *o == b) {
                    return true; // 同じなら書かない
                }
                c.entries[i].payload = Payload::Raw(b)
            }
            (None, Some(b)) => c.entries.push(kwf::Entry { tag, sub: None, payload: Payload::Raw(b) }),
            (None, None) => return true,
        }
        inner.cache.remove(&pos);
        inner.edited.insert(pos, c);
        true
    }

    /// p から横 r・縦 h までの、want に当たるブロックのうち、いちばん近い物（ok で位置ごとに断れる）。palette に無いサブチャンクは中を見ない
    /// （モブが避けるブロック・踏みに行くカメの卵を探す。mobs/avoid.rs）
    #[allow(clippy::too_many_arguments)]
    pub fn nearest_block(&self, p: [i32; 3], r: i32, h: i32, want: &std::collections::HashSet<u32>, blocks: &Blocks, fallback: u32, mut ok: impl FnMut([i32; 3]) -> bool) -> Option<[i32; 3]> {
        let (lo, hi) = ([p[0] - r, p[1] - h, p[2] - r], [p[0] + r, p[1] + h, p[2] + r]);
        let mut best: Option<(i32, [i32; 3])> = None;
        let mut g = self.lk();
        let inner = &mut *g;
        for cx in (lo[0] >> 4)..=(hi[0] >> 4) {
            for cz in (lo[2] >> 4)..=(hi[2] >> 4) {
                let pos = ChunkPos { x: cx, z: cz, dim: self.dim };
                self.touch(inner, pos, blocks, fallback);
                let (rx, rz) = pos.region();
                let Ok(Some(reg)) = self.region(inner, (self.dim, rx, rz), blocks, fallback) else { continue };
                let rids = reg.rids.clone();
                let arc;
                let c: &kwf::Chunk = if inner.edited.contains_key(&pos) {
                    &inner.edited[&pos]
                } else {
                    match self.cached(inner, pos, blocks, fallback) {
                        Some(c) => {
                            arc = c;
                            &arc
                        }
                        None => continue,
                    }
                };
                for e in &c.entries {
                    let (Some(sy), Payload::Sub { layers, .. }) = (e.sub, &e.payload) else { continue };
                    let (y0, y1) = (sy as i32 * 16, sy as i32 * 16 + 15);
                    if e.tag != bedrock::TAG_SUBCHUNK || y1 < lo[1] || y0 > hi[1] {
                        continue;
                    }
                    let Some((hd, words, pal)) = layers.first() else { continue };
                    let hit: Vec<bool> = pal.iter().map(|&s| rids.get(s as usize).is_some_and(|r| want.contains(r))).collect();
                    if !hit.contains(&true) {
                        continue;
                    }
                    for x in lo[0].max(cx * 16)..=hi[0].min(cx * 16 + 15) {
                        for z in lo[2].max(cz * 16)..=hi[2].min(cz * 16 + 15) {
                            for y in lo[1].max(y0)..=hi[1].min(y1) {
                                let i = (((x & 15) as usize) << 8) | (((z & 15) as usize) << 4) | (y & 15) as usize;
                                if !hit.get(palette_index(hd >> 1, words, i)).copied().unwrap_or(false) {
                                    continue;
                                }
                                let d = (x - p[0]).pow(2) + (y - p[1]).pow(2) + (z - p[2]).pow(2);
                                if best.is_none_or(|b| d < b.0) && ok([x, y, z]) {
                                    best = Some((d, [x, y, z]));
                                }
                            }
                        }
                    }
                }
            }
        }
        best.map(|b| b.1)
    }

    /// 箱（min〜max、両端を含む）の中のブロックをまとめて読む（チャンクは 1 回ずつだけ読む。/fill・/clone 用）。
    /// 並びは ((x - min.x) * 奥行き + (z - min.z)) * 高さ + (y - min.y)。世界の外は空気。
    pub fn read_box(&self, min: [i32; 3], max: [i32; 3], blocks: &Blocks, air: u32, fallback: u32) -> Vec<u32> {
        let (sx, sy, sz) = ((max[0] - min[0] + 1) as usize, (max[1] - min[1] + 1) as usize, (max[2] - min[2] + 1) as usize);
        let mut out = vec![air; sx * sy * sz];
        let mut mapped: Vec<u32> = Vec::with_capacity(64);
        let mut g = self.lk();
        let inner = &mut *g;
        for cx in (min[0] >> 4)..=(max[0] >> 4) {
            for cz in (min[2] >> 4)..=(max[2] >> 4) {
                let pos = ChunkPos { x: cx, z: cz, dim: self.dim };
                self.touch(inner, pos, blocks, fallback);
                let (rx, rz) = pos.region();
                let Ok(Some(reg)) = self.region(inner, (self.dim, rx, rz), blocks, fallback) else { continue };
                let rids = reg.rids.clone();
                // 変えたチャンクは借りる・写しは Arc（clone しない）
                let shared_c;
                let c: &kwf::Chunk = if inner.edited.contains_key(&pos) {
                    &inner.edited[&pos]
                } else {
                    match self.cached(inner, pos, blocks, fallback) {
                        Some(c) => {
                            shared_c = c;
                            &shared_c
                        }
                        None => continue,
                    }
                };
                for e in &c.entries {
                    let (Some(sy_), Payload::Sub { layers, .. }) = (e.sub, &e.payload) else { continue };
                    if e.tag != bedrock::TAG_SUBCHUNK {
                        continue;
                    }
                    let (y0, y1) = ((sy_ as i32) * 16, (sy_ as i32) * 16 + 15);
                    if y1 < min[1] || y0 > max[1] {
                        continue;
                    }
                    let Some((h, words, pal)) = layers.first() else { continue };
                    // palette を先にブロックの番号へ（1 個ずつ 2 回引かない）。値は palette_index と同じ
                    mapped.clear();
                    mapped.extend(pal.iter().map(|&s| rids.get(s as usize).copied().unwrap_or(air)));
                    let bits = (h >> 1) as usize;
                    let (ya, yb) = (min[1].max(y0), max[1].min(y1));
                    for x in min[0].max(cx * 16)..=max[0].min(cx * 16 + 15) {
                        for z in min[2].max(cz * 16)..=max[2].min(cz * 16 + 15) {
                            let o0 = (((x - min[0]) as usize) * sz + (z - min[2]) as usize) * sy + (ya - min[1]) as usize;
                            let n = (yb - ya + 1) as usize;
                            let dst = &mut out[o0..o0 + n];
                            if bits == 0 {
                                dst.fill(mapped.first().copied().unwrap_or(air));
                                continue;
                            }
                            // y は続いた番号なので、語と位置を 1 つずつ進める（割り算は最初の 1 回だけ）
                            let per = 32 / bits;
                            let mask = (1u32 << bits) - 1;
                            let i0 = (((x & 15) as usize) << 8) | (((z & 15) as usize) << 4) | (ya & 15) as usize;
                            let (mut wi, mut k) = (i0 / per, i0 % per);
                            for d in dst.iter_mut() {
                                let w = words.get(wi).copied().unwrap_or(0);
                                let i = ((w >> (k * bits)) & mask) as usize;
                                *d = mapped.get(i).copied().unwrap_or(air);
                                k += 1;
                                if k == per {
                                    k = 0;
                                    wi += 1;
                                }
                            }
                        }
                    }
                }
            }
        }
        out
    }

    /// まとめて置き換える（layer 0）。サブチャンクごとに 1 回だけ詰め直す。置けた数を返す。
    /// リージョン・チャンクが無い所（切り出したワールドの外など）は、空のものを作る。作れなければ false。
    fn ensure_chunk(&self, inner: &mut Inner, pos: ChunkPos, blocks: &Blocks, fallback: u32) -> bool {
        let (rx, rz) = pos.region();
        if matches!(self.region(inner, (pos.dim, rx, rz), blocks, fallback), Ok(None)) {
            let path = kwf::region_path(&self.root, pos.dim, rx, rz);
            match Region::empty(&path) {
                Ok(region) => {
                    inner.regions.insert((pos.dim, rx, rz), Some(OpenRegion { region, rids: std::sync::Arc::new(vec![]), random: Default::default() }));
                }
                Err(_) => return false,
            }
        }
        if !inner.edited.contains_key(&pos) && self.cached(inner, pos, blocks, fallback).is_none() {
            // 版（41）と「出来上がり」（2）だけの空のチャンク
            let c = kwf::Chunk {
                entries: vec![
                    kwf::Entry { tag: bedrock::TAG_VERSION, sub: None, payload: Payload::Raw(vec![41]) },
                    kwf::Entry { tag: 0x36, sub: None, payload: Payload::Raw(2i32.to_le_bytes().to_vec()) },
                ],
            };
            inner.edited.insert(pos, c);
        }
        true
    }

    /// まだ作っていないチャンクへ書き込む前に、地形を作って入れる（12/13 資源4 (-25,110): コマンドなどの書き込みが先に来ると
    /// ensure_chunk が「出来上がり」の空のチャンクを作り、そのあと地形が作られず、まるごと空気になっていた）。
    /// 地形生成を使っていない次元・作れなかったときは何もしない（ensure_chunk が今までどおり空のチャンクを作る）。ロックの外で呼ぶ
    fn generate_missing(&self, pos: ChunkPos, blocks: &Blocks, fallback: u32) {
        if self.has_chunk(pos, blocks, fallback) {
            return;
        }
        crate::worldgen::server::generate_now_dim(self, pos.dim, blocks, fallback, pos.x, pos.z);
    }

    pub fn set_blocks(&self, changes: &[([i32; 3], u32)], blocks: &Blocks, air: u32, fallback: u32) -> usize {
        let mut by_chunk: HashMap<(i32, i32), Vec<([i32; 3], u32)>> = HashMap::new();
        for &(p, rid) in changes {
            if self.y_ok(p[1]) {
                by_chunk.entry((p[0] >> 4, p[2] >> 4)).or_default().push((p, rid));
            }
        }
        for &(cx, cz) in by_chunk.keys() {
            self.generate_missing(ChunkPos { x: cx, z: cz, dim: self.dim }, blocks, fallback);
        }
        let mut g = self.lk();
        let inner = &mut *g;
        let Some(air_nbt) = inner.by_hash.get(&air).cloned() else { return 0 };
        let mut done = 0;
        for ((cx, cz), list) in by_chunk {
            let pos = ChunkPos { x: cx, z: cz, dim: self.dim };
            if !self.ensure_chunk(inner, pos, blocks, fallback) {
                continue;
            }
            let Some(mut c) = self.chunk(inner, pos, blocks, fallback) else { continue };
            let states: Vec<Option<Vec<u8>>> = list.iter().map(|(_, rid)| inner.by_hash.get(rid).cloned()).collect();
            let (rx, rz) = pos.region();
            let Ok(Some(reg)) = self.region(inner, (self.dim, rx, rz), blocks, fallback) else { continue };
            let mut intern = |nbt: &[u8], h: u32| {
                let before = reg.region.states.list.len();
                let i = reg.region.states.intern(nbt);
                if reg.region.states.list.len() > before {
                    std::sync::Arc::make_mut(&mut reg.rids).push(h);
                }
                i
            };
            // サブチャンクごとに分ける
            let mut by_sub: HashMap<i8, Vec<(usize, u32)>> = HashMap::new();
            for (k, &(p, rid)) in list.iter().enumerate() {
                let Some(nbt) = &states[k] else { continue };
                let st = intern(nbt, rid);
                let i = (((p[0] & 15) as usize) << 8) | (((p[2] & 15) as usize) << 4) | (p[1] & 15) as usize;
                by_sub.entry((p[1] >> 4) as i8).or_default().push((i, st));
            }
            let mut olds: Vec<([i32; 3], u32, u32)> = vec![];
            for (sy, sets) in by_sub {
                let ei = match c.entries.iter().position(|e| e.tag == bedrock::TAG_SUBCHUNK && e.sub == Some(sy)) {
                    Some(i) => i,
                    None => {
                        let a = intern(&air_nbt, air);
                        c.entries.push(kwf::Entry { tag: bedrock::TAG_SUBCHUNK, sub: Some(sy), payload: Payload::Sub { version: 9, y: Some(sy), layers: vec![(0, vec![], vec![a])] } });
                        c.entries.len() - 1
                    }
                };
                let Payload::Sub { layers, .. } = &mut c.entries[ei].payload else { continue };
                if layers.is_empty() {
                    let a = intern(&air_nbt, air);
                    layers.push((0, vec![], vec![a]));
                }
                let (h, words, pal) = &mut layers[0];
                let bits = *h >> 1;
                let mut idx: Vec<u16> = (0..4096).map(|i| palette_index(bits, words, i) as u16).collect();
                for (i, st) in sets {
                    let pi = match pal.iter().position(|&s| s == st) {
                        Some(i) => i,
                        None => {
                            pal.push(st);
                            pal.len() - 1
                        }
                    };
                    if idx[i] as usize != pi {
                        let old = pal.get(idx[i] as usize).copied().unwrap_or(st);
                        let q = [cx * 16 + (i >> 8) as i32, sy as i32 * 16 + (i & 15) as i32, cz * 16 + ((i >> 4) & 15) as i32];
                        olds.push((q, old, st));
                    }
                    idx[i] = pi as u16;
                    done += 1;
                }
                // 使わなくなった palette を詰める
                let mut used = vec![false; pal.len()];
                for &v in &idx {
                    used[v as usize] = true;
                }
                if used.iter().any(|u| !u) {
                    let mut remap = vec![0u16; pal.len()];
                    let mut np = vec![];
                    for (k, &s) in pal.iter().enumerate() {
                        if used[k] {
                            remap[k] = np.len() as u16;
                            np.push(s);
                        }
                    }
                    for v in idx.iter_mut() {
                        *v = remap[*v as usize];
                    }
                    *pal = np;
                }
                let nb = bits_for(pal.len());
                *h = nb << 1;
                *words = pack(nb, &idx);
            }
            // 写し（cache）を消す。残すと、保存で edited から外れたあとに古い写しを読んでしまう
            inner.cache.remove(&pos);
            inner.edited.insert(pos, c);
            // ボーダーの柱の控えも（/fill などで置いた・消した直後の数秒、壁が古いままだった）
            self.border.drop_chunk((self.dim, cx, cz));
            // 変わった位置を積む（ブロックの更新へ）
            let mut old_of: HashMap<[i32; 3], u32> = HashMap::new();
            if let Ok(Some(reg)) = self.region(inner, (self.dim, rx, rz), blocks, fallback) {
                let rids = reg.rids.clone();
                for (q, old, new) in olds {
                    let (o, n) = (rids.get(old as usize).copied().unwrap_or(air), rids.get(new as usize).copied().unwrap_or(air));
                    old_of.entry(q).or_insert(o);
                    let di = dim_idx(self.dim);
                    if o != n {
                        note_recent(inner, self.dim, q, o, n);
                    }
                    if o != n && inner.changes[di].len() < MAX_CHANGES {
                        inner.changes[di].push(Change { pos: q, old: o, layer: 0 });
                    }
                }
            }
            for &(p, rid) in &list {
                super::watch::note(self.dim, p, old_of.get(&p).copied().unwrap_or(rid), rid);
            }
        }
        done
    }

    /// ハッシュからブロックの名前と状態（ディスクの NBT を文字にしたもの）。
    pub fn describe(&self, h: u32) -> String {
        let g = self.lk();
        match g.by_hash.get(&h).and_then(|b| nbt::read_compound(&mut Reader::new(b), Enc::LittleEndian).ok()) {
            Some(c) => format!("{} {:?}", c.str("name").unwrap_or("?"), c.compound("states").map(|s| s.0.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>())),
            None => format!("不明 {h}"),
        }
    }

    /// 変えたチャンクの数。
    pub fn dirty(&self) -> usize {
        self.lk().edited.len()
    }

    /// 変えたチャンクをリージョンへ書く（リージョンごとに一時ファイル→fsync→名前の付け替え）。
    /// 変えたチャンクをリージョンへ書く。
    /// 錠の中では写しを取るだけにして、圧縮・書き込み・fsync は錠の外で行う（本体の tick を止めない）。
    /// 書いている間に変わったチャンクは edited に残し（次の保存で書く）、状態表が増えたリージョンは前のファイルの見方のまま残す。
    /// メモリの見積もり（KARO_PERF_STATS）: 写しの数・写しのバイト・変えた/作ったチャンクの数・そのバイト・開いたリージョンの数
    pub fn mem_stats(&self) -> (usize, usize, usize, usize, usize) {
        let g = self.lk();
        let eb: usize = g.edited.values().map(chunk_bytes).sum();
        (g.cache.len(), g.cache.bytes, g.edited.len(), eb, g.regions.len())
    }

    pub fn save(&self) -> std::io::Result<usize> {
        // 保存は 1 つずつ（30 秒ごとの保存と /save・止めるときが重ならないように）
        static SAVING: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _one = SAVING.lock().unwrap_or_else(|e| e.into_inner());
        type Job = ((i32, i32, i32), kwf::RegionSnap, Vec<(ChunkPos, std::sync::Arc<kwf::Chunk>)>);
        let mut jobs: Vec<Job> = vec![];
        let between = between_rounds();
        let t0 = std::time::Instant::now();
        {
            let g = self.lk();
            let mut by_region: HashMap<(i32, i32, i32), Vec<ChunkPos>> = HashMap::new();
            for p in g.edited.keys() {
                by_region.entry((p.dim, p.region().0, p.region().1)).or_default().push(*p);
            }
            for (key, list) in by_region {
                let Some(Some(open)) = g.regions.get(&key) else { continue };
                let snap = open.region.snapshot()?;
                let chunks: Vec<(ChunkPos, std::sync::Arc<kwf::Chunk>)> = list.iter().map(|p| (*p, g.edited.get_arc(p).unwrap().clone())).collect();
                jobs.push((key, snap, chunks));
            }
        }
        drop(between);
        let t_snap = t0.elapsed();
        // 書いて、新しいファイルを開くところまで錠の外で
        // 試験用（KARO_TEST_CRASH_IN_SAVE=n）: n 個目のリージョンを書いている途中で落ちる・journal なら一覧を書いたあとで落ちる
        let crash = std::env::var("KARO_TEST_CRASH_IN_SAVE").unwrap_or_default();
        let crash_at: Option<usize> = crash.parse().ok();
        if crash == "journal" {
            kwf::CRASH_AFTER_JOURNAL.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        // 1. 全部を pending に書く（錠の外）
        let mut staged: Vec<(Job, PathBuf)> = vec![];
        let mut failed = None;
        for (k, (key, snap, chunks)) in jobs.into_iter().enumerate() {
            if crash_at == Some(k + 1) {
                eprintln!("試験: 保存の {} 個目のリージョンで落ちる", k + 1);
                kwf::CRASH_MID_WRITE.store(true, std::sync::atomic::Ordering::SeqCst);
            }
            let path = kwf::region_path(&self.root, key.0, key.1, key.2);
            let refs: Vec<(ChunkPos, &kwf::Chunk)> = chunks.iter().map(|(p, c)| (*p, &**c)).collect();
            match snap.build(&path, &refs).and_then(|out| kwf::stage_region(&path, &out)) {
                Ok(()) => staged.push(((key, snap, chunks), path)),
                Err(e) => {
                    failed = Some(e);
                    break;
                }
            }
        }
        // 2〜4. まとめて入れ替える（1 つでも書けなかったら全部やめる: ディスクが一杯など。変えたチャンクは残り、次の保存で書く）
        let paths: Vec<PathBuf> = staged.iter().map(|(_, p)| p.clone()).collect();
        if failed.is_none() {
            if let Err(e) = kwf::commit_regions(&self.root, &paths) {
                failed = Some(e);
            }
        } else {
            kwf::unstage(&paths);
            staged.clear();
        }
        let mut written: Vec<(Job, kwf::Region)> = vec![];
        if failed.is_none() {
            for (job, path) in staged {
                match kwf::Region::open(&path) {
                    Ok(r) => written.push((job, r)),
                    Err(e) => {
                        failed = Some(e);
                        break;
                    }
                }
            }
        }
        let mut n = 0;
        let t1 = std::time::Instant::now();
        {
            let mut g = self.lk();
            let inner = &mut *g;
            for ((key, snap, chunks), region) in written {
                let same = matches!(inner.regions.get(&key), Some(Some(o)) if o.region.states.list.len() == snap.states_len);
                if !same {
                    continue;
                }
                if let Some(Some(o)) = inner.regions.get_mut(&key) {
                    o.region = region;
                }
                for (p, c) in chunks {
                    if inner.edited.get_arc(&p).is_some_and(|a| std::sync::Arc::ptr_eq(a, &c)) {
                        inner.edited.remove(&p);
                        n += 1;
                    }
                }
            }
        }
        let t_swap = t1.elapsed();
        if t_snap.as_millis() + t_swap.as_millis() >= 20 {
            eprintln!("保存: 錠の中 写し {t_snap:?}・入れ替え {t_swap:?}");
        }
        match failed {
            Some(e) => Err(e),
            None => Ok(n),
        }
    }

    /// その列でいちばん上の空気でないブロックの y（無ければ None）。
    pub fn top_y(&self, x: i32, z: i32, blocks: &Blocks, air: u32, fallback: u32) -> Option<i32> {
        { let (lo, hi) = super::terrain_gen::y_range(self.dim); lo..hi }.rev().find(|&y| self.block_at([x, y, z], blocks, air, fallback).is_some_and(|r| r != air))
    }
}

/// チャンクに moving_block（ピストンで動いている途中のブロック）が入っているか（palette だけを見る）
fn has_moving(c: &kwf::Chunk, rids: &[u32]) -> bool {
    let Some(m) = super::watch::moving_rid() else { return false };
    c.entries.iter().any(|e| match &e.payload {
        Payload::Sub { layers, .. } => layers.first().is_some_and(|(_, _, pal)| pal.iter().any(|&s| rids.get(s as usize) == Some(&m))),
        _ => false,
    })
}

/// 本体の 1 周（届いた操作を扱う〜 tick を進める）の間だけ持つ錠。保存の写し（save）は、周と周の間に取る。
/// 前は周の途中でも写しを取っていた。赤石は「中身の記録」をその場で、「ブロック」を tick の終わりに書くので、その間に取ると、
/// 片方だけ新しい写しになる（12/24 の測定: 動かしながら保存した入れ物 22 個のうち 21 個が、中身は着いたあと・ブロックは途中）。
/// 保存のあとに異常終了すると、そのまま残る
static ROUND: std::sync::Mutex<()> = std::sync::Mutex::new(());
thread_local!(static IN_ROUND: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });

pub struct Round {
    _g: std::sync::MutexGuard<'static, ()>,
}

impl Drop for Round {
    fn drop(&mut self) {
        IN_ROUND.with(|c| c.set(false));
    }
}

/// 1 周を始める（main）。落とすと終わる
pub fn round() -> Round {
    let g = ROUND.lock().unwrap_or_else(|e| e.into_inner());
    IN_ROUND.with(|c| c.set(true));
    Round { _g: g }
}

/// 周の切れ目を待つ。自分が周の中（/save などのコマンド）なら待たない。
/// 2 秒たっても切れ目が無ければ、待つのをやめて写しを取る（tick が重いときに保存できなくなるほうが困る）
fn between_rounds() -> Option<std::sync::MutexGuard<'static, ()>> {
    if IN_ROUND.with(|c| c.get()) {
        return None;
    }
    let t = std::time::Instant::now();
    loop {
        match ROUND.try_lock() {
            Ok(g) => return Some(g),
            Err(std::sync::TryLockError::Poisoned(e)) => return Some(e.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) if t.elapsed().as_secs() >= 2 => return None,
            Err(std::sync::TryLockError::WouldBlock) => std::thread::sleep(std::time::Duration::from_micros(200)),
        }
    }
}

/// BlockEntity 記録（LittleEndian NBT が並んだもの）を読む。読めない所で止める。
pub fn read_block_entities(b: &[u8]) -> Vec<nbt::Compound> {
    let mut r = Reader::new(b);
    let mut out = vec![];
    while r.remaining() > 0 {
        match nbt::read_root(&mut r, Enc::LittleEndian) {
            Ok((_, nbt::Value::Compound(c))) => out.push(c),
            _ => break,
        }
    }
    out
}

/// ブロックエンティティの生の並びを、読まずに区切る（位置 x y z と、その 1 つのバイトの範囲）。
/// 壊れた所から後ろは区切らない（範囲の終わりが全体の長さに届かない）。
/// ブロック・ブロックエンティティを書き換えるたびに増える番号（スクリプトが入れ物を読むときの写しを捨てる目印。
/// 12/13 Earth: アドオンが入れ物を 1 マスずつ読むたびにチャンクのブロックエンティティを全部読み直し、tick が 55 ms になった）
pub static BE_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn index_block_entities(b: &[u8]) -> Vec<(Option<[i32; 3]>, std::ops::Range<usize>)> {
    let mut out = vec![];
    let mut i = 0usize;
    while i < b.len() {
        let start = i;
        let Some(pos) = skip_root(b, &mut i) else { break };
        out.push((pos, start..i));
    }
    out
}

fn rd<const N: usize>(b: &[u8], i: &mut usize) -> Option<[u8; N]> {
    let v: [u8; N] = b.get(*i..*i + N)?.try_into().ok()?;
    *i += N;
    Some(v)
}

/// ルートの複合タグ 1 つを飛ばす。中のいちばん上の Int の x y z を返す
fn skip_root(b: &[u8], i: &mut usize) -> Option<Option<[i32; 3]>> {
    let [tag] = rd::<1>(b, i)?;
    if tag != 10 {
        return None;
    }
    let n = u16::from_le_bytes(rd::<2>(b, i)?) as usize;
    *i = i.checked_add(n).filter(|&e| e <= b.len())?;
    let mut xyz = [None; 3];
    loop {
        let [t] = rd::<1>(b, i)?;
        if t == 0 {
            break;
        }
        let n = u16::from_le_bytes(rd::<2>(b, i)?) as usize;
        let name = b.get(*i..*i + n)?;
        *i += n;
        if t == 3 && n == 1 && matches!(name[0], b'x' | b'y' | b'z') {
            let v = i32::from_le_bytes(rd::<4>(b, i)?);
            xyz[(name[0] - b'x') as usize] = Some(v);
        } else {
            skip_payload(b, i, t, 0)?;
        }
    }
    Some(match xyz {
        [Some(x), Some(y), Some(z)] => Some([x, y, z]),
        _ => None,
    })
}

fn skip_payload(b: &[u8], i: &mut usize, tag: u8, depth: usize) -> Option<()> {
    if depth > 512 {
        return None;
    }
    let adv = |n: usize, i: &mut usize| -> Option<()> {
        *i = i.checked_add(n).filter(|&e| e <= b.len())?;
        Some(())
    };
    match tag {
        1 => adv(1, i),
        2 => adv(2, i),
        3 | 5 => adv(4, i),
        4 | 6 => adv(8, i),
        7 => {
            let n = i32::from_le_bytes(rd::<4>(b, i)?).max(0) as usize;
            adv(n, i)
        }
        8 => {
            let n = u16::from_le_bytes(rd::<2>(b, i)?) as usize;
            adv(n, i)
        }
        9 => {
            let [t] = rd::<1>(b, i)?;
            let n = i32::from_le_bytes(rd::<4>(b, i)?).max(0);
            for _ in 0..n {
                skip_payload(b, i, t, depth + 1)?;
            }
            Some(())
        }
        10 => loop {
            let [t] = rd::<1>(b, i)?;
            if t == 0 {
                return Some(());
            }
            let n = u16::from_le_bytes(rd::<2>(b, i)?) as usize;
            adv(n, i)?;
            skip_payload(b, i, t, depth + 1)?;
        },
        11 => {
            let n = i32::from_le_bytes(rd::<4>(b, i)?).max(0) as usize;
            adv(n.checked_mul(4)?, i)
        }
        12 => {
            let n = i32::from_le_bytes(rd::<4>(b, i)?).max(0) as usize;
            adv(n.checked_mul(8)?, i)
        }
        _ => None,
    }
}

/// 1 つのレイヤーの 1 か所を palette の st にする。前の st を返す。
/// 幅に収まればそのビットだけ書き、収まらなければ詰め直す（使わなくなった palette も捨てる）。
fn set_in_layer(l: &mut (u8, Vec<u32>, Vec<u32>), i: usize, st: u32) -> u32 {
    let (h, words, pal) = l;
    let bits = *h >> 1;
    let old_pi = palette_index(bits, words, i);
    let old = pal.get(old_pi).copied().unwrap_or(st);
    let pi = match pal.iter().position(|&s| s == st) {
        Some(x) => x,
        None => {
            pal.push(st);
            pal.len() - 1
        }
    };
    if pi == old_pi {
        return old;
    }
    if bits > 0 && pi < (1usize << bits) && words.len() == bedrock::word_count(bits) {
        let per = 32 / bits as usize;
        let sh = (i % per) * bits as usize;
        let mask = ((1u32 << bits) - 1) << sh;
        let w = &mut words[i / per];
        *w = (*w & !mask) | ((pi as u32) << sh);
        return old;
    }
    let mut idx: Vec<u16> = (0..4096).map(|k| palette_index(bits, words, k) as u16).collect();
    idx[i] = pi as u16;
    let mut used = vec![false; pal.len()];
    for &v in &idx {
        if let Some(u) = used.get_mut(v as usize) {
            *u = true;
        }
    }
    if used.iter().any(|u| !u) {
        let mut remap = vec![0u16; pal.len()];
        let mut np = vec![];
        for (k, &s) in pal.iter().enumerate() {
            if used[k] {
                remap[k] = np.len() as u16;
                np.push(s);
            }
        }
        for v in idx.iter_mut() {
            *v = remap.get(*v as usize).copied().unwrap_or(0);
        }
        *pal = np;
    }
    let nb = bits_for(pal.len());
    *h = nb << 1;
    *words = pack(nb, &idx);
    old
}

fn bits_for(n: usize) -> u8 {
    for b in [0u8, 1, 2, 3, 4, 5, 6, 8, 16] {
        if n <= (1usize << b) {
            return b;
        }
    }
    16
}

fn pack(bits: u8, idx: &[u16]) -> Vec<u32> {
    if bits == 0 {
        return vec![];
    }
    let per = 32 / bits as usize;
    let mut w = vec![0u32; bedrock::word_count(bits)];
    for (i, &v) in idx.iter().enumerate() {
        w[i / per] |= (v as u32) << ((i % per) * bits as usize);
    }
    w
}

/// チャンク c の、(dx, dz) と反対の向きの縁にある鉱石のうち、向かい（新しいチャンクの中の位置）が開いている物を found へ（c の中の位置）
fn seam_ores(c: &kwf::Chunk, rids: &[u32], (dx, dz): (i32, i32), ore: &HashMap<u32, u32>, open: impl Fn([i32; 3]) -> bool, mut found: impl FnMut([i32; 3])) {
    for e in &c.entries {
        let (Some(sy), Payload::Sub { layers, .. }) = (e.sub, &e.payload) else { continue };
        let Some((h, words, pal)) = layers.first() else { continue };
        let is: Vec<bool> = pal.iter().map(|&s| rids.get(s as usize).is_some_and(|r| ore.contains_key(r))).collect();
        if !is.contains(&true) {
            continue;
        }
        for k in 0..16 {
            // c の縁の列と、その向かいの列
            let (x, z) = match (dx, dz) {
                (1, _) => (0, k),
                (-1, _) => (15, k),
                (_, 1) => (k, 0),
                _ => (k, 15),
            };
            for ly in 0..16 {
                let i = palette_index(h >> 1, words, (x as usize) << 8 | (z as usize) << 4 | ly as usize);
                let y = sy as i32 * 16 + ly;
                if is.get(i).copied().unwrap_or(false) && open([(x - dx) & 15, y, (z - dz) & 15]) {
                    found([x, y, z]);
                }
            }
        }
    }
}

/// 借りたチャンク（中身・状態の番号 → ハッシュの表）
type Borrowed = (std::sync::Arc<kwf::Chunk>, std::sync::Arc<Vec<u32>>);

/// チャンクの中の 1 マス（1 層目）。サブチャンクが無ければ空気
fn cell_of(c: &kwf::Chunk, rids: &[u32], air: u32, p: [i32; 3]) -> Option<u32> {
    let sy = (p[1] >> 4) as i8;
    for e in &c.entries {
        if e.sub != Some(sy) {
            continue;
        }
        if let Payload::Sub { layers, .. } = &e.payload {
            let (h, words, pal) = layers.first()?;
            let idx = (((p[0] & 15) as usize) << 8) | (((p[2] & 15) as usize) << 4) | (p[1] & 15) as usize;
            let i = palette_index(h >> 1, words, idx);
            return pal.get(i).and_then(|&s| rids.get(s as usize)).copied();
        }
    }
    Some(air)
}

pub(crate) fn palette_index(bits: u8, words: &[u32], i: usize) -> usize {
    if bits == 0 {
        return 0;
    }
    let per = 32 / bits as usize;
    let w = words.get(i / per).copied().unwrap_or(0);
    ((w >> ((i % per) * bits as usize)) & ((1u32 << bits) - 1)) as usize
}

/// KWF のチャンク → LevelChunk の中身（サブチャンク・バイオーム・ブロックエンティティ）。
pub fn encode_network(c: &kwf::Chunk, rids: &[u32], air: u32, dim: i32) -> NetChunk {
    encode_network_x(c, rids, air, dim, None)
}

/// encode_network と同じ。edge があればアンチ X-ray で鉱石を隠す（xray.rs）
pub fn encode_network_x(c: &kwf::Chunk, rids: &[u32], air: u32, dim: i32, edge: Option<&mut dyn FnMut(i32, i32, i32) -> bool>) -> NetChunk {
    encode_parts(c, rids, air, dim, edge, None).full(air)
}

impl NetParts {
    /// 全部送り（LevelChunk に中身を全部入れる）の形
    pub fn full(&self, air: u32) -> NetChunk {
    let p = self;
    let mut w = Writer::new();
    for (i, s) in p.subs.iter().take(p.count).enumerate() {
        match s {
            Some(b) => {
                w.bytes(b);
            }
            None => {
                // 空のサブチャンク（空気 1 色）
                w.u8(9).u8(1).i8((i as i32 + p.min_sub) as i8).u8(1).vari32(air as i32);
            }
        }
    }
    w.bytes(&p.biomes);
    for (_, be) in &p.block_entities {
        w.bytes(be);
    }
    NetChunk { payload: w.into_inner(), sub_count: p.count as u32 }
    }

    /// biomes の終わりの「縁」（ボーダーの柱）を入れ替える
    pub fn set_border(&mut self, cols: Option<&super::border::Cols>) {
        self.biomes.truncate(self.biomes.len().saturating_sub(self.border));
        let t = super::border::tail(cols);
        self.border = t.len();
        self.biomes.extend_from_slice(&t);
    }
}

/// 要求方式（LevelChunk に枠だけ・中身は SubChunkRequest に SubChunk で返す。BDS 1.26.66 と同じ）で送るための、分けた形。12/8
pub struct NetParts {
    /// いちばん下のサブチャンクの番号（地上 -4）
    pub min_sub: i32,
    /// サブチャンクの層（9・層の数・y・層…）。データが無い・空気だけなら None
    pub subs: Vec<Option<Vec<u8>>>,
    /// 中身のあるいちばん上のサブチャンクの次（BDS の SubChunkLimit・全部送りの sub_count）
    pub count: usize,
    /// バイオーム + 縁（LevelChunk の中身）
    pub biomes: Vec<u8>,
    /// biomes の終わりのうち、縁（ボーダーの柱の数 1 バイト + 柱）の長さ
    pub border: usize,
    /// ブロックエンティティ（y・ネットワークの NBT）
    pub block_entities: Vec<(i32, Vec<u8>)>,
    /// 列（z*16+x）ごとの「数えるブロックのいちばん上の y + 1」。[0] 光（高さの地図）・[1] 描画。無ければ世界のいちばん下
    pub tops: Option<Box<[[i32; 256]; 2]>>,
}

/// ブロックの数え方: bit0 = 光の高さの地図に数える・bit1 = 描画の高さの地図に数える
pub type TopClass<'a> = &'a dyn Fn(u32) -> u8;

/// 実体が無いと実機で見えない（透明）・開けないブロック。BDS は置いたときに実体を作って保存する（BDS 1.26.70.3 の setblock で撮った
/// {id EnderChest}。blocks/place.rs の first_shown・new_block_entity）。KDS は 12/20 まで置いたときに送るだけで保存しておらず、
/// チャンクを送り直すと実体が無くなり、エンダーチェストが透明で開かなくなった（12/20 運営「エンチェスが時々透明になる。開けもしない」）
pub const SHOWN_BE: &[(&str, &str)] = &[
    ("minecraft:ender_chest", "EnderChest"),
    ("minecraft:bell", "Bell"),
    // 12/20 かろん「それらも直しておいて」: 置いたときに見た目だけ送り保存していなかった物（blocks/place.rs の first_shown）を全部
    ("minecraft:beacon", "Beacon"),
    ("minecraft:campfire", "Campfire"),
    ("minecraft:soul_campfire", "Campfire"),
    ("minecraft:cauldron", "Cauldron"),
    ("minecraft:chiseled_bookshelf", "ChiseledBookshelf"),
    ("minecraft:conduit", "Conduit"),
    ("minecraft:decorated_pot", "DecoratedPot"),
    ("minecraft:enchanting_table", "EnchantTable"),
    ("minecraft:flower_pot", "FlowerPot"),
    ("minecraft:lectern", "Lectern"),
    ("minecraft:lodestone", "Lodestone"),
    ("minecraft:jukebox", "Jukebox"),
    ("minecraft:mob_spawner", "MobSpawner"),
    ("minecraft:piston", "PistonArm"),
    ("minecraft:sticky_piston", "PistonArm"),
];

/// SHOWN_BE のブロックの名前 → 実体の id（棚 *_shelf は種類が多いので名前の終わりで見る）
pub fn shown_be_id(name: &str) -> Option<&'static str> {
    if name.strip_prefix("minecraft:").is_some_and(|r| !r.contains(':') && r.ends_with("_shelf")) {
        return Some("Shelf");
    }
    SHOWN_BE.iter().find(|(n, _)| *n == name).map(|(_, id)| *id)
}

/// 保存する・送るときの実体の既定の中身（blocks/place.rs の first_shown の最後の姿。BDS 1.26.70.3 で測った細かい値つき）。
/// name は "minecraft:" つきでもなしでもよい
pub fn shown_be_compound(name: &str) -> Option<nbt::Compound> {
    let full = if name.contains(':') { name.to_string() } else { format!("minecraft:{name}") };
    let id = shown_be_id(&full)?;
    let mut c = crate::game::blocks::place::first_shown(full.trim_start_matches("minecraft:")).pop().unwrap_or_default();
    c.0.retain(|(k, _)| k != "BlockEntityVersion");
    c.insert("id", nbt::Value::String(id.into()));
    if c.get("isMovable").is_none() {
        c.insert("isMovable", nbt::Value::Byte(1));
    }
    Some(c)
}

/// 送るときの見た目の実体（ネットワークの NBT）。name はブロックの名前
pub fn shown_be_nbt(name: &str, p: [i32; 3]) -> Vec<u8> {
    let mut c = shown_be_compound(name).unwrap_or_default();
    c.insert("BlockEntityVersion", nbt::Value::Int(0));
    c.insert("x", nbt::Value::Int(p[0]));
    c.insert("y", nbt::Value::Int(p[1]));
    c.insert("z", nbt::Value::Int(p[2]));
    let mut w = Writer::new();
    nbt::write_root(&mut w, Enc::Network, "", &nbt::Value::Compound(c));
    w.into_inner()
}

/// チャンクの中の SHOWN_BE のブロックのうち、保存した実体が無い所の見た目の実体（y・ネットワークの NBT）。
/// パレットに入っていないサブチャンクは中を見ない（ほとんどのチャンクは何もしない）
pub fn missing_shown_bes(c: &kwf::Chunk, rids: &[u32], blocks: &Blocks, pos: ChunkPos) -> Vec<(i32, Vec<u8>)> {
    let want = |pal_i: u32| -> Option<&str> { rids.get(pal_i as usize).and_then(|&r| blocks.by_hash(r)).filter(|b| shown_be_id(&b.name).is_some()).map(|b| b.name.as_str()) };
    let mut found: Vec<([i32; 3], &str)> = vec![];
    for e in &c.entries {
        let (Some(sy), Payload::Sub { layers, .. }) = (e.sub, &e.payload) else { continue };
        if e.tag != bedrock::TAG_SUBCHUNK {
            continue;
        }
        let Some((h, words, pal)) = layers.first() else { continue };
        let ids: Vec<Option<&str>> = pal.iter().map(|&p| want(p)).collect();
        if ids.iter().all(Option::is_none) {
            continue;
        }
        let bits = (h >> 1) as usize;
        for i in 0..4096usize {
            let v = if bits == 0 {
                0
            } else {
                let per = 32 / bits;
                let word = words.get(i / per).copied().unwrap_or(0);
                ((word >> ((i % per) * bits) as u32) & ((1u32 << bits) - 1)) as usize
            };
            if let Some(Some(id)) = ids.get(v) {
                let (x, z, y) = ((i >> 8) as i32, ((i >> 4) & 15) as i32, (i & 15) as i32);
                found.push(([pos.x * 16 + x, sy as i8 as i32 * 16 + y, pos.z * 16 + z], id));
            }
        }
    }
    if found.is_empty() {
        return vec![];
    }
    let have: std::collections::HashSet<[i32; 3]> = c
        .entries
        .iter()
        .filter_map(|e| match (e.tag, &e.payload) {
            (bedrock::TAG_BLOCK_ENTITY, Payload::Raw(v)) => Some(index_block_entities(v)),
            _ => None,
        })
        .flatten()
        .filter_map(|(p, _)| p)
        .collect();
    found
        .into_iter()
        .filter(|(p, _)| !have.contains(p))
        .map(|(p, name)| {
            super::watch::lamp_bare(pos.dim, p, name);
            (p[1], shown_be_nbt(name, p))
        })
        .collect()
}

/// いつも水の中のブロック（昆布・海草）の network hash と、水源の network hash（KwfWorld::open で作る）
static WET: std::sync::OnceLock<(std::collections::HashSet<u32>, u32)> = std::sync::OnceLock::new();

pub fn init_wet(blocks: &Blocks) {
    WET.get_or_init(|| {
        let set = blocks.states.iter().filter(|s| matches!(s.name.as_str(), "minecraft:kelp" | "minecraft:seagrass")).map(|s| s.network_hash).collect();
        let water = blocks.default_of("minecraft:water").map(|s| s.network_hash).unwrap_or(0);
        (set, water)
    });
}

/// 層の 4096 マスの network hash（並びは x・z・y）
fn layer_cells(h: u8, words: &[u32], prids: &[u32], air: u32) -> Vec<u32> {
    let bits = (h >> 1) as usize;
    if bits == 0 {
        return vec![prids.first().copied().unwrap_or(air); 4096];
    }
    let per = 32 / bits;
    let mask = (1u32 << bits) - 1;
    (0..4096).map(|i| {
        let word = words.get(i / per).copied().unwrap_or(0);
        let v = (word >> ((i % per) * bits) as u32) & mask;
        prids.get(v as usize).copied().unwrap_or(air)
    }).collect()
}

/// 昆布・海草の 2 層目の水: 1 層目が昆布・海草で 2 層目が空のマスに水源を入れた 2 層目（入れる所が無ければ None）。
/// 統合版のクライアントは、2 層目に水の無い昆布を水の外として描き（水中にボタンを置いたときの空気の膜の見え方）、泳げない。
/// サーバーはこのマスを水源として扱っている（ticking::Tk::liquid の always_wet・息の判定）ので、送る形をそれに合わせる。
/// BDS が保存した昆布は 2 層目に水源を持つ（12/21 Earth の 8178〜8190,-684〜-672: BDS のころの昆布 39 マスは全部 water、
/// 空だったのは KDS で伸びた 14 マスだけ）。12/14〜12/21 の KDS は伸びた昆布の 2 層目を空のまま保存していた。
fn wet_layer(layers: &[(u8, Vec<u32>, Vec<u32>)], rids: &[u32], air: u32) -> Option<Vec<u32>> {
    let (set, water) = WET.get()?;
    let (h0, w0, p0) = layers.first()?;
    let prids0: Vec<u32> = p0.iter().map(|&p| rids.get(p as usize).copied().unwrap_or(air)).collect();
    if !prids0.iter().any(|r| set.contains(r)) {
        return None;
    }
    let l0 = layer_cells(*h0, w0, &prids0, air);
    let mut l1 = match layers.get(1) {
        Some((h1, w1, p1)) => {
            let prids1: Vec<u32> = p1.iter().map(|&p| rids.get(p as usize).copied().unwrap_or(air)).collect();
            layer_cells(*h1, w1, &prids1, air)
        }
        None => vec![air; 4096],
    };
    let mut changed = false;
    for (a, b) in l0.iter().zip(l1.iter_mut()) {
        if *b == air && set.contains(a) {
            *b = *water;
            changed = true;
        }
    }
    changed.then_some(l1)
}

/// 層を palette つきで書く（network の形: 頭 (bits<<1)|1・語・palette の数・palette）
fn write_layer(w: &mut Writer, cells: &[u32]) {
    let mut pal: Vec<u32> = vec![];
    let mut idx: Vec<u32> = Vec::with_capacity(cells.len());
    let mut map: HashMap<u32, u32> = HashMap::new();
    for &r in cells {
        let i = *map.entry(r).or_insert_with(|| {
            pal.push(r);
            (pal.len() - 1) as u32
        });
        idx.push(i);
    }
    if pal.len() == 1 {
        w.u8(1);
        w.vari32(pal[0] as i32);
        return;
    }
    let need = 32 - ((pal.len() - 1) as u32).leading_zeros();
    let bits = [1u32, 2, 3, 4, 5, 6, 8, 16].into_iter().find(|&b| b >= need).unwrap_or(16);
    let per = (32 / bits) as usize;
    w.u8(((bits << 1) | 1) as u8);
    for chunk in idx.chunks(per) {
        let mut x = 0u32;
        for (j, &v) in chunk.iter().enumerate() {
            x |= v << (j as u32 * bits);
        }
        w.u32(x);
    }
    w.vari32(pal.len() as i32);
    for &p in &pal {
        w.vari32(p as i32);
    }
}

pub fn encode_parts(c: &kwf::Chunk, rids: &[u32], air: u32, dim: i32, edge: Option<&mut dyn FnMut(i32, i32, i32) -> bool>, class: Option<TopClass>) -> NetParts {
    // 次元の高さ: 地上 -64〜319（24 個）・ネザー 0〜127（8 個）・エンド 0〜255（16 個）
    let (lo, hi) = super::terrain_gen::y_range(dim);
    let (min_sub, n_subs) = (lo >> 4, ((hi - lo) >> 4) as usize);
    let mut subs: Vec<Option<&kwf::Entry>> = vec![None; n_subs];
    let mut data3d: Option<&[u8]> = None;
    let mut block_entities: Option<&[u8]> = None;
    for e in &c.entries {
        match (e.tag, &e.payload) {
            (bedrock::TAG_SUBCHUNK, Payload::Sub { .. }) => {
                if let Some(s) = e.sub {
                    let i = s as i32 - min_sub;
                    if (0..n_subs as i32).contains(&i) {
                        subs[i as usize] = Some(e);
                    }
                }
            }
            (bedrock::TAG_DATA3D, Payload::Raw(v)) => data3d = Some(v),
            (bedrock::TAG_BLOCK_ENTITY, Payload::Raw(v)) => block_entities = Some(v),
            _ => {}
        }
    }
    let count = subs.iter().rposition(|s| s.is_some()).map(|i| i + 1).unwrap_or(0);
    // アンチ X-ray: 置き換えたサブチャンクの 1 層目
    let mut hidden: Vec<Option<super::xray::Replaced>> = vec![];
    if let (Some(edge), Some(_)) = (edge, super::xray::get()) {
        let layers: Vec<Option<super::xray::Layer>> = subs
            .iter()
            .map(|s| match s {
                Some(kwf::Entry { payload: Payload::Sub { layers, .. }, .. }) => layers.first().map(|(h, words, pal)| super::xray::Layer {
                    bits: h >> 1,
                    words: words.as_slice(),
                    pal: pal.iter().map(|&p| rids.get(p as usize).copied().unwrap_or(air)).collect(),
                }),
                _ => None,
            })
            .collect();
        let r = super::xray::obfuscate(&layers, lo, dim, edge);
        if !r.is_empty() {
            hidden = vec![None; n_subs];
            for (i, x) in r {
                hidden[i] = Some(x);
            }
        }
    }
    // 何も無い列は世界のいちばん下（BDS も同じ: 地上ならいちばん下のサブチャンクで 0）
    let mut tops = class.map(|_| Box::new([[lo; 256]; 2]));
    let mut out: Vec<Option<Vec<u8>>> = vec![None; n_subs];
    for (i, s) in subs.iter().take(count).enumerate() {
        let y = (i as i32 + min_sub) as i8;
        let Some(kwf::Entry { payload: Payload::Sub { layers, .. }, .. }) = s else { continue };
        let mut w = Writer::new();
        // いつも水の中のブロック（昆布・海草）で 2 層目が空のマスには、送るときに水源を入れる（wet_layer）
        let wet1 = wet_layer(layers, rids, air);
        let n_layers = if wet1.is_some() { layers.len().max(2) } else { layers.len() };
        w.u8(9).u8(n_layers as u8).i8(y);
        let mut any = false;
        for (li, (h, words, pal)) in layers.iter().enumerate() {
            let bits = h >> 1;
            let prids: Vec<u32> = pal.iter().map(|&p| rids.get(p as usize).copied().unwrap_or(air)).collect();
            if let (1, Some(cells)) = (li, wet1.as_ref()) {
                write_layer(&mut w, cells);
                any = true;
            } else if let (0, Some(Some((hbits, hwords, hpal)))) = (li, hidden.get(i)) {
                // アンチ X-ray で置き換えた層を送る。高さの地図は下の本物の層で数える
                // （前はここで次へ飛ばしていて、置き換えたサブチャンクの 1 層目が高さの地図に入らず、
                // クライアントが洞窟を空が見えるとみなして明るく描いていた）
                w.u8((hbits << 1) | 1);
                for x in hwords {
                    w.u32(*x);
                }
                w.vari32(hpal.len() as i32);
                for &p in hpal {
                    w.vari32(p as i32);
                }
                any |= hpal.iter().any(|&p| p != air);
            } else {
                w.u8((bits << 1) | 1);
                for x in words {
                    w.u32(*x);
                }
                if bits != 0 {
                    w.vari32(pal.len() as i32);
                }
                for &r in &prids {
                    w.vari32(r as i32);
                }
                any |= prids.iter().any(|&r| r != air);
            }
            // 高さの地図: 列ごとに数えるブロックのいちばん上を探す（並びは x・z・y）
            if let (Some(class), Some(t)) = (class, tops.as_mut()) {
                let cls: Vec<u8> = prids.iter().map(|&r| if r == air { 0 } else { class(r) }).collect();
                if cls.iter().any(|&c| c != 0) {
                    let base = (y as i32) * 16;
                    let get = |idx: usize| -> u8 {
                        if bits == 0 {
                            return cls[0];
                        }
                        let per = 32 / bits as usize;
                        let word = words.get(idx / per).copied().unwrap_or(0);
                        let v = (word >> ((idx % per) as u32 * bits as u32)) & ((1u32 << bits) - 1);
                        cls.get(v as usize).copied().unwrap_or(0)
                    };
                    for x in 0..16usize {
                        for z in 0..16usize {
                            let col = z * 16 + x;
                            for ly in (0..16usize).rev() {
                                let cl = get((x << 8) | (z << 4) | ly);
                                if cl == 0 {
                                    continue;
                                }
                                let top = base + ly as i32 + 1;
                                for k in 0..2 {
                                    if cl & (1 << k) != 0 && t[k][col] < top {
                                        t[k][col] = top;
                                    }
                                }
                                if cl == 3 {
                                    break;
                                }
                            }
                        }
                    }
                }
            }
        }
        if let (1, Some(cells)) = (layers.len(), wet1.as_ref()) {
            write_layer(&mut w, cells);
        }
        if any {
            out[i] = Some(w.into_inner());
        }
    }
    let mut bw = Writer::new();
    write_biomes(&mut bw, data3d, n_subs, super::terrain_gen::default_biome(dim));
    bw.u8(0); // border blocks
    let mut bes = vec![];
    if let Some(be) = block_entities {
        let mut r = Reader::new(be);
        while r.remaining() > 0 {
            match nbt::read_root(&mut r, Enc::LittleEndian) {
                Ok((name, mut v)) => {
                    // 前に保存した棚・額縁などの物に付いている Block を外す（block_placer だけの物。#1598）
                    crate::game::items::strip_placer_block(&mut v);
                    // 入っている品の動的プロパティは送らない（items.rs strip_dp_for_client。12/21 数秒固まる）
                    let v = crate::game::items::strip_dp_for_client(&v);
                    let y = match &v {
                        nbt::Value::Compound(c) => c.int("y").unwrap_or(0) as i32,
                        _ => 0,
                    };
                    let mut w = Writer::new();
                    nbt::write_root(&mut w, Enc::Network, &name, &v);
                    bes.push((y, w.into_inner()));
                }
                Err(_) => break,
            }
        }
    }
    NetParts { min_sub, subs: out, count, biomes: bw.into_inner(), border: 1, block_entities: bes, tops }
}

/// Data3D（高さ 512 バイト + バイオームの並び）から、ネットワークのバイオーム n 個（次元の高さの分）を書く。
/// 無ければ biome 1 色（地上は平原、ネザー・エンドはその次元のバイオーム）。
/// バイオームの区切り 1 つ（4096 マス・パレット）を、使っている値だけのパレットと最小のビット数で書き直す（ネットワークの形）。
/// 1 色なら bits 0。並びは BDS のパレットの形（1 語に 32/bits 個、余りは詰めない）
fn canon_biome_section(bits: u8, raw: &[u8], pal: &[u32]) -> Vec<u8> {
    let mut vals = [0u32; 4096];
    if bits > 0 {
        let per = 32 / bits as usize;
        let mask = if bits >= 32 { u32::MAX } else { (1u32 << bits) - 1 };
        for (i, v) in vals.iter_mut().enumerate() {
            let wi = i / per;
            let sh = (i % per) * bits as usize;
            let word = raw.get(wi * 4..wi * 4 + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).unwrap_or(0);
            let k = ((word >> sh) & mask) as usize;
            *v = *pal.get(k).unwrap_or(&pal[0]);
        }
    } else {
        vals = [pal[0]; 4096];
    }
    let mut used: Vec<u32> = Vec::with_capacity(4);
    for &v in vals.iter() {
        if !used.contains(&v) {
            used.push(v);
            if used.len() > 256 {
                break;
            }
        }
    }
    let mut w = Writer::new();
    if used.len() == 1 {
        w.u8(1).vari32(used[0] as i32);
        return w.into_inner();
    }
    let Some(nb) = [1u8, 2, 3, 4, 5, 6, 8, 16].into_iter().find(|&b| (1usize << b) >= used.len()) else {
        // 値が多すぎる（ふつうは無い）: 元のまま
        let mut w = Writer::new();
        w.u8((bits << 1) | 1).bytes(raw);
        if bits != 0 {
            w.vari32(pal.len() as i32);
        }
        for &v in pal {
            w.vari32(v as i32);
        }
        return w.into_inner();
    };
    let index_of = |v: u32| used.iter().position(|&u| u == v).unwrap() as u32;
    w.u8((nb << 1) | 1);
    let per = 32 / nb as usize;
    for wi in 0..bedrock::word_count(nb) {
        let mut word = 0u32;
        for j in 0..per {
            let i = wi * per + j;
            if i >= 4096 {
                break;
            }
            word |= index_of(vals[i]) << (j * nb as usize);
        }
        w.bytes(&word.to_le_bytes());
    }
    w.vari32(used.len() as i32);
    for &u in &used {
        w.vari32(u as i32);
    }
    w.into_inner()
}

fn write_biomes(w: &mut Writer, data3d: Option<&[u8]>, n_subs: usize, biome: u32) {
    let mut written = 0;
    if let Some(d) = data3d.filter(|d| d.len() > 512) {
        let mut r = Reader::new(&d[512..]);
        let mut last: Option<Vec<u8>> = None;
        while written < n_subs && r.remaining() > 0 {
            let Ok(h) = r.u8() else { break };
            let bits = h >> 1;
            if bits == 0x7f {
                // 前と同じ（BDS もそのまま 0xff で送る。12/8: 前は前の区切りを丸ごと写していて、1 チャンク 12KB になっていた）
                if last.is_none() {
                    break;
                }
                w.u8(0xff);
                written += 1;
                continue;
            }
            let Ok(raw) = r.take(bedrock::word_count(bits) * 4) else { break };
            let n = if bits == 0 {
                1
            } else {
                match r.u32() {
                    Ok(n) => n as usize,
                    Err(_) => break,
                }
            };
            let mut pal = Vec::with_capacity(n);
            for _ in 0..n {
                match r.u32() {
                    Ok(v) => pal.push(v),
                    Err(_) => break,
                }
            }
            if pal.len() != n || pal.is_empty() {
                break;
            }
            // 12/21 クライアントのラグ: 使っている値だけで詰め直し、前の区切りと同じなら 0xff（前と同じ）にする。中身（4096 マスのバイオーム）は同じ。
            // Earth（BDS から取り込んだ物）は 2 色のパレットで 1 色しか使っていない区切りが大半で、LevelChunk が平均 13.4 KB → 4.7 KB
            // （4 リージョン 4096 チャンクで測った。examples/kwf_netsize.rs）
            let b = canon_biome_section(bits, raw, &pal);
            if last.as_ref() == Some(&b) {
                w.u8(0xff);
            } else {
                w.bytes(&b);
            }
            last = Some(b);
            written += 1;
        }
        if last.is_some() {
            while written < n_subs {
                w.u8(0xff);
                written += 1;
            }
        }
    }
    while written < n_subs {
        w.u8(1).vari32(biome as i32); // 1 色
        written += 1;
    }
}

/// 地形の無いチャンク（BDS が生成の前に FinalizedState などだけを書いたもの）。サブチャンク・版・ブロックエンティティ・
/// エンティティのどれも無い
/// 12/13: ブロックエンティティ（0x31）・エンティティ（0x32）・版（0x2c）・出来上がり（0x36）だけで、地形（サブチャンク・Data3D・0x2d）が無いものも
/// 作っていないものとして扱う。BDS から取り込んだワールドには、となりの地物が置いた箱などの記録だけのチャンクがあり
/// （資源4 で 7241 個。BDS は読み込むときに作る）、これを出来上がりと見て、まるごと空気のチャンクになっていた（(-25,110) の要塞のそば）。
/// 版と出来上がりだけの空のチャンク（ensure_chunk が作っていたもの）も同じ。
pub fn ungenerated(c: &kwf::Chunk) -> bool {
    !c.entries.iter().any(|e| e.sub.is_some() || matches!(e.tag, bedrock::TAG_SUBCHUNK | bedrock::TAG_DATA3D | 0x2d | 0x30))
}

#[cfg(test)]
mod old_state_tests {
    use super::*;
    use crate::proto::nbt::Compound;

    fn st(name: &str, states: Compound, version: i32) -> Vec<u8> {
        let c = Compound::new().with("name", nbt::Value::String(name.into())).with("states", nbt::Value::Compound(states)).with("version", nbt::Value::Int(version));
        nbt::to_bytes(Enc::LittleEndian, &c)
    }

    /// 12/14 ロビー (-48,114,97): 1.20.80 の quartz_block {chisel_type, pillar_axis}（version 18108419）が表に無いまま残り、
    /// スクリプトの block.permutation が undefined になった（ワールドエディットの //set が止まった）
    #[test]
    fn old_quartz_chisel_type() {
        let blocks = Blocks::load();
        for (ct, want) in [("default", "minecraft:quartz_block"), ("lines", "minecraft:quartz_pillar"), ("smooth", "minecraft:smooth_quartz"), ("chiseled", "minecraft:chiseled_quartz_block")] {
            let s = Compound::new().with("chisel_type", nbt::Value::String(ct.into())).with("pillar_axis", nbt::Value::String("y".into()));
            let got = hash_of_state_nbt(&st("minecraft:quartz_block", s, 18108419), &blocks);
            let (h, n) = got.expect("hash");
            assert!(blocks.by_hash(h).is_some(), "{ct}: 表に無い {n} {h}");
            assert_eq!(blocks.by_hash(h).unwrap().name, want, "{ct}");
        }
    }
}

#[cfg(test)]
mod shown_be_tests {
    use super::*;

    /// 置いたときに見た目だけ送っていたブロックは全部、既定の中身（first_shown と同じ細かい値）で保存・補う（12/20 かろん「それらも直しておいて」）
    #[test]
    fn all_first_shown_blocks_are_covered() {
        let names = [
            "ender_chest", "bell", "beacon", "campfire", "soul_campfire", "cauldron", "chiseled_bookshelf", "conduit", "decorated_pot",
            "enchanting_table", "flower_pot", "lectern", "lodestone", "jukebox", "mob_spawner", "piston", "sticky_piston", "oak_shelf", "pale_oak_shelf",
        ];
        for n in names {
            let shown = crate::game::blocks::place::first_shown(n);
            assert!(!shown.is_empty(), "{n} は first_shown に無い");
            let want = shown.last().unwrap();
            let c = shown_be_compound(n).unwrap_or_else(|| panic!("{n} を保存しない"));
            assert_eq!(c.str("id"), want.str("id"), "{n}");
            // 細かい値は first_shown と同じ（BlockEntityVersion は送るときだけ）
            for (k, v) in &want.0 {
                if k == "BlockEntityVersion" {
                    continue;
                }
                assert_eq!(c.get(k), Some(v), "{n} の {k}");
            }
            assert!(c.get("BlockEntityVersion").is_none(), "{n}");
            assert_eq!(c.get("isMovable").is_some(), true, "{n}");
        }
        // first_shown の無いブロック・独自ブロックの棚の名前は対象外
        assert!(shown_be_compound("stone").is_none());
        assert!(shown_be_id("minecraft:mc:oak_shelf").is_none());
        // ピストンは落ち着いた形（State 0・動かせる）。粘着は Sticky 1
        let sp = shown_be_compound("sticky_piston").unwrap();
        assert_eq!((sp.get("State"), sp.get("Sticky"), sp.get("isMovable")), (Some(&nbt::Value::Byte(0)), Some(&nbt::Value::Byte(1)), Some(&nbt::Value::Byte(1))));
        // ジュークボックスは最後の姿（FinishedRecording 1）
        assert_eq!(shown_be_compound("jukebox").unwrap().get("FinishedRecording"), Some(&nbt::Value::Byte(1)));
    }

    /// 置いたときに保存する既定の中身をリージョンに書いて読み直すと、実体がそのまま残り、送るときに足す物は無い（置く → 読み直す）
    /// 保存の写しは、本体の 1 周の途中では取らない（周の中から呼んだときは待たない）
    #[test]
    fn snapshot_waits_for_round() {
        use std::time::{Duration, Instant};
        let r = round();
        let t = Instant::now();
        let h = std::thread::spawn(move || (between_rounds().is_some(), t.elapsed()));
        std::thread::sleep(Duration::from_millis(60));
        drop(r);
        let (got, took) = h.join().unwrap();
        assert!(got && took >= Duration::from_millis(55), "{got} {took:?}");
        let _r = round();
        let t = Instant::now();
        assert!(between_rounds().is_none());
        assert!(t.elapsed() < Duration::from_millis(50));
    }

    #[test]
    fn saved_shown_be_survives_reload() {
        let blocks = Blocks::load();
        let stone = blocks.default_of("minecraft:stone").expect("stone").network_hash;
        let d = std::env::temp_dir().join(format!("karo-shownbe-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for name in ["bell", "beacon", "campfire", "cauldron", "chiseled_bookshelf", "conduit", "decorated_pot", "enchanting_table", "flower_pot", "lectern", "lodestone", "jukebox", "mob_spawner", "piston", "sticky_piston"] {
            let Some(b) = blocks.default_of(&format!("minecraft:{name}")) else { panic!("{name}") };
            let rids = vec![stone, b.network_hash];
            let mut words = vec![0u32; 4096 / 32];
            words[0] |= 1; // (x0,z0,y0) のサブチャンク y=-1 → 位置 (0,-16,0)
            let mut be = shown_be_compound(name).unwrap();
            be.insert("x", nbt::Value::Int(0));
            be.insert("y", nbt::Value::Int(-16));
            be.insert("z", nbt::Value::Int(0));
            let want = be.clone();
            let c = chunk(vec![0, 1], words, 1, Some(nbt::to_bytes(Enc::LittleEndian, &be)));
            let pos = ChunkPos { x: 0, z: 0, dim: 0 };
            let path = kwf::region_path(&d, 0, pos.region().0, pos.region().1);
            Region::empty(&path).unwrap().snapshot().unwrap().write(&path, &[(pos, &c)]).unwrap();
            let back = Region::open(&path).unwrap().read(pos).unwrap().unwrap();
            assert!(missing_shown_bes(&back, &rids, &blocks, pos).is_empty(), "{name}: 読み直したら実体が無い");
            let raw = back.entries.iter().find_map(|e| match (e.tag, &e.payload) { (bedrock::TAG_BLOCK_ENTITY, Payload::Raw(v)) => Some(v.clone()), _ => None }).unwrap();
            let (_, root) = nbt::read_root(&mut Reader::new(&raw), Enc::LittleEndian).unwrap();
            let nbt::Value::Compound(got) = root else { panic!() };
            assert_eq!(got, want, "{name}");
            let _ = std::fs::remove_file(&path);
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// 保存の無い焚き火・植木鉢・ピストン・棚にも、チャンクを送るときに既定の中身で足す。保存のある物は触らない
    #[test]
    fn missing_bes_for_other_shown_blocks() {
        let blocks = Blocks::load();
        let stone = blocks.default_of("minecraft:stone").expect("stone").network_hash;
        for (name, id) in [("minecraft:campfire", "Campfire"), ("minecraft:flower_pot", "FlowerPot"), ("minecraft:piston", "PistonArm"), ("minecraft:lectern", "Lectern"), ("minecraft:mob_spawner", "MobSpawner")] {
            let Some(b) = blocks.default_of(name) else { continue };
            let rids = vec![stone, b.network_hash];
            let mut words = vec![0u32; 4096 / 32];
            words[0] |= 1;
            let pos = ChunkPos { x: 0, z: 0, dim: 0 };
            let got = missing_shown_bes(&chunk(vec![0, 1], words.clone(), 1, None), &rids, &blocks, pos);
            assert_eq!(got.len(), 1, "{name}");
            let (_, root) = nbt::read_root(&mut Reader::new(&got[0].1), Enc::Network).unwrap();
            let nbt::Value::Compound(c) = root else { panic!() };
            assert_eq!(c.str("id"), Some(id), "{name}");
            assert_eq!(c.int("BlockEntityVersion"), Some(0), "{name}");
            // 保存した実体（本の入った書見台など）があれば足さない
            let saved = nbt::Compound::new().with("id", nbt::Value::String(id.into())).with("x", nbt::Value::Int(0)).with("y", nbt::Value::Int(-16)).with("z", nbt::Value::Int(0));
            assert!(missing_shown_bes(&chunk(vec![0, 1], words, 1, Some(nbt::to_bytes(Enc::LittleEndian, &saved))), &rids, &blocks, pos).is_empty(), "{name}");
        }
    }

    fn chunk(rids_pal: Vec<u32>, words: Vec<u32>, bits: u8, bes: Option<Vec<u8>>) -> kwf::Chunk {
        let mut entries = vec![kwf::Entry { tag: bedrock::TAG_SUBCHUNK, sub: Some(-1), payload: Payload::Sub { version: 9, y: Some(-1), layers: vec![(bits << 1, words, rids_pal)] } }];
        if let Some(b) = bes {
            entries.push(kwf::Entry { tag: bedrock::TAG_BLOCK_ENTITY, sub: None, payload: Payload::Raw(b) });
        }
        kwf::Chunk { entries }
    }

    /// 保存の無いエンダーチェストに見た目の実体を足す。保存のある所・ほかのブロックには足さない（12/20 透明で開かない）
    #[test]
    fn ender_chest_without_be_gets_shown_be() {
        let blocks = Blocks::load();
        let ender = blocks.default_of("minecraft:ender_chest").expect("ender").network_hash;
        let stone = blocks.default_of("minecraft:stone").expect("stone").network_hash;
        let rids = vec![stone, ender];
        // 1 ビット: 位置 (x1,z2,y3) と (x0,z0,y0) がエンダーチェスト
        let mut words = vec![0u32; 4096 / 32];
        for i in [(1usize << 8) | (2 << 4) | 3, 0] {
            words[i / 32] |= 1 << (i % 32);
        }
        let pos = ChunkPos { x: 2, z: -1, dim: 0 };
        let got = missing_shown_bes(&chunk(vec![0, 1], words.clone(), 1, None), &rids, &blocks, pos);
        assert_eq!(got.len(), 2);
        let ys: Vec<i32> = got.iter().map(|(y, _)| *y).collect();
        assert!(ys.contains(&-13) && ys.contains(&-16), "{ys:?}");
        // 保存した実体のある所（32,-16,-16）には足さない
        let saved = nbt::Compound::new()
            .with("id", nbt::Value::String("EnderChest".into()))
            .with("x", nbt::Value::Int(32))
            .with("y", nbt::Value::Int(-16))
            .with("z", nbt::Value::Int(-16));
        let got = missing_shown_bes(&chunk(vec![0, 1], words, 1, Some(nbt::to_bytes(Enc::LittleEndian, &saved))), &rids, &blocks, pos);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].0, -13);
        // エンダーチェストの無いサブチャンクは何もしない
        assert!(missing_shown_bes(&chunk(vec![0], vec![], 0, None), &rids, &blocks, pos).is_empty());
        // 大きい座標（資源1 135821,83,131487 のチャンク。#1388・#1610）でも位置が合う
        let far = ChunkPos { x: 8488, z: 8217, dim: 0 };
        let mut w1 = vec![0u32; 4096 / 32];
        let i = (13usize << 8) | (15 << 4) | 3;
        w1[i / 32] |= 1 << (i % 32);
        let got = missing_shown_bes(&chunk(vec![0, 1], w1, 1, None), &rids, &blocks, far);
        assert_eq!(got.len(), 1);
        let (_, root) = nbt::read_root(&mut Reader::new(&got[0].1), Enc::Network).unwrap();
        let nbt::Value::Compound(c) = root else { panic!() };
        assert_eq!((c.int("x"), c.int("y"), c.int("z")), (Some(135821), Some(-13), Some(131487)));
    }
}

#[cfg(test)]
mod wet_layer_tests {
    use super::*;

    fn read_layer(r: &mut Reader, air: u32) -> Vec<u32> {
        let h = r.u8().unwrap();
        let bits = (h >> 1) as usize;
        if bits == 0 {
            let v = r.vari32().unwrap() as u32;
            return vec![v; 4096];
        }
        let per = 32 / bits;
        let n = 4096usize.div_ceil(per);
        let words: Vec<u32> = (0..n).map(|_| r.u32().unwrap()).collect();
        let len = r.vari32().unwrap() as usize;
        let pal: Vec<u32> = (0..len).map(|_| r.vari32().unwrap() as u32).collect();
        layer_cells(h, &words, &pal, air)
    }

    /// 2 層目が空の昆布には送るときに水源が入り、水の入っている昆布・ほかのブロックは変わらない（12/21 Earth の昆布）
    #[test]
    fn kelp_without_water_is_sent_wet() {
        let blocks = Blocks::load();
        init_wet(&blocks);
        let air = blocks.default_of("minecraft:air").unwrap().network_hash;
        let kelp = blocks.default_of("minecraft:kelp").unwrap().network_hash;
        let stone = blocks.default_of("minecraft:stone").unwrap().network_hash;
        let water = blocks.default_of("minecraft:water").unwrap().network_hash;
        // 区域の番号表: 0 空気・1 昆布・2 石・3 水
        let rids = vec![air, kelp, stone, water];
        let mut cells0 = vec![0u32; 4096];
        cells0[5] = 1;
        cells0[6] = 1;
        cells0[7] = 2;
        // 1 層目: 2 bits・16 個/語
        let words0: Vec<u32> = cells0.chunks(16).map(|c| c.iter().enumerate().fold(0u32, |x, (j, &v)| x | (v << (j * 2)))).collect();
        let l0 = ((2u8) << 1, words0, vec![0u32, 1, 2]);
        // 1 層だけ（2 層目なし）
        let wet = wet_layer(std::slice::from_ref(&l0), &rids, air).expect("昆布に水が入る");
        assert_eq!(wet[5], water);
        assert_eq!(wet[6], water);
        assert_eq!(wet[7], air, "石には入れない");
        assert_eq!(wet.iter().filter(|&&r| r == water).count(), 2);
        // 2 層目にすでに水がある昆布は変えない（入れる所が無ければ None）
        let mut cells1 = vec![0u32; 4096];
        cells1[5] = 1;
        cells1[6] = 1;
        let words1: Vec<u32> = cells1.chunks(32).map(|c| c.iter().enumerate().fold(0u32, |x, (j, &v)| x | (v << j))).collect();
        let l1 = ((1u8) << 1, words1, vec![0u32, 3]);
        assert!(wet_layer(&[l0.clone(), l1], &rids, air).is_none());
        // 書いた層を読み戻すと同じ
        let mut w = Writer::new();
        write_layer(&mut w, &wet);
        let b = w.into_inner();
        let mut r = Reader::new(&b);
        assert_eq!(read_layer(&mut r, air), wet);
        // 昆布の無いサブチャンクは触らない
        let plain = ((2u8) << 1, vec![0u32; 256], vec![0u32, 2]);
        assert!(wet_layer(&[plain], &rids, air).is_none());
    }
}

#[cfg(test)]
mod biome_canon_tests {
    use super::*;

    /// ネットワークの形のバイオーム（区切りの並び）を 4096 マスずつに戻す
    fn decode_net(b: &[u8], n: usize) -> Vec<Vec<u32>> {
        let mut r = Reader::new(b);
        let mut out: Vec<Vec<u32>> = vec![];
        for _ in 0..n {
            let h = r.u8().unwrap();
            if h == 0xff {
                let l = out.last().unwrap().clone();
                out.push(l);
                continue;
            }
            let bits = h >> 1;
            let raw = r.take(bedrock::word_count(bits) * 4).unwrap().to_vec();
            let n = if bits == 0 { 1 } else { r.vari32().unwrap() as usize };
            let pal: Vec<u32> = (0..n).map(|_| r.vari32().unwrap() as u32).collect();
            let mut v = vec![0u32; 4096];
            if bits > 0 {
                let per = 32 / bits as usize;
                for (i, x) in v.iter_mut().enumerate() {
                    let word = u32::from_le_bytes(raw[(i / per) * 4..(i / per) * 4 + 4].try_into().unwrap());
                    *x = pal[((word >> ((i % per) * bits as usize)) & ((1 << bits) - 1)) as usize];
                }
            } else {
                v = vec![pal[0]; 4096];
            }
            out.push(v);
        }
        out
    }

    /// ディスクの形（高さ 512 バイト＋区切り）を作る
    fn disk(sections: &[(u8, Vec<u32>, Vec<u32>)]) -> Vec<u8> {
        let mut w = Writer::new();
        w.bytes(&[0u8; 512]);
        for (bits, idx, pal) in sections {
            w.u8(bits << 1);
            if *bits > 0 {
                let per = 32 / *bits as usize;
                for wi in 0..bedrock::word_count(*bits) {
                    let mut word = 0u32;
                    for j in 0..per {
                        let i = wi * per + j;
                        if i < 4096 {
                            word |= idx[i] << (j * *bits as usize);
                        }
                    }
                    w.bytes(&word.to_le_bytes());
                }
                w.bytes(&(pal.len() as u32).to_le_bytes());
            }
            for p in pal {
                w.bytes(&p.to_le_bytes());
            }
        }
        w.into_inner()
    }

    #[test]
    fn canon_keeps_the_same_biomes() {
        let mut seed = 12345u32;
        let mut rnd = |m: u32| {
            seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
            (seed >> 8) % m
        };
        // 2 色のパレットで 1 色だけ・同じ区切りが続く・3 色・17 色・bits 0
        let one = (1u8, vec![0u32; 4096], vec![7u32, 9]);
        let three = (2u8, (0..4096).map(|_| rnd(3)).collect::<Vec<_>>(), vec![1u32, 2, 3, 4]);
        let many = (5u8, (0..4096).map(|_| rnd(17)).collect::<Vec<_>>(), (0..32u32).collect::<Vec<_>>());
        let zero = (0u8, vec![], vec![42u32]);
        let secs = vec![one.clone(), one.clone(), three.clone(), many, zero, one, three];
        let d = disk(&secs);
        let mut w = Writer::new();
        write_biomes(&mut w, Some(&d), 9, 1);
        let got = decode_net(&w.into_inner(), 9);
        for (k, (bits, idx, pal)) in secs.iter().enumerate() {
            let want: Vec<u32> = if *bits == 0 { vec![pal[0]; 4096] } else { idx.iter().map(|&i| pal[i as usize]).collect() };
            assert_eq!(got[k], want, "区切り {k}");
        }
        // 残りは最後の区切りと同じ（0xff）
        assert_eq!(got[7], got[6]);
        assert_eq!(got[8], got[6]);
    }
}

#[cfg(test)]
mod seam_tests {
    use super::*;

    /// 決めたマスだけ状態を変えたサブチャンク 1 つのチャンク（ほかは状態 0）
    fn chunk(sy: i8, at: &[([usize; 3], u16)]) -> kwf::Chunk {
        let mut idx = vec![0u16; 4096];
        for &([x, y, z], v) in at {
            idx[x << 8 | z << 4 | y] = v;
        }
        let bits = bits_for(4);
        let layers = vec![(bits << 1, pack(bits, &idx), vec![0, 1, 2, 3])];
        kwf::Chunk { entries: vec![kwf::Entry { tag: bedrock::TAG_SUBCHUNK, sub: Some(sy), payload: Payload::Sub { version: 9, y: Some(sy), layers } }] }
    }

    /// 状態 1 = 鉱石。新しいチャンクの向かいのマスが開いている縁の鉱石だけを知らせる
    #[test]
    fn ore_opened_by_new_neighbour() {
        let (rids, ore) = ([10, 11, 12, 13], HashMap::from([(11, 10)]));
        let c = chunk(-4, &[([0, 4, 3], 1), ([0, 5, 3], 1), ([1, 4, 3], 1), ([15, 4, 3], 1), ([7, 9, 15], 1), ([7, 9, 0], 1)]);
        let open = |want: [i32; 3], dir: (i32, i32)| {
            let mut got = vec![];
            seam_ores(&c, &rids, dir, &ore, |p| p == want, |p| got.push(p));
            got
        };
        assert_eq!(open([15, -60, 3], (1, 0)), [[0, -60, 3]], "東隣の西の縁");
        assert_eq!(open([0, -60, 3], (-1, 0)), [[15, -60, 3]], "西隣の東の縁");
        assert_eq!(open([7, -55, 15], (0, 1)), [[7, -55, 0]], "南隣の北の縁");
        assert_eq!(open([7, -55, 0], (0, -1)), [[7, -55, 15]], "北隣の南の縁");
        assert!(open([15, -50, 3], (1, 0)).is_empty(), "向かいがふさがっている");
    }
}
