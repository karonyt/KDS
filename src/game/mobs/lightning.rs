//! 雷（/summon lightning_bolt・召雷のトライデント）。dragonfly の entity/lightning.go にならう:
//! 落ちた所の横 ±3・高さ 0〜9 の箱（in_bolt）に体が掛かる生き物に 5 の傷と 8 秒の火（防具立ては火だけ）、ノーマル以上で足元に火。音は雷と爆発。
//! 落ちている物と経験値の玉は、ネザライトの物も含めて消える（take_struck）。
//! 雷のエンティティは 1 秒で消す（見た目はクライアントが描く）。

use super::*;
use crate::game::survival;

pub struct Bolt {
    pub rid: u64,
    pub age: u32,
    viewers: HashSet<ConnId>,
    /// 落ちた避雷針（次元, 位置）
    rod: Option<(i32, [i32; 3])>,
}

/// 雷が当たるか。落ちた所の横 ±3・高さ 0〜9 の箱に、体の箱（足元 q・幅の半分 half・高さ h）が掛かっているか。
/// BDS 1.26.70.3（12/24 bp/KaroAs3）: 落ちている物（幅 0.25）は横 3.1 まで・3.2 は外、防具立て（0.5）は 3.2 まで・3.4 は外、トロッコ（0.98）は 3.4 まで・
/// 3.6 は外。四角なので斜めは 4.3 まで。上は 8 まで・9 は外、下は体の上の端が落ちた高さに届く物（防具立ては 1.5 下まで）。
/// 前は体の真ん中の点で横 3・上 6 までしか見ていなかった
pub fn in_bolt(p: [f32; 3], q: [f32; 3], half: f32, h: f32) -> bool {
    (q[0] - p[0]).abs() < 3.0 + half && (q[2] - p[2]).abs() < 3.0 + half && q[1] + h > p[1] && q[1] < p[1] + 9.0
}

/// 落ちた雷（次元・所・雷の番号）。落ちている物と経験値の玉を消すのは entities.rs（ここからは見えない）
static STRUCK: std::sync::Mutex<Vec<(i32, [f32; 3], u64)>> = std::sync::Mutex::new(Vec::new());

/// この tick に落ちた雷を取り出す。番号が雷より後の物（雷で壊れたトロッコが落とした物など）は消さない
pub fn take_struck() -> Vec<(i32, [f32; 3], u64)> {
    let mut s = STRUCK.lock().unwrap();
    if s.is_empty() { vec![] } else { std::mem::take(&mut *s) }
}

/// 避雷針の powered_bit を変える
fn set_rod(shared: &Shared, p: [i32; 3], on: bool) -> bool {
    use crate::game::blocks::state;
    let Some(w) = shared.world() else { return false };
    let Some(r) = w.block_at(p, &shared.blocks, shared.air, shared.fallback_block) else { return false };
    if !state::short(&shared.blocks, r).ends_with("lightning_rod") {
        return false;
    }
    let to = state::set(&shared.blocks, r, &[("powered_bit", state::V::B(on))]);
    to != r && w.set_block(p, to, &shared.blocks, shared.air, shared.fallback_block)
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

/// 光と音だけの雷（スケルトンホースの罠が開く時。horse_trap.rs）。傷つけず、火も付けない
pub(super) fn flash(m: &mut Mobs, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, p: [f32; 3]) {
    let rid = shared.next_entity_id();
    let viewers: HashSet<ConnId> = sessions.iter().filter(|(_, o)| o.state == State::InGame && o.wants_chunk((p[0].floor() as i32) >> 4, (p[2].floor() as i32) >> 4)).map(|(&i, _)| i).collect();
    send_to(out, &viewers, &add_packet(rid, p));
    crate::script::events::other_spawned(rid, "minecraft:lightning_bolt", p, crate::game::dim::current());
    out.broadcast(sessions, &mob_sound("thunder", p, "minecraft:lightning_bolt"), None);
    out.broadcast(sessions, &mob_sound("explode", p, "minecraft:lightning_bolt"), None);
    m.bolts.push(Bolt { rid, age: 0, viewers, rod: None });
}

/// p（足元）に雷を落とす。by は召雷で落とした人（死因の相手）。
pub fn strike(m: &mut Mobs, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, p: [f32; 3], by: Option<ConnId>) {
    let rid = shared.next_entity_id();
    let viewers: HashSet<ConnId> = sessions.iter().filter(|(_, o)| o.state == State::InGame && o.wants_chunk((p[0].floor() as i32) >> 4, (p[2].floor() as i32) >> 4)).map(|(&i, _)| i).collect();
    send_to(out, &viewers, &add_packet(rid, p));
    // BDS 1.26.70.3 12/22: 雷も afterEvents.entitySpawn に出る（/summon・自然の雷とも。前は知らせていなかった）
    crate::script::events::other_spawned(rid, "minecraft:lightning_bolt", p, crate::game::dim::current());
    out.broadcast(sessions, &mob_sound("thunder", p, "minecraft:lightning_bolt"), None);
    out.broadcast(sessions, &mob_sound("explode", p, "minecraft:lightning_bolt"), None);
    let dim = crate::game::dim::current();
    STRUCK.lock().unwrap().push((dim, p, rid));
    let by_name = by.and_then(|b| sessions.get(&b).map(|s| s.identity.display_name.clone()));
    for (_, s) in sessions.iter_mut() {
        // 次元も見る（前は見ておらず、地上の雷が、同じ座標のネザーにいる人やモブにも当たっていた）
        if s.state != State::InGame || s.dead || s.dim != dim {
            continue;
        }
        let feet = [s.position[0], s.position[1] - 1.62, s.position[2]];
        if !in_bolt(p, feet, 0.3, 1.8) {
            continue;
        }
        let src = survival::Source { key: "death.attack.lightningBolt", armour: true, resistance: true, fire: false, attacker: by_name.clone() };
        survival::hurt(s, shared, 5.0, src);
        if s.body.fire_ticks < 160 && !s.dead {
            survival::set_on_fire(s, 160);
        }
    }
    let mut turn: Vec<(u64, u64, &'static str)> = vec![];
    let peaceful = shared.body.difficulty() == 0;
    // 罠の骨の馬と乗り手は雷で傷まない（horse_trap.rs）
    let proof: Vec<u64> = m.list.values().filter(|x| super::horse_trap::storm_proof(m, x)).map(|x| x.rid).collect();
    for mb in m.list.values_mut() {
        let (w, h) = mb.size();
        if mb.dead.is_some() || mb.dim != dim || !in_bolt(p, mb.pos, w * 0.5, h) || proof.contains(&mb.rid) {
            continue;
        }
        // 銅のゴーレム: 傷まず、錆が 1 段取れる（damage_sensor。more.rs）
        if mb.def().special == super::newmob::Special::CopperGolem {
            super::more::struck(mb);
            continue;
        }
        // 雷で変わるモブ（傷は受けない。entities の damage_sensor）: ブタ → ゾンビピグリン・村人 → ウィッチ（どちらも 0.5 秒後・ピースフルを除く）、
        // クリーパーは帯電、ムーシュルームは赤 ⇔ 茶。12/22 まで KDS はどれも変わらず、傷だけ受けていた
        let id = mb.def().id.as_str();
        let into = match id {
            "minecraft:pig" if !peaceful => Some("minecraft:zombie_pigman"),
            "minecraft:villager_v2" if !peaceful => Some("minecraft:witch"),
            _ => None,
        };
        if let Some(to) = into {
            turn.push((mb.rid, m.tick + 10, to));
            continue;
        }
        if id == "minecraft:creeper" {
            mb.charged = true;
            mb.meta_dirty = true;
            continue;
        }
        if id == "minecraft:mooshroom" {
            mb.variant = (mb.variant == 0) as i32;
            mb.meta_dirty = true;
            send_to(out, &mb.viewers, &said(mb, "convert_mooshroom", mb.pos));
            continue;
        }
        if mb.stand.is_none() {
            mb.hurt(5.0, &Hit { player: by.map(|b| (b, 0)), fire: false, from: None, kb: 0.0, cause: "lightning" }, out);
        }
        if !mb.fireproof() {
            mb.fire_ticks = mb.fire_ticks.max(160);
            mb.meta_dirty = true;
        }
    }
    TURN.lock().unwrap().extend(turn);
    // ノーマル以上で doFireTick がオンなら、足元と、まわり 3×3×3 のでたらめな 4 マスに火を付ける（置くのは ticking/storm.rs の fires）。
    // BDS 1.26.70.3 12/22・bp/KaroLgt・KaroLgu: 中心は必ず・ほかは平均 1.09 か所（0〜4）で上下の段にもつく。延焼オフ・イージー以下は 0
    if shared.body.difficulty() >= 2 && shared.body.gamerules.bool("dofiretick") {
        let b = [p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32];
        let mut f = FIRES.lock().unwrap();
        f.push((dim, b));
        for _ in 0..4 {
            f.push((dim, [b[0] + m.rng.range(-1, 1), b[1] + m.rng.range(-1, 1), b[2] + m.rng.range(-1, 1)]));
        }
    }
    let hit = [p[0].floor() as i32, (p[1] - 0.5).floor() as i32, p[2].floor() as i32];
    // 避雷針に落ちると 8 tick 点いて、レッドストーンの信号を出す（BDS 1.26.70.3 12/22・bp/Tickrs）
    let at = [p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32];
    let rod = [at, hit].into_iter().find(|q| set_rod(shared, *q, true));
    // 錆が落ちるのは当たった避雷針、無ければ足元のブロック
    crate::game::ticking::copper::lightning(shared, sessions, out, rod.unwrap_or(hit), &mut m.rng);
    m.bolts.push(Bolt { rid, age: 0, viewers, rod: rod.map(|q| (dim, q)) });
}

/// 雷でつける火（次元・マス）。次のブロックの tick で置く
pub static FIRES: std::sync::Mutex<Vec<(i32, [i32; 3])>> = std::sync::Mutex::new(Vec::new());

/// 雷に打たれて変わる途中のモブ（番号・変わる tick・変わる先）
static TURN: std::sync::Mutex<Vec<(u64, u64, &'static str)>> = std::sync::Mutex::new(Vec::new());

fn turn_tick(m: &mut Mobs, shared: &Shared, out: &mut Outbox) {
    let due: Vec<(u64, u64, &'static str)> = {
        let mut t = TURN.lock().unwrap();
        if t.is_empty() {
            return;
        }
        let now = m.tick;
        let d = t.iter().filter(|x| x.1 <= now).copied().collect();
        t.retain(|x| x.1 > now);
        d
    };
    for (rid, _, into) in due {
        let Some(def) = super::tables().find(into) else { continue };
        let Some(x) = m.list.get(&rid).filter(|x| x.dead.is_none()) else { continue };
        let (pos, yaw, dim, name, baby, keep, viewers) = (x.pos, x.yaw, x.dim, x.name.clone(), x.is_baby(), x.persistent, x.viewers.clone());
        if into == "minecraft:zombie_pigman" {
            send_to(out, &viewers, &mob_sound("death", pos, "minecraft:pig"));
        }
        let _dim = crate::game::dim::enter(dim);
        m.remove(shared, rid, out);
        // 出たときの装備（ゾンビピグリンの金の剣）も付ける
        let nid = m.spawn_ex(shared, def, pos, yaw, keep, Some("minecraft:from_lightning"));
        if let Some(z) = m.list.get_mut(&nid) {
            z.dim = dim;
            z.name = name;
            z.on_ground = true;
            if baby && into == "minecraft:zombie_pigman" {
                z.baby_ticks = i32::MAX / 2;
            }
            z.meta_dirty = true;
        }
    }
}

pub(super) fn tick(m: &mut Mobs, shared: &Shared, out: &mut Outbox) {
    turn_tick(m, shared, out);
    for b in m.bolts.iter_mut() {
        b.age += 1;
        if b.age == 8 {
            if let Some((d, q)) = b.rod.take() {
                let _d = crate::game::dim::enter(d);
                set_rod(shared, q, false);
            }
        }
        if b.age == 20 {
            send_to(out, &b.viewers, &pk::remove_actor(b.rid as i64));
        }
    }
    m.bolts.retain(|b| b.age < 20);
}
