//! Bedrock（Mojang の LevelDB）の読み書き。ライブラリを使わない。
//! 読むのはバックアップの写しだけ（動いているワールドは開かない）。
//! 圧縮は 0（なし）・2（zlib）・4（raw deflate、Mojang）。

use flate2::read::{DeflateDecoder, ZlibDecoder};
use std::collections::BinaryHeap;
use std::cmp::{Ordering, Reverse};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

pub const TYPE_DELETE: u8 = 0;
pub const TYPE_VALUE: u8 = 1;

fn err<T>(m: impl Into<String>) -> io::Result<T> {
    Err(io::Error::new(io::ErrorKind::InvalidData, m.into()))
}

pub fn get_varint(b: &[u8], i: &mut usize) -> io::Result<u64> {
    let (mut r, mut s) = (0u64, 0u32);
    loop {
        let Some(&c) = b.get(*i) else { return err("varint: 途中で終わった") };
        *i += 1;
        r |= ((c & 0x7f) as u64) << s;
        if c < 0x80 {
            return Ok(r);
        }
        s += 7;
        if s > 63 {
            return err("varint: 長すぎる");
        }
    }
}

pub fn put_varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push((v as u8) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

// ---- CRC32C（LevelDB のブロックとログ） ----

fn crc32c_table() -> &'static [u32; 256] {
    static T: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let mut t = [0u32; 256];
        for i in 0..256u32 {
            let mut c = i;
            for _ in 0..8 {
                c = if c & 1 != 0 { (c >> 1) ^ 0x82F6_3B78 } else { c >> 1 };
            }
            t[i as usize] = c;
        }
        t
    })
}

pub fn crc32c(parts: &[&[u8]]) -> u32 {
    let t = crc32c_table();
    let mut c = !0u32;
    for p in parts {
        for &b in *p {
            c = t[((c ^ b as u32) & 0xff) as usize] ^ (c >> 8);
        }
    }
    !c
}

pub fn mask_crc(c: u32) -> u32 {
    c.rotate_right(15).wrapping_add(0xa282_ead8)
}

// ---- ログ（WAL と MANIFEST） ----

const LOG_BLOCK: usize = 32768;

/// ログのレコード（断片をつないだもの）を順に返す。壊れた末尾は捨てる。
pub fn log_records(data: &[u8]) -> Vec<Vec<u8>> {
    let mut out = vec![];
    let mut i = 0;
    let mut buf: Vec<u8> = vec![];
    while i + 7 <= data.len() {
        let left = LOG_BLOCK - (i % LOG_BLOCK);
        if left < 7 {
            i += left;
            continue;
        }
        let len = u16::from_le_bytes([data[i + 4], data[i + 5]]) as usize;
        let typ = data[i + 6];
        if typ == 0 && len == 0 {
            i += left;
            continue;
        }
        if i + 7 + len > data.len() {
            break;
        }
        let frag = &data[i + 7..i + 7 + len];
        i += 7 + len;
        match typ {
            1 => out.push(frag.to_vec()),
            2 => buf = frag.to_vec(),
            3 => buf.extend_from_slice(frag),
            4 => {
                buf.extend_from_slice(frag);
                out.push(std::mem::take(&mut buf));
            }
            _ => break,
        }
    }
    out
}

pub struct LogWriter {
    out: Vec<u8>,
}

impl LogWriter {
    pub fn new() -> Self {
        Self { out: vec![] }
    }
    pub fn add(&mut self, rec: &[u8]) {
        let mut rest = rec;
        let mut first = true;
        loop {
            let left = LOG_BLOCK - (self.out.len() % LOG_BLOCK);
            if left < 7 {
                self.out.extend(std::iter::repeat_n(0u8, left));
                continue;
            }
            let room = left - 7;
            let n = rest.len().min(room);
            let last = n == rest.len();
            let typ: u8 = match (first, last) {
                (true, true) => 1,
                (true, false) => 2,
                (false, false) => 3,
                (false, true) => 4,
            };
            let frag = &rest[..n];
            let c = mask_crc(crc32c(&[&[typ], frag]));
            self.out.extend_from_slice(&c.to_le_bytes());
            self.out.extend_from_slice(&(n as u16).to_le_bytes());
            self.out.push(typ);
            self.out.extend_from_slice(frag);
            rest = &rest[n..];
            first = false;
            if last {
                break;
            }
        }
    }
    pub fn finish(self) -> Vec<u8> {
        self.out
    }
}

// ---- MANIFEST ----

#[derive(Clone, Debug)]
pub struct FileMeta {
    pub number: u64,
    pub level: u32,
    pub size: u64,
    /// 内部キー（ユーザーキー + 8 バイト）から 8 バイトを落としたもの。
    pub smallest: Vec<u8>,
    pub largest: Vec<u8>,
}

pub struct Manifest {
    pub files: Vec<FileMeta>,
    pub log_number: u64,
    pub prev_log_number: u64,
}

impl Manifest {
    pub fn load(db: &Path) -> io::Result<Self> {
        let cur = fs::read_to_string(db.join("CURRENT"))?;
        let data = fs::read(db.join(cur.trim()))?;
        let mut files = std::collections::HashMap::<u64, FileMeta>::new();
        let (mut log_number, mut prev_log_number) = (0, 0);
        for rec in log_records(&data) {
            let mut i = 0;
            while i < rec.len() {
                let tag = get_varint(&rec, &mut i)?;
                match tag {
                    1 => {
                        let l = get_varint(&rec, &mut i)? as usize;
                        i += l;
                    }
                    2 => log_number = get_varint(&rec, &mut i)?,
                    9 => prev_log_number = get_varint(&rec, &mut i)?,
                    3 | 4 => {
                        get_varint(&rec, &mut i)?;
                    }
                    5 => {
                        get_varint(&rec, &mut i)?;
                        let l = get_varint(&rec, &mut i)? as usize;
                        i += l;
                    }
                    6 => {
                        get_varint(&rec, &mut i)?;
                        let n = get_varint(&rec, &mut i)?;
                        files.remove(&n);
                    }
                    7 => {
                        let level = get_varint(&rec, &mut i)? as u32;
                        let number = get_varint(&rec, &mut i)?;
                        let size = get_varint(&rec, &mut i)?;
                        let l = get_varint(&rec, &mut i)? as usize;
                        let sm = rec.get(i..i + l).ok_or_else(|| io::Error::other("manifest: 短い"))?;
                        i += l;
                        let l = get_varint(&rec, &mut i)? as usize;
                        let lg = rec.get(i..i + l).ok_or_else(|| io::Error::other("manifest: 短い"))?;
                        i += l;
                        if sm.len() < 8 || lg.len() < 8 {
                            return err("manifest: 内部キーが短い");
                        }
                        files.insert(
                            number,
                            FileMeta { number, level, size, smallest: sm[..sm.len() - 8].to_vec(), largest: lg[..lg.len() - 8].to_vec() },
                        );
                    }
                    t => return err(format!("manifest: 知らない tag {t}")),
                }
            }
        }
        let mut files: Vec<FileMeta> = files.into_values().collect();
        files.sort_by(|a, b| a.level.cmp(&b.level).then(a.smallest.cmp(&b.smallest)));
        Ok(Self { files, log_number, prev_log_number })
    }
}

pub fn table_path(db: &Path, number: u64) -> PathBuf {
    let p = db.join(format!("{number:06}.ldb"));
    if p.exists() { p } else { db.join(format!("{number:06}.sst")) }
}

// ---- テーブル（.ldb） ----

fn read_block(data: &[u8], off: usize, size: usize) -> io::Result<Vec<u8>> {
    let raw = data.get(off..off + size).ok_or_else(|| io::Error::other("table: ブロックが範囲外"))?;
    let typ = *data.get(off + size).ok_or_else(|| io::Error::other("table: 末尾が無い"))?;
    let stored = u32::from_le_bytes(data[off + size + 1..off + size + 5].try_into().unwrap());
    if mask_crc(crc32c(&[raw, &[typ]])) != stored {
        return err("table: ブロックの CRC が合わない");
    }
    let mut out = vec![];
    match typ {
        0 => out.extend_from_slice(raw),
        2 => {
            ZlibDecoder::new(raw).read_to_end(&mut out)?;
        }
        4 => {
            DeflateDecoder::new(raw).read_to_end(&mut out)?;
        }
        t => return err(format!("table: 知らない圧縮 {t}")),
    }
    Ok(out)
}

/// ブロックの中身（キー, 値）。キーは前のキーとの共有部分を戻したもの。
fn block_entries(b: &[u8]) -> io::Result<Vec<(Vec<u8>, Vec<u8>)>> {
    if b.len() < 4 {
        return err("block: 短い");
    }
    let nres = u32::from_le_bytes(b[b.len() - 4..].try_into().unwrap()) as usize;
    let end = b.len().checked_sub(4 + 4 * nres).ok_or_else(|| io::Error::other("block: restart が多すぎる"))?;
    let (mut i, mut key) = (0usize, Vec::<u8>::new());
    let mut out = vec![];
    while i < end {
        let sh = get_varint(b, &mut i)? as usize;
        let ns = get_varint(b, &mut i)? as usize;
        let vl = get_varint(b, &mut i)? as usize;
        if sh > key.len() || i + ns + vl > end {
            return err("block: 壊れている");
        }
        key.truncate(sh);
        key.extend_from_slice(&b[i..i + ns]);
        i += ns;
        out.push((key.clone(), b[i..i + vl].to_vec()));
        i += vl;
    }
    Ok(out)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub key: Vec<u8>,
    pub seq: u64,
    pub kind: u8,
    pub value: Vec<u8>,
}

/// テーブル 1 つを、データブロックごとに読み進める。
pub struct TableIter {
    data: Vec<u8>,
    index: Vec<(Vec<u8>, Vec<u8>)>,
    next_block: usize,
    cur: std::vec::IntoIter<(Vec<u8>, Vec<u8>)>,
}

impl TableIter {
    pub fn open(path: &Path) -> io::Result<Self> {
        let data = fs::read(path)?;
        if data.len() < 48 || data[data.len() - 8..] != 0xdb47_7524_8b80_fb57u64.to_le_bytes() {
            return err(format!("table: {} の末尾が LevelDB でない", path.display()));
        }
        let f = &data[data.len() - 48..];
        let mut i = 0;
        get_varint(f, &mut i)?;
        get_varint(f, &mut i)?;
        let io_ = get_varint(f, &mut i)? as usize;
        let isz = get_varint(f, &mut i)? as usize;
        let index = block_entries(&read_block(&data, io_, isz)?)?;
        Ok(Self { data, index, next_block: 0, cur: Vec::new().into_iter() })
    }
}

impl Iterator for TableIter {
    type Item = io::Result<Record>;
    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some((ik, v)) = self.cur.next() {
                if ik.len() < 8 {
                    return Some(err("table: 内部キーが短い"));
                }
                let n = ik.len() - 8;
                let ts = u64::from_le_bytes(ik[n..].try_into().unwrap());
                return Some(Ok(Record { key: ik[..n].to_vec(), seq: ts >> 8, kind: ts as u8, value: v }));
            }
            let (_, h) = self.index.get(self.next_block)?;
            self.next_block += 1;
            let mut j = 0;
            let r = (|| {
                let o = get_varint(h, &mut j)? as usize;
                let s = get_varint(h, &mut j)? as usize;
                block_entries(&read_block(&self.data, o, s)?)
            })();
            match r {
                Ok(e) => self.cur = e.into_iter(),
                Err(e) => return Some(Err(e)),
            }
        }
    }
}

/// WAL（.log）の書き込みを読む。
pub fn read_wal(path: &Path) -> io::Result<Vec<Record>> {
    let data = fs::read(path)?;
    let mut out = vec![];
    for rec in log_records(&data) {
        if rec.len() < 12 {
            continue;
        }
        let seq = u64::from_le_bytes(rec[..8].try_into().unwrap());
        let cnt = u32::from_le_bytes(rec[8..12].try_into().unwrap()) as u64;
        let mut i = 12;
        for n in 0..cnt {
            let Some(&t) = rec.get(i) else { break };
            i += 1;
            let l = get_varint(&rec, &mut i)? as usize;
            let key = rec.get(i..i + l).ok_or_else(|| io::Error::other("wal: 短い"))?.to_vec();
            i += l;
            let mut value = vec![];
            if t == TYPE_VALUE {
                let l = get_varint(&rec, &mut i)? as usize;
                value = rec.get(i..i + l).ok_or_else(|| io::Error::other("wal: 短い"))?.to_vec();
                i += l;
            }
            out.push(Record { key, seq: seq + n, kind: t, value });
        }
    }
    Ok(out)
}

// ---- DB 全体を、キーの順に（同じキーは新しいものだけ）読む ----

/// 1 本の並び（レベル 1 以上はファイルをつないだもの、レベル 0 と WAL は 1 つずつ）。
enum Run {
    Files { db: PathBuf, files: std::vec::IntoIter<u64>, cur: Option<TableIter> },
    Mem(std::vec::IntoIter<Record>),
}

impl Run {
    fn next(&mut self) -> Option<io::Result<Record>> {
        match self {
            Run::Mem(it) => it.next().map(Ok),
            Run::Files { db, files, cur } => loop {
                if let Some(t) = cur {
                    if let Some(r) = t.next() {
                        return Some(r);
                    }
                }
                let n = files.next()?;
                match TableIter::open(&table_path(db, n)) {
                    Ok(t) => *cur = Some(t),
                    Err(e) => return Some(Err(e)),
                }
            },
        }
    }
}

struct HeapItem {
    rec: Record,
    run: usize,
}
impl PartialEq for HeapItem {
    fn eq(&self, o: &Self) -> bool {
        self.cmp(o) == Ordering::Equal
    }
}
impl Eq for HeapItem {}
impl PartialOrd for HeapItem {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for HeapItem {
    // キーは小さい順、同じキーは seq の大きい順。
    fn cmp(&self, o: &Self) -> Ordering {
        self.rec.key.cmp(&o.rec.key).then(o.rec.seq.cmp(&self.rec.seq))
    }
}

pub struct DbIter {
    runs: Vec<Run>,
    heap: BinaryHeap<Reverse<HeapItem>>,
    last_key: Option<Vec<u8>>,
}

pub struct DbFilter {
    /// Some なら、この判定が真のファイルだけ読む（smallest, largest）。
    pub file: Option<Box<dyn Fn(&[u8], &[u8]) -> bool>>,
}

impl DbIter {
    /// db の中身を、キーの順に（消されたものを除き、同じキーは最新だけ）返す。
    pub fn open(db: &Path, filter: DbFilter) -> io::Result<Self> {
        let m = Manifest::load(db)?;
        let keep = |f: &FileMeta| filter.file.as_ref().is_none_or(|p| p(&f.smallest, &f.largest));
        let mut runs = vec![];
        let mut by_level: std::collections::BTreeMap<u32, Vec<u64>> = Default::default();
        for f in m.files.iter().filter(|f| keep(f)) {
            if f.level == 0 {
                runs.push(Run::Files { db: db.into(), files: vec![f.number].into_iter(), cur: None });
            } else {
                by_level.entry(f.level).or_default().push(f.number); // smallest の順に並んでいる
            }
        }
        for (_, nums) in by_level {
            runs.push(Run::Files { db: db.into(), files: nums.into_iter(), cur: None });
        }
        // MANIFEST の log number 以上の .log
        let mut logs: Vec<(u64, PathBuf)> = fs::read_dir(db)?
            .filter_map(|e| e.ok())
            .filter_map(|e| {
                let n = e.file_name().to_string_lossy().strip_suffix(".log")?.parse::<u64>().ok()?;
                (n >= m.log_number || (m.prev_log_number != 0 && n == m.prev_log_number)).then(|| (n, e.path()))
            })
            .collect();
        logs.sort();
        for (_, p) in logs {
            let mut recs = read_wal(&p)?;
            recs.sort_by(|a, b| a.key.cmp(&b.key).then(b.seq.cmp(&a.seq)));
            runs.push(Run::Mem(recs.into_iter()));
        }
        let mut it = Self { runs, heap: BinaryHeap::new(), last_key: None };
        for i in 0..it.runs.len() {
            it.pull(i)?;
        }
        Ok(it)
    }

    fn pull(&mut self, run: usize) -> io::Result<()> {
        if let Some(r) = self.runs[run].next() {
            self.heap.push(Reverse(HeapItem { rec: r?, run }));
        }
        Ok(())
    }
}

impl Iterator for DbIter {
    type Item = io::Result<Record>;
    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let Reverse(top) = self.heap.pop()?;
            if let Err(e) = self.pull(top.run) {
                return Some(Err(e));
            }
            if self.last_key.as_deref() == Some(&top.rec.key[..]) {
                continue; // 古い版
            }
            self.last_key = Some(top.rec.key.clone());
            if top.rec.kind == TYPE_DELETE {
                continue;
            }
            return Some(Ok(top.rec));
        }
    }
}

// ---- 書き出し（新しい DB を 1 つ作る） ----

const BLOCK_SIZE: usize = 160 * 1024; // Mojang は大きめ
const TABLE_SIZE: usize = 8 * 1024 * 1024;
const RESTART: usize = 16;

struct BlockBuilder {
    buf: Vec<u8>,
    restarts: Vec<u32>,
    last: Vec<u8>,
    n: usize,
}

impl BlockBuilder {
    fn new() -> Self {
        Self { buf: vec![], restarts: vec![0], last: vec![], n: 0 }
    }
    fn add(&mut self, k: &[u8], v: &[u8]) {
        let mut sh = 0;
        if self.n % RESTART == 0 {
            if self.n > 0 {
                self.restarts.push(self.buf.len() as u32);
            }
        } else {
            sh = self.last.iter().zip(k).take_while(|(a, b)| a == b).count();
        }
        put_varint(&mut self.buf, sh as u64);
        put_varint(&mut self.buf, (k.len() - sh) as u64);
        put_varint(&mut self.buf, v.len() as u64);
        self.buf.extend_from_slice(&k[sh..]);
        self.buf.extend_from_slice(v);
        self.last = k.to_vec();
        self.n += 1;
    }
    fn finish(mut self) -> Vec<u8> {
        for r in &self.restarts {
            self.buf.extend_from_slice(&r.to_le_bytes());
        }
        self.buf.extend_from_slice(&(self.restarts.len() as u32).to_le_bytes());
        self.buf
    }
    fn size(&self) -> usize {
        self.buf.len() + 4 * self.restarts.len() + 4
    }
}

fn write_raw_block(out: &mut Vec<u8>, content: &[u8], compress: bool) -> (u64, u64) {
    let (typ, body) = if compress {
        let mut e = flate2::write::DeflateEncoder::new(vec![], flate2::Compression::new(6));
        e.write_all(content).unwrap();
        (4u8, e.finish().unwrap())
    } else {
        (0u8, content.to_vec())
    };
    let off = out.len() as u64;
    out.extend_from_slice(&body);
    out.push(typ);
    out.extend_from_slice(&mask_crc(crc32c(&[&body, &[typ]])).to_le_bytes());
    (off, body.len() as u64)
}

fn handle(out: &mut Vec<u8>, (o, s): (u64, u64)) {
    put_varint(out, o);
    put_varint(out, s);
}

/// キーの順に渡された (key, value) から、新しい DB を作る。
/// 全部を最下段（レベル 6）の重ならないファイルとして置く。
pub struct DbWriter {
    dir: PathBuf,
    next_file: u64,
    seq: u64,
    files: Vec<FileMeta>,
    table: Vec<u8>,
    block: BlockBuilder,
    index: BlockBuilder,
    first_key: Option<Vec<u8>>,
    last_key: Vec<u8>,
    last_ikey: Vec<u8>,
    /// 書いているファイルの段（ふつうは 6。overlay の後は 0）
    level: u32,
}

impl DbWriter {
    pub fn create(dir: &Path) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        if fs::read_dir(dir)?.next().is_some() {
            return err(format!("{} が空でない", dir.display()));
        }
        Ok(Self {
            dir: dir.into(),
            next_file: 5,
            seq: 0,
            files: vec![],
            table: vec![],
            block: BlockBuilder::new(),
            index: BlockBuilder::new(),
            first_key: None,
            last_key: vec![],
            last_ikey: vec![],
            level: 6,
        })
    }

    fn ikey(&self, k: &[u8], seq: u64) -> Vec<u8> {
        let mut v = k.to_vec();
        v.extend_from_slice(&((seq << 8) | TYPE_VALUE as u64).to_le_bytes());
        v
    }

    pub fn add(&mut self, key: &[u8], value: &[u8]) -> io::Result<()> {
        if !self.last_key.is_empty() && key <= &self.last_key[..] {
            return err(format!("DbWriter: キーが順に並んでいない: {:02x?} の後に {:02x?}", self.last_key, key));
        }
        self.seq += 1;
        let ik = self.ikey(key, self.seq);
        if self.first_key.is_none() {
            self.first_key = Some(ik.clone());
        }
        self.block.add(&ik, value);
        self.last_key = key.to_vec();
        self.last_ikey = ik;
        if self.block.size() >= BLOCK_SIZE {
            self.flush_block();
            if self.table.len() >= TABLE_SIZE {
                self.finish_table()?;
            }
        }
        Ok(())
    }

    fn flush_block(&mut self) {
        if self.block.n == 0 {
            return;
        }
        let b = std::mem::replace(&mut self.block, BlockBuilder::new()).finish();
        let h = write_raw_block(&mut self.table, &b, true);
        let mut hv = vec![];
        handle(&mut hv, h);
        let k = self.last_ikey.clone();
        self.index.add(&k, &hv);
    }

    fn finish_table(&mut self) -> io::Result<()> {
        self.flush_block();
        let Some(first) = self.first_key.take() else { return Ok(()) };
        let meta = write_raw_block(&mut self.table, &BlockBuilder::new().finish(), false);
        let idx = std::mem::replace(&mut self.index, BlockBuilder::new()).finish();
        let ih = write_raw_block(&mut self.table, &idx, false);
        let mut footer = vec![];
        handle(&mut footer, meta);
        handle(&mut footer, ih);
        footer.resize(40, 0);
        footer.extend_from_slice(&0xdb47_7524_8b80_fb57u64.to_le_bytes());
        self.table.extend_from_slice(&footer);
        let number = self.next_file;
        self.next_file += 1;
        let data = std::mem::take(&mut self.table);
        write_synced(&self.dir.join(format!("{number:06}.ldb")), &data)?;
        let largest = self.last_ikey.clone();
        self.files.push(FileMeta { number, level: self.level, size: data.len() as u64, smallest: first, largest });
        Ok(())
    }

    /// 最後に、上に重ねる記録をレベル 0 のファイルにする（同じキーは新しいこちらが勝つ）。キーの順に渡す。
    /// karo-world export が、チャンクを読みながら見つけたエンティティ（actorprefix・digp）を書くのに使う。
    pub fn overlay(&mut self, kv: &[(Vec<u8>, Vec<u8>)]) -> io::Result<()> {
        self.finish_table()?;
        self.level = 0;
        self.last_key.clear();
        for (k, v) in kv {
            self.add(k, v)?;
        }
        self.finish_table()
    }

    /// 残りを書き、MANIFEST と CURRENT を作る。
    pub fn finish(mut self) -> io::Result<usize> {
        self.finish_table()?;
        let mut edit = vec![];
        let s = b"leveldb.BytewiseComparator";
        put_varint(&mut edit, 1);
        put_varint(&mut edit, s.len() as u64);
        edit.extend_from_slice(s);
        put_varint(&mut edit, 2);
        put_varint(&mut edit, 3); // log number（空の 000003.log）
        put_varint(&mut edit, 3);
        put_varint(&mut edit, self.next_file);
        put_varint(&mut edit, 4);
        put_varint(&mut edit, self.seq);
        for f in &self.files {
            put_varint(&mut edit, 7);
            put_varint(&mut edit, f.level as u64);
            put_varint(&mut edit, f.number);
            put_varint(&mut edit, f.size);
            put_varint(&mut edit, f.smallest.len() as u64);
            edit.extend_from_slice(&f.smallest);
            put_varint(&mut edit, f.largest.len() as u64);
            edit.extend_from_slice(&f.largest);
        }
        let mut lw = LogWriter::new();
        lw.add(&edit);
        write_synced(&self.dir.join("MANIFEST-000002"), &lw.finish())?;
        write_synced(&self.dir.join("000003.log"), &[])?;
        write_synced(&self.dir.join("CURRENT"), b"MANIFEST-000002\n")?;
        Ok(self.files.len())
    }
}

/// 名前を付け替える（上書き）。Linux は rename そのまま。
/// Windows は、開いたままのファイルの上へは rename できないことがあるので、先に今のファイルを脇へ避ける
pub fn rename_over(from: &Path, to: &Path) -> io::Result<()> {
    match fs::rename(from, to) {
        Ok(()) => Ok(()),
        #[cfg(windows)]
        Err(_) if to.exists() => {
            let old = to.with_extension("old-swap");
            let _ = fs::remove_file(&old);
            fs::rename(to, &old)?;
            if let Err(e) = fs::rename(from, to) {
                let _ = fs::rename(&old, to);
                return Err(e);
            }
            let _ = fs::remove_file(&old);
            Ok(())
        }
        Err(e) => Err(e),
    }
}

/// 一時ファイルに書いて fsync し、名前を付け替える。
pub fn write_synced(path: &Path, data: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("tmp-write");
    let r = (|| {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        rename_over(&tmp, path)
    })();
    if r.is_err() {
        // ディスクが一杯などで書けなかった: 元のファイルはそのまま。書きかけの一時ファイルは消す（場所を空けたままにしない）
        let _ = fs::remove_file(&tmp);
        return r;
    }
    if let Some(d) = path.parent() {
        if let Ok(f) = fs::File::open(d) {
            let _ = f.sync_all();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32c_known() {
        assert_eq!(crc32c(&[b"123456789"]), 0xe306_9283);
    }

    #[test]
    fn write_then_read() {
        let dir = std::env::temp_dir().join(format!("karo-ldb-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut w = DbWriter::create(&dir).unwrap();
        let mut want = vec![];
        for i in 0..20000u32 {
            let k = format!("key{i:08}").into_bytes();
            let v = vec![(i % 251) as u8; (i % 300) as usize];
            w.add(&k, &v).unwrap();
            want.push((k, v));
        }
        w.finish().unwrap();
        let got: Vec<(Vec<u8>, Vec<u8>)> =
            DbIter::open(&dir, DbFilter { file: None }).unwrap().map(|r| r.unwrap()).map(|r| (r.key, r.value)).collect();
        assert_eq!(got.len(), want.len());
        assert!(got == want);
        fs::remove_dir_all(&dir).unwrap();
    }
}
