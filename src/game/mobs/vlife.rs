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
//!   値段には効かない（BDS 1.26.70.3 と同じ。12/23 まで取引の分だけ安くなっていた）。
//! アイアンゴーレム: 10 ブロック以内で 3 体以上の村人が逃げていて、16 ブロック以内にゴーレムがいなければ 1 体出す（30 秒に 1 回まで）。
//! 村のアイアンゴーレム・猫（village_spawns。12/19 #1545）: 統合版の村の決まり（ベッド 20・村人 10・75% が働いた → ゴーレム、
//!   持ち主のいるベッド 4 つに猫 1 匹・5 匹まで）。出典は village_spawns の上。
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

/// behavior.work の active_time（仕事場で働く tick）と goal_cooldown（次に仕事場へ向かうまでの tick）。BDS 1.26.70.3 の villager_v2.json
const WORK_ACTIVE: u64 = 250;
const WORK_COOLDOWN: u64 = 200;
/// 仕事の音の名前（職業の番号の順。1 = 農民 … 13 = 石工）。BDS 1.26.70.3 の実測（12/23 par/OpVs・#1545）: 仕事場に着いてから 100〜200 tick
/// （behavior.work の sound_delay_min・max）で 1 回、働く 250 tick の中に収まればもう 1 回。LevelSoundEvent・位置は仕事場のブロックの角
/// （真ん中ではない）・extra -1・種類 minecraft:villager_v2
const WORK_SOUND: [&str; 13] = [
    "farmer", "fisherman", "shepherd", "fletcher", "librarian", "cartographer", "cleric", "armorer", "weaponsmith", "toolsmith", "butcher", "leatherworker", "mason",
];

/// 補充に要る「村のベッド」の広さ（村人から水平・高さ）。BDS 1.26.70.3 の実測（12/22・個室の司書・歩いて行けないベッド）ではっきりした境は出ていない:
/// 村人 1 人だけなら、同じ高さで水平 3・14 は補充・17 以上は無し、上下に 4 以上離れると無し。ベッドのそばに別の村人がいる形は
/// 同じ配置でも回ごとに変わった（2 回ずつ: 水平 26 = 1 回・38 = 0 回・52 = 1 回・高さ 16 = 1 回。村のまとまり方によると思われる）。
/// 村のまとまりを追わない KDS では、一度でも補充した所まで広く取る（BDS より甘い）
const VILLAGE_R: f32 = 53.0;
const VILLAGE_DY: f32 = 16.5;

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
    /// 仕事場で働いた時刻（age）+ 24000。村のゴーレムの条件（統合版: 1 日以内に働いた村人が 75% 以上）
    pub worked_until: u64,
    /// 眠る時間に家のベッドへ向かい始めた age（0 = まだ）と、着けるかを次に見直す age（#1545 寝ない村人）
    sleep_since: u64,
    home_check_at: u64,
    /// 取引に使う物を持った人を見つめ始めた age と、次に見つめられる age（behavior.trade_interest。ai.rs の villager_think）
    pub interest_since: u64,
    pub interest_cd: u64,
    /// 最後に取引を補充した仕事の時間（絶対の日 × 2 + 午後なら 1。-1 = まだ）。#1545 補充されない
    pub resupplied: i64,
    /// 近くにベッドがあるかを次に見る age（家の無い村人が仕事場に着いたとき。10 秒に 1 回）
    bed_look_at: u64,
    /// 仕事場で働き終わる age（0 = 働いていない）と、次に仕事場へ戻る age（behavior.work の active_time 250・goal_cooldown 200）
    work_until: u64,
    work_cd: u64,
    /// 次に仕事の音を鳴らす age（0 = 働き始めたばかり。behavior.work の sound_delay_min 100・max 200）
    work_sound: u64,
    /// 仕事の合間に歩き回る（ai.rs の villager_think が random_stroll のように歩かせる）
    pub stroll: bool,
    /// 仕事場の横の立つ所（仕事場, 立つ所の真ん中。None = 横に立てる所が無い）と、次に見直す age（work_spot）
    work_spot: Option<([i32; 3], Option<[f32; 3]>)>,
    work_spot_at: u64,
    /// BDS の村の ID（村人の NBT の DwellingUniqueID を縮めたもの）。KDS は書き換えない（NBT はそのまま残る）。
    /// 村をまとめるときに、同じ ID の村人を 1 つの村にし、違う ID の村人どうしはつながない（group_villages_keyed）
    pub dwelling: Option<u64>,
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

/// 行く所の無い時間（ベッドの無い夜・仕事場の無い仕事の時間・歩き回る時間・子供の遊ぶ時間）。この間は random_stroll で歩く
/// （BDS villager_v2.json の基本の成分で、どの予定でも外れない。priority 11・interval 既定 120 = 1 tick に 1/120）。
/// BDS 1.26.70.3（12/24 bp/KaroAv2・KaroAv3。ベッドの無い夜に、ゾンビに気づかない所へ出した村人）: 66 tick の間に 24 体中 10 体が歩き出した
/// （1/120 の見込みは 10 体）。前は歩き回る時間・仕事の合間・鐘の無い集まる時間だけがこの速さで（#1545）、ほかはふつうの立ち止まり
/// （ai.rs の Brain::Idle。1/480）になり、24 体中 2 体しか動かず、相手のそばに立ったままだった。
/// 12/25 bp/KaroAway1（ひとりの村人を 260 tick）で歩いた体: 夜 BDS 24 体中 22・前の KDS 6、昼 24 体中 18・9、夕方 12 体中 12・7
fn free(phase: Phase, home: bool, job: bool) -> bool {
    match phase {
        Phase::Sleep | Phase::Home => !home,
        Phase::Work => !job,
        Phase::Wander | Phase::Play => true,
        Phase::Gather => false, // 鐘が無ければ歩く（下の Phase::Gather）
    }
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

/// 仕事場の横の立つ所（同じ高さの 4 方向、無ければ斜め。通れて 2 マスの高さがあり、下に立てる所。村人に近い順）。
/// 仕事場のブロックの真ん中へ歩かせると、書見台（高さ 0.9）や堆肥箱（中が空いている）の上・中に入り、
/// 「横に着いた」にならず取引が補充されなかった（12/21 資源2 123122,-19,-8039 の司書は書見台の上に立ったまま。堆肥箱にはまる）
pub fn work_spot(t: &mut super::physics::Terrain, sh: &Shared, site: [i32; 3], from: [f32; 3]) -> Option<[f32; 3]> {
    let ok = |t: &mut super::physics::Terrain, c: [i32; 3]| t.passable(sh, c) && t.passable(sh, [c[0], c[1] + 1, c[2]]) && t.standable(sh, [c[0], c[1] - 1, c[2]]);
    for ring in [[[1, 0], [-1, 0], [0, 1], [0, -1]], [[1, 1], [1, -1], [-1, 1], [-1, -1]]] {
        let best = ring
            .iter()
            .map(|d| [site[0] + d[0], site[1], site[2] + d[1]])
            .filter(|&c| ok(t, c))
            .map(|c| [c[0] as f32 + 0.5, c[1] as f32, c[2] as f32 + 0.5])
            .min_by(|a, b| hd2(*a, from).total_cmp(&hd2(*b, from)));
        if best.is_some() {
            return best;
        }
    }
    None
}

/// 仕事場に着いたか（足のブロック foot・仕事場 site）→ (着いた, 仕事場の上・中にいる)。
/// 着いた = 仕事場の横 8 マス（足の高さ）か、その上下の段の 9 マス（BDS 1.26.70.3 12/22: 1×1 の個室で、仕事場が頭の高さの横・
/// 足もとの床の横・真下でも補充の出来事 minecraft:resupply_trades が出た。前の KDS は足より低い仕事場では着いたことにならなかった）。仕事場の上・中（書見台の上・堆肥箱の中）にいるのも着いたとする
/// （前に真ん中へ歩かせていて、そこへ入ってしまった村人。そこから横へ降りる）
pub fn job_reached(foot: [i32; 3], site: [i32; 3]) -> (bool, bool) {
    let (dx, dy, dz) = (foot[0] - site[0], foot[1] - site[1], foot[2] - site[2]);
    (dx.abs() <= 1 && dz.abs() <= 1 && dy.abs() <= 1, (dx, dy, dz) == (0, 0, 0))
}

/// 村人がベッドや仕事場を自分のものにしたときの緑のキラキラ。BDS 1.26.70.3 の実測（12/21 vr-bds vev1: ベッド 20・仕事場 10・村人 10）:
/// ActorEvent 23（VillagerHappy）は送らず、LevelEvent 2009（ParticleGenericSpawn）・data 41 を、村人のまわりに 5 つと、
/// 取ったブロックの上に 5 つ、同じ tick に送る（村人は足から高さ 1.1〜2.9・横 ±0.6、ブロックは上 1.0〜1.9・横は真ん中 ±0.5）
pub fn claim_particles(out: &mut Outbox, viewers: &HashSet<ConnId>, pos: [f32; 3], eye: [f32; 3], poi: [i32; 3], seed: u64) {
    let mut x = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    let mut r = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x >> 40) as f32 / (1u64 << 24) as f32
    };
    // 返事の声（BDS 1.26.70.3 の実測 12/23: ベッド・仕事場が決まるたびに 1 回。目の高さ・種類は空。子供も同じ）
    send_to(out, viewers, &super::mob_sound("haggle.yes", eye, ""));
    for _ in 0..5 {
        let p = [pos[0] + (r() * 2.0 - 1.0) * 0.6, pos[1] + 1.1 + r() * 1.8, pos[2] + (r() * 2.0 - 1.0) * 0.6];
        send_to(out, viewers, &pk::level_event(2009, p, 41));
    }
    for _ in 0..5 {
        let p = [poi[0] as f32 + 0.5 + (r() * 2.0 - 1.0) * 0.5, poi[1] as f32 + 1.0 + r() * 0.9, poi[2] as f32 + 0.5 + (r() * 2.0 - 1.0) * 0.5];
        send_to(out, viewers, &pk::level_event(2009, p, 41));
    }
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

/// 起きてから 1 秒以内か（wake が wake_cd に 200 tick 先を入れる）。起きたらすぐ仕事場を探す（villager.rs）
pub fn just_woke(m: &Mob) -> bool {
    m.vl.as_ref().is_some_and(|v| !v.sleeping && v.wake_cd > m.age + 180)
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
    if v.worked_until > m.age {
        c.insert("KaroWorked", Value::Int((v.worked_until - m.age).min(24000) as i32));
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

/// DwellingUniqueID（"0897a8bb-962b-…"）を数に（FNV-1a）
pub fn dwelling_key(u: &str) -> u64 {
    u.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3))
}

pub fn load(m: &mut Mob, c: &Compound) {
    let age = m.age;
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
    v.dwelling = c.str("DwellingUniqueID").filter(|u| !u.is_empty()).map(dwelling_key);
    if let Some(Value::Int(t)) = c.get("KaroWorked") {
        v.worked_until = age + (*t).clamp(0, 24000) as u64;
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
    /// トロッコ・ボートなどに乗っている（Mob.mount）
    riding: bool,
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
    // 人が寝ているベッド（頭の位置）。村人が先に寝ていたら起こして横に立たせる（BDS 1.26.70.3 の実測 12/24: 村人の寝ているベッドを人が使うと、
    // 使用中にはならず人が寝て、村人は次の tick に横へ立つ。minecraft.wiki Bed「The villager is kicked out of its bed when a player attempts to sleep there」）
    let in_use: HashSet<(i32, [i32; 3])> = sessions.values().filter(|s| !s.dead).filter_map(|s| s.body.sleeping.map(|h| (s.dim, h))).collect();
    if !in_use.is_empty() {
        for x in m.list.values_mut() {
            if x.vl.as_ref().is_some_and(|v| v.sleeping && v.slept_in.is_some_and(|(h, _)| in_use.contains(&(x.dim, h)))) {
                wake(x);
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
                riding: x.mount.is_some(),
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
    // 家のベッドを探す・いまの家に着けるか見直す（道を探すので、ループのあとでまとめて。#1545）
    let mut bed_req: Vec<(u64, [f32; 3], i32, Option<[i32; 3]>)> = vec![];
    let mut resupply: Vec<u64> = vec![];
    let mut work_sounds: Vec<(u64, [i32; 3], &'static str)> = vec![];
    // 仕事場の横の立つ所を探す（ループのあとで。地形を読むので）
    let mut spot_req: Vec<(u64, [i32; 3], [f32; 3], i32)> = vec![];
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
        // 歩いて行けないベッドは取らない（ループのあとの bed_req。#1545 資源1 の閉じた個室のベッドを取って一生寝ない）。
        // 乗り物に乗っている間は探さない（道を探せない。wiki Villager「乗り物に乗っている村人は道を探さない」）
        if v.home.is_none() && age >= v.claim_at && !sn.riding {
            v.claim_at = age + 200;
            bed_req.push((sn.rid, sn.pos, sn.dim, None));
        }
        let v = x.vl.as_mut().unwrap();
        // 起きる（朝・逃げている）
        // 乗り物に乗せられた村人も起きる（統合版の behavior.sleep は乗り物の上では動かない。#1545 トロッコの上で寝ていた）
        if v.sleeping && (phase != Phase::Sleep || panic || sn.riding) {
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
        v.stroll = free(phase, v.home.is_some(), job.is_some());
        if phase != Phase::Sleep {
            v.sleep_since = 0;
        }
        if phase != Phase::Work {
            v.work_until = 0;
            v.work_cd = 0;
        }
        match phase {
            // 家のベッドに人が寝ている: 寝ない。歩いて行ける空いたベッドがあればそちらへ移り、無ければ起きたまま家のまわりを歩く
            // （BDS 1.26.70.3 の実測 12/24。前は人が寝ているベッドに重なって寝た。#1610）
            Phase::Sleep if v.home.is_some_and(|h| in_use.contains(&(sn.dim, h))) => {
                let h = v.home.unwrap();
                v.sleep_since = 0;
                v.anchor = Some((center(h), 6.0, 0.6));
                if !sn.riding && age >= v.claim_at {
                    v.claim_at = age + 200;
                    bed_req.push((sn.rid, sn.pos, sn.dim, None));
                }
            }
            Phase::Sleep => {
                if let Some(h) = v.home {
                    let bed = [h[0] as f32 + 0.5, h[1] as f32 + 0.5625, h[2] as f32 + 0.5];
                    if !v.sleeping && v.sleep_since == 0 {
                        v.sleep_since = age.max(1);
                    }
                    // 30 秒たっても眠れない: いまの家に歩いて行けるかを 30 秒に 1 回見直す（行けなければ手放して、行けるベッドを探し直す）
                    if !v.sleeping && !sn.riding && age >= v.sleep_since + 600 && age >= v.home_check_at {
                        v.home_check_at = age + 600;
                        bed_req.push((sn.rid, sn.pos, sn.dim, Some(h)));
                    }
                    // 乗り物の上では寝ない（#1545: トロッコに乗った村人がベッドの横を通ると、乗ったまま寝ていた）
                    if !v.sleeping && !sn.riding && age >= v.wake_cd && hd2(sn.pos, bed) <= 1.5 * 1.5 && (sn.pos[1] - bed[1]).abs() < 2.0 {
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
                    // 歩いて行く所: 仕事場の横（work_spot）。まだ探していなければ、この回は動かさない（次の 20 tick で）
                    let target = match v.work_spot {
                        Some((s, t)) if s == site && now < v.work_spot_at => Some(t.unwrap_or(center(site))),
                        _ => {
                            spot_req.push((sn.rid, site, sn.pos, sn.dim));
                            None
                        }
                    };
                    // 仕事場に着いた（村のゴーレムの「1 日以内に働いた」）
                    if hd2(sn.pos, center(site)) <= 3.0 * 3.0 && (sn.pos[1] - site[1] as f32).abs() < 2.5 {
                        v.worked_until = age + 24000;
                    }
                    // 取引の補充: 仕事の時間ごとに、仕事場に着いたら 1 回（1 日 2 回）。
                    // BDS 1.26.70.3 の villager_v2.json: behavior.work / work_composter の on_arrival → minecraft:resupply_trades（trade_resupply を足す）。
                    // schedule_gather / home / bed / wander で trade_resupply を外す → 仕事の時間（0〜8000・10000〜11000）に 1 回ずつ。
                    // 着いた = 仕事場の横 8 マス（足の高さ）か、その下の段の 9 マス（minecraft.wiki Trading / Villager「job site block を reach」）。
                    // 前は「2000〜9000 の間・モブの age で 6000 tick ごと」で、age は読み込みで 0 から・間引きで遅れるので、人がいる間にほとんど補充されなかった（#1545）
                    let tod = time.rem_euclid(24000);
                    let period = time.div_euclid(24000) * 2 + (tod >= 10000) as i64 + 1;
                    let foot = [sn.pos[0].floor() as i32, (sn.pos[1] + 0.01).floor() as i32, sn.pos[2].floor() as i32];
                    let (reached, on_site) = job_reached(foot, site);
                    if v.resupplied != period && (v.home.is_some() || age >= v.bed_look_at) {
                        // 仕事場の横まで行く（前は 2.5 で止まり、横まで来ないことがあった）
                        v.anchor = target.map(|t| (t, 0.4, 0.5));
                        // ベッドの無い村の村人は補充しない（minecraft.wiki Trading「In Bedrock Edition, villagers need to be linked to a bed
                        // to restock their trades (they do not need to sleep, but they require a bed nearby)」）。
                        // 歩いて行けるベッド（家）でなくてよい。BDS 1.26.70.3 の実測（12/22・1×1 の個室に入れた司書）: 壁の向こうの行けないベッドでも
                        // 着いてすぐ補充し、行けないベッド 1 つを 2 人で使っても 2 人とも補充した。ベッドが無ければ何日たっても補充しない。
                        // 前の KDS は歩いて行けるベッドを家にした村人だけで、個室に入れた取引所の村人が一人も補充しなかった（#1545 資源2 の地下）
                        if reached {
                            if v.home.is_some() || !spots.near_f(sn.dim, sn.pos, VILLAGE_R, VILLAGE_DY, |k| k == Kind::Bed).is_empty() {
                                v.resupplied = period;
                                v.work_until = age + WORK_ACTIVE;
                                v.work_sound = 0;
                                resupply.push(sn.rid);
                            } else {
                                v.bed_look_at = age + 200;
                            }
                        }
                    } else if age < v.work_cd {
                        // 仕事の合間: 仕事場を離れて歩き回る（下の説明）
                        v.stroll = true;
                    } else {
                        // 仕事場で働く → 休んで歩き回る を繰り返す。
                        // BDS 1.26.70.3 の villager_v2.json: behavior.work（priority 7・active_time 250・goal_cooldown 200・speed_multiplier 0.5）。
                        // 働く 250 tick のあと 200 tick は work が動かず、下の順位の random_stroll（priority 11・speed 0.6）と look_at_player が動く。
                        // minecraft.wiki Villager「Working」: Employed villagers spend most of their day standing next to their job site blocks.
                        // From time to time, they "gather supplies" by wandering a short distance away, then returning.
                        // 前は仕事の時間じゅう仕事場の 2.5 マス以内に立ったままで、村人 50 体の試験で 30 秒に動くのが BDS 40〜50 体・KDS 15〜28 体だった（#1545）
                        // 仕事場の上・中にいるときは横へ降りる（堆肥箱にはまったまま・書見台の上に立ったままにしない）
                        v.anchor = target.map(|t| (t, if on_site { 0.4 } else { 2.5 }, 0.5));
                        if hd2(sn.pos, center(site)) <= 3.0 * 3.0 && (sn.pos[1] - site[1] as f32).abs() < 2.5 {
                            if v.work_until == 0 {
                                v.work_until = age + WORK_ACTIVE;
                                v.work_sound = 0;
                            } else if age >= v.work_until {
                                v.work_until = 0;
                                v.work_cd = age + WORK_COOLDOWN;
                                v.anchor = None;
                                v.stroll = true;
                            }
                            if v.work_until > age && age >= v.work_sound {
                                if v.work_sound != 0 {
                                    if let Some(j) = WORK_SOUND.get((sn.variant - 1) as usize) {
                                        work_sounds.push((sn.rid, site, j));
                                    }
                                }
                                v.work_sound = age + 100 + (rng.f32() * 101.0) as u64;
                            }
                        }
                    }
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
                } else {
                    // 鐘が無い: 探して歩き回る（minecraft.wiki Villager「If a villager isn't close enough to detect a bell, it wanders randomly」）
                    v.stroll = true;
                }
            }
            // 歩き回るだけ（free）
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
                    crate::script::events::owner_gone(irid);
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
        // 寄り添ってから 250〜300 tick で生まれ、その間ハートが出る（BDS 1.26.70.3 12/23・par/OpVc: 最初のハートから 12.7〜14.9 秒・4 回）。
        // 待つ間に離れても寄り直し、期限のあとに 2 ブロック以内へ来たときに生まれる。相手が死んだ・いなくなったら love が切れて終わる
        let wait = m.list.get(&a).map(|x| x.mate_t).unwrap_or(0);
        // 壁やガラスをはさんでいる間は寄ったと見なさない（#1545: 壁の向こう・壁の中に生まれた。life.rs の can_meet）
        let met = d2 <= 2.0 * 2.0 && super::life::can_meet(m, shared, a, b);
        if met && wait == 0 {
            let until = now as i32 + if fast() { 1 } else { rng.range(250, 300) };
            for x in [a, b] {
                if let Some(mb) = m.list.get_mut(&x) {
                    mb.mate_t = until;
                    mb.love = mb.love.max(600);
                }
            }
        }
        if met && wait != 0 && now as i32 >= wait {
            for x in [a, b] {
                if let Some(mb) = m.list.get_mut(&x) {
                    mb.love = 0;
                    mb.mate_t = 0;
                    mb.ai.mate = None;
                    mb.ai.goal = None;
                    mb.breed_cd = BREED_CD;
                    mb.meta_dirty = true;
                    if let Some(v) = mb.vl.as_mut() {
                        v.eat_points(LOVE_POINTS);
                    }
                }
            }
            // 親の足元のブロックの真ん中（前は 2 人の間の点で、壁をはさむと壁の中に出て窒息した。#1545）
            babies.push((super::life::birth_spot(pa.0), pa.1));
        } else {
            // 近くなったら片方は止まって待つ。2 人とも相手のいた所へ歩くと、すれ違って入れ替わり続け、
            // いつまでも 2 ブロック以内にならないことがあった（12/23 par/OpVe: 85 秒たっても生まれない）
            for (x, to, stay) in [(a, pb, met || d2 <= 5.0 * 5.0), (b, pa.0, met && d2 <= 1.5 * 1.5)] {
                if let Some(mb) = m.list.get_mut(&x) {
                    mb.ai.goal = (!stay).then_some((to, 0.6));
                    mb.ai.path.clear();
                    mb.ai.look_at = Some([to[0], to[1] + 1.6, to[2]]);
                }
            }
        }
    }
    // 家のベッド: 歩いて行けるものだけ取る・いまの家に行けなければ手放す（#1545）。
    // 統合版の村人は道を探せるベッドだけを取り、行けないベッドは手放して別のベッドを探す（minecraft.wiki Villager「Sleeping」・Village mechanics「Beds」）。
    // 道探しは 1 回 600 ノードまで・20 tick に合わせて 8 回まで（重さを抑える。村人 50 体を一度に出した直後、
    // 1 体 4 回まで × 8 体だと 1 tick 平均が 20 秒ほど 0.5ms → 1.9ms に上がった。残りは次の番（claim_at・home_check_at）で）
    let mut finds = 0usize;
    let t0 = std::time::Instant::now();
    for (rid, pos, dim, cur) in bed_req {
        // 回数（8）に加えて 1 回の呼び出しで 2ms まで
        if finds >= 8 || (finds > 0 && t0.elapsed().as_micros() > 2000) {
            if cur.is_none() {
                if let Some(v) = m.list.get_mut(&rid).and_then(|x| x.vl.as_mut()) {
                    v.claim_at = 0; // 次の 20 tick で探し直す
                }
            }
            continue;
        }
        let _d = crate::game::dim::enter(dim);
        let start = [pos[0].floor() as i32, (pos[1] + 0.01).floor() as i32, pos[2].floor() as i32];
        let mut can_reach = |m: &mut Mobs, p: [i32; 3]| {
            finds += 1;
            let route = super::path::find(m.terrain_in(dim), shared, start, p, 2, true, 600);
            let end = route.last().copied().unwrap_or(start);
            // 寝られるのはベッドの頭の真ん中から水平 1.5 以内（上の Phase::Sleep）。道の終わりの真ん中がそこまで来るか
            let (dx, dz) = ((end[0] - p[0]) as f32, (end[2] - p[2]) as f32);
            dx * dx + dz * dz <= 1.5 * 1.5 + 0.01 && (end[1] - p[1]).abs() <= 1
        };
        match cur {
            Some(h) => {
                if !can_reach(m, h) {
                    claimed.remove(&(dim, h));
                    if let Some(v) = m.list.get_mut(&rid).and_then(|x| x.vl.as_mut()) {
                        v.home = None;
                        v.claim_at = 0;
                        v.sleep_since = 0;
                    }
                    if super::dbg() {
                        eprintln!("村人: {rid} は家のベッド {h:?} へ行けないので手放した");
                    }
                }
            }
            None => {
                let mut beds: Vec<[i32; 3]> = spots.near_f(dim, pos, POI_R, 8.0, |k| k == Kind::Bed).into_iter().map(|x| x.0).filter(|p| !claimed.contains(&(dim, *p)) && !in_use.contains(&(dim, *p))).collect();
                beds.sort_by(|a, b| super::spots::dist2(*a, pos).total_cmp(&super::spots::dist2(*b, pos)));
                let found = beds.into_iter().take(4).find(|&p| can_reach(m, p));
                if let Some(p) = found {
                    claimed.insert((dim, p));
                    if let Some(x) = m.list.get_mut(&rid) {
                        x.persistent = true;
                        if let Some(v) = x.vl.as_mut() {
                            // 人に使われている家から移るとき（上の Phase::Sleep）は、前のベッドを空ける
                            if let Some(old) = v.home.replace(p) {
                                claimed.remove(&(dim, old));
                            }
                        }
                        // 緑のキラキラ（BDS はベッドを取ったときも出す）
                        claim_particles(out, &x.viewers, x.pos, x.eye(), p, rid ^ now);
                    }
                    if super::dbg() {
                        eprintln!("村人: {rid} が家のベッド {p:?} を決めた");
                    }
                }
            }
        }
    }
    // 仕事場の横の立つ所（上の Phase::Work）。1 分ごとに見直す（まわりにブロックを置かれたとき）
    for (rid, site, pos, dim) in spot_req {
        let _d = crate::game::dim::enter(dim);
        let t = work_spot(m.terrain_in(dim), shared, site, pos);
        if let Some(v) = m.list.get_mut(&rid).and_then(|x| x.vl.as_mut()) {
            v.work_spot = Some((site, t));
            v.work_spot_at = now + 1200;
        }
    }
    // 取引の補充（仕事場に着いた村人。上の Phase::Work）
    for rid in resupply {
        let Some(x) = m.list.get_mut(&rid) else { continue };
        let age = x.age;
        if let Some(t) = x.trade.as_mut() {
            // BDS 1.26.70.3 は補充のときに ActorEvent を送らない（実測: 補充の前後で 23 VillagerHappy は来なかった）
            if t.restock() {
                t.restocked = age;
                if super::dbg() {
                    eprintln!("村人: {rid} が仕事場に着いて取引を補充した");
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
            let rid = crate::script::events::born_scope(|| m.spawn_ex(shared, def, p, rng.f32() * 360.0, true, Some("minecraft:entity_born")));
            let dur = super::tables().defs[def].baby.as_ref().map(|b| b.duration).unwrap_or(1200);
            if let Some(c) = m.list.get_mut(&rid) {
                c.baby_ticks = if fast() { 200 } else { (dur * 20).max(1) };
                // 生まれた声（BDS 1.26.70.3 12/23・par/OpVc: ほかの動物と同じ born。前は村人だけ鳴らなかった。#1545）
                let at = [p[0], p[1] + c.head(), p[2]];
                c.first_sounds.push(("born", at));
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
    for (rid, site, job) in work_sounds {
        if let Some(x) = m.list.get(&rid) {
            let at = [site[0] as f32, site[1] as f32, site[2] as f32];
            send_to(out, &x.viewers, &super::mob_sound(&format!("mob.villager.work_{job}"), at, "minecraft:villager_v2"));
        }
    }
    for (rid, p, harvest) in farm {
        do_farm(m, shared, sessions, out, rng, rid, p, harvest);
    }
    // 逃げている村人がゴーレムを呼ぶのは Java 版だけ（minecraft.wiki の Iron Golem: Java の見出しの下だけに
    // 「gossiping or every 5 seconds while panicking」。統合版は村の決まりだけで出る）。前は統合版にも入れていて、
    // 村人の多い所でゴーレムが村人の近く（±6）に出た（12/22 #1610 資源1）
    // 村のアイアンゴーレム・猫（統合版の村の決まり）
    village_spawns(m, shared, rng, now);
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

// ---- 村（統合版）: アイアンゴーレムと猫 ----
//
// 統合版の村は、村人が手に入れた POI（ベッド・仕事場・鐘）から作られる。村人のいる村の数え方（出典 2026-12-19 に読んだ）:
// - https://minecraft.wiki/w/Village_mechanics （Bedrock Edition）: 村は村人が初めのベッドを手に入れたときにできる。
//   はじめの範囲は POI のまわり 64×24×64、中心は範囲の真ん中。仕事場だけの建物は村にならない。
// - https://minecraft.wiki/w/Iron_Golem （Spawning・Bedrock）: ベッド 20 以上・村人 10 以上・村人（ニートを除く）の 75% 以上が
//   この 24000 tick に仕事場へ行った・全員がベッドにつながっている・中心が人の近く。村の中心の 17×13×17（横 ±8・縦 ±6）の、
//   上の詰まった（立てる）ブロックの上に出る。条件を満たす tick ごとに 1/700。村人が 10 人増えるごとにもう 1 体。
// - https://minecraft.wiki/w/Cat （Bedrock）: 持ち主のいるベッド 4 つに 1 匹（ベッド 20 以上で 5 匹まで）。村の中の猫は
//   子供・迷い込み・飼い猫もすべて数える。足りなければ中心の 17×13×17 に 1 匹。間隔は wiki に書いていない。
// BDS 1.26.70.3 で測った（12/19。ベッド 20・仕事場 10・村人 10、/srv/bulk/work/vr-bds の vtown1/vtown2）:
// - 猫: 60 秒（1200 tick）ちょうどの刻みで 1 匹ずつ、2 匹で止まる（村人 10 人が持つベッド 10 → 10/4 = 2。持ち主のいないベッドは数えない）。
// - ゴーレム: 出てから消すと、次まで平均 38 秒（13 回。1/700/tick の 35 秒に合う）。ベッド 20 のうち持ち主は 10 でも出る
//   （ゴーレムのベッドの数は持ち主のいないベッドも数える）。
// KDS は村を記録しないので、20 tick ごとに村人の家（ベッド）を横 32・縦 12 でつないで村とみなす（group_villages）。

/// 村の見立て（家のベッドの位置から）
#[derive(Clone, Debug, PartialEq)]
pub struct VillageBox {
    pub dim: i32,
    pub lo: [i32; 3],
    pub hi: [i32; 3],
    /// 持ち主のいるベッド
    pub owned: usize,
    /// BDS の村の ID（DwellingUniqueID。無い村人だけの村は None）
    pub key: Option<u64>,
    /// 村に入る家（group_villages_keyed に渡した homes の番号）
    pub members: Vec<usize>,
}

impl VillageBox {
    /// 村の範囲（家の箱を横 32・縦 12 広げる = はじめの 64×24×64）
    pub fn contains(&self, dim: i32, p: [f32; 3]) -> bool {
        dim == self.dim
            && p[0] >= (self.lo[0] - 32) as f32
            && p[0] < (self.hi[0] + 33) as f32
            && p[2] >= (self.lo[2] - 32) as f32
            && p[2] < (self.hi[2] + 33) as f32
            && p[1] >= (self.lo[1] - 12) as f32
            && p[1] < (self.hi[1] + 13) as f32
    }
    pub fn center(&self) -> [i32; 3] {
        [(self.lo[0] + self.hi[0]).div_euclid(2), (self.lo[1] + self.hi[1]).div_euclid(2), (self.lo[2] + self.hi[2]).div_euclid(2)]
    }
}

/// 家のベッド（次元, 位置）を村にまとめる（BDS の村の ID が無いとき）。
pub fn group_villages(homes: &[(i32, [i32; 3])]) -> Vec<VillageBox> {
    let h: Vec<(i32, [i32; 3], Option<u64>)> = homes.iter().map(|&(d, p)| (d, p, None)).collect();
    group_villages_keyed(&h)
}

/// 家のベッド（次元, 位置, BDS の村の ID）を村にまとめる。
/// - BDS の村の ID（DwellingUniqueID）がある村人は、同じ ID どうしで 1 つの村。違う ID とはつながない。
///   BDS は村を記録していて、ベッドの近い部屋どうしでも別の村のことがある（12/22 #1610 資源1: 17 マスおきの 8 部屋が
///   8 つの村で、部屋ごとに真上の湧き層へゴーレムが出る作り。前は横 32 でつないで 1 つの村にし、中心が部屋と部屋の間の
///   ガラスの柱になって、そこへゴーレムが何体も出た）
/// - ID の無い村人（KDS で産まれた子・KDS で初めてベッドを取った村人）は、横 32・縦 12 以内に ID のある家があれば
///   いちばん近いその村へ入る。無ければ ID の無い家どうしを横 32・縦 12 でつなぐ（つながりをたどる。統合版の村は POI を
///   囲む範囲を広げながら近くの POI を取り込むので、端から端まで 32 より広い村も 1 つになる。推測）。
pub fn group_villages_keyed(homes: &[(i32, [i32; 3], Option<u64>)]) -> Vec<VillageBox> {
    let n = homes.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn root(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    fn join(p: &mut [usize], i: usize, j: usize) {
        let (ra, rb) = (root(p, i), root(p, j));
        if ra != rb {
            p[rb.max(ra)] = rb.min(ra);
        }
    }
    let near = |a: &(i32, [i32; 3], Option<u64>), b: &(i32, [i32; 3], Option<u64>)| a.0 == b.0 && (a.1[0] - b.1[0]).abs() <= 32 && (a.1[2] - b.1[2]).abs() <= 32 && (a.1[1] - b.1[1]).abs() <= 12;
    // 同じ ID
    let mut first: HashMap<(i32, u64), usize> = HashMap::new();
    for (i, h) in homes.iter().enumerate() {
        if let Some(k) = h.2 {
            match first.get(&(h.0, k)) {
                Some(&j) => join(&mut parent, i, j),
                None => {
                    first.insert((h.0, k), i);
                }
            }
        }
    }
    // ID の無い家: 近くの ID のある家へ（いちばん近い所）
    let mut loose = vec![];
    for (i, h) in homes.iter().enumerate().filter(|(_, h)| h.2.is_none()) {
        let best = homes
            .iter()
            .enumerate()
            .filter(|(_, o)| o.2.is_some() && near(h, o))
            .min_by_key(|(j, o)| ((o.1[0] - h.1[0]).pow(2) + (o.1[1] - h.1[1]).pow(2) + (o.1[2] - h.1[2]).pow(2), *j));
        match best {
            Some((j, _)) => join(&mut parent, i, j),
            None => loose.push(i),
        }
    }
    for (a, &i) in loose.iter().enumerate() {
        for &j in &loose[a + 1..] {
            if near(&homes[i], &homes[j]) {
                join(&mut parent, i, j);
            }
        }
    }
    let mut out: Vec<VillageBox> = vec![];
    let mut idx: HashMap<usize, usize> = HashMap::new();
    for i in 0..n {
        let r = root(&mut parent, i);
        let (dim, h, key) = homes[i];
        match idx.get(&r) {
            Some(&k) => {
                let v = &mut out[k];
                for k in 0..3 {
                    v.lo[k] = v.lo[k].min(h[k]);
                    v.hi[k] = v.hi[k].max(h[k]);
                }
                v.owned += 1;
                v.key = v.key.or(key);
                v.members.push(i);
            }
            None => {
                idx.insert(r, out.len());
                out.push(VillageBox { dim, lo: h, hi: h, owned: 1, key, members: vec![i] });
            }
        }
    }
    out
}

/// 統合版のゴーレムの条件（ベッド・村人・ベッドにつながった村人・ニート以外・その内 1 日以内に働いた）を満たすか。満たせば何体までか。
pub fn golem_cap(beds: usize, villagers: usize, linked: usize, workers: usize, worked: usize) -> usize {
    if beds < 20 || villagers < 10 || linked < villagers || worked * 4 < workers * 3 {
        return 0;
    }
    1 + (villagers - 10) / 10
}

/// 猫の数の上限（持ち主のいるベッド 4 つに 1 匹・5 匹まで）
pub fn cat_quota(owned_beds: usize) -> usize {
    (owned_beds / 4).min(5)
}

/// いまある村: ベッドを持つ村人の家から（group_villages_keyed）。持ち主のいないベッド・職業ブロック・鐘だけの所は村ではない
pub fn villages(m: &Mobs) -> Vec<VillageBox> {
    let homes: Vec<(i32, [i32; 3], Option<u64>)> = m.list.values().filter(|x| x.dead.is_none() && x.health > 0.0).filter_map(|x| x.vl.as_ref().and_then(|v| v.home.map(|h| (x.dim, h, v.dwelling)))).collect();
    group_villages_keyed(&homes)
}

/// feet が村の中か。鐘の村（bell.rs）の範囲も、その中に村人の家があれば村
pub fn in_village(vs: &[VillageBox], bell: Option<&super::bell::Village>, dim: i32, feet: [f32; 3]) -> bool {
    vs.iter().any(|v| v.contains(dim, feet) || v.dim == dim && bell.is_some_and(|b| (0..3).all(|i| v.lo[i] <= b.hi[i] && v.hi[i] >= b.lo[i])))
}

fn village_spawns(m: &mut Mobs, shared: &Shared, rng: &mut Rng, now: u64) {
    let mut homes: Vec<(u64, i32, [i32; 3], Option<u64>)> = m.list.values().filter(|x| x.dead.is_none() && x.health > 0.0).filter_map(|x| x.vl.as_ref().and_then(|v| v.home.map(|h| (x.rid, x.dim, h, v.dwelling)))).collect();
    if homes.is_empty() {
        return;
    }
    homes.sort_by_key(|t| t.0);
    let hl: Vec<(i32, [i32; 3], Option<u64>)> = homes.iter().map(|t| (t.1, t.2, t.3)).collect();
    let villages = group_villages_keyed(&hl);
    let nitwit_or_baby = |x: &Mob| x.is_baby() || x.variant == super::villager::NITWIT;
    for v in villages {
        let member: HashSet<u64> = v.members.iter().map(|&i| homes[i].0).collect();
        let c = v.center();
        let cf = [c[0] as f32 + 0.5, c[1] as f32, c[2] as f32 + 0.5];
        let r = ((v.hi[0] - v.lo[0]).max(v.hi[2] - v.lo[2]) as f32) * 0.75 + 48.0;
        let beds = m.newworld.spots.near_f(v.dim, cf, r, (v.hi[1] - v.lo[1]) as f32 / 2.0 + 13.0, |k| k == Kind::Bed).into_iter().filter(|(p, _)| v.contains(v.dim, center(*p))).count().max(v.owned);
        let (mut villagers, mut linked, mut workers, mut worked, mut golems, mut cats) = (0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
        for x in m.list.values() {
            if x.dead.is_some() || x.health <= 0.0 || !v.contains(x.dim, x.pos) {
                continue;
            }
            if let Some(l) = x.vl.as_ref() {
                // 村の村人: 家がこの村にある村人と、家の無い村人（範囲の中で、BDS の村の ID が無いか同じもの）。
                // 家が別の村にある村人は数えない（前は範囲の中の村人を全部数え、近い 8 部屋の村人 161 人が 1 つの村に入った。#1610）
                let mine = if l.home.is_some() { member.contains(&x.rid) } else { l.dwelling.is_none() || l.dwelling == v.key };
                if !mine {
                    continue;
                }
                villagers += 1;
                linked += l.home.is_some() as usize;
                if !nitwit_or_baby(x) {
                    workers += 1;
                    worked += (l.worked_until > x.age) as usize;
                }
            } else if x.def().id == "minecraft:iron_golem" {
                golems += 1;
            } else if x.def().id == "minecraft:cat" {
                cats += 1;
            }
        }
        // 人の近く（シミュレーション距離。KDS は人のまわりのモブしか動かないので、村人が動いていれば近い）
        let cap = golem_cap(beds, villagers, linked, workers, worked);
        // 1 tick に 1/700 → 20 tick に 20/700
        if golems < cap && rng.below(700) < 20 {
            if let Some(at) = golem_spot(m, shared, rng, v.dim, c) {
                if let Some(def) = super::tables().find("minecraft:iron_golem") {
                    let _d = crate::game::dim::enter(v.dim);
                    let rid = m.spawn(shared, def, at, rng.f32() * 360.0, true);
                    eprintln!("村: {:?} の村（ベッド {beds}・村人 {villagers}・働いた {worked}/{workers}）にアイアンゴーレム {rid} {at:?}", c);
                }
            }
        }
        let quota = cat_quota(v.owned);
        // 猫は 1200 tick ごと（BDS 1.26.70.3 で測った: どの村も同じ刻み・村ができてすぐには出ない）
        if cats < quota && villagers >= 1 && now % 1200 == 1200 - 7 {
            if let Some(at) = village_spot(m, shared, rng, v.dim, c) {
                if let Some(def) = super::tables().find("minecraft:cat") {
                    let _d = crate::game::dim::enter(v.dim);
                    let rid = m.spawn(shared, def, at, rng.f32() * 360.0, true);
                    eprintln!("村: {:?} の村（持ち主のいるベッド {}・猫 {cats}）に猫 {rid} {at:?}", c, v.owned);
                }
            }
        }
    }
}

/// ゴーレムの出る所（統合版。minecraft.wiki の Iron Golem の Spawning）: 村の中心の横 ±8 から X・Z を 1 つ選び、
/// 縦 ±6 の中でその列のいちばん上のブロックを見る。それが上の面の詰まったブロック（ガラス・上付きハーフ・水も可）で、
/// その上の 2×3×2 が詰まっていない（full でない）ブロックだけなら、その上に出る。満たさなければその回は出ない。
/// 前は列を上から下りて立てる所を探したので、湧き層（上の水）の下の、村人の部屋やガラスの柱の中にも出た（12/22 #1610）。
fn golem_spot(m: &mut Mobs, shared: &Shared, rng: &mut Rng, dim: i32, c: [i32; 3]) -> Option<[f32; 3]> {
    let _d = crate::game::dim::enter(dim);
    let (x, z) = (c[0] + rng.range(-8, 8), c[2] + rng.range(-8, 8));
    let t = m.terrain_in(dim);
    let y = (c[1] - 6..=c[1] + 6).rev().find(|&y| t.block(shared, [x, y, z]) != shared.air)?;
    golem_floor_ok(t, shared, [x, y, z]).then_some([x as f32 + 1.0, y as f32 + 1.0, z as f32 + 1.0])
}

/// floor の上にゴーレムが出られるか（floor が上の面の詰まったブロックか水、その上の 2×3×2 に full のブロックが無い）
fn golem_floor_ok(t: &mut super::Terrain, shared: &Shared, f: [i32; 3]) -> bool {
    let top_full = |b: &[[f32; 6]]| b.iter().any(|b| b[4] >= 0.999 && b[0] <= 0.001 && b[2] <= 0.001 && b[3] >= 0.999 && b[5] >= 0.999);
    let floor_ok = t.is_water(shared, f) || top_full(t.boxes(shared, f));
    if !floor_ok {
        return false;
    }
    for dx in 0..2 {
        for dz in 0..2 {
            for dy in 1..=3 {
                let b = t.boxes(shared, [f[0] + dx, f[1] + dy, f[2] + dz]);
                if b.iter().any(|b| b[0] <= 0.001 && b[1] <= 0.001 && b[2] <= 0.001 && b[3] >= 0.999 && b[4] >= 0.999 && b[5] >= 0.999) {
                    return false;
                }
            }
        }
    }
    true
}

/// 村の中心の 17×13×17 から、立てる所（上 3 ブロック空き・足元が立てる）を 10 回まで探す（猫）
fn village_spot(m: &mut Mobs, shared: &Shared, rng: &mut Rng, dim: i32, c: [i32; 3]) -> Option<[f32; 3]> {
    let _d = crate::game::dim::enter(dim);
    for _ in 0..10 {
        let x = c[0] + rng.range(-8, 8);
        let z = c[2] + rng.range(-8, 8);
        for dy in (-6..=6).rev() {
            let q = [x, c[1] + dy, z];
            if super::path::walkable(m.terrain_in(dim), shared, q, 3, true) {
                return Some([q[0] as f32 + 0.5, q[1] as f32, q[2] as f32 + 0.5]);
            }
        }
    }
    None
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
    fn job_reached_rules() {
        let site = [122, -19, -8040];
        // 横・斜め（足の高さ）
        assert_eq!(job_reached([121, -19, -8040], site), (true, false));
        assert_eq!(job_reached([121, -19, -8039], site), (true, false));
        // 下の段
        assert_eq!(job_reached([122, -20, -8039], site), (true, false));
        // 書見台の上（12/21 資源2 の司書。前は着いたにならず補充されなかった）
        assert_eq!(job_reached([122, -19, -8040], site), (true, true));
        // 2 マス離れている（ベッドの上）
        assert_eq!(job_reached([121, -19, -8038], site), (false, false));
        assert_eq!(job_reached([123, -18, -8040], site), (true, false)); // 足もとの床の横・真下（BDS 1.26.70.3 12/22）
        assert_eq!(job_reached([122, -18, -8040], site), (true, false));
        assert_eq!(job_reached([122, -17, -8040], site), (false, false));
    }

    #[test]
    fn claim_particles_like_bds() {
        let mut out = crate::game::players::Outbox::new();
        let viewers: HashSet<ConnId> = [ConnId::default()].into_iter().collect();
        claim_particles(&mut out, &viewers, [10.5, 64.0, 20.5], [10.5, 65.6, 20.5], [12, 64, 20], 7);
        let b = out.per_conn.get(&ConnId::default()).expect("送った");
        // 10 個（村人 5・ブロック 5）
        let lev = pk::level_event(2009, [0.0; 3], 41);
        assert!(b.len() >= 10 * (lev.len() - 8), "{}", b.len());
    }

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
    fn strolls_when_free() {
        // ベッドも仕事場も無ければ、集まる時間のほかはいつでも歩き回る（大人・無職・子供）
        for t in (0..24000).step_by(250) {
            for (variant, baby) in [(1, false), (0, false), (0, true)] {
                let p = schedule(t, variant, baby);
                assert!(free(p, false, false) || p == Phase::Gather, "{t} {p:?}");
            }
        }
        // 行く所があれば、そちらへ
        assert!(!free(Phase::Sleep, true, false) && !free(Phase::Home, true, false) && !free(Phase::Work, false, true));
        assert!(free(Phase::Work, true, false) && free(Phase::Sleep, false, true));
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
    fn omen_village_needs_villager_home() {
        // 村人の家が無い（ベッド・職業ブロック・鐘だけ）→ 鐘の範囲の中でも村ではない
        let bell = super::super::bell::Village { bell: [0, 64, 0], lo: [-10, 60, -10], hi: [60, 70, 10], beds: 4, jobs: 3 };
        assert!(!in_village(&[], Some(&bell), 0, [1.0, 64.0, 1.0]));
        // 家が 1 つあれば、そのまわりと鐘の範囲が村。よその次元・遠い所は違う
        let v = group_villages(&[(0, [0, 64, 0])]);
        assert!(in_village(&v, None, 0, [30.0, 64.0, 0.0]) && !in_village(&v, None, 0, [50.0, 64.0, 0.0]));
        assert!(in_village(&v, Some(&bell), 0, [50.0, 64.0, 0.0]) && !in_village(&v, None, -1, [1.0, 64.0, 1.0]));
    }

    #[test]
    fn village_rules() {
        // 近い家は 1 つの村、どの家からも 32 より離れた家は別の村
        let v = group_villages(&[(0, [0, 64, 0]), (0, [10, 64, 5]), (0, [43, 64, 0]), (0, [5, 64, 3])]);
        assert_eq!(v.len(), 2);
        assert_eq!(v[1].owned, 1);
        assert_eq!((v[0].owned, v[0].lo, v[0].hi), (3, [0, 64, 0], [10, 64, 5]));
        assert!(v[0].contains(0, [42.0, 64.0, 0.0]) && !v[0].contains(0, [43.0, 64.0, 0.0]) && !v[0].contains(0, [0.0, 77.0, 0.0]));
        // 32 ずつ並んだ家はつながって 1 つの村（端から端まで 64）。別の次元・高さ 13 は別
        let v = group_villages(&[(0, [0, 64, 0]), (0, [64, 64, 0]), (0, [32, 64, 0]), (-1, [0, 64, 0]), (0, [0, 77, 0])]);
        assert_eq!(v.len(), 3);
        assert_eq!((v[0].owned, v[0].lo, v[0].hi), (3, [0, 64, 0], [64, 64, 0]));
        // BDS の村の ID: 17 マス離れた部屋どうしでも ID が違えば別の村（#1610）。ID の無い家は近い ID の村へ、遠ければ ID の無い家どうしで
        let (a, b) = (Some(1u64), Some(2u64));
        let v = group_villages_keyed(&[(0, [0, 73, 0], a), (0, [17, 73, 0], b), (0, [4, 73, 0], a), (0, [17, 83, 0], b), (0, [15, 73, 1], None), (0, [200, 64, 0], None), (0, [220, 64, 0], None)]);
        assert_eq!(v.len(), 3);
        assert_eq!((v[0].key, v[0].members.clone(), v[0].lo, v[0].hi), (a, vec![0, 2], [0, 73, 0], [4, 73, 0]));
        assert_eq!((v[1].key, v[1].members.clone()), (b, vec![1, 3, 4]));
        assert_eq!((v[2].key, v[2].members.clone()), (None, vec![5, 6]));
        // ゴーレム: ベッド 20・村人 10・全員ベッド・75% 働いた
        assert_eq!(golem_cap(20, 10, 10, 8, 6), 1);
        assert_eq!(golem_cap(19, 10, 10, 8, 6), 0);
        assert_eq!(golem_cap(20, 9, 9, 8, 8), 0);
        assert_eq!(golem_cap(20, 10, 9, 8, 8), 0);
        assert_eq!(golem_cap(20, 10, 10, 8, 5), 0);
        assert_eq!(golem_cap(40, 25, 25, 20, 20), 2);
        // 猫: 持ち主のいるベッド 4 つに 1 匹・5 匹まで
        assert_eq!((cat_quota(3), cat_quota(4), cat_quota(19), cat_quota(40)), (0, 1, 4, 5));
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
