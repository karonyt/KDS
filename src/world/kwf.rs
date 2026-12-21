//! KWF（Karo World Format）: 軽くて壊れにくい独自のワールド形式。
//!
//! world/
//!   kwf.json                 形式の版と、元のワールドの情報
//!   level.dat                元の level.dat（そのまま）
//!   globals.kwg              チャンク以外のキー（プレイヤー・エンティティなど）
//!   region/<dim>/r.<rx>.<rz>.kwr   32×32 チャンク
//!
//! リージョンファイル:
//!   0      "KWR1" u32:版
//!   8      u64:状態表の位置 u32:長さ u32:CRC32
//!   24     1024 × (u64:位置 u32:長さ u32:CRC32)   チャンクは (z&31)*32+(x&31)
//!   16408  中身（チャンクごとに raw deflate、最後に状態表）
//! 状態表は、ブロック状態の NBT（LittleEndian、元の並びのまま）を重複なく並べたもの。
//! チャンクのサブチャンクは、状態表の番号で palette を持つ。
//! 知らない記録はバイト列のまま持つので、LevelDB へ戻すと元と同じになる。

use super::bedrock::{self, ChunkKey, ChunkPos, Layer, SubChunk};
use crate::proto::io::{Reader, Writer};
use flate2::Crc;
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// 試験用（source.rs の KARO_TEST_CRASH_IN_SAVE）: 次のリージョンの書き込みの途中で落ちる
pub static CRASH_MID_WRITE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// 試験用: 入れ替えの一覧を書いたあとで落ちる
pub static CRASH_AFTER_JOURNAL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub const REGION_MAGIC: &[u8; 4] = b"KWR1";
pub const REGION_VERSION: u32 = 1;
pub const HEADER_SIZE: u64 = 24 + 1024 * 16;
const MAX_CHUNK: usize = 64 << 20;

fn err<T>(m: impl Into<String>) -> io::Result<T> {
    Err(io::Error::new(io::ErrorKind::InvalidData, m.into()))
}

pub fn crc32(b: &[u8]) -> u32 {
    let mut c = Crc::new();
    c.update(b);
    c.sum()
}

fn deflate(b: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::DeflateEncoder::new(Vec::with_capacity(b.len() / 3), flate2::Compression::new(6));
    e.write_all(b).unwrap();
    e.finish().unwrap()
}

fn inflate(b: &[u8], limit: usize) -> io::Result<Vec<u8>> {
    let mut out = vec![];
    flate2::read::DeflateDecoder::new(b).take(limit as u64 + 1).read_to_end(&mut out)?;
    if out.len() > limit {
        return err("kwf: 展開すると大きすぎる");
    }
    Ok(out)
}

/// チャンクの記録 1 つ。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Payload {
    Raw(Vec<u8>),
    /// palette は状態表の番号
    Sub { version: u8, y: Option<i8>, layers: Vec<(u8, Vec<u32>, Vec<u32>)> },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub tag: u8,
    pub sub: Option<i8>,
    pub payload: Payload,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Chunk {
    pub entries: Vec<Entry>,
}

/// リージョンの状態表。
#[derive(Default)]
pub struct States {
    pub list: Vec<Vec<u8>>,
    index: HashMap<Vec<u8>, u32>,
}

impl States {
    pub fn intern(&mut self, nbt: &[u8]) -> u32 {
        if let Some(&i) = self.index.get(nbt) {
            return i;
        }
        let i = self.list.len() as u32;
        self.list.push(nbt.to_vec());
        self.index.insert(nbt.to_vec(), i);
        i
    }
    fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.varu32(self.list.len() as u32);
        for s in &self.list {
            w.byte_slice(s);
        }
        w.into_inner()
    }
    fn decode(b: &[u8]) -> io::Result<Self> {
        let mut r = Reader::new(b);
        let n = r.varu32().map_err(io::Error::other)?;
        let mut s = States::default();
        for _ in 0..n {
            let v = r.byte_slice().map_err(io::Error::other)?;
            s.list.push(v.to_vec());
        }
        s.index = s.list.iter().enumerate().map(|(i, v)| (v.clone(), i as u32)).collect();
        Ok(s)
    }
}

/// LevelDB の 1 記録を Entry にする。サブチャンクは読み解いて、戻して同じになるときだけ形を変える。
pub fn entry_from_record(key: &ChunkKey, value: &[u8], states: &mut States) -> (Entry, bool) {
    if key.tag == bedrock::TAG_SUBCHUNK {
        if let Some(sc) = bedrock::decode_subchunk(value) {
            if bedrock::encode_subchunk(&sc) == value {
                let layers = sc
                    .layers
                    .iter()
                    .map(|l| (l.header, l.words.clone(), l.palette.iter().map(|p| states.intern(p)).collect()))
                    .collect();
                return (Entry { tag: key.tag, sub: key.sub, payload: Payload::Sub { version: sc.version, y: sc.y, layers } }, true);
            }
        }
        // 1.13 より前の形（数字の ID・meta）は version 8 にして持つ（BDS と同じく開くときに読み替える。書き出しは今の形になる）
        if let Some(sc) = bedrock::decode_legacy_subchunk(value) {
            let layers = sc.layers.iter().map(|l| (l.header, l.words.clone(), l.palette.iter().map(|p| states.intern(p)).collect())).collect();
            return (Entry { tag: key.tag, sub: key.sub, payload: Payload::Sub { version: sc.version, y: sc.y, layers } }, true);
        }
        return (Entry { tag: key.tag, sub: key.sub, payload: Payload::Raw(value.to_vec()) }, false);
    }
    (Entry { tag: key.tag, sub: key.sub, payload: Payload::Raw(value.to_vec()) }, true)
}

/// Entry を LevelDB の値へ戻す。
pub fn entry_value(e: &Entry, states: &States) -> io::Result<Vec<u8>> {
    match &e.payload {
        Payload::Raw(v) => Ok(v.clone()),
        Payload::Sub { version, y, layers } => {
            let mut ls = vec![];
            for (h, words, pal) in layers {
                let mut palette = vec![];
                for &i in pal {
                    palette.push(states.list.get(i as usize).cloned().ok_or_else(|| io::Error::other("kwf: 状態表の番号が範囲外"))?);
                }
                ls.push(Layer { header: *h, words: words.clone(), palette });
            }
            Ok(bedrock::encode_subchunk(&SubChunk { version: *version, y: *y, layers: ls }))
        }
    }
}

pub fn encode_chunk(pos: ChunkPos, c: &Chunk) -> Vec<u8> {
    let mut w = Writer::new();
    w.u8(1).vari32(pos.x).vari32(pos.z).vari32(pos.dim);
    w.varu32(c.entries.len() as u32);
    for e in &c.entries {
        let decoded = matches!(e.payload, Payload::Sub { .. });
        w.u8(e.tag).u8(e.sub.is_some() as u8 | (decoded as u8) << 1);
        if let Some(s) = e.sub {
            w.i8(s);
        }
        match &e.payload {
            Payload::Raw(v) => {
                w.byte_slice(v);
            }
            Payload::Sub { version, y, layers } => {
                w.u8(*version).u8(y.is_some() as u8).i8(y.unwrap_or(0)).u8(layers.len() as u8);
                for (h, words, pal) in layers {
                    w.u8(*h).varu32(words.len() as u32);
                    for x in words {
                        w.u32(*x);
                    }
                    w.varu32(pal.len() as u32);
                    for p in pal {
                        w.varu32(*p);
                    }
                }
            }
        }
    }
    w.into_inner()
}

pub fn decode_chunk(b: &[u8]) -> io::Result<(ChunkPos, Chunk)> {
    let e = |x: crate::proto::io::DecodeError| io::Error::new(io::ErrorKind::InvalidData, x.0);
    let mut r = Reader::new(b);
    if r.u8().map_err(e)? != 1 {
        return err("kwf: チャンクの版が違う");
    }
    let pos = ChunkPos { x: r.vari32().map_err(e)?, z: r.vari32().map_err(e)?, dim: r.vari32().map_err(e)? };
    let n = r.varu32().map_err(e)?;
    let mut c = Chunk::default();
    for _ in 0..n {
        let tag = r.u8().map_err(e)?;
        let flags = r.u8().map_err(e)?;
        let sub = if flags & 1 != 0 { Some(r.u8().map_err(e)? as i8) } else { None };
        let payload = if flags & 2 != 0 {
            let version = r.u8().map_err(e)?;
            let has_y = r.u8().map_err(e)? != 0;
            let yv = r.u8().map_err(e)? as i8;
            let nl = r.u8().map_err(e)?;
            let mut layers = vec![];
            for _ in 0..nl {
                let h = r.u8().map_err(e)?;
                let nw = r.varu32().map_err(e)? as usize;
                if nw > 4096 {
                    return err("kwf: words が多すぎる");
                }
                let mut words = Vec::with_capacity(nw);
                for _ in 0..nw {
                    words.push(r.u32().map_err(e)?);
                }
                let np = r.varu32().map_err(e)? as usize;
                if np > 4096 {
                    return err("kwf: palette が多すぎる");
                }
                let mut pal = Vec::with_capacity(np);
                for _ in 0..np {
                    pal.push(r.varu32().map_err(e)?);
                }
                layers.push((h, words, pal));
            }
            Payload::Sub { version, y: has_y.then_some(yv), layers }
        } else {
            Payload::Raw(r.byte_slice().map_err(e)?.to_vec())
        };
        c.entries.push(Entry { tag, sub, payload });
    }
    Ok((pos, c))
}

fn tempfile_placeholder() -> io::Result<File> {
    // 中身の無いリージョンは読まない（locs が全部 0）。開ければ何でもよい: Linux は /dev/null、Windows は NUL
    File::open(if cfg!(windows) { "NUL" } else { "/dev/null" })
}

pub fn region_path(root: &Path, dim: i32, rx: i32, rz: i32) -> PathBuf {
    root.join("region").join(dim.to_string()).join(format!("r.{rx}.{rz}.kwr"))
}

fn slot(pos: ChunkPos) -> usize {
    ((pos.z & 31) * 32 + (pos.x & 31)) as usize
}

#[derive(Clone, Copy, Default)]
struct Loc {
    off: u64,
    len: u32,
    crc: u32,
}

/// 取り込み中のリージョン（チャンクを後ろへ足していき、最後に状態表と頭を書く）。
struct RegionAppender {
    path: PathBuf,
    locs: Vec<Loc>,
    end: u64,
    states: States,
}

/// LevelDB から取り込むときの書き手。書き終わるまで別名のフォルダに置く。
pub struct ImportWriter {
    root: PathBuf,
    globals: GlobalsWriter,
    regions: HashMap<(i32, i32, i32), RegionAppender>,
    pub chunks: u64,
    pub raw_subchunks: u64,
}

impl ImportWriter {
    pub fn create(root: &Path) -> io::Result<Self> {
        if root.exists() {
            return err(format!("{} がもうある", root.display()));
        }
        fs::create_dir_all(root.join("region"))?;
        let globals = GlobalsWriter::create(root)?;
        Ok(Self { root: root.into(), globals, regions: HashMap::new(), chunks: 0, raw_subchunks: 0 })
    }

    pub fn add_global(&mut self, k: &[u8], v: &[u8]) -> io::Result<()> {
        self.globals.add(k, v)
    }

    /// 1 チャンク分の LevelDB 記録（キーの順）を足す。
    pub fn add_chunk(&mut self, pos: ChunkPos, records: &[(ChunkKey, Vec<u8>)]) -> io::Result<()> {
        let (rx, rz) = pos.region();
        let key = (pos.dim, rx, rz);
        if !self.regions.contains_key(&key) {
            let path = region_path(&self.root, pos.dim, rx, rz);
            fs::create_dir_all(path.parent().unwrap())?;
            let mut f = File::create(&path)?;
            f.write_all(&vec![0u8; HEADER_SIZE as usize])?;
            self.regions.insert(key, RegionAppender { path, locs: vec![Loc::default(); 1024], end: HEADER_SIZE, states: States::default() });
        }
        let reg = self.regions.get_mut(&key).unwrap();
        if reg.locs[slot(pos)].len != 0 {
            return err(format!("kwf: チャンク {pos:?} が 2 回来た"));
        }
        let mut c = Chunk::default();
        for (k, v) in records {
            let (e, ok) = entry_from_record(k, v, &mut reg.states);
            if !ok {
                self.raw_subchunks += 1;
            }
            c.entries.push(e);
        }
        let blob = deflate(&encode_chunk(pos, &c));
        let mut f = OpenOptions::new().write(true).open(&reg.path)?;
        f.seek(SeekFrom::Start(reg.end))?;
        f.write_all(&blob)?;
        reg.locs[slot(pos)] = Loc { off: reg.end, len: blob.len() as u32, crc: crc32(&blob) };
        reg.end += blob.len() as u64;
        self.chunks += 1;
        Ok(())
    }

    /// 状態表と頭を書いて、全部 fsync する。
    pub fn finish(self, meta: &serde_json::Value) -> io::Result<(usize, u64)> {
        let n = self.regions.len();
        for (_, reg) in self.regions {
            let st = deflate(&reg.states.encode());
            let mut f = OpenOptions::new().write(true).open(&reg.path)?;
            f.seek(SeekFrom::Start(reg.end))?;
            f.write_all(&st)?;
            let mut h = Vec::with_capacity(HEADER_SIZE as usize);
            h.extend_from_slice(REGION_MAGIC);
            h.extend_from_slice(&REGION_VERSION.to_le_bytes());
            h.extend_from_slice(&reg.end.to_le_bytes());
            h.extend_from_slice(&(st.len() as u32).to_le_bytes());
            h.extend_from_slice(&crc32(&st).to_le_bytes());
            for l in &reg.locs {
                h.extend_from_slice(&l.off.to_le_bytes());
                h.extend_from_slice(&l.len.to_le_bytes());
                h.extend_from_slice(&l.crc.to_le_bytes());
            }
            f.seek(SeekFrom::Start(0))?;
            f.write_all(&h)?;
            f.sync_all()?;
        }
        let gn = self.globals.finish()?;
        super::leveldb::write_synced(&self.root.join("kwf.json"), serde_json::to_string_pretty(meta).unwrap().as_bytes())?;
        Ok((n, gn))
    }
}

/// 読み込み用のリージョン。
pub struct Region {
    file: File,
    locs: Vec<Loc>,
    pub states: States,
}

impl Region {
    pub fn open(path: &Path) -> io::Result<Self> {
        let mut file = File::open(path)?;
        let mut h = vec![0u8; HEADER_SIZE as usize];
        file.read_exact(&mut h)?;
        if &h[..4] != REGION_MAGIC {
            return err(format!("{}: KWR1 でない", path.display()));
        }
        let u64_at = |o: usize| u64::from_le_bytes(h[o..o + 8].try_into().unwrap());
        let u32_at = |o: usize| u32::from_le_bytes(h[o..o + 4].try_into().unwrap());
        let (so, sl, sc) = (u64_at(8), u32_at(16) as usize, u32_at(20));
        let locs = (0..1024).map(|i| Loc { off: u64_at(24 + i * 16), len: u32_at(32 + i * 16), crc: u32_at(36 + i * 16) }).collect();
        let mut st = vec![0u8; sl];
        file.seek(SeekFrom::Start(so))?;
        file.read_exact(&mut st)?;
        if crc32(&st) != sc {
            return err(format!("{}: 状態表の CRC が合わない", path.display()));
        }
        let states = States::decode(&inflate(&st, MAX_CHUNK)?)?;
        Ok(Self { file, locs, states })
    }

    /// このリージョンにあるチャンクの位置（x&31, z&31）。
    pub fn present(&self) -> Vec<(i32, i32)> {
        (0..1024).filter(|&i| self.locs[i].len != 0).map(|i| ((i % 32) as i32, (i / 32) as i32)).collect()
    }

    /// リージョンを書き直す（変えたチャンクを入れ替え・足す）。一時ファイルに書いて fsync し、名前を付け替える。
    /// 書いたあとは、新しいファイルを開き直した Region を返す。
    pub fn rewrite(self, path: &Path, changed: &[(ChunkPos, &Chunk)]) -> io::Result<Region> {
        self.snapshot()?.write(path, changed)?;
        Region::open(path)
    }

    /// 書き直すための写し（ファイルの複製・位置の表・状態表）。錠の外で write できる。
    /// ファイルは書き直しのたびに別のファイルへ名前を付け替えるので、写しが読む中身は変わらない。
    pub fn snapshot(&self) -> io::Result<RegionSnap> {
        Ok(RegionSnap { file: self.file.try_clone()?, locs: self.locs.clone(), states: self.states.encode(), states_len: self.states.list.len() })
    }

    /// 空のリージョン（まだファイルの無い所に建てるとき）。
    pub fn empty(path: &Path) -> io::Result<Region> {
        let r = Region { file: tempfile_placeholder()?, locs: vec![Loc::default(); 1024], states: States::default() };
        let _ = path;
        Ok(r)
    }

    pub fn read(&mut self, pos: ChunkPos) -> io::Result<Option<Chunk>> {
        match self.read_raw(pos)? {
            Some(r) => r.decode().map(Some),
            None => Ok(None),
        }
    }

    /// 圧縮したままの中身を読むだけ（展開は RawChunk::decode。ロックの外でできる）
    pub fn read_raw(&self, pos: ChunkPos) -> io::Result<Option<RawChunk>> {
        use crate::os::ReadAt;
        let l = self.locs[slot(pos)];
        if l.len == 0 {
            return Ok(None);
        }
        let mut b = vec![0u8; l.len as usize];
        self.file.read_exact_at(&mut b, l.off)?;
        Ok(Some(RawChunk { pos, b, crc: l.crc }))
    }
}

/// リージョンから読んだ、まだ展開していないチャンク
pub struct RawChunk {
    pos: ChunkPos,
    b: Vec<u8>,
    crc: u32,
}

impl RawChunk {
    pub fn decode(self) -> io::Result<Chunk> {
        let pos = self.pos;
        if crc32(&self.b) != self.crc {
            return err(format!("チャンク {pos:?} の CRC が合わない"));
        }
        let (p, c) = decode_chunk(&inflate(&self.b, MAX_CHUNK)?)?;
        if p != pos {
            return err(format!("チャンクの位置が違う: {p:?} != {pos:?}"));
        }
        Ok(c)
    }
}

/// globals.kwg を流しながら書く。
/// 形: "KWG2" u32:CRC32（圧縮後） u64:件数、そのあと raw deflate で (varu32:キー長+1, キー, varu32:値長, 値) が続き、0 で終わる。
pub struct GlobalsWriter {
    path: PathBuf,
    enc: flate2::write::DeflateEncoder<flate2::CrcWriter<io::BufWriter<File>>>,
    pub count: u64,
    last: Vec<u8>,
}

impl GlobalsWriter {
    pub fn create(root: &Path) -> io::Result<Self> {
        let path = root.join("globals.kwg");
        let mut f = io::BufWriter::new(File::create(&path)?);
        f.write_all(&[0u8; 16])?;
        let enc = flate2::write::DeflateEncoder::new(flate2::CrcWriter::new(f), flate2::Compression::new(6));
        Ok(Self { path, enc, count: 0, last: vec![] })
    }
    pub fn add(&mut self, k: &[u8], v: &[u8]) -> io::Result<()> {
        if self.count > 0 && k <= &self.last[..] {
            return err("globals: キーの順でない");
        }
        let mut w = Writer::new();
        w.varu32(k.len() as u32 + 1).bytes(k).varu32(v.len() as u32);
        self.enc.write_all(&w.into_inner())?;
        self.enc.write_all(v)?;
        self.last = k.to_vec();
        self.count += 1;
        Ok(())
    }
    pub fn finish(mut self) -> io::Result<u64> {
        self.enc.write_all(&[0])?;
        let mut cw = self.enc.finish()?;
        let crc = cw.crc().sum();
        cw.flush()?;
        let mut f = cw.into_inner().into_inner().map_err(|e| e.into_error())?;
        let mut h = b"KWG2".to_vec();
        h.extend_from_slice(&crc.to_le_bytes());
        h.extend_from_slice(&self.count.to_le_bytes());
        f.seek(SeekFrom::Start(0))?;
        f.write_all(&h)?;
        f.sync_all()?;
        let _ = &self.path;
        Ok(self.count)
    }
}

/// globals.kwg を順に読む。先に CRC を確かめる。
pub struct GlobalsReader {
    dec: flate2::read::DeflateDecoder<io::BufReader<File>>,
    pub count: u64,
    done: bool,
}

impl GlobalsReader {
    pub fn open(root: &Path) -> io::Result<Self> {
        let path = root.join("globals.kwg");
        let mut f = File::open(&path)?;
        let mut h = [0u8; 16];
        f.read_exact(&mut h)?;
        if &h[..4] != b"KWG2" {
            return err("globals.kwg が KWG2 でない");
        }
        let want = u32::from_le_bytes(h[4..8].try_into().unwrap());
        let count = u64::from_le_bytes(h[8..16].try_into().unwrap());
        let mut c = flate2::CrcReader::new(io::BufReader::new(&mut f));
        io::copy(&mut c, &mut io::sink())?;
        if c.crc().sum() != want {
            return err("globals.kwg の CRC が合わない");
        }
        f.seek(SeekFrom::Start(16))?;
        Ok(Self { dec: flate2::read::DeflateDecoder::new(io::BufReader::new(f)), count, done: false })
    }

    fn varu32(&mut self) -> io::Result<u32> {
        let (mut v, mut s) = (0u32, 0);
        loop {
            let mut b = [0u8; 1];
            self.dec.read_exact(&mut b)?;
            v |= ((b[0] & 0x7f) as u32) << s;
            if b[0] < 0x80 {
                return Ok(v);
            }
            s += 7;
            if s > 28 {
                return err("globals: varint が長い");
            }
        }
    }

    pub fn next_entry(&mut self) -> io::Result<Option<(Vec<u8>, Vec<u8>)>> {
        if self.done {
            return Ok(None);
        }
        let kl = self.varu32()?;
        if kl == 0 {
            self.done = true;
            return Ok(None);
        }
        let mut k = vec![0u8; kl as usize - 1];
        self.dec.read_exact(&mut k)?;
        let vl = self.varu32()? as usize;
        if vl > MAX_CHUNK * 4 {
            return err("globals: 値が大きすぎる");
        }
        let mut v = vec![0u8; vl];
        self.dec.read_exact(&mut v)?;
        Ok(Some((k, v)))
    }
}

/// ワールドにあるリージョンの一覧 (dim, rx, rz)。
pub fn list_regions(root: &Path) -> io::Result<Vec<(i32, i32, i32)>> {
    let mut out = vec![];
    for d in fs::read_dir(root.join("region"))? {
        let d = d?;
        let Ok(dim) = d.file_name().to_string_lossy().parse::<i32>() else { continue };
        for f in fs::read_dir(d.path())? {
            let name = f?.file_name().to_string_lossy().to_string();
            let Some(mid) = name.strip_prefix("r.").and_then(|s| s.strip_suffix(".kwr")) else { continue };
            let mut it = mid.split('.');
            if let (Some(Ok(rx)), Some(Ok(rz))) = (it.next().map(str::parse), it.next().map(str::parse)) {
                out.push((dim, rx, rz));
            }
        }
    }
    out.sort();
    Ok(out)
}

/// リージョンの書き直しの写し（Region::snapshot）
pub struct RegionSnap {
    file: File,
    locs: Vec<Loc>,
    states: Vec<u8>,
    /// 写したときの状態表の数（入れ替えるときに、増えていないかを見る）
    pub states_len: usize,
}

impl RegionSnap {
    fn raw_blob(&self, i: usize) -> io::Result<Option<Vec<u8>>> {
        use crate::os::ReadAt;
        let l = self.locs[i];
        if l.len == 0 {
            return Ok(None);
        }
        let mut b = vec![0u8; l.len as usize];
        self.file.read_exact_at(&mut b, l.off)?;
        if crc32(&b) != l.crc {
            return err(format!("チャンク {i} の CRC が合わない"));
        }
        Ok(Some(b))
    }

    fn blob_as_is(&self, i: usize) -> io::Result<Option<Vec<u8>>> {
        use crate::os::ReadAt;
        let l = self.locs[i];
        if l.len == 0 {
            return Ok(None);
        }
        let mut b = vec![0u8; l.len as usize];
        self.file.read_exact_at(&mut b, l.off)?;
        Ok(Some(b))
    }

    /// 変えたチャンクを入れ替え・足して、一時ファイルに書いて fsync し、名前を付け替える。
    pub fn write(&self, path: &Path, changed: &[(ChunkPos, &Chunk)]) -> io::Result<()> {
        let out = self.build(path, changed)?;
        if let Some(d) = path.parent() {
            fs::create_dir_all(d)?;
        }
        super::leveldb::write_synced(path, &out)
    }

    /// 書き直したリージョンの中身（path は知らせの文だけに使う）
    pub fn build(&self, path: &Path, changed: &[(ChunkPos, &Chunk)]) -> io::Result<Vec<u8>> {
        let mut repl: HashMap<usize, Vec<u8>> = HashMap::new();
        for (pos, c) in changed {
            repl.insert(slot(*pos), deflate(&encode_chunk(*pos, c)));
        }
        let mut body = Vec::new();
        let mut locs = vec![Loc::default(); 1024];
        for i in 0..1024 {
            let blob = match repl.remove(&i) {
                Some(b) => Some((b, None)),
                None => match self.raw_blob(i) {
                    Ok(b) => b.map(|b| (b, None)),
                    // 12/8: CRC の合わないチャンクが 1 つあると、リージョン全体が保存できなくなっていた（ほかのチャンクの変更も書けない）。
                    // 壊れたチャンクは読んだバイトと元の CRC のまま写す（直さない・捨てない。読むと前と同じく壊れていると分かる）
                    Err(e) if e.kind() == io::ErrorKind::InvalidData => {
                        eprintln!("保存: {} の {e}。そのまま写す", path.display());
                        self.blob_as_is(i)?.map(|b| (b, Some(self.locs[i].crc)))
                    }
                    Err(e) => return Err(e),
                },
            };
            if let Some((b, keep_crc)) = blob {
                locs[i] = Loc { off: HEADER_SIZE + body.len() as u64, len: b.len() as u32, crc: keep_crc.unwrap_or_else(|| crc32(&b)) };
                body.extend_from_slice(&b);
            }
        }
        let st = deflate(&self.states);
        let st_off = HEADER_SIZE + body.len() as u64;
        let mut out = Vec::with_capacity(HEADER_SIZE as usize + body.len() + st.len());
        out.extend_from_slice(REGION_MAGIC);
        out.extend_from_slice(&REGION_VERSION.to_le_bytes());
        out.extend_from_slice(&st_off.to_le_bytes());
        out.extend_from_slice(&(st.len() as u32).to_le_bytes());
        out.extend_from_slice(&crc32(&st).to_le_bytes());
        for l in &locs {
            out.extend_from_slice(&l.off.to_le_bytes());
            out.extend_from_slice(&l.len.to_le_bytes());
            out.extend_from_slice(&l.crc.to_le_bytes());
        }
        out.extend_from_slice(&body);
        out.extend_from_slice(&st);
        Ok(out)
    }
}

// ---- 何個ものリージョンをまとめて入れ替える（12/8） ----
// 前はリージョンを 1 つずつ「一時ファイル→名前の付け替え」していたので、保存の途中で落ちると、書けたリージョンは新しく
// 書けていないリージョンは古い、という混ざった状態になった（リージョンをまたいで歩いたモブが 2 体になる・消える）。
// 今は 1. 全部を <名前>.pending に書いて fsync → 2. 入れ替える一覧（save-journal.json）を書く → 3. 名前を付け替える → 4. 一覧を消す。
// 2 より前に落ちたら全部古いまま（pending は捨てる）、2 より後なら起きたときに recover が 3 をやり直す（全部新しくなる）。

pub const JOURNAL: &str = "save-journal.json";

fn pending_path(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(".pending");
    PathBuf::from(s)
}

fn sync_dir(d: &Path) {
    if let Ok(f) = File::open(d) {
        let _ = f.sync_all();
    }
}

/// 1 つ目の段: リージョンの新しい中身を <名前>.pending に書いて fsync する（名前は付け替えない）
pub fn stage_region(path: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(d) = path.parent() {
        fs::create_dir_all(d)?;
    }
    let pp = pending_path(path);
    if CRASH_MID_WRITE.load(std::sync::atomic::Ordering::SeqCst) {
        // 試験: 書いている途中で落ちる
        let _ = fs::write(&pp, &data[..data.len() / 2]);
        std::process::abort();
    }
    let r = (|| {
        let mut f = File::create(&pp)?;
        f.write_all(data)?;
        f.sync_all()
    })();
    if r.is_err() {
        let _ = fs::remove_file(&pp);
    }
    r
}

/// 書き損じた pending を捨てる（保存に失敗したとき）
pub fn unstage(paths: &[PathBuf]) {
    for p in paths {
        let _ = fs::remove_file(pending_path(p));
    }
}

/// 残りの段: 一覧を書き、名前を付け替え、一覧を消す
pub fn commit_regions(root: &Path, paths: &[PathBuf]) -> io::Result<()> {
    if paths.is_empty() {
        return Ok(());
    }
    let rel: Vec<String> = paths.iter().map(|p| p.strip_prefix(root).unwrap_or(p).display().to_string()).collect();
    // 一覧を書けなかった（ディスクが一杯など）: まだ何も付け替えていないので、書いた pending を消して前の保存のまま
    // （12/8 一杯の試験: 消さずに残すと、動いている間ずっと場所をふさいでいた）
    if let Err(e) = super::leveldb::write_synced(&root.join(JOURNAL), serde_json::to_string(&rel).unwrap().as_bytes()) {
        unstage(paths);
        return Err(e);
    }
    if CRASH_AFTER_JOURNAL.load(std::sync::atomic::Ordering::SeqCst) {
        // 試験: 一覧を書いたあと、名前を半分だけ付け替えたところで落ちる
        for p in paths.iter().take(paths.len() / 2) {
            let _ = super::leveldb::rename_over(&pending_path(p), p);
        }
        std::process::abort();
    }
    finish_journal(root, paths)
}

fn finish_journal(root: &Path, paths: &[PathBuf]) -> io::Result<()> {
    let mut dirs = std::collections::HashSet::new();
    for p in paths {
        let pp = pending_path(p);
        if pp.exists() {
            super::leveldb::rename_over(&pp, p)?;
        }
        if let Some(d) = p.parent() {
            dirs.insert(d.to_path_buf());
        }
    }
    for d in dirs {
        sync_dir(&d);
    }
    fs::remove_file(root.join(JOURNAL))?;
    sync_dir(root);
    Ok(())
}

/// 開くとき: 入れ替えの途中で落ちていたら終わらせる（一覧があれば付け替えをやり直す）。一覧の無い pending は捨てる。
/// 何かしたら知らせの文を返す
pub fn recover(root: &Path) -> io::Result<Option<String>> {
    let j = root.join(JOURNAL);
    let mut msg = None;
    if j.exists() {
        let rel: Vec<String> = serde_json::from_str(&fs::read_to_string(&j)?).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("{JOURNAL}: {e}")))?;
        let paths: Vec<PathBuf> = rel.iter().filter(|r| !r.contains("..")).map(|r| root.join(r)).collect();
        let left = paths.iter().filter(|p| pending_path(p).exists()).count();
        finish_journal(root, &paths)?;
        msg = Some(format!("前の保存の入れ替えの途中で落ちていた: リージョン {} 個のうち残り {left} 個を入れ替えた", paths.len()));
    }
    // 一覧より前に落ちた pending（古いまま。捨てる）
    let mut dropped = 0;
    if let Ok(rd) = fs::read_dir(root.join("region")) {
        for d in rd.flatten() {
            let Ok(files) = fs::read_dir(d.path()) else { continue };
            for f in files.flatten() {
                if f.file_name().to_string_lossy().ends_with(".pending") && fs::remove_file(f.path()).is_ok() {
                    dropped += 1;
                }
            }
        }
    }
    if dropped > 0 {
        let m = format!("書きかけの保存 {dropped} 個を捨てた（前の保存のまま）");
        msg = Some(match msg {
            Some(a) => format!("{a}・{m}"),
            None => m,
        });
    }
    Ok(msg)
}

/// 起きたときに: 前に落ちたときの書きかけの一時ファイル（*.tmp・*.tmp-write）を消す。
/// どれも「書いて fsync して名前を付け替える」の途中のもので、元のファイルは別に残っている（場所だけ取る）
pub fn remove_stale_tmp(root: &Path) -> usize {
    let mut n = 0;
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                stack.push(p);
            } else if (name.ends_with(".tmp") || name.ends_with(".tmp-write")) && fs::remove_file(&p).is_ok() {
                n += 1;
            }
        }
    }
    n
}

#[cfg(test)]
mod journal_tests {
    use super::*;

    fn tmpdir(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("karo-journal-{n}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("region/0")).unwrap();
        d
    }

    #[test]
    fn crash_after_journal_rolls_forward() {
        let d = tmpdir("fwd");
        let (a, b) = (region_path(&d, 0, 0, 0), region_path(&d, 0, 1, 0));
        fs::write(&a, b"old-a").unwrap();
        fs::write(&b, b"old-b").unwrap();
        stage_region(&a, b"new-a").unwrap();
        stage_region(&b, b"new-b").unwrap();
        // 一覧を書いて、a だけ付け替えたところで落ちた
        let rel = vec!["region/0/r.0.0.kwr".to_string(), "region/0/r.1.0.kwr".to_string()];
        fs::write(d.join(JOURNAL), serde_json::to_string(&rel).unwrap()).unwrap();
        fs::rename(pending_path(&a), &a).unwrap();
        assert!(recover(&d).unwrap().is_some());
        assert_eq!(fs::read(&a).unwrap(), b"new-a");
        assert_eq!(fs::read(&b).unwrap(), b"new-b");
        assert!(!d.join(JOURNAL).exists());
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn crash_before_journal_keeps_old() {
        let d = tmpdir("old");
        let a = region_path(&d, 0, 0, 0);
        fs::write(&a, b"old-a").unwrap();
        stage_region(&a, b"new-a").unwrap();
        assert!(recover(&d).unwrap().is_some());
        assert_eq!(fs::read(&a).unwrap(), b"old-a");
        assert!(!pending_path(&a).exists());
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn commit_all() {
        let d = tmpdir("all");
        let (a, b) = (region_path(&d, 0, 0, 0), region_path(&d, 0, 1, 0));
        stage_region(&a, b"new-a").unwrap();
        stage_region(&b, b"new-b").unwrap();
        commit_regions(&d, &[a.clone(), b.clone()]).unwrap();
        assert_eq!(fs::read(&b).unwrap(), b"new-b");
        assert!(recover(&d).unwrap().is_none());
        fs::remove_dir_all(&d).unwrap();
    }
}

/// 新しい空のワールド（KWF）を作る（BDS がワールドの無いときに新しく作るのと同じ）。
/// チャンクは入れない（出現地点のまわりから地形生成が作る）。level.dat には名前・シード・ゲームモード・難しさだけを書く
/// （出現地点は書かない: BDS と同じく気候で選ぶ）。途中で失敗しても半端なフォルダを残さないよう、脇で作ってから名前を付け替える。
pub fn create_new(root: &Path, level_name: &str, seed: i64, game_type: i32, difficulty: i32) -> io::Result<()> {
    use crate::proto::nbt::{Compound, Enc, Value};
    let tmp = root.with_extension("kwf-new");
    let _ = fs::remove_dir_all(&tmp);
    let w = ImportWriter::create(&tmp)?;
    w.finish(&serde_json::json!({ "format": "kwf", "version": 1, "chunks": 0, "globals": 0, "records": 0, "raw_subchunks": 0, "source": "new" }))?;
    let c = Compound::new()
        .with("LevelName", Value::String(level_name.to_string()))
        .with("RandomSeed", Value::Long(seed))
        .with("Generator", Value::Int(1))
        .with("GameType", Value::Int(game_type))
        .with("Difficulty", Value::Int(difficulty))
        .with("StorageVersion", Value::Int(10));
    let body = crate::proto::nbt::to_bytes(Enc::LittleEndian, &c);
    let mut ld = Vec::with_capacity(body.len() + 8);
    ld.extend_from_slice(&10i32.to_le_bytes());
    ld.extend_from_slice(&(body.len() as i32).to_le_bytes());
    ld.extend_from_slice(&body);
    super::leveldb::write_synced(&tmp.join("level.dat"), &ld)?;
    // 空のフォルダが置いてあればそれを外す（中身があるなら触らない）
    if root.is_dir() && fs::read_dir(root)?.next().is_none() {
        fs::remove_dir(root)?;
    }
    fs::rename(&tmp, root)
}

/// そのフォルダが KWF のワールドか（kwf.json がある）
pub fn is_world(root: &Path) -> bool {
    root.join("kwf.json").is_file()
}

#[cfg(test)]
mod far_coord_tests {
    use super::*;

    /// 大きい座標（資源1 の 135821,83,131487 = チャンク 8488,8217・リージョン 265,256、2^13・2^17 の境目の前後、負の側）で、
    /// ブロックエンティティ（0x31）とモブ（0x32）の入ったチャンクがリージョンへ書いて読み直しても同じ（12/20 #1388・#1610）
    #[test]
    fn far_chunk_round_trip() {
        let d = std::env::temp_dir().join(format!("karo-far-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        for (cx, cz) in [(8488, 8217), (8191, 8192), (8192, 8191), (-8193, -8192), (1 << 17, (1 << 17) + 1), (-(1 << 21), 1 << 21)] {
            let pos = ChunkPos { x: cx, z: cz, dim: 0 };
            let c = Chunk {
                entries: vec![
                    Entry { tag: 0x2f, sub: Some(5), payload: Payload::Sub { version: 9, y: Some(5), layers: vec![(2, vec![7; 128], vec![0, 3])] } },
                    Entry { tag: 0x31, sub: None, payload: Payload::Raw(format!("be {cx} {cz}").into_bytes()) },
                    Entry { tag: 0x32, sub: None, payload: Payload::Raw(format!("mob {cx} {cz}").into_bytes()) },
                ],
            };
            let path = region_path(&d, 0, pos.region().0, pos.region().1);
            Region::empty(&path).unwrap().snapshot().unwrap().write(&path, &[(pos, &c)]).unwrap();
            let mut r = Region::open(&path).unwrap();
            assert_eq!(r.read(pos).unwrap().as_ref(), Some(&c), "{cx},{cz}");
            assert_eq!(r.present(), vec![(cx & 31, cz & 31)], "{cx},{cz}");
        }
        let _ = fs::remove_dir_all(&d);
    }
}
