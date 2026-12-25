//! 村人が扉を開ける（12/7・BDS の村人の behavior.open_door: close_door_after 相当）。
//!
//! - 道を探すとき、村人は木の扉を通れるものとして探す（path.rs の with_doors。鉄の扉は通らない）。
//! - 2 tick ごとに、道を歩いている村人の今の足元と次の 2 点の足・頭の高さに閉じた木の扉があり、1.5 ブロック以内なら開ける
//!   （上下 2 つの open_bit・door.open の音）。
//! - 開けた村人が 2 ブロック離れ、開けて 20 tick たったら閉める（まだ開いていれば・door.close の音）。村人が消えても閉める。
//!
//! 軽さ: 2 tick に 1 回、道を持っている村人だけ（m.list を 1 回なめる）。開けた扉の一覧は小さい。

use super::*;
use crate::game::blocks::state::{self, V};
use std::sync::Mutex;

/// 開けた扉（次元, 下の段の位置, 開けた村人, 開けた tick）
static OPENED: Mutex<Vec<(i32, [i32; 3], u64, u64)>> = Mutex::new(Vec::new());
/// 行動パックのモブで navigation の can_open_doors のもの（村人と同じく通る前に開ける）。壊すのは door_break.rs
/// behavior.open_door のモブも開ける。restrict_open_door のモブは夜（13000〜23000）は開けない
fn custom_opener(x: &Mob, time: i64) -> bool {
    let Some(b) = x.def().bpx.as_deref() else { return false };
    if x.def().custom.is_none() {
        return false;
    }
    let (open, restrict) = b.door_goals();
    if restrict && (13000..23000).contains(&time.rem_euclid(24000)) {
        return false;
    }
    open.is_some() || b.open_door == Some(true) || b.navx.is_some_and(|n| n.can_open_doors)
}

/// 開けた扉を閉めるか（open_door の close_door_after が false なら閉めない）
fn closes(x: &Mob) -> bool {
    x.def().bpx.as_deref().and_then(|b| b.door_goals().0).unwrap_or(true)
}

fn door_parts(shared: &Shared, w: &crate::world::source::KwfWorld, p: [i32; 3]) -> Option<([i32; 3], u32, u32)> {
    let rid = w.block_at(p, &shared.blocks, shared.air, shared.fallback_block)?;
    if !super::path::is_wood_door(shared, rid) {
        return None;
    }
    // 下の段にそろえる
    let lower = if state::get_i(&shared.blocks, rid, "upper_block_bit") == Some(1) { [p[0], p[1] - 1, p[2]] } else { p };
    let lo = w.block_at(lower, &shared.blocks, shared.air, shared.fallback_block)?;
    let up = w.block_at([lower[0], lower[1] + 1, lower[2]], &shared.blocks, shared.air, shared.fallback_block)?;
    Some((lower, lo, up))
}

/// 扉を開ける・閉める（上下とも）。変えたら true
fn set_open(shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, dim: i32, lower: [i32; 3], open: bool) -> bool {
    let _d = crate::game::dim::enter(dim);
    let Some(w) = shared.world() else { return false };
    let Some((lower, lo, up)) = door_parts(shared, w, lower) else { return false };
    if (state::get_i(&shared.blocks, lo, "open_bit") == Some(1)) == open {
        return false;
    }
    let mut list = vec![(lower, state::set(&shared.blocks, lo, &[("open_bit", V::B(open))]))];
    if super::path::is_wood_door(shared, up) {
        list.push(([lower[0], lower[1] + 1, lower[2]], state::set(&shared.blocks, up, &[("open_bit", V::B(open))])));
    }
    crate::game::dimension::put_blocks(sessions, shared, dim, &list, out);
    out.broadcast(sessions, &crate::game::blocks::sound(if open { "door.open" } else { "door.close" }, lower, lo as i32), None);
    true
}

pub fn tick(m: &mut Mobs, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox) {
    let now = m.tick;
    if now % 2 != 0 {
        return;
    }
    let time = shared.time.load(std::sync::atomic::Ordering::Relaxed);
    // 開ける
    let walkers: Vec<(u64, i32, [f32; 3], Vec<[i32; 3]>)> = m
        .list
        .values()
        .filter(|x| (x.vl.is_some() || raider::opens_doors(x.def()) || custom_opener(x, time)) && x.dead.is_none() && !x.ai.path.is_empty())
        .map(|x| (x.rid, x.dim, x.pos, std::iter::once([x.pos[0].floor() as i32, (x.pos[1] + 0.01).floor() as i32, x.pos[2].floor() as i32]).chain(x.ai.path.iter().take(2).copied()).collect()))
        .collect();
    let mut opened = OPENED.lock().unwrap();
    for (rid, dim, pos, pts) in walkers {
        let Some(w) = shared.world_in(dim) else { continue };
        for p in pts {
            for dy in 0..2 {
                let q = [p[0], p[1] + dy, p[2]];
                let c = [q[0] as f32 + 0.5, q[2] as f32 + 0.5];
                if (c[0] - pos[0]).powi(2) + (c[1] - pos[2]).powi(2) > 1.5 * 1.5 {
                    continue;
                }
                let Some((lower, lo, _)) = door_parts(shared, w, q) else { continue };
                if state::get_i(&shared.blocks, lo, "open_bit") == Some(1) {
                    continue;
                }
                if set_open(shared, sessions, out, dim, lower, true) {
                    opened.retain(|o| !(o.0 == dim && o.1 == lower));
                    opened.push((dim, lower, rid, now));
                    if dbg() {
                        eprintln!("モブ {rid}: 扉を開けた {lower:?}");
                    }
                }
            }
        }
    }
    // 閉める
    if opened.is_empty() {
        return;
    }
    let mut keep = vec![];
    for (dim, lower, rid, at) in std::mem::take(&mut *opened) {
        let away = match m.list.get(&rid) {
            Some(x) if x.dead.is_none() && !closes(x) => {
                continue;
            }
            Some(x) if x.dead.is_none() => (x.pos[0] - (lower[0] as f32 + 0.5)).powi(2) + (x.pos[2] - (lower[2] as f32 + 0.5)).powi(2) > 2.0 * 2.0,
            _ => true,
        };
        if away && now >= at + 20 {
            if set_open(shared, sessions, out, dim, lower, false) && dbg() {
                eprintln!("モブ {rid}: 扉を閉めた {lower:?}");
            }
        } else {
            keep.push((dim, lower, rid, at));
        }
    }
    *opened = keep;
}
