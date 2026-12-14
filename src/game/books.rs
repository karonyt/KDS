//! 本と羽ペンに書く・署名して記入済みの本にする（統合版の BookEdit・Java の EDIT_BOOK）。
//!
//! 中身は統合版の形で持ち物の NBT に入れる: pages = [{photoname, text}]、署名すると minecraft:written_book になり
//! title・author・generation 0・xuid が付く。
//!
//! BDS 1.26.70.3 と比べた決まり（12/14 tools/use-cmp/book.py。gt-join-2670 の !book で BookEdit を送り、書見台に置かせて中身を見た）:
//! - ページの文字は切らずにそのまま入れる（a 300 字・あ 300 字＝900 バイトもそのまま）。12/13 までの KDS は dragonfly に合わせて
//!   1 ページ 256 バイトで切っていて、日本語は 85 字より後ろが消えていた（運営の報告「書いた文章が消える」）。
//!   文字列が 768 字を超える BookEdit は、BDS では読めない（違反の知らせを返して切断）。KDS は切らずに捨てる。
//! - ページは 50 枚（0〜49）まで。範囲の外の書き換え・足す・消す・入れ替えは何もしない。
//! - 書き換え（0）・足す（1）で今のページより先を指すと、間を空のページで埋めてからそのページに書く
//!   （12/13 までの KDS は「足す」で埋めるだけで、書いた文字を捨てていた）。
//! - 題は切らない（40 字もそのまま）。書いた人・xuid は送られてきたまま。
//! - 本を開く（何もない所へ使う）と、ページの無い本に pages = [] を付けて送り直す。書き込みのあとは送り直さない。
//! - 残した差: BDS は開いていない本（pages の無い本）への書き込みを捨てる。KDS は受け付ける（開く道が止まったときに
//!   書いた文字が消えないように）。768 字を超える書き込みで BDS は切断するが、KDS は書き込みを捨てるだけ。
use super::inventory::{self as inv, Inv};
use super::items::Stack;
use super::session::{Session, Shared};
use crate::proto::nbt::{Compound, Value};

pub const MAX_PAGES: usize = 50;
/// BookEdit の文字列の上限（BDS 1.26.70.3: これを超えると「too many characters, expected no more than 768」で読めない）
const MAX_TEXT: usize = 768;

/// BookEdit の中身
pub enum Edit {
    Replace(usize, String),
    Add(usize, String),
    Delete(usize),
    Swap(usize, usize),
    Sign { title: String, author: String, xuid: String },
}

/// 読む。上限を超える文字の書き込みは None（BDS は読めずに捨てる）
pub fn read(r: &mut crate::proto::io::Reader) -> crate::proto::io::Result<(usize, Option<Edit>)> {
    let slot = r.vari32()?.max(0) as usize;
    let act = r.varu32()?;
    let e = match act {
        0 | 1 => {
            let page = r.vari32()?.max(0) as usize;
            let text = r.string()?;
            let _photo = r.string()?;
            if act == 0 { Edit::Replace(page, text) } else { Edit::Add(page, text) }
        }
        2 => Edit::Delete(r.vari32()?.max(0) as usize),
        3 => {
            let a = r.vari32()?.max(0) as usize;
            Edit::Swap(a, r.vari32()?.max(0) as usize)
        }
        _ => {
            let title = r.string()?;
            let author = r.string()?;
            Edit::Sign { title, author, xuid: r.string()? }
        }
    };
    let long = |t: &str| t.chars().count() > MAX_TEXT;
    let ok = match &e {
        Edit::Replace(_, t) | Edit::Add(_, t) => !long(t),
        Edit::Sign { title, author, xuid } => !long(title) && !long(author) && !long(xuid),
        _ => true,
    };
    Ok((slot, ok.then_some(e)))
}

fn page_nbt(text: &str) -> Value {
    let mut c = Compound::new();
    c.insert("photoname", Value::String(String::new()));
    c.insert("text", Value::String(text.to_string()));
    Value::Compound(c)
}

/// 本のページ（文字だけ）
pub fn pages(st: &Stack) -> Vec<String> {
    match st.nbt.as_ref().and_then(|t| t.get("pages")) {
        Some(Value::List(_, l)) => l
            .iter()
            .map(|v| match v {
                Value::Compound(c) => c.str("text").unwrap_or("").to_string(),
                _ => String::new(),
            })
            .collect(),
        _ => vec![],
    }
}

fn set_pages(st: &mut Stack, pages: &[String]) {
    let mut tag = st.nbt.clone().unwrap_or_default();
    tag.insert("pages", Value::List(10, pages.iter().map(|p| page_nbt(p)).collect()));
    st.nbt = Some(tag);
}

/// 書き込み 1 つを当てたあとのページ。出来ない書き込み（範囲の外など）は None。署名はページを変えない
pub fn edited(mut ps: Vec<String>, e: &Edit) -> Option<Vec<String>> {
    match e {
        Edit::Replace(i, t) if *i < MAX_PAGES => {
            while ps.len() <= *i {
                ps.push(String::new());
            }
            ps[*i] = t.clone();
        }
        Edit::Add(i, t) if *i < MAX_PAGES && ps.len() < MAX_PAGES => {
            // 先のページを指したら、間を空のページで埋めてから足す（BDS: 1 枚の本に add 5 → p0・空 4 枚・p5）
            while ps.len() < *i {
                ps.push(String::new());
            }
            ps.insert(*i, t.clone());
        }
        Edit::Delete(i) if *i < ps.len() => {
            ps.remove(*i);
        }
        Edit::Swap(a, b) if *a < ps.len() && *b < ps.len() => ps.swap(*a, *b),
        Edit::Sign { .. } => {}
        _ => return None,
    }
    Some(ps)
}

/// 持ち物の slot が本と羽ペンか
pub fn is_writable(s: &Session, shared: &Shared, slot: usize) -> bool {
    slot < 36 && s.inv.main[slot].as_ref().is_some_and(|st| shared.tables.name(st.id) == "minecraft:writable_book")
}

/// 本を開いた（何もない所へ使った）: ページの無い本と羽ペンに pages = [] を付けて送り直す（BDS 1.26.70.3 と同じ）
pub fn open(s: &mut Session, shared: &Shared) {
    let slot = s.inv.held_slot as usize;
    if !is_writable(s, shared, slot) || s.inv.main[slot].as_ref().and_then(|st| st.nbt.as_ref()).is_some_and(|t| t.get("pages").is_some()) {
        return;
    }
    let Some(mut st) = s.inv.main[slot].clone() else { return };
    set_pages(&mut st, &[]);
    s.inv.set(Inv::Main, slot, Some(st));
    s.resend_slot(slot);
}

/// 本と羽ペンのページを書く。sign（題・書いた人・xuid）があれば記入済みの本にして持ち物を送り直す
pub fn store(s: &mut Session, shared: &Shared, slot: usize, ps: &[String], sign: Option<(String, String, String)>) {
    if !is_writable(s, shared, slot) {
        return;
    }
    let Some(mut st) = s.inv.main[slot].clone() else { return };
    let Some((title, author, xuid)) = sign else {
        set_pages(&mut st, ps);
        s.inv.set(Inv::Main, slot, Some(st));
        return;
    };
    let Some(info) = shared.tables.by_name("minecraft:written_book") else { return };
    st.id = info.id;
    st.meta = 0;
    set_pages(&mut st, ps);
    let tag = st.nbt.as_mut().unwrap();
    tag.insert("title", Value::String(title));
    tag.insert("author", Value::String(author));
    tag.insert("generation", Value::Int(0));
    tag.insert("xuid", Value::String(xuid));
    s.inv.set(Inv::Main, slot, Some(st));
    let p = inv::inventory_slot(0, slot as u32, &s.inv.main[slot], &shared.tables);
    s.queue(p);
}

/// 持ち物の slot の本と羽ペンを書き換える。署名したら持ち物を送り直す
pub fn apply(s: &mut Session, shared: &Shared, slot: usize, e: Edit) {
    if !is_writable(s, shared, slot) {
        return;
    }
    let Some(ps) = s.inv.main[slot].as_ref().and_then(|st| edited(pages(st), &e)) else { return };
    let sign = match e {
        Edit::Sign { title, author, xuid } => Some((title, author, xuid)),
        _ => None,
    };
    store(s, shared, slot, &ps, sign);
}

/// Java の EDIT_BOOK: ページを丸ごと置き換え、題があれば署名する
pub fn java_edit(s: &mut Session, shared: &Shared, slot: usize, pages: Vec<String>, title: Option<String>) {
    for (i, p) in pages.iter().take(MAX_PAGES).enumerate() {
        apply(s, shared, slot, Edit::Replace(i, p.clone()));
    }
    // 減らしたページ
    if let Some(st) = s.inv.main.get(slot).cloned().flatten() {
        let mut ps = self::pages(&st);
        if ps.len() > pages.len().min(MAX_PAGES) && shared.tables.name(st.id) == "minecraft:writable_book" {
            ps.truncate(pages.len().min(MAX_PAGES));
            let mut st = st;
            set_pages(&mut st, &ps);
            s.inv.set(Inv::Main, slot, Some(st));
        }
    }
    if let Some(title) = title {
        let author = s.identity.display_name.clone();
        let xuid = s.identity.xuid.clone();
        apply(s, shared, slot, Edit::Sign { title, author, xuid });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn v(x: &[&str]) -> Vec<String> {
        x.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn long_japanese_page_kept() {
        // 12/13 までは 256 バイトで切っていた（あ 85 字まで）
        let t = "あ".repeat(300);
        assert_eq!(edited(vec![], &Edit::Replace(0, t.clone())), Some(vec![t]));
        assert_eq!(page_nbt(&"あ".repeat(100)), {
            let mut c = Compound::new();
            c.insert("photoname", Value::String(String::new()));
            c.insert("text", Value::String("あ".repeat(100)));
            Value::Compound(c)
        });
    }

    #[test]
    fn add_past_end_keeps_text() {
        // BDS 1.26.70.3: [p0] に add 1 p1 → [p0 p1]・add 5 p5 → [p0 空 空 空 空 p5]・空の本に add 0 x → [x]
        assert_eq!(edited(v(&["p0"]), &Edit::Add(1, "p1".into())), Some(v(&["p0", "p1"])));
        assert_eq!(edited(v(&["p0"]), &Edit::Add(5, "p5".into())), Some(v(&["p0", "", "", "", "", "p5"])));
        assert_eq!(edited(vec![], &Edit::Add(0, "x".into())), Some(v(&["x"])));
        assert_eq!(edited(v(&["p0", "p1"]), &Edit::Add(1, "ins".into())), Some(v(&["p0", "ins", "p1"])));
    }

    #[test]
    fn page_limits() {
        assert_eq!(edited(vec![], &Edit::Replace(50, "x".into())), None);
        assert_eq!(edited(vec![], &Edit::Replace(49, "x".into())).map(|p| p.len()), Some(50));
        assert_eq!(edited(vec![String::new(); 50], &Edit::Add(10, "x".into())), None);
        assert_eq!(edited(v(&["p0"]), &Edit::Delete(3)), None);
        assert_eq!(edited(v(&["p0"]), &Edit::Swap(0, 4)), None);
        assert_eq!(edited(v(&["p0", "p1"]), &Edit::Swap(0, 1)), Some(v(&["p1", "p0"])));
    }

    #[test]
    fn read_rejects_over_768() {
        let mk = |t: &str| {
            let mut w = crate::proto::io::Writer::new();
            w.vari32(0).varu32(0).vari32(0).string(t).string("");
            w.into_inner()
        };
        for (t, ok) in [("a".repeat(768), true), ("a".repeat(769), false), ("あ".repeat(768), true)] {
            let b = mk(&t);
            let mut r = crate::proto::io::Reader::new(&b);
            assert_eq!(read(&mut r).unwrap().1.is_some(), ok);
        }
    }
}
