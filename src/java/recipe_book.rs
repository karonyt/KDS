//! Java のレシピ本（I9）。
//! 入ったときに作業台のレシピ（統合版の表・craft.rs と同じ並び）を RECIPE_BOOK_ADD で全部見せる。番号 = craft::book の何番目か。
//! 本で選ぶと PLACE_RECIPE が来るので、持ち物から材料を並び（2×2 か作業台の 3×3）へ移す。足りなければ PLACE_GHOST_RECIPE で薄く見せる。
//! 出来上がりは今までどおり並びから craft::find で決まる（ここで作るのではない）。

use crate::game::inventory::Inv;
use crate::game::items::{Descriptor, Recipe, Stack, Tables};
use crate::game::session::{Session, Shared};

use super::codec::W;
use super::data::JavaData;

/// 材料 1 つに当たる Java の物の番号（空なら空。表せなければ None）
fn ids(t: &Tables, data: &'static JavaData, d: &Descriptor) -> Option<Vec<u32>> {
    match d {
        Descriptor::Any => Some(vec![]),
        Descriptor::Item { name, meta } => {
            let n = super::craft::base(name);
            let id = data.item_of(n, meta.unwrap_or(0)).or_else(|| data.item_of(n, 0))?;
            Some(vec![id])
        }
        Descriptor::Tag(tag) => {
            let names: &[&str] = match tag.as_str() {
                "minecraft:mushrooms_for_stew" => &["minecraft:red_mushroom", "minecraft:brown_mushroom"],
                "minecraft:metal_nuggets" => &["minecraft:iron_nugget", "minecraft:gold_nugget", "minecraft:copper_nugget"],
                _ => &[],
            };
            let v: Vec<u32> = if names.is_empty() { super::craft::tag_items(data, tag).to_vec() } else { names.iter().filter_map(|n| data.item_of(n, 0)).collect() };
            let _ = t;
            (!v.is_empty()).then_some(v)
        }
        Descriptor::Other => None,
    }
}

/// SlotDisplay: 空（0）・item（4）・composite（10）
fn slot(w: &mut W, v: &[u32]) {
    match v {
        [] => {
            w.varint(0);
        }
        [one] => {
            w.varint(4).varint(*one as i32);
        }
        many => {
            w.varint(10).varint(many.len() as i32);
            for &i in many {
                w.varint(4).varint(i as i32);
            }
        }
    }
}

/// Java に見せるレシピ 1 つ（材料の並び・出来上がり (番号, 数)）
struct Disp {
    shape: Option<(u32, u32)>,
    cells: Vec<Vec<u32>>,
    out: (u32, u8),
}

fn disp(t: &Tables, data: &'static JavaData, r: &Recipe) -> Option<Disp> {
    let o = r.outputs.first()?;
    let out = data.item_of(t.name(o.id), o.meta).or_else(|| data.item_of(t.name(o.id), 0))?;
    let mut cells = vec![];
    match r.shape {
        Some((w, h)) => {
            if (w * h) as usize != r.inputs.len() {
                return None;
            }
            for (d, _) in &r.inputs {
                cells.push(ids(t, data, d)?);
            }
        }
        None => {
            for (d, c) in &r.inputs {
                if matches!(d, Descriptor::Any) {
                    continue;
                }
                let v = ids(t, data, d)?;
                for _ in 0..(*c).max(1) {
                    cells.push(v.clone());
                }
            }
            if cells.is_empty() || cells.len() > 9 {
                return None;
            }
        }
    }
    Some(Disp { shape: r.shape, cells, out: (out, o.count.max(1)) })
}

/// RecipeDisplay（crafting_shapeless 0 / crafting_shaped 1）
fn write_display(w: &mut W, data: &'static JavaData, d: &Disp) {
    match d.shape {
        Some((sw, sh)) => {
            w.varint(1).varint(sw as i32).varint(sh as i32);
        }
        None => {
            w.varint(0);
        }
    }
    w.varint(d.cells.len() as i32);
    for c in &d.cells {
        slot(w, c);
    }
    // 出来上がり: item_stack（5）= ItemStackTemplate（番号・数・足す部品 0・消す部品 0）
    w.varint(5).varint(d.out.0 as i32).varint(d.out.1 as i32).varint(0).varint(0);
    // 作る場所: 作業台
    slot(w, &data.item_of("minecraft:crafting_table", 0).into_iter().collect::<Vec<_>>());
}

/// 入ったときに送る RECIPE_BOOK_ADD（作業台のレシピ全部・置き換え）
pub(crate) fn add_packet(data: &'static JavaData, shared: &Shared) -> W {
    let t = &shared.tables;
    let mut list = vec![];
    for (i, nid) in super::craft::book(t).iter().enumerate() {
        let Some(r) = t.recipes.get(nid) else { continue };
        if let Some(d) = disp(t, data, r) {
            let equip = t.info(r.outputs[0].id).is_some_and(|x| x.durability > 0);
            list.push((i, d, equip));
        }
    }
    let mut w = W::packet(data.pid("play", "clientbound", "CLIENTBOUND_RECIPE_BOOK_ADD"));
    w.varint(list.len() as i32);
    for (i, d, equip) in &list {
        w.varint(*i as i32);
        write_display(&mut w, data, d);
        // 組（なし）・分類（道具 2 / その他 3）
        w.varint(0).varint(if *equip { 2 } else { 3 });
        // 作れるかの判定に使う材料（空きは入れない）: IDSet = 数 + 1 と番号
        w.bool(true);
        let req: Vec<&Vec<u32>> = d.cells.iter().filter(|c| !c.is_empty()).collect();
        w.varint(req.len() as i32);
        for c in req {
            w.varint(c.len() as i32 + 1);
            for &x in c {
                w.varint(x as i32);
            }
        }
        w.u8(0);
    }
    w.bool(true);
    eprintln!("java: レシピ本 {} 件", list.len());
    w
}

fn grid_ui(gw: usize, i: usize) -> usize {
    if gw == 2 { 28 + i } else { 32 + i }
}

/// 本で選んだレシピを並びへ置く。置けなければ薄く見せる PLACE_GHOST_RECIPE を返す
pub(crate) fn place(s: &mut Session, shared: &Shared, data: &'static JavaData, gw: usize, win: i32, id: i32, all: bool) -> Option<W> {
    let t = &shared.tables;
    let nid = *super::craft::book(t).get(usize::try_from(id).ok()?)?;
    let r = t.recipes.get(&nid)?;
    // 並びの何番に何を置くか
    let mut want: Vec<(usize, &Descriptor)> = vec![];
    match r.shape {
        Some((w, h)) => {
            let (w, h) = (w as usize, h as usize);
            if w > gw || h > gw || w * h != r.inputs.len() {
                return None;
            }
            for y in 0..h {
                for x in 0..w {
                    let d = &r.inputs[y * w + x].0;
                    if !matches!(d, Descriptor::Any) {
                        want.push((y * gw + x, d));
                    }
                }
            }
        }
        None => {
            for (d, c) in &r.inputs {
                if !matches!(d, Descriptor::Any) {
                    for _ in 0..(*c).max(1) {
                        want.push((want.len(), d));
                    }
                }
            }
            if want.len() > gw * gw {
                return None;
            }
        }
    }
    // 並びの物をいったん持ち物へ戻す（Java と同じ。入らなければやめる）
    for i in 0..gw * gw {
        if let Some(st) = s.inv.get(Inv::Ui, grid_ui(gw, i)).cloned() {
            let (rest, _) = s.inv.add(st, t);
            s.inv.set(Inv::Ui, grid_ui(gw, i), rest);
        }
    }
    if (0..gw * gw).any(|i| s.inv.get(Inv::Ui, grid_ui(gw, i)).is_some()) {
        return None;
    }
    // 持ち物の写しから 1 回分ずつ取る（全部取れた回だけ本物へ）
    let mut main: Vec<Option<Stack>> = (0..36).map(|i| s.inv.get(Inv::Main, i).cloned()).collect();
    let mut grid: Vec<Option<Stack>> = vec![None; gw * gw];
    let rounds = if all { 64 } else { 1 };
    let mut done = 0;
    'round: for _ in 0..rounds {
        let (mut m2, mut g2) = (main.clone(), grid.clone());
        for &(at, d) in &want {
            // 並びにもう置いた物と同じ物を先に（混ぜない）
            let pick = (0..36).find(|&i| m2[i].as_ref().is_some_and(|x| g2[at].as_ref().is_none_or(|g| g.same_kind(x)) && super::craft::fits(t, data, d, Some(x))));
            let Some(i) = pick else { break 'round };
            let x = m2[i].as_mut().unwrap();
            let mut one = x.clone();
            one.count = 1;
            x.count -= 1;
            if x.count == 0 {
                m2[i] = None;
            }
            match &mut g2[at] {
                Some(g) => {
                    if g.count as u32 + 1 > t.max_count(g.id).max(1) as u32 {
                        break 'round;
                    }
                    g.count += 1;
                }
                None => g2[at] = Some(one),
            }
        }
        main = m2;
        grid = g2;
        done += 1;
    }
    if done == 0 {
        let d = disp(t, data, r)?;
        let mut w = W::packet(data.pid("play", "clientbound", "CLIENTBOUND_PLACE_GHOST_RECIPE"));
        w.varint(win);
        write_display(&mut w, data, &d);
        return Some(w);
    }
    for (i, st) in main.into_iter().enumerate() {
        let same = match (&st, s.inv.get(Inv::Main, i)) {
            (Some(a), Some(b)) => a.count == b.count && a.same_kind(b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            s.inv.set(Inv::Main, i, st);
        }
    }
    for (i, st) in grid.into_iter().enumerate() {
        s.inv.set(Inv::Ui, grid_ui(gw, i), st);
    }
    None
}
