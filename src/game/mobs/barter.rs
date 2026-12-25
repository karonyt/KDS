//! ピグリンの物々交換（金の延べ棒を渡すと、しばらく眺めてから何かを投げて返す）と、拾った金の物を眺め終わったあと。
//!
//! BDS 1.26.70.3（piglin.json と tools/use-cmp/mobuse.py）: 大人のピグリンに金の延べ棒を持って触ると 1 つ受け取る
//! （手に持つ・音 admire）。admire_item の duration 8 秒のあと、loot_tables/entities/piglin_barter.json から 1 回引いて
//! 渡した人のほうへ投げる。眺めている間は襲わない。子供・ブルート・ゾンビ化したものは交換しない。
//! 落ちている金を拾うほうは piglin.rs。拾った延べ棒の分は、16 以内のいちばん近い人のほうへ、いなければでたらめな向きに投げる
//! （12/24 bp/KaroPg1・Pg3: 横 0.19 と 0.11〜0.2・上へ 0.3）。

use super::{defs, piglin, said, send_to, Mobs};
use crate::game::entities::Entities;
use crate::game::items::{Rng, Stack};
use crate::game::players::Outbox;
use crate::game::session::{Session, Shared, State};
use crate::nethernet::server::ConnId;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};

pub const TABLE: &str = "loot_tables/entities/piglin_barter.json";
/// 眺めているピグリンの数（0 の間は毎 tick の見回りをしない）
static ACTIVE: AtomicU32 = AtomicU32::new(0);

/// 眺め始めた（piglin::admire から）。次の tick から見回る
pub(super) fn started() {
    ACTIVE.fetch_add(1, Ordering::Relaxed);
}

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
    // 殴られてから 20 秒は受け取らない（minecraft:barter の cooldown_after_being_attacked 20）
    if m.def().id != piglin::ID || m.dead.is_some() || m.is_baby() || m.ai.x.admire != 0 || piglin::sore(m) {
        return false;
    }
    // 金は左手に持つ（BDS: MobEquipment の slot 1・window 119）。武器は持ったまま
    m.ai.x.owner = Some(id);
    m.persistent = true;
    piglin::admire(m, one, shared, out);
    super::life::use_held(sessions, shared, id, None, out);
    true
}

/// 毎 tick: 眺めている間は襲わせず、終わったら品物を投げる・身に着けるかしまう。
pub fn tick(m: &mut Mobs, shared: &Shared, ents: &mut Entities, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng) {
    if ACTIVE.load(Ordering::Relaxed) == 0 {
        return;
    }
    let ids: Vec<u64> = m.list.values().filter(|x| x.ai.x.admire != 0 && x.def().id == piglin::ID).map(|x| x.rid).collect();
    // 眺めている途中で消えたもの（倒された）も数え直す
    ACTIVE.store(ids.len() as u32, Ordering::Relaxed);
    let t = &shared.tables;
    for rid in ids {
        let Some(mb) = m.list.get_mut(&rid) else { continue };
        if mb.dead.is_some() {
            mb.ai.x.admire = 0;
            continue;
        }
        if mb.age < mb.ai.x.admire {
            continue;
        }
        let _dim = crate::game::dim::enter(mb.dim);
        let stopped = std::mem::take(&mut mb.ai.x.admire) == piglin::STOPPED;
        let giver = mb.ai.x.owner.take();
        let held = mb.gear.as_mut().and_then(|g| g.off.take());
        send_to(out, &mb.viewers, &crate::game::inventory::mob_equipment(rid, &None, 1, 119, t));
        let gold = held.as_ref().is_none_or(|h| t.name(h.id) == "minecraft:gold_ingot") && !mb.is_baby();
        if stopped {
            // 殴られてやめた: 延べ棒は交換されず、戻りもしない（BDS 1.26.70.3 12/24 bp/KaroPg3）。ほかの物はしまう
            if let Some(h) = held.filter(|_| !gold) {
                put_away(mb, h, shared, ents, sessions, out);
            }
            continue;
        }
        // BDS 1.26.70.3: 終わりにも admire の音・左手を空に・足元 +1.125 から投げる
        send_to(out, &mb.viewers, &said(mb, "admire", mb.eye()));
        if !gold {
            if let Some(h) = held {
                put_away(mb, h, shared, ents, sessions, out);
            }
            continue;
        }
        let from = [mb.pos[0], mb.pos[1] + 1.125, mb.pos[2]];
        let (dim, at) = (mb.dim, mb.pos);
        let far = |s: &Session| super::ai::dist2([s.position[0], s.position[1] - 1.62, s.position[2]], at);
        let to = giver.and_then(|c| sessions.get(&c)).filter(|s| s.dim == dim).or_else(|| {
            sessions
                .values()
                .filter(|s| s.state == State::InGame && s.dim == dim && !s.dead && s.health > 0.0 && s.game_mode != 6 && far(s) <= 256.0)
                .min_by(|a, b| far(a).total_cmp(&far(b)))
        });
        let v = match to.map(|s| s.position) {
            Some(p) => {
                let (dx, dz) = (p[0] - from[0], p[2] - from[2]);
                let l = (dx * dx + dz * dz).sqrt().max(0.01);
                [dx / l * 0.19, 0.3, dz / l * 0.19]
            }
            None => {
                let (a, r) = (rng.f32() * std::f32::consts::TAU, 0.11 + rng.f32() * 0.09);
                [a.sin() * r, 0.3, a.cos() * r]
            }
        };
        let ctx = defs::LootCtx { killed_by_player: true, looting: 0, on_fire: false, color: 0, difficulty: shared.body.difficulty(), luck: 0 };
        let items: Vec<Stack> = super::tables().roll(TABLE, &ctx, t, rng);
        for st in items {
            ents.spawn_item(shared, sessions, out, st, from, v, 10);
        }
    }
}

/// 眺め終わった物を身に着けるか、しまう。入らない分・外した物は足もとへ
fn put_away(mb: &mut super::Mob, st: Stack, shared: &Shared, ents: &mut Entities, sessions: &HashMap<ConnId, Session>, out: &mut Outbox) {
    if let Some(r) = piglin::store(mb, st, &shared.tables, out) {
        ents.spawn_item(shared, sessions, out, r, mb.center(), [0.0, 0.2, 0.0], 10);
    }
}
