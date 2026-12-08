//! 統合版のフォーム（ModalFormRequest 100・CloseForm 310）→ Java のダイアログ（26.x の show_dialog）。
//! 返事は custom_click_action（id karo:form・中身は NBT の compound）で来るので、統合版の返事の JSON に戻して
//! script::on_form_response へ渡す。形は 26.3 の jar（net/minecraft/server/dialog）で確かめた:
//! - ボタンの一覧（form）→ multi_action（actions・exit_action・columns）
//! - はい/いいえ（modal）→ confirmation（yes・no）
//! - 入力（custom_form）→ confirmation（inputs: text・boolean・number_range・single_option、yes は dynamic/custom で入力をまとめて返す）
//! Esc で閉じたとき: multi_action は exit_action、confirmation は no が動く（どちらも「閉じた」を返す。modal は「いいえ」）。
use super::codec::{Nbt, R, W};
use super::data::JavaData;
use super::fast::FastMap;
use serde_json::Value;
use std::io;

const CLICK_ID: &str = "karo:form";

/// 入力の種類（返事を統合版の形に戻すため）
#[derive(Clone, Copy, PartialEq, Debug)]
enum K {
    Label,
    Text,
    Toggle,
    Slider,
    Choice,
}

#[derive(Default)]
pub struct Forms {
    /// 出しているフォームの番号 → 種類（0 ボタン・1 はい/いいえ・2 入力）と入力の並び
    pend: FastMap<u32, (u8, Vec<K>)>,
}

fn s(v: &str) -> Nbt {
    Nbt::Str(v.to_string())
}

fn c(v: Vec<(&str, Nbt)>) -> Nbt {
    Nbt::Compound(v.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

/// フォームの文（文字か {"rawtext":[..]}・キーだけの文字も）→ 文字（textc.rs）
fn text(v: Option<&Value>) -> String {
    v.map(super::textc::form_text).unwrap_or_default()
}

/// 押したら custom_click_action（karo:form）で返るボタン
fn button(label: &str, form: u32, extra: Vec<(&str, Nbt)>, width: i32, all: bool) -> Nbt {
    let mut add = vec![("f", Nbt::Int(form as i32))];
    add.extend(extra);
    let _ = all; // dynamic/custom は入力をすべて足して返す（CustomAll）。入力の無いダイアログでも同じ形でよい
    c(vec![
        ("label", super::codec::legacy(if label.is_empty() { " " } else { label })),
        ("width", Nbt::Int(width)),
        ("action", c(vec![("type", s("minecraft:dynamic/custom")), ("id", s(CLICK_ID)), ("additions", c(add))])),
    ])
}

fn message(t: &str) -> Nbt {
    c(vec![("type", s("minecraft:plain_message")), ("contents", super::codec::legacy(t)), ("width", Nbt::Int(300))])
}

fn common(title: &str, body: Vec<Nbt>, inputs: Vec<Nbt>) -> Vec<(&'static str, Nbt)> {
    let mut v = vec![
        ("title", super::codec::legacy(if title.is_empty() { " " } else { title })),
        ("can_close_with_escape", Nbt::Byte(1)),
        ("pause", Nbt::Byte(0)),
        ("after_action", s("close")),
    ];
    if !body.is_empty() {
        v.push(("body", Nbt::List(body)));
    }
    if !inputs.is_empty() {
        v.push(("inputs", Nbt::List(inputs)));
    }
    v
}

/// 統合版のフォームの JSON → Java のダイアログ（NBT）と、返事を戻すための種類
fn dialog(form: u32, json: &str) -> Option<(Nbt, u8, Vec<K>)> {
    let v: Value = serde_json::from_str(json).ok()?;
    let title = text(v.get("title"));
    match v.get("type")?.as_str()? {
        "form" => {
            let content = text(v.get("content"));
            let mut body = if content.is_empty() { vec![] } else { vec![message(&content)] };
            let mut btns: Vec<Nbt> = v.get("buttons").and_then(|b| b.as_array()).map(|a| a.iter().enumerate().map(|(i, b)| button(&text(b.get("text")), form, vec![("b", Nbt::Int(i as i32))], 300, false)).collect()).unwrap_or_default();
            // 新しい形（1.21.70〜の ActionFormData の elements: button・label・header・divider が並ぶ）。
            // ボタンの番号はボタンだけを数える（統合版の返事と同じ）。読まずにボタンが出ていなかった（12/7 実機 /menu・/jobs）
            if let Some(els) = v.get("elements").and_then(|e| e.as_array()) {
                let mut n = btns.len() as i32;
                for e in els {
                    match e.get("type").and_then(|x| x.as_str()).unwrap_or("button") {
                        "button" => {
                            btns.push(button(&text(e.get("text")), form, vec![("b", Nbt::Int(n))], 300, false));
                            n += 1;
                        }
                        "header" => {
                            let t = text(e.get("text"));
                            if !t.is_empty() {
                                body.push(message(&format!("§l{t}§r")));
                            }
                        }
                        "label" => {
                            let t = text(e.get("text"));
                            if !t.is_empty() {
                                body.push(message(&t));
                            }
                        }
                        "divider" => body.push(message("§8────────────────§r")),
                        _ => {}
                    }
                }
            }
            let close = button("閉じる", form, vec![("c", Nbt::Int(0))], 200, false);
            let mut d = common(&title, body, vec![]);
            if btns.is_empty() {
                // ボタンが無い: 知らせだけ（Esc も OK も「閉じた」）
                d.insert(0, ("type", s("minecraft:notice")));
                d.push(("action", close));
            } else {
                d.insert(0, ("type", s("minecraft:multi_action")));
                d.push(("actions", Nbt::List(btns)));
                d.push(("columns", Nbt::Int(1)));
                d.push(("exit_action", close));
            }
            Some((c(d), 0, vec![]))
        }
        "modal" => {
            let content = text(v.get("content"));
            let body = if content.is_empty() { vec![] } else { vec![message(&content)] };
            let mut d = common(&title, body, vec![]);
            d.insert(0, ("type", s("minecraft:confirmation")));
            d.push(("yes", button(&text(v.get("button1")), form, vec![("b", Nbt::Int(1))], 150, false)));
            d.push(("no", button(&text(v.get("button2")), form, vec![("b", Nbt::Int(0))], 150, false)));
            Some((c(d), 1, vec![]))
        }
        "custom_form" => {
            let mut body = vec![];
            let mut inputs = vec![];
            let mut kinds = vec![];
            for (i, e) in v.get("content").and_then(|x| x.as_array()).map(|a| a.as_slice()).unwrap_or(&[]).iter().enumerate() {
                let key = format!("i{i}");
                let label = text(e.get("text"));
                let lab = if label.is_empty() { " ".to_string() } else { label.clone() };
                let num = |k: &str, d: f64| e.get(k).and_then(|x| x.as_f64()).unwrap_or(d);
                match e.get("type").and_then(|x| x.as_str()).unwrap_or("") {
                    "input" => {
                        let init: String = text(e.get("default")).chars().take(256).collect();
                        inputs.push(c(vec![("type", s("minecraft:text")), ("key", s(&key)), ("label", s(&lab)), ("width", Nbt::Int(300)), ("initial", s(&init)), ("max_length", Nbt::Int(256))]));
                        kinds.push(K::Text);
                    }
                    "toggle" => {
                        let init = e.get("default").and_then(|x| x.as_bool()).unwrap_or(false);
                        inputs.push(c(vec![("type", s("minecraft:boolean")), ("key", s(&key)), ("label", s(&lab)), ("initial", Nbt::Byte(init as i8))]));
                        kinds.push(K::Toggle);
                    }
                    "slider" => {
                        let min = num("min", 0.0) as f32;
                        let mut max = num("max", 1.0) as f32;
                        if max <= min {
                            max = min + 1.0;
                        }
                        let step = (num("step", 1.0) as f32).max(f32::MIN_POSITIVE);
                        let init = (num("default", min as f64) as f32).clamp(min, max);
                        inputs.push(c(vec![
                            ("type", s("minecraft:number_range")),
                            ("key", s(&key)),
                            ("label", s(&lab)),
                            ("width", Nbt::Int(300)),
                            ("start", Nbt::Float(min)),
                            ("end", Nbt::Float(max)),
                            ("step", Nbt::Float(step)),
                            ("initial", Nbt::Float(init)),
                        ]));
                        kinds.push(K::Slider);
                    }
                    t @ ("dropdown" | "step_slider") => {
                        let list = e.get(if t == "dropdown" { "options" } else { "steps" }).and_then(|x| x.as_array()).cloned().unwrap_or_default();
                        let def = e.get("default").and_then(|x| x.as_u64()).unwrap_or(0) as usize;
                        if list.is_empty() {
                            kinds.push(K::Label);
                            continue;
                        }
                        let opts = list
                            .iter()
                            .enumerate()
                            .map(|(j, o)| {
                                let d = text(Some(o));
                                c(vec![("id", s(&j.to_string())), ("display", s(if d.is_empty() { " " } else { &d })), ("initial", Nbt::Byte((j == def.min(list.len() - 1)) as i8))])
                            })
                            .collect();
                        inputs.push(c(vec![("type", s("minecraft:single_option")), ("key", s(&key)), ("label", s(&lab)), ("width", Nbt::Int(300)), ("options", Nbt::List(opts))]));
                        kinds.push(K::Choice);
                    }
                    _ => {
                        // label・header・divider: 本文へ（Java のダイアログは本文が入力の上にまとまる）
                        if !label.is_empty() {
                            body.push(message(&label));
                        }
                        kinds.push(K::Label);
                    }
                }
            }
            let submit = text(v.get("submit"));
            let mut d = common(&title, body, inputs);
            d.insert(0, ("type", s("minecraft:confirmation")));
            d.push(("yes", button(if submit.is_empty() { "送信" } else { &submit }, form, vec![("s", Nbt::Int(1))], 150, true)));
            d.push(("no", button("閉じる", form, vec![("c", Nbt::Int(0))], 150, false)));
            Some((c(d), 2, kinds))
        }
        _ => None,
    }
}

/// 統合版のパケット 100（フォームを出す）・310（フォームを閉じる）→ Java のパケット
pub fn show(f: &mut Forms, data: &JavaData, id: u32, r: &mut crate::proto::io::Reader) -> Option<W> {
    if id == 310 {
        f.pend.clear();
        return Some(W::packet(data.pid("play", "clientbound", "CLIENTBOUND_CLEAR_DIALOG")));
    }
    let form = r.varu32().ok()?;
    let json = String::from_utf8_lossy(r.byte_slice().ok()?).into_owned();
    let Some((n, kind, kinds)) = dialog(form, &json) else {
        eprintln!("java: フォーム {form} を Java のダイアログにできない（{} 文字）", json.len());
        return None;
    };
    if f.pend.len() > 64 {
        f.pend.clear();
    }
    f.pend.insert(form, (kind, kinds));
    let mut w = W::packet(data.pid("play", "clientbound", "CLIENTBOUND_SHOW_DIALOG"));
    w.varint(0); // Holder: 0 = 中身をそのまま
    n.write(&mut w.0);
    Some(w)
}

/// 返事の NBT の値（必要な型だけ）
#[derive(Debug)]
enum V {
    Num(f64),
    Str(String),
}

fn nbt_str(r: &mut R) -> io::Result<String> {
    let n = r.u16()? as usize;
    Ok(String::from_utf8_lossy(r.take(n)?).into_owned())
}

fn skip(r: &mut R, t: u8, depth: u32) -> io::Result<Option<V>> {
    if depth > 8 {
        return Err(io::Error::other("深すぎる"));
    }
    Ok(match t {
        1 => Some(V::Num(r.u8()? as i8 as f64)),
        2 => Some(V::Num(r.i16()? as f64)),
        3 => Some(V::Num(r.i32()? as f64)),
        4 => Some(V::Num(r.i64()? as f64)),
        5 => Some(V::Num(r.f32()? as f64)),
        6 => Some(V::Num(r.f64()?)),
        8 => Some(V::Str(nbt_str(r)?)),
        7 => {
            let n = r.i32()?.max(0) as usize;
            r.take(n)?;
            None
        }
        11 | 12 => {
            let n = r.i32()?.max(0) as usize;
            r.take(n * if t == 11 { 4 } else { 8 })?;
            None
        }
        9 => {
            let et = r.u8()?;
            let n = r.i32()?.max(0);
            for _ in 0..n {
                skip(r, et, depth + 1)?;
            }
            None
        }
        10 => {
            loop {
                let et = r.u8()?;
                if et == 0 {
                    break;
                }
                nbt_str(r)?;
                skip(r, et, depth + 1)?;
            }
            None
        }
        _ => return Err(io::Error::other("知らない NBT")),
    })
}

/// custom_click_action → (フォームの番号・返事の JSON・閉じた理由)。karo:form 以外は None。
pub fn click(f: &mut Forms, r: &mut R) -> io::Result<Option<(u32, Option<String>, Option<u8>)>> {
    let id = r.string()?;
    if id != CLICK_ID {
        return Ok(None);
    }
    let len = r.varint()?.max(0) as usize;
    let mut r = R::new(r.take(len)?);
    if r.u8()? != 10 {
        return Ok(None);
    }
    let mut m: FastMap<String, V> = FastMap::default();
    loop {
        let t = r.u8()?;
        if t == 0 {
            break;
        }
        let k = nbt_str(&mut r)?;
        if let Some(v) = skip(&mut r, t, 0)? {
            m.insert(k, v);
        }
    }
    let num = |k: &str| match m.get(k) {
        Some(V::Num(n)) => Some(*n),
        Some(V::Str(s)) => s.parse().ok(),
        None => None,
    };
    let Some(form) = num("f").map(|n| n as u32) else { return Ok(None) };
    let Some((kind, kinds)) = f.pend.remove(&form) else { return Ok(None) };
    if num("c").is_some() {
        return Ok(Some((form, None, Some(0))));
    }
    let data = match kind {
        0 => num("b").map(|b| (b as i64).to_string()),
        1 => num("b").map(|b| if b != 0.0 { "true".to_string() } else { "false".to_string() }),
        _ => {
            let vals: Vec<Value> = kinds
                .iter()
                .enumerate()
                .map(|(i, k)| {
                    let key = format!("i{i}");
                    match k {
                        K::Label => Value::Null,
                        K::Text => match m.get(&key) {
                            Some(V::Str(s)) => Value::String(s.clone()),
                            _ => Value::String(String::new()),
                        },
                        K::Toggle => Value::Bool(num(&key).is_some_and(|n| n != 0.0) || matches!(m.get(&key), Some(V::Str(s)) if s == "true")),
                        K::Slider => serde_json::Number::from_f64(num(&key).unwrap_or(0.0)).map(Value::Number).unwrap_or(Value::Null),
                        K::Choice => Value::from(num(&key).unwrap_or(0.0) as i64),
                    }
                })
                .collect();
            Some(Value::Array(vals).to_string())
        }
    };
    let cancel = data.is_none().then_some(0);
    Ok(Some((form, data, cancel)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forms_to_dialogs() {
        let (n, k, _) = dialog(3, r#"{"type":"form","title":"メニュー","content":"選んで","buttons":[{"text":"A"},{"text":{"rawtext":[{"text":"B"}]}}]}"#).unwrap();
        assert_eq!(k, 0);
        let mut out = vec![];
        n.write(&mut out);
        assert!(out.windows(20).any(|w| w == b"minecraft:multi_act\x69".as_slice() || w.starts_with(b"minecraft:multi")));
        let (_, k, kinds) = dialog(4, r#"{"type":"custom_form","title":"t","content":[{"type":"label","text":"l"},{"type":"input","text":"名前","default":"x"},{"type":"toggle","text":"t"},{"type":"slider","text":"s","min":0,"max":10,"step":1,"default":3},{"type":"dropdown","text":"d","options":["a","b"],"default":1}]}"#).unwrap();
        assert_eq!(k, 2);
        assert_eq!(kinds, vec![K::Label, K::Text, K::Toggle, K::Slider, K::Choice]);
    }

    #[test]
    fn action_form_elements() {
        let (n, k, _) = dialog(5, r#"{"type":"form","title":"t","content":"c","elements":[{"type":"divider","text":""},{"type":"header","text":"見出し"},{"type":"button","text":"A"},{"type":"label","text":"説明"},{"type":"button","text":"B"}]}"#).unwrap();
        assert_eq!(k, 0);
        let mut out = vec![];
        n.write(&mut out);
        let has = |x: &[u8]| out.windows(x.len()).any(|w| w == x);
        assert!(has(b"minecraft:multi_action"));
        assert!(has("見出し".as_bytes()) && has("説明".as_bytes()));
    }
}
