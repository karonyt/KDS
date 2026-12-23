//! たまった動的プロパティの掃除（karo-world dp-orphans）。本体からは呼ばない。止めてあるワールドに、人が手で流す。
//!
//! 12/23 まで、倒したモブの分が dynamic_properties.json に残り続けた（store.rs の owner_gone の説明）。
//! モブの Entity.id は番号（rid）で、チャンクの記録には UniqueID として書かれ、読み戻すときも同じ番号で出る（mobs/mod.rs の load_chunk の reuse_rid）。
//! 番号は karo-state.json の next_eid から続きを数えるので、使い回されない。よって「ワールドのどこにも UniqueID として書かれていない番号」の
//! 分は、もう誰も読めない。
//!
//! 残す物（数えるだけで触らない）: ワールド（""）・ブロック（"block:…"）・プレイヤー（player_ids の値）・負の番号（BDS から来た人など）・番号でない物。
//! UniqueID は、エンティティの記録（0x32）だけでなく、巣箱の中のハチ・人や入れ物の持つバケツの中のモブも残すように、
//! リージョンの全部の記録と players/・bds-players/・handoff-entities.nbt・globals.kwg の中を、入れ子の深さに関係なく探す。

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

type R<T> = Result<T, Box<dyn std::error::Error>>;

/// LittleEndian NBT の Long "UniqueID"
const KEY: &[u8] = b"\x04\x08\x00UniqueID";

/// 中身のどこかにある UniqueID を全部集める（NBT の形は追わない。余分に拾う分には残すだけなので安全）
pub fn unique_ids(b: &[u8], to: &mut HashSet<u64>) {
    let mut at = 0;
    while let Some(i) = b[at..].windows(KEY.len()).position(|w| w == KEY) {
        let v = at + i + KEY.len();
        if let Some(x) = b.get(v..v + 8) {
            let n = i64::from_le_bytes(x.try_into().unwrap());
            if n > 0 {
                to.insert(n as u64);
            }
        }
        at = v;
    }
}

/// ワールドに書かれている UniqueID（正の番号だけ）。1 つでも読めない物があればやめる（読めない分を「無い」と数えて消さないため）
pub fn saved_ids(world: &Path) -> R<HashSet<u64>> {
    use crate::world::{bedrock::ChunkPos, kwf};
    let mut ids = HashSet::new();
    let mut chunks = 0usize;
    for (d, rx, rz) in kwf::list_regions(world)? {
        let mut r = kwf::Region::open(&kwf::region_path(world, d, rx, rz))?;
        for (lx, lz) in r.present() {
            let pos = ChunkPos { x: rx * 32 + lx, z: rz * 32 + lz, dim: d };
            let c = r.read(pos)?.ok_or_else(|| format!("チャンク {} {}（次元 {d}）が読めない", pos.x, pos.z))?;
            chunks += 1;
            for e in &c.entries {
                if let kwf::Payload::Raw(b) = &e.payload {
                    unique_ids(b, &mut ids);
                }
            }
        }
    }
    if chunks == 0 {
        return Err("チャンクが 1 つも無い。ワールドの場所が違うのでは".into());
    }
    for dir in ["players", "bds-players"] {
        let Ok(l) = std::fs::read_dir(world.join(dir)) else { continue };
        for f in l {
            let f = f?.path();
            if f.is_file() {
                unique_ids(&std::fs::read(f)?, &mut ids);
            }
        }
    }
    let h = world.join("handoff-entities.nbt");
    if h.exists() {
        unique_ids(&std::fs::read(h)?, &mut ids);
    }
    if world.join("globals.kwg").exists() {
        let mut g = kwf::GlobalsReader::open(world)?;
        while let Some((_, v)) = g.next_entry()? {
            unique_ids(&v, &mut ids);
        }
    }
    Ok(ids)
}

#[derive(Default, Debug, PartialEq)]
pub struct Count {
    pub owners: usize,
    pub keys: usize,
}

pub struct Report {
    /// 種類 → 数（ワールド・ブロック・プレイヤー・そのほか・いるモブ・消えたモブ）
    pub kinds: BTreeMap<&'static str, Count>,
    /// 消えたモブの番号（小さい順）と件数
    pub orphans: Vec<(u64, usize)>,
}

pub const ORPHAN: &str = "6 ワールドに無いモブ";
pub const LIVE: &str = "5 ワールドにいるモブ";

fn read_json(world: &Path) -> R<(PathBuf, serde_json::Value)> {
    let p = world.join("script").join("dynamic_properties.json");
    let j = serde_json::from_slice(&std::fs::read(&p).map_err(|e| format!("{}: {e}", p.display()))?)?;
    Ok((p, j))
}

/// 数えるだけ
pub fn report(world: &Path) -> R<Report> {
    let (_, j) = read_json(world)?;
    let live = saved_ids(world)?;
    Ok(classify(&j, &live))
}

fn classify(j: &serde_json::Value, live: &HashSet<u64>) -> Report {
    let players: HashSet<&str> = j["player_ids"].as_object().into_iter().flatten().filter_map(|x| x.1.as_str()).collect();
    let mut keys: BTreeMap<&str, usize> = BTreeMap::new();
    for owners in j["packs"].as_object().into_iter().flatten().filter_map(|x| x.1.as_object()) {
        for (o, m) in owners {
            *keys.entry(o).or_default() += m.as_object().map_or(0, |m| m.len());
        }
    }
    let mut r = Report { kinds: BTreeMap::new(), orphans: vec![] };
    for (o, n) in keys {
        let rid = o.parse::<u64>().ok().filter(|r| *r > 0 && r.to_string() == o);
        let kind = match rid {
            _ if o.is_empty() => "1 ワールド",
            _ if o.starts_with("block:") => "2 ブロック",
            _ if players.contains(o) => "3 プレイヤー",
            None => "4 そのほか（触らない）",
            Some(r) if live.contains(&r) => LIVE,
            Some(id) => {
                r.orphans.push((id, n));
                ORPHAN
            }
        };
        let c = r.kinds.entry(kind).or_default();
        c.owners += 1;
        c.keys += n;
    }
    r.orphans.sort_unstable();
    r
}

/// 控えを取ってから、ワールドに無いモブの分を消す。返すのは控えの場所
pub fn apply(world: &Path) -> R<(Report, PathBuf)> {
    in_use(world)?;
    let (path, mut j) = read_json(world)?;
    let r = classify(&j, &saved_ids(world)?);
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs();
    let bak = path.with_file_name(format!("dynamic_properties.json.before-clean-{secs}"));
    std::fs::copy(&path, &bak)?;
    if std::fs::metadata(&bak)?.len() != std::fs::metadata(&path)?.len() {
        return Err("控えの大きさが違う".into());
    }
    let dead: HashSet<String> = r.orphans.iter().map(|x| x.0.to_string()).collect();
    if let Some(packs) = j["packs"].as_object_mut() {
        for owners in packs.values_mut().filter_map(|p| p.as_object_mut()) {
            owners.retain(|o, _| !dead.contains(o));
        }
    }
    let tmp = path.with_extension("json.clean-tmp");
    std::fs::write(&tmp, serde_json::to_vec(&j)?)?;
    // 書いた物を読み直して、手元と同じかを見てから入れ替える
    if serde_json::from_slice::<serde_json::Value>(&std::fs::read(&tmp)?)? != j {
        return Err(format!("書いた中身が違う（{} は触っていない）", path.display()).into());
    }
    in_use(world)?;
    std::fs::rename(&tmp, &path)?;
    Ok((r, bak))
}

/// 本体がこのワールドを開いていそうなら断る（動いている本体は 30 秒ごとに上書きし、記録に無いモブも持っている）
fn in_use(world: &Path) -> R<()> {
    let me = std::fs::canonicalize(world)?;
    #[cfg(target_os = "linux")]
    for p in std::fs::read_dir("/proc")?.flatten() {
        if p.file_name().to_string_lossy().parse::<u32>().ok().is_none_or(|n| n == std::process::id()) {
            continue;
        }
        let Ok(env) = std::fs::read(p.path().join("environ")) else { continue };
        for kv in env.split(|b| *b == 0) {
            let Some(w) = kv.strip_prefix(b"KARO_WORLD=") else { continue };
            let w = PathBuf::from(String::from_utf8_lossy(w).into_owned());
            let w = if w.is_absolute() { w } else { std::fs::read_link(p.path().join("cwd")).unwrap_or_default().join(w) };
            if std::fs::canonicalize(&w).is_ok_and(|w| w == me) {
                return Err(format!("プロセス {} がこのワールドを使っている。止めてから流す", p.file_name().to_string_lossy()).into());
            }
        }
    }
    for f in ["script/dynamic_properties.json", "karo-state.json"] {
        let age = std::fs::metadata(world.join(f)).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        if age.is_some_and(|a| a.as_secs() < 90) {
            return Err(format!("{f} が 90 秒以内に書かれている。本体が止まっているのを確かめて、少し待ってから流す").into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_nested_ids_and_keeps_others() {
        use crate::proto::nbt::{to_bytes, Compound, Enc, Value};
        let mob = |id: i64| {
            let mut c = Compound::new();
            c.insert("identifier", Value::String("minecraft:bee".into()));
            c.insert("UniqueID", Value::Long(id));
            c
        };
        // 巣箱の中（入れ子）
        let mut occ = Compound::new();
        occ.insert("SaveData", Value::Compound(mob(20)));
        let mut hive = Compound::new();
        hive.insert("Occupants", Value::List(10, vec![Value::Compound(occ)]));
        let mut ids = HashSet::new();
        for c in [mob(10), hive, mob(-5)] {
            unique_ids(&to_bytes(Enc::LittleEndian, &c), &mut ids);
        }
        assert_eq!(ids, HashSet::from([10, 20]));
        let j = serde_json::json!({
            "player_ids": { "x": "-4294967295", "y": "77" },
            "packs": { "p": { "": {"a":1}, "10": {"a":1}, "20": {"a":1}, "30": {"a":1,"b":2}, "77": {"a":1}, "-4294967295": {"a":1}, "-9": {"a":1}, "block:0:1:2:3": {"a":1}, "030": {"a":1} }, "q": { "30": {"c":1} } }
        });
        let r = classify(&j, &ids);
        assert_eq!(r.orphans, [(30, 3)]);
        assert_eq!(r.kinds[LIVE], Count { owners: 2, keys: 2 });
        assert_eq!(r.kinds.values().map(|c| c.owners).sum::<usize>(), 9);
    }
}
