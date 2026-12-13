//! 本と羽ペンに書く・署名して記入済みの本にする（統合版の BookEdit・Java の EDIT_BOOK）。
//!
//! 中身は統合版の形で持ち物の NBT に入れる: pages = [{text, photoname}]、署名すると minecraft:written_book になり
//! title・author・generation 0・xuid が付く。決まりは dragonfly の handler_book_edit.go（50 ページ・1 ページ 256 バイトまで）。
use super::inventory::{self as inv, Inv};
use super::items::Stack;
use super::session::{Session, Shared};
use crate::proto::nbt::{Compound, Value};

pub const MAX_PAGES: usize = 50;
const MAX_TEXT: usize = 256;

/// BookEdit の中身
pub enum Edit {
    Replace(usize, String),
    Add(usize, String),
    Delete(usize),
    Swap(usize, usize),
    Sign { title: String, author: String, xuid: String },
}

pub fn read(r: &mut crate::proto::io::Reader) -> crate::proto::io::Result<(usize, Edit)> {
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
    Ok((slot, e))
}

fn page_nbt(text: &str) -> Value {
    let mut c = Compound::new();
    c.insert("photoname", Value::String(String::new()));
    c.insert("text", Value::String(cut(text)));
    Value::Compound(c)
}

fn cut(s: &str) -> String {
    let mut out = String::new();
    for ch in s.chars() {
        if out.len() + ch.len_utf8() > MAX_TEXT {
            break;
        }
        out.push(ch);
    }
    out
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
            if *i >= ps.len() {
                while ps.len() <= *i {
                    ps.push(String::new());
                }
            } else {
                ps.insert(*i, t.clone());
            }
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
    tag.insert("title", Value::String(title.chars().take(32).collect()));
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
    #[test]
    fn cut_bytes() {
        assert_eq!(cut(&"あ".repeat(100)).len(), 255);
        assert_eq!(cut("abc"), "abc");
    }
}
