//! クラフター（1.21）: 信号が入った瞬間に、3×3 の中身から作業台のレシピを 1 回作り、前へ出す。
//! - 前に入れ物があれば入れ（入れ物の面のきまりつき）、無ければ前へ落とす。残る物（牛乳バケツ → バケツなど）も前へ。
//! - 止めた場所（disabled_slots、ビット）には物を入れない（ホッパー・手で入れる）。空の場所だけ止められる（PlayerToggleCrafterSlotRequest）。
//! - レシピ: 形あり（左右反転も）・形なし。タグ（minecraft:planks など）は中身の表を持たないので名前で見る（tag_has）。
//! - 音: できた crafter.craft、できない crafter.fail（LevelSoundEvent）。

use super::hopper::{put_into, Acc, Cont};
use super::Ctx;
use crate::game::entities::Entities;
use crate::game::items::{Descriptor, Recipe, Rng, Stack, Tables};
use crate::game::players::Outbox;
use crate::game::session::{Session, Shared};
use crate::nethernet::server::ConnId;
use crate::proto::nbt::Value;
use std::collections::HashMap;

type P = [i32; 3];

/// 向き（orientation の前半）→ 面の番号
pub fn facing(o: &str) -> u8 {
    match o.split('_').next().unwrap_or("north") {
        "down" => 0,
        "up" => 1,
        "north" => 2,
        "south" => 3,
        "west" => 4,
        "east" => 5,
        _ => 2,
    }
}

/// タグの中身（バニラの物は BDS の表、表に無い物は名前で見る）
pub fn tag_has(tag: &str, name: &str) -> bool {
    // バニラの物は BDS で測った表のタグどおり（前は名前だけで見ていて、棚キノコのシチューが作れず、石や銅のハーフブロックも木のハーフブロックに数えていた）
    if let Some(b) = crate::game::bds_items::has_tag(name, tag) {
        return b;
    }
    let n = name.strip_prefix("minecraft:").unwrap_or(name);
    let t = tag.strip_prefix("minecraft:").unwrap_or(tag);
    match t {
        "planks" => n.ends_with("_planks") || n == "planks",
        "logs" | "logs_that_burn" => n.ends_with("_log") || n.ends_with("_wood") || n.ends_with("_stem") || n.ends_with("_hyphae") || n == "log" || n == "log2",
        "wool" => n.ends_with("_wool") || n == "wool",
        "coals" => n == "coal" || n == "charcoal",
        "stone_crafting_materials" | "stone_tool_materials" => matches!(n, "cobblestone" | "blackstone" | "cobbled_deepslate"),
        "wooden_slabs" => n.ends_with("_slab") && !n.contains("stone") && !n.contains("brick"),
        "soul_fire_base_blocks" => n == "soul_sand" || n == "soul_soil",
        "iron_tier" | "is_iron" => n == "iron_ingot",
        "sand" => n == "sand" || n == "red_sand",
        "glass" => n == "glass" || n.ends_with("_glass"),
        "arrows" => n == "arrow",
        "boats" | "boat" => n.ends_with("_boat"),
        "egg" => matches!(n, "egg" | "blue_egg" | "brown_egg"),
        "metal_nuggets" => matches!(n, "iron_nugget" | "gold_nugget" | "copper_nugget"),
        "mushrooms_for_stew" => matches!(n, "brown_mushroom" | "red_mushroom"),
        _ => false,
    }
}

fn fits(d: &Descriptor, s: Option<&Stack>, t: &Tables) -> bool {
    match (d, s) {
        (Descriptor::Any, None) => true,
        (Descriptor::Any, Some(_)) | (_, None) => false,
        (Descriptor::Item { name, meta }, Some(s)) => {
            // CraftingData の名前は「名前:値」の形もある（minecraft:sand:0・minecraft:milk_bucket:0・minecraft:arrow:0 など。値は meta と同じ）
            let (name, meta) = match name.rsplit_once(':').filter(|(n, v)| n.contains(':') && v.parse::<u32>().is_ok()) {
                Some((n, v)) => (n, Some(v.parse::<u32>().unwrap())),
                None => (name.as_str(), *meta),
            };
            t.name(s.id) == name && meta.is_none_or(|m| m == s.meta || t.info(s.id).is_some_and(|i| i.durability > 0))
        }
        (Descriptor::Tag(tag), Some(s)) => tag_has(tag, t.name(s.id)),
        (Descriptor::Other, Some(_)) => false,
    }
}

fn shaped(r: &Recipe, grid: &[Option<Stack>; 9], t: &Tables) -> bool {
    let Some((w, h)) = r.shape else { return false };
    let (w, h) = (w as usize, h as usize);
    if w == 0 || h == 0 || w > 3 || h > 3 || r.inputs.len() < w * h {
        return false;
    }
    // 物の入っている範囲
    let filled: Vec<(usize, usize)> = (0..9).filter(|&i| grid[i].is_some()).map(|i| (i / 3, i % 3)).collect();
    if filled.is_empty() {
        return false;
    }
    let (r0, c0) = (filled.iter().map(|x| x.0).min().unwrap(), filled.iter().map(|x| x.1).min().unwrap());
    // レシピの形が 3×3 からはみ出す置き方は合わない（前ははみ出た欄を見ずに通していた: 右下に金の粒 1 つで 3×3 の金インゴットになり、
    // 作れない形でも吐き出していた。#1560 資源1）
    if r0 + h > 3 || c0 + w > 3 {
        return false;
    }
    for mirror in [false, true] {
        let mut ok = true;
        'g: for row in 0..3 {
            for col in 0..3 {
                let (ry, rx) = (row as isize - r0 as isize, col as isize - c0 as isize);
                let inside = ry >= 0 && rx >= 0 && (ry as usize) < h && (rx as usize) < w;
                let s = grid[row * 3 + col].as_ref();
                if !inside {
                    if s.is_some() {
                        ok = false;
                        break 'g;
                    }
                    continue;
                }
                let x = if mirror { w - 1 - rx as usize } else { rx as usize };
                if !fits(&r.inputs[ry as usize * w + x].0, s, t) {
                    ok = false;
                    break 'g;
                }
            }
        }
        if ok {
            return true;
        }
    }
    false
}

fn shapeless(r: &Recipe, grid: &[Option<Stack>; 9], t: &Tables) -> bool {
    let need: Vec<&Descriptor> = r.inputs.iter().flat_map(|(d, c)| std::iter::repeat_n(d, (*c).max(1) as usize)).filter(|d| !matches!(d, Descriptor::Any)).collect();
    let have: Vec<&Stack> = grid.iter().flatten().collect();
    if need.is_empty() || need.len() != have.len() {
        return false;
    }
    // 割り当て（9 個までなので総当たりの深さ優先）
    fn go(i: usize, need: &[&Descriptor], have: &[&Stack], used: &mut [bool], t: &Tables) -> bool {
        if i == need.len() {
            return true;
        }
        for k in 0..have.len() {
            if !used[k] && fits(need[i], Some(have[k]), t) {
                used[k] = true;
                if go(i + 1, need, have, used, t) {
                    return true;
                }
                used[k] = false;
            }
        }
        false
    }
    let mut used = vec![false; have.len()];
    go(0, &need, &have, &mut used, t)
}

/// 3×3 から作れる物（作業台のレシピ。特別なレシピも）
pub fn find(t: &Tables, grid: &[Option<Stack>; 9]) -> Option<Stack> {
    plan(t, grid).map(|x| x.0)
}

/// 3×3 から作れる物と、写し元の場所（署名した本・模様の旗。中には残さず出来上がりのあとに出す）。
/// 表のレシピに無ければ作業台の特別なレシピ（craft_special.rs。BDS の multi）も見る（BDS 1.26.70.3 のクラフターは本の写しも作る）
pub fn plan(t: &Tables, grid: &[Option<Stack>; 9]) -> Option<(Stack, Vec<usize>)> {
    if grid.iter().all(|x| x.is_none()) {
        return None;
    }
    let cells: Vec<crate::game::craft_special::Cell> =
        grid.iter().enumerate().filter_map(|(i, x)| x.clone().filter(|s| !s.is_empty()).map(|st| crate::game::craft_special::Cell { slot: i, x: i % 3, y: i / 3, st })).collect();
    let special = crate::game::craft_special::find(t, &cells);
    // 花火・花火の星は表のレシピ（paper_sulphur_*）にも当たるが、表の物は火薬 1・決まった星だけなので、並べた物から作る方を先に見る。
    // 中身は特別なレシピの方で作る（BDS 1.26.70.3 のクラフター: 紙 + 火薬 → Fireworks{Explosions:[], Flight:1} が 3 本）
    if let Ok(sp) = &special {
        if sp.kind.starts_with("firework") {
            let mut o = sp.out.clone();
            o.stack_id = 0;
            return Some((o, vec![]));
        }
    }
    let mut ids: Vec<&u32> = t.recipes.keys().collect();
    ids.sort();
    for id in ids {
        let r = &t.recipes[id];
        if r.block != "crafting_table" || r.outputs.is_empty() || r.inputs.is_empty() {
            continue;
        }
        let ok = if r.shape.is_some() { shaped(r, grid, t) } else { shapeless(r, grid, t) };
        if ok {
            let mut o = r.outputs[0].clone();
            o.stack_id = 0;
            // シュルカーボックス・バンドルの染め直し（BDS の user_data_shapeless）: 中身を引き継ぐ
            if t.user_data_recipes.contains(id) {
                crate::game::craft_special::carry_user_data(t, &cells, &mut o);
            }
            return Some((o, vec![]));
        }
    }
    match special {
        // 革の防具を染めるのは Java の作業台だけ（統合版は大釜）
        Ok(sp) if sp.kind != "armor_dye" && sp.out.count <= t.max_count(sp.out.id) => {
            let mut o = sp.out;
            o.stack_id = 0;
            if sp.kind == "book_clone" {
                // BDS 1.26.70.3 のクラフターは写しに表示名「§o§f<題>§r」を付ける（作業台では測っていない）
                if let Some(tag) = o.nbt.as_mut() {
                    let title = tag.str("title").unwrap_or("").to_string();
                    let mut disp = tag.compound("display").cloned().unwrap_or_default();
                    disp.insert("Name", Value::String(format!("§o§f{title}§r")));
                    tag.insert("display", Value::Compound(disp));
                }
            }
            Some((o, sp.keep))
        }
        _ => None,
    }
}

/// 使ったあとに残る物
fn remainder(t: &Tables, s: &Stack) -> Option<Stack> {
    let n = t.name(s.id).strip_prefix("minecraft:").unwrap_or("");
    let r = match n {
        "milk_bucket" | "water_bucket" | "lava_bucket" | "powder_snow_bucket" => "minecraft:bucket",
        "honey_bottle" | "dragon_breath" => "minecraft:glass_bottle",
        _ => return None,
    };
    t.by_name(r).map(|i| Stack { id: i.id, meta: 0, count: 1, block_rid: 0, nbt: None, stack_id: 0 })
}

/// 信号が入った
#[allow(clippy::too_many_arguments)]
pub fn craft(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, ents: &mut Entities, rng: &mut Rng, p: P) {
    let Some(c) = Ctx::new(shared) else { return };
    let t = &shared.tables;
    let rid = c.get(p);
    let face = facing(super::state::get_s(&shared.blocks, rid, "orientation").unwrap_or("north_up"));
    let mut acc = Acc::new(&c);
    let me = {
        let mut bw = shared.bw().lock().unwrap();
        acc.open(&mut bw, p)
    };
    let Some(mut me) = me else { return };
    let mut grid: [Option<Stack>; 9] = Default::default();
    for (i, g) in grid.iter_mut().enumerate() {
        *g = me.items.get(i).cloned().flatten().filter(|x| !x.is_empty());
    }
    let Some((result, keep)) = plan(t, &grid) else {
        out.broadcast(sessions, &super::sound("crafter.fail", p, -1), None);
        let mut bw = shared.bw().lock().unwrap();
        acc.close(&mut bw, sessions, out, me);
        return;
    };
    let mut outs = vec![result];
    for i in 0..9 {
        if let Some(s) = me.items[i].as_mut().filter(|x| !x.is_empty()) {
            if keep.contains(&i) {
                // 写し元（署名した本など）は作業台では残るが、クラフターは中に残さず出来上がりのあとに前へ出す（BDS 1.26.70.3）
                outs.push(Stack { count: 1, stack_id: 0, ..s.clone() });
            } else if let Some(r) = remainder(t, s) {
                outs.push(r);
            }
            s.count -= 1;
            if s.count == 0 {
                me.items[i] = None;
            }
        }
    }
    // 前へ: 入れ物があれば入れる（入りきらない分は落とす）
    let front = super::place::side(p, face);
    let dst: Option<Cont> = {
        let mut bw = shared.bw().lock().unwrap();
        acc.open(&mut bw, front)
    };
    let mut rest = vec![];
    match dst {
        Some(mut d) => {
            for o in outs {
                let mut left = o.count;
                let one = Stack { count: 1, ..o.clone() };
                while left > 0 && put_into(&mut d, super::place::opposite_face(face), &one, t) {
                    left -= 1;
                }
                if left > 0 {
                    rest.push(Stack { count: left, ..o });
                }
            }
            let mut bw = shared.bw().lock().unwrap();
            acc.close(&mut bw, sessions, out, d);
        }
        None => rest = outs,
    }
    let d = [[0.0, -1.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0], [0.0, 0.0, 1.0], [-1.0, 0.0, 0.0], [1.0, 0.0, 0.0]][face as usize];
    for o in rest {
        let pos = [p[0] as f32 + 0.5 + d[0] * 0.7, p[1] as f32 + 0.5 + d[1] * 0.7 - 0.15, p[2] as f32 + 0.5 + d[2] * 0.7];
        let v = [d[0] * 0.2 + (rng.f32() - 0.5) * 0.02, d[1] * 0.2 + 0.1, d[2] * 0.2 + (rng.f32() - 0.5) * 0.02];
        ents.spawn_item(shared, sessions, out, o, pos, v, 10);
    }
    out.broadcast(sessions, &super::sound("crafter.craft", p, -1), None);
    out.broadcast(sessions, &crate::proto::packets::level_event(2000, [p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5], face as i32), None);
    let mut bw = shared.bw().lock().unwrap();
    acc.close(&mut bw, sessions, out, me);
    drop(bw);
    acc.finish();
}

/// 場所を止める・戻す（PlayerToggleCrafterSlotRequest。開いている人だけ・空の場所だけ）
pub fn toggle(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, p: P, slot: u8, disabled: bool, out: &mut Outbox) {
    let Some(c) = Ctx::new(shared) else { return };
    if slot > 8 || !sessions.get(&id).is_some_and(|s| s.container.is_some_and(|r| r.pos == p)) || c.name(c.get(p)) != "crafter" {
        return;
    }
    let empty = {
        let mut bw = shared.bw().lock().unwrap();
        let mut acc = Acc::new(&c);
        let me = acc.open(&mut bw, p);
        let e = me.as_ref().is_some_and(|m| m.items.get(slot as usize).is_none_or(|x| x.is_none()));
        if let Some(m) = me {
            acc.close(&mut bw, sessions, out, m);
        }
        e
    };
    if !empty && disabled {
        return;
    }
    let mut be = c.w.block_entity(p, &shared.blocks, shared.fallback_block).unwrap_or_default();
    be.insert("id", Value::String("Crafter".into()));
    let mut bits = super::hopper::crafter_disabled(&be);
    if disabled {
        bits |= 1 << slot;
    } else {
        bits &= !(1 << slot);
    }
    be.insert("disabled_slots", Value::Short(bits as i16));
    c.w.set_block_entity(p, Some(be.clone()), &shared.blocks, shared.fallback_block);
    out.broadcast(sessions, &super::block_actor_data(p, &super::with_pos(&be, p)), None);
    out.broadcast(sessions, &super::sound("crafter.disable_slot", p, -1), None);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(t: &Tables, n: &str) -> Option<Stack> {
        Some(Stack { id: t.by_name(n).unwrap().id, meta: 0, count: 1, block_rid: 0, nbt: None, stack_id: 0 })
    }

    /// #1560: 右下に金の粒 1 つでは何も作らない（3×3 のレシピがはみ出す）。9 つなら金インゴット。棒は右の列の下 2 つでも作れる
    #[test]
    fn shaped_must_fit_grid() {
        let t = Tables::load(&crate::data::vanilla_items());
        assert!(!t.recipes.is_empty());
        let mut g: [Option<Stack>; 9] = Default::default();
        g[8] = st(&t, "minecraft:gold_nugget");
        assert!(find(&t, &g).is_none());
        for i in [0, 2, 4, 6] {
            let mut g: [Option<Stack>; 9] = Default::default();
            g[i] = st(&t, "minecraft:gold_nugget");
            assert!(find(&t, &g).is_none(), "{i}");
        }
        let g: [Option<Stack>; 9] = std::array::from_fn(|_| st(&t, "minecraft:gold_nugget"));
        assert_eq!(find(&t, &g).map(|s| t.name(s.id).to_string()).as_deref(), Some("minecraft:gold_ingot"));
        let mut g: [Option<Stack>; 9] = Default::default();
        g[5] = st(&t, "minecraft:oak_planks");
        g[8] = st(&t, "minecraft:oak_planks");
        assert_eq!(find(&t, &g).map(|s| t.name(s.id).to_string()).as_deref(), Some("minecraft:stick"));
        let mut g: [Option<Stack>; 9] = Default::default();
        g[8] = st(&t, "minecraft:oak_planks");
        assert_ne!(find(&t, &g).map(|s| t.name(s.id).to_string()).as_deref(), Some("minecraft:stick"));
    }
}
