//! 古いブロックの名前・状態を今の版へ読み替える（BDS がワールド・構造物を読むときと同じ読み替え）。
//!
//! 表は pmmp/BedrockBlockUpgradeSchema（CC0）の nbt_upgrade_schema を 1 つにまとめたもの（data/block_upgrade/）。
//! 手順は df-mc/worldupgrader（MIT）の blockupgrader と同じ: 表を版の順に当て、各表で
//! remappedStates（状態ごとの置き換え）→ renamedIds / flattenedProperties（名前）→ 足す・消す・名前を変える・値を変える。
//! 例: minecraft:planks {wood_type: birch} → minecraft:birch_planks。
//!
//! 読み替えるのは 1 か所（`crate::data::Blocks::resolve`）。そこを通らない名前は読み替えない。

use crate::proto::nbt::{Compound, Value};
use serde_json::Value as J;
use std::collections::HashMap;
use std::sync::OnceLock;

struct Flatten {
    prefix: String,
    prop: String,
    suffix: String,
    remaps: HashMap<String, String>,
    ty: String,
}

struct Remap {
    old: Vec<(String, Value)>,
    new_name: Option<String>,
    new_flat: Option<Flatten>,
    new: Vec<(String, Value)>,
    copied: Vec<String>,
}

#[derive(Default)]
struct Schema {
    id: i32,
    renamed: HashMap<String, String>,
    added: HashMap<String, Vec<(String, Value)>>,
    removed: HashMap<String, Vec<String>>,
    renamed_props: HashMap<String, Vec<(String, String)>>,
    /// 名前 → 状態 → [(古い値, 新しい値)]
    values: HashMap<String, HashMap<String, Vec<(Value, Value)>>>,
    flattened: HashMap<String, Flatten>,
    remapped: HashMap<String, Vec<Remap>>,
}

fn tag(j: &J) -> Option<Value> {
    if let Some(b) = j.get("byte") {
        return Some(Value::Byte(b.as_i64()? as u8 as i8));
    }
    if let Some(i) = j.get("int") {
        return Some(Value::Int(i.as_i64()? as i32));
    }
    j.get("string").and_then(|s| s.as_str()).map(|s| Value::String(s.to_string()))
}

fn tags(j: &J) -> Vec<(String, Value)> {
    j.as_object().map(|o| o.iter().filter_map(|(k, v)| Some((k.clone(), tag(v)?))).collect()).unwrap_or_default()
}

fn flatten(j: &J) -> Option<Flatten> {
    let o = j.as_object()?;
    Some(Flatten {
        prefix: o.get("prefix")?.as_str()?.to_string(),
        prop: o.get("flattenedProperty")?.as_str()?.to_string(),
        suffix: o.get("suffix").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        remaps: o.get("flattenedValueRemaps").and_then(|v| v.as_object()).map(|m| m.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect()).unwrap_or_default(),
        ty: o.get("flattenedPropertyType").and_then(|v| v.as_str()).unwrap_or("string").to_string(),
    })
}

fn parse(j: &J) -> Schema {
    let n = |k: &str| j[k].as_i64().unwrap_or(0) as i32;
    let mut s = Schema { id: (n("maxVersionMajor") << 24) | (n("maxVersionMinor") << 16) | (n("maxVersionPatch") << 8) | n("maxVersionRevision"), ..Default::default() };
    let obj = |k: &str| j[k].as_object().cloned().unwrap_or_default();
    for (b, v) in obj("renamedIds") {
        if let Some(v) = v.as_str() {
            s.renamed.insert(b, v.to_string());
        }
    }
    for (b, v) in obj("addedProperties") {
        s.added.insert(b, tags(&v));
    }
    for (b, v) in obj("removedProperties") {
        s.removed.insert(b, v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default());
    }
    for (b, v) in obj("renamedProperties") {
        s.renamed_props.insert(b, v.as_object().map(|o| o.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect()).unwrap_or_default());
    }
    let index: HashMap<String, Vec<(Value, Value)>> = obj("remappedPropertyValuesIndex")
        .into_iter()
        .map(|(k, v)| (k, v.as_array().map(|a| a.iter().filter_map(|p| Some((tag(&p["old"])?, tag(&p["new"])?))).collect()).unwrap_or_default()))
        .collect();
    for (b, v) in obj("remappedPropertyValues") {
        let m = v.as_object().map(|o| o.iter().filter_map(|(p, key)| Some((p.clone(), index.get(key.as_str()?)?.clone()))).collect()).unwrap_or_default();
        s.values.insert(b, m);
    }
    for (b, v) in obj("flattenedProperties") {
        if let Some(f) = flatten(&v) {
            s.flattened.insert(b, f);
        }
    }
    for (b, v) in obj("remappedStates") {
        let list = v
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|r| Remap {
                        old: tags(&r["oldState"]),
                        new_name: r["newName"].as_str().map(String::from),
                        new_flat: flatten(&r["newFlattenedName"]),
                        new: tags(&r["newState"]),
                        copied: r["copiedState"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        s.remapped.insert(b, list);
    }
    s
}

fn schemas() -> &'static [Schema] {
    static S: OnceLock<Vec<Schema>> = OnceLock::new();
    S.get_or_init(|| {
        let all: J = serde_json::from_str(include_str!("../../data/block_upgrade/nbt_upgrade_schema.json")).expect("block_upgrade");
        let mut v: Vec<Schema> = all.as_array().map(|a| a.iter().map(parse).collect()).unwrap_or_default();
        v.sort_by_key(|s| s.id);
        v
    })
}

/// 表の最後の版（これより新しい版のブロックは読み替えない）
/// 1.13 より前の数字の ID と meta（pmmp の id_meta_to_nbt/1.12.0.bin・block_legacy_id_map.json）。
/// 名前 → [(meta, 1.12 の状態)]、数字 → 名前。使うときに 1 回だけ読む（古いワールド・状態の足りない古い名前のときだけ）。
struct Legacy {
    by_name: HashMap<String, Vec<(u16, Compound)>>,
    ids: HashMap<u16, String>,
    version: i32,
}

fn legacy() -> &'static Legacy {
    static L: OnceLock<Legacy> = OnceLock::new();
    L.get_or_init(|| {
        let mut l = Legacy { by_name: HashMap::new(), ids: HashMap::new(), version: 0 };
        let mut r = crate::proto::io::Reader::new(include_bytes!("../../data/block_upgrade/id_meta_1.12.0.bin"));
        let n = r.varu32().unwrap_or(0);
        'all: for _ in 0..n {
            let Ok(len) = r.varu32() else { break };
            let Ok(name) = r.take(len as usize).map(|b| String::from_utf8_lossy(b).into_owned()) else { break };
            let Ok(m) = r.varu32() else { break };
            let mut v = Vec::with_capacity(m as usize);
            for _ in 0..m {
                let Ok(meta) = r.varu32() else { break 'all };
                let Ok((_, Value::Compound(c))) = crate::proto::nbt::read_root(&mut r, crate::proto::nbt::Enc::LittleEndian) else { break 'all };
                if let Some(Value::Int(ver)) = c.get("version") {
                    l.version = *ver;
                }
                let st = match c.get("states") {
                    Some(Value::Compound(s)) => s.clone(),
                    _ => Compound::new(),
                };
                v.push((meta as u16, st));
            }
            l.by_name.insert(name, v);
        }
        let ids: HashMap<String, String> = serde_json::from_str(include_str!("../../data/block_upgrade/legacy_id_map.json")).unwrap_or_default();
        l.ids = ids.into_iter().filter_map(|(k, v)| Some((k.parse().ok()?, v))).collect();
        l
    })
}

/// 1.12 の表の版（17563649）。legacy_defaults・legacy_id_meta の状態はこの版の形。
pub fn legacy_version() -> i32 {
    legacy().version
}

/// 古い名前の 1.12 での既定の状態（meta 0）。BDS は状態の足りない古い名前をこれで埋めて読み替える（planks → oak_planks・wool → white_wool）。
pub fn legacy_defaults(name: &str) -> Option<&'static Compound> {
    legacy().by_name.get(name)?.iter().find(|(m, _)| *m == 0).map(|(_, c)| c)
}

/// 1.13 より前の数字の ID と meta → (名前, 1.12 の状態)。無い meta は meta 0。
pub fn legacy_id_meta(id: u16, meta: u16) -> Option<(&'static str, &'static Compound)> {
    let name = legacy().ids.get(&id)?;
    Some((name.as_str(), legacy_meta(name, meta)?))
}

/// 名前と meta（古いパレットの {name, val}）→ 1.12 の状態。無い meta は meta 0。
pub fn legacy_meta(name: &str, meta: u16) -> Option<&'static Compound> {
    let list = legacy().by_name.get(name)?;
    list.iter().find(|(m, _)| *m == meta).or_else(|| list.iter().find(|(m, _)| *m == 0)).map(|(_, c)| c)
}

/// BDS の ScriptAPI が見せる「消えた状態」（data/block_alias.json。作り方は tools/block-alias/make.py）。
/// red_wool は {"color":"red"}、brick_slab は top_slot_bit（minecraft:vertical_half の写し）と stone_slab_type を見せ、
/// withState・resolve でこれを変えると別の名前になる（red_wool + color blue → blue_wool）。
pub enum Alias {
    /// 名前で決まる値と、値 → 行き先の名前
    Fixed(J, &'static HashMap<String, String>),
    /// 今の状態の写し: 今の状態の名前、[(今の値, 見せる値)]
    Mirror(String, Vec<(J, J)>),
}

struct AliasTable {
    fams: Vec<HashMap<String, String>>,
    by_name: HashMap<String, Vec<(String, J)>>,
    order: HashMap<String, Vec<String>>,
}

fn alias_table() -> &'static AliasTable {
    static T: OnceLock<AliasTable> = OnceLock::new();
    T.get_or_init(|| {
        let j: J = serde_json::from_str(include_str!("../../data/block_alias.json")).expect("block_alias");
        let fams = j["f"].as_array().map(|a| a.iter().map(|f| serde_json::from_value(f.clone()).unwrap_or_default()).collect()).unwrap_or_default();
        let by_name = j["b"].as_object().map(|o| o.iter().map(|(n, e)| (n.clone(), e.as_object().map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect()).unwrap_or_default())).collect()).unwrap_or_default();
        let order = j["o"].as_object().map(|o| o.iter().map(|(n, v)| (n.clone(), serde_json::from_value(v.clone()).unwrap_or_default())).collect()).unwrap_or_default();
        AliasTable { fams, by_name, order }
    })
}

/// getAllStates の並び（BDS の登録順）。名前順と同じなら None
pub fn state_order(name: &str) -> Option<&'static [String]> {
    alias_table().order.get(name).map(|v| v.as_slice())
}

/// その名前の消えた状態（無ければ空）
pub fn aliases(name: &str) -> Vec<(&'static str, Alias)> {
    let t = alias_table();
    let Some(list) = t.by_name.get(name) else { return vec![] };
    list.iter()
        .filter_map(|(k, v)| {
            let a = match v[0].as_i64()? {
                0 => Alias::Fixed(v[1].clone(), t.fams.get(v[2].as_u64()? as usize)?),
                _ => Alias::Mirror(
                    v[1].as_str()?.to_string(),
                    v[2].as_object()?.iter().filter_map(|(rv, av)| Some((serde_json::from_str(rv).ok()?, av.clone()))).collect(),
                ),
            };
            Some((k.as_str(), a))
        })
        .collect()
}

pub fn latest() -> i32 {
    schemas().last().map(|s| s.id).unwrap_or(0)
}

fn remove(c: &mut Compound, k: &str) -> Option<Value> {
    let i = c.0.iter().position(|(n, _)| n == k)?;
    Some(c.0.remove(i).1)
}

/// 平らにする（状態の値を名前に入れる）。値が無ければ名前は変えない
fn flat(f: &Flatten, name: &str, props: &mut Compound) -> String {
    let key = match (f.ty.as_str(), props.get(&f.prop)) {
        ("string", Some(Value::String(v))) => v.clone(),
        ("int", Some(Value::Int(v))) => v.to_string(),
        ("byte", Some(Value::Byte(v))) => (*v as u8).to_string(),
        _ => return name.to_string(),
    };
    remove(props, &f.prop);
    let v = f.remaps.get(&key).cloned().unwrap_or(key);
    format!("{}{}{}", f.prefix, v, f.suffix)
}

fn new_value(s: &Schema, name: &str, prop: &str, old: &Value) -> Value {
    s.values.get(name).and_then(|m| m.get(prop)).and_then(|l| l.iter().find(|(o, _)| o == old)).map(|(_, n)| n.clone()).unwrap_or_else(|| old.clone())
}

/// 古いブロックを今の版へ。`version` はブロックの NBT の version（無ければ 0 = いちばん古い）。変わらなければ None。
pub fn upgrade(name: &str, states: &Compound, version: i32) -> Option<(String, Compound)> {
    let list = schemas();
    if list.last().is_none_or(|s| version > s.id) {
        return None;
    }
    let (mut name, mut props) = (name.to_string(), states.clone());
    let mut changed = false;
    for s in list {
        if version > s.id {
            continue;
        }
        // 状態ごとの置き換え
        if let Some(remaps) = s.remapped.get(&name) {
            let hit = remaps.iter().find(|r| r.old.len() <= props.0.len() && r.old.iter().all(|(k, v)| props.get(k) == Some(v)));
            if let Some(r) = hit {
                let mut np = Compound(r.new.clone());
                for k in &r.copied {
                    if let Some(v) = props.get(k) {
                        np.insert(k.clone(), v.clone());
                    }
                }
                let nn = match (&r.new_name, &r.new_flat) {
                    (Some(n), _) if !n.is_empty() => n.clone(),
                    (_, Some(f)) => flat(f, &name, &mut props.clone()),
                    _ => name.clone(),
                };
                name = nn;
                props = np;
                changed = true;
                continue;
            }
        }
        let old = name.clone();
        if let Some(n) = s.renamed.get(&old) {
            name = n.clone();
            changed = true;
        } else if let Some(f) = s.flattened.get(&old) {
            // 名前が同じに戻る値（quartz_block の chisel_type=default → quartz_block）でも、状態を 1 つ消したので変わった
            // （前は変わっていない扱いで読み替えが捨てられ、1.20.80 のロビーの石英ブロックが表に無いまま残っていた。12/14）
            let before = props.0.len();
            let n = flat(f, &old, &mut props);
            changed |= n != old || props.0.len() != before;
            name = n;
        }
        if let Some(add) = s.added.get(&old) {
            for (k, v) in add {
                if props.get(k).is_none() {
                    props.insert(k.clone(), v.clone());
                    changed = true;
                }
            }
        }
        if let Some(rm) = s.removed.get(&old) {
            for k in rm {
                changed |= remove(&mut props, k).is_some();
            }
        }
        if let Some(rn) = s.renamed_props.get(&old) {
            for (from, to) in rn {
                if let Some(v) = remove(&mut props, from) {
                    let nv = new_value(s, &old, from, &v);
                    props.insert(to.clone(), nv);
                    changed = true;
                }
            }
        }
        if let Some(m) = s.values.get(&old) {
            for p in m.keys() {
                if let Some(v) = props.get(p).cloned() {
                    let nv = new_value(s, &old, p, &v);
                    if nv != v {
                        props.insert(p.clone(), nv);
                        changed = true;
                    }
                }
            }
        }
    }
    changed.then_some((name, props))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn planks_birch() {
        let st = Compound::new().with("wood_type", Value::String("birch".into()));
        let (n, p) = upgrade("minecraft:planks", &st, 0).unwrap();
        assert_eq!(n, "minecraft:birch_planks");
        assert!(p.0.is_empty());
    }
    #[test]
    fn grass_renamed() {
        let (n, _) = upgrade("minecraft:grass", &Compound::new(), 0).unwrap();
        assert_eq!(n, "minecraft:grass_block");
    }
    #[test]
    fn legacy_ids() {
        assert_eq!(legacy_id_meta(35, 14).map(|(n, s)| (n, s.get("color").cloned())), Some(("minecraft:wool", Some(Value::String("red".into())))));
        let (n, s) = legacy_id_meta(5, 2).unwrap();
        let (n, _) = upgrade(n, s, legacy_version()).unwrap();
        assert_eq!(n, "minecraft:birch_planks");
        assert_eq!(legacy_defaults("minecraft:log").and_then(|c| c.get("old_log_type").cloned()), Some(Value::String("oak".into())));
    }
    #[test]
    fn legacy_subchunk() {
        // version 2: 数字の ID と meta。0 番に赤い羊毛（35:14）、1 番に石（1:0）、残りは空気
        let mut b = vec![2u8];
        let mut ids = vec![0u8; 4096];
        ids[0] = 35;
        ids[1] = 1;
        b.extend_from_slice(&ids);
        let mut meta = vec![0u8; 2048];
        meta[0] = 14;
        b.extend_from_slice(&meta);
        let sc = crate::world::bedrock::decode_legacy_subchunk(&b).unwrap();
        let l = &sc.layers[0];
        assert_eq!(l.palette.len(), 3);
        let c = crate::proto::nbt::read_compound(&mut crate::proto::io::Reader::new(&l.palette[0]), crate::proto::nbt::Enc::LittleEndian).unwrap();
        assert_eq!(c.str("name"), Some("minecraft:wool"));
        let (n, _) = upgrade("minecraft:wool", c.compound("states").unwrap(), legacy_version()).unwrap();
        assert_eq!(n, "minecraft:red_wool");
        let bits = (l.header >> 1) as usize;
        assert_eq!(l.words[0] & ((1 << bits) - 1), 0);
        assert_eq!((l.words[0] >> bits) & ((1 << bits) - 1), 1);
        assert_eq!((l.words[0] >> (2 * bits)) & ((1 << bits) - 1), 2);
        // 書いて読み直せる
        let e = crate::world::bedrock::encode_subchunk(&sc);
        assert!(crate::world::bedrock::decode_subchunk(&e).is_some());
    }
    #[test]
    fn alias_wool() {
        let a = aliases("minecraft:red_wool");
        let Some((k, Alias::Fixed(v, to))) = a.first() else { panic!() };
        assert_eq!((*k, v.as_str()), ("color", Some("red")));
        assert_eq!(to.get("\"blue\"").map(String::as_str), Some("minecraft:blue_wool"));
        assert!(aliases("minecraft:brick_slab").iter().any(|(k, a)| *k == "top_slot_bit" && matches!(a, Alias::Mirror(r, _) if r == "minecraft:vertical_half")));
    }
    /// 平らにして同じ名前に戻る値（quartz_block chisel_type=default）も読み替える（12/14 ロビー (-48,114,97)）
    #[test]
    fn flatten_to_same_name() {
        let st = Compound::new().with("chisel_type", Value::String("default".into())).with("pillar_axis", Value::String("y".into()));
        let (n, p) = upgrade("minecraft:quartz_block", &st, 18108419).unwrap();
        assert_eq!(n, "minecraft:quartz_block");
        assert!(p.get("chisel_type").is_none());
        assert_eq!(p.get("pillar_axis"), Some(&Value::String("y".into())));
    }
    #[test]
    fn new_version_untouched() {
        assert!(upgrade("minecraft:stone", &Compound::new(), i32::MAX).is_none());
    }
}
