//! 古い形の洞窟と峡谷（carver: cave・cave_extra_underground・canyon）。
//! まわり 8 チャンク（17×17）の始まりのチャンクからトンネルを伸ばし、このチャンクに入る所だけ掘る（地形を見ないので、どのチャンクでも同じ形になる）。
//! 掘った所の中身（空気・水・溶岩）は帯水層に聞く。値は configured_carver から。
//!
//! ネザーの洞窟だけは統合版の作り（Java 版とは違う）:
//! - BDS 1.26.70.3 に入っている definitions/features/nether_cave_carver_feature.json は
//!   fill_with = minecraft:air・y_scale 0.5・height_limit 120。溶岩の海より低い所でも中は空気。
//! - Java 版（26.x）は縦の倍率 5.0（横の 10 倍の高さ）で掘り、y 31 以下を溶岩で満たす。そのまま使うと、低い所を掘ったときに
//!   幅のある溶岩だまりに何度も当たる（#1545）。BDS で測ると y 4〜19 の溶岩は 1 チャンクに数マスで、ほとんどが埋まった 1 マス。
//! - 溶岩の横は掘らない。定義ファイルには書いていないが、BDS の 2 つの種・862 チャンクで、y 20〜30 の洞窟の空気 23,468 マスのうち
//!   溶岩の海に接する面は 45。同じ洞窟を別のチャンクへ移すと 1,500〜2,600 になるので、避けて掘っている。
//!   どこまで離れたら掘るか（ここでは楕円体のまわり 1〜2 マス、このチャンクの中だけを見る）は推測。

use super::blocks::{BlockReg, AIR, LAVA, WATER};
use super::density::Ctx;
use super::rand::Legacy;
use super::terrain::{Aquifer, Dimension, Proto};
use serde_json::Value;
use std::f32::consts::PI;

#[derive(Clone, Copy, Debug)]
enum FloatP {
    Const(f32),
    Uniform(f32, f32),
    Trapezoid { min: f32, max: f32, plateau: f32 },
}

impl FloatP {
    fn parse(v: &Value) -> FloatP {
        if let Some(f) = v.as_f64() {
            return FloatP::Const(f as f32);
        }
        let f = |k: &str| v[k].as_f64().unwrap_or(0.0) as f32;
        match v["type"].as_str().unwrap_or("").trim_start_matches("minecraft:") {
            "uniform" => FloatP::Uniform(f("min_inclusive"), f("max_exclusive")),
            "trapezoid" => FloatP::Trapezoid { min: f("min"), max: f("max"), plateau: f("plateau") },
            _ => FloatP::Const(f("value")),
        }
    }
    fn sample(&self, r: &mut Legacy) -> f32 {
        match *self {
            FloatP::Const(c) => c,
            FloatP::Uniform(a, b) => r.next_float() * (b - a) + a,
            FloatP::Trapezoid { min, max, plateau } => {
                let f = max - min;
                let g = (f - plateau) / 2.0;
                let h = f - g;
                min + r.next_float() * h + r.next_float() * g
            }
        }
    }
}

fn anchor(v: &Value, min_y: i32, height: i32) -> i32 {
    if let Some(n) = v.get("absolute") {
        n.as_i64().unwrap() as i32
    } else if let Some(n) = v.get("above_bottom") {
        min_y + n.as_i64().unwrap() as i32
    } else if let Some(n) = v.get("below_top") {
        min_y + height - 1 - n.as_i64().unwrap() as i32
    } else {
        0
    }
}

struct Cave {
    probability: f32,
    y_min: i32,
    y_max: i32,
    y_scale: FloatP,
    h_mul: FloatP,
    v_mul: FloatP,
    floor: FloatP,
    lava_level: i32,
    nether: bool,
}

struct Canyon {
    probability: f32,
    y_min: i32,
    y_max: i32,
    y_scale: FloatP,
    vertical_rotation: FloatP,
    distance_factor: FloatP,
    thickness: FloatP,
    width_smoothness: i32,
    h_radius: FloatP,
    v_center: f32,
    v_default: f32,
    lava_level: i32,
}

enum Carver {
    Cave(Cave),
    Canyon(Canyon),
}

pub struct Carvers {
    list: Vec<Carver>,
    seed: i64,
    min_y: i32,
    height: i32,
    grass: u16,
    dirt: u16,
    mycelium: u16,
    bedrock: u16,
}

/// 掘った印（16×16×高さ）
struct Mask {
    bits: Vec<u64>,
    h: usize,
}

impl Mask {
    fn new(h: usize) -> Self {
        Mask { bits: vec![0; (256 * h).div_ceil(64)], h }
    }
    fn test_set(&mut self, x: usize, yi: usize, z: usize) -> bool {
        let i = (x * 16 + z) * self.h + yi;
        let b = 1u64 << (i & 63);
        let w = &mut self.bits[i >> 6];
        let was = *w & b != 0;
        *w |= b;
        was
    }
}

/// 掘っている間の場
struct Run<'a, 'b> {
    p: &'a mut Proto,
    dim: &'a Dimension,
    ctx: &'a mut Ctx<'b>,
    aq: &'a mut Aquifer,
    mask: Mask,
    lava_level: i32,
    /// 今掘っているのがネザーの洞窟か（中は空気・液体の横は掘らない）
    nether: bool,
}

impl Carvers {
    pub fn new(data: &Value, dim: &Dimension, reg: &mut BlockReg, seed: i64) -> Self {
        let (min_y, height) = (dim.min_y, dim.height);
        let mut list = vec![];
        // ネザーは nether_cave だけ（クラスは古い NetherWorldCarver: 数の上限 10・太さ (f*2+f)*2・縦の倍率は統合版の y_scale 0.5・中は空気。上の説明）
        let names: &[&str] = if dim.end { &[] } else if dim.default_block == reg.id("netherrack", &[]) { &["minecraft:nether_cave"] } else { &["minecraft:cave", "minecraft:cave_extra_underground", "minecraft:canyon"] };
        for &name in names {
            let c = &data["configured_carver"][name];
            let cf = &c["config"];
            let lava_level = anchor(&cf["lava_level"], min_y, height);
            let y_min = anchor(&cf["y"]["min_inclusive"], min_y, height);
            let y_max = anchor(&cf["y"]["max_inclusive"], min_y, height);
            match c["type"].as_str().unwrap_or("") {
                "minecraft:nether_cave" => list.push(Carver::Cave(Cave {
                    probability: cf["probability"].as_f64().unwrap_or(0.0) as f32,
                    y_min,
                    y_max,
                    y_scale: FloatP::parse(&cf["yScale"]),
                    h_mul: FloatP::parse(&cf["horizontal_radius_multiplier"]),
                    v_mul: FloatP::parse(&cf["vertical_radius_multiplier"]),
                    floor: FloatP::parse(&cf["floor_level"]),
                    lava_level: i32::MIN,
                    nether: true,
                })),
                "minecraft:cave" => list.push(Carver::Cave(Cave {
                    probability: cf["probability"].as_f64().unwrap_or(0.0) as f32,
                    y_min,
                    y_max,
                    y_scale: FloatP::parse(&cf["yScale"]),
                    h_mul: FloatP::parse(&cf["horizontal_radius_multiplier"]),
                    v_mul: FloatP::parse(&cf["vertical_radius_multiplier"]),
                    floor: FloatP::parse(&cf["floor_level"]),
                    lava_level,
                    nether: false,
                })),
                "minecraft:canyon" => {
                    let sh = &cf["shape"];
                    list.push(Carver::Canyon(Canyon {
                        probability: cf["probability"].as_f64().unwrap_or(0.0) as f32,
                        y_min,
                        y_max,
                        y_scale: FloatP::parse(&cf["yScale"]),
                        vertical_rotation: FloatP::parse(&cf["vertical_rotation"]),
                        distance_factor: FloatP::parse(&sh["distance_factor"]),
                        thickness: FloatP::parse(&sh["thickness"]),
                        width_smoothness: sh["width_smoothness"].as_i64().unwrap_or(3) as i32,
                        h_radius: FloatP::parse(&sh["horizontal_radius_factor"]),
                        v_center: sh["vertical_radius_center_factor"].as_f64().unwrap_or(0.0) as f32,
                        v_default: sh["vertical_radius_default_factor"].as_f64().unwrap_or(1.0) as f32,
                        lava_level,
                    }))
                }
                _ => {}
            }
        }
        Carvers {
            list,
            seed,
            min_y,
            height,
            grass: reg.id("grass_block", &[("snowy", "false")]),
            dirt: reg.id("dirt", &[]),
            mycelium: reg.id("mycelium", &[("snowy", "false")]),
            bedrock: reg.id("bedrock", &[]),
        }
    }

    /// チャンクを掘る（地表のあと）
    pub fn carve(&self, dim: &Dimension, ctx: &mut Ctx, aq: &mut Aquifer, p: &mut Proto) {
        let (cx, cz) = (p.cx, p.cz);
        let mut run = Run { p, dim, ctx, aq, mask: Mask::new(dim.height as usize), lava_level: 0, nether: false };
        for dx in -8..=8 {
            for dz in -8..=8 {
                let (sx, sz) = (cx + dx, cz + dz);
                for (m, c) in self.list.iter().enumerate() {
                    let mut r = large_feature_random(self.seed.wrapping_add(m as i64), sx, sz);
                    match c {
                        Carver::Cave(cv) => {
                            if r.next_float() <= cv.probability {
                                run.lava_level = cv.lava_level;
                                run.nether = cv.nether;
                                self.cave(&mut run, cv, &mut r, sx, sz);
                            }
                        }
                        Carver::Canyon(cn) => {
                            if r.next_float() <= cn.probability {
                                run.lava_level = cn.lava_level;
                                run.nether = false;
                                self.canyon(&mut run, cn, &mut r, sx, sz);
                            }
                        }
                    }
                }
            }
        }
    }

    /// 楕円体のまわり 1 マスまで（このチャンクの中だけ）の外側に溶岩・水があるか（ネザーの洞窟。あればその一掘りをやめる）
    fn touches_liquid(&self, run: &Run, x: f64, y: f64, z: f64, hr: f64, vr: f64) -> bool {
        let (bx, bz) = (run.p.cx * 16, run.p.cz * 16);
        let span = |c: f64, r: f64, b: i32| (((c - r).floor() as i32 - b - 1).max(0), ((c + r).floor() as i32 - b + 1).min(15));
        let (x0, x1) = span(x, hr, bx);
        let (z0, z1) = span(z, hr, bz);
        let y0 = ((y - vr).floor() as i32 - 2).max(self.min_y);
        let y1 = ((y + vr).floor() as i32 + 2).min(self.min_y + self.height - 1);
        (x0..=x1).any(|bx| (z0..=z1).any(|bz| (y0..=y1).any(|by| matches!(run.p.get(bx as usize, by, bz as usize), LAVA | WATER))))
    }

    fn cave(&self, run: &mut Run, c: &Cave, r: &mut Legacy, sx: i32, sz: i32) {
        let i = (4 * 2 - 1) * 16;
        let n0 = r.next_int(if c.nether { 10 } else { 15 });
        let n1 = r.next_int(n0 + 1);
        let j = r.next_int(n1 + 1);
        for _ in 0..j {
            let d = (sx * 16 + r.next_int(16)) as f64;
            let e = (r.next_int(c.y_max - c.y_min + 1) + c.y_min) as f64;
            let f = (sz * 16 + r.next_int(16)) as f64;
            let g = c.h_mul.sample(r) as f64;
            let h = c.v_mul.sample(r) as f64;
            let floor = c.floor.sample(r) as f64;
            let mut m = 1;
            if r.next_int(4) == 0 {
                let n = c.y_scale.sample(r) as f64;
                let o = 1.0 + r.next_float() * 6.0;
                let e2 = 1.5 + msin((PI / 2.0) as f64) as f64 * o as f64;
                self.ellipsoid(run, d + 1.0, e, f, e2, e2 * n, &|_, y, _, _| y <= floor || false, true);
                m += r.next_int(4);
            }
            for _ in 0..m {
                let q = r.next_float() * PI * 2.0;
                let o = (r.next_float() - 0.5) / 4.0;
                let mut t = r.next_float() * 2.0 + r.next_float();
                if c.nether {
                    t *= 2.0;
                } else if r.next_int(10) == 0 {
                    t *= r.next_float() * r.next_float() * 3.0 + 1.0;
                }
                let s = i - r.next_int(i / 4);
                let seed = r.next_long();
                self.tunnel(run, seed, d, e, f, g, h, t, q, o, 0, s, if c.nether { c.y_scale.sample(r) as f64 } else { 1.0 }, floor);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn tunnel(&self, run: &mut Run, seed: i64, mut x: f64, mut y: f64, mut z: f64, hm: f64, vm: f64, f: f32, mut g: f32, mut h: f32, i: i32, j: i32, k: f64, floor: f64) {
        let mut rs = Legacy::new(seed);
        let l = rs.next_int(j / 2) + j / 4;
        let bl = rs.next_int(6) == 0;
        let mut m = 0f32;
        let mut n = 0f32;
        for o in i..j {
            let p = 1.5 + msin((PI * o as f32 / j as f32) as f64) as f64 * f as f64;
            let q = p * k;
            let r = mcos(h as f64);
            x += (mcos(g as f64) * r) as f64;
            y += msin(h as f64) as f64;
            z += (msin(g as f64) * r) as f64;
            h *= if bl { 0.92 } else { 0.7 };
            h += n * 0.1;
            g += m * 0.1;
            n *= 0.9;
            m *= 0.75;
            n += (rs.next_float() - rs.next_float()) * rs.next_float() * 2.0;
            m += (rs.next_float() - rs.next_float()) * rs.next_float() * 4.0;
            if o == l && f > 1.0 {
                let s1 = rs.next_long();
                let t1 = rs.next_float() * 0.5 + 0.5;
                self.tunnel(run, s1, x, y, z, hm, vm, t1, g - PI / 2.0, h / 3.0, o, j, 1.0, floor);
                let s2 = rs.next_long();
                let t2 = rs.next_float() * 0.5 + 0.5;
                self.tunnel(run, s2, x, y, z, hm, vm, t2, g + PI / 2.0, h / 3.0, o, j, 1.0, floor);
                return;
            }
            if rs.next_int(4) != 0 {
                if !can_reach(run.p.cx, run.p.cz, x, z, o, j, f) {
                    return;
                }
                self.ellipsoid(run, x, y, z, p * hm, q * vm, &|_, yy, _, _| yy <= floor, true);
            }
        }
    }

    fn canyon(&self, run: &mut Run, c: &Canyon, r: &mut Legacy, sx: i32, sz: i32) {
        let i = (4 * 2 - 1) * 16;
        let d = (sx * 16 + r.next_int(16)) as f64;
        let e = (r.next_int(c.y_max - c.y_min + 1) + c.y_min) as f64;
        let f = (sz * 16 + r.next_int(16)) as f64;
        let g = r.next_float() * PI * 2.0;
        let h = c.vertical_rotation.sample(r);
        let j = c.y_scale.sample(r) as f64;
        let k = c.thickness.sample(r);
        let l = (i as f32 * c.distance_factor.sample(r)) as i32;
        let seed = r.next_long();
        let mut rs = Legacy::new(seed);
        // 幅の揺れ（高さごと）
        let gh = self.height as usize;
        let mut fs = vec![0f32; gh];
        let mut ff = 1.0f32;
        for (jj, v) in fs.iter_mut().enumerate() {
            if jj == 0 || rs.next_int(c.width_smoothness) == 0 {
                ff = 1.0 + rs.next_float() * rs.next_float();
            }
            *v = ff * ff;
        }
        let (mut x, mut y, mut z) = (d, e, f);
        let (mut gg, mut hh) = (g, h);
        let (mut ll, mut mm) = (0f32, 0f32);
        for n in 0..l {
            let mut o = 1.5 + msin(((n as f32) * PI / l as f32) as f64) as f64 * k as f64;
            let mut p = o * j;
            o *= c.h_radius.sample(&mut rs) as f64;
            let hv = 1.0 - (0.5 - n as f32 / l as f32).abs() * 2.0;
            let iv = c.v_default + c.v_center * hv;
            p = iv as f64 * p * (rs.next_float() * 0.25 + 0.75) as f64;
            let q = mcos(hh as f64);
            let rr = msin(hh as f64);
            x += (mcos(gg as f64) * q) as f64;
            y += rr as f64;
            z += (msin(gg as f64) * q) as f64;
            hh *= 0.7;
            hh += mm * 0.05;
            gg += ll * 0.05;
            mm *= 0.8;
            ll *= 0.5;
            mm += (rs.next_float() - rs.next_float()) * rs.next_float() * 2.0;
            ll += (rs.next_float() - rs.next_float()) * rs.next_float() * 4.0;
            if rs.next_int(4) != 0 {
                if !can_reach(run.p.cx, run.p.cz, x, z, n, l, k) {
                    return;
                }
                let min_y = self.min_y;
                let fs2 = &fs;
                self.ellipsoid(
                    run,
                    x,
                    y,
                    z,
                    o,
                    p,
                    &|dx, dy, dz, yy_block| {
                        let jj = (yy_block - min_y) as usize;
                        let w = fs2.get(jj.saturating_sub(1)).copied().unwrap_or(1.0) as f64;
                        (dx * dx + dz * dz) * w + dy * dy / 6.0 >= 1.0
                    },
                    false,
                );
            }
        }
    }

    /// 楕円体を掘る（skip(相対x, 相対y, 相対z, y) が true の所は掘らない。sphere は洞窟の「外は掘らない」判定を足す）
    #[allow(clippy::too_many_arguments)]
    fn ellipsoid(&self, run: &mut Run, x: f64, y: f64, z: f64, hr: f64, vr: f64, skip: &dyn Fn(f64, f64, f64, i32) -> bool, sphere: bool) {
        let (cx, cz) = (run.p.cx, run.p.cz);
        let d = (cx * 16 + 8) as f64;
        let e = (cz * 16 + 8) as f64;
        let f = 16.0 + hr * 2.0;
        if (x - d).abs() > f || (z - e).abs() > f {
            return;
        }
        let i = cx * 16;
        let j = cz * 16;
        let k = ((x - hr).floor() as i32 - i - 1).max(0);
        let l = ((x + hr).floor() as i32 - i).min(15);
        let m = ((y - vr).floor() as i32 - 1).max(self.min_y + 1);
        let o = ((y + vr).floor() as i32 + 1).min(self.min_y + self.height - 1 - 7);
        let p = ((z - hr).floor() as i32 - j - 1).max(0);
        let q = ((z + hr).floor() as i32 - j).min(15);
        if k > l || p > q {
            return;
        }
        if run.nether && self.touches_liquid(run, x, y, z, hr, vr) {
            return;
        }
        for r in k..=l {
            let s = i + r;
            let g = (s as f64 + 0.5 - x) / hr;
            for t in p..=q {
                let u = j + t;
                let h = (u as f64 + 0.5 - z) / hr;
                if g * g + h * h >= 1.0 {
                    continue;
                }
                let mut surface = false;
                let mut v = o;
                while v > m {
                    let w = (v as f64 - 0.5 - y) / vr;
                    let skipped = skip(g, w, h, v) || (sphere && g * g + w * w + h * h >= 1.0);
                    if !skipped && !run.mask.test_set(r as usize, (v - self.min_y) as usize, t as usize) {
                        self.carve_block(run, r as usize, v, t as usize, &mut surface);
                    }
                    v -= 1;
                }
            }
        }
    }

    fn carve_block(&self, run: &mut Run, x: usize, y: i32, z: usize, surface: &mut bool) {
        let b = run.p.get(x, y, z);
        if b == self.grass || b == self.mycelium {
            *surface = true;
        }
        if b == AIR || b == WATER || b == LAVA || b == self.bedrock {
            return;
        }
        let wx = run.p.cx * 16 + x as i32;
        let wz = run.p.cz * 16 + z as i32;
        let nb = if y <= run.lava_level {
            LAVA
        } else if run.nether {
            // 統合版のネザーは海面より低くても空気（fill_with）
            AIR
        } else if !run.dim.aquifers {
            run.dim.global_fluid(y)
        } else {
            let saved = run.ctx.cell.take();
            let r = run.aq.compute(run.dim, run.ctx, wx, y, wz, 0.0);
            run.ctx.cell = saved;
            match r {
                Some(s) => s,
                None => return,
            }
        };
        run.p.set(x, y, z, nb);
        if *surface && run.p.get(x, y - 1, z) == self.dirt {
            run.p.set(x, y - 1, z, self.grass);
        }
    }
}

fn can_reach(cx: i32, cz: i32, x: f64, z: f64, i: i32, j: i32, f: f32) -> bool {
    let d = (cx * 16 + 8) as f64;
    let e = (cz * 16 + 8) as f64;
    let g = x - d;
    let h = z - e;
    let k = (j - i) as f64;
    let l = (f + 2.0 + 16.0) as f64;
    g * g + h * h - k * k <= l * l
}

/// WorldgenRandom.setLargeFeatureSeed
pub fn large_feature_random(seed: i64, x: i32, z: i32) -> Legacy {
    let mut r = Legacy::new(seed);
    let l = r.next_long();
    let m = r.next_long();
    let n = (x as i64).wrapping_mul(l) ^ (z as i64).wrapping_mul(m) ^ seed;
    Legacy::new(n)
}

/// Java の Mth.sin（65536 の表を引く。Math.sin とは端の 1 ブロックで違いが出る）
fn msin(a: f64) -> f32 {
    let i = ((a * 10430.378350470453) as i64 & 65535) as f64;
    (i / 10430.378350470453).sin() as f32
}
fn mcos(a: f64) -> f32 {
    let i = ((a * 10430.378350470453 + 16384.0) as i64 & 65535) as f64;
    (i / 10430.378350470453).sin() as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #1545: ネザーの低い所の洞窟は溶岩で満たされず空気で、溶岩の横には開かない（統合版の nether_cave_carver_feature）
    #[test]
    fn nether_low_caves_are_air() {
        let ow = super::super::Overworld::new_dim(12345, 1);
        let (mut lava, mut air, mut touch, mut n) = (0u32, 0u32, 0u32, 0u32);
        for cx in 0..6 {
            for cz in 20..24 {
                let p = ow.proto(cx, cz);
                n += 1;
                for x in 0..16usize {
                    for z in 0..16usize {
                        for y in 1..32 {
                            match p.get(x, y, z) {
                                LAVA if y < 19 => lava += 1,
                                AIR => {
                                    air += 1;
                                    let side = [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)].iter().any(|(dx, dz)| {
                                        let (a, b) = (x as i32 + dx, z as i32 + dz);
                                        (0..16).contains(&a) && (0..16).contains(&b) && p.get(a as usize, y, b as usize) == LAVA
                                    });
                                    touch += side as u32;
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
        }
        assert!(lava < n * 40, "y 19 より下の溶岩 {lava}（{n} チャンク）");
        assert!(air > 0, "海面より下に洞窟の空気が無い");
        assert_eq!(touch, 0, "溶岩の横に空気がある（{air} のうち）");
    }
}
