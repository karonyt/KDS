//! 毎 tick: アンチ X-ray の「見えるようになった鉱石」を送る・乗れるエンティティの箱を入れ替える・持ち物をときどき見る。

use crate::game::entities::Entities;
use crate::game::players::Outbox;
use crate::game::session::{Session, Shared, State};
use crate::nethernet::server::ConnId;
use crate::proto::packets as pk;
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

/// 鉱石 q が前から見えていたか: 6 方向のどれかが、変わる前から隠す側でなかった（xray::obfuscate と同じ条件）。
/// hides(隣) は変わる前の隣が隠す側か。読めない隣（None）は隠す側と見て、送る方に倒す
fn was_seen(q: [i32; 3], hides: impl Fn([i32; 3]) -> Option<bool>) -> bool {
    [(1, 0, 0), (-1, 0, 0), (0, 1, 0), (0, -1, 0), (0, 0, 1), (0, 0, -1)].iter().any(|&(dx, dy, dz)| hides([q[0] + dx, q[1] + dy, q[2] + dz]) == Some(false))
}

const SIX: [[i32; 3]; 6] = [[1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0], [0, 0, 1], [0, 0, -1]];

/// 鉱石 p から、鉱石づたいに 2 個先までの鉱石（p は入れない）
fn vein_ahead(p: [i32; 3], ore: impl Fn([i32; 3]) -> bool) -> Vec<[i32; 3]> {
    let mut v: Vec<[i32; 3]> = vec![];
    let mut from = 0;
    for step in 0..2 {
        let here: Vec<[i32; 3]> = if step == 0 { vec![p] } else { v[from..].to_vec() };
        from = v.len();
        for a in here {
            for d in SIX {
                let q = [a[0] + d[0], a[1] + d[1], a[2] + d[2]];
                if q != p && !v.contains(&q) && ore(q) {
                    v.push(q);
                }
            }
        }
    }
    v
}

/// 先に知らせた奥の鉱石を、壊れて開いたときにもう一度は送らない tick
const SHOWN_TICKS: u64 = 100;

/// 鉱石を掘り始めた人へ、奥につながっていてまだ隠してある鉱石を先に知らせる。壊れて開いてから知らせると、往復の遅れが
/// 「次を掘り始めるまでの 6 tick ＋ 次を掘る時間」（効率 V の石炭鉱石で 0.45 秒）より長いとき、クライアントが掘り終わったあとに着いて、
/// 消えた鉱石が戻って見えていた（12/24）。知らせるのは、もう見えていて手の届く鉱石につながった物だけ
/// （石や、埋まっている鉱石の場所を「叩いた」と送ってきても、何も教えない）
pub fn dig_start(s: &mut Session, shared: &Shared, p: [i32; 3]) {
    let (Some(x), Some(w)) = (crate::world::xray::get(), shared.world()) else { return };
    let at = |q: [i32; 3]| w.block_at(q, &shared.blocks, shared.air, shared.fallback_block);
    let ore = |q: [i32; 3]| at(q).is_some_and(|r| x.ore.contains_key(&r));
    if !ore(p) || super::blocks::block_dist(s, p) > super::blocks::reach(s) + 1.5 {
        return;
    }
    // この tick に壊すと決まった隣（まだワールドには残っている）は、もう無い物と見る
    let going = |q: [i32; 3]| s.events.iter().any(|e| matches!(e, crate::game::session::Event::Break(b) if *b == q));
    let hides = |q: [i32; 3]| Some(at(q).is_none_or(|b| x.hide.contains(&b)));
    if !was_seen(p, |n| hides(n).map(|h| h && !going(n))) {
        return;
    }
    let tick = s.tick;
    s.ac.shown.retain(|e| tick <= e.1 + SHOWN_TICKS);
    for q in vein_ahead(p, ore) {
        // もう見えている物・さっき知らせた物は送らない（自分で掘り終わった物が戻って見えないように）
        if s.ac.shown.iter().any(|e| e.0 == q) || was_seen(q, hides) {
            continue;
        }
        if let Some(r) = at(q) {
            s.queue(pk::update_block(q, r));
            s.ac.shown.push((q, tick));
        }
    }
}

/// 位置ごとの (前に隠す側だったか, 今は隠す側か)。changed は新しい順（WorldSource::edits_since_with）。
/// 同じ tick に 2 回変わった所（ピストンの途中・2 層目の水）は、1 度でも隠す側だったら「隠していた」と見て、送る方に倒す
fn net_changes(changed: &[([i32; 3], u32, u32)], hide: &HashSet<u32>) -> HashMap<[i32; 3], (bool, bool)> {
    let mut m = HashMap::new();
    for &(p, old, new) in changed {
        m.entry(p).or_insert((false, hide.contains(&new))).0 |= hide.contains(&old);
    }
    m
}

/// 次元ごとの、見た変更の番号
static SEQ: Mutex<[Option<u64>; 3]> = Mutex::new([None; 3]);
/// 次元ごとの、記録があふれて取りこぼした所があるかもしれない間（この tick まで、見えていた鉱石も送る）
static LOST_UNTIL: Mutex<[u64; 3]> = Mutex::new([0; 3]);
const LOST_TICKS: u64 = 12_000;
/// 新しく作ったチャンクの境で開いた鉱石を知らせるまでの tick。隣のチャンクを送り終える前に知らせると、あとから届く中身で上書きされる
const SEAM_WAIT: u64 = 60;
/// 境で開いた鉱石（知らせる tick・次元・位置）
static SEAM_DUE: Mutex<std::collections::VecDeque<(u64, i32, [i32; 3])>> = Mutex::new(std::collections::VecDeque::new());

pub fn tick(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, ents: &Entities, out: &mut Outbox, tick: u64) {
    // 乗れる・立てるエンティティ（ボート・トロッコ・シュルカー・ハッピーガストの背中）
    {
        let mut l = vec![];
        for m in ents.mobs.list.values() {
            let d = m.def();
            if d.id.contains("boat") || d.id.contains("minecart") || d.id == "minecraft:shulker" || d.id == "minecraft:happy_ghast" && !m.is_baby() {
                // ボート・トロッコの位置は体の底より 0.375・0.35 高い（hull.rs の base_offset）。箱は底から測る。
                // 12/21 まで位置をそのまま底にしていて、上面を 0.375 高く見て、ボートの上に立った人を「飛ぶ」で戻していた
                let off = crate::game::mobs::hull::base_offset(d);
                l.push((m.dim, [m.pos[0], m.pos[1] - off, m.pos[2]], d.width / 2.0, d.height));
            }
        }
        if let Ok(mut g) = super::movement::SOLID_ENTS.write() {
            *g = l;
        }
    }
    // アンチ X-ray: 新しく作ったチャンクの境で開いていた鉱石（world/source.rs の open_seams）
    if let Some(x) = crate::world::xray::get() {
        let t0 = std::time::Instant::now();
        let mut due = SEAM_DUE.lock().unwrap();
        due.extend(std::mem::take(&mut *crate::world::xray::SEAM.lock().unwrap()).into_iter().map(|(d, p)| (tick + SEAM_WAIT, d, p)));
        // 同じチャンクの鉱石は続けて並んでいるので、送る相手は 1 回だけ探す
        let mut last: Option<((i32, i32, i32), Vec<ConnId>)> = None;
        while due.front().is_some_and(|e| tick >= e.0) {
            let (_, dim, q) = due.pop_front().unwrap();
            let at = (dim, q[0] >> 4, q[2] >> 4);
            if last.as_ref().is_none_or(|l| l.0 != at) {
                last = Some((at, sessions.iter().filter(|(_, s)| s.state == State::InGame && s.wants_chunk_in(at.0, at.1, at.2)).map(|(&id, _)| id).collect()));
            }
            let to = last.as_ref().map_or(&[][..], |l| l.1.as_slice());
            if to.is_empty() {
                continue;
            }
            if let Some(r) = shared.world_in(dim).and_then(|w| w.block_at(q, &shared.blocks, shared.air, shared.fallback_block)).filter(|r| x.ore.contains_key(r)) {
                let pkt = pk::update_block(q, r);
                for &id in to {
                    out.push(id, &pkt);
                }
            }
        }
        crate::world::xray::STAT_SEAM[3].fetch_add(t0.elapsed().as_nanos() as u64, std::sync::atomic::Ordering::Relaxed);
    }
    // アンチ X-ray: 変わったブロックの隣の鉱石を、本当の姿で送り直す
    if let Some(x) = crate::world::xray::get() {
        let mut seqs = SEQ.lock().unwrap();
        for (d, w) in shared.worlds.iter().enumerate().take(3) {
            let Some(seq) = seqs[d] else {
                seqs[d] = Some(w.edit_seq());
                continue;
            };
            let mut changed = vec![];
            let Some(next) = w.edits_since_with(seq, &mut changed) else {
                seqs[d] = Some(w.edit_seq());
                LOST_UNTIL.lock().unwrap()[d] = tick + LOST_TICKS;
                continue;
            };
            seqs[d] = Some(next);
            if changed.is_empty() {
                continue;
            }
            let dim = w.dim;
            let mut sent: HashSet<[i32; 3]> = HashSet::new();
            let net = net_changes(&changed, &x.hide);
            let lost = tick < LOST_UNTIL.lock().unwrap()[d];
            for (&p, &(_, hides)) in &net {
                if hides {
                    continue;
                }
                for (dx, dy, dz) in [(1, 0, 0), (-1, 0, 0), (0, 1, 0), (0, -1, 0), (0, 0, 1), (0, 0, -1)] {
                    let q = [p[0] + dx, p[1] + dy, p[2] + dz];
                    if !sent.insert(q) {
                        continue;
                    }
                    let Some(r) = w.block_at(q, &shared.blocks, shared.air, shared.fallback_block) else { continue };
                    if !x.ore.contains_key(&r) {
                        continue;
                    }
                    // 前から見えていた鉱石は送らない。続けて掘ると、クライアントが自分で掘り終わったすぐあとにこの知らせが着き、
                    // 消えた鉱石が一瞬戻って見えていた（12/23。往復の遅れが 0.25 秒より長いとき。BDS は送らない）
                    let hid = |n: [i32; 3]| match net.get(&n) {
                        Some(c) => Some(c.0),
                        None => w.block_at(n, &shared.blocks, shared.air, shared.fallback_block).map(|b| x.hide.contains(&b)),
                    };
                    if !lost && was_seen(q, hid) {
                        continue;
                    }
                    let pkt = pk::update_block(q, r);
                    for (&id, s) in sessions.iter() {
                        let told = || s.ac.shown.iter().any(|e| e.0 == q && s.tick <= e.1 + SHOWN_TICKS);
                        if s.state == State::InGame && s.wants_chunk_in(dim, q[0] >> 4, q[2] >> 4) && !told() {
                            out.push(id, &pkt);
                        }
                    }
                }
            }
        }
    }
    // 持ち物: 入ったとき・10 秒ごと（人ごとにずらす）
    for s in sessions.values_mut() {
        if s.state != State::InGame || s.dead {
            continue;
        }
        let due = s.ac.inv_checked == 0 || tick.saturating_sub(s.ac.inv_checked) >= 200 + (s.runtime_id % 20);
        if due && super::items::sanitize(s, shared) {
            s.send_inventory(shared);
        }
        if due {
            s.ac.inv_checked = tick.max(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{net_changes, was_seen};
    use std::collections::HashSet;

    #[test]
    fn only_newly_exposed_ore_is_sent() {
        let q = [0, 0, 0];
        assert!(!was_seen(q, |_| Some(true)), "全部ふさがっていた: 送る");
        assert!(was_seen(q, |n| Some(n != [0, 1, 0])), "上が空いていた: 送らない");
        assert!(!was_seen(q, |n| (n != [1, 0, 0]).then_some(true)), "読めない隣: 送る");
    }

    #[test]
    fn vein_two_steps_ahead() {
        // まっすぐ 4 個と、2 個目の横に 1 個
        let v = [[0, 0, 0], [0, 0, 1], [0, 0, 2], [0, 0, 3], [1, 0, 1]];
        let mut got = super::vein_ahead([0, 0, 0], |q| v.contains(&q));
        got.sort();
        assert_eq!(got, [[0, 0, 1], [0, 0, 2], [1, 0, 1]]);
        assert!(super::vein_ahead([0, 0, 9], |q| v.contains(&q)).is_empty(), "つながっていない");
    }

    #[test]
    fn same_block_changed_twice_in_a_tick() {
        // 隠す側 = 1（石）。記録は新しい順
        let hide = HashSet::from([1]);
        let m = net_changes(
            &[
                ([0, 0, 0], 2, 0), // 石 → 途中 → 空気: 隠していた・今は開いた
                ([5, 0, 0], 0, 1), // 空気 → 石: 今はふさがった
                ([0, 0, 0], 1, 2),
                ([9, 0, 0], 1, 0), // 2 層目の水が変わったあと、石 → 空気
                ([9, 0, 0], 0, 3),
                ([7, 0, 0], 2, 0), // もともと開いていた
            ],
            &hide,
        );
        assert_eq!(m[&[0, 0, 0]], (true, false));
        assert_eq!(m[&[5, 0, 0]], (false, true));
        assert_eq!(m[&[9, 0, 0]], (true, false));
        assert_eq!(m[&[7, 0, 0]], (false, false));
    }
}
