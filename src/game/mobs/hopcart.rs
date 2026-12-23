//! ホッパー付きトロッコ（と、行動パックの minecraft:item_hopper を持つモブ）が物を吸う処理。
//!
//! 決まりは BDS 1.26.70.3 に同じ台本を流して測った（12/23 #1610）。minecraft.wiki「Minecart with Hopper」の統合版の記述
//! （2 tick に 1 個 = 普通のホッパーの 4 倍。自分から入れ物へは渡さず、レールの下のホッパーが取る）とも合う。
//! - 見る順: 真上の入れ物 → 上のトロッコなど（can_be_siphoned_from）→ 落ちている物。前のものから 1 つ取れたら次は見ない。
//! - 入れ物・トロッコからは 1 個ずつ、取ったら 2 tick 空ける。落ちている物は 1 tick に 1 つの束を丸ごと、間を空けない。
//! - 空の入れ物や石が間にあっても、その上のトロッコから取る。空の入れ物の下でも、落ちている物を吸う。
//! - かまどはできた物と空バケツ、醸造台は瓶を取る（普通のホッパーと同じ extract_slots）。
//! - 誰かが上の入れ物・上のトロッコ・自分を開いていても止まらない（画面へは変わった場所を送る）。
//! - 下のホッパーへは渡さない（ホッパーの側が 8 tick に 1 個取る。blocks/hopper.rs）。信号で止めたホッパーには入らない。
//!
//! 軽さ: 空の入れ物は、変わった知らせ（world/watch.rs の cart_*）が来るまで読まない。落ちている物・上のトロッコは、番の来た
//! トロッコがあるときだけ、マスごとにまとめてから探す。
use super::*;
use crate::game::blocks::hopper::{extract_slots, insert_one, take_one, Acc};
use crate::game::blocks::place::Ctx;
use crate::world::watch;

/// 1 個取ったあとの間（tick）
const COOLDOWN: u64 = 2;
/// 上のトロッコを探す範囲（自分の足もとから）: 上の端がこれより上で、下の端が HIGH より下。横は真ん中から +1 まで（BDS の片寄りのまま）
const LOW: f32 = 1.25;
const HIGH: f32 = 2.34;
/// 落ちている物の横幅の半分
const ITEM_HW: f32 = 0.125;

/// 上の入れ物を見る高さ（足もとから。トロッコは真ん中 0.35 のマスの 1 つ上）
fn above(m: &Mob) -> [i32; 3] {
    let up = if cart::is_cart(m) { 0.35 } else { 0.0625 };
    [m.pos[0].floor() as i32, (m.pos[1] + up).floor() as i32 + 1, m.pos[2].floor() as i32]
}

/// 吸われてよい持ち物か（バニラの定義では、チェスト付き・ホッパー付きのトロッコとチェスト付きボート）
fn siphonable(m: &Mob) -> bool {
    matches!(m.def().id.as_str(), "minecraft:chest_minecart" | "minecraft:hopper_minecart" | "minecraft:chest_boat") || m.def().inventory.as_ref().is_some_and(|i| i.2)
}

/// 上のトロッコの箱が、吸う範囲に掛かるか（d = 相手の位置 − 自分の位置）
fn reach_cart(d: [f32; 3], w: f32, h: f32) -> bool {
    let hw = w / 2.0;
    d[1] + h > LOW && d[1] < HIGH && [d[0], d[2]].iter().all(|&v| v + hw > 0.0 && v - hw < 1.0)
}

/// 落ちている物が、吸う範囲にあるか（自分の箱を横へ 0.25 広げた所か、真上の 1 マス幅の柱）。w = 自分の幅。
/// d = 物の底 − 自分の箱の底（BDS の script の location どうしの差と同じ基準）
fn reach_item(d: [f32; 3], w: f32) -> bool {
    let side = d[0].abs().max(d[2].abs());
    (side < w / 2.0 + 0.25 + ITEM_HW && (-0.75..0.675).contains(&d[1])) || (side < 0.5 + ITEM_HW && (0.0..2.325).contains(&d[1]))
}

fn full(inv: &[Option<Stack>], t: &crate::game::items::Tables) -> bool {
    inv.iter().all(|x| x.as_ref().is_some_and(|s| !s.is_empty() && s.count >= t.max_count(s.id).max(1)))
}

/// rids のトロッコ・モブに吸わせる（毎 tick。間は 1 つずつ hop_next で持つ）
pub(super) fn run(m: &mut Mobs, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rids: &[u64]) {
    let t = &shared.tables;
    let now = m.tick;
    let mut dims: HashMap<i32, Vec<u64>> = HashMap::new();
    for &rid in rids {
        let Some(x) = m.list.get_mut(&rid) else { continue };
        if x.dead.is_some() || x.hop_next > now {
            continue;
        }
        let size = super::ride::inventory_size(x).unwrap_or(5).max(1);
        let inv = x.inv.get_or_insert_with(|| vec![None; size]);
        inv.resize(size, None);
        if !full(inv, t) {
            dims.entry(x.dim).or_default().push(rid);
        }
    }
    for (dim, list) in dims {
        let _dim = crate::game::dim::enter(dim);
        let Some(c) = Ctx::new(shared) else { continue };
        let mut touched: Vec<u64> = vec![];
        let mut rest: Vec<u64> = vec![];
        // 1) 真上の入れ物から 1 個
        {
            let mut bw = shared.bw().lock().unwrap();
            let mut acc = Acc::new(&c);
            for rid in list {
                let x = m.list.get_mut(&rid).unwrap();
                let up = above(x);
                if from_block(&mut acc, &mut bw, sessions, out, up, x.inv.as_mut().unwrap(), dim, t) {
                    x.hop_next = now + COOLDOWN;
                    touched.push(rid);
                } else {
                    rest.push(rid);
                }
            }
            acc.finish();
        }
        if !rest.is_empty() {
            // 2) 上のトロッコなどから 1 個
            let mut src: HashMap<(i32, i32), Vec<u64>> = HashMap::new();
            for x in m.list.values().filter(|x| x.dim == dim && x.dead.is_none() && x.inv.is_some() && siphonable(x)) {
                src.entry((x.pos[0].floor() as i32, x.pos[2].floor() as i32)).or_default().push(x.rid);
            }
            rest.retain(|&rid| match from_cart(m, &src, rid, t) {
                Some(s) => {
                    m.list.get_mut(&rid).unwrap().hop_next = now + COOLDOWN;
                    touched.extend([s, rid]);
                    false
                }
                None => true,
            });
        }
        if !rest.is_empty() && !ents.items.is_empty() {
            // 3) 落ちている物を 1 束
            let mut items: HashMap<(i32, i32), Vec<u64>> = HashMap::new();
            for e in ents.items.values().filter(|e| e.dim == dim && !e.stack.is_empty()) {
                items.entry((e.pos[0].floor() as i32, e.pos[2].floor() as i32)).or_default().push(e.rid);
            }
            for rid in rest {
                let x = m.list.get_mut(&rid).unwrap();
                if from_ground(x, ents, sessions, out, &items, t) {
                    touched.push(rid);
                }
            }
            out.flush_broadcasts(sessions);
        }
        for rid in touched {
            let Some(x) = m.list.get_mut(&rid) else { continue };
            x.persistent = true;
            super::ride::sync_viewers(x, sessions, shared, None, out);
            if super::dbg() {
                let n: u32 = x.inv.iter().flatten().flatten().map(|s| s.count as u32).sum();
                eprintln!("トロッコ: 持ち物を吸った・吸われた {rid} の中身 {n} 個");
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn from_block(acc: &mut Acc, bw: &mut crate::game::blocks::BlockWorld, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, p: [i32; 3], inv: &mut [Option<Stack>], dim: i32, t: &crate::game::items::Tables) -> bool {
    // 前に見て空だった（開いている人がいる・かまどが動いているときは、記録より先に中身が変わるので見る）
    if !bw.is_loaded(p) && watch::cart_asleep(dim, p) {
        return false;
    }
    let Some(mut cont) = acc.open(bw, p) else { return false };
    let all: Vec<usize> = (0..inv.len()).collect();
    let (mut did, mut any) = (false, false);
    for i in extract_slots(&cont, t) {
        let Some(st) = cont.items.get(i).cloned().flatten().filter(|x| !x.is_empty()) else { continue };
        any = true;
        if insert_one(inv, &all, &st, t) {
            take_one(&mut cont.items, i);
            did = true;
            break;
        }
    }
    acc.close(bw, sessions, out, cont);
    if !any && !bw.is_loaded(p) {
        watch::cart_sleep(dim, p);
    }
    did
}

/// 上のトロッコから 1 個（取った相手を返す）。いくつもあれば近いものから
fn from_cart(m: &mut Mobs, src: &HashMap<(i32, i32), Vec<u64>>, rid: u64, t: &crate::game::items::Tables) -> Option<u64> {
    let p = m.list[&rid].pos;
    let mut near: Vec<(f32, u64)> = vec![];
    for cx in (p[0] - 1.0).floor() as i32..=(p[0] + 2.0).floor() as i32 {
        for cz in (p[2] - 1.0).floor() as i32..=(p[2] + 2.0).floor() as i32 {
            for &r in src.get(&(cx, cz)).into_iter().flatten().filter(|&&r| r != rid) {
                let o = &m.list[&r];
                let d = [o.pos[0] - p[0], o.pos[1] - p[1], o.pos[2] - p[2]];
                let (w, h) = o.size();
                if reach_cart(d, w, h) {
                    near.push((d[0] * d[0] + d[1] * d[1] + d[2] * d[2], r));
                }
            }
        }
    }
    near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    for (_, r) in near {
        let stacks: Vec<(usize, Stack)> = m.list[&r].inv.iter().flatten().enumerate().filter_map(|(i, s)| s.clone().filter(|s| !s.is_empty()).map(|s| (i, s))).collect();
        let inv = m.list.get_mut(&rid)?.inv.as_mut()?;
        let all: Vec<usize> = (0..inv.len()).collect();
        if let Some((i, _)) = stacks.iter().find(|(_, s)| insert_one(inv, &all, s, t)) {
            take_one(m.list.get_mut(&r)?.inv.as_mut()?, *i);
            return Some(r);
        }
    }
    None
}

fn from_ground(x: &mut Mob, ents: &mut Entities, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, cells: &HashMap<(i32, i32), Vec<u64>>, t: &crate::game::items::Tables) -> bool {
    let (p, w) = ([x.pos[0], x.pos[1] - x.base_off(), x.pos[2]], x.size().0);
    let r = w / 2.0 + 0.5;
    let inv = x.inv.as_mut().unwrap();
    let all: Vec<usize> = (0..inv.len()).collect();
    for cx in (p[0] - r).floor() as i32..=(p[0] + r).floor() as i32 {
        for cz in (p[2] - r).floor() as i32..=(p[2] + r).floor() as i32 {
            for id in cells.get(&(cx, cz)).into_iter().flatten() {
                // 同じ tick にほかのトロッコが吸い切った物は、もう無い
                let Some(e) = ents.items.get_mut(id) else { continue };
                if !reach_item([e.pos[0] - p[0], e.pos[1] - crate::game::entities::ITEM_HALF - p[1], e.pos[2] - p[2]], w) {
                    continue;
                }
                let before = e.stack.count;
                while e.stack.count > 0 && insert_one(inv, &all, &e.stack, t) {
                    e.stack.count -= 1;
                }
                if e.stack.count == before {
                    continue;
                }
                out.broadcast_later(crate::game::entities::take_item_actor(e.rid, x.rid));
                if e.stack.count == 0 {
                    ents.items.remove(id);
                    crate::script::events::owner_gone(*id);
                    out.broadcast(sessions, &pk::remove_actor(*id as i64), None);
                }
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    /// BDS 1.26.70.3 で測った範囲の端（12/23。トロッコ 0.98 × 0.7）
    #[test]
    fn cart_range_like_bds() {
        let y = |h| reach_cart([0.0, h, 0.0], 0.98, 0.7);
        assert!([0.6, 1.0, 1.66, 2.0, 2.3, 2.32].into_iter().all(y));
        assert!(![0.3, 0.5, 2.35, 2.4, 3.0].into_iter().any(y));
        let x = |d| reach_cart([d, 2.0, 0.0], 0.98, 0.7) && reach_cart([0.0, 2.0, d], 0.98, 0.7);
        assert!([-0.48, 0.0, 0.8, 1.3, 1.48].into_iter().all(x));
        assert!(![-1.3, -0.8, -0.5, 1.5].into_iter().any(x));
    }

    #[test]
    fn item_range_like_bds() {
        let at = |x, y| reach_item([x, y, 0.0], 0.98);
        assert!([-0.7, -0.5, 0.0, 1.0, 2.0, 2.3].into_iter().all(|y| at(0.0, y)));
        assert!(![-0.8, -1.0, 2.35, 2.4, 2.7].into_iter().any(|y| at(0.0, y)));
        assert!([-0.3, -0.1, 0.5, 0.65].into_iter().all(|y| at(0.7, y)));
        assert!(![0.7, 1.0, 1.4].into_iter().any(|y| at(0.7, y)));
        assert!(at(0.86, 0.3) && !at(0.9, 0.3) && at(0.62, 1.8) && !at(0.64, 1.8) && at(-0.5, 1.8) && !at(-0.7, 1.8));
        assert!(reach_item([0.8, 0.3, 0.8], 0.98));
    }
}
