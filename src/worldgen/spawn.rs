//! 新しいワールドの出現地点を気候から選ぶ（Java の NoiseSpawnFinder / 1.21 の Climate.SpawnFinder と同じ計算）。
//!
//! 目当て: 大陸性が内陸（-0.11〜0.55）で、起伏（weirdness）が川の近くでない（|w| >= 0.16）所。
//! 原点を最初の候補にし、半径 2048 まで 512 ごと、次に見つけた所のまわり 512 まで 32 ごとに円を描いて探す。
//! 合わなさ × 2048² + 原点からの距離² がいちばん小さい所。

use super::biome::q;
use super::density::Ctx;
use super::terrain::Dimension;

fn dist(v: i64, lo: f32, hi: f32) -> i64 {
    let (lo, hi) = (q(lo as f64), q(hi as f64));
    if v < lo {
        lo - v
    } else if v > hi {
        v - hi
    } else {
        0
    }
}

fn fitness(d: &Dimension, ctx: &mut Ctx, x: i32, z: i32) -> i64 {
    let (qx, qz) = ((x >> 2) << 2, (z >> 2) << 2);
    let c = q(ctx.eval(d.roots.continents, qx, 0, qz));
    let w = q(ctx.eval(d.roots.ridges, qx, 0, qz));
    let dc = dist(c, -0.11, 0.55);
    let fit = [(-1.0, -0.16), (0.16, 1.0)].iter().map(|&(lo, hi)| dc * dc + dist(w, lo, hi).pow(2)).min().unwrap();
    fit * 2048 * 2048 + (x as i64) * (x as i64) + (z as i64) * (z as i64)
}

/// 気候で選んだ出現地点の (x, z)
pub fn noise_spawn(d: &Dimension) -> (i32, i32) {
    let mut ctx = Ctx::new(&d.graph, 1 << 28, 1 << 28, d.min_y, d.noise_height);
    let mut best = ((0, 0), fitness(d, &mut ctx, 0, 0));
    for (max_r, inc) in [(2048.0f32, 512.0f32), (512.0, 32.0)] {
        let (ox, oz) = best.0;
        let mut angle = 0.0f32;
        let mut r = inc;
        while r <= max_r {
            let x = ox + ((angle as f64).sin() * r as f64) as i32;
            let z = oz + ((angle as f64).cos() * r as f64) as i32;
            let f = fitness(d, &mut ctx, x, z);
            if f < best.1 {
                best = ((x, z), f);
            }
            angle += inc / r;
            if angle as f64 > std::f64::consts::PI * 2.0 {
                angle = 0.0;
                r += inc;
            }
        }
    }
    best.0
}
