//! 行動パックの生成ルール（feature_rules）を、作ったチャンクに当てる: 鉱石のかたまり（minecraft:ore_feature）と、
//! 地表に 1 つ置く物（minecraft:single_block_feature。野生の作物など）。
//!
//! BDS の乱数の並びは分からないので、場所は合わない。数を合わせる（12/11 BDS の実物のワールド 300 チャンクと比べた。karo-worldgen compare）。
//! - ルールごとに、チャンクと名前から作った乱数で iterations 回、x・y・z を引いて置く（scatter_chance は 1 チャンクに 1 回引く）。
//! - バイオームの条件（has_biome_tag・any_of・all_of）は、置く場所のバイオームのタグで見る（独自バイオームの置き換えのあと）。
//! - 鉱石のかたまりは、斜めの線に沿って玉を並べた形（Blob。Java 版の OreFeature と同じ作り）。隣のチャンクから始まったかたまりの、
//!   こちらへはみ出した分も置く（隣のチャンクの乱数を同じ並びで引き直す。条件を見る場所だけ、こちらのチャンクのいちばん近い柱で代える）。
//! - x・y・z の範囲（extent）の上の端は含まない（BDS 1.26.70.3 で、どのルールの鉱石も上の端の高さには 1 つも出ない）。
//! - 地上・ネザー・エンドのどれにも当てる。どの次元に出るかは、バイオームの条件だけで決まる（ルールに次元の欄は無い。
//!   BDS 1.26.70.3 で、ネザー・エンドのタグを条件にしたルールの鉱石がそこに出るのを確かめた）。12/23 までは地上だけに当てていて、
//!   ネザー・エンドにだけ出る鉱石が、KDS の作ったチャンクに 1 つも無かった。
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

/// 引く範囲（両端を含む形で返す）。"extent": [a, b] の b は含まない。
/// BDS 1.26.70.3 で地上の鉱石 24 種類を 702 チャンク数えた: 上の端（b）の高さには 1 つも無く、かたまりは引いた高さの 3 段下から同じ高さまで
/// （下の端はどれも a − 3、上の端はどれも b − 1）
fn extent(j: &J, default: (i32, i32)) -> (i32, i32) {
    if let Some(n) = j.as_i64() {
        return (n as i32, n as i32);
    }
    match j.get("extent").and_then(|e| e.as_array()) {
        Some(e) if e.len() == 2 => {
            let (a, b) = (e[0].as_f64().unwrap_or(0.0) as i32, e[1].as_f64().unwrap_or(0.0) as i32);
            let (a, b) = (a.min(b), a.max(b));
            (a, (b - 1).max(a))
        }
        _ => default,
    }
}

impl PackFeat {
    /// 生成ルールが無ければ None。only はその次元に出るバイオームの番号（あれば、どれにも当たらないルールを先に外す。
    /// ネザー・エンドは数十〜百を超えるルールのうち 1〜2 個しか当たらないので、チャンクごとに空回りさせない）
    pub fn load(seed: i64, blocks: &Blocks, air: u32, only: Option<&[u32]>) -> Option<PackFeat> {
        Self::from_defs(crate::game::bp::feature::all(), seed, blocks, air, only)
    }

    pub(crate) fn from_defs(defs: &[crate::game::bp::feature::Def], seed: i64, blocks: &Blocks, air: u32, only: Option<&[u32]>) -> Option<PackFeat> {
        let mut rules = vec![];
        let mut skipped = vec![];
        for (name, r, kind, body) in defs {
            let filter = r["conditions"].get("minecraft:biome_filter").map(filter_of).unwrap_or(Filter::True);
            if only.is_some_and(|ids| !ids.iter().any(|&b| pass(&filter, crate::game::mobs::spawn::tags_of(b).unwrap_or(&[])))) {
                continue;
            }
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
                filter,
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
            let (block, bottom, replace) = match &r.feat {
                Feat::Ore { count, rules } => {
                    self.each_ore(r, *count, g.cx, g.cz, &|x, z| g.heights[x * 16 + z] as i32, &mut |x, y, z| ok(ri, biome(x, z, (y - g.min_y).clamp(0, h as i32 - 1) as usize), &self.rules), &mut |bx, by, bz| {
                        let yy = by - g.min_y;
                        if yy < 0 || yy >= h as i32 || painted(bx, bz, yy as usize) {
                            return;
                        }
                        let Some(si) = at[yy as usize / 16] else { return };
                        let i = (bx << 8) | (bz << 4) | (yy as usize & 15);
                        if let Some(b) = replaced(rules, subs[si].1[i]) {
                            subs[si].1[i] = b;
                        }
                    });
                    continue;
                }
                Feat::Single { block, bottom, replace } => (block, bottom, replace),
            };
            let mut rng = self.rng_of(r, g.cx, g.cz);
            if !scatter_hit(&mut rng, r.scatter) {
                continue;
            }
            for _ in 0..r.iterations {
                let (x, z) = (r_range(&mut rng, r.x), r_range(&mut rng, r.z));
                let (cx, cz) = (x.clamp(0, 15) as usize, z.clamp(0, 15) as usize);
                let y = match r.y {
                    Some(e) => r_range(&mut rng, e),
                    None => g.heights[cx * 16 + cz] as i32,
                };
                let yi = (y - g.min_y).clamp(0, h as i32 - 1) as usize;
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
        if added {
            subs.sort_by_key(|s| s.0);
        }
    }

    /// できているチャンクへ鉱石をあとから足すときの、置く所と物（world/backfill.rs）。apply と同じ計算なので、新しく作るときと同じ場所になる。
    /// cur(x, y, z) は今のブロック（読めなければ None）、biome(x, y, z) はそこのバイオームの番号。x・z は 0..16、y は世界の高さ。
    /// 地表の高さから決めるルール（q.heightmap）は、地形が変わっているので当てない
    pub fn ores_at(&self, cx: i32, cz: i32, biome: &dyn Fn(usize, i32, usize) -> u32, cur: &dyn Fn(usize, i32, usize) -> Option<u32>) -> Vec<(usize, i32, usize, u32)> {
        let mut out: Vec<(usize, i32, usize, u32)> = vec![];
        for r in &self.rules {
            let Feat::Ore { count, rules } = &r.feat else { continue };
            if r.y.is_none() {
                continue;
            }
            let ok = &mut |x, y, z| pass(&r.filter, crate::game::mobs::spawn::tags_of(biome(x, y, z)).unwrap_or(&[]));
            self.each_ore(r, *count, cx, cz, &|_, _| 0, ok, &mut |x, y, z| {
                if out.iter().any(|o| (o.0, o.1, o.2) == (x, y, z)) {
                    return;
                }
                if let Some(b) = cur(x, y, z).and_then(|c| replaced(rules, c)) {
                    out.push((x, y, z, b));
                }
            });
        }
        out
    }

    /// 鉱石のルールが置くブロック（あとから足した鉱石の隣も、自然の地形として扱う）
    pub fn ore_blocks(&self) -> Vec<u32> {
        self.rules.iter().filter_map(|r| if let Feat::Ore { rules, .. } = &r.feat { Some(rules) } else { None }).flatten().map(|(b, _)| *b).collect()
    }

    fn rng_of(&self, r: &Rule, cx: i32, cz: i32) -> Rng {
        let mut rng = Rng((self.seed as u64) ^ r.key ^ (cx as i64 as u64).wrapping_mul(0x2f0b4a12a9d3c5e7) ^ (cz as i64 as u64).wrapping_mul(0x8a5cd789635d2dff));
        rng.next();
        rng
    }

    /// 1 つのルールの鉱石のかたまりのうち、チャンク (cx, cz) に入るマスを順に put(x, y, z) へ渡す（x・z は 0..16、y は世界の高さ）。
    /// まわり 3×3 のチャンクから始まる分を、それぞれのチャンクの乱数で引き直すので、境目でかたまりが切れない。
    /// ok(x, y, z) は始まりの場所の条件（隣から始まる物は、こちらのいちばん近い柱）
    #[allow(clippy::too_many_arguments)]
    fn each_ore(&self, r: &Rule, count: u32, cx: i32, cz: i32, top: &dyn Fn(usize, usize) -> i32, ok: &mut dyn FnMut(usize, i32, usize) -> bool, put: &mut dyn FnMut(usize, i32, usize)) {
        let reach = Blob::reach(count);
        for dcx in -1..=1 {
            for dcz in -1..=1 {
                let mut rng = self.rng_of(r, cx + dcx, cz + dcz);
                if !scatter_hit(&mut rng, r.scatter) {
                    continue;
                }
                for _ in 0..r.iterations {
                    // こちらのチャンクから見た位置（隣から始まる物は 0..15 の外）。BDS は東と南へ 8 ずらした 16×16 の中に始める
                    let x = r_range(&mut rng, r.x) + 8 + dcx * 16;
                    let z = r_range(&mut rng, r.z) + 8 + dcz * 16;
                    let (nx, nz) = (x.clamp(0, 15) as usize, z.clamp(0, 15) as usize);
                    let y = match r.y {
                        Some(e) => r_range(&mut rng, e),
                        None => top(nx, nz),
                    };
                    // 形の乱数は別に持つ（使わないかたまりも 1 回だけ引けば、隣のチャンクと並びが合う）
                    let mut own = Rng(rng.next());
                    if x + reach < 0 || x - reach > 15 || z + reach < 0 || z - reach > 15 || !ok(nx, y, nz) {
                        continue;
                    }
                    Blob::new(&mut own, x, y, z, count).each(|bx, by, bz| {
                        if (0..16).contains(&bx) && (0..16).contains(&bz) {
                            put(bx as usize, by, bz as usize);
                        }
                    });
                }
            }
        }
    }
}

/// 置き換えてよいブロックなら、置くブロック
fn replaced(rules: &[(u32, Vec<u32>)], cur: u32) -> Option<u32> {
    rules.iter().find(|(_, may)| may.binary_search(&cur).is_ok()).map(|(b, _)| *b)
}

/// scatter_chance は 1 チャンクに 1 回引く（BDS 1.26.70.3 で確かめた: 2/5・4 回のルールで、8 ずらした 16×16 ごとに数えると、
/// 342 個のうち 60% が 0 個で、残りに 1〜4 個ずつあった）
fn scatter_hit(rng: &mut Rng, s: Option<(u32, u32)>) -> bool {
    s.is_none_or(|(n, d)| rng.next() % (d as u64) < n as u64)
}

fn r_range(rng: &mut Rng, e: (i32, i32)) -> i32 {
    rng.range(e.0, e.1)
}

/// 鉱石のかたまり。斜めの線の上に玉を並べ、中心が玉に入るマスを取る。Java 版の OreFeature（feature.rs の ore）と同じ形。
/// 置いた数は count より多いことも少ないこともある（count 3 は半分以上が 0 個）。
///
/// BDS 1.26.70.3 の ore_feature もこの形: 地上 702 チャンク・24 種類で、岩の中のかたまりの大きさがこの作りの平均
/// （count 3・4・5・7・9・12・40 で 0.46・1.99・3.14・4.96・6.78・11.6・187 マス）と合う。12/23 までは「count × 0.8 − 0.55 マス」に
/// 切りそろえていて、count 12 の鉱石が BDS より 3〜5 割少なく、逆に count 5 などは高さが 1 段上にずれていた。
/// 出典: minecraft.wiki Ore_(feature)（ブロブの作り方）
struct Blob {
    cells: Vec<[i32; 3]>,
}

impl Blob {
    /// 始まりの場所から、x・z でどこまで届くか
    fn reach(count: u32) -> i32 {
        // 線の半分 count/8 + いちばん大きい玉の半径 (2 × count/16 + 1) / 2
        (count as f64 / 8.0 + (count as f64 / 8.0 + 1.0) / 2.0).ceil() as i32 + 1
    }

    fn new(rng: &mut Rng, x: i32, y: i32, z: i32, count: u32) -> Blob {
        let n = count.max(1) as usize;
        let ang = rng.f() * std::f64::consts::PI;
        let g = n as f64 / 8.0;
        let (sx, sz) = (ang.sin() * g, ang.cos() * g);
        let y0 = (y + rng.range(-2, 0)) as f64;
        let y1 = (y + rng.range(-2, 0)) as f64;
        // 玉（x, y, z, 半径）
        let mut balls: Vec<[f64; 4]> = (0..n)
            .map(|i| {
                let t = i as f64 / n as f64;
                let w = rng.f() * n as f64 / 16.0;
                [x as f64 + sx - 2.0 * sx * t, y0 + (y1 - y0) * t, z as f64 + sz - 2.0 * sz * t, (((std::f64::consts::PI * t).sin() + 1.0) * w + 1.0) / 2.0]
            })
            .collect();
        // ほかの玉に丸ごと入る玉は外す
        for i in 0..n {
            for j in i + 1..n {
                let (a, b) = (balls[i], balls[j]);
                if a[3] > 0.0 && b[3] > 0.0 {
                    let d2 = (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f64>();
                    if (a[3] - b[3]).powi(2) > d2 {
                        balls[if a[3] > b[3] { j } else { i }][3] = -1.0;
                    }
                }
            }
        }
        let mut cells: Vec<[i32; 3]> = vec![];
        for b in balls.iter().filter(|b| b[3] > 0.0) {
            let r = b[3];
            let near = |c: i32, k: usize| ((c as f64 + 0.5 - b[k]) / r).powi(2);
            for cx in (b[0] - r).floor() as i32..=(b[0] + r).floor() as i32 {
                for cy in (b[1] - r).floor() as i32..=(b[1] + r).floor() as i32 {
                    for cz in (b[2] - r).floor() as i32..=(b[2] + r).floor() as i32 {
                        if near(cx, 0) + near(cy, 1) + near(cz, 2) < 1.0 {
                            cells.push([cx, cy, cz]);
                        }
                    }
                }
            }
        }
        cells.sort_unstable();
        cells.dedup();
        Blob { cells }
    }

    fn each(&self, mut f: impl FnMut(i32, i32, i32)) {
        for c in &self.cells {
            f(c[0], c[1], c[2]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worldgen::server::{to_parts, vanilla, Server};

    /// そのタグのバイオームに、from を to に置き換えるかたまりを置くルール
    fn def(tag: &str, from: &str, to: &str) -> crate::game::bp::feature::Def {
        (
            format!("test:{tag}_rule"),
            serde_json::json!({
                "conditions": {"placement_pass": "underground_pass", "minecraft:biome_filter": [{"test": "has_biome_tag", "operator": "==", "value": tag}]},
                "distribution": {"iterations": 6, "x": {"distribution": "uniform", "extent": [0, 15]}, "y": {"distribution": "uniform", "extent": [10, 60]}, "z": {"distribution": "uniform", "extent": [0, 15]}}
            }),
            "minecraft:ore_feature".to_string(),
            serde_json::json!({"count": 8, "replace_rules": [{"places_block": to, "may_replace": [from]}]}),
        )
    }

    /// 生成ルールは、バイオームの条件が当たる次元ならどこでも効く（12/23 まで地上だけで、ネザー・エンドにだけ出る鉱石が 1 つも出なかった）
    #[test]
    fn rules_apply_in_nether_and_end() {
        let blocks = Blocks::load();
        let air = blocks.default_of("minecraft:air").unwrap().network_hash;
        let defs = [def("overworld", "stone", "emerald_block"), def("nether", "netherrack", "lapis_block"), def("the_end", "end_stone", "coal_block")];
        for (kind, from, to) in [(1, "minecraft:netherrack", "minecraft:lapis_block"), (2, "minecraft:end_stone", "minecraft:coal_block")] {
            let mut s = vanilla(12345, kind, &blocks, air, air, 1);
            let g = {
                let Server::Vanilla { shared, feats, biome_ids, .. } = &mut s else { panic!() };
                *feats = PackFeat::from_defs(&defs, 12345, &blocks, air, Some(biome_ids));
                assert_eq!(feats.as_ref().map(|f| f.len()), Some(1), "次元 {kind}: 当たるルールだけを持つ");
                shared.generate(1, 1)
            };
            let with = to_parts(&s, &g).0;
            if let Server::Vanilla { feats, .. } = &mut s {
                *feats = None;
            }
            let without = to_parts(&s, &g).0;
            let (from, to) = (blocks.default_of(from).unwrap().network_hash, blocks.default_of(to).unwrap().network_hash);
            let mut n = 0;
            for (a, b) in with.iter().zip(&without) {
                assert_eq!(a.0, b.0);
                for (i, (x, y)) in a.1.iter().zip(&b.1).enumerate() {
                    if x != y {
                        assert_eq!((*x, *y), (to, from), "次元 {kind}: 置き換えてよい物だけを変える");
                        assert!((5..=65).contains(&(a.0 as i32 * 16 + (i as i32 & 15))), "次元 {kind}: 高さの範囲の外");
                        n += 1;
                    }
                }
            }
            assert!(n >= 5, "次元 {kind}: 鉱石が {n} マスしか無い");
        }
    }
}
