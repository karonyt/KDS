//! 残留ポーションの雲（area_effect_cloud）。dragonfly の entity/area_effect_cloud*.go にならう:
//! 半径 3・30 秒、半径は 1 tick に −0.005、誰かに効かせるたびに −0.5（0.5 未満で消える）。
//! 0.5 秒たってから 10 tick ごとに、中にいる生き物へ効果（続く効果は 1/4 の長さ、即時はそのまま）。
//! 同じ相手には 2 秒（即時の効果だけなら 0）あけて効かせる。
//! クライアントが自分で縮めないように、長さ・縮む速さはとても大きい/小さい値を送る（dragonfly と同じ）。
//! ドラゴンの息（dragon.rs・火の玉 arrows.rs）も同じ雲。BDS の dragon_fireball の spawn_aoe_cloud どおり
//! 半径 6・120 秒・potion 23・効かせても縮まない・同じ相手には 20 tick あける・撃ったもの（ドラゴン）には効かない・粒は dragonbreath。
//! 雲は出た次元の人・モブにだけ効く。

use super::*;
use crate::game::effects;

pub struct Cloud {
    pub rid: u64,
    pub pos: [f32; 3],
    /// スクリプトが付けた速さ（読めるだけで、雲は動かない）
    pub(super) vel: [f32; 3],
    meta: u32,
    radius: f32,
    age: u32,
    duration: u32,
    reapply: u32,
    /// 効かせた相手（プレイヤーは runtime id）→ 次に効かせてよい age
    targets: HashMap<u64, u32>,
    pub(super) viewers: HashSet<ConnId>,
    sent_radius: f32,
    /// 次元
    pub dim: i32,
    /// 効かせたときに縮む量（残留ポーションは 0.5・ドラゴンの息は 0）
    on_use: f32,
    /// 粒（DataParticle 63。None = ポーションの色の粒）
    particle: Option<i32>,
    /// 効かせない相手（撃ったモブ）
    owner: Option<u64>,
}

impl Cloud {
    /// Java の入口に見せる形: 半径・粒の色（ARGB。0 = 色なし）・ドラゴンの息か
    pub fn look(&self) -> (f32, i32, bool) {
        let fx = effects::potion_effects(self.meta);
        let c = if fx.is_empty() { 0 } else { effects::potion_colour(self.meta) };
        (self.radius, c, self.particle.is_some())
    }
}

/// 雲の形（spawn_with）
pub struct Opts {
    pub radius: f32,
    pub duration: u32,
    pub reapply: u32,
    pub on_use: f32,
    pub particle: Option<i32>,
    pub owner: Option<u64>,
}

/// ドラゴンの息の粒（ParticleType の DragonBreath。gophertunnel v1.63 の並び）
pub const PARTICLE_DRAGON_BREATH: i32 = 47;

fn write_meta(w: &mut Writer, c: &Cloud) {
    let ty = |w: &mut Writer, key: u32, t: u32| {
        w.varu32(key).varu32(t).u8(t as u8);
    };
    let fx = effects::potion_effects(c.meta);
    w.varu32(7 + c.particle.is_some() as u32);
    if let Some(p) = c.particle {
        ty(w, 63, 2);
        w.vari32(p);
    }
    ty(w, 0, 7);
    w.vari64(0);
    ty(w, 61, 3); // 半径
    w.f32(c.radius);
    ty(w, 95, 2); // 長さ
    w.vari32(i32::MAX);
    ty(w, 97, 3); // 縮む速さ
    w.f32(f32::MIN_POSITIVE);
    ty(w, 98, 3); // 効かせたときに縮む量
    w.f32(f32::MIN_POSITIVE);
    ty(w, 8, 2); // 色
    w.vari32(if fx.is_empty() { 0 } else { effects::potion_colour(c.meta) });
    ty(w, 9, 0); // ぼんやり
    w.u8(0);
}

fn add_packet(c: &Cloud) -> Vec<u8> {
    packet(13, |w| {
        w.vari64(c.rid as i64).varu64(c.rid).string("minecraft:area_effect_cloud");
        w.vec3(c.pos).vec3([0.0; 3]).f32(0.0).f32(0.0).f32(0.0).f32(0.0);
        w.varu32(0);
        write_meta(w, c);
        w.varu32(0).varu32(0);
        w.varu32(0);
        w.bool(false);
    })
}

fn meta_packet(c: &Cloud) -> Vec<u8> {
    packet(39, |w| {
        w.varu64(c.rid);
        write_meta(w, c);
        w.varu32(0).varu32(0);
        w.varu64(0);
    })
}

/// 残留ポーションが落ちた所に雲を出す。
pub fn spawn(m: &mut Mobs, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, p: [f32; 3], meta: u32) {
    let fx = effects::potion_effects(meta);
    let only_instant = !fx.is_empty() && fx.iter().all(|e| effects::is_instant(e.0));
    let o = Opts { radius: 3.0, duration: 600, reapply: if only_instant { 0 } else { 40 }, on_use: 0.5, particle: None, owner: None };
    spawn_with(m, shared, sessions, out, p, meta, o);
}

/// ドラゴンの息（BDS の dragon_fireball の雲。radius・duration は呼ぶ側で変えられる）
pub fn dragon_breath(radius: f32, duration: u32, owner: Option<u64>) -> Opts {
    Opts { radius, duration, reapply: 20, on_use: 0.0, particle: Some(PARTICLE_DRAGON_BREATH), owner }
}

/// 雲を出す（今の次元）。
pub fn spawn_with(m: &mut Mobs, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, p: [f32; 3], meta: u32, o: Opts) {
    let rid = shared.next_entity_id();
    let viewers: HashSet<ConnId> = sessions.iter().filter(|(_, x)| x.state == State::InGame && x.wants_chunk((p[0].floor() as i32) >> 4, (p[2].floor() as i32) >> 4)).map(|(&i, _)| i).collect();
    let dim = crate::game::dim::current();
    let c = Cloud { rid, pos: p, vel: [0.0; 3], meta, radius: o.radius, age: 0, duration: o.duration, reapply: o.reapply, targets: HashMap::new(), viewers, sent_radius: o.radius, dim, on_use: o.on_use, particle: o.particle, owner: o.owner };
    send_to(out, &c.viewers, &add_packet(&c));
    // cause は Born（BDS 1.26.70.3 12/23・bp/OpTu・OpVb: 残留ポーションの雲。ドラゴンの息の雲は測っていない）
    crate::script::events::other_spawned_as(rid, "minecraft:area_effect_cloud", p, dim, "Born");
    m.clouds.insert(rid, c);
}

pub(super) fn tick(m: &mut Mobs, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox) {
    if m.clouds.is_empty() {
        return;
    }
    let mut gone = vec![];
    let Mobs { clouds, list, .. } = m;
    for c in clouds.values_mut() {
        c.age += 1;
        c.radius -= 0.005;
        if c.age >= c.duration || c.radius < 0.5 {
            gone.push(c.rid);
            continue;
        }
        if c.age < 10 || c.age % 10 != 0 {
            continue;
        }
        let age = c.age;
        c.targets.retain(|_, until| *until > age);
        let fx = effects::potion_effects(c.meta);
        // 雲の箱（高さ 0.5）に体の箱が重なり、横の距離が半径以内
        let inside = |c: &Cloud, feet: [f32; 3], h: f32| {
            let (dx, dz) = (feet[0] - c.pos[0], feet[2] - c.pos[2]);
            (dx * dx + dz * dz).sqrt() <= c.radius && feet[1] <= c.pos[1] + 0.5 && feet[1] + h >= c.pos[1]
        };
        for s in sessions.values_mut() {
            if s.state != State::InGame || s.dead || s.dim != c.dim || c.targets.contains_key(&s.runtime_id) {
                continue;
            }
            if !inside(c, [s.position[0], s.position[1] - 1.62, s.position[2]], 1.8) {
                continue;
            }
            for &(id, amp, ticks) in &fx {
                if effects::is_instant(id) {
                    s.add_effect(id, amp, 1, true);
                } else if ticks / 4 > 0 {
                    s.add_effect(id, amp, ticks / 4, true);
                }
            }
            c.targets.insert(s.runtime_id, age + c.reapply);
            c.radius -= c.on_use;
        }
        for (&r, mb) in list.iter_mut() {
            if mb.dead.is_some() || mb.dim != c.dim || mb.boss || super::lifeless(mb) || Some(r) == c.owner || c.targets.contains_key(&r) || !inside(c, mb.pos, mb.size().1) {
                continue;
            }
            for &(id, amp, ticks) in &fx {
                let t = if effects::is_instant(id) { 1 } else { ticks / 4 };
                if t > 0 {
                    mb.add_effect(id, amp, t, true, out);
                }
            }
            c.targets.insert(r, age + c.reapply);
            c.radius -= c.on_use;
        }
        if c.radius < 0.5 {
            gone.push(c.rid);
        } else if (c.sent_radius - c.radius).abs() > 0.04 {
            c.sent_radius = c.radius;
            send_to(out, &c.viewers, &meta_packet(c));
        }
    }
    for rid in gone {
        lend_removing(m, ents, rid, false);
        if let Some(c) = m.clouds.remove(&rid) {
            send_to(out, &c.viewers, &pk::remove_actor(rid as i64));
        }
    }
}

/// ブロックに乗る座席の台（block_seat.rs）。実機で乗り姿勢（足を前に出す）を取らせるため、乗り物として知られているもの（既定はトロッコ）を、
/// 見えない印（フラグ 5）つきで出す。種類は環境変数 KARO_SEAT_ENT で変えられる（例 minecraft:area_effect_cloud・minecraft:boat）
pub fn hidden_add_packet(rid: u64, pos: [f32; 3]) -> Vec<u8> {
    let ident = std::env::var("KARO_SEAT_ENT").unwrap_or_else(|_| "minecraft:minecart".to_string());
    if ident == "minecraft:area_effect_cloud" {
        let c = Cloud { rid, pos, vel: [0.0; 3], meta: 0, radius: 0.0, age: 0, duration: 0, reapply: 0, targets: HashMap::new(), viewers: HashSet::new(), sent_radius: 0.0, dim: 0, on_use: 0.0, particle: None, owner: None };
        return add_packet(&c);
    }
    packet(13, |w| {
        w.vari64(rid as i64).varu64(rid).string(&ident);
        w.vec3(pos).vec3([0.0; 3]).f32(0.0).f32(0.0).f32(0.0).f32(0.0);
        w.varu32(0);
        let ty = |w: &mut Writer, key: u32, t: u32| {
            w.varu32(key).varu32(t).u8(t as u8);
        };
        w.varu32(1);
        ty(w, 0, 7);
        w.vari64(1 << 5); // INVISIBLE
        w.varu32(0).varu32(0);
        w.varu32(0);
        w.bool(false);
    })
}
