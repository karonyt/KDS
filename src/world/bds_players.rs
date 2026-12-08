//! BDS のプレイヤーの記録（player_<MsaId|SelfSignedId> → player_server_<uuid>）を karo が読める形に出しておく。
//!
//! 12/8: karo はプレイヤーを <ワールド>/players/<xuid|name-名前>.dat から読むが、BDS から取り込んだワールドには
//! それが無く、BDS の記録（globals.kwg の player_server_*）は読んでいなかった。Earth を karo に替えると、
//! 全員の持ち物・エンダーチェスト・経験値・出現地点などが空から始まり、次の保存で空のまま書かれる（BDS へ戻しても空）。
//!
//! 取り込み（karo-world import）と、karo が起きたとき（無ければ）に、globals.kwg を 1 回なめて
//!   <ワールド>/bds-players/index.json   {"<MsaId|SelfSignedId>": "player_server_<uuid>"}
//!   <ワールド>/bds-players/<player_server_…>.dat   元の NBT（そのまま）
//! を作る。入ってきた人に players/ の .dat が無ければ、ここから読む（session.rs の load_data）。
//! 元の記録は globals.kwg に残るので、karo-world export はこれまでどおりそこへ karo の欄を重ねる。

use super::kwf;
use crate::proto::io::Reader;
use crate::proto::nbt::{self, Enc};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const DIR: &str = "bds-players";

pub fn dir(world: &Path) -> PathBuf {
    world.join(DIR)
}

/// globals.kwg から出す。出した人数を返す。出し終えたら index.json を最後に書く（途中で落ちたら次にやり直す）
pub fn extract(world: &Path) -> std::io::Result<usize> {
    let mut g = kwf::GlobalsReader::open(world)?;
    let out = dir(world);
    std::fs::create_dir_all(&out)?;
    let mut index: BTreeMap<String, String> = BTreeMap::new();
    let mut n = 0;
    while let Some((k, v)) = g.next_entry()? {
        if k == b"DynamicProperties" {
            import_world_dynprops(world, &v);
        } else if k.starts_with(b"player_server_") {
            let name = String::from_utf8_lossy(&k).into_owned();
            if name.contains(['/', '\\']) || name.contains("..") {
                continue;
            }
            crate::config::write_atomic(&out.join(format!("{name}.dat")), &v)?;
            n += 1;
        } else if let Some(id) = k.strip_prefix(b"player_") {
            let id = String::from_utf8_lossy(id).into_owned();
            if let Ok(c) = nbt::read_compound(&mut Reader::new(&v), Enc::LittleEndian) {
                if let Some(sid) = c.str("ServerId") {
                    index.insert(id, sid.to_string());
                }
            }
        }
    }
    crate::config::write_atomic(&out.join("index.json"), serde_json::to_string_pretty(&index).unwrap_or_default().as_bytes())?;
    Ok(n)
}

/// BDS のワールドの動的プロパティ（globals の DynamicProperties: パックの uuid → キー → 値）を、karo の
/// <ワールド>/script/dynamic_properties.json（持ち主 "" = ワールド）にする。karo の分がもうあれば触らない。
/// 12/8: 取り込んでいなかったので、BDS から替えるとアドオンがワールドに残した値が全部消えていた（試験の行動パックは「初めて」と思って作り直した）
fn import_world_dynprops(world: &Path, v: &[u8]) {
    let path = world.join("script").join("dynamic_properties.json");
    if path.exists() {
        return;
    }
    let Ok(c) = nbt::read_compound(&mut Reader::new(v), Enc::LittleEndian) else {
        eprintln!("BDS の DynamicProperties を読めない");
        return;
    };
    let mut packs = serde_json::Map::new();
    let mut n = 0;
    for (pack, pv) in &c.0 {
        let nbt::Value::Compound(kv) = pv else { continue };
        let mut m = serde_json::Map::new();
        for (k, x) in &kv.0 {
            if let Some(j) = dp_json(x) {
                m.insert(k.clone(), j);
                n += 1;
            }
        }
        if !m.is_empty() {
            packs.insert(pack.clone(), serde_json::json!({ "": m }));
        }
    }
    let j = serde_json::json!({ "version": 1, "next_pid": 1, "player_ids": {}, "packs": packs });
    let _ = std::fs::create_dir_all(path.parent().unwrap());
    match crate::config::write_atomic(&path, j.to_string().as_bytes()) {
        Ok(()) => eprintln!("BDS のワールドの動的プロパティ {n} 件を script/dynamic_properties.json にした"),
        Err(e) => eprintln!("{}: {e}", path.display()),
    }
}

/// BDS の動的プロパティの値（真偽 Byte・数 Double・文字 String・ベクトル Float 3 つ）→ store.rs の JSON の形
pub fn dp_json(x: &nbt::Value) -> Option<serde_json::Value> {
    use nbt::Value as V;
    Some(match x {
        V::Byte(b) => serde_json::Value::Bool(*b != 0),
        V::Double(d) => serde_json::Number::from_f64(*d).map(serde_json::Value::Number)?,
        V::Float(f) => serde_json::Number::from_f64(*f as f64).map(serde_json::Value::Number)?,
        V::Int(i) => (*i).into(),
        V::Long(i) => (*i).into(),
        V::String(s) => s.clone().into(),
        V::List(_, l) if l.len() == 3 => {
            let f = |v: &V| match v {
                V::Float(f) => Some(*f as f64),
                V::Double(d) => Some(*d),
                _ => None,
            };
            serde_json::json!({ "v": [f(&l[0])?, f(&l[1])?, f(&l[2])?] })
        }
        _ => return None,
    })
}

/// 起きたとき: globals.kwg があって、まだ出していなければ出す
pub fn ensure(world: &Path) {
    if !world.join("globals.kwg").exists() || dir(world).join("index.json").exists() {
        return;
    }
    let t = std::time::Instant::now();
    match extract(world) {
        Ok(n) => eprintln!("BDS のプレイヤー {n} 人の記録を {DIR}/ に出した（{:?}）", t.elapsed()),
        Err(e) => eprintln!("BDS のプレイヤーの記録を出せない: {e}"),
    }
}

/// ids（MsaId・SelfSignedId の順）で BDS の記録を探す
pub fn find(world: &Path, ids: &[&str]) -> Option<Vec<u8>> {
    let d = dir(world);
    let index: BTreeMap<String, String> = serde_json::from_str(&std::fs::read_to_string(d.join("index.json")).ok()?).ok()?;
    for id in ids.iter().filter(|i| !i.is_empty()) {
        if let Some(sid) = index.get(*id) {
            if sid.contains(['/', '\\']) || sid.contains("..") {
                continue;
            }
            if let Ok(b) = std::fs::read(d.join(format!("{sid}.dat"))) {
                return Some(b);
            }
        }
    }
    None
}
