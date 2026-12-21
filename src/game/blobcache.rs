//! クライアントのキャッシュ（blob。ClientCacheStatus 129・ClientCacheBlobStatus 135・ClientCacheMissResponse 136）。12/21
//!
//! クライアントが ClientCacheStatus で有効と言ったら、地形を BDS と同じ形で送る（手元の BDS 1.26.70.3 に gophertunnel の
//! EnableClientCache で入って撮った。tools/blobcap）:
//! - LevelChunk（要求方式）: キャッシュ true・blob 1 つ（バイオーム）・中身は縁の 1 バイト（0）だけ。
//! - SubChunk: キャッシュ true。成功（1）の区切りは地形を blob にして番号（xxhash64・seed 0）を付け、中身にはブロックエンティティだけ
//!   （無ければ空）。空気だけ（6）は中身も blob も無し。
//! - クライアントは知らない番号を ClientCacheBlobStatus の miss で頼み、持っている番号を hit で知らせる。miss の中身を
//!   ClientCacheMissResponse で返す（BDS は全部 hit のときも空の返事を送る）。
//!
//! 一度送った地形はクライアントがディスクに覚えるので、同じ所へ戻ったとき・入り直したときに地形を送らずに済む
//! （BDS で 2 回目の入りは blob 24.3 MB → 5.4 MB）。
//!
//! 返事を待つ blob は接続ごとに覚えておく（15 秒・32 MB を超えた古い物から捨てる。全員で 1 GB を超えたら前の形で送る）。
//! 本体の入れ替え（exec）で覚えは消えるが、入れ替えのあとはチャンクを全部送り直すので、待っていた区切りも送り直しで埋まる。

use crate::proto::packets::packet;
use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

type ConnId = u64;

pub const ID_CLIENT_CACHE_STATUS: u32 = 129;
pub const ID_BLOB_STATUS: u32 = 135;
pub const ID_MISS_RESPONSE: u32 = 136;

/// 1 人あたり覚えておく blob の上限（超えたら古い物から捨てる）と、覚えておく時間
/// （同じ地形の区切りは同じ番号になり、続けて何度も頼まれることがあるので、返しても捨てずに時間で捨てる）
const MAX_BYTES: usize = 32 << 20;
const KEEP: Duration = Duration::from_secs(15);
/// 全員の合計の上限。超えているあいだは前の形で送る（入れ替え直後に全員がまとめて読み直すとき）
const TOTAL_MAX: usize = 1 << 30;
static TOTAL: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
use std::sync::atomic::Ordering::Relaxed;

#[derive(Default)]
struct Store {
    blobs: HashMap<u64, Vec<u8>>,
    order: VecDeque<(u64, Instant)>,
    bytes: usize,
}

static ON: Mutex<Option<HashMap<ConnId, Store>>> = Mutex::new(None);

/// キャッシュを使うか（KARO_BLOBCACHE=0 で使わない＝前の形で送る）
pub fn enabled() -> bool {
    static E: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *E.get_or_init(|| std::env::var("KARO_BLOBCACHE").map(|v| v.trim() != "0").unwrap_or(true))
}

/// いなくなった接続の覚えと、古い blob を捨てる（本体の回りから 10 秒ごと）
pub fn retain(alive: impl Fn(ConnId) -> bool) {
    if let Some(m) = ON.lock().unwrap().as_mut() {
        let now = Instant::now();
        m.retain(|&c, s| {
            let keep = alive(c);
            if keep {
                expire(s, now);
            } else {
                drop_store(s);
            }
            keep
        });
    }
}

/// キャッシュで送る相手か（読み出しのスレッドから）。全員の覚えが上限を超えているあいだは false
pub fn is_on(conn: ConnId) -> bool {
    TOTAL.load(Relaxed) < TOTAL_MAX && ON.lock().unwrap().as_ref().is_some_and(|m| m.contains_key(&conn))
}

fn drop_store(s: &Store) {
    TOTAL.fetch_sub(s.bytes, Relaxed);
}

/// キャッシュで送るかを決める（本体の回りから毎回。変わったときだけ覚えを作る・捨てる）
pub fn set(conn: ConnId, on: bool) {
    let mut g = ON.lock().unwrap();
    let m = g.get_or_insert_with(HashMap::new);
    if on {
        m.entry(conn).or_default();
    } else if let Some(s) = m.remove(&conn) {
        drop_store(&s);
    }
}

/// 抜けた人の覚えを捨てる
pub fn forget(conn: ConnId) {
    if let Some(s) = ON.lock().unwrap().as_mut().and_then(|m| m.remove(&conn)) {
        drop_store(&s);
    }
}

/// 送る前に blob を覚える（キャッシュで送る相手でなければ何もしない）
pub fn put(conn: ConnId, blobs: Vec<(u64, Vec<u8>)>) {
    if blobs.is_empty() {
        return;
    }
    let mut g = ON.lock().unwrap();
    let Some(s) = g.as_mut().and_then(|m| m.get_mut(&conn)) else { return };
    let now = Instant::now();
    for (h, b) in blobs {
        if s.blobs.contains_key(&h) {
            continue;
        }
        s.bytes += b.len();
        TOTAL.fetch_add(b.len(), Relaxed);
        s.blobs.insert(h, b);
        s.order.push_back((h, now));
    }
    expire(s, now);
}

/// 古い物・多すぎる物を捨てる
fn expire(s: &mut Store, now: Instant) {
    while let Some(&(h, t)) = s.order.front() {
        if s.bytes <= MAX_BYTES && now.duration_since(t) < KEEP {
            break;
        }
        s.order.pop_front();
        if let Some(b) = s.blobs.remove(&h) {
            s.bytes -= b.len();
            TOTAL.fetch_sub(b.len(), Relaxed);
        }
    }
}

/// ClientCacheBlobStatus（miss・hit の番号）を読む。FuncSlice が 2 つ（数・番号の並び）
pub fn read_status(r: &mut crate::proto::io::Reader) -> crate::proto::io::Result<(Vec<u64>, Vec<u64>)> {
    let read = |r: &mut crate::proto::io::Reader| -> crate::proto::io::Result<Vec<u64>> {
        let n = r.varu32()? as usize;
        let mut v = Vec::with_capacity(n.min(4096));
        for _ in 0..n {
            v.push(r.u64()?);
        }
        Ok(v)
    };
    let miss = read(r)?;
    let hit = read(r)?;
    Ok((miss, hit))
}

/// ClientCacheBlobStatus への返事（ClientCacheMissResponse）。頼まれた（miss）blob のうち覚えている物を返す。
/// 覚えていない番号は返せない（数えて返す）。hit は何もしない（BDS も全部 hit のとき空の返事を送る）
pub fn respond(conn: ConnId, miss: &[u64], _hit: &[u64]) -> (Vec<u8>, usize) {
    let g = ON.lock().unwrap();
    let s = g.as_ref().and_then(|m| m.get(&conn));
    let mut found: Vec<(u64, &[u8])> = vec![];
    let mut lost = 0;
    for h in miss {
        match s.and_then(|s| s.blobs.get(h)) {
            Some(b) => found.push((*h, b)),
            None => lost += 1,
        }
    }
    (miss_response(&found), lost)
}

pub fn miss_response(blobs: &[(u64, &[u8])]) -> Vec<u8> {
    packet(ID_MISS_RESPONSE, |w| {
        w.varu32(blobs.len() as u32);
        for (h, b) in blobs {
            w.u64(*h).byte_slice(b);
        }
    })
}

const P1: u64 = 11400714785074694791;
const P2: u64 = 14029467366897019727;
const P3: u64 = 1609587929392839161;
const P4: u64 = 9650029242287828579;
const P5: u64 = 2870177450012600261;

fn round(acc: u64, input: u64) -> u64 {
    acc.wrapping_add(input.wrapping_mul(P2)).rotate_left(31).wrapping_mul(P1)
}

fn merge(acc: u64, v: u64) -> u64 {
    (acc ^ round(0, v)).wrapping_mul(P1).wrapping_add(P4)
}

fn le64(b: &[u8]) -> u64 {
    u64::from_le_bytes(b[..8].try_into().unwrap())
}

/// xxhash64（seed 0）。クライアントは blob の番号をこれで確かめる（BDS の番号と一致することを tools/blobcap で確かめた）
pub fn xxh64(b: &[u8]) -> u64 {
    let n = b.len();
    let mut i = 0;
    let mut h: u64;
    if n >= 32 {
        let (mut v1, mut v2, mut v3, mut v4) = (P1.wrapping_add(P2), P2, 0u64, 0u64.wrapping_sub(P1));
        while i + 32 <= n {
            v1 = round(v1, le64(&b[i..]));
            v2 = round(v2, le64(&b[i + 8..]));
            v3 = round(v3, le64(&b[i + 16..]));
            v4 = round(v4, le64(&b[i + 24..]));
            i += 32;
        }
        h = v1.rotate_left(1).wrapping_add(v2.rotate_left(7)).wrapping_add(v3.rotate_left(12)).wrapping_add(v4.rotate_left(18));
        h = merge(h, v1);
        h = merge(h, v2);
        h = merge(h, v3);
        h = merge(h, v4);
    } else {
        h = P5;
    }
    h = h.wrapping_add(n as u64);
    while i + 8 <= n {
        h ^= round(0, le64(&b[i..]));
        h = h.rotate_left(27).wrapping_mul(P1).wrapping_add(P4);
        i += 8;
    }
    while i + 4 <= n {
        h ^= (u32::from_le_bytes(b[i..i + 4].try_into().unwrap()) as u64).wrapping_mul(P1);
        h = h.rotate_left(23).wrapping_mul(P2).wrapping_add(P3);
        i += 4;
    }
    while i < n {
        h ^= (b[i] as u64).wrapping_mul(P5);
        h = h.rotate_left(11).wrapping_mul(P1);
        i += 1;
    }
    h ^= h >> 33;
    h = h.wrapping_mul(P2);
    h ^= h >> 29;
    h = h.wrapping_mul(P3);
    h ^= h >> 32;
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xxh64_known() {
        assert_eq!(xxh64(b""), 0xEF46DB3751D8E999);
        assert_eq!(xxh64(b"abc"), 0x44BC2CF5AD770999);
        // 32 バイト以上の道（tools/blobcap の Go と同じ値。Go の方は BDS の blob 10735 個で番号が合った）
        let b: Vec<u8> = (0..100u8).collect();
        assert_eq!(xxh64(&b), 0x6ac1e58032166597);
    }

    #[test]
    fn store_and_respond() {
        set(9001, true);
        put(9001, vec![(1, vec![1, 2, 3]), (2, vec![4])]);
        let (p, lost) = respond(9001, &[1, 3], &[2]);
        assert_eq!(lost, 1);
        // 見出し 136（varint 2 バイト）・数 1・番号 1・長さ 3・中身
        let mut r = crate::proto::io::Reader::new(&p);
        assert_eq!(r.varu32().unwrap() & 0x3ff, 136);
        assert_eq!(r.varu32().unwrap(), 1);
        assert_eq!(r.u64().unwrap(), 1);
        assert_eq!(r.byte_slice().unwrap(), &[1, 2, 3]);
        // 返しても捨てない（同じ地形の番号を続けて頼まれる）
        let (_, lost) = respond(9001, &[1, 2], &[]);
        assert_eq!(lost, 0);
        forget(9001);
        assert!(!is_on(9001));
    }
}
