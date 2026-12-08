//! Java の getNoiseBiome（4 ブロックごと）を、まわり 3×3 チャンク分（12×12 の柱）求める。
//!
//! 近さが同じバイオームが 2 つ以上ある所は、Java の R 木の選び方に合わせる（biome/tie.rs）。
//! そのために、チャンクごとに Java がバイオームを埋める順（区画ごとに x, y, z）でたどり、
//! 1 つ前の結果を持ち回る。チャンクの最初の 1 個の前の結果は分からないので、無しとする。

use super::super::biome::{q, TIE};
use super::super::density::Ctx;
use super::Dimension;

impl Dimension {
    /// 並びは ((i * 12 + j) * 高さ/4 + qy)。i, j はチャンク (cx-1, cz-1) の 4 ブロック目から
    pub(super) fn java_qbiomes(&self, ctx: &mut Ctx, cx: i32, cz: i32) -> Vec<u16> {
        let ny = (self.height / 4) as usize;
        let mut out = Vec::with_capacity(144 * ny);
        if self.end || self.biomes.entries.is_empty() {
            let mut col = vec![];
            let mut scratch = vec![];
            for i in 0..12 {
                for j in 0..12 {
                    self.biome_column(ctx, (cx * 4 - 4 + i) << 2, (cz * 4 - 4 + j) << 2, &mut col, &mut scratch);
                    out.extend_from_slice(&col);
                }
            }
            return out;
        }
        let r = self.roots;
        let mut leaves = vec![0u32; 144 * ny];
        let mut climates = vec![[0i64; 5]; 144];
        let mut depths = vec![0i64; 144 * ny];
        let mut any_tie = false;
        let (mut col, mut scratch) = (vec![], vec![]);
        for i in 0..12usize {
            for j in 0..12usize {
                let (bx, bz) = ((cx * 4 - 4 + i as i32) << 2, (cz * 4 - 4 + j as i32) << 2);
                let climate = [
                    q(ctx.eval(r.temperature, bx, 0, bz)),
                    q(ctx.eval(r.vegetation, bx, 0, bz)),
                    q(ctx.eval(r.continents, bx, 0, bz)),
                    q(ctx.eval(r.erosion, bx, 0, bz)),
                    q(ctx.eval(r.ridges, bx, 0, bz)),
                ];
                let k = (i * 12 + j) * ny;
                for qy in 0..ny {
                    depths[k + qy] = q(ctx.eval(r.depth, bx, self.min_y + qy as i32 * 4, bz));
                }
                climates[i * 12 + j] = climate;
                self.biomes.column_leaves(climate, &depths[k..k + ny], &mut col, &mut scratch);
                any_tie |= col.iter().any(|&l| l & TIE != 0);
                leaves[k..k + ny].copy_from_slice(&col);
            }
        }
        if any_tie {
            for ci in 0..3 {
                for cj in 0..3 {
                    let mut last: Option<u32> = None;
                    for s in 0..ny / 4 {
                        for x in 0..4 {
                            for y in 0..4 {
                                for z in 0..4 {
                                    let (i, j, qy) = (ci * 4 + x, cj * 4 + z, s * 4 + y);
                                    let k = (i * 12 + j) * ny + qy;
                                    let mut l = leaves[k];
                                    if l & TIE != 0 {
                                        l = self.biomes.resolve_tie(climates[i * 12 + j], depths[k], last);
                                        leaves[k] = l;
                                    }
                                    last = Some(l);
                                }
                            }
                        }
                    }
                }
            }
        }
        out.extend(leaves.iter().map(|&l| self.biomes.entries[l as usize].biome));
        out
    }
}
