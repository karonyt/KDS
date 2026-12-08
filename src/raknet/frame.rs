//! データグラムの中身（フレーム）と ACK/NACK の符号化。

pub const FLAG_DATAGRAM: u8 = 0x80;
pub const FLAG_ACK: u8 = 0x40;
pub const FLAG_NACK: u8 = 0x20;
pub const FLAG_NEEDS_B_AND_AS: u8 = 0x04;
const SPLIT_FLAG: u8 = 0x10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Reliability {
    Unreliable = 0,
    UnreliableSequenced = 1,
    Reliable = 2,
    ReliableOrdered = 3,
    ReliableSequenced = 4,
}

impl Reliability {
    pub fn from_u8(v: u8) -> Option<Self> {
        Some(match v {
            0 => Self::Unreliable,
            1 => Self::UnreliableSequenced,
            2 => Self::Reliable,
            3 => Self::ReliableOrdered,
            4 => Self::ReliableSequenced,
            _ => return None,
        })
    }
    pub fn reliable(self) -> bool {
        matches!(self, Self::Reliable | Self::ReliableOrdered | Self::ReliableSequenced)
    }
    pub fn sequenced(self) -> bool {
        matches!(self, Self::UnreliableSequenced | Self::ReliableSequenced)
    }
    pub fn sequenced_or_ordered(self) -> bool {
        self.sequenced() || self == Self::ReliableOrdered
    }
}

#[derive(Clone, Debug)]
pub struct Split {
    pub count: u32,
    pub id: u16,
    pub index: u32,
}

#[derive(Clone, Debug)]
pub struct Frame {
    pub reliability: Reliability,
    pub message_index: u32,
    pub sequence_index: u32,
    pub order_index: u32,
    pub split: Option<Split>,
    pub content: Vec<u8>,
}

/// フレームの見出しの最大の長さ（分割なし）と、分割の見出しの長さ。
pub const FRAME_HEADER_MAX: usize = 1 + 2 + 3 + 3 + 3 + 1;
pub const SPLIT_HEADER: usize = 4 + 2 + 4;

pub fn u24(b: &[u8]) -> u32 {
    b[0] as u32 | (b[1] as u32) << 8 | (b[2] as u32) << 16
}
pub fn put_u24(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&[v as u8, (v >> 8) as u8, (v >> 16) as u8]);
}

impl Frame {
    pub fn write(&self, out: &mut Vec<u8>) {
        let mut header = (self.reliability as u8) << 5;
        if self.split.is_some() {
            header |= SPLIT_FLAG;
        }
        out.push(header);
        out.extend_from_slice(&((self.content.len() as u16) << 3).to_be_bytes());
        if self.reliability.reliable() {
            put_u24(out, self.message_index);
        }
        if self.reliability.sequenced() {
            put_u24(out, self.sequence_index);
        }
        if self.reliability.sequenced_or_ordered() {
            put_u24(out, self.order_index);
            out.push(0); // 順序チャンネル
        }
        if let Some(s) = &self.split {
            out.extend_from_slice(&s.count.to_be_bytes());
            out.extend_from_slice(&s.id.to_be_bytes());
            out.extend_from_slice(&s.index.to_be_bytes());
        }
        out.extend_from_slice(&self.content);
    }

    /// 1 つ読み、使った長さを返す。
    pub fn read(b: &[u8]) -> Result<(Frame, usize), &'static str> {
        if b.len() < 3 {
            return Err("frame: 短すぎる");
        }
        let header = b[0];
        let reliability = Reliability::from_u8(header >> 5).ok_or("frame: 不明な reliability")?;
        let is_split = header & SPLIT_FLAG != 0;
        let n = (u16::from_be_bytes([b[1], b[2]]) >> 3) as usize;
        if n == 0 {
            return Err("frame: 長さ 0");
        }
        let mut off = 3;
        let need = |off: usize, k: usize| if b.len() < off + k { Err("frame: 途中で切れている") } else { Ok(()) };
        let (mut message_index, mut sequence_index, mut order_index) = (0, 0, 0);
        if reliability.reliable() {
            need(off, 3)?;
            message_index = u24(&b[off..]);
            off += 3;
        }
        if reliability.sequenced() {
            need(off, 3)?;
            sequence_index = u24(&b[off..]);
            off += 3;
        }
        if reliability.sequenced_or_ordered() {
            need(off, 4)?;
            order_index = u24(&b[off..]);
            off += 4;
        }
        let split = if is_split {
            need(off, 10)?;
            let s = Split {
                count: u32::from_be_bytes(b[off..off + 4].try_into().unwrap()),
                id: u16::from_be_bytes([b[off + 4], b[off + 5]]),
                index: u32::from_be_bytes(b[off + 6..off + 10].try_into().unwrap()),
            };
            off += 10;
            Some(s)
        } else {
            None
        };
        need(off, n)?;
        let content = b[off..off + n].to_vec();
        Ok((Frame { reliability, message_index, sequence_index, order_index, split, content }, off + n))
    }
}

/// ACK/NACK の本体を書く（先頭のフラグの 1 バイトは呼ぶ側）。入りきった数を返す。
pub fn write_ack(out: &mut Vec<u8>, seqs: &mut Vec<u32>, max_len: usize) -> usize {
    seqs.sort_unstable();
    seqs.dedup();
    let count_at = out.len();
    out.extend_from_slice(&[0, 0]);
    let mut records: u16 = 0;
    let mut used = 0;
    let mut i = 0;
    while i < seqs.len() && out.len() + 7 <= max_len {
        let first = seqs[i];
        let mut last = first;
        let mut j = i + 1;
        while j < seqs.len() && seqs[j] == last + 1 {
            last = seqs[j];
            j += 1;
        }
        if first == last {
            out.push(1);
            put_u24(out, first);
        } else {
            out.push(0);
            put_u24(out, first);
            put_u24(out, last);
        }
        records += 1;
        used += j - i;
        i = j;
    }
    out[count_at..count_at + 2].copy_from_slice(&records.to_be_bytes());
    used
}

pub fn read_ack(b: &[u8]) -> Result<Vec<u32>, &'static str> {
    const MAX: usize = 8192;
    if b.len() < 2 {
        return Err("ack: 短すぎる");
    }
    let n = u16::from_be_bytes([b[0], b[1]]);
    let mut off = 2;
    let mut out = Vec::new();
    for _ in 0..n {
        match b.get(off) {
            Some(0) => {
                if b.len() < off + 7 {
                    return Err("ack: 途中で切れている");
                }
                let (s, e) = (u24(&b[off + 1..]), u24(&b[off + 4..]));
                if e < s || out.len() + (e - s) as usize > MAX {
                    return Err("ack: 範囲が大きすぎる");
                }
                out.extend(s..=e);
                off += 7;
            }
            Some(1) => {
                if b.len() < off + 4 || out.len() >= MAX {
                    return Err("ack: 途中で切れている");
                }
                out.push(u24(&b[off + 1..]));
                off += 4;
            }
            _ => return Err("ack: 不明な記録"),
        }
    }
    Ok(out)
}
