//! 乱数（1.18 からの地形と同じ作り方）: Xoroshiro128++、種からの位置ごとの乱数、名前の MD5 から分ける乱数。
//! 地物（木・草）の置き方には Java の線形合同（LegacyRandom）も使う。
//! ネザーとエンドは legacy_random_source（線形合同の位置の乱数: LegacyPositionalRandomFactory）。

/// 乱数の共通の形（ノイズを作るときに Xoroshiro と線形合同のどちらでも使えるように）
pub trait Rng {
    fn next_long(&mut self) -> i64;
    fn next_int_bound(&mut self, bound: i32) -> i32;
    fn next_double(&mut self) -> f64;
    fn next_float(&mut self) -> f32;
    fn next_bool(&mut self) -> bool;
    /// consumeCount
    fn consume(&mut self, n: usize);
    fn fork_positional(&mut self) -> Positional;
}

use md5::{Digest, Md5};

const SILVER_RATIO_64: u64 = 0x6a09_e667_f3bc_c909;
const GOLDEN_RATIO_64: u64 = 0x9e37_79b9_7f4a_7c15;

pub fn mix_stafford13(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// Xoroshiro128++（地形の乱数）。
#[derive(Clone, Debug)]
pub struct Xoro {
    lo: u64,
    hi: u64,
}

impl Xoro {
    /// 64 ビットの種から（128 ビットへ広げる）。
    pub fn from_seed(seed: i64) -> Self {
        let lo = (seed as u64) ^ SILVER_RATIO_64;
        let hi = lo.wrapping_add(GOLDEN_RATIO_64);
        Self::new(mix_stafford13(lo), mix_stafford13(hi))
    }

    pub fn new(lo: u64, hi: u64) -> Self {
        if lo == 0 && hi == 0 {
            // 0,0 のときの決まった値（-7046029254386353131 = GOLDEN_RATIO_64, 7640891576956012809）
            return Self { lo: GOLDEN_RATIO_64, hi: 7_640_891_576_956_012_809u64 };
        }
        Self { lo, hi }
    }

    #[inline]
    pub fn next_long(&mut self) -> i64 {
        let l = self.lo;
        let mut m = self.hi;
        let n = l.wrapping_add(m).rotate_left(17).wrapping_add(l);
        m ^= l;
        self.lo = l.rotate_left(49) ^ m ^ (m << 21);
        self.hi = m.rotate_left(28);
        n as i64
    }

    #[inline]
    pub fn next_int(&mut self) -> i32 {
        self.next_long() as i32
    }

    /// 0 以上 bound 未満（Java の XoroshiroRandomSource.nextInt(bound)）。
    pub fn next_int_bound(&mut self, bound: i32) -> i32 {
        let bound64 = bound as u32 as u64;
        let mut l = self.next_int() as u32 as u64;
        let mut m = l.wrapping_mul(bound64);
        let mut low = m & 0xffff_ffff;
        if low < bound64 {
            let t = ((!bound).wrapping_add(1) as u32) % (bound as u32);
            while low < t as u64 {
                l = self.next_int() as u32 as u64;
                m = l.wrapping_mul(bound64);
                low = m & 0xffff_ffff;
            }
        }
        (m >> 32) as i32
    }

    pub fn next_double(&mut self) -> f64 {
        ((self.next_long() as u64) >> 11) as f64 * f64::from_bits(0x3ca0_0000_0000_0000) // 2^-53
    }

    pub fn next_float(&mut self) -> f32 {
        ((self.next_long() as u64) >> 40) as f32 * 5.960_464_5e-8 // 2^-24
    }

    pub fn next_bool(&mut self) -> bool {
        self.next_long() & 1 != 0
    }

    pub fn consume(&mut self, n: usize) {
        for _ in 0..n {
            self.next_long();
        }
    }

    pub fn fork_positional(&mut self) -> Positional {
        let lo = self.next_long() as u64;
        let hi = self.next_long() as u64;
        Positional::X { lo, hi }
    }
}

impl Rng for Xoro {
    fn next_long(&mut self) -> i64 {
        Xoro::next_long(self)
    }
    fn next_int_bound(&mut self, bound: i32) -> i32 {
        Xoro::next_int_bound(self, bound)
    }
    fn next_double(&mut self) -> f64 {
        Xoro::next_double(self)
    }
    fn next_float(&mut self) -> f32 {
        Xoro::next_float(self)
    }
    fn next_bool(&mut self) -> bool {
        Xoro::next_bool(self)
    }
    fn consume(&mut self, n: usize) {
        Xoro::consume(self, n)
    }
    fn fork_positional(&mut self) -> Positional {
        Xoro::fork_positional(self)
    }
}

/// 位置・名前から乱数を作るもの（XoroshiroPositionalRandomFactory と LegacyPositionalRandomFactory）。
#[derive(Clone, Copy, Debug)]
pub enum Positional {
    X { lo: u64, hi: u64 },
    L(i64),
}

/// Positional から作った乱数
#[derive(Clone, Debug)]
pub enum Rand {
    X(Xoro),
    L(Legacy),
}

impl Rng for Rand {
    fn next_long(&mut self) -> i64 {
        match self {
            Rand::X(r) => r.next_long(),
            Rand::L(r) => r.next_long(),
        }
    }
    fn next_int_bound(&mut self, bound: i32) -> i32 {
        match self {
            Rand::X(r) => r.next_int_bound(bound),
            Rand::L(r) => r.next_int(bound),
        }
    }
    fn next_double(&mut self) -> f64 {
        match self {
            Rand::X(r) => r.next_double(),
            Rand::L(r) => r.next_double(),
        }
    }
    fn next_float(&mut self) -> f32 {
        match self {
            Rand::X(r) => r.next_float(),
            Rand::L(r) => r.next_float(),
        }
    }
    fn next_bool(&mut self) -> bool {
        match self {
            Rand::X(r) => r.next_bool(),
            Rand::L(r) => r.next_bool(),
        }
    }
    fn consume(&mut self, n: usize) {
        match self {
            Rand::X(r) => r.consume(n),
            Rand::L(r) => Rng::consume(r, n),
        }
    }
    fn fork_positional(&mut self) -> Positional {
        match self {
            Rand::X(r) => r.fork_positional(),
            Rand::L(r) => Rng::fork_positional(r),
        }
    }
}

impl Rand {
    pub fn next_double(&mut self) -> f64 {
        Rng::next_double(self)
    }
    pub fn next_float(&mut self) -> f32 {
        Rng::next_float(self)
    }
    pub fn next_int_bound(&mut self, bound: i32) -> i32 {
        Rng::next_int_bound(self, bound)
    }
    pub fn next_long(&mut self) -> i64 {
        Rng::next_long(self)
    }
    pub fn fork_positional(&mut self) -> Positional {
        Rng::fork_positional(self)
    }
}

/// Java の String.hashCode
pub fn java_hash(s: &str) -> i32 {
    s.encode_utf16().fold(0i32, |h, c| h.wrapping_mul(31).wrapping_add(c as i32))
}

/// Mth.getSeed(x, y, z)
pub fn pos_seed(x: i32, y: i32, z: i32) -> i64 {
    let mut l = (x.wrapping_mul(3_129_871) as i64) ^ (z as i64).wrapping_mul(116_129_781) ^ (y as i64);
    l = l.wrapping_mul(l).wrapping_mul(42_317_861).wrapping_add(l.wrapping_mul(11));
    l >> 16
}

impl Positional {
    pub fn at(&self, x: i32, y: i32, z: i32) -> Rand {
        match *self {
            Positional::X { lo, hi } => Rand::X(Xoro::new((pos_seed(x, y, z) as u64) ^ lo, hi)),
            Positional::L(s) => Rand::L(Legacy::new(pos_seed(x, y, z) ^ s)),
        }
    }

    pub fn from_hash(&self, name: &str) -> Rand {
        match *self {
            Positional::X { lo, hi } => {
                let d = Md5::digest(name.as_bytes());
                let a = u64::from_be_bytes(d[0..8].try_into().unwrap());
                let b = u64::from_be_bytes(d[8..16].try_into().unwrap());
                Rand::X(Xoro::new(a ^ lo, b ^ hi))
            }
            Positional::L(s) => Rand::L(Legacy::new(java_hash(name) as i64 ^ s)),
        }
    }

    pub fn from_seed(seed: i64) -> Self {
        Xoro::from_seed(seed).fork_positional()
    }

    /// legacy_random_source: new LegacyRandomSource(seed).forkPositional()
    pub fn from_seed_legacy(seed: i64) -> Self {
        Positional::L(Legacy::new(seed).next_long())
    }
}

/// Java の java.util.Random（線形合同）。地物の置き方に使う（統合版と同じにはならないので、見た目のためだけ）。
#[derive(Clone, Debug)]
pub struct Legacy {
    seed: i64,
}

impl Legacy {
    pub fn new(seed: i64) -> Self {
        Self { seed: (seed ^ 0x5_DEEC_E66D) & ((1 << 48) - 1) }
    }
    fn next(&mut self, bits: u32) -> i32 {
        self.seed = (self.seed.wrapping_mul(0x5_DEEC_E66D).wrapping_add(11)) & ((1 << 48) - 1);
        (self.seed >> (48 - bits)) as i32
    }
    pub fn next_int(&mut self, bound: i32) -> i32 {
        if bound <= 0 {
            return 0;
        }
        if bound & (bound - 1) == 0 {
            return ((bound as i64 * self.next(31) as i64) >> 31) as i32;
        }
        loop {
            let bits = self.next(31);
            let val = bits % bound;
            if bits - val + (bound - 1) >= 0 {
                return val;
            }
        }
    }
    pub fn next_long(&mut self) -> i64 {
        ((self.next(32) as i64) << 32).wrapping_add(self.next(32) as i64)
    }
    pub fn next_float(&mut self) -> f32 {
        self.next(24) as f32 / (1 << 24) as f32
    }
    pub fn next_double(&mut self) -> f64 {
        (((self.next(26) as i64) << 27) + self.next(27) as i64) as f64 * f64::from_bits(0x3ca0_0000_0000_0000)
    }
    pub fn next_bool(&mut self) -> bool {
        self.next(1) != 0
    }
    /// nextInt()（範囲なし）
    pub fn next_i32(&mut self) -> i32 {
        self.next(32)
    }
    /// a 以上 b 以下
    pub fn between(&mut self, a: i32, b: i32) -> i32 {
        if b <= a {
            return a;
        }
        self.next_int(b - a + 1) + a
    }
}

impl Rng for Legacy {
    fn next_long(&mut self) -> i64 {
        Legacy::next_long(self)
    }
    fn next_int_bound(&mut self, bound: i32) -> i32 {
        Legacy::next_int(self, bound)
    }
    fn next_double(&mut self) -> f64 {
        Legacy::next_double(self)
    }
    fn next_float(&mut self) -> f32 {
        Legacy::next_float(self)
    }
    fn next_bool(&mut self) -> bool {
        Legacy::next_bool(self)
    }
    fn consume(&mut self, n: usize) {
        for _ in 0..n {
            self.next(32);
        }
    }
    fn fork_positional(&mut self) -> Positional {
        Positional::L(Legacy::next_long(self))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pos_seed_matches_java_examples() {
        // 0,0,0 は 0
        assert_eq!(pos_seed(0, 0, 0), 0);
    }
}

/// Java の WorldgenRandom（Xoroshiro の上に java.util.Random と同じ式）。地物・構造物の置き方に使う乱数。
/// next(bits) は Xoroshiro の nextLong の上の bits ビット。nextInt(bound)・nextFloat などは LegacyRandomSource（BitRandomSource）の式。
/// setSeed してもガウスの持ち越し（nextNextGaussian）は消えない（WorldgenRandom.setSeed は下の乱数だけ変える）。
#[derive(Clone, Debug)]
pub struct Wg {
    x: Xoro,
    gauss: Option<f64>,
}

impl Wg {
    pub fn from_seed(seed: i64) -> Self {
        Self { x: Xoro::from_seed(seed), gauss: None }
    }

    pub fn set_seed(&mut self, seed: i64) {
        self.x = Xoro::from_seed(seed);
    }

    #[inline]
    fn next(&mut self, bits: u32) -> i32 {
        ((self.x.next_long() as u64) >> (64 - bits)) as i32
    }

    pub fn next_int(&mut self) -> i32 {
        self.next(32)
    }

    pub fn next_int_bound(&mut self, bound: i32) -> i32 {
        if bound & bound.wrapping_neg() == bound {
            return ((bound as i64 * self.next(31) as i64) >> 31) as i32;
        }
        loop {
            let bits = self.next(31);
            let val = bits % bound;
            if bits.wrapping_sub(val).wrapping_add(bound - 1) >= 0 {
                return val;
            }
        }
    }

    pub fn next_long(&mut self) -> i64 {
        ((self.next(32) as i64) << 32).wrapping_add(self.next(32) as i64)
    }

    pub fn next_bool(&mut self) -> bool {
        self.next(1) != 0
    }

    pub fn next_float(&mut self) -> f32 {
        self.next(24) as f32 * 5.960_464_5e-8
    }

    pub fn next_double(&mut self) -> f64 {
        (((self.next(26) as i64) << 27) + self.next(27) as i64) as f64 * f64::from_bits(0x3ca0_0000_0000_0000)
    }

    /// MarsagliaPolarGaussian
    pub fn next_gaussian(&mut self) -> f64 {
        if let Some(g) = self.gauss.take() {
            return g;
        }
        loop {
            let d = 2.0 * self.next_double() - 1.0;
            let e = 2.0 * self.next_double() - 1.0;
            let f = d * d + e * e;
            if f < 1.0 && f != 0.0 {
                let g = (-2.0 * f.ln() / f).sqrt();
                self.gauss = Some(e * g);
                return d * g;
            }
        }
    }

    pub fn consume(&mut self, n: usize) {
        for _ in 0..n {
            self.next(32);
        }
    }

    pub fn fork_positional(&mut self) -> Positional {
        self.x.fork_positional()
    }
}

/// 統合版の構造物の置き方が使う乱数（Mersenne Twister 19937。std::mt19937 と同じ）。
/// 村・前哨基地・古代都市・海底神殿・屋敷・難破船・海底遺跡・神殿の置き場所は BDS 1.26.70.3 の /locate 結果と一致を確かめた（2026-12-14）
pub struct Mt19937 {
    m: [u32; 624],
    i: usize,
}

impl Mt19937 {
    pub fn new(seed: u32) -> Self {
        let mut m = [0u32; 624];
        m[0] = seed;
        for i in 1..624 {
            m[i] = 1812433253u32.wrapping_mul(m[i - 1] ^ (m[i - 1] >> 30)).wrapping_add(i as u32);
        }
        Self { m, i: 624 }
    }
    pub fn next_u32(&mut self) -> u32 {
        if self.i >= 624 {
            for k in 0..624 {
                let y = (self.m[k] & 0x8000_0000) | (self.m[(k + 1) % 624] & 0x7fff_ffff);
                self.m[k] = self.m[(k + 397) % 624] ^ (y >> 1) ^ if y & 1 != 0 { 0x9908_b0df } else { 0 };
            }
            self.i = 0;
        }
        let mut y = self.m[self.i];
        self.i += 1;
        y ^= y >> 11;
        y ^= (y << 7) & 0x9d2c_5680;
        y ^= (y << 15) & 0xefc6_0000;
        y ^ (y >> 18)
    }
}
