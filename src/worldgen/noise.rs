//! ノイズ（1.18 からの地形と同じ計算）: ImprovedNoise（Perlin）・PerlinNoise（オクターブ）・NormalNoise・BlendedNoise。

use super::rand::Rng;

const GRAD: [[f64; 3]; 16] = [
    [1.0, 1.0, 0.0],
    [-1.0, 1.0, 0.0],
    [1.0, -1.0, 0.0],
    [-1.0, -1.0, 0.0],
    [1.0, 0.0, 1.0],
    [-1.0, 0.0, 1.0],
    [1.0, 0.0, -1.0],
    [-1.0, 0.0, -1.0],
    [0.0, 1.0, 1.0],
    [0.0, -1.0, 1.0],
    [0.0, 1.0, -1.0],
    [0.0, -1.0, -1.0],
    [1.0, 1.0, 0.0],
    [0.0, -1.0, 1.0],
    [-1.0, 1.0, 0.0],
    [0.0, -1.0, -1.0],
];

#[inline]
fn lerp(t: f64, a: f64, b: f64) -> f64 {
    a + t * (b - a)
}

#[inline]
fn smoothstep(t: f64) -> f64 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

#[inline]
fn grad_dot(i: u8, x: f64, y: f64, z: f64) -> f64 {
    let g = &GRAD[(i & 15) as usize];
    g[0] * x + g[1] * y + g[2] * z
}

#[derive(Clone)]
pub struct Improved {
    p: [u8; 256],
    pub xo: f64,
    pub yo: f64,
    pub zo: f64,
}

/// f64::floor と同じ値（-0.0 の符号も同じ）。ふつうの x86-64（SSE4.1 を当てにしないビルド）では floor が libm の関数呼び出しになり、
/// ノイズの中で地形生成の 5% を使っていた（12/9 に採った）。|x| < 2^52 なら整数へ切り捨てて直すだけで足りる
#[inline(always)]
pub fn ffloor(x: f64) -> f64 {
    if x.abs() < 4503599627370496.0 {
        let t = x as i64 as f64;
        if t == x {
            x
        } else if t > x {
            t - 1.0
        } else {
            t
        }
    } else {
        x.floor()
    }
}

impl Improved {
    pub fn new<R: Rng>(r: &mut R) -> Self {
        let xo = r.next_double() * 256.0;
        let yo = r.next_double() * 256.0;
        let zo = r.next_double() * 256.0;
        let mut p = [0u8; 256];
        for (i, v) in p.iter_mut().enumerate() {
            *v = i as u8;
        }
        for i in 0..256 {
            let j = r.next_int_bound(256 - i as i32) as usize;
            p.swap(i, i + j);
        }
        Self { p, xo, yo, zo }
    }

    #[inline]
    fn pp(&self, i: i32) -> i32 {
        self.p[(i & 255) as usize] as i32
    }

    /// noise(x, y, z, yScale, yMax)
    pub fn noise(&self, x: f64, y: f64, z: f64, y_scale: f64, y_max: f64) -> f64 {
        let d = x + self.xo;
        let e = y + self.yo;
        let f = z + self.zo;
        let i = ffloor(d);
        let j = ffloor(e);
        let k = ffloor(f);
        let g = d - i;
        let h = e - j;
        let l = f - k;
        let o = if y_scale != 0.0 {
            let m = if y_max >= 0.0 && y_max < h { y_max } else { h };
            ffloor(m / y_scale + 1.0000000116860974e-7) * y_scale
        } else {
            0.0
        };
        self.sample_and_lerp(i as i32, j as i32, k as i32, g, h - o, l, h)
    }

    #[allow(clippy::too_many_arguments)]
    fn sample_and_lerp(&self, a: i32, b: i32, c: i32, d: f64, e: f64, f: f64, g: f64) -> f64 {
        let h = self.pp(a);
        let i = self.pp(a + 1);
        let j = self.pp(h + b);
        let k = self.pp(h + b + 1);
        let l = self.pp(i + b);
        let m = self.pp(i + b + 1);
        let n = grad_dot(self.pp(j + c) as u8, d, e, f);
        let o = grad_dot(self.pp(l + c) as u8, d - 1.0, e, f);
        let q = grad_dot(self.pp(k + c) as u8, d, e - 1.0, f);
        let r = grad_dot(self.pp(m + c) as u8, d - 1.0, e - 1.0, f);
        let s = grad_dot(self.pp(j + c + 1) as u8, d, e, f - 1.0);
        let t = grad_dot(self.pp(l + c + 1) as u8, d - 1.0, e, f - 1.0);
        let u = grad_dot(self.pp(k + c + 1) as u8, d, e - 1.0, f - 1.0);
        let v = grad_dot(self.pp(m + c + 1) as u8, d - 1.0, e - 1.0, f - 1.0);
        let w = smoothstep(d);
        let x = smoothstep(g);
        let y = smoothstep(f);
        lerp(y, lerp(x, lerp(w, n, o), lerp(w, q, r)), lerp(x, lerp(w, s, t), lerp(w, u, v)))
    }
}

#[inline]
pub fn wrap(d: f64) -> f64 {
    d - ffloor(d / 3.3554432e7 + 0.5) * 3.3554432e7
}

#[derive(Clone)]
pub struct Perlin {
    /// 低い周波数から順（amplitudes と同じ並び）
    pub levels: Vec<Option<Improved>>,
    pub amps: Vec<f64>,
    lowest_input: f64,
    lowest_value: f64,
}

impl Perlin {
    /// 新しい作り方（PerlinNoise.create: 位置の乱数から octave_<n> の名前で分ける）
    pub fn create<R: Rng>(r: &mut R, first_octave: i32, amps: &[f64]) -> Self {
        let pf = r.fork_positional();
        let levels = amps
            .iter()
            .enumerate()
            .map(|(l, &a)| if a != 0.0 { Some(Improved::new(&mut pf.from_hash(&format!("octave_{}", first_octave + l as i32)))) } else { None })
            .collect();
        Self::with(levels, first_octave, amps)
    }

    /// 古い作り方（createLegacyForBlendedNoise）: 順に乱数を使う。最高周波（オクターブ 0）から作る。
    pub fn create_legacy<R: Rng>(r: &mut R, first_octave: i32, amps: &[f64]) -> Self {
        let j = amps.len();
        let k = -first_octave;
        let mut levels: Vec<Option<Improved>> = vec![None; j];
        let first = Improved::new(r);
        let n = k as usize;
        if n < j && amps[n] != 0.0 {
            levels[n] = Some(first);
        }
        for o in (0..n).rev() {
            if o < j && amps[o] != 0.0 {
                levels[o] = Some(Improved::new(r));
            } else {
                r.consume(262);
            }
        }
        Self::with(levels, first_octave, amps)
    }

    fn with(levels: Vec<Option<Improved>>, first_octave: i32, amps: &[f64]) -> Self {
        let j = amps.len() as i32;
        let k = -first_octave;
        Self {
            levels,
            amps: amps.to_vec(),
            lowest_input: 2f64.powi(-k),
            lowest_value: 2f64.powi(j - 1) / (2f64.powi(j) - 1.0),
        }
    }

    pub fn get(&self, x: f64, y: f64, z: f64) -> f64 {
        let mut d = 0.0;
        let mut e = self.lowest_input;
        let mut f = self.lowest_value;
        for (i, lv) in self.levels.iter().enumerate() {
            if let Some(n) = lv {
                let g = n.noise(wrap(x * e), wrap(y * e), wrap(z * e), 0.0, 0.0);
                d += self.amps[i] * g * f;
            }
            e *= 2.0;
            f /= 2.0;
        }
        d
    }

    /// 取りうる値の上限（PerlinNoise.edgeValue(2.0)）
    pub fn max_value(&self) -> f64 {
        let mut e = 0.0;
        let mut f = self.lowest_value;
        for (i, lv) in self.levels.iter().enumerate() {
            if lv.is_some() {
                e += self.amps[i] * 2.0 * f;
            }
            f /= 2.0;
        }
        e
    }

    /// 最高周波から i 番目（getOctaveNoise）
    pub fn octave(&self, i: usize) -> Option<&Improved> {
        let n = self.levels.len();
        if i >= n {
            return None;
        }
        self.levels[n - 1 - i].as_ref()
    }
}

/// NormalNoise（2 つの Perlin の和）
#[derive(Clone)]
pub struct Normal {
    a: Perlin,
    b: Perlin,
    factor: f64,
}

impl Normal {
    pub fn create<R: Rng>(r: &mut R, first_octave: i32, amps: &[f64]) -> Self {
        let a = Perlin::create(r, first_octave, amps);
        let b = Perlin::create(r, first_octave, amps);
        Self::with(a, b, amps)
    }

    /// NormalNoise.createLegacyNetherBiome（ネザーの気温・植生。古い作り方のオクターブ）
    pub fn create_legacy_nether<R: Rng>(r: &mut R, first_octave: i32, amps: &[f64]) -> Self {
        let a = Perlin::create_legacy(r, first_octave, amps);
        let b = Perlin::create_legacy(r, first_octave, amps);
        Self::with(a, b, amps)
    }

    fn with(a: Perlin, b: Perlin, amps: &[f64]) -> Self {
        let mut lo = i32::MAX;
        let mut hi = i32::MIN;
        for (i, &v) in amps.iter().enumerate() {
            if v != 0.0 {
                lo = lo.min(i as i32);
                hi = hi.max(i as i32);
            }
        }
        let expected = 0.1 * (1.0 + 1.0 / (hi.wrapping_sub(lo) as f64 + 1.0));
        Self { a, b, factor: 0.16666666666666666 / expected }
    }

    /// 取りうる値の上限（NormalNoise.maxValue）
    pub fn max_value(&self) -> f64 {
        (self.a.max_value() + self.b.max_value()) * self.factor
    }

    #[inline]
    pub fn get(&self, x: f64, y: f64, z: f64) -> f64 {
        const K: f64 = 1.0181268882175227;
        (self.a.get(x, y, z) + self.b.get(x * K, y * K, z * K)) * self.factor
    }
}

/// old_blended_noise（基本の 3 次元の濃さ）
#[derive(Clone)]
pub struct Blended {
    min_limit: Perlin,
    max_limit: Perlin,
    main: Perlin,
    xz_mul: f64,
    y_mul: f64,
    xz_factor: f64,
    y_factor: f64,
    smear: f64,
}

impl Blended {
    pub fn new<R: Rng>(r: &mut R, xz_scale: f64, y_scale: f64, xz_factor: f64, y_factor: f64, smear: f64) -> Self {
        let a16 = [1.0; 16];
        let a8 = [1.0; 8];
        let min_limit = Perlin::create_legacy(r, -15, &a16);
        let max_limit = Perlin::create_legacy(r, -15, &a16);
        let main = Perlin::create_legacy(r, -7, &a8);
        Self { min_limit, max_limit, main, xz_mul: 684.412 * xz_scale, y_mul: 684.412 * y_scale, xz_factor, y_factor, smear }
    }

    pub fn get(&self, x: i32, y: i32, z: i32) -> f64 {
        let d = x as f64 * self.xz_mul;
        let e = y as f64 * self.y_mul;
        let f = z as f64 * self.xz_mul;
        let g = d / self.xz_factor;
        let h = e / self.y_factor;
        let l = f / self.xz_factor;
        let m = self.y_mul * self.smear;
        let n = m / self.y_factor;
        let mut o = 0.0;
        let mut p = 0.0;
        let mut q = 0.0;
        let mut r = 1.0;
        for s in 0..8 {
            if let Some(nz) = self.main.octave(s) {
                q += nz.noise(wrap(g * r), wrap(h * r), wrap(l * r), n * r, h * r) / r;
            }
            r /= 2.0;
        }
        let t = (q / 10.0 + 1.0) / 2.0;
        let hi = t >= 1.0;
        let lo = t <= 0.0;
        r = 1.0;
        for u in 0..16 {
            let v = wrap(d * r);
            let w = wrap(e * r);
            let xx = wrap(f * r);
            let y = m * r;
            if !hi {
                if let Some(nz) = self.min_limit.octave(u) {
                    o += nz.noise(v, w, xx, y, e * r) / r;
                }
            }
            if !lo {
                if let Some(nz) = self.max_limit.octave(u) {
                    p += nz.noise(v, w, xx, y, e * r) / r;
                }
            }
            r /= 2.0;
        }
        clamped_lerp(o / 512.0, p / 512.0, t) / 128.0
    }
}

pub fn clamped_lerp(a: f64, b: f64, t: f64) -> f64 {
    if t < 0.0 {
        a
    } else if t > 1.0 {
        b
    } else {
        lerp(t, a, b)
    }
}

pub fn clamped_map(v: f64, a: f64, b: f64, c: f64, d: f64) -> f64 {
    clamped_lerp(c, d, (v - a) / (b - a))
}

pub fn map(v: f64, a: f64, b: f64, c: f64, d: f64) -> f64 {
    lerp((v - a) / (b - a), c, d)
}

pub fn lerp_pub(t: f64, a: f64, b: f64) -> f64 {
    lerp(t, a, b)
}

#[cfg(test)]
mod ffloor_tests {
    use super::ffloor;
    #[test]
    fn same_bits_as_floor() {
        let mut s = 0x243f6a8885a308d3u64;
        let mut vals = vec![0.0, -0.0, 0.5, -0.5, 1.0, -1.0, 1e15, -1e15, 4503599627370495.5, -4503599627370495.5, 4503599627370496.0, 1e300, -1e300, f64::INFINITY, f64::NEG_INFINITY, f64::MIN_POSITIVE, -f64::MIN_POSITIVE];
        for _ in 0..300_000 {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            let m = (s >> 11) as f64 / (1u64 << 53) as f64 - 0.5;
            vals.push(m * [1.0, 300.0, 3.4e7, 1e12, 1e17][(s % 5) as usize]);
            vals.push(((s >> 20) % 2001) as f64 - 1000.0);
        }
        for v in vals {
            assert_eq!(ffloor(v).to_bits(), v.floor().to_bits(), "{v}");
        }
        assert!(ffloor(f64::NAN).is_nan());
    }
}
