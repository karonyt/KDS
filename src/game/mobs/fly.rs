//! 飛ぶモブの飛び方（ハチ・アレイ・オウム・コウモリ・ハッピーガスト）。
//!
//! 数は BDS 1.26.70.3（12/24 bp/KaroFl1。何も無い草の床で 500 tick・毎 tick の位置）と、行動パック 1.26.66 の値から。
//! 1 tick ごとに、力を足し、動いてから、抵抗を掛ける。重力は、道を飛んでいない間のオウムだけ。
//! - ハチ・アレイ・ハッピーガストの子（movement.hover。s = flying_speed、k = s × 倍率）: 力の前に、速さを ×.95（道が無い間は ×.35）。
//!   体の向いた方（1 tick に 30 度まで回る）へ .98 s k × 助走（10 tick。最後の点へは、残りの距離の 2 乗〔.5〜1〕まで）、
//!   縦へ .98 s × 高さの差（±k まで）を足す。動いたあとは横だけ ×.91。道が終わっても、最後の点へ引かれ続けて漂う。
//!   1 tick の全速は、式も測りも ハチ .163・アレイ .072・子ガスト .050
//! - オウム（movement.fly）: 次の点へ .02 × 倍率。点から .67 の中では、力の前に速さを ×.25。動いたあとは横 ×.91（地面 .546）、縦は下がる時だけ
//!   ×.6。道が終わると、重力 .08 で、落ちる速さを ×.6 にしながらゆっくり降りる。全速 .222
//! - コウモリ（float_wander）: 行き先へ .1。横 ×.91（地面 .546）・縦 ×.546
//! - ハッピーガストの大人（float_wander・float_tempt）: 行き先へ .016。3 方向とも ×.91。全速 .178（人が操る時と同じ。more2.rs の ghast_drive）
//!
//! 道の点は、オウムがマスの真ん中、ほかは体の真ん中がマスの真ん中に来る高さ。まっすぐのマスの列が空いていれば、それを通る（測った道と同じ列）。
//! 塞がっていれば 26 方向の A*（調べる数と形は KDS の決まり。BDS では壁のある所を測っていない）。
//!
//! 測っていない所: 夜と雨のハチ・高い所・天井の下・水の上・倍率のある飛び方（逃げる・付いて行く。アレイの 6 倍と 8 倍も。縦の上限にも
//! 倍率を掛けるのは推測）。オウムが木に止まる・ほかのモブに付いて行く動きは、まだ無い。
//! 前の KDS は、行き先へまっすぐ同じ速さで進み、着くと宙に止まっていた（オウムも降りて来なかった）。

use super::ai::{self, dist2, Ctx};
use super::newmob::Special;
use super::*;
use crate::game::redstone::kind::Map;
use crate::game::survival::Kind;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

type P = [i32; 3];

/// 飛び方
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Fly {
    /// ハチ・アレイ・ハッピーガストの子（flying_speed）
    Hover(f32),
    /// オウム
    Wing,
    Bat,
    /// ハッピーガストの大人
    Ghast,
}

/// 1 匹ごとの覚え
#[derive(Default, Clone)]
pub struct Mem {
    /// 助走（0〜1）と、向かっている点（Hover は、道が終わっても残る）・その倍率
    pace: f32,
    last: Option<[f32; 3]>,
    mult: f32,
    /// コウモリ・ハッピーガストの大人が浮いて行く先。led = リードなどが置いた先（until まで）
    to: Option<[f32; 3]>,
    led: bool,
    /// 行き先を選び直す時（age）。オウムは、次に飛び立ってよい時
    until: u64,
    /// この tick は道を飛んでいた（オウム: 重力が無い）
    aloft: bool,
    /// アレイが拾いに行く・届ける速さの倍率
    pub(super) haste: f32,
    /// ハッピーガストの家（minecraft:home。歩き回るのはこの近くだけ）
    pub(super) home: Option<[f32; 3]>,
    /// ハッピーガスト: 音 detach を鳴らす時（age。0 = 鳴らさない）
    pub(super) detach_at: u64,
}

const HOVER_BABY: f32 = 0.083_333_3;
/// 26 方向の A* で調べるマスの数
const NODES: usize = 200;
/// ハッピーガストが誘う人の手前で力を切る長さ（足もとから人の目まで。more.rs）。切ってから約 1.7 滑る。BDS 1.26.70.3 の 12/22
/// bp/Karo1545aS（14 離れた人へ寄り、足もとどうし 7.56〜7.77 で止まった 4 回）に式を当てると 9.08〜9.34
pub(super) const TEMPT_STOP: f32 = 9.2;

/// バニラの飛ぶモブの飛び方（ガスト・ヴェックス・ファントム・ウィザーと、行動パックの独自モブは別）
pub(super) fn of(m: &Mob) -> Option<Fly> {
    Some(match m.def().special {
        Special::Bee => Fly::Hover(0.15),
        Special::Allay => Fly::Hover(0.1),
        Special::Parrot => Fly::Wing,
        Special::Bat => Fly::Bat,
        Special::HappyGhast if m.is_baby() => Fly::Hover(HOVER_BABY),
        Special::HappyGhast => Fly::Ghast,
        _ => return None,
    })
}

/// 自分では飛ばない間: 肩の上・ぶら下がっている・上に人が立っている（乗っている）
fn held(m: &Mob, k: Fly) -> bool {
    match k {
        Fly::Hover(_) => false,
        Fly::Wing => m.ai.x.st == super::tame::ST_SHOULDER,
        Fly::Bat => m.ai.x.st == super::critters::BAT_HANG,
        Fly::Ghast => m.ai.x.prop == 0 || m.rider.is_some(),
    }
}

/// 行き先が無くても動いている（mod.rs で体の動きを休ませない）: 降りている途中のオウム・浮いて行く先のあるもの・最後の点へ戻る途中
pub(super) fn busy(m: &Mob) -> bool {
    match of(m) {
        Some(k) if held(m, k) => false,
        Some(Fly::Hover(_)) => m.ai.x.fly.last.is_some_and(|p| dist2(p, m.pos) > 4e-4),
        Some(Fly::Wing) => !m.on_ground,
        Some(Fly::Bat | Fly::Ghast) => m.ai.x.fly.to.is_some(),
        None => false,
    }
}

/// 重力の印（49）を立てる: 道を飛んでいない間のオウム（BDS: 飛び立つと下り、道が終わると立つ）
pub(super) fn heavy(m: &Mob) -> bool {
    of(m) == Some(Fly::Wing) && !m.ai.x.fly.aloft
}

/// 今の所をハッピーガストの家にする（set_home_position）
pub(super) fn settle(m: &mut Mob) {
    if m.def().special == Special::HappyGhast {
        m.ai.x.fly.home = Some(m.pos);
    }
}

/// サーバーが別の所へ動かした: 元の所へ戻らない。ハッピーガストの家も、着いた所にする（KDS の決まり）
pub(super) fn moved(m: &mut Mob) {
    let f = &mut m.ai.x.fly;
    (f.last, f.to, f.until) = (None, None, 0);
    if f.home.is_some() {
        f.home = Some(m.pos);
    }
}

/// 浮いて行く先（コウモリ・ハッピーガストの大人）を決める。None で止まる
pub(super) fn head_for(m: &mut Mob, to: Option<[f32; 3]>) {
    let f = &mut m.ai.x.fly;
    (f.to, f.led, f.until) = (to, false, 0);
}

fn cell(p: [f32; 3]) -> P {
    p.map(|v| v.floor() as i32)
}

/// いるマス（床の高さのずれで、下のマスにならないように）
fn here(m: &Mob) -> P {
    cell([m.pos[0], m.pos[1] + 0.01, m.pos[2]])
}

/// 点（そのマスへ飛ぶ時の、足の位置）
fn point(m: &Mob, k: Fly, p: P) -> [f32; 3] {
    let up = if k == Fly::Wing { 0.5 } else { (1.0 - m.size().1) / 2.0 };
    [p[0] as f32 + 0.5, p[1] as f32 + up, p[2] as f32 + 0.5]
}

/// 速さの効果（movement の倍）
fn boost(m: &Mob) -> f32 {
    (m.effects.movement() / 0.1).max(0.0)
}

// ---- 毎 tick の力 ----

/// ai::steer の頭から、毎 tick（飛ばされている間も）
pub(super) fn follow(m: &mut Mob, c: &mut Ctx, k: Fly, water: bool) {
    m.ai.x.fly.aloft = false;
    if held(m, k) {
        return;
    }
    if water {
        return paddle(m);
    }
    let stun = m.ai.stun > 0;
    match k {
        Fly::Hover(_) if stun => m.vel = m.vel.map(|v| v * 0.95),
        Fly::Hover(s) => {
            track(m, c, k);
            hover(m, s);
        }
        _ if stun => {}
        Fly::Wing => {
            if track(m, c, k) {
                wing(m);
            }
        }
        Fly::Bat | Fly::Ghast => float(m, k),
    }
}

/// 水の中では飛べない: 行き先の方へ横に少し掻くだけ（上下は浮く力。mod.rs・ai::lift）
fn paddle(m: &mut Mob) {
    m.ai.path.clear();
    m.ai.path_goal = None;
    m.ai.x.fly.last = None;
    let Some(to) = m.ai.goal.map(|g| g.0).or(m.ai.x.fly.to) else { return };
    if dist2(to, m.pos) < 0.09 || stuck(m) {
        m.ai.goal = None;
        m.ai.x.fly.to = None;
        return;
    }
    let (dx, dz) = (to[0] - m.pos[0], to[2] - m.pos[2]);
    let h = dx.hypot(dz);
    if h > 0.01 {
        m.vel[0] += dx / h * 0.02;
        m.vel[2] += dz / h * 0.02;
        m.yaw = (-dx.atan2(dz)).to_degrees();
    }
}

/// 100 tick たっても 0.5 も動けていない（道が塞がった・壁に当たっている）
fn stuck(m: &mut Mob) -> bool {
    if m.age < m.ai.stuck_at + 100 {
        return false;
    }
    let still = m.age < m.ai.stuck_at + 110 && dist2(m.pos, m.ai.stuck_pos) < 0.25;
    m.ai.stuck_at = m.age;
    m.ai.stuck_pos = m.pos;
    still
}

/// 行き先（goal）への道を作り、次の点を決める。飛んでいる途中なら true（最後の点に着いた tick は false）
fn track(m: &mut Mob, c: &mut Ctx, k: Fly) -> bool {
    let Some((to, mult)) = m.ai.goal else {
        m.ai.path.clear();
        return false;
    };
    let dest = cell([to[0], to[1] + 0.01, to[2]]);
    let same = m.ai.path_goal == Some(dest);
    // 行き先のマスが替わったら、追う間は 4 tick・ほかは 10 tick ごとに作り直す。同じマスへは、飛び終えてから（10 tick おき）
    let wait = match (m.ai.path.is_empty(), same) {
        (true, false) => 0,
        (true, true) => 10,
        (false, true) => u64::MAX,
        (false, false) if m.ai.target.is_some() => 4,
        (false, false) => 10,
    };
    if m.age >= m.ai.path_at.saturating_add(wait) {
        if let Some(path) = route(m, c, k, dest) {
            m.ai.path = path;
            m.ai.path_goal = Some(dest);
            m.ai.path_at = m.age;
            m.ai.stuck_at = m.age;
            m.ai.stuck_pos = m.pos;
            if m.ai.path.is_empty() {
                // もう着いている・どこへも進めない
                m.ai.goal = None;
            }
        }
    }
    if m.ai.path.is_empty() {
        return false;
    }
    m.ai.x.fly.mult = mult;
    let p = point(m, k, m.ai.path[0]);
    m.ai.x.fly.last = Some(p);
    let d = [p[0] - m.pos[0], p[1] - m.pos[1], p[2] - m.pos[2]];
    let l2 = dist2(p, m.pos);
    let end = m.ai.path.len() == 1;
    let at = match k {
        Fly::Wing => l2 < 1.0 && d[1].abs() < 0.5,
        _ if end => d[0].hypot(d[2]) < m.size().0 / 2.0 + 0.256,
        _ => l2 < 0.64,
    };
    if at && !end {
        m.ai.path.remove(0);
        m.ai.x.fly.last = Some(point(m, k, m.ai.path[0]));
    } else if at || stuck(m) {
        m.ai.path.clear();
        m.ai.goal = None;
        if k == Fly::Wing {
            // 降りて、次に飛び立つまで（測ったのは 11〜21 tick、5 回に 1 回ほど 60〜90）
            m.ai.x.fly.until = m.age + if c.rng.next() % 5 == 0 { c.rng.range(60, 90) } else { c.rng.range(11, 21) } as u64;
        }
    }
    m.ai.x.fly.aloft = true;
    !m.ai.path.is_empty()
}

/// movement.hover
fn hover(m: &mut Mob, s: f32) {
    let left = m.ai.path.len();
    let keep = if left > 0 { 0.95 } else { 0.35 };
    m.vel = m.vel.map(|v| v * keep);
    let Some(to) = m.ai.x.fly.last else { return };
    let d = [to[0] - m.pos[0], to[1] - m.pos[1], to[2] - m.pos[2]];
    let l2 = dist2(to, m.pos);
    if left == 0 && l2 > 9.0 {
        // 引かれた・押された: 元の所へは戻らない（KDS の決まり）
        m.ai.x.fly.last = None;
        return;
    }
    let k = s * m.ai.x.fly.mult * boost(m);
    let pace = (m.ai.x.fly.pace + 0.1).min(if left > 1 { 1.0 } else { l2.clamp(0.5, 1.0) });
    m.ai.x.fly.pace = pace;
    let h = d[0].hypot(d[2]);
    if h > 0.1 {
        m.yaw = ai::rotlerp(m.yaw, (-d[0].atan2(d[2])).to_degrees(), 30.0);
    }
    if h > 0.01 {
        let (sin, cos) = m.yaw.to_radians().sin_cos();
        let a = 0.98 * s * k * pace;
        m.vel[0] -= sin * a;
        m.vel[2] += cos * a;
    }
    m.vel[1] += 0.98 * s * d[1].clamp(-k, k);
}

/// movement.fly
fn wing(m: &mut Mob) {
    let Some(to) = m.ai.x.fly.last else { return };
    let l = dist2(to, m.pos).sqrt().max(1e-3);
    if l < 0.667 {
        m.vel = m.vel.map(|v| v * 0.25);
    }
    push(m, to, l, 0.02 * m.ai.x.fly.mult);
}

/// float_wander・float_tempt
fn float(m: &mut Mob, k: Fly) {
    // リードなど、ほかの係が置いた行き先: 6 tick 置き直されなければ終わり
    if let Some((to, _)) = m.ai.goal.take() {
        let f = &mut m.ai.x.fly;
        (f.to, f.led, f.until) = (Some(to), true, m.age + 6);
    }
    let f = &mut m.ai.x.fly;
    let Some(to) = f.to else { return };
    let l = dist2(to, m.pos).sqrt();
    if l < 1.0 || f.led && m.age >= f.until {
        (f.to, f.led) = (None, false);
        return;
    }
    push(m, to, l, if k == Fly::Bat { 0.1 } else { 0.016 });
}

/// to へ a だけ足す（l は to までの長さ）。体は動く方を向く
fn push(m: &mut Mob, to: [f32; 3], l: f32, a: f32) {
    let a = a * boost(m) / l;
    for i in 0..3 {
        m.vel[i] += a * (to[i] - m.pos[i]);
    }
    if m.vel[0].hypot(m.vel[2]) > 1e-3 {
        m.yaw = (-m.vel[0].atan2(m.vel[2])).to_degrees();
        if m.ai.look_at.is_none() {
            m.head_yaw = m.yaw;
        }
    }
}

/// 動いたあとの抵抗（mod.rs の体の動きから。水の外）。was_ground = 動く前に地面にいた
pub(super) fn drag(m: &mut Mob, k: Fly, was_ground: bool) {
    let side = if was_ground && matches!(k, Fly::Wing | Fly::Bat) { 0.546 } else { 0.91 };
    m.vel[0] *= side;
    m.vel[2] *= side;
    match k {
        Fly::Hover(_) => {}
        Fly::Wing if held(m, k) => m.vel = [0.0; 3],
        Fly::Wing => {
            if !m.ai.x.fly.aloft {
                m.vel[1] = (m.vel[1] - 0.08) * 0.98;
            }
            if m.vel[1] < 0.0 {
                m.vel[1] *= 0.6;
            }
        }
        Fly::Bat => m.vel[1] *= 0.546,
        Fly::Ghast => m.vel[1] *= 0.91,
    }
    // 落ちた傷は無い（行動パックの damage_sensor の fall。5 種類とも）
    m.fall = 0.0;
}

// ---- 行き先を選ぶ ----

/// 用が無い間、毎 tick（ai::wander・tame.rs・critters.rs・more.rs から）: 次に行く所を選ぶ
pub(super) fn roam(m: &mut Mob, c: &mut Ctx, k: Fly) {
    if held(m, k) || m.ai.next_think > m.age {
        return;
    }
    match k {
        Fly::Hover(_) | Fly::Wing => {
            if m.ai.goal.is_some() || k == Fly::Wing && m.age < m.ai.x.fly.until {
                return;
            }
            // random_hover は、道が無い間 1 tick に 2 回ずつくじを引く（床の上で、当たるまで平均 3 tick ほど）
            let to = if k == Fly::Wing { (0..3).find_map(|_| near_air(m, c)) } else { (0..2).find_map(|_| above_ground(m, c)) };
            if let Some(p) = to {
                m.ai.goal = Some(([p[0] as f32 + 0.5, p[1] as f32, p[2] as f32 + 0.5], 1.0));
            }
        }
        Fly::Bat | Fly::Ghast => {
            // float_duration（コウモリ .1〜.35 秒・ガスト 2〜7 秒）ごとと、残り 1 まで来た時。着いた時は、時計はそのまま
            let f = &m.ai.x.fly;
            let on = !f.led && f.to.is_some_and(|p| dist2(p, m.pos) >= 1.0);
            let fresh = m.age >= f.until;
            if !fresh && (on || f.led) {
                return;
            }
            let to = if k == Fly::Bat {
                // 床や壁の中も選ぶ（xz_dist 10・y_dist 7・y_offset −2）
                let mut r = |lo: f32, hi: f32| lo + c.rng.f32() * (hi - lo);
                Some([m.pos[0] + r(-10.0, 10.0), m.pos[1] + r(-9.0, 5.0), m.pos[2] + r(-10.0, 10.0)])
            } else {
                open_sky(m, c)
            };
            let f = &mut m.ai.x.fly;
            if to.is_some() || !on {
                f.to = to;
                f.led = false;
            }
            if to.is_none() {
                // 行ける所が無い（狭い所）: 少し待って探し直す
                m.ai.next_think = m.age + 10;
            } else if fresh {
                f.until = m.age + if k == Fly::Bat { c.rng.range(2, 7) } else { c.rng.range(40, 140) } as u64;
            }
        }
    }
}

/// 歩き回る範囲（minecraft:home の restriction_radius）の中か。もう外にいるなら、今より近くなる所（move_towards_home_restriction）。
/// つながれている間は見ない（リードの長さで決まる。KDS の決まり）
pub(super) fn in_home(m: &Mob, p: [f32; 3]) -> bool {
    if m.leash.is_some() || m.knot.is_some() {
        return true;
    }
    let (home, r) = match m.def().special {
        Special::Bee => (m.ai.x.home.map(|h| h.map(|v| v as f32 + 0.5)), 22.0f32),
        Special::HappyGhast => (m.ai.x.fly.home, if m.is_baby() || m.decor.is_some() { 32.0 } else { 64.0 }),
        _ => return true,
    };
    let Some(h) = home else { return true };
    let d = dist2(p, h);
    d <= r * r || d < dist2(m.pos, h)
}

fn solid(c: &mut Ctx, p: P) -> bool {
    !c.t.boxes(c.sh, p).is_empty()
}

fn wet(c: &mut Ctx, p: P) -> bool {
    c.t.is_water(c.sh, p) || matches!(c.t.kind(c.sh, p), Some(Kind::Lava))
}

/// random_hover（xz_dist 8・y_dist 8・y_offset −1・hover_height 1〜4）: 体の向きから左右 90 度・横 8 までの所で、高さ −9〜+7 のマスが固ければ、
/// その上の最初の空きから 1〜3 上（天井があれば、その下まで）。水と溶岩の中は選ばない
fn above_ground(m: &Mob, c: &mut Ctx) -> Option<P> {
    let a = (m.yaw + (c.rng.f32() - 0.5) * 180.0).to_radians();
    let r = c.rng.f32().sqrt() * 8.0 * std::f32::consts::SQRT_2;
    let (dx, dz) = (-a.sin() * r, a.cos() * r);
    if dx.abs() > 8.0 || dz.abs() > 8.0 {
        return None;
    }
    let mut p = here(m);
    p[0] = (m.pos[0] + dx).floor() as i32;
    p[1] += c.rng.range(-9, 7);
    p[2] = (m.pos[2] + dz).floor() as i32;
    if !solid(c, p) {
        return None;
    }
    let top = p[1] + 16;
    while solid(c, p) {
        p[1] += 1;
        if p[1] > top {
            return None;
        }
    }
    for _ in 0..c.rng.range(1, 3) {
        if solid(c, [p[0], p[1] + 1, p[2]]) {
            break;
        }
        p[1] += 1;
    }
    (!wet(c, p) && in_home(m, p.map(|v| v as f32 + 0.5))).then_some(p)
}

/// random_fly（xz_dist 15・y_dist 1）: 空いているマス
fn near_air(m: &Mob, c: &mut Ctx) -> Option<P> {
    let p = here(m);
    let p = [p[0] + c.rng.range(-15, 15), p[1] + c.rng.range(-1, 1), p[2] + c.rng.range(-15, 15)];
    (!solid(c, p) && !wet(c, p)).then_some(p)
}

/// 大人のハッピーガストの float_wander（横 ±10・縦 ±7 の、整数の座標）: まわり 1 も入れて体の入る、水と溶岩の無い所で、まっすぐ行ける所
/// （must_reach・additional_collision_buffer）。6 方向の 16 までにブロックのある所が先（navigate_around_surface）。1 回に 3 つ引く
fn open_sky(m: &Mob, c: &mut Ctx) -> Option<[f32; 3]> {
    let at = here(m);
    let mut spare = vec![];
    for _ in 0..3 {
        let p = [at[0] + c.rng.range(-10, 10), at[1] + c.rng.range(-7, 7), at[2] + c.rng.range(-10, 10)];
        let to = p.map(|v| v as f32);
        if !in_home(m, to) || !physics::box_free(c.t, c.sh, [to[0], to[1] - 1.0, to[2]], 5.98, 5.98) {
            continue;
        }
        let near = SIDES.iter().any(|s| (1..=16).any(|k| c.t.block(c.sh, [p[0] + s[0] * k, p[1] + 2 + s[1] * k, p[2] + s[2] * k]) != c.sh.air));
        if !near {
            // 道を見るのは、ほかに行ける所が無かった時だけ（何も無い空で、3 つとも見ない。選ぶ所は同じ）
            spare.push(to);
        } else if sky_way(m, c, to) {
            return Some(to);
        }
    }
    spare.into_iter().rev().find(|&to| sky_way(m, c, to))
}

/// 大人のハッピーガストの体のまま、to までまっすぐ行けるか（水と溶岩も通らない）
fn sky_way(m: &Mob, c: &mut Ctx, to: [f32; 3]) -> bool {
    let d = [to[0] - m.pos[0], to[1] - m.pos[1], to[2] - m.pos[2]];
    let n = (dist2(to, m.pos).sqrt() / 2.0).ceil().max(1.0) as i32;
    (1..=n).all(|i| {
        let q = [0, 1, 2].map(|a| m.pos[a] + d[a] * i as f32 / n as f32);
        // 水は、体の底の四隅と真ん中で見る
        let dry = [(0.0, 0.0), (-1.9, -1.9), (-1.9, 1.9), (1.9, -1.9), (1.9, 1.9)].iter().all(|o| !wet(c, cell([q[0] + o.0, q[1] + 0.1, q[2] + o.1])));
        dry && physics::box_free(c.t, c.sh, q, 3.98, 3.98)
    })
}

// ---- 道 ----

const SIDES: [P; 6] = [[1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0], [0, 0, 1], [0, 0, -1]];

/// dest のマスへの道（今のマスは入れない。空 = もう着いている・進めない）。None は、この tick は探せない（path_budget が尽きた）
fn route(m: &Mob, c: &mut Ctx, k: Fly, dest: P) -> Option<Vec<P>> {
    let from = here(m);
    let (w, h) = m.size();
    // マスの底から体の下までと、空いていなければならない高さ（オウムは、足がマスの真ん中に来るまで上がる）
    let (up, tall) = if k == Fly::Wing { (0.0, h + 0.5) } else { ((1.0 - h) / 2.0, h) };
    let bee = m.def().special == Special::Bee;
    let Ctx { sh, t, path_budget, .. } = c;
    let sh: &Shared = sh;
    let swim = t.is_water(sh, from);
    let mut seen: Map<P, bool> = Map::default();
    let mut free = |p: P| {
        *seen.entry(p).or_insert_with(|| {
            let bad = match t.kind(sh, p) {
                Some(Kind::Lava | Kind::Fire(_) | Kind::Campfire(_) | Kind::Cactus) => true,
                Some(Kind::SweetBerry(_)) => !bee, // ハチは傷つかない
                _ => false,
            };
            // 柵・塀は、上のマスまで出ている
            let post = t.walk_boxes(sh, [p[0], p[1] - 1, p[2]]).iter().any(|b| b[4] > 1.0 + up);
            !bad && !post && (swim || !t.is_water(sh, p)) && physics::box_free(t, sh, [p[0] as f32 + 0.5, p[1] as f32 + up, p[2] as f32 + 0.5], w, tall)
        })
    };
    // 行き先が塞がっている（巣など）: 隣の空いているマスのうち、近い所
    let dest = if from == dest || free(dest) {
        dest
    } else {
        let off = |q: &P| (0..3).map(|i| (q[i] - from[i]).pow(2)).sum::<i32>();
        SIDES.iter().map(|s| [dest[0] + s[0], dest[1] + s[1], dest[2] + s[2]]).filter(|q| *q == from || free(*q)).min_by_key(off).unwrap_or(dest)
    };
    let way = line(from, dest);
    let mut at = from;
    let open = way.iter().all(|&p| {
        let ok = clear(&mut free, at, p);
        at = p;
        ok
    });
    if open {
        return Some(way);
    }
    if **path_budget == 0 {
        return None;
    }
    **path_budget -= 1;
    Some(search(from, dest, free))
}

/// a から b へ、まっすぐの線に近いマス（a は入れない。隣どうしは、斜めも入れて隣）。64 マスまで（遠くの持ち主へ向かうアレイが、10 tick ごとに
/// 線の先のチャンクを全部読まないように。着いた所から、また調べる）
fn line(a: P, b: P) -> Vec<P> {
    let n = (0..3).map(|i| (b[i] - a[i]).abs()).max().unwrap_or(0);
    (1..=n.min(64)).map(|k| [0, 1, 2].map(|i| a[i] + ((b[i] - a[i]) as f32 * k as f32 / n as f32 + 0.5).floor() as i32)).collect()
}

/// 隣のマス a → b で、角をすり抜けない（間のマスも b も空いている）
fn clear(free: &mut impl FnMut(P) -> bool, a: P, b: P) -> bool {
    (1..8).all(|i| {
        let p = [0, 1, 2].map(|j| if i >> j & 1 == 1 { b[j] } else { a[j] });
        p == a || free(p)
    })
}

/// 26 方向の A*。着けなければ、いちばん近い所まで
fn search(from: P, dest: P, mut free: impl FnMut(P) -> bool) -> Vec<P> {
    let far = |p: P| ((0..3).map(|i| (p[i] - dest[i]).pow(2)).sum::<i32>() as f32).sqrt();
    let h = |p: P| (far(p) * 150.0) as u32;
    let mut open = BinaryHeap::from([Reverse((h(from), from))]);
    // マス → 来た所・費用
    let mut came: Map<P, (P, u32)> = Map::default();
    let mut closed: Map<P, ()> = Map::default();
    came.insert(from, (from, 0));
    let mut best = (h(from), from);
    let mut n = 0;
    while let Some(Reverse((_, cur))) = open.pop() {
        if closed.insert(cur, ()).is_some() {
            continue;
        }
        if h(cur) < best.0 {
            best = (h(cur), cur);
        }
        n += 1;
        if cur == dest || n > NODES {
            break;
        }
        // まわり 3×3×3 の空き
        let at = |i: usize| [cur[0] + i as i32 / 9 - 1, cur[1] + i as i32 / 3 % 3 - 1, cur[2] + i as i32 % 3 - 1];
        let mut g = [true; 27];
        for (i, v) in g.iter_mut().enumerate().filter(|x| x.0 != 13) {
            *v = free(at(i));
        }
        let cost = came[&cur].1;
        for i in (0..27).filter(|&i| i != 13) {
            let (x, y, z) = (i / 9, i / 3 % 3, i % 3);
            let ok = [x, 1].iter().all(|&a| [y, 1].iter().all(|&b| [z, 1].iter().all(|&e| g[a * 9 + b * 3 + e])));
            let p = at(i);
            if !ok || closed.contains_key(&p) {
                continue;
            }
            let to = cost + [0, 100, 141, 173][(x != 1) as usize + (y != 1) as usize + (z != 1) as usize];
            if came.get(&p).is_none_or(|v| to < v.1) {
                came.insert(p, (cur, to));
                open.push(Reverse((to + h(p), p)));
            }
        }
    }
    let mut path = vec![];
    let mut p = best.1;
    while p != from {
        path.push(p);
        p = came[&p].0;
    }
    path.reverse();
    path
}

// ---- 記録 ----

/// ハッピーガストの家（BDS と同じ形: HomePos・HomeDimensionId）
pub(super) fn save(m: &Mob, c: &mut Compound) {
    if let Some(h) = m.ai.x.fly.home {
        c.insert("HomePos", f3(h));
        c.insert("HomeDimensionId", Value::Int(m.dim));
    }
}

pub(super) fn load(m: &mut Mob, c: &Compound) {
    m.ai.x.fly.home = float_list(c, "HomePos").and_then(|v| <[f32; 3]>::try_from(v).ok());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shared() -> Shared {
        let _ = crate::data::vanilla();
        Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap())
    }

    /// 高さ 200 の宙に 1 匹（ブロックは何も無い）
    fn mob(sh: &Shared, id: &str, baby: bool) -> Mob {
        let mut ms = Mobs::default();
        let rid = ms.spawn(sh, tables().find(&format!("minecraft:{id}")).unwrap(), [0.5, 200.0, 0.5], 0.0, true);
        let mut m = ms.list.remove(&rid).unwrap();
        m.baby_ticks = if baby { 1000 } else { 0 };
        m.vel = [0.0; 3];
        m
    }

    /// n tick 飛ぶ。毎 tick の後の位置
    fn fly(sh: &Shared, m: &mut Mob, n: usize) -> Vec<[f32; 3]> {
        let (mut t, mut rng) = (Terrain::default(), Rng::seeded(7));
        let k = of(m).unwrap();
        (0..n)
            .map(|_| {
                m.age += 1;
                let (mut budget, mut actions) = (4, vec![]);
                let mut c = Ctx { sh, t: &mut t, players: &[], tick: m.age, rng: &mut rng, sky: 15, difficulty: 2, path_budget: &mut budget, actions: &mut actions };
                follow(m, &mut c, k, false);
                for i in 0..3 {
                    m.pos[i] += m.vel[i];
                }
                drag(m, k, false);
                m.pos
            })
            .collect()
    }

    /// 全速（BDS 1.26.70.3 12/24 bp/KaroFl1 の測り。1 tick）
    #[test]
    fn full_speed_like_bds() {
        let sh = shared();
        for (id, baby, want) in [("bee", false, 0.163), ("allay", false, 0.072), ("happy_ghast", true, 0.050), ("parrot", false, 0.222), ("happy_ghast", false, 0.178)] {
            let mut m = mob(&sh, id, baby);
            m.ai.x.prop = 1;
            if of(&m) == Some(Fly::Ghast) {
                head_for(&mut m, Some([0.5, 200.0, 60.5]));
            } else {
                m.ai.goal = Some(([0.5, 200.0, 60.5], 1.0));
            }
            let v = fly(&sh, &mut m, 101);
            let got = v[100][2] - v[99][2];
            assert!((got - want).abs() < want * 0.03, "{id} {got} BDS {want}");
        }
    }

    /// ハチは、行き先に着いたあと、そのまわりで止まる
    #[test]
    fn bee_settles_at_the_end() {
        let sh = shared();
        let mut m = mob(&sh, "bee", false);
        m.ai.goal = Some(([5.5, 202.0, 7.5], 1.0));
        let v = fly(&sh, &mut m, 200);
        assert!(m.ai.goal.is_none());
        assert!(dist2(v[199], [5.5, 202.25, 7.5]) < 0.01, "{:?}", v[199]);
        assert!(dist2(v[199], v[198]) < 1e-6);
        assert!(!busy(&m));
    }

    /// オウムは、道が終わると 1 tick に .11〜.12 で降りる
    #[test]
    fn parrot_sinks_after_the_path() {
        let sh = shared();
        let mut m = mob(&sh, "parrot", false);
        m.on_ground = false;
        m.ai.goal = Some(([0.5, 200.0, 6.5], 1.0));
        let v = fly(&sh, &mut m, 120);
        assert!(m.ai.goal.is_none() && heavy(&m) && busy(&m));
        let down = v[118][1] - v[119][1];
        // (v − .08) × .98 × .6 の行き着く速さ
        assert!((down - 0.1142).abs() < 0.001, "{down}");
        assert!((v[119][2] - 6.5).abs() < 1.6, "{}", v[119][2]);
    }

    /// 誘われた大人のハッピーガストは、14 離れた人の足もとから 7.6 で止まる（BDS 1.26.70.3 12/22: 7.56〜7.77）
    #[test]
    fn ghast_stops_short_of_the_bait() {
        let sh = shared();
        let mut m = mob(&sh, "happy_ghast", false);
        m.ai.x.prop = 1;
        m.pos = [0.0, 202.0, 0.0];
        let feet = [0.0, 200.0, 13.85];
        let eye = [0.0, 201.62, 13.85];
        for _ in 0..260 {
            let near = dist2(m.pos, eye).sqrt() <= TEMPT_STOP;
            head_for(&mut m, (!near).then_some(eye));
            fly(&sh, &mut m, 1);
        }
        let d = dist2(m.pos, feet).sqrt();
        assert!((7.3..=7.9).contains(&d), "{d}");
    }

    #[test]
    fn line_is_straight() {
        assert_eq!(line([0, 0, 0], [4, 2, 0]), [[1, 1, 0], [2, 1, 0], [3, 2, 0], [4, 2, 0]]);
        assert!(line([3, 3, 3], [3, 3, 3]).is_empty());
        let l = line([0, 0, 0], [-7, 3, 5]);
        assert_eq!((l.len(), l[6]), (7, [-7, 3, 5]));
        assert!(l.windows(2).all(|w| (0..3).all(|i| (w[1][i] - w[0][i]).abs() <= 1)));
    }

    /// 壁を越える・角をすり抜けない・着けなければ近くまで
    #[test]
    fn search_goes_round() {
        // z = 3 に、横 −4〜4・高さ −4〜2 の壁
        let wall = |p: P| p[2] == 3 && p[0].abs() <= 4 && (-4..=2).contains(&p[1]);
        let path = search([0, 0, 0], [0, 0, 6], |p| !wall(p));
        assert_eq!(path.last(), Some(&[0, 0, 6]));
        let mut at = [0, 0, 0];
        for &p in &path {
            assert!(clear(&mut |q| !wall(q), at, p), "{at:?} {p:?}");
            at = p;
        }
        // 囲まれている
        let shut = |p: P| p.iter().all(|v| v.abs() <= 1);
        let path = search([0, 0, 0], [0, 0, 9], shut);
        assert_eq!(path.last(), Some(&[0, 0, 1]));
    }

    #[test]
    fn who_flies() {
        let sh = shared();
        for (id, yes) in [("bee", true), ("bat", true), ("parrot", true), ("happy_ghast", true), ("ghast", false), ("vex", false), ("phantom", false), ("chicken", false)] {
            assert_eq!(of(&mob(&sh, id, false)).is_some(), yes, "{id}");
        }
    }
}
