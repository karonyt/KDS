//! イルカ（dolphin.json。考えは swim::roam、まとめて行うのは tick）
//!
//! - たまに水面から跳ねる（random_breach）
//! - 人に付いて泳ぐ（swim_with_entity）・魚をもらうと沈没船か海底遺跡へ案内する（find_underwater_treasure）・
//!   陸では 2 分で乾いて、0.5 秒ごとに 1 ずつ傷む（同じ試験で 2388 tick から 10 tick ごと）（drying_out_timer。雨の中では乾かない）。仲間の怒り（broadcast_range 16）は ai::on_hurt から。

use super::ai::{self, Ctx};
use super::*;
use std::sync::Mutex;

pub(super) const ID: &str = "minecraft:dolphin";

/// 1 匹ごとの覚え
#[derive(Default, Clone, Copy)]
pub struct Mem {
    /// 案内する先（構造物の真ん中）
    treasure: Option<[f32; 3]>,
    /// 付いて泳いでいる人と、前に見た位置（進む向きを知るため）
    with: Option<ConnId>,
    seen: [f32; 3],
    /// 水面へ跳ねに向かっている（諦める age。0 = していない）
    leap: u64,
    /// 陸で乾いた tick
    dry: u32,
}

/// swim_with_entity: 0.5 秒ごとに見て、付き始めるのは 0.1・やめるのは 0.0333。20 の中の人、5 まで寄る、12 より離れたら速く
const CHECK: u64 = 10;
const START: f32 = 0.1;
const STOP: f32 = 0.0333;
const FIND: f32 = 20.0;
const CLOSE: f32 = 5.0;
const LAG: f32 = 12.0;
/// find_underwater_treasure の stop_distance・speed_multiplier
const THERE: f32 = 50.0;
const LEAD: f32 = 2.0;
/// drying_out_timer の total_time（秒）
const DRY: u32 = 120 * 20;

/// 水の中の考え（swim::roam から毎 tick）。true なら、ふだんの泳ぎ回りはしない
pub(super) fn think(m: &mut Mob, c: &mut Ctx) -> bool {
    if m.ai.x.swim.dolphin.treasure.is_some() {
        return lead(m, c);
    }
    if m.ai.x.swim.dolphin.leap != 0 {
        return leap(m, c);
    }
    swim_with(m, c) || start_leap(m, c)
}

/// 水面から跳ねる（random_breach。横 6 の中の水面へ泳いで、向いている方へ跳び出す）。
/// BDS では、いつも動く random_swim のほうが先の番号なので、たまにしか番が回らない。BDS 1.26.70.3 12/25 bp/KaroSea1・KaroSea3:
/// のべ 15 頭・45,000 tick で 4 回・足がいちばん高い所は水面の 2.0 上
fn start_leap(m: &mut Mob, c: &mut Ctx) -> bool {
    if m.is_baby() || c.rng.next() % BREACH != 0 {
        return false;
    }
    let at = m.pos.map(|v| v.floor() as i32);
    let (x, z) = (at[0] + c.rng.range(-6, 6), at[2] + c.rng.range(-6, 6));
    let d = [(x - at[0]) as f32, (z - at[2]) as f32];
    let l = d[0].hypot(d[1]);
    // 水面は、いまの高さから 10 上まで
    let Some(y) = (at[1]..at[1] + 10).find(|&y| !c.t.is_water(c.sh, [x, y + 1, z])).filter(|_| l >= 2.0) else { return false };
    // 水面の下 2 マスは水・上 3 マスは空いている。跳んで行く先（4 先）も同じ（陸へ跳び出さない）
    for q in [[x, z], [x + (d[0] / l * 4.0).round() as i32, z + (d[1] / l * 4.0).round() as i32]] {
        if !(y - 1..=y).all(|v| c.t.is_water(c.sh, [q[0], v, q[1]])) || (1..=3).any(|k| c.t.is_water(c.sh, [q[0], y + k, q[1]]) || !c.t.boxes(c.sh, [q[0], y + k, q[1]]).is_empty()) {
            return false;
        }
    }
    let to = [x as f32 + 0.5, y as f32 + 0.3, z as f32 + 0.5];
    if !super::swim::open(c, m.pos, to) {
        return false;
    }
    m.ai.x.swim.dolphin.leap = m.age + 100;
    super::swim::go(m, to, 1.0);
    true
}

/// 水面へ向かっている間。頭の上が水でなくなったら、向いている方へ跳ぶ
fn leap(m: &mut Mob, c: &mut Ctx) -> bool {
    let at = m.pos.map(|v| v.floor() as i32);
    if !c.t.is_water(c.sh, [at[0], at[1] + 1, at[2]]) {
        let (sin, cos) = m.yaw.to_radians().sin_cos();
        m.vel = [-sin * OUT[0], OUT[1], cos * OUT[0]];
    } else if m.ai.goal.is_some() && m.age < m.ai.x.swim.dolphin.leap {
        return true;
    }
    m.ai.goal = None;
    m.ai.x.swim.dolphin.leap = 0;
    true
}

/// 跳ねに行く割合（1 tick に 1/n）と、跳び出す速さ（横・縦）
const BREACH: u64 = 10_000;
const OUT: [f32; 2] = [0.4, 0.75];

/// 泳ぐ姿勢（体の高さ 0.6）の人にだけ付いて来る。BDS 1.26.70.3 12/25 bp/KaroSea4: 泳いで回る人・泳ぐ姿勢で止まった人には 3 頭とも 2〜6 まで
/// 寄って付いて来て、立ったまま水の中を動く人には来なかった（9〜24 離れたまま）
fn swims(p: &PlayerView) -> bool {
    p.tall <= 0.65
}

/// 宝へ案内する: 近づく所を選びながら 2 倍で泳ぎ、横 50 の中まで来たら終わる
fn lead(m: &mut Mob, c: &mut Ctx) -> bool {
    let Some(to) = m.ai.x.swim.dolphin.treasure else { return false };
    if (to[0] - m.pos[0]).hypot(to[2] - m.pos[2]) <= THERE {
        m.ai.x.swim.dolphin.treasure = None;
        return false;
    }
    if m.ai.goal.is_none() && m.ai.next_think <= m.age {
        match super::swim::toward(m, c, to, 16, 4, 10) {
            Some(p) => super::swim::go(m, p, LEAD),
            // 岸などで近づけない: 少し泳ぎ回ってから
            None => {
                m.ai.next_think = m.age + 20;
                if let Some(p) = (0..10).find_map(|_| super::swim::spot(m, c, 16, 4, false)) {
                    super::swim::go(m, p, LEAD);
                }
            }
        }
    }
    true
}

/// 人に付いて泳ぐ。true なら付いている
fn swim_with(m: &mut Mob, c: &mut Ctx) -> bool {
    let near = |m: &Mob, p: &PlayerView, r: f32| ai::dist2(p.feet, m.pos) <= r * r;
    if m.is_baby() {
        return false;
    }
    if (m.age + m.rid) % CHECK == 0 {
        match m.ai.x.swim.dolphin.with {
            None if c.rng.f32() < START => {
                let mut who: Vec<(f32, ConnId, [f32; 3])> = c.players.iter().filter(|p| p.dim == m.dim && swims(p) && near(m, p, FIND)).map(|p| (ai::dist2(p.feet, m.pos), p.id, p.feet)).collect();
                who.sort_by(|a, b| a.0.total_cmp(&b.0));
                if let Some(w) = who.into_iter().find(|w| c.t.is_water(c.sh, w.2.map(|v| v.floor() as i32))) {
                    (m.ai.x.swim.dolphin.with, m.ai.x.swim.dolphin.seen) = (Some(w.1), w.2);
                }
            }
            Some(_) if c.rng.f32() < STOP => m.ai.x.swim.dolphin.with = None,
            _ => {}
        }
    }
    let Some(id) = m.ai.x.swim.dolphin.with else { return false };
    let Some((feet, half)) = c.players.iter().find(|p| p.id == id && p.dim == m.dim && swims(p) && near(m, p, FIND * 1.5)).map(|p| (p.feet, p.half)) else {
        m.ai.x.swim.dolphin.with = None;
        return false;
    };
    if !c.t.is_water(c.sh, feet.map(|v| v.floor() as i32)) {
        m.ai.x.swim.dolphin.with = None;
        return false;
    }
    if (m.age + m.rid) % CHECK != 0 {
        return true;
    }
    let was = std::mem::replace(&mut m.ai.x.swim.dolphin.seen, feet);
    let far = ai::dist2(feet, m.pos).sqrt() - half;
    let mult = if far > LAG { 2.5 } else { 1.5 };
    if far > CLOSE {
        super::swim::go(m, feet, mult);
        return true;
    }
    // そばでは、人の進む向きにそろえて並んで泳ぐ（人が止まっていれば、行き先は変えない）
    let v = [feet[0] - was[0], feet[2] - was[2]];
    let l = v[0].hypot(v[1]);
    if l > 0.3 {
        let to = [m.pos[0] + v[0] / l * 6.0, m.pos[1], m.pos[2] + v[1] / l * 6.0];
        if super::swim::open(c, m.pos, to) {
            super::swim::go(m, to, mult);
        }
    } else if m.ai.goal.is_none() {
        // 泳ぐ姿勢のまま止まっている人のまわりでは、5 の中を泳ぐ
        let r = CLOSE as i32;
        if let Some(p) = (0..5).find_map(|_| super::swim::spot(m, c, r, 2, false).filter(|p| ai::dist2(*p, feet) <= CLOSE * CLOSE)) {
            super::swim::go(m, p, 1.0);
        }
    }
    true
}

/// 魚をもらった（life.rs の interact から）: いちばん近い沈没船か海底遺跡を探させる。探すのは別スレッド（tick を止めない）
/// （minecraft.wiki「Dolphin」: 「When dolphins are fed raw fish, they swim to the nearest shipwreck or ocean ruins」）
pub(super) fn fed(m: &Mob) {
    let (rid, dim, at) = (m.rid, m.dim, m.pos.map(|v| v as i32));
    if m.ai.x.swim.dolphin.treasure.is_some() || ASKED.lock().map_or(true, |mut a| a.replace(rid).is_some()) {
        return;
    }
    let _ = std::thread::Builder::new().name("dolphin".into()).spawn(move || {
        let keys = ["minecraft:shipwreck", "minecraft:shipwreck_beached", "minecraft:ocean_ruin_cold", "minecraft:ocean_ruin_warm"];
        let found = crate::worldgen::server::locate_structure(dim, &keys, at[0], at[2], 30, std::time::Duration::from_secs(5));
        if let (Some((p, ..)), Ok(mut f)) = (found, FOUND.lock()) {
            f.push((rid, p.map(|v| v as f32)));
        }
        if let Ok(mut a) = ASKED.lock() {
            *a = None;
        }
    });
}

/// いま探している 1 匹と、見つけた物
static ASKED: Mutex<Option<u64>> = Mutex::new(None);
static FOUND: Mutex<Vec<(u64, [f32; 3])>> = Mutex::new(Vec::new());

/// 毎 tick（swim::puff から）
pub(super) fn tick(m: &mut Mobs, shared: &Shared, out: &mut Outbox) {
    for (rid, p) in FOUND.lock().map(|mut f| std::mem::take(&mut *f)).unwrap_or_default() {
        if let Some(x) = m.list.get_mut(&rid) {
            x.ai.x.swim.dolphin.treasure = Some(p);
        }
    }
    if m.tick % 10 == 0 {
        dry(m, shared, out);
    }
}

/// 陸で乾く: 水から出て 2 分たつと、0.5 秒ごとに 1 傷つく。雨に濡れている間は進まない・水に入ると元に戻る
/// （minecraft.wiki「Dolphin」の Weaknesses・dolphin.json の drying_out_timer）
fn dry(m: &mut Mobs, shared: &Shared, out: &mut Outbox) {
    let list: Vec<(u64, i32, [f32; 3], f32)> = m.list.values().filter(|x| x.def().id == ID && x.dead.is_none()).map(|x| (x.rid, x.dim, x.pos, x.size().1)).collect();
    if list.is_empty() {
        return;
    }
    let rain = shared.ws.weather.lock().map(|w| w.rain).unwrap_or(false);
    for (rid, dim, pos, h) in list {
        if !m.ticks_chunk(shared, dim, ((pos[0].floor() as i32) >> 4, (pos[2].floor() as i32) >> 4)) {
            continue;
        }
        let _dim = crate::game::dim::enter(dim);
        let t = m.terrain_in(dim);
        let wet = physics::in_water(t, shared, pos, h);
        let p = [pos[0].floor() as i32, (pos[1] + h).floor() as i32, pos[2].floor() as i32];
        let rained = !wet && rain && dim == 0 && t.sky_top(shared, p[0], p[2]) < p[1] && !super::spawn::no_rain_at(shared, p);
        let Some(x) = m.list.get_mut(&rid) else { continue };
        let d = &mut x.ai.x.swim.dolphin.dry;
        *d = dried(*d, wet, rained);
        if *d >= DRY {
            x.hurt(1.0, &Hit { player: None, fire: false, from: None, kb: 0.0, cause: "none" }, out);
        }
    }
}

/// 10 tick 後の、乾いた長さ
fn dried(d: u32, wet: bool, rained: bool) -> u32 {
    if wet {
        0
    } else if rained {
        d.min(DRY - 10)
    } else {
        (d + 10).min(DRY)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2 分で乾き、雨の中では進まず、水に入ると元に戻る
    #[test]
    fn dries_out_in_two_minutes() {
        let mut d = 0;
        let mut n = 0;
        while d < DRY {
            d = dried(d, false, false);
            n += 10;
        }
        assert_eq!(n, 2400);
        assert!(dried(d, false, true) < DRY);
        assert_eq!(dried(500, false, true), 500);
        assert_eq!(dried(d, true, false), 0);
    }
}
