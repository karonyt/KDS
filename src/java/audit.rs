//! KARO_JAVA_AUDIT=1: ワールド全体を読んで、Java の状態に当たらず石に落ちる統合版の状態を数えて出す（多い順）。
//! 起動のときに 1 回だけ（本番では付けない）。

use std::collections::HashMap;

use super::data::JavaData;
use crate::game::session::Shared;
use crate::world::bedrock::{self, ChunkPos};
use crate::world::kwf::{self, Payload};

pub fn run(shared: &Shared, data: &JavaData) {
    let Ok(root) = std::env::var("KARO_WORLD") else { return };
    let root = std::path::PathBuf::from(root);
    let t0 = std::time::Instant::now();
    let mut miss: HashMap<u32, u64> = HashMap::new();
    let (mut total, mut chunks) = (0u64, 0u64);
    for (dim, rx, rz) in kwf::list_regions(&root).unwrap_or_default() {
        let Ok(reg) = kwf::Region::open(&kwf::region_path(&root, dim, rx, rz)) else { continue };
        let Some(w) = shared.world_in(dim) else { continue };
        for (lx, lz) in reg.present() {
            let pos = ChunkPos { x: rx * 32 + lx, z: rz * 32 + lz, dim };
            let Ok(Some((c, rids))) = w.raw_chunk(pos, &shared.blocks, shared.fallback_block) else { continue };
            chunks += 1;
            for e in &c.entries {
                if let (bedrock::TAG_SUBCHUNK, Payload::Sub { layers, .. }) = (e.tag, &e.payload) {
                    let Some((h, words, pal)) = layers.first() else { continue };
                    let bits = h >> 1;
                    let ok: Vec<bool> = pal.iter().map(|&p| rids.get(p as usize).is_none_or(|hh| data.from_bedrock.contains_key(hh))).collect();
                    if ok.iter().all(|&x| x) {
                        total += 4096;
                        continue;
                    }
                    for bi in 0..4096usize {
                        let i = super::chunk::palette_index(bits, words, bi);
                        total += 1;
                        if !ok.get(i).copied().unwrap_or(true) {
                            *miss.entry(rids[pal[i] as usize]).or_default() += 1;
                        }
                    }
                }
            }
        }
    }
    report(shared, miss, total, chunks, t0);
}

fn report(shared: &Shared, miss: HashMap<u32, u64>, total: u64, chunks: u64, t0: std::time::Instant) {
    let mut v: Vec<(u32, u64)> = miss.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1));
    let bad: u64 = v.iter().map(|x| x.1).sum();
    eprintln!("java-audit: チャンク {chunks}・ブロック {total}・石に落ちる {bad}（{} 種類の状態）・{:?}", v.len(), t0.elapsed());
    let mut by_name: HashMap<String, (u64, usize)> = HashMap::new();
    for (h, n) in &v {
        let name = shared.blocks.by_hash(*h).map(|b| b.name.clone()).unwrap_or_else(|| format!("#{h}"));
        let e = by_name.entry(name).or_default();
        e.0 += n;
        e.1 += 1;
    }
    let mut names: Vec<_> = by_name.into_iter().collect();
    names.sort_by(|a, b| b.1 .0.cmp(&a.1 .0));
    for (n, (c, k)) in names.iter().take(300) {
        eprintln!("java-audit: 名前 {c:>9} {n}（状態 {k}）");
    }
    for (h, n) in v.iter().take(300) {
        let d = shared.blocks.by_hash(*h).map(|b| format!("{} {:?}", b.name, b.states)).unwrap_or_default();
        eprintln!("java-audit: 状態 {n:>9} {d}");
    }
}
