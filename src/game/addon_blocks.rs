//! 行動パックの blocks/*.json → StartGame の BlockProperties（BDS 1.26.66 と同じ NBT）と、状態の一覧・サーバーで使う性質。
//!
//! BDS で確かめた変換（tools/capture-bds dump で撮ったものと 1 件ずつ比べた）:
//! - 送らないもの: loot・map_color・flammable・destructible_by_explosion・movable・tick・block_entity（container 以外）など。
//! - format_version で変わるもの: full_block は 1.26.0 より前なら full_block_v1、ignoreGeometryForIsSolid は 1.21.90 より前で 1、
//!   material_instances の packed_bools の 4 は 1.21.110 から。
//! - molangVersion はパックの min_engine_version で決まる（addon::molang_version）。

use super::addon::{b, byte, comp, f, list_c, list_f, list_s, ns_group, s, ver, version_num, Pack};
use super::items::{BlockProps, Outcome};
use crate::proto::nbt::{Compound, Value};
use serde_json::Value as J;

/// 物理の性質（permutation で上書きされるので全部 Option）
#[derive(Clone, Default, Debug)]
pub struct Phys {
    /// 壊すのにかかる秒（-1 で壊せない）
    pub hardness: Option<f32>,
    pub light: Option<u8>,
    pub dampening: Option<u8>,
    /// 当たり判定（ブロックの中の 0〜1 の箱）
    pub collision: Option<Vec<[f32; 6]>>,
    pub loot: Option<String>,
    pub replaceable: Option<bool>,
    pub explosion: Option<f32>,
    pub flame: Option<[i32; 2]>,
    /// transformation の y 回転（90 度単位）
    pub rot_y: Option<i32>,
    /// destructible_by_mining の item_specific_speeds（アイテム名か "#pickaxe" などの道具の種類 → destroy_speed）
    pub item_speeds: Option<Vec<(String, f32)>>,
    /// 独自のコンポーネント（名前空間つきの "ns:comp": 中身、古い形の minecraft:custom_components の名前）。スクリプト（src/script/host/blockcomp.rs）が使う
    pub custom: Vec<(String, J)>,
    /// minecraft:tick（interval_range, looping）
    pub tick: Option<([i32; 2], bool)>,
}

impl Phys {
    fn overlay(&mut self, o: &Phys) {
        macro_rules! ov {
            ($($f:ident),*) => { $( if o.$f.is_some() { self.$f = o.$f.clone(); } )* };
        }
        ov!(hardness, light, dampening, collision, loot, replaceable, explosion, flame, rot_y, item_speeds, tick);
    }
}

pub struct Block {
    pub name: String,
    pub id: i32,
    /// StartGame で送るもの
    pub nbt: Compound,
    /// 状態（名前・取りうる値。最初が既定）
    pub states: Vec<(String, Vec<Value>)>,
    pub base: Phys,
    pub perms: Vec<(Option<Cond>, Phys)>,
    pub category: String,
    pub group: String,
    pub hidden: bool,
    /// minecraft:crafting_table（作業台として開く）
    pub workbench: bool,
    /// 置くときに見るもの（placement_filter・y_rotation_offset。bp/block.rs）
    pub x: crate::game::bp::block::BlockX,
}

impl Block {
    pub fn loot_paths(&self) -> impl Iterator<Item = &str> {
        self.base.loot.iter().chain(self.perms.iter().filter_map(|p| p.1.loot.as_ref())).map(|s| s.as_str())
    }

    /// 全部の状態（既定が最初）
    pub fn all_states(&self) -> Vec<Compound> {
        let mut out = vec![Compound::new()];
        for (k, vals) in &self.states {
            let mut next = Vec::with_capacity(out.len() * vals.len());
            for c in &out {
                for v in vals {
                    let mut c2 = c.clone();
                    c2.insert(k.clone(), v.clone());
                    next.push(c2);
                }
            }
            out = next;
        }
        out
    }

    /// ある状態での独自のコンポーネントと tick（permutation を順に重ね、同じ名前は後のものが勝つ）
    pub fn custom_for(&self, st: &Compound) -> (Vec<(String, J)>, Option<([i32; 2], bool)>) {
        let mut v = self.base.custom.clone();
        let mut tick = self.base.tick;
        for (c, o) in &self.perms {
            if c.as_ref().is_some_and(|c| c.eval(st)) {
                for (n, j) in &o.custom {
                    match v.iter_mut().find(|x| x.0 == *n) {
                        Some(x) => x.1 = j.clone(),
                        None => v.push((n.clone(), j.clone())),
                    }
                }
                if o.tick.is_some() {
                    tick = o.tick;
                }
            }
        }
        (v, tick)
    }

    /// ある状態での性質（permutation を順に重ねる）
    pub fn phys_for(&self, st: &Compound) -> Phys {
        let mut p = self.base.clone();
        for (c, o) in &self.perms {
            if c.as_ref().is_some_and(|c| c.eval(st)) {
                p.overlay(o);
            }
        }
        p
    }

    /// サーバーで使う性質（items.rs の BlockProps）。ドロップは drop_table の番号で入れる。
    pub fn props(&self, st: &Compound, drop: Option<usize>) -> BlockProps {
        let p = self.phys_for(st);
        let mut boxes = p.collision.clone().unwrap_or_else(|| vec![[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]]);
        if let Some(r) = p.rot_y {
            for bx in boxes.iter_mut() {
                *bx = rotate_y(*bx, r);
            }
        }
        let full = boxes.len() == 1 && boxes[0] == [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        BlockProps {
            snow: None,
            hardness: p.hardness.unwrap_or(0.0),
            blast: p.explosion.unwrap_or(0.0),
            light: p.light.unwrap_or(0),
            diffuse: match p.dampening {
                Some(15) | None => None,
                Some(d) => Some(d),
            },
            flame: p.flame.map(|[a, b]| [a, b, 0]),
            replaceable: p.replaceable.unwrap_or(false),
            harvest: vec![("hand".into(), 0)],
            effective: vec![],
            drops: [drop, None, None],
            xp: [0, 0],
            solid: [full; 6],
            boxes,
            clip: None,
            item_speeds: p.item_speeds.clone().unwrap_or_default(),
        }
    }
}

/// 箱を y 軸で 90 度×r 回す（中心 0.5,0.5）
fn rotate_y(b: [f32; 6], r: i32) -> [f32; 6] {
    let mut b = b;
    for _ in 0..r.rem_euclid(4) {
        // (x, z) → (1 - z, x)
        let (x0, z0, x1, z1) = (b[0], b[2], b[3], b[5]);
        b = [1.0 - z1, b[1], x0, 1.0 - z0, b[4], x1];
    }
    b
}

// ---- permutation の条件（molang の一部: q.block_state('x') == v、&&・||・!・括弧） ----

#[derive(Clone, Debug)]
pub enum Cond {
    Eq(String, Value, bool),
    And(Box<Cond>, Box<Cond>),
    Or(Box<Cond>, Box<Cond>),
    Not(Box<Cond>),
    Const(bool),
}

impl Cond {
    pub fn eval(&self, st: &Compound) -> bool {
        match self {
            Cond::Eq(k, v, eq) => {
                let cur = st.get(k);
                let same = match (cur, v) {
                    (Some(Value::String(a)), Value::String(b)) => a == b,
                    (Some(a), Value::Int(n)) => int_of(a) == Some(*n as i64),
                    (Some(a), Value::Byte(n)) => int_of(a) == Some(*n as i64),
                    _ => false,
                };
                same == *eq
            }
            Cond::And(a, b) => a.eval(st) && b.eval(st),
            Cond::Or(a, b) => a.eval(st) || b.eval(st),
            Cond::Not(a) => !a.eval(st),
            Cond::Const(c) => *c,
        }
    }

    pub fn parse(src: &str) -> Option<Cond> {
        let toks = tokenize(src)?;
        let mut p = 0;
        let c = parse_or(&toks, &mut p)?;
        (p == toks.len()).then_some(c)
    }
}

fn int_of(v: &Value) -> Option<i64> {
    match v {
        Value::Byte(x) => Some(*x as i64),
        Value::Short(x) => Some(*x as i64),
        Value::Int(x) => Some(*x as i64),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    State(String),
    Str(String),
    Num(f64),
    Bool(bool),
    Op(&'static str),
}

fn tokenize(s: &str) -> Option<Vec<Tok>> {
    let c: Vec<char> = s.chars().collect();
    let mut i = 0;
    let mut out = vec![];
    while i < c.len() {
        let ch = c[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        let rest: String = c[i..].iter().take(20).collect::<String>().to_ascii_lowercase();
        if rest.starts_with("q.block_state") || rest.starts_with("query.block_state") {
            // q.block_state('name')
            while i < c.len() && c[i] != '(' {
                i += 1;
            }
            i += 1;
            while i < c.len() && c[i].is_whitespace() {
                i += 1;
            }
            let q = *c.get(i)?;
            i += 1;
            let st = i;
            while i < c.len() && c[i] != q {
                i += 1;
            }
            let name: String = c[st..i].iter().collect();
            i += 1;
            while i < c.len() && c[i] != ')' {
                i += 1;
            }
            i += 1;
            out.push(Tok::State(name));
        } else if ch == '\'' || ch == '"' {
            let st = i + 1;
            i += 1;
            while i < c.len() && c[i] != ch {
                i += 1;
            }
            out.push(Tok::Str(c[st..i].iter().collect()));
            i += 1;
        } else if ch.is_ascii_digit() || (ch == '-' && c.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
            let st = i;
            i += 1;
            while i < c.len() && (c[i].is_ascii_digit() || c[i] == '.') {
                i += 1;
            }
            out.push(Tok::Num(c[st..i].iter().collect::<String>().parse().ok()?));
        } else if rest.starts_with("true") {
            out.push(Tok::Bool(true));
            i += 4;
        } else if rest.starts_with("false") {
            out.push(Tok::Bool(false));
            i += 5;
        } else {
            let two: String = c[i..(i + 2).min(c.len())].iter().collect();
            let op = match two.as_str() {
                "==" => "==",
                "!=" => "!=",
                "&&" => "&&",
                "||" => "||",
                _ => match ch {
                    '(' => "(",
                    ')' => ")",
                    '!' => "!",
                    _ => return None,
                },
            };
            i += op.len();
            out.push(Tok::Op(op));
        }
    }
    Some(out)
}

fn parse_or(t: &[Tok], p: &mut usize) -> Option<Cond> {
    let mut l = parse_and(t, p)?;
    while t.get(*p) == Some(&Tok::Op("||")) {
        *p += 1;
        l = Cond::Or(Box::new(l), Box::new(parse_and(t, p)?));
    }
    Some(l)
}

fn parse_and(t: &[Tok], p: &mut usize) -> Option<Cond> {
    let mut l = parse_unary(t, p)?;
    while t.get(*p) == Some(&Tok::Op("&&")) {
        *p += 1;
        l = Cond::And(Box::new(l), Box::new(parse_unary(t, p)?));
    }
    Some(l)
}

fn parse_unary(t: &[Tok], p: &mut usize) -> Option<Cond> {
    match t.get(*p)? {
        Tok::Op("!") => {
            *p += 1;
            Some(Cond::Not(Box::new(parse_unary(t, p)?)))
        }
        Tok::Op("(") => {
            *p += 1;
            let c = parse_or(t, p)?;
            (t.get(*p) == Some(&Tok::Op(")"))).then_some(())?;
            *p += 1;
            Some(c)
        }
        Tok::State(name) => {
            let name = name.clone();
            *p += 1;
            let eq = match t.get(*p) {
                Some(Tok::Op("==")) => true,
                Some(Tok::Op("!=")) => false,
                _ => return None,
            };
            *p += 1;
            let v = match t.get(*p)? {
                Tok::Str(s) => Value::String(s.clone()),
                Tok::Num(n) => Value::Int(*n as i32),
                Tok::Bool(b) => Value::Byte(*b as i8),
                _ => return None,
            };
            *p += 1;
            Some(Cond::Eq(name, v, eq))
        }
        Tok::Bool(b) => {
            let b = *b;
            *p += 1;
            Some(Cond::Const(b))
        }
        Tok::Num(n) => {
            let n = *n;
            *p += 1;
            Some(Cond::Const(n != 0.0))
        }
        _ => None,
    }
}

// ---- 変換 ----

const FACES6: [&str; 6] = ["down", "up", "north", "south", "west", "east"];

/// 状態の値（JSON → NBT）
fn state_values(v: &J) -> Vec<Value> {
    match v {
        J::Array(a) => a
            .iter()
            .filter_map(|x| match x {
                J::Bool(b) => Some(Value::Byte(*b as i8)),
                J::Number(n) => Some(Value::Int(n.as_i64()? as i32)),
                J::String(s) => Some(Value::String(s.clone())),
                _ => None,
            })
            .collect(),
        J::Object(o) => {
            // {"values": {"min": 0, "max": 5}}
            let r = o.get("values").unwrap_or(v);
            let (lo, hi) = (r["min"].as_i64().unwrap_or(0), r["max"].as_i64().unwrap_or(0));
            (lo..=hi).map(|x| Value::Int(x as i32)).collect()
        }
        _ => vec![],
    }
}

fn f3(v: &J, d: [f32; 3]) -> [f32; 3] {
    let a = v.as_array();
    let g = |i: usize| a.and_then(|a| a.get(i)).map(|x| f(x, d[i])).unwrap_or(d[i]);
    [g(0), g(1), g(2)]
}

fn box_of(o: &J) -> [f32; 6] {
    let org = f3(&o["origin"], [-8.0, 0.0, -8.0]);
    let size = f3(&o["size"], [16.0, 16.0, 16.0]);
    // X は向きが逆（BDS: minX = 8 - origin.x - size.x。左右対称でない 285 個で確かめた）
    let min = [8.0 - org[0] - size[0], org[1], org[2] + 8.0];
    [min[0], min[1], min[2], min[0] + size[0], min[1] + size[1], min[2] + size[2]]
}

/// components（ブロック本体か permutation）を NBT と物理の性質にする
fn convert_components(c: &J, fv: u64, nbt: &mut Compound, phys: &mut Phys, tags: &mut Vec<String>) {
    let Some(obj) = c.as_object() else { return };
    let mut v1_custom = false;
    let mut v2_custom = false;
    for (k, v) in obj {
        match k.as_str() {
            "minecraft:collision_box" => {
                let (enabled, boxes): (bool, Vec<[f32; 6]>) = match v {
                    J::Bool(e) => (*e, vec![]),
                    J::Object(_) => (true, vec![box_of(v)]),
                    J::Array(a) => (true, a.iter().map(box_of).collect()),
                    _ => (true, vec![]),
                };
                let list = boxes
                    .iter()
                    .map(|bx| {
                        Compound(
                            ["minX", "minY", "minZ", "maxX", "maxY", "maxZ"].iter().zip(bx.iter()).map(|(k, x)| (k.to_string(), Value::Float(*x))).collect(),
                        )
                    })
                    .collect();
                nbt.insert(k.clone(), comp(vec![("boxes", list_c(list)), ("enabled", byte(enabled))]));
                phys.collision = Some(if !enabled {
                    vec![]
                } else if boxes.is_empty() {
                    vec![[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]]
                } else {
                    boxes.iter().map(|bx| bx.map(|x| x / 16.0)).collect()
                });
            }
            "minecraft:selection_box" => {
                let (enabled, org, size) = match v {
                    J::Bool(e) => (*e, [-8.0, 0.0, -8.0], [16.0, 16.0, 16.0]),
                    J::Object(_) => (true, f3(&v["origin"], [-8.0, 0.0, -8.0]), f3(&v["size"], [16.0, 16.0, 16.0])),
                    _ => (true, [-8.0, 0.0, -8.0], [16.0, 16.0, 16.0]),
                };
                nbt.insert(k.clone(), comp(vec![("enabled", byte(enabled)), ("origin", list_f(&org)), ("size", list_f(&size))]));
            }
            "minecraft:destructible_by_mining" => {
                let mut c = Compound::new();
                let secs = match v {
                    J::Bool(false) => -1.0,
                    J::Bool(true) => 0.0,
                    J::Object(_) => f(&v["seconds_to_destroy"], 0.0),
                    _ => f(v, 0.0),
                };
                if let Some(a) = v["item_specific_speeds"].as_array() {
                    let l = a
                        .iter()
                        .map(|x| {
                            let name = x["item"].as_str().or_else(|| x["item"]["name"].as_str()).unwrap_or("").to_string();
                            Compound::new()
                                .with("destroy_speed", Value::Float(f(&x["destroy_speed"], 0.0)))
                                .with("item", comp(vec![("Aux", Value::Short(32767)), ("Name", Value::String(name))]))
                        })
                        .collect();
                    c.insert("item_specific_speeds", list_c(l));
                    phys.item_speeds = Some(a.iter().filter_map(|x| Some((item_key(&x["item"])?, f(&x["destroy_speed"], 0.0)))).collect());
                }
                c.insert("value", Value::Float(secs));
                nbt.insert(k.clone(), Value::Compound(c));
                phys.hardness = Some(secs);
            }
            // 古い名前（1.16.100 の destroy_time）。BDS は destructible_by_mining として送る
            "minecraft:destroy_time" if obj.get("minecraft:destructible_by_mining").is_none() => {
                let secs = f(v, 0.0);
                nbt.insert("minecraft:destructible_by_mining", comp(vec![("value", Value::Float(secs))]));
                phys.hardness = Some(secs);
            }
            "minecraft:display_name" => {
                let t = v.as_str().or_else(|| v["value"].as_str()).unwrap_or("");
                nbt.insert(k.clone(), comp(vec![("value", s(t))]));
            }
            "minecraft:friction" => {
                let x = if v.is_object() { f(&v["value"], 0.4) } else { f(v, 0.4) };
                nbt.insert(k.clone(), comp(vec![("value", Value::Float(x))]));
            }
            "minecraft:geometry" => {
                let (id, bones, culling, uv_lock, layer) = match v {
                    J::String(s) => (s.clone(), None, String::new(), false, None),
                    J::Object(_) => (
                        v["identifier"].as_str().unwrap_or("").to_string(),
                        v["bone_visibility"].as_object().cloned(),
                        v["culling"].as_str().unwrap_or("").to_string(),
                        b(&v["uv_lock"], false),
                        v["culling_layer"].as_str().map(String::from),
                    ),
                    _ => (String::new(), None, String::new(), false, None),
                };
                let v1 = id == "minecraft:geometry.full_block" && fv < ver(1, 26, 0);
                let mut bv = Compound::new();
                for (bn, x) in bones.into_iter().flatten() {
                    let t = match &x {
                        J::Bool(true) => "1.000000".to_string(),
                        J::Bool(false) => "0.000000".to_string(),
                        J::String(s) => s.clone(),
                        J::Number(n) => format!("{:.6}", n.as_f64().unwrap_or(0.0)),
                        _ => continue,
                    };
                    bv.insert(bn, Value::String(t));
                }
                nbt.insert(
                    k.clone(),
                    comp(vec![
                        ("bone_visibility", Value::Compound(bv)),
                        ("culling", Value::String(culling)),
                        ("culling_layer", s(layer.as_deref().unwrap_or("minecraft:culling_layer.undefined"))),
                        ("culling_shape", s("")),
                        ("identifier", Value::String(if v1 { "minecraft:geometry.full_block_v1".into() } else { id })),
                        ("ignoreGeometryForIsSolid", byte(fv < ver(1, 21, 90))),
                        ("isV1Fullblock", byte(v1)),
                        ("needsLegacyTopRotation", byte(false)),
                        ("useBlockTypeLightAbsorption", byte(false)),
                        ("uv_lock", byte(uv_lock)),
                    ]),
                );
            }
            "minecraft:light_dampening" => {
                let x = v.as_u64().unwrap_or(15).min(15) as i8;
                nbt.insert(k.clone(), comp(vec![("lightLevel", Value::Byte(x))]));
                phys.dampening = Some(x as u8);
            }
            "minecraft:light_emission" => {
                let x = v.as_u64().unwrap_or(0).min(15) as i8;
                nbt.insert(k.clone(), comp(vec![("emission", Value::Byte(x))]));
                phys.light = Some(x as u8);
            }
            "minecraft:material_instances" => {
                let mut mappings = Compound::new();
                let mut materials = Compound::new();
                for (face, m) in v.as_object().into_iter().flatten() {
                    match m {
                        J::String(to) => {
                            mappings.insert(face.clone(), comp(vec![("value", s(to))]));
                        }
                        J::Object(_) => {
                            let ao = match &m["ambient_occlusion"] {
                                J::Bool(x) => *x as i32 as f32,
                                J::Number(n) => n.as_f64().unwrap_or(1.0) as f32,
                                _ => 1.0,
                            };
                            let mut pb = 0i8;
                            if b(&m["face_dimming"], true) {
                                pb |= 1;
                            }
                            if b(&m["isotropic"], false) {
                                pb |= 2;
                            }
                            if fv >= ver(1, 21, 110) {
                                pb |= 4;
                            }
                            materials.insert(
                                face.clone(),
                                comp(vec![
                                    ("ambient_occlusion", Value::Float(ao)),
                                    ("packed_bools", Value::Byte(pb)),
                                    ("render_method", s(m["render_method"].as_str().unwrap_or("opaque"))),
                                    ("texture", s(m["texture"].as_str().unwrap_or(""))),
                                    ("tint_method", s(m["tint_method"].as_str().unwrap_or("none"))),
                                ]),
                            );
                        }
                        _ => {}
                    }
                }
                nbt.insert(k.clone(), comp(vec![("mappings", Value::Compound(mappings)), ("materials", Value::Compound(materials))]));
            }
            "minecraft:placement_filter" => {
                let conds = v["conditions"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|c| {
                        let mut faces = 0i8;
                        for fc in c["allowed_faces"].as_array().into_iter().flatten().filter_map(|x| x.as_str()) {
                            faces |= match fc {
                                "down" => 1,
                                "up" => 2,
                                "north" => 4,
                                "south" => 8,
                                "west" => 16,
                                "east" => 32,
                                "side" => 4 | 8 | 16 | 32,
                                "all" => 63,
                                _ => 0,
                            };
                        }
                        let filt = c["block_filter"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .map(|x| match x {
                                J::String(n) => Compound::new().with("name", s(n)),
                                _ => {
                                    let mut cc = Compound::new();
                                    if let Some(n) = x["name"].as_str() {
                                        cc.insert("name", s(n));
                                    }
                                    if let Some(t) = x["tags"].as_str() {
                                        cc.insert("tags", s(t));
                                    }
                                    cc
                                }
                            })
                            .collect();
                        Compound::new().with("allowed_faces", Value::Byte(faces)).with("block_filter", list_c(filt))
                    })
                    .collect();
                nbt.insert(k.clone(), comp(vec![("conditions", list_c(conds))]));
            }
            "minecraft:liquid_detection" => {
                let rules = v["detection_rules"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|r| {
                        let mut dirs = 0i8;
                        for d in r["stops_liquid_flowing_from_direction"].as_array().into_iter().flatten().filter_map(|x| x.as_str()) {
                            if let Some(i) = FACES6.iter().position(|x| *x == d) {
                                dirs |= 1 << i;
                            }
                        }
                        Compound::new()
                            .with("canContainLiquid", byte(b(&r["can_contain_liquid"], false)))
                            .with("liquidType", s(r["liquid_type"].as_str().unwrap_or("water")))
                            .with("onLiquidTouches", s(r["on_liquid_touches"].as_str().unwrap_or("blocking")))
                            .with("stopsLiquidFromDirection", Value::Byte(dirs))
                            .with("use_liquid_clipping", byte(b(&r["use_liquid_clipping"], true)))
                    })
                    .collect();
                nbt.insert(k.clone(), comp(vec![("detectionRules", list_c(rules))]));
            }
            "minecraft:crafting_table" => {
                nbt.insert(
                    k.clone(),
                    comp(vec![
                        ("crafting_tags", list_s(v["crafting_tags"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)))),
                        ("grid_size", Value::Int(v["grid_size"].as_i64().unwrap_or(3) as i32)),
                        ("table_name", s(v["table_name"].as_str().unwrap_or(""))),
                    ]),
                );
            }
            "minecraft:block_entity" => {
                if let Some(ct) = v.get("container").filter(|c| c.is_object()) {
                    nbt.insert(
                        "minecraft:container",
                        comp(vec![("slot_count", Value::Byte(ct["slot_count"].as_i64().unwrap_or(27) as i8)), ("title", s(ct["title"].as_str().unwrap_or("")))]),
                    );
                }
            }
            "minecraft:redstone_consumer" => {
                // スクリプトの onRedstoneUpdate が min_power を読む（src/script/host/blockcomp.rs）。クライアントへは送らない
                phys.custom.push((k.clone(), v.clone()));
            }
            "minecraft:custom_components" => {
                v1_custom = true;
                for n in v.as_array().into_iter().flatten().filter_map(|x| x.as_str()) {
                    phys.custom.push((n.to_string(), J::Object(Default::default())));
                }
            }
            "minecraft:tick" => {
                let r = v["interval_range"].as_array();
                let a = r.and_then(|r| r.first()).and_then(|x| x.as_i64()).unwrap_or(10) as i32;
                let b = r.and_then(|r| r.get(1)).and_then(|x| x.as_i64()).unwrap_or(a as i64) as i32;
                phys.tick = Some(([a, b], v["looping"].as_bool().unwrap_or(true)));
            }
            "minecraft:transformation" => {
                let r = f3(&v["rotation"], [0.0; 3]);
                let rp = f3(&v["rotation_pivot"], [0.0; 3]);
                let sc = f3(&v["scale"], [1.0; 3]);
                let sp = f3(&v["scale_pivot"], [0.0; 3]);
                let tr = f3(&v["translation"], [0.0; 3]);
                let q = |x: f32| ((x / 90.0).round() as i32).rem_euclid(4);
                nbt.insert(
                    k.clone(),
                    comp(vec![
                        ("RX", Value::Int(q(r[0]))),
                        ("RXP", Value::Float(rp[0])),
                        ("RY", Value::Int(q(r[1]))),
                        ("RYP", Value::Float(rp[1])),
                        ("RZ", Value::Int(q(r[2]))),
                        ("RZP", Value::Float(rp[2])),
                        ("SX", Value::Float(sc[0])),
                        ("SXP", Value::Float(sp[0])),
                        ("SY", Value::Float(sc[1])),
                        ("SYP", Value::Float(sp[1])),
                        ("SZ", Value::Float(sc[2])),
                        ("SZP", Value::Float(sp[2])),
                        ("TX", Value::Float(tr[0])),
                        ("TY", Value::Float(tr[1])),
                        ("TZ", Value::Float(tr[2])),
                        ("hasJsonVersionBeforeValidation", byte(false)),
                    ]),
                );
                phys.rot_y = Some(q(r[1]));
            }
            "minecraft:redstone_conductivity" => {
                nbt.insert(
                    k.clone(),
                    comp(vec![
                        ("allowsWireToStepDown", byte(b(&v["allows_wire_to_step_down"], true))),
                        ("redstoneConductor", byte(b(&v["redstone_conductor"], false))),
                    ]),
                );
            }
            "minecraft:replaceable" => {
                nbt.insert(k.clone(), Value::Compound(Compound::new()));
                phys.replaceable = Some(true);
            }
            "minecraft:tags" => {
                let a = if v.is_array() { v } else { &v["tags"] };
                tags.extend(a.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)));
            }
            "minecraft:loot" => phys.loot = Some(v.as_str().unwrap_or("").to_string()),
            "minecraft:destructible_by_explosion" => {
                phys.explosion = Some(match v {
                    J::Bool(false) => -1.0,
                    J::Object(_) => f(&v["explosion_resistance"], 0.0),
                    _ => 0.0,
                });
            }
            "minecraft:flammable" => {
                if let J::Object(_) = v {
                    phys.flame = Some([v["catch_chance_modifier"].as_i64().unwrap_or(5) as i32, v["destroy_chance_modifier"].as_i64().unwrap_or(20) as i32]);
                } else if b(v, false) {
                    phys.flame = Some([5, 20]);
                }
            }
            _ => {
                if let Some(t) = k.strip_prefix("tag:") {
                    tags.push(t.to_string());
                } else if !k.starts_with("minecraft:") {
                    // 名前空間つきの独自コンポーネント（スクリプトで登録するもの）
                    v2_custom = true;
                    phys.custom.push((k.clone(), v.clone()));
                }
                // ほかの minecraft: のもの（map_color・movable・tick など）は BDS も送らない
            }
        }
    }
    if v1_custom || v2_custom {
        nbt.insert(
            "minecraft:custom_components",
            comp(vec![("hasPlayerInteract", byte(v1_custom)), ("hasPlayerPlacing", byte(v1_custom)), ("isV1Component", byte(v1_custom))]),
        );
    }
}

/// block_entity に dynamic_properties: true を書いた独自ブロック（スクリプトの minecraft:dynamic_properties が付く。script/block_dyp.rs）
static DYN_PROPS: std::sync::Mutex<Option<std::collections::HashSet<String>>> = std::sync::Mutex::new(None);
static CONTAINERS: std::sync::Mutex<Option<std::collections::HashMap<String, u8>>> = std::sync::Mutex::new(None);
/// 独自ブロックの入れ物の場所の数（入れ物でなければ None）
pub fn container_slots(name: &str) -> Option<u8> {
    CONTAINERS.lock().unwrap().as_ref()?.get(name).copied()
}
pub fn has_dynamic_properties(name: &str) -> bool {
    DYN_PROPS.lock().unwrap().as_ref().is_some_and(|s| s.contains(name))
}
/// block_entity に entity_storage（真偽または欄を持つ物）を書いた独自ブロック（スクリプトの minecraft:entity_storage が付く）。
/// 2.13.0-beta の index.d.ts は「block_entity で入れ物を有効にしたブロックに付く」とだけ書く。JSON の欄の名前（entity_storage）は BDS では未確認の推測
static ENTITY_STORAGE: std::sync::Mutex<Option<std::collections::HashSet<String>>> = std::sync::Mutex::new(None);
pub fn has_entity_storage(name: &str) -> bool {
    ENTITY_STORAGE.lock().unwrap().as_ref().is_some_and(|s| s.contains(name))
}

/// menu_category の is_hidden_in_commands が true の独自ブロック。BDS 1.26.70.3 では setblock・fill などの名前で構文の誤り（12/12 料理の置物 4140 個で確かめた）
static CMD_HIDDEN: std::sync::Mutex<Option<std::collections::HashSet<String>>> = std::sync::Mutex::new(None);
pub fn hidden_in_commands(name: &str) -> bool {
    CMD_HIDDEN.lock().unwrap().as_ref().is_some_and(|s| s.contains(name))
}

pub fn convert(name: &str, j: &J, pack: &Pack, id: i32) -> Result<Block, String> {
    let fv = version_num(&j["format_version"]);
    let b = &j["minecraft:block"];
    // BDS 1.26.70.3: block_entity が dynamic_properties: true のときだけ付く（container だけの物には無い）
    if b["components"]["minecraft:block_entity"]["dynamic_properties"].as_bool() == Some(true) {
        DYN_PROPS.lock().unwrap().get_or_insert_with(Default::default).insert(name.to_string());
    }
    if b["components"]["minecraft:block_entity"].get("entity_storage").is_some_and(|v| v.as_bool() != Some(false) && !v.is_null()) {
        ENTITY_STORAGE.lock().unwrap().get_or_insert_with(Default::default).insert(name.to_string());
    }
    // block_entity の container（入れ物。開くと窓の種類 37・場所は slot_count。blocks/entity.rs の BlockContainer<数>）
    if let Some(ct) = b["components"]["minecraft:block_entity"].get("container").filter(|c| c.is_object()) {
        let n = ct["slot_count"].as_u64().unwrap_or(27).clamp(1, 255) as u8;
        CONTAINERS.lock().unwrap().get_or_insert_with(Default::default).insert(name.to_string(), n);
    }
    let d = &b["description"];
    let mut nbt = Compound::new();
    let mut comps = Compound::new();
    let mut base = Phys::default();
    let mut tags = vec![];
    convert_components(&b["components"], fv, &mut comps, &mut base, &mut tags);
    // BDS 1.26.66 で確かめた決まり（12/8、tools/bds-block-tags の BDS に試しのブロックを入れて StartGame を写した）:
    // - geometry（unit_cube も）は 1.19.40 から、collision_box・entity_collision は 1.19.50 から。それより古い版で使うとブロックごと読まない。
    // - geometry も material_instances も無いブロックも読む。1.21.30 より古い版なら redstone_conductivity（両方 true）を足して送る。
    let has = |k: &str| b["components"].get(k).is_some();
    if fv < ver(1, 19, 40) && (has("minecraft:geometry") || has("minecraft:unit_cube")) {
        return Err("geometry は format_version 1.19.40 から（BDS も読まない）".into());
    }
    if fv < ver(1, 19, 50) && (has("minecraft:collision_box") || has("minecraft:entity_collision")) {
        return Err("collision_box は format_version 1.19.50 から（BDS も読まない）".into());
    }
    if !has("minecraft:geometry") && !has("minecraft:material_instances") && fv < ver(1, 21, 30) && comps.get("minecraft:redstone_conductivity").is_none() {
        comps.insert("minecraft:redstone_conductivity", comp(vec![("allowsWireToStepDown", byte(true)), ("redstoneConductor", byte(true))]));
    }
    let conductor = match comps.get("minecraft:redstone_conductivity") {
        Some(Value::Compound(c)) => Some(matches!(c.get("redstoneConductor"), Some(Value::Byte(1)))),
        _ => None,
    };
    // 状態（BDS は名前の逆順で並べる。1 例で確かめただけ）
    let mut states: Vec<(String, Vec<Value>)> = vec![];
    if let Some(o) = d["states"].as_object() {
        for (k, v) in o.iter().rev() {
            states.push((k.clone(), state_values(v)));
        }
    }
    let mut props = vec![];
    for (k, vals) in &states {
        props.push(Compound::new().with("enum", Value::List(vals.first().map(|x| x.tag()).unwrap_or(3), vals.clone())).with("name", s(k)));
    }
    // 特性（traits）
    let mut traits = vec![];
    let strs = |a: &[&str]| a.iter().map(|x| Value::String(x.to_string())).collect::<Vec<_>>();
    if let Some(t) = d["traits"].as_object() {
        if let Some(pd) = t.get("minecraft:placement_direction") {
            let en: Vec<&str> = pd["enabled_states"].as_array().into_iter().flatten().filter_map(|x| x.as_str()).collect();
            let has = |n: &str| en.contains(&n);
            if has("minecraft:cardinal_direction") {
                states.push(("minecraft:cardinal_direction".into(), strs(&["south", "west", "north", "east"])));
            }
            if has("minecraft:facing_direction") {
                states.push(("minecraft:facing_direction".into(), strs(&FACES6)));
            }
            if has("minecraft:corner_and_cardinal_direction") {
                states.push((
                    "minecraft:corner_and_cardinal_direction".into(),
                    strs(&["south", "west", "north", "east", "south_east", "south_west", "north_west", "north_east"]),
                ));
            }
            traits.push(
                Compound::new()
                    .with("blocks_to_corner_with", Value::List(10, vec![]))
                    .with(
                        "enabled_states",
                        comp(vec![
                            ("cardinal_direction", byte(has("minecraft:cardinal_direction"))),
                            ("corner_and_cardinal_direction", byte(has("minecraft:corner_and_cardinal_direction"))),
                            ("facing_direction", byte(has("minecraft:facing_direction"))),
                            ("sixteen_way_rotation", byte(has("minecraft:sixteen_way_rotation"))),
                        ]),
                    )
                    .with("name", s("minecraft:placement_direction"))
                    .with("y_rotation_offset", Value::Float(f(&pd["y_rotation_offset"], 0.0))),
            );
        }
        if let Some(pp) = t.get("minecraft:placement_position") {
            let en: Vec<&str> = pp["enabled_states"].as_array().into_iter().flatten().filter_map(|x| x.as_str()).collect();
            let has = |n: &str| en.contains(&n);
            if has("minecraft:block_face") {
                states.push(("minecraft:block_face".into(), strs(&FACES6)));
            }
            if has("minecraft:vertical_half") {
                states.push(("minecraft:vertical_half".into(), strs(&["bottom", "top"])));
            }
            traits.push(
                Compound::new()
                    .with("enabled_states", comp(vec![("block_face", byte(has("minecraft:block_face"))), ("vertical_half", byte(has("minecraft:vertical_half")))]))
                    .with("name", s("minecraft:placement_position")),
            );
        }
    }
    // permutations
    let mut perms = vec![];
    let mut perm_nbt = vec![];
    for p in b["permutations"].as_array().into_iter().flatten() {
        let cond = p["condition"].as_str().unwrap_or("");
        let mut pc = Compound::new();
        let mut ph = Phys::default();
        let mut _t = vec![];
        convert_components(&p["components"], fv, &mut pc, &mut ph, &mut _t);
        perm_nbt.push(Compound::new().with("components", Value::Compound(pc)).with("condition", s(cond)));
        perms.push((Cond::parse(cond), ph));
    }
    // menu_category
    let mc = &d["menu_category"];
    let category = mc["category"].as_str().unwrap_or("none").to_string();
    let group = ns_group(mc["group"].as_str().unwrap_or(""));
    let hidden = b_hidden(mc);
    if hidden {
        CMD_HIDDEN.lock().unwrap().get_or_insert_with(Default::default).insert(name.to_string());
    }
    let x_tags = tags.clone();
    if !tags.is_empty() {
        nbt.insert("blockTags", list_s(tags));
    }
    nbt.insert("components", Value::Compound(comps));
    nbt.insert(
        "menu_category",
        comp(vec![("category", s(&category)), ("group", s(&group)), ("is_hidden_in_commands", byte(hidden))]),
    );
    nbt.insert("molangVersion", Value::Int(pack.molang));
    if !perm_nbt.is_empty() {
        nbt.insert("permutations", list_c(perm_nbt));
    }
    if !props.is_empty() {
        nbt.insert("properties", list_c(props));
    }
    if !traits.is_empty() {
        nbt.insert("traits", list_c(traits));
    }
    nbt.insert("vanilla_block_data", comp(vec![("block_id", Value::Int(id)), ("material", s("dirt"))]));
    let workbench = b["components"].get("minecraft:crafting_table").is_some()
        || b["permutations"].as_array().into_iter().flatten().any(|p| p["components"].get("minecraft:crafting_table").is_some());
    let x = crate::game::bp::block::BlockX {
        filter: b["components"].get("minecraft:placement_filter").map(crate::game::bp::block::parse_filter).unwrap_or_default(),
        y_quarters: ((d["traits"]["minecraft:placement_direction"]["y_rotation_offset"].as_f64().unwrap_or(0.0) / 90.0).round() as i64).rem_euclid(4) as u8,
        tags: x_tags,
        conductor,
        friction: match &b["components"]["minecraft:friction"] {
            J::Null => None,
            v if v.is_object() => Some(f(&v["value"], 0.4)),
            v => Some(f(v, 0.4)),
        },
        movement: crate::game::bp::block::movement_of(&b["components"]["minecraft:movable"]),
        map_color: crate::game::bp::block::map_color_of(&b["components"]["minecraft:map_color"]),
    };
    Ok(Block { name: name.to_string(), id, nbt, states, base, perms, category, group, hidden, workbench, x })
}

fn b_hidden(mc: &J) -> bool {
    b(&mc["is_hidden_in_commands"], false)
}

/// loot_tables の JSON → ドロップの結果と割合（プールごとに重みで 1 つ。数の幅は均等に分ける）
pub fn loot_outcomes(t: &J) -> Vec<Outcome> {
    let mut acc: Vec<Outcome> = vec![(vec![], 1.0)];
    for pool in t["pools"].as_array().into_iter().flatten() {
        let rolls = match &pool["rolls"] {
            J::Number(n) => n.as_u64().unwrap_or(1) as usize,
            J::Object(o) => o.get("max").and_then(|x| x.as_u64()).unwrap_or(1) as usize,
            _ => 1,
        };
        let entries = pool["entries"].as_array().cloned().unwrap_or_default();
        let total: f64 = entries.iter().map(|e| e["weight"].as_f64().unwrap_or(1.0)).sum();
        if total <= 0.0 {
            continue;
        }
        // 1 回分の結果
        let mut one: Vec<Outcome> = vec![];
        for e in &entries {
            let w = (e["weight"].as_f64().unwrap_or(1.0) / total) as f32;
            if e["type"].as_str() != Some("item") {
                one.push((vec![], w));
                continue;
            }
            let name = e["name"].as_str().unwrap_or("").to_string();
            let name = if name.contains(':') { name } else { format!("minecraft:{name}") };
            let mut counts: Vec<u8> = vec![1];
            let mut meta = 0u32;
            for func in e["functions"].as_array().into_iter().flatten() {
                match func["function"].as_str() {
                    Some("set_count") => {
                        counts = match &func["count"] {
                            J::Number(n) => vec![n.as_u64().unwrap_or(1) as u8],
                            J::Object(o) => {
                                let lo = o.get("min").and_then(|x| x.as_u64()).unwrap_or(1);
                                let hi = o.get("max").and_then(|x| x.as_u64()).unwrap_or(lo).max(lo);
                                (lo..=hi).map(|x| x.min(64) as u8).collect()
                            }
                            _ => vec![1],
                        }
                    }
                    Some("set_data") => meta = func["data"].as_u64().unwrap_or(0) as u32,
                    _ => {}
                }
            }
            let n = counts.len() as f32;
            for c in counts {
                one.push((if c == 0 { vec![] } else { vec![(name.clone(), meta, c)] }, w / n));
            }
        }
        for _ in 0..rolls.min(4) {
            // 同じ結果はまとめる（同じアイテムの数を足し、並びをそろえる）
            let mut merged: std::collections::HashMap<Vec<(String, u32, u8)>, f32> = std::collections::HashMap::new();
            for (a, pa) in &acc {
                for (b, pb) in &one {
                    let mut items = a.clone();
                    for it in b {
                        match items.iter_mut().find(|x| x.0 == it.0 && x.1 == it.1) {
                            Some(x) => x.2 = x.2.saturating_add(it.2),
                            None => items.push(it.clone()),
                        }
                    }
                    items.sort();
                    *merged.entry(items).or_default() += pa * pb;
                }
            }
            acc = merged.into_iter().collect();
            // 増えすぎたら、起こりやすい 256 個だけ残して割合を足し直す
            if acc.len() > 256 {
                acc.sort_by(|a, b| b.1.total_cmp(&a.1));
                acc.truncate(256);
                let sum: f32 = acc.iter().map(|x| x.1).sum();
                for x in acc.iter_mut() {
                    x.1 /= sum;
                }
            }
        }
    }
    acc.shrink_to_fit();
    acc
}

/// item_specific_speeds の item（名前・{"name"}・{"tags": "q.any_tag('minecraft:is_pickaxe')"}）を鍵にする。
/// タグは道具の種類だけ分かる（is_pickaxe/is_axe/is_shovel/is_hoe/is_sword → "#pickaxe" など。is_tool → "#tool"）。
fn item_key(v: &J) -> Option<String> {
    if let Some(n) = v.as_str().or_else(|| v["name"].as_str()) {
        return Some(if n.contains(':') { n.to_string() } else { format!("minecraft:{n}") });
    }
    let t = v["tags"].as_str()?;
    for k in ["pickaxe", "axe", "shovel", "hoe", "sword", "tool"] {
        if t.contains(&format!("minecraft:is_{k}'")) || t.contains(&format!("minecraft:is_{k}\"")) {
            return Some(format!("#{k}"));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conv(src: &str) -> Result<Block, String> {
        let j: J = serde_json::from_str(src).unwrap();
        let p = Pack { dir: std::path::PathBuf::new(), name: "t".into(), molang: 13 };
        convert("t:x", &j, &p, 10000)
    }

    fn comps(b: &Block) -> &Compound {
        match b.nbt.get("components") {
            Some(Value::Compound(c)) => c,
            _ => panic!("components が無い"),
        }
    }

    /// 12/8 に BDS 1.26.66 で写した形（geometry・material_instances の無い古いブロック）
    #[test]
    fn old_blocks_like_bds() {
        let b = conv(r#"{"format_version":"1.19.80","minecraft:block":{"description":{"identifier":"t:x"},"components":{}}}"#).unwrap();
        assert!(comps(&b).get("minecraft:redstone_conductivity").is_some(), "1.21.30 より前は redstone_conductivity を足す");
        assert_eq!(b.x.conductor, Some(true));
        let b = conv(r#"{"format_version":"1.21.30","minecraft:block":{"description":{"identifier":"t:x"},"components":{}}}"#).unwrap();
        assert!(comps(&b).get("minecraft:redstone_conductivity").is_none());
        let b = conv(r#"{"format_version":"1.16.100","minecraft:block":{"description":{"identifier":"t:x"},"components":{"minecraft:destroy_time":1}}}"#).unwrap();
        assert!(comps(&b).get("minecraft:destructible_by_mining").is_some(), "destroy_time は destructible_by_mining で送る");
        assert_eq!(b.base.hardness, Some(1.0));
        assert!(conv(r#"{"format_version":"1.19.0","minecraft:block":{"description":{"identifier":"t:x"},"components":{"minecraft:geometry":"minecraft:geometry.full_block"}}}"#).is_err());
        assert!(conv(r#"{"format_version":"1.16.100","minecraft:block":{"description":{"identifier":"t:x"},"components":{"minecraft:unit_cube":{}}}}"#).is_err());
        let b = conv(r#"{"format_version":"1.19.80","minecraft:block":{"description":{"identifier":"t:x"},"components":{"minecraft:material_instances":{"*":{"texture":"stone"}}}}}"#).unwrap();
        assert!(comps(&b).get("minecraft:redstone_conductivity").is_none(), "material_instances があれば足さない");
        let b = conv(r#"{"format_version":"1.21.40","minecraft:block":{"description":{"identifier":"t:x"},"components":{"minecraft:friction":0.1}}}"#).unwrap();
        assert_eq!(b.x.friction, Some(0.1));
        let b = conv(r#"{"format_version":"1.21.40","minecraft:block":{"description":{"identifier":"t:x"},"components":{"minecraft:movable":{"movement_type":"immovable"}}}}"#).unwrap();
        assert_eq!(b.x.movement, Some(crate::game::bp::block::Movement::Immovable));
        let b = conv(r##"{"format_version":"1.21.40","minecraft:block":{"description":{"identifier":"t:x"},"components":{"minecraft:map_color":"#B02E26"}}}"##).unwrap();
        assert_eq!(b.x.map_color, Some([0xb0, 0x2e, 0x26]));
    }
}
