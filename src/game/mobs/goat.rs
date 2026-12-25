//! ヤギ: 突進（goat.json の behavior.ram_attack）・固いブロックに当たると角笛を落とす・高く跳ぶ（behavior.jump_to_block）。
//!
//! 流れ（goat.json 1.26.70・minecraft.wiki「Goat」・BDS 1.26.70.3 で 1 tick ごとの位置と通信を撮った 12/25 bp/KaroGt1）:
//! - 相手（ヤギとガスト以外）のマスから東西南北へまっすぐ 4〜7 離れた、歩いて行ける所のうち、いちばん遠く・自分に近い所まで歩く
//! - 着くと相手の方を向き、印 97 と pre_ram を出して 22 tick 溜める。そのあとまっすぐ走る（12 tick ほどで 1 tick に 1.08 まで速くなる）
//! - 触れると傷 2（子 1。推測）・attack と ram_impact・大きな突き飛ばし（いまの半分 + 横 1.754・上 0.21）。防具立てには音だけで何も起きない。
//!   相手に当たると、そのすぐ後ろが石や原木でも角笛は落ちない（bp/KaroGt4: 28 回とも）
//! - 相手の場所の 1 手前まで走ったら止まる
//! - 突かれたモブは、ピグリン・ホグリンの仲間などのほかは仕返ししない（wiki）
//! - 角のある大人が、相手によけられて石・石炭と銅と鉄とエメラルドの鉱石・原木・氷塊に当たると、角を 1 本失って角笛を落とす（horn_break）。
//!   滑っている間に当たっても落ちる。同じヤギは 2 回とも落とし、3 回目からは落とさない（bp/KaroGt5: 7 種 × 2 個）。皮をはいだ原木・木（樹皮）・
//!   深層岩の鉱石・土では落ちない。子は落とさない。角は生え変わらない（wiki）
//! - 次の突進まで 30〜300 秒。叫ぶヤギは 5〜15 秒とあるが、attack_cooldown の 30〜40 秒が毎回付くので 32〜40 秒ごとだった（出てすぐの 1 回目だけ早い）
//! - 平和とクリエイティブの人は狙わない。小麦につられた・逃げている間はやめる（wiki）
//! - 高跳びは 30〜60 秒に 1 回

use super::ai::{self, Ctx};
use super::newmob::set_flag;
use super::*;
use crate::game::blocks::state;

pub const ID: &str = "minecraft:goat";
/// 印: 突進（FlagsTwo 97）・高跳び（103）
const F_RAMMING: u32 = 97;
const F_JUMP_GOAL: u32 = 103;
/// 溜めの長さ（印から走り出しまで）
const WIND: u64 = 22;
/// 走り始めからの速さ（1 tick に進む長さ。BDS の記録）。このあとは最後の速さのまま
const RUN: [f32; 13] = [0.01, 0.02, 0.06, 0.11, 0.19, 0.29, 0.4, 0.55, 0.71, 0.89, 1.0, 1.05, 1.08];
/// 走る長さの上限（tick）と、走り始める所の離れ（マス）
const RUN_MAX: u64 = 40;
const MIN: i32 = 4;
const MAX: i32 = 7;
/// 相手を探す広さ（within_radius 16）
const SEEK: f32 = 16.0;
/// 突き飛ばす速さ（横・上）。今の速さの半分に足す（BDS の SetActorMotion: 0.4 の吹き飛びの次に 1.754・0.21 が重なる。3 回とも同じ）
const PUSH: f32 = 1.754;
const UP: f32 = 0.21;

const WALK: u8 = 1;
const WINDUP: u8 = 2;
const RAM: u8 = 3;
const JUMP: u8 = 4;

#[derive(Default, Clone, Copy, Debug)]
pub struct Goat {
    /// 失った角の数（0〜2）
    lost: u8,
    st: u8,
    /// 狙っている相手（モブの番号か、人）
    prey: Option<ConnId>,
    /// 今の動きの終わり・次に突進してよい時・次に跳んでよい時（どれも age。0 = まだ決めていない）
    until: u64,
    cd: u64,
    jump: u64,
    /// 狙った相手の場所・走る向き・走り始める場所
    to: [f32; 3],
    dir: [f32; 2],
    from: [f32; 3],
    /// 跳び始めの速さ（1 tick に進む長さ）と、その時の age
    v: [f32; 3],
    at: u64,
    /// 相手の場所の手前まで来て、勢いで滑っている
    slide: bool,
    /// 走っていて壁に当たった（mod.rs の体の動きが書く）
    pub(super) wall: bool,
}

pub(super) fn screamer(m: &Mob) -> bool {
    m.variant == 1
}

/// 角の数（ActorData 122）
pub(super) fn horns(m: &Mob) -> i32 {
    if m.is_baby() { 0 } else { 2 - m.ai.goat.lost.min(2) as i32 }
}

/// 出た時のくじ: 叫ぶヤギ 2%・片方の角が無い 10%（minecraft.wiki「Goat」）
pub(super) fn born(m: &mut Mob, ev: &str, rng: &mut Rng) {
    if m.def().id == ID {
        set_screamer(m, ev.ends_with("born_screamer") || !ev.ends_with("born_default") && rng.below(100) < 2);
        m.ai.goat.lost = (rng.below(10) == 0) as u8;
    }
}

/// 叫ぶ子の生まれる割合（%。minecraft.wiki「Goat」の統合版: ふつうどうし 2・片方が叫ぶ 51・両方 98）
fn scream_odds(a: bool, b: bool) -> i32 {
    match (a, b) {
        (true, true) => 98,
        (false, false) => 2,
        _ => 51,
    }
}

/// 繁殖で生まれた（life.rs）
pub(super) fn bred(m: &mut Mobs, rid: u64, a: u64, b: u64, rng: &mut Rng) {
    if !m.list.get(&rid).is_some_and(|x| x.def().id == ID) {
        return;
    }
    let s = |r: u64| m.list.get(&r).is_some_and(screamer);
    let v = (rng.range(0, 99) < scream_odds(s(a), s(b))) as i32;
    m.list.get_mut(&rid).unwrap().variant = v;
}

/// 乳しぼりの音（叫ぶヤギは別: goat.json の milk.screamer）
pub(super) fn milk_sound(m: &Mob) -> &'static str {
    name_of(m, "milk_suspiciously", "milk.screamer")
}

/// 叫ぶヤギにする・戻す（goat.json の born_screamer・born_default）
pub(super) fn set_screamer(m: &mut Mob, on: bool) {
    m.variant = on as i32;
    m.meta_dirty = true;
    // 1 回目の待ちを決め直す
    m.ai.goat.cd = 0;
}

/// 溜め・突進・高跳びの途中（遠くの人からでも間引かない）
pub(super) fn busy(m: &Mob) -> bool {
    m.ai.goat.st != 0
}

/// 体が動いた（mod.rs。to = 動いた先）。横の壁をこするだけなら、壁に当たったことにしない
pub(super) fn moved(m: &mut Mob, to: [f32; 3], hit: bool) {
    let d = m.ai.goat.dir;
    let along = |x: f32, z: f32| x * d[0] + z * d[1];
    m.ai.goat.wall = hit && blocked(along(m.vel[0], m.vel[2]), along(to[0] - m.pos[0], to[2] - m.pos[2]));
}

/// 進むはずの長さの半分も進めなかったか
fn blocked(want: f32, got: f32) -> bool {
    want > 0.02 && got < want * 0.5
}

/// 次の突進までの tick。first = 出てから 1 回目
fn rest(m: &Mob, first: bool, rng: &mut Rng) -> u64 {
    let own = if screamer(m) { rng.range(100, 300) } else { rng.range(600, 6000) };
    own.max(if first { 0 } else { rng.range(600, 800) }) as u64
}

/// やめて、しばらくしてから相手を探し直す
fn drop_it(m: &mut Mob) {
    m.ai.goat.st = 0;
    m.ai.goat.cd = m.age + 40;
    m.ai.goal = None;
    m.ai.path.clear();
    set_flag(m, F_RAMMING, false);
}

fn stop(m: &mut Mob, rng: &mut Rng) {
    let r = rest(m, false, rng);
    m.ai.goat.st = 0;
    m.ai.goat.cd = m.age + r;
    set_flag(m, F_RAMMING, false);
}

/// 毎 tick の考えの頭（ai::think）。true なら、ほかの考えをしない
pub(super) fn think(m: &mut Mob, c: &mut Ctx) -> bool {
    if m.def().id != ID {
        return false;
    }
    let g = m.ai.goat;
    if g.cd == 0 {
        m.ai.goat.cd = m.age + rest(m, true, c.rng);
        m.ai.goat.jump = m.age + c.rng.range(600, 1200) as u64;
    }
    // 小麦につられた・逃げる・つながれた: やめる
    if matches!(g.st, WALK | WINDUP) && (m.ai.tempted.is_some() || m.ai.panic_until > m.age || m.mount.is_some() || m.leash.is_some()) {
        drop_it(m);
        return false;
    }
    match g.st {
        WALK => {
            if (m.pos[0] - g.from[0]).abs() < 0.4 && (m.pos[2] - g.from[2]).abs() < 0.4 && m.on_ground {
                still(m);
                m.ai.goat.st = WINDUP;
                m.ai.goat.until = m.age + WIND;
                set_flag(m, F_RAMMING, true);
                c.actions.push(Action::Noise { mob: m.rid, name: name_of(m, "pre_ram", "pre_ram.screamer"), at: m.pos, named: true });
                return true;
            }
            if m.age >= g.until {
                drop_it(m);
                return false;
            }
            ai::go_to(m, c, g.from, 1.0);
            ai::face(m);
            true
        }
        WINDUP => {
            still(m);
            let (dx, dz) = (g.to[0] - m.pos[0], g.to[2] - m.pos[2]);
            let l = dx.hypot(dz).max(1e-3);
            m.yaw = ai::rotlerp(m.yaw, (-dx.atan2(dz)).to_degrees(), 30.0);
            m.head_yaw = m.yaw;
            if m.age >= g.until {
                let s = &mut m.ai.goat;
                s.st = RAM;
                s.at = m.age;
                s.until = m.age + RUN_MAX;
                s.dir = [dx / l, dz / l];
                s.wall = false;
                s.slide = false;
            }
            true
        }
        RAM => {
            still(m);
            m.ai.stun = 0;
            m.yaw = (-g.dir[0]).atan2(g.dir[1]).to_degrees();
            m.head_yaw = m.yaw;
            if !g.slide {
                let v = RUN[((m.age - g.at) as usize).min(RUN.len() - 1)];
                m.vel[0] = g.dir[0] * v;
                m.vel[2] = g.dir[1] * v;
            }
            true
        }
        JUMP => {
            let k = (m.age - g.at) as f32;
            if m.on_ground && k >= 3.0 || k > 80.0 || c.t.is_water(c.sh, m.pos.map(|v| v.floor() as i32)) {
                m.ai.goat.st = 0;
                m.ai.goat.jump = m.age + c.rng.range(600, 1200) as u64;
                set_flag(m, F_JUMP_GOAL, false);
                c.actions.push(Action::New { mob: m.rid, act: newmob::Act::FrogLand });
                return false;
            }
            still(m);
            // 空気の抵抗は無く、横は同じ速さ・縦は 1 tick に 0.08 ずつ減る（BDS 1.26.70.3 12/25 bp/KaroGt2）
            m.vel = [g.v[0], g.v[1] - GRAVITY * k, g.v[2]];
            true
        }
        _ => leap(m, c),
    }
}

fn still(m: &mut Mob) {
    m.ai.goal = None;
    m.ai.path.clear();
    m.ai.look_at = None;
}

fn idle(m: &Mob) -> bool {
    m.on_ground && m.ai.tempted.is_none() && m.ai.mate.is_none() && m.ai.panic_until <= m.age && m.rider.is_none() && m.mount.is_none() && m.leash.is_none() && m.knot.is_none()
}

const GRAVITY: f32 = 0.08;
/// 跳ぶ tick だけ余分に上がる高さ
const KICK: f32 = 0.26;

/// 高く跳ぶ（goat.json の jump_to_block: search_width 10・search_height 10・minimum_path_length 8・cooldown 30〜60 秒）。
/// BDS 1.26.70.3（12/25 bp/KaroGt2）: 16 回とも 70 度か 80 度で、横 2.5〜7.5・高さ 1.4〜10.4。同じ高さの離れた所へも跳ぶ。
/// 歩くと 8 マスより短い行き先は選ばないので、高さの違う段か、離れた所だけにする（道は探さない）
fn leap(m: &mut Mob, c: &mut Ctx) -> bool {
    if m.age < m.ai.goat.jump || (m.age + m.rid) % 20 != 0 || !idle(m) || m.is_baby() {
        return false;
    }
    let base = m.pos.map(|v| v.floor() as i32);
    if c.t.is_water(c.sh, base) {
        return false;
    }
    for _ in 0..12 {
        let (dx, dz) = (c.rng.range(-7, 7), c.rng.range(-7, 7));
        let far = dx.abs() + dz.abs() >= 8;
        if !(6..=56).contains(&(dx * dx + dz * dz)) {
            continue;
        }
        let Some(dy) = (-5..=8).rev().find(|&dy: &i32| {
            let p = [base[0] + dx, base[1] + dy, base[2] + dz];
            let below = [p[0], p[1] - 1, p[2]];
            (far || dy.abs() >= 2) && c.t.passable(c.sh, p) && c.t.passable(c.sh, [p[0], p[1] + 1, p[2]]) && !c.t.is_water(c.sh, p) && c.t.standable(c.sh, below) && !c.t.is_water(c.sh, below)
        }) else {
            continue;
        };
        let to = [(base[0] + dx) as f32 + 0.5, (base[1] + dy) as f32, (base[2] + dz) as f32 + 0.5];
        let Some((v, n)) = arc(m.pos, to, [70.0, 80.0][c.rng.below(2) as usize]) else { continue };
        // 自分の跳びで傷つかない高さまで（ヤギは落ちた傷が 10 少ない = 13 まで平気。BDS の 16 回も落ちた傷は 0）
        let top = (1..n).map(|i| height(v[1], i)).fold(0.0, f32::max);
        if top - dy as f32 > 12.0 || !clear(m, c, v, n) {
            continue;
        }
        m.vel = [v[0], v[1] + KICK, v[2]];
        m.yaw = (-v[0]).atan2(v[2]).to_degrees();
        m.head_yaw = m.yaw;
        still(m);
        let g = &mut m.ai.goat;
        (g.st, g.v, g.at) = (JUMP, v, m.age);
        set_flag(m, F_JUMP_GOAL, true);
        c.actions.push(Action::Noise { mob: m.rid, name: "jump_to_block", at: m.pos, named: true });
        return true;
    }
    // 跳べる所が無い: しばらくしてから探す
    m.ai.goat.jump = m.age + 100;
    false
}

/// n tick 後の高さ（跳んだ所から）
fn height(vy: f32, n: u32) -> f32 {
    let n = n as f32;
    KICK + n * vy - GRAVITY / 2.0 * n * (n - 1.0)
}

/// 決めた角度（度）で行き先に着く速さと、着くまでの tick。速すぎるなら None（上限 1.5 は推測）
fn arc(from: [f32; 3], to: [f32; 3], deg: f32) -> Option<([f32; 3], u32)> {
    let (dx, dy, dz) = (to[0] - from[0], to[1] - from[1], to[2] - from[2]);
    let rise = dx.hypot(dz) * deg.to_radians().tan();
    // 横 = 距離 ÷ n・縦 = 横 × tan なので、着く高さは n だけで決まる
    let n = (1..90u32).find(|&n| height(rise / n as f32, n) <= dy)?;
    let k = 1.0 / n as f32;
    let v = [dx * k, rise * k, dz * k];
    // 落ちながら着くこと（縁の下から当たらない）
    (v[1] - GRAVITY * (n - 1) as f32 <= -0.2 && v[0].hypot(v[1]).hypot(v[2]) <= 1.5).then_some((v, n))
}

/// 跳ぶ道のとちゅうに体の当たるブロックが無いか
fn clear(m: &Mob, c: &mut Ctx, v: [f32; 3], n: u32) -> bool {
    let r = m.size().0 / 2.0;
    (1..n.saturating_sub(1)).all(|i| {
        let p = [m.pos[0] + v[0] * i as f32, m.pos[1] + height(v[1], i), m.pos[2] + v[2] * i as f32];
        [(-r, -r), (-r, r), (r, -r), (r, r)].iter().all(|(x, z)| [0.0, 1.2].iter().all(|y| c.t.passable(c.sh, [(p[0] + x).floor() as i32, (p[1] + y).floor() as i32, (p[2] + z).floor() as i32])))
    })
}

/// 突進で角笛を落とすブロック（短い名前。minecraft.wiki「Goat Horn」: stone・coal/copper/iron/emerald ore・log・packed ice）
fn snaps(n: &str) -> bool {
    matches!(n, "stone" | "coal_ore" | "copper_ore" | "iron_ore" | "emerald_ore" | "packed_ice") || (n.ends_with("_log") && !n.starts_with("stripped_"))
}

/// 角笛の種類（ふつう 0〜3・叫ぶヤギ 4〜7。同じヤギの 2 本は同じ: wiki）
fn horn_kind(uid: u64, screams: bool) -> u32 {
    (uid.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 62) as u32 + if screams { 4 } else { 0 }
}

/// 狙ってよいモブ
fn rammable(t: &Mob) -> bool {
    let d = t.def();
    t.dead.is_none() && t.health > 0.0 && t.hang.is_none() && d.vehicle.is_none() && !t.boss && d.id != ID && d.id != npc::ID && d.id != "minecraft:ghast" && d.id != crystal::ID
}

/// 突かれて仕返しするモブ（wiki: ピグリン・ブルート・ホグリン・ゾグリン・ウィザー・ウォーデン、統合版はゾンビピグリンも）
pub(super) fn answers(id: &str) -> bool {
    matches!(id.strip_prefix("minecraft:").unwrap_or(""), "piglin" | "piglin_brute" | "hoglin" | "zoglin" | "wither" | "warden" | "zombie_pigman")
}

fn name_of(m: &Mob, plain: &'static str, scream: &'static str) -> &'static str {
    if screamer(m) { scream } else { plain }
}

/// 毎 tick（mod.rs の tick。ravager::tick の並び）: 相手探し・当たり・壁
#[allow(clippy::too_many_arguments)]
pub(super) fn tick(m: &mut Mobs, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, players: &[PlayerView], difficulty: i32) {
    let now = m.tick;
    let list: Vec<(u64, u8)> = m
        .list
        .values()
        .filter(|x| x.def().id == ID && x.dead.is_none())
        .filter(|x| matches!(x.ai.goat.st, WALK | WINDUP | RAM) || x.ai.goat.st == 0 && x.ai.goat.cd != 0 && x.age >= x.ai.goat.cd && (now + x.rid) % 20 == 0 && idle(x))
        .map(|x| (x.rid, x.ai.goat.st))
        .collect();
    for (rid, st) in list {
        let dim = m.list[&rid].dim;
        let _d = crate::game::dim::enter(dim);
        if st == 0 {
            seek(m, rid, shared, out, players, difficulty);
            continue;
        }
        // 相手がいなくなった・（走り出す前に）動いた: やめる
        let s = m.list[&rid].ai.goat;
        let at = s.prey.and_then(|p| match mobfight::mob_of(p) {
            Some(r) => m.list.get(&r).filter(|t| t.dim == dim && rammable(t)).map(|t| t.pos),
            None => players.iter().find(|x| x.id == p && x.dim == dim && x.targetable && difficulty > 0).map(|x| x.feet),
        });
        let moved = |p: [f32; 3]| ai::dist2(p, s.to) > 1.0;
        match at {
            None if st == RAM => stop(m.list.get_mut(&rid).unwrap(), rng),
            None => drop_it(m.list.get_mut(&rid).unwrap()),
            Some(p) if st != RAM && moved(p) => drop_it(m.list.get_mut(&rid).unwrap()),
            _ if st == RAM => run(m, rid, shared, ents, sessions, out, rng, difficulty),
            _ => {}
        }
    }
}

/// 相手を選び、走り始める所を決める
fn seek(m: &mut Mobs, rid: u64, shared: &Shared, out: &mut Outbox, players: &[PlayerView], difficulty: i32) {
    let g = &m.list[&rid];
    let (dim, pos, eye) = (g.dim, g.pos, g.eye());
    let near2 = |p: [f32; 3]| (ai::dist2(p, pos) <= SEEK * SEEK && (p[1] - pos[1]).abs() < 4.0).then(|| ai::dist2(p, pos));
    let mut near: Vec<(f32, ConnId, [f32; 3], f32)> = m.list.values().filter(|t| t.dim == dim && rammable(t)).filter_map(|t| near2(t.pos).map(|d| (d, mobfight::id_of(t.rid), t.pos, t.size().1))).collect();
    if difficulty > 0 {
        near.extend(players.iter().filter(|p| p.dim == dim && p.targetable).filter_map(|p| near2(p.feet).map(|d| (d, p.id, p.feet, p.tall))));
    }
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (_, id, to, tall) in near.into_iter().take(4) {
        let t = m.terrain_in(dim);
        if !physics::sees(t, shared, eye, [to[0], to[1] + tall * 0.85, to[2]]) || physics::border_between(shared, pos, to) {
            continue;
        }
        let b = to.map(|v| (v + 0.01).floor() as i32);
        let mut best: Option<([f32; 3], f32)> = None;
        for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let mut far = 0;
            for i in 1..=MAX {
                let p = [b[0] + dx * i, b[1], b[2] + dz * i];
                if !(t.passable(shared, p) && t.passable(shared, [p[0], p[1] + 1, p[2]]) && t.standable(shared, [p[0], p[1] - 1, p[2]]) && !t.is_water(shared, p)) {
                    break;
                }
                far = i;
            }
            if far >= MIN {
                let p = [(b[0] + dx * far) as f32 + 0.5, b[1] as f32, (b[2] + dz * far) as f32 + 0.5];
                let d = ai::dist2(p, pos);
                if best.is_none_or(|x| d < x.1) {
                    best = Some((p, d));
                }
            }
        }
        if let Some((from, _)) = best {
            let g = m.list.get_mut(&rid).unwrap();
            let s = &mut g.ai.goat;
            (s.st, s.prey, s.to, s.from) = (WALK, Some(id), to, from);
            s.until = g.age + 200;
            // 狙うと目の高さで 1 回（BDS: 突進 53 回に 53 回）
            send_to(out, &g.viewers, &voice(g, if g.is_baby() { "mob.warning.baby" } else { "mob.warning" }));
            return;
        }
    }
    // 走れる相手がいない: 2 秒休んでから探す
    let g = m.list.get_mut(&rid).unwrap();
    g.ai.goat.cd = g.age + 40;
}

/// 走っている 1 tick
#[allow(clippy::too_many_arguments)]
fn run(m: &mut Mobs, rid: u64, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, difficulty: i32) {
    let g = &m.list[&rid];
    let (s, dim, pos, (w, h), baby) = (g.ai.goat, g.dim, g.pos, g.size(), g.is_baby());
    let hits = |p: [f32; 3], pw: f32, ph: f32| {
        let r = (w + pw) / 2.0 + 0.2;
        (p[0] - pos[0]).abs() <= r && (p[2] - pos[2]).abs() <= r && p[1] < pos[1] + h && p[1] + ph > pos[1]
    };
    let mob = m.list.values().find(|t| t.dim == dim && t.rid != rid && hits(t.pos, t.size().0, t.size().1) && rammable(t)).map(|t| t.rid);
    let man = if difficulty > 0 {
        sessions.iter().find(|(_, p)| p.state == State::InGame && !p.dead && p.dim == dim && matches!(p.game_mode, 0 | 2) && hits([p.position[0], p.position[1] - 1.62, p.position[2]], 0.6, 1.8)).map(|(&i, _)| i)
    } else {
        None
    };
    if mob.is_some() || man.is_some() {
        let dmg = if baby { 1.0 } else { g.def().attack.max(2.0) };
        let force = if baby { 0.5 } else { 1.0 };
        send_to(out, &g.viewers, &pk::actor_event(rid, 4, 0));
        send_to(out, &g.viewers, &said(g, "attack", [pos[0], pos[1] + h / 2.0, pos[2]]));
        send_to(out, &g.viewers, &said(g, name_of(g, "ram_impact", "ram_impact.screamer"), pos));
        if let Some(t) = mob {
            let dealt = mobfight::strike(m, rid, t, dmg, "ram_attack", difficulty, out, rng);
            if let Some(t) = m.list.get_mut(&t).filter(|t| dealt > 0.0 && t.dead.is_none() && t.health > 0.0) {
                shove(t, s.dir, force);
            }
        } else if let Some(p) = man {
            hit_player(m, rid, p, s.dir, dmg, force, shared, ents, sessions, out, rng, difficulty);
        }
        stop(m.list.get_mut(&rid).unwrap(), rng);
        return;
    }
    if s.wall {
        let k = if horns(&m.list[&rid]) > 0 { hard_ahead(shared, pos, s.dir, w) } else { false };
        let g = m.list.get_mut(&rid).unwrap();
        if k {
            g.ai.goat.lost += 1;
            g.meta_dirty = true;
            send_to(out, &g.viewers, &said(g, "horn_break", pos));
            let uid = if g.src_uid != 0 { g.src_uid as u64 } else { g.rid };
            let kind = horn_kind(uid, screamer(g));
            if let Some(id) = shared.tables.by_name("minecraft:goat_horn").map(|i| i.id) {
                // ヤギのいるマスの真ん中から、横 ±0.1・上 0.2（BDS の AddItemActor 14 個）
                let mut at = pos.map(|v| (v + 0.01).floor() + 0.5);
                at[1] += 0.125;
                let v = [rng.f32() * 0.2 - 0.1, 0.2, rng.f32() * 0.2 - 0.1];
                ents.spawn_item(shared, sessions, out, crate::game::items::Stack { id, meta: kind, count: 1, block_rid: 0, nbt: None, stack_id: 0 }, at, v, 10);
            }
        }
        stop(g, rng);
        return;
    }
    // 相手の場所の 1 手前で止まる（あとは勢いで滑る）
    let left = (s.to[0] - pos[0]) * s.dir[0] + (s.to[2] - pos[2]) * s.dir[1];
    let g = m.list.get_mut(&rid).unwrap();
    if g.age >= s.until {
        stop(g, rng);
    } else if left < 1.0 && !s.slide {
        g.ai.goat.slide = true;
        g.ai.goat.until = g.age + 6;
    }
}

/// 走る先の体の前のマスに、角の折れるブロックがあるか
fn hard_ahead(shared: &Shared, pos: [f32; 3], dir: [f32; 2], w: f32) -> bool {
    let Some(world) = shared.world() else { return false };
    let k = w / 2.0 + 0.4;
    [0.1f32, 1.0].iter().any(|y| {
        let p = [(pos[0] + dir[0] * k).floor() as i32, (pos[1] + y).floor() as i32, (pos[2] + dir[1] * k).floor() as i32];
        world.block_at(p, &shared.blocks, shared.air, shared.fallback_block).is_some_and(|b| b != shared.air && snaps(state::short(&shared.blocks, b)))
    })
}

/// 突き飛ばし（モブ）
fn shove(t: &mut Mob, dir: [f32; 2], force: f32) {
    if t.stand.is_some() {
        return;
    }
    let k = (1.0 - more2::kb_resist(t).unwrap_or(t.def().kb_resist)).max(0.0) * force;
    t.vel = [t.vel[0] / 2.0 + dir[0] * PUSH * k, t.vel[1] / 2.0 + UP * k, t.vel[2] / 2.0 + dir[1] * PUSH * k];
    t.ai.stun = 10;
}

/// 人に当たった（mod.rs の Melee と同じ道: 盾・防具・スクリプトの出来事）
#[allow(clippy::too_many_arguments)]
fn hit_player(m: &mut Mobs, rid: u64, id: ConnId, dir: [f32; 2], dmg: f32, force: f32, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, difficulty: i32) {
    use crate::game::survival;
    let Some(s) = sessions.get_mut(&id) else { return };
    let g = &m.list[&rid];
    let dmg = difficulty_scale(dmg, difficulty);
    // 0.4 の吹き飛び（向きはばらばら。BDS の 3 回）の半分に、突き飛ばしを足す
    let a = rng.f32() * std::f32::consts::TAU;
    let push = |s: &Session, k: f32| {
        let k = k * (1.0 - crate::game::combat::kb_resist(s, shared)).max(0.0);
        let f = PUSH * force;
        pk::set_actor_motion(s.runtime_id, [(a.sin() * 0.2 + dir[0] * f) * k, (0.2 + UP) * k, (a.cos() * 0.2 + dir[1] * f) * k], 0)
    };
    // 盾で受けると傷は無く、突き飛ばしは半分（Java の RamTarget と同じ。推測）
    if survival::try_block(s, shared, g.pos, dmg, false) {
        let p = push(s, 0.5);
        out.broadcast(sessions, &p, None);
        return;
    }
    let src = survival::Source { key: "death.attack.mob", armour: true, resistance: true, fire: false, attacker: Some(newmob::entity_name(&g.def().id)) };
    if crate::script::active() {
        crate::script::events::mob_melee(g, s);
    }
    let dealt = lend(m, ents, || survival::hurt(s, shared, dmg, src));
    if dealt > 0.0 {
        tame::owner_hurt(id, rid);
        if !s.dead {
            let p = push(s, 1.0);
            out.broadcast(sessions, &p, None);
        }
    }
}

/// 角の数（BDS の GoatHornCount。minecraft.wiki「Entity format」）
pub(super) fn save(m: &Mob, c: &mut Compound) {
    if m.def().id == ID {
        c.insert("GoatHornCount", Value::Int(2 - m.ai.goat.lost.min(2) as i32));
    }
}

pub(super) fn load(m: &mut Mob, c: &Compound) {
    if m.def().id == ID {
        m.ai.goat.lost = c.int("GoatHornCount").map_or(0, |n| 2 - n.clamp(0, 2) as u8);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn horn_blocks_and_kinds() {
        for n in ["stone", "coal_ore", "oak_log", "packed_ice", "emerald_ore"] {
            assert!(snaps(n), "{n}");
        }
        for n in ["dirt", "cobblestone", "ice", "stripped_oak_log", "gold_ore", "oak_planks"] {
            assert!(!snaps(n), "{n}");
        }
        for uid in 0..200u64 {
            assert!(horn_kind(uid, false) < 4);
            assert_eq!(horn_kind(uid, true), horn_kind(uid, false) + 4);
        }
        assert!((0..4).all(|k| (0..200).any(|u| horn_kind(u, false) == k)));
    }

    #[test]
    fn wall_only_when_stopped() {
        assert!(blocked(1.08, 0.1) && blocked(0.59, 0.0));
        assert!(!blocked(1.08, 1.07) && !blocked(0.01, 0.0));
    }

    /// 跳ぶ速さ（BDS 1.26.70.3 の記録: 横 7.5・同じ高さ・70 度で 24 tick、頂 5.5／横 5.5・2 上・70 度で 19 tick）
    #[test]
    fn leap_like_bds() {
        for (to, deg, n, top) in [([7.5f32, 0.0, 0.0], 70.0, 24, 5.49), ([0.0, 2.0, 5.5], 70.0, 19, 4.45), ([7.01, 0.0, 0.0], 80.0, 32, 10.37)] {
            let (v, k) = arc([0.0; 3], to, deg).unwrap();
            assert!((k as i32 - n).abs() <= 1, "{to:?} {k}");
            let h = (1..k).map(|i| height(v[1], i)).fold(0.0f32, f32::max);
            assert!((h - top).abs() < 0.5, "{to:?} {h}");
        }
        assert!(arc([0.0; 3], [2.0, 14.0, 0.0], 80.0).is_none());
    }
}
