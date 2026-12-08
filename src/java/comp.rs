//! Java の物の部品（data component）: 統合版の物の NBT（ench・display.Name・Damage）→ 26.3 の部品。
//! 番号は 26.3 の jar の DataComponents の登録順（data_component_type）: damage 3・custom_name 6・lore 11・enchantments 13・stored_enchantments 45・map_id 48（maps.rs）・
//! writable_book_content 56・written_book_content 57。
//! 名前・Lore（装備の数値・料理の品質など、アドオンが display.Lore に書くもの）は § の色と %キーを textc.rs で直す。
//! 本: 統合版の pages（{text, photoname}）・title・author・generation → Java の本の中身（本と羽ペンは文字のまま、署名した本は文字の部品）。
//! 同じ部品の並びは 1 つにまとめて番号（u32。0 = 部品なし）で持つ（Java の物の値 (番号, 数, 部品) を比べられるように）。
use super::codec::W;
use super::data::JavaData;
use crate::game::items::{Stack, Tables};
use std::collections::HashMap;
use std::sync::Mutex;

const DAMAGE: i32 = 3;
const CUSTOM_NAME: i32 = 6;
const ENCHANTMENTS: i32 = 13;
pub(crate) const LORE: i32 = 11;
const WRITABLE_BOOK: i32 = 56;
const WRITTEN_BOOK: i32 = 57;
const STORED_ENCHANTMENTS: i32 = 45;
// rpack.rs（独自アイテム）が使う
pub(crate) const MAX_STACK_SIZE: i32 = 1;
pub(crate) const MAX_DAMAGE: i32 = 2;
pub(crate) const ITEM_NAME: i32 = 9;
pub(crate) const ITEM_MODEL: i32 = 10;

#[derive(Default)]
struct Pool {
    list: Vec<Vec<u8>>,
    index: HashMap<Vec<u8>, u32>,
}

static POOL: Mutex<Option<Pool>> = Mutex::new(None);

fn intern(b: Vec<u8>) -> u32 {
    let mut g = POOL.lock().unwrap_or_else(|e| e.into_inner());
    let p = g.get_or_insert_with(Pool::default);
    if let Some(&i) = p.index.get(&b) {
        return i;
    }
    // 増えすぎたら（名前を何度も変えたなど）作り直す。古い番号は使い終わっている前提
    if p.list.len() > 100_000 {
        *p = Pool::default();
    }
    p.list.push(b.clone());
    let i = p.list.len() as u32;
    p.index.insert(b, i);
    i
}

/// 統合版の物 → 部品の番号（0 = なし）
pub(crate) fn of(data: &JavaData, t: &Tables, st: &Stack) -> u32 {
    if st.nbt.is_none() {
        return 0;
    }
    let mut n = 0;
    let mut w = W::new();
    let dmg = crate::game::enchant::damage(st);
    if dmg > 0 {
        w.varint(DAMAGE).varint(dmg);
        n += 1;
    }
    if let Some(name) = crate::game::enchant::custom_name(st) {
        w.varint(CUSTOM_NAME);
        super::textc::inline(&name).write(&mut w.0);
        n += 1;
    }
    let tag = st.nbt.as_ref();
    // Lore（Java は 256 行まで）
    if let Some(crate::proto::nbt::Value::List(_, l)) = tag.and_then(|t| t.compound("display")).and_then(|d| d.get("Lore")) {
        let lines: Vec<&str> = l.iter().filter_map(|v| if let crate::proto::nbt::Value::String(x) = v { Some(x.as_str()) } else { None }).take(256).collect();
        if !lines.is_empty() {
            w.varint(LORE).varint(lines.len() as i32);
            for x in lines {
                lore_line(x).write(&mut w.0);
            }
            n += 1;
        }
    }
    // 本の中身
    let iname = t.name(st.id);
    if iname == "minecraft:writable_book" || iname == "minecraft:written_book" {
        let pages: Vec<String> = match tag.and_then(|t| t.get("pages")) {
            Some(crate::proto::nbt::Value::List(_, l)) => l
                .iter()
                .map(|v| match v {
                    crate::proto::nbt::Value::Compound(c) => match c.get("text") {
                        Some(crate::proto::nbt::Value::String(x)) => x.clone(),
                        _ => String::new(),
                    },
                    _ => String::new(),
                })
                .take(100)
                .collect(),
            _ => vec![],
        };
        let sget = |k: &str| match tag.and_then(|t| t.get(k)) {
            Some(crate::proto::nbt::Value::String(x)) => x.clone(),
            _ => String::new(),
        };
        if iname == "minecraft:written_book" {
            // 題（Filterable<String>: 文字・絞った版なし）・書いた人・世代・ページ（Filterable<Component>）・解決済み
            let title: String = sget("title").chars().take(32).collect();
            w.varint(WRITTEN_BOOK).string(&title).bool(false).string(&sget("author"));
            w.varint(tag.and_then(|t| t.int("generation")).unwrap_or(0).clamp(0, 3) as i32);
            w.varint(pages.len() as i32);
            for p in &pages {
                super::textc::inline(p).write(&mut w.0);
                w.bool(false);
            }
            w.bool(true);
            n += 1;
        } else if !pages.is_empty() {
            w.varint(WRITABLE_BOOK).varint(pages.len() as i32);
            for p in &pages {
                let p: String = p.chars().take(1024).collect();
                w.string(&p).bool(false);
            }
            n += 1;
        }
    }
    let ench: Vec<(u32, i32)> = crate::game::enchant::list(st)
        .into_iter()
        .filter_map(|(id, lvl)| {
            let d = crate::game::enchant::def(id)?;
            Some((data.registry_index("minecraft:enchantment", &format!("minecraft:{}", d.name))?, lvl))
        })
        .collect();
    if !ench.is_empty() {
        w.varint(if t.name(st.id) == "minecraft:enchanted_book" { STORED_ENCHANTMENTS } else { ENCHANTMENTS });
        w.varint(ench.len() as i32);
        for (id, lvl) in ench {
            w.varint(id as i32).varint(lvl.max(1));
        }
        n += 1;
    }
    // 描いた地図の番号（maps.rs）
    if let Some(id) = super::maps::component(t, st) {
        w.varint(super::maps::MAP_ID_COMPONENT).varint(id);
        n += 1;
    }
    if n == 0 {
        return 0;
    }
    // DataComponentPatch: 足す数・消す数（0）のあとに、足す部品（番号・中身）
    let mut b = W::new();
    b.varint(n).varint(0);
    b.0.extend_from_slice(&w.0);
    intern(b.0)
}

/// 部品の番号（of の結果）に部品を足した番号（rpack.rs の独自アイテム: item_model・item_name など。of の部品とは重ならない）
pub(crate) fn with(idx: u32, extra_n: i32, extra: &[u8]) -> u32 {
    if extra_n == 0 {
        return idx;
    }
    let old = if idx == 0 {
        None
    } else {
        let g = POOL.lock().unwrap_or_else(|e| e.into_inner());
        g.as_ref().and_then(|p| p.list.get(idx as usize - 1)).cloned()
    };
    let (n0, body) = match &old {
        Some(b) => {
            let mut r = super::codec::R::new(b);
            let n0 = r.varint().unwrap_or(0);
            let _removed = r.varint().unwrap_or(0);
            (n0, &b[r.off..])
        }
        None => (0, &[][..]),
    };
    let mut b = W::new();
    b.varint(n0 + extra_n).varint(0);
    b.0.extend_from_slice(extra);
    b.0.extend_from_slice(body);
    intern(b.0)
}

/// Slot の部品の所（DataComponentPatch: 足す部品の数・消す部品の数・足す部品・消す部品）
pub(crate) fn write(w: &mut W, idx: u32) {
    if idx == 0 {
        w.varint(0).varint(0);
        return;
    }
    let g = POOL.lock().unwrap_or_else(|e| e.into_inner());
    match g.as_ref().and_then(|p| p.list.get(idx as usize - 1)) {
        Some(b) => {
            w.0.extend_from_slice(b);
        }
        None => {
            w.varint(0).varint(0);
        }
    }
}

// ---------------- Java から返ってきた物 → 統合版の物 ----------------
// クリエイティブの SET_CREATIVE_MODE_SLOT は物を丸ごと送り返す（26.3: ItemStack.OPTIONAL_UNTRUSTED_STREAM_CODEC。
// 部品は DataComponentPatch.DELIMITED_STREAM_CODEC = 部品ごとに長さ（varint）が前に付く）。番号と数だけで戻すと、
// 独自アイテム（item_model の付いた紙）・名前・エンチャントが消えて、サーバーの持ち物が本物の紙になる。
// 送った物（番号・部品の番号）→ 元の統合版の物を覚えておき、返ってきた部品を送った形に直して引く。

static SENT: Mutex<Option<HashMap<(i32, u32), Stack>>> = Mutex::new(None);

/// 送った物を覚える（play.rs の jitem から。部品のある物だけ）
pub(crate) fn remember(id: i32, idx: u32, st: &Stack) {
    if idx == 0 {
        return;
    }
    let mut g = SENT.lock().unwrap_or_else(|e| e.into_inner());
    let m = g.get_or_insert_with(HashMap::new);
    if m.contains_key(&(id, idx)) {
        return;
    }
    if m.len() > 50_000 {
        m.clear();
    }
    let mut s = st.clone();
    s.count = 1;
    s.stack_id = 0;
    m.insert((id, idx), s);
}

/// 返ってきた物の部品（長さ付き）を読む → (送った形に直した部品の番号, item_model)
pub(crate) fn read_untrusted(r: &mut super::codec::R) -> Option<(u32, Option<String>)> {
    let added = r.varint().ok()?;
    let removed = r.varint().ok()?;
    if !(0..=256).contains(&added) || !(0..=256).contains(&removed) {
        return None;
    }
    let mut body = W::new();
    let mut model = None;
    for _ in 0..added {
        let ty = r.varint().ok()?;
        let len = r.varint().ok()?;
        if len < 0 || r.off + len as usize > r.b.len() {
            return None;
        }
        let v = &r.b[r.off..r.off + len as usize];
        r.off += len as usize;
        if ty == ITEM_MODEL {
            let mut rr = super::codec::R::new(v);
            model = rr.string().ok();
        }
        body.varint(ty);
        body.0.extend_from_slice(v);
    }
    let mut rm = vec![];
    for _ in 0..removed {
        rm.push(r.varint().ok()?);
    }
    if added == 0 && removed == 0 {
        return Some((0, None));
    }
    let mut b = W::new();
    b.varint(added).varint(removed);
    b.0.extend_from_slice(&body.0);
    for t in rm {
        b.varint(t);
    }
    let g = POOL.lock().unwrap_or_else(|e| e.into_inner());
    let idx = g.as_ref().and_then(|p| p.index.get(&b.0).copied()).unwrap_or(0);
    Some((idx, model))
}

/// 送った物（番号・部品の番号）の元の統合版の物（数は 1）
pub(crate) fn recall(id: i32, idx: u32) -> Option<Stack> {
    if idx == 0 {
        return None;
    }
    SENT.lock().unwrap_or_else(|e| e.into_inner()).as_ref()?.get(&(id, idx)).cloned()
}

/// Lore の 1 行。ScriptAPI の setLore に RawMessage を渡すと、BDS と同じく {"rawtext":[..]}+改行 の 1 行になる
/// （統合版のクライアントは JSON を読んで翻訳する）。Java では JSON のまま・行末の改行は四角で出るので、rawtext として部品にし、行末の改行は落とす
fn lore_line(x: &str) -> super::codec::Nbt {
    let t = x.trim_end_matches(['\n', '\r']);
    if t.starts_with("{\"rawtext\"") {
        super::textc::rawtext(t)
    } else {
        super::textc::inline(t)
    }
}
