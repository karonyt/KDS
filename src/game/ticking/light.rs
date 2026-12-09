//! 明るさの近似（光の計算は担当 E が作る。それまでの仮。あとで E の光に差し替えられるよう、ここだけで使う）。
//! - 空の光: 真上を最大 64 マス見て、光を通さないブロックがあれば 0、葉や水は diffuse の分だけ減らす。時刻は見ない（生の明るさ）。
//! - ブロックの光: 半径 7 の箱の中の光るブロックから、マンハッタン距離の分だけ減らした最大（壁で遮らない）。光るブロックは 16³ の区画ごとに覚える。

use super::Tk;

/// 真上を見る高さ
const SKY_SCAN: i32 = 64;

/// 空の光（0〜15）
pub fn sky(tk: &mut Tk, p: [i32; 3]) -> u8 {
    if p[1] >= crate::world::terrain_gen::y_cur().1 - 1 {
        return 15;
    }
    let top = (p[1] + SKY_SCAN).min(crate::world::terrain_gen::y_cur().1 - 1);
    let s = tk.sh;
    let col = tk.w.read_box([p[0], p[1] + 1, p[2]], [p[0], top, p[2]], &s.blocks, s.air, s.fallback_block);
    let mut att = 0u32;
    for r in col {
        if r == tk.air() {
            continue;
        }
        let d = tk.info(r).diffuse as u32;
        if d >= 15 {
            return 0;
        }
        att += d;
        if att >= 15 {
            return 0;
        }
    }
    (15 - att) as u8
}

/// ブロックの光（0〜15）
/// 12/8: 毎回 15×15×15 の箱を読んでいた（Earth の形・人が散った 45 人で本体の 27%）。
/// 16×16×16 の区画ごとに「光るブロックの一覧」を覚えて使い回す。ブロックが変わった区画だけ捨てる（世界の変化の控えで見る）。
pub fn block(tk: &mut Tk, p: [i32; 3]) -> u8 {
    const R: i32 = 7;
    let lo = [p[0] - R, (p[1] - R).max(crate::world::terrain_gen::y_cur().0), p[2] - R];
    let hi = [p[0] + R, (p[1] + R).min(crate::world::terrain_gen::y_cur().1 - 1), p[2] + R];
    let mut best = 0i32;
    let mut g = EMIT.lock().unwrap();
    g.sync(tk.w);
    for sx in (lo[0] >> 4)..=(hi[0] >> 4) {
        for sy in (lo[1] >> 4)..=(hi[1] >> 4) {
            for sz in (lo[2] >> 4)..=(hi[2] >> 4) {
                let key = (tk.w.dim, sx, sy, sz);
                if !g.map.contains_key(&key) {
                    let l = emitters(tk, [sx, sy, sz]);
                    if g.map.len() >= EMIT_MAX {
                        g.map.clear();
                    }
                    g.map.insert(key, l);
                }
                for &(q, l) in &g.map[&key] {
                    let l = l as i32;
                    if l <= best || q[0] < lo[0] || q[0] > hi[0] || q[1] < lo[1] || q[1] > hi[1] || q[2] < lo[2] || q[2] > hi[2] {
                        continue;
                    }
                    let d = (q[0] - p[0]).abs() + (q[1] - p[1]).abs() + (q[2] - p[2]).abs();
                    best = best.max(l - d);
                }
            }
        }
    }
    best.clamp(0, 15) as u8
}

/// 覚えておく区画の数の上限（1 つは空の Vec なら数十バイト）
const EMIT_MAX: usize = 200_000;

type Key = (i32, i32, i32, i32);

#[derive(Default)]
struct Emit {
    map: crate::game::redstone::kind::Map<Key, Vec<([i32; 3], u8)>>,
    /// 次元ごとの、見た変化の番号
    seq: [Option<u64>; 3],
    buf: Vec<([i32; 3], u32, u32)>,
}

impl Emit {
    /// 前に見たときから変わったブロックの区画を捨てる
    fn sync(&mut self, w: &crate::world::source::KwfWorld) {
        let Some(slot) = usize::try_from(w.dim).ok().filter(|&d| d < 3) else {
            self.map.clear();
            return;
        };
        let now = w.edit_seq();
        match self.seq[slot] {
            Some(s) if s == now => {}
            Some(s) => {
                self.buf.clear();
                match w.edits_since_with(s, &mut self.buf) {
                    Some(_) => {
                        for &(q, ..) in &self.buf {
                            self.map.remove(&(w.dim, q[0] >> 4, q[1] >> 4, q[2] >> 4));
                        }
                    }
                    None => self.map.retain(|k, _| k.0 != w.dim),
                }
                self.seq[slot] = Some(now);
            }
            None => {
                self.map.retain(|k, _| k.0 != w.dim);
                self.seq[slot] = Some(now);
            }
        }
    }
}

static EMIT: std::sync::LazyLock<std::sync::Mutex<Emit>> = std::sync::LazyLock::new(Default::default);

/// 区画の中の光るブロック（位置, 光）
fn emitters(tk: &mut Tk, s: [i32; 3]) -> Vec<([i32; 3], u8)> {
    let lo = [s[0] << 4, (s[1] << 4).max(crate::world::terrain_gen::y_cur().0), s[2] << 4];
    let hi = [lo[0] + 15, ((s[1] << 4) + 15).min(crate::world::terrain_gen::y_cur().1 - 1), lo[2] + 15];
    if lo[1] > hi[1] {
        return vec![];
    }
    let sh = tk.sh;
    let v = tk.w.read_box(lo, hi, &sh.blocks, sh.air, sh.fallback_block);
    let (sy, sz) = ((hi[1] - lo[1] + 1) as usize, (hi[2] - lo[2] + 1) as usize);
    let mut out = vec![];
    for (i, &r) in v.iter().enumerate() {
        if r == tk.air() {
            continue;
        }
        let l = tk.info(r).light;
        if l == 0 {
            continue;
        }
        let y = (i % sy) as i32 + lo[1];
        let z = ((i / sy) % sz) as i32 + lo[2];
        let x = (i / sy / sz) as i32 + lo[0];
        out.push(([x, y, z], l as u8));
    }
    out
}

/// 明るさ（空とブロックの大きい方）
pub fn light(tk: &mut Tk, p: [i32; 3]) -> u8 {
    let s = sky(tk, p);
    if s >= 15 {
        return 15;
    }
    s.max(block(tk, p))
}

/// 空が見えるか（雨が当たるか）
pub fn sees_sky(tk: &mut Tk, p: [i32; 3]) -> bool {
    sky(tk, p) >= 15
}
