//! ネザー・エンドの簡単な地形（データの無いチャンクだけ作る）。
//!
//! 軽さを優先する: ノイズは粗い格子（x,z 4・y 8）で計算して線形に補う。1 チャンク 1ms 程度。
//! - ネザー: y 0〜127。床と天井は岩盤、間はネザーラックの洞窟。空いた所は y 31 以下が溶岩の海。
//! - エンド: 0,0 のまわり（半径 80）にエンドストーンの島。半径 42 の円に黒曜石の柱 10 本。ほかは空。
//! 作ったチャンクは編集と同じ道（source.rs の edited）に入り、保存で書かれる。

/// 地形に使うブロック（ネットワークのハッシュ）。
#[derive(Clone, Copy, Debug)]
pub struct GenBlocks {
    pub air: u32,
    pub bedrock: u32,
    pub netherrack: u32,
    pub lava: u32,
    pub end_stone: u32,
    pub obsidian: u32,
    pub glowstone: u32,
    pub soul_sand: u32,
}

/// 作ったサブチャンク 1 つ（y の番号と、x<<8|z<<4|y の順の 4096 個）。
pub struct GenSub {
    pub y: i8,
    pub blocks: Vec<u32>,
}

/// バニラの地上の高さ（下端, 上端の次）。地形生成が作るのはこの中だけ
pub const VANILLA_OVERWORLD: (i32, i32) = (-64, 320);

/// world-min-y・world-max-y の読み方。どちらも 16 の倍数の境目（上限は 319 のように「いちばん上のブロック」でも、320 のように
/// 「その次」でもよい）。範囲は −512〜512（統合版のクライアントが受ける幅。Geyser の扱いから。26.70 の実機では未確認）。
pub fn parse_overworld(min: Option<&str>, max: Option<&str>) -> Result<(i32, i32), String> {
    let num = |s: Option<&str>, name: &str| -> Result<Option<i32>, String> {
        match s.map(str::trim).filter(|x| !x.is_empty()) {
            None => Ok(None),
            Some(x) => x.parse::<i32>().map(Some).map_err(|_| format!("{name} = {x} は数ではない")),
        }
    };
    let lo = num(min, "world-min-y")?.unwrap_or(VANILLA_OVERWORLD.0);
    let hi = match num(max, "world-max-y")? {
        None => VANILLA_OVERWORLD.1,
        Some(h) if h.rem_euclid(16) == 15 => h + 1,
        Some(h) => h,
    };
    if lo.rem_euclid(16) != 0 || hi.rem_euclid(16) != 0 {
        return Err(format!("world-min-y = {lo}・world-max-y = {} は 16 の倍数の境目でない（例: -128 と 511）", hi - 1));
    }
    if lo < -512 || hi > 512 || hi - lo < 16 {
        return Err(format!("world-min-y = {lo}・world-max-y = {} は −512〜511 の中でない", hi - 1));
    }
    Ok((lo, hi))
}

/// 地上の高さ（下端, 上端の次）。server.properties の world-min-y・world-max-y（環境変数 KARO_WORLD_MIN_Y・KARO_WORLD_MAX_Y）。
/// 書かなければバニラと同じ −64〜319。読めない値のときは知らせてバニラの高さで起こす。
pub fn overworld_range() -> (i32, i32) {
    static V: std::sync::OnceLock<(i32, i32)> = std::sync::OnceLock::new();
    *V.get_or_init(|| {
        let (a, b) = (std::env::var("KARO_WORLD_MIN_Y").ok(), std::env::var("KARO_WORLD_MAX_Y").ok());
        match parse_overworld(a.as_deref(), b.as_deref()) {
            Ok(r) => {
                if r != VANILLA_OVERWORLD {
                    eprintln!("地上の高さ: {}〜{}（world-min-y・world-max-y。バニラは -64〜319）", r.0, r.1 - 1);
                }
                r
            }
            Err(e) => {
                eprintln!("地上の高さの設定が読めない: {e}。バニラの -64〜319 で起こす");
                VANILLA_OVERWORLD
            }
        }
    })
}

/// 次元の高さ（下端, 上端の次）。独自の次元（1000〜）はバニラの地上と同じ（BDS の DimensionData が −64・幅 384）。
pub fn y_range(dim: i32) -> (i32, i32) {
    match dim {
        0 => overworld_range(),
        1 => (0, 128),
        2 => (0, 256),
        _ => VANILLA_OVERWORLD,
    }
}

/// 今の次元（game::dim::current）の高さ（下端, 上端の次）
pub fn y_cur() -> (i32, i32) {
    y_range(crate::game::dim::current())
}

/// 今の次元の高さの中か
pub fn y_in(y: i32) -> bool {
    let (lo, hi) = y_cur();
    (lo..hi).contains(&y)
}

/// 奈落の傷を受ける高さか（今の次元の下限の 16 マス下より下）。y はモブなら足もと、人なら送ってくる位置（足もと + 1.62）。
/// BDS 1.26.70.3 で 0.05 刻みに測った（12/23）: 牛・子牛・アイアンゴーレムは足もとが 地上 −80・ネザーとエンド −16 より下から。
/// 人は足もとで 地上 −81.62・ネザーとエンド −17.62 より下から（しゃがんでも同じ ＝ 目の高さではなく位置で見ている）。
/// minecraft.wiki「Void」の統合版の Y=-81 / -17（そのマスから下）とも合う
/// 人とモブのほかは、中の位置（通信の位置）がここより下に出ると、傷も死んだ知らせもなく消える。BDS 1.26.70.3 で 1 種ずつ測って、どれも同じ高さだった
/// （12/24）: 落ちている物・経験値・矢・トライデント・投げた物・釣りの浮き・TNT・トロッコ・ボート・防具立て・NPC・エンドクリスタル
pub fn in_void(y: f32) -> bool {
    y < (y_cur().0 - 16) as f32
}

/// 奈落の床の面（下限の 40 マス下）。統合版のクライアントは見えない岩盤の上（地上 −104・ネザーとエンド −40）で止まり、それより下へは
/// 落ちない（BDS 1.26.70.3 で人も牛もここで止まり、傷は続いた 12/23。minecraft.wiki「Void」: 床のブロックは Y=-105 / -41）
pub fn void_floor(dim: i32) -> f32 {
    (y_range(dim).0 - 40) as f32
}

/// 生まれつきのバイオーム（データの無いチャンク）: 平原 1・ネザー 8・ジ・エンド 9・独自の次元 0（海）。
pub fn default_biome(dim: i32) -> u32 {
    match dim {
        1 => 8,
        2 => 9,
        // 独自の次元は海（BDS 1.26.66 の DimensionData の DefaultBiome が minecraft:ocean）
        d if d >= crate::game::dim::CUSTOM_BASE => 0,
        _ => 1,
    }
}

fn hash(x: i32, y: i32, z: i32, seed: u32) -> u32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343) ^ (y as u32).wrapping_mul(0xd816_3841) ^ (z as u32).wrapping_mul(0xcb1a_b31f) ^ seed.wrapping_mul(0x9e37_79b9);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297a_2d39);
    h ^ (h >> 15)
}

/// -1〜1 の値（格子点ごと）
fn lattice(x: i32, y: i32, z: i32, seed: u32) -> f32 {
    (hash(x, y, z, seed) & 0xffff) as f32 / 32767.5 - 1.0
}

fn smooth(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

/// 3 次元の値ノイズ（-1〜1）
fn noise3(x: f32, y: f32, z: f32, seed: u32) -> f32 {
    let (x0, y0, z0) = (x.floor(), y.floor(), z.floor());
    let (fx, fy, fz) = (smooth(x - x0), smooth(y - y0), smooth(z - z0));
    let (ix, iy, iz) = (x0 as i32, y0 as i32, z0 as i32);
    let l = |dx, dy, dz| lattice(ix + dx, iy + dy, iz + dz, seed);
    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let x00 = lerp(l(0, 0, 0), l(1, 0, 0), fx);
    let x10 = lerp(l(0, 1, 0), l(1, 1, 0), fx);
    let x01 = lerp(l(0, 0, 1), l(1, 0, 1), fx);
    let x11 = lerp(l(0, 1, 1), l(1, 1, 1), fx);
    lerp(lerp(x00, x10, fy), lerp(x01, x11, fy), fz)
}

/// 2 次元の値ノイズ（-1〜1）
fn noise2(x: f32, z: f32, seed: u32) -> f32 {
    noise3(x, 0.0, z, seed)
}

const SEED: u32 = 0x6b61_726f; // "karo"

/// ネザーの濃さ（正なら岩）。
fn nether_density(x: i32, y: i32, z: i32) -> f32 {
    let (fx, fy, fz) = (x as f32, y as f32, z as f32);
    let n = noise3(fx / 32.0, fy / 16.0, fz / 32.0, SEED) * 0.8 + noise3(fx / 12.0, fy / 8.0, fz / 12.0, SEED ^ 0x55) * 0.35;
    // 床・天井に近いほど岩になる
    let floor = ((24.0 - fy) / 24.0).max(0.0);
    let ceil = ((fy - 100.0) / 27.0).max(0.0);
    n - 0.05 + floor * floor * 2.5 + ceil * ceil * 2.5
}

/// ネザーのチャンク（サブチャンク 8 個）。
pub fn nether(cx: i32, cz: i32, g: &GenBlocks) -> Vec<GenSub> {
    // 粗い格子（x,z は 4 ごと 5 点、y は 8 ごと 17 点）で濃さを求め、線形に補う
    let mut grid = [[[0f32; 5]; 17]; 5];
    for (i, row) in grid.iter_mut().enumerate() {
        for (j, col) in row.iter_mut().enumerate() {
            for (k, v) in col.iter_mut().enumerate() {
                *v = nether_density(cx * 16 + i as i32 * 4, j as i32 * 8, cz * 16 + k as i32 * 4);
            }
        }
    }
    let mut subs: Vec<GenSub> = (0..8).map(|y| GenSub { y, blocks: vec![g.air; 4096] }).collect();
    for x in 0..16usize {
        for z in 0..16usize {
            let (gx, tx) = (x / 4, (x % 4) as f32 / 4.0);
            let (gz, tz) = (z / 4, (z % 4) as f32 / 4.0);
            let wx = cx * 16 + x as i32;
            let wz = cz * 16 + z as i32;
            for y in 0..128usize {
                let (gy, ty) = (y / 8, (y % 8) as f32 / 8.0);
                let at = |a: usize, b: usize, c: usize| grid[gx + a][gy + b][gz + c];
                let l = |a: f32, b: f32, t: f32| a + (b - a) * t;
                let d = l(
                    l(l(at(0, 0, 0), at(1, 0, 0), tx), l(at(0, 1, 0), at(1, 1, 0), tx), ty),
                    l(l(at(0, 0, 1), at(1, 0, 1), tx), l(at(0, 1, 1), at(1, 1, 1), tx), ty),
                    tz,
                );
                let yi = y as i32;
                let h = hash(wx, yi, wz, SEED ^ 0xb0);
                let b = if yi == 0 || yi == 127 {
                    g.bedrock
                } else if (yi < 5 && (h % 5) as i32 >= yi) || (yi > 122 && (h % 5) as i32 >= 127 - yi) {
                    // 床・天井の岩盤のでこぼこ（バニラと同じく 1〜4 段）
                    g.bedrock
                } else if d > 0.0 {
                    // 天井から垂れる光石・溶岩の海の岸のソウルサンドを少し
                    if yi > 90 && d < 0.04 && h % 7 == 0 {
                        g.glowstone
                    } else if (28..=33).contains(&yi) && d < 0.08 && h % 3 == 0 {
                        g.soul_sand
                    } else {
                        g.netherrack
                    }
                } else if yi <= 31 {
                    g.lava
                } else {
                    g.air
                };
                subs[y >> 4].blocks[(x << 8) | (z << 4) | (y & 15)] = b;
            }
        }
    }
    subs
}

/// 柱の中心・半径・高さ（10 本、半径 42 の円）。
pub fn end_pillars() -> [(i32, i32, i32, i32); 10] {
    // バニラの地形生成のエンドなら、その柱（種で決まる EndSpikeFeature の位置・半径・高さ）
    if let Some(v) = crate::worldgen::server::end_spikes() {
        return v;
    }
    let mut out = [(0, 0, 0, 0); 10];
    for (i, o) in out.iter_mut().enumerate() {
        let a = std::f32::consts::TAU * i as f32 / 10.0;
        *o = ((42.0 * a.cos()).round() as i32, (42.0 * a.sin()).round() as i32, 2 + (i as i32 * 7) % 4, 76 + (i as i32 * 3) % 30);
    }
    out
}

/// エンドの島の上面と下面（無ければ None）。
pub fn end_island(x: i32, z: i32) -> Option<(i32, i32)> {
    let d = ((x * x + z * z) as f32).sqrt();
    let edge = 80.0 + noise2(x as f32 / 24.0, z as f32 / 24.0, SEED ^ 0xe0) * 10.0;
    if d >= edge {
        return None;
    }
    let r = d / edge;
    let top = 62 - (r * r * 6.0) as i32 + (noise2(x as f32 / 10.0, z as f32 / 10.0, SEED ^ 0xe1) * 1.5) as i32;
    let bottom = top - 4 - ((1.0 - r).sqrt() * 40.0) as i32;
    Some((top, bottom))
}

/// エンドのチャンク（中身の無い所は空のベクタ）。
pub fn end(cx: i32, cz: i32, g: &GenBlocks) -> Vec<GenSub> {
    // 島の外（半径 100 より外）は何も無い
    let (x0, z0) = (cx * 16, cz * 16);
    // チャンクの中で 0,0 にいちばん近い点
    let (nx, nz) = (0i32.clamp(x0, x0 + 15), 0i32.clamp(z0, z0 + 15));
    if nx * nx + nz * nz > 100 * 100 {
        return vec![];
    }
    let mut subs: Vec<GenSub> = (0..16).map(|y| GenSub { y, blocks: vec![g.air; 4096] }).collect();
    let mut any = [false; 16];
    let pillars = end_pillars();
    for x in 0..16usize {
        for z in 0..16usize {
            let (wx, wz) = (x0 + x as i32, z0 + z as i32);
            let Some((top, bottom)) = end_island(wx, wz) else { continue };
            for y in bottom.max(0)..=top.min(255) {
                subs[(y >> 4) as usize].blocks[(x << 8) | (z << 4) | (y & 15) as usize] = g.end_stone;
                any[(y >> 4) as usize] = true;
            }
            for &(px, pz, pr, ph) in &pillars {
                if (wx - px).pow(2) + (wz - pz).pow(2) <= pr * pr {
                    for y in (top + 1).max(0)..=ph.min(255) {
                        subs[(y >> 4) as usize].blocks[(x << 8) | (z << 4) | (y & 15) as usize] = g.obsidian;
                        any[(y >> 4) as usize] = true;
                    }
                    if ph < 256 {
                        subs[(ph >> 4) as usize].blocks[(x << 8) | (z << 4) | (ph & 15) as usize] = if wx == px && wz == pz { g.bedrock } else { g.obsidian };
                    }
                }
            }
        }
    }
    subs.into_iter().zip(any).filter(|(_, a)| *a).map(|(s, _)| s).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn g() -> GenBlocks {
        GenBlocks { air: 0, bedrock: 1, netherrack: 2, lava: 3, end_stone: 4, obsidian: 5, glowstone: 6, soul_sand: 7 }
    }
    #[test]
    fn nether_has_floor_ceiling_and_caves() {
        let s = nether(3, -5, &g());
        assert_eq!(s.len(), 8);
        let at = |x: usize, y: usize, z: usize| s[y >> 4].blocks[(x << 8) | (z << 4) | (y & 15)];
        assert_eq!(at(0, 0, 0), 1);
        assert_eq!(at(5, 127, 9), 1);
        let all: Vec<u32> = s.iter().flat_map(|x| x.blocks.iter().copied()).collect();
        assert!(all.iter().any(|&b| b == 2), "ネザーラックがある");
        assert!(all.iter().any(|&b| b == 0 || b == 3), "空き（空気か溶岩）がある");
        // 溶岩は y 31 以下だけ
        for y in 32..128 {
            for x in 0..16 {
                assert_ne!(at(x, y, 7), 3);
            }
        }
    }
    #[test]
    fn end_island_at_center_and_void_far() {
        let s = end(0, 0, &g());
        assert!(!s.is_empty());
        assert!(end(40, 40, &g()).is_empty());
        assert!(end_island(0, 0).is_some());
    }
}

#[cfg(test)]
mod height_tests {
    use super::*;
    /// 奈落の傷が始まる高さ（BDS 1.26.70.3 の境目）と、クライアントが止まる床。床の上でも傷が続く（止まったまま死なない、が起きない）
    #[test]
    fn void_starts_like_bds() {
        for (d, mob, player, floor) in [(0, -80.0, -81.62, -104.0), (1, -16.0, -17.62, -40.0), (2, -16.0, -17.62, -40.0)] {
            let _dim = crate::game::dim::enter(d);
            assert!(!in_void(mob) && in_void(mob - 0.05), "次元 {d} のモブ");
            assert!(!in_void(player + 0.02 + 1.62) && in_void(player - 0.03 + 1.62), "次元 {d} の人");
            assert_eq!(void_floor(d), floor);
            assert!(in_void(floor) && in_void(floor + 1.62), "次元 {d} の床");
        }
    }
    #[test]
    fn parse_overworld_range() {
        assert_eq!(parse_overworld(None, None), Ok((-64, 320)));
        assert_eq!(parse_overworld(Some("-128"), Some("511")), Ok((-128, 512)));
        assert_eq!(parse_overworld(Some("-128"), Some("512")), Ok((-128, 512)));
        assert_eq!(parse_overworld(Some(" 0 "), None), Ok((0, 320)));
        assert_eq!(parse_overworld(Some("-512"), Some("511")), Ok((-512, 512)));
        assert!(parse_overworld(Some("-100"), None).is_err());
        assert!(parse_overworld(Some("-528"), None).is_err());
        assert!(parse_overworld(None, Some("600")).is_err());
        assert!(parse_overworld(Some("320"), Some("319")).is_err());
        assert!(parse_overworld(Some("abc"), None).is_err());
    }
}
