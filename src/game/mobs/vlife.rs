//! 村人の暮らし: 1 日の予定・家のベッドと仕事場・眠る・繁殖・農民の畑仕事・食べ物・噂（gossip）・アイアンゴーレム。
//! 職業に就く・取引の補充・ゾンビ村人の治療は villager.rs、値段は trade.rs。
//!
//! 予定（BDS の villager_v2.json の scheduler。時刻は 1 日の tick）:
//! - 職業あり: 0〜8000 仕事・8000〜10000 集まる・10000〜11000 仕事・11000〜12000 家へ・12000〜24000 眠る。
//! - 無職・ニート: 2000〜13000 歩き回る・13000〜14000 家へ・14000〜2000 眠る。子供: 0〜11000 遊ぶ・11000〜12000 家へ・12000〜 眠る。
//! POI（ベッドの頭の側・鐘・仕事場のブロック）は spots.rs の一覧から選ぶ（毎 tick ワールドを探さない）。
//! - 家: 48 ブロック以内の、ほかの村人が使っていないベッド（近い順）。壊れたら手放す。
//! - 眠る: 家のベッドへ歩き、1.5 ブロックまで来たらベッドの上に寝る（フラグ Sleeping 76・当たり 幅 1 高さ 0.3。BedPosition 28 は送らない）。
//!   朝・殴られた・触られた（取引の画面は開かない）・ベッドが壊れたら起きる。寝る位置・向き・起きた所は BDS 1.26.70.3 で測った（sleep_pose・stand_up）。
//! - 集まる: 48 ブロック以内の鐘のまわり（無ければ歩き回る）。近く（3 ブロック）の村人と噂を分け合う。
//! 繁殖（Java の VillagerMakeLove に近い形）: 大人で、食べ物 12 点（パン 4・ニンジン/ジャガイモ/ビートルート 1）を持ち、
//!   48 ブロック以内に空いたベッドがあると、8 ブロック以内の同じ条件の村人と恋（ハート）→ 2 ブロックで子供（無職）。親は 12 点ずつ使い、5 分休む。
//! 食べ物: 足元（1.5 ブロック）の パン・ニンジン・ジャガイモ・ビートルート・小麦・種 を拾う。農民は小麦 3 つでパン、
//!   集まる時間に食べ物の少ない村人へ余りを分ける（パン 6・作物 24 より多い分）。
//! 農民: 仕事の時間に、仕事場（堆肥箱）のまわり ±8・高さ -1〜+2 を 10 秒に 1 回だけ読み、育ちきった作物（小麦・ニンジン・ジャガイモ・ビートルート）へ
//!   歩いて取り（その場で植え直す）、空いた耕地には持っている種・作物を植える（mobgriefing のときだけ）。
//! 噂（Java の GossipType を簡単に）: プレイヤーごとに 大きい悪評（倒した -5/点）・小さい悪評（殴った -1/点）・取引（+1/点）。
//!   殴る +25（上限 200）・倒すと見ていた 16 ブロック以内の村人に大きい悪評 +25（上限 100）・取引 1 回 +2（上限 25）。
//!   20 分ごとに 大 -10・小 -20・取引 -2。集まる時間に分け合う（大 -10・小 -20・取引 -20 して渡す）。
//!   値段 -= floor(評判 × price_multiplier)（悪評なら上がる。trade.rs の priced）。
//! アイアンゴーレム: 10 ブロック以内で 3 体以上の村人が逃げていて、16 ブロック以内にゴーレムがいなければ 1 体出す（30 秒に 1 回まで）。
//!
//! 軽さ: 20 tick に 1 回、村人だけを見る（POI は spots の一覧から・ブロックを読むのは農民の畑だけ 10 秒に 1 回）。

use super::spots::Kind;
use super::{send_to, Mob, Mobs};
use crate::game::blocks::state::{self, V};
use crate::game::entities::Entities;
use crate::game::items::Rng;
use crate::game::players::Outbox;
use crate::game::session::{Session, Shared};
use crate::nethernet::server::ConnId;
use crate::proto::nbt::{Compound, Value};
use crate::proto::packets as pk;
use std::collections::{HashMap, HashSet};

/// 持つ食べ物（順番は KaroFood の並び）
pub const FOOD: [&str; 7] = ["minecraft:bread", "minecraft:carrot", "minecraft:potato", "minecraft:beetroot", "minecraft:wheat", "minecraft:wheat_seeds", "minecraft:beetroot_seeds"];
const BREAD: usize = 0;
const WHEAT: usize = 4;
const SEEDS: usize = 5;
const BEET_SEEDS: usize = 6;
/// 繁殖に要る食べ物の点
const LOVE_POINTS: i32 = 12;
const POI_R: f32 = 48.0;
const BREED_CD: i32 = 6000;

/// 噂の種類
pub const MAJOR_NEG: u8 = 0;
pub const MINOR_NEG: u8 = 1;
pub const TRADING: u8 = 2;
const WEIGHT: [i32; 3] = [-5, -1, 1];
const MAX: [i32; 3] = [100, 200, 25];
const DECAY: [i32; 3] = [10, 20, 2];
const SHARE_DEC: [i32; 3] = [10, 20, 20];

#[derive(Clone, Debug)]
pub struct Gossip {
    pub who: String,
    pub kind: u8,
    pub value: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Phase {
    #[default]
    Wander,
    Work,
    Gather,
    Home,
    Sleep,
    Play,
}

#[derive(Clone, Debug, Default)]
pub struct VLife {
    /// 家（ベッドの頭の側）
    pub home: Option<[i32; 3]>,
    pub sleeping: bool,
    /// 眠ったベッド（頭の側, 向き）。起きたら次の tick に横へ立たせて消す（wake・tick）
    pub slept_in: Option<([i32; 3], i32)>,
    /// 起こされてから、また眠れるまで（age。behavior.sleep の timeout_cooldown 10 秒。夜に触られて起きた村人がすぐ寝直さない）
    pub wake_cd: u64,
    /// その近くにいる所（位置, 半径, 速さ）。ai.rs の villager_think が使う
    pub anchor: Option<([f32; 3], f32, f32)>,
    pub food: [u16; 7],
    pub gossip: Vec<Gossip>,
    /// 畑の仕事（位置, 取る = true / 植える = false）
    pub task: Option<([i32; 3], bool)>,
    pub phase: Phase,
    /// 鐘を聞いて家に隠れている間（age。bell.rs）
    pub hide_until: u64,
    farm_at: u64,
    decay_at: u64,
    claim_at: u64,
}

impl VLife {
    pub fn food_points(&self) -> i32 {
        self.food[BREAD] as i32 * 4 + self.food[1] as i32 + self.food[2] as i32 + self.food[3] as i32
    }
    /// 食べ物の点を使う（パンから）
    fn eat_points(&mut self, mut n: i32) {
        while n > 0 && self.food[BREAD] > 0 {
            self.food[BREAD] -= 1;
            n -= 4;
        }
        for i in 1..4 {
            while n > 0 && self.food[i] > 0 {
                self.food[i] -= 1;
                n -= 1;
            }
        }
    }
    pub fn reputation(&self, who: &str) -> i32 {
        self.gossip.iter().filter(|g| g.who == who).map(|g| WEIGHT[g.kind as usize] * g.value).sum()
    }
    pub fn add_gossip(&mut self, who: &str, kind: u8, amount: i32) {
        let k = kind as usize;
        match self.gossip.iter_mut().find(|g| g.who == who && g.kind == kind) {
            Some(g) => g.value = (g.value + amount).min(MAX[k]),
            None => self.gossip.push(Gossip { who: who.to_string(), kind, value: amount.min(MAX[k]) }),
        }
    }
    fn decay(&mut self) {
        for g in &mut self.gossip {
            g.value -= DECAY[g.kind as usize];
        }
        self.gossip.retain(|g| g.value > 0);
    }
}

/// 村全体の状態（Mobs の中）
#[derive(Default)]
pub struct Village {
    golem_at: u64,
    /// プレイヤーに倒された村人（倒した人, 位置, 次元）。次の tick で見ていた村人の噂に
    deaths: Vec<(ConnId, [f32; 3], i32)>,
    food_ids: Option<[i16; 7]>,
    /// 試験・計測用の数（産まれた・取った・植えた・眠った）
    pub stats: [u32; 4],
}

/// 噂のプレイヤーの名前（XUID、無ければ表示名）
pub fn player_key(s: &Session) -> String {
    if s.identity.xuid.is_empty() {
        s.identity.display_name.clone()
    } else {
        s.identity.xuid.clone()
    }
}

fn fast() -> bool {
    static F: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *F.get_or_init(|| std::env::var_os("KARO_VLIFE_FAST").is_some())
}

/// 予定（BDS の scheduler）
pub fn schedule(time: i64, variant: i32, baby: bool) -> Phase {
    let t = time.rem_euclid(24000);
    if baby {
        return match t {
            0..11000 => Phase::Play,
            11000..12000 => Phase::Home,
            _ => Phase::Sleep,
        };
    }
    if !super::villager::employed(variant) {
        return match t {
            2000..13000 => Phase::Wander,
            13000..14000 => Phase::Home,
            _ => Phase::Sleep,
        };
    }
    match t {
        0..8000 | 10000..11000 => Phase::Work,
        8000..10000 => Phase::Gather,
        11000..12000 => Phase::Home,
        _ => Phase::Sleep,
    }
}

fn center(p: [i32; 3]) -> [f32; 3] {
    [p[0] as f32 + 0.5, p[1] as f32, p[2] as f32 + 0.5]
}

fn hd2(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] - b[0]).powi(2) + (a[2] - b[2]).powi(2)
}

/// 死んだ（mod.rs の死ぬ所から）: 村人がプレイヤーに倒されたら覚えておく
pub fn on_death(v: &mut Village, mob: &Mob) {
    if mob.vl.is_none() {
        return;
    }
    if let Some((who, at, _)) = mob.last_player_hit {
        if mob.age < at + 100 {
            v.deaths.push((who, mob.pos, mob.dim));
        }
    }
}

/// プレイヤーが村人を殴った（mod.rs の player_attack から）
pub fn on_player_hit(m: &mut Mob, s: &Session) {
    if let Some(v) = m.vl.as_mut() {
        v.add_gossip(&player_key(s), MINOR_NEG, 25);
        if super::dbg() {
            eprintln!("村人: {} が殴られた → {} の評判 {}", m.rid, s.identity.display_name, v.reputation(&player_key(s)));
        }
    }
}

/// 取引した（mod.rs の traded から）
pub fn on_trade(m: &mut Mob, s: &Session, times: i32) {
    if let Some(v) = m.vl.as_mut() {
        v.add_gossip(&player_key(s), TRADING, 2 * times);
    }
}

/// その人への評判（値段を決める）
pub fn reputation(m: &Mob, s: &Session) -> i32 {
    m.vl.as_ref().map(|v| v.reputation(&player_key(s))).unwrap_or(0)
}

/// 眠っている間の当たりの大きさ（villager_v2.json の behavior.sleep: sleep_collider_width 1・sleep_collider_height 0.3。
/// BDS 1.26.70.3 は眠るときに SetActorData の 53・54 をこの値にし、起きると 0.6・1.9 へ戻す）
pub const SLEEP_W: f32 = 1.0;
pub const SLEEP_H: f32 = 0.3;
/// 寝る高さ（sleep_y_offset 0.6。ベッドのブロックの底から）
const SLEEP_Y: f32 = 0.6;

/// ベッドの向き（direction 0 南・1 西・2 北・3 東）→ 足から頭への向き（x, z）
fn bed_dir(dir: i32) -> [i32; 2] {
    match dir & 3 {
        0 => [0, 1],
        1 => [-1, 0],
        2 => [0, -1],
        _ => [1, 0],
    }
}

/// 寝る位置と向き（BDS 1.26.70.3 で 4 向きとも測った）: 頭の側のブロックの真ん中から足の側へ 0.625・高さ +0.6。
/// 体も頭も足の側を向く（yaw = 向き × 90 + 180。南向きのベッドなら 180）。
pub fn sleep_pose(h: [i32; 3], dir: i32) -> ([f32; 3], f32) {
    let f = bed_dir(dir);
    let pos = [h[0] as f32 + 0.5 - 0.625 * f[0] as f32, h[1] as f32 + SLEEP_Y, h[2] as f32 + 0.5 - 0.625 * f[1] as f32];
    (pos, (((dir & 3) * 90 + 180) % 360) as f32)
}

/// 起きて立つ所（BDS 1.26.70.3: 頭の側のブロックの横 = 向きに直角で + の側（南北のベッドなら東・東西なら南）のブロックの真ん中、高さ +0.5。
/// そこから落ちる）。ふさがっていたら反対の横・足の側の横・頭の先・足の先・斜めの順に、通れて下に立てる所を探す（ここは測っていない）。
fn stand_up(t: &mut super::physics::Terrain, sh: &Shared, h: [i32; 3], dir: i32) -> Option<[f32; 3]> {
    let f = bed_dir(dir);
    let p = if f[0] == 0 { [1, 0] } else { [0, 1] };
    let foot = [h[0] - f[0], h[1], h[2] - f[1]];
    let at = |b: [i32; 3], d: [i32; 2]| [b[0] + d[0], b[1], b[2] + d[1]];
    let neg = |d: [i32; 2]| [-d[0], -d[1]];
    let add = |a: [i32; 2], b: [i32; 2]| [a[0] + b[0], a[1] + b[1]];
    let cands = [
        at(h, p),
        at(h, neg(p)),
        at(foot, p),
        at(foot, neg(p)),
        at(h, f),
        at(foot, neg(f)),
        at(h, add(p, f)),
        at(h, add(neg(p), f)),
        at(foot, add(p, neg(f))),
        at(foot, add(neg(p), neg(f))),
    ];
    cands
        .into_iter()
        .find(|&c| t.passable(sh, c) && t.passable(sh, [c[0], c[1] + 1, c[2]]) && t.standable(sh, [c[0], c[1] - 1, c[2]]))
        .map(|c| [c[0] as f32 + 0.5, c[1] as f32 + 0.5, c[2] as f32 + 0.5])
}

/// 眠っているか（体を動かさない・当たりを小さくする: mod.rs）
pub fn is_sleeping(m: &Mob) -> bool {
    m.vl.as_ref().is_some_and(|v| v.sleeping)
}

/// 起こす（朝・殴られた・触られた・ベッドが壊れた）。旗と当たりはすぐ戻し、立つ所へは次の tick に動かす（BDS も 1 tick あと）。
/// 眠っていなければ false。
pub fn wake(m: &mut Mob) -> bool {
    let Some(v) = m.vl.as_mut() else { return false };
    if !v.sleeping {
        return false;
    }
    v.sleeping = false;
    v.wake_cd = m.age + 200;
    m.meta_dirty = true;
    true
}

/// 眠る姿のフラグ（FlagsTwo の 76 - 64 = 12 番）
pub fn sleep_flags(m: &Mob) -> i64 {
    if m.vl.as_ref().is_some_and(|v| v.sleeping) {
        1 << 12
    } else {
        0
    }
}

// ---- 保存（karo の名前。BDS は読まない） ----

pub fn save(m: &Mob, c: &mut Compound) {
    let Some(v) = m.vl.as_ref() else { return };
    if let Some(h) = v.home {
        c.insert("KaroHome", Value::List(3, h.iter().map(|&x| Value::Int(x)).collect()));
    }
    if v.food.iter().any(|&n| n > 0) {
        c.insert("KaroFood", Value::List(3, v.food.iter().map(|&n| Value::Int(n as i32)).collect()));
    }
    if !v.gossip.is_empty() {
        let l = v
            .gossip
            .iter()
            .map(|g| {
                let mut x = Compound::default();
                x.insert("Target", Value::String(g.who.clone()));
                x.insert("Type", Value::Byte(g.kind as i8));
                x.insert("Value", Value::Int(g.value));
                Value::Compound(x)
            })
            .collect();
        c.insert("KaroGossip", Value::List(10, l));
    }
}

pub fn load(m: &mut Mob, c: &Compound) {
    let Some(v) = m.vl.as_mut() else { return };
    let ints = |k: &str| -> Vec<i32> {
        match c.get(k) {
            Some(Value::List(_, l)) => l.iter().filter_map(|x| if let Value::Int(i) = x { Some(*i) } else { None }).collect(),
            _ => vec![],
        }
    };
    let h = ints("KaroHome");
    if h.len() == 3 {
        v.home = Some([h[0], h[1], h[2]]);
    }
    for (i, n) in ints("KaroFood").into_iter().take(7).enumerate() {
        v.food[i] = n.clamp(0, 9999) as u16;
    }
    if let Some(Value::List(_, l)) = c.get("KaroGossip") {
        for g in l {
            if let Value::Compound(g) = g {
                let kind = match g.get("Type") {
                    Some(Value::Byte(b)) => *b as u8,
                    _ => continue,
                };
                if kind > 2 {
                    continue;
                }
                v.gossip.push(Gossip { who: g.str("Target").unwrap_or("").to_string(), kind, value: g.int("Value").unwrap_or(0) as i32 });
            }
        }
    }
}

// ---- 毎 tick ----

struct Snap {
    rid: u64,
    pos: [f32; 3],
    dim: i32,
    variant: i32,
    baby: bool,
    adult_ok: bool,
    points: i32,
}

/// 毎 tick（mod.rs の tick から。重い所は 20 tick に 1 回）
#[allow(clippy::too_many_arguments)]
pub fn tick(m: &mut Mobs, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng) {
    let now = m.tick;
    // 倒された村人を見ていた村人に大きい悪評
    if !m.village.deaths.is_empty() {
        for (who, pos, dim) in std::mem::take(&mut m.village.deaths) {
            let Some(s) = sessions.get(&who) else { continue };
            let key = player_key(s);
            for x in m.list.values_mut() {
                if x.dim == dim && x.dead.is_none() && hd2(x.pos, pos) <= 16.0 * 16.0 {
                    if let Some(v) = x.vl.as_mut() {
                        v.add_gossip(&key, MAJOR_NEG, 25);
                    }
                }
            }
        }
    }
    // 起きた村人を、眠ったベッドの横に立たせる（wake の次の tick）
    let up: Vec<u64> = m.list.values().filter(|x| x.vl.as_ref().is_some_and(|v| !v.sleeping && v.slept_in.is_some())).map(|x| x.rid).collect();
    for rid in up {
        let Some(x) = m.list.get_mut(&rid) else { continue };
        let Some((h, dir)) = x.vl.as_mut().and_then(|v| v.slept_in.take()) else { continue };
        let dim = x.dim;
        let to = stand_up(m.terrain_in(dim), shared, h, dir);
        let Some(x) = m.list.get_mut(&rid) else { continue };
        match to {
            Some(p) => x.pos = p,
            None => x.pos[1] += 0.1,
        }
        x.vel = [0.0; 3];
        x.on_ground = false;
        if super::dbg() {
            eprintln!("村人: {} が起きて {:?} に立った", rid, x.pos);
        }
    }
    if now % 20 != 13 {
        return;
    }
    let snaps: Vec<Snap> = m
        .list
        .values()
        .filter(|x| x.vl.is_some() && x.dead.is_none() && x.health > 0.0)
        .map(|x| {
            let v = x.vl.as_ref().unwrap();
            Snap {
                rid: x.rid,
                pos: x.pos,
                dim: x.dim,
                variant: x.variant,
                baby: x.is_baby(),
                adult_ok: !x.is_baby() && x.breed_cd == 0 && x.love == 0 && x.ai.mate.is_none() && !v.sleeping,
                points: v.food_points(),
            }
        })
        .collect();
    if snaps.is_empty() {
        return;
    }
    let time = shared.time.load(std::sync::atomic::Ordering::Relaxed);
    let griefing = shared.body.gamerules.bool("mobgriefing");
    let food_ids = *m.village.food_ids.get_or_insert_with(|| FOOD.map(|n| shared.tables.by_name(n).map(|i| i.id).unwrap_or(i16::MIN)));
    // 使われているベッド
    let mut claimed: HashSet<(i32, [i32; 3])> = m.list.values().filter_map(|x| x.vl.as_ref().and_then(|v| v.home).map(|h| (x.dim, h))).collect();
    // 拾える食べ物（落ちている物）
    let loose: Vec<(u64, [f32; 3], i32, usize)> = ents
        .items
        .values()
        .filter(|it| it.pickup_delay == 0)
        .filter_map(|it| food_ids.iter().position(|&id| id == it.stack.id).map(|k| (it.rid, it.pos, it.dim, k)))
        .collect();
    let mut taken: HashSet<u64> = HashSet::new();
    let mut babies: Vec<([f32; 3], i32)> = vec![];
    let mut farm: Vec<(u64, [i32; 3], bool)> = vec![];
    let mut scan: Vec<(u64, [i32; 3])> = vec![];
    let spots = std::mem::take(&mut m.newworld.spots);
    for sn in &snaps {
        let Some(x) = m.list.get_mut(&sn.rid) else { continue };
        let (age, panic) = (x.age, x.ai.panic_until > x.age);
        let job = x.job_site;
        let v = x.vl.as_mut().unwrap();
        let phase = schedule(time, sn.variant, sn.baby);
        v.phase = phase;
        // 噂は 20 分ごとに薄れる
        if v.decay_at == 0 {
            v.decay_at = age + 24000;
        } else if age >= v.decay_at {
            v.decay_at = age + 24000;
            v.decay();
        }
        // 家のベッドがまだあるか（調べていないチャンクなら分からないのでそのまま）
        if let Some(h) = v.home {
            if let Some(k) = spots.known(sn.dim, h) {
                if k != Some(Kind::Bed) {
                    claimed.remove(&(sn.dim, h));
                    v.home = None;
                    wake(x);
                    if super::dbg() {
                        eprintln!("村人: {} の家のベッド {h:?} が無くなった", sn.rid);
                    }
                }
            }
        }
        let v = x.vl.as_mut().unwrap();
        // 家を探す（48 以内の空いたベッド、近い順）
        if v.home.is_none() && age >= v.claim_at {
            v.claim_at = age + 200;
            let best = spots
                .near_f(sn.dim, sn.pos, POI_R, 8.0, |k| k == Kind::Bed)
                .into_iter()
                .filter(|(p, _)| !claimed.contains(&(sn.dim, *p)))
                .min_by(|a, b| super::spots::dist2(a.0, sn.pos).total_cmp(&super::spots::dist2(b.0, sn.pos)));
            if let Some((p, _)) = best {
                v.home = Some(p);
                claimed.insert((sn.dim, p));
                x.persistent = true;
                if super::dbg() {
                    eprintln!("村人: {} が家のベッド {p:?} を決めた", sn.rid);
                }
            }
        }
        let v = x.vl.as_mut().unwrap();
        // 起きる（朝・逃げている）
        if v.sleeping && (phase != Phase::Sleep || panic) {
            wake(x);
            if super::dbg() {
                eprintln!("村人: {} が起きた", sn.rid);
            }
        }
        let v = x.vl.as_mut().unwrap();
        if panic {
            v.anchor = None;
            v.task = None;
            continue;
        }
        // 鐘を聞いた: 家（無ければ近くのベッド）へ逃げ込む（bell.rs）
        if age < v.hide_until {
            v.task = None;
            let bed = v.home.or_else(|| spots.near_f(sn.dim, sn.pos, POI_R, 8.0, |k| k == Kind::Bed).into_iter().min_by(|a, b| super::spots::dist2(a.0, sn.pos).total_cmp(&super::spots::dist2(b.0, sn.pos))).map(|x| x.0));
            v.anchor = bed.map(|h| (center(h), 1.5, 0.75));
            continue;
        }
        v.anchor = None;
        match phase {
            Phase::Sleep => {
                if let Some(h) = v.home {
                    let bed = [h[0] as f32 + 0.5, h[1] as f32 + 0.5625, h[2] as f32 + 0.5];
                    if !v.sleeping && age >= v.wake_cd && hd2(sn.pos, bed) <= 1.5 * 1.5 && (sn.pos[1] - bed[1]).abs() < 2.0 {
                        // 寝る: ベッドの上に横になる（頭は枕の側・体は足の側へ。sleep_pose）
                        v.sleeping = true;
                        let dir = shared.world_in(sn.dim).and_then(|w| w.block_at(h, &shared.blocks, shared.air, shared.fallback_block)).and_then(|r| state::get_i(&shared.blocks, r, "direction")).unwrap_or(0);
                        v.slept_in = Some((h, dir));
                        let (pos, yaw) = sleep_pose(h, dir);
                        x.pos = pos;
                        x.vel = [0.0; 3];
                        x.yaw = yaw;
                        x.head_yaw = yaw;
                        x.pitch = 0.0;
                        x.ai.goal = None;
                        x.ai.path.clear();
                        x.on_ground = true;
                        x.meta_dirty = true;
                        x.sent_pos = [f32::MAX; 3];
                        m.village.stats[3] += 1;
                        if super::dbg() {
                            eprintln!("村人: {} がベッド {h:?} で眠った", sn.rid);
                        }
                    } else if !v.sleeping {
                        v.anchor = Some((bed, 0.8, 0.6));
                    }
                }
            }
            Phase::Home => {
                if let Some(h) = v.home {
                    v.anchor = Some((center(h), 6.0, 0.6));
                }
            }
            Phase::Work => {
                if let Some(site) = job {
                    v.anchor = Some((center(site), 2.5, 0.6));
                    // 農民の畑
                    if sn.variant == 1 && !sn.baby && griefing {
                        match v.task {
                            Some((p, harvest)) => {
                                let c = center(p);
                                v.anchor = Some((c, 1.0, 0.6));
                                if hd2(sn.pos, c) <= 1.6 * 1.6 && (sn.pos[1] - c[1]).abs() < 2.5 {
                                    farm.push((sn.rid, p, harvest));
                                    v.task = None;
                                    v.farm_at = age + if fast() { 20 } else { 40 };
                                } else if age >= v.farm_at + 600 {
                                    v.task = None; // 着けない
                                }
                            }
                            None if age >= v.farm_at => {
                                v.farm_at = age + if fast() { 40 } else { 200 };
                                scan.push((sn.rid, site));
                            }
                            None => {}
                        }
                    }
                }
            }
            Phase::Gather => {
                let bell = spots.near_f(sn.dim, sn.pos, POI_R, 16.0, |k| k == Kind::Bell).into_iter().min_by(|a, b| super::spots::dist2(a.0, sn.pos).total_cmp(&super::spots::dist2(b.0, sn.pos)));
                if let Some((b, _)) = bell {
                    v.anchor = Some((center(b), 4.0, 0.5));
                }
            }
            Phase::Wander | Phase::Play => {}
        }
        // 小麦 3 つでパン（農民系だけ。shareables の craft_into）
        if v.food[WHEAT] >= 3 {
            let n = v.food[WHEAT] / 3;
            v.food[BREAD] += n;
            v.food[WHEAT] -= n * 3;
        }
        // 欲しい食べ物が 8 ブロック以内に落ちていれば取りに行く（眠っていないとき）
        let wants = |k: usize, v: &VLife| if k < 4 { v.food_points() < LOVE_POINTS } else { sn.variant == 1 };
        if !v.sleeping && !panic {
            let near = loose
                .iter()
                .filter(|&&(irid, ip, idim, k)| idim == sn.dim && !taken.contains(&irid) && wants(k, v) && hd2(ip, sn.pos) <= 64.0 && (ip[1] - sn.pos[1]).abs() < 3.0)
                .min_by(|a, b| hd2(a.1, sn.pos).total_cmp(&hd2(b.1, sn.pos)));
            if let Some(&(_, ip, _, _)) = near {
                v.anchor = Some((ip, 0.3, 0.6));
            }
        }
        // 足元の食べ物を拾う
        if v.food.iter().map(|&n| n as u32).sum::<u32>() < 256 {
            for &(irid, ip, idim, k) in &loose {
                if idim != sn.dim || taken.contains(&irid) || hd2(ip, sn.pos) > 2.0 * 2.0 || (ip[1] - sn.pos[1]).abs() > 1.5 {
                    continue;
                }
                // 食べ物は足りるまで（shareables の want_amount。種と小麦は農民だけ）
                if !wants(k, v) {
                    continue;
                }
                if let Some(it) = ents.items.remove(&irid) {
                    taken.insert(irid);
                    v.food[k] = v.food[k].saturating_add(it.stack.count as u16);
                    out.broadcast(sessions, &crate::game::entities::take_item_actor(irid, sn.rid), None);
                    out.broadcast(sessions, &pk::remove_actor(irid as i64), None);
                    if super::dbg() {
                        eprintln!("村人: {} が {} を {} 個拾った", sn.rid, FOOD[k], it.stack.count);
                    }
                }
            }
        }
    }
    // 集まる時間: 近くの村人と噂と食べ物を分ける
    let gather: Vec<&Snap> = snaps.iter().filter(|s| m.list.get(&s.rid).and_then(|x| x.vl.as_ref()).is_some_and(|v| v.phase == Phase::Gather)).collect();
    if gather.len() >= 2 && (now / 20) % 10 == 0 {
        for (i, a) in gather.iter().enumerate() {
            for b in gather.iter().skip(i + 1) {
                if a.dim != b.dim || hd2(a.pos, b.pos) > 3.0 * 3.0 {
                    continue;
                }
                share(m, a.rid, b.rid);
                share(m, b.rid, a.rid);
            }
        }
    }
    // 繁殖: 食べ物の足りた大人どうし（8 ブロック以内）と、空いたベッド
    let willing: Vec<&Snap> = snaps.iter().filter(|s| s.adult_ok && s.points >= LOVE_POINTS).collect();
    let mut used: HashSet<u64> = HashSet::new();
    for (i, a) in willing.iter().enumerate() {
        if used.contains(&a.rid) {
            continue;
        }
        let Some(b) = willing.iter().skip(i + 1).find(|b| !used.contains(&b.rid) && b.dim == a.dim && (0..3).map(|k| (a.pos[k] - b.pos[k]).powi(2)).sum::<f32>() <= 64.0) else { continue };
        let free = spots.near_f(a.dim, a.pos, POI_R, 8.0, |k| k == Kind::Bed).into_iter().filter(|(p, _)| !claimed.contains(&(a.dim, *p))).count();
        if free == 0 {
            continue;
        }
        used.insert(a.rid);
        used.insert(b.rid);
        for (x, y) in [(a.rid, b.rid), (b.rid, a.rid)] {
            if let Some(mb) = m.list.get_mut(&x) {
                mb.love = 600;
                mb.ai.mate = Some(y);
                mb.meta_dirty = true;
            }
        }
        if super::dbg() {
            eprintln!("村人: {} と {} が恋をした（空いたベッド {free}）", a.rid, b.rid);
        }
    }
    // 恋の相手へ歩く・2 ブロックで子供
    let pairs: Vec<(u64, u64)> = m.list.values().filter(|x| x.vl.is_some() && x.love > 0 && x.dead.is_none()).filter_map(|x| x.ai.mate.map(|y| (x.rid, y))).filter(|(a, b)| a < b).collect();
    for (a, b) in pairs {
        let (Some(pa), Some(pb)) = (m.list.get(&a).map(|x| (x.pos, x.dim)), m.list.get(&b).filter(|x| x.dead.is_none() && x.ai.mate == Some(a)).map(|x| x.pos)) else {
            if let Some(x) = m.list.get_mut(&a) {
                x.ai.mate = None;
            }
            continue;
        };
        let d2: f32 = (0..3).map(|k| (pa.0[k] - pb[k]).powi(2)).sum();
        if d2 <= 2.0 * 2.0 {
            for x in [a, b] {
                if let Some(mb) = m.list.get_mut(&x) {
                    mb.love = 0;
                    mb.ai.mate = None;
                    mb.ai.goal = None;
                    mb.breed_cd = BREED_CD;
                    mb.meta_dirty = true;
                    if let Some(v) = mb.vl.as_mut() {
                        v.eat_points(LOVE_POINTS);
                    }
                }
            }
            babies.push(([(pa.0[0] + pb[0]) / 2.0, pa.0[1], (pa.0[2] + pb[2]) / 2.0], pa.1));
        } else {
            for (x, to) in [(a, pb), (b, pa.0)] {
                if let Some(mb) = m.list.get_mut(&x) {
                    mb.ai.goal = Some((to, 0.6));
                    mb.ai.path.clear();
                }
            }
        }
    }
    m.newworld.spots = spots;
    if let Some(def) = super::tables().find("minecraft:villager_v2") {
        for (p, dim) in babies {
            let _d = crate::game::dim::enter(dim);
            // karo の entitySpawn（before。script/kevents_dmg.rs）
            if crate::script::kevents_dmg::spawn_before(def, p, dim, "Born") {
                continue;
            }
            let rid = m.spawn_ex(shared, def, p, rng.f32() * 360.0, true, Some("minecraft:entity_born"));
            let dur = super::tables().defs[def].baby.as_ref().map(|b| b.duration).unwrap_or(1200);
            if let Some(c) = m.list.get_mut(&rid) {
                c.baby_ticks = if fast() { 200 } else { (dur * 20).max(1) };
                c.on_ground = true;
            }
            m.village.stats[0] += 1;
            eprintln!("村人: 子供が産まれた {rid} {p:?}");
        }
    }
    // 農民の畑: 読む（10 秒に 1 回・仕事場のまわりだけ）
    for (rid, site) in scan {
        let found = find_farm_work(m, shared, rid, site);
        if super::dbg() {
            eprintln!("村人: 農民 {rid} が仕事場 {site:?} のまわりの畑を見た → {found:?}");
        }
        if let Some((p, harvest)) = found {
            if let Some(v) = m.list.get_mut(&rid).and_then(|x| x.vl.as_mut()) {
                v.task = Some((p, harvest));
            }
        }
    }
    for (rid, p, harvest) in farm {
        do_farm(m, shared, sessions, out, rng, rid, p, harvest);
    }
    // アイアンゴーレム（逃げている村人が 3 体以上）
    if now >= m.village.golem_at {
        golem(m, shared, rng, now);
    }
}

/// a の噂と食べ物の余りを b へ分ける
fn share(m: &mut Mobs, a: u64, b: u64) {
    let Some(va) = m.list.get(&a).and_then(|x| x.vl.as_ref()).cloned() else { return };
    let Some(x) = m.list.get_mut(&b) else { return };
    let Some(vb) = x.vl.as_mut() else { return };
    for g in &va.gossip {
        let v = g.value - SHARE_DEC[g.kind as usize];
        if v <= 0 {
            continue;
        }
        match vb.gossip.iter_mut().find(|h| h.who == g.who && h.kind == g.kind) {
            Some(h) => h.value = h.value.max(v),
            None => vb.gossip.push(Gossip { who: g.who.clone(), kind: g.kind, value: v }),
        }
    }
    // 食べ物（パン 6・作物 24 より多い分を、足りない相手へ半分）
    let mut give = [0u16; 4];
    for (i, g) in give.iter_mut().enumerate() {
        let surplus = if i == BREAD { 6 } else { 24 };
        let want = if i == BREAD { 3 } else { 12 };
        if va.food[i] > surplus && vb.food[i] < want {
            *g = ((va.food[i] - surplus) / 2).max(1);
        }
    }
    if give.iter().all(|&g| g == 0) {
        return;
    }
    for (i, &g) in give.iter().enumerate() {
        vb.food[i] += g;
    }
    if let Some(xa) = m.list.get_mut(&a).and_then(|x| x.vl.as_mut()) {
        for (i, &g) in give.iter().enumerate() {
            xa.food[i] -= g;
        }
    }
}

/// 作物の名前と、取れる物（食べ物の番号, 最小, 最大）・種（番号, 最小, 最大）
fn crop(name: &str) -> Option<((usize, u16, u16), Option<(usize, u16, u16)>)> {
    Some(match name {
        "wheat" => ((WHEAT, 1, 1), Some((SEEDS, 0, 3))),
        "carrots" => ((1, 1, 4), None),
        "potatoes" => ((2, 1, 4), None),
        "beetroot" => ((3, 1, 1), Some((BEET_SEEDS, 0, 3))),
        _ => return None,
    })
}

/// 仕事場のまわり（±8・高さ -1〜+2）から、育ちきった作物か、空いた耕地を 1 つ選ぶ（近い順）
fn find_farm_work(m: &Mobs, shared: &Shared, rid: u64, site: [i32; 3]) -> Option<([i32; 3], bool)> {
    let x = m.list.get(&rid)?;
    let v = x.vl.as_ref()?;
    let can_plant = v.food[SEEDS] > 0 || v.food[1] > 0 || v.food[2] > 0 || v.food[BEET_SEEDS] > 0;
    let _d = crate::game::dim::enter(x.dim);
    let w = shared.world()?;
    let min = [site[0] - 8, site[1] - 1, site[2] - 8];
    let max = [site[0] + 8, site[1] + 2, site[2] + 8];
    let blocks = w.read_box(min, max, &shared.blocks, shared.air, shared.fallback_block);
    let (sy, sz) = ((max[1] - min[1] + 1) as usize, (max[2] - min[2] + 1) as usize);
    let at = |p: [i32; 3]| -> u32 {
        if (0..3).any(|i| p[i] < min[i] || p[i] > max[i]) {
            return shared.air;
        }
        blocks[(((p[0] - min[0]) as usize * sz) + (p[2] - min[2]) as usize) * sy + (p[1] - min[1]) as usize]
    };
    let mut best: Option<([i32; 3], bool, f32)> = None;
    let mut names: HashMap<u32, &str> = HashMap::new();
    for (i, &h) in blocks.iter().enumerate() {
        if h == shared.air {
            continue;
        }
        let n = *names.entry(h).or_insert_with(|| state::short(&shared.blocks, h));
        let y = (i % sy) as i32 + min[1];
        let z = ((i / sy) % sz) as i32 + min[2];
        let xx = (i / sy / sz) as i32 + min[0];
        let p = [xx, y, z];
        let job = if crop(n).is_some() && state::get_i(&shared.blocks, h, "growth") == Some(7) {
            Some((p, true))
        } else if n == "farmland" && can_plant && at([xx, y + 1, z]) == shared.air {
            Some(([xx, y + 1, z], false))
        } else {
            None
        };
        if let Some((q, harvest)) = job {
            let d = super::spots::dist2(q, x.pos);
            // 取るほうを先に
            let d = if harvest { d } else { d + 1000.0 };
            if best.is_none_or(|b| d < b.2) {
                best = Some((q, harvest, d));
            }
        }
    }
    best.map(|b| (b.0, b.1))
}

/// 畑の仕事をする（取る: その場で植え直す・植える: 種か作物を 1 つ）
#[allow(clippy::too_many_arguments)]
fn do_farm(m: &mut Mobs, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, rid: u64, p: [i32; 3], harvest: bool) {
    let Some(x) = m.list.get_mut(&rid) else { return };
    let _d = crate::game::dim::enter(x.dim);
    let Some(w) = shared.world() else { return };
    let Some(cur) = w.block_at(p, &shared.blocks, shared.air, shared.fallback_block) else { return };
    // karo.blockChange（Mob。source は村人）: 止められたら取らない・植えない（食べ物も動かさない）
    let kb_on = crate::script::kevents_blocks::on(crate::script::kevents_blocks::MOB);
    let ksrc = if kb_on { crate::script::kevents_blocks::mob_src(x) } else { serde_json::Value::Null };
    let kdim = x.dim;
    let mut kb_go = None;
    let mut kb_check = |new: u32| -> bool {
        if !kb_on {
            return true;
        }
        match crate::script::kevents_blocks::pre(&shared.blocks, kdim, p, 0, cur, new, crate::script::kevents_blocks::MOB, &|| ksrc.clone()) {
            crate::script::kevents_blocks::Pre::Cancel => false,
            crate::script::kevents_blocks::Pre::Skip => true,
            crate::script::kevents_blocks::Pre::Go(j) => {
                kb_go = Some(j);
                true
            }
        }
    };
    let v = x.vl.as_mut().unwrap();
    let name = state::short(&shared.blocks, cur);
    let new = if harvest {
        let Some(((k, lo, hi), seed)) = crop(name) else { return };
        if state::get_i(&shared.blocks, cur, "growth") != Some(7) {
            return;
        }
        if !kb_check(state::set(&shared.blocks, cur, &[("growth", V::I(0))])) {
            return;
        }
        v.food[k] += rng.range(lo as i32, hi as i32) as u16;
        if let Some((s, lo, hi)) = seed {
            v.food[s] += rng.range(lo as i32, hi as i32) as u16;
        }
        m.village.stats[1] += 1;
        state::set(&shared.blocks, cur, &[("growth", V::I(0))])
    } else {
        if cur != shared.air {
            return;
        }
        let below = w.block_at([p[0], p[1] - 1, p[2]], &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
        if state::short(&shared.blocks, below) != "farmland" {
            return;
        }
        // 持っている物の多い順に植える
        let opts = [(SEEDS, "minecraft:wheat"), (1, "minecraft:carrots"), (2, "minecraft:potatoes"), (BEET_SEEDS, "minecraft:beetroot")];
        let Some(&(k, block)) = opts.iter().filter(|(k, _)| v.food[*k] > 0).max_by_key(|(k, _)| v.food[*k]) else { return };
        let Some(rid2) = state::of(&shared.blocks, block, &[("growth", V::I(0))]) else { return };
        if !kb_check(rid2) {
            return;
        }
        v.food[k] -= 1;
        m.village.stats[2] += 1;
        rid2
    };
    if w.set_block(p, new, &shared.blocks, shared.air, shared.fallback_block) {
        if let Some(j) = kb_go {
            crate::script::kevents_blocks::post(j, new);
        }
        out.broadcast(sessions, &pk::update_block(p, new), None);
        x.ai.look_at = Some([p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5]);
        send_to(out, &x.viewers, &pk::animate(1, rid, 0.0));
        if super::dbg() {
            eprintln!("村人: 農民 {rid} が {p:?} の {} を{}", name, if harvest { "取って植え直した" } else { "植えた" });
        }
    }
}

/// アイアンゴーレム: 10 ブロック以内で 3 体以上の村人が逃げていて、16 以内にゴーレムがいなければ出す
fn golem(m: &mut Mobs, shared: &Shared, rng: &mut Rng, now: u64) {
    let panicking: Vec<([f32; 3], i32)> = m.list.values().filter(|x| x.vl.is_some() && x.dead.is_none() && x.ai.panic_until > x.age).map(|x| (x.pos, x.dim)).collect();
    if panicking.len() < 3 {
        return;
    }
    for &(p, dim) in &panicking {
        let near = panicking.iter().filter(|(q, d)| *d == dim && hd2(*q, p) <= 100.0).count();
        if near < 3 {
            continue;
        }
        let golem_near = m.list.values().any(|x| x.dim == dim && x.dead.is_none() && x.def().id == "minecraft:iron_golem" && hd2(x.pos, p) <= 16.0 * 16.0);
        m.village.golem_at = now + 600;
        if golem_near {
            return;
        }
        let Some(def) = super::tables().find("minecraft:iron_golem") else { return };
        let _d = crate::game::dim::enter(dim);
        // 近くの立てる所（±6）
        let mut at = None;
        for _ in 0..10 {
            let x = p[0].floor() as i32 + rng.range(-6, 6);
            let z = p[2].floor() as i32 + rng.range(-6, 6);
            for dy in [0, 1, -1, 2, -2] {
                let q = [x, p[1].floor() as i32 + dy, z];
                if super::path::walkable(m.terrain_in(dim), shared, q, 3, true) {
                    at = Some([q[0] as f32 + 0.5, q[1] as f32, q[2] as f32 + 0.5]);
                    break;
                }
            }
            if at.is_some() {
                break;
            }
        }
        let Some(at) = at else { return };
        let rid = m.spawn(shared, def, at, rng.f32() * 360.0, true);
        eprintln!("村人: 逃げている村人 {near} 体 → アイアンゴーレム {rid} {at:?}");
        return;
    }
}

/// 試験用: 産まれた・取った・植えた・眠ったの数
pub fn stats(m: &Mobs) -> [u32; 4] {
    m.village.stats
}

#[cfg(test)]
mod tests {
    use super::*;

    /// BDS 1.26.70.3 で測った寝る位置と向き（ベッドの頭の側 (x, 120, 0)、向き 0〜3）
    #[test]
    fn sleep_poses() {
        assert_eq!(sleep_pose([0, 120, 0], 0), ([0.5, 120.6, -0.125], 180.0));
        assert_eq!(sleep_pose([8, 120, 0], 1), ([9.125, 120.6, 0.5], 270.0));
        assert_eq!(sleep_pose([16, 120, 0], 2), ([16.5, 120.6, 1.125], 0.0));
        assert_eq!(sleep_pose([24, 120, 0], 3), ([23.875, 120.6, 0.5], 90.0));
    }

    #[test]
    fn schedules() {
        assert_eq!(schedule(3000, 1, false), Phase::Work);
        assert_eq!(schedule(9000, 1, false), Phase::Gather);
        assert_eq!(schedule(11500, 1, false), Phase::Home);
        assert_eq!(schedule(13000, 1, false), Phase::Sleep);
        assert_eq!(schedule(1000, 0, false), Phase::Sleep);
        assert_eq!(schedule(5000, 0, false), Phase::Wander);
        assert_eq!(schedule(5000, 0, true), Phase::Play);
        assert_eq!(schedule(24000 + 3000, 5, false), Phase::Work);
    }

    #[test]
    fn gossip_reputation() {
        let mut v = VLife::default();
        v.add_gossip("a", MINOR_NEG, 25);
        v.add_gossip("a", TRADING, 2);
        assert_eq!(v.reputation("a"), -25 + 2);
        v.add_gossip("a", MINOR_NEG, 500);
        assert_eq!(v.reputation("a"), -200 + 2);
        v.decay();
        assert_eq!(v.reputation("a"), -180);
        assert_eq!(v.reputation("b"), 0);
    }

    #[test]
    fn food_points() {
        let mut v = VLife::default();
        v.food[BREAD] = 2;
        v.food[1] = 5;
        assert_eq!(v.food_points(), 13);
        v.eat_points(12);
        assert_eq!(v.food_points(), 1);
    }
}
