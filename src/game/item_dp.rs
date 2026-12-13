//! 品の動的プロパティ（ItemStack.setDynamicProperty）を BDS の形から KDS の形へ移す。
//!
//! - BDS: 品の tag の `DynamicProperties` = { <パックの uuid>: { <キー>: 値 } }。
//!   値の形は、真偽が Byte、数が Double、文字が String、ベクトルが Float 3 つの List。
//! - KDS: 品の tag の `karo_dp` = JSON の文字 { <キー>: 値 }。パックで分けない。ベクトルは [x, y, z]。
//!
//! 12/13 Earth: KDS は `DynamicProperties` を tag に残したまま、スクリプトには karo_dp しか見せていなかった。
//! そのため BDS から来た品のアドオンの値が、全部空に見えた（MakeCountry のバックパックの中身・装備の値など）。
//! 品を NBT から読むとき（inventory::stack_from_nbt）に `adopt` で 1 回だけ移す。
//! スクリプトに渡すとき（host/inventory.rs の item_json_in）にも、移っていない物があれば同じように移す。
//!
//! 両方ある品（空に見えた品に、KDS で新しく値を書いた）の合わせ方:
//! - キーごとに karo_dp（KDS で書いた値）を優先する。
//! - 分けて入れる組（`<p>:len` と `<p>_<数>`。MakeCountry の saveSplit）は、どちらか一方の組だけを丸ごと使う
//!   （混ぜると JSON が壊れる）。karo_dp に組の鍵が 1 つでもあれば、karo_dp の組を使う。
//! - karo_dp の値で隠れた BDS の値があれば、元の `DynamicProperties` を丸ごと `karo_dp_bds_old` に残す
//!   （スクリプトにもクライアントにも見せない。戻すときに使う）。

use crate::proto::nbt::{Compound, Value};
use serde_json::{Map, Value as J};

/// BDS の品の動的プロパティ（tag の中）
pub const BDS_KEY: &str = "DynamicProperties";
/// KDS の品の動的プロパティ（tag の中。JSON の文字）
pub const KARO_KEY: &str = "karo_dp";
/// 合わせたときに karo_dp の値で隠れた、元の BDS の DynamicProperties
pub const SHADOW_KEY: &str = "karo_dp_bds_old";

/// BDS の値 1 つ → karo_dp の JSON の値
fn value_json(v: &Value) -> Option<J> {
    Some(match v {
        Value::Byte(b) => J::Bool(*b != 0),
        Value::Double(d) => serde_json::Number::from_f64(*d).map(J::Number)?,
        Value::Float(f) => serde_json::Number::from_f64(*f as f64).map(J::Number)?,
        Value::Short(i) => (*i).into(),
        Value::Int(i) => (*i).into(),
        Value::Long(i) => (*i).into(),
        Value::String(s) => s.clone().into(),
        Value::List(_, l) if l.len() == 3 => {
            let f = |v: &Value| match v {
                Value::Float(f) => serde_json::Number::from_f64(*f as f64),
                Value::Double(d) => serde_json::Number::from_f64(*d),
                _ => None,
            };
            J::Array(vec![J::Number(f(&l[0])?), J::Number(f(&l[1])?), J::Number(f(&l[2])?)])
        }
        _ => return None,
    })
}

/// BDS の DynamicProperties（パック → キー → 値）→ キー → 値。パックが違って同じキーがあれば、先のパックを使う
pub fn bds_to_map(dp: &Compound) -> Map<String, J> {
    let mut m = Map::new();
    for (_, pv) in &dp.0 {
        let Value::Compound(kv) = pv else { continue };
        for (k, x) in &kv.0 {
            if m.contains_key(k) {
                continue;
            }
            if let Some(j) = value_json(x) {
                m.insert(k.clone(), j);
            }
        }
    }
    m
}

/// 分けて入れる組の頭（`<p>:len` → p、`<p>_<数>` → p）
fn split_prefix(k: &str) -> Option<&str> {
    if let Some(p) = k.strip_suffix(":len") {
        return Some(p);
    }
    let (p, n) = k.rsplit_once('_')?;
    (!n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).then_some(p)
}

/// old（BDS）に new（karo_dp）を重ねる。返すのは（合わせた物, 隠れた BDS の値があったか）
pub fn merge(mut old: Map<String, J>, new: &Map<String, J>) -> (Map<String, J>, bool) {
    let mut shadowed = false;
    // karo_dp が持つ組（old にも `<p>:len` がある物）は、old の組を丸ごと外す
    let mut groups: Vec<&str> = new.keys().filter_map(|k| split_prefix(k)).filter(|p| old.contains_key(&format!("{p}:len"))).collect();
    groups.sort_unstable();
    groups.dedup();
    for p in groups {
        let gone: Vec<String> = old.keys().filter(|k| split_prefix(k) == Some(p)).cloned().collect();
        for k in gone {
            let v = old.remove(&k);
            if v.as_ref() != new.get(&k) {
                shadowed = true;
            }
        }
    }
    for (k, v) in new {
        if let Some(o) = old.insert(k.clone(), v.clone()) {
            if &o != v {
                shadowed = true;
            }
        }
    }
    (old, shadowed)
}

/// 品の tag に BDS の DynamicProperties があれば karo_dp へ移す（DynamicProperties は消す）。移したら true。
/// karo_dp が読めない（壊れている）ときは karo_dp をそのままにし、DynamicProperties は SHADOW_KEY へどける。
pub fn adopt(tag: &mut Compound) -> bool {
    let Some(i) = tag.0.iter().position(|(k, _)| k == BDS_KEY) else { return false };
    let (_, bds) = tag.0.remove(i);
    let Value::Compound(bds) = bds else { return true };
    let old = bds_to_map(&bds);
    let new: Option<Map<String, J>> = match tag.str(KARO_KEY) {
        None => Some(Map::new()),
        Some(s) => serde_json::from_str::<J>(s).ok().and_then(|v| match v {
            J::Object(o) => Some(o),
            _ => None,
        }),
    };
    let Some(new) = new else {
        tag.insert(SHADOW_KEY, Value::Compound(bds));
        return true;
    };
    let (merged, shadowed) = merge(old, &new);
    tag.0.retain(|(k, _)| k != KARO_KEY);
    if !merged.is_empty() {
        tag.insert(KARO_KEY, Value::String(J::Object(merged).to_string()));
    }
    if shadowed {
        tag.insert(SHADOW_KEY, Value::Compound(bds));
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bds(kv: Vec<(&str, Value)>) -> Compound {
        Compound::new().with("362df8ab-0aa0-43ff-b4b7-2469abecb558", Value::Compound(Compound(kv.into_iter().map(|(k, v)| (k.to_string(), v)).collect())))
    }

    #[test]
    fn moves_bds_only() {
        let mut tag = Compound::new().with("display", Value::Compound(Compound::new())).with(
            BDS_KEY,
            Value::Compound(bds(vec![
                ("bp:data:len", Value::Double(1.0)),
                ("bp:data_0", Value::String("[1,2]".into())),
                ("flag", Value::Byte(1)),
                ("pos", Value::List(5, vec![Value::Float(1.0), Value::Float(2.0), Value::Float(3.0)])),
            ])),
        );
        assert!(adopt(&mut tag));
        assert!(tag.get(BDS_KEY).is_none());
        assert!(tag.get(SHADOW_KEY).is_none());
        let j: J = serde_json::from_str(tag.str(KARO_KEY).unwrap()).unwrap();
        assert_eq!(j, serde_json::json!({"bp:data:len": 1.0, "bp:data_0": "[1,2]", "flag": true, "pos": [1.0, 2.0, 3.0]}));
        // 2 回目は何もしない
        assert!(!adopt(&mut tag));
    }

    #[test]
    fn both_split_group_whole_from_karo() {
        let mut tag = Compound::new()
            .with(
                BDS_KEY,
                Value::Compound(bds(vec![
                    ("bp:data:len", Value::Double(3.0)),
                    ("bp:data_0", Value::String("[\"o".into())),
                    ("bp:data_1", Value::String("ld".into())),
                    ("bp:data_2", Value::String("\"]".into())),
                    ("level", Value::Double(5.0)),
                    ("owner", Value::String("a".into())),
                ])),
            )
            .with(KARO_KEY, Value::String(r#"{"bp:data:len":1,"bp:data_0":"[\"new\"]","owner":"b"}"#.into()));
        assert!(adopt(&mut tag));
        let j: J = serde_json::from_str(tag.str(KARO_KEY).unwrap()).unwrap();
        assert_eq!(j, serde_json::json!({"bp:data:len": 1, "bp:data_0": "[\"new\"]", "owner": "b", "level": 5.0}));
        // 古い組は丸ごと残る
        let Some(Value::Compound(old)) = tag.get(SHADOW_KEY) else { panic!() };
        assert_eq!(bds_to_map(old)["bp:data_2"], J::String("\"]".into()));
        assert!(tag.get(BDS_KEY).is_none());
    }

    #[test]
    fn same_values_no_shadow() {
        let mut tag = Compound::new().with(BDS_KEY, Value::Compound(bds(vec![("k", Value::String("v".into()))]))).with(KARO_KEY, Value::String(r#"{"k":"v","n":2}"#.into()));
        assert!(adopt(&mut tag));
        assert!(tag.get(SHADOW_KEY).is_none());
        let j: J = serde_json::from_str(tag.str(KARO_KEY).unwrap()).unwrap();
        assert_eq!(j, serde_json::json!({"k": "v", "n": 2}));
    }

    #[test]
    fn broken_karo_dp_keeps_both() {
        let mut tag = Compound::new().with(BDS_KEY, Value::Compound(bds(vec![("k", Value::String("v".into()))]))).with(KARO_KEY, Value::String("{broken".into()));
        assert!(adopt(&mut tag));
        assert_eq!(tag.str(KARO_KEY), Some("{broken"));
        assert!(tag.get(SHADOW_KEY).is_some());
        assert!(tag.get(BDS_KEY).is_none());
    }

    fn vanilla() -> &'static crate::game::items::Tables {
        static T: std::sync::OnceLock<crate::game::items::Tables> = std::sync::OnceLock::new();
        T.get_or_init(|| crate::game::items::Tables::load(&crate::data::vanilla_items()))
    }

    /// BDS の形の品を読む → karo_dp になる・保存に DynamicProperties が残らない・クライアントへ送らない
    #[test]
    fn stack_load_save_send() {
        let t = vanilla();
        let item = Compound::new()
            .with("Count", Value::Byte(1))
            .with("Damage", Value::Short(0))
            .with("Name", Value::String("minecraft:diamond_sword".into()))
            .with("Slot", Value::Byte(3))
            .with("tag", Value::Compound(Compound::new().with(BDS_KEY, Value::Compound(bds(vec![("karo:level", Value::Double(7.0))])))));
        let (slot, st) = crate::game::inventory::stack_from_nbt(&item, t).unwrap();
        assert_eq!(slot, 3);
        let n = st.nbt.as_ref().unwrap();
        assert!(n.get(BDS_KEY).is_none());
        assert_eq!(serde_json::from_str::<J>(n.str(KARO_KEY).unwrap()).unwrap(), serde_json::json!({"karo:level": 7.0}));
        let blocks = crate::data::Blocks::load();
        let saved = crate::game::inventory::stack_to_nbt(&st, 3, t, &blocks);
        assert!(saved.compound("tag").unwrap().get(BDS_KEY).is_none());
        // クライアントへ: まだ移っていない物・残した元の値も送らない
        let raw = Compound::new().with(BDS_KEY, Value::Compound(bds(vec![("k", Value::String("x".repeat(1000)))]))).with(SHADOW_KEY, Value::Compound(Compound::new())).with(KARO_KEY, Value::String("{}".into()));
        let mut w = crate::proto::io::Writer::new();
        crate::game::items::write_extra(&mut w, &Some(raw), false);
        let b = w.into_inner();
        assert!(b.len() < 100, "送った: {} バイト", b.len());
    }

    /// 本物の記録で試す: KARO_ITEM_DP_SAMPLE=<.dat のあるフォルダ> cargo test --lib item_dp::tests::real_files -- --nocapture
    /// 品の tag の DynamicProperties を全部移し、分けて入れた組（:len と _i）が JSON として読めることを確かめる
    #[test]
    fn real_files() {
        let Ok(dir) = std::env::var("KARO_ITEM_DP_SAMPLE") else { return };
        fn walk(v: &Value, f: &mut dyn FnMut(&mut Compound)) {
            match v {
                Value::Compound(c) => {
                    if let Some(Value::Compound(tag)) = c.get("tag") {
                        let mut tag = tag.clone();
                        f(&mut tag);
                    }
                    for (_, x) in &c.0 {
                        walk(x, f);
                    }
                }
                Value::List(_, l) => l.iter().for_each(|x| walk(x, f)),
                _ => {}
            }
        }
        let (mut files, mut moved, mut groups, mut shadowed) = (0, 0, 0, 0);
        for e in std::fs::read_dir(&dir).unwrap() {
            let p = e.unwrap().path();
            if p.extension().and_then(|x| x.to_str()) != Some("dat") {
                continue;
            }
            let b = std::fs::read(&p).unwrap();
            let c = crate::proto::nbt::read_compound(&mut crate::proto::io::Reader::new(&b), crate::proto::nbt::Enc::LittleEndian).unwrap();
            files += 1;
            walk(&Value::Compound(c), &mut |tag| {
                if !adopt(tag) {
                    return;
                }
                moved += 1;
                shadowed += tag.get(SHADOW_KEY).is_some() as usize;
                let Some(s) = tag.str(KARO_KEY) else { return };
                let m: Map<String, J> = serde_json::from_str(s).expect("karo_dp が JSON でない");
                for k in m.keys().filter_map(|k| k.strip_suffix(":len")) {
                    let n = m[&format!("{k}:len")].as_f64().unwrap() as usize;
                    let joined: String = (0..n).map(|i| m.get(&format!("{k}_{i}")).and_then(|v| v.as_str()).unwrap_or("")).collect();
                    serde_json::from_str::<J>(&joined).unwrap_or_else(|e| panic!("{}: {k} が JSON に戻らない: {e}", p.display()));
                    groups += 1;
                }
            });
        }
        eprintln!("{files} 人・移した品 {moved}・組 {groups}・元の値を残した品 {shadowed}");
        assert!(moved > 0);
    }
}

