//! /structure（save・load・delete）と .mcstructure の読み書き。
//!
//! 探す順（BDS と同じ名前の付け方: 名前空間が無ければ "mystructure:"）:
//!   1. <ワールド>/structures/<名前空間>/<名前>.mcstructure（karo-server が保存したもの）
//!   2. ワールドの globals（LevelDB から写した structuretemplate_<名前空間>:<名前>）
//!   3. 行動パックの structures/（behavior_packs・development_behavior_packs）。structures/a/b.mcstructure → "a:b"、structures/b.mcstructure → "mystructure:b"
//! 読んだものは 16 個まで覚えておく。

use crate::proto::io::{Reader, Writer};
use crate::proto::nbt::{self, Compound, Enc, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub const MAX_SIZE: [i32; 3] = [64, 384, 64];

/// 読んだ構造物（ブロックはネットワークのハッシュにしてある）
pub struct Structure {
    pub size: [i32; 3],
    /// x→y→z の順（z がいちばん内側）。None = 空（structure_void）
    pub blocks: Vec<Option<u32>>,
    /// 2 層目（水など）
    pub blocks2: Vec<Option<u32>>,
    /// 番号 → ブロックエンティティ
    pub block_entities: HashMap<usize, Compound>,
    /// モブと落とし物（Pos は小さい角からの相対。ファイルでは structure_world_origin を足した世界の座標）
    pub entities: Vec<Compound>,
}

impl Structure {
    pub fn idx(&self, x: i32, y: i32, z: i32) -> usize {
        ((x * self.size[1] + y) * self.size[2] + z) as usize
    }
}

static CACHE: Mutex<Vec<(String, Arc<Structure>)>> = Mutex::new(Vec::new());

/// "a" → "mystructure:a"
pub fn full_name(n: &str) -> String {
    let n = n.trim_matches('"');
    if n.contains(':') {
        n.to_string()
    } else {
        format!("mystructure:{n}")
    }
}

fn world_file(world_root: &Path, name: &str) -> PathBuf {
    let (ns, n) = name.split_once(':').unwrap_or(("mystructure", name));
    world_root.join("structures").join(ns).join(format!("{n}.mcstructure"))
}

fn pack_dirs(server_root: &Path, world_root: &Path) -> Vec<PathBuf> {
    // ワールドで有効なパックを先に（KARO_BP_DIRS に置いたものも入る。addon::find_packs と同じ探し方）
    let mut v: Vec<PathBuf> = crate::game::addon::find_packs(server_root, world_root).into_iter().map(|p| p.dir.join("structures")).filter(|p| p.is_dir()).collect();
    for d in ["behavior_packs", "development_behavior_packs"] {
        if let Ok(rd) = std::fs::read_dir(server_root.join(d)) {
            for e in rd.flatten() {
                let p = e.path().join("structures");
                if p.is_dir() {
                    v.push(p);
                }
            }
        }
    }
    v
}

/// 構造物の生のバイト（.mcstructure と同じ NBT）
fn find_bytes(server_root: &Path, world_root: &Path, name: &str) -> Option<Vec<u8>> {
    if let Ok(b) = std::fs::read(world_file(world_root, name)) {
        return Some(b);
    }
    // globals（LevelDB の structuretemplate_）
    if let Ok(mut r) = crate::world::kwf::GlobalsReader::open(world_root) {
        let key = format!("structuretemplate_{name}");
        while let Ok(Some((k, v))) = r.next_entry() {
            if k == key.as_bytes() {
                return Some(v);
            }
        }
    }
    let (ns, n) = name.split_once(':').unwrap_or(("mystructure", name));
    for d in pack_dirs(server_root, world_root) {
        let p = if ns == "mystructure" { d.join(format!("{n}.mcstructure")) } else { d.join(ns).join(format!("{n}.mcstructure")) };
        if let Ok(b) = std::fs::read(p) {
            return Some(b);
        }
    }
    None
}

/// 保存してある .mcstructure のバイト列（ストラクチャーブロックの書き出し・問い合わせ）
pub fn raw(shared: &super::session::Shared, world_root: &Path, name: &str) -> Option<Vec<u8>> {
    find_bytes(&shared.config.root, world_root, name)
}

pub fn load(shared: &super::session::Shared, world_root: &Path, name: &str) -> Option<Arc<Structure>> {
    if let Some((_, s)) = CACHE.lock().unwrap().iter().find(|(n, _)| n == name) {
        return Some(s.clone());
    }
    let bytes = find_bytes(&shared.config.root, world_root, name)?;
    let s = Arc::new(parse(&bytes, shared)?);
    let mut c = CACHE.lock().unwrap();
    c.retain(|(n, _)| n != name);
    c.push((name.to_string(), s.clone()));
    if c.len() > 16 {
        c.remove(0);
    }
    Some(s)
}

pub fn forget(name: &str) {
    CACHE.lock().unwrap().retain(|(n, _)| n != name);
}

fn ints(v: Option<&Value>) -> Vec<i32> {
    match v {
        Some(Value::List(_, l)) => l.iter().map(|x| if let Value::Int(i) = x { *i } else { 0 }).collect(),
        _ => vec![],
    }
}

fn list(v: Option<&Value>) -> &[Value] {
    match v {
        Some(Value::List(_, l)) => l,
        _ => &[],
    }
}

pub fn parse(bytes: &[u8], shared: &super::session::Shared) -> Option<Structure> {
    let root = nbt::read_compound(&mut Reader::new(bytes), Enc::LittleEndian).ok()?;
    let sz = ints(root.get("size"));
    if sz.len() != 3 || sz.iter().any(|&v| v <= 0) {
        return None;
    }
    let size = [sz[0], sz[1], sz[2]];
    let st = root.compound("structure")?;
    let layers = list(st.get("block_indices"));
    let pal = st.compound("palette").and_then(|p| p.compound("default"));
    let palette: Vec<Option<u32>> = pal
        .map(|p| list(p.get("block_palette")))
        .unwrap_or(&[])
        .iter()
        .map(|e| {
            let Value::Compound(c) = e else { return None };
            let name = c.str("name")?;
            if name == "minecraft:structure_void" {
                return None;
            }
            let states = c.compound("states").cloned().unwrap_or_default();
            // 古い名前・状態（minecraft:planks＋wood_type など）は BDS と同じく今の版へ読み替える（Blocks::resolve）
            let version = c.int("version").unwrap_or(0) as i32;
            Some(shared.blocks.resolve(name, &states, version).map(|b| b.network_hash).unwrap_or(shared.fallback_block))
        })
        .collect();
    let n = (size[0] * size[1] * size[2]) as usize;
    let layer = |i: usize| -> Vec<Option<u32>> {
        let idx = layers.get(i).map(|v| ints(Some(v))).unwrap_or_default();
        (0..n).map(|k| idx.get(k).copied().filter(|&v| v >= 0).and_then(|v| palette.get(v as usize).copied().flatten())).collect()
    };
    let blocks = layer(0);
    let blocks2 = layer(1);
    let mut block_entities = HashMap::new();
    if let Some(pd) = pal.and_then(|p| p.compound("block_position_data")) {
        for (k, v) in &pd.0 {
            if let (Ok(i), Value::Compound(c)) = (k.parse::<usize>(), v) {
                if let Some(be) = c.compound("block_entity_data") {
                    block_entities.insert(i, be.clone());
                }
            }
        }
    }
    let o = ints(root.get("structure_world_origin"));
    let o = if o.len() == 3 { [o[0], o[1], o[2]] } else { [0; 3] };
    let entities = list(st.get("entities")).iter().filter_map(|e| if let Value::Compound(c) = e { Some(shift(c, o.map(|v| -v))) } else { None }).collect();
    Some(Structure { size, blocks, blocks2, block_entities, entities })
}

/// 記録の Pos をずらす
fn shift(c: &Compound, by: [i32; 3]) -> Compound {
    let mut c = c.clone();
    if let Some(Value::List(t, l)) = c.get("Pos").cloned() {
        if l.len() == 3 {
            let l = l.into_iter().zip(by).map(|(v, d)| match v {
                Value::Float(f) => Value::Float(f + d as f32),
                Value::Double(f) => Value::Double(f + d as f64),
                v => v,
            });
            c.insert("Pos", Value::List(t, l.collect()));
        }
    }
    c
}

/// 中の点（小さい角からの相対）を回す・映す（transform と同じ動き）
pub fn transform_pos(p: [f32; 3], size: [i32; 3], rot: u8, mirror: (bool, bool)) -> [f32; 3] {
    let (sx, sz) = (size[0] as f32, size[2] as f32);
    let x = if mirror.1 { sx - p[0] } else { p[0] };
    let z = if mirror.0 { sz - p[2] } else { p[2] };
    match rot & 3 {
        1 => [sz - z, p[1], x],
        2 => [sx - x, p[1], sz - z],
        3 => [z, p[1], sx - x],
        _ => [x, p[1], z],
    }
}

/// 向き（度。0 = 南）を回す・映す
pub fn transform_yaw(yaw: f32, rot: u8, mirror: (bool, bool)) -> f32 {
    // BDS 1.26.70.3 のまま（12/22）: 鏡 x は yaw が逆、鏡 z は 180 - yaw（位置の折り返しとは食い違うが、BDS がそう動く）
    let y = if mirror.0 { -yaw } else { yaw };
    let y = if mirror.1 { 180.0 - y } else { y };
    (y + (rot & 3) as f32 * 90.0 + 180.0).rem_euclid(360.0) - 180.0
}

/// .mcstructure にする
pub fn encode(s: &Structure, origin: [i32; 3], shared: &super::session::Shared) -> Vec<u8> {
    let mut pal: Vec<u32> = vec![];
    let mut pal_idx: HashMap<u32, i32> = HashMap::new();
    let mut idx_of = |h: Option<u32>| -> i32 {
        match h {
            None => -1,
            Some(h) => *pal_idx.entry(h).or_insert_with(|| {
                pal.push(h);
                pal.len() as i32 - 1
            }),
        }
    };
    let l0: Vec<Value> = s.blocks.iter().map(|&b| Value::Int(idx_of(b))).collect();
    let l1: Vec<Value> = s.blocks2.iter().map(|&b| Value::Int(idx_of(b))).collect();
    let palette: Vec<Value> = pal
        .iter()
        .map(|&h| {
            let (name, states) = shared.blocks.by_hash(h).map(|b| (b.name.clone(), b.states.clone())).unwrap_or(("minecraft:air".into(), Compound::new()));
            Value::Compound(Compound::new().with("name", Value::String(name)).with("states", Value::Compound(states)).with("version", Value::Int(18168865)))
        })
        .collect();
    let mut pd = Compound::new();
    let mut keys: Vec<&usize> = s.block_entities.keys().collect();
    keys.sort();
    for k in keys {
        pd.insert(k.to_string(), Value::Compound(Compound::new().with("block_entity_data", Value::Compound(s.block_entities[k].clone()))));
    }
    let root = Compound::new()
        .with("format_version", Value::Int(1))
        .with("size", Value::List(3, s.size.iter().map(|&v| Value::Int(v)).collect()))
        .with(
            "structure",
            Value::Compound(
                Compound::new()
                    .with("block_indices", Value::List(9, vec![Value::List(3, l0), Value::List(3, l1)]))
                    .with("entities", Value::List(10, s.entities.iter().map(|c| Value::Compound(shift(c, origin))).collect()))
                    .with(
                        "palette",
                        Value::Compound(Compound::new().with(
                            "default",
                            Value::Compound(Compound::new().with("block_palette", Value::List(10, palette)).with("block_position_data", Value::Compound(pd))),
                        )),
                    ),
            ),
        )
        .with("structure_world_origin", Value::List(3, origin.iter().map(|&v| Value::Int(v)).collect()));
    let mut w = Writer::new();
    nbt::write_root(&mut w, Enc::LittleEndian, "", &Value::Compound(root));
    w.into_inner()
}

pub fn save_to_world(world_root: &Path, name: &str, bytes: &[u8]) -> std::io::Result<()> {
    let p = world_file(world_root, name);
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    crate::config::write_atomic(&p, bytes)?;
    forget(name);
    Ok(())
}

/// 消す（ワールドに保存したものだけ。globals・パックのものは消せない）
pub fn delete(world_root: &Path, name: &str) -> bool {
    forget(name);
    std::fs::remove_file(world_file(world_root, name)).is_ok()
}

// ---- 回す・映す ----

/// 回転（時計回り 0..3 = 0/90/180/270°）と鏡（x・z）で、構造物の中の位置 → 置く位置のずれ。
/// 鏡 x は「x 軸で折り返す」＝ z が逆になる（12/22 BDS 1.26.70.3 で structure load の 8 通りを比べた。それまでの KDS は x と z が逆だった）
pub fn transform(p: [i32; 3], size: [i32; 3], rot: u8, mirror: (bool, bool)) -> [i32; 3] {
    let (mut x, y, mut z) = (p[0], p[1], p[2]);
    if mirror.1 {
        x = size[0] - 1 - x;
    }
    if mirror.0 {
        z = size[2] - 1 - z;
    }
    let (sx, sz) = (size[0], size[2]);
    match rot & 3 {
        1 => [sz - 1 - z, y, x],
        2 => [sx - 1 - x, y, sz - 1 - z],
        3 => [z, y, sx - 1 - x],
        _ => [x, y, z],
    }
}

/// 回したあとの大きさ
pub fn rotated_size(size: [i32; 3], rot: u8) -> [i32; 3] {
    if rot & 1 == 1 {
        [size[2], size[1], size[0]]
    } else {
        size
    }
}

const CARD: [&str; 4] = ["north", "east", "south", "west"];

/// 方角（0 北・1 東・2 南・3 西）を回す・映す
fn turn(c: usize, rot: u8, mirror: (bool, bool)) -> usize {
    let mut c = c;
    // 鏡 x: 北⇔南。鏡 z: 東⇔西（transform と同じ）
    if mirror.1 && (c == 1 || c == 3) {
        c ^= 2;
    }
    if mirror.0 && (c == 0 || c == 2) {
        c ^= 2;
    }
    (c + rot as usize) & 3
}

/// ブロックの向きの状態を回す・映す
pub fn rotate_block(blocks: &crate::data::Blocks, h: u32, rot: u8, mirror: (bool, bool)) -> u32 {
    if rot == 0 && mirror == (false, false) {
        return h;
    }
    let Some(b) = blocks.by_hash(h) else { return h };
    let mut st = b.states.clone();
    let mut changed = false;
    for (k, v) in st.0.iter_mut() {
        match (k.as_str(), &v) {
            // 0 南・1 西・2 北・3 東
            ("direction", Value::Int(d)) => {
                let c = [2usize, 3, 0, 1][(*d as usize) & 3];
                let n = turn(c, rot, mirror);
                *v = Value::Int([2, 3, 0, 1][n]);
                changed = true;
            }
            // 0 東・1 西・2 南・3 北
            ("weirdo_direction", Value::Int(d)) => {
                let c = [1usize, 3, 2, 0][(*d as usize) & 3];
                let n = turn(c, rot, mirror);
                *v = Value::Int([3, 0, 2, 1][n]);
                changed = true;
            }
            // 2 北・3 南・4 西・5 東（0・1 は上下）
            ("facing_direction", Value::Int(d)) if (2..=5).contains(d) => {
                let c = match d {
                    2 => 0,
                    5 => 1,
                    3 => 2,
                    _ => 3,
                };
                *v = Value::Int([2, 5, 3, 4][turn(c, rot, mirror)]);
                changed = true;
            }
            ("minecraft:cardinal_direction" | "minecraft:facing_direction" | "minecraft:block_face", Value::String(s)) => {
                if let Some(c) = CARD.iter().position(|x| x == s) {
                    *v = Value::String(CARD[turn(c, rot, mirror)].into());
                    changed = true;
                }
            }
            // 0 南から時計回りに 16
            ("ground_sign_direction", Value::Int(d)) => {
                let mut d = *d & 15;
                if mirror.1 {
                    d = (16 - d) & 15;
                }
                if mirror.0 {
                    d = (8 - d) & 15;
                }
                *v = Value::Int((d + rot as i32 * 4) & 15);
                changed = true;
            }
            ("pillar_axis", Value::String(s)) if rot & 1 == 1 && s != "y" => {
                *v = Value::String(if s == "x" { "z".into() } else { "x".into() });
                changed = true;
            }
            _ => {}
        }
    }
    if !changed {
        return h;
    }
    blocks.find(&b.name, &st).map(|x| x.network_hash).unwrap_or(h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transform_corners() {
        let size = [3, 1, 2];
        // 90° 回すと大きさは z×x
        assert_eq!(rotated_size(size, 1), [2, 1, 3]);
        assert_eq!(transform([0, 0, 0], size, 1, (false, false)), [1, 0, 0]);
        assert_eq!(transform([2, 0, 1], size, 1, (false, false)), [0, 0, 2]);
        assert_eq!(transform([0, 0, 0], size, 2, (false, false)), [2, 0, 1]);
        assert_eq!(transform([0, 0, 0], size, 0, (false, true)), [2, 0, 0]);
        // 北を時計回りに 90° → 東
        assert_eq!(turn(0, 1, (false, false)), 1);
        // 東を x で映す → 西
        assert_eq!(turn(1, 0, (false, true)), 3);
    }
}
