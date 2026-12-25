//! 水の生き物の泳ぎ（魚・オタマジャクシ・オウムガイ・イルカ・カメ・ウーパールーパー・カエル・ガーディアン・イカ）と、フグのふくらみ。
//!
//! 泳ぎの数は BDS 1.26.70.3（12/24 bp/KaroSw1。32×32×11 の水槽で 400 tick・4 tick ごとの位置）と、行動パック 1.26.66 の値から。
//! 1 tick ごとに、向いた方へ a を足し、動いてから、横は drag・縦は 0.8 を掛ける。k = 前へ × speed_multiplier × underwater_movement として
//! - 横: a = 0.98 k（全速 = a ÷ (1 − drag)）。「前へ」は、movement.sway のモブが movement、movement.amphibious のモブとイルカが
//!   underwater_movement。14 種で合った（1 tick の全速。式 / 測り: タラ .049/.050・サケと熱帯魚 .071/.070・フグ .083/.080・
//!   オウムガイ .077/.077・ゾンビオウムガイ .110/.109・イルカ .110/.110・カメ .141/.140・子ガメ .035/.034・ウーパールーパー .196/.196・
//!   カエル .110/.109・逃げるタラ .074/.07）
//! - 縦: 魚・オウムガイ・ガーディアンは横と別で、残りの高さ × 1.67 k を足す（上限は魚 1.22 k = 1 tick に全速の 1.2 倍、ガーディアン 4.9 k）。
//!   両用のモブは横に進む分の坂の 0.55 倍、イルカはまっすぐ
//! - 助走は両用のモブだけ（歩く時と同じ 10 tick）。向きは 1 tick に max_turn 度まで
//! - 水の中で沈まない（navigation の can_sink が false）。ガーディアンだけは、行き先が無い間 1 tick に 0.1 ずつ沈む
//! - ガーディアンは左右に揺れながら泳ぐ（sway_amplitude 0.05。Java の GuardianMoveControl と同じ式。測った振れ幅 .21・式 .21）
//! - イカは漂うだけで、速さは 1 tick に .0145〜.015 のまま。向きもほとんど変わらない
//!
//! 前の KDS は、イカが 5 倍速く、イルカが 3 分の 1 の速さで、カメ・カエル・オウムガイは底へ沈んで歩いていた。
//! 道は探さず、まっすぐ泳いで行ける所だけを行き先に選ぶ（BDS は道を探して回り込む）。

use super::ai::{self, Ctx};
use super::avoid::touches;
use super::wither::Tgt;
use super::*;
use crate::game::blocks::state;
use crate::game::effects as fx;
use std::sync::OnceLock;

/// 種類ごとの決まり（MobDef の swim。行動パックの movement.*・underwater_movement・water_movement・random_swim・swim_idle）
#[derive(Debug)]
pub struct Swim {
    /// underwater_movement（大人・子）
    under: [f32; 2],
    /// 前へ進む元が movement（movement.sway）。false は underwater_movement
    sway: bool,
    /// random_swim の speed_multiplier
    pub(super) mult: f32,
    /// random_swim の xz_dist・y_dist・interval
    xz: i32,
    y: i32,
    pub(super) every: u64,
    /// 1 tick に回る度（max_turn）
    turn: f32,
    /// 横の水の抵抗（water_movement の drag_factor）
    drag: f32,
    /// 縦の速さ: 0 = 横と別（上限が lift）。ほかは、横に進む分の坂 × この値
    slope: f32,
    lift: f32,
    /// 陸も歩く（movement.amphibious）
    pub(super) walks: bool,
    /// 着いた時に 5 秒休む見込み（swim_idle）
    idle: f32,
    /// 人を見る（look_at_player）
    pub(super) looks: bool,
    /// 行き先が無い間は沈む・左右に揺れる（ガーディアン）
    sinks: bool,
    /// 漂うだけ（イカ）
    drifts: bool,
}

/// search で探す物
#[derive(Default, Clone, Copy, PartialEq)]
enum Find {
    /// 水面のマス
    #[default]
    Water,
    /// 深さ 2 からの水面のマス
    Deep,
    /// 岸（水面と同じ高さで、水に接したブロックの上）
    Shore,
    /// 砂の岸（カメが卵を産める所: turtle.rs の tick）
    Beach,
}

/// 1 匹ごとの覚え
#[derive(Default, Clone)]
pub struct Mem {
    /// search: 探している物・次に調べる番号・調べ始めた所・次に調べてよい時（age）
    what: Find,
    at: i32,
    org: [i32; 3],
    wait: u64,
    /// search で見つけて、向かっている所
    to: [f32; 3],
    /// カメ: 陸へ上がる・上がった後、水へ戻り始めてよい時（age）
    ashore: bool,
    back: u64,
    /// イカの進む向き（長さ 1。まだ決めていなければ 0）
    dir: [f32; 3],
    /// イルカ（dolphin.rs）
    pub(super) dolphin: super::dolphin::Mem,
}

const FISH: Swim = Swim {
    under: [0.1; 2],
    sway: true,
    mult: 1.0,
    xz: 16,
    y: 4,
    every: 0,
    turn: 30.0,
    drag: 0.8,
    slope: 0.0,
    lift: 1.22,
    walks: false,
    idle: 0.1,
    looks: false,
    sinks: false,
    drifts: false,
};
const BOTH: Swim = Swim { sway: false, xz: 30, y: 15, slope: 0.55, walks: true, idle: 0.0, looks: true, ..FISH };
const GUARD: Swim = Swim { under: [0.12; 2], xz: 10, y: 7, every: 80, lift: 4.9, idle: 0.0, sinks: true, ..FISH };

static COD: Swim = FISH;
static SALMON: Swim = Swim { under: [0.12; 2], ..FISH };
static PUFFER: Swim = Swim { under: [0.13; 2], idle: 0.0, ..FISH };
static TADPOLE: Swim = Swim { xz: 10, y: 7, every: 100, idle: 0.0, looks: true, ..FISH };
static NAUTILUS: Swim = Swim { under: [0.07, 0.15], mult: 1.5, ..FISH };
static ZOMBIE_NAUTILUS: Swim = Swim { mult: 1.5, ..FISH };
static DOLPHIN: Swim = Swim { under: [0.15; 2], sway: false, xz: 20, y: 7, turn: 10.0, slope: 1.0, idle: 0.0, looks: true, ..FISH };
static TURTLE: Swim = Swim { under: [0.12, 0.06], turn: 5.0, drag: 0.9, ..BOTH };
static AXOLOTL: Swim = Swim { under: [0.2; 2], turn: 15.0, idle: 0.05, ..BOTH };
static FROG: Swim = Swim { under: [0.15; 2], ..BOTH };
static GUARDIAN: Swim = GUARD;
/// エルダーの速さは測っていない（浮く速さの上限はガーディアンと同じにした）
static ELDER: Swim = Swim { under: [0.3; 2], mult: 0.5, every: 120, lift: 1.57, ..GUARD };
static SQUID: Swim = Swim { idle: 0.0, drifts: true, ..FISH };

/// MobDef を作る時に引く（行動パックの独自モブは custom_move.rs）
pub(super) fn of(id: &str) -> Option<&'static Swim> {
    Some(match id.strip_prefix("minecraft:")? {
        "cod" => &COD,
        "salmon" | "tropicalfish" => &SALMON,
        "pufferfish" => &PUFFER,
        "tadpole" => &TADPOLE,
        "nautilus" => &NAUTILUS,
        "zombie_nautilus" => &ZOMBIE_NAUTILUS,
        "dolphin" => &DOLPHIN,
        "turtle" => &TURTLE,
        "axolotl" => &AXOLOTL,
        "frog" => &FROG,
        "guardian" => &GUARDIAN,
        "elder_guardian" => &ELDER,
        "squid" | "glow_squid" => &SQUID,
        _ => return None,
    })
}

/// 水の流れに押されない（Java の isPushedByFluid。ガーディアンは押される。イカが流れに逆らえるのは Java だけ: minecraft.wiki「Squid」）
pub(super) fn steady(d: &MobDef) -> bool {
    d.swim.is_some_and(|s| !s.sinks && !s.drifts)
}

/// 水の中の、水の生き物か
pub(super) fn wet(m: &Mob, c: &mut Ctx) -> bool {
    m.def().swim.is_some() && physics::in_water(c.t, c.sh, m.pos, m.size().1)
}

/// to へ向けて 1 tick 分の速さを足す（mult = 振る舞いの speed_multiplier）。動いた後の抵抗は drag
pub(super) fn push(m: &mut Mob, s: &Swim, to: [f32; 3], mult: f32) {
    let under = s.under[m.is_baby() as usize];
    let base = if s.sway { m.move_speed.unwrap_or(m.def().speed) } else { under };
    let mut fwd = (base * mult * (m.effects.movement() / 0.1)).max(0.0);
    if s.walks {
        let age = m.age;
        fwd = ai::stride(&mut m.ai, age, fwd, None);
    }
    let k = fwd * under;
    let d = [to[0] - m.pos[0], to[1] - m.pos[1], to[2] - m.pos[2]];
    let dh = (d[0] * d[0] + d[2] * d[2]).sqrt();
    if dh > 0.05 {
        m.yaw = ai::rotlerp(m.yaw, (-d[0].atan2(d[2])).to_degrees(), s.turn);
    }
    let (sin, cos) = m.yaw.to_radians().sin_cos();
    // すぐ近くでは弱める（真上・真下の行き先のまわりを回らない）
    let a = 0.98 * k * (dh / 0.5).min(1.0);
    m.vel[0] -= sin * a;
    m.vel[2] += cos * a;
    if s.slope > 0.0 {
        let full = 0.98 * k / (1.0 - s.drag);
        m.vel[1] += 0.2 * (s.slope * full * d[1] / dh.max(0.5)).clamp(-full, full);
    } else {
        m.vel[1] += (1.67 * k * d[1]).clamp(-s.lift * k, s.lift * k);
    }
    if s.sinks {
        // 番号は大きいので、余りを取ってから
        let t = ((m.age + m.rid) % 100_000) as f32;
        let side = (t * 0.5).sin() * 0.05;
        m.vel[0] += side * cos;
        m.vel[2] += side * sin;
        m.vel[1] += (t * 0.75).sin() * 0.05 * (cos + sin) * 0.25;
    }
    if m.ai.look_at.is_none() {
        m.head_yaw = m.yaw;
    }
}

/// 水の中で動いた後の抵抗と、沈む分
pub(super) fn drag(m: &mut Mob, s: &Swim) {
    m.vel[0] *= s.drag;
    m.vel[2] *= s.drag;
    m.vel[1] *= 0.8;
    if s.sinks && m.ai.x.spot.is_none() {
        m.vel[1] -= 0.02;
    }
}

/// まっすぐ泳いで行けるか（間のマスが全部、当たりの無い水）
pub(super) fn open(c: &mut Ctx, from: [f32; 3], to: [f32; 3]) -> bool {
    let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
    let n = (d[0].abs().max(d[1].abs()).max(d[2].abs()) * 1.5).ceil().max(1.0) as i32;
    (1..=n).all(|i| {
        let k = i as f32 / n as f32;
        let p = [0, 1, 2].map(|a| (from[a] + d[a] * k).floor() as i32);
        c.t.is_water(c.sh, p) && c.t.boxes(c.sh, p).is_empty()
    })
}

/// p のマスへ泳ぐ時の行き先。足がマスの底の面に来る高さ（BDS: 9 種の魚などが、横へ泳ぐ間ちょうどこの高さで止まった）
fn into(c: &mut Ctx, from: [f32; 3], p: [i32; 3]) -> Option<[f32; 3]> {
    let (x, y, z) = (p[0] as f32 + 0.5, p[1] as f32, p[2] as f32 + 0.5);
    open(c, from, [x, y + 0.3, z]).then_some([x, y, z])
}

/// 泳ぐ先の候補を 1 つ（自分から横 r・縦 ry の中）。top = 水面のマスでもよい
pub(super) fn spot(m: &Mob, c: &mut Ctx, r: i32, ry: i32, top: bool) -> Option<[f32; 3]> {
    let at = cell(m.pos);
    let p = [at[0] + c.rng.range(-r, r), at[1] + c.rng.range(-ry, ry), at[2] + c.rng.range(-r, r)];
    let ok = c.t.is_water(c.sh, p) && (top || c.t.is_water(c.sh, [p[0], p[1] + 1, p[2]]));
    if ok { into(c, m.pos, p) } else { None }
}

fn cell(p: [f32; 3]) -> [i32; 3] {
    p.map(|v| v.floor() as i32)
}

pub(super) fn go(m: &mut Mob, to: [f32; 3], mult: f32) {
    m.ai.goal = Some((to, mult));
    m.ai.stuck_at = m.age;
    m.ai.stuck_pos = m.pos;
}

/// to へ近づく泳ぎ先: 横 r・縦 ry の中から n 回選んで、いちばん近づく所（横で 2 より近くなるものだけ）
pub(super) fn toward(m: &Mob, c: &mut Ctx, to: [f32; 3], r: i32, ry: i32, n: i32) -> Option<[f32; 3]> {
    let left = |p: [f32; 3]| (p[0] - to[0]).hypot(p[2] - to[2]);
    let mut best = (left(m.pos) - 2.0, None);
    for _ in 0..n {
        if let Some(p) = spot(m, c, r, ry, true).filter(|p| left(*p) < best.0) {
            best = (left(p), Some(p));
        }
    }
    best.1
}

/// 水と陸の境を越える（家へ帰るカメ）: 水の中なら岸、陸なら水面を探して向かう。true = 向かった・まだ探している
pub(super) fn cross(m: &mut Mob, c: &mut Ctx, wet: bool) -> bool {
    match search(m, c, if wet { Find::Shore } else { Find::Water }, 16, 5, 40) {
        Some(Some(to)) => {
            m.ai.x.swim.to = to;
            // 着けない時、次を探すのは 2 秒後
            m.ai.x.swim.wait = m.age + 40;
            if wet { go(m, to, 1.0) } else { ai::stroll_to(m, c, to, 1.0) }
            true
        }
        Some(None) => false,
        None => m.age >= m.ai.x.swim.wait,
    }
}

/// 着いたか。ゆっくり回るモブ（カメ・イルカ・ウーパールーパー）は、すぐわきを通り過ぎた時も（まわりを回り続けない）
pub(super) fn arrived(m: &Mob, s: &Swim, to: [f32; 3]) -> bool {
    let reach = ai::waypoint_reach(super::body_box(m).0);
    let d = [to[0] - m.pos[0], to[1] - m.pos[1], to[2] - m.pos[2]];
    let (sin, cos) = m.yaw.to_radians().sin_cos();
    let passed = s.turn < 30.0 && d[0] * d[0] + d[2] * d[2] < 4.0 && cos * d[2] - sin * d[0] < 0.0;
    (d[0].abs() < reach && d[2].abs() < reach || passed) && d[1].abs() < 1.0
}

/// 100 tick 泳いでも、行き先へ 0.5 も近づけなかった（壁の角・流れ）
pub(super) fn stuck(m: &mut Mob, to: [f32; 3]) -> bool {
    if m.age < m.ai.stuck_at + 100 {
        return false;
    }
    // 見始めてから間があいていたら、数え直すだけ
    let watched = m.age < m.ai.stuck_at + 110;
    let left = |p: [f32; 3]| ai::dist2(p, to).sqrt();
    let still = left(m.ai.stuck_pos) - left(m.pos) < 0.5;
    m.ai.stuck_at = m.age;
    m.ai.stuck_pos = m.pos;
    watched && still
}

/// 水の中の毎 tick の動き（ai::steer から）。行き先へまっすぐ泳ぐ
pub(super) fn follow(m: &mut Mob, c: &mut Ctx, s: &Swim) {
    if s.drifts {
        let v = DRIFT * if hunted(m).is_some() { 6.3 } else { 1.0 };
        for i in 0..3 {
            m.vel[i] += m.ai.x.swim.dir[i] * v * 0.2;
        }
        return;
    }
    // 陸で探した道は使わない（上がったら探し直す）
    m.ai.path.clear();
    m.ai.path_goal = None;
    let Some((mut to, mult)) = m.ai.goal else { return };
    // 相手・獲物を追う間の行き先は、考えのほうが決める
    if m.ai.target.is_none() && m.ai.x.prey.is_none() {
        if arrived(m, s, to) {
            m.ai.goal = None;
            let calm = m.ai.x.scared == 0 && m.ai.panic_until <= m.age && m.ai.mate.is_none() && m.ai.tempted.is_none();
            if calm && c.rng.f32() < s.idle {
                m.ai.next_think = m.age + 100;
            }
            // 大人のカメは、ときどき陸へ上がる（move_to_land。見込みは測っていない）
            if calm && !m.is_baby() && m.def().id == "minecraft:turtle" && c.rng.next() % 16 == 0 {
                m.ai.x.swim.ashore = true;
            }
            return;
        }
        if stuck(m, to) {
            m.ai.goal = None;
            return;
        }
    }
    // 歩けないモブは、水の上へは出ない
    if !s.walks && to[1] > m.pos[1] && !c.t.is_water(c.sh, cell([m.pos[0], m.pos[1] + m.size().1 + 0.1, m.pos[2]])) {
        to[1] = m.pos[1];
    }
    push(m, s, to, mult);
}

/// 泳ぎ回る（ai::wander の頭から毎 tick）。true なら、陸の歩き回りはしない
pub(super) fn roam(m: &mut Mob, c: &mut Ctx, s: &Swim) -> bool {
    let wet = wet(m, c);
    let id = m.def().id.as_str();
    if id == super::turtle::ID && super::turtle::think(m, c, wet) {
        return true;
    }
    if wet && id == super::dolphin::ID && super::dolphin::think(m, c) {
        return true;
    }
    if s.drifts {
        if wet {
            drift(m, c);
        }
        return true;
    }
    if !wet {
        // 陸では、歩けるモブは水を探しながら歩き回り、ほかは動かない
        return !s.walks || to_water(m, c);
    }
    // 岸へ上がるもの。探すのは泳ぎ回りながら（行動パックの優先順は move_to_land が random_swim・random_stroll より先）
    let heading = m.ai.goal.is_some_and(|g| g.0 == m.ai.x.swim.to);
    if id == "minecraft:frog" {
        if !heading {
            frog(m, c);
        }
        return true;
    }
    if id == "minecraft:turtle" && !m.is_baby() {
        // 上がると 10〜20 秒は陸にいる（Java の MoveToBlockGoal の間。BDS では測っていない）
        m.ai.x.swim.back = m.age + 200 + (m.age + m.rid) % 200;
        let lays = super::turtle::laying(m);
        if !heading && (lays || m.ai.x.swim.ashore) {
            // 家に着いた身ごもったカメは砂の岸へ（無ければ、どの岸でも。あとは turtle.rs の tick が砂へ歩かせる）
            let beach = lays && !m.ai.x.swim.ashore;
            let found = if beach { search(m, c, Find::Beach, 16, 4, 20) } else { search(m, c, Find::Shore, 16, 5, 10) };
            if let Some(to) = found {
                m.ai.x.swim.ashore = beach && to.is_none();
                if let Some(to) = to {
                    m.ai.x.swim.to = to;
                    go(m, to, 1.0);
                    return true;
                }
            }
        }
    }
    if m.ai.goal.is_some() || m.ai.next_think > m.age {
        return true;
    }
    if s.every > 0 && c.rng.next() % s.every != 0 {
        return true;
    }
    // 広い範囲で見つからなければ、だんだん狭く・浅い水では水面のマスへも（小さい池や水槽でも泳ぐ。狭めるのは KDS の決まり）
    let to = [(s.xz, s.y, false), (8, 4, false), (3, 2, false), (8, 1, true), (2, 1, true)].into_iter().find_map(|(r, ry, top)| (0..10).find_map(|_| spot(m, c, r, ry, top)));
    match to {
        Some(to) => go(m, to, s.mult),
        None => m.ai.next_think = m.age + 10,
    }
    true
}

/// 陸のカメ・ウーパールーパーが水へ戻る（move_to_water の search_range・search_height・search_count）。ウーパールーパーは深さ 2 からの水だけ
/// （minecraft.wiki「Axolotl」・MCPE-122278）。身ごもったカメは、卵を産むまで戻らない。道は水面のマスまでしか無い（path.rs。水の中は follow が泳ぐ）
fn to_water(m: &mut Mob, c: &mut Ctx) -> bool {
    let (what, r, n) = match m.def().id.as_str() {
        "minecraft:turtle" if !m.ai.x.flag && m.age >= m.ai.x.swim.back => (Find::Water, if m.is_baby() { 15 } else { 16 }, 10),
        "minecraft:axolotl" => (Find::Deep, 16, 1),
        _ => {
            // 次に水へ入ったら、岸は近い順に探し直す
            m.ai.x.swim.at = 0;
            return false;
        }
    };
    if m.ai.goal.is_some_and(|g| g.0 == m.ai.x.swim.to) {
        return true;
    }
    let Some(Some(to)) = search(m, c, what, r, 5, n) else { return false };
    m.ai.x.swim.to = to;
    // 着けない時（柵の中など）、次を探すのは 2 秒後（道を探す数を使い切らない）
    m.ai.x.swim.wait = m.age + 40;
    ai::stroll_to(m, c, to, 1.0);
    m.ai.goal.is_some()
}

/// 水の中のカエル: 岸を探して上がる（move_to_land 横 30・縦 8。search_count は 80 だが、軽くするため 40）。
/// 見つからない間は、ときどき（random_stroll。1/120）水面を泳ぐ（BDS: 岸の無い水槽では、水面まで上がって 7〜8 マスずつ泳ぐ）
fn frog(m: &mut Mob, c: &mut Ctx) {
    if let Some(Some(to)) = search(m, c, Find::Shore, 30, 8, 40) {
        m.ai.x.swim.to = to;
        go(m, to, 1.0);
        return;
    }
    if m.ai.goal.is_some() || c.rng.next() % 120 != 0 {
        return;
    }
    let at = cell(m.pos);
    let to = (0..10).find_map(|_| {
        let (x, z) = (at[0] + c.rng.range(-10, 10), at[2] + c.rng.range(-10, 10));
        let y = (at[1] - 7..=at[1] + 7).rev().find(|&y| c.t.is_water(c.sh, [x, y, z]))?;
        into(c, m.pos, [x, y, z])
    });
    if let Some(to) = to {
        go(m, to, 1.0);
    }
}

/// 上が水でなく、体の入る水
fn surface(c: &mut Ctx, p: [i32; 3]) -> bool {
    let up = [p[0], p[1] + 1, p[2]];
    c.t.is_water(c.sh, p) && !c.t.is_water(c.sh, up) && c.t.passable(c.sh, up)
}

/// p が探している物か。そうなら、向かう所
fn fits(c: &mut Ctx, what: Find, p: [i32; 3]) -> Option<[f32; 3]> {
    let up = [p[0], p[1] + 1, p[2]];
    let to = [p[0] as f32 + 0.5, p[1] as f32, p[2] as f32 + 0.5];
    if matches!(what, Find::Water | Find::Deep) {
        return (surface(c, p) && (what == Find::Water || c.t.is_water(c.sh, [p[0], p[1] - 1, p[2]]))).then_some(to);
    }
    // 岸: 水からは 1 段しか上がれないので、水面と同じ高さのブロックだけ
    if c.t.is_water(c.sh, p) || !c.t.standable(c.sh, p) || c.t.is_water(c.sh, up) || !c.t.passable(c.sh, up) {
        return None;
    }
    if ![[1, 0], [-1, 0], [0, 1], [0, -1]].iter().any(|d| surface(c, [p[0] + d[0], p[1], p[2] + d[1]])) {
        return None;
    }
    let (block, above) = (c.t.block(c.sh, p), c.t.block(c.sh, up));
    let sand = above == c.sh.air && matches!(state::short(&c.sh.blocks, block), "sand" | "red_sand");
    (what == Find::Shore || sand).then_some([to[0], to[1] + 1.0, to[2]])
}

/// 近くを、1 tick に n マスずつ、高さ 1 段ごとに近い順で調べる（n = search_count。順番は Java の MoveToBlockGoal と同じで、
/// 自分の高さの 1 つ下・同じ・2 つ下・1 つ上…の段）。Some(Some) = あった（次はその続きから）、Some(None) = 横 r・縦 h の中に無かった
/// （200 tick 休む）、None = まだ
fn search(m: &mut Mob, c: &mut Ctx, what: Find, r: i32, h: i32, n: i32) -> Option<Option<[f32; 3]>> {
    let here = cell([m.pos[0], m.pos[1] + 0.4, m.pos[2]]);
    let age = m.age;
    let mem = &mut m.ai.x.swim;
    if mem.what != what {
        (mem.what, mem.at, mem.wait) = (what, 0, 0);
    }
    if age < mem.wait {
        return None;
    }
    // 8 より離れたら、そこから調べ直す
    if mem.at == 0 || (0..3).any(|i| (here[i] - mem.org[i]).abs() > 8) {
        mem.at = 0;
        mem.org = here;
    }
    let flat = (2 * r + 1) * (2 * r + 1);
    for _ in 0..n {
        let i = mem.at;
        if i >= flat * (2 * h + 1) {
            mem.at = 0;
            mem.wait = age + 200;
            return Some(None);
        }
        mem.at += 1;
        let (j, (dx, dz)) = (i / flat, spiral(i % flat));
        let dy = if j % 2 == 0 { -1 - j / 2 } else { j / 2 };
        if let Some(to) = fits(c, what, [mem.org[0] + dx, mem.org[1] + dy, mem.org[2] + dz]) {
            return Some(Some(to));
        }
    }
    None
}

/// 0 から順に、真ん中・まわりの 8・その外の 16…
fn spiral(n: i32) -> (i32, i32) {
    if n <= 0 {
        return (0, 0);
    }
    let l = (((n as f32).sqrt() + 1.0) / 2.0).floor() as i32;
    let k = n - (2 * l - 1) * (2 * l - 1);
    let o = k % (2 * l);
    match k / (2 * l) {
        0 => (-l + o, -l),
        1 => (l, -l + o),
        2 => (l - o, l),
        _ => (-l, l - o),
    }
}

/// イカの速さ（1 tick）
const DRIFT: f32 = 0.0147;

/// 80 tick の内に殴った人（BDS は 70〜90 tick で逃げ終わる）
fn hunted(m: &Mob) -> Option<ConnId> {
    m.last_player_hit.filter(|h| m.age < h.1 + 80).map(|h| h.0)
}

/// イカの進む向き: 底が 5 より近い間は上へ、水面が近ければ下へ寄せ、壁では折り返す。殴られたら 80 tick の間、12 以内の相手と反対へ
/// 6.3 倍で（BDS 1.26.70.3 12/25 bp/KaroSea2: 1 tick に横 0.085・上 0.03 で、相手から 12〜13.5 まで離れた）
fn drift(m: &mut Mob, c: &mut Ctx) {
    let mut d = m.ai.x.swim.dir;
    if d == [0.0; 3] || c.rng.next() % 600 == 0 {
        let a = c.rng.f32() * std::f32::consts::TAU;
        d = [a.sin(), c.rng.f32() * 0.6 - 0.3, a.cos()];
    }
    let from = hunted(m).and_then(|id| c.players.iter().find(|p| p.id == id)).map(ai::chest).filter(|p| ai::dist2(*p, m.pos) < 144.0);
    if let Some(p) = from {
        d = [m.pos[0] - p[0], m.pos[1] - p[1], m.pos[2] - p[2]];
    } else if (c.tick + m.rid) % 10 == 0 {
        let at = cell(m.pos);
        if !c.t.is_water(c.sh, [at[0], at[1] + 2, at[2]]) {
            d[1] += (-0.3 - d[1]) * 0.2;
        } else if (1..=5).any(|k| !c.t.is_water(c.sh, [at[0], at[1] - k, at[2]])) {
            d[1] += (0.6 - d[1]) * 0.2;
        }
    }
    for i in 0..3 {
        let mut shut = |by: f32| {
            let mut p = m.pos;
            p[i] += by;
            let p = cell(p);
            !c.t.is_water(c.sh, p) || !c.t.boxes(c.sh, p).is_empty()
        };
        let by = d[i].signum() * 0.9;
        if shut(by) {
            d[i] = if shut(-by) { 0.0 } else { -d[i] };
        }
    }
    let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(0.01);
    m.ai.x.swim.dir = d.map(|v| v / l);
    if d[0].abs() + d[2].abs() > 0.05 * l {
        m.yaw = ai::rotlerp(m.yaw, (-d[0].atan2(d[2])).to_degrees(), 10.0);
    }
}

/// フグの段階を 1 つ進める（0 しぼんだまま・1 ふくらみ始め・2 半分・3 いっぱい・4 しぼみ始め）。near = 相手が近い
fn puff_step(st: u8, until: u64, age: u64, near: bool) -> (u8, u64) {
    match st {
        0 if near => (1, age + 40),
        1 if age >= until => (2, age + 40),
        2 if near => (3, 0),
        2 if age >= until => (0, 0),
        3 if !near => (4, age + 60),
        4 if age >= until => (2, age + 40),
        _ => (st, until),
    }
}

/// フグ（pufferfish.json の entity_sensor・timer・area_attack・mob_effect）。人（クリエイティブも）か、水の生き物でないモブ・ウーパールーパーが
/// 2.5 まで来ると半分ふくらみ、2 秒たってもまだいれば、いっぱいにふくらむ。いっぱいの間は、体から 0.2 までの相手（クリエイティブの人は除く）を
/// 0.5 秒ごとに 2 刺して、毒（10 秒）を付ける。2.9 の中にだれもいなくなると 3 秒で半分、さらに 2 秒で元に戻る。
/// BDS 1.26.70.3（12/24 bp/KaroSw1）: 人が 2.9 先では変わらず、2.6 先で 2 tick 後に半分。牛は 44 tick 後にいっぱい・46 tick 後から 10 tick ごとに 2。
/// 離れて 63 tick 後に半分・104 tick 後に元へ。ゾンビ・ドラウンド・防具立てにもふくらむが傷つかず、イカ・カメにはふくらまない。
/// 刺した相手が飛ぶかは測っていない（飛ばさない）。人への傷が難しさで変わるのは minecraft.wiki「Pufferfish」。前の KDS のフグは、ふくらまず、刺さなかった
pub(super) fn puff(m: &mut Mobs, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox) {
    // 1 = ふくらむ相手・2 = 刺す相手でもある・3 = フグ
    static KINDS: OnceLock<Vec<u8>> = OnceLock::new();
    super::dolphin::tick(m, shared, out);
    if m.tick % 2 != 0 {
        return;
    }
    let kinds = KINDS.get_or_init(|| {
        let has = |d: &MobDef, f: &str| d.families.iter().any(|x| x == f);
        let of = |d: &MobDef| match d.id.as_str() {
            "minecraft:pufferfish" => 3,
            _ if !has(d, "mob") || has(d, "aquatic") && !has(d, "axolotl") => 0,
            _ if has(d, "undead") || has(d, "inanimate") => 1,
            _ => 2,
        };
        tables().defs.iter().map(of).collect()
    });
    let kind = |x: &Mob| if x.dead.is_none() && x.health > 0.0 { kinds.get(x.def).copied().unwrap_or(0) } else { 0 };
    let fish: Vec<(u64, i32, [f32; 3])> = m.list.values().filter(|x| kind(x) == 3 && m.ticks_chunk(shared, x.dim, x.chunk())).map(|x| (x.rid, x.dim, x.pos)).collect();
    if fish.is_empty() {
        return;
    }
    let by = |dim: i32, p: [f32; 3]| fish.iter().any(|f| f.1 == dim && (f.2[0] - p[0]).abs() < 6.0 && (f.2[2] - p[2]).abs() < 6.0);
    // 次元・足もと・大きさ・だれ・傷つくか
    let mut foes: Vec<(i32, [f32; 3], (f32, f32), Tgt, bool)> = vec![];
    for x in m.list.values() {
        let k = kind(x);
        if (k == 1 || k == 2) && by(x.dim, x.pos) {
            foes.push((x.dim, x.pos, x.size(), Tgt::M(x.rid), k == 2));
        }
    }
    for (&id, s) in sessions.iter() {
        let feet = super::critters::sfeet(s);
        if s.state == State::InGame && !s.dead && matches!(s.game_mode, 0..=2) && by(s.dim, feet) {
            foes.push((s.dim, feet, (0.6, s.body.height()), Tgt::P(id), s.game_mode != 1 && !s.join_loading()));
        }
    }
    let stab = difficulty_scale(2.0, shared.body.difficulty());
    for (rid, dim, at) in fish {
        let Some(x) = m.list.get_mut(&rid) else { continue };
        let (size, age, was) = (x.size(), x.age, x.ai.x.st);
        let r = match was {
            0 | 2 => 2.5,
            3 => 2.9,
            _ => 0.0,
        };
        let near = r > 0.0 && foes.iter().any(|f| f.0 == dim && touches(at, (0.0, 0.0), r, f.1, f.2));
        (x.ai.x.st, x.ai.x.until) = puff_step(was, x.ai.x.until, age, near);
        let look = [0, 1, 1, 2, 2][x.ai.x.st.min(4) as usize];
        if x.variant != look {
            // 統合版には音が無い。Java の人にだけ
            let p = voice(x, if x.variant < look { "blow_up" } else { "blow_out" });
            for &v in x.viewers.iter().filter(|v| crate::java::is_java(**v)) {
                out.push(v, &p);
            }
            x.variant = look;
            x.meta_dirty = true;
        }
        // 刺すのは、いっぱいになった次（2 tick 後）から
        if was < 3 || look < 2 || age < x.ai.x.cd {
            continue;
        }
        let hit: Vec<Tgt> = foes.iter().filter(|f| f.4 && f.0 == dim && touches(at, size, 0.2, f.1, f.2)).map(|f| f.3).collect();
        if hit.is_empty() {
            continue;
        }
        x.ai.x.cd = age + 10;
        let sting = voice(x, "sting");
        let who = crate::script::active().then(|| crate::script::events::mdesc(x));
        let _dim = crate::game::dim::enter(dim);
        for t in hit {
            if let Some(who) = &who {
                crate::script::events::damager(who.clone(), None);
            }
            match t {
                Tgt::P(id) => {
                    let Some(s) = sessions.get_mut(&id) else { continue };
                    let src = crate::game::survival::Source { key: "death.attack.mob", armour: true, resistance: true, fire: false, attacker: Some("%entity.pufferfish.name".into()) };
                    crate::script::events::with_cause("contact", || crate::game::survival::hurt(s, shared, stab, src));
                    s.add_effect(fx::POISON, 0, 200, true);
                    if crate::java::is_java(id) {
                        out.push(id, &sting);
                    }
                }
                Tgt::M(r) => {
                    let Some(t) = m.list.get_mut(&r) else { continue };
                    t.hurt(2.0, &Hit { player: None, fire: false, from: None, kb: 0.0, cause: "contact" }, out);
                    t.add_effect(fx::POISON, 0, 200, true, out);
                }
            }
        }
        crate::script::events::clear_damager();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 足場の無い水の中を n tick 泳ぐ。毎 tick の動き
    fn swim(id: &str, baby: bool, to: [f32; 3], mult: f32, n: usize) -> (Mob, Vec<[f32; 3]>) {
        let _ = crate::data::vanilla();
        let sh = crate::game::session::Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap());
        let mut ms = Mobs::default();
        let rid = ms.spawn(&sh, tables().find(&format!("minecraft:{id}")).unwrap(), [0.5, 50.0, 0.5], 0.0, true);
        let mut m = ms.list.remove(&rid).unwrap();
        m.baby_ticks = if baby { 1000 } else { 0 };
        m.move_speed = None;
        m.vel = [0.0; 3];
        let s = m.def().swim.unwrap();
        let mut v = vec![];
        for _ in 0..n {
            m.age += 1;
            m.ai.x.spot = Some(to);
            push(&mut m, s, to, mult);
            for i in 0..3 {
                m.pos[i] += m.vel[i];
            }
            v.push(m.vel);
            drag(&mut m, s);
        }
        (m, v)
    }

    /// 横の全速（BDS 1.26.70.3 12/24 bp/KaroSw1 の測り。1 tick）
    #[test]
    fn full_speed_like_bds() {
        for (id, baby, want) in [
            ("cod", false, 0.050),
            ("salmon", false, 0.070),
            ("tropicalfish", false, 0.070),
            ("pufferfish", false, 0.081),
            ("tadpole", false, 0.050),
            ("nautilus", false, 0.077),
            ("zombie_nautilus", false, 0.109),
            ("dolphin", false, 0.110),
            ("turtle", false, 0.1403),
            ("turtle", true, 0.0344),
            ("axolotl", false, 0.1956),
            ("frog", false, 0.109),
        ] {
            let mult = of(&format!("minecraft:{id}")).unwrap().mult;
            let (_, v) = swim(id, baby, [0.5, 50.0, 1000.5], mult, 120);
            let got = v[119][2];
            assert!((got - want).abs() < want * 0.04, "{id} {got} BDS {want}");
        }
    }

    /// 魚は、横とは別に、目ざす高さまで 1 tick に .061（タラ）で上がる
    #[test]
    fn fish_rise_apart_from_run() {
        let (m, v) = swim("cod", false, [0.5, 58.0, 1000.5], 1.0, 200);
        assert!((v[60][1] - 0.061).abs() < 0.003, "{}", v[60][1]);
        assert!((m.pos[1] - 58.0).abs() < 0.3, "{}", m.pos[1]);
    }

    /// ガーディアンは、行き先が無いと 1 tick に 0.1 ずつ沈む
    #[test]
    fn guardian_sinks_when_idle() {
        let (mut m, _) = swim("guardian", false, [0.5, 50.0, 0.5], 1.0, 1);
        m.ai.x.spot = None;
        for _ in 0..60 {
            drag(&mut m, &GUARDIAN);
        }
        assert!((m.vel[1] + 0.1).abs() < 0.002, "{}", m.vel[1]);
    }

    #[test]
    fn who_swims() {
        for (id, yes) in [("cod", true), ("squid", true), ("frog", true), ("elder_guardian", true), ("drowned", false), ("strider", false), ("cow", false)] {
            assert_eq!(tables().defs[tables().by_id[&format!("minecraft:{id}")]].swim.is_some(), yes, "{id}");
        }
        assert!(steady(&tables().defs[tables().by_id["minecraft:cod"]]));
        assert!(!steady(&tables().defs[tables().by_id["minecraft:squid"]]));
        assert!(!steady(&tables().defs[tables().by_id["minecraft:guardian"]]));
    }

    /// どのマスも 1 回ずつ、近い輪から
    #[test]
    fn spiral_covers_a_square() {
        let all: Vec<_> = (0..33 * 33).map(spiral).collect();
        assert_eq!(all.iter().collect::<HashSet<_>>().len(), 33 * 33);
        assert!(all.windows(2).all(|w| w[0].0.abs().max(w[0].1.abs()) <= w[1].0.abs().max(w[1].1.abs())));
        assert_eq!(all.iter().map(|p| p.0.abs().max(p.1.abs())).max(), Some(16));
    }

    /// フグの段階（BDS 1.26.70.3: 2.6 先で半分、2 秒後にいっぱい。離れて約 60 tick で半分、さらに 40 tick で元へ）
    #[test]
    fn puffer_steps() {
        let mut s = (0, 0);
        let mut run = |from: u64, to: u64, near: bool| {
            let mut log = vec![];
            for age in (from..to).step_by(2) {
                let was = s.0;
                s = puff_step(s.0, s.1, age, near);
                if s.0 != was {
                    log.push((age, s.0));
                }
            }
            log
        };
        assert_eq!(run(100, 200, true), [(100, 1), (140, 2), (142, 3)]);
        assert_eq!(run(200, 400, false), [(200, 4), (260, 2), (300, 0)]);
        // 半分のうちに離れると、いっぱいにはならない
        assert_eq!(run(400, 402, true), [(400, 1)]);
        assert_eq!(run(402, 600, false), [(440, 2), (480, 0)]);
    }
}
