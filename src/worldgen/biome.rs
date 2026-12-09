//! 多重ノイズのバイオーム: 気候 6 つ（温度・湿度・大陸性・浸食・深さ・奇妙さ）の値に、いちばん近い範囲のバイオームを選ぶ。
//! 範囲は Java 版のデータ生成の報告（biome_parameters/overworld.json）から。

use serde_json::Value;

mod tie;
pub use tie::TIE;

/// 気候の値（Java の Climate.quantizeCoord と同じく 10000 倍の整数）
pub fn q(v: f64) -> i64 {
    ((v as f32) * 10000.0f32) as i64
}

#[derive(Clone, Debug)]
pub struct Entry {
    /// [温度, 湿度, 大陸性, 浸食, 深さ, 奇妙さ] の (min, max)
    pub r: [(i64, i64); 6],
    pub offset: i64,
    pub biome: u16,
}

pub struct BiomeList {
    pub entries: Vec<Entry>,
    /// 深さの範囲の種類と、各項目がどれか
    depth_groups: Vec<(i64, i64)>,
    group_of: Vec<u8>,
    /// バイオームの名前（Java の名前、minecraft: を取ったもの）
    pub names: Vec<String>,
    /// Java の R 木の葉の順（同点のときに使う。tie.rs）
    rank: std::sync::OnceLock<Vec<u32>>,
    /// 深さの範囲ごとの索引（nearest）
    idx: std::sync::OnceLock<Vec<Idx>>,
}

/// 深さ以外（温度・湿度・大陸性・浸食・奇妙さ + offset）で、いちばん近い項目を探すための木（深さの範囲ごとに 1 本）。
/// 項目は 7,000 個以上あり、全部を見ると地形生成の時間の半分をここで使っていた（12/9 に採った: column 31%・column_leaves 13%）。
/// 箱（その枝の項目の範囲をまとめたもの）までの近さが、いま分かっている一番より遠い枝は見ない。結果は全部を見るのと同じ。
struct Idx {
    nodes: Vec<KNode>,
    /// 葉の中身（項目の番号）
    ord: Vec<u32>,
}

struct KNode {
    lo: [i64; 5],
    hi: [i64; 5],
    /// この枝の項目の offset² のいちばん小さいもの
    off2: i64,
    /// 葉: ord の始まりと個数・枝: 子 2 つの番号
    a: u32,
    b: u32,
    leaf: bool,
}

/// 項目の範囲の並び（r）のうち、深さ（4）以外
const DIMS: [usize; 5] = [0, 1, 2, 3, 5];
const LEAF_MAX: usize = 8;

impl Idx {
    fn build(entries: &[Entry], mut items: Vec<u32>) -> Idx {
        let mut idx = Idx { nodes: vec![], ord: vec![] };
        if !items.is_empty() {
            idx.node(entries, &mut items);
        }
        idx
    }

    fn node(&mut self, entries: &[Entry], items: &mut [u32]) -> u32 {
        let (mut lo, mut hi, mut off2) = ([i64::MAX; 5], [i64::MIN; 5], i64::MAX);
        for &i in items.iter() {
            let e = &entries[i as usize];
            for (k, &d) in DIMS.iter().enumerate() {
                lo[k] = lo[k].min(e.r[d].0);
                hi[k] = hi[k].max(e.r[d].1);
            }
            off2 = off2.min(e.offset * e.offset);
        }
        let me = self.nodes.len() as u32;
        self.nodes.push(KNode { lo, hi, off2, a: 0, b: 0, leaf: true });
        if items.len() <= LEAF_MAX {
            items.sort_unstable();
            let a = self.ord.len() as u32;
            self.ord.extend_from_slice(items);
            self.nodes[me as usize].a = a;
            self.nodes[me as usize].b = items.len() as u32;
            return me;
        }
        // まん中（範囲の中心）がいちばん散らばっている向きで半分に分ける
        let center = |i: u32, d: usize| entries[i as usize].r[d].0 + entries[i as usize].r[d].1;
        let d = *DIMS
            .iter()
            .max_by_key(|&&d| {
                let (mn, mx) = items.iter().fold((i64::MAX, i64::MIN), |(mn, mx), &i| (mn.min(center(i, d)), mx.max(center(i, d))));
                mx - mn
            })
            .unwrap();
        items.sort_unstable_by_key(|&i| (center(i, d), i));
        let (l, r) = items.split_at_mut(items.len() / 2);
        let a = self.node(entries, l);
        let b = self.node(entries, r);
        let n = &mut self.nodes[me as usize];
        (n.a, n.b, n.leaf) = (a, b, false);
        me
    }

    #[inline]
    fn bound(&self, n: u32, c: &[i64; 5]) -> i64 {
        let n = &self.nodes[n as usize];
        let mut t = n.off2;
        for k in 0..5 {
            let x = dist((n.lo[k], n.hi[k]), c[k]);
            t += x * x;
        }
        t
    }

    /// (いちばん近い近さ, その項目のうち番号のいちばん小さいもの, 同じ近さの項目の数)。項目が無ければ (i64::MAX, u32::MAX, 0)
    fn nearest(&self, entries: &[Entry], c: &[i64; 5]) -> (i64, u32, u32) {
        let mut best = (i64::MAX, u32::MAX, 0u32);
        if self.nodes.is_empty() {
            return best;
        }
        let mut stack = [(0u32, 0i64); 64];
        let mut top = 1;
        stack[0] = (0, self.bound(0, c));
        while top > 0 {
            top -= 1;
            let (n, bnd) = stack[top];
            if bnd > best.0 {
                continue;
            }
            let node = &self.nodes[n as usize];
            if node.leaf {
                for &i in &self.ord[node.a as usize..(node.a + node.b) as usize] {
                    let e = &entries[i as usize];
                    let mut part = e.offset * e.offset;
                    for (k, &d) in DIMS.iter().enumerate() {
                        let x = dist(e.r[d], c[k]);
                        part += x * x;
                    }
                    if part < best.0 {
                        best = (part, i, 1);
                    } else if part == best.0 {
                        best.1 = best.1.min(i);
                        best.2 += 1;
                    }
                }
                continue;
            }
            // 近いほうを先に見る（遠いほうを先に積む）
            let (ba, bb) = (self.bound(node.a, c), self.bound(node.b, c));
            let (near, far) = if ba <= bb { ((node.a, ba), (node.b, bb)) } else { ((node.b, bb), (node.a, ba)) };
            if far.1 <= best.0 {
                stack[top] = far;
                top += 1;
            }
            if near.1 <= best.0 {
                stack[top] = near;
                top += 1;
            }
        }
        best
    }
}

#[inline]
fn dist(r: (i64, i64), v: i64) -> i64 {
    let l = v - r.1;
    let m = r.0 - v;
    if l > 0 { l } else { m.max(0) }
}

impl BiomeList {
    /// 名前だけの表（エンド: TheEndBiomeSource で選ぶので範囲は無い）
    pub fn named(names: &[&str]) -> Self {
        Self { entries: vec![], depth_groups: vec![], group_of: vec![], names: names.iter().map(|n| n.to_string()).collect(), rank: Default::default(), idx: Default::default() }
    }

    pub fn load(list: &[Value]) -> Self {
        let mut names: Vec<String> = vec![];
        let mut entries = vec![];
        for e in list {
            let name = e["biome"].as_str().unwrap().trim_start_matches("minecraft:").to_string();
            let id = match names.iter().position(|n| *n == name) {
                Some(i) => i,
                None => {
                    names.push(name);
                    names.len() - 1
                }
            } as u16;
            let p = &e["parameters"];
            let rng = |k: &str| -> (i64, i64) {
                match &p[k] {
                    Value::Array(a) => (q(a[0].as_f64().unwrap()), q(a[1].as_f64().unwrap())),
                    v => {
                        let x = q(v.as_f64().unwrap());
                        (x, x)
                    }
                }
            };
            entries.push(Entry {
                r: [rng("temperature"), rng("humidity"), rng("continentalness"), rng("erosion"), rng("depth"), rng("weirdness")],
                offset: q(p["offset"].as_f64().unwrap()),
                biome: id,
            });
        }
        let mut depth_groups: Vec<(i64, i64)> = vec![];
        let mut group_of = vec![];
        for e in &entries {
            let g = match depth_groups.iter().position(|g| *g == e.r[4]) {
                Some(g) => g,
                None => {
                    depth_groups.push(e.r[4]);
                    depth_groups.len() - 1
                }
            };
            group_of.push(g as u8);
        }
        Self { entries, depth_groups, group_of, names, rank: Default::default(), idx: Default::default() }
    }

    fn index(&self) -> &[Idx] {
        self.idx.get_or_init(|| {
            (0..self.depth_groups.len())
                .map(|g| Idx::build(&self.entries, (0..self.entries.len() as u32).filter(|&i| self.group_of[i as usize] as usize == g).collect()))
                .collect()
        })
    }

    /// 深さの範囲ごとの (深さ以外の近さのいちばん近いもの, その項目のうち番号の小さいもの, 同じ近さの項目の数)
    pub(super) fn group_best(&self, climate: &[i64; 5], out: &mut Vec<(i64, u32, u32)>) {
        out.clear();
        out.extend(self.index().iter().map(|ix| ix.nearest(&self.entries, climate)));
    }

    /// group_best と同じものを、全部の項目を見て出す（索引の答え合わせ用）
    #[cfg(test)]
    fn group_best_linear(&self, climate: &[i64; 5]) -> Vec<(i64, u32, u32)> {
        let mut out = vec![(i64::MAX, u32::MAX, 0u32); self.depth_groups.len()];
        for (i, e) in self.entries.iter().enumerate() {
            let mut part = e.offset * e.offset;
            for (k, &d) in DIMS.iter().enumerate() {
                let x = dist(e.r[d], climate[k]);
                part += x * x;
            }
            let g = &mut out[self.group_of[i] as usize];
            if part < g.0 {
                *g = (part, i as u32, 1);
            } else if part == g.0 {
                g.2 += 1;
            }
        }
        out
    }

    pub fn id_of(&self, name: &str) -> Option<u16> {
        self.names.iter().position(|n| n == name).map(|i| i as u16)
    }

    /// 1 本の柱（深さ以外が同じ）の、深さごとのバイオームを選ぶ。
    /// climate = [温度, 湿度, 大陸性, 浸食, 奇妙さ]、depths = 各高さの深さ。out に入れる。
    pub fn column(&self, climate: [i64; 5], depths: &[i64], out: &mut Vec<u16>, scratch: &mut Vec<(i64, u32)>) {
        // 深さの範囲は数種類しかない。範囲ごとに、深さ以外の近さがいちばん近いもの（同じなら番号の小さいもの）を選んでおき、
        // 高さごとに「その近さ + 深さの近さ」の小さい範囲を選ぶ（全部を見るのと同じ結果）
        let groups = &self.depth_groups;
        scratch.clear();
        scratch.extend(self.index().iter().map(|ix| {
            let (part, i, _) = ix.nearest(&self.entries, &climate);
            (part, i)
        }));
        out.clear();
        for &d in depths {
            let mut best = i64::MAX;
            let mut bi = u32::MAX;
            for (g, &(part, i)) in scratch.iter().enumerate() {
                if part == i64::MAX {
                    continue;
                }
                let dd = dist(groups[g], d);
                let t = part + dd * dd;
                if t < best || (t == best && i < bi) {
                    best = t;
                    bi = i;
                }
            }
            out.push(self.entries[bi as usize].biome);
        }
    }
}

/// Java のバイオーム名 → 統合版の名前
pub fn bedrock_name(java: &str) -> &str {
    match java {
        "badlands" => "mesa",
        "dark_forest" => "roofed_forest",
        "eroded_badlands" => "mesa_bryce",
        "ice_spikes" => "ice_plains_spikes",
        "mushroom_fields" => "mushroom_island",
        "old_growth_birch_forest" => "birch_forest_mutated",
        "old_growth_pine_taiga" => "mega_taiga",
        "old_growth_spruce_taiga" => "redwood_taiga_mutated",
        "snowy_beach" => "cold_beach",
        "snowy_plains" => "ice_plains",
        "snowy_taiga" => "cold_taiga",
        "sparse_jungle" => "jungle_edge",
        "stony_shore" => "stone_beach",
        "swamp" => "swampland",
        "windswept_forest" => "extreme_hills_plus_trees",
        "windswept_gravelly_hills" => "extreme_hills_mutated",
        "windswept_hills" => "extreme_hills",
        "windswept_savanna" => "savanna_mutated",
        "wooded_badlands" => "mesa_plateau_stone",
        "nether_wastes" => "hell",
        "soul_sand_valley" => "soulsand_valley",
        "the_end" | "end_highlands" | "end_midlands" | "small_end_islands" | "end_barrens" => "the_end",
        other => other,
    }
}

#[cfg(test)]
mod idx_tests {
    use super::*;

    fn rnd(s: &mut u64) -> u64 {
        *s ^= *s << 13;
        *s ^= *s >> 7;
        *s ^= *s << 17;
        *s
    }

    fn check(list: &BiomeList, seed: u64, n: usize) {
        let mut s = seed;
        let mut got = vec![];
        // 範囲の端の値（同点が出やすい）も混ぜる
        let edges: Vec<i64> = list.entries.iter().flat_map(|e| DIMS.iter().flat_map(move |&d| [e.r[d].0, e.r[d].1])).collect();
        for q in 0..n {
            let mut c = [0i64; 5];
            for v in c.iter_mut() {
                *v = if q % 3 == 0 && !edges.is_empty() { edges[(rnd(&mut s) % edges.len() as u64) as usize] } else { (rnd(&mut s) % 30001) as i64 - 15000 };
            }
            list.group_best(&c, &mut got);
            assert_eq!(got, list.group_best_linear(&c), "気候 {c:?}");
        }
    }

    /// 作った表（同じ範囲・重なる範囲・同点が多い）で、索引と総当たりが同じ
    #[test]
    fn index_matches_linear_synthetic() {
        let mut s = 0x9e3779b97f4a7c15u64;
        let mut entries = vec![];
        for i in 0..3000 {
            let mut r = [(0i64, 0i64); 6];
            for (d, x) in r.iter_mut().enumerate() {
                let a = (rnd(&mut s) % 13) as i64 * 2500 - 15000;
                let w = (rnd(&mut s) % 4) as i64 * 2500;
                *x = if d == 4 { [(0, 0), (10000, 10000), (2000, 9000), (11000, 11000)][i % 4] } else { (a, a + w) };
            }
            entries.push(Entry { r, offset: (rnd(&mut s) % 3) as i64 * 500, biome: (i % 60) as u16 });
        }
        let mut depth_groups: Vec<(i64, i64)> = vec![];
        let group_of = entries.iter().map(|e| match depth_groups.iter().position(|g| *g == e.r[4]) { Some(g) => g as u8, None => { depth_groups.push(e.r[4]); (depth_groups.len() - 1) as u8 } }).collect();
        let list = BiomeList { entries, depth_groups, group_of, names: vec![], rank: Default::default(), idx: Default::default() };
        check(&list, 1, 6000);
    }

    /// 本物の表（data の worldgen.json.gz）で、索引と総当たりが同じ
    #[test]
    fn index_matches_linear_vanilla() {
        let data = crate::worldgen::data();
        let mut n = 0;
        for (_, v) in data["biome_parameters"].as_object().unwrap() {
            let Some(a) = v.as_array() else { continue };
            let list = BiomeList::load(a);
            n += list.entries.len();
            check(&list, 7, 3000);
            // column（番号のいちばん小さいもの）も同じ
            let (mut out, mut sc) = (vec![], vec![]);
            list.column([1234, -5678, 300, -2500, 4000], &[0, 5000, 10000, 11000, -3000], &mut out, &mut sc);
            let lin = list.group_best_linear(&[1234, -5678, 300, -2500, 4000]);
            assert_eq!(sc, lin.iter().map(|x| (x.0, x.1)).collect::<Vec<_>>());
        }
        assert!(n > 1000, "表が読めていない（{n} 個）");
    }
}
