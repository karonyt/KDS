//! 花火のロケット（ブロックに使って打ち上げる・クロスボウで撃つ・エリトラで飛びながら使う）。
//! 動きは BDS 1.26.70.3 で毎 tick の位置を測った（12/24 bp/KaroVh1・KaroFw1）:
//! - 手・ディスペンサー・スクリプトのどれで出しても、真上へ 0.02 で出て、毎 tick 速さ × 1.05・上へ + 0.03（ディスペンサーの向きは関係ない）。
//!   動く分は 0.051・0.084・0.117・0.154…。クロスボウで撃った物だけは、上の代わりに撃った向きへ同じ決まりで速くなる
//! - 横へも 1.05 倍ずつ速くなる（押すと、押した向きへ流れていく。前は押しても動かなかった）
//! - ブロックに当たると、その向きの速さだけ無くなる: 天井の下で止まったまま寿命まで残る（前は素通り）。水はそのまま通る。
//!   クモの巣では遅い（fluid_push::slowed）。モブは素通り
//! - 寿命は (Flight+1)×10 + 0〜5 + 0〜6 − 1 tick（Flight 0〜3 を 24 本ずつ）
//! 爆発は dragonfly の entity/firework*.go・item/firework.go にならう:
//! 爆発の星があれば、半径 5 の生き物に (星の数×2+5)×√((5−距離)/5) の傷。クロスボウの花火はまっすぐ飛び、当たったら爆発。

use super::*;
use crate::game::survival;

pub struct Rocket {
    pub rid: u64,
    pub pos: [f32; 3],
    pub vel: [f32; 3],
    age: u32,
    life: u32,
    /// アイテムの tag（Fireworks の Explosions・Flight）
    pub(crate) tag: Option<Compound>,
    owner: Option<ConnId>,
    /// 速くなる向き（ふつうは真上。クロスボウで撃った物は撃った向き）
    dir: [f32; 3],
    /// クロスボウで撃った（当たったら爆発する）
    shot: bool,
    pub(crate) dim: i32,
    /// エリトラで飛んでいる人に付いている
    pub(crate) attached: Option<ConnId>,
    owner_rid: i64,
    viewers: HashSet<ConnId>,
}

impl Rocket {
    /// 真上へ上げたのではない（クロスボウ・ディスペンサー）。Java 版では、この印で物の向きが変わる
    pub(crate) fn angled(&self) -> bool {
        self.dir != UP
    }
    /// スクリプトの Entity から見たようす
    pub fn view(&self) -> super::arrows::ProjView {
        super::arrows::ProjView { pos: self.pos, vel: self.vel, dim: self.dim, ty: "minecraft:fireworks_rocket", owner_conn: self.owner, owner_mob: None }
    }
    /// 消す（kill・remove）: 次の tick に星なしで終わる（傷も音もない）
    pub fn discard(&mut self) {
        self.tag = None;
        self.life = self.age;
    }
}

fn explosions(tag: &Option<Compound>) -> usize {
    match tag.as_ref().and_then(|t| t.compound("Fireworks")).and_then(|f| f.get("Explosions")) {
        Some(Value::List(_, l)) => l.len(),
        _ => 0,
    }
}

fn add_packet(r: &Rocket) -> Vec<u8> {
    let item = {
        let mut c = Compound::new();
        c.insert("Name", Value::String("minecraft:firework_rocket".into()));
        c.insert("Count", Value::Byte(1));
        c.insert("Damage", Value::Short(0));
        if let Some(tag) = &r.tag {
            c.insert("tag", Value::Compound(tag.clone()));
        }
        c
    };
    packet(13, |w| {
        w.vari64(r.rid as i64).varu64(r.rid).string("minecraft:fireworks_rocket");
        w.vec3(r.pos).vec3(r.vel).f32(90.0).f32(0.0).f32(0.0).f32(0.0);
        w.varu32(0);
        let ty = |w: &mut Writer, key: u32, t: u32| {
            w.varu32(key).varu32(t).u8(t as u8);
        };
        let attached = r.attached.is_some();
        w.varu32(3 + 2 * attached as u32);
        ty(w, 0, 7);
        w.vari64(1 << 48);
        ty(w, 5, 7);
        w.vari64(r.owner_rid);
        // 16 = 見た目の花火（アイテムの NBT）
        ty(w, 16, 5);
        nbt::write_root(w, Enc::Network, "", &Value::Compound(item));
        if attached {
            // 18 = 付いている人（dragonfly が使う CustomDisplay。クライアントはこの人を花火の速さで押す）
            ty(w, 18, 7);
            w.vari64(r.owner_rid);
            // 141 = 打った人（FireworkShooterID）
            ty(w, 141, 7);
            w.vari64(r.owner_rid);
        }
        w.varu32(0).varu32(0);
        w.varu32(0);
        w.bool(false);
    })
}

/// 体の箱（幅・高さ）
const SIZE: f32 = 0.25;
const UP: [f32; 3] = [0.0, 1.0, 0.0];

fn life(flight: u32, rng: &mut Rng) -> u32 {
    (flight + 1) * 10 + rng.range(0, 5) as u32 + rng.range(0, 6) as u32 - 1
}

/// 打ち上げる（真上へ）。attached はエリトラで飛びながら使った人（その人に付いて飛ぶ）
#[allow(clippy::too_many_arguments)]
pub fn launch(ents: &mut Entities, sessions: &HashMap<ConnId, Session>, shared: &Shared, owner: Option<ConnId>, from: [f32; 3], tag: Option<Compound>, attached: Option<ConnId>, out: &mut Outbox, rng: &mut Rng) {
    let rid = launch_quiet(ents, sessions, shared, owner, from, UP, false, tag, attached, out, rng);
    if let Some(r) = ents.mobs.rockets.get(&rid) {
        send_to(out, &r.viewers, &mob_sound("launch", from, "minecraft:fireworks_rocket"));
    }
}

/// ディスペンサーから。向きは出る所だけ（飛ぶのは真上）。音 launch は ent なし。
pub fn launch_dispensed(ents: &mut Entities, sessions: &HashMap<ConnId, Session>, shared: &Shared, from: [f32; 3], tag: Option<Compound>, out: &mut Outbox, rng: &mut Rng) {
    let rid = launch_quiet(ents, sessions, shared, None, from, UP, false, tag, None, out, rng);
    if let Some(r) = ents.mobs.rockets.get(&rid) {
        send_to(out, &r.viewers, &mob_sound("launch", from, ""));
    }
}

/// 花火を出す（音は鳴らさない）。
#[allow(clippy::too_many_arguments)]
fn launch_quiet(ents: &mut Entities, sessions: &HashMap<ConnId, Session>, shared: &Shared, owner: Option<ConnId>, from: [f32; 3], dir: [f32; 3], shot: bool, tag: Option<Compound>, attached: Option<ConnId>, out: &mut Outbox, rng: &mut Rng) -> u64 {
    let flight = tag.as_ref().and_then(|t| t.compound("Fireworks")).and_then(|f| f.int("Flight")).unwrap_or(1).clamp(0, 3) as u32;
    let life = life(flight, rng);
    let rid = shared.next_entity_id();
    let viewers: HashSet<ConnId> = sessions.iter().filter(|(_, o)| o.state == State::InGame && o.wants_chunk((from[0].floor() as i32) >> 4, (from[2].floor() as i32) >> 4)).map(|(&i, _)| i).collect();
    let owner_rid = owner.and_then(|o| sessions.get(&o)).map(|s| s.runtime_id as i64).unwrap_or(-1);
    let vel = if shot { dir.map(|x| x * 0.03 + (rng.f32() - 0.5) * 0.004) } else { dir.map(|x| x * 0.02) };
    let r = Rocket { rid, pos: from, vel, age: 0, life, tag, owner, dir, shot, dim: crate::game::dim::current(), attached, owner_rid, viewers };
    send_to(out, &r.viewers, &add_packet(&r));
    crate::script::events::other_spawned(rid, "minecraft:fireworks_rocket", from, crate::game::dim::current());
    ents.mobs.rockets.insert(rid, r);
    rid
}

/// クロスボウで撃つ花火（BDS 1.26.70.3 で向き 3 通りを測った）: 目の高さから、向き × 0.03 のゆっくりした速さで出て、
/// 毎 tick 速さ × 1.05 + 向き × 0.03 で速くなる。launch の音は 1 回動いたあとの位置で（種類なし）。
/// 床・天井をかすめると滑る（爆発しない）。寿命は手で打ち上げるのと同じ。
#[allow(clippy::too_many_arguments)]
pub fn launch_shot(ents: &mut Entities, sessions: &HashMap<ConnId, Session>, shared: &Shared, owner: ConnId, from: [f32; 3], dir: [f32; 3], tag: Option<Compound>, out: &mut Outbox, rng: &mut Rng) {
    launch_quiet(ents, sessions, shared, Some(owner), from, dir, true, tag, None, out, rng);
}

/// お祝いの花火（襲撃に勝った村人。raid.rs）: 色をでたらめにした星 1 つ・Flight 0〜2 をまっすぐ上へ（モブの tick の中なので m に入れる）
pub(super) fn celebrate(m: &mut Mobs, shared: &Shared, sessions: &HashMap<ConnId, Session>, from: [f32; 3], out: &mut Outbox, rng: &mut Rng) {
    let mut star = Compound::new();
    star.insert("FireworkType", Value::Byte(rng.range(0, 4) as i8));
    star.insert("FireworkColor", Value::ByteArray(vec![rng.range(0, 15) as u8]));
    star.insert("FireworkFade", Value::ByteArray(vec![]));
    star.insert("FireworkFlicker", Value::Byte(0));
    star.insert("FireworkTrail", Value::Byte(0));
    let mut fw = Compound::new();
    fw.insert("Explosions", Value::List(10, vec![Value::Compound(star)]));
    let flight = rng.range(0, 2);
    fw.insert("Flight", Value::Byte(flight as i8));
    let mut tag = Compound::new();
    tag.insert("Fireworks", Value::Compound(fw));
    let life = life(flight as u32, rng);
    let rid = shared.next_entity_id();
    let viewers: HashSet<ConnId> = sessions.iter().filter(|(_, o)| o.state == State::InGame && o.dim == 0 && o.wants_chunk_in(0, (from[0].floor() as i32) >> 4, (from[2].floor() as i32) >> 4)).map(|(&i, _)| i).collect();
    let r = Rocket { rid, pos: from, vel: UP.map(|x| x * 0.02), age: 0, life, tag: Some(tag), owner: None, dir: UP, shot: false, dim: 0, attached: None, owner_rid: -1, viewers };
    send_to(out, &r.viewers, &add_packet(&r));
    send_to(out, &r.viewers, &mob_sound("launch", from, "minecraft:fireworks_rocket"));
    crate::script::events::other_spawned(rid, "minecraft:fireworks_rocket", from, 0);
    m.rockets.insert(rid, r);
}

/// ブロックに使った（clicked はブロックの上の当たった所）
pub fn use_on_block(ents: &mut Entities, sessions: &HashMap<ConnId, Session>, shared: &Shared, id: ConnId, at: [f32; 3], tag: Option<Compound>, out: &mut Outbox, rng: &mut Rng) {
    launch(ents, sessions, shared, Some(id), at, tag, None, out, rng);
}

pub(super) fn tick(m: &mut Mobs, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox) {
    if m.rockets.is_empty() {
        return;
    }
    let mut boom: Vec<u64> = vec![];
    let Mobs { rockets, terrain, terrain_x, list, buf, .. } = m;
    for r in rockets.values_mut() {
        r.age += 1;
        let _dim = crate::game::dim::enter(r.dim);
        let terrain = if r.dim == 0 { &mut *terrain } else { &mut terrain_x[crate::game::dim::idx(r.dim).max(1) - 1] };
        if let Some(a) = r.attached {
            match sessions.get(&a) {
                Some(s) if s.state == State::InGame && !s.dead && s.dim == r.dim => r.pos = s.position,
                _ => r.life = r.age,
            }
        } else {
            r.vel = [0, 1, 2].map(|i| r.vel[i] * 1.05 + r.dir[i] * 0.03);
            let h = SIZE / 2.0;
            let (lo, hi) = ([r.pos[0] - h, r.pos[1], r.pos[2] - h], [r.pos[0] + h, r.pos[1] + SIZE, r.pos[2] + h]);
            let slow = crate::game::fluid_push::slowed(shared, &mut |q| terrain.block(shared, q), lo, hi);
            if let Some(k) = slow {
                r.vel = [r.vel[0] * k[0], r.vel[1] * k[1], r.vel[2] * k[0]];
            }
            let mv = physics::move_box(terrain, shared, r.pos, SIZE, SIZE, r.vel, buf, false);
            // 当たった向きの速さだけ消す
            let mut hit = [false; 3];
            for i in 0..3 {
                if physics::blocked(r.pos[i], mv.pos[i] - r.pos[i], r.vel[i]) {
                    r.vel[i] = 0.0;
                    hit[i] = true;
                }
            }
            r.pos = mv.pos;
            if slow.is_some() {
                r.vel = [0.0; 3];
            }
            if r.shot {
                // クロスボウの花火: 壁・体に当たったら爆発する（床・天井では滑る）
                let next = r.pos;
                let hit_body = sessions.iter().any(|(&id, s)| {
                    Some(id) != r.owner && s.state == State::InGame && !s.dead && s.dim == r.dim && (next[0] - s.position[0]).abs() < 0.5 && (next[2] - s.position[2]).abs() < 0.5 && next[1] > s.position[1] - 1.72 && next[1] < s.position[1] + 0.3
                }) || list.values().any(|mb| {
                    let d = mb.def();
                    mb.dead.is_none() && mb.dim == r.dim && (next[0] - mb.pos[0]).abs() < d.width / 2.0 + 0.1 && (next[2] - mb.pos[2]).abs() < d.width / 2.0 + 0.1 && next[1] > mb.pos[1] - 0.1 && next[1] < mb.pos[1] + d.height
                });
                if hit_body || mv.hit_wall && (hit[0] || hit[2]) {
                    r.life = r.age;
                }
                if r.age == 1 {
                    send_to(out, &r.viewers, &mob_sound("launch", r.pos, ""));
                }
            }
        }
        if r.age >= r.life {
            boom.push(r.rid);
        } else if r.age % 2 == 0 && r.attached.is_none() {
            send_to(out, &r.viewers, &crate::proto::packets_cmd::move_actor_absolute(r.rid, r.pos, 0));
        }
    }
    for rid in boom {
        let Some(r) = m.rockets.remove(&rid) else { continue };
        let _dim = crate::game::dim::enter(r.dim);
        crate::script::events::owner_gone(rid);
        // 25 = 花火が開く
        send_to(out, &r.viewers, &pk::actor_event(r.rid, 25, 0));
        let n = explosions(&r.tag);
        // 星の無い花火は音がしない（BDS 1.26.70.3: 素の firework_rocket は launch だけ）
        if n > 0 {
            send_to(out, &r.viewers, &mob_sound("blast", r.pos, "minecraft:fireworks_rocket"));
        }
        send_to(out, &r.viewers, &pk::remove_actor(r.rid as i64));
        if n == 0 {
            continue;
        }
        let force = n as f32 * 2.0 + 5.0;
        let owner_name = r.owner.and_then(|o| sessions.get(&o).map(|s| s.identity.display_name.clone()));
        for (_, s) in sessions.iter_mut() {
            if s.state != State::InGame || s.dead || s.dim != r.dim {
                continue;
            }
            let c = [s.position[0], s.position[1] - 0.72, s.position[2]];
            let d = (0..3).map(|i| (c[i] - r.pos[i]).powi(2)).sum::<f32>().sqrt();
            if d > 5.0 {
                continue;
            }
            let dmg = force * ((5.0 - d) / 5.0).sqrt();
            survival::hurt(s, shared, dmg, survival::Source { key: "death.attack.fireworks", armour: true, resistance: true, fire: false, attacker: owner_name.clone() });
        }
        for mb in m.list.values_mut() {
            if mb.dead.is_some() || mb.dim != r.dim {
                continue;
            }
            let c = mb.center();
            let d = (0..3).map(|i| (c[i] - r.pos[i]).powi(2)).sum::<f32>().sqrt();
            if d > 5.0 {
                continue;
            }
            mb.hurt(force * ((5.0 - d) / 5.0).sqrt(), &Hit { player: r.owner.map(|o| (o, 0)), fire: false, from: Some(r.pos), kb: 0.0, cause: "fireworks" }, out);
        }
    }
}
