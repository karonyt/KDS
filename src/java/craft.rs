//! Java の作業台・持ち物の 2×2 のクラフト。
//! 統合版ではクライアントが結果を出してサーバーが材料を確かめるが、Java はサーバーが結果を決める。
//! レシピは統合版の表（Tables.recipes の crafting_table）をそのまま使い、タグは Java の item タグで引く。

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::game::items::{Descriptor, Recipe, Stack, Tables};

use super::data::JavaData;

/// 統合版の作業台のレシピの番号（決まった順。同じ並びに当たるレシピが 2 つあっても毎回同じ結果に）
pub(crate) fn book(t: &Tables) -> &'static [u32] {
    static B: OnceLock<Vec<u32>> = OnceLock::new();
    B.get_or_init(|| {
        let mut list: Vec<(&str, u32)> = t.recipes.iter().filter(|(_, r)| r.block == "crafting_table" && !r.outputs.is_empty()).map(|(k, r)| (r.id.as_str(), *k)).collect();
        list.sort();
        list.into_iter().map(|x| x.1).collect()
    })
}

/// 名前の後ろの ":0"（meta つきの名前）を外す
pub(crate) fn base(n: &str) -> &str {
    match n.rsplit_once(':') {
        Some((a, b)) if a.contains(':') && b.chars().all(|c| c.is_ascii_digit()) => a,
        _ => n,
    }
}

/// 統合版の作業台のタグ → Java の item タグ（名前の違うものだけ。表に無いものは同じ名前で引く）
pub(crate) fn tag_items(data: &'static JavaData, tag: &str) -> &'static [u32] {
    static T: OnceLock<HashMap<String, Vec<u32>>> = OnceLock::new();
    let m = T.get_or_init(|| {
        let mut m = HashMap::new();
        for (reg, list) in &data.tags {
            if reg == "minecraft:item" {
                for (t, ids) in list {
                    m.insert(t.clone(), ids.clone());
                }
            }
        }
        m
    });
    let j = match tag {
        "minecraft:egg" => "minecraft:eggs",
        x => x,
    };
    m.get(j).map(|v| v.as_slice()).unwrap_or(&[])
}

pub(crate) fn fits(t: &Tables, data: &'static JavaData, d: &Descriptor, st: Option<&Stack>) -> bool {
    match (d, st) {
        (Descriptor::Any, None) => true,
        (Descriptor::Any, Some(_)) | (_, None) => false,
        (Descriptor::Item { name, meta }, Some(s)) => {
            base(name) == t.name(s.id) && meta.is_none_or(|m| m == s.meta || t.info(s.id).is_some_and(|i| i.durability > 0))
        }
        (Descriptor::Tag(tag), Some(s)) => {
            let n = t.name(s.id);
            match tag.as_str() {
                "minecraft:mushrooms_for_stew" => n == "minecraft:shelf_mushroom" || n == "minecraft:red_mushroom" || n == "minecraft:brown_mushroom",
                "minecraft:metal_nuggets" => n == "minecraft:iron_nugget" || n == "minecraft:gold_nugget" || n == "minecraft:copper_nugget",
                _ => data.item_of(n, s.meta).is_some_and(|j| tag_items(data, tag).contains(&j)),
            }
        }
        (Descriptor::Other, Some(_)) => false,
    }
}

/// 並び（gw×gw）に当たるレシピ
pub fn find<'t>(t: &'t Tables, data: &'static JavaData, grid: &[Option<Stack>], gw: usize) -> Option<&'t Recipe> {
    let filled: Vec<usize> = (0..grid.len()).filter(|&i| grid[i].as_ref().is_some_and(|s| s.count > 0)).collect();
    if filled.is_empty() {
        return None;
    }
    let (x0, x1) = (filled.iter().map(|i| i % gw).min().unwrap(), filled.iter().map(|i| i % gw).max().unwrap());
    let (y0, y1) = (filled.iter().map(|i| i / gw).min().unwrap(), filled.iter().map(|i| i / gw).max().unwrap());
    let (bw, bh) = (x1 - x0 + 1, y1 - y0 + 1);
    let cell = |x: usize, y: usize| grid[(y0 + y) * gw + x0 + x].as_ref().filter(|s| s.count > 0);
    'next: for nid in book(t) {
        let Some(r) = t.recipes.get(nid) else { continue };
        match r.shape {
            Some((w, h)) => {
                let (w, h) = (w as usize, h as usize);
                if w * h != r.inputs.len() || w > gw || h > gw {
                    continue;
                }
                // 形のまわりの空き（Any）は詰めて比べる
                let d = |x: usize, y: usize| &r.inputs[y * w + x].0;
                let col_empty = |x: usize| (0..h).all(|y| matches!(d(x, y), Descriptor::Any));
                let row_empty = |y: usize| (0..w).all(|x| matches!(d(x, y), Descriptor::Any));
                let (mut rx0, mut rx1, mut ry0, mut ry1) = (0, w, 0, h);
                while rx0 < rx1 && col_empty(rx0) {
                    rx0 += 1;
                }
                while rx1 > rx0 && col_empty(rx1 - 1) {
                    rx1 -= 1;
                }
                while ry0 < ry1 && row_empty(ry0) {
                    ry0 += 1;
                }
                while ry1 > ry0 && row_empty(ry1 - 1) {
                    ry1 -= 1;
                }
                if rx1 - rx0 != bw || ry1 - ry0 != bh {
                    continue;
                }
                for mirror in [false, true] {
                    let ok = (0..bh).all(|y| (0..bw).all(|x| fits(t, data, d(rx0 + if mirror { bw - 1 - x } else { x }, ry0 + y), cell(x, y))));
                    if ok {
                        return Some(r);
                    }
                }
            }
            None => {
                let mut need: Vec<&Descriptor> = vec![];
                for (d, c) in &r.inputs {
                    if !matches!(d, Descriptor::Any) {
                        for _ in 0..(*c).max(1) {
                            need.push(d);
                        }
                    }
                }
                if need.len() != filled.len() {
                    continue;
                }
                // 材料を 1 つずつ当てる（9 個まで。後戻りあり）
                let have: Vec<&Stack> = filled.iter().map(|&i| grid[i].as_ref().unwrap()).collect();
                let mut used = vec![false; have.len()];
                fn go(t: &Tables, data: &'static JavaData, need: &[&Descriptor], have: &[&Stack], used: &mut [bool], k: usize) -> bool {
                    if k == need.len() {
                        return true;
                    }
                    for i in 0..have.len() {
                        if !used[i] && fits(t, data, need[k], Some(have[i])) {
                            used[i] = true;
                            if go(t, data, need, have, used, k + 1) {
                                return true;
                            }
                            used[i] = false;
                        }
                    }
                    false
                }
                if go(t, data, &need, &have, &mut used, 0) {
                    return Some(r);
                }
                continue 'next;
            }
        }
    }
    None
}

/// 使ったあとに残る物（バケツ・瓶）
pub fn remainder(t: &Tables, st: &Stack) -> Option<Stack> {
    let n = t.name(st.id);
    let r = match n {
        "minecraft:milk_bucket" | "minecraft:water_bucket" | "minecraft:lava_bucket" | "minecraft:powder_snow_bucket" => "minecraft:bucket",
        "minecraft:honey_bottle" | "minecraft:dragon_breath" => "minecraft:glass_bottle",
        _ => return None,
    };
    t.by_name(r).map(|i| Stack { id: i.id, meta: 0, count: 1, block_rid: 0, nbt: None, stack_id: 0 })
}
