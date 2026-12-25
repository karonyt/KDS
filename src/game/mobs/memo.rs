//! 読んだブロックの覚え（physics::Terrain）。8×8×8 マスずつの板にまとめ、場所から直に引く。
//!
//! 前は 1 マスごとの HashMap で、モブの多い場面では引くだけで 1 tick の 1〜2 割を使っていた（12/25 perf: ネザー約 150 体で
//! Terrain::block が 23%）。体のまわりは同じ板に入るので、近くのマスはほとんど板の中の 1 回の読みで済む。
//! 覚えている値・忘れるとき（変わったマス・全部）は HashMap のときと同じ。

use crate::game::redstone::kind::Map;

type P = [i32; 3];

/// 板の数の上限（1 枚 2 KB。16 MB）。越えたら全部忘れる
const MAX: usize = 8192;
/// 近道の数
const FRONT: usize = 256;
/// 「覚えていない」の印。本物の値がこれと同じなら、毎回読み直すだけ（値は変わらない）
const NONE: u32 = 0x9e37_79b1;
/// 近道に何も入っていない印（板の座標は i32 を 8 で割った値なので、この値にはならない）
const EMPTY: (P, u32) = ([i32::MAX; 3], 0);

pub struct Memo {
    pages: Vec<Box<[u32; 512]>>,
    /// 使っている板の数（pages の残りは使い回す）
    used: usize,
    at: Map<P, u32>,
    front: Box<[(P, u32); FRONT]>,
}

impl Default for Memo {
    fn default() -> Self {
        Self { pages: vec![], used: 0, at: Default::default(), front: Box::new([EMPTY; FRONT]) }
    }
}

#[inline(always)]
fn split(p: P) -> (P, usize) {
    ([p[0] >> 3, p[1] >> 3, p[2] >> 3], ((p[0] & 7) | (p[2] & 7) << 3 | (p[1] & 7) << 6) as usize)
}

#[inline(always)]
fn slot(k: P) -> usize {
    ((k[0] & 7) | (k[2] & 7) << 3 | (k[1] & 3) << 6) as usize
}

impl Memo {
    #[inline(always)]
    pub fn get(&mut self, p: P) -> Option<u32> {
        let (k, i) = split(p);
        let f = self.front[slot(k)];
        let n = if f.0 == k { f.1 } else { self.find(k)? };
        let v = self.pages[n as usize][i];
        (v != NONE).then_some(v)
    }

    #[cold]
    #[inline(never)]
    fn find(&mut self, k: P) -> Option<u32> {
        let n = *self.at.get(&k)?;
        self.front[slot(k)] = (k, n);
        Some(n)
    }

    pub fn insert(&mut self, p: P, v: u32) {
        let (k, i) = split(p);
        let n = match self.find(k) {
            Some(n) => n,
            None => {
                let n = self.used;
                match self.pages.get_mut(n) {
                    Some(g) => g.fill(NONE),
                    None => self.pages.push(Box::new([NONE; 512])),
                }
                self.used += 1;
                self.at.insert(k, n as u32);
                self.front[slot(k)] = (k, n as u32);
                n as u32
            }
        };
        self.pages[n as usize][i] = v;
    }

    pub fn remove(&mut self, p: &P) {
        let (k, i) = split(*p);
        if let Some(n) = self.find(k) {
            self.pages[n as usize][i] = NONE;
        }
    }

    pub fn clear(&mut self) {
        self.used = 0;
        self.at.clear();
        self.front.fill(EMPTY);
    }

    /// 膨らみすぎた（遠くへ行ったモブの跡など）
    pub fn full(&self) -> bool {
        self.used > MAX
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// HashMap と同じ答えになる（負の座標・板の境・同じ近道に当たる遠い板・忘れたあとの使い回し）
    #[test]
    fn same_as_map() {
        let mut m = Memo::default();
        let mut h: std::collections::HashMap<P, u32> = Default::default();
        let mut r = 7u64;
        let mut next = |n: i32| {
            r = r.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (r >> 33) as i32 % n
        };
        for step in 0..400_000 {
            // 近くの塊と、近道が重なる 64 マス先・遠く
            let far = [0, 64, -64, 30_000_000, -30_000_000][next(5) as usize];
            let p = [next(40) - 20 + far, next(40) - 80, next(40) - 20 - far];
            match next(100) {
                0..=39 => {
                    let v = next(1000) as u32;
                    m.insert(p, v);
                    h.insert(p, v);
                }
                40..=49 => {
                    m.remove(&p);
                    h.remove(&p);
                }
                _ => {}
            }
            assert_eq!(m.get(p), h.get(&p).copied(), "{p:?} {step}");
            if step % 90_001 == 90_000 {
                m.clear();
                h.clear();
            }
        }
        // 印と同じ値は「覚えていない」（読み直すだけ）
        m.insert([1, 2, 3], NONE);
        assert_eq!(m.get([1, 2, 3]), None);
    }
}
