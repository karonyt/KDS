//! エヴォーカー: 牙（輪・線）・ヴェックス・ウォロロの呪文、人から離れる動きと、牙そのもの（/summon evocation_fang も同じ）。
//!
//! 数は entities/evocation_illager.json の summon_entity・send_event・avoid_mob_type。BDS 1.26.70.3 で測った（12/24 bp/KaroCs1・KaroCs2。
//! 人を 2.5〜18 先に立たせて 700 tick）:
//! - 狙ってすぐ唱え始め、20 tick 後から牙。3 より近ければ輪: 半径 1.5 に 72 度おき 5 本、3 tick 後に半径 2.5 へ 45 度おき 8 本
//!   （どちらも相手の向きから数える）。3 以上なら線: 相手の向きへ 1.25 おきに 16 本を 1 tick に 1 本。相手がどこにいても 20 先まで届く
//! - 出る所と向きは唱え始めで決まる。途中で人が横や後ろへ動いても、線は初めの向きへ伸びる
//! - 牙が出るのは、その点のあるマスの角（端数を切り捨てた所）。足場は、自分と相手の高い方の足元の 1 つ上から、低い方の 1 つ下まで探す。
//!   探し始めのマスが埋まっていれば（高さ 2 の壁）出ない
//! - 牙は 2 回目の tick に 1 回だけ、横に 0.2 広げた箱に掛かった相手へ 6（人もモブも。bp/KaroCs4: 人は中心の差 0.9 で当たり 1.0 で外れる・
//!   高さは 0.8 のまま）。あとから踏んでも当たらない。印 78 は 22 から 1 tick に 2 ずつ減り、12 回目の tick に消える。振る合図と音もこの時
//! - ヴェックスは唱え始めの 100 tick 後に、半径 1 の 120 度おきに 3 体（足元の高さ）
//! - 次の呪文までの休みは、終わった呪文で決まる: 牙 5 秒・ヴェックス 17 秒・ウォロロ 5 秒。どの呪文も唱えない
//! - 唱えている間は動かない。休みの間だけ、近い人から離れる（avoid.rs）か歩き回る。近づいてはこない
//! - 唱え始めに cast.spell（足元）と、輪・ヴェックス・ウォロロは用意の音。輪は 5 本が出る時にも鳴る。唱えている間は印 42 と粒の色（77）
//!
//! 前は、5 秒おきに相手までの線へすぐ当たる牙を出し、12 まで近づいた。青い羊も赤くしなかった。

use super::ai::{self, Ctx};
use super::*;

pub const ID: &str = "minecraft:evocation_illager";
pub(crate) const FANG: &str = "minecraft:evocation_fang";
/// 牙の幅・高さと、当てる時に横へ広げる長さ
const FANG_W: f32 = 1.0;
const FANG_H: f32 = 0.8;
const FANG_REACH: f32 = 0.2;
/// 牙が見えている長さと、消えるまでの残り（78。1 tick に 2 ずつ減る）
const FANG_LIFE: u64 = 11;
const LIFE_TICKS: i32 = 22;
/// Java の牙は、噛む合図（born + 1）から 22 tick で閉じて沈む（EvokerFangs の lifeTicks）
const JAVA_LIFE: u64 = 24;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Spell {
    Ring,
    Line,
    Vex,
    Wololo,
}

impl Spell {
    /// 唱える長さ・終わってから次を唱えるまでの休み（tick）
    fn times(self) -> (u64, u64) {
        match self {
            Spell::Ring | Spell::Line => (40, 100),
            Spell::Vex => (100, 340),
            Spell::Wololo => (60, 100),
        }
    }

    /// 手から出る粒の色（particle_color。ARGB）
    fn color(self) -> i32 {
        let c: u32 = match self {
            Spell::Ring | Spell::Line => 0xff66_4d59,
            Spell::Vex => 0xffb3_b3cc,
            Spell::Wololo => 0xffb3_8033,
        };
        c as i32
    }

    /// 用意の音と、もう一度鳴る時（唱え始めから何 tick 目か）
    fn sound(self) -> (&'static str, u64) {
        match self {
            Spell::Ring => ("prepare.attack", 20),
            Spell::Line => ("", 0),
            Spell::Vex => ("prepare.summon", 100),
            Spell::Wololo => ("prepare.wololo", 0),
        }
    }
}

/// 唱えている呪文
#[derive(Clone, Debug)]
pub struct Cast {
    spell: Spell,
    /// 唱え始め（age）と、次に進める所（唱え始めから何 tick 目か）
    at: u64,
    next: u64,
    from: [f32; 3],
    /// 相手への向き（ラジアン。0 = +x、90 度 = +z）
    dir: f32,
    /// 牙の足場を探す高さ（自分と相手の足元の、低い方と高い方）
    low: f32,
    high: f32,
    /// ウォロロの羊
    sheep: u64,
}

/// 出ている牙と、呼んだヴェックスの寿命
#[derive(Default)]
pub struct Magic {
    fangs: Vec<Fang>,
    /// (rid, 次に 1 減る tick)
    timed: Vec<(u64, u64)>,
}

/// 出ている牙
struct Fang {
    rid: u64,
    /// 唱えたエヴォーカー（0 = コマンド）
    owner: u64,
    pos: [f32; 3],
    yaw: f32,
    dim: i32,
    /// 初めて動く tick（m.tick）
    born: u64,
    viewers: HashSet<ConnId>,
    /// 統合版の人からは消えた（Java の人には、閉じて沈むまで見せておく）
    gone: bool,
}

impl Magic {
    /// Java の人に見せる牙（番号・位置・向き・次元）。java/shot.rs
    pub(crate) fn shown(&self) -> impl Iterator<Item = (u64, [f32; 3], f32, i32)> + '_ {
        self.fangs.iter().map(|f| (f.rid, f.pos, f.yaw, f.dim))
    }

    /// @e・getEntities に入る牙（番号・位置・次元）。統合版の人から消えた物は入らない
    pub(crate) fn seen(&self) -> impl Iterator<Item = (u64, [f32; 3], i32)> + '_ {
        self.fangs.iter().filter(|f| !f.gone).map(|f| (f.rid, f.pos, f.dim))
    }

    /// その場で消す（/kill・remove()）。見ている人を返す
    pub(crate) fn take(&mut self, rid: u64) -> Option<HashSet<ConnId>> {
        let i = self.fangs.iter().position(|f| f.rid == rid && !f.gone)?;
        Some(self.fangs.swap_remove(i).viewers)
    }
}

/// 唱えている呪文の、Java 版の番号（SpellcasterIllager.IllagerSpell: 0 なし・1 ヴェックス・2 牙・3 羊の色。手元の粒の色になる）
pub(crate) fn java_spell(m: &Mob) -> u8 {
    m.ai.x.cast.as_ref().map_or(0, |c| match c.spell {
        Spell::Vex => 1,
        Spell::Ring | Spell::Line => 2,
        Spell::Wololo => 3,
    })
}

/// 唱えている間の印（flags 42）と、粒の色（metadata 77）
pub(super) fn casting(m: &Mob) -> (i64, i32) {
    m.ai.x.cast.as_ref().map_or((0, 0), |c| (1 << 42, c.spell.color()))
}

/// 狙う人を決めて、呪文を進める合図（spell）を出す
fn aim(m: &mut Mob, c: &mut Ctx, target: Option<PlayerView>) -> Option<PlayerView> {
    let mut target = target;
    if target.is_none() && (m.age == 5 || m.age > 5 && (c.tick + m.rid) % 10 == 0) {
        target = ai::find_player(m, c, m.def().follow, true).cloned();
        m.ai.target = target.as_ref().map(|p| p.id);
    }
    m.ai.x.spot = target.as_ref().map(|p| p.feet);
    let casting = m.ai.x.cast.is_some();
    // 狙う相手がいない間は、羊を探すだけ（10 tick ごと）
    if casting || m.age >= m.ai.x.cd.max(5) && (target.is_some() || (c.tick + m.rid) % 10 == 0) {
        c.actions.push(Action::New { mob: m.rid, act: newmob::Act::Spell });
    }
    target
}

/// 離れている間も、呪文のほうが先（evocation_illager.json: 呪文は priority 2〜3・avoid_mob_type は 5）。唱えていれば true（avoid::yields から）
pub(super) fn casts(m: &mut Mob, c: &mut Ctx) -> bool {
    let target = m.ai.target.and_then(|id| c.players.iter().find(|p| p.id == id && p.targetable)).cloned();
    aim(m, c, target);
    m.ai.x.cast.is_some()
}

/// 考え（ai::think から）。人から離れるのは avoid.rs
pub(super) fn think(m: &mut Mob, c: &mut Ctx, target: Option<PlayerView>) {
    let target = aim(m, c, target);
    if m.ai.x.cast.is_some() {
        m.ai.goal = None;
        m.ai.path.clear();
        // 唱えている間は相手を向かない（BDS 1.26.70.3 12/24 bp/KaroCs3: 20 回見て 0 回。前は体ごと向けていた）
        if target.is_some() {
            m.ai.look_at = None;
        }
        return;
    }
    if target.is_some() {
        // 唱えていない間も向かない（BDS 1.26.70.3 12/25 bp/KaroSho1: 人が 2.5・7・12 先にいて、300 tick の間、歩く向きのほかは 1 度も回らない）
        ai::wander(m, c, 0.6);
    } else {
        ai::idle_walk(m, c, 0.6);
    }
}

/// 毎 tick（mobs::tick から）: 牙と、呼んだヴェックスの寿命
pub(super) fn tick(m: &mut Mobs, ents: &mut Entities, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, difficulty: i32) {
    fangs(m, ents, shared, sessions, out, rng, difficulty);
    fade(m, out);
}

/// 呪文を選ぶ・進める（think の合図。Act::Spell）
pub(super) fn spell(m: &mut Mobs, rid: u64, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng) {
    if m.list.get(&rid).is_none_or(|x| x.dead.is_some() || x.health <= 0.0) || m.list[&rid].ai.x.cast.is_none() && !start(m, rid, out, rng) {
        return;
    }
    while m.list.get(&rid).is_some_and(|x| x.ai.x.cast.as_ref().is_some_and(|c| c.at + c.next <= x.age)) {
        step(m, rid, shared, sessions, out, rng);
    }
}

/// 次の呪文を選んで唱え始める
fn start(m: &mut Mobs, rid: u64, out: &mut Outbox, rng: &mut Rng) -> bool {
    let x = &m.list[&rid];
    let near = |t: &Mob, r: f32| t.dim == x.dim && t.dead.is_none() && t.health > 0.0 && ai::dist2(t.pos, x.pos) < r * r;
    let (spell, to, sheep) = if let Some(to) = x.ai.x.spot.filter(|_| x.ai.target.is_some()) {
        let fang = if ai::dist2(x.pos, to) < 9.0 { Spell::Ring } else { Spell::Line };
        // 重みは牙 3・ヴェックス 1。16 以内にヴェックスが 8 体いれば呼ばない
        let vexes = m.list.values().filter(|t| t.def().id == "minecraft:vex" && near(t, 16.0)).count();
        (if vexes < 8 && rng.range(0, 3) == 0 { Spell::Vex } else { fang }, to, 0)
    } else {
        // 狙う相手がいなければ、16 以内の青い羊を赤くする（send_event の wololo）
        let sheep = m.list.values().filter(|t| t.def().id == "minecraft:sheep" && t.color == 11 && near(t, 16.0)).min_by(|a, b| ai::dist2(a.pos, x.pos).total_cmp(&ai::dist2(b.pos, x.pos)));
        let Some(s) = sheep else { return false };
        (Spell::Wololo, s.pos, s.rid)
    };
    let (from, viewers) = (x.pos, x.viewers.clone());
    let cast = Cast { spell, at: x.age, next: 0, from, dir: (to[2] - from[2]).atan2(to[0] - from[0]), low: from[1].min(to[1]), high: from[1].max(to[1]), sheep };
    send_to(out, &viewers, &mob_sound("cast.spell", from, ID));
    if dbg() {
        eprintln!("エヴォーカー {rid}: {cast:?}");
    }
    let x = m.list.get_mut(&rid).unwrap();
    x.ai.x.cast = Some(Box::new(cast));
    x.meta_dirty = true;
    x.ai.goal = None;
    x.ai.path.clear();
    x.ai.x.scared = 0;
    x.ai.x.flee_from = None;
    if sheep != 0 {
        x.ai.look_at = Some([to[0], to[1] + 1.0, to[2]]);
    }
    true
}

/// 唱えている呪文を 1 tick 進める
fn step(m: &mut Mobs, rid: u64, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng) {
    let x = &m.list[&rid];
    let Some(c) = x.ai.x.cast.as_deref().cloned() else { return };
    let (t, dim, viewers) = (c.next, x.dim, x.viewers.clone());
    let at = |r: f32, a: f32| [c.from[0] + r * (c.dir + a).cos(), c.from[1], c.from[2] + r * (c.dir + a).sin()];
    let turn = std::f32::consts::TAU;
    match (c.spell, t) {
        (Spell::Ring, 20) => (0..5).for_each(|k| place(m, shared, sessions, out, rid, &viewers, dim, at(1.5, turn * k as f32 / 5.0), &c)),
        (Spell::Ring, 23) => (0..8).for_each(|k| place(m, shared, sessions, out, rid, &viewers, dim, at(2.5, turn * k as f32 / 8.0), &c)),
        (Spell::Line, 20..=35) => place(m, shared, sessions, out, rid, &viewers, dim, at(1.25 * (t - 19) as f32, 0.0), &c),
        (Spell::Vex, 100) => {
            if let Some(def) = tables().by_id.get("minecraft:vex").copied() {
                let _dim = crate::game::dim::enter(dim);
                for k in 0..3 {
                    let v = m.spawn(shared, def, at(1.0, turn * k as f32 / 3.0), c.dir.to_degrees() - 90.0, false);
                    // 30〜119 秒たつと、1 秒に 1 ずつ減る（add_damage_timer）
                    m.magic.timed.push((v, m.tick + 20 * rng.range(30, 119) as u64));
                }
            }
        }
        (Spell::Wololo, 40) => {
            if let Some(s) = m.list.get_mut(&c.sheep).filter(|s| s.dead.is_none() && s.color == 11) {
                s.color = 14;
                s.meta_dirty = true;
            }
        }
        _ => {}
    }
    let (name, again) = c.spell.sound();
    let (len, rest) = c.spell.times();
    let Some(x) = m.list.get_mut(&rid) else { return };
    if !name.is_empty() && (t == 0 || t == again) {
        send_to(out, &viewers, &mob_sound(name, x.pos, ID));
    }
    if t >= len {
        x.ai.x.cast = None;
        x.meta_dirty = true;
        x.ai.x.cd = x.age + rest;
    } else if let Some(c) = x.ai.x.cast.as_mut() {
        c.next += 1;
    }
}

/// 呪文の牙を 1 本: 足場があれば出す
#[allow(clippy::too_many_arguments)]
fn place(m: &mut Mobs, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, owner: u64, viewers: &HashSet<ConnId>, dim: i32, p: [f32; 3], c: &Cast) {
    let (x, z) = (p[0].floor() as i32, p[2].floor() as i32);
    let Some(y) = ground(m.terrain_in(dim), shared, x, z, c.high.floor() as i32 + 1, c.low.floor() as i32 - 1) else { return };
    let viewers: HashSet<ConnId> = viewers.iter().copied().filter(|v| sessions.contains_key(v)).collect();
    let now = m.tick;
    add(m, shared, out, owner, viewers, dim, [x as f32, y, z as f32], c.dir.to_degrees() - 90.0, now);
}

/// 牙の立つ高さ: top から下へ、下のマスの上が平らな所。top のマスが埋まっていれば無い
fn ground(t: &mut Terrain, shared: &Shared, x: i32, z: i32, top: i32, bottom: i32) -> Option<f32> {
    let full = |t: &mut Terrain, y: i32| t.boxes(shared, [x, y, z]).iter().any(|b| b[4] >= 1.0);
    if full(t, top) {
        return None;
    }
    let mut y = top;
    while y >= bottom {
        if full(t, y - 1) {
            let up = t.boxes(shared, [x, y, z]).iter().map(|b| b[4]).fold(0.0, f32::max);
            return Some(y as f32 + up);
        }
        y -= 1;
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn add(m: &mut Mobs, shared: &Shared, out: &mut Outbox, owner: u64, viewers: HashSet<ConnId>, dim: i32, pos: [f32; 3], yaw: f32, born: u64) {
    let rid = shared.next_entity_id();
    let p = packet(13, |w| {
        w.vari64(rid as i64).varu64(rid).string(FANG);
        w.vec3(pos).vec3([0.0; 3]).f32(0.0).f32(yaw).f32(yaw).f32(yaw);
        w.varu32(0);
        w.varu32(4);
        w.varu32(0).varu32(7).u8(7);
        w.vari64(0);
        w.varu32(53).varu32(3).u8(3).f32(FANG_W);
        w.varu32(54).varu32(3).u8(3).f32(FANG_H);
        w.varu32(78).varu32(2).u8(2);
        w.vari32(LIFE_TICKS);
        w.varu32(0).varu32(0);
        w.varu32(0);
        w.bool(false);
    });
    send_to(out, &viewers, &p);
    crate::script::events::other_spawned(rid, FANG, pos, dim);
    m.magic.fangs.push(Fang { rid, owner, pos, yaw, dim, born, viewers, gone: false });
}

/// /summon evocation_fang（BDS 1.26.70.3 で出せる）。64 以内の人に見せる
pub fn summon(m: &mut Mobs, shared: &Shared, sessions: &HashMap<ConnId, Session>, pos: [f32; 3], dim: i32, out: &mut Outbox) {
    let viewers = sessions.iter().filter(|(_, s)| s.state == State::InGame && s.dim == dim && (s.position[0] - pos[0]).powi(2) + (s.position[2] - pos[2]).powi(2) < 64.0 * 64.0).map(|(id, _)| *id).collect();
    let next = m.tick + 1;
    add(m, shared, out, 0, viewers, dim, pos, 0.0, next);
}

/// 牙の傷と、消える時
fn fangs(m: &mut Mobs, ents: &mut Entities, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, difficulty: i32) {
    if m.magic.fangs.is_empty() {
        return;
    }
    let now = m.tick;
    // 消える前の知らせ（entityRemove。雲・落ちるブロックと同じ）
    let ends: Vec<u64> = m.magic.fangs.iter().filter(|f| !f.gone && now >= f.born + FANG_LIFE).map(|f| f.rid).collect();
    for rid in ends {
        lend_removing(m, ents, rid, false);
    }
    let mut list = std::mem::take(&mut m.magic.fangs);
    for f in list.iter().filter(|f| (f.born..f.born + FANG_LIFE).contains(&now)) {
        let left = LIFE_TICKS - 2 * (now - f.born + 1) as i32;
        let p = packet(39, |w| {
            w.varu64(f.rid).varu32(1);
            w.varu32(78).varu32(2).u8(2);
            w.vari32(if left > 0 { left } else { -1 });
            w.varu32(0).varu32(0).varu64(0);
        });
        send_to(out, &f.viewers, &p);
    }
    for f in list.iter().filter(|f| now == f.born + 1) {
        let _dim = crate::game::dim::enter(f.dim);
        send_to(out, &f.viewers, &pk::actor_event(f.rid, 4, 0));
        send_to(out, &f.viewers, &mob_sound("throw", [f.pos[0], f.pos[1] + FANG_H / 2.0, f.pos[2]], FANG));
        send_to(out, &f.viewers, &mob_sound("fang", f.pos, FANG));
        // half = 相手の体の幅の半分、h = 高さ
        let wide = FANG_W / 2.0 + FANG_REACH;
        let touch = |p: [f32; 3], half: f32, h: f32| (p[0] - f.pos[0]).abs() < wide + half && (p[2] - f.pos[2]).abs() < wide + half && p[1] < f.pos[1] + FANG_H && p[1] + h > f.pos[1];
        for s in sessions.values_mut() {
            if s.state != State::InGame || s.dim != f.dim || s.dead || !matches!(s.game_mode, 0 | 2) || !touch([s.position[0], s.position[1] - 1.62, s.position[2]], 0.3, 1.8) {
                continue;
            }
            let attacker = (f.owner != 0).then(|| "%entity.evocation_illager.name".to_string());
            crate::game::survival::hurt(s, shared, 6.0, crate::game::survival::Source { key: "death.attack.indirectMagic", armour: false, resistance: true, fire: false, attacker });
        }
        // 邪悪な村人の仲間（illager・ヴェックス）には当たらない
        let hit: Vec<u64> = m
            .list
            .values()
            .filter(|x| x.dim == f.dim && x.dead.is_none() && x.stand.is_none() && x.hang.is_none() && x.def().vehicle.is_none() && !x.def().families.iter().any(|q| q == "illager" || q == "vex"))
            .filter(|x| touch(x.pos, x.size().0 / 2.0, x.size().1))
            .map(|x| x.rid)
            .collect();
        for r in hit {
            if m.list.contains_key(&f.owner) {
                mobfight::strike(m, f.owner, r, 6.0, "magic", difficulty, out, rng);
            } else if let Some(x) = m.list.get_mut(&r) {
                x.hurt(6.0, &Hit { player: None, fire: false, from: None, kb: 0.0, cause: "magic" }, out);
            }
        }
    }
    list.retain_mut(|f| {
        if !f.gone && now >= f.born + FANG_LIFE {
            f.gone = true;
            send_to(out, &f.viewers, &pk::remove_actor(f.rid as i64));
        }
        now < f.born + JAVA_LIFE
    });
    list.append(&mut m.magic.fangs);
    m.magic.fangs = list;
}

/// 呼ばれたヴェックス: 時間が来たら、1 秒ごとに 1 減る（vex.json の periodic_damage）
fn fade(m: &mut Mobs, out: &mut Outbox) {
    let now = m.tick;
    let Mobs { magic, list, .. } = m;
    magic.timed.retain_mut(|t| {
        if t.1 > now {
            return true;
        }
        t.1 = now + 20;
        let Some(x) = list.get_mut(&t.0).filter(|x| x.dead.is_none()) else { return false };
        x.hurt(1.0, &Hit { player: None, fire: false, from: None, kb: 0.0, cause: "none" }, out);
        true
    });
}
