//! パケットのまとめ（batch）。NetherNet では 0xfe の見出しも暗号化も無い。
//! NetworkSettings を送った後は、先頭 1 バイトが圧縮の種類（0=flate, 0xff=なし）。

use super::io::{DecodeError, Reader, Result, Writer};
use flate2::Compression;
use flate2::read::DeflateDecoder;
use std::io::Read;
use std::sync::Mutex;

/// 計測: まとめた量（圧縮の前・後のバイト数。KARO_PERF_STATS で出す）
pub static RAW_BYTES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static OUT_BYTES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn count(raw: usize, out: &[u8]) {
    use std::sync::atomic::Ordering::Relaxed;
    RAW_BYTES.fetch_add(raw as u64, Relaxed);
    OUT_BYTES.fetch_add(out.len() as u64, Relaxed);
}

/// 使い回す圧縮の器
static COMPRESSORS: Mutex<Vec<flate2::Compress>> = Mutex::new(Vec::new());

pub const COMPRESSION_FLATE: u16 = 0;
pub const COMPRESSION_NONE: u16 = 0xffff;
/// 1 つのまとめを展開したときの上限。
pub const MAX_DECOMPRESSED: usize = 16 << 20;

#[derive(Clone, Copy)]
pub struct BatchCodec {
    pub compression_enabled: bool,
    pub threshold: usize,
    /// 相手の protocol（0 = まだ知らない）。26.70 の人には送る前に形を直す（v2670.rs）
    pub proto: i32,
}

impl BatchCodec {
    pub fn new() -> Self {
        Self { compression_enabled: false, threshold: 256, proto: 0 }
    }

    pub fn encode(&self, packets: &[Vec<u8>]) -> Vec<u8> {
        let mut body = vec![];
        for p in packets {
            append(&mut body, p);
        }
        self.encode_body(&body)
    }

    /// 長さ付きで並べた中身（append で作ったもの）をまとめにする
    pub fn encode_body(&self, body: &[u8]) -> Vec<u8> {
        let up;
        let body: &[u8] = if self.proto != 0 && super::v2670::is_new(self.proto) {
            up = super::v2670::upgrade_body(body);
            &up
        } else {
            body
        };
        if !self.compression_enabled {
            return body.to_vec();
        }
        if body.len() < self.threshold {
            let mut out = Vec::with_capacity(body.len() + 1);
            out.push(0xff);
            out.extend_from_slice(body);
            count(body.len(), &out);
            return out;
        }
        // 圧縮の器（数百 KB の表）は作るのが高いので、使い回す（スレッドをまたいで貸し借り）
        let mut c = COMPRESSORS.lock().unwrap().pop().unwrap_or_else(|| flate2::Compress::new(Compression::new(6), false));
        c.reset();
        let mut out = Vec::with_capacity(body.len() / 2 + 64);
        out.push(0);
        loop {
            let done = c.total_in() as usize;
            match c.compress_vec(&body[done..], &mut out, flate2::FlushCompress::Finish) {
                Ok(flate2::Status::StreamEnd) => break,
                Ok(_) => out.reserve(out.capacity().max(256)),
                Err(e) => panic!("deflate: {e}"),
            }
        }
        let mut pool = COMPRESSORS.lock().unwrap();
        if pool.len() < 16 {
            pool.push(c);
        }
        drop(pool);
        count(body.len(), &out);
        out
    }

    pub fn decode(&self, data: &[u8]) -> Result<Vec<Vec<u8>>> {
        self.decode_limit(data, MAX_DECOMPRESSED)
    }

    /// 展開した大きさの上限を決めて読む（入る前は小さく。src/game/session.rs）
    pub fn decode_limit(&self, data: &[u8], max: usize) -> Result<Vec<Vec<u8>>> {
        if data.len() > max {
            return Err(DecodeError("batch: 大きすぎる".into()));
        }
        let body: std::borrow::Cow<[u8]> = if self.compression_enabled {
            let Some((&alg, rest)) = data.split_first() else {
                return Err(DecodeError("batch: 空".into()));
            };
            match alg {
                0xff => rest.into(),
                0 => {
                    let mut out = Vec::new();
                    DeflateDecoder::new(rest)
                        .take(max as u64 + 1)
                        .read_to_end(&mut out)
                        .map_err(|e| DecodeError(format!("batch: 展開できない: {e}")))?;
                    if out.len() > max {
                        return Err(DecodeError(format!("batch: 展開すると大きすぎる（{} バイトより大きい・圧縮 {} バイト）", max, rest.len())));
                    }
                    out.into()
                }
                a => return Err(DecodeError(format!("batch: 知らない圧縮 {a}"))),
            }
        } else {
            data.into()
        };
        let mut r = Reader::new(&body);
        let mut out = vec![];
        while r.remaining() > 0 {
            out.push(r.byte_slice()?.to_vec());
            if out.len() > 4096 {
                return Err(DecodeError("batch: パケットが多すぎる".into()));
            }
        }
        Ok(out)
    }
}

/// まとめの中身（長さ付きで並べたもの）にパケットを 1 つ足す。
/// パケットごとに Vec を作らず、送る人ごとの 1 本の列へ直接書く（全員へ配る動きが多いので）。
pub fn append(body: &mut Vec<u8>, p: &[u8]) {
    count_sent(p);
    let mut n = p.len() as u32;
    while n >= 0x80 {
        body.push((n as u8) | 0x80);
        n >>= 7;
    }
    body.push(n as u8);
    body.extend_from_slice(p);
}

/// 送ったパケットの種類ごとの数とバイト（圧縮前。10 分ごとに sent_report でログへ。12/21 クライアントのラグの的を決めるため）
static SENT_N: [std::sync::atomic::AtomicU64; 1024] = [const { std::sync::atomic::AtomicU64::new(0) }; 1024];
static SENT_B: [std::sync::atomic::AtomicU64; 1024] = [const { std::sync::atomic::AtomicU64::new(0) }; 1024];

#[inline]
fn count_sent(p: &[u8]) {
    use std::sync::atomic::Ordering::Relaxed;
    // 見出しは varint（下の 10 ビットが ID）
    let id = match p {
        [a, ..] if a & 0x80 == 0 => *a as usize,
        [a, b, ..] => ((*a & 0x7f) as usize | ((*b as usize & 0x7f) << 7)) & 0x3ff,
        _ => return,
    };
    SENT_N[id].fetch_add(1, Relaxed);
    SENT_B[id].fetch_add(p.len() as u64, Relaxed);
}

/// 送った量の多い種類から top 個（ID, 数, バイト）と合計バイト。数え直す（0 に戻す）
pub fn sent_report(top: usize) -> (Vec<(usize, u64, u64)>, u64) {
    use std::sync::atomic::Ordering::Relaxed;
    let mut v: Vec<(usize, u64, u64)> = (0..1024).map(|i| (i, SENT_N[i].swap(0, Relaxed), SENT_B[i].swap(0, Relaxed))).filter(|x| x.1 > 0).collect();
    let total = v.iter().map(|x| x.2).sum();
    v.sort_by(|a, b| b.2.cmp(&a.2));
    v.truncate(top);
    (v, total)
}

/// パケットの見出し（ID と sub-client）。
pub fn write_header(w: &mut Writer, id: u32) {
    w.varu32(id & 0x3ff);
}
pub fn read_header(r: &mut Reader) -> Result<u32> {
    Ok(r.varu32()? & 0x3ff)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip() {
        let pk = vec![vec![1u8, 2, 3], vec![7u8; 5000]];
        for c in [false, true] {
            let codec = BatchCodec { compression_enabled: c, threshold: 256, proto: 0 };
            assert_eq!(codec.decode(&codec.encode(&pk)).unwrap(), pk);
            // append で並べたものと Writer の byte_slice は同じ
            let mut w = Writer::new();
            let mut b = vec![];
            for p in &pk {
                w.byte_slice(p);
                append(&mut b, p);
            }
            assert_eq!(w.into_inner(), b);
            // 使い回した器でも同じに戻る（大きいもの・小さいもの）
            let big: Vec<Vec<u8>> = (0..300).map(|i| (0..1000).map(|j| ((i * 7 + j * 13) % 251) as u8).collect()).collect();
            assert_eq!(codec.decode(&codec.encode(&big)).unwrap(), big);
            assert_eq!(codec.decode(&codec.encode(&pk)).unwrap(), pk);
        }
    }
}
