//! ブロックの変化の見張り（コマンドブロックのように「近くが変わったら知りたい」仕組みのため）。
//!
//! 軽さの決まり: ワールドを毎 tick 探さない代わりに、set_block・set_blocks の中から `note` を呼ぶ。
//! 記録するのは「見張っているチャンク」の中の変化と、「気にするブロック」（コマンドブロックなど）が置かれたときだけ。
//! どちらも読み取りロックと HashSet を 1 回ずつ引くだけなので、fill の 32768 個でも重くない。
//! チャンクを読んだとき（network_chunk）に、ブロックエンティティに目印の文字列があるチャンクも知らせる。
//! 次元: ビーコンの見張りは地上だけ。コマンドブロック（12/7 から）・レッドストーン・ホッパーの見張りは次元ごと（0 地上・1 ネザー・2 エンド）に分けてためる。

use std::collections::HashSet;
use std::sync::{Mutex, RwLock};

#[derive(Default)]
pub struct Watch {
    /// 見張るチャンク (x, z)（中の変化を全部記録する）。次元ごと
    chunks: [RwLock<HashSet<(i32, i32)>>; crate::game::dim::SLOTS],
    /// 置かれたら記録するブロック（ネットワークのハッシュ。次元に共通）
    rids: RwLock<HashSet<u32>>,
    /// 記録した変化（位置, 新しいブロック）。持ち主が tick で取る。次元ごと
    changes: [Mutex<Vec<([i32; 3], u32)>>; crate::game::dim::SLOTS],
    /// 読んだチャンクのうち、ブロックエンティティに目印があったもの。次元ごと
    loaded: [Mutex<Vec<(i32, i32)>>; crate::game::dim::SLOTS],
}

pub static WATCH: std::sync::LazyLock<Watch> = std::sync::LazyLock::new(Watch::default);

/// 記録をため過ぎない（取る側が止まっていても膨らまない）
const MAX_CHANGES: usize = 100_000;

/// 次元の番号 → 0〜2（知らない番号は地上）
fn di(dim: i32) -> usize {
    crate::game::dim::idx(dim)
}

/// ブロックが変わった（World の set_block・set_blocks から）。old は前のブロック。
pub fn note(dim: i32, p: [i32; 3], old: u32, rid: u32) {
    rs_note(dim, p, old, rid);
    hop_note(dim, p, old, rid);
    vib_note(dim, p, old, rid);
    let w = &*WATCH;
    let d = di(dim);
    let hit = w.rids.read().is_ok_and(|r| !r.is_empty() && r.contains(&rid)) || w.chunks[d].read().is_ok_and(|c| !c.is_empty() && c.contains(&(p[0] >> 4, p[2] >> 4)));
    if hit {
        if let Ok(mut ch) = w.changes[d].lock() {
            if ch.len() < MAX_CHANGES {
                ch.push((p, rid));
            }
        }
    }
}

/// チャンクを見張る・やめる（今の次元: game::dim::current）
pub fn watch_chunk(cx: i32, cz: i32, on: bool) {
    if let Ok(mut c) = WATCH.chunks[di(crate::game::dim::current())].write() {
        if on {
            c.insert((cx, cz));
        } else {
            c.remove(&(cx, cz));
        }
    }
}

/// 置かれたら知らせてほしいブロック
pub fn watch_rids(rids: impl IntoIterator<Item = u32>) {
    if let Ok(mut r) = WATCH.rids.write() {
        r.extend(rids);
    }
}

/// たまった変化を取る（その次元）
pub fn take_changes(dim: i32) -> Vec<([i32; 3], u32)> {
    WATCH.changes[di(dim)].lock().map(|mut c| std::mem::take(&mut *c)).unwrap_or_default()
}

/// ブロックエンティティの目印（BDS の id。NBT の中にそのままの文字列で入る）
pub const BE_MARKS: [&[u8]; 1] = [b"CommandBlock"];

/// チャンクを読んだ（ブロックエンティティの生の並びを渡す）。目印があれば覚える。
pub fn note_loaded(dim: i32, cx: i32, cz: i32, block_entities: &[u8]) {
    if RS_ON.load(std::sync::atomic::Ordering::Relaxed) && block_entities.windows(16).any(|w| w == b"DaylightDetector") {
        if let Ok(mut l) = RS_LOADED[di(dim)].lock() {
            if l.len() < MAX_CHANGES && !l.contains(&(cx, cz)) {
                l.push((cx, cz));
            }
        }
    }
    if BE_MARKS.iter().any(|m| block_entities.windows(m.len()).any(|w| w == *m)) {
        if let Ok(mut l) = WATCH.loaded[di(dim)].lock() {
            if l.len() < MAX_CHANGES && !l.contains(&(cx, cz)) {
                l.push((cx, cz));
            }
        }
    }
    // かまど・溶鉱炉（BlastFurnace）・燻製器・醸造台
    let smelt = |w: &[u8]| matches!(w[0], b'F' | b'S' | b'B') && (w.starts_with(b"Furnace") || w.starts_with(b"Smoker") || w.starts_with(b"Brewing"));
    if block_entities.windows(7).any(smelt) {
        if let Ok(mut l) = SMELT_LOADED[di(dim)].lock() {
            if l.len() < MAX_CHANGES && !l.contains(&(cx, cz)) {
                l.push((cx, cz));
            }
        }
    }
    // ビーコンは地上だけ
    if di(dim) != 0 {
        return;
    }
    if block_entities.windows(6).any(|w| w == b"Beacon") {
        if let Ok(mut l) = BEACON_LOADED.lock() {
            if l.len() < MAX_CHANGES && !l.contains(&(cx, cz)) {
                l.push((cx, cz));
            }
        }
    }
}

// ---- かまど（src/game/blocks/mod.rs の tick）: 読んだチャンクの、燃えている途中のものを続けるため ----
static SMELT_LOADED: [Mutex<Vec<(i32, i32)>>; crate::game::dim::SLOTS] = [const { Mutex::new(Vec::new()) }; crate::game::dim::SLOTS];

/// かまど・醸造台の入ったチャンクを n 個まで取る
pub fn smelt_take_loaded(dim: i32, n: usize) -> Vec<(i32, i32)> {
    SMELT_LOADED[di(dim)].lock().map(|mut l| { let k = l.len().min(n); l.drain(..k).collect() }).unwrap_or_default()
}

// ---- ビーコン（src/game/beacon.rs）: ブロックエンティティに "Beacon" のあるチャンク ----
static BEACON_LOADED: Mutex<Vec<(i32, i32)>> = Mutex::new(Vec::new());

/// ビーコンの入ったチャンクを取る
pub fn beacon_take_loaded() -> Vec<(i32, i32)> {
    BEACON_LOADED.lock().map(|mut l| std::mem::take(&mut *l)).unwrap_or_default()
}

// ---- レッドストーン（src/game/redstone）の見張り ----
// 変化を全部（前と後のブロックつき）ためる。どれを使うかはレッドストーンの側でチャンクごとに決める。
// レッドストーン自身の書き込み（rs_quiet の間）はためない。

/// ためる変化の上限（これに達したら、レッドストーンは読んだ写しを捨てて読み直す）
pub const RS_MAX_CHANGES: usize = MAX_CHANGES * 4;
static RS_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static RS_CHANGES: [Mutex<Vec<([i32; 3], u32, u32)>>; crate::game::dim::SLOTS] = [const { Mutex::new(Vec::new()) }; crate::game::dim::SLOTS];
static RS_LOADED: [Mutex<Vec<(i32, i32)>>; crate::game::dim::SLOTS] = [const { Mutex::new(Vec::new()) }; crate::game::dim::SLOTS];
thread_local!(static RS_QUIET: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });

/// レッドストーンの見張りを始める
pub fn rs_enable() {
    RS_ON.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// この間の書き込みはレッドストーンへ知らせない（レッドストーン自身が書くとき）
pub fn rs_quiet<R>(f: impl FnOnce() -> R) -> R {
    RS_QUIET.with(|q| q.set(true));
    let r = f();
    RS_QUIET.with(|q| q.set(false));
    r
}

fn rs_note(dim: i32, p: [i32; 3], old: u32, rid: u32) {
    // 同じブロックを置き直しただけ（ブロックエンティティの知らせは u32::MAX どうし）は知らせない
    if !RS_ON.load(std::sync::atomic::Ordering::Relaxed) || RS_QUIET.with(|q| q.get()) || (old == rid && old != u32::MAX) {
        return;
    }
    if let Ok(mut c) = RS_CHANGES[di(dim)].lock() {
        if c.len() < RS_MAX_CHANGES {
            c.push((p, old, rid));
        }
    }
}

/// ブロックエンティティが変わった（入れ物の中身など。コンパレーターのため）。old == new で知らせる。
pub fn note_be(dim: i32, p: [i32; 3]) {
    rs_note(dim, p, u32::MAX, u32::MAX);
    hop_note(dim, p, u32::MAX, u32::MAX);
}

// ---- ホッパー（src/game/blocks/hopper.rs）の見張り ----
// レッドストーンと違い、レッドストーン自身の書き込み（rs_quiet の間。ホッパーの toggle_bit など）もためる。
// 読んだチャンクも知らせる（ホッパーをチャンクごとに覚えるため）。次元ごと。

/// ためる変化の上限（あふれたらホッパーの側で全部を見直す）
pub const HOP_MAX_CHANGES: usize = MAX_CHANGES * 4;
static HOP_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static HOP_CHANGES: [Mutex<Vec<([i32; 3], u32, u32)>>; crate::game::dim::SLOTS] = [const { Mutex::new(Vec::new()) }; crate::game::dim::SLOTS];
static HOP_LOADED: [Mutex<Vec<(i32, i32)>>; crate::game::dim::SLOTS] = [const { Mutex::new(Vec::new()) }; crate::game::dim::SLOTS];

/// ホッパーの見張りを始める
pub fn hop_enable() {
    HOP_ON.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// ホッパー付きトロッコが見て空だった入れ物（次元ごと）。ブロックか中身が変わったら外れる（src/game/mobs/hopcart.rs）
static CART_ASLEEP: [Mutex<std::collections::BTreeSet<[i32; 3]>>; crate::game::dim::SLOTS] = [const { Mutex::new(std::collections::BTreeSet::new()) }; crate::game::dim::SLOTS];
static CART_ANY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// 覚える上限（超えたら忘れて見直す）
const CART_MAX: usize = 50_000;

pub fn cart_sleep(dim: i32, p: [i32; 3]) {
    CART_ANY.store(true, std::sync::atomic::Ordering::Relaxed);
    if let Ok(mut s) = CART_ASLEEP[di(dim)].lock() {
        if s.len() >= CART_MAX {
            s.clear();
        }
        s.insert(p);
    }
}

pub fn cart_asleep(dim: i32, p: [i32; 3]) -> bool {
    CART_ASLEEP[di(dim)].lock().is_ok_and(|s| s.contains(&p))
}

/// ラージチェストの片側だけが変わることがあるので、横の 4 つも外す
fn cart_wake(dim: i32, p: [i32; 3]) {
    if !CART_ANY.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    if let Ok(mut s) = CART_ASLEEP[di(dim)].lock() {
        if !s.is_empty() {
            for (x, z) in [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1)] {
                s.remove(&[p[0] + x, p[1], p[2] + z]);
            }
        }
    }
}

fn hop_note(dim: i32, p: [i32; 3], old: u32, rid: u32) {
    if old != rid || old == u32::MAX {
        cart_wake(dim, p);
    }
    if !HOP_ON.load(std::sync::atomic::Ordering::Relaxed) || (old == rid && old != u32::MAX) {
        return;
    }
    if let Ok(mut c) = HOP_CHANGES[di(dim)].lock() {
        if c.len() < HOP_MAX_CHANGES {
            c.push((p, old, rid));
        }
    }
}

/// たまった変化（位置・前・後。ブロックエンティティは u32::MAX どうし）
pub fn hop_take(dim: i32) -> Vec<([i32; 3], u32, u32)> {
    HOP_CHANGES[di(dim)].lock().map(|mut c| std::mem::take(&mut *c)).unwrap_or_default()
}

/// チャンクを読んだ（クライアントへ送る形にした）
pub fn hop_loaded(dim: i32, cx: i32, cz: i32) {
    if !HOP_ON.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    if let Ok(mut l) = HOP_LOADED[di(dim)].lock() {
        if l.len() < MAX_CHANGES {
            l.push((cx, cz));
        }
    }
}

pub fn hop_take_loaded(dim: i32) -> Vec<(i32, i32)> {
    HOP_LOADED[di(dim)].lock().map(|mut l| std::mem::take(&mut *l)).unwrap_or_default()
}

pub fn rs_take(dim: i32) -> Vec<([i32; 3], u32, u32)> {
    RS_CHANGES[di(dim)].lock().map(|mut c| std::mem::take(&mut *c)).unwrap_or_default()
}

/// 日照センサーの入ったチャンクを取る
pub fn rs_take_loaded(dim: i32) -> Vec<(i32, i32)> {
    RS_LOADED[di(dim)].lock().map(|mut l| std::mem::take(&mut *l)).unwrap_or_default()
}

/// 目印のあったチャンクを取る（その次元）
pub fn take_loaded(dim: i32) -> Vec<(i32, i32)> {
    WATCH.loaded[di(dim)].lock().map(|mut l| std::mem::take(&mut *l)).unwrap_or_default()
}

// ---- 振動と目印のブロック（src/game/mobs/sculk.rs・spots.rs）----
// 近くにスカルクセンサー・ウォーデンがいる間（vib_enable）は変化を全部、そうでなくても目印のブロック（vib_track）が
// 置かれた・壊れたときだけ、（次元, 位置, 前, 後）をためる。

static VIB_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static VIB_RIDS: RwLock<Option<HashSet<u32>>> = RwLock::new(None);
static VIB: Mutex<Vec<(i32, [i32; 3], u32, u32)>> = Mutex::new(Vec::new());
const VIB_MAX: usize = 50_000;

/// 変化を全部ためるか
pub fn vib_enable(on: bool) {
    VIB_ON.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn vib_on() -> bool {
    VIB_ON.load(std::sync::atomic::Ordering::Relaxed)
}

/// 置かれた・壊れたら必ずためるブロック
pub fn vib_track(rids: HashSet<u32>) {
    if let Ok(mut r) = VIB_RIDS.write() {
        *r = Some(rids);
    }
}

fn vib_note(dim: i32, p: [i32; 3], old: u32, rid: u32) {
    if old == rid {
        return;
    }
    let on = VIB_ON.load(std::sync::atomic::Ordering::Relaxed) || VIB_RIDS.read().is_ok_and(|r| r.as_ref().is_some_and(|s| s.contains(&old) || s.contains(&rid)));
    if !on {
        return;
    }
    if let Ok(mut v) = VIB.lock() {
        if v.len() < VIB_MAX {
            v.push((dim, p, old, rid));
        }
    }
}

/// たまった変化を取る
pub fn vib_take() -> Vec<(i32, [i32; 3], u32, u32)> {
    VIB.lock().map(|mut v| std::mem::take(&mut *v)).unwrap_or_default()
}
