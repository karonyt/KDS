//! アンチ X-ray（Paper の engine-mode 1 と同じ考え方）。
//! チャンクを送るとき、6 面すべてが「隠す側の石」（石・深層岩・ネザーラック・土・砂利・ほかの鉱石など、
//! 自然の不透明なブロック）に囲まれた鉱石を、まわりの石（深層岩の鉱石は深層岩・ネザーの鉱石はネザーラック・
//! ほかは石）に置き換えて送る。空気・水・溶岩・透けるブロックに面した鉱石（洞窟から見える物）は隠さない。
//! アドオンの鉱石は、行動パックの生成ルール（minecraft:ore_feature）が置くブロックを自動で足す（12/24。前は設定 karo-anti-xray-blocks に
//! 書いた物だけで、書いていないサーバーでは 1 つも隠れていなかった）。どの石の中に出るか決まっていないので、身代わりは隣のブロックに
//! 合わせる（いつも石にすると、ネザーラックや深層岩の中で石が浮いて見えて、かえって場所が分かる）。
//! 掘って見えるようになったら（隣が変わった）、本当のブロックを送る（game/anticheat/live.rs）。
//! 置き換えはチャンクを送る処理（読み出しのスレッド）で行う。

use crate::data::Blocks;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;

pub struct Xray {
    /// 鉱石 → 代わりに見せるブロック
    pub ore: HashMap<u32, u32>,
    /// 隣にあっても鉱石が見えないブロック
    pub hide: HashSet<u32>,
    /// ore のうち、代わりに見せるブロックを隣に合わせる物（アドオンの鉱石）
    around: HashSet<u32>,
    /// 合わせる隣が無いとき（鉱石に囲まれた所・チャンクの角）: 地上・地上の y 0 より下・ネザー・エンド
    base: [u32; 4],
    bedrock: u32,
}

static XRAY: OnceLock<Option<Xray>> = OnceLock::new();

/// 測った重さ（チャンクの数・かかった ns・隠した数）
pub static STAT_CHUNKS: AtomicU64 = AtomicU64::new(0);
pub static STAT_NS: AtomicU64 = AtomicU64::new(0);
pub static STAT_HIDDEN: AtomicU64 = AtomicU64::new(0);

/// 新しく作ったチャンクの隣で、開いていると分かった鉱石（次元・位置）。game/anticheat/live.rs が少し待ってから知らせる
pub static SEAM: std::sync::Mutex<Vec<(i32, [i32; 3])>> = std::sync::Mutex::new(vec![]);
/// 計測（10 秒ごとの「重さ」の行）: 新しく作ったチャンクの数・境を見た ns・開いていた鉱石・知らせる側（本体の tick）の ns
pub static STAT_SEAM: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

const VANILLA_ORES: &[&str] = &[
    "coal_ore", "iron_ore", "gold_ore", "redstone_ore", "lit_redstone_ore", "lapis_ore", "diamond_ore", "emerald_ore", "copper_ore",
    "deepslate_coal_ore", "deepslate_iron_ore", "deepslate_gold_ore", "deepslate_redstone_ore", "lit_deepslate_redstone_ore",
    "deepslate_lapis_ore", "deepslate_diamond_ore", "deepslate_emerald_ore", "deepslate_copper_ore",
    "nether_gold_ore", "quartz_ore", "ancient_debris",
];

const HIDERS: &[&str] = &[
    "stone", "granite", "diorite", "andesite", "deepslate", "cobbled_deepslate", "tuff", "calcite", "dirt", "coarse_dirt", "rooted_dirt",
    "gravel", "sand", "red_sand", "sandstone", "red_sandstone", "clay", "netherrack", "basalt", "blackstone", "bedrock", "end_stone",
    "cobblestone", "mossy_cobblestone", "smooth_basalt", "soul_sand", "soul_soil", "magma", "grass_block", "mycelium", "podzol",
    "dripstone_block", "infested_stone", "infested_deepslate", "infested_cobblestone", "terracotta", "packed_mud", "mud", "obsidian",
];

fn glob(pat: &str, name: &str) -> bool {
    match pat.split_once('*') {
        None => pat == name,
        Some((a, b)) => name.len() >= a.len() + b.len() && name.starts_with(a) && name.ends_with(b),
    }
}

/// 行動パックの生成ルールが置く鉱石の名前（バニラの名前は VANILLA_ORES で見る）
pub fn placed_ores(defs: &[crate::game::bp::feature::Def]) -> HashSet<String> {
    let mut out = HashSet::new();
    for (_, _, kind, body) in defs {
        if kind != "minecraft:ore_feature" {
            continue;
        }
        for r in body["replace_rules"].as_array().into_iter().flatten() {
            let b = &r["places_block"];
            if let Some(n) = b.as_str().or_else(|| b["name"].as_str()).filter(|n| n.contains(':') && !n.starts_with("minecraft:")) {
                out.insert(n.to_string());
            }
        }
    }
    out
}

/// placed は生成ルールが置く鉱石（placed_ores）、extra は設定で足した型。
/// opaque は、そのブロックが不透明で丸ごとの四角か（アドオンの鉱石には透ける物もあり、その裏の鉱石は隠さない）
pub fn init(blocks: &Blocks, air: u32, enabled: bool, placed: &HashSet<String>, extra: &[String], opaque: &dyn Fn(u32) -> bool) {
    let x = if enabled { Xray::build(blocks, air, placed, extra, opaque) } else { None };
    if let Some(x) = &x {
        eprintln!("アンチ X-ray: 鉱石 {} 状態（うちアドオン {}）・隠す側 {} 状態（足した型 {:?}）", x.ore.len(), x.around.len(), x.hide.len(), extra);
    }
    let _ = XRAY.set(x);
}

impl Xray {
    fn build(blocks: &Blocks, air: u32, placed: &HashSet<String>, extra: &[String], opaque: &dyn Fn(u32) -> bool) -> Option<Xray> {
        let first = |n: &str| blocks.default_of(n).map(|b| b.network_hash);
        let (stone, deep, rack) = (first("minecraft:stone")?, first("minecraft:deepslate")?, first("minecraft:netherrack")?);
        let mut x = Xray { ore: HashMap::new(), hide: HashSet::new(), around: HashSet::new(), base: [stone, deep, rack, first("minecraft:end_stone")?], bedrock: first("minecraft:bedrock")? };
        for st in &blocks.states {
            let h = st.network_hash;
            if h == air {
                continue;
            }
            let short = st.name.strip_prefix("minecraft:").unwrap_or("");
            if !short.is_empty() && VANILLA_ORES.contains(&short) {
                let rep = if short.starts_with("deepslate_") || short.starts_with("lit_deepslate_") {
                    deep
                } else if matches!(short, "nether_gold_ore" | "quartz_ore" | "ancient_debris") {
                    rack
                } else {
                    stone
                };
                x.ore.insert(h, rep);
                x.hide.insert(h);
            } else if placed.contains(&st.name) || extra.iter().any(|p| glob(p, &st.name)) {
                x.ore.insert(h, stone);
                x.around.insert(h);
                if opaque(h) {
                    x.hide.insert(h);
                }
            } else if !short.is_empty() && HIDERS.contains(&short) {
                x.hide.insert(h);
            }
        }
        Some(x)
    }
}

pub fn get() -> Option<&'static Xray> {
    XRAY.get().and_then(|x| x.as_ref())
}

fn bits_for(n: usize) -> u8 {
    match n {
        0 | 1 => 0,
        2 => 1,
        3..=4 => 2,
        5..=8 => 3,
        9..=16 => 4,
        17..=32 => 5,
        33..=64 => 6,
        65..=256 => 8,
        _ => 16,
    }
}

fn word_count(bits: u8) -> usize {
    if bits == 0 {
        return 0;
    }
    let per = 32 / bits as usize;
    4096_usize.div_ceil(per)
}

fn unpack(bits: u8, words: &[u32]) -> Vec<u16> {
    let mut out = vec![0u16; 4096];
    if bits == 0 {
        return out;
    }
    let mask = (1u32 << bits) - 1;
    for (o, &w) in out.chunks_mut(32 / bits as usize).zip(words) {
        let mut w = w;
        for v in o {
            *v = (w & mask) as u16;
            w >>= bits;
        }
    }
    out
}

fn pack(bits: u8, idx: &[u16]) -> Vec<u32> {
    if bits == 0 {
        return vec![];
    }
    let per = 32 / bits as usize;
    let mut w = vec![0u32; word_count(bits)];
    for (i, &v) in idx.iter().enumerate() {
        w[i / per] |= (v as u32) << ((i % per) * bits as usize);
    }
    w
}

/// 1 つのサブチャンクの 1 層目（ネットワークの形の番号に直したもの）
pub struct Layer<'a> {
    pub bits: u8,
    pub words: &'a [u32],
    /// palette（ブロックの番号）
    pub pal: Vec<u32>,
}

/// 置き換えたサブチャンクの 1 層目（bits・words・palette）
pub type Replaced = (u8, Vec<u32>, Vec<u32>);

/// チャンク 1 本（サブチャンクの 1 層目の並び。None は空気）の鉱石を隠す。
/// edge(x, y, z) はチャンクの外（x・z が -1 か 16）のブロックが隠す側か（まだ作っていない隣も隠す側。作ったときに SEAM で知らせる）。
/// 戻り値は置き換えたサブチャンクだけ（番号 = subs の添字）。
pub fn obfuscate(subs: &[Option<Layer>], min_y: i32, dim: i32, edge: &mut dyn FnMut(i32, i32, i32) -> bool) -> Vec<(usize, Replaced)> {
    let Some(x) = get() else { return vec![] };
    let t0 = std::time::Instant::now();
    let (out, hidden) = x.obfuscate(subs, min_y, dim, edge);
    STAT_CHUNKS.fetch_add(1, Ordering::Relaxed);
    STAT_HIDDEN.fetch_add(hidden, Ordering::Relaxed);
    STAT_NS.fetch_add(t0.elapsed().as_nanos() as u64, Ordering::Relaxed);
    out
}

/// palette の 1 つの見分け（マスごとに表を引かないように、先に作る）
#[derive(Clone, Copy, Default)]
struct Kind {
    block: u32,
    hide: bool,
    /// 鉱石なら、代わりに見せるブロック
    rep: Option<u32>,
    around: bool,
}

impl Xray {
    fn obfuscate(&self, subs: &[Option<Layer>], min_y: i32, dim: i32, edge: &mut dyn FnMut(i32, i32, i32) -> bool) -> (Vec<(usize, Replaced)>, u64) {
        let kinds: Vec<Vec<Kind>> = subs
            .iter()
            .map(|s| s.as_ref().map(|l| l.pal.iter().map(|r| Kind { block: *r, hide: self.hide.contains(r), rep: self.ore.get(r).copied(), around: self.around.contains(r) }).collect()).unwrap_or_default())
            .collect();
        let has_ore: Vec<bool> = kinds.iter().map(|k| k.iter().any(|k| k.rep.is_some())).collect();
        if !has_ore.iter().any(|&o| o) {
            return (vec![], 0);
        }
        // 番号を広げたもの（鉱石のあるサブチャンクと、その上下だけ）
        let idx: Vec<Option<Vec<u16>>> = (0..subs.len())
            .map(|i| {
                let need = has_ore[i] || (i > 0 && has_ore[i - 1]) || (i + 1 < subs.len() && has_ore[i + 1]);
                subs[i].as_ref().filter(|_| need).map(|l| unpack(l.bits, l.words))
            })
            .collect();
        // 世界の上下の外は隠す側（代わりに見せる物は無い）
        let outside = Kind { block: self.bedrock, hide: true, rep: None, around: false };
        // チャンクの中の 1 マス（x・z は 0..16）
        let look = |lx: i32, y: i32, lz: i32| -> Kind {
            let si = (y - min_y).div_euclid(16);
            if si < 0 || si >= subs.len() as i32 {
                return outside;
            }
            let si = si as usize;
            let Some(v) = &idx[si] else { return Kind::default() };
            kinds[si].get(v[((lx as usize) << 8) | ((lz as usize) << 4) | (y - min_y).rem_euclid(16) as usize] as usize).copied().unwrap_or_default()
        };
        let mut out = vec![];
        let mut hidden = 0u64;
        for si in 0..subs.len() {
            if !has_ore[si] {
                continue;
            }
            let (Some(l), Some(v)) = (&subs[si], &idx[si]) else { continue };
            let mut pal = l.pal.clone();
            let mut new_idx: Option<Vec<u16>> = None;
            for (i, &p) in v.iter().enumerate() {
                let Some(&Kind { rep: Some(rep), around, .. }) = kinds[si].get(p as usize) else { continue };
                let (lx, lz, ly) = ((i >> 8) as i32, ((i >> 4) & 15) as i32, (i & 15) as i32);
                let y = min_y + si as i32 * 16 + ly;
                // 隣の、鉱石でない隠す側のブロックと、その数
                let mut near: [(u32, u8); 6] = [(0, 0); 6];
                let mut all = true;
                for (dx, dy, dz) in [(1, 0, 0), (-1, 0, 0), (0, 1, 0), (0, -1, 0), (0, 0, 1), (0, 0, -1)] {
                    let (nx, nz) = (lx + dx, lz + dz);
                    let hide = if (0..16).contains(&nx) && (0..16).contains(&nz) {
                        let k = look(nx, y + dy, nz);
                        if around && k.hide && k.rep.is_none() && k.block != self.bedrock {
                            if let Some(n) = near.iter_mut().find(|n| n.1 == 0 || n.0 == k.block) {
                                *n = (k.block, n.1 + 1);
                            }
                        }
                        k.hide
                    } else {
                        edge(nx, y + dy, nz)
                    };
                    if !hide {
                        all = false;
                        break;
                    }
                }
                if !all {
                    continue;
                }
                let rep = if !around {
                    rep
                } else {
                    // いちばん多い隣（同じ数なら先の向き）
                    let best = near.iter().fold((0u32, 0u8), |b, n| if n.1 > b.1 { *n } else { b });
                    match (best.1, dim) {
                        (1.., _) => best.0,
                        (_, 1) => self.base[2],
                        (_, 2) => self.base[3],
                        _ if y < 0 => self.base[1],
                        _ => self.base[0],
                    }
                };
                let ri = match pal.iter().position(|&r| r == rep) {
                    Some(j) => j as u16,
                    None => {
                        pal.push(rep);
                        (pal.len() - 1) as u16
                    }
                };
                new_idx.get_or_insert_with(|| v.clone())[i] = ri;
                hidden += 1;
            }
            if let Some(n) = new_idx {
                let bits = bits_for(pal.len()).max(1);
                out.push((si, (bits, pack(bits, &n), pal)));
            }
        }
        (out, hidden)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_roundtrip() {
        for bits in [1u8, 2, 3, 4, 5, 6, 8, 16] {
            let max = if bits == 16 { 65535 } else { (1u32 << bits) - 1 } as u16;
            let idx: Vec<u16> = (0..4096).map(|i| (i as u16 * 7) % (max.saturating_add(1)).max(1)).collect();
            let idx: Vec<u16> = idx.into_iter().map(|v| v.min(max)).collect();
            assert_eq!(unpack(bits, &pack(bits, &idx)), idx, "bits {bits}");
        }
    }

    /// 1 つのサブチャンクを host で埋めて、cells だけ置き換えて隠し、送る中身を返す
    fn sent(x: &Xray, dim: i32, min_y: i32, host: u32, cells: &[([usize; 3], u32)]) -> impl Fn([usize; 3]) -> u32 {
        let mut pal = vec![host];
        let mut idx = vec![0u16; 4096];
        let at = |p: [usize; 3]| (p[0] << 8) | (p[2] << 4) | p[1];
        for &(p, b) in cells {
            let k = pal.iter().position(|&q| q == b).unwrap_or_else(|| {
                pal.push(b);
                pal.len() - 1
            });
            idx[at(p)] = k as u16;
        }
        let bits = bits_for(pal.len()).max(1);
        let words = pack(bits, &idx);
        let subs = [Some(Layer { bits, words: &words, pal: pal.clone() })];
        let (r, _) = x.obfuscate(&subs, min_y, dim, &mut |_, _, _| true);
        let (idx, pal) = match r.into_iter().next() {
            Some((0, (b, w, p))) => (unpack(b, &w), p),
            _ => (idx, pal),
        };
        move |p| pal[idx[at(p)] as usize]
    }

    /// 生成ルールが置く鉱石は設定なしで隠れ、まわりのブロックに見える。透ける鉱石の裏は隠さない
    #[test]
    fn placed_ores_look_like_their_surroundings() {
        let defs = [("a:r".to_string(), serde_json::json!({}), "minecraft:ore_feature".to_string(), serde_json::json!({"replace_rules": [{"places_block": "a:ore", "may_replace": ["minecraft:netherrack"]}, {"places_block": {"name": "a:glass_ore"}, "may_replace": ["minecraft:stone"]}, {"places_block": "minecraft:granite", "may_replace": ["minecraft:stone"]}]}))];
        let placed = placed_ores(&defs);
        assert_eq!(placed, HashSet::from(["a:ore".to_string(), "a:glass_ore".to_string()]), "バニラの石は隠さない");
        let mut blocks = Blocks::load();
        for (n, h) in [("a:ore", 11u32), ("a:glass_ore", 12), ("a:other", 13)] {
            blocks.states.push(crate::data::BlockState { name: n.into(), states: Default::default(), version: 0, network_hash: h });
        }
        let hash = |n: &str| blocks.default_of(n).unwrap().network_hash;
        let (air, stone, deep, rack, end, bed, granite, coal, quartz) =
            (hash("minecraft:air"), hash("minecraft:stone"), hash("minecraft:deepslate"), hash("minecraft:netherrack"), hash("minecraft:end_stone"), hash("minecraft:bedrock"), hash("minecraft:granite"), hash("minecraft:coal_ore"), hash("minecraft:quartz_ore"));
        let x = Xray::build(&blocks, air, &placed, &[], &|h| h != 12).unwrap();
        assert_eq!(x.around.len(), 2);
        assert!(x.hide.contains(&11) && !x.hide.contains(&12) && !x.ore.contains_key(&13));
        let mid = [7, 7, 7];
        // まわりのブロックに見える（ネザーラック・エンドストーン・深層岩・花こう岩）。バニラの鉱石は前と同じ
        for (dim, min_y, host) in [(1, 32, rack), (2, 48, end), (0, -32, deep), (0, 32, granite), (0, 32, stone)] {
            assert_eq!(sent(&x, dim, min_y, host, &[(mid, 11)])(mid), host);
        }
        assert_eq!(sent(&x, 0, 32, granite, &[(mid, coal)])(mid), stone);
        assert_eq!(sent(&x, 1, 32, rack, &[(mid, quartz)])(mid), rack);
        // 空気に面した物・透ける物に面した物はそのまま
        assert_eq!(sent(&x, 1, 32, rack, &[(mid, 11), ([7, 8, 7], air)])(mid), 11);
        assert_eq!(sent(&x, 0, 32, stone, &[(mid, coal), ([8, 7, 7], 12)])(mid), coal);
        // 鉱石だけに囲まれた所は次元の石、岩盤の中でも岩盤には見せない
        let around = |b: u32| -> Vec<([usize; 3], u32)> { vec![(mid, 11), ([6, 7, 7], b), ([8, 7, 7], b), ([7, 6, 7], b), ([7, 8, 7], b), ([7, 7, 6], b), ([7, 7, 8], b)] };
        for (dim, min_y, base) in [(1, 32, rack), (2, 48, end), (0, -32, deep), (0, 32, stone)] {
            assert_eq!(sent(&x, dim, min_y, base, &around(11))(mid), base);
            assert_eq!(sent(&x, dim, min_y, base, &around(bed))(mid), base);
        }
        // 設定で足した型も同じ
        let x = Xray::build(&blocks, air, &HashSet::new(), &["a:*er".to_string()], &|_| true).unwrap();
        assert_eq!(sent(&x, 1, 32, rack, &[(mid, 13)])(mid), rack);
    }
}
