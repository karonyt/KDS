//! 行動パックのモブの shareables・inventory・slot_drop_chance（12/8）。BDS 1.26.66 を gt-join bpcap で撮って合わせた。
//! 防具の置き場・見せ方・防御点・湧いたときの表は gear.rs（バニラのモブと同じ）。ここは行動パックのモブだけのもの。
//!
//! - equipment の slot_drop_chance: gear.rs の drops の確率に使う（1.0 以上なら殺した相手を問わず落とす。BDS の /kill でも落ちた）。
//! - inventory: 拾った物はまず持ち物へ（BDS は持ち物のあるモブが良い剣を拾っても手に持ち替えなかった）。private の持ち物は死んでも落とさない。
//! - behavior.pickup_items + shareables: max_dist の中の欲しい物へ歩き、goal_radius（1 ブロックより小さければ 1.5）まで近づいたら拾う
//!   （TakeItemActor）。欲しい物 = shareables の items（all_items なら何でも・can_pickup_any_item も）で excluded_items でないもの。
//!   - 持ち物があれば: stored_in_inventory の物と装備になる物を、max_amount（無ければ want_amount）まで。
//!   - 持ち物が無く can_pickup_to_hand_or_equipment: 防具はその場所へ、ほかは手へ。空いているか、今の物より priority が良い（小さい）ときだけ。
//!     外した物は足元に落とす。
//!
//! 軽さ: 拾うモブがいないときは落ちている物をなめない。拾うモブの見回りは 10 tick に 1 回（近づいたかは 2 tick ごと）。

use super::*;
use crate::game::bp::entity::{GoalKind, Shareables, X};

/// equipment の slot_drop_chance（gear.rs の場所 0 頭・1 胴・2 脚・3 足・4 手の順）。書いていない場所は 8.5%（BDS の既定）
pub fn rates(d: &MobDef) -> Option<[f32; 5]> {
    let v = d.bpx.as_deref()?.drop_chance.as_ref()?;
    let mut r = [0.085; 5];
    for &(slot, c) in v {
        // bp/entity.rs の slot_no: 0 手・1 左手・2 頭・3 胸・4 脚・5 足
        match slot {
            0 => r[super::gear::MAIN] = c,
            2..=5 => r[slot as usize - 2] = c,
            _ => {}
        }
    }
    Some(r)
}

/// private な持ち物を消す（BDS: inventory の private は死んでも落とさない。bpcap で確かめた）
pub fn drop_private(m: &mut Mob) {
    let d = m.def();
    if d.custom.is_some() && d.bpx.as_deref().and_then(|x| x.inventory).is_some_and(|i| i.1) {
        m.inv = None;
    }
}

/// 拾う振る舞い（pickup_items）を持っているか
fn pickup_goal(x: &X) -> Option<(f32, f32, bool, bool, &[String])> {
    x.goals.iter().find_map(|g| match &g.kind {
        GoalKind::Pickup { range, radius, any, to_hand, excluded, .. } => Some((*range, *radius, *any, *to_hand, &excluded[..])),
        _ => None,
    })
}

/// 拾った物の行き先
#[derive(Clone, Copy, Debug, PartialEq)]
enum Dest {
    Inv,
    /// gear.rs の場所（0〜3 防具・4 手）
    Slot(usize),
}

fn count_in(inv: &Option<Vec<Option<Stack>>>, id: i16) -> i32 {
    inv.iter().flatten().flatten().filter(|s| s.id == id).map(|s| s.count as i32).sum()
}

/// この物を拾いたいか・どこへ入れるか
fn wants(m: &Mob, x: &X, sh: &Shareables, any: bool, to_hand: bool, excluded: &[String], s: &Stack, t: &crate::game::items::Tables) -> Option<Dest> {
    let name = t.name(s.id);
    if excluded.iter().any(|e| e == name) {
        return None;
    }
    // equip_item の excluded_items（tags の Molang は読まない）
    if x.equip.as_ref().is_some_and(|e| e.0.iter().any(|n| n == name)) {
        return None;
    }
    let share = sh.find(name);
    if share.is_none() && sh.all.is_none() && !any {
        return None;
    }
    let prio = |n: &str| sh.find(n).map(|s| s.priority).unwrap_or(i32::MAX);
    if let Some((size, _)) = x.inventory {
        // 持ち物へ（max_amount、無ければ want_amount、どちらも無ければ all_items_max_amount・1 スタック）
        let max = share.map(|s| if s.max > 0 { s.max } else { s.want }).filter(|&m| m > 0).or(sh.all.filter(|&a| a > 0)).unwrap_or(t.max_count(s.id) as i32);
        if count_in(&m.inv, s.id) >= max {
            return None;
        }
        let used = m.inv.as_ref().map(|v| v.iter().flatten().count()).unwrap_or(0);
        let room = used < size as usize || m.inv.iter().flatten().flatten().any(|q| q.id == s.id && q.meta == s.meta && (q.count as u32) < t.max_count(s.id) as u32);
        return room.then_some(Dest::Inv);
    }
    if !to_hand {
        return None;
    }
    let p = prio(name);
    let slot = super::gear::slot_of(s, t);
    // equip_item の can_wear_armor: false なら防具の置き場へは付けない
    if slot < super::gear::MAIN && x.equip.as_ref().is_some_and(|e| !e.1) {
        return None;
    }
    match m.slot(slot) {
        None => Some(Dest::Slot(slot)),
        Some(c) if p < prio(t.name(c.id)) => Some(Dest::Slot(slot)),
        _ => None,
    }
}

/// 拾うモブを動かす・拾う（mobs/mod.rs の tick から、毎 tick）
pub fn tick(m: &mut Mobs, shared: &Shared, ents: &mut Entities, sessions: &HashMap<ConnId, Session>, out: &mut Outbox) {
    if m.tick % 2 != 0 || ents.items.is_empty() {
        return;
    }
    let pickers: Vec<u64> = m
        .list
        .values()
        .filter(|x| x.dead.is_none() && x.rider.is_none() && x.def().custom.is_some() && x.def().bpx.as_deref().is_some_and(|b| b.shareables.is_some() && pickup_goal(b).is_some()))
        .map(|x| x.rid)
        .collect();
    if pickers.is_empty() {
        return;
    }
    let t = &shared.tables;
    for rid in pickers {
        let Some(mob) = m.list.get_mut(&rid) else { continue };
        let _dim = crate::game::dim::enter(mob.dim);
        let d = mob.def();
        let x = d.bpx.as_deref().unwrap();
        let sh = x.shareables.as_ref().unwrap();
        let (range, radius, any, to_hand, excluded) = pickup_goal(x).unwrap();
        let range = if range > 0.0 { range } else { d.follow.max(8.0) };
        let reach = if radius >= 1.0 { radius } else { 1.5 };
        // 近くの物を拾う
        let near: Vec<u64> = ents
            .items
            .values()
            .filter(|it| it.dim == mob.dim && it.pickup_delay == 0 && hd2(it.pos, mob.pos) <= reach * reach && (it.pos[1] - mob.pos[1]).abs() < 1.5)
            .map(|it| it.rid)
            .collect();
        let mut changed = false;
        for irid in near {
            let Some(st) = ents.items.get(&irid).map(|it| it.stack.clone()) else { continue };
            let Some(dest) = wants(mob, x, sh, any, to_hand, excluded, &st, t) else { continue };
            let it = ents.items.remove(&irid).unwrap();
            crate::script::events::owner_gone(irid);
            out.broadcast(sessions, &crate::game::entities::take_item_actor(irid, rid), None);
            out.broadcast(sessions, &pk::remove_actor(irid as i64), None);
            let mut dropped = None;
            match dest {
                Dest::Inv => {
                    let size = x.inventory.map(|i| i.0 as usize).unwrap_or(0);
                    let inv = mob.inv.get_or_insert_with(|| vec![None; size]);
                    inv.resize(inv.len().max(size), None);
                    let mut left = it.stack.count as u32;
                    for q in inv.iter_mut().flatten() {
                        if q.id == it.stack.id && q.meta == it.stack.meta && left > 0 {
                            let add = ((t.max_count(q.id) as u32).saturating_sub(q.count as u32)).min(left);
                            q.count += add as u8;
                            left -= add;
                        }
                    }
                    if left > 0 {
                        if let Some(slot) = inv.iter_mut().find(|q| q.is_none()) {
                            let mut s = it.stack.clone();
                            s.count = left as u8;
                            *slot = Some(s);
                        }
                    }
                }
                Dest::Slot(slot) => {
                    dropped = mob.slot(slot).cloned();
                    mob.set_slot(slot, Some(it.stack.clone()));
                    // 拾った物は死んだら必ず落とす（gear.rs の picked）
                    mob.gear_mut().picked |= 1 << slot;
                    changed = true;
                }
            }
            mob.persistent = true;
            if super::dbg() {
                eprintln!("拾う: {} {rid} が {} ×{} を {:?} へ", d.id, t.name(it.stack.id), it.stack.count, dest);
            }
            if let Some(old) = dropped {
                let c = mob.center();
                ents.spawn_item(shared, sessions, out, old, c, [0.0, 0.2, 0.0], 40);
            }
        }
        if changed {
            super::gear::refresh(mob, t);
            super::gear::send(mob, out, t);
            send_to(out, &mob.viewers, &crate::game::inventory::mob_equipment(mob.rid, &mob.equipment, 0, 0, t));
        }
        // 行き先（10 tick に 1 回見直す。ここは偶数の tick だけなので tick/2 で数える）
        if (m.tick / 2 + rid) % 5 == 0 {
            let goal = ents
                .items
                .values()
                .filter(|it| it.dim == mob.dim && it.pickup_delay == 0 && hd2(it.pos, mob.pos) <= range * range && (it.pos[1] - mob.pos[1]).abs() < 3.0)
                .filter(|it| wants(mob, x, sh, any, to_hand, excluded, &it.stack, t).is_some())
                .min_by(|a, b| hd2(a.pos, mob.pos).total_cmp(&hd2(b.pos, mob.pos)))
                .map(|it| it.pos);
            if let Some(st) = mob.bpx.as_mut() {
                st.pickup_at = goal;
            }
        }
    }
}

fn hd2(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] - b[0]).powi(2) + (a[2] - b[2]).powi(2)
}
