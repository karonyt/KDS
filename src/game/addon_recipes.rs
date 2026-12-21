//! 行動パックのレシピ（recipes/*.json の recipe_shaped・recipe_shapeless・recipe_furnace・recipe_brewing_mix・
//! recipe_brewing_container・recipe_smithing_transform・recipe_smithing_trim）を、BDS と同じ形で CraftingData に入れる。
//!
//! 醸造（BDS 1.26.66 のバニラの行動パック 70 件と CraftingData 210 件で確かめた）:
//! - mix の "minecraft:potion_type:名前" は、ポーション・スプラッシュ・残留の 3 つに広がる（meta は POTION_TYPES の番号。大文字小文字は見ない）。
//!   ほかのアイテムならそのアイテム（meta 0）だけ。
//! - container は入力・材料・出来上がりの番号だけ（meta はそのまま）。
//! - 同じ入力・材料のバニラの醸造は、パックのもので置き換える。醸造台の表（Tables.brewing）ではパックのものを先に見る。
//! 鍛冶台: transform は 1 件（UUID なし）、trim は型・元・材料の 3 つ（多くは tag）。
//!
//! BDS 1.26.66 + Earth のパックで確かめた決まり（送られる 672 件すべて一致）:
//! - tags 1 つにつき 1 件（同じ identifier が台ごとに並ぶ）。かまどのレシピは形なし（材料 1 つ）で、Block がかまど・燻製器など。
//! - 形あり: pattern を左上から行ごとに。空白は空の材料（meta 32767・数 0）。幅は一番長い行。
//! - 形なし: count が 2 以上の材料は 1 個ずつに分ける。
//! - 材料: item は name（data があれば "名前:data" と meta = data、無ければ meta 32767）、tag は item_tag（meta 32767）。
//! - unlock: 一覧なら context 0 + 材料、{"context": ...} ならその番号、無ければ context 1（いつでも）。
//! - 材料・出来上がり・unlock に無いアイテムがあるレシピは送らない（BDS も送らない）。
//! - format_version 1.20 以上で unlock の無いものは送らない（BDS: "1.20+ Recipes require unlock data"）。
//! - 出来上がりのブロックの番号は、同じ名前のブロックがあるときだけ（種など置けるだけのアイテムは 0）。
//! - 同じ identifier のバニラのレシピ（minecraft:bread など）は、パックのもので置き換える。

use super::addon::{version_num, walk_json, Pack, J};
use super::items::{Descriptor, Recipe, Stack, Tables};
use crate::proto::io::Writer;
use std::collections::HashSet;

#[derive(Clone, Debug)]
enum In {
    Empty,
    /// 名前（"名前:data" の形のまま）・meta・数
    Name(String, i32, u32),
    Tag(String, u32),
}

#[derive(Clone, Debug)]
pub struct Def {
    id: String,
    block: String,
    priority: i32,
    /// 形あり（幅・高さ・左右対称とみなす）
    shape: Option<(u32, u32, bool)>,
    inputs: Vec<In>,
    outputs: Vec<(String, u16, u32)>,
    unlock: (i32, Option<Vec<In>>),
    kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Craft,
    /// recipe_furnace（かまどの表 Tables.smelt_pack にも入れる）
    Furnace,
    /// 入れる物・材料 → 出来上がり（inputs 2 つ・outputs 1 つ）
    Mix,
    Container,
    /// 型・元・材料 → 出来上がり
    Transform,
    Trim,
}

/// ポーションの種類（meta の番号順。BDS のバニラの行動パックと CraftingData で照らした）
pub const POTION_TYPES: [&str; 47] = [
    "water", "mundane", "long_mundane", "thick", "awkward", "nightvision", "long_nightvision", "invisibility", "long_invisibility", "leaping",
    "long_leaping", "strong_leaping", "fire_resistance", "long_fire_resistance", "swiftness", "long_swiftness", "strong_swiftness", "slowness",
    "long_slowness", "water_breathing", "long_water_breathing", "healing", "strong_healing", "harming", "strong_harming", "poison", "long_poison",
    "strong_poison", "regeneration", "long_regeneration", "strong_regeneration", "strength", "long_strength", "strong_strength", "weakness",
    "long_weakness", "wither", "turtle_master", "long_turtle_master", "strong_turtle_master", "slow_falling", "long_slow_falling", "strong_slowness",
    "wind_charged", "weaving", "oozing", "infested",
];

/// "minecraft:potion_type:名前" → meta
fn potion_type(n: &str) -> Option<u32> {
    let t = n.strip_prefix("minecraft:potion_type:")?;
    POTION_TYPES.iter().position(|x| x.eq_ignore_ascii_case(t)).map(|i| i as u32)
}

/// CraftingData に足す・外すもの（splice_recipes へ）
#[derive(Default)]
pub struct Add {
    pub replace: HashSet<String>,
    pub shaped: Vec<Vec<u8>>,
    pub shapeless: Vec<Vec<u8>>,
    pub transform: Vec<Vec<u8>>,
    pub trim: Vec<Vec<u8>>,
    /// (入力, meta, 材料, meta, 出来上がり, meta)
    pub potion: Vec<[i32; 6]>,
    pub container: Vec<[i32; 3]>,
}

fn full_name(s: &str) -> String {
    if s.contains(':') {
        s.to_string()
    } else {
        format!("minecraft:{s}")
    }
}

fn ingredient(v: &J) -> Option<In> {
    let v = if let J::Array(a) = v { a.first()? } else { v };
    if let Some(s) = v.as_str() {
        return Some(In::Name(full_name(s), 32767, 1));
    }
    let count = v["count"].as_u64().unwrap_or(1) as u32;
    if let Some(t) = v["tag"].as_str() {
        return Some(In::Tag(t.to_string(), count));
    }
    let n = full_name(v["item"].as_str()?);
    let parts: Vec<&str> = n.split(':').collect();
    if parts.len() == 3 {
        let d = parts[2].parse().unwrap_or(0);
        return Some(In::Name(n, d, count));
    }
    match v["data"].as_i64() {
        Some(d) => Some(In::Name(format!("{n}:{d}"), d as i32, count)),
        // 種類ごとに分かれる前の名前（minecraft:planks）を data なしで書いた材料は、同じ名前のタグとして読む（今の板材はどれも minecraft:planks のタグを持つ）。
        // 前は名前のまま送り、クライアントは手持ちの板材で作らせたが、サーバーの照合（inventory.rs）が oak_planks などと名前が違うと弾き、
        // 作った物が材料に戻っていた（12/17 #1565 Earth の MakeCountry の米びつ mc:rice_bin・材料 "minecraft:planks"）
        None if LEGACY_AS_TAG.contains(&n.as_str()) => Some(In::Tag(n, count)),
        None => Some(In::Name(n, 32767, count)),
    }
}

/// data なしで書かれたら、タグとして読む古い名前
const LEGACY_AS_TAG: &[&str] = &["minecraft:planks"];

fn unlock(v: &J) -> (i32, Option<Vec<In>>) {
    match v {
        J::Array(a) => (0, Some(a.iter().filter_map(ingredient).collect())),
        J::Object(_) => (
            match v["context"].as_str() {
                Some("PlayerInWater") => 2,
                Some("PlayerHasManyItems") => 3,
                _ => 1,
            },
            None,
        ),
        _ => (1, None),
    }
}

fn outputs(v: &J) -> Vec<(String, u16, u32)> {
    let one = |x: &J| -> Option<(String, u16, u32)> {
        if let Some(s) = x.as_str() {
            return Some((full_name(s), 1, 0));
        }
        Some((full_name(x["item"].as_str()?), x["count"].as_u64().unwrap_or(1) as u16, x["data"].as_u64().unwrap_or(0) as u32))
    };
    match v {
        J::Array(a) => a.iter().filter_map(one).collect(),
        _ => one(v).into_iter().collect(),
    }
}

/// パックの recipes/ を読む（同じ identifier は前のパックが勝つ）
pub fn load(packs: &[Pack]) -> Vec<Def> {
    let mut seen = HashSet::new();
    let mut out = vec![];
    let v120 = version_num(&J::String("1.20.0".into()));
    let mut no_unlock = 0;
    for p in packs {
        let mut list = walk_json(&p.dir, "recipes");
        list.sort_by(|a, b| a.0.cmp(&b.0));
        for (_, j) in list {
            for kind in [
                "minecraft:recipe_shaped",
                "minecraft:recipe_shapeless",
                "minecraft:recipe_furnace",
                "minecraft:recipe_brewing_mix",
                "minecraft:recipe_brewing_container",
                "minecraft:recipe_smithing_transform",
                "minecraft:recipe_smithing_trim",
            ] {
                let Some(r) = j.get(kind) else { continue };
                let Some(id) = r["description"]["identifier"].as_str() else { continue };
                if !seen.insert(id.to_string()) {
                    continue;
                }
                let k = match kind {
                    "minecraft:recipe_furnace" => Kind::Furnace,
                    "minecraft:recipe_brewing_mix" => Kind::Mix,
                    "minecraft:recipe_brewing_container" => Kind::Container,
                    "minecraft:recipe_smithing_transform" => Kind::Transform,
                    "minecraft:recipe_smithing_trim" => Kind::Trim,
                    _ => Kind::Craft,
                };
                if !matches!(k, Kind::Craft | Kind::Furnace) {
                    // 醸造・鍛冶台は unlock なし（バニラの行動パックにも無い）
                    let one = |x: &J| ingredient(x).unwrap_or(In::Empty);
                    let (inputs, outputs) = match k {
                        Kind::Mix | Kind::Container => (vec![one(&r["input"]), one(&r["reagent"])], self::outputs(&r["output"])),
                        Kind::Transform => (vec![one(&r["template"]), one(&r["base"]), one(&r["addition"])], self::outputs(&r["result"])),
                        _ => (vec![one(&r["template"]), one(&r["base"]), one(&r["addition"])], vec![]),
                    };
                    let tags: Vec<&str> = r["tags"].as_array().into_iter().flatten().filter_map(|x| x.as_str()).collect();
                    let block = tags.first().copied().unwrap_or(if matches!(k, Kind::Mix | Kind::Container) { "brewing_stand" } else { "smithing_table" });
                    out.push(Def { id: id.to_string(), block: block.to_string(), priority: 0, shape: None, inputs, outputs, unlock: (1, None), kind: k });
                    continue;
                }
                if r.get("unlock").is_none() && version_num(&j["format_version"]) >= v120 {
                    no_unlock += 1;
                    continue;
                }
                let priority = r["priority"].as_i64().unwrap_or(0) as i32;
                let ul = unlock(&r["unlock"]);
                // レシピ画面の解放（recipe_unlock.rs）
                let names = ul.1.iter().flatten().filter_map(|x| match x {
                    In::Name(n, _, _) => Some(n.clone()),
                    In::Tag(t, _) => Some(format!("tag:{t}")),
                    In::Empty => None,
                });
                super::recipe_unlock::register_addon(id, ul.0, names.collect());
                let (shape, inputs, outs) = match kind {
                    "minecraft:recipe_shaped" => {
                        let pat: Vec<Vec<char>> = r["pattern"].as_array().into_iter().flatten().filter_map(|x| x.as_str()).map(|s| s.chars().collect()).collect();
                        let w = pat.iter().map(|x| x.len()).max().unwrap_or(0);
                        let mut ins = vec![];
                        for row in &pat {
                            for x in 0..w {
                                let ch = row.get(x).copied().unwrap_or(' ');
                                ins.push(if ch == ' ' { In::Empty } else { ingredient(&r["key"][ch.to_string()]).unwrap_or(In::Empty) });
                            }
                        }
                        let sym = r["assume_symmetry"].as_bool().unwrap_or(true);
                        (Some((w as u32, pat.len() as u32, sym)), ins, outputs(&r["result"]))
                    }
                    "minecraft:recipe_shapeless" => {
                        let mut ins = vec![];
                        for x in r["ingredients"].as_array().into_iter().flatten() {
                            match ingredient(x) {
                                Some(In::Name(n, m, c)) => (0..c.max(1)).for_each(|_| ins.push(In::Name(n.clone(), m, 1))),
                                Some(In::Tag(t, c)) => (0..c.max(1)).for_each(|_| ins.push(In::Tag(t.clone(), 1))),
                                _ => {}
                            }
                        }
                        (None, ins, outputs(&r["result"]))
                    }
                    _ => (None, ingredient(&r["input"]).into_iter().collect(), outputs(&r["output"])),
                };
                for tag in r["tags"].as_array().into_iter().flatten().filter_map(|x| x.as_str()) {
                    out.push(Def { id: id.to_string(), block: tag.to_string(), priority, shape, inputs: inputs.clone(), outputs: outs.clone(), unlock: ul.clone(), kind: k });
                }
            }
        }
    }
    if no_unlock > 0 {
        eprintln!("アドオン: unlock の無い 1.20 以降のレシピ {no_unlock} 件は送らない（BDS と同じ）");
    }
    out
}

/// "名前:data" の名前だけ
fn base(n: &str) -> &str {
    match n.rfind(':') {
        Some(i) if n[..i].contains(':') => &n[..i],
        _ => n,
    }
}

fn write_in(w: &mut Writer, i: &In) {
    match i {
        In::Empty => {
            w.varu32(0).vari32(32767).vari32(0);
        }
        In::Name(n, m, c) => {
            w.varu32(1).string("name").string(n).vari32(*m).vari32(*c as i32);
        }
        In::Tag(t, c) => {
            w.varu32(1).string("item_tag").string(t).vari32(32767).vari32(*c as i32);
        }
    }
}

fn uuid(s: &str) -> [u8; 16] {
    let mut h: u64 = 0xcbf29ce484222325;
    let mut out = [0u8; 16];
    for (k, chunk) in out.chunks_mut(8).enumerate() {
        for b in s.bytes().chain([k as u8]) {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        chunk.copy_from_slice(&h.to_le_bytes());
    }
    out
}

/// 送れるレシピを番号つきで、CraftingData の 1 件の形にする。表（Tables.recipes）にも入れる。
/// 返り値: (置き換えるバニラの identifier, 形ありの各件, 形なしの各件)
pub fn encode(defs: Vec<Def>, t: &mut Tables, first_nid: u32, is_block: &dyn Fn(&str) -> bool) -> Add {
    let known = |t: &Tables, i: &In| match i {
        In::Name(n, _, _) => t.by_name(base(n)).is_some() || potion_type(n).is_some(),
        _ => true,
    };
    let mut add = Add::default();
    let mut brew_front = vec![];
    let mut cont_front = vec![];
    let mut replace = HashSet::new();
    let (mut shaped, mut shapeless) = (vec![], vec![]);
    let mut nid = first_nid;
    let mut skipped = 0;
    for d in defs {
        let ok = d.inputs.iter().all(|i| known(t, i))
            && d.outputs.iter().all(|o| t.by_name(&o.0).is_some() || potion_type(&o.0).is_some())
            && d.unlock.1.as_ref().map_or(true, |l| l.iter().all(|i| known(t, i)));
        if !ok {
            skipped += 1;
            continue;
        }
        if d.id.starts_with("minecraft:") {
            replace.insert(d.id.clone());
        }
        let id_of = |t: &Tables, n: &str| t.by_name(base(n)).map(|i| i.id);
        match d.kind {
            Kind::Mix | Kind::Container => {
                let (Some(In::Name(i, im, _)), Some(In::Name(r, rm, _)), Some((o, _, om))) = (d.inputs.first(), d.inputs.get(1), d.outputs.first()) else {
                    skipped += 1;
                    continue;
                };
                let Some(rid) = id_of(t, r) else { continue };
                let rmeta = if *rm == 32767 { 0 } else { *rm as u32 };
                if d.kind == Kind::Container {
                    let (Some(a), Some(b)) = (id_of(t, i), id_of(t, o)) else { continue };
                    add.container.push([a as i32, rid as i32, b as i32]);
                    cont_front.push((a, rid, b));
                    continue;
                }
                // potion_type は 3 種類の瓶に広げる
                let ends: Vec<(i16, u32, i16, u32)> = match (potion_type(i), potion_type(o)) {
                    (Some(a), Some(b)) => ["minecraft:potion", "minecraft:splash_potion", "minecraft:lingering_potion"]
                        .iter()
                        .filter_map(|n| id_of(t, n))
                        .map(|p| (p, a, p, b))
                        .collect(),
                    (a, b) => {
                        let pot = id_of(t, "minecraft:potion");
                        let side = |n: &str, pt: Option<u32>, m: u32| match pt {
                            Some(x) => pot.map(|p| (p, x)),
                            None => id_of(t, n).map(|x| (x, m)),
                        };
                        match (side(i, a, if *im == 32767 { 0 } else { *im as u32 }), side(o, b, *om)) {
                            (Some(x), Some(y)) => vec![(x.0, x.1, y.0, y.1)],
                            _ => vec![],
                        }
                    }
                };
                for (a, am, b, bm) in ends {
                    add.potion.push([a as i32, am as i32, rid as i32, rmeta as i32, b as i32, bm as i32]);
                    brew_front.push(super::items::Brew { input: (a, am), reagent: (rid, rmeta), output: (b, bm) });
                }
                continue;
            }
            Kind::Transform | Kind::Trim => {
                let res = d.outputs.first().and_then(|(n, c, m)| {
                    let id = id_of(t, n)?;
                    Some(Stack { id, meta: *m, count: (*c).min(255) as u8, block_rid: if is_block(n) { t.item_block(n, *m) } else { 0 }, nbt: None, stack_id: 0 })
                });
                if d.kind == Kind::Transform && res.is_none() {
                    skipped += 1;
                    continue;
                }
                let mut w = Writer::new();
                w.string(&d.id);
                for i in &d.inputs {
                    write_in(&mut w, i);
                }
                if let Some(o) = &res {
                    w.vari32(o.id as i32).u16(o.count as u16).varu32(o.meta).vari32(o.block_rid as i32);
                    w.byte_slice(&[0u8; 10]);
                }
                w.string(&d.block).varu32(nid);
                let inputs = d.inputs.iter().map(desc_of).collect();
                t.recipes.insert(nid, Recipe { id: d.id.clone(), block: d.block.clone(), inputs, outputs: res.into_iter().collect(), shape: None });
                nid += 1;
                if d.kind == Kind::Transform { add.transform.push(w.into_inner()) } else { add.trim.push(w.into_inner()) }
                continue;
            }
            _ => {}
        }
        // かまどの表（材料が名前のものだけ。tags は 1 件に 1 つなので、同じ identifier・材料の件にまとめる）
        if d.kind == Kind::Furnace {
            if let (Some(In::Name(n, m, _)), Some((o, c, om))) = (d.inputs.first(), d.outputs.first()) {
                let list = t.smelt_pack.entry(base(n).to_string()).or_default();
                let meta = if *m == 32767 { -1 } else { *m };
                match list.iter_mut().find(|x| x.id == d.id && x.in_meta == meta) {
                    Some(x) => x.tags.push(d.block.clone()),
                    None => list.push(super::items::Smelt { id: d.id.clone(), in_meta: meta, out: o.clone(), out_meta: *om, count: (*c).min(255) as u8, tags: vec![d.block.clone()] }),
                }
            }
        }
        let outs: Vec<Stack> = d
            .outputs
            .iter()
            .map(|(n, c, m)| {
                let id = t.by_name(n).unwrap().id;
                Stack { id, meta: *m, count: (*c).min(255) as u8, block_rid: if is_block(n) { t.item_block(n, *m) } else { 0 }, nbt: None, stack_id: 0 }
            })
            .collect();
        let mut w = Writer::new();
        w.string(&d.id);
        if let Some((wd, ht, _)) = d.shape {
            w.vari32(wd as i32).vari32(ht as i32);
        }
        w.varu32(d.inputs.len() as u32);
        for i in &d.inputs {
            write_in(&mut w, i);
        }
        w.varu32(outs.len() as u32);
        for o in &outs {
            w.vari32(o.id as i32).u16(o.count as u16).varu32(o.meta).vari32(o.block_rid as i32);
            w.byte_slice(&[0u8; 10]);
        }
        w.uuid(uuid(&format!("{}#{}", d.id, d.block)));
        w.string(&d.block).vari32(d.priority);
        if let Some((_, _, sym)) = d.shape {
            w.bool(sym);
        }
        w.bool(true).vari32(d.unlock.0);
        match &d.unlock.1 {
            Some(l) if d.unlock.0 == 0 => {
                w.bool(true).varu32(l.len() as u32);
                for i in l {
                    write_in(&mut w, i);
                }
            }
            _ => {
                w.bool(false);
            }
        }
        w.varu32(nid);
        // サーバーの表
        let inputs = d.inputs.iter().map(desc_of).collect();
        t.recipes.insert(nid, Recipe { id: d.id.clone(), block: d.block.clone(), inputs, outputs: outs, shape: d.shape.map(|(a, b, _)| (a, b)) });
        nid += 1;
        if d.shape.is_some() {
            shaped.push(w.into_inner());
        } else {
            shapeless.push(w.into_inner());
        }
    }
    // 置き換えたバニラのレシピは表から外す
    let gone: Vec<u32> = t.recipes.iter().filter(|(k, r)| **k < first_nid && replace.contains(&r.id)).map(|(k, _)| *k).collect();
    for k in gone {
        t.recipes.remove(&k);
    }
    t.recipe_replaced = replace.clone();
    // 醸造台の表: パックのものを先に（同じ入力・材料のバニラは外す）
    if !brew_front.is_empty() {
        t.brewing.retain(|b| !brew_front.iter().any(|x| x.input == b.input && x.reagent == b.reagent));
        brew_front.append(&mut t.brewing);
        t.brewing = brew_front;
    }
    if !cont_front.is_empty() {
        t.brewing_containers.retain(|b| !cont_front.iter().any(|x| x.0 == b.0 && x.1 == b.1));
        cont_front.append(&mut t.brewing_containers);
        t.brewing_containers = cont_front;
    }
    eprintln!(
        "アドオン: レシピ 形あり {}・形なし {}・醸造 {}+{}・鍛冶台 {}+{}（無いアイテムを使うもの {skipped} 件は送らない・バニラの置き換え {}）",
        shaped.len(),
        shapeless.len(),
        add.potion.len(),
        add.container.len(),
        add.transform.len(),
        add.trim.len(),
        replace.len()
    );
    add.replace = replace;
    add.shaped = shaped;
    add.shapeless = shapeless;
    add
}

fn desc_of(i: &In) -> (Descriptor, u32) {
    match i {
        In::Empty => (Descriptor::Any, 0),
        In::Name(n, m, c) => (Descriptor::Item { name: base(n).to_string(), meta: if *m == 32767 { None } else { Some(*m as u32) } }, *c),
        In::Tag(tg, c) => (Descriptor::Tag(tg.clone()), *c),
    }
}

#[cfg(test)]
mod brew_tests {
    use super::*;

    #[test]
    fn legacy_planks_is_tag() {
        // 12/17 #1565 米びつ: data なしの minecraft:planks はタグ、data 付きは名前のまま
        let j: J = serde_json::from_str(r#"{"item":"minecraft:planks"}"#).unwrap();
        assert!(matches!(ingredient(&j), Some(In::Tag(t, 1)) if t == "minecraft:planks"));
        let j: J = serde_json::from_str(r#"{"item":"minecraft:planks","data":2}"#).unwrap();
        assert!(matches!(ingredient(&j), Some(In::Name(n, 2, 1)) if n == "minecraft:planks:2"));
        let j: J = serde_json::from_str(r#"{"item":"minecraft:oak_planks"}"#).unwrap();
        assert!(matches!(ingredient(&j), Some(In::Name(n, 32767, 1)) if n == "minecraft:oak_planks"));
    }

    #[test]
    fn potion_types() {
        // バニラの行動パックの名前（大文字の "Thick" もある）と CraftingData の meta
        assert_eq!(potion_type("minecraft:potion_type:awkward"), Some(4));
        assert_eq!(potion_type("minecraft:potion_type:Thick"), Some(3));
        assert_eq!(potion_type("minecraft:potion_type:long_leaping"), Some(10));
        assert_eq!(potion_type("minecraft:potion_type:strength"), Some(31));
        assert_eq!(potion_type("minecraft:potion_type:infested"), Some(46));
        assert_eq!(potion_type("minecraft:potion"), None);
    }
}
