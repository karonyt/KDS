//! アドオンの独自のパーティクル（RP の particles/*.json）を Java の人へ。
//!
//! 起動のとき、配っているリソースパック（shared.packs の zip）の particles/*.json を読み、1 つずつ次を決める（`init`）:
//! - 絵・大きさ・数・寿命・動き（初速・加速・抵抗）・色・向き（facing_camera_mode）。
//! - Java 用リソースパックのモデル名: `karo:particle/<名前空間>/<名前>`（例 mc:skill_fx_burst → karo:particle/mc/skill_fx_burst）。
//!   絵を 1×1 ブロックの板（中心が原点・表が +Z）にしたモデルを、この名前の item_model として Java 用リソースパックに置く（変換は別の担当）。
//!   item_display の物は minecraft:paper に部品 item_model（このモデル名）と custom_model_data（strings[0] = 元の名前・colors[0] = 色）を付ける。
//! - いちばん近いバニラの Java の粒（Java 用リソースパックが無いとき・数が多いときに混ぜる）。
//!
//! 出し方（`spawn`）:
//! - KARO_JAVA_PARTICLE_MODELS=1（Java 用リソースパックを配ってから立てる）: item_display を出す（その Java の人へだけ）。
//!   billboard は facing_camera_mode から（rotate_xyz/lookat_xyz → center、rotate_y/lookat_y → vertical、direction_*/emitter_transform_* → fixed で
//!   transformation の回転に向きを入れる）。動きは寿命ぶんの移動を補間（transformation の補間）で 1 回で動かし、寿命で消す。
//!   1 回に出す display は 6 個まで・1 人が同時に見る display は 48 個まで。数の多いもの（煙など）は残りをバニラの粒で出す。
//! - 立っていないとき: バニラの粒だけ（絵が要るもの＝チュートリアルの絵・QR など、バニラに近いものが無いものは出さない）。
//! - KARO_JAVA_FX_TEXT="名前=文字;…": 文字が決まる粒は text_display（billboard center）で出す。
//!
//! KARO_JAVA_FX_TABLE=<ファイル> のとき、読んだ表（名前・モデル・向き・大きさ・寿命・数・色・バニラの粒）を書き出す。

use super::codec::W;
use super::data::JavaData;
use super::fx::{Fx, particle_id, particles_raw, remove_entities, send};
use super::play::JP;
use crate::game::session::Shared;
use std::collections::{HashMap, VecDeque};
use std::sync::OnceLock;

macro_rules! pk {
    ($d:expr, $n:literal) => {{
        static P: std::sync::OnceLock<i32> = std::sync::OnceLock::new();
        W::packet(*P.get_or_init(|| $d.pid("play", "clientbound", $n)))
    }};
}

/// 26.3 の番号（tools/java-check で jar から確かめた: EntityType・DataComponents・Display の EntityDataAccessor）
const ITEM_DISPLAY: i32 = 73;
const TEXT_DISPLAY: i32 = 135;
const COMP_ITEM_MODEL: i32 = 10;
const COMP_CUSTOM_MODEL_DATA: i32 = 17;
/// 1 回に出す display の数・1 人が同時に見る数
const PER_SPAWN: usize = 6;
const CAP: usize = 48;

/// 向き（Java の billboard: 0 fixed・1 vertical・2 horizontal・3 center）
#[derive(Clone, Copy, Debug)]
pub(crate) struct Facing {
    pub billboard: u8,
    /// fixed のときの回転（x, y, z, w）
    pub rot: [f32; 4],
    /// 速度の向きに合わせる（direction mode derive_from_velocity）
    pub by_velocity: bool,
    /// どの軸を向きに合わせるか（0 x・1 y・2 z）
    pub axis: u8,
}

#[derive(Clone, Debug)]
pub(crate) struct Def {
    pub name: String,
    pub model: String,
    pub facing: Facing,
    pub mode: String,
    /// 幅・高さ（ブロック。統合版の size は半分の長さなので 2 倍）
    pub size: [f32; 2],
    pub life: f32,
    pub count: u32,
    pub speed: f32,
    /// 向き: None = 外向き（球・円の形）、Some = その向き
    pub dir: Option<[f32; 3]>,
    pub accel: [f32; 3],
    pub drag: f32,
    pub radius: f32,
    pub offset: [f32; 3],
    /// 決まった色（RRGGBB）。None = 白か、変数（variable.color）
    pub tint: Option<u32>,
    pub color_var: bool,
    /// 色の式（r・g・b。variable.* を使うもの）。届いた MoLang の変数で計算する
    pub tint_expr: Option<[String; 3]>,
    pub fade: bool,
    /// 絵が要る（文字・QR・看板の絵など。バニラの粒で代わりにしない）
    pub picture: bool,
    pub texture: String,
    /// いちばん近いバニラの粒（名前・追加）
    pub approx: Option<(&'static str, String)>,
}

static DEFS: OnceLock<HashMap<String, Def>> = OnceLock::new();

fn defs() -> &'static HashMap<String, Def> {
    DEFS.get_or_init(HashMap::new)
}

fn models_on() -> bool {
    static M: OnceLock<bool> = OnceLock::new();
    *M.get_or_init(|| std::env::var("KARO_JAVA_PARTICLE_MODELS").is_ok_and(|v| v == "1"))
}

fn text_of(name: &str) -> Option<&'static str> {
    static T: OnceLock<HashMap<String, String>> = OnceLock::new();
    let m = T.get_or_init(|| {
        let mut m = HashMap::new();
        for e in std::env::var("KARO_JAVA_FX_TEXT").unwrap_or_default().split(';') {
            if let Some((k, v)) = e.split_once('=') {
                m.insert(k.trim().to_string(), v.to_string());
            }
        }
        m
    });
    m.get(name).map(|s| s.as_str())
}

// ---- 読む ----

/// 起動のとき 1 回（mod.rs の JavaServer::start）
pub(crate) fn init(shared: &Shared) {
    if DEFS.get().is_some() {
        return;
    }
    let t = std::time::Instant::now();
    let mut m: HashMap<String, Def> = HashMap::new();
    for p in &shared.packs.list {
        let mut buf = vec![0u8; p.size as usize];
        use crate::os::ReadAt;
        if p.file.read_exact_at(&mut buf, 0).is_err() {
            continue;
        }
        for (path, body) in read_zip_particles(&buf).unwrap_or_default() {
            match parse(&body) {
                Some(d) => {
                    m.entry(d.name.clone()).or_insert(d);
                }
                None => eprintln!("java: 粒の定義を読めない: {path}"),
            }
        }
    }
    if let Ok(f) = std::env::var("KARO_JAVA_FX_TABLE") {
        let _ = std::fs::write(&f, table(&m));
    }
    if !m.is_empty() {
        eprintln!("java: アドオンの粒 {} 個（Java 用のモデル {}・{:?}）", m.len(), if models_on() { "あり" } else { "なし: バニラの粒で代わり" }, t.elapsed());
    }
    let _ = DEFS.set(m);
}

/// 表（報告・確かめ用）
fn table(m: &HashMap<String, Def>) -> String {
    let mut v: Vec<&Def> = m.values().collect();
    v.sort_by(|a, b| a.name.cmp(&b.name));
    let mut s = String::from("名前\tモデル\t向き\tbillboard\t大きさ\t寿命\t数\t色\tバニラの粒\t絵が要る\t絵\n");
    for d in v {
        let bb = ["fixed", "vertical", "horizontal", "center"][d.facing.billboard as usize & 3];
        let col = match (d.tint, d.color_var) {
            (_, true) => "変数".to_string(),
            (Some(c), _) => format!("#{c:06x}"),
            _ => "-".into(),
        };
        let ap = d.approx.as_ref().map(|(n, e)| if e.is_empty() { n.to_string() } else { format!("{n}({e})") }).unwrap_or_else(|| "なし".into());
        s += &format!("{}\t{}\t{}\t{}\t{:.2}x{:.2}\t{:.2}s\t{}\t{}\t{}\t{}\t{}\n", d.name, d.model, d.mode, bb, d.size[0], d.size[1], d.life, d.count, col, ap, if d.picture { "はい" } else { "" }, d.texture);
    }
    s
}

/// zip の particles/*.json だけ（packs::read_zip と同じ読み方）
fn read_zip_particles(data: &[u8]) -> Option<Vec<(String, Vec<u8>)>> {
    let le16 = |o: usize| -> Option<usize> { Some(u16::from_le_bytes(data.get(o..o + 2)?.try_into().ok()?) as usize) };
    let le32 = |o: usize| -> Option<usize> { Some(u32::from_le_bytes(data.get(o..o + 4)?.try_into().ok()?) as usize) };
    let eocd = (0..data.len().saturating_sub(21)).rev().take(70000).find(|&i| data[i..i + 4] == [0x50, 0x4b, 0x05, 0x06])?;
    let n = le16(eocd + 10)?;
    let mut o = le32(eocd + 16)?;
    let mut out = vec![];
    for _ in 0..n {
        if le32(o)? != 0x02014b50 {
            return None;
        }
        let method = le16(o + 10)?;
        let csize = le32(o + 20)?;
        let nl = le16(o + 28)?;
        let el = le16(o + 30)?;
        let cl = le16(o + 32)?;
        let lho = le32(o + 42)?;
        let name = String::from_utf8_lossy(data.get(o + 46..o + 46 + nl)?).to_string();
        o += 46 + nl + el + cl;
        if !(name.starts_with("particles/") || name.contains("/particles/")) || !name.ends_with(".json") {
            continue;
        }
        let start = lho + 30 + le16(lho + 26)? + le16(lho + 28)?;
        let raw = data.get(start..start + csize)?;
        let body = match method {
            0 => raw.to_vec(),
            8 => {
                let mut d = flate2::read::DeflateDecoder::new(raw);
                let mut v = vec![];
                if std::io::Read::read_to_end(&mut d, &mut v).is_err() {
                    continue;
                }
                v
            }
            _ => continue,
        };
        out.push((name, body));
    }
    Some(out)
}

/// MoLang の式（数と四則・かっこ・math.random/sin/cos/pow/abs/min/max/clamp/lerp）を、変数を決まった値にして計算する。
/// 分からないものは None
pub(crate) fn molang(s: &str, life: f32) -> Option<f32> {
    molang_v(s, life, &[])
}

/// molang に、届いた変数（"variable.color.r" など）を足して計算する
pub(crate) fn molang_v(s: &str, life: f32, vars: &[(String, f32)]) -> Option<f32> {
    struct P<'a> {
        b: &'a [u8],
        i: usize,
        life: f32,
        vars: &'a [(String, f32)],
    }
    impl P<'_> {
        fn ws(&mut self) {
            while self.i < self.b.len() && self.b[self.i].is_ascii_whitespace() {
                self.i += 1;
            }
        }
        fn eat(&mut self, c: u8) -> bool {
            self.ws();
            if self.b.get(self.i) == Some(&c) {
                self.i += 1;
                true
            } else {
                false
            }
        }
        fn expr(&mut self) -> Option<f32> {
            let mut v = self.term()?;
            loop {
                if self.eat(b'+') {
                    v += self.term()?;
                } else if self.eat(b'-') {
                    v -= self.term()?;
                } else {
                    return Some(v);
                }
            }
        }
        fn term(&mut self) -> Option<f32> {
            let mut v = self.unary()?;
            loop {
                if self.eat(b'*') {
                    v *= self.unary()?;
                } else if self.eat(b'/') {
                    let d = self.unary()?;
                    v = if d == 0.0 { 0.0 } else { v / d };
                } else {
                    return Some(v);
                }
            }
        }
        fn unary(&mut self) -> Option<f32> {
            if self.eat(b'-') {
                return Some(-self.unary()?);
            }
            self.atom()
        }
        fn atom(&mut self) -> Option<f32> {
            self.ws();
            if self.eat(b'(') {
                let v = self.expr()?;
                return if self.eat(b')') { Some(v) } else { None };
            }
            let st = self.i;
            let c = *self.b.get(self.i)?;
            if c.is_ascii_digit() || c == b'.' {
                while self.i < self.b.len() && (self.b[self.i].is_ascii_digit() || self.b[self.i] == b'.') {
                    self.i += 1;
                }
                if self.b.get(self.i) == Some(&b'f') {
                    self.i += 1;
                    return std::str::from_utf8(&self.b[st..self.i - 1]).ok()?.parse().ok();
                }
                return std::str::from_utf8(&self.b[st..self.i]).ok()?.parse().ok();
            }
            while self.i < self.b.len() && (self.b[self.i].is_ascii_alphanumeric() || self.b[self.i] == b'_' || self.b[self.i] == b'.') {
                self.i += 1;
            }
            let id = std::str::from_utf8(&self.b[st..self.i]).ok()?.to_ascii_lowercase();
            if self.eat(b'(') {
                let mut args = vec![];
                if !self.eat(b')') {
                    loop {
                        args.push(self.expr()?);
                        if self.eat(b')') {
                            break;
                        }
                        if !self.eat(b',') {
                            return None;
                        }
                    }
                }
                let a = |i: usize| args.get(i).copied().unwrap_or(0.0);
                return Some(match id.as_str() {
                    "math.random" | "math.random_integer" => (a(0) + a(1)) / 2.0,
                    "math.sin" => a(0).to_radians().sin(),
                    "math.cos" => a(0).to_radians().cos(),
                    "math.pow" => a(0).powf(a(1)),
                    "math.abs" => a(0).abs(),
                    "math.min" => a(0).min(a(1)),
                    "math.max" => a(0).max(a(1)),
                    "math.clamp" => a(0).clamp(a(1).min(a(2)), a(1).max(a(2))),
                    "math.lerp" => a(0) + (a(1) - a(0)) * a(2),
                    "math.sqrt" => a(0).max(0.0).sqrt(),
                    "math.floor" => a(0).floor(),
                    "math.round" => a(0).round(),
                    "math.pi" => std::f32::consts::PI,
                    _ => return None,
                });
            }
            let id = if id.starts_with("v.") { id.replacen("v.", "variable.", 1) } else { id };
            if let Some((_, v)) = self.vars.iter().find(|(k, _)| *k == id) {
                return Some(*v);
            }
            match id.as_str() {
                "math.pi" => Some(std::f32::consts::PI),
                "variable.particle_age" | "variable.emitter_age" => Some(0.0),
                "variable.particle_lifetime" | "variable.emitter_lifetime" => Some(self.life),
                _ if id.starts_with("variable.particle_random_") || id.starts_with("variable.emitter_random_") => Some(0.5),
                _ => None,
            }
        }
    }
    let mut p = P { b: s.as_bytes(), i: 0, life, vars };
    let v = p.expr()?;
    p.ws();
    if p.i == p.b.len() { Some(v) } else { None }
}

fn num(v: &serde_json::Value, life: f32) -> Option<f32> {
    match v {
        serde_json::Value::Number(n) => n.as_f64().map(|f| f as f32),
        serde_json::Value::String(s) => molang(s.trim().trim_end_matches(';'), life),
        _ => None,
    }
}

fn vec3(v: Option<&serde_json::Value>, life: f32) -> Option<[f32; 3]> {
    let a = v?.as_array()?;
    Some([num(a.first()?, life).unwrap_or(0.0), num(a.get(1)?, life).unwrap_or(0.0), num(a.get(2)?, life).unwrap_or(0.0)])
}

/// 1 つの particles/*.json
fn parse(body: &[u8]) -> Option<Def> {
    let text = String::from_utf8_lossy(body);
    let clean: String = text.lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
    let j: serde_json::Value = serde_json::from_str(&clean).ok()?;
    let pe = j.get("particle_effect")?;
    let desc = pe.get("description")?;
    let name = desc.get("identifier")?.as_str()?.to_string();
    let texture = desc.pointer("/basic_render_parameters/texture").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let c = pe.get("components").cloned().unwrap_or_default();
    let g = |k: &str| c.get(format!("minecraft:{k}").as_str());
    let life = g("particle_lifetime_expression").and_then(|v| v.get("max_lifetime")).and_then(|v| num(v, 1.0)).unwrap_or(1.0).clamp(0.05, 60.0);
    // 数
    let active = g("emitter_lifetime_once").or(g("emitter_lifetime_looping")).and_then(|v| v.get("active_time")).and_then(|v| num(v, life)).unwrap_or(1.0);
    let count = if let Some(v) = g("emitter_rate_instant") {
        v.get("num_particles").and_then(|v| num(v, life)).unwrap_or(1.0)
    } else if let Some(v) = g("emitter_rate_steady") {
        let rate = v.get("spawn_rate").and_then(|v| num(v, life)).unwrap_or(1.0);
        let max = v.get("max_particles").and_then(|v| num(v, life)).unwrap_or(f32::MAX);
        (rate * active).min(max)
    } else {
        1.0
    };
    let count = count.round().clamp(1.0, 2000.0) as u32;
    // 形
    let mut radius = 0.0;
    let mut offset = [0.0; 3];
    let mut dir: Option<[f32; 3]> = None;
    for k in ["emitter_shape_point", "emitter_shape_sphere", "emitter_shape_disc", "emitter_shape_box", "emitter_shape_custom", "emitter_shape_entity_aabb"] {
        if let Some(v) = g(k) {
            offset = vec3(v.get("offset"), life).unwrap_or([0.0; 3]);
            radius = v.get("radius").and_then(|r| num(r, life)).unwrap_or(0.0);
            if let Some(h) = vec3(v.get("half_dimensions"), life) {
                radius = h[0].abs().max(h[2].abs());
            }
            dir = match v.get("direction") {
                Some(serde_json::Value::String(s)) if s == "outwards" || s == "inwards" => None,
                Some(d) => vec3(Some(d), life),
                None => {
                    if k == "emitter_shape_point" {
                        Some([0.0, 0.0, 0.0])
                    } else {
                        None
                    }
                }
            };
        }
    }
    let speed = match g("particle_initial_speed") {
        Some(serde_json::Value::Array(_)) => {
            let v = vec3(g("particle_initial_speed"), life).unwrap_or([0.0; 3]);
            let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            if l > 0.0 {
                dir = Some([v[0] / l, v[1] / l, v[2] / l]);
            }
            l
        }
        Some(v) => num(v, life).unwrap_or(0.0),
        None => 0.0,
    };
    let md = g("particle_motion_dynamic");
    let accel = md.and_then(|m| vec3(m.get("linear_acceleration"), life)).unwrap_or([0.0; 3]);
    let drag = md.and_then(|m| m.get("linear_drag_coefficient")).and_then(|v| num(v, life)).unwrap_or(0.0);
    // 見た目
    let bb = g("particle_appearance_billboard");
    let size = bb.and_then(|b| b.get("size")).and_then(|s| s.as_array()).map(|a| [a.first().and_then(|v| num(v, life)).unwrap_or(0.1), a.get(1).and_then(|v| num(v, life)).unwrap_or(0.1)]).unwrap_or([0.1, 0.1]);
    let mode = bb.and_then(|b| b.get("facing_camera_mode")).and_then(|v| v.as_str()).unwrap_or("rotate_xyz").to_string();
    let cdir = bb.and_then(|b| b.pointer("/direction/custom_direction")).and_then(|v| vec3(Some(v), life));
    let by_velocity = bb.and_then(|b| b.pointer("/direction/mode")).and_then(|v| v.as_str()).is_none_or(|m| m == "derive_from_velocity") && cdir.is_none();
    let facing = facing_of(&mode, cdir.unwrap_or([0.0, 0.0, 1.0]), by_velocity);
    // 色
    let tint_v = g("particle_appearance_tinting").and_then(|t| t.get("color"));
    let mut tint_expr = None;
    let (tint, color_var, fade) = match tint_v {
        Some(serde_json::Value::Array(a)) => {
            let txt = serde_json::to_string(a).unwrap_or_default();
            let var = txt.contains("variable.color") || txt.contains("v.color");
            let comps: Vec<Option<f32>> = a.iter().map(|v| num(v, life)).collect();
            let fade = a.get(3).is_some_and(|v| v.as_str().is_some_and(|s| s.contains("particle_age")));
            if txt.contains("variable.") || txt.contains("v.") {
                let e = |i: usize| a.get(i).map(|v| match v {
                    serde_json::Value::String(s) => s.trim().trim_end_matches(';').to_string(),
                    o => o.to_string(),
                });
                if let (Some(r), Some(g), Some(b)) = (e(0), e(1), e(2)) {
                    tint_expr = Some([r, g, b]);
                }
            }
            let tint = if !var && comps.len() >= 3 && comps[..3].iter().all(|c| c.is_some()) {
                let b = |f: f32| (f.clamp(0.0, 1.0) * 255.0).round() as u32;
                Some(b(comps[0].unwrap()) << 16 | b(comps[1].unwrap()) << 8 | b(comps[2].unwrap()))
            } else {
                None
            };
            (tint, var, fade)
        }
        Some(serde_json::Value::String(s)) => {
            let h = s.trim_start_matches('#');
            let v = u32::from_str_radix(&h[h.len().saturating_sub(6)..], 16).ok();
            (v, false, false)
        }
        Some(serde_json::Value::Object(o)) => {
            // gradient: 最初の色
            let first = o.get("gradient").and_then(|g| match g {
                serde_json::Value::Object(m) => m.values().next().cloned(),
                serde_json::Value::Array(a) => a.first().cloned(),
                _ => None,
            });
            let v = first.and_then(|f| f.as_str().map(|s| s.to_string())).and_then(|s| {
                let h = s.trim_start_matches('#').to_string();
                u32::from_str_radix(&h[h.len().saturating_sub(6)..], 16).ok()
            });
            (v, false, false)
        }
        _ => (None, false, false),
    };
    let (ns, path) = name.split_once(':').unwrap_or(("minecraft", &name));
    let model = format!("karo:particle/{}/{}", ns.to_ascii_lowercase(), path.to_ascii_lowercase());
    let picture = is_picture(&name, &texture);
    let approx = if picture { None } else { Some(approx_of(&name, &texture, tint, color_var, size)) };
    Some(Def { name, model, facing, mode, size: [size[0] * 2.0, size[1] * 2.0], life, count, speed, dir, accel, drag, radius, offset, tint, color_var, tint_expr, fade, picture, texture, approx })
}

/// 絵が要るもの（文字・QR・看板・掲示板・ガチャの絵）
fn is_picture(name: &str, tex: &str) -> bool {
    let n = format!("{name} {tex}").to_ascii_lowercase();
    ["tutorial1", "tutorial2", "tutorial3", "tutorial4", "tutorial5", "_qr_", "bulletin", "sign", "gatya", "mgmg"].iter().any(|k| n.contains(k))
}

/// facing_camera_mode → Java の billboard と固定の回転
fn facing_of(mode: &str, d: [f32; 3], by_velocity: bool) -> Facing {
    let ident = [0.0, 0.0, 0.0, 1.0];
    match mode {
        "rotate_xyz" | "lookat_xyz" | "lookat_direction" => Facing { billboard: 3, rot: ident, by_velocity: false, axis: 2 },
        "rotate_y" | "lookat_y" => Facing { billboard: 1, rot: ident, by_velocity: false, axis: 2 },
        "emitter_transform_xy" => Facing { billboard: 0, rot: ident, by_velocity: false, axis: 2 },
        // 板を寝かせる（表を上へ）: x 軸まわりに -90°
        "emitter_transform_xz" => Facing { billboard: 0, rot: [-std::f32::consts::FRAC_1_SQRT_2, 0.0, 0.0, std::f32::consts::FRAC_1_SQRT_2], by_velocity: false, axis: 2 },
        // 表を +X へ: y 軸まわりに 90°
        "emitter_transform_yz" => Facing { billboard: 0, rot: [0.0, std::f32::consts::FRAC_1_SQRT_2, 0.0, std::f32::consts::FRAC_1_SQRT_2], by_velocity: false, axis: 2 },
        m if m.starts_with("direction_") => {
            let axis = match m { "direction_x" => 0, "direction_y" => 1, _ => 2 };
            Facing { billboard: 0, rot: align(axis, d), by_velocity, axis }
        }
        _ => Facing { billboard: 3, rot: ident, by_velocity: false, axis: 2 },
    }
}

/// モデルの軸（0 x・1 y・2 z）を向き d に合わせる回転（もう 1 つの軸はなるべく上へ）
pub(crate) fn align(axis: u8, d: [f32; 3]) -> [f32; 4] {
    let n = |v: [f32; 3]| {
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        if l < 1e-6 { None } else { Some([v[0] / l, v[1] / l, v[2] / l]) }
    };
    let cross = |a: [f32; 3], b: [f32; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let Some(a) = n(d) else { return [0.0, 0.0, 0.0, 1.0] };
    // 基底（列 x, y, z）
    let (x, y, z);
    match axis {
        0 => {
            x = a;
            let up = if a[1].abs() > 0.99 { [0.0, 0.0, 1.0] } else { [0.0, 1.0, 0.0] };
            z = n(cross(x, up)).unwrap_or([0.0, 0.0, 1.0]);
            y = cross(z, x);
        }
        1 => {
            y = a;
            let fwd = if a[2].abs() > 0.99 { [1.0, 0.0, 0.0] } else { [0.0, 0.0, 1.0] };
            x = n(cross(y, fwd)).unwrap_or([1.0, 0.0, 0.0]);
            z = cross(x, y);
        }
        _ => {
            z = a;
            let up = if a[1].abs() > 0.99 { [0.0, 0.0, -1.0] } else { [0.0, 1.0, 0.0] };
            x = n(cross(up, z)).unwrap_or([1.0, 0.0, 0.0]);
            y = cross(z, x);
        }
    }
    // 回転行列 → 四元数
    let (m00, m11, m22) = (x[0], y[1], z[2]);
    let (m01, m02, m10, m12, m20, m21) = (y[0], z[0], x[1], z[1], x[2], y[2]);
    let tr = m00 + m11 + m22;
    let q = if tr > 0.0 {
        let s = (tr + 1.0).sqrt() * 2.0;
        [(m21 - m12) / s, (m02 - m20) / s, (m10 - m01) / s, 0.25 * s]
    } else if m00 > m11 && m00 > m22 {
        let s = (1.0 + m00 - m11 - m22).sqrt() * 2.0;
        [0.25 * s, (m01 + m10) / s, (m02 + m20) / s, (m21 - m12) / s]
    } else if m11 > m22 {
        let s = (1.0 + m11 - m00 - m22).sqrt() * 2.0;
        [(m01 + m10) / s, 0.25 * s, (m12 + m21) / s, (m02 - m20) / s]
    } else {
        let s = (1.0 + m22 - m00 - m11).sqrt() * 2.0;
        [(m02 + m20) / s, (m12 + m21) / s, 0.25 * s, (m10 - m01) / s]
    };
    q
}

/// いちばん近いバニラの粒（名前の言葉・絵の名前・色から）
fn approx_of(name: &str, tex: &str, tint: Option<u32>, var: bool, size: [f32; 2]) -> (&'static str, String) {
    let n = format!("{} {}", name.to_ascii_lowercase(), tex.to_ascii_lowercase());
    let has = |ks: &[&str]| ks.iter().any(|k| n.contains(k));
    let scale = (size[0].max(size[1]) * 10.0).clamp(0.5, 4.0);
    let dust = |c: u32| ("dust", format!("color={c:06x},scale={scale:.1}"));
    // 色が variable.color のものは、色が届いたときだけ dust に色を付ける（spawn）。届かなければ名前で選んだ粒
    if has(&["sparkle", "stardust", "star"]) {
        return ("end_rod", String::new());
    }
    if has(&["bom", "blast", "explo"]) {
        return ("explosion", String::new());
    }
    if has(&["fire", "flame", "ember"]) {
        return ("flame", String::new());
    }
    if has(&["magma", "lava"]) {
        return ("lava", String::new());
    }
    if has(&["frost", "icicle", "cold", "snow", "ice"]) {
        return ("snowflake", String::new());
    }
    if has(&["thunder", "bolt", "electr", "spark", "railgun", "meltdowner"]) {
        return ("electric_spark", String::new());
    }
    if has(&["bubble", "water"]) {
        return ("splash", String::new());
    }
    if has(&["teleport", "warp"]) {
        return ("portal", String::new());
    }
    if has(&["void", "gravity"]) {
        return ("reverse_portal", String::new());
    }
    if has(&["soul", "shade"]) {
        return ("soul", String::new());
    }
    if has(&["heart"]) {
        return ("heart", String::new());
    }
    if has(&["note"]) {
        return ("note", String::new());
    }
    if has(&["petal", "blossom", "sakura", "clover"]) {
        return ("cherry_leaves", String::new());
    }
    if has(&["slash", "claw", "fang", "katana", "melee"]) {
        return ("sweep_attack", String::new());
    }
    if has(&["sonic"]) {
        return ("sonic_boom", String::new());
    }
    if has(&["roar", "wind", "storm"]) {
        return ("small_gust", String::new());
    }
    if has(&["blood"]) {
        return dust(tint.unwrap_or(0xb00000));
    }
    if has(&["venom"]) {
        return dust(tint.unwrap_or(0x3cb030));
    }
    if has(&["web"]) {
        return ("item_cobweb", String::new());
    }
    if has(&["gas", "smoke", "cloud"]) {
        return ("cloud", String::new());
    }
    if has(&["dust", "stone"]) {
        return ("block", "block=minecraft:stone".into());
    }
    if has(&["chrono", "sigil", "rune"]) {
        return ("enchant", String::new());
    }
    if has(&["life", "heal", "paw"]) {
        return ("happy_villager", String::new());
    }
    if has(&["warn", "alert"]) {
        return ("angry_villager", String::new());
    }
    if has(&["steel", "bastion", "rope", "anchor"]) {
        return ("crit", String::new());
    }
    if let Some(c) = tint {
        return dust(c);
    }
    if var {
        return dust(0xffffff);
    }
    if has(&["star", "sparkle", "glitter", "gold", "neon", "prism", "light", "crystal", "guide", "aurora", "orbit", "charge", "mote", "casino"]) {
        return ("end_rod", String::new());
    }
    ("end_rod", String::new())
}

// ---- 出す ----

struct Disp {
    id: i32,
    /// 消す tick
    until: u64,
    /// 次の tick に送る補間の始まり（tick・パケット）
    later: Option<(u64, Vec<u8>)>,
}

/// 1 人が見ている display
#[derive(Default)]
pub(crate) struct Shown {
    list: VecDeque<Disp>,
    next: i32,
}

impl Shown {
    pub(crate) fn new_id(&mut self) -> i32 {
        // エンティティの番号（見た目だけの物は負の側。分け方は ents.rs の label_id の上）
        self.next = self.next.wrapping_add(1) & 0x00ff_ffff;
        0xF000_0000u32 as i32 | self.next
    }
}

/// 出す（fx.rs の SpawnParticleEffect から）。color は variable.color、vars は届いた MoLang の変数（"variable.x.r" の形）
pub(crate) fn spawn(fx: &mut Fx, jp: &JP, data: &JavaData, name: &str, pos: [f32; 3], color: Option<u32>, vars: &[(String, f32)]) {
    if let Some(text) = text_of(name) {
        let life = defs().get(name).map(|d| d.life).unwrap_or(1.5);
        text_display(fx, jp, data, pos, text, life);
        return;
    }
    let Some(d) = defs().get(name) else { return };
    // 色の式が変数を使うもの（slash_r など）は、届いた変数で計算する
    let expr_color = d.tint_expr.as_ref().filter(|_| !vars.is_empty()).and_then(|e| {
        let c: Vec<f32> = e.iter().filter_map(|x| molang_v(x, d.life, vars)).collect();
        let b = |f: f32| (f.clamp(0.0, 1.0) * 255.0).round() as u32;
        (c.len() == 3).then(|| b(c[0]) << 16 | b(c[1]) << 8 | b(c[2]))
    });
    let var_colored = expr_color.is_some() || (color.is_some() && d.color_var);
    let color = expr_color.or(color).or(d.tint);
    let mut rest = d.count as usize;
    if models_on() {
        let room = CAP.saturating_sub(fx.disp.list.len());
        let n = rest.min(PER_SPAWN).min(room);
        for _ in 0..n {
            item_display(fx, jp, data, d, pos, color);
        }
        rest -= n;
        // 少ないもの（数 8 以下）は display だけ
        if d.count <= 8 && n > 0 {
            return;
        }
    }
    if rest == 0 {
        return;
    }
    let Some((pn, extra)) = &d.approx else { return };
    // 変数の色（variable.color）が届いたら、その色の dust にする
    let (pn, extra): (&str, String) = match color {
        Some(c) if *pn == "dust" || d.color_var || var_colored => {
            let scale = (d.size[0].max(d.size[1]) * 5.0).clamp(0.5, 4.0);
            ("dust", format!("color={c:06x},scale={scale:.1}"))
        }
        _ => (pn, extra.clone()),
    };
    let Some(ty) = particle_id(pn) else { return };
    let spread = d.radius.max(0.05);
    let at = [(pos[0] + d.offset[0]) as f64, (pos[1] + d.offset[1]) as f64, (pos[2] + d.offset[2]) as f64];
    particles_raw(jp, data, ty, &extra, at, [spread; 3], (d.speed / 20.0).clamp(0.0, 1.0), rest.min(64) as i32);
}

/// 寿命ぶんの移動（初速 v・加速 a・抵抗 k、1/20 秒ずつ）
fn travel(v0: [f32; 3], a: [f32; 3], k: f32, life: f32) -> [f32; 3] {
    let (mut p, mut v) = ([0.0f32; 3], v0);
    let dt = 0.05;
    let steps = (life / dt).ceil() as i32;
    for _ in 0..steps.min(1200) {
        for i in 0..3 {
            v[i] += (a[i] - k * v[i]) * dt;
            p[i] += v[i] * dt;
        }
    }
    p
}

fn rand_unit(fx: &mut Fx) -> [f32; 3] {
    loop {
        let v = [fx.f() * 2.0 - 1.0, fx.f() * 2.0 - 1.0, fx.f() * 2.0 - 1.0];
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        if l > 0.05 && l <= 1.0 {
            return [v[0] / l, v[1] / l, v[2] / l];
        }
    }
}

fn add_entity(fx: &mut Fx, jp: &JP, data: &JavaData, ty: i32, pos: [f32; 3]) -> i32 {
    let id = fx.disp.new_id();
    let mut uuid = [0u8; 16];
    uuid[..8].copy_from_slice(&fx.rand().to_be_bytes());
    uuid[8..].copy_from_slice(&fx.rand().to_be_bytes());
    let mut w = pk!(data, "CLIENTBOUND_ADD_ENTITY");
    w.varint(id).uuid(&uuid).varint(ty).f64(pos[0] as f64).f64(pos[1] as f64).f64(pos[2] as f64).u8(0).u8(0).u8(0).u8(0).varint(0);
    send(jp, w);
    id
}

/// 見た目の共通の値（billboard・明るさ・見える距離・回転・大きさ）
///
/// 型 1（INT）の値は varint（26.3 の EntityDataSerializers.INT = ByteBufCodecs.VAR_INT）。明るさを 4 バイトの整数で書いていた間は、
/// 00 F0 00 F0 の F0 が次の番号と読まれ、粒が見えた Java の人が「Index 240 out of bounds for length 25」で切れていた（12/24）
fn display_common(w: &mut W, billboard: u8, rot: [f32; 4], scale: [f32; 3]) {
    w.u8(15).varint(0).u8(billboard);
    w.u8(16).varint(1).varint((15 << 4) | (15 << 20));
    w.u8(17).varint(3).f32(0.5);
    w.u8(13).varint(40).f32(rot[0]).f32(rot[1]).f32(rot[2]).f32(rot[3]);
    w.u8(12).varint(39).f32(scale[0]).f32(scale[1]).f32(scale[2]);
}

fn item_display(fx: &mut Fx, jp: &JP, data: &JavaData, d: &Def, pos: [f32; 3], color: Option<u32>) {
    // 出る所と向き
    let r = if d.radius > 0.0 { d.radius * fx.f().cbrt() } else { 0.0 };
    let u = rand_unit(fx);
    let at = [pos[0] + d.offset[0] + u[0] * r, pos[1] + d.offset[1] + u[1] * r, pos[2] + d.offset[2] + u[2] * r];
    let dir = match d.dir {
        Some(v) if v != [0.0; 3] => v,
        Some(_) => [0.0; 3],
        None => u,
    };
    let v0 = [dir[0] * d.speed, dir[1] * d.speed, dir[2] * d.speed];
    let mv = travel(v0, d.accel, d.drag, d.life);
    let rot = if d.facing.billboard == 0 && d.facing.by_velocity && (v0 != [0.0; 3] || mv != [0.0; 3]) {
        align(d.facing.axis, if v0 != [0.0; 3] { v0 } else { mv })
    } else {
        d.facing.rot
    };
    let scale = [d.size[0], d.size[1], d.size[0].min(d.size[1])];
    let id = add_entity(fx, jp, data, ITEM_DISPLAY, at);
    let mut w = pk!(data, "CLIENTBOUND_SET_ENTITY_DATA");
    w.varint(id);
    display_common(&mut w, d.facing.billboard, rot, scale);
    // 物（minecraft:paper に item_model と custom_model_data）
    let paper = data.items.iter().position(|i| i.name == "minecraft:paper").unwrap_or(1) as i32;
    w.u8(23).varint(7).varint(1).varint(paper).varint(2).varint(0);
    w.varint(COMP_ITEM_MODEL).string(&d.model);
    w.varint(COMP_CUSTOM_MODEL_DATA).varint(0).varint(0).varint(1).string(&d.name);
    match color {
        Some(c) => {
            w.varint(1).i32((0xff00_0000 | c) as i32);
        }
        None => {
            w.varint(0);
        }
    }
    w.u8(24).varint(0).u8(0);
    w.u8(0xff);
    send(jp, w);
    // 次の tick: 寿命ぶんの補間で動かす（消えていくものは小さく）
    let ticks = (d.life * 20.0).round().max(1.0) as i32;
    let mut w2 = pk!(data, "CLIENTBOUND_SET_ENTITY_DATA");
    w2.varint(id);
    w2.u8(8).varint(1).varint(0);
    w2.u8(9).varint(1).varint(ticks);
    w2.u8(11).varint(39).f32(mv[0]).f32(mv[1]).f32(mv[2]);
    let s2 = if d.fade { 0.3 } else { 1.0 };
    w2.u8(12).varint(39).f32(scale[0] * s2).f32(scale[1] * s2).f32(scale[2] * s2);
    w2.u8(0xff);
    let t = fx.tick_now();
    fx.disp.list.push_back(Disp { id, until: t + 1 + ticks as u64, later: Some((t + 1, w2.finish())) });
}

/// text_display の値（23 文字・25 背景の色・27 印。終わりの 0xff まで）
fn text_meta(w: &mut W, text: &str) {
    display_common(w, 3, [0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0]);
    w.u8(23).varint(5).text(text);
    w.u8(25).varint(1).varint(0);
    w.u8(27).varint(0).u8(1);
    w.u8(0xff);
}

/// 文字の粒（text_display・billboard center）
pub(crate) fn text_display(fx: &mut Fx, jp: &JP, data: &JavaData, pos: [f32; 3], text: &str, life: f32) {
    if fx.disp.list.len() >= CAP {
        return;
    }
    let id = add_entity(fx, jp, data, TEXT_DISPLAY, pos);
    let mut w = pk!(data, "CLIENTBOUND_SET_ENTITY_DATA");
    w.varint(id);
    text_meta(&mut w, text);
    send(jp, w);
    // 少し上へ浮かせる
    let ticks = (life * 20.0).round().max(1.0) as i32;
    let mut w2 = pk!(data, "CLIENTBOUND_SET_ENTITY_DATA");
    w2.varint(id);
    w2.u8(8).varint(1).varint(0);
    w2.u8(9).varint(1).varint(ticks);
    w2.u8(11).varint(39).f32(0.0).f32(0.5).f32(0.0);
    w2.u8(0xff);
    let t = fx.tick_now();
    fx.disp.list.push_back(Disp { id, until: t + 1 + ticks as u64, later: Some((t + 1, w2.finish())) });
}

/// 毎 tick: 補間の始まりを送る・寿命が来たものを消す
pub(crate) fn tick(fx: &mut Fx, jp: &JP, data: &JavaData) {
    let t = fx.tick_now();
    let mut gone = vec![];
    for d in fx.disp.list.iter_mut() {
        if let Some((at, _)) = &d.later {
            if *at <= t {
                let (_, b) = d.later.take().unwrap();
                let _ = jp.tx.send(super::net::WCmd::Pkt(b));
            }
        }
        if d.until <= t {
            gone.push(d.id);
        }
    }
    if !gone.is_empty() {
        fx.disp.list.retain(|d| d.until > t);
        remove_entities(jp, data, &gone);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn molang_consts() {
        assert_eq!(molang("12.74 * 0.1", 1.0).map(|v| (v * 1000.0).round()), Some(1274.0));
        assert_eq!(molang("1 - variable.particle_age / variable.particle_lifetime", 2.0), Some(1.0));
        assert_eq!(molang("math.random(0.2, 0.4)", 1.0).map(|v| (v * 10.0).round()), Some(3.0));
        assert_eq!(molang("variable.color.r", 1.0), None);
    }

    /// SET_ENTITY_DATA の中身を Java と同じ順に読む: (番号, 型, 値の長さ)。番号が n 以上なら落とす（Java の SynchedEntityData.assignValues と同じ）
    fn walk(b: &[u8], n: u8) -> Vec<(u8, i32, i64)> {
        let mut r = crate::java::codec::R::new(b);
        let mut out = vec![];
        loop {
            let i = r.u8().unwrap();
            if i == 0xff {
                break;
            }
            assert!(i < n, "番号 {i} は {n} 個の外");
            let ty = r.varint().unwrap();
            let v = match ty {
                0 => r.u8().unwrap() as i64,
                1 => r.varint().unwrap() as i64,
                3 => {
                    r.off += 4;
                    0
                }
                // 文字（NBT の文字列タグ 8）
                5 => {
                    assert_eq!(r.u8().unwrap(), 8);
                    let l = u16::from_be_bytes([r.u8().unwrap(), r.u8().unwrap()]) as usize;
                    r.off += l;
                    l as i64
                }
                39 => {
                    r.off += 12;
                    0
                }
                40 => {
                    r.off += 16;
                    0
                }
                t => panic!("知らない型 {t}"),
            };
            out.push((i, ty, v));
        }
        assert_eq!(r.off, b.len(), "読み残し");
        out
    }

    #[test]
    fn display_values_read_back() {
        let bright = (15 << 4) | (15 << 20);
        // item_display は 25 個（0〜24）
        let mut w = W::new();
        display_common(&mut w, 3, [0.0, 0.0, 0.0, 1.0], [1.0; 3]);
        w.u8(0xff);
        let v = walk(&w.0, 25);
        assert_eq!(v.iter().map(|x| (x.0, x.1)).collect::<Vec<_>>(), [(15, 0), (16, 1), (17, 3), (13, 40), (12, 39)]);
        assert_eq!(v[1].2, bright);
        // text_display は 28 個（0〜27）
        let mut w = W::new();
        text_meta(&mut w, "abc");
        let v = walk(&w.0, 28);
        assert_eq!(v[1].2, bright);
        assert_eq!(v[5..], [(23, 5, 3), (25, 1, 0), (27, 0, 1)]);
    }

    #[test]
    fn align_z_is_identity() {
        let q = align(2, [0.0, 0.0, 1.0]);
        assert!((q[3] - 1.0).abs() < 1e-5, "{q:?}");
    }

    #[test]
    fn parse_def() {
        let j = br#"{"format_version":"1.10.0","particle_effect":{"description":{"identifier":"karo:tutorial1_en","basic_render_parameters":{"material":"particles_alpha","texture":"textures/particle/tutorial1_en"}},"components":{"minecraft:emitter_rate_instant":{"num_particles":1},"minecraft:emitter_lifetime_once":{"active_time":1},"minecraft:emitter_shape_point":{},"minecraft:particle_lifetime_expression":{"max_lifetime":10},"minecraft:particle_appearance_billboard":{"size":["12.74 * 0.1","6.76 * 0.1"],"facing_camera_mode":"direction_x","direction":{"mode":"custom","custom_direction":[0,0,1]},"uv":{"texture_width":1274,"texture_height":676,"uv":[0,0],"uv_size":[1274,676]}}}}}"#;
        let d = parse(j).unwrap();
        assert_eq!(d.model, "karo:particle/karo/tutorial1_en");
        assert_eq!(d.facing.billboard, 0);
        assert!(d.picture);
        assert!((d.size[0] - 2.548).abs() < 1e-3);
        assert!((d.life - 10.0).abs() < 1e-3);
    }
}
