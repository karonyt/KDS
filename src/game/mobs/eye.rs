//! エンダーアイを投げる（minecraft:eye_of_ender_signal）。いちばん近い要塞へ飛ぶ。
//! 要塞の場所は <ワールド>/strongholds.json（`karo-world strongholds <ワールド>` が枠を探して書く）。karo は要塞を作らないので、
//! 表が無い・地上でない・要塞が無いときは投げない（バニラも要塞の無い世界では投げない）。
//! 飛び方は Java の EyeOfEnder と同じ形: 12 ブロックより遠ければ、その向きへ 12 先・8 上を目指す。80 tick で止まり、
//! 80% は物に戻る（落とす）・20% は割れる（LevelEvent 2003）。BDS の振る舞い（物を使う操作）は gt-join から試せず、確かめていない。

use super::*;

/// BDS 1.26.70.3（12/23・bp/OpVc）ではスクリプト・@e からも見える（arrows.rs の proj）
pub const EYE_ID: &str = "minecraft:eye_of_ender_signal";

pub struct Eye {
    pub rid: u64,
    pub pos: [f32; 3],
    pub vel: [f32; 3],
    target: [f32; 3],
    age: u32,
    breaks: bool,
    pub(super) viewers: HashSet<ConnId>,
    pub dim: i32,
}

#[derive(Default)]
pub struct Strongholds {
    loaded: bool,
    list: Vec<[f32; 3]>,
}

impl Strongholds {
    fn get(&mut self, shared: &Shared) -> &[[f32; 3]] {
        if !self.loaded {
            self.loaded = true;
            let root = shared.players_dir.parent().map(|p| p.join("strongholds.json"));
            if let Some(Ok(t)) = root.map(std::fs::read_to_string) {
                if let Ok(v) = serde_json::from_str::<Vec<[f32; 3]>>(&t) {
                    self.list = v;
                }
            }
            if dbg() {
                eprintln!("エンダーアイ: 要塞 {} 個を読んだ", self.list.len());
            }
        }
        &self.list
    }
}

fn add_packet(e: &Eye) -> Vec<u8> {
    packet(13, |w| {
        w.vari64(e.rid as i64).varu64(e.rid).string("minecraft:eye_of_ender_signal");
        w.vec3(e.pos).vec3(e.vel).f32(0.0).f32(0.0).f32(0.0).f32(0.0);
        w.varu32(0);
        w.varu32(1);
        w.varu32(0).varu32(7).u8(7);
        w.vari64(1 << 48); // 重力なし・当たり判定あり
        w.varu32(0).varu32(0);
        w.varu32(0);
        w.bool(false);
    })
}

/// 投げる（survival::click_air → Event::EnderEye）。投げたら true（物を減らすのはここ）。slot = 使った手の枠。
/// 前は今の手の枠から減らしていて、投げた直後に持ち替えると、持ち替えた先の物が 1 個減った
pub fn throw(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, slot: usize, out: &mut Outbox, rng: &mut Rng) -> bool {
    let Some(s) = sessions.get(&id) else { return false };
    if s.dim != 0 || !s.inv.get(crate::game::inventory::Inv::Main, slot).is_some_and(|h| shared.tables.name(h.id) == "minecraft:ender_eye") {
        return false;
    }
    let eye = crate::game::survival::eye_pos(s, shared);
    let from = [eye[0], eye[1] - 0.1, eye[2]];
    let Some(t) = ents.mobs.strongholds.get(shared).iter().copied().min_by(|a, b| {
        let da = (a[0] - from[0]).powi(2) + (a[2] - from[2]).powi(2);
        let db = (b[0] - from[0]).powi(2) + (b[2] - from[2]).powi(2);
        da.total_cmp(&db)
    }) else {
        if dbg() {
            eprintln!("エンダーアイ: 要塞が分からないので投げない");
        }
        return false;
    };
    // Java の signalTo
    let (dx, dz) = (t[0] - from[0], t[2] - from[2]);
    let d = (dx * dx + dz * dz).sqrt();
    let target = if d > 12.0 { [from[0] + dx / d * 12.0, from[1] + 8.0, from[2] + dz / d * 12.0] } else { t };
    let rid = shared.next_entity_id();
    let viewers: HashSet<ConnId> = sessions.iter().filter(|(_, o)| o.state == State::InGame && o.dim == 0 && o.wants_chunk((from[0].floor() as i32) >> 4, (from[2].floor() as i32) >> 4)).map(|(&i, _)| i).collect();
    let e = Eye { rid, pos: from, vel: [0.0; 3], target, age: 0, breaks: rng.range(0, 5) == 0, viewers, dim: 0 };
    send_to(out, &e.viewers, &add_packet(&e));
    send_to(out, &e.viewers, &mob_sound("throw", from, "minecraft:player"));
    if dbg() {
        eprintln!("エンダーアイ: {from:?} → 要塞 {t:?}（目指す {target:?}）割れる={}", e.breaks);
    }
    crate::script::events::other_spawned(rid, EYE_ID, e.pos, e.dim);
    ents.mobs.eyes.push(e);
    // 物を減らす
    let s = sessions.get_mut(&id).unwrap();
    if s.game_mode != 1 {
        if let Some(mut h) = s.inv.get(crate::game::inventory::Inv::Main, slot).cloned() {
            h.count -= 1;
            s.inv.set(crate::game::inventory::Inv::Main, slot, (h.count > 0).then_some(h));
            s.resend_slot(slot);
        }
    }
    true
}

pub(super) fn tick(m: &mut Mobs, ents: &mut Entities, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng) {
    if m.eyes.is_empty() {
        return;
    }
    let mut done = vec![];
    for (i, e) in m.eyes.iter_mut().enumerate() {
        e.pos = [0, 1, 2].map(|k| e.pos[k] + e.vel[k]);
        let horiz = (e.vel[0] * e.vel[0] + e.vel[2] * e.vel[2]).sqrt();
        let (dx, dz) = (e.target[0] - e.pos[0], e.target[2] - e.pos[2]);
        let d = (dx * dx + dz * dz).sqrt();
        let ang = dz.atan2(dx);
        let mut h = horiz + (d - horiz) * 0.0025;
        let mut vy = e.vel[1];
        if d < 1.0 {
            h *= 0.8;
            vy *= 0.8;
        }
        let j = if e.pos[1] < e.target[1] { 1.0 } else { -1.0 };
        e.vel = [ang.cos() * h, vy + (j - vy) * 0.015, ang.sin() * h];
        e.age += 1;
        if e.age % 2 == 0 {
            send_to(out, &e.viewers, &crate::proto::packets_cmd::move_actor_absolute(e.rid, e.pos, 0));
            send_to(out, &e.viewers, &pk::set_actor_motion(e.rid, e.vel, 0));
        }
        if e.age > 80 {
            done.push(i);
        }
    }
    for i in done.into_iter().rev() {
        let rid = m.eyes[i].rid;
        lend_removing(m, ents, rid, false);
        let e = m.eyes.swap_remove(i);
        let _d = crate::game::dim::enter(e.dim);
        send_to(out, &e.viewers, &pk::remove_actor(e.rid as i64));
        if e.breaks {
            send_to(out, &e.viewers, &pk::level_event(2003, e.pos, 0));
        } else if let Some(info) = shared.tables.by_name("minecraft:ender_eye") {
            let st = crate::game::items::Stack { id: info.id, meta: 0, count: 1, block_rid: 0, nbt: None, stack_id: 0 };
            ents.spawn_item(shared, sessions, out, st, e.pos, [0.0, 0.0, 0.0], 10);
        }
        let _ = rng;
    }
}
