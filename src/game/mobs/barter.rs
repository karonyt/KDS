//! ピグリンの物々交換（金の延べ棒を渡すと、しばらく眺めてから何かを投げて返す）。
//!
//! BDS 1.26.70.3（piglin.json と tools/use-cmp/mobuse.py）: 大人のピグリンに金の延べ棒を持って触ると 1 つ受け取る
//! （手に持つ・音 admire）。admire_item の duration 8 秒のあと、loot_tables/entities/piglin_barter.json から 1 回引いて
//! 渡した人のほうへ投げる。眺めている間は襲わない。子供・ブルート・ゾンビ化したものは交換しない。
//! 地面に落ちた金を拾って交換するほうは、まだ作っていない。

use super::{defs, mob_sound, send_to, Mobs};
use crate::game::entities::Entities;
use crate::game::items::{Rng, Stack};
use crate::game::players::Outbox;
use crate::game::session::{Session, Shared};
use crate::nethernet::server::ConnId;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};

pub const TABLE: &str = "loot_tables/entities/piglin_barter.json";
/// 眺める時間（admire_item の duration 8 秒）
const ADMIRE_TICKS: u64 = 160;
/// 眺めているピグリンの数（0 の間は毎 tick の見回りをしない）
static ACTIVE: AtomicU32 = AtomicU32::new(0);

/// 金の延べ棒を持ってピグリンに触った。受け取ったら true。
pub fn interact(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, target: u64, out: &mut Outbox) -> bool {
    let Some(s) = sessions.get(&id) else { return false };
    let Some(h) = s.inv.held() else { return false };
    if shared.tables.name(h.id) != "minecraft:gold_ingot" {
        return false;
    }
    let mut one = h.clone();
    one.count = 1;
    one.stack_id = 0;
    let Some(m) = ents.mobs.list.get_mut(&target) else { return false };
    let d = m.def();
    if d.id != "minecraft:piglin" || m.dead.is_some() || m.is_baby() || m.ai.x.admire != 0 {
        return false;
    }
    // 金は左手に持つ（BDS: MobEquipment の slot 1・window 119）。武器は持ったまま
    m.ai.x.owner = Some(id);
    m.ai.x.admire = m.age + ADMIRE_TICKS;
    m.ai.path.clear();
    m.persistent = true;
    ACTIVE.fetch_add(1, Ordering::Relaxed);
    send_to(out, &m.viewers, &crate::game::inventory::mob_equipment(target, &Some(one), 1, 119, &shared.tables));
    send_to(out, &m.viewers, &mob_sound("admire", [m.pos[0], m.pos[1] + d.height * 0.85, m.pos[2]], &d.id));
    super::life::use_held(sessions, shared, id, None, out);
    true
}

/// 毎 tick: 眺めている間は襲わせず、終わったら品物を投げる。
pub fn tick(m: &mut Mobs, shared: &Shared, ents: &mut Entities, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng) {
    if ACTIVE.load(Ordering::Relaxed) == 0 {
        return;
    }
    let ids: Vec<u64> = m.list.values().filter(|x| x.ai.x.admire != 0 && x.def().id == "minecraft:piglin").map(|x| x.rid).collect();
    // 眺めている途中で消えたもの（倒された）も数え直す
    ACTIVE.store(ids.len() as u32, Ordering::Relaxed);
    for rid in ids {
        let Some(mb) = m.list.get_mut(&rid) else { continue };
        if mb.dead.is_some() {
            mb.ai.x.admire = 0;
            continue;
        }
        if mb.age < mb.ai.x.admire {
            continue;
        }
        mb.ai.x.admire = 0;
        let to = mb.ai.x.owner.take().and_then(|c| sessions.get(&c)).map(|s| s.position);
        // BDS 1.26.70.3: 終わりにも admire の音・左手を空に・足元 +1.125 から、渡した人のほうへ（上へ 0.3）
        let d = mb.def();
        let from = [mb.pos[0], mb.pos[1] + 1.125, mb.pos[2]];
        send_to(out, &mb.viewers, &mob_sound("admire", [mb.pos[0], mb.pos[1] + d.height * 0.85, mb.pos[2]], &d.id));
        send_to(out, &mb.viewers, &crate::game::inventory::mob_equipment(rid, &None, 1, 119, &shared.tables));
        let ctx = defs::LootCtx { killed_by_player: true, looting: 0, on_fire: false, color: 0, difficulty: shared.body.difficulty(), luck: 0 };
        let items: Vec<Stack> = super::tables().roll(TABLE, &ctx, &shared.tables, rng);
        // 渡した人のほうへ投げる
        let v = match to {
            Some(p) => {
                let (dx, dz) = (p[0] - from[0], p[2] - from[2]);
                let l = (dx * dx + dz * dz).sqrt().max(0.01);
                [dx / l * 0.18, 0.3, dz / l * 0.18]
            }
            None => [0.0, 0.3, 0.0],
        };
        for st in items {
            ents.spawn_item(shared, sessions, out, st, from, v, 10);
        }
    }
}
