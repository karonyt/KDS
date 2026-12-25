//! 経験値: レベルと進み具合（バニラの式。dragonfly の entity/experience.go）と、経験値オーブ（minecraft:xp_orb）。
//! オーブは落ちている物と同じ動き（重力 0.04・空気抵抗 0.02・5 分で消える）。8 ブロック以内の人へ寄っていき、触れたら吸われる。
//!
//! 拾うまでの時間（BDS 1.26.70.3 12/23・gt-ops/OpXt・OpXu・OpXv。前は触れた・範囲に入った tick に必ず拾い、寄る速さも 2 倍だった）:
//! - 出てすぐ拾えない時間は無い（1 tick 目に拾うこともある）。拾える所にいる間、1 個ずつ別々に 1 tick あたり約 1/6 で拾う（足元・横 1 の 120 回で平均 6.6 tick・最大 30）
//! - 寄る相手はオーブごとに決まった間隔（12〜61 tick。番号順にずれる）で探す。天井・床・壁の向こうは、相手が決まってから拾う
//! - 寄り方は pull と ZONE

use super::entities::Dig;
use super::players::Outbox;
use super::session::{Session, Shared, State};
use crate::nethernet::server::ConnId;
use crate::proto::io::Writer;
use crate::proto::packets::{self as pk, packet};
use std::collections::HashMap;

/// level レベルまでに要る合計。
pub fn for_levels(level: i32) -> i32 {
    let l = level as f64;
    if level <= 16 {
        level * level + level * 6
    } else if level <= 31 {
        (l * l * 2.5 - 40.5 * l + 360.0) as i32
    } else {
        (l * l * 4.5 - 162.5 * l + 2220.0) as i32
    }
}

/// level レベルまでに要る合計（f64。2 万台のレベルでは i32 を超える）
pub fn for_levels_f(level: i32) -> f64 {
    let l = level as f64;
    if level <= 16 {
        l * l + l * 6.0
    } else if level <= 31 {
        (l * l * 2.5 - 40.5 * l + 360.0).trunc()
    } else {
        (l * l * 4.5 - 162.5 * l + 2220.0).trunc()
    }
}

/// level から次へ進むのに要る量。
pub fn for_level(level: i32) -> i32 {
    if level <= 15 {
        2 * level + 7
    } else if level <= 30 {
        5 * level - 38
    } else {
        9 * level - 158
    }
}

/// 合計からレベルと進み具合（0〜1）。
pub fn level_of(total: i32) -> (i32, f32) {
    let x = total.max(0) as f64;
    let (a, b, c) = if x <= for_levels(16) as f64 {
        (1.0, 6.0, 0.0)
    } else if x <= for_levels(31) as f64 {
        (2.5, -40.5, 360.0)
    } else {
        (4.5, -162.5, 2220.0)
    };
    let d = b * b - 4.0 * a * (c - x);
    let sol = if d > 0.0 { ((-b + d.sqrt()) / (2.0 * a)).max((-b - d.sqrt()) / (2.0 * a)) } else if d == 0.0 { -b / (2.0 * a) } else { 0.0 };
    let lvl = sol.trunc() as i32;
    // 浮動小数の誤差で境目がずれないよう、整数で確かめ直す
    let lvl = if for_levels(lvl + 1) <= total { lvl + 1 } else if for_levels(lvl) > total { (lvl - 1).max(0) } else { lvl };
    let need = for_level(lvl).max(1);
    (lvl, ((total - for_levels(lvl)) as f32 / need as f32).clamp(0.0, 1.0))
}

/// オーブの箱の幅の半分（水の判定と同じ 0.25 角。位置は箱の下の端）
const XP_HALF: f32 = 0.125;
/// 経験値を拾う範囲の、体の箱から横への広がり（BDS 1.26.70.3: 人の真ん中から 1.775 は拾い 1.925 は拾わない＝1.35〜1.5。間を取る）
const PICK_REACH: f32 = 1.425;
/// 上下に離れたオーブを拾える、目からの距離（BDS 1.26.70.3: 足元の 9 上＝目から 7.4 は拾い、14 上＝12.4 は拾わない。寄っていく距離と同じ 8 にする）
const PICK_FAR: f32 = 8.0;
/// 触れて拾う範囲（相手が決まっていなくても拾う）: 体の箱から横 1・上下 0.5（同 OpXt・OpXu: 真ん中から 1.4 は拾い 1.45 は拾わない・足元から上 2.2 は拾い 2.35 は拾わない）
const TOUCH: [f32; 2] = [1.0, 0.5];
/// 拾える所にいるオーブを 1 tick に拾う割合の分母
const PICK_ODDS: u64 = 6;
/// 相手まで横にこれより近いと、速さとは別に毎 tick 相手の体の真ん中まで 1/8 ずつ近づく（同 OpXv: 1.775 は近づき 1.823 はまだ）
const ZONE: f32 = 1.8;
/// 寄っていく先（足元から）
const MID: f32 = 0.9;

/// 寄る相手を探す間隔
fn scan_every(rid: u64) -> u32 {
    12 + (rid % 50) as u32
}

/// 相手への向き d（ブロック）に引かれて増える速さ。強さと割る長さは横の距離だけで決まる（同 OpXv: 横 3 で 0.0391・横 5 で 0.0141、
/// 人が 5 上なら縦に 0.0769 = 0.0391 × 5.9 / 3）
fn pull(d: [f32; 3]) -> [f32; 3] {
    let h = (d[0] * d[0] + d[2] * d[2]).sqrt();
    if h < ZONE || h >= 8.0 {
        return [0.0; 3];
    }
    let f = 0.1 * (1.0 - h / 8.0).powi(2) / h;
    d.map(|v| v * f)
}

/// 拾える所にいるか: Some(true) = 触れている・Some(false) = 相手が決まっていれば拾える（天井・床・壁の向こう）。eye は目の位置
fn reach(orb: [f32; 3], eye: [f32; 3]) -> Option<bool> {
    let side = (orb[0] - eye[0]).abs().max((orb[2] - eye[2]).abs()) - 0.3 - XP_HALF;
    let up = orb[1] - (eye[1] - 1.62);
    if side < TOUCH[0] && up < 1.8 + TOUCH[1] && up + 2.0 * XP_HALF > -TOUCH[1] {
        return Some(true);
    }
    let d2: f32 = (0..3).map(|i| (eye[i] - orb[i]).powi(2)).sum();
    (side < PICK_REACH && d2 <= PICK_FAR * PICK_FAR).then_some(false)
}

/// オーブの大きさの分け方（dragonfly の orbSplitSizes）。
const SPLIT: [i32; 11] = [2477, 1237, 617, 307, 149, 73, 37, 17, 7, 3, 1];

pub fn split(mut amount: i32) -> Vec<i32> {
    let mut v = vec![];
    while amount > 0 {
        let s = SPLIT.iter().copied().find(|&s| amount >= s).unwrap_or(1);
        v.push(s);
        amount -= s;
    }
    v
}

pub struct Orb {
    pub rid: u64,
    pub pos: [f32; 3],
    pub vel: [f32; 3],
    pub value: i32,
    pub age: u32,
    on_ground: bool,
    sent_pos: [f32; 3],
    /// 寄っていく相手
    target: Option<ConnId>,
    /// 次元（src/game/dim.rs）
    pub dim: i32,
}

/// オーブの一覧。中身は HashMap のまま使う。消す道（拾った・5 分・奈落・remove()・/kill）は全部 remove を通り、ここで
/// スクリプトの entityRemove（before・after）を出して、動的プロパティとタグを捨てる
#[derive(Default)]
pub struct OrbMap {
    map: HashMap<u64, Orb>,
    /// タグを付けたことのあるオーブ（tag= の探しは、これが空ならオーブを見ない）
    tagged: std::collections::HashSet<u64>,
}

impl std::ops::Deref for OrbMap {
    type Target = HashMap<u64, Orb>;
    fn deref(&self) -> &Self::Target {
        &self.map
    }
}

impl std::ops::DerefMut for OrbMap {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.map
    }
}

impl OrbMap {
    pub fn remove(&mut self, rid: &u64) -> Option<Orb> {
        self.take(*rid, false)
    }

    /// died: kill()・/kill（BDS 1.26.70.3 は entityDie も出す。12/23・bp/OpVb）
    fn take(&mut self, rid: u64, died: bool) -> Option<Orb> {
        let (pos, dim) = self.map.get(&rid).map(|o| (o.pos, o.dim))?;
        crate::script::events::light_removing(rid, ORB_ID, pos, dim, died);
        self.tagged.remove(&rid);
        self.map.remove(&rid)
    }

    /// タグが付いた
    pub fn mark(&mut self, rid: u64) {
        if self.map.contains_key(&rid) {
            self.tagged.insert(rid);
        }
    }

    pub fn any_tagged(&self) -> bool {
        !self.tagged.is_empty()
    }
}

pub const ORB_ID: &str = "minecraft:xp_orb";

#[derive(Default)]
pub struct Orbs {
    pub list: OrbMap,
}

fn add_actor(o: &Orb) -> Vec<u8> {
    packet(13, |w: &mut Writer| {
        w.vari64(o.rid as i64).varu64(o.rid).string("minecraft:xp_orb");
        w.vec3(o.pos).vec3(o.vel).f32(0.0).f32(0.0).f32(0.0).f32(0.0);
        w.varu32(0); // attributes
        // metadata: flags（重力 49）・Value 15（経験値の量で見た目が変わる）・幅と高さ
        let ty = |w: &mut Writer, key: u32, t: u32| {
            w.varu32(key).varu32(t).u8(t as u8);
        };
        w.varu32(4);
        ty(w, 0, 7);
        w.vari64(1 << 49);
        ty(w, 15, 2);
        w.vari32(o.value);
        ty(w, 53, 3);
        w.f32(0.25);
        ty(w, 54, 3);
        w.f32(0.25);
        w.varu32(0).varu32(0); // entity properties
        w.varu32(0); // links
        w.bool(false); // passenger of block
    })
}

fn move_abs(rid: u64, pos: [f32; 3], on_ground: bool) -> Vec<u8> {
    packet(18, |w: &mut Writer| {
        w.varu64(rid).u8(if on_ground { 1 } else { 0 }).vec3(pos).u8(0).u8(0).u8(0);
    })
}

fn broadcast(sessions: &HashMap<ConnId, Session>, out: &mut Outbox, p: &[u8]) {
    out.broadcast(sessions, p, None);
}

impl Orbs {
    /// 経験値をオーブにして出す（大きさで分ける）。
    pub fn spawn(&mut self, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, pos: [f32; 3], amount: i32, rng: &mut super::items::Rng) {
        for v in split(amount) {
            self.spawn_one(shared, sessions, out, pos, v, rng);
        }
    }

    /// 1 個だけ出す。スクリプトの entitySpawn は 1 個ごとに cause "Spawned"（BDS 1.26.70.3 12/23・bp/OpVb: 瓶・鉱石・モブ・spawnEntity・/summon）
    pub fn spawn_one(&mut self, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, pos: [f32; 3], value: i32, rng: &mut super::items::Rng) -> u64 {
        let rid = self.put(shared, sessions, out, pos, value, rng);
        crate::script::events::other_spawned(rid, ORB_ID, pos, super::dim::current());
        rid
    }

    /// 入れ替え・再起動の前のオーブを戻す（新しく出た物ではないので、知らせは出さない）
    pub fn restore(&mut self, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, pos: [f32; 3], amount: i32, rng: &mut super::items::Rng) {
        for v in split(amount) {
            self.put(shared, sessions, out, pos, v, rng);
        }
    }

    fn put(&mut self, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, pos: [f32; 3], value: i32, rng: &mut super::items::Rng) -> u64 {
        let rid = shared.next_entity_id();
        let vel = [(rng.f32() * 0.2 - 0.1) * 2.0, rng.f32() * 0.4, (rng.f32() * 0.2 - 0.1) * 2.0];
        let o = Orb { rid, pos, vel, value, age: 0, on_ground: false, sent_pos: pos, target: None, dim: super::dim::current() };
        broadcast(sessions, out, &add_actor(&o));
        self.list.insert(rid, o);
        rid
    }

    // ---- エンティティとして（スクリプトの Entity・コマンドの @e） ----

    pub fn view(&self, rid: u64) -> Option<super::mobs::arrows::ProjView> {
        self.list.get(&rid).map(|o| super::mobs::arrows::ProjView { pos: o.pos, vel: o.vel, dim: o.dim, ty: ORB_ID, owner_conn: None, owner_mob: None })
    }

    pub fn on_ground(&self, rid: u64) -> bool {
        self.list.get(&rid).is_some_and(|o| o.on_ground)
    }

    /// 速さを変える（applyImpulse・clearVelocity）
    pub fn set_vel(&mut self, rid: u64, v: [f32; 3]) -> bool {
        let Some(o) = self.list.get_mut(&rid) else { return false };
        o.vel = v;
        o.on_ground = false;
        true
    }

    /// 動かす（teleport・/tp）。速さは 0 になる（BDS 1.26.70.3 12/23・bp/OpVa）。行き先は今の次元
    pub fn teleport(&mut self, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, rid: u64, pos: [f32; 3]) -> bool {
        let Some(o) = self.list.get_mut(&rid) else { return false };
        let to = super::dim::current();
        let from = std::mem::replace(&mut o.dim, to);
        (o.pos, o.vel, o.sent_pos, o.on_ground, o.target) = (pos, [0.0; 3], pos, false, None);
        if from == to {
            broadcast(sessions, out, &crate::proto::packets_cmd::move_actor_absolute(rid, pos, 2));
        } else {
            {
                let _d = super::dim::enter(from);
                broadcast(sessions, out, &pk::remove_actor(rid as i64));
            }
            broadcast(sessions, out, &add_actor(o));
        }
        true
    }

    /// すぐ消す（remove()・kill()・/kill）
    pub fn discard(&mut self, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, rid: u64, died: bool) -> bool {
        let Some(o) = self.list.take(rid, died) else { return false };
        let _d = super::dim::enter(o.dim);
        broadcast(sessions, out, &pk::remove_actor(rid as i64));
        true
    }

    /// その次元のオーブを見せる。
    pub fn show_all(&self, id: ConnId, dim: i32, out: &mut Outbox) {
        for o in self.list.values().filter(|o| o.dim == dim) {
            out.push(id, add_actor(o));
        }
    }

    /// その次元のオーブを消して見せる（次元を変えた人へ）。
    pub fn hide_all(&self, id: ConnId, dim: i32, out: &mut Outbox) {
        for o in self.list.values().filter(|o| o.dim == dim) {
            out.push(id, pk::remove_actor(o.rid as i64));
        }
    }

    /// 1 tick 進める。吸った人の経験値を増やす。
    pub fn tick(&mut self, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox) {
        let owed: Vec<_> = sessions.values_mut().filter(|s| s.body.orb_xp > 0).map(|s| (std::mem::take(&mut s.body.orb_xp), s.position, s.dim)).collect();
        if self.list.is_empty() && owed.is_empty() {
            return;
        }
        let mut rng = super::items::Rng::new();
        for (n, pos, dim) in owed {
            let _dim = super::dim::enter(dim);
            self.spawn(shared, sessions, out, pos, n, &mut rng);
        }
        let mut gone = vec![];
        for o in self.list.values_mut() {
            // オーブの次元で動かす（src/game/dim.rs）
            let _dim = super::dim::enter(o.dim);
            let world = shared.world();
            o.age += 1;
            if o.age > 6000 {
                gone.push(o.rid);
                continue;
            }
            // 火・魂の火・溶岩に触れると 1 tick で消える（fluid_push::burns。BDS 1.26.70.3 12/24 bp/KaroAs2。サボテン・焚き火・マグマブロックでは残る）。前はどれでも残った
            if let Some(w) = world {
                let mut get = |q: [i32; 3]| w.block_at(q, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
                let (lo, hi) = ([o.pos[0] - XP_HALF, o.pos[1], o.pos[2] - XP_HALF], [o.pos[0] + XP_HALF, o.pos[1] + 2.0 * XP_HALF, o.pos[2] + XP_HALF]);
                if super::fluid_push::burns(shared, &mut get, lo, hi) > 0.0 {
                    gone.push(o.rid);
                    continue;
                }
            }
            // 寄る相手を探す（生きていて目から 8 ブロック以内、いちばん近い人。BDS は足元の 9 上＝目から 7.4 のオーブも寄ってくる）
            let alive = |s: &Session| s.state == State::InGame && !s.dead && s.game_mode != 6 && s.dim == o.dim;
            let near = |s: &Session| near_to(o.pos, s);
            if o.target.and_then(|t| sessions.get(&t)).is_none_or(|s| !alive(s) || near(s) > 64.0) {
                o.target = None;
                if o.age % scan_every(o.rid) == 0 {
                    o.target = sessions.iter().filter(|(_, s)| alive(s) && near(s) <= 64.0).min_by(|a, b| near(a.1).total_cmp(&near(b.1))).map(|(&id, _)| id);
                }
            }
            let goal = o.target.and_then(|t| sessions.get(&t)).map(|s| [s.position[0], s.position[1] - 1.62 + MID, s.position[2]]);
            if let Some(g) = goal {
                let p = pull([g[0] - o.pos[0], g[1] - o.pos[1], g[2] - o.pos[2]]);
                for i in 0..3 {
                    o.vel[i] += p[i];
                }
            }
            // ブロックに埋まったオーブ（ブロックを置かれた・ピストンで押された）は、落ちている物と同じに外へ出す（entities.rs の dig_out）。
            // BDS 1.26.70.3 12/25 bp/KaroAs4: 横は物と同じ（−0.25 → −0.625）。四方がふさがっていれば 2 tick おいて、1 tick に上の面までの残りの 1/4 ずつ
            // 上がる（石で 0.25・0.438・0.578 …。物の 0.272・0.477 とは違う）。焚き火などでは動かない。前は埋まったままだった
            let mut buried = false;
            if let Some(w) = world {
                let mut get = |q: [i32; 3]| w.block_at(q, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
                buried = super::fluid_push::box_hits(shared, &mut get, o.pos, XP_HALF, o.pos[1], 2.0 * XP_HALF);
                if buried {
                    let mut get = |q: [i32; 3]| {
                        let r = get(q);
                        if super::entities::is_arm(shared, r) || super::mobs::physics::is_moving(shared, r) { shared.air } else { r }
                    };
                    match super::entities::dig_out(shared, &mut get, [o.pos[0], o.pos[1] + XP_HALF, o.pos[2]]) {
                        Some(Dig::To(q)) => {
                            o.pos = [q[0], q[1] - XP_HALF, q[2]];
                            (o.vel[0], o.vel[2]) = (0.0, 0.0);
                            buried = false;
                        }
                        Some(Dig::Part(q)) => {
                            o.pos = [q[0], q[1] - XP_HALF, q[2]];
                            (o.vel[0], o.vel[2]) = (0.0, 0.0);
                        }
                        Some(Dig::Up(v)) => {
                            let (ground, rest) = (std::mem::take(&mut o.on_ground), o.vel == [0.0; 3]);
                            // v は 1/4 ×（残り + 0.25）。このあと重力の 0.04 が引かれるので、足しておく
                            o.vel = [0.0, if ground { 0.0 } else { v - 0.0625 + 0.04 }, 0.0];
                            if ground || rest {
                                continue;
                            }
                        }
                        _ => {}
                    }
                }
            }
            // 動く（空中と地面は落ちている物と同じ。水の中は流れに押されて浮く＝src/game/fluid_push.rs の orb_in_water）
            let wet = world.and_then(|w| {
                let mut get = |p: [i32; 3]| super::fluid_push::merge(shared, w.layers_at(p, &shared.blocks, shared.air, shared.fallback_block).unwrap_or((shared.air, shared.air)));
                super::fluid_push::touching(shared, &mut get, o.pos, 0.125, o.pos[1], 0.25)
                    .then(|| super::fluid_push::push(shared, &mut get, o.pos, 0.125, o.pos[1], 0.5) /* 高さ 0.5: 深い水で上のマスの水面まで数える */)
            });
            match wet {
                Some((depth, f)) if depth > 0.0 || o.vel[1] < -0.02 => super::fluid_push::orb_in_water(&mut o.vel, depth, f),
                _ => o.vel[1] -= 0.04,
            }
            // クモの巣・粉雪の中では遅い（fluid_push::slowed）
            let slow = world.and_then(|w| {
                let mut get = |q: [i32; 3]| w.block_at(q, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
                let (lo, hi) = ([o.pos[0] - XP_HALF, o.pos[1], o.pos[2] - XP_HALF], [o.pos[0] + XP_HALF, o.pos[1] + 2.0 * XP_HALF, o.pos[2] + XP_HALF]);
                super::fluid_push::slowed(shared, &mut get, lo, hi)
            });
            if let Some(k) = slow {
                o.vel = [o.vel[0] * k[0], o.vel[1] * k[1], o.vel[2] * k[0]];
            }
            let mut np = [o.pos[0] + o.vel[0], o.pos[1] + o.vel[1], o.pos[2] + o.vel[2]];
            o.on_ground = false;
            // ボーダーの柱で止まる（落ちている物と同じ。entities.rs）
            let free = super::mobs::physics::border_stop(shared, [o.pos[0], o.pos[2]], XP_HALF, [o.vel[0], o.vel[2]]);
            for (i, d) in [(0, free[0]), (2, free[1])] {
                if d != o.vel[i] {
                    np[i] = o.pos[i] + d;
                    o.vel[i] = 0.0;
                }
            }
            // 横と上の当たり判定（壁・天井を抜けない）。前は下（床）しか見ておらず、人へ寄るときに壁を抜けていた（12/17 運営「経験値オーブが壁を貫通する」）。
            // もう埋まっているオーブ（ピストン・置かれたブロック）は止めない（落ちている物と同じ）
            if let Some(w) = world {
                let mut get = |q: [i32; 3]| w.block_at(q, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
                let hits = |get: &mut dyn FnMut([i32; 3]) -> u32, c: [f32; 3]| super::fluid_push::box_hits(shared, &mut |q| get(q), c, XP_HALF, c[1], 2.0 * XP_HALF);
                if !buried {
                    if hits(&mut get, [np[0], o.pos[1], o.pos[2]]) {
                        np[0] = o.pos[0];
                        o.vel[0] = 0.0;
                    }
                    if hits(&mut get, [np[0], o.pos[1], np[2]]) {
                        np[2] = o.pos[2];
                        o.vel[2] = 0.0;
                    }
                    if o.vel[1] > 0.0 && hits(&mut get, [np[0], np[1], np[2]]) {
                        np[1] = o.pos[1];
                        o.vel[1] = 0.0;
                    }
                }
            }
            // 床: 体の四角（±XP_HALF）に掛かる箱の上面（落ちている物と同じ）。前は真ん中の列のいちばん高い箱だけを見ていて、柵や板ガラスの
            // 柱に当たっていない所でも 1.5 の高さで空中に止まり、柵の腕の上では止まらなかった（BDS 1.26.70.3 12/24 bp/KaroFn2）
            if let Some(w) = world.filter(|_| o.vel[1] <= 0.0) {
                let mut get = |q: [i32; 3]| w.block_at(q, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
                if let Some(top) = super::fluid_push::floor_top(shared, &mut get, [np[0], np[2]], XP_HALF, o.pos[1], np[1]) {
                    np[1] = top;
                    o.vel[1] = 0.0;
                    o.on_ground = true;
                }
            }
            // 相手のすぐ近く: 速さとは別に、体の真ん中まで 1/8 ずつ近づく（壁・天井・床は抜けない）
            if let Some(g) = goal.filter(|g| (g[0] - np[0]).hypot(g[2] - np[2]) < ZONE) {
                let hits = |c: [f32; 3], half: f32| {
                    world.is_some_and(|w| super::fluid_push::box_hits(shared, &mut |q| w.block_at(q, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air), c, half, c[1] + XP_HALF - half, 2.0 * half))
                };
                // 角がブロックにかかっているだけなら真ん中の点で見る。真ん中まで埋まっている（ピストン・置かれたブロック）ときだけ止めない
                let half = if hits(np, XP_HALF) { 0.01 } else { XP_HALF };
                let stuck = half < XP_HALF && hits(np, half);
                for i in [0, 2, 1] {
                    let mut to = np;
                    let mut d = [0.0; 3];
                    d[i] = (g[i] - np[i]) / 8.0;
                    let free = super::mobs::physics::border_stop(shared, [np[0], np[2]], XP_HALF, [d[0], d[2]]);
                    to[i] += [free[0], d[1], free[1]][i];
                    if stuck || !hits(to, half) {
                        np = to;
                    }
                }
            }
            if crate::world::terrain_gen::in_void(np[1]) {
                gone.push(o.rid);
                continue;
            }
            o.pos = np;
            // 地面の摩擦は足元のブロックの滑りやすさ × 0.98（落ちている物 entities.rs と同じ。Java の ExperienceOrb.tick も足元の friction × 0.98）。
            // 前は常に 0.6 で氷の上でも滑らず、水の入っていないボタン（水止め）のマスを勢いで越えられずに止まっていた
            // （12/17 #1547 資源1 -152734 160 -215362/-215360: 氷の水路の真ん中の両脇が乾いたボタン）
            let f = if o.on_ground {
                world
                    .and_then(|w| w.block_at([o.pos[0].floor() as i32, (o.pos[1] - 0.01).floor() as i32, o.pos[2].floor() as i32], &shared.blocks, shared.air, shared.fallback_block))
                    .map(|r| super::fluid_push::slipperiness(super::blocks::state::short(&shared.blocks, r)))
                    .unwrap_or(0.6)
                    * 0.98
            } else {
                0.98
            };
            o.vel[0] *= f;
            o.vel[2] *= f;
            o.vel[1] *= 0.98;
            if o.on_ground && o.vel[0].abs() < 0.003 && o.vel[2].abs() < 0.003 {
                o.vel[0] = 0.0;
                o.vel[2] = 0.0;
            }
            if slow.is_some() {
                o.vel = [0.0; 3];
            }
            let moved: f32 = (0..3).map(|i| (o.pos[i] - o.sent_pos[i]).powi(2)).sum();
            if moved > 0.0025 {
                o.sent_pos = o.pos;
                out.broadcast_later(move_abs(o.rid, o.pos, o.on_ground));
                // クライアントは経験値オーブを自分でも動かす（水の流れは入らない）。流されている間は速さも送る
                if wet.is_some_and(|(d, _)| d > 0.0) {
                    out.broadcast_later(crate::proto::packets::set_actor_motion(o.rid, o.vel, 0));
                }
            }
            // 吸われる（体の箱 0.6×1.8 とオーブの箱 0.25 が重なる）。寄っている人だけでなく、重なった人なら誰でも（前は寄る相手を 1 秒に 1 回しか探さず、足元に出たオーブは拾えなかった）。
            // 1 個ずつ別々に PICK_ODDS で当たりを引く（2 tick に 1 個のような間隔はない。BDS 1.26.70.3 は 1 tick に 4 個まとめて拾うこともある 12/23・OpXu）
            // 拾える範囲は体の箱を横に PICK_REACH・上下に 0.5 広げた所（壁 1 枚越しでも拾える）。BDS 1.26.70.3 で測った: ガラス・石 1 枚の向こうで
            // 壁に止まったオーブ（人の真ん中から横 1.625・1.70・1.775）は拾い、1.925・2.025・2 枚の壁の向こう（2.4 より遠い）は拾わない。
            // 前は体の箱に重なった物だけで、壁の向こうのオーブを拾えなかった（12/17 #1560 seam93「壁越しの回収が少ない」。0ddf6a39 でオーブが壁を抜けなくなってから）
            // 上下は体の箱と重なっていなくても、目から 8 以内なら拾う（天井・床越し）。BDS 1.26.70.3（12/23・gt-ops/OpXo・OpXp・OpXq）:
            // 横が合っていれば、足元の 2.5〜9 上（ガラス・石・厚さ 1〜4 の天井の上）と 2.75 下の床の下のオーブを、動かないまま拾った。14 上は拾わない。
            // 前は足元 +2.3 までで、天井の上にたまったオーブを下から拾えなかった（#1610）。オーブの動き（壁・天井を抜けない 12/17）は変えない
            // 向こう側の物は、寄る相手が決まるまで拾わない（同 OpXt: 天井の上のオーブは相手を探す tick より前に一度も拾わなかった）
            let picker = sessions
                .iter()
                .filter(|(_, s)| alive(s) && reach(o.pos, s.position).is_some_and(|touch| touch || o.target.is_some()))
                .min_by(|a, b| near_to(o.pos, a.1).total_cmp(&near_to(o.pos, b.1)))
                .map(|(&id, _)| id)
                .filter(|_| rng.next() % PICK_ODDS == 0);
            if let Some(tid) = picker {
                if let Some(s) = sessions.get_mut(&tid) {
                    let left = mend(s, shared, o.value);
                    if left > 0 {
                        s.add_experience(left);
                    }
                    s.body.xp_picked();
                    // 拾った音（LevelEvent 1051・オーブの所・data 0。BDS 1.26.70.3 で撮った: 消す前に送る。前は送らず無音だった 12/14 実機）
                    out.broadcast_later(pk::level_event(1051, o.pos, 0));
                    gone.push(o.rid);
                }
            }
        }
        for rid in gone {
            if let Some(o) = self.list.remove(&rid) {
                let _dim = super::dim::enter(o.dim);
                out.broadcast_later(pk::remove_actor(rid as i64));
            }
        }
        out.flush_broadcasts(sessions);
    }
}

fn near_to(p: [f32; 3], s: &Session) -> f32 {
    (0..3).map(|i| (s.position[i] - p[i]).powi(2)).sum()
}

/// 修繕（mending）: 経験値オーブを拾ったとき、修繕の付いた傷のある物（手・左手・防具）から 1 つを選び、1 点で耐久 2 を直す。
/// 余った分だけ経験値になる（直した耐久の半分を切り捨てて経験値から引く。BDS 1.26.70.3 で確かめた）。
fn mend(s: &mut Session, shared: &Shared, value: i32) -> i32 {
    use super::inventory::Inv;
    if value <= 0 {
        return value;
    }
    let damaged = |st: &Option<super::items::Stack>| -> bool {
        st.as_ref().is_some_and(|x| super::enchant::level(x, 26) > 0 && x.nbt.as_ref().and_then(|t| t.int("Damage")).unwrap_or(0) > 0)
    };
    // 0 = 手, 1 = 左手, 2.. = 防具
    let mut cand: Vec<usize> = Vec::new();
    let held = s.inv.held_slot as usize;
    if s.inv.main.get(held).is_some_and(|x| damaged(x)) {
        cand.push(0);
    }
    if s.inv.offhand.first().is_some_and(|x| damaged(x)) {
        cand.push(1);
    }
    for (i, a) in s.inv.armor.iter().enumerate() {
        if damaged(a) {
            cand.push(2 + i);
        }
    }
    if cand.is_empty() {
        return value;
    }
    let pick = cand[(super::items::Rng::new().f32() * cand.len() as f32) as usize % cand.len()];
    let slot: &mut Option<super::items::Stack> = match pick {
        0 => &mut s.inv.main[held],
        1 => &mut s.inv.offhand[0],
        n => &mut s.inv.armor[n - 2],
    };
    let Some(st) = slot.as_mut() else { return value };
    let mut tag = st.nbt.clone().unwrap_or_default();
    let dmg = tag.int("Damage").unwrap_or(0) as i32;
    let fix = (value * 2).min(dmg);
    tag.insert("Damage", crate::proto::nbt::Value::Int(dmg - fix));
    st.nbt = Some(tag);
    let st = slot.clone();
    match pick {
        0 => {
            s.inv.set(Inv::Main, held, st);
            s.resend_slot(held);
        }
        1 => {
            s.inv.set(Inv::Offhand, 0, st);
            let p = super::inventory::inventory_content(super::inventory::window::OFFHAND, &s.inv.offhand, &shared.tables);
            s.queue(p);
        }
        n => {
            s.inv.set(Inv::Armor, n - 2, st);
            let p = super::inventory::inventory_content(super::inventory::window::ARMOUR, &s.inv.armor, &shared.tables);
            s.queue(p);
        }
    }
    // 引く経験値は直した耐久の半分を切り捨て（BDS 1.26.70.3: Damage 1 の剣に 1 点 → 直って経験値も 1 入る。Damage 3 に 1 点 → Damage 1・経験値は入らない。
    // Damage 100 に 1 点×2 → 96。12/13 tools/use-cmp/mend.py）
    value - fix / 2
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 引かれる速さ・探す間隔・拾える範囲（BDS 1.26.70.3 12/23・gt-ops/OpXt〜OpXv の値）
    #[test]
    fn orb_pull_and_reach() {
        let near = |a: f32, b: f32| assert!((a - b).abs() < 0.0006, "{a} {b}");
        near(pull([-3.0, 0.9, 0.0])[0], -0.0391);
        near(pull([-5.0, 0.9, 0.0])[0], -0.0141);
        near(pull([-3.0, 5.9, 0.0])[1], 0.0769);
        near(pull([-3.0, 3.9, 0.0])[1], 0.0508);
        assert_eq!((pull([1.7, 0.9, 0.0]), pull([8.0, 0.9, 0.0]), pull([0.0; 3])), ([0.0; 3], [0.0; 3], [0.0; 3]));
        assert_eq!(((0..50).map(scan_every).min(), (0..50).map(scan_every).max()), (Some(12), Some(61)));
        // 足元 0 の人（目 1.62）
        let at = |x: f32, y: f32| reach([x, y, 0.0], [0.0, 1.62, 0.0]);
        assert_eq!([at(0.0, 0.0), at(1.4, 0.0), at(0.0, 2.2), at(0.0, -0.7)], [Some(true); 4]);
        // 壁・天井・床の向こう: 相手が決まってから（範囲は前と同じ）
        assert_eq!([at(1.45, 0.0), at(1.775, 0.0), at(0.0, 2.35), at(0.0, 9.0), at(1.6, 3.0), at(0.0, -4.0)], [Some(false); 6]);
        assert_eq!([at(1.925, 0.0), at(0.0, 14.0), at(2.4, 0.0), at(0.0, -7.0)], [None; 4]);
    }
}
