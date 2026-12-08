//! 構造物の型（data/vanilla/1.26.66/structures.json.gz。tools/structure-data.py が Java 版の jar の structure/*.nbt から作る）。
//!
//! 統合版の構造物（化石・村・廃坑など）は中身がプログラムに埋め込みで型のファイルが無いため、同じ形の Java 版の型を使う。
//! 回転は Java の StructureTemplate.transform（軸の点 0・鏡写しなし）と、BlockState.rotate と同じ向きの変え方。

use serde_json::Value;
use std::collections::HashMap;
use std::sync::OnceLock;

/// 型の 1 ブロック（読むときの形）
#[derive(Clone, Copy)]
pub struct TBlock<'a> {
    pub pos: [i32; 3],
    /// パレットの中の番号
    pub state: u32,
    pub nbt: Option<&'a Value>,
}

/// 詰めた 1 ブロック（型の大きさは 48 まで: 座標は u8）
#[derive(Clone, Copy)]
struct CB {
    p: [u8; 3],
    s: u16,
}

pub struct Template {
    pub size: [i32; 3],
    /// 状態 (名前, 性質)。難破船などは複数の色違いがある
    pub palettes: Vec<Vec<(String, Vec<(String, String)>)>>,
    blocks: Vec<CB>,
    /// 中身を持つブロック（blocks の番号の順）
    nbt: Vec<(u32, Value)>,
    pub entities: Vec<TEntity>,
}

/// 型のエンティティ（StructureEntityInfo）
pub struct TEntity {
    /// ブロックの位置（チャンクの中か見るのに使う）
    pub block: [i32; 3],
    pub id: String,
    /// 細かい位置（型の中。回して置く）
    pub pos: [f64; 3],
    /// 向き（Rotation の yaw。置くとき Entity.rotate で回す）
    pub yaw: f32,
}

impl Template {
    pub fn len(&self) -> usize {
        self.blocks.len()
    }
    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }
    fn view<'a>(&'a self, i: usize, nbt: Option<&'a Value>) -> TBlock<'a> {
        let b = self.blocks[i];
        TBlock { pos: [b.p[0] as i32, b.p[1] as i32, b.p[2] as i32], state: b.s as u32, nbt }
    }
    /// i 番目のブロック
    pub fn block(&self, i: usize) -> TBlock<'_> {
        let n = self.nbt.binary_search_by_key(&(i as u32), |x| x.0).ok().map(|k| &self.nbt[k].1);
        self.view(i, n)
    }
    /// ファイルの順に全部
    pub fn blocks(&self) -> impl Iterator<Item = TBlock<'_>> + '_ {
        let mut k = 0;
        (0..self.blocks.len()).map(move |i| {
            let n = match self.nbt.get(k) {
                Some((j, v)) if *j as usize == i => {
                    k += 1;
                    Some(v)
                }
                _ => None,
            };
            self.view(i, n)
        })
    }
}

pub fn parse_state(s: &str) -> (String, Vec<(String, String)>) {
    match s.split_once('[') {
        None => (s.to_string(), vec![]),
        Some((n, rest)) => {
            let props = rest
                .trim_end_matches(']')
                .split(',')
                .filter_map(|kv| kv.split_once('=').map(|(k, v)| (k.to_string(), v.to_string())))
                .collect();
            (n.to_string(), props)
        }
    }
}

/// JSON の値 1 つ分の終わり（s[i] が { か [ の所から。文字列の中の括弧は数えない）
fn value_end(s: &[u8], mut i: usize) -> usize {
    let mut depth = 0i32;
    let mut in_str = false;
    while i < s.len() {
        let c = s[i];
        if in_str {
            if c == b'\\' {
                i += 1;
            } else if c == b'"' {
                in_str = false;
            }
        } else {
            match c {
                b'"' => in_str = true,
                b'{' | b'[' => depth += 1,
                b'}' | b']' => {
                    depth -= 1;
                    if depth == 0 {
                        return i + 1;
                    }
                }
                _ => {}
            }
        }
        i += 1;
    }
    s.len()
}

fn compact(t: &Value) -> Template {
    let i3 = |a: &Value| -> [i32; 3] { [0, 1, 2].map(|i| a[i].as_i64().unwrap_or(0) as i32) };
    let palettes = t["palettes"].as_array().into_iter().flatten().map(|p| p.as_array().into_iter().flatten().map(|s| parse_state(s.as_str().unwrap_or("minecraft:air"))).collect()).collect();
    let list = t["blocks"].as_array().map(|v| v.as_slice()).unwrap_or(&[]);
    let mut blocks = Vec::with_capacity(list.len());
    let mut nbt = vec![];
    for (i, b) in list.iter().enumerate() {
        let p = i3(b);
        blocks.push(CB { p: p.map(|v| v.clamp(0, 255) as u8), s: b[3].as_u64().unwrap_or(0) as u16 });
        if let Some(n) = b.get(4) {
            nbt.push((i as u32, n.clone()));
        }
    }
    // [x,y,z,id(,px,py,pz,yaw)]。細かい位置が無い古い形はブロックの真ん中・向き 0
    let entities = t["entities"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|e| {
            let b = i3(e);
            let f = |i: usize, d: f64| e.get(i).and_then(|v| v.as_f64()).unwrap_or(d);
            TEntity { block: b, id: e[3].as_str().unwrap_or("").to_string(), pos: [f(4, b[0] as f64 + 0.5), f(5, b[1] as f64), f(6, b[2] as f64 + 0.5)], yaw: f(7, 0.0) as f32 }
        })
        .collect();
    Template { size: i3(&t["size"]), palettes, blocks, nbt, entities }
}

/// 全部の型。JSON 全体を値の木にせず、型 1 つずつ切り出して読み、詰めた形にする（12/7 メモリ: 持ち続ける分 約 56MB → 下、読み込み中の山も小さく）
pub fn all() -> &'static HashMap<String, Template> {
    static T: OnceLock<HashMap<String, Template>> = OnceLock::new();
    T.get_or_init(|| {
        let raw: &[u8] = include_bytes!("../../data/vanilla/1.26.66/structures.json.gz");
        let mut s = Vec::new();
        use std::io::Read;
        flate2::read::GzDecoder::new(raw).read_to_end(&mut s).expect("structures.json.gz");
        let mut out = HashMap::new();
        // { "名前": {..}, ... }
        let mut i = s.iter().position(|&c| c == b'{').expect("structures.json") + 1;
        loop {
            while i < s.len() && s[i] != b'"' && s[i] != b'}' {
                i += 1;
            }
            if i >= s.len() || s[i] == b'}' {
                break;
            }
            let ks = i + 1;
            let ke = ks + s[ks..].iter().position(|&c| c == b'"').expect("名前");
            let key = String::from_utf8_lossy(&s[ks..ke]).into_owned();
            let vs = ke + s[ke..].iter().position(|&c| c == b'{').expect("型");
            let ve = value_end(&s, vs);
            let v: Value = serde_json::from_slice(&s[vs..ve]).expect("型の JSON");
            out.insert(key, compact(&v));
            i = ve;
        }
        out
    })
}

pub fn get(name: &str) -> Option<&'static Template> {
    if name.contains(':') { all().get(name) } else { all().get(&format!("minecraft:{name}")) }
}

/// Rotation の番号: 0 NONE・1 CLOCKWISE_90・2 CLOCKWISE_180・3 COUNTERCLOCKWISE_90（Rotation.values() の順）
pub fn rotate_pos(p: [i32; 3], rot: u8) -> [i32; 3] {
    let [x, y, z] = p;
    match rot & 3 {
        1 => [-z, y, x],
        2 => [-x, y, -z],
        3 => [z, y, -x],
        _ => p,
    }
}

/// 回したときの大きさ
pub fn rotated_size(s: [i32; 3], rot: u8) -> [i32; 3] {
    if rot & 1 == 1 { [s[2], s[1], s[0]] } else { s }
}

/// StructureTemplate.getZeroPositionWithTransform（鏡写しなし）
pub fn zero_pos(p: [i32; 3], size: [i32; 3], rot: u8) -> [i32; 3] {
    let (sx, sz) = (size[0] - 1, size[2] - 1);
    match rot & 3 {
        3 => [p[0], p[1], p[2] + sx],
        1 => [p[0] + sz, p[1], p[2]],
        2 => [p[0] + sx, p[1], p[2] + sz],
        _ => p,
    }
}

const HOR: [&str; 4] = ["north", "east", "south", "west"];

fn rot_dir(d: &str, k: u8) -> String {
    match HOR.iter().position(|&h| h == d) {
        Some(i) => HOR[(i + k as usize) % 4].to_string(),
        None => d.to_string(),
    }
}

fn rot_rail(s: &str, k: u8) -> String {
    let mut s = s.to_string();
    for _ in 0..k {
        s = match s.as_str() {
            "north_south" => "east_west",
            "east_west" => "north_south",
            "ascending_east" => "ascending_south",
            "ascending_south" => "ascending_west",
            "ascending_west" => "ascending_north",
            "ascending_north" => "ascending_east",
            "south_east" => "south_west",
            "south_west" => "north_west",
            "north_west" => "north_east",
            "north_east" => "south_east",
            o => o,
        }
        .to_string();
    }
    s
}

/// BlockState.rotate（時計回りに k 回 90 度）
pub fn rotate_props(props: &[(String, String)], rot: u8) -> Vec<(String, String)> {
    let k = rot & 3;
    if k == 0 {
        return props.to_vec();
    }
    // 北・東・南・西 の真偽（柵・ツタなど）は、性質の名前ごと回す（一部の向きだけ書いた状態でも回るように。12/7）
    props
        .iter()
        .map(|(p, v)| {
            if HOR.contains(&p.as_str()) {
                return (rot_dir(p, k), v.clone());
            }
            let nv = match p.as_str() {
                "facing" | "horizontal_facing" => rot_dir(v, k),
                "axis" if k & 1 == 1 => match v.as_str() {
                    "x" => "z".into(),
                    "z" => "x".into(),
                    o => o.into(),
                },
                "rotation" => v.parse::<u32>().map(|r| ((r + 4 * k as u32) % 16).to_string()).unwrap_or(v.clone()),
                "shape" if v.contains('_') && !v.starts_with("inner") && !v.starts_with("outer") && v != "straight" => rot_rail(v, k),
                "orientation" => v.split('_').map(|d| rot_dir(d, k)).collect::<Vec<_>>().join("_"),
                _ => v.clone(),
            };
            (p.clone(), nv)
        })
        .collect()
}
