//! 行動パックの生成ルール（feature_rules）を、作ったチャンクに当てる: 鉱石のかたまり（minecraft:ore_feature）と、
//! 地表に 1 つ置く物（minecraft:single_block_feature。野生の作物など）。
//!
//! BDS の乱数の並びは分からないので、場所は合わない。数を合わせる（12/11 BDS の実物のワールド 300 チャンクと比べた。karo-worldgen compare）。
//! - ルールごとに、チャンクと名前から作った乱数で iterations 回、x・y・z を引いて置く（scatter_chance は 1 チャンクに 1 回引く）。
//! - バイオームの条件（has_biome_tag・any_of・all_of）は、置く場所のバイオームのタグで見る（独自バイオームの置き換えのあと）。
//! - 鉱石のかたまりは、斜めの線に沿って玉を並べた形。隣のチャンクから始まったかたまりの、こちらへはみ出した分も置く
//!   （隣のチャンクの乱数を同じ並びで引き直す。条件を見る場所だけ、こちらのチャンクのいちばん近い柱で代える）。
//! - y が q.heightmap の物は、空気でないいちばん上のすぐ上。下のブロックが may_attach_to の bottom で、そこが空気なら置く。
//! - 独自バイオームの地表（custom_biome の top・mid）に塗った所は、鉱石が置き換えず、その上にも置かない（BDS では地表を
//!   地物のあとに塗るように見える: 地表と下 2 段に鉱石が無く、地表の上の目印・作物も無い。server.rs の painted）。

use super::server::Subs;
use super::Generated;
use crate::data::Blocks;
use crate::game::addon::J;

enum Filter {
    True,
    Tag(String, bool),
    Any(Vec<Filter>),
    All(Vec<Filter>),
}

enum Feat {
    /// 玉の数・（置くブロック, 置き換えてよいブロック）
    Ore { count: u32, rules: Vec<(u32, Vec<u32>)> },
    Single { block: u32, bottom: Vec<u32>, replace: Vec<u32> },
}

struct Rule {
    key: u64,
    pass: u8,
    filter: Filter,
    iterations: u32,
    scatter: Option<(u32, u32)>,
    x: (i32, i32),
    z: (i32, i32),
    /// None = q.heightmap
    y: Option<(i32, i32)>,
    feat: Feat,
}

pub struct PackFeat {
    seed: i64,
    rules: Vec<Rule>,
    air: u32,
    /// 地表に置く物が押しのけてよい物（雪の層・草。BDS は雪を積もらせる前に置くので、雪の下の草ブロックにも生える）
    soft: Vec<u32>,
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    }
    fn f(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    /// lo..=hi
    fn range(&mut self, lo: i32, hi: i32) -> i32 {
        if hi <= lo {
            return lo;
        }
        lo + (self.next() % (hi - lo + 1) as u64) as i32
    }
}

fn fnv(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn filter_of(j: &J) -> Filter {
    if let Some(a) = j.as_array() {
        return Filter::All(a.iter().map(filter_of).collect());
    }
    if let Some(a) = j.get("any_of").and_then(|v| v.as_array()) {
        return Filter::Any(a.iter().map(filter_of).collect());
    }
    if let Some(a) = j.get("all_of").and_then(|v| v.as_array()) {
        return Filter::All(a.iter().map(filter_of).collect());
    }
    match (j.get("test").and_then(|v| v.as_str()), j.get("value").and_then(|v| v.as_str())) {
        (Some("has_biome_tag"), Some(v)) => Filter::Tag(v.to_string(), !matches!(j.get("operator").and_then(|o| o.as_str()), Some("!=") | Some("not"))),
        _ => Filter::True,
    }
}

fn pass(f: &Filter, tags: &[String]) -> bool {
    match f {
        Filter::True => true,
        Filter::Tag(t, eq) => tags.iter().any(|x| x == t) == *eq,
        Filter::Any(v) => v.iter().any(|x| pass(x, tags)),
        Filter::All(v) => v.iter().all(|x| pass(x, tags)),
    }
}

/// その名前のブロックの、すべての状態の番号
fn all_of(blocks: &Blocks, name: &str) -> Vec<u32> {
    let n = if name.contains(':') { name.to_string() } else { format!("minecraft:{name}") };
    blocks.states.iter().filter(|s| s.name == n).map(|s| s.network_hash).collect()
}

fn names(j: &J) -> Vec<String> {
    let one = |v: &J| v.as_str().map(String::from).or_else(|| v.get("name").and_then(|n| n.as_str()).map(String::from));
    match j {
        J::Array(a) => a.iter().filter_map(one).collect(),
        other => one(other).into_iter().collect(),
    }
}

/// "名前" か {"name","states"} → 番号
fn block_of(blocks: &Blocks, j: &J) -> Option<u32> {
    use crate::game::blocks::state::{self, V};
    let name = j.as_str().or_else(|| j.get("name").and_then(|n| n.as_str()))?;
    let n = if name.contains(':') { name.to_string() } else { format!("minecraft:{name}") };
    let mut ch: Vec<(&str, V)> = vec![];
    if let Some(st) = j.get("states").and_then(|s| s.as_object()) {
        for (k, v) in st {
            if let Some(i) = v.as_i64() {
                ch.push((k.as_str(), V::I(i as i32)));
            } else if let Some(b) = v.as_bool() {
                ch.push((k.as_str(), V::B(b)));
            } else if let Some(s) = v.as_str() {
                ch.push((k.as_str(), V::S(s)));
            }
        }
    }
    state::of(blocks, &n, &ch)
}

fn extent(j: &J, default: (i32, i32)) -> (i32, i32) {
    if let Some(n) = j.as_i64() {
        return (n as i32, n as i32);
    }
    match j.get("extent").and_then(|e| e.as_array()) {
        Some(e) if e.len() == 2 => {
            let (a, b) = (e[0].as_f64().unwrap_or(0.0) as i32, e[1].as_f64().unwrap_or(0.0) as i32);
            (a.min(b), a.max(b))
        }
        _ => default,
    }
}

impl PackFeat {
    /// 生成ルールが無ければ None
    pub fn load(seed: i64, blocks: &Blocks, air: u32) -> Option<PackFeat> {
        let mut rules = vec![];
        let mut skipped = vec![];
        for (name, r, kind, body) in crate::game::bp::feature::all() {
            let feat = match kind.as_str() {
                "minecraft:ore_feature" => {
                    let rr: Vec<(u32, Vec<u32>)> = body["replace_rules"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|x| {
                            let b = block_of(blocks, &x["places_block"])?;
                            let mut may: Vec<u32> = names(&x["may_replace"]).iter().flat_map(|n| all_of(blocks, n)).collect();
                            may.sort_unstable();
                            Some((b, may))
                        })
                        .collect();
                    if rr.is_empty() {
                        skipped.push(name.clone());
                        continue;
                    }
                    Feat::Ore { count: body["count"].as_u64().unwrap_or(8) as u32, rules: rr }
                }
                "minecraft:single_block_feature" => {
                    let Some(block) = block_of(blocks, &body["places_block"]) else {
                        skipped.push(name.clone());
                        continue;
                    };
                    let mut bottom: Vec<u32> = names(&body["may_attach_to"]["bottom"]).iter().flat_map(|n| all_of(blocks, n)).collect();
                    bottom.sort_unstable();
                    let mut replace: Vec<u32> = names(&body["may_replace"]).iter().flat_map(|n| all_of(blocks, n)).collect();
                    replace.sort_unstable();
                    Feat::Single { block, bottom, replace }
                }
                _ => {
                    skipped.push(name.clone());
                    continue;
                }
            };
            let d = &r["distribution"];
            let y = match &d["y"] {
                J::String(s) if s.contains("heightmap") => None,
                J::String(_) => {
                    skipped.push(name.clone());
                    continue;
                }
                other => Some(extent(other, (0, 0))),
            };
            let scatter = d.get("scatter_chance").and_then(|s| {
                if let Some(p) = s.as_f64() {
                    return Some(((p * 100.0) as u32, 10000));
                }
                Some((s["numerator"].as_u64()? as u32, s["denominator"].as_u64()?.max(1) as u32))
            });
            rules.push(Rule {
                key: fnv(name),
                pass: match r["conditions"]["placement_pass"].as_str() {
                    Some("underground_pass") => 0,
                    Some("after_surface_pass") => 2,
                    _ => 1,
                },
                filter: r["conditions"].get("minecraft:biome_filter").map(filter_of).unwrap_or(Filter::True),
                iterations: d["iterations"].as_f64().unwrap_or(1.0).max(0.0) as u32,
                scatter,
                x: extent(&d["x"], (0, 15)),
                z: extent(&d["z"], (0, 15)),
                y,
                feat,
            });
        }
        if !skipped.is_empty() {
            eprintln!("地形生成: 作れない生成ルール {} 個: {}", skipped.len(), skipped.join("・"));
        }
        if rules.is_empty() {
            return None;
        }
        rules.sort_by_key(|r| (r.pass, r.key));
        let mut soft: Vec<u32> = ["snow_layer", "short_grass", "fern"].iter().flat_map(|n| all_of(blocks, n)).collect();
        soft.sort_unstable();
        Some(PackFeat { seed, rules, air, soft })
    }

    pub fn len(&self) -> usize {
        self.rules.len()
    }

    /// 仕上げたチャンクに当てる。biome(x, z, y の番号) はそこの統合版のバイオームの番号
    /// painted(x, z, y の番号) は独自バイオームの地表に塗った所（鉱石は置き換えず、その上には置かない）
    pub fn apply(&self, g: &Generated, subs: &mut Subs, biome: &dyn Fn(usize, usize, usize) -> u32, painted: &dyn Fn(usize, usize, usize) -> bool) {
        let h = g.height as usize;
        let min_sub = g.min_y >> 4;
        let mut at: Vec<Option<usize>> = vec![None; h / 16];
        for (i, s) in subs.iter().enumerate() {
            if let Some(a) = at.get_mut((s.0 as i32 - min_sub) as usize) {
                *a = Some(i);
            }
        }
        // バイオームの番号 → ルールの条件の答え（1 チャンクの中のバイオームは少ない）
        let mut memo: Vec<(u32, Vec<bool>)> = vec![];
        let mut ok = |ri: usize, b: u32, rules: &[Rule]| -> bool {
            let i = match memo.iter().position(|m| m.0 == b) {
                Some(i) => i,
                None => {
                    let tags = crate::game::mobs::spawn::tags_of(b).unwrap_or(&[]);
                    memo.push((b, rules.iter().map(|r| pass(&r.filter, tags)).collect()));
                    memo.len() - 1
                }
            };
            memo[i].1[ri]
        };
        let air = self.air;
        let mut added = false;
        for (ri, r) in self.rules.iter().enumerate() {
            let reach = if matches!(r.feat, Feat::Ore { .. }) { 1 } else { 0 };
            for dcx in -reach..=reach {
                for dcz in -reach..=reach {
                    let (scx, scz) = (g.cx + dcx, g.cz + dcz);
                    let mut rng = Rng((self.seed as u64) ^ r.key ^ (scx as i64 as u64).wrapping_mul(0x2f0b4a12a9d3c5e7) ^ (scz as i64 as u64).wrapping_mul(0x8a5cd789635d2dff));
                    rng.next();
                    if let Some((n, d)) = r.scatter {
                        if rng.next() % d as u64 >= n as u64 {
                            continue;
                        }
                    }
                    for _ in 0..r.iterations {
                        // こちらのチャンクから見た位置（隣から始まる物は 0..15 の外）
                        let x = r_range(&mut rng, r.x) + dcx * 16;
                        let z = r_range(&mut rng, r.z) + dcz * 16;
                        let (cx, cz) = (x.clamp(0, 15) as usize, z.clamp(0, 15) as usize);
                        let y = match r.y {
                            Some(e) => r_range(&mut rng, e),
                            None => g.heights[cx * 16 + cz] as i32,
                        };
                        let yi = (y - g.min_y).clamp(0, h as i32 - 1) as usize;
                        match &r.feat {
                            Feat::Ore { count, rules } => {
                                // 乱数は条件に関わらず同じ数だけ引く（隣のチャンクと並びを合わせる）
                                let blob = Blob::new(&mut rng, x as f64 + 0.5, y as f64 + 0.5, z as f64 + 0.5, *count);
                                if !ok(ri, biome(cx, cz, yi), &self.rules) || !blob.touches() {
                                    continue;
                                }
                                blob.each(|bx, by, bz| {
                                    let yy = by - g.min_y;
                                    if !(0..16).contains(&bx) || !(0..16).contains(&bz) || yy < 0 || yy >= h as i32 {
                                        return;
                                    }
                                    if painted(bx as usize, bz as usize, yy as usize) {
                                        return;
                                    }
                                    let Some(si) = at[yy as usize / 16] else { return };
                                    let i = ((bx as usize) << 8) | ((bz as usize) << 4) | (yy as usize & 15);
                                    let cur = subs[si].1[i];
                                    if let Some((b, _)) = rules.iter().find(|(_, may)| may.binary_search(&cur).is_ok()) {
                                        subs[si].1[i] = *b;
                                    }
                                });
                            }
                            Feat::Single { block, bottom, replace } => {
                                if !(0..16).contains(&x) || !(0..16).contains(&z) || y - g.min_y < 1 || y - g.min_y >= h as i32 {
                                    continue;
                                }
                                if !ok(ri, biome(cx, cz, yi), &self.rules) {
                                    continue;
                                }
                                let cell = |subs: &Subs, yy: usize| at[yy / 16].map(|si| subs[si].1[(cx << 8) | (cz << 4) | (yy & 15)]).unwrap_or(air);
                                // 雪の層・草がいちばん上なら、それをどけて置く
                                let mut yi = yi;
                                let mut here = cell(subs, yi);
                                if yi >= 2 && self.soft.binary_search(&cell(subs, yi - 1)).is_ok() {
                                    yi -= 1;
                                    here = air;
                                }
                                let free = if replace.is_empty() { here == air } else { replace.binary_search(&here).is_ok() };
                                if !free || painted(cx, cz, yi - 1) || (!bottom.is_empty() && bottom.binary_search(&cell(subs, yi - 1)).is_err()) {
                                    continue;
                                }
                                let si = match at[yi / 16] {
                                    Some(si) => si,
                                    None => {
                                        subs.push(((min_sub + (yi / 16) as i32) as i8, vec![air; 4096], None));
                                        at[yi / 16] = Some(subs.len() - 1);
                                        added = true;
                                        subs.len() - 1
                                    }
                                };
                                subs[si].1[(cx << 8) | (cz << 4) | (yi & 15)] = *block;
                            }
                        }
                    }
                }
            }
        }
        if added {
            subs.sort_by_key(|s| s.0);
        }
    }
}

fn r_range(rng: &mut Rng, e: (i32, i32)) -> i32 {
    rng.range(e.0, e.1)
}

/// 鉱石のかたまり: 斜めの線の上に玉を並べ、線に近い所から決まった数だけ取る。チャンクの中の位置で持つ。
///
/// 数はBDS 1.26.x の実物のワールド（300 チャンク）に合わせた: かたまり 1 つの個数は count 5 で 2.7・7 で 4.1・9 で 5.2
/// （岩でない所に当たって減った後の数）。岩の中なら count × 0.8 − 0.55 個ほどになるように取る（count 5 から）。
struct Blob {
    cells: Vec<[i32; 3]>,
}

impl Blob {
    fn new(rng: &mut Rng, x: f64, y: f64, z: f64, count: u32) -> Blob {
        let n = count.max(1) as f64;
        let ang = rng.f() * std::f64::consts::PI;
        let (sx, sz) = (ang.sin() * n / 8.0, ang.cos() * n / 8.0);
        let y0 = y + rng.range(-2, 0) as f64;
        let y1 = y + rng.range(-2, 0) as f64;
        // 取る数（小数は確率で切り上げる）
        // 玉の少ない物は急に減る（実物: count 3 で 0.4 個・4 で 1.5〜1.9 個）
        let want = match count {
            0..=2 => 0.0,
            3 => 0.45,
            4 => 2.0,
            _ => n * 0.8 - 0.55,
        };
        let take = want.floor() as usize + (rng.f() < want.fract()) as usize;
        let mut balls: Vec<[f64; 4]> = Vec::with_capacity(count as usize);
        for i in 0..count.max(1) {
            let t = i as f64 / n;
            let r = (((std::f64::consts::PI * t).sin() + 1.0) * rng.f() * n / 12.0 + 1.6) / 2.0;
            balls.push([x + sx - 2.0 * sx * t, y0 + (y1 - y0) * t, z + sz - 2.0 * sz * t, r]);
        }
        // 玉に入るマスを、玉の中心からの近さ（半径で割った距離）の順に並べる
        let mut all: Vec<(f64, [i32; 3])> = vec![];
        for b in &balls {
            let r = b[3];
            for cx in (b[0] - r).floor() as i32..=(b[0] + r).floor() as i32 {
                for cy in (b[1] - r).floor() as i32..=(b[1] + r).floor() as i32 {
                    for cz in (b[2] - r).floor() as i32..=(b[2] + r).floor() as i32 {
                        let c = [cx as f64 + 0.5, cy as f64 + 0.5, cz as f64 + 0.5];
                        let d = ((c[0] - b[0]) / r).powi(2) + ((c[1] - b[1]) / r).powi(2) + ((c[2] - b[2]) / r).powi(2);
                        if d < 1.0 {
                            match all.iter_mut().find(|a| a.1 == [cx, cy, cz]) {
                                Some(a) => a.0 = a.0.min(d),
                                None => all.push((d, [cx, cy, cz])),
                            }
                        }
                    }
                }
            }
        }
        all.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap().then(a.1.cmp(&b.1)));
        all.truncate(take);
        Blob { cells: all.into_iter().map(|a| a.1).collect() }
    }

    /// こちらのチャンク（x・z が 0..16）にかかるか
    fn touches(&self) -> bool {
        self.cells.iter().any(|c| (0..16).contains(&c[0]) && (0..16).contains(&c[2]))
    }

    fn each(&self, mut f: impl FnMut(i32, i32, i32)) {
        for c in &self.cells {
            f(c[0], c[1], c[2]);
        }
    }
}
