//! クリエイティブの一覧（CreativeContent）を BDS と同じ並べ方で作り直す・バニラの CraftingData の番号を付け替える。
//!
//! BDS 1.26.66 で確かめた並べ方:
//! - バニラのグループはそのまま（番号が変わったバニラのアイテムは付け替える）。
//! - item_catalog/crafting_item_catalog.json のグループは、同じ category のバニラのグループの後ろへ、カタログの順で。
//!   見つからない名前は飛ばす（空のグループも残す。アイコンは空）。
//! - menu_category.group がバニラのグループと同じなら、そのグループの後ろへ登録順で足す。
//! - 独自のスポーンエッグは mobEgg のグループの後ろへ、番号の大きい順。
//! - 残り（category が none でないもの）は最後に新しいグループを作って入れる（ブロック→アイテム）。
//!   この中の並びは BDS ではハッシュの順に見え、同じにはできない（PLAN.md「アドオン」に違いとして書いた）。

use super::addon::{parse_json, Pack};
use super::addon_blocks::Block;
use super::addon_items::{menu_category_number, set_category, Registry};
use crate::proto::io::{Reader, Result, Writer};
use std::collections::{HashMap, HashSet};

/// 1 つのアイテム（Item の形: varint 番号・u16 数・varu32 meta・varint ブロック・byte_slice 追加）
#[derive(Clone)]
struct It {
    id: i32,
    count: u16,
    meta: u32,
    brid: i32,
    extra: Vec<u8>,
}

fn read_it(r: &mut Reader) -> Result<It> {
    Ok(It { id: r.vari32()?, count: r.u16()?, meta: r.varu32()?, brid: r.vari32()?, extra: r.byte_slice()?.to_vec() })
}

fn write_it(w: &mut Writer, i: &It) {
    w.vari32(i.id).u16(i.count).varu32(i.meta).vari32(i.brid).byte_slice(&i.extra);
}

/// NBT の無いアイテムの追加データ（長さ 0・置ける/壊せるの一覧 0）
fn plain(id: i32, brid: i32) -> It {
    let extra = if id == 0 { vec![] } else { vec![0, 0, 0, 0, 0, 0, 0, 0, 0, 0] };
    It { id, count: if id == 0 { 0 } else { 1 }, meta: 0, brid, extra }
}

fn cat_number(name: &str) -> Option<u8> {
    Some(match name {
        "construction" => 1,
        "nature" => 2,
        "equipment" => 3,
        "items" => 4,
        _ => return None,
    })
}

struct Group {
    cat: u8,
    name: String,
    icon: It,
    items: Vec<It>,
}

/// CreativeContent の中身を作る。アイテムの creative_category もここで決めて ItemRegistry に入れる。
pub fn build(packs: &[Pack], reg: &mut Registry, blocks: &[Block], block_hash: &dyn Fn(&str) -> i32) -> Vec<u8> {
    let body = &crate::data::vanilla().bds[&145];
    let mut r = Reader::new(body);
    let mut groups: Vec<Group> = vec![];
    let mut seen_ids: HashSet<String> = HashSet::new();
    let remap = |id: i32| reg.remap.get(&(id as i16)).map(|x| *x as i32).unwrap_or(id);
    let res = (|| -> Result<()> {
        let ng = r.varu32()?;
        for _ in 0..ng {
            let cat = r.u8()?;
            let name = r.string()?;
            let mut icon = read_it(&mut r)?;
            icon.id = remap(icon.id);
            groups.push(Group { cat, name, icon, items: vec![] });
        }
        let n = r.varu32()?;
        for _ in 0..n {
            r.varu32()?;
            let mut it = read_it(&mut r)?;
            it.id = remap(it.id);
            let g = r.varu32()? as usize;
            if let Some(g) = groups.get_mut(g) {
                g.items.push(it);
            }
        }
        Ok(())
    })();
    if let Err(e) = res {
        eprintln!("アドオン: バニラのクリエイティブの一覧を読めない: {e}");
    }
    let id_of = |n: &str| reg.ids.get(n).copied();
    let bnames: HashMap<&str, &Block> = blocks.iter().map(|b| (b.name.as_str(), b)).collect();
    let stack_of = |n: &str| -> Option<It> {
        let id = id_of(n)? as i32;
        Some(plain(id, if bnames.contains_key(n) { block_hash(n) } else { 0 }))
    };
    // 1) カタログ（上のパックから。同じ名前のグループは最初のもの）
    // バニラのグループに入っているもの（上書きされたバンドルなど）は、そのグループの category になり、足さない
    let id_name: HashMap<i32, &str> = reg.items.iter().map(|e| (e.runtime_id as i32, e.name.as_str())).collect();
    let mut placed: HashSet<String> = HashSet::new();
    let mut cat_of: HashMap<String, i32> = HashMap::new();
    for g in &groups {
        for it in &g.items {
            if let Some(n) = id_name.get(&it.id) {
                if reg.props.contains_key(*n) && placed.insert(n.to_string()) {
                    cat_of.insert(n.to_string(), g.cat as i32);
                }
            }
        }
    }
    drop(id_name);
    let mut new_groups: Vec<Group> = vec![];
    for p in packs {
        let Some(j) = std::fs::read(p.dir.join("item_catalog/crafting_item_catalog.json")).ok().and_then(|b| parse_json(&b)) else { continue };
        for c in j["minecraft:crafting_items_catalog"]["categories"].as_array().into_iter().flatten() {
            let Some(cat) = cat_number(c["category_name"].as_str().unwrap_or("")) else { continue };
            for g in c["groups"].as_array().into_iter().flatten() {
                let gid = &g["group_identifier"];
                let name = gid["name"].as_str().unwrap_or("").to_string();
                let icon = gid["icon"].as_str().and_then(&stack_of).unwrap_or_else(|| plain(0, 0));
                let mut items = vec![];
                for n in g["items"].as_array().into_iter().flatten().filter_map(|x| x.as_str()) {
                    let n = if n.contains(':') { n.to_string() } else { format!("minecraft:{n}") };
                    if placed.contains(&n) {
                        continue;
                    }
                    if let Some(st) = stack_of(&n) {
                        placed.insert(n.clone());
                        cat_of.insert(n, cat as i32);
                        items.push(st);
                    }
                }
                if !seen_ids.insert(format!("{cat}|{name}")) && !name.is_empty() {
                    continue;
                }
                new_groups.push(Group { cat, name, icon, items });
            }
        }
    }
    // カタログのグループを、同じ category のバニラのグループの後ろへ
    for g in new_groups {
        let at = groups.iter().rposition(|x| x.cat <= g.cat).map(|i| i + 1).unwrap_or(groups.len());
        groups.insert(at, g);
    }
    // 2) menu_category（ブロック→アイテム）
    let group_index = |groups: &Vec<Group>, name: &str| -> Option<usize> {
        let short = name.strip_prefix("minecraft:").unwrap_or(name);
        groups.iter().position(|g| !g.name.is_empty() && (g.name == name || g.name == short))
    };
    let mut tail: Vec<Group> = vec![];
    let put = |groups: &mut Vec<Group>, tail: &mut Vec<Group>, cat: u8, group: &str, st: It| {
        if !group.is_empty() {
            if let Some(i) = group_index(groups, group) {
                groups[i].items.push(st);
                return;
            }
        }
        let tname = group.strip_prefix("minecraft:").unwrap_or(group).to_string();
        let tname = if group.starts_with("minecraft:") { tname } else { group.to_string() };
        match tail.iter_mut().find(|g| g.cat == cat && g.name == tname) {
            Some(g) => g.items.push(st),
            None => tail.push(Group { cat, name: tname, icon: plain(0, 0), items: vec![st] }),
        }
    };
    let mut blist: Vec<&Block> = blocks.iter().collect();
    blist.sort_by_key(|b| -b.id);
    for b in blist {
        if placed.contains(&b.name) {
            continue;
        }
        let Some(cat) = cat_number(&b.category) else { continue };
        if let Some(st) = stack_of(&b.name) {
            put(&mut groups, &mut tail, cat, &b.group, st);
        }
    }
    let pos: HashMap<String, usize> = reg.items.iter().enumerate().map(|(i, e)| (e.name.clone(), i)).collect();
    let custom: HashSet<&String> = reg.custom.iter().collect();
    let mut cats: Vec<(usize, i32)> = vec![];
    for n in &reg.custom {
        let Some(p) = reg.props.get(n) else { continue };
        let num = cat_of.get(n).copied().unwrap_or_else(|| menu_category_number(p));
        if let Some(&i) = pos.get(n) {
            cats.push((i, num));
        }
        if placed.contains(n) {
            continue;
        }
        // 古い版で menu_category の無いもの（creative_category 4）も「アイテム」に並ぶ
        let Some(cat) = p.category.as_deref().and_then(cat_number).or((num == 4).then_some(4)) else { continue };
        if let Some(st) = stack_of(&n) {
            put(&mut groups, &mut tail, cat, &p.group, st);
        }
    }
    // バニラのアイテムを上書きしたもの（固定の番号のもの）も creative_category を入れる
    for (i, e) in reg.items.iter().enumerate() {
        if let Some(p) = reg.props.get(&e.name) {
            if !custom.contains(&e.name) {
                cats.push((i, cat_of.get(&e.name).copied().unwrap_or_else(|| menu_category_number(p))));
            }
        }
    }
    drop(custom);
    for (i, num) in cats {
        set_category(&mut reg.items[i], num);
    }
    // 3) スポーンエッグ
    if let Some(i) = groups.iter().position(|g| g.name == "itemGroup.name.mobEgg") {
        for n in reg.eggs.iter().rev() {
            if let Some(st) = stack_of(n) {
                groups[i].items.push(st);
            }
        }
    }
    groups.extend(tail);
    // 書く
    let mut w = Writer::new();
    w.varu32(groups.len() as u32);
    for g in &groups {
        w.u8(g.cat).string(&g.name);
        write_it(&mut w, &g.icon);
    }
    let total: usize = groups.iter().map(|g| g.items.len()).sum();
    w.varu32(total as u32);
    let mut cid = 1u32;
    for (gi, g) in groups.iter().enumerate() {
        for it in &g.items {
            w.varu32(cid);
            write_it(&mut w, it);
            w.varu32(gi as u32);
            cid += 1;
        }
    }
    w.into_inner()
}

// ---- CraftingData（gophertunnel v1.63 の recipe.go と同じ並び） ----

fn copy_str(r: &mut Reader, w: &mut Writer) -> Result<()> {
    let s = r.string()?;
    w.string(&s);
    Ok(())
}

fn copy_vari(r: &mut Reader, w: &mut Writer) -> Result<i32> {
    let v = r.vari32()?;
    w.vari32(v);
    Ok(v)
}

fn copy_varu(r: &mut Reader, w: &mut Writer) -> Result<u32> {
    let v = r.varu32()?;
    w.varu32(v);
    Ok(v)
}

fn copy_desc(r: &mut Reader, w: &mut Writer) -> Result<()> {
    let variant = copy_varu(r, w)?;
    if variant == 0 {
        copy_vari(r, w)?;
    } else {
        let name = r.string()?;
        w.string(&name);
        match name.as_str() {
            "name" => {
                copy_str(r, w)?;
                copy_vari(r, w)?;
            }
            "molang" => {
                copy_str(r, w)?;
                let v = r.i16()?;
                w.i16(v);
            }
            "item_tag" => {
                copy_str(r, w)?;
                copy_vari(r, w)?;
            }
            _ => return Err(crate::proto::io::DecodeError("item descriptor".into())),
        }
    }
    copy_vari(r, w)?;
    Ok(())
}

fn copy_item(r: &mut Reader, w: &mut Writer, m: &HashMap<i16, i16>) -> Result<()> {
    let mut it = read_it(r)?;
    if let Some(n) = m.get(&(it.id as i16)) {
        it.id = *n as i32;
    }
    write_it(w, &it);
    Ok(())
}

fn copy_uuid(r: &mut Reader, w: &mut Writer) -> Result<()> {
    let u = r.uuid()?;
    w.uuid(u);
    Ok(())
}

fn copy_unlock(r: &mut Reader, w: &mut Writer) -> Result<()> {
    let present = r.bool()?;
    w.bool(present);
    if present {
        let ctx = copy_vari(r, w)?;
        let _ = ctx;
        let has = r.bool()?;
        w.bool(has);
        if has {
            let n = copy_varu(r, w)?;
            for _ in 0..n {
                copy_desc(r, w)?;
            }
        }
    }
    Ok(())
}

fn copy_list(r: &mut Reader, w: &mut Writer, mut f: impl FnMut(&mut Reader, &mut Writer) -> Result<()>) -> Result<()> {
    let n = copy_varu(r, w)?;
    for _ in 0..n {
        f(r, w)?;
    }
    Ok(())
}

/// 形あり・形なしの一覧で、identifier が drop にあるものを外し、add_* を後ろに足す（残りはそのまま写す）
/// CraftingData の中身に、パックのレシピを足す（同じ identifier・同じ入力のバニラのものは外す）。
/// 並び: 形あり・形なし・multi・user_data_shapeless・shapeless_chemistry・shaped_chemistry・smithing_transform・smithing_trim・
/// potion・potion_container・material_reducer・clear
pub fn splice_recipes(body: &[u8], add: &super::addon_recipes::Add) -> Result<Vec<u8>> {
    let none = HashMap::new();
    let drop = &add.replace;
    let mut r = Reader::new(body);
    let mut w = Writer::new();
    // 1 件を写し、残すなら true
    let list = |r: &mut Reader, w: &mut Writer, extra: &[Vec<u8>], one: &dyn Fn(&mut Reader, &mut Writer) -> Result<bool>| -> Result<()> {
        let n = r.varu32()?;
        let mut kept = vec![];
        for _ in 0..n {
            let mut ow = Writer::new();
            if one(r, &mut ow)? {
                kept.push(ow.into_inner());
            }
        }
        w.varu32((kept.len() + extra.len()) as u32);
        for e in kept.iter().chain(extra.iter()) {
            w.bytes(e);
        }
        Ok(())
    };
    let named = |ow: &Writer| -> Result<bool> { Ok(!drop.contains(&Reader::new(&ow.buf).string()?)) };
    list(&mut r, &mut w, &add.shaped, &|r, ow| {
        copy_shaped(r, ow, &none)?;
        named(ow)
    })?;
    list(&mut r, &mut w, &add.shapeless, &|r, ow| {
        copy_shapeless(r, ow, &none)?;
        named(ow)
    })?;
    list(&mut r, &mut w, &[], &|r, ow| {
        copy_uuid(r, ow)?;
        copy_varu(r, ow)?;
        Ok(true)
    })?;
    for k in 0..3 {
        list(&mut r, &mut w, &[], &|r, ow| {
            if k == 2 { copy_shaped(r, ow, &none)? } else { copy_shapeless(r, ow, &none)? }
            Ok(true)
        })?;
    }
    for trim in [false, true] {
        list(&mut r, &mut w, if trim { &add.trim } else { &add.transform }, &|r, ow| {
            copy_str(r, ow)?;
            copy_desc(r, ow)?;
            copy_desc(r, ow)?;
            copy_desc(r, ow)?;
            if !trim {
                copy_item(r, ow, &none)?;
            }
            copy_str(r, ow)?;
            copy_varu(r, ow)?;
            named(ow)
        })?;
    }
    let pot: Vec<Vec<u8>> = add
        .potion
        .iter()
        .map(|p| {
            let mut x = Writer::new();
            p.iter().for_each(|v| {
                x.vari32(*v);
            });
            x.into_inner()
        })
        .collect();
    list(&mut r, &mut w, &pot, &|r, ow| {
        let mut v = [0i32; 6];
        for x in v.iter_mut() {
            *x = r.vari32()?;
            ow.vari32(*x);
        }
        Ok(!add.potion.iter().any(|p| p[0] == v[0] && p[1] == v[1] && p[2] == v[2] && p[3] == v[3]))
    })?;
    let cont: Vec<Vec<u8>> = add
        .container
        .iter()
        .map(|p| {
            let mut x = Writer::new();
            p.iter().for_each(|v| {
                x.vari32(*v);
            });
            x.into_inner()
        })
        .collect();
    list(&mut r, &mut w, &cont, &|r, ow| {
        let mut v = [0i32; 3];
        for x in v.iter_mut() {
            *x = r.vari32()?;
            ow.vari32(*x);
        }
        Ok(!add.container.iter().any(|p| p[0] == v[0] && p[1] == v[1]))
    })?;
    w.bytes(r.rest());
    Ok(w.into_inner())
}

fn copy_shapeless(r: &mut Reader, w: &mut Writer, m: &HashMap<i16, i16>) -> Result<()> {
    copy_str(r, w)?;
    copy_list(r, w, copy_desc)?;
    copy_list(r, w, |r, w| copy_item(r, w, m))?;
    copy_uuid(r, w)?;
    copy_str(r, w)?;
    copy_vari(r, w)?;
    copy_unlock(r, w)?;
    copy_varu(r, w)?;
    Ok(())
}

fn copy_shaped(r: &mut Reader, w: &mut Writer, m: &HashMap<i16, i16>) -> Result<()> {
    copy_str(r, w)?;
    copy_vari(r, w)?;
    copy_vari(r, w)?;
    copy_list(r, w, copy_desc)?;
    copy_list(r, w, |r, w| copy_item(r, w, m))?;
    copy_uuid(r, w)?;
    copy_str(r, w)?;
    copy_vari(r, w)?;
    let b = r.bool()?;
    w.bool(b);
    copy_unlock(r, w)?;
    copy_varu(r, w)?;
    Ok(())
}

fn remap_body(body: &[u8], m: &HashMap<i16, i16>) -> Result<Vec<u8>> {
    let mut r = Reader::new(body);
    let mut w = Writer::new();
    let rid = |x: i32| m.get(&(x as i16)).map(|n| *n as i32).unwrap_or(x);
    let shapeless = |r: &mut Reader, w: &mut Writer| -> Result<()> {
        copy_str(r, w)?;
        copy_list(r, w, copy_desc)?;
        copy_list(r, w, |r, w| copy_item(r, w, m))?;
        copy_uuid(r, w)?;
        copy_str(r, w)?;
        copy_vari(r, w)?;
        copy_unlock(r, w)?;
        copy_varu(r, w)?;
        Ok(())
    };
    let shaped = |r: &mut Reader, w: &mut Writer| -> Result<()> {
        copy_str(r, w)?;
        copy_vari(r, w)?;
        copy_vari(r, w)?;
        copy_list(r, w, copy_desc)?;
        copy_list(r, w, |r, w| copy_item(r, w, m))?;
        copy_uuid(r, w)?;
        copy_str(r, w)?;
        copy_vari(r, w)?;
        let b = r.bool()?;
        w.bool(b);
        copy_unlock(r, w)?;
        copy_varu(r, w)?;
        Ok(())
    };
    copy_list(&mut r, &mut w, shaped)?;
    copy_list(&mut r, &mut w, shapeless)?;
    copy_list(&mut r, &mut w, |r, w| {
        copy_uuid(r, w)?;
        copy_varu(r, w)?;
        Ok(())
    })?;
    copy_list(&mut r, &mut w, shapeless)?; // user data shapeless
    copy_list(&mut r, &mut w, shapeless)?; // shapeless chemistry
    copy_list(&mut r, &mut w, shaped)?; // shaped chemistry
    copy_list(&mut r, &mut w, |r, w| {
        copy_str(r, w)?;
        copy_desc(r, w)?;
        copy_desc(r, w)?;
        copy_desc(r, w)?;
        copy_item(r, w, m)?;
        copy_str(r, w)?;
        copy_varu(r, w)?;
        Ok(())
    })?;
    copy_list(&mut r, &mut w, |r, w| {
        copy_str(r, w)?;
        copy_desc(r, w)?;
        copy_desc(r, w)?;
        copy_desc(r, w)?;
        copy_str(r, w)?;
        copy_varu(r, w)?;
        Ok(())
    })?;
    // potion: 入力・meta・材料・meta・出力・meta
    copy_list(&mut r, &mut w, |r, w| {
        for k in 0..6 {
            let v = r.vari32()?;
            w.vari32(if k % 2 == 0 { rid(v) } else { v });
        }
        Ok(())
    })?;
    copy_list(&mut r, &mut w, |r, w| {
        for _ in 0..3 {
            let v = r.vari32()?;
            w.vari32(rid(v));
        }
        Ok(())
    })?;
    copy_list(&mut r, &mut w, |r, w| {
        let mix = r.vari32()?;
        let (id, meta) = (mix >> 16, mix & 0xffff);
        w.vari32((rid(id) << 16) | meta);
        copy_list(r, w, |r, w| {
            let v = r.vari32()?;
            w.vari32(rid(v));
            copy_vari(r, w)?;
            Ok(())
        })
    })?;
    let clear = r.bool()?;
    w.bool(clear);
    if r.remaining() != 0 {
        return Err(crate::proto::io::DecodeError("CraftingData の後ろが余る".into()));
    }
    Ok(w.into_inner())
}

/// バニラの CraftingData の番号を付け替える（変わるものが無ければ None ＝ BDS のものをそのまま）
pub fn remap_crafting(m: &HashMap<i16, i16>) -> Option<Vec<u8>> {
    if m.is_empty() {
        return None;
    }
    match remap_body(&crate::data::vanilla().bds[&52], m) {
        Ok(b) => Some(b),
        Err(e) => {
            eprintln!("アドオン: CraftingData を読めない（BDS のものをそのまま送る）: {e}");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn crafting_roundtrip() {
        // 付け替えなしで読んで書けば、BDS のものと同じになる
        let body = &crate::data::vanilla().bds[&52];
        let mut m = std::collections::HashMap::new();
        m.insert(-30000i16, -30001i16);
        let out = super::remap_body(body, &m).expect("CraftingData");
        assert_eq!(&out[..], &body[..]);
    }
}
