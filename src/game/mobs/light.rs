//! 自然湧きのための明るさとバイオーム（次元ごとに 1 つ。Mobs.light）。
//!
//! 明るさ（バニラと同じ考え）:
//! - ブロックの光: 光るブロック（たいまつ 14・溶岩 15・グロウストーン 15 など。ブロックの表の light）から、
//!   1 マス進むごとに max(1, 入るブロックの diffuse) だけ減らして広げる（不透明なブロックは通らない）。壁で遮られる。
//! - 空の光: 列ごとに「光を止める（diffuse > 0 の）いちばん上のブロック」より上は 15。そこから横・下へ同じ規則で広がる
//!   （真下へは入るブロックの diffuse だけ減る。葉の下は 14）。ネザー・エンドには空の光が無い。
//!   時刻と雨は湧く側で引く（spawn::sky_level。夜は 11 暗くなる）。
//! 軽さ:
//! - 計算するのは湧かせようとした場所のサブチャンク（16×16×16）だけ。まわり 14 マスを 1 回で読み（read_box）、
//!   光を広げて、そのサブチャンクの 4096 個を覚える。同じサブチャンクの次の試みは覚えから引く。ワールド全体は見ない。
//! - 列の「いちばん上」はチャンクごとに 256 列まとめて覚える（サブチャンクの palette を上から見るだけ）。
//! - ワールドの変化（source.rs の edits_since）を毎 tick 見て、変わった所の上下・まわりのサブチャンク
//!   （空の光はそれより下も全部）と、そのチャンクの列の覚えを捨てる。
//! バイオーム: チャンクの Data3D（3D のバイオームの並び）をチャンクごとに覚えて引く（ブロックの変化では変わらない）。

use crate::game::session::Shared;
use crate::world::source::KwfWorld;

type Map<K, V> = crate::game::redstone::kind::Map<K, V>;
type P = [i32; 3];

/// 光が届く広さ（15 の光は 14 マス先で 1）
const R: i32 = 14;
/// 覚えるサブチャンクの上限（1 つ 4KB）
const MAX_SUBS: usize = 2048;
/// 覚えるチャンクの上限（列の高さ・バイオーム）
const MAX_CHUNKS: usize = 4096;

#[derive(Default)]
pub struct Light {
    /// サブチャンク (cx, sy, cz) → 4096 個（上 4 bit 空の光・下 4 bit ブロックの光。並びは (x << 8) | (z << 4) | y）
    subs: Map<(i32, i32, i32), Box<[u8; 4096]>>,
    /// チャンク → 列ごとの、空の光を止めるいちばん上のブロックの y（無ければ i16::MIN）
    tops: Map<(i32, i32), Box<[i16; 256]>>,
    /// チャンク → Data3D（無ければ None）
    biomes: Map<(i32, i32), Option<std::sync::Arc<Vec<u8>>>>,
    /// ブロック → (光る強さ, diffuse)
    props: Map<u32, (u8, u8)>,
    /// ワールドの変化をどこまで見たか
    seen: Option<u64>,
    buf: Vec<(P, u32, u32)>,
    /// 計測: 計算したサブチャンクの数・覚えから引いた数・計算にかかった µs
    pub computed: u64,
    pub hits: u64,
    pub us: u64,
}

impl Light {
    /// 1 tick の始め: 変わった所の覚えを捨てる。
    /// 光の性質（光る強さ・diffuse）が前後で同じブロックへの変化（草→土・作物が育つなど）は、明るさを変えないので捨てない
    pub fn sync(&mut self, sh: &Shared, w: Option<&KwfWorld>) {
        let Some(w) = w else { return };
        let Some(seq) = self.seen else {
            self.subs.clear();
            self.tops.clear();
            self.seen = Some(w.edit_seq());
            return;
        };
        if self.subs.is_empty() && self.tops.is_empty() {
            // 覚えが無ければ番号だけ進める
            self.seen = Some(w.edit_seq());
            return;
        }
        let mut buf = std::mem::take(&mut self.buf);
        buf.clear();
        let r = w.edits_since_with(seq, &mut buf);
        buf.retain(|&(_, old, new)| self.prop(sh, old) != self.prop(sh, new));
        self.buf = buf;
        match r {
            Some(n) => {
                self.seen = Some(n);
                if self.buf.len() > 8192 {
                    self.subs.clear();
                    self.tops.clear();
                    return;
                }
                let mut done: crate::game::redstone::kind::Set<(i32, i32, i32)> = Default::default();
                let lo_sy = crate::world::terrain_gen::y_range(w.dim).0 >> 4;
                for (p, _, _) in std::mem::take(&mut self.buf) {
                    let (cx, sy, cz) = (p[0] >> 4, p[1] >> 4, p[2] >> 4);
                    if !done.insert((cx, sy, cz)) {
                        continue;
                    }
                    self.tops.remove(&(cx, cz));
                    // 光は 14 マスまで届く → まわり 1 つのサブチャンク。空の光は下へどこまでも変わる
                    for dx in -1..=1 {
                        for dz in -1..=1 {
                            for y in lo_sy..=sy + 1 {
                                self.subs.remove(&(cx + dx, y, cz + dz));
                            }
                        }
                    }
                }
            }
            None => {
                self.subs.clear();
                self.tops.clear();
                self.seen = Some(w.edit_seq());
            }
        }
    }

    fn prop(&mut self, sh: &Shared, r: u32) -> (u8, u8) {
        if let Some(&v) = self.props.get(&r) {
            return v;
        }
        let i = crate::game::ticking::kind::kinds(sh).get(r);
        let v = if r == sh.air { (0, 0) } else { (i.light.min(15), i.diffuse.min(15)) };
        self.props.insert(r, v);
        v
    }

    /// その場所の (空の光, ブロックの光)。空の光は時刻を引く前の値。ネザー・エンドは空の光 0。
    pub fn at(&mut self, sh: &Shared, w: &KwfWorld, p: P) -> (i32, i32) {
        let (lo, hi) = crate::world::terrain_gen::y_range(w.dim);
        if p[1] >= hi {
            return (if crate::game::dim::has_sky(w.dim) { 15 } else { 0 }, 0);
        }
        if p[1] < lo {
            return (0, 0);
        }
        let key = (p[0] >> 4, p[1] >> 4, p[2] >> 4);
        let i = (((p[0] & 15) << 8) | ((p[2] & 15) << 4) | (p[1] & 15)) as usize;
        if let Some(s) = self.subs.get(&key) {
            self.hits += 1;
            let v = s[i];
            return ((v >> 4) as i32, (v & 15) as i32);
        }
        let t0 = std::time::Instant::now();
        let s = self.compute(sh, w, key);
        let v = s[i];
        if self.subs.len() >= MAX_SUBS {
            self.subs.clear();
        }
        self.subs.insert(key, s);
        self.computed += 1;
        self.us += t0.elapsed().as_micros() as u64;
        ((v >> 4) as i32, (v & 15) as i32)
    }

    /// 列の空の光を止めるいちばん上（チャンクごとに覚える）
    fn top(&mut self, sh: &Shared, w: &KwfWorld, x: i32, z: i32) -> i32 {
        let k = (x >> 4, z >> 4);
        if !self.tops.contains_key(&k) {
            if self.tops.len() >= MAX_CHUNKS {
                self.tops.clear();
            }
            let props = &mut self.props;
            let air = sh.air;
            let kinds = crate::game::ticking::kind::kinds(sh);
            let mut stops = |r: u32| -> bool {
                if r == air {
                    return false;
                }
                let d = *props.entry(r).or_insert_with(|| {
                    let i = kinds.get(r);
                    (i.light.min(15), i.diffuse.min(15))
                });
                d.1 > 0
            };
            let t = w.column_tops(k.0, k.1, &mut stops, &sh.blocks, sh.fallback_block).unwrap_or_else(|| Box::new([i16::MIN; 256]));
            self.tops.insert(k, t);
        }
        let t = self.tops[&k][(((x & 15) << 4) | (z & 15)) as usize];
        if t == i16::MIN { i32::MIN } else { t as i32 }
    }

    /// サブチャンク 1 つの明るさを計算する
    fn compute(&mut self, sh: &Shared, w: &KwfWorld, (cx, sy, cz): (i32, i32, i32)) -> Box<[u8; 4096]> {
        let (wlo, whi) = crate::world::terrain_gen::y_range(w.dim);
        let lo = [cx * 16 - R, (sy * 16 - R).max(wlo), cz * 16 - R];
        let hi = [cx * 16 + 15 + R, (sy * 16 + 15 + R).min(whi - 1), cz * 16 + 15 + R];
        let (nx, ny, nz) = ((hi[0] - lo[0] + 1) as usize, (hi[1] - lo[1] + 1) as usize, (hi[2] - lo[2] + 1) as usize);
        let v = w.read_box(lo, hi, &sh.blocks, sh.air, sh.fallback_block);
        let n = v.len();
        // 光る強さと diffuse（同じブロックが続くので前と同じなら引かない）
        let mut op = vec![0u8; n];
        let mut bl = vec![0u8; n];
        let mut buckets: [Vec<u32>; 16] = Default::default();
        let mut last = (sh.air, (0u8, 0u8));
        for (k, &r) in v.iter().enumerate() {
            let pr = if r == last.0 {
                last.1
            } else {
                let pr = self.prop(sh, r);
                last = (r, pr);
                pr
            };
            op[k] = pr.1;
            if pr.0 > 0 {
                bl[k] = pr.0;
                buckets[pr.0 as usize].push(k as u32);
            }
        }
        drop(v);
        let idx = |x: usize, y: usize, z: usize| (x * nz + z) * ny + y;
        spread(&mut bl, &op, &mut buckets, nx, ny, nz);
        // 空の光（地上だけ）
        let mut sl = vec![0u8; n];
        if crate::game::dim::has_sky(w.dim) {
            let mut tops = vec![i32::MIN; nx * nz];
            for x in 0..nx {
                for z in 0..nz {
                    tops[x * nz + z] = self.top(sh, w, lo[0] + x as i32, lo[2] + z as i32);
                }
            }
            for b in buckets.iter_mut() {
                b.clear();
            }
            for x in 0..nx {
                for z in 0..nz {
                    let top = tops[x * nz + z];
                    // 列の上（空が見える所）は 15
                    let first = (top + 1 - lo[1]).max(0) as usize;
                    for y in first..ny {
                        sl[idx(x, y, z)] = 15;
                    }
                    // 真下へ: いちばん上の止めるブロックが半透明（葉・水など）なら 15 - diffuse
                    if top >= lo[1] && top <= hi[1] {
                        let k = idx(x, (top - lo[1]) as usize, z);
                        if op[k] < 15 {
                            let l = 15 - op[k];
                            if l > sl[k] {
                                sl[k] = l;
                                buckets[l as usize].push(k as u32);
                            }
                        }
                    }
                    // 横から: となりの列の空が見える高さで、この列が覆われている所
                    for (dx, dz) in [(-1i32, 0i32), (1, 0), (0, -1), (0, 1)] {
                        let (ax, az) = (x as i32 + dx, z as i32 + dz);
                        if ax < 0 || az < 0 || ax >= nx as i32 || az >= nz as i32 {
                            continue;
                        }
                        let ntop = tops[ax as usize * nz + az as usize];
                        let y0 = (ntop + 1).max(lo[1]);
                        let y1 = top.min(hi[1]);
                        for y in y0..=y1 {
                            let k = idx(x, (y - lo[1]) as usize, z);
                            if op[k] >= 15 {
                                continue;
                            }
                            let l = 15 - op[k].max(1);
                            if l > sl[k] {
                                sl[k] = l;
                                buckets[l as usize].push(k as u32);
                            }
                        }
                    }
                }
            }
            spread(&mut sl, &op, &mut buckets, nx, ny, nz);
        }
        // 真ん中のサブチャンクだけ取り出す
        let mut out = Box::new([0u8; 4096]);
        for x in 0..16 {
            for z in 0..16 {
                for y in 0..16 {
                    let wy = sy * 16 + y as i32;
                    if wy < lo[1] || wy > hi[1] {
                        continue;
                    }
                    let k = idx(x + R as usize, (wy - lo[1]) as usize, z + R as usize);
                    out[(x << 8) | (z << 4) | y] = (sl[k] << 4) | bl[k];
                }
            }
        }
        out
    }

    /// その場所のバイオームの番号（チャンクの Data3D。無ければ None）
    pub fn biome(&mut self, sh: &Shared, w: &KwfWorld, p: P) -> Option<u32> {
        let k = (p[0] >> 4, p[2] >> 4);
        if !self.biomes.contains_key(&k) {
            if self.biomes.len() >= MAX_CHUNKS {
                self.biomes.clear();
            }
            let raw = w.raw_record(k.0, k.1, crate::world::bedrock::TAG_DATA3D, &sh.blocks, sh.fallback_block).map(std::sync::Arc::new);
            self.biomes.insert(k, raw);
        }
        let d = self.biomes[&k].clone()?;
        // Data3D のサブチャンクの並びは y の下端（地上 -64・ネザー/エンド 0）から
        let lo = crate::world::terrain_gen::y_range(w.dim).0;
        super::spawn::biome_in_data3d(&d, [p[0], p[1] - lo - 64, p[2]])
    }

    /// 覚えている数（計測用）
    pub fn cached(&self) -> usize {
        self.subs.len()
    }
}

/// 光を広げる（buckets[l] に強さ l の場所。強いほうから順に、となりへ max(1, diffuse) だけ減らして渡す）
fn spread(lv: &mut [u8], op: &[u8], buckets: &mut [Vec<u32>; 16], nx: usize, ny: usize, nz: usize) {
    let (sx, sz) = (nz * ny, ny);
    for l in (2..16usize).rev() {
        let list = std::mem::take(&mut buckets[l]);
        for &k in &list {
            let k = k as usize;
            if lv[k] as usize != l {
                continue;
            }
            let y = k % ny;
            let z = (k / ny) % nz;
            let x = k / sx;
            let go = |q: usize, lv: &mut [u8], buckets: &mut [Vec<u32>; 16]| {
                let o = op[q];
                if o >= 15 {
                    return;
                }
                let nl = l as i32 - o.max(1) as i32;
                if nl > lv[q] as i32 {
                    lv[q] = nl as u8;
                    if nl >= 2 {
                        buckets[nl as usize].push(q as u32);
                    }
                }
            };
            if x > 0 {
                go(k - sx, lv, buckets);
            }
            if x + 1 < nx {
                go(k + sx, lv, buckets);
            }
            if z > 0 {
                go(k - sz, lv, buckets);
            }
            if z + 1 < nz {
                go(k + sz, lv, buckets);
            }
            if y > 0 {
                go(k - 1, lv, buckets);
            }
            if y + 1 < ny {
                go(k + 1, lv, buckets);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spread_walls_and_distance() {
        // 1 列（x 方向 20 マス）: 0 に 14 の光、5 に壁
        let (nx, ny, nz) = (20, 1, 1);
        let mut lv = vec![0u8; 20];
        let mut op = vec![0u8; 20];
        op[5] = 15;
        lv[0] = 14;
        let mut b: [Vec<u32>; 16] = Default::default();
        b[14].push(0);
        spread(&mut lv, &op, &mut b, nx, ny, nz);
        assert_eq!(&lv[..6], &[14, 13, 12, 11, 10, 0]);
        assert!(lv[6..].iter().all(|&x| x == 0));
        // 壁が無ければ 14 マス先で 0
        let mut lv = vec![0u8; 20];
        let op = vec![0u8; 20];
        lv[0] = 14;
        b[14].push(0);
        spread(&mut lv, &op, &mut b, nx, ny, nz);
        assert_eq!(lv[13], 1);
        assert_eq!(lv[14], 0);
    }

    #[test]
    fn spread_around_corner() {
        // 3×3 の平面（y 1 段）で、真ん中を壁にして角を回る: (0,0) に 10 → (2,2) は 4 マス先で 6
        let (nx, ny, nz) = (3, 1, 3);
        let mut lv = vec![0u8; 9];
        let mut op = vec![0u8; 9];
        op[4] = 15;
        lv[0] = 10;
        let mut b: [Vec<u32>; 16] = Default::default();
        b[10].push(0);
        spread(&mut lv, &op, &mut b, nx, ny, nz);
        assert_eq!(lv[8], 6);
        assert_eq!(lv[4], 0);
    }
}
