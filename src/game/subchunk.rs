//! 要求方式のチャンク（12/8）。BDS 1.26.66 はチャンクを LevelChunk の枠（バイオーム・上限）だけで送り、
//! クライアントが SubChunkRequest で頼んだサブチャンクを、高さの地図（光・描画）つきの SubChunk で返す。
//! 全部送りだとクライアントが明るさを自分で計算し直すので、光の描画が遅れていた（ロビーで実機）。
//! 形は BDS の写しで撮って突き合わせた（gt-join の GT_SUBREQ・GT_CHUNKLOG）。

use super::session::Shared;
use crate::proto::packets::{self as pk, SubEntry};
use crate::world::bedrock::ChunkPos;
use crate::world::source::NetParts;
use std::collections::HashMap;

/// 要求方式で送るか（KARO_SUBCHUNK=0 で前の全部送りに戻す）
pub fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("KARO_SUBCHUNK").map(|v| v.trim() != "0").unwrap_or(true))
}

/// 高さの地図に数えるか: bit0 光・bit1 描画。
/// BDS 1.26.66 のロビーで撮った SubChunk の高さの地図から割り出した（12/8。tools/subchunk/learn-hm.py の答え）:
/// 光で数える = 不透明・光る固いブロック（シーランタン・グロウストーン・フロッグライト）・葉・ハーフ・水・遮光ガラス。
/// 数えない = ガラス・階段・トラップドア・看板・塀・フェンス・鉄格子・光ブロック・植物など。描画では水を数えない
pub fn class(sh: &Shared, rid: u32) -> u8 {
    let name = sh.blocks.by_hash(rid).map(|b| b.name.as_str()).unwrap_or("");
    let props = sh.tables.blocks.get(&rid);
    let addon = !name.is_empty() && !name.starts_with("minecraft:");
    let light = if addon {
        // アドオンのブロックは、1 マスいっぱいで光を通さないものだけ（ロビーのジャンプ台など 16x2x16 は BDS も数えない）
        props.is_some_and(|b| b.diffuse.is_none_or(|d| d > 0) && b.solid.iter().all(|&x| x))
    } else if name.ends_with("_stairs") {
        false
    } else if name.ends_with("_slab") {
        true
    } else {
        match props {
            None => true,
            Some(b) => match b.diffuse {
                None => true,
                Some(d) if d > 0 => true,
                // 光る固いブロック（dragonfly の表は diffuse 0 だが BDS は数える）
                Some(_) => b.light > 0 && b.solid.iter().all(|&x| x),
            },
        }
    };
    if !light {
        return 0;
    }
    let liquid = matches!(name, "minecraft:water" | "minecraft:flowing_water" | "minecraft:lava" | "minecraft:flowing_lava");
    if liquid { 1 } else { 3 }
}

/// LevelChunk（要求方式）。チャンクが無ければ None。
/// cache: クライアントのキャッシュ（blobcache.rs）で送る相手。BDS と同じく、バイオームを blob 1 つにして中身は縁の 1 バイトだけ
pub fn level_chunk(sh: &Shared, dim: i32, x: i32, z: i32, cache: Option<u64>) -> std::io::Result<Option<Vec<u8>>> {
    let Some(w) = sh.world_in(dim) else { return Ok(None) };
    let pos = ChunkPos { x, z, dim };
    Ok(w.network_parts(pos, &sh.blocks, sh.air, sh.fallback_block, None, false)?.map(|p| match cache {
        // biomes の終わりは縁（ボーダーの柱の数 1 バイト + 柱。world/border.rs）
        Some(conn) if p.biomes.len() > p.border => {
            let (bio, border) = p.biomes.split_at(p.biomes.len() - p.border);
            let h = super::blobcache::xxh64(bio);
            super::blobcache::put(conn, vec![(h, bio.to_vec())]);
            pk::level_chunk_request_blobs(x, z, dim, p.count as i32, &[h], border)
        }
        _ => pk::level_chunk_request(x, z, dim, p.count as i32, &p.biomes),
    }))
}

/// 列ごとの上（y+1）から、サブチャンク base のところの高さの地図（-1 下・16 上）と種類
fn height_map(tops: &[i32; 256], base: i32) -> (u8, Option<[[i8; 16]; 16]>) {
    let mut m = [[0i8; 16]; 16];
    let (mut all_hi, mut all_lo) = (true, true);
    for z in 0..16 {
        for x in 0..16 {
            let t = tops[z * 16 + x];
            let v = if t == i32::MIN { -1 } else { (t - base).clamp(-1, 16) };
            all_hi &= v == 16;
            all_lo &= v == -1;
            m[z][x] = v as i8;
        }
    }
    if all_hi {
        (2, None)
    } else if all_lo {
        (3, None)
    } else {
        (1, Some(m))
    }
}

/// SubChunkRequest の返事。sent(x, z) はそのチャンクを LevelChunk で送ってあるか
/// cache: クライアントのキャッシュで送る相手。成功の区切りは地形を blob にして、中身はブロックエンティティだけ（BDS と同じ）
pub fn answer(sh: &Shared, dim: i32, center: [i32; 3], offs: &[[i8; 3]], sent: &dyn Fn(i32, i32) -> bool, cache: Option<u64>) -> Vec<u8> {
    let w = sh.world_in(dim);
    let cls = |r: u32| class(sh, r);
    let mut parts: HashMap<(i32, i32), Option<NetParts>> = HashMap::new();
    let mut out = Vec::with_capacity(offs.len());
    let mut blobs: Vec<(u64, Vec<u8>)> = vec![];
    for &o in offs {
        let (cx, sy, cz) = (center[0] + o[0] as i32, center[1] + o[1] as i32, center[2] + o[2] as i32);
        let none = |result| SubEntry { offset: o, result, payload: None, hm: (0, None), rhm: (0, None), blob: None };
        let Some(w) = w.as_ref() else {
            out.push(none(3));
            continue;
        };
        if !sent(cx, cz) {
            out.push(none(2));
            continue;
        }
        let p = parts.entry((cx, cz)).or_insert_with(|| w.network_parts(ChunkPos { x: cx, z: cz, dim }, &sh.blocks, sh.air, sh.fallback_block, Some(&cls), true).ok().flatten());
        let Some(p) = p.as_ref() else {
            out.push(none(2));
            continue;
        };
        let i = sy - p.min_sub;
        if i < 0 || i as usize >= p.subs.len() {
            out.push(none(5));
            continue;
        }
        let base = sy * 16;
        let tops = p.tops.as_ref().expect("高さ");
        let hm = height_map(&tops[0], base);
        let rhm_full = height_map(&tops[1], base);
        let rhm = if rhm_full == hm && hm.0 == 1 { (4, None) } else { rhm_full };
        let bes: Vec<&Vec<u8>> = p.block_entities.iter().filter(|(y, _)| y.div_euclid(16) == sy).map(|(_, b)| b).collect();
        // 地形（区切り）。空気だけでブロックエンティティがあるときは空気 1 種の区切り
        let terrain = match &p.subs[i as usize] {
            Some(b) => Some(b.clone()),
            None if !bes.is_empty() => {
                let mut v = vec![9u8, 1, sy as i8 as u8, 1];
                let mut ww = crate::proto::io::Writer::new();
                ww.vari32(sh.air as i32);
                v.extend_from_slice(&ww.into_inner());
                Some(v)
            }
            None => None,
        };
        let Some(mut terrain) = terrain else {
            out.push(SubEntry { offset: o, result: 6, payload: None, hm, rhm, blob: None });
            continue;
        };
        let (payload, blob) = match cache {
            Some(_) => {
                let h = super::blobcache::xxh64(&terrain);
                blobs.push((h, terrain));
                (bes.iter().flat_map(|b| b.iter().copied()).collect(), Some(h))
            }
            None => {
                for be in &bes {
                    terrain.extend_from_slice(be);
                }
                (terrain, None)
            }
        };
        out.push(SubEntry { offset: o, result: 1, payload: Some(payload), hm, rhm, blob });
    }
    if let Some(conn) = cache {
        super::blobcache::put(conn, blobs);
    }
    pk::sub_chunk_c(cache.is_some(), dim, center, &out)
}
