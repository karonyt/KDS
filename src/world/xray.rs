//! アンチ X-ray（Paper の engine-mode 1 と同じ考え方）。
//! チャンクを送るとき、6 面すべてが「隠す側の石」（石・深層岩・ネザーラック・土・砂利・ほかの鉱石など、
//! 自然の不透明なブロック）に囲まれた鉱石を、まわりの石（深層岩の鉱石は深層岩・ネザーの鉱石はネザーラック・
//! ほかは石）に置き換えて送る。空気・水・溶岩・透けるブロックに面した鉱石（洞窟から見える物）は隠さない。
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
}

static XRAY: OnceLock<Option<Xray>> = OnceLock::new();

/// 測った重さ（チャンクの数・かかった ns・隠した数）
pub static STAT_CHUNKS: AtomicU64 = AtomicU64::new(0);
pub static STAT_NS: AtomicU64 = AtomicU64::new(0);
pub static STAT_HIDDEN: AtomicU64 = AtomicU64::new(0);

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

pub fn init(blocks: &Blocks, air: u32, enabled: bool, extra: &[String]) {
    if !enabled {
        let _ = XRAY.set(None);
        return;
    }
    let first = |n: &str| blocks.default_of(n).map(|b| b.network_hash);
    let (Some(stone), Some(deep), Some(rack)) = (first("minecraft:stone"), first("minecraft:deepslate"), first("minecraft:netherrack")) else {
        let _ = XRAY.set(None);
        return;
    };
    let mut ore = HashMap::new();
    let mut hide = HashSet::new();
    for st in &blocks.states {
        if st.network_hash == air {
            continue;
        }
        let short = st.name.strip_prefix("minecraft:").unwrap_or("");
        let is_ore = (!short.is_empty() && VANILLA_ORES.contains(&short)) || extra.iter().any(|p| glob(p, &st.name));
        if is_ore {
            let rep = if short.starts_with("deepslate_") || short.starts_with("lit_deepslate_") {
                deep
            } else if matches!(short, "nether_gold_ore" | "quartz_ore" | "ancient_debris") {
                rack
            } else {
                stone
            };
            ore.insert(st.network_hash, rep);
            hide.insert(st.network_hash);
        } else if !short.is_empty() && HIDERS.contains(&short) {
            hide.insert(st.network_hash);
        }
    }
    eprintln!("アンチ X-ray: 鉱石 {} 状態・隠す側 {} 状態（足した型 {:?}）", ore.len(), hide.len(), extra);
    let _ = XRAY.set(Some(Xray { ore, hide }));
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
    let per = 32 / bits as usize;
    let mask = (1u32 << bits) - 1;
    for (i, o) in out.iter_mut().enumerate() {
        let w = words.get(i / per).copied().unwrap_or(0);
        *o = ((w >> ((i % per) * bits as usize)) & mask) as u16;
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
/// edge(x, y, z) はチャンクの外（x・z が -1 か 16）のブロックが隠す側か。
/// 戻り値は置き換えたサブチャンクだけ（番号 = subs の添字）。
pub fn obfuscate(subs: &[Option<Layer>], min_y: i32, edge: &mut dyn FnMut(i32, i32, i32) -> bool) -> Vec<(usize, Replaced)> {
    let Some(x) = get() else { return vec![] };
    let t0 = std::time::Instant::now();
    let mut has_ore = vec![false; subs.len()];
    let mut any = false;
    for (i, s) in subs.iter().enumerate() {
        if let Some(l) = s {
            if l.pal.iter().any(|r| x.ore.contains_key(r)) {
                has_ore[i] = true;
                any = true;
            }
        }
    }
    STAT_CHUNKS.fetch_add(1, Ordering::Relaxed);
    if !any {
        STAT_NS.fetch_add(t0.elapsed().as_nanos() as u64, Ordering::Relaxed);
        return vec![];
    }
    // 番号を広げたもの（要るサブチャンクだけ）と、palette ごとの「隠す側か」
    let mut idx: Vec<Option<Vec<u16>>> = vec![None; subs.len()];
    let hides: Vec<Vec<bool>> = subs.iter().map(|s| s.as_ref().map(|l| l.pal.iter().map(|r| x.hide.contains(r)).collect()).unwrap_or_default()).collect();
    for i in 0..subs.len() {
        let need = has_ore[i] || (i > 0 && has_ore[i - 1]) || (i + 1 < subs.len() && has_ore[i + 1]);
        if need {
            if let Some(l) = &subs[i] {
                idx[i] = Some(unpack(l.bits, l.words));
            }
        }
    }
    let n_subs = subs.len() as i32;
    let hide_at = |idx: &Vec<Option<Vec<u16>>>, lx: i32, y: i32, lz: i32| -> Option<bool> {
        // チャンクの中だけ（外は None）
        if !(0..16).contains(&lx) || !(0..16).contains(&lz) {
            return None;
        }
        let si = (y - min_y).div_euclid(16);
        if si < 0 || si >= n_subs {
            // 世界の上下の外は隠す側
            return Some(true);
        }
        let si = si as usize;
        let ly = (y - min_y).rem_euclid(16);
        match (&subs[si], &idx[si]) {
            (None, _) => Some(false),
            (Some(_), Some(v)) => {
                let p = v[((lx as usize) << 8) | ((lz as usize) << 4) | ly as usize] as usize;
                Some(hides[si].get(p).copied().unwrap_or(false))
            }
            (Some(l), None) => {
                // 広げていない（鉱石の無い隣）: 1 色ならその色
                Some(l.bits == 0 && hides[si].first().copied().unwrap_or(false))
            }
        }
    };
    let mut out = vec![];
    let mut hidden = 0u64;
    for si in 0..subs.len() {
        if !has_ore[si] {
            continue;
        }
        let (Some(l), Some(v)) = (&subs[si], &idx[si]) else { continue };
        let mut pal = l.pal.clone();
        let mut new_idx = v.clone();
        let mut rep_index: HashMap<u32, u16> = HashMap::new();
        let mut changed = false;
        for i in 0..4096usize {
            let p = v[i] as usize;
            let Some(&rep) = l.pal.get(p).and_then(|r| x.ore.get(r)) else { continue };
            let (lx, lz, ly) = ((i >> 8) as i32, ((i >> 4) & 15) as i32, (i & 15) as i32);
            let y = min_y + si as i32 * 16 + ly;
            let mut all = true;
            for (dx, dy, dz) in [(1, 0, 0), (-1, 0, 0), (0, 1, 0), (0, -1, 0), (0, 0, 1), (0, 0, -1)] {
                let h = match hide_at(&idx, lx + dx, y + dy, lz + dz) {
                    Some(h) => h,
                    None => edge(lx + dx, y + dy, lz + dz),
                };
                if !h {
                    all = false;
                    break;
                }
            }
            if !all {
                continue;
            }
            let ri = *rep_index.entry(rep).or_insert_with(|| match pal.iter().position(|&r| r == rep) {
                Some(j) => j as u16,
                None => {
                    pal.push(rep);
                    (pal.len() - 1) as u16
                }
            });
            new_idx[i] = ri;
            changed = true;
            hidden += 1;
        }
        if changed {
            let bits = bits_for(pal.len()).max(1);
            out.push((si, (bits, pack(bits, &new_idx), pal)));
        }
    }
    STAT_HIDDEN.fetch_add(hidden, Ordering::Relaxed);
    STAT_NS.fetch_add(t0.elapsed().as_nanos() as u64, Ordering::Relaxed);
    out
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
}
