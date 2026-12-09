//! KWF のチャンク → Java 版の LevelChunkWithLight（ブロックの状態・バイオーム・光）。
//! 作ったものは圧縮した形で使い回す（JavaServer の cache）。ワールドの変化（edits_since）で捨てる。

use super::codec::W;
use super::data::JavaData;
use crate::game::session::Shared;
use crate::world::bedrock::{self, ChunkPos};
use crate::world::kwf::{self, Payload};
use std::collections::VecDeque;

/// Java の次元の高さ（data/minecraft/dimension_type の min_y・height: 地上 -64/384・ネザー 0/256・エンド 0/256）。
/// 地上は world-min-y・world-max-y で変えられる（そのときは次元の定義も送る: data.rs の overworld_type）
pub fn java_height(dim: i32) -> (i32, i32) {
    match dim {
        0 => {
            let (lo, hi) = crate::world::terrain_gen::overworld_range();
            (lo, hi - lo)
        }
        1 | 2 => (0, 256),
        _ => (-64, 384),
    }
}

pub fn has_sky(dim: i32) -> bool {
    dim != 1
}

pub(crate) fn palette_index(bits: u8, words: &[u32], i: usize) -> usize {
    if bits == 0 {
        return 0;
    }
    let per = 32 / bits as usize;
    let w = words.get(i / per).copied().unwrap_or(0);
    ((w >> ((i % per) * bits as usize)) & ((1u32 << bits) - 1)) as usize
}

/// 統合版の Data3D のバイオーム（サブチャンクごと 4096 個、XZY）を読む。
fn read_biomes(d: &[u8], n_subs: usize) -> Vec<Option<(Vec<u32>, u8, Vec<u32>)>> {
    let mut out: Vec<Option<(Vec<u32>, u8, Vec<u32>)>> = vec![];
    if d.len() <= 512 {
        return out;
    }
    let mut r = crate::proto::io::Reader::new(&d[512..]);
    while out.len() < n_subs && r.remaining() > 0 {
        let Ok(h) = r.u8() else { break };
        let bits = h >> 1;
        if bits == 0x7f {
            let last = out.last().cloned().flatten();
            out.push(last);
            continue;
        }
        let Ok(raw) = r.take(bedrock::word_count(bits) * 4) else { break };
        let words: Vec<u32> = raw.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
        let n = if bits == 0 { 1 } else { r.u32().unwrap_or(0) as usize };
        let mut pal = Vec::with_capacity(n);
        for _ in 0..n {
            match r.u32() {
                Ok(v) => pal.push(v),
                Err(_) => break,
            }
        }
        out.push(Some((words, bits, pal)));
    }
    out
}

/// 値の並びを Java の BitStorage（値が long をまたがない）に詰める。
fn pack(bits: u32, vals: &[u32]) -> Vec<i64> {
    let per = (64 / bits) as usize;
    let mut out = vec![0i64; vals.len().div_ceil(per)];
    for (i, &v) in vals.iter().enumerate() {
        out[i / per] |= ((v as u64) << ((i % per) as u32 * bits)) as i64;
    }
    out
}

/// パレットつきの入れ物（ブロック: 4〜8 ビットは並べる・それより多ければ全体の番号 / バイオーム: 1〜3 ビット・それより多ければ全体）
fn write_container(w: &mut W, vals: &[u32], global_bits: u32, linear_min: u32, linear_max: u32) {
    let mut pal: Vec<u32> = vec![];
    let mut idx: Vec<u32> = Vec::with_capacity(vals.len());
    for &v in vals {
        let i = match pal.iter().position(|&p| p == v) {
            Some(i) => i,
            None => {
                pal.push(v);
                pal.len() - 1
            }
        };
        idx.push(i as u32);
        if pal.len() > 256 {
            break;
        }
    }
    if pal.len() == 1 {
        w.u8(0).varint(pal[0] as i32);
        return;
    }
    let need = 32 - (pal.len() as u32 - 1).leading_zeros();
    if pal.len() <= 256 && need <= linear_max {
        let bits = need.max(linear_min);
        w.u8(bits as u8).varint(pal.len() as i32);
        for &p in &pal {
            w.varint(p as i32);
        }
        for l in pack(bits, &idx) {
            w.i64(l);
        }
    } else {
        w.u8(global_bits as u8);
        for l in pack(global_bits, vals) {
            w.i64(l);
        }
    }
}

fn bits_for(n: u32) -> u32 {
    32 - (n.max(2) - 1).leading_zeros()
}

/// 1 チャンク分のブロック（Java の状態、y は Java の高さの下から、YZX）とバイオーム（区切り 4×4×4 ごと）
pub struct Grid {
    pub dim: i32,
    pub min_y: i32,
    pub height: i32,
    pub states: Vec<u32>,
    pub biomes: Vec<u32>,
}

impl Grid {
    #[inline]
    pub fn idx(&self, x: usize, y: usize, z: usize) -> usize {
        (y << 8) | (z << 4) | x
    }
}

/// KWF のチャンクを Java の状態の並びにする。
pub fn grid(shared: &Shared, data: &JavaData, dim: i32, cx: i32, cz: i32) -> Grid {
    let (min_y, height) = java_height(dim);
    let n = (height as usize) * 256;
    let mut states = vec![data.air; n];
    let n_secs = (height / 16) as usize;
    let default_biome = match dim {
        1 => data.registry_index("minecraft:worldgen/biome", "minecraft:nether_wastes"),
        2 => data.registry_index("minecraft:worldgen/biome", "minecraft:the_end"),
        _ => None,
    }
    .unwrap_or(data.plains);
    let mut biomes = vec![default_biome; n_secs * 64];
    let (blo, bhi) = crate::world::terrain_gen::y_range(dim);
    let water_hashes: [u32; 2] = {
        let h = |name: &str| shared.blocks.default_of(name).map(|b| b.network_hash).unwrap_or(u32::MAX);
        [h("minecraft:water"), h("minecraft:flowing_water")]
    };
    let raw = shared.world_in(dim).and_then(|w| w.raw_chunk(ChunkPos { x: cx, z: cz, dim }, &shared.blocks, shared.fallback_block).ok().flatten());
    match raw {
        Some((c, rids)) => {
            fill_from_kwf(&c, &rids, data, &mut states, &mut biomes, min_y, blo, bhi, shared.air, &water_hashes);
        }
        None if shared.worlds.is_empty() && dim == 0 => {
            // 平らな地面（KARO_WORLD なし）
            for &(y, rid) in &shared.flat {
                let s = data.state_of(rid);
                let yy = (y - min_y) as usize;
                for i in 0..256 {
                    states[(yy << 8) | i] = s;
                }
            }
        }
        None => {}
    }
    Grid { dim, min_y, height, states, biomes }
}

#[allow(clippy::too_many_arguments)]
fn fill_from_kwf(c: &kwf::Chunk, rids: &[u32], data: &JavaData, states: &mut [u32], biomes: &mut [u32], min_y: i32, blo: i32, bhi: i32, air: u32, water: &[u32; 2]) {
    let mut data3d: Option<&[u8]> = None;
    for e in &c.entries {
        match (e.tag, &e.payload) {
            (bedrock::TAG_SUBCHUNK, Payload::Sub { layers, .. }) => {
                let Some(sy) = e.sub else { continue };
                let y0 = sy as i32 * 16;
                if y0 < blo || y0 >= bhi || y0 < min_y {
                    continue;
                }
                let base = ((y0 - min_y) as usize) << 8;
                if base + 4096 > states.len() {
                    continue;
                }
                let Some((h, words, pal)) = layers.first() else { continue };
                let bits = h >> 1;
                // パレット → Java の状態（先に引いておく）
                let jp: Vec<u32> = pal.iter().map(|&p| rids.get(p as usize).copied().unwrap_or(air)).map(|hh| data.state_of(hh)).collect();
                let l1 = layers.get(1).map(|(h1, w1, p1)| {
                    let wet: Vec<bool> = p1.iter().map(|&p| rids.get(p as usize).is_some_and(|hh| water.contains(hh))).collect();
                    (h1 >> 1, w1, wet)
                });
                for bi in 0..4096usize {
                    let (x, z, y) = (bi >> 8, (bi >> 4) & 15, bi & 15);
                    let mut s = jp.get(palette_index(bits, words, bi)).copied().unwrap_or(data.air);
                    if let Some((b1, w1, wet)) = &l1 {
                        if wet.get(palette_index(*b1, w1, bi)).copied().unwrap_or(false) {
                            s = data.waterlogged[s as usize];
                        }
                    }
                    states[base | (y << 8) | (z << 4) | x] = s;
                }
            }
            (bedrock::TAG_DATA3D, Payload::Raw(v)) => data3d = Some(v),
            _ => {}
        }
    }
    if let Some(d) = data3d {
        let n_subs = ((bhi - blo) >> 4) as usize;
        let bs = read_biomes(d, n_subs);
        let n_secs = biomes.len() / 64;
        for js in 0..n_secs {
            let y0 = min_y + js as i32 * 16;
            let si = (y0 - blo) >> 4;
            let src = if si < 0 { bs.first() } else { bs.get(si as usize).or(bs.last()) };
            let Some(Some((words, bits, pal))) = src else { continue };
            for cell in 0..64usize {
                let (bx, by, bz) = ((cell & 3) * 4 + 2, (cell >> 4) * 4 + 2, ((cell >> 2) & 3) * 4 + 2);
                let bi = (bx << 8) | (bz << 4) | by;
                let b = pal.get(palette_index(*bits, words, bi)).copied().unwrap_or(1);
                if let Some(&j) = data.biome_from.get(&b) {
                    biomes[js * 64 + cell] = j;
                }
            }
        }
    }
}

/// 光（空の光は上から下へ・それぞれチャンクの中で広げる。ブロックの光は光るブロックから広げる）。
/// 戻り値は区切り（下に 1 つ・上に 1 つ足した数）ごとの 2048 バイト（全部 0 なら None）。
pub fn light(g: &Grid, data: &JavaData) -> (Vec<Option<Vec<u8>>>, Vec<Option<Vec<u8>>>) {
    let h = g.height as usize;
    let n = h * 256;
    let op = |s: u32| data.filter[s as usize];
    let mut sky = vec![0u8; if has_sky(g.dim) { n } else { 0 }];
    let mut q: VecDeque<u32> = VecDeque::new();
    if has_sky(g.dim) {
        for col in 0..256usize {
            let mut cur = 15u8;
            for y in (0..h).rev() {
                let i = (y << 8) | col;
                let o = op(g.states[i]);
                cur = cur.saturating_sub(o);
                sky[i] = cur;
                if cur == 0 {
                    break;
                }
            }
        }
        // 横・下へ広げる（チャンクの中だけ）
        for i in 0..n {
            if sky[i] > 1 {
                q.push_back(i as u32);
            }
        }
        spread(&mut sky, &mut q, &g.states, data, h);
    }
    let mut blk = vec![0u8; n];
    for i in 0..n {
        let e = data.emit[g.states[i] as usize];
        if e > 0 {
            blk[i] = e;
            q.push_back(i as u32);
        }
    }
    spread(&mut blk, &mut q, &g.states, data, h);
    let secs = h / 16;
    let pack = |v: &[u8], top_full: bool| {
        let mut out: Vec<Option<Vec<u8>>> = vec![None; secs + 2];
        for s in 0..secs {
            let part = &v[s * 4096..(s + 1) * 4096];
            if part.iter().all(|&x| x == 0) {
                continue;
            }
            let mut b = vec![0u8; 2048];
            for (i, &x) in part.iter().enumerate() {
                b[i >> 1] |= (x & 15) << ((i & 1) * 4);
            }
            out[s + 1] = Some(b);
        }
        if top_full {
            out[secs + 1] = Some(vec![0xff; 2048]);
        }
        out
    };
    let sky_out = if has_sky(g.dim) { pack(&sky, true) } else { vec![None; secs + 2] };
    (sky_out, pack(&blk, false))
}

fn spread(l: &mut [u8], q: &mut VecDeque<u32>, states: &[u32], data: &JavaData, h: usize) {
    while let Some(i) = q.pop_front() {
        let i = i as usize;
        let v = l[i];
        if v <= 1 {
            continue;
        }
        let (x, z, y) = (i & 15, (i >> 4) & 15, i >> 8);
        let mut go = |j: usize| {
            let o = data.filter[states[j] as usize].max(1);
            let nv = v.saturating_sub(o);
            if nv > l[j] {
                l[j] = nv;
                q.push_back(j as u32);
            }
        };
        if x > 0 {
            go(i - 1);
        }
        if x < 15 {
            go(i + 1);
        }
        if z > 0 {
            go(i - 16);
        }
        if z < 15 {
            go(i + 16);
        }
        if y > 0 {
            go(i - 256);
        }
        if y + 1 < h {
            go(i + 256);
        }
    }
}

/// ByteBufCodecs.BIT_SET（26.3 の jar: BitSet.toByteArray() を長さ（varint）つきのバイト列で。後ろの 0 のバイトは付けない）
fn bitset(w: &mut W, bits: &[bool]) {
    let mut bytes = vec![0u8; bits.len().div_ceil(8)];
    for (i, &b) in bits.iter().enumerate() {
        if b {
            bytes[i / 8] |= 1 << (i % 8);
        }
    }
    while bytes.last() == Some(&0) {
        bytes.pop();
    }
    w.byte_array(&bytes);
}

/// 光のデータ（LevelChunkWithLight・LightUpdate で共通）
pub fn write_light(w: &mut W, sky: &[Option<Vec<u8>>], blk: &[Option<Vec<u8>>], sky_dim: bool) {
    let sky_mask: Vec<bool> = sky.iter().map(|s| s.is_some()).collect();
    let blk_mask: Vec<bool> = blk.iter().map(|s| s.is_some()).collect();
    let sky_empty: Vec<bool> = sky.iter().map(|s| sky_dim && s.is_none()).collect();
    let blk_empty: Vec<bool> = blk.iter().map(|s| s.is_none()).collect();
    bitset(w, &sky_mask);
    bitset(w, &blk_mask);
    bitset(w, &sky_empty);
    bitset(w, &blk_empty);
    for list in [sky, blk] {
        w.varint(list.iter().filter(|s| s.is_some()).count() as i32);
        for s in list.iter().flatten() {
            w.byte_array(s);
        }
    }
}

/// LevelChunkWithLight を作る（番号つき・圧縮前）。
pub fn build(shared: &Shared, data: &JavaData, dim: i32, cx: i32, cz: i32) -> Vec<u8> {
    let mut g = grid(shared, data, dim, cx, cz);
    // ブロックエンティティ（場所 xz・y・種類・NBT）と、BE で決まる状態の直し（be_look.rs）
    let bes = super::be_look::chunk(shared, data, dim, cx, cz, &mut g);
    let global_bits = bits_for(data.to_bedrock.len() as u32);
    let biome_bits = bits_for(data.biome_count);
    let mut sec = W::new();
    let secs = (g.height / 16) as usize;
    let mut vals = vec![0u32; 4096];
    for s in 0..secs {
        let part = &g.states[s * 4096..(s + 1) * 4096];
        let mut count = 0i16;
        let mut fluids = 0i16;
        for (i, &st) in part.iter().enumerate() {
            vals[i] = st;
            if !is_air(data, st) {
                count += 1;
            }
            if data.fluid[st as usize] {
                fluids += 1;
            }
        }
        sec.i16(count).i16(fluids);
        write_container(&mut sec, &vals, global_bits, 4, 8);
        write_container(&mut sec, &g.biomes[s * 64..(s + 1) * 64], biome_bits, 1, 3);
    }
    let (sky, blk) = light(&g, data);
    super::addon_light::note_chunk(dim, cx, cz, &g.states);
    let mut w = W::packet(data.pid("play", "clientbound", "CLIENTBOUND_LEVEL_CHUNK_WITH_LIGHT"));
    w.i32(cx).i32(cz);
    w.varint(0); // 高さの表（クライアントが作る）
    w.byte_array(&sec.0);
    w.varint(bes.len() as i32);
    for (xz, y, (ty, n)) in bes {
        w.u8(xz).i16(y).varint(ty);
        n.write(&mut w.0);
    }
    write_light(&mut w, &sky, &blk, has_sky(dim));
    w.finish()
}

pub fn is_air(data: &JavaData, s: u32) -> bool {
    let b = &data.blocks[data.state_block[s as usize] as usize];
    matches!(b.name.as_str(), "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air")
}
