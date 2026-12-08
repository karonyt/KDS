//! データチャンネルのメッセージ: 先頭 1 バイトが「この後に続く片の数」、残りが中身。

/// 1 片の中身の最大（SCTP の max-message-size 262144 から 1 バイト引いた値）。
pub const MAX_SEGMENT_PAYLOAD: usize = 262_143;

pub fn split(data: &[u8], seg: usize) -> Result<Vec<Vec<u8>>, &'static str> {
    if data.is_empty() {
        return Ok(vec![]);
    }
    let total = (data.len() - 1) / seg + 1;
    if total > 255 {
        return Err("segment: 大きすぎる");
    }
    Ok(data
        .chunks(seg)
        .enumerate()
        .map(|(i, c)| {
            let mut v = Vec::with_capacity(c.len() + 1);
            v.push((total - 1 - i) as u8);
            v.extend_from_slice(c);
            v
        })
        .collect())
}

/// クライアントから届く 1 つのまとめ（片をつないだもの）の上限。いちばん大きいのはログイン（スキンつき）で数百 KB〜数 MB。
/// 片の数（最大 256 × 256KB = 64MB）だけで決めると、1 人が 64MB ずつメモリを取れてしまう。
pub const MAX_MESSAGE: usize = 8 << 20;

#[derive(Default)]
pub struct Reassembler {
    expect: Option<u8>,
    buf: Vec<u8>,
}

impl Reassembler {
    /// 1 片を受け取る。揃えば中身を返す。
    pub fn push(&mut self, msg: &[u8]) -> Result<Option<Vec<u8>>, &'static str> {
        if msg.len() < 2 {
            return Err("segment: 短すぎる");
        }
        let remaining = msg[0];
        if let Some(e) = self.expect {
            if e != remaining {
                return Err("segment: 片の数が合わない");
            }
        }
        if self.buf.len() + msg.len() - 1 > MAX_MESSAGE {
            return Err("segment: まとめが大きすぎる");
        }
        self.buf.extend_from_slice(&msg[1..]);
        if remaining == 0 {
            self.expect = None;
            return Ok(Some(std::mem::take(&mut self.buf)));
        }
        self.expect = Some(remaining - 1);
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip() {
        let data: Vec<u8> = (0..25_000u32).map(|i| i as u8).collect();
        let segs = split(&data, 10_000).unwrap();
        assert_eq!(segs.len(), 3);
        assert_eq!(segs[0][0], 2);
        let mut r = Reassembler::default();
        assert!(r.push(&segs[0]).unwrap().is_none());
        assert!(r.push(&segs[1]).unwrap().is_none());
        assert_eq!(r.push(&segs[2]).unwrap().unwrap(), data);
    }
}
