//! 毎 tick: アンチ X-ray の「見えるようになった鉱石」を送る・乗れるエンティティの箱を入れ替える・持ち物をときどき見る。

use crate::game::entities::Entities;
use crate::game::players::Outbox;
use crate::game::session::{Session, Shared, State};
use crate::nethernet::server::ConnId;
use crate::proto::packets as pk;
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

/// 次元ごとの、見た変更の番号
static SEQ: Mutex<[Option<u64>; 3]> = Mutex::new([None; 3]);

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
                continue;
            };
            seqs[d] = Some(next);
            if changed.is_empty() {
                continue;
            }
            let dim = w.dim;
            let mut sent: HashSet<[i32; 3]> = HashSet::new();
            for (p, _old, new) in changed {
                if x.hide.contains(&new) {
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
                    let pkt = pk::update_block(q, r);
                    for (&id, s) in sessions.iter() {
                        if s.state == State::InGame && s.wants_chunk_in(dim, q[0] >> 4, q[2] >> 4) {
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
