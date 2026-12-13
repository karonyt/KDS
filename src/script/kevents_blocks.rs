//! karo だけのイベント A: ブロックの変化（`karo.beforeEvents.blockChange`・`karo.afterEvents.blockChange`）。
//! プレイヤー・コマンド・スクリプトが変えたものは出さない（正式の playerBreakBlock・playerPlaceBlock がある）。
//!
//! 原因（cause）と出す所:
//! - Fluid・Fire・LeafDecay・Melt・Grow: src/game/ticking の `Tk::set_l`（`Tk.kc` に原因を入れてから各処理を呼ぶ。ticking/mod.rs の
//!   scheduled・random_tick・neighbour）。骨粉（プレイヤー）は use_item.rs で Grow（source はプレイヤー）。
//! - Dispenser: blocks/dispense.rs（水・溶岩を置く・汲む・骨粉・火打石・シュルカーボックス。source はディスペンサーのブロック）。
//! - Piston: redstone/engine/piston.rs の piston_go（動き始めに 1 回の before。動くブロック全部を blocks に）。
//! - Explosion: mobs/mod.rs の explode（正式の explosion before のあとに 1 回の before。壊すブロック全部を blocks に）。
//! - Mob: エンダーマン・羊・ラヴェジャー・ウィザー・ゾンビの扉・ウサギ・キツネ・シルバーフィッシュ・スノーゴーレム・村人の畑・カエルの卵。
//!
//! 費用: 購読が無ければ `on` が 1 ビットを見て終わり。購読の options（causes・regionIds）は全部の購読の和を Rust が持ち
//! （N.kb_opts）、当たらない変化は JSON も作らない。範囲は kevents.rs の範囲（karo.regions）。

use super::kevents::{self as kv, K};
use crate::data::Blocks;
use crate::game::session::Shared;
use serde_json::{json, Value as J};
use std::cell::RefCell;
use std::collections::HashSet;

type P = [i32; 3];

/// 原因（0 は出さない）
pub const NONE: u8 = 0;
pub const PISTON: u8 = 1;
pub const EXPLOSION: u8 = 2;
pub const FLUID: u8 = 3;
pub const FIRE: u8 = 4;
pub const LEAF_DECAY: u8 = 5;
pub const MOB: u8 = 6;
pub const MELT: u8 = 7;
pub const GROW: u8 = 8;
pub const DISPENSER: u8 = 9;

/// 原因の名前（番号の順）。JS の cause
pub const CAUSES: &[&str] = &["", "Piston", "Explosion", "Fluid", "Fire", "LeafDecay", "Mob", "Melt", "Grow", "Dispenser"];

#[derive(Default)]
struct Filt {
    /// 原因の印（0 なら全部）
    causes: u32,
    /// 範囲の名前（None なら絞らない）
    regions: Option<Vec<String>>,
}

thread_local! {
    static F: RefCell<Filt> = RefCell::new(Filt::default());
}

/// subscribe の options の和（N.kb_opts）: {causes: [..] | null, regionIds: [..] | null}
pub(crate) fn set_opts(j: &str) {
    let j: J = serde_json::from_str(j).unwrap_or(J::Null);
    let mut causes = 0u32;
    if let Some(a) = j["causes"].as_array() {
        for n in a.iter().filter_map(|x| x.as_str()) {
            if let Some(i) = CAUSES.iter().position(|c| *c == n).filter(|&i| i > 0) {
                causes |= 1 << i;
            }
        }
        // 知らない名前だけなら何も通さない（0 は「全部」なので、使わない印を立てる）
        if causes == 0 {
            causes = 1;
        }
    }
    let regions = j["regionIds"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect());
    F.with(|f| *f.borrow_mut() = Filt { causes, regions });
}

/// その原因の変化を出すか（購読と原因の絞り）。いちばん先に見る
#[inline]
pub fn on(c: u8) -> bool {
    c != NONE && kv::wants_any(&[K::BLOCK_CHANGE, K::BLOCK_CHANGE_B]) && F.with(|f| {
        let m = f.borrow().causes;
        m == 0 || m & (1 << c) != 0
    })
}

/// 範囲の絞りに当たるか
fn region_ok(dim: i32, p: P) -> bool {
    F.with(|f| match &f.borrow().regions {
        None => true,
        Some(ids) => !ids.is_empty() && kv::any_regions() && kv::region_hit_named(dim, center(p), ids),
    })
}

fn center(p: P) -> [f64; 3] {
    [p[0] as f64 + 0.5, p[1] as f64 + 0.5, p[2] as f64 + 0.5]
}

fn regions_of(dim: i32, p: P) -> Vec<String> {
    if kv::any_regions() {
        kv::region_ids_at(dim, center(p))
    } else {
        vec![]
    }
}

/// ブロック（B_ が読む形）
pub fn blk(dim: i32, p: P, rid: u32) -> J {
    let rid = crate::script::shared().map_or(rid, |sh| super::host::view_rid(sh, rid));
    json!({ "d": dim, "p": p, "r": rid })
}

/// 同じ種類の中の変化を出さない原因（火の年齢・葉の印・流れの深さ。毎 tick 大量に起きる）
fn same_kind_skip(blocks: &Blocks, c: u8, old: u32, new: u32) -> bool {
    if !matches!(c, FIRE | LEAF_DECAY | FLUID) {
        return false;
    }
    let n = |r: u32| blocks.by_hash(r).map(|b| b.name.as_str());
    n(old).is_some() && n(old) == n(new)
}

/// 変える前の結果
pub enum Pre {
    /// 出さない（購読・絞りに当たらない）
    Skip,
    /// before が止めた
    Cancel,
    /// 変えてよい。変えたら `post` へ
    Go(J),
}

fn entry(dim: i32, p: P, layer: u8, old: u32, new: u32) -> J {
    json!({ "block": blk(dim, p, old), "prev": old, "new": new, "layer": layer })
}

/// 1 つの変化の前（`on(c)` を見てから呼ぶ）。before を呼び、止められたら Cancel
#[allow(clippy::too_many_arguments)]
pub fn pre(blocks: &Blocks, dim: i32, p: P, layer: u8, old: u32, new: u32, c: u8, src: &dyn Fn() -> J) -> Pre {
    if old == new || same_kind_skip(blocks, c, old, new) || !region_ok(dim, p) {
        return Pre::Skip;
    }
    let mut j = entry(dim, p, layer, old, new);
    j["cause"] = J::from(CAUSES[c as usize]);
    j["source"] = src();
    j["regions"] = J::from(regions_of(dim, p));
    if kv::wants(K::BLOCK_CHANGE_B) {
        let r = kv::before(K::BLOCK_CHANGE_B, j.clone());
        if kv::cancelled(&r) {
            return Pre::Cancel;
        }
    }
    if kv::wants(K::BLOCK_CHANGE) {
        Pre::Go(j)
    } else {
        Pre::Skip
    }
}

/// 変えたあと（pre の Go）
pub fn post(mut j: J, new: u32) {
    j["block"]["r"] = J::from(new);
    kv::after(K::BLOCK_CHANGE, j);
}

/// ticking の外（モブ・ディスペンサーのシュルカーボックス・雷）で 1 つ変える。`set` の結果（本当に変えたら true）を返す。
/// before に止められたら set を呼ばずに None
pub fn guard(shared: &Shared, dim: i32, p: P, new: u32, c: u8, src: &dyn Fn() -> J, set: impl FnOnce() -> bool) -> Option<bool> {
    if !on(c) {
        return Some(set());
    }
    let old = shared.world_in(dim).and_then(|w| w.block_at(p, &shared.blocks, shared.air, shared.fallback_block)).unwrap_or(shared.air);
    match pre(&shared.blocks, dim, p, 0, old, new, c, src) {
        Pre::Cancel => None,
        Pre::Skip => Some(set()),
        Pre::Go(j) => {
            let ok = set();
            if ok {
                post(j, new);
            }
            Some(ok)
        }
    }
}

/// いくつかを別々に（ラヴェジャー・ウィザーの体当たり）。止められた位置を list から外し、after を返す（変えたら `post_all`）
pub fn filter_list(shared: &Shared, dim: i32, list: &mut Vec<(P, u32, u32)>, c: u8, src: &dyn Fn() -> J) -> Vec<(J, u32)> {
    let mut afters = vec![];
    if !on(c) {
        return afters;
    }
    list.retain(|&(p, old, new)| match pre(&shared.blocks, dim, p, 0, old, new, c, src) {
        Pre::Cancel => false,
        Pre::Skip => true,
        Pre::Go(j) => {
            afters.push((j, new));
            true
        }
    });
    afters
}

pub fn post_all(afters: Vec<(J, u32)>) {
    for (j, new) in afters {
        post(j, new);
    }
}

/// まとめて 1 回の before（爆発・ピストン）の結果
pub struct Batch {
    /// 変えない位置
    pub stop: HashSet<P>,
    /// 全部止めた
    pub all: bool,
    pub afters: Vec<(J, u32)>,
}

/// まとめて 1 回の before。entries: (位置, 前, 後)。範囲で絞った分だけを blocks に入れる。
/// before が cancel なら blocks 全部を止め、blocks から外した物はそれだけを止める（JS の keep）
pub fn batch(blocks: &Blocks, dim: i32, entries: &[(P, u32, u32)], c: u8, src: &dyn Fn() -> J) -> Batch {
    let mut out = Batch { stop: HashSet::new(), all: false, afters: vec![] };
    let list: Vec<&(P, u32, u32)> = entries.iter().filter(|(p, o, n)| o != n && !same_kind_skip(blocks, c, *o, *n) && region_ok(dim, *p)).collect();
    if list.is_empty() {
        return out;
    }
    let any_r = kv::any_regions();
    let mut union: Vec<String> = vec![];
    let items: Vec<J> = list
        .iter()
        .map(|&&(p, o, n)| {
            let mut e = entry(dim, p, 0, o, n);
            if any_r {
                let r = kv::region_ids_at(dim, center(p));
                for x in &r {
                    if !union.contains(x) {
                        union.push(x.clone());
                    }
                }
                e["regions"] = J::from(r);
            }
            e
        })
        .collect();
    let first = &items[0];
    let mut j = json!({ "block": first["block"], "prev": first["prev"], "new": first["new"], "layer": 0, "cause": CAUSES[c as usize], "source": src(), "regions": union, "blocks": items });
    if kv::wants(K::BLOCK_CHANGE_B) {
        let r = kv::before(K::BLOCK_CHANGE_B, j.clone());
        if kv::cancelled(&r) {
            out.all = list.len() == entries.len();
            out.stop = list.iter().map(|x| x.0).collect();
            return out;
        }
        if let Some(keep) = r.as_ref().and_then(|x| x["keep"].as_array()) {
            let keep: HashSet<P> = keep.iter().filter_map(|b| serde_json::from_value::<P>(b.clone()).ok()).collect();
            out.stop = list.iter().map(|x| x.0).filter(|p| !keep.contains(p)).collect();
            out.all = out.stop.len() == entries.len();
        }
    }
    if kv::wants(K::BLOCK_CHANGE) {
        // after は 1 つずつ（変わった物だけ）
        let src = j["source"].take();
        for e in list.iter().filter(|x| !out.stop.contains(&x.0)) {
            let (p, o, n) = **e;
            let mut a = entry(dim, p, 0, o, n);
            a["cause"] = J::from(CAUSES[c as usize]);
            a["source"] = src.clone();
            a["regions"] = J::from(if any_r { kv::region_ids_at(dim, center(p)) } else { vec![] });
            out.afters.push((a, n));
        }
    }
    out
}

/// ピストンの動き始め（engine/piston.rs の piston_go）。moving: 動く (位置, ブロック)・breaks: 壊れる (位置, ブロック)・
/// dest: 動く先。止められたら false（伸びない・縮むときは引かない）。after はその場で出す（実際の置き換えは 2〜3 tick 後）
pub fn piston(blocks: &Blocks, piston_at: P, piston_rid: u32, moving: &[(P, u32)], breaks: &[(P, u32)], dest: &dyn Fn(P) -> P) -> bool {
    if (moving.is_empty() && breaks.is_empty()) || !on(PISTON) {
        return true;
    }
    let dim = crate::game::dim::current();
    // 動いたあとの姿: 先には後ろのブロック、空いた所は空気
    let air = blocks.default_of("minecraft:air").map(|b| b.network_hash).unwrap_or(0);
    let mut now: Vec<(P, u32)> = moving.iter().chain(breaks.iter()).copied().collect();
    let mut after: Vec<(P, u32)> = moving.iter().map(|&(q, r)| (dest(q), r)).collect();
    for &(q, _) in moving.iter().chain(breaks.iter()) {
        if !after.iter().any(|x| x.0 == q) {
            after.push((q, air));
        }
    }
    for &(q, _) in &after {
        if !now.iter().any(|x| x.0 == q) {
            now.push((q, air));
        }
    }
    let entries: Vec<(P, u32, u32)> = now.iter().map(|&(q, o)| (q, o, after.iter().find(|x| x.0 == q).map(|x| x.1).unwrap_or(air))).collect();
    let b = batch(blocks, dim, &entries, PISTON, &|| blk(dim, piston_at, piston_rid));
    // ピストンは一部だけ動かせないので、1 つでも止めたら全部止める
    if !b.stop.is_empty() {
        return false;
    }
    post_all(b.afters);
    true
}

/// モブの source（購読が無ければ作らない所で使う）
pub fn mob_src(m: &crate::game::mobs::Mob) -> J {
    super::events::mdesc(m)
}
