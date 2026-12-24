//! リソースパックを配る（BDS と同じ置き方）。
//!
//! - どれを配るか: <ワールド>/world_resource_packs.json（pack_id・version、上ほど優先）。
//! - どこにあるか: <サーバー>/resource_packs・development_resource_packs（KARO_PACK_DIRS=a:b で足せる）の
//!   フォルダ（manifest.json を持つ）か .zip / .mcpack。
//! - フォルダは起動のときに一度だけ zip にして <サーバー>/pack-cache/ に置く（中身が変わっていなければ作り直さない）。
//! - 送るときはその zip から 128KB ずつ読む（メモリに全部は載せない）。
//! - KARO_PACK_URL=https://… があれば、そこ（<URL>/<pack-cache の zip の名前>。名前に中身の番号が入る）から取ってもらう（重い配信をサーバーから外す）。
//!   置いてある（HEAD で 200・大きさが同じ）と確かめたパックだけ URL を付け、無いものは今までどおりサーバーから送る（12/13 資源4 は R2 の packs.karon.jp。
//!   上げるのは karonsub2 の kds-packs-r2.py）。

use std::collections::HashMap;
use std::io::Write;
use crate::os::ReadAt;
use std::path::{Path, PathBuf};

pub const CHUNK: u32 = 128 * 1024;

pub struct Pack {
    pub uuid: [u8; 16],
    pub uuid_str: String,
    pub version: String,
    pub file: std::fs::File,
    pub size: u64,
    pub sha256: [u8; 32],
    pub url: String,
}

#[derive(Default)]
pub struct Packs {
    pub list: Vec<Pack>,
    pub required: bool,
}

pub fn parse_uuid(s: &str) -> Option<[u8; 16]> {
    let h: String = s.chars().filter(|c| *c != '-').collect();
    if h.len() != 32 {
        return None;
    }
    let mut u = [0u8; 16];
    for i in 0..16 {
        u[i] = u8::from_str_radix(&h[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(u)
}

fn ver_str(v: &serde_json::Value) -> Option<String> {
    match v {
        serde_json::Value::Array(a) => Some(a.iter().map(|x| x.as_i64().unwrap_or(0).to_string()).collect::<Vec<_>>().join(".")),
        serde_json::Value::String(s) => Some(s.clone()),
        _ => None,
    }
}

/// 置き場所の 1 つ（フォルダか zip）
enum Source {
    Dir(PathBuf),
    Zip(PathBuf),
}

/// manifest.json の header（uuid・版）
fn manifest_of(text: &[u8]) -> Option<(String, String)> {
    // manifest にはコメントが入っていることがある
    let s = String::from_utf8_lossy(text);
    let cleaned: String = s.lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
    let j: serde_json::Value = serde_json::from_str(&cleaned).ok()?;
    let h = &j["header"];
    Some((h["uuid"].as_str()?.to_ascii_lowercase(), ver_str(&h["version"])?))
}

/// zip の中の manifest.json（いちばん浅いもの）を読む
fn zip_manifest(path: &Path) -> Option<(String, String)> {
    let data = std::fs::read(path).ok()?;
    let mut best: Option<(usize, Vec<u8>)> = None;
    for (name, body) in read_zip(&data)? {
        if name.ends_with("manifest.json") {
            let depth = name.matches('/').count();
            if best.as_ref().map(|(d, _)| depth < *d).unwrap_or(true) {
                best = Some((depth, body));
            }
        }
    }
    manifest_of(&best?.1)
}

/// 置き場所を全部見て uuid → 置き場所
fn scan(dirs: &[PathBuf]) -> HashMap<String, (String, Source)> {
    let mut m = HashMap::new();
    for d in dirs {
        let Ok(rd) = std::fs::read_dir(d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                if let Some((u, v)) = std::fs::read(p.join("manifest.json")).ok().and_then(|t| manifest_of(&t)) {
                    m.entry(u).or_insert((v, Source::Dir(p)));
                }
            } else if matches!(p.extension().and_then(|x| x.to_str()), Some("zip" | "mcpack")) {
                if let Some((u, v)) = zip_manifest(&p) {
                    m.entry(u).or_insert((v, Source::Zip(p)));
                }
            }
        }
    }
    m
}

impl Packs {
    pub fn load(server_root: &Path, world_root: Option<&Path>, required: bool) -> Self {
        let mut out = Packs { list: vec![], required };
        let Some(world_root) = world_root else { return out };
        // KARO_RP_LIST=<world_resource_packs.json と同じ形のファイル>: 配るリソースパックの一覧をワールドのものでなくこれにする
        // （入口につないだ本体どうしで、入るときに配るパックをそろえる。KARO_BP_LIST と対）
        let list = std::env::var("KARO_RP_LIST").ok().filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| world_root.join("world_resource_packs.json"));
        let Ok(text) = std::fs::read(&list) else { return out };
        let Ok(want) = serde_json::from_slice::<serde_json::Value>(&text) else {
            eprintln!("リソースパック: world_resource_packs.json を読めない");
            return out;
        };
        let mut dirs = vec![server_root.join("resource_packs"), server_root.join("development_resource_packs")];
        if let Ok(extra) = std::env::var("KARO_PACK_DIRS") {
            dirs.extend(extra.split(':').filter(|s| !s.is_empty()).map(PathBuf::from));
        }
        let found = scan(&dirs);
        let cache = server_root.join("pack-cache");
        let _ = std::fs::create_dir_all(&cache);
        let url = std::env::var("KARO_PACK_URL").ok();
        let t = std::time::Instant::now();
        let mut total = 0u64;
        let mut files = vec![];
        for w in want.as_array().into_iter().flatten() {
            let Some(id) = w["pack_id"].as_str().map(|s| s.to_ascii_lowercase()) else { continue };
            let Some((ver, src)) = found.get(&id) else {
                eprintln!("リソースパック: {id} が見つからない（飛ばす）");
                continue;
            };
            let Some(uuid) = parse_uuid(&id) else { continue };
            let zip_path = match src {
                Source::Zip(p) => p.clone(),
                Source::Dir(d) => match build_cached_zip(d, &cache, &id, ver) {
                    Ok(p) => p,
                    Err(e) => {
                        eprintln!("リソースパック: {} を zip にできない: {e}", d.display());
                        continue;
                    }
                },
            };
            let Ok(file) = std::fs::File::open(&zip_path) else { continue };
            let size = file.metadata().map(|m| m.len()).unwrap_or(0);
            files.push((uuid, id, ver, zip_path, file, size));
        }
        // CDN にあるかの問い合わせ（1 個 0.15 秒ほど）を 1 つずつ待っていて、Earth の 14 個で 2.3 秒かかっていた（12/24）。いっぺんに聞く
        let looked: Vec<([u8; 32], String)> = std::thread::scope(|s| {
            let look = |(_, _, _, zip, _, size): &(_, _, _, PathBuf, _, u64)| (sha_of_file(zip).unwrap_or([0; 32]), url.as_deref().map(|u| cdn_url(u, zip, *size)).unwrap_or_default());
            let hs: Vec<_> = files.iter().map(|f| s.spawn(move || look(f))).collect();
            hs.into_iter().map(|h| h.join().unwrap_or(([0; 32], String::new()))).collect()
        });
        for ((uuid, id, ver, _, file, size), (sha256, url)) in files.into_iter().zip(looked) {
            total += size;
            out.list.push(Pack {
                uuid,
                uuid_str: id.clone(),
                version: ver.clone(),
                file,
                size,
                sha256,
                url,
            });
        }
        if !out.list.is_empty() {
            let cdn = out.list.iter().filter(|p| !p.url.is_empty()).count();
            eprintln!("リソースパック: {} 個・{:.1}MB・URL で配る {cdn} 個（{:?}）", out.list.len(), total as f64 / 1048576.0, t.elapsed());
        }
        out
    }

    /// 全部のパックの部分の数の合計（1 人が求めてよい数の目安）
    pub fn total_chunks(&self) -> u64 {
        self.list.iter().map(|p| p.size.div_ceil(CHUNK as u64)).sum()
    }

    /// "uuid_版" か "uuid" で探す
    pub fn find(&self, id: &str) -> Option<&Pack> {
        let (u, _) = id.split_once('_').unwrap_or((id, ""));
        let u = u.to_ascii_lowercase();
        self.list.iter().find(|p| p.uuid_str == u)
    }

    /// 1 つ分（index 番目の 128KB）
    pub fn chunk(&self, id: &str, index: u32) -> Option<(u64, Vec<u8>)> {
        let p = self.find(id)?;
        let off = index as u64 * CHUNK as u64;
        if off >= p.size {
            return None;
        }
        let n = (p.size - off).min(CHUNK as u64) as usize;
        let mut b = vec![0u8; n];
        p.file.read_exact_at(&mut b, off).ok()?;
        Some((off, b))
    }
}

fn sha_of_file(p: &Path) -> std::io::Result<[u8; 32]> {
    use sha2::Digest;
    let mut h = sha2::Sha256::new();
    let mut f = std::fs::File::open(p)?;
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = std::io::Read::read(&mut f, &mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().into())
}

/// フォルダの中身（相対パス・大きさ・更新時刻）。並びは名前順。
fn walk(root: &Path) -> Vec<(String, PathBuf, u64, u64)> {
    let mut out = vec![];
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() {
                stack.push(p);
            } else if m.is_file() {
                let rel = p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
                let mt = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
                out.push((rel, p, m.len(), mt));
            }
        }
    }
    out.sort();
    out
}

/// フォルダを zip にして置いておく。中身（名前・大きさ・時刻）が同じなら前のものを使う。
fn build_cached_zip(dir: &Path, cache: &Path, id: &str, ver: &str) -> std::io::Result<PathBuf> {
    let files = walk(dir);
    let mut fp: u64 = 0xcbf29ce484222325;
    for (rel, _, len, mt) in &files {
        for b in rel.bytes().chain(len.to_le_bytes()).chain(mt.to_le_bytes()) {
            fp ^= b as u64;
            fp = fp.wrapping_mul(0x100000001b3);
        }
    }
    let out = cache.join(format!("{id}_{ver}_{fp:016x}.zip"));
    if out.exists() {
        return Ok(out);
    }
    // 古いものは消す
    if let Ok(rd) = std::fs::read_dir(cache) {
        for e in rd.flatten() {
            if e.file_name().to_string_lossy().starts_with(&format!("{id}_")) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    let t = std::time::Instant::now();
    let tmp = out.with_extension("tmp");
    {
        let mut zw = ZipWriter::new(std::io::BufWriter::new(std::fs::File::create(&tmp)?));
        for (rel, p, _, _) in &files {
            zw.add(rel, &std::fs::read(p)?)?;
        }
        zw.finish()?;
    }
    std::fs::rename(&tmp, &out)?;
    eprintln!("リソースパック: {} を zip にした（{} 個のファイル・{:?}）", dir.display(), files.len(), t.elapsed());
    Ok(out)
}

/// 小さな zip の書き手（deflate・ZIP64 なし。4GB 未満のパック向け）
struct ZipWriter<W: Write> {
    w: W,
    off: u64,
    central: Vec<u8>,
    count: u16,
}

impl<W: Write> ZipWriter<W> {
    fn new(w: W) -> Self {
        Self { w, off: 0, central: vec![], count: 0 }
    }

    fn add(&mut self, name: &str, data: &[u8]) -> std::io::Result<()> {
        let mut crc = flate2::Crc::new();
        crc.update(data);
        let crc = crc.sum();
        // 縮まないもの（png・ogg など）はそのまま入れる
        let mut enc = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::new(6));
        enc.write_all(data)?;
        let deflated = enc.finish()?;
        let (method, body): (u16, &[u8]) = if deflated.len() < data.len() { (8, &deflated) } else { (0, data) };
        let nb = name.as_bytes();
        let mut h = Vec::with_capacity(30 + nb.len());
        h.extend_from_slice(&0x04034b50u32.to_le_bytes());
        h.extend_from_slice(&20u16.to_le_bytes()); // 必要な版
        h.extend_from_slice(&0x0800u16.to_le_bytes()); // 名前は UTF-8
        h.extend_from_slice(&method.to_le_bytes());
        h.extend_from_slice(&[0, 0, 0x21, 0]); // 時刻（1980-01-01）
        h.extend_from_slice(&crc.to_le_bytes());
        h.extend_from_slice(&(body.len() as u32).to_le_bytes());
        h.extend_from_slice(&(data.len() as u32).to_le_bytes());
        h.extend_from_slice(&(nb.len() as u16).to_le_bytes());
        h.extend_from_slice(&0u16.to_le_bytes());
        h.extend_from_slice(nb);
        self.w.write_all(&h)?;
        self.w.write_all(body)?;
        // 中央ディレクトリ
        let c = &mut self.central;
        c.extend_from_slice(&0x02014b50u32.to_le_bytes());
        c.extend_from_slice(&20u16.to_le_bytes());
        c.extend_from_slice(&20u16.to_le_bytes());
        c.extend_from_slice(&0x0800u16.to_le_bytes());
        c.extend_from_slice(&method.to_le_bytes());
        c.extend_from_slice(&[0, 0, 0x21, 0]);
        c.extend_from_slice(&crc.to_le_bytes());
        c.extend_from_slice(&(body.len() as u32).to_le_bytes());
        c.extend_from_slice(&(data.len() as u32).to_le_bytes());
        c.extend_from_slice(&(nb.len() as u16).to_le_bytes());
        c.extend_from_slice(&[0; 8]); // extra・comment・disk・内部属性
        c.extend_from_slice(&0u32.to_le_bytes()); // 外部属性
        c.extend_from_slice(&(self.off as u32).to_le_bytes());
        c.extend_from_slice(nb);
        self.off += (h.len() + body.len()) as u64;
        self.count += 1;
        Ok(())
    }

    fn finish(mut self) -> std::io::Result<()> {
        let cd_off = self.off;
        self.w.write_all(&self.central)?;
        let mut e = vec![];
        e.extend_from_slice(&0x06054b50u32.to_le_bytes());
        e.extend_from_slice(&[0; 4]);
        e.extend_from_slice(&self.count.to_le_bytes());
        e.extend_from_slice(&self.count.to_le_bytes());
        e.extend_from_slice(&(self.central.len() as u32).to_le_bytes());
        e.extend_from_slice(&(cd_off as u32).to_le_bytes());
        e.extend_from_slice(&0u16.to_le_bytes());
        self.w.write_all(&e)?;
        self.w.flush()
    }
}

/// zip を読む（manifest を探すため。中央ディレクトリから、deflate と無圧縮だけ）
pub fn read_zip(data: &[u8]) -> Option<Vec<(String, Vec<u8>)>> {
    read_zip_where(data, |n| n.ends_with("manifest.json"))
}

/// zip から名前が want に合うファイルだけ出す
pub fn read_zip_where(data: &[u8], want: impl Fn(&str) -> bool) -> Option<Vec<(String, Vec<u8>)>> {
    let le16 = |o: usize| -> Option<usize> { Some(u16::from_le_bytes(data.get(o..o + 2)?.try_into().ok()?) as usize) };
    let le32 = |o: usize| -> Option<usize> { Some(u32::from_le_bytes(data.get(o..o + 4)?.try_into().ok()?) as usize) };
    let eocd = (0..data.len().saturating_sub(21)).rev().take(70000).find(|&i| data[i..i + 4] == [0x50, 0x4b, 0x05, 0x06])?;
    let n = le16(eocd + 10)?;
    let mut o = le32(eocd + 16)?;
    let mut out = vec![];
    for _ in 0..n {
        if le32(o)? != 0x02014b50 {
            return None;
        }
        let method = le16(o + 10)?;
        let csize = le32(o + 20)?;
        let nl = le16(o + 28)?;
        let el = le16(o + 30)?;
        let cl = le16(o + 32)?;
        let lho = le32(o + 42)?;
        let name = String::from_utf8_lossy(data.get(o + 46..o + 46 + nl)?).to_string();
        o += 46 + nl + el + cl;
        if !want(&name) {
            continue;
        }
        let start = lho + 30 + le16(lho + 26)? + le16(lho + 28)?;
        let raw = data.get(start..start + csize)?;
        let body = match method {
            0 => raw.to_vec(),
            8 => {
                let mut d = flate2::read::DeflateDecoder::new(raw);
                let mut v = vec![];
                std::io::Read::read_to_end(&mut d, &mut v).ok()?;
                v
            }
            _ => continue,
        };
        out.push((name, body));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zip_round_trip() {
        let mut b = vec![];
        {
            let mut z = ZipWriter::new(&mut b);
            z.add("manifest.json", br#"{"header":{"uuid":"00000000-0000-0000-0000-000000000001","version":[1,2,3]}}"#).unwrap();
            z.add("textures/a.png", &[1, 2, 3, 4]).unwrap();
            z.finish().unwrap();
        }
        let files = read_zip(&b).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(manifest_of(&files[0].1), Some(("00000000-0000-0000-0000-000000000001".into(), "1.2.3".into())));
    }
}

/// CDN の住所（<URL>/<zip の名前>）。置いてあって大きさが同じときだけ返す（無いのに URL を渡すと、クライアントが取れずに入れない）
fn cdn_url(base: &str, zip: &Path, size: u64) -> String {
    let Some(name) = zip.file_name().and_then(|n| n.to_str()) else { return String::new() };
    let u = format!("{}/{}", base.trim_end_matches('/'), name);
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(std::time::Duration::from_secs(5))).build().into();
    match agent.head(&u).call() {
        Ok(r) if r.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok()) == Some(size) => u,
        Ok(r) => {
            eprintln!("リソースパック: {u} は大きさが違う（{:?}）。サーバーから送る", r.headers().get("content-length"));
            String::new()
        }
        Err(e) => {
            eprintln!("リソースパック: {u} が取れない（{e}）。サーバーから送る");
            String::new()
        }
    }
}
