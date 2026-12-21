//! 入るまで（ログイン・リソースパック・読み込み）の守り。入ってからは anticheat/packets.rs が数と大きさを見る。
//!
//! - まとめの大きさ: 届いたままで 4MB、展開して 16MB まで（入ってからと同じ）。
//!   12/18 #1570: スキンの大きい人のログインが展開して 4MB を超え、ロビーにも Earth にも入れなかった（理由が出ず terracotta に見えた）。
//! - まとめの数: 入るまでに 1 秒 60 個（ため 300）。パックを取る人は 1 つずつ頼むので、ふつうは 1 秒に数十。
//! - ログインまで（NetworkSettings・Login）は合わせて 16 個まで。
//! - パックの部分: 同じ部分は 2 回まで、全部で（部分の数 × 2 + 64）回まで。
//! - 入るまでの時間と、黙っている時間は main.rs が見る（PRE_IDLE・PRE_TOTAL）。

use std::collections::HashMap;
use std::time::{Duration, Instant};

pub const PRE_MAX_DECOMPRESSED: usize = crate::proto::batch::MAX_DECOMPRESSED;
/// 届いたまま（圧縮のまま）の大きさの上限
pub const PRE_MAX_RAW: usize = 4 << 20;
const RATE: f32 = 60.0;
const BURST: f32 = 300.0;
const LOGIN_BATCHES: u32 = 16;
/// 入るまでに何も届かない時間の上限（パックを取る人は取り続けるので、黙るのは止まったとき）
pub const PRE_IDLE: Duration = Duration::from_secs(60);
/// 入るまでの時間の上限（遅い回線で 40MB のパックを取っても間に合う長さ）
pub const PRE_TOTAL: Duration = Duration::from_secs(15 * 60);

pub struct PreGame {
    pub born: Instant,
    pub last: Instant,
    tokens: f32,
    at: Instant,
    login_batches: u32,
    chunks: HashMap<(String, u32), u8>,
    chunk_total: u64,
}

impl Default for PreGame {
    fn default() -> Self {
        let now = Instant::now();
        Self { born: now, last: now, tokens: BURST, at: now, login_batches: 0, chunks: HashMap::new(), chunk_total: 0 }
    }
}

impl PreGame {
    /// まとめ 1 つ。切るなら理由
    pub fn on_batch(&mut self, logging_in: bool, raw_len: usize) -> Option<&'static str> {
        let now = Instant::now();
        self.last = now;
        if raw_len > PRE_MAX_RAW {
            return Some("入る前のまとめが大きすぎる");
        }
        if logging_in {
            self.login_batches += 1;
            if self.login_batches > LOGIN_BATCHES {
                return Some("ログインまでのまとめが多すぎる");
            }
        }
        self.tokens = (self.tokens + now.duration_since(self.at).as_secs_f32() * RATE).min(BURST);
        self.at = now;
        if self.tokens < 1.0 {
            return Some("入る前のまとめが多すぎる");
        }
        self.tokens -= 1.0;
        None
    }

    /// パックの部分を 1 つ求められた。送ってよいか
    pub fn allow_pack_chunk(&mut self, pack: &str, index: u32, total_chunks: u64) -> bool {
        self.chunk_total += 1;
        if self.chunk_total > total_chunks * 2 + 64 {
            return false;
        }
        if self.chunks.len() > 100_000 {
            return false;
        }
        let key = (pack.split('_').next().unwrap_or(pack).to_ascii_lowercase(), index);
        let n = self.chunks.entry(key).or_insert(0);
        *n += 1;
        *n <= 2
    }

    /// 入るのを待ちすぎた・黙りすぎた
    /// in_packs: パックの段（URL のパックを取っている間はクライアントが黙るので、黙っている時間は見ない）
    pub fn expired(&self, now: Instant, in_packs: bool) -> Option<&'static str> {
        if !in_packs && now.duration_since(self.last) > PRE_IDLE {
            Some("入る途中で応答がない")
        } else if now.duration_since(self.born) > PRE_TOTAL {
            Some("入るまでに時間がかかりすぎた")
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn limits() {
        let mut p = PreGame::default();
        for _ in 0..LOGIN_BATCHES {
            assert!(p.on_batch(true, 100).is_none());
        }
        assert!(p.on_batch(true, 100).is_some());
        let mut p = PreGame::default();
        assert!(p.on_batch(false, PRE_MAX_RAW + 1).is_some());
        let mut n = 0;
        while p.on_batch(false, 10).is_none() {
            n += 1;
        }
        assert!(n >= 299 && n < 320, "{n}");
        let mut p = PreGame::default();
        assert!(p.allow_pack_chunk("a_1.0.0", 0, 10));
        assert!(p.allow_pack_chunk("A", 0, 10));
        assert!(!p.allow_pack_chunk("a", 0, 10));
        // 上限は 片の総数×2+64（ここでは 84 回）。ここまで 3 回呼んだので、81 回足すと上限ちょうど
        for i in 1..82 {
            assert!(p.allow_pack_chunk("a", i, 10), "{i}");
        }
        assert!(!p.allow_pack_chunk("a", 200, 10));
    }
}
