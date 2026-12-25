//! ボーダー（minecraft:border_block）の柱。
//!
//! BDS 1.26.70.3 で測った（12/25 #1641・par/bp/KaroBord1・2。教育版の機能がオフのワールド）:
//! - ボーダーのある (x, z) の柱は、高さに関係なく上にも下にもどこまでも続く壁。サバイバル・アドベンチャーの人は歩き・滑空・
//!   ノックバック・勢いのどれでも越えられない（体の箱が触れた所で止まる）。クリエイティブは通れる。テレポートとパールは越える
//! - その柱のブロックは、どの高さでもサバイバルでは壊せない（クリエイティブは壊せる）。レバーなどに触るのはよい
//! - 壁を作るのはクライアント: LevelChunk の終わりに「柱の数（1 バイト）＋ 柱（z << 4 | x）を小さい順」が付いていて、それを当たりに使う。
//!   KDS は 12/25 までいつも 0 と送っていて、歩いても通り抜けられた
//! - 数は 1 バイトなので、BDS は 256 本（チャンク全部）だと 0 と送る（壁にならない）。KDS は 255 本までを送る

use super::kwf::{self, Payload};
use super::source::KwfWorld;
use crate::data::Blocks;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{OnceLock, RwLock};
use std::time::{Duration, Instant};

/// チャンク 1 つの柱: z（0〜15）ごとに、x（0〜15）のビット
pub type Cols = [u16; 16];

static ANY: AtomicBool = AtomicBool::new(false);

/// この起動のあと、どこかのチャンクでボーダーを見たか（1 度も無ければ、呼ぶ側は何もしなくてよい）
pub fn any() -> bool {
    ANY.load(Ordering::Relaxed)
}

/// ボーダーを置いた・見つけた（any を立てる）
pub fn seen() {
    ANY.store(true, Ordering::Relaxed);
}

/// ボーダーブロックの状態のハッシュ
fn rids(blocks: &Blocks) -> &'static HashSet<u32> {
    static V: OnceLock<HashSet<u32>> = OnceLock::new();
    V.get_or_init(|| blocks.states.iter().filter(|s| s.name == "minecraft:border_block").map(|s| s.network_hash).collect())
}

pub fn is_border(blocks: &Blocks, rid: u32) -> bool {
    rids(blocks).contains(&rid)
}

/// チャンクの中のボーダーの柱。BDS の記録（0x38）と、本物のワールドの 131 チャンクで同じになった
pub fn columns(c: &kwf::Chunk, rid_of: &[u32], blocks: &Blocks) -> Option<Cols> {
    let set = rids(blocks);
    let mut out: Cols = [0; 16];
    for e in &c.entries {
        let Payload::Sub { layers, .. } = &e.payload else { continue };
        let Some((h, words, pal)) = layers.first() else { continue };
        // 見本帳に無ければ、マスは見ない（ほとんどのサブチャンクはここまで）
        let hit: Vec<bool> = pal.iter().map(|&p| rid_of.get(p as usize).is_some_and(|r| set.contains(r))).collect();
        if !hit.contains(&true) {
            continue;
        }
        for i in 0..4096 {
            if hit.get(super::source::palette_index(h >> 1, words, i)).copied().unwrap_or(false) {
                out[(i >> 4) & 15] |= 1 << (i >> 8);
            }
        }
    }
    let some = out.iter().any(|r| *r != 0);
    if some {
        seen();
    }
    some.then_some(out)
}

/// LevelChunk の終わりに付ける形: 柱の数（1 バイト）＋ 柱（z << 4 | x）を小さい順に。255 本まで
pub fn tail(cols: Option<&Cols>) -> Vec<u8> {
    let mut v = vec![0u8];
    if let Some(c) = cols {
        for (z, row) in c.iter().enumerate() {
            v.extend((0..16u8).filter(|x| row >> x & 1 != 0).map(|x| (z as u8) << 4 | x));
        }
        v.truncate(256);
        v[0] = (v.len() - 1) as u8;
    }
    v
}

/// チャンクごとの控え。無いチャンクも覚える。5 秒で読み直す（ボーダーを置いた・消したときはすぐ捨てる）
#[derive(Default)]
pub struct Cache(RwLock<HashMap<(i32, i32, i32), (Instant, Option<Cols>)>>);

const KEEP: Duration = Duration::from_secs(5);
const MAX: usize = 20_000;

impl Cache {
    pub(super) fn get(&self, k: (i32, i32, i32)) -> Option<Option<Cols>> {
        let g = self.0.read().unwrap_or_else(|e| e.into_inner());
        g.get(&k).filter(|v| v.0.elapsed() < KEEP).map(|v| v.1)
    }
    pub(super) fn put(&self, k: (i32, i32, i32), v: Option<Cols>) {
        let mut g = self.0.write().unwrap_or_else(|e| e.into_inner());
        if g.len() >= MAX {
            g.clear();
        }
        g.insert(k, (Instant::now(), v));
    }
    pub(super) fn drop_chunk(&self, k: (i32, i32, i32)) {
        self.0.write().unwrap_or_else(|e| e.into_inner()).remove(&k);
    }
}

/// 柱 (x, z) にボーダーがあるか（高さは問わない）
pub fn at(w: &KwfWorld, blocks: &Blocks, fallback: u32, x: i32, z: i32) -> bool {
    w.border_cols(x >> 4, z >> 4, blocks, fallback).is_some_and(|c| has(&c, x, z))
}

fn has(c: &Cols, x: i32, z: i32) -> bool {
    c[(z & 15) as usize] >> (x & 15) & 1 != 0
}

/// 人の体の幅の半分（0.3）から、壁に触れているだけの分（0.05）を引いた物
const HALF: f32 = 0.25;

/// 真ん中が (x, z) の体が重なる柱
fn under(p: [f32; 2]) -> impl Iterator<Item = (i32, i32)> {
    let f = |v: f32| v.floor() as i32;
    let (x0, x1, z0, z1) = (f(p[0] - HALF), f(p[0] + HALF), f(p[1] - HALF), f(p[1] + HALF));
    (z0..=z1).flat_map(move |z| (x0..=x1).map(move |x| (x, z)))
}

/// from → to（x, z）の動きで、人の体がボーダーの柱へ入る・通り抜けるか。始まりでもう重なっている柱は数えない（中から出られる）。
/// cols はチャンクの柱（border_cols）。100 ブロックを超える動きは見ない（クライアントの歩きではない）
pub fn crossed(from: [f32; 2], to: [f32; 2], mut cols: impl FnMut(i32, i32) -> Option<Cols>) -> bool {
    let len = (to[0] - from[0]).hypot(to[1] - from[1]);
    if !(len > 0.0 && len <= 100.0) || !from.iter().all(|v| v.abs() < 3.0e7) {
        return false;
    }
    let c = |a: f32, b: f32| ((a.min(b) - HALF).floor() as i32 >> 4, (a.max(b) + HALF).floor() as i32 >> 4);
    let ((x0, x1), (z0, z1)) = (c(from[0], to[0]), c(from[1], to[1]));
    let mut near: Vec<((i32, i32), Cols)> = vec![];
    for cz in z0..=z1 {
        for cx in x0..=x1 {
            if let Some(v) = cols(cx, cz) {
                near.push(((cx, cz), v));
            }
        }
    }
    if near.is_empty() {
        return false;
    }
    let is = |q: &(i32, i32)| near.iter().find(|n| n.0 == (q.0 >> 4, q.1 >> 4)).is_some_and(|n| has(&n.1, q.0, q.1));
    let start: Vec<(i32, i32)> = under(from).filter(is).collect();
    // 0.25 刻み（柱 1 ＋ 体 0.5 の間に必ず入る）
    let n = ((len / 0.25).ceil() as i32).max(1);
    (1..=n).any(|i| {
        let t = i as f32 / n as f32;
        under([from[0] + (to[0] - from[0]) * t, from[1] + (to[1] - from[1]) * t]).any(|q| is(&q) && !start.contains(&q))
    })
}

/// 壁で止めたときに置く所: 壁に沿ってすべれる向きがあれば、そちらへだけ動かす。無ければ元の所
pub fn stop(from: [f32; 2], to: [f32; 2], mut cols: impl FnMut(i32, i32) -> Option<Cols>) -> [f32; 2] {
    [[to[0], from[1]], [from[0], to[1]]].into_iter().find(|q| *q != from && !crossed(from, *q, &mut cols)).unwrap_or(from)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// チャンク (0, 0) の z = 8 に、x = 0〜15 の壁
    fn wall(cx: i32, cz: i32) -> Option<Cols> {
        ((cx, cz) == (0, 0)).then(|| {
            let mut c: Cols = [0; 16];
            c[8] = 0xffff;
            c
        })
    }

    #[test]
    fn tail_as_bds() {
        assert_eq!(tail(None), vec![0]);
        // BDS 1.26.70.3 の (-1, 0): 01 5b（x 11・z 5）
        let mut c: Cols = [0; 16];
        c[5] = 1 << 11;
        assert_eq!(tail(Some(&c)), vec![1, 0x5b]);
        // (0, 0): 09 06 07 08 09 0a 0c 0d 0e 0f
        let mut c: Cols = [0; 16];
        for x in [6, 7, 8, 9, 10, 12, 13, 14, 15] {
            c[0] |= 1 << x;
        }
        assert_eq!(tail(Some(&c)), vec![9, 6, 7, 8, 9, 10, 12, 13, 14, 15]);
        // 129 本: 数は 1 バイト（0x81）
        let mut c: Cols = [0xffff; 16];
        c[8] = 1;
        c[9..].fill(0);
        assert_eq!((tail(Some(&c)).len(), tail(Some(&c))[0]), (130, 0x81));
        // 全部: BDS は数が 0 になる。KDS は 255 本
        let t = tail(Some(&[0xffff; 16]));
        assert_eq!((t.len(), t[0], t[255]), (256, 255, 254));
    }

    #[test]
    fn walk_glide_and_jump_are_stopped() {
        assert!(crossed([4.5, 7.6], [4.5, 7.9], wall));
        assert!(crossed([4.5, 9.4], [4.5, 9.0], wall), "反対側から");
        // 1 tick に 3 ブロック・壁を丸ごと飛び越える
        assert!(crossed([4.5, 6.0], [4.5, 11.0], wall));
        assert!(crossed([4.5, -20.0], [4.5, 40.0], wall));
        // 触れているだけ（体の端がちょうど 8.0）・壁に沿って動く
        assert!(!crossed([4.5, 7.5], [4.5, 7.7], wall));
        assert!(!crossed([4.5, 7.7], [9.5, 7.72], wall));
        assert!(!crossed([4.5, 3.0], [4.5, 5.0], wall));
        // ボーダーの無いチャンク
        assert!(!crossed([40.5, 6.0], [40.5, 11.0], wall));
    }

    #[test]
    fn can_leave_from_inside() {
        // 柱の中へテレポートされた人は、中の柱からは出られる（隣の柱へは入れない）
        assert!(!crossed([4.5, 8.5], [4.5, 9.9], wall));
        assert!(!crossed([4.5, 8.5], [4.5, 7.0], wall));
        assert!(crossed([4.5, 8.5], [5.9, 8.5], wall));
    }

    #[test]
    fn slides_along_the_wall() {
        assert_eq!(stop([4.5, 7.7], [4.8, 8.0], wall), [4.8, 7.7]);
        assert_eq!(stop([4.5, 7.7], [4.5, 8.2], wall), [4.5, 7.7]);
    }

    #[test]
    fn columns_from_blocks() {
        let blocks = Blocks::load();
        let air = blocks.default_of("minecraft:air").unwrap().network_hash;
        let b = blocks.default_of("minecraft:border_block").unwrap().network_hash;
        let stone = blocks.default_of("minecraft:stone").unwrap().network_hash;
        // 1 ビットの見本帳: 0 空気・1 ボーダー。x=3・z=9・y=5 だけ
        let i = 3 << 8 | 9 << 4 | 5;
        let mut words = vec![0u32; 128];
        words[i / 32] |= 1 << (i % 32);
        let sub = |layers| kwf::Entry { tag: super::super::bedrock::TAG_SUBCHUNK, sub: Some(4), payload: Payload::Sub { version: 9, y: Some(4), layers } };
        let c = kwf::Chunk { entries: vec![sub(vec![(1 << 1, words, vec![0, 1])])] };
        let got = columns(&c, &[air, b], &blocks).unwrap();
        assert_eq!(tail(Some(&got)), vec![1, 9 << 4 | 3]);
        // 見本帳に残っているだけ・ボーダー以外
        let c = kwf::Chunk { entries: vec![sub(vec![(1 << 1, vec![0; 128], vec![0, 1])])] };
        assert!(columns(&c, &[air, b], &blocks).is_none());
        assert!(columns(&c, &[air, stone], &blocks).is_none());
    }
}
