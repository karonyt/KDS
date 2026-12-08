//! Bedrock のワールド（LevelDB の中身）のキーと、サブチャンクの形。

use crate::proto::io::Reader;
use crate::proto::nbt::{self, Enc};

pub const TAG_DATA3D: u8 = 0x2b;
pub const TAG_VERSION: u8 = 0x2c;
pub const TAG_SUBCHUNK: u8 = 0x2f;
pub const TAG_BLOCK_ENTITY: u8 = 0x31;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ChunkPos {
    pub x: i32,
    pub z: i32,
    /// 0 = 地上, 1 = ネザー, 2 = エンド
    pub dim: i32,
}

impl ChunkPos {
    /// LevelDB のキーの頭（x, z, [dim]）。
    pub fn key_prefix(&self) -> Vec<u8> {
        let mut k = Vec::with_capacity(12);
        k.extend_from_slice(&self.x.to_le_bytes());
        k.extend_from_slice(&self.z.to_le_bytes());
        if self.dim != 0 {
            k.extend_from_slice(&self.dim.to_le_bytes());
        }
        k
    }
    /// LevelDB でこのチャンクのキーが並ぶ位置（地上は tag の 0x2b より前に置く）。
    pub fn order_key(&self) -> Vec<u8> {
        let mut k = self.key_prefix();
        if self.dim == 0 {
            k.push(0x2a);
        }
        k
    }
    pub fn region(&self) -> (i32, i32) {
        (self.x >> 5, self.z >> 5)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChunkKey {
    pub pos: ChunkPos,
    pub tag: u8,
    pub sub: Option<i8>,
}

impl ChunkKey {
    pub fn bytes(&self) -> Vec<u8> {
        let mut k = self.pos.key_prefix();
        k.push(self.tag);
        if let Some(s) = self.sub {
            k.push(s as u8);
        }
        k
    }
}

fn known_tag(t: u8) -> bool {
    (0x2b..=0x40).contains(&t) || t == 0x76 || t == 0x7c
}

/// チャンクのキーなら読み解く。ほかのキー（players・actorprefix・digp など）は None。
pub fn parse_chunk_key(k: &[u8]) -> Option<ChunkKey> {
    let i32_at = |o: usize| i32::from_le_bytes(k[o..o + 4].try_into().unwrap());
    let (dim, tag_at) = match k.len() {
        9 | 10 => (0, 8),
        13 | 14 => {
            let d = i32_at(8);
            if d != 1 && d != 2 {
                return None;
            }
            (d, 12)
        }
        _ => return None,
    };
    let tag = k[tag_at];
    if !known_tag(tag) {
        return None;
    }
    let sub = if k.len() == tag_at + 2 {
        if tag != TAG_SUBCHUNK {
            return None;
        }
        Some(k[tag_at + 1] as i8)
    } else {
        None
    };
    Some(ChunkKey { pos: ChunkPos { x: i32_at(0), z: i32_at(4), dim }, tag, sub })
}

/// サブチャンクの 1 層。palette はディスクの NBT（LittleEndian）をそのまま持つ。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layer {
    /// ディスクの頭の 1 バイト（bits<<1 | runtime）。
    pub header: u8,
    pub words: Vec<u32>,
    pub palette: Vec<Vec<u8>>,
}

impl Layer {
    pub fn bits(&self) -> u8 {
        self.header >> 1
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubChunk {
    pub version: u8,
    /// version 9 の y の 1 バイト
    pub y: Option<i8>,
    pub layers: Vec<Layer>,
}

pub fn word_count(bits: u8) -> usize {
    if bits == 0 {
        return 0;
    }
    let per = 32 / bits as usize;
    4096_usize.div_ceil(per)
}

/// ディスクのサブチャンク（version 8/9）を読む。最後まで読み切れなければ None。
pub fn decode_subchunk(b: &[u8]) -> Option<SubChunk> {
    let mut r = Reader::new(b);
    let version = r.u8().ok()?;
    if version != 8 && version != 9 {
        return None;
    }
    let n = r.u8().ok()?;
    let y = if version == 9 { Some(r.u8().ok()? as i8) } else { None };
    let mut layers = Vec::with_capacity(n as usize);
    for _ in 0..n {
        let header = r.u8().ok()?;
        let bits = header >> 1;
        if header & 1 != 0 || !matches!(bits, 0 | 1 | 2 | 3 | 4 | 5 | 6 | 8 | 16) {
            return None;
        }
        let raw = r.take(word_count(bits) * 4).ok()?;
        let words = raw.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
        let count = if bits == 0 { 1 } else { r.u32().ok()? as usize };
        if count == 0 || count > 4096 {
            return None;
        }
        let mut palette = Vec::with_capacity(count);
        for _ in 0..count {
            let before = r.remaining();
            let start = b.len() - before;
            nbt::read_root(&mut r, Enc::LittleEndian).ok()?;
            palette.push(b[start..b.len() - r.remaining()].to_vec());
        }
        layers.push(Layer { header, words, palette });
    }
    if r.remaining() != 0 {
        return None;
    }
    Some(SubChunk { version, y, layers })
}

pub fn encode_subchunk(s: &SubChunk) -> Vec<u8> {
    let mut out = vec![s.version, s.layers.len() as u8];
    if let Some(y) = s.y {
        out.push(y as u8);
    }
    for l in &s.layers {
        out.push(l.header);
        for w in &l.words {
            out.extend_from_slice(&w.to_le_bytes());
        }
        if l.bits() != 0 {
            out.extend_from_slice(&(l.palette.len() as u32).to_le_bytes());
        }
        for p in &l.palette {
            out.extend_from_slice(p);
        }
    }
    out
}

/// 1.13 より前のサブチャンクを version 8 の形にする（BDS は古いワールドをこう読み替えて開く）:
/// - version 0・2〜7: 数字の ID 4096 バイト + meta 4 ビット 2048 バイト（後ろの光は捨てる）。並びは今と同じ x<<8 | z<<4 | y。
/// - version 1: パレット 1 層（中身は {name, val} のこともある）。
///
/// パレットは 1.12 の名前・状態（src/world/upgrade.rs の legacy_id_meta、version 付き）にしておき、読むときに今の版へ読み替える。
/// 表に無い ID は空気。version 8・9 や読めないものは None。
pub fn decode_legacy_subchunk(b: &[u8]) -> Option<SubChunk> {
    match *b.first()? {
        1 => {
            let mut v = vec![8u8, 1];
            v.extend_from_slice(&b[1..]);
            decode_subchunk(&v)
        }
        0 | 2..=7 if b.len() >= 1 + 4096 + 2048 => {
            let (ids, meta) = (&b[1..4097], &b[4097..6145]);
            let mut pal: Vec<(u8, u8)> = vec![];
            let mut idx = vec![0usize; 4096];
            for (i, slot) in idx.iter_mut().enumerate() {
                let k = (ids[i], (meta[i >> 1] >> ((i & 1) * 4)) & 15);
                *slot = match pal.iter().position(|p| *p == k) {
                    Some(n) => n,
                    None => {
                        pal.push(k);
                        pal.len() - 1
                    }
                };
            }
            let ver = crate::world::upgrade::legacy_version();
            let palette = pal
                .iter()
                .map(|&(id, m)| {
                    let (name, st) = crate::world::upgrade::legacy_id_meta(id as u16, m as u16).map(|(n, s)| (n, s.clone())).unwrap_or(("minecraft:air", nbt::Compound::new()));
                    let c = nbt::Compound(vec![
                        ("name".into(), nbt::Value::String(name.to_string())),
                        ("states".into(), nbt::Value::Compound(st)),
                        ("version".into(), nbt::Value::Int(ver)),
                    ]);
                    nbt::to_bytes(Enc::LittleEndian, &c)
                })
                .collect::<Vec<_>>();
            let bits = [1u8, 2, 3, 4, 5, 6, 8, 16].into_iter().find(|&b| (1usize << b) >= palette.len())?;
            let per = 32 / bits as usize;
            let mut words = vec![0u32; word_count(bits)];
            for (i, &p) in idx.iter().enumerate() {
                words[i / per] |= (p as u32) << ((i % per) * bits as usize);
            }
            Some(SubChunk { version: 8, y: None, layers: vec![Layer { header: bits << 1, words, palette }] })
        }
        _ => None,
    }
}
