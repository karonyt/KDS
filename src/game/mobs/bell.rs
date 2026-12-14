//! 鐘と村（鐘ごとの村）。
//!
//! 鳴らす: 触る（blocks/mod.rs の use_on）・レッドストーンの信号（redstone の Fx::Bell）。
//! - その場で音（bell.hit）と、ブロックエンティティ Bell（Ringing・Direction・Ticks）を送る（クライアントが揺らす）。
//! - 鳴った鐘は RUNG にためて、モブの tick（tick）で 1 回だけ見る（毎 tick 何かを探すのは、鳴った直後の鐘だけ）。
//! - 村人: 32 ブロック以内の村人は起きて（眠っていれば）家（ベッド）へ逃げ込み、30 秒そこにいる（BDS の villager_v2 の behavior.hide: duration 30・poi_type bed。
//!   範囲は Java の BellBlockEntity と同じ 32）。家が無ければ近くの空いたベッドへ。
//! - 襲撃者（イリジャー・ウィッチ・ラヴェジャー・襲撃の番号つき）: 鳴らしたときに 48 ブロック以内にいれば、40 tick 後に
//!   48 ブロック以内の襲撃者を 60 tick 光らせる（Java と同じ数）。統合版には発光の効果・フラグが無い（gophertunnel v1.63 の
//!   EntityDataFlag・effects.rs の表に無い）ので、光っている間 5 tick ごとに minecraft:glow_particle を体のまわりに出して見せる。
//!
//! 村（village_at）: 鐘 1 つが 1 つの村。ベッド（頭の側）と仕事場のブロックは、48 ブロック（高さ ±16）以内のいちばん近い鐘の村に入る。
//! 村の範囲は鐘とその村の POI を囲む箱を、横に 32・縦に 12 広げたもの。POI は spots.rs の一覧（人の近くのチャンクだけ）から読む。
//! 襲撃（raid.rs）はこの村の中で始まり、中心は鐘。鐘の無い村（ベッドと仕事場だけ）は前と同じ palette の見方で、中心は人の場所。

use super::spots::{dist2, Kind, Spots, P};
use super::{send_to, Mobs};
use crate::game::players::Outbox;
use crate::game::session::{Session, Shared};
use crate::nethernet::server::ConnId;
use crate::proto::nbt::{Compound, Value};
use std::collections::HashMap;
use std::sync::Mutex;

/// 鳴った鐘（次元, 位置）。blocks・redstone から入れ、モブの tick で取り出す
static RUNG: Mutex<Vec<(i32, P)>> = Mutex::new(Vec::new());

/// 村人が隠れる範囲・時間（tick）
const HIDE_R: f32 = 32.0;
const HIDE_TICKS: u64 = 600;
/// 襲撃者を見る範囲・光るまで・光っている間
const RAIDER_R: f32 = 48.0;
const RESONATE: u64 = 40;
const GLOW_TICKS: u64 = 60;
/// 村: 鐘から POI までの範囲・広げる幅
pub const VILLAGE_R: f32 = 48.0;
const VILLAGE_DY: f32 = 16.0;
const PAD_XZ: i32 = 32;
const PAD_Y: i32 = 12;

#[derive(Default)]
pub struct Bells {
    /// 襲撃者が近くにいた鐘（次元, 位置, 鳴った tick）
    resonating: Vec<(i32, P, u64)>,
    /// 光っている襲撃者（rid, 終わる tick）
    pub glowing: Vec<(u64, u64)>,
    /// 試験・ログ用: [鳴った数, 隠れた村人の数, 光った襲撃者の数]
    pub stats: [u32; 3],
}

/// 鳴らす（触った・信号）。face は叩いた面（0〜5。分からなければ 255）
pub fn ring(sessions: &HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, dim: i32, p: P, rid: u32, face: u8) {
    // BDS 1.26.66: 位置はブロックの角（+0.5 しない）・ExtraData −1・EntityType 空（gt-join bellproj で撮った）
    let snd = crate::proto::packets::packet(123, |w| {
        w.string("block.bell.hit").vec3([p[0] as f32, p[1] as f32, p[2] as f32]).vari32(-1).string("").bool(false).bool(false).i64(-1).bool(false);
    });
    out.broadcast(sessions, &snd, None);
    // 揺れる向き（統合版の横向き 0 南・1 西・2 北・3 東）= 押した向き（叩いた面の反対。BDS 1.26.70.3: 南の面を叩くと 2）。
    // 上下の面なら鐘の向き。東西の面は対称からの推測
    let dir = match face {
        2 => 0,
        3 => 2,
        4 => 3,
        5 => 1,
        _ => crate::game::blocks::state::get_i(&shared.blocks, rid, "direction").unwrap_or(0),
    };
    let mut be = Compound::new();
    be.insert("id", Value::String("Bell".into()));
    be.insert("Ringing", Value::Byte(1));
    be.insert("Direction", Value::Int(dir));
    be.insert("Ticks", Value::Int(0));
    be.insert("x", Value::Int(p[0]));
    be.insert("y", Value::Int(p[1]));
    be.insert("z", Value::Int(p[2]));
    out.broadcast(sessions, &crate::game::blocks::block_actor_data(p, &be), None);
    let mut g = RUNG.lock().unwrap();
    if g.len() < 256 {
        g.push((dim, p));
    }
}

/// 飛び道具（矢・トライデント・投げ物・火の玉）が当たったブロックが鐘なら鳴らす。vel は飛んできた速さ（当たった面を決める）
pub fn projectile_hit(sessions: &HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, dim: i32, p: P, rid: u32, vel: [f32; 3]) {
    if shared.blocks.by_hash(rid).is_none_or(|b| b.name != "minecraft:bell") {
        return;
    }
    let (ax, ay, az) = (vel[0].abs(), vel[1].abs(), vel[2].abs());
    // 入ってきた側の面（0 下・1 上・2 北・3 南・4 西・5 東）
    let face = if ay >= ax && ay >= az {
        if vel[1] < 0.0 { 1 } else { 0 }
    } else if ax >= az {
        if vel[0] > 0.0 { 4 } else { 5 }
    } else if vel[2] > 0.0 {
        2
    } else {
        3
    };
    ring(sessions, shared, out, dim, p, rid, face);
}

fn is_raider(m: &super::Mob) -> bool {
    let d = m.def();
    m.raid_id != 0 || d.families.iter().any(|f| f == "illager") || matches!(d.id.as_str(), "minecraft:witch" | "minecraft:ravager")
}

fn near(a: [f32; 3], p: P, r: f32) -> bool {
    dist2(p, a) <= r * r
}

/// 毎 tick（mobs::tick から）。鳴った鐘が無く、光っている襲撃者もいなければ何もしない
pub fn tick(m: &mut Mobs, shared: &Shared, out: &mut Outbox) {
    let now = m.tick;
    let rung: Vec<(i32, P)> = std::mem::take(&mut *RUNG.lock().unwrap());
    if rung.is_empty() && m.bells.resonating.is_empty() && m.bells.glowing.is_empty() {
        return;
    }
    let _ = shared;
    for (dim, p) in rung {
        m.bells.stats[0] += 1;
        // 村人は家へ
        let mut hid = 0;
        let mut raiders = false;
        for x in m.list.values_mut() {
            if x.dim != dim || x.dead.is_some() {
                continue;
            }
            if !raiders && is_raider(x) && near(x.pos, p, RAIDER_R) {
                raiders = true;
            }
            if near(x.pos, p, HIDE_R) {
                if let Some(v) = x.vl.as_mut() {
                    v.hide_until = x.age + HIDE_TICKS;
                    hid += 1;
                }
                // 眠っている村人は起きる（BDS 1.26.70.3: 夜に鳴らすと 32 以内の 4 体ともすぐ起き、ベッドの脇に立って寝直さない。
                // 前は起こさず、鐘を鳴らしても眠ったままだった。12/14 運営の報告）。そのあと隠れる間はベッドの所にいる
                super::vlife::wake(x);
                // 行動パックのモブの behavior.hide（custom_ai/extra.rs）
                if let Some(st) = x.bpx.as_mut() {
                    st.alarm_at = x.age.max(1);
                }
            }
        }
        m.bells.stats[1] += hid;
        if raiders {
            m.bells.resonating.push((dim, p, now));
        }
        if super::dbg() {
            eprintln!("鐘: {p:?}（次元 {dim}）が鳴った。隠れる村人 {hid}・襲撃者 {}", if raiders { "あり" } else { "なし" });
        }
    }
    // 鳴って 40 tick: 48 以内の襲撃者を光らせる
    if !m.bells.resonating.is_empty() {
        let (due, keep): (Vec<_>, Vec<_>) = m.bells.resonating.drain(..).partition(|x| now >= x.2 + RESONATE);
        m.bells.resonating = keep;
        for (dim, p, _) in due {
            let ids: Vec<u64> = m.list.values().filter(|x| x.dim == dim && x.dead.is_none() && is_raider(x) && near(x.pos, p, RAIDER_R)).map(|x| x.rid).collect();
            for rid in ids {
                m.bells.stats[2] += 1;
                match m.bells.glowing.iter_mut().find(|g| g.0 == rid) {
                    Some(g) => g.1 = now + GLOW_TICKS,
                    None => m.bells.glowing.push((rid, now + GLOW_TICKS)),
                }
                if super::dbg() {
                    eprintln!("鐘: 襲撃者 {rid} が光る（{GLOW_TICKS} tick）");
                }
            }
        }
    }
    // 光っている間は 5 tick ごとに粒
    if !m.bells.glowing.is_empty() {
        m.bells.glowing.retain(|g| g.1 > now);
        if now % 5 == 0 {
            for &(rid, _) in &m.bells.glowing {
                let Some(x) = m.list.get(&rid) else { continue };
                if x.dead.is_some() {
                    continue;
                }
                let d = x.def();
                let h = d.height * x.scale();
                for k in 0..3 {
                    let a = (now as f32 * 0.7 + k as f32 * 2.1).sin();
                    let b = (now as f32 * 0.7 + k as f32 * 2.1).cos();
                    let pos = [x.pos[0] + a * d.width * 0.6, x.pos[1] + h * (0.3 + 0.3 * k as f32), x.pos[2] + b * d.width * 0.6];
                    send_to(out, &x.viewers, &crate::proto::packets_cmd::spawn_particle(x.dim as u8, pos, "minecraft:glow_particle"));
                }
            }
        }
    }
}

/// 光っているか（試験・ログ用）
pub fn glowing(m: &Mobs, rid: u64) -> bool {
    m.bells.glowing.iter().any(|g| g.0 == rid && g.1 > m.tick)
}

/// 鐘ごとの村
#[derive(Clone, Debug, PartialEq)]
pub struct Village {
    pub bell: P,
    pub lo: P,
    pub hi: P,
    pub beds: usize,
    pub jobs: usize,
}

impl Village {
    pub fn contains(&self, c: [f32; 3]) -> bool {
        (0..3).all(|i| c[i] >= self.lo[i] as f32 && c[i] < (self.hi[i] + 1) as f32)
    }
    pub fn center(&self) -> [f32; 3] {
        [self.bell[0] as f32 + 0.5, self.bell[1] as f32, self.bell[2] as f32 + 0.5]
    }
}

/// 鐘のまわりの村（その鐘の POI と範囲）
pub fn village_of(spots: &Spots, dim: i32, bell: P) -> Village {
    let c = [bell[0] as f32 + 0.5, bell[1] as f32 + 0.5, bell[2] as f32 + 0.5];
    let bells = spots.near_f(dim, c, VILLAGE_R * 2.0, VILLAGE_DY * 2.0, |k| k == Kind::Bell);
    let (mut lo, mut hi) = (bell, bell);
    let (mut beds, mut jobs) = (0, 0);
    for (p, k) in spots.near_f(dim, c, VILLAGE_R, VILLAGE_DY, |k| matches!(k, Kind::Bed | Kind::Job(_))) {
        let pc = [p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5];
        // いちばん近い鐘がこの鐘のときだけ（同じ距離なら位置の小さい方）
        let mine = bells.iter().filter(|(b, _)| (b[1] as f32 - pc[1]).abs() <= VILLAGE_DY).min_by(|a, b| dist2(a.0, pc).total_cmp(&dist2(b.0, pc)).then(a.0.cmp(&b.0))).is_none_or(|(b, _)| *b == bell);
        if !mine {
            continue;
        }
        if k == Kind::Bed {
            beds += 1;
        } else {
            jobs += 1;
        }
        for i in 0..3 {
            lo[i] = lo[i].min(p[i]);
            hi[i] = hi[i].max(p[i]);
        }
    }
    lo = [lo[0] - PAD_XZ, lo[1] - PAD_Y, lo[2] - PAD_XZ];
    hi = [hi[0] + PAD_XZ, hi[1] + PAD_Y, hi[2] + PAD_XZ];
    Village { bell, lo, hi, beds, jobs }
}

/// c が入っている村（ベッドが 1 つ以上ある鐘の村。いくつかあれば鐘の近い方）
pub fn village_at(spots: &Spots, dim: i32, c: [f32; 3]) -> Option<Village> {
    let mut bells = spots.near_f(dim, c, VILLAGE_R + PAD_XZ as f32 + 2.0, VILLAGE_DY + PAD_Y as f32 + 2.0, |k| k == Kind::Bell);
    bells.sort_by(|a, b| dist2(a.0, c).total_cmp(&dist2(b.0, c)).then(a.0.cmp(&b.0)));
    bells.into_iter().map(|(b, _)| village_of(spots, dim, b)).find(|v| v.beds > 0 && v.contains(c))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spots(list: &[(P, Kind)]) -> Spots {
        let mut s = Spots::default();
        for &(p, k) in list {
            s.at.insert((0, p), k);
        }
        s
    }

    #[test]
    fn village_per_bell() {
        // 鐘 2 つ（100 離れている）。ベッドは近い方の鐘の村に入る
        let s = spots(&[([0, 64, 0], Kind::Bell), ([100, 64, 0], Kind::Bell), ([10, 64, 0], Kind::Bed), ([90, 64, 0], Kind::Bed), ([60, 64, 0], Kind::Job(1)), ([5, 64, 5], Kind::Job(2))]);
        let a = village_of(&s, 0, [0, 64, 0]);
        let b = village_of(&s, 0, [100, 64, 0]);
        assert_eq!((a.beds, a.jobs), (1, 1));
        assert_eq!((b.beds, b.jobs), (1, 1)); // 60 は 100 の鐘のほうが近い
        assert_eq!(a.lo, [-32, 52, -32]);
        assert_eq!(a.hi, [10 + 32, 76, 5 + 32]);
        assert_eq!(village_at(&s, 0, [3.0, 64.0, 3.0]).map(|v| v.bell), Some([0, 64, 0]));
        assert_eq!(village_at(&s, 0, [97.0, 64.0, 3.0]).map(|v| v.bell), Some([100, 64, 0]));
        // 村の外（鐘から遠い）
        assert_eq!(village_at(&s, 0, [300.0, 64.0, 0.0]), None);
        // ベッドの無い鐘は村ではない
        let s2 = spots(&[([0, 64, 0], Kind::Bell), ([5, 64, 5], Kind::Job(2))]);
        assert_eq!(village_at(&s2, 0, [1.0, 64.0, 1.0]), None);
    }
}
