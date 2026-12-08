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

/// タグの中身（名前で見る。よく使うものだけ）
pub fn tag_has(tag: &str, name: &str) -> bool {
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
        _ => false,
    }
}

fn fits(d: &Descriptor, s: Option<&Stack>, t: &Tables) -> bool {
    match (d, s) {
        (Descriptor::Any, None) => true,
        (Descriptor::Any, Some(_)) | (_, None) => false,
        (Descriptor::Item { name, meta }, Some(s)) => t.name(s.id) == name && meta.is_none_or(|m| m == s.meta || t.info(s.id).is_some_and(|i| i.durability > 0)),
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

/// 3×3 から作れる物（作業台のレシピ）
pub fn find(t: &Tables, grid: &[Option<Stack>; 9]) -> Option<Stack> {
    if grid.iter().all(|x| x.is_none()) {
        return None;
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
            return Some(o);
        }
    }
    None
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
    let Some(result) = find(t, &grid) else {
        out.broadcast(sessions, &super::sound("crafter.fail", p, -1), None);
        let mut bw = shared.bw().lock().unwrap();
        acc.close(&mut bw, sessions, out, me);
        return;
    };
    let mut outs = vec![result];
    for i in 0..9 {
        if let Some(s) = me.items[i].as_mut().filter(|x| !x.is_empty()) {
            if let Some(r) = remainder(t, s) {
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
