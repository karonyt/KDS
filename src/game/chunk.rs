//! チャンクの通信用の形（sub-chunk version 9、パレットは通信用 runtime ID = ブロックのハッシュ）。

use crate::proto::io::Writer;

pub const OVERWORLD_MIN_Y: i32 = -64;
pub const OVERWORLD_SUB_CHUNKS: usize = 24;

/// 16x16x16 のブロック（パレットと添字）。
#[derive(Clone)]
pub struct SubChunk {
    pub palette: Vec<u32>,
    /// (x<<8)|(z<<4)|y の順。
    pub indices: Vec<u16>,
}

impl SubChunk {
    pub fn filled(rid: u32) -> Self {
        Self { palette: vec![rid], indices: vec![0; 4096] }
    }
    pub fn is_uniform(&self) -> bool {
        self.palette.len() == 1
    }
    pub fn set(&mut self, x: usize, y: usize, z: usize, rid: u32) {
        let i = match self.palette.iter().position(|&p| p == rid) {
            Some(i) => i,
            None => {
                self.palette.push(rid);
                self.palette.len() - 1
            }
        };
        self.indices[(x << 8) | (z << 4) | y] = i as u16;
    }
    pub fn get(&self, x: usize, y: usize, z: usize) -> u32 {
        self.palette[self.indices[(x << 8) | (z << 4) | y] as usize]
    }
}

fn bits_for(n: usize) -> u8 {
    match n {
        0 | 1 => 0,
        2 => 1,
        3..=4 => 2,
        5..=8 => 3,
        9..=16 => 4,
        17..=32 => 5,
        33..=64 => 6,
        65..=256 => 8,
        _ => 16,
    }
}

/// パレットつきの格納を書く（通信用: 末尾ビット 1、パレットは varint32）。
pub fn write_paletted(w: &mut Writer, palette: &[u32], indices: &[u16]) {
    let bits = bits_for(palette.len());
    w.u8((bits << 1) | 1);
    if bits == 0 {
        w.vari32(palette[0] as i32);
        return;
    }
    let per_word = 32 / bits as usize;
    let words = 4096_usize.div_ceil(per_word);
    let mut buf = vec![0u32; words];
    for (i, &v) in indices.iter().enumerate() {
        let word = i / per_word;
        let shift = (i % per_word) * bits as usize;
        buf[word] |= (v as u32) << shift;
    }
    for word in buf {
        w.u32(word);
    }
    w.vari32(palette.len() as i32);
    for &p in palette {
        w.vari32(p as i32);
    }
}

pub struct Column {
    pub subs: Vec<SubChunk>,
    pub biome: u32,
}

impl Column {
    pub fn new(air: u32) -> Self {
        Self { subs: vec![SubChunk::filled(air); OVERWORLD_SUB_CHUNKS], biome: 1 }
    }

    pub fn set(&mut self, x: usize, y: i32, z: usize, rid: u32) {
        let yi = y - OVERWORLD_MIN_Y;
        if !(0..(OVERWORLD_SUB_CHUNKS as i32 * 16)).contains(&yi) {
            return;
        }
        self.subs[(yi >> 4) as usize].set(x, (yi & 15) as usize, z, rid);
    }

    /// LevelChunk の中身と、送った sub-chunk の数。
    pub fn encode_network(&self, air: u32) -> (Vec<u8>, u32) {
        let count = self
            .subs
            .iter()
            .rposition(|s| !(s.is_uniform() && s.palette[0] == air))
            .map(|i| i + 1)
            .unwrap_or(0);
        let mut w = Writer::new();
        for (i, s) in self.subs.iter().take(count).enumerate() {
            w.u8(9).u8(1).u8((i as i32 + (OVERWORLD_MIN_Y >> 4)) as u8);
            write_paletted(&mut w, &s.palette, &s.indices);
        }
        // バイオーム: sub-chunk ごとに 1 つ（全部同じ値）。
        for _ in 0..OVERWORLD_SUB_CHUNKS {
            w.u8(1).vari32(self.biome as i32);
        }
        w.u8(0); // border blocks
        (w.into_inner(), count as u32)
    }
}
