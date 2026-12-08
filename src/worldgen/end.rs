//! エンドの島（end_islands の密度関数）。Java の EndIslandDensityFunction と同じ計算（シンプレックスノイズ）。

use super::rand::Legacy;

/// 2 次元のシンプレックスノイズ（SimplexNoise。Legacy 乱数で並べ替え表を作る）
pub struct Simplex {
    p: [i32; 512],
    xo: f64,
    yo: f64,
    #[allow(dead_code)]
    zo: f64,
}

const GRAD: [[i32; 3]; 16] = [
    [1, 1, 0],
    [-1, 1, 0],
    [1, -1, 0],
    [-1, -1, 0],
    [1, 0, 1],
    [-1, 0, 1],
    [1, 0, -1],
    [-1, 0, -1],
    [0, 1, 1],
    [0, -1, 1],
    [0, 1, -1],
    [0, -1, -1],
    [1, 1, 0],
    [0, -1, 1],
    [-1, 1, 0],
    [0, -1, -1],
];

impl Simplex {
    pub fn new(r: &mut Legacy) -> Self {
        let xo = r.next_double() * 256.0;
        let yo = r.next_double() * 256.0;
        let zo = r.next_double() * 256.0;
        let mut p = [0i32; 512];
        for (i, v) in p.iter_mut().enumerate().take(256) {
            *v = i as i32;
        }
        for i in 0..256 {
            let j = r.next_int(256 - i as i32) as usize;
            p.swap(i, i + j);
        }
        Self { p, xo, yo, zo }
    }

    fn pp(&self, i: i32) -> i32 {
        self.p[(i & 255) as usize]
    }

    fn corner(&self, i: i32, x: f64, y: f64, z: f64, base: f64) -> f64 {
        let mut d = base - x * x - y * y - z * z;
        if d < 0.0 {
            0.0
        } else {
            d *= d;
            let g = GRAD[i as usize];
            d * d * (g[0] as f64 * x + g[1] as f64 * y + g[2] as f64 * z)
        }
    }

    pub fn get2(&self, x: f64, y: f64) -> f64 {
        let f2 = 0.5 * (3f64.sqrt() - 1.0);
        let g2 = (3.0 - 3f64.sqrt()) / 6.0;
        let e = (x + y) * f2;
        let i = (x + e).floor() as i32;
        let j = (y + e).floor() as i32;
        let g = (i + j) as f64 * g2;
        let h = i as f64 - g;
        let k = j as f64 - g;
        let l = x - h;
        let m = y - k;
        let (n, o) = if l > m { (1, 0) } else { (0, 1) };
        let p = l - n as f64 + g2;
        let q = m - o as f64 + g2;
        let r = l - 1.0 + 2.0 * g2;
        let s = m - 1.0 + 2.0 * g2;
        let t = i & 255;
        let u = j & 255;
        let v = self.pp(t + self.pp(u)) % 12;
        let w = self.pp(t + n + self.pp(u + o)) % 12;
        let xx = self.pp(t + 1 + self.pp(u + 1)) % 12;
        let y1 = self.corner(v, l, m, 0.0, 0.5);
        let z1 = self.corner(w, p, q, 0.0, 0.5);
        let aa = self.corner(xx, r, s, 0.0, 0.5);
        70.0 * (y1 + z1 + aa)
    }

    #[allow(dead_code)]
    pub fn origin(&self) -> (f64, f64) {
        (self.xo, self.yo)
    }
}

pub struct EndIslands {
    noise: Simplex,
}

impl EndIslands {
    pub fn new(seed: i64) -> Self {
        // Java 26.3: RandomState.createEndIslandRandom() = new LegacyRandomSource(世界の種) を consumeCount(17292)（nextInt() を 17292 回）
        let mut r = Legacy::new(seed);
        for _ in 0..17292 {
            r.next_i32();
        }
        Self { noise: Simplex::new(&mut r) }
    }

    /// 島の高さ（x, z は 8 ブロック単位）
    pub fn height(&self, i: i32, j: i32) -> f32 {
        let k = i / 2;
        let l = j / 2;
        let m = i % 2;
        let n = j % 2;
        let mut f = 100.0 - ((i * i + j * j) as f32).sqrt() * 8.0;
        f = f.clamp(-100.0, 80.0);
        for o in -12..=12 {
            for p in -12..=12 {
                let q = (k + o) as i64;
                let r = (l + p) as i64;
                if q * q + r * r > 4096 && self.noise.get2(q as f64, r as f64) < -0.9 {
                    let g = ((q.abs() as f32) * 3439.0 + (r.abs() as f32) * 147.0) % 13.0 + 9.0;
                    let h = (m - o * 2) as f32;
                    let s = (n - p * 2) as f32;
                    let mut t = 100.0 - (h * h + s * s).sqrt() * g;
                    t = t.clamp(-100.0, 80.0);
                    f = f.max(t);
                }
            }
        }
        f
    }

    pub fn get(&self, x8: i32, z8: i32) -> f64 {
        (self.height(x8, z8) as f64 - 8.0) / 128.0
    }
}
