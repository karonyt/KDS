//! 12/21 クライアントのラグ: リージョンのチャンクの、送るバイオーム（LevelChunk の中身）の大きさを測る道具。
//! kwf_netsize <region.kwr>... : 今の書き方と、前と同じ区切りを 0xff にする書き方の合計を出す
use karo_server::proto::io::{Reader, Writer};
use karo_server::world::bedrock::{word_count, ChunkPos, TAG_DATA3D};
use karo_server::world::kwf::{Payload, Region};
use std::path::Path;

fn canon(bits: u8, raw: &[u8], pal: &[u32]) -> Vec<u8> {
    // 4096 個の番号に戻し、使っている値だけで詰め直す
    let mut idx = vec![0u32; 4096];
    if bits > 0 {
        let per = 32 / bits as usize;
        let mask = (1u32 << bits) - 1;
        for i in 0..4096 {
            let wi = i / per; let sh = (i % per) * bits as usize;
            let word = u32::from_le_bytes(raw[wi*4..wi*4+4].try_into().unwrap());
            idx[i] = (word >> sh) & mask;
        }
    }
    let vals: Vec<u32> = idx.iter().map(|&i| *pal.get(i as usize).unwrap_or(&pal[0])).collect();
    let mut used: Vec<u32> = vec![];
    for &v in &vals { if !used.contains(&v) { used.push(v); } }
    let mut w = Writer::new();
    if used.len() == 1 { w.u8(1); w.vari32(used[0] as i32); return w.into_inner(); }
    let nb = [1u8,2,3,4,5,6,8,16].into_iter().find(|&b| (1usize << b) >= used.len()).unwrap();
    w.u8((nb << 1) | 1);
    let per = 32 / nb as usize;
    let words = (4096 + per - 1) / per;
    for wi in 0..words { let mut word = 0u32; for j in 0..per { let i = wi*per+j; if i >= 4096 {break;} let k = used.iter().position(|&u| u == vals[i]).unwrap() as u32; word |= k << (j * nb as usize); } w.bytes(&word.to_le_bytes()); }
    w.vari32(used.len() as i32);
    for &u in &used { w.vari32(u as i32); }
    w.into_inner()
}

fn biomes_c(d: &[u8], n_subs: usize) -> usize {
    let mut w = Writer::new();
    let mut written = 0;
    let mut r = Reader::new(&d[512..]);
    let mut last: Option<Vec<u8>> = None;
    while written < n_subs && r.remaining() > 0 {
        let Ok(h) = r.u8() else { break };
        let bits = h >> 1;
        if bits == 0x7f { if last.is_none() { break; } w.u8(0xff); written += 1; continue; }
        let Ok(raw) = r.take(word_count(bits) * 4) else { break };
        let raw = raw.to_vec();
        let n = if bits == 0 { 1 } else { match r.u32() { Ok(n) => n as usize, Err(_) => break } };
        let pal: Vec<u32> = (0..n).map(|_| r.u32().unwrap_or(0)).collect();
        let b = canon(bits, &raw, &pal);
        if last.as_ref() == Some(&b) { w.u8(0xff); } else { w.bytes(&b); }
        last = Some(b); written += 1;
    }
    while written < n_subs { w.u8(0xff); written += 1; }
    w.into_inner().len()
}

fn biomes(d: &[u8], n_subs: usize, dedupe: bool) -> usize {
    let mut w = Writer::new();
    let mut written = 0;
    let mut r = Reader::new(&d[512..]);
    let mut last: Option<Vec<u8>> = None;
    while written < n_subs && r.remaining() > 0 {
        let Ok(h) = r.u8() else { break };
        let bits = h >> 1;
        if bits == 0x7f {
            if last.is_none() { break; }
            w.u8(0xff); written += 1; continue;
        }
        let mut one = Writer::new();
        one.u8((bits << 1) | 1);
        let Ok(raw) = r.take(word_count(bits) * 4) else { break };
        one.bytes(raw);
        let n = if bits == 0 { 1 } else { match r.u32() { Ok(n) => n as usize, Err(_) => break } };
        if bits != 0 { one.vari32(n as i32); }
        for _ in 0..n { if let Ok(v) = r.u32() { one.vari32(v as i32); } }
        let b = one.into_inner();
        if dedupe && last.as_ref() == Some(&b) { w.u8(0xff); } else { w.bytes(&b); }
        last = Some(b);
        written += 1;
    }
    while written < n_subs { w.u8(0xff); written += 1; }
    w.into_inner().len()
}

fn main() {
    let (mut n, mut a, mut b, mut mx, mut cc) = (0usize, 0usize, 0usize, 0usize, 0usize);
    let mut hist = std::collections::BTreeMap::<u8, usize>::new();
    for p in std::env::args().skip(1) {
        let name = Path::new(&p).file_name().unwrap().to_string_lossy().to_string();
        let parts: Vec<i32> = name.trim_start_matches("r.").trim_end_matches(".kwr").split('.').map(|x| x.parse().unwrap()).collect();
        let mut r = Region::open(Path::new(&p)).unwrap();
        for (lx, lz) in r.present() {
            let pos = ChunkPos { x: parts[0] * 32 + lx, z: parts[1] * 32 + lz, dim: 0 };
            let Ok(Some(c)) = r.read(pos) else { continue };
            for e in &c.entries {
                if let (TAG_DATA3D, Payload::Raw(v)) = (e.tag, &e.payload) {
                    if v.len() <= 512 { continue; }
                    let mut rr = Reader::new(&v[512..]);
                    let mut k = 0; while let Ok(h) = rr.u8() { *hist.entry(h >> 1).or_default() += 1; k += 1; let bits = h>>1; if bits==0x7f {continue;} if rr.take(word_count(bits)*4).is_err(){break;} let n2 = if bits==0 {1} else { rr.u32().unwrap_or(0) as usize }; for _ in 0..n2 { let _ = rr.u32(); } if k > 40 {break;} }
                    let x = biomes(v, 35, false);
                    n += 1; a += x; b += biomes(v, 35, true); cc += biomes_c(v, 35); mx = mx.max(x);
                }
            }
        }
    }
    println!("チャンク {n}・今 平均 {} B（最大 {mx}）・同じ区切りを 0xff 平均 {} B", a / n.max(1), b / n.max(1));
    println!("詰め直し 平均 {} B", cc / n.max(1));
    println!("区切りの bits の数: {:?}", hist);
}
