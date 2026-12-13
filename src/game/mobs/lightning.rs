//! 雷（/summon lightning_bolt・召雷のトライデント）。dragonfly の entity/lightning.go にならう:
//! 落ちた所の横 3・上 6 の箱の中の生き物に 5 の傷と 8 秒の火、ノーマル以上で足元に火。音は雷と爆発。
//! 雷のエンティティは 1 秒で消す（見た目はクライアントが描く）。

use super::*;
use crate::game::survival;

pub struct Bolt {
    pub rid: u64,
    pub age: u32,
    viewers: HashSet<ConnId>,
}

fn add_packet(rid: u64, p: [f32; 3]) -> Vec<u8> {
    packet(13, |w| {
        w.vari64(rid as i64).varu64(rid).string("minecraft:lightning_bolt");
        w.vec3(p).vec3([0.0; 3]).f32(0.0).f32(0.0).f32(0.0).f32(0.0);
        w.varu32(0); // 属性
        w.varu32(0); // メタデータ
        w.varu32(0).varu32(0);
        w.varu32(0);
        w.bool(false);
    })
}

/// p（足元）に雷を落とす。by は召雷で落とした人（死因の相手）。
pub fn strike(m: &mut Mobs, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, p: [f32; 3], by: Option<ConnId>) {
    let rid = shared.next_entity_id();
    let viewers: HashSet<ConnId> = sessions.iter().filter(|(_, o)| o.state == State::InGame && o.wants_chunk((p[0].floor() as i32) >> 4, (p[2].floor() as i32) >> 4)).map(|(&i, _)| i).collect();
    send_to(out, &viewers, &add_packet(rid, p));
    out.broadcast(sessions, &mob_sound("thunder", p, "minecraft:lightning_bolt"), None);
    out.broadcast(sessions, &mob_sound("explode", p, "minecraft:lightning_bolt"), None);
    let inside = |q: [f32; 3], h: f32| (q[0] - p[0]).abs() <= 3.0 && (q[2] - p[2]).abs() <= 3.0 && q[1] + h >= p[1] - 0.5 && q[1] <= p[1] + 6.0;
    let by_name = by.and_then(|b| sessions.get(&b).map(|s| s.identity.display_name.clone()));
    for (_, s) in sessions.iter_mut() {
        if s.state != State::InGame || s.dead {
            continue;
        }
        let feet = [s.position[0], s.position[1] - 1.62, s.position[2]];
        if !inside(feet, 1.8) {
            continue;
        }
        let src = survival::Source { key: "death.attack.lightningBolt", armour: true, resistance: true, fire: false, attacker: by_name.clone() };
        survival::hurt(s, shared, 5.0, src);
        if s.body.fire_ticks < 160 && !s.dead {
            survival::set_on_fire(s, 160);
        }
    }
    for mb in m.list.values_mut() {
        if mb.dead.is_some() || !inside(mb.pos, mb.def().height) {
            continue;
        }
        // 銅のゴーレム: 傷まず、錆が 1 段取れる（damage_sensor。more.rs）
        if mb.def().special == super::newmob::Special::CopperGolem {
            super::more::struck(mb);
            continue;
        }
        mb.hurt(5.0, &Hit { player: by.map(|b| (b, 0)), fire: false, from: None, kb: 0.0, cause: "lightning" }, out);
        if !mb.def().fire_immune {
            mb.fire_ticks = mb.fire_ticks.max(160);
            mb.meta_dirty = true;
        }
    }
    // ノーマル以上で、足元が空気なら火を付ける
    if shared.body.difficulty() >= 2 && shared.body.gamerules.bool("dofiretick") {
        if let (Some(w), Some(fire)) = (shared.world(), shared.blocks.default_of("minecraft:fire").map(|b| b.network_hash)) {
            let b = [p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32];
            let below = [b[0], b[1] - 1, b[2]];
            let here = w.block_at(b, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
            let under = w.block_at(below, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
            // karo.blockChange（Fire。雷の火。source なし）
            if here == shared.air && under != shared.air && crate::script::kevents_blocks::guard(shared, crate::game::dim::current(), b, fire, crate::script::kevents_blocks::FIRE, &|| serde_json::Value::Null, || w.set_block(b, fire, &shared.blocks, shared.air, shared.fallback_block)) == Some(true) {
                out.broadcast(sessions, &pk::update_block(b, fire), None);
            }
        }
    }
    // 当たったブロック（足元の下）が銅なら錆が落ちる（ticking/copper.rs）
    let hit = [p[0].floor() as i32, (p[1] - 0.5).floor() as i32, p[2].floor() as i32];
    crate::game::ticking::copper::lightning(shared, sessions, out, hit, &mut m.rng);
    m.bolts.push(Bolt { rid, age: 0, viewers });
}

pub(super) fn tick(m: &mut Mobs, out: &mut Outbox) {
    for b in m.bolts.iter_mut() {
        b.age += 1;
        if b.age == 20 {
            send_to(out, &b.viewers, &pk::remove_actor(b.rid as i64));
        }
    }
    m.bolts.retain(|b| b.age < 20);
}
