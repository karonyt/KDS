//! 統合版のフォーム（ModalFormRequest 100・CloseForm 310）→ Java のチェストの画面（generic_9x5）。Java 用リソースパックを読み込めた人だけ
//! （rpack::loaded）。入っていない人は今までどおりダイアログ（form.rs）。
//!
//! 見た目はかろEarth の RP の画面に似せる（tools/java-rp/convert.py の gui 段階が作るフォント karo:gui・karo:gui_<行> を使う）:
//! - 背景・ボタンの帯・線・各行の文字は、すべて題名の文字として描く（負の幅の空白で位置を合わせる）。題名は物より先に描かれるので、
//!   スロットの物（ボタンの絵）が上に乗る。
//! - 題名の印（§u§i§j§o§b§s など。Earth の ui/server_form.json と同じく「含む」で判定）でテーマ（背景の絵と色）を選ぶ。印は題名から消して出す。
//! - ActionForm: 1 行 1 ボタン（左のスロットにボタンの絵・残りは透明な物で、どこを押しても同じボタン。名前に文字）。
//!   本文・label・header・divider も行として並べる。9 行を超えたら下の行の前へ/次へで頁を送る。
//! - ModalForm: 本文と 2 つのボタン（button1 = true・button2 = false）。
//! - CustomForm: 1 行 1 部品。toggle は右のスロットで切り替え、slider は −/＋、dropdown・step_slider は ◀/▶、
//!   input は右のスロットで Java のダイアログ（文字を打つ所）を開く。送るは下の行のまん中。
//! - チェストの形（印 §c§h§e§s§t）: ボタン = スロット 1 つ（絵と名前）。§s§m§a§l§l は 3 段、ほかは 6 段。
//! 持ち物の所（下の 4 段）も透明な物で隠して行に使う。閉じたら持ち物を送り直す（play.rs が Out.resync を見る）。
//! 返事は統合版と同じ形で script::on_form_response へ（ボタンの番号・"true"/"false"・値の並びの JSON。Esc は閉じた = 理由 0）。
use super::codec::{Nbt, R, W};
use super::data::JavaData;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// generic_9x5（ふつうの入れ物が使わない大きさ。RP のシェーダがこの大きさの「インベントリ」の見出しだけ消す: convert.py の text.vsh）
const MENU_9X5: i32 = 4;
/// チェストの段（5）＋持ち物 3 段＋ホットバー
const SLOTS: usize = 81;
const CLICK_ID: &str = "karo:gui";
/// 1 頁に並べる行（10 行目は前へ/閉じる/次へ）
const PAGE_ROWS: usize = 8;
/// 行の文字の幅の上限（チェストの中に収める）
const TEXT_MAX: i32 = 152;

/// play.rs へ返すもの
pub struct Out {
    pub pkts: Vec<W>,
    /// 持ち物を送り直す（画面を閉じた: 下の段を透明な物で隠していた）
    pub resync: bool,
}

struct Theme {
    marker: Option<String>,
    title: String,
    text: String,
    bg: char,
    bar: Vec<char>,
    line: Vec<char>,
}

struct Look {
    bg_x: i32,
    themes: Vec<(String, Theme)>,
    widths: HashMap<char, i32>,
    icons: HashMap<String, String>,
    neg: u32,
    pos: u32,
}

static LOOK: OnceLock<Option<Look>> = OnceLock::new();

fn look() -> Option<&'static Look> {
    LOOK.get_or_init(|| {
        let g = &super::rpack::get()?.map["gui"];
        let rows: Vec<i32> = g["rows"].as_array()?.iter().filter_map(|x| x.as_i64().map(|v| v as i32)).collect();
        if rows.len() < 9 {
            return None;
        }
        let ch = |v: &Value| v.as_str().and_then(|s| s.chars().next());
        let mut themes = vec![];
        for (k, t) in g["themes"].as_object()? {
            themes.push((
                k.clone(),
                Theme {
                    marker: t["marker"].as_str().map(String::from),
                    title: t["title"].as_str().unwrap_or("#404040").into(),
                    text: t["text"].as_str().unwrap_or("#404040").into(),
                    bg: ch(&t["bg"])?,
                    bar: t["bar"].as_array()?.iter().filter_map(ch).collect(),
                    line: t["line"].as_array()?.iter().filter_map(ch).collect(),
                },
            ));
        }
        // 長い印から当てる（§c§h§e§s§t と §a§d§m§i§n§g§r§i§d が両方あるときはチェストの中の種類）
        themes.sort_by_key(|(_, t)| std::cmp::Reverse(t.marker.as_ref().map(|m| m.len()).unwrap_or(0)));
        let widths = g["widths"].as_object()?.iter().filter_map(|(k, v)| Some((k.chars().next()?, v.as_i64()? as i32))).collect();
        let icons = g["icons"].as_object()?.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect();
        Some(Look { bg_x: g["bg"][0].as_i64().unwrap_or(-6) as i32, themes, widths, icons, neg: g["space_neg"].as_u64()? as u32, pos: g["space_pos"].as_u64()? as u32 })
    })
    .as_ref()
}

/// この人にいまフォームのチェストの画面を出している（持ち物の欄を隠している間）
pub fn is_open(uuid: &[u8; 16]) -> bool {
    with_open(|m| m.contains_key(uuid))
}

/// この人にはチェストの画面で出せる
pub fn active(uuid: &[u8; 16]) -> bool {
    super::rpack::loaded(uuid) && look().is_some()
}

// ---------------- フォームの中身 ----------------

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Action,
    Modal,
    Custom,
}

#[derive(Clone, Debug)]
enum Elem {
    Label,
    Input { value: String, placeholder: String },
    Toggle(bool),
    Slider { min: f64, max: f64, step: f64, value: f64 },
    Choice { opts: Vec<String>, sel: usize },
}

#[derive(Clone, Debug)]
enum Line {
    Text(String),
    Divider,
    /// 押すと返す番号・文字・絵（item model）
    Button(i32, String, Option<String>),
    /// CustomForm の部品（番号・見出し）
    Elem(usize, String),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Act {
    None,
    Button(i32),
    Prev,
    Next,
    Close,
    Submit,
    Toggle(usize),
    /// 部品・向き（-1/+1）
    Step(usize, i32),
    Edit(usize),
}

struct Open {
    form: u32,
    rid: u64,
    kind: Kind,
    theme: usize,
    title: String,
    lines: Vec<Line>,
    elems: Vec<Elem>,
    page: usize,
    win: u8,
    /// チェストの形（段の数）
    chest: Option<usize>,
    /// 文字を打つダイアログを出している部品
    editing: Option<usize>,
    acts: Vec<Act>,
}

static OPEN: Mutex<Option<HashMap<[u8; 16], Open>>> = Mutex::new(None);
static NEXT_WIN: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

fn with_open<T>(f: impl FnOnce(&mut HashMap<[u8; 16], Open>) -> T) -> T {
    let mut g = OPEN.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(HashMap::new))
}

/// フォームの文（文字か {"rawtext":[..]}）→ 文字（form.rs と同じ。textc.rs）
fn text(v: Option<&Value>) -> String {
    v.map(super::textc::form_text).unwrap_or_default()
}

/// ボタンの絵 → item model。Earth の chest-form は 3 通りで送る:
/// ① 数値（統合版の物の番号 × 65536 ＋ 光り 32768。文字のこともある）→ map の icon_ids
/// ② 統合版の絵のパス（textures/items/apple・アドオンの textures/...）→ map の images（RP に入れた絵）・icon_paths（バニラ・物の絵）
/// ③ typeId（mc:xxx・minecraft:xxx）→ 独自アイテムの item model・バニラの Java の物
fn image(v: Option<&Value>) -> Option<String> {
    let v = v?;
    if let Some(t) = v.get("type").and_then(|t| t.as_str()) {
        if t != "path" {
            return None; // url は出せない
        }
    }
    let d = v.get("data").unwrap_or(v);
    let m = &super::rpack::get()?.map;
    let num = d.as_i64().or_else(|| d.as_f64().map(|f| f as i64)).or_else(|| d.as_str().and_then(|s| s.trim().parse::<i64>().ok()));
    if let Some(n) = num {
        let id = n.div_euclid(65536);
        return m["icon_ids"].get(id.to_string()).and_then(|x| x.as_str()).map(String::from);
    }
    let p = d.as_str()?.trim().trim_start_matches('/');
    let p = p.strip_suffix(".png").unwrap_or(p);
    if p.is_empty() {
        return None;
    }
    if let Some(x) = m["images"].get(p).or_else(|| m["icon_paths"].get(p)).and_then(|x| x.as_str()) {
        return Some(x.to_string());
    }
    if p.contains(':') && !p.contains('/') {
        if let Some(x) = m["items"].get(p).and_then(|it| it["model"].as_str()) {
            return Some(x.to_string());
        }
        let data = super::data::get();
        if let Some(i) = data.item_of(p, 0).filter(|&i| i != 0) {
            return data.items.get(i as usize).map(|it| it.name.clone());
        }
    }
    None
}

/// 絵が指定されていたか（引けなかったときログに出す）
fn image_wanted(v: Option<&Value>) -> Option<String> {
    let v = v?;
    let d = v.get("data").unwrap_or(v);
    match d {
        Value::String(s) if !s.trim().is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// ボタンの絵を引けた数・引けなかった数（フォームごとにログへ 1 行）
#[derive(Default)]
struct ImgStat {
    ok: usize,
    none: usize,
    miss: Vec<String>,
}

fn note_image(st: &mut ImgStat, got: bool, wanted: Option<String>) {
    match (got, wanted) {
        (true, _) => st.ok += 1,
        (false, Some(w)) => st.miss.push(w),
        (false, None) => st.none += 1,
    }
}

/// 本文を幅で折り返す（改行も）
fn wrap(lk: &Look, s: &str, max: i32) -> Vec<String> {
    let mut out = vec![];
    for para in s.split('\n') {
        let mut cur = String::new();
        let mut keep = String::new(); // 行の頭へ持ち越す色
        for word in split_keep(para) {
            let cand = format!("{cur}{word}");
            if width(lk, &cand) > max && !cur.is_empty() {
                out.push(cur.clone());
                cur = format!("{keep}{}", word.trim_start());
            } else {
                cur = cand;
            }
            keep = last_format(&cur);
            // 1 語が長すぎる（日本語は語の切れ目が無い）: 字で切る
            while width(lk, &cur) > max {
                let mut cut = String::new();
                let mut rest = String::new();
                let mut over = false;
                let mut it = cur.chars().peekable();
                while let Some(c) = it.next() {
                    if over {
                        rest.push(c);
                        continue;
                    }
                    let mut t = cut.clone();
                    t.push(c);
                    if c == '§' {
                        if let Some(&n) = it.peek() {
                            t.push(n);
                            it.next();
                        }
                    }
                    if width(lk, &t) > max && !cut.is_empty() {
                        over = true;
                        rest.push_str(&t[cut.len()..]);
                    } else {
                        cut = t;
                    }
                }
                keep = last_format(&cut);
                out.push(cut);
                cur = format!("{keep}{rest}");
            }
        }
        out.push(cur);
    }
    out
}

/// 空白で区切る（空白は前の語に付ける）
fn split_keep(s: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    for c in s.chars() {
        cur.push(c);
        if c == ' ' {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// 最後に効いている色・書式（§x の並び）
fn last_format(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '§' {
            if let Some(n) = it.next() {
                if n == 'r' || n.is_ascii_hexdigit() {
                    out.clear();
                }
                if n != 'r' {
                    out.push('§');
                    out.push(n);
                }
            }
        }
    }
    out
}

/// 文字の幅（Java のフォントと同じ: §x は 0・太字は 1 足す）。知らない字は 9
fn width(lk: &Look, s: &str) -> i32 {
    let mut w = 0;
    let mut bold = false;
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '§' {
            if let Some(n) = it.next() {
                let n = n.to_ascii_lowercase();
                if n == 'l' {
                    bold = true;
                } else if n == 'r' || n.is_ascii_hexdigit() {
                    bold = false;
                }
            }
            continue;
        }
        w += lk.widths.get(&c).copied().unwrap_or(9) + bold as i32;
    }
    w
}

/// 知らない字は「?」に（フォントに無い字は Java が四角を出し、幅も合わなくなる）
fn known(lk: &Look, s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '§' {
            out.push(c);
            if let Some(n) = it.next() {
                out.push(n);
            }
        } else if lk.widths.contains_key(&c) {
            out.push(c);
        } else if c == '\n' {
            // ボタンの 2 行目（統合版は改行して小さく出す）は 1 行に続ける
            out.push_str("  ");
        } else {
            out.push('?');
        }
    }
    out
}

/// 幅に収まらなければ「…」で切る
fn fit(lk: &Look, s: &str, max: i32) -> String {
    if width(lk, s) <= max {
        return s.to_string();
    }
    let mut cut = String::new();
    for c in s.chars() {
        let mut t = cut.clone();
        t.push(c);
        if width(lk, &format!("{t}...")) > max {
            break;
        }
        cut = t;
    }
    format!("{cut}...")
}

/// 題名からテーマの印を消す（3 組以上続く §x は印。色の §6 などは 1〜2 組）
fn strip_markers(s: &str) -> String {
    let cs: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < cs.len() {
        let mut j = i;
        while j + 1 < cs.len() && cs[j] == '§' {
            j += 2;
        }
        let pairs = (j - i) / 2;
        if pairs >= 3 {
            i = j;
            continue;
        }
        if pairs > 0 {
            out.extend(&cs[i..j]);
            i = j;
            continue;
        }
        out.push(cs[i]);
        i += 1;
    }
    out
}

/// フォームの文字（文字・rawtext）の text をそのままつなぐ（印を探すため。translate は訳さない）
fn raw_text(v: Option<&Value>) -> String {
    fn walk(v: &Value, out: &mut String) {
        match v {
            Value::String(t) => out.push_str(t),
            Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
            Value::Object(o) => {
                if let Some(Value::String(t)) = o.get("text") {
                    out.push_str(t);
                }
                if let Some(r) = o.get("rawtext") {
                    walk(r, out);
                }
            }
            _ => {}
        }
    }
    let mut out = String::new();
    if let Some(v) = v {
        walk(v, &mut out);
    }
    out
}

/// フォームの文字の JSON から印（§ が 3 つ以上続くもの）を消す
fn strip_markers_json(v: &Value) -> Value {
    match v {
        Value::String(t) => Value::String(strip_markers(t)),
        Value::Array(a) => Value::Array(a.iter().map(strip_markers_json).collect()),
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, x)| match (k.as_str(), x) {
                    ("text", Value::String(t)) => (k.clone(), Value::String(strip_markers(t))),
                    ("rawtext", _) => (k.clone(), strip_markers_json(x)),
                    _ => (k.clone(), x.clone()),
                })
                .collect(),
        ),
        _ => v.clone(),
    }
}

fn parse(lk: &Look, form: u32, rid: u64, json: &str) -> Option<Open> {
    let v: Value = serde_json::from_str(json).ok()?;
    // 印（§c§h§e§s§t など）は文字のまま探す: text() は § の色を Java の部品に直すので、統合版だけの色（§h §s §t §m など）が落ちて印が消える
    let raw_title = raw_text(v.get("title"));
    let theme = lk.themes.iter().position(|(_, t)| t.marker.as_ref().is_some_and(|m| raw_title.contains(m.as_str()))).or_else(|| lk.themes.iter().position(|(k, _)| k == "classic")).unwrap_or(0);
    let tname = lk.themes[theme].0.as_str();
    let chest = tname.starts_with("chest").then(|| if raw_title.contains("§s§m§a§l§l") { 3 } else { 5 });
    // 印を元の JSON から消してから文にする（rawtext の translate も訳す）
    let title = text(v.get("title").map(strip_markers_json).as_ref());
    let mut o = Open { form, rid, kind: Kind::Action, theme, title, lines: vec![], elems: vec![], page: 0, win: 0, chest, editing: None, acts: vec![] };
    let body = |o: &mut Open, s: &str| {
        if !s.trim().is_empty() {
            for l in wrap(lk, s, TEXT_MAX) {
                o.lines.push(Line::Text(l));
            }
        }
    };
    let mut ist = ImgStat::default();
    match v.get("type")?.as_str()? {
        "form" => {
            body(&mut o, &text(v.get("content")));
            let mut n = 0;
            for b in v.get("buttons").and_then(|b| b.as_array()).map(|a| a.as_slice()).unwrap_or(&[]) {
                let img = image(b.get("image"));
                note_image(&mut ist, img.is_some(), image_wanted(b.get("image")));
                o.lines.push(Line::Button(n, text(b.get("text")), img));
                n += 1;
            }
            // 1.21.70〜の elements（button・label・header・divider。番号はボタンだけを数える）
            for e in v.get("elements").and_then(|e| e.as_array()).map(|a| a.as_slice()).unwrap_or(&[]) {
                match e.get("type").and_then(|x| x.as_str()).unwrap_or("button") {
                    "button" => {
                        let img = image(e.get("image"));
                        note_image(&mut ist, img.is_some(), image_wanted(e.get("image")));
                        o.lines.push(Line::Button(n, text(e.get("text")), img));
                        n += 1;
                    }
                    "header" => body(&mut o, &format!("§l{}", text(e.get("text")))),
                    "label" => body(&mut o, &text(e.get("text"))),
                    "divider" => o.lines.push(Line::Divider),
                    _ => {}
                }
            }
        }
        "modal" => {
            o.kind = Kind::Modal;
            o.chest = None;
            body(&mut o, &text(v.get("content")));
            o.lines.push(Line::Button(1, text(v.get("button1")), None));
            o.lines.push(Line::Button(0, text(v.get("button2")), None));
        }
        "custom_form" => {
            o.kind = Kind::Custom;
            o.chest = None;
            for (i, e) in v.get("content").and_then(|x| x.as_array()).map(|a| a.as_slice()).unwrap_or(&[]).iter().enumerate() {
                let label = text(e.get("text"));
                let num = |k: &str, d: f64| e.get(k).and_then(|x| x.as_f64()).unwrap_or(d);
                let el = match e.get("type").and_then(|x| x.as_str()).unwrap_or("") {
                    "input" => Elem::Input { value: text(e.get("default")), placeholder: text(e.get("placeholder")) },
                    "toggle" => Elem::Toggle(e.get("default").and_then(|x| x.as_bool()).unwrap_or(false)),
                    "slider" => {
                        let min = num("min", 0.0);
                        let max = num("max", 1.0).max(min);
                        let step = num("step", 1.0).max(f64::MIN_POSITIVE);
                        Elem::Slider { min, max, step, value: num("default", min).clamp(min, max) }
                    }
                    t @ ("dropdown" | "step_slider") => {
                        let opts: Vec<String> = e.get(if t == "dropdown" { "options" } else { "steps" }).and_then(|x| x.as_array()).map(|a| a.iter().map(|o| text(Some(o))).collect()).unwrap_or_default();
                        let sel = (e.get("default").and_then(|x| x.as_u64()).unwrap_or(0) as usize).min(opts.len().saturating_sub(1));
                        Elem::Choice { opts, sel }
                    }
                    t => {
                        o.elems.push(Elem::Label);
                        match t {
                            "divider" => o.lines.push(Line::Divider),
                            "header" => body(&mut o, &format!("§l{label}")),
                            _ => body(&mut o, &label),
                        }
                        continue;
                    }
                };
                o.elems.push(el);
                o.lines.push(Line::Elem(i, label));
            }
        }
        _ => return None,
    }
    if ist.ok + ist.miss.len() > 0 {
        eprintln!("java: フォームの絵「{}」: 引けた {}・絵なし {}・引けない {}{}", o.title, ist.ok, ist.none, ist.miss.len(), if ist.miss.is_empty() { String::new() } else { format!("（{}）", ist.miss.iter().take(5).cloned().collect::<Vec<_>>().join(", ")) });
    }
    Some(o)
}

// ---------------- 画面を作る ----------------

/// 題名（いくつもの部品を並べる）
struct Title {
    parts: Vec<Nbt>,
    cur: i32,
}

impl Title {
    fn push(&mut self, s: String, font: &str, color: &str) {
        if s.is_empty() {
            return;
        }
        self.parts.push(Nbt::Compound(vec![("text".into(), Nbt::Str(s)), ("font".into(), Nbt::Str(font.into())), ("color".into(), Nbt::Str(color.into()))]));
    }
    /// x（題名の原点から）へ動く
    fn goto(&mut self, lk: &Look, x: i32) {
        if x == self.cur {
            return;
        }
        let d = x - self.cur;
        let base = if d < 0 { lk.neg } else { lk.pos };
        let mut s = String::new();
        let mut a = d.abs();
        for bit in (0..10).rev() {
            while a >= 1 << bit {
                s.push(char::from_u32(base + bit).unwrap_or(' '));
                a -= 1 << bit;
            }
        }
        self.push(s, "karo:gui", "white");
        self.cur = x;
    }
    fn glyph(&mut self, lk: &Look, c: char) {
        self.push(c.to_string(), "karo:gui", "white");
        self.cur += lk.widths.get(&c).copied().unwrap_or(0);
    }
    fn text(&mut self, lk: &Look, s: &str, font: &str, color: &str) {
        let s = known(lk, s);
        let w = width(lk, &s);
        self.push(s, font, color);
        self.cur += w;
    }
}

/// スロットの物: (item model・名前（None は文字を出さない）・数)
type Slot = Option<(String, Option<String>, u8)>;

fn win_slot(row: usize, col: usize) -> usize {
    // 0〜4 段はチェスト、5〜7 段は持ち物、8 段目はホットバー（チェストの窓の並び）
    row * 9 + col
}

fn render(lk: &Look, data: &JavaData, o: &mut Open, reopen: bool) -> Vec<W> {
    let th = &lk.themes[o.theme].1;
    let mut t = Title { parts: vec![], cur: 0 };
    // 背景（原点は題名の位置 (8, 6)）
    t.goto(lk, lk.bg_x - 8);
    t.glyph(lk, th.bg);
    let mut slots: Vec<Slot> = vec![None; SLOTS];
    let mut acts = vec![Act::None; SLOTS];
    let blank = || Some((String::new(), None, 1u8));
    let icon = |k: &str| lk.icons.get(k).cloned().unwrap_or_default();
    if let Some(rows) = o.chest {
        // チェストの形: ボタン = スロット（絵と名前）。下の段は隠す
        let per = rows * 9;
        let buttons: Vec<&Line> = o.lines.iter().filter(|l| matches!(l, Line::Button(..))).collect();
        let pages = buttons.len().div_ceil(per).max(1);
        o.page = o.page.min(pages - 1);
        for (i, l) in buttons.iter().skip(o.page * per).take(per).enumerate() {
            if let Line::Button(n, txt, img) = l {
                let (name, count) = stack_label(txt);
                if img.is_none() && name.trim().is_empty() {
                    // 空きのマス（chest-form は文字も絵も無いボタンで埋める）: 何も置かない・押せない
                    continue;
                }
                // 絵の無いボタン: 見えない物に名前だけ（チェックマークにしない）
                slots[i] = Some((img.clone().unwrap_or_default(), Some(name), count));
                acts[i] = Act::Button(*n);
            }
        }
        for (i, s) in slots.iter_mut().enumerate().skip(per) {
            if i < 45 && rows >= 5 {
                continue;
            }
            *s = blank();
        }
        nav(o, pages, &mut slots, &mut acts, &icon);
    } else {
        let pages = o.lines.len().div_ceil(PAGE_ROWS).max(1);
        o.page = o.page.min(pages - 1);
        for s in slots.iter_mut() {
            *s = blank();
        }
        let lines: Vec<Line> = o.lines.iter().skip(o.page * PAGE_ROWS).take(PAGE_ROWS).cloned().collect();
        for (r, l) in lines.iter().enumerate() {
            let font = format!("karo:gui_{r}");
            match l {
                Line::Text(s) => {
                    t.goto(lk, 10 - 8);
                    t.text(lk, &fit(lk, s, TEXT_MAX), &font, &th.text);
                }
                Line::Divider => {
                    if let Some(&c) = th.line.get(r) {
                        t.goto(lk, 11 - 8);
                        t.glyph(lk, c);
                    }
                }
                Line::Button(n, s, img) => {
                    if let Some(&c) = th.bar.get(r) {
                        t.goto(lk, 7 - 8);
                        t.glyph(lk, c);
                    }
                    let x = if img.is_some() { 28 } else { 10 };
                    t.goto(lk, x - 8);
                    t.text(lk, &fit(lk, s, 168 - x), &font, &th.title);
                    for c in 0..9 {
                        let model = if c == 0 { img.clone().unwrap_or_default() } else { String::new() };
                        slots[win_slot(r, c)] = Some((model, Some(s.clone()), 1));
                        acts[win_slot(r, c)] = Act::Button(*n);
                    }
                }
                Line::Elem(i, label) => {
                    let (val, right): (String, Vec<(usize, &str, Act)>) = match &o.elems[*i] {
                        Elem::Input { value, placeholder } => {
                            let v = if value.is_empty() { format!("§8{placeholder}") } else { value.clone() };
                            (v, vec![(8, "edit", Act::Edit(*i))])
                        }
                        Elem::Toggle(on) => (String::new(), vec![(8, if *on { "toggle_on" } else { "toggle_off" }, Act::Toggle(*i))]),
                        Elem::Slider { value, .. } => (num_str(*value), vec![(7, "minus", Act::Step(*i, -1)), (8, "plus", Act::Step(*i, 1))]),
                        Elem::Choice { opts, sel } => (opts.get(*sel).cloned().unwrap_or_default(), vec![(7, "left", Act::Step(*i, -1)), (8, "right", Act::Step(*i, 1))]),
                        Elem::Label => (String::new(), vec![]),
                    };
                    let left = if val.is_empty() { label.clone() } else { format!("{label}§r: {val}") };
                    t.goto(lk, 10 - 8);
                    let room = 8 + 18 * (9 - right.len() as i32) - 12;
                    t.text(lk, &fit(lk, &left, room), &font, &th.text);
                    for (c, ic, a) in right {
                        slots[win_slot(r, c)] = Some((icon(ic), Some(if val.is_empty() { label.clone() } else { format!("{label}§r: {val}") }), 1));
                        acts[win_slot(r, c)] = a;
                    }
                }
            }
        }
        nav(o, pages, &mut slots, &mut acts, &icon);
    }
    // 題名（まん中）
    let title = fit(lk, &o.title, 170);
    let tw = width(lk, &known(lk, &title));
    t.goto(lk, 80 - tw / 2);
    t.text(lk, &title, "karo:gui_t", &th.title);
    o.acts = acts;
    let mut out = vec![];
    if reopen {
        let mut w = W::packet(data.pid("play", "clientbound", "CLIENTBOUND_OPEN_SCREEN"));
        w.varint(o.win as i32).varint(MENU_9X5);
        Nbt::Compound(vec![("text".into(), Nbt::Str(String::new())), ("extra".into(), Nbt::List(t.parts))]).write(&mut w.0);
        out.push(w);
    }
    out.push(content(data, o.win, &slots));
    out
}

/// 下の行: 前へ・閉じる（送る）・次へ
fn nav(o: &Open, pages: usize, slots: &mut [Slot], acts: &mut [Act], icon: &dyn Fn(&str) -> String) {
    let r = 8;
    if o.page > 0 {
        slots[win_slot(r, 0)] = Some((icon("prev"), Some(format!("前へ（{}/{}）", o.page, pages)), 1));
        acts[win_slot(r, 0)] = Act::Prev;
    }
    if o.page + 1 < pages {
        slots[win_slot(r, 8)] = Some((icon("next"), Some(format!("次へ（{}/{}）", o.page + 2, pages)), 1));
        acts[win_slot(r, 8)] = Act::Next;
    }
    if o.kind == Kind::Custom {
        slots[win_slot(r, 4)] = Some((icon("ok"), Some("送信".into()), 1));
        acts[win_slot(r, 4)] = Act::Submit;
        slots[win_slot(r, 3)] = Some((icon("close"), Some("閉じる".into()), 1));
        acts[win_slot(r, 3)] = Act::Close;
    } else {
        slots[win_slot(r, 4)] = Some((icon("close"), Some("閉じる".into()), 1));
        acts[win_slot(r, 4)] = Act::Close;
    }
}

/// Earth のチェストの形のボタンの文字「stack#NN…」は数（7〜8 文字目）
fn stack_label(s: &str) -> (String, u8) {
    if let Some(rest) = s.strip_prefix("stack#") {
        let n: String = rest.chars().take(2).collect();
        if let Ok(c) = n.trim().parse::<u8>() {
            return (rest.chars().skip(2).collect(), c.max(1));
        }
    }
    (s.to_string(), 1)
}

fn num_str(v: f64) -> String {
    if v.fract() == 0.0 { format!("{}", v as i64) } else { format!("{v:.2}") }
}

/// 窓の中身（チェスト 45 ＋ 持ち物 36）
fn content(data: &JavaData, win: u8, slots: &[Slot]) -> W {
    let paper = data.item_of("minecraft:paper", 0).unwrap_or(1) as i32;
    let mut w = W::packet(data.pid("play", "clientbound", "CLIENTBOUND_CONTAINER_SET_CONTENT"));
    w.varint(win as i32).varint(0).varint(slots.len() as i32);
    for s in slots {
        match s {
            None => {
                w.varint(0);
            }
            Some((model, name, count)) => {
                w.varint(*count as i32).varint(paper);
                let model = if model.is_empty() { "karo:gui/blank" } else { model };
                // 統合版のボタンの文字の改行（Earth の chest-form は「名前\n説明」）: Java の名前は 1 行なので、2 行目からは説明（lore）に
                let lines: Vec<&str> = name.as_deref().map(|t| t.split('\n').collect()).unwrap_or_default();
                let lore: Vec<&str> = lines.iter().skip(1).copied().take(64).collect();
                let n = 2 + name.is_none() as i32 + (!lore.is_empty()) as i32;
                w.varint(n).varint(0);
                w.varint(super::comp::ITEM_MODEL).string(model);
                match name {
                    Some(_) => {
                        w.varint(super::comp::ITEM_NAME);
                        Nbt::Str(lines.first().copied().unwrap_or("").to_string()).write(&mut w.0);
                        if !lore.is_empty() {
                            w.varint(super::comp::LORE).varint(lore.len() as i32);
                            for l in lore {
                                // Java の lore の既定は紫の斜体なので、統合版と同じ白・斜体なしにする（行の中の § はそのまま効く）
                                Nbt::Compound(vec![("text".into(), Nbt::Str(l.to_string())), ("color".into(), Nbt::Str("white".into())), ("italic".into(), Nbt::Byte(0))]).write(&mut w.0);
                            }
                        }
                    }
                    None => {
                        // 文字を出さない（持ち物を隠す物）: 説明ごと隠す（tooltip_display: hide_tooltip・隠す部品なし）
                        w.varint(super::comp::ITEM_NAME);
                        Nbt::Str(" ".into()).write(&mut w.0);
                        w.varint(TOOLTIP_DISPLAY).bool(true).varint(0);
                    }
                }
            }
        }
    }
    w.varint(0); // 手に持っている物（なし）
    w
}

const TOOLTIP_DISPLAY: i32 = 18;

fn close_pkt(data: &JavaData, win: u8) -> W {
    let mut w = W::packet(data.pid("play", "clientbound", "CLIENTBOUND_CONTAINER_CLOSE"));
    w.varint(win as i32);
    w
}

// ---------------- 入口（play.rs から） ----------------

/// 統合版のパケット 100（フォームを出す）・310（閉じる）。出せないときは None（form.rs のダイアログへ）
pub fn show(data: &JavaData, uuid: &[u8; 16], rid: u64, id: u32, r: &mut crate::proto::io::Reader) -> Option<Out> {
    let lk = look()?;
    if id == 310 {
        // 統合版のクライアントは閉じられたフォームに「閉じた」を返す（約束はそれで決まる）。同じにする
        let old = with_open(|m| m.remove(uuid));
        let pkts = match old {
            Some(o) => {
                crate::script::on_form_response(o.rid, o.form, None, Some(0));
                vec![close_pkt(data, o.win)]
            }
            None => vec![],
        };
        return Some(Out { pkts, resync: true });
    }
    let form = r.varu32().ok()?;
    let json = String::from_utf8_lossy(r.byte_slice().ok()?).into_owned();
    let mut o = parse(lk, form, rid, &json)?;
    o.win = 110 + NEXT_WIN.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 10;
    let pkts = render(lk, data, &mut o, true);
    // 前のフォームは閉じたことにする（統合版も新しいフォームで前のを閉じる）
    if let Some(old) = with_open(|m| m.insert(*uuid, o)) {
        crate::script::on_form_response(old.rid, old.form, None, Some(0));
    }
    Some(Out { pkts, resync: false })
}

/// 窓のクリック。この人の画面でなければ None（いつもの窓の処理へ）
pub fn click(data: &JavaData, uuid: &[u8; 16], win: i32, slot: i16, mode: i32, button: i8) -> Option<Out> {
    let lk = look()?;
    with_open(|m| {
        let o = m.get_mut(uuid).filter(|o| o.win as i32 == win)?;
        let act = if (mode == 0 || mode == 1) && slot >= 0 { o.acts.get(slot as usize).copied().unwrap_or(Act::None) } else { Act::None };
        let mut cursor = W::packet(data.pid("play", "clientbound", "CLIENTBOUND_SET_CURSOR_ITEM"));
        cursor.varint(0);
        let mut reply: Option<(Option<String>, Option<u8>)> = None;
        let mut reopen = false;
        let mut pkts = vec![];
        match act {
            Act::None => {}
            Act::Button(n) => {
                reply = Some((Some(if o.kind == Kind::Modal { (n == 1).to_string() } else { n.to_string() }), None));
            }
            Act::Close => reply = Some((None, Some(0))),
            Act::Prev => {
                o.page = o.page.saturating_sub(1);
                reopen = true;
            }
            Act::Next => {
                o.page += 1;
                reopen = true;
            }
            Act::Toggle(i) => {
                if let Some(Elem::Toggle(on)) = o.elems.get_mut(i) {
                    *on = !*on;
                }
                reopen = true;
            }
            Act::Step(i, d) => {
                // 右クリック・シフトは 10 倍
                let d = if button == 1 || mode == 1 { d * 10 } else { d };
                match o.elems.get_mut(i) {
                    Some(Elem::Slider { min, max, step, value }) => *value = (*value + *step * d as f64).clamp(*min, *max),
                    Some(Elem::Choice { opts, sel }) if !opts.is_empty() => {
                        let n = opts.len() as i32;
                        *sel = ((*sel as i32 + d.signum()).rem_euclid(n)) as usize;
                    }
                    _ => {}
                }
                reopen = true;
            }
            Act::Edit(i) => {
                if let Some(Elem::Input { value, .. }) = o.elems.get(i) {
                    let label = match o.lines.iter().find(|l| matches!(l, Line::Elem(j, _) if *j == i)) {
                        Some(Line::Elem(_, l)) => l.clone(),
                        _ => String::new(),
                    };
                    o.editing = Some(i);
                    pkts.push(input_dialog(data, &o.title, &label, value));
                    return Some(Out { pkts, resync: false });
                }
            }
            Act::Submit => {
                let vals: Vec<Value> = o
                    .elems
                    .iter()
                    .map(|e| match e {
                        Elem::Label => Value::Null,
                        Elem::Input { value, .. } => Value::String(value.clone()),
                        Elem::Toggle(on) => Value::Bool(*on),
                        Elem::Slider { value, .. } => serde_json::Number::from_f64(*value).map(Value::Number).unwrap_or(Value::Null),
                        Elem::Choice { sel, .. } => Value::from(*sel as i64),
                    })
                    .collect();
                reply = Some((Some(Value::Array(vals).to_string()), None));
            }
        }
        if let Some((d, cancel)) = reply {
            let o = m.remove(uuid)?;
            crate::script::on_form_response(o.rid, o.form, d, cancel);
            return Some(Out { pkts: vec![close_pkt(data, o.win), cursor], resync: true });
        }
        // 押しただけ（クライアントが物を動かしたつもりでいる）: 中身を送り直す。変わったら画面ごと出し直す
        pkts.extend(render(lk, data, o, reopen));
        pkts.push(cursor);
        Some(Out { pkts, resync: false })
    })
}

/// 窓を閉じた（Esc）。この人の画面でなければ None
pub fn close(uuid: &[u8; 16], win: i32) -> Option<Out> {
    with_open(|m| {
        let o = m.get(uuid).filter(|o| o.win as i32 == win)?;
        if o.editing.is_some() {
            // 文字を打つダイアログへ移った（チェストは閉じた扱いにしない）
            return Some(Out { pkts: vec![], resync: false });
        }
        let o = m.remove(uuid)?;
        crate::script::on_form_response(o.rid, o.form, None, Some(0));
        Some(Out { pkts: vec![], resync: true })
    })
}

// ---------------- 文字を打つ所（Java のダイアログ） ----------------

fn c(v: Vec<(&str, Nbt)>) -> Nbt {
    Nbt::Compound(v.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

fn input_dialog(data: &JavaData, title: &str, label: &str, value: &str) -> W {
    let s = |x: &str| Nbt::Str(if x.is_empty() { " ".into() } else { x.to_string() });
    let btn = |label: &str, add: Vec<(&str, Nbt)>| c(vec![("label", s(label)), ("width", Nbt::Int(150)), ("action", c(vec![("type", s("minecraft:dynamic/custom")), ("id", s(CLICK_ID)), ("additions", c(add))]))]);
    let init: String = value.chars().take(256).collect();
    let d = c(vec![
        ("type", s("minecraft:confirmation")),
        ("title", s(title)),
        ("can_close_with_escape", Nbt::Byte(1)),
        ("pause", Nbt::Byte(0)),
        ("after_action", s("close")),
        ("inputs", Nbt::List(vec![c(vec![("type", s("minecraft:text")), ("key", s("v")), ("label", s(label)), ("width", Nbt::Int(300)), ("initial", Nbt::Str(init)), ("max_length", Nbt::Int(256))])])),
        ("yes", btn("OK", vec![("s", Nbt::Int(1))])),
        ("no", btn("戻る", vec![("c", Nbt::Int(1))])),
    ]);
    let mut w = W::packet(data.pid("play", "clientbound", "CLIENTBOUND_SHOW_DIALOG"));
    w.varint(0);
    d.write(&mut w.0);
    w
}

fn nbt_str(r: &mut R) -> std::io::Result<String> {
    let n = r.u16()? as usize;
    Ok(String::from_utf8_lossy(r.take(n)?).into_owned())
}

/// NBT の値を読み飛ばす（文字は返す）
fn skip(r: &mut R, t: u8, depth: u32) -> std::io::Result<Option<String>> {
    if depth > 8 {
        return Err(std::io::Error::other("深すぎる"));
    }
    match t {
        1 => drop(r.take(1)?),
        2 => drop(r.take(2)?),
        3 | 5 => drop(r.take(4)?),
        4 | 6 => drop(r.take(8)?),
        8 => return Ok(Some(nbt_str(r)?)),
        7 => {
            let n = r.i32()?.max(0) as usize;
            r.take(n)?;
        }
        11 | 12 => {
            let n = r.i32()?.max(0) as usize;
            r.take(n * if t == 11 { 4 } else { 8 })?;
        }
        9 => {
            let et = r.u8()?;
            for _ in 0..r.i32()?.max(0) {
                skip(r, et, depth + 1)?;
            }
        }
        10 => loop {
            let et = r.u8()?;
            if et == 0 {
                break;
            }
            nbt_str(r)?;
            skip(r, et, depth + 1)?;
        },
        _ => return Err(std::io::Error::other("知らない NBT")),
    }
    Ok(None)
}

/// custom_click_action（id karo:gui）: 文字を打つ所の返事 → 値を入れてチェストを出し直す。karo:gui でなければ None
pub fn custom_click(data: &JavaData, uuid: &[u8; 16], payload: &[u8]) -> Option<Out> {
    let mut r = R::new(payload);
    if r.string().ok()? != CLICK_ID {
        return None;
    }
    let lk = look()?;
    let len = r.varint().ok()?.max(0) as usize;
    let mut r = R::new(r.take(len).ok()?);
    let mut text = None;
    if r.u8().ok()? == 10 {
        loop {
            let Ok(t) = r.u8() else { break };
            if t == 0 {
                break;
            }
            let Ok(k) = nbt_str(&mut r) else { break };
            let Ok(v) = skip(&mut r, t, 0) else { break };
            if k == "v" {
                text = v;
            }
        }
    }
    with_open(|m| {
        let o = m.get_mut(uuid)?;
        let i = o.editing.take()?;
        if let (Some(t), Some(Elem::Input { value, .. })) = (text, o.elems.get_mut(i)) {
            *value = t;
        }
        Some(Out { pkts: render(lk, data, o, true), resync: false })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lk() -> Look {
        let mut widths = HashMap::new();
        for c in "abcdefghijklmnopqrstuvwxyz ABC?.:".chars() {
            widths.insert(c, 6);
        }
        for c in "あいうえお日本".chars() {
            widths.insert(c, 9);
        }
        let th = Theme { marker: None, title: "#404040".into(), text: "#404040".into(), bg: '\u{E000}', bar: vec!['\u{E001}'; 10], line: vec!['\u{E002}'; 10] };
        let jobs = Theme { marker: Some("§u§i§j§o§b§s".into()), ..Theme { marker: None, title: "#2e1705".into(), text: "#3b2109".into(), bg: '\u{E010}', bar: vec!['\u{E011}'; 10], line: vec!['\u{E012}'; 10] } };
        let chest = Theme { marker: Some("§c§h§e§s§t".into()), ..Theme { marker: None, title: "#404040".into(), text: "#404040".into(), bg: '\u{E020}', bar: vec![], line: vec![] } };
        widths.insert('\u{E000}', 189);
        Look { bg_x: -6, themes: vec![("jobs".into(), jobs), ("chest".into(), chest), ("classic".into(), th)], widths, icons: HashMap::new(), neg: 0xF800, pos: 0xF810 }
    }

    #[test]
    fn widths_and_wrap() {
        let l = lk();
        assert_eq!(width(&l, "ab"), 12);
        assert_eq!(width(&l, "§lab"), 14);
        assert_eq!(width(&l, "§6a§rb"), 12);
        let w = wrap(&l, "あいうえおあいうえお", 30);
        assert!(w.iter().all(|s| width(&l, s) <= 30), "{w:?}");
        assert_eq!(w.concat(), "あいうえおあいうえお");
        assert_eq!(known(&l, "a漢"), "a?");
        assert_eq!(known(&l, "a\nb"), "a  b");
        assert_eq!(strip_markers("§u§i§j§o§b§s§6職業"), "職業");
        assert_eq!(strip_markers("§l§6職業"), "§l§6職業");
    }

    #[test]
    fn parse_forms() {
        let l = lk();
        let o = parse(&l, 1, 9, r#"{"type":"form","title":"§u§i§j§o§b§sお仕事","content":"選んで","buttons":[{"text":"A"},{"text":"B","image":{"type":"url","data":"http://x"}}]}"#).unwrap();
        assert_eq!(l.themes[o.theme].0, "jobs");
        assert_eq!(o.title, "お仕事");
        assert_eq!(o.lines.len(), 3);
        let o = parse(&l, 2, 9, r#"{"type":"custom_form","title":"t","content":[{"type":"label","text":"l"},{"type":"input","text":"名前","default":"x"},{"type":"toggle","text":"t"},{"type":"slider","text":"s","min":0,"max":10,"step":1,"default":3},{"type":"dropdown","text":"d","options":["a","b"],"default":1}]}"#).unwrap();
        assert_eq!(o.kind, Kind::Custom);
        assert_eq!(o.elems.len(), 5);
        let o = parse(&l, 3, 9, r#"{"type":"form","title":"§c§h§e§s§t§s§m§a§l§lchest","content":"","buttons":[{"text":"stack#12りんご"}]}"#).unwrap();
        assert_eq!(o.chest, Some(3));
        // Earth の ChestFormData.show(): 題名は rawtext [印, translate]
        let o = parse(&l, 4, 9, r#"{"type":"form","title":{"rawtext":[{"text":"§c§h§e§s§t§s§m§a§l§l§r"},{"translate":"100 x 10 = 1000$"}]},"content":"","buttons":[{"text":""}]}"#).unwrap();
        assert_eq!(o.chest, Some(3));
        assert_eq!(o.title, "100 x 10 = 1000$");
        assert_eq!(stack_label("stack#12りんご"), ("りんご".to_string(), 12));
    }

    #[test]
    fn title_spaces() {
        let l = lk();
        let mut t = Title { parts: vec![], cur: 0 };
        t.goto(&l, -14);
        t.goto(&l, 5);
        assert_eq!(t.cur, 5);
        let Nbt::Compound(c) = &t.parts[0] else { panic!() };
        let Nbt::Str(s) = &c[0].1 else { panic!() };
        // -14 = -8 -4 -2
        assert_eq!(s.chars().count(), 3);
    }
}
