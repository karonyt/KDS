//! レシピ画面に出すレシピの解放（BDS 1.26.70.3 と同じ。12/12 gt-join ohe で撮った）。
//!
//! - 入ったとき: UnlockedRecipes 型 1（InitiallyUnlocked）で「いつも出す」（文脈 1。バニラは 20 件）＋その人が前に解放した分。
//! - 持ち物に物が入ったとき: その物を解放の材料に持つレシピと、その物を作るレシピを型 2（NewlyUnlocked）で 1 回だけ送る。
//!   BDS は盾を持つと minecraft:shield（解放の材料は鉄インゴット）を、金のリンゴを持つと minecraft:golden_apple を解放した
//!   （レシピの番号と同じ名前の物を持っても解放する）。材料の meta は見ない。カーソル・作業の枠の物では解放しない。
//! - 保存は BDS と同じ プレイヤーの NBT の recipe_unlocking.unlocked_recipes（文字のリスト）。
//! - 文脈 2（水の中）・3（物が多い）はまだ見ない（バニラは 11 件と 1 件）。
//!
//! 前は入ったときに BDS で撮った固定の一覧を送るだけで、材料を持っても解放しておらず、アドオンのレシピ（unlock つき）は
//! レシピ画面に出なかった（12/12 資源4 の報告）。

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

const BDS: &str = include_str!("../../data/vanilla/1.26.66/recipe_unlock.tsv");

/// アドオンのレシピの解放条件（addon_recipes::load が入れる）: (番号, 文脈, 材料の名前・tag:タグ)
static ADDON: Mutex<Vec<(String, i32, Vec<String>)>> = Mutex::new(Vec::new());

pub fn register_addon(id: &str, ctx: i32, items: Vec<String>) {
    ADDON.lock().unwrap().push((id.to_string(), ctx, items));
}

pub struct Index {
    /// いつも出す（文脈 1）
    pub always: Vec<String>,
    /// アイテムの名前 → 解放するレシピ
    by_item: HashMap<String, Vec<String>>,
}

fn strip(n: &str) -> String {
    // "minecraft:planks:2" のような meta つきは名前だけ
    let mut p = n.splitn(3, ':');
    match (p.next(), p.next()) {
        (Some(a), Some(b)) => format!("{a}:{b}"),
        _ => format!("minecraft:{n}"),
    }
}

/// バニラのアイテムのタグ → アイテム（bds_item_script.json の 6 番め）
fn tag_members() -> HashMap<String, Vec<String>> {
    let v: serde_json::Value = serde_json::from_str(include_str!("../../data/vanilla/1.26.66/bds_item_script.json")).unwrap_or_default();
    let mut m: HashMap<String, Vec<String>> = HashMap::new();
    if let Some(o) = v["items"].as_object() {
        for (name, row) in o {
            for t in row[5].as_array().into_iter().flatten().filter_map(|x| x.as_str()) {
                m.entry(t.to_string()).or_default().push(name.clone());
            }
        }
    }
    m
}

pub fn index(t: &super::items::Tables) -> &'static Index {
    static I: OnceLock<Index> = OnceLock::new();
    I.get_or_init(|| {
        let tags = tag_members();
        let mut rows: Vec<(String, i32, Vec<String>)> = vec![];
        let addon = ADDON.lock().unwrap().clone();
        let addon_ids: HashSet<&str> = addon.iter().map(|x| x.0.as_str()).collect();
        for l in BDS.lines().filter(|l| !l.starts_with('#') && !l.is_empty()) {
            let mut f = l.split('\t');
            let (Some(id), Some(ctx)) = (f.next(), f.next()) else { continue };
            if addon_ids.contains(id) {
                continue; // アドオンが同じ番号で置き換えた
            }
            let items = f.next().unwrap_or("").split(',').filter(|x| !x.is_empty()).map(String::from).collect();
            rows.push((id.to_string(), ctx.parse().unwrap_or(0), items));
        }
        rows.extend(addon);
        let mut always = vec![];
        let mut by_item: HashMap<String, Vec<String>> = HashMap::new();
        let mut add = |item: String, id: &str| {
            let v = by_item.entry(item).or_default();
            if !v.iter().any(|x| x == id) {
                v.push(id.to_string());
            }
        };
        for (id, ctx, items) in &rows {
            if *ctx == 1 {
                always.push(id.clone());
                continue;
            }
            if *ctx != 0 {
                continue;
            }
            for it in items {
                if let Some(tag) = it.strip_prefix("tag:") {
                    for n in tags.get(tag).into_iter().flatten() {
                        add(n.clone(), id);
                    }
                } else {
                    add(strip(it), id);
                }
            }
        }
        // レシピの番号と同じ名前の物を持っても解放する（BDS は盾で minecraft:shield だけを解放し、
        // 同じ盾を作る minecraft:shield_from_crimson_planks などは解放しなかった。金のリンゴ・パン・石の剣も番号と同じ名前）
        for (id, ctx, _) in &rows {
            if *ctx == 0 && t.by_name(id).is_some() {
                add(id.clone(), id);
            }
        }
        always.sort();
        always.dedup();
        Index { always, by_item }
    })
}

/// 持ち物の物（名前）から、まだ解放していないレシピを解放して返す
pub fn unlock_for(t: &super::items::Tables, items: impl Iterator<Item = String>, done: &mut HashSet<String>) -> Vec<String> {
    let ix = index(t);
    let mut out = vec![];
    for n in items {
        for id in ix.by_item.get(&n).into_iter().flatten() {
            if done.insert(id.clone()) {
                out.push(id.clone());
            }
        }
    }
    out.sort();
    out
}

/// 入ったときの一覧（いつも出す＋解放済み）
pub fn initial(t: &super::items::Tables, done: &HashSet<String>) -> Vec<String> {
    let mut v: Vec<String> = index(t).always.iter().cloned().chain(done.iter().cloned()).collect();
    v.sort();
    v.dedup();
    v
}

/// NBT の recipe_unlocking から読む
pub fn from_nbt(c: &crate::proto::nbt::Compound) -> HashSet<String> {
    use crate::proto::nbt::Value;
    let mut out = HashSet::new();
    if let Some(Value::Compound(r)) = c.get("recipe_unlocking") {
        if let Some(Value::List(_, l)) = r.get("unlocked_recipes") {
            for v in l {
                if let Value::String(s) = v {
                    out.insert(s.clone());
                }
            }
        }
    }
    out
}

pub fn to_nbt(done: &HashSet<String>, c: &mut crate::proto::nbt::Compound) {
    use crate::proto::nbt::{Compound, Value};
    let mut v: Vec<&String> = done.iter().collect();
    v.sort();
    let list = Value::List(8, v.into_iter().map(|s| Value::String(s.clone())).collect());
    c.insert("recipe_unlocking", Value::Compound(Compound(vec![("unlocked_recipes".into(), list)])));
}
