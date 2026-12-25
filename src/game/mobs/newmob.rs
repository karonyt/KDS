//! 新しいモブの決まった振る舞い（値は BDS の entities/*.json と loot_tables から。1 体ずつ軽く）。
//! - ウォーデン: 出てくる（7 秒）・嗅ぐ（4.16 秒・5〜10 秒おき・24 以内。人もモブも）・振動と殴られたことで怒る（anger_level: 振動 35・投げ物 10・
//!   殴られたら 100・80 で怒る・150 まで・1 秒に 1 下がる）・吠える（4.2 秒）・殴る 30・ソニックブーム（15 以内・壁を抜ける・10・
//!   ノックバック 横 2.5 縦 0.5・3 秒のうち 1.7 秒で当たる・2 秒待つ。届かない相手にだけ）・怪しい所へ行く（0.7）・60 秒騒がれなければ 5.5 秒で潜って消える。
//! - ブリーズ: 24 以内の見える人を狙い、まわり 4〜8 へ跳ぶ（0.5 秒ためる・0.5 秒おき）、16 以内なら風のチャージ（0.75 秒ためて撃つ・
//!   0.5＋0.2 秒待つ）。落下と投げ物（風のチャージ以外）のダメージを受けない。
//! - カエル: 16 以内の小さいスライム・マグマキューブへ走って（2.0）食べる → loot_tables/entities/frog.json（種類ごとの光）。
//!   繁殖で身ごもり、10 以内の水面にカエルの卵（frog_spawn）。卵は 3600〜12000 tick でオタマジャクシ 2〜6 匹。
//!   オタマジャクシは 1200 秒で育ってカエル（種類はバイオーム: frog.json の minecraft:entity_spawned）。水の外に 300 tick いると傷む。
//! - アルマジロ: 7×2 以内のアンデッド・走る/乗っている/殴った人で丸まる（動かない・傷は (x−1)×0.5）、4 秒あまり脅威が無ければ戻る。火などの相手のいない傷ではほどいて走る。
//!   ブラシでこすると甲羅（ブラシの耐久 16）。
//! - アレイ: 渡した物を手に持ち、32 以内の同じ物を拾い集めて、好きな人（渡した人）か 30 秒以内に鳴った音符ブロックへ届ける。
//! - スニッファー: 400〜500 秒おきに嗅いで 20×3 以内の土・草・苔などへ行き、8〜10 秒掘る（6 秒で sniffer_seeds の物）。
//!   繁殖で卵（sniffer_egg）を落とす。卵のブロックは割れ目 3 段で 24000 tick（苔の上なら半分）・孵るとスニッファーの子。
//! - ミツバチ: 花（繁殖の物の花）で 20 秒蜜を集め、22 以内の巣へ帰る。巣に 2400 tick（蜜なし 600）いて出てくると honey_level +1。
//!   殴られたら怒って 1 回刺し（2・ノーマル毒 10 秒・ハード 18 秒）、10〜60 秒で死ぬ。巣はハサミでハニカム 3・瓶でハチミツ瓶。
//! - ラクダ: ride.rs（2 人乗り・ダッシュ）。
//! 試すときの早回し: KARO_NEWMOB_FAST=1 で、スニッファー/ミツバチ/卵/ウォーデンが潜る/シュリーカーの警告の間/トライアルスポナーの休みを短くする。
//! カエルが食べるのは小さいスライムだけのはずだが、このサーバーのスライムは大きさを分けていないので、どれでも食べる。

use super::ai::{self, Ctx};
use super::spots::{Kind, Spots, P};
use super::*;
use crate::game::blocks::state::{self, V};
use crate::game::effects as fx;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Special {
    #[default]
    None,
    Warden,
    Breeze,
    Frog,
    Tadpole,
    Armadillo,
    Allay,
    Camel,
    Sniffer,
    Bee,
    /// wither.rs
    Wither,
    /// guardian.rs（ガーディアン・エルダーガーディアン）
    Guardian,
    // ---- 飼う動物（tame.rs）----
    Wolf,
    Cat,
    Ocelot,
    Parrot,
    // ---- 小さな動物など（critters.rs）----
    Fox,
    Panda,
    PolarBear,
    Rabbit,
    Bat,
    Silverfish,
    CaveSpider,
    SnowGolem,
    // ---- 残りのモブ（more.rs）----
    WanderingTrader,
    TraderLlama,
    PiglinBrute,
    Zoglin,
    Bogged,
    Parched,
    Creaking,
    HappyGhast,
    CopperGolem,
    Nautilus,
    ZombieNautilus,
    CamelHusk,
    SulfurCube,
}

impl Special {
    pub fn of(id: &str) -> Self {
        match id {
            "minecraft:warden" => Special::Warden,
            "minecraft:breeze" => Special::Breeze,
            "minecraft:frog" => Special::Frog,
            "minecraft:tadpole" => Special::Tadpole,
            "minecraft:armadillo" => Special::Armadillo,
            "minecraft:allay" => Special::Allay,
            "minecraft:camel" => Special::Camel,
            "minecraft:sniffer" => Special::Sniffer,
            "minecraft:bee" => Special::Bee,
            "minecraft:wither" => Special::Wither,
            "minecraft:guardian" | "minecraft:elder_guardian" => Special::Guardian,
            "minecraft:wolf" => Special::Wolf,
            "minecraft:cat" => Special::Cat,
            "minecraft:ocelot" => Special::Ocelot,
            "minecraft:parrot" => Special::Parrot,
            "minecraft:fox" => Special::Fox,
            "minecraft:panda" => Special::Panda,
            "minecraft:polar_bear" => Special::PolarBear,
            "minecraft:rabbit" => Special::Rabbit,
            "minecraft:bat" => Special::Bat,
            "minecraft:silverfish" => Special::Silverfish,
            "minecraft:cave_spider" => Special::CaveSpider,
            "minecraft:snow_golem" => Special::SnowGolem,
            "minecraft:wandering_trader" => Special::WanderingTrader,
            "minecraft:trader_llama" => Special::TraderLlama,
            "minecraft:piglin_brute" => Special::PiglinBrute,
            "minecraft:zoglin" => Special::Zoglin,
            "minecraft:bogged" => Special::Bogged,
            "minecraft:parched" => Special::Parched,
            "minecraft:creaking" => Special::Creaking,
            "minecraft:happy_ghast" => Special::HappyGhast,
            "minecraft:copper_golem" => Special::CopperGolem,
            "minecraft:nautilus" => Special::Nautilus,
            "minecraft:zombie_nautilus" => Special::ZombieNautilus,
            "minecraft:camel_husk" => Special::CamelHusk,
            "minecraft:sulfur_cube" => Special::SulfurCube,
            _ => Special::None,
        }
    }
}

/// 表の手直し（BDS の表は component_groups で決まる値が多い）
pub fn fix_def(d: &mut MobDef) {
    match d.special {
        Special::Warden => {
            d.hostile = true;
            d.must_see = false;
        }
        Special::Breeze => {
            d.hostile = true;
            d.brain = Brain::Melee;
        }
        Special::Frog | Special::Tadpole => d.stroll = d.stroll.max(1.0),
        Special::Allay => {
            d.flies = true;
            d.gravity = false;
            d.stroll = 1.0;
            d.brain = Brain::Animal;
        }
        Special::Bee => {
            d.flies = true;
            d.gravity = false;
            d.stroll = 1.0;
            d.brain = Brain::Animal;
            d.attack = 2.0; // easy/normal/hard_attack の damage
            d.melee_speed = 1.4;
        }
        Special::Wither => {
            d.height = 3.5; // wither.json の collision_box は 3 だが、BDS 1.26.70.3 の箱も AddActor も 3.5（12/22）
            d.hostile = true;
            d.flies = true;
            d.gravity = false;
            d.brain = Brain::Melee;
        }
        Special::Guardian => {
            d.hostile = true;
            d.brain = Brain::Melee;
        }
        _ => super::tame::fix_def(d),
    }
}

// 見た目の flags（gophertunnel の EntityDataFlag の番号）
pub(super) const F_CHARGING: u32 = 43;
const F_ROARING: u32 = 84;
const F_EMERGING: u32 = 104;
const F_SNIFFING: u32 = 105;
const F_DIGGING: u32 = 106;
const F_SONIC_BOOM: u32 = 107;
pub const F_DASH_TIMEOUT: u32 = 108;
const F_SCENTING: u32 = 110;
const F_SEARCHING: u32 = 113;

/// モブごとの追加の状態（Ai の中）
#[derive(Default, Clone)]
pub struct X {
    /// シュルカー（shulker.rs）
    pub shk: super::shulker::State,
    /// 状態の番号（種類ごと）と、その終わり（age）
    pub st: u8,
    pub until: u64,
    /// 次にしてよい時（age）
    pub cd: u64,
    pub cd2: u64,
    /// ウォーデンの怒り（人ごと）
    pub anger: Vec<(ConnId, i32)>,
    /// 行き先（怪しい所・獲物・花・掘る所・巣）
    pub spot: Option<[f32; 3]>,
    /// 巣・音符ブロック
    pub home: Option<P>,
    pub prey: Option<u64>,
    /// アレイの好きな人
    pub owner: Option<ConnId>,
    /// アレイの集めた物
    pub carry: Option<Stack>,
    /// 身ごもった・蜜を持つ・育った（変わる）
    pub flag: bool,
    /// ウォーデン: 最後に騒がれた（age）
    pub calm: u64,
    /// 見た目の flags（0〜63 と 64〜）
    pub lo: i64,
    pub hi: i64,
    /// property の値（アルマジロの armadillo_state・ミツバチの has_nectar・オオカミ/ネコの sound_variant。番号 0）
    pub prop: i32,
    /// ウィザー（wither.rs）
    pub wb: Option<Box<super::wither::Heads>>,
    /// ウィザーか頭蓋骨に傷つけられた（age + 1。死んだらウィザーローズ: wither::rose）
    pub withered: u64,
    /// ガーディアンのレーザーの相手と、送った unique id（actor data 6。guardian.rs）
    pub beam: Option<super::wither::Tgt>,
    pub beam_uid: i64,
    /// property の番号 1〜3 の値（銅のゴーレム・クリーキングなど。tame.rs の props）
    pub props2: [i32; 3],
    // ---- tame.rs・critters.rs ----
    /// 座っている（sittable）
    pub sit: bool,
    /// 飼い主の今の runtime id（metadata の Owner。0 = いない）
    pub owner_rid: u64,
    /// 最後に送った体力（UpdateAttributes）
    pub hp_sent: f32,
    /// 離れる相手のいた所・いつまで（avoid.rs が延ばし続ける）・速さの倍率。離れるのは ai::think（ai::flee）
    pub flee_from: Option<[f32; 3]>,
    pub flee_until: u64,
    pub flee_speed: f32,
    /// ハチが今の蜜で育てた作物の数（crops.rs）
    pub crops: u8,
    /// ゾンビの仲間が踏みに行くカメの卵と、着いた時（age。0 = 向かっている途中。crops.rs）
    pub egg: Option<(P, u64)>,
    /// 嫌いなブロックから離れている途中（avoid.rs）と、離れきったあと人を狙わない終わり（age）
    pub avoiding: bool,
    pub no_hunt: u64,
    /// 嫌いなモブ・人から離れている（avoid.rs の scan。0 = いいえ・1 = 行き先を選ぶ・2 = 走っている）
    pub scared: u8,
    /// 走り始めた時（age）。離れていない間は、次に気づいてよい時
    pub scared_at: u64,
    /// 離れている相手・速さの倍率（7 より遠い時・近い時）・走っていく先
    pub scared_by: Option<super::wither::Tgt>,
    pub scared_run: [f32; 2],
    pub scared_to: [f32; 3],
    /// キツネが信頼している人（tame::owner_key）
    pub trust: Vec<i64>,
    /// 狙っている人と、その人を最後に見た時（age。ai::lost）
    pub seen_by: ConnId,
    pub seen_at: u64,
    /// 傷つけられて狙っている人（自分から気づいて狙った人とは、追う距離が違う。ai::lost）
    pub grudge: Option<ConnId>,
    /// 撃つモブ: 狙っている相手を続けて見ている tick（ai.rs。20 で、届く所なら止まる）
    pub sight: u32,
    /// 撃つモブ: 狙っている相手が、前に見た時に隠れていたか（ai::seen）
    pub hidden: bool,
    /// エヴォーカーが唱えている呪文（evoker.rs）
    pub cast: Option<Box<super::evoker::Cast>>,
    /// ピグリンが金を眺め終わる時（age。0 = 眺めていない。barter.rs）
    pub admire: u64,
    /// ピグリンの怒り・取りに行く物（piglin.rs）
    pub pig: super::piglin::Pig,
    /// 乗り物の丈夫さ（hull.rs）: 減った量（0 = 無傷の 40）・揺れの残り・揺れの向きが裏か・殴られた直後か
    pub hull_lost: f32,
    pub hull_shake: u8,
    pub hull_flip: bool,
    pub hull_new: bool,
    /// いろいろな時計（age）
    pub t1: u64,
    pub t2: u64,
    /// 水の中にいた（オオカミが体を振る）
    pub wet: bool,
    /// 体の防具が変わった（オオカミの鎧。tame.rs の tick_one が送る）
    pub body_dirty: bool,
    /// つないでいるモブ（行商人のラマ → 行商人の rid。more.rs）
    pub tether: u64,
    /// ウォーデン: 24 以内のいちばん近いモブ（嗅ぐ相手。mobfight.rs が入れる）と、いま体が触れている相手
    pub nose: Option<[f32; 3]>,
    pub nose_id: u64,
    pub touch: Vec<ConnId>,
    /// ウォーデン: 16 以内のモブの前の位置と、前の足音から歩いた長さ・次に振動を聞ける age
    pub walked: Vec<(u64, [f32; 3], f32)>,
    pub deaf: u64,
    /// オオカミ: 前に噛んでから、もう飛びかかった（tame.rs の leap）
    pub leapt: bool,
    /// 怒り（印 25）の終わり（age。相手がいる間は u64::MAX）と、次に怒りの声を出す時（look.rs）
    pub mad: u64,
    pub growl: u64,
    /// 前の tick の位置（ブリーズの印 34）
    pub was: [f32; 3],
    /// いつもの鳴き声の様子の番号（ambient.rs の by_mood）
    pub amb: u16,
    /// 水の生き物の泳ぎ（swim.rs）
    pub swim: super::swim::Mem,
    /// 飛ぶモブの飛び方（fly.rs）
    pub fly: super::fly::Mem,
}

pub(super) fn set_flag(m: &mut Mob, bit: u32, on: bool) {
    let (v, b) = if bit >= 64 { (&mut m.ai.x.hi, bit - 64) } else { (&mut m.ai.x.lo, bit) };
    let before = *v;
    if on {
        *v |= 1 << b;
    } else {
        *v &= !(1 << b);
    }
    if *v != before {
        m.meta_dirty = true;
    }
}

pub(super) fn fast() -> bool {
    std::env::var_os("KARO_NEWMOB_FAST").is_some()
}

/// property（SyncActorProperty の番号と値。アルマジロ・ミツバチ・tame.rs のもの）
pub fn props(m: &Mob) -> Vec<(u32, i32)> {
    match m.def().special {
        Special::Armadillo | Special::Bee => vec![(0, m.ai.x.prop)],
        // 氷の玉を投げている間（minecraft:is_ranged_mode。投げる動きと殴る動きを、クライアントがこれで選ぶ。BDS 1.26.70.3 の
        // bp/KaroAim1: 0 で出て、5 マスより遠い相手を狙うと 1。12/25 までは送っておらず、投げる時も殴る動きだった）
        Special::None if m.def().id == "minecraft:frostbite" => vec![(0, (m.ai.x.props2[0] == 1 && super::ai::frostbite_ranged(m)) as i32)],
        Special::None => super::farm::props(m),
        _ => super::tame::props(m),
    }
}

/// 出てきたとき（spawn_ex から）
pub fn init(m: &mut Mob, shared: &Shared, event: Option<&str>, rng: &mut Rng) {
    match m.def().special {
        Special::Warden => {
            m.ai.x.calm = 0;
            if event == Some("minecraft:spawn_emerging") {
                m.ai.x.st = 1;
                m.ai.x.until = 140;
                set_flag(m, F_EMERGING, true);
            }
            m.ai.x.cd2 = m.ai.x.until + 5; // 出て（湧き出て）すぐ嗅ぐ（BDS 1.26.70.3 12/23: 88 tick で嗅ぎ終わって歩き出す）
        }
        Special::Frog => m.variant = frog_variant(shared, m.pos),
        Special::Tadpole => {
            let dur = m.def().baby.as_ref().map(|b| b.duration).unwrap_or(1200);
            m.baby_ticks = if fast() { 200 } else { dur * 20 };
        }
        Special::Sniffer => m.ai.x.cd = if fast() { 100 } else { rng.range(400, 500) as u64 * 20 },
        Special::Wither => super::wither::init(m, shared.body.difficulty()),
        Special::Guardian => super::guardian::init(m),
        Special::Breeze => m.ai.x.was = m.pos,
        // 出た時から花を探す（ambient.pollinate）
        Special::Bee => m.ai.x.amb = 1,
        _ => super::tame::init(m, shared, event, rng),
    }
}

/// カエルの種類（frog.json の minecraft:entity_spawned: 暖かい 2・寒い 1・ほか 0）
fn frog_variant(shared: &Shared, p: [f32; 3]) -> i32 {
    let Some(tags) = spawn::biome_tags_at(shared, [p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32]) else { return 0 };
    let has = |t: &str| tags.iter().any(|x| x == t);
    if has("desert") || has("jungle") || has("savanna") || has("mesa") || has("nether") || (has("warm") && has("ocean")) || (has("lukewarm") && has("ocean")) || has("mangrove_swamp") {
        return 2;
    }
    if has("mountain") || (has("mountains") && !has("meadow") && !has("cherry_grove") && !has("stony_peaks")) || has("ice") || has("cold") || has("frozen") || has("the_end") || has("deep_dark") {
        return 1;
    }
    0
}

/// 殴られた（ai::on_hurt から）。片付けたら true。
pub fn on_hurt(m: &mut Mob, by: Option<ConnId>) -> bool {
    match m.def().special {
        Special::Warden => {
            if let Some(p) = by {
                add_anger(m, p, 100);
                // 傷つけられたら吠えずにすぐ向かう（BDS 1.26.70.3 12/23: 6 離れた人・牛に殴られて 24〜25 tick 後に初撃。前は吠えてから 100 以上あと）
                if m.ai.target.is_none() && matches!(m.ai.x.st, 0 | 5) {
                    m.ai.target = Some(p);
                    m.ai.x.st = 0;
                    m.ai.x.spot = None;
                    m.ai.goal = None;
                    m.ai.path.clear();
                    warden_ready(m);
                    set_flag(m, F_SNIFFING, false);
                }
            }
            m.ai.x.calm = m.age;
            true
        }
        Special::Armadillo => {
            if m.ai.x.st == 0 {
                roll(m, true);
            }
            m.ai.x.calm = m.age;
            true
        }
        Special::Bee => {
            if let Some(p) = by {
                if m.ai.x.st != 9 {
                    m.ai.target = Some(p);
                }
            }
            true
        }
        Special::Wither => {
            super::wither::on_hurt(m);
            true
        }
        Special::Guardian => true,
        _ => super::tame::on_hurt(m, by),
    }
}

/// 受けるダメージの手直し（Mob::hurt から）。None なら受けない。
pub fn damage(m: &mut Mob, dmg: f32, cause: &str) -> Option<f32> {
    match m.def().special {
        Special::Breeze if cause == "fall" || cause == "projectile" => None,
        // 落ちた傷は丸まっても減らない（BDS 1.26.70.3 12/22: 高さ 20 で 16・10 で 7。前は半分になっていた）
        // 落ちた・サボテンなど触れた傷では走らない（BDS 1.26.70.3 12/23・12/22）
        Special::Armadillo if !matches!(cause, "entity_attack" | "projectile" | "contact" | "fall" | "thorns" | "override" | "self_destruct") => {
            let rolled = m.ai.x.st != 0;
            m.ai.panic_until = m.age + 60;
            armadillo_run(m);
            Some(if rolled { ((dmg - 1.0) * 0.5).max(0.0) } else { dmg })
        }
        Special::Armadillo if m.ai.x.st != 0 && cause != "fall" => Some(((dmg - 1.0) * 0.5).max(0.0)),
        // カエル: damage_sensor の fall は damage_modifier -5（跳んで降りても傷つかない）
        Special::Frog if cause == "fall" => Some(dmg - 5.0).filter(|x| *x > 0.0),
        Special::Wither => super::wither::damage(m, dmg, cause),
        Special::Warden | Special::Breeze | Special::Frog | Special::Tadpole | Special::Armadillo | Special::Allay | Special::Camel | Special::Sniffer | Special::Bee => Some(dmg),
        _ => super::tame::damage(m, dmg, cause),
    }
}

pub(super) fn add_anger(m: &mut Mob, p: ConnId, n: i32) {
    let x = &mut m.ai.x;
    match x.anger.iter_mut().find(|a| a.0 == p) {
        Some(a) => a.1 = (a.1 + n).min(150),
        None => x.anger.push((p, n.min(150))),
    }
}

/// 狙い始めた: 1 秒は殴らない・10 秒はソニックブームを撃たない（BDS 1.26.70.3 12/23: 届かない相手への 1 本目は狙って 237 tick 後 = 203 待って溜め 34）
fn warden_ready(m: &mut Mob) {
    m.ai.attack_cd = 20;
    m.ai.x.cd = m.age + 200;
}

/// 振動が届いた（sculk.rs から。16 以内）。聞いたら、触角が震える（ActorEvent 77。絵も音もクライアント）。怒りが増えた時は、続けて声
/// （warden.json の on_increase_sounds: 増えたあと 40 からは listening_angry、ほかは listening）。BDS 1.26.70.3 12/24 bp/KaroSn1: 7 回聞いて、
/// 人の音の 4 回だけ声が出た。前はどちらも無かった
pub fn warden_hear(m: &mut Mob, at: [f32; 3], by: Option<ConnId>, projectile: bool, out: &mut Outbox) {
    // 一度聞くと次まで 2 秒ある（minecraft.wiki/w/Warden の 2-second cooldown）
    if m.ai.x.st == 2 || m.age < m.ai.x.deaf {
        return;
    }
    m.ai.x.deaf = m.age + 40;
    m.ai.x.calm = m.age;
    // 嗅いでいる途中（これから嗅ぐ所）で聞こえたら、そこで嗅ぎ終わる: いちばん近い相手へ怒り 35 とそこへ歩くのは同じ（BDS 1.26.70.3 12/23 Karo1223mH:
    // 隣の部屋で戦っていると、出て 10〜40 tick で、音の方でなく自分の部屋のじっとしている人へ歩いた。静かなら嗅ぎ終わる 88 から。Karo1223mW: 壁の向こうの
    // 歩く人・牛には出て 47 tick ほどで吠え始めた = 嗅いだ 35 + 振動 35 × 2）
    if m.ai.x.st == 5 || m.ai.x.st == 0 && m.ai.target.is_none() && m.ai.x.cd2 <= m.age + 5 {
        m.ai.x.st = 5;
        m.ai.x.until = m.age;
    }
    send_to(out, &m.viewers, &pk::actor_event(m.rid, 77, 0));
    if let Some(p) = by {
        add_anger(m, p, if projectile { 10 } else { 35 });
        let s = voice(m, if super::ambient::top_anger(m) >= 40 { "listening_angry" } else { "listening" });
        send_to(out, &m.viewers, &s);
    }
    // 嗅ぎつけた相手へ向かっている 5 秒は、ほかの音で行き先を変えない（12/23: 隣の部屋の戦いの音が続くと、着けない音の方を向いたまま、
    // 目の前の牛や人へ歩かなかった。BDS 1.26.70.3 は同じ並びでも歩いて襲った）
    if m.ai.target.is_none() && m.ai.x.t2 <= m.age {
        m.ai.x.spot = Some(at);
        m.ai.x.t1 = m.age + 300;
    }
}

/// AI から（毎 tick）: 振る舞いを持っていれば true（ai.rs の型の考えはしない）
pub fn think(m: &mut Mob, c: &mut Ctx) -> bool {
    match m.def().special {
        Special::Warden => warden(m, c),
        Special::Breeze => breeze(m, c),
        Special::Frog => {
            if frog_jump(m, c) {
                return true;
            }
            if let (Some(_), Some(s)) = (m.ai.x.prey, m.ai.x.spot) {
                m.ai.look_at = Some(s);
                ai::go_to(m, c, s, 2.0);
                return true;
            }
            frog_croak(m, c)
        }
        // 陸で乾いて傷つくのは env.rs（前はここでも数えていて、二重に傷ついた）
        Special::Tadpole => false,
        Special::Armadillo => {
            if m.ai.x.st != 0 {
                m.ai.goal = None;
                m.ai.path.clear();
                return true;
            }
            false
        }
        Special::Allay | Special::Sniffer => {
            if m.def().special == Special::Sniffer && m.ai.x.st == 2 {
                m.ai.goal = None;
                m.ai.path.clear();
                return true;
            }
            if let Some(s) = m.ai.x.spot {
                m.ai.look_at = Some(s);
                let sp = if m.def().special == Special::Allay { m.ai.x.fly.haste } else { 1.25 };
                ai::go_to(m, c, s, sp);
                return true;
            }
            false
        }
        Special::Bee => bee(m, c),
        Special::Wither => super::wither::think(m, c),
        Special::Guardian => super::guardian::think(m, c),
        Special::Camel => false,
        _ => super::tame::think(m, c),
    }
}

fn warden(m: &mut Mob, c: &mut Ctx) -> bool {
    let age = m.age;
    // 出てくる・潜る間は動かない
    match m.ai.x.st {
        1 => {
            m.ai.goal = None;
            if age >= m.ai.x.until {
                m.ai.x.st = 0;
                m.ai.x.calm = age;
                set_flag(m, F_EMERGING, false);
            }
            return true;
        }
        2 => {
            m.ai.goal = None;
            if age >= m.ai.x.until {
                c.actions.push(Action::New { mob: m.rid, act: Act::Despawn });
            }
            return true;
        }
        _ => {}
    }
    // 怒りは 1 秒に 1 下がる。いない人・狙えない人は忘れる
    if age % 20 == 0 {
        let players = c.players;
        let fighting = players.iter().any(|p| super::mobfight::mob_of(p.id).is_some());
        m.ai.x.anger.retain_mut(|a| {
            a.1 -= 1;
            // モブへの怒り（mobfight.rs）は、相手がいる間そちらで見る。モブと戦っている間は人が見えないので忘れない
            a.1 > 0 && (super::mobfight::mob_of(a.0).is_some() || fighting || players.iter().any(|p| p.id == a.0 && p.targetable))
        });
    }
    if !m.ai.x.anger.is_empty() {
        m.ai.x.calm = age;
    }
    let best = m.ai.x.anger.iter().filter(|a| a.1 >= 80).max_by_key(|a| a.1).map(|a| a.0);
    let target = best.and_then(|id| c.players.iter().find(|p| p.id == id && p.targetable)).cloned();
    // 吠える（初めて怒ったとき）
    if m.ai.x.st == 3 {
        m.ai.goal = None;
        if age >= m.ai.x.until {
            m.ai.x.st = 0;
            warden_ready(m); // 吠え終わって 20 tick で殴る（BDS 1.26.70.3 12/23）
            set_flag(m, F_ROARING, false);
        }
        return true;
    }
    if target.is_some() && m.ai.target.is_none() {
        m.ai.target = target.as_ref().map(|p| p.id);
        m.ai.x.st = 3;
        m.ai.x.until = age + 84;
        m.ai.x.spot = None;
        set_flag(m, F_ROARING, true);
        c.actions.push(Action::Sound { mob: m.rid, name: "roar" });
        return true;
    }
    m.ai.target = target.as_ref().map(|p| p.id);
    // ソニックブーム中（34 tick で当たる・60 tick で終わる）
    if m.ai.x.st == 4 {
        m.ai.goal = None;
        if let Some(p) = &target {
            m.ai.look_at = Some(p.eye);
        }
        if age == m.ai.x.cd2 {
            if let Some(p) = &target {
                c.actions.push(Action::New { mob: m.rid, act: Act::SonicBoom(p.id) });
                // 撃っている間も怒りが切れない（BDS 1.26.70.3 12/23: 届かない人・牛へ 102 tick ごとに 5 回以上続けた）
                add_anger(m, p.id, 35);
            }
        }
        if age >= m.ai.x.until {
            m.ai.x.st = 0;
            m.ai.x.cd = age + 40;
            set_flag(m, F_SONIC_BOOM, false);
        }
        return true;
    }
    if let Some(p) = target {
        let h = ((p.feet[0] - m.pos[0]).powi(2) + (p.feet[2] - m.pos[2]).powi(2)).sqrt();
        let v = (p.feet[1] - m.pos[1]).abs();
        let melee = h <= m.def().width / 2.0 + 1.3 && v < 3.0;
        // 届かない相手にだけ撃つ（BDS 1.26.70.3 12/23: 高い台・ガラスの向こうの人と牛に 102 tick ごと。届く相手には 1 回も撃たず 20 tick ごとに殴る。
        // 前は戦いの途中でも撃ち、殴るのが途切れた）
        if !melee && m.ai.x.cd <= age && h <= 15.0 && v <= 20.0 {
            m.ai.x.st = 4;
            m.ai.x.cd2 = age + 34;
            m.ai.x.until = age + 60;
            set_flag(m, F_SONIC_BOOM, true);
            c.actions.push(Action::Sound { mob: m.rid, name: "sonic_charge" });
            return true;
        }
        let before = m.ai.attack_cd;
        ai::chase_and_hit(m, c, &p);
        if before == 0 && m.ai.attack_cd > 0 {
            // 殴っている間は怒りが切れない（BDS は 600 tick 以上 20 tick ごとに続けた。前は怒りが 80 を切ると途中でやめた）
            add_anger(m, p.id, 35);
            m.ai.x.cd = m.ai.x.cd.max(age + 40);
        }
        return true;
    }
    // 嗅ぐ（5〜10 秒おき、4.16 秒）。終わりに 24 以内のいちばん近い人（いなければモブ）: 6×20 以内なら怒り 35。どちらでもそこへ歩く。
    // 触れると怒り 80（mobfight.rs）で吠える（BDS 1.26.70.3 12/23: 3 離れた人へ初撃 238・5 で 259・9 で 416・
    // 牛 3 で 230。どれも出て 90 tick で歩き出す。前は 6 以内だと歩かず、5・9 離れた人を 700 tick 襲わなかった）
    if m.ai.x.st == 5 {
        m.ai.goal = None;
        if age >= m.ai.x.until {
            m.ai.x.st = 0;
            set_flag(m, F_SNIFFING, false);
            m.ai.x.cd2 = age + c.rng.range(100, 200) as u64;
            let near = c.players.iter().filter(|p| p.targetable).map(|p| (p, ai::dist2(p.feet, m.pos))).filter(|x| x.1 < 24.0 * 24.0).min_by(|a, b| a.1.total_cmp(&b.1)).map(|x| x.0.clone());
            let near = near.map(|p| (p.id, p.feet)).or(m.ai.x.nose.map(|f| (super::mobfight::id_of(m.ai.x.nose_id), f)));
            if let Some((id, f)) = near {
                let h = ((f[0] - m.pos[0]).powi(2) + (f[2] - m.pos[2]).powi(2)).sqrt();
                if h <= 6.0 && (f[1] - m.pos[1]).abs() <= 20.0 {
                    add_anger(m, id, 35);
                }
                m.ai.x.spot = Some(f);
                m.ai.x.t1 = age + 300;
                m.ai.x.t2 = age + 100;
            }
        }
        return true;
    }
    if m.ai.x.cd2 <= age && (m.ai.x.nose.is_some() || c.players.iter().any(|p| p.targetable && ai::dist2(p.feet, m.pos) < 24.0 * 24.0)) {
        m.ai.x.st = 5;
        m.ai.x.until = age + 83;
        set_flag(m, F_SNIFFING, true);
        c.actions.push(Action::Sound { mob: m.rid, name: "sniff" });
        return true;
    }
    // 怪しい所へ
    if let Some(s) = m.ai.x.spot {
        // 相手に触れるまで寄る（着けない所は 15 秒でやめる）
        if ai::dist2(s, m.pos) < 0.6 * 0.6 || age >= m.ai.x.t1 {
            m.ai.x.spot = None;
        } else {
            ai::go_to(m, c, s, 0.7);
            return true;
        }
    }
    // 60 秒騒がれなければ潜る（早回しは 10 秒）
    if age >= m.ai.x.calm + if fast() { 200 } else { 1200 } {
        m.ai.x.st = 2;
        m.ai.x.until = age + 110;
        m.ai.goal = None;
        set_flag(m, F_DIGGING, true);
        c.actions.push(Action::Sound { mob: m.rid, name: "dig" });
        return true;
    }
    ai::wander(m, c, 0.5);
    true
}

// ---- ブリーズ ----
// BDS 1.26.70.3 で、動かない人の前に 3 体置いて 680 tick の動き・印・音を並べた（12/24 bp/KaroFl1: 撃った 29 回・跳んだ 21 回・歩いた 7 回）:
// - 撃つ（fire_at_target）: 印 88 を立てて止まり、15 tick 目に撃ち、19 tick 目に印を下ろす。次に撃てるのは 10 tick 後から
// - 跳ぶ（jump_around_target）: 印を下ろしたのと同じ tick に、相手が 4〜20 なら 103 を立てて溜め、10 tick 目に跳ぶ。着いた次の tick に 103 を下ろし、
//   その次の tick から、また撃つ構え
// - 歩く（move_around_target）: 相手が 4 より近くて跳べない時は、相手から 4〜8 の所へ、まわりのどこへでも走る。着いたら、すぐ撃つ構え
// 溜める音（charge・inhale）は、クライアントが印を見て鳴らす（公式のリソースパックの animation_controllers/breeze）。前は印が 43 で、構えも
// 跳ぶ格好も見えず、音はサーバーが鳴らしていた。跳ぶのは、4〜8 の間にいる限り 2 秒に 1 回のくじだけだった

/// 跳ぶのを溜めている・撃っている・跳んでいる・着いた tick・歩いている（x.st。x.until = 始めた時、x.spot = 行き先）
const BZ_LEAP: u8 = 1;
const BZ_SHOT: u8 = 2;
const BZ_FLY: u8 = 3;
const BZ_LAND: u8 = 4;
const BZ_WALK: u8 = 5;

/// 地面を滑っている（土ぼこりの絵）
const F_MOVING: u32 = 34;

/// 跳んでいる間の横の速さの割合（1 = 空気の抵抗なし。横は着くまで変わらず、縦は 1 tick に 0.08 ずつ。着いた次の tick だけ 0.91）
pub(super) fn breeze_drag(m: &Mob) -> Option<f32> {
    match (m.def().special, m.ai.x.st) {
        (Special::Breeze, BZ_FLY) => Some(1.0),
        (Special::Breeze, BZ_LAND) => Some(0.91),
        _ => None,
    }
}

/// 跳んで着く所: 相手の後ろ。相手の見ている向きの反対から左右へ、標準偏差 45 度のばらつき（Java の BreezeUtil.randomPointBehindTarget と同じ形）。
/// 相手からの距離は、21 回の跳びの速さから戻すと 1.8〜3.7 だった（breeze.json の landing_distance_from_target は 4〜8。式の違いは分かっていない）。
/// 頭の上 4 マスが空いていて、着く所かその 4 上が見えている時だけ
fn breeze_landing(m: &Mob, c: &mut Ctx, p: &PlayerView) -> Option<[f32; 3]> {
    let foot = [m.pos[0].floor() as i32, (m.pos[1] + 0.01).floor() as i32, m.pos[2].floor() as i32];
    if (1..=4).any(|k| !c.t.boxes(c.sh, [foot[0], foot[1] + k, foot[2]]).is_empty()) {
        return None;
    }
    let a = (p.yaw + 180.0 + super::aim::gauss(c.rng) * 45.0).to_radians();
    let r = 1.75 + c.rng.f32() * 2.0;
    let at = [p.feet[0] - a.sin() * r, p.feet[1], p.feet[2] + a.cos() * r];
    // 高さは、10 までの上下でいちばん近い床（snap_to_surface_block_range）
    let q = [at[0].floor() as i32, (at[1] + 0.01).floor() as i32, at[2].floor() as i32];
    let y = (0..=10).find_map(|k| [q[1] - k, q[1] + k].into_iter().find_map(|y| super::path::spot(c.t, c.sh, [q[0], y, q[2]], 2, false).map(|f| y as f32 + f)))?;
    let eye = m.eye();
    (ai::sees(c, eye, [at[0], y + 0.5, at[2]]) || ai::sees(c, eye, [at[0], y + 4.5, at[2]])).then_some([at[0], y, at[2]])
}

/// そこへ跳ぶ速さ: 角度は 5 つからくじで選び、届くのに 1.4 を超える角度は選び直す（breeze.json の jump_angles・max_jump_velocity。21 回とも、
/// この 5 つのどれかの角度だった）。重さ 0.08・空気の抵抗なし
fn breeze_leap(from: [f32; 3], to: [f32; 3], rng: &mut Rng) -> Option<[f32; 3]> {
    let (dx, dy, dz) = (to[0] - from[0], to[1] - from[1], to[2] - from[2]);
    let d = dx.hypot(dz).max(0.01);
    let mut angles = [40.0f32, 55.0, 60.0, 75.0, 80.0];
    for i in (1..angles.len()).rev() {
        angles.swap(i, rng.below(i as i32 + 1) as usize);
    }
    angles.into_iter().find_map(|a| {
        let (s, k) = a.to_radians().sin_cos();
        let q = 2.0 * k * (d * s - dy * k);
        let v = if q > 0.0 { (d * d * 0.08 / q).sqrt() } else { f32::MAX };
        (v <= 1.4).then(|| [dx / d * v * k, v * s, dz / d * v * k])
    })
}

fn breeze(m: &mut Mob, c: &mut Ctx) -> bool {
    let age = m.age;
    // 前の tick に 0.032 より動いていれば「滑っている」
    let went = (m.pos[0] - m.ai.x.was[0]).hypot(m.pos[2] - m.ai.x.was[2]);
    m.ai.x.was = m.pos;
    set_flag(m, F_MOVING, went * went > 0.001);
    if m.ai.x.st == BZ_FLY {
        m.ai.goal = None;
        m.ai.path.clear();
        m.ai.look_at = m.ai.target.and_then(|id| c.players.iter().find(|p| p.id == id)).map(|p| p.eye);
        let wet = m.vel[1] <= 0.0 && super::physics::in_water(c.t, c.sh, m.pos, m.size().1);
        if m.on_ground || wet || age >= m.ai.x.until + 200 {
            m.ai.x.st = BZ_LAND;
            set_flag(m, F_JUMP_GOAL, false);
            // 次に跳べるのは 10 tick 後（2 秒以内に傷ついていれば 2 tick 後）
            m.ai.x.cd2 = age + if m.immune_until > 0 && age < m.immune_until + 30 { 2 } else { 10 };
        }
        return true;
    }
    if m.ai.x.st == BZ_LAND {
        m.ai.x.st = 0;
    }
    if m.ai.target.is_none() && (c.tick + m.rid) % 10 == 0 {
        if let Some(p) = ai::find_player(m, c, 24.0, true) {
            m.ai.target = Some(p.id);
        }
    }
    let target = m.ai.target.and_then(|id| c.players.iter().find(|p| p.id == id && p.targetable)).cloned();
    let Some(p) = target.filter(|p| ai::dist2(p.feet, m.pos) <= 24.0 * 24.0) else {
        m.ai.target = None;
        if m.ai.x.st != 0 {
            m.ai.x.st = 0;
            m.ai.goal = None;
            m.ai.path.clear();
            set_flag(m, super::look::F_AIMING, false);
            set_flag(m, F_JUMP_GOAL, false);
        }
        ai::idle_walk(m, c, 1.0);
        return true;
    };
    m.ai.look_at = Some(p.eye);
    let t = age.saturating_sub(m.ai.x.until);
    match m.ai.x.st {
        BZ_SHOT => {
            m.ai.goal = None;
            m.ai.path.clear();
            if t == 15 {
                c.actions.push(Action::New { mob: m.rid, act: Act::Wind(ai::chest(&p)) });
            }
            if t < 19 {
                return true;
            }
            m.ai.x.st = 0;
            m.ai.x.cd = age + 10;
            set_flag(m, super::look::F_AIMING, false);
        }
        BZ_LEAP => {
            m.ai.goal = None;
            m.ai.path.clear();
            if t < 10 {
                return true;
            }
            if let Some(v) = m.ai.x.spot.filter(|_| m.on_ground || super::physics::in_water(c.t, c.sh, m.pos, m.size().1)).and_then(|to| breeze_leap(m.pos, to, c.rng)) {
                c.actions.push(Action::Noise { mob: m.rid, name: "jump", at: m.pos, named: true });
                m.vel = v;
                // 跳んだ tick だけ、0.265 余分に上がる（21 回とも 0.24〜0.27）
                m.pos[1] += 0.265;
                m.on_ground = false;
                m.ai.x.st = BZ_FLY;
                m.ai.x.until = age;
                return true;
            }
            m.ai.x.st = 0;
            m.ai.x.cd2 = age + 10;
            set_flag(m, F_JUMP_GOAL, false);
        }
        BZ_WALK => {
            let to = m.ai.x.spot.unwrap_or(m.pos);
            let routed = m.ai.path_goal == Some(super::path::node_of(to, super::path::wide_of(super::body_box(m).0)));
            let left = (to[0] - m.pos[0]).hypot(to[2] - m.pos[2]);
            if left > 0.45 && !(routed && m.ai.path.is_empty()) && t < 200 {
                if routed {
                    m.ai.goal = Some((to, 1.2));
                } else {
                    ai::go_to(m, c, to, 1.2);
                }
                return true;
            }
            m.ai.x.st = 0;
            m.ai.goal = None;
            m.ai.path.clear();
        }
        _ => {}
    }
    let dist = ai::dist2(p.feet, m.pos).sqrt();
    if dist <= 16.0 && m.ai.x.cd <= age {
        if ai::sees(c, m.eye(), p.eye) {
            m.ai.goal = None;
            m.ai.path.clear();
            m.ai.x.st = BZ_SHOT;
            m.ai.x.until = age;
            set_flag(m, super::look::F_AIMING, true);
            return true;
        }
        m.ai.x.cd = age + 5;
    }
    if !m.on_ground && !super::physics::in_water(c.t, c.sh, m.pos, m.size().1) {
        return true;
    }
    if (4.0..=20.0).contains(&dist) && m.ai.x.cd2 <= age && m.mount.is_none() {
        if let Some(to) = breeze_landing(m, c, &p) {
            m.ai.goal = None;
            m.ai.path.clear();
            m.ai.x.st = BZ_LEAP;
            m.ai.x.until = age;
            m.ai.x.spot = Some(to);
            set_flag(m, F_JUMP_GOAL, true);
            return true;
        }
        m.ai.x.cd2 = age + 5;
    }
    // 歩き出すのは、構えを下ろしてから 2 tick 後
    if m.on_ground && age + 8 >= m.ai.x.cd {
        let (a, r) = (c.rng.f32() * std::f32::consts::TAU, 4.0 + c.rng.f32() * 4.0);
        let q = [(p.feet[0] + a.cos() * r).floor() as i32, (p.feet[1] + 0.01).floor() as i32, (p.feet[2] + a.sin() * r).floor() as i32];
        let spot = [q[1], q[1] - 1, q[1] + 1].into_iter().find_map(|y| super::path::spot(c.t, c.sh, [q[0], y, q[2]], 2, false).map(|f| y as f32 + f));
        if let Some(y) = spot {
            let to = [q[0] as f32 + 0.5, y, q[2] as f32 + 0.5];
            m.ai.x.st = BZ_WALK;
            m.ai.x.until = age;
            m.ai.x.spot = Some(to);
            ai::go_to(m, c, to, 1.2);
        }
    }
    true
}

/// ミツバチが外で働ける明るさ（8 より暗ければ、巣へ帰り、巣から出ない）。地上の雨の間は 0、ネザーとエンドはいつも昼と同じ（bee.json の
/// shelter_detection: 夜か雨で、地上のバイオームの時だけ帰る）。前は、昼の雨で帰らず、巣からも出てきて、ネザーでも夜は帰っていた
fn bee_light(shared: &Shared, dim: i32, sky: i32) -> i32 {
    match dim {
        0 if shared.ws.weather.lock().map(|w| w.rain).unwrap_or(false) => 0,
        0 => sky,
        _ => 15,
    }
}

fn bee(m: &mut Mob, c: &mut Ctx) -> bool {
    let age = m.age;
    // 刺したあと: 逃げ回って死ぬ
    let stung = m.ai.x.st == 9;
    if stung && age >= m.ai.x.until {
        c.actions.push(Action::New { mob: m.rid, act: Act::Hurt(100.0) });
    }
    // 水に入ったら、行き先を捨てて体が水から出るまで上がる。息が 0 なので、浮いて目が沈んだままだと溺れる
    // （BDS 1.26.70.3・12/23 bp/KaroRgE: 深さ 4 の水に 48 匹で死んだのは 0。KDS は 24 匹中 11 匹が水面下で止まって溺れていた）
    if super::physics::in_water(c.t, c.sh, m.pos, m.size().1) {
        m.ai.goal = None;
        m.ai.path.clear();
        m.vel[1] = m.vel[1].max(0.15);
        return true;
    }
    if stung {
        return false;
    }
    if let Some(p) = m.ai.target.and_then(|id| c.players.iter().find(|p| p.id == id && p.targetable)).cloned() {
        let before = m.ai.attack_cd;
        ai::chase_and_hit(m, c, &p);
        if before == 0 && m.ai.attack_cd > 0 {
            c.actions.push(Action::New { mob: m.rid, act: Act::Sting(p.id) });
            m.ai.target = None;
            m.ai.x.st = 9;
            m.ai.x.until = age + c.rng.range(200, 1200) as u64;
        }
        return true;
    }
    if let Some(s) = m.ai.x.spot {
        // 蜜を集める間（st 2）も、花のマスの中で漂う（fly.rs）
        ai::go_to(m, c, s, 1.0);
        return true;
    }
    false
}

/// AI が決めた、ほかを触る動き（do_action から）
#[derive(Clone, Copy, Debug)]
pub enum Act {
    SonicBoom(ConnId),
    Wind([f32; 3]),
    Despawn,
    Sting(ConnId),
    Hurt(f32),
    /// tame.rs: モブを殴る（相手, 傷）・飼い主のそばへ跳ぶ・声
    MobHit(u64, f32),
    ToOwner([f32; 3]),
    /// カエルが跳んだ・着いた（frog_jump）
    FrogJump([f32; 3]),
    FrogLand,
    /// 畑を踏み荒らす・カメの卵を 1 つ割る・踏み終えて全部なくす（crops.rs）
    Trample(P),
    Egg(P),
    EggGone(P),
    /// エヴォーカーが呪文を選ぶ・進める（evoker.rs）
    Spell,
    /// ウィッチが薬を飲む・襲撃の仲間へ投げに行く（witch.rs）
    Drink(super::witch::Sip),
    Aid,
    /// 独自モブ（custom_ai/fight.rs）: 人へ傷（死因・防具で減るか）と吹き飛び（横, 上）。sonic_boom・guardian_attack
    Zap { target: ConnId, dmg: f32, key: &'static str, armour: bool, kb: [f32; 2], fx: bool },
}

#[allow(clippy::too_many_arguments)]
pub fn act(m: &mut Mobs, mob: u64, a: Act, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, difficulty: i32) {
    let _ = &ents;
    match a {
        Act::SonicBoom(target) if super::mobfight::mob_of(target).is_some() => {
            let r = super::mobfight::mob_of(target).unwrap();
            let Some(mb) = m.list.get(&mob) else { return };
            send_to(out, &mb.viewers, &said(mb, "sonic_boom", mb.eye()));
            super::mobfight::strike(m, mob, r, 10.0, "sonic_boom", difficulty, out, rng);
        }
        Act::SonicBoom(target) => {
            let Some(mb) = m.list.get(&mob) else { return };
            let (from, viewers) = (mb.eye(), mb.viewers.clone());
            let Some(s) = sessions.get_mut(&target) else { return };
            let to = s.position;
            // 光線の粒（LevelEvent 2026 = 爆発の煙。道に沿って少し）と音
            for i in 1..=6 {
                let k = i as f32 / 6.0;
                let p = [from[0] + (to[0] - from[0]) * k, from[1] + (to[1] - from[1]) * k, from[2] + (to[2] - from[2]) * k];
                send_to(out, &viewers, &pk::level_event(2026, p, 0));
            }
            send_to(out, &viewers, &mob_sound("sonic_boom", from, "minecraft:warden"));
            let src = crate::game::survival::Source { key: "death.attack.sonicBoom", armour: false, resistance: true, fire: false, attacker: Some("%entity.warden.name".into()) };
            let dealt = super::lend(m, ents, || crate::game::survival::hurt(s, shared, 10.0, src));
            if dealt > 0.0 && !s.dead {
                let (dx, dz) = (to[0] - from[0], to[2] - from[2]);
                let l = (dx * dx + dz * dz).sqrt().max(1e-3);
                let v = [dx / l * 2.5, 0.5, dz / l * 2.5];
                let p = pk::set_actor_motion(s.runtime_id, v, s.client_tick);
                out.broadcast(sessions, &p, None);
            }
            if dbg() {
                eprintln!("ウォーデン: {mob} のソニックブーム → {dealt:.1}");
            }
        }
        Act::Wind(to) => thrown::mob_throw(m, shared, sessions, mob, to, thrown::Kind::WindCharge(true), out, rng),
        Act::Spell => super::evoker::spell(m, mob, shared, sessions, out, rng),
        Act::Drink(sip) => super::witch::drink(m, mob, sip, shared, out),
        Act::Aid => super::witch::aid(m, mob),
        Act::Trample(p) => super::crops::trample(m, mob, p, shared, sessions, out),
        Act::Egg(p) => super::crops::crack(m, mob, p, false, shared, sessions, out),
        Act::EggGone(p) => super::crops::crack(m, mob, p, true, shared, sessions, out),
        Act::Zap { target, dmg, key, armour, kb, fx } => {
            let Some(mb) = m.list.get(&mob) else { return };
            let (from, viewers, name) = (mb.eye(), mb.viewers.clone(), entity_name(&mb.def().id));
            let Some(s) = sessions.get_mut(&target) else { return };
            let to = s.position;
            if fx {
                for i in 1..=6 {
                    let k = i as f32 / 6.0;
                    let p = [from[0] + (to[0] - from[0]) * k, from[1] + (to[1] - from[1]) * k, from[2] + (to[2] - from[2]) * k];
                    send_to(out, &viewers, &pk::level_event(2026, p, 0));
                }
            }
            let src = crate::game::survival::Source { key, armour, resistance: true, fire: false, attacker: Some(name) };
            let dealt = super::lend(m, ents, || crate::game::survival::hurt(s, shared, dmg, src));
            if dealt > 0.0 && !s.dead && kb != [0.0; 2] {
                let (dx, dz) = (to[0] - from[0], to[2] - from[2]);
                let l = (dx * dx + dz * dz).sqrt().max(1e-3);
                let p = pk::set_actor_motion(s.runtime_id, [dx / l * kb[0], kb[1], dz / l * kb[0]], s.client_tick);
                out.broadcast(sessions, &p, None);
            }
        }
        Act::Despawn => m.remove(shared, mob, out),
        Act::Sting(target) if super::mobfight::mob_of(target).is_some() => {
            // ハチの針: モブにも毒（人と同じ長さ）
            let secs = [0, 0, 10, 18][difficulty.clamp(0, 3) as usize];
            if let Some(t) = super::mobfight::mob_of(target).and_then(|r| m.list.get_mut(&r)).filter(|_| secs > 0) {
                t.add_effect(fx::POISON, 0, secs * 20, true, out);
            }
        }
        Act::Sting(target) => {
            let Some(s) = sessions.get_mut(&target) else { return };
            let secs = match difficulty {
                2 => 10,
                3 => 18,
                _ => 0,
            };
            if secs > 0 {
                s.add_effect(fx::POISON, 0, secs * 20, true);
            }
        }
        Act::FrogJump(at) => {
            if let Some(mb) = m.list.get(&mob) {
                send_to(out, &mb.viewers, &said(mb, "jump_to_block", at));
            }
        }
        Act::FrogLand => {
            let Some(mb) = m.list.get(&mob) else { return };
            let p = mb.pos;
            let below = shared
                .world()
                .and_then(|w| w.block_at([p[0].floor() as i32, (p[1] - 0.2).floor() as i32, p[2].floor() as i32], &shared.blocks, shared.air, shared.fallback_block))
                .unwrap_or(shared.air);
            let at = [p[0], p[1] + 0.1, p[2]];
            send_to(out, &mb.viewers, &pk::actor_event(mob, 38, 0));
            send_to(out, &mb.viewers, &said(mb, "fall.small", at));
            send_to(out, &mb.viewers, &super::sound_packet("fall", at, below as i32, "minecraft:frog", false, mob as i64));
        }
        Act::Hurt(x) => {
            if let Some(mb) = m.list.get_mut(&mob) {
                mb.hurt(x, &Hit { player: None, fire: false, from: None, kb: 0.0, cause: "dehydration" }, out);
            }
        }
        Act::MobHit(..) | Act::ToOwner(_) => super::tame::act(m, mob, a, shared, sessions, out, rng, difficulty),
    }
}

/// プレイヤーがモブに触った（ブラシ・アレイに渡す/返してもらう）。片付けたら true。
pub fn interact(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, target: u64, out: &mut Outbox) -> bool {
    let Some(mb) = ents.mobs.list.get(&target) else { return false };
    let sp = mb.def().special;
    let Some(s) = sessions.get(&id) else { return false };
    let held = s.inv.held().cloned();
    let hname = held.as_ref().map(|h| shared.tables.name(h.id).to_string()).unwrap_or_default();
    match sp {
        Special::Armadillo if hname == "minecraft:brush" && !mb.is_baby() => {
            let pos = mb.center();
            let viewers = mb.viewers.clone();
            if let Some(info) = shared.tables.by_name("minecraft:armadillo_scute") {
                let st = Stack { id: info.id, meta: 0, count: 1, block_rid: 0, nbt: None, stack_id: 0 };
                ents.spawn_item(shared, sessions, out, st, pos, [0.0, 0.2, 0.0], 10);
            }
            send_to(out, &viewers, &mob_sound("mob.armadillo.brush", pos, "minecraft:armadillo"));
            // ブラシの耐久 16
            let s = sessions.get_mut(&id).unwrap();
            if s.game_mode != 1 {
                let slot = s.inv.held_slot as usize;
                if let Some(mut h) = held {
                    let max = shared.tables.info(h.id).map(|i| i.durability).unwrap_or(64);
                    let d = crate::game::enchant::damage(&h) + 16;
                    if max > 0 && d >= max {
                        s.inv.set(crate::game::inventory::Inv::Main, slot, None);
                    } else {
                        crate::game::enchant::set_damage(&mut h, d);
                        s.inv.set(crate::game::inventory::Inv::Main, slot, Some(h));
                    }
                    s.resend_slot(slot);
                }
            }
            true
        }
        Special::Allay => {
            let mb = ents.mobs.list.get_mut(&target).unwrap();
            if mb.equipment.is_none() {
                let Some(h) = held else { return false };
                // 渡す（1 つ。クリエイティブは減らない）
                let mut one = h.clone();
                one.count = 1;
                mb.equipment = Some(one);
                mb.ai.x.owner = Some(id);
                send_to(out, &mb.viewers, &crate::game::inventory::mob_equipment(mb.rid, &mb.equipment, 0, 0, &shared.tables));
                send_to(out, &mb.viewers, &said(mb, "item_given", mb.center()));
                let s = sessions.get_mut(&id).unwrap();
                if s.game_mode != 1 {
                    let slot = s.inv.held_slot as usize;
                    let mut h = h;
                    h.count -= 1;
                    s.inv.set(crate::game::inventory::Inv::Main, slot, (h.count > 0).then_some(h));
                    s.resend_slot(slot);
                }
                true
            } else if held.is_none() {
                // 返してもらう（手の物と集めた物）。持ち物へ入り、床には落ちない（BDS 1.26.70.3 12/23: 同じ物の山・空いている枠の順。
                // 前は床に落としていた）。入りきらない分は足もとへ（BDS では測っていない）
                let items: Vec<Stack> = mb.equipment.take().into_iter().chain(mb.ai.x.carry.take()).collect();
                mb.ai.x.owner = None;
                mb.ai.x.spot = None;
                mb.ai.x.prey = None;
                send_to(out, &mb.viewers, &crate::game::inventory::mob_equipment(mb.rid, &None, 0, 0, &shared.tables));
                let s = sessions.get_mut(&id).unwrap();
                for mut st in items {
                    st.stack_id = 0;
                    let (rest, touched) = s.inv.add(st, &shared.tables);
                    for t in touched {
                        s.resend_slot(t);
                    }
                    if let Some(r) = rest {
                        s.events.push(crate::game::session::Event::Drop(vec![r]));
                    }
                }
                s.events.push(crate::game::session::Event::Equipment);
                true
            } else {
                false
            }
        }
        _ => super::tame::interact(ents, sessions, shared, id, target, out),
    }
}

/// 繁殖（life.rs の breed から）: カエルは身ごもる・スニッファーは卵を落とす。子を出さないなら true。
pub fn breed(m: &mut Mobs, shared: &Shared, ents: &mut Entities, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, a: u64) -> bool {
    let Some(x) = m.list.get_mut(&a) else { return false };
    match x.def().special {
        Special::Frog => {
            x.ai.x.flag = true;
            true
        }
        // カメは子を産まず、親の 1 体が身ごもって砂に卵を産む（BDS 1.26.70.3 で子は出なかった）
        _ if x.def().id == "minecraft:turtle" => {
            x.ai.x.flag = true;
            true
        }
        Special::Sniffer => {
            let pos = x.pos;
            send_to(out, &x.viewers, &said(x, "plop", pos));
            if let Some(info) = shared.tables.by_name("minecraft:sniffer_egg") {
                let st = Stack { id: info.id, meta: 0, count: 1, block_rid: shared.blocks.default_of("minecraft:sniffer_egg").map(|b| b.network_hash).unwrap_or(0), nbt: None, stack_id: 0 };
                ents.spawn_item(shared, sessions, out, st, [pos[0], pos[1] + 0.3, pos[2]], [0.0, 0.1, 0.0], 10);
            }
            true
        }
        _ => false,
    }
}

/// オタマジャクシが育った（life.rs の per_tick から）
pub fn grew_up(m: &mut Mob) {
    if m.def().special == Special::Tadpole {
        m.ai.x.flag = true;
    }
    // 小の硫黄キューブが育つと中（variant 2）
    if m.def().special == Special::SulfurCube && m.variant == 1 {
        m.variant = 2;
        m.meta_dirty = true;
    }
}

/// 世界の側の状態（Mobs の中）
#[derive(Default)]
pub struct World {
    pub spots: Spots,
    pub sculk: sculk::Sculk,
    pub trial: trial::Trials,
    pub spawners: super::spawner::Spawners,
    /// ブロックの時計（カエルの卵が孵る・スニッファーの卵が割れる）: (次元, 位置) → tick
    due: HashMap<(i32, P), u64>,
    campfires: super::campfire::Campfires,
    hearts: super::heart::Hearts,
}

/// 毎 tick（mod.rs の tick の終わりのほう）
#[allow(clippy::too_many_arguments)]
pub fn tick(m: &mut Mobs, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, players: &[PlayerView], tick_dist: i32, difficulty: i32, sky: i32) {
    let now = m.tick;
    let mut w = std::mem::take(&mut m.newworld);
    // 目印のブロックの一覧（1 秒に 1 回、近くのチャンク）
    if now % 20 == 2 && shared.world().is_some() {
        let chunks: Vec<(i32, i32, i32)> = players.iter().map(|p| (p.dim, (p.feet[0].floor() as i32) >> 4, (p.feet[2].floor() as i32) >> 4)).collect();
        w.spots.scan(shared, &chunks, tick_dist.min(4));
    }
    let edits = crate::world::watch::vib_take();
    for &(d, p, _, new) in &edits {
        w.spots.changed(d, p, new);
    }
    sculk::tick(m, &w.spots, &mut w.sculk, shared, sessions, out, rng, &edits, difficulty);
    trial::tick(m, &w.spots, &mut w.trial, shared, ents, sessions, out, rng, difficulty);
    super::spawner::tick(m, &w.spots, &mut w.spawners, shared, sessions, out, rng, difficulty, sky);
    super::campfire::tick(&w.spots, &mut w.campfires, shared, ents, sessions, out, rng);
    super::heart::tick(m, &w.spots, &mut w.hearts, shared, sessions, out, rng, &edits, difficulty);
    blocks_tick(m, &mut w, shared, sessions, out, rng, sky);
    super::crops::stomp_tick(m, &w.spots, shared, rng);
    mobs_tick(m, &mut w, shared, ents, sessions, out, rng, sky);
    m.newworld = w;
    super::tame::tick(m, shared, sessions, out);
}

/// ブロックの時計（1 秒に 1 回）: カエルの卵・スニッファーの卵・巣のミツバチ
fn blocks_tick(m: &mut Mobs, w: &mut World, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, sky: i32) {
    let now = m.tick;
    if now % 20 != 5 {
        return;
    }
    let f = fast();
    turtle_lay(m, shared, sessions, out, rng);
    let list: Vec<((i32, P), Kind)> = w.spots.at.iter().filter(|(_, k)| matches!(k, Kind::FrogSpawn | Kind::SnifferEgg | Kind::Hive)).map(|(a, b)| (*a, *b)).collect();
    w.due.retain(|k, _| w.spots.at.contains_key(k));
    for ((d, p), k) in list {
        let _dim = crate::game::dim::enter(d);
        let Some(world) = shared.world() else { continue };
        let Some(rid) = world.block_at(p, &shared.blocks, shared.air, shared.fallback_block) else { continue };
        match k {
            Kind::FrogSpawn => {
                let due = *w.due.entry((d, p)).or_insert_with(|| now + if f { 100 } else { rng.range(3600, 12000) as u64 });
                if now < due {
                    continue;
                }
                w.due.remove(&(d, p));
                put_block(shared, sessions, out, p, shared.air);
                if let Some(def) = tables().find("minecraft:tadpole") {
                    for _ in 0..rng.range(2, 6) {
                        let at = [p[0] as f32 + 0.2 + rng.f32() * 0.6, p[1] as f32 - 0.6, p[2] as f32 + 0.2 + rng.f32() * 0.6];
                        m.spawn(shared, def, at, rng.f32() * 360.0, true);
                    }
                }
                out.broadcast(sessions, &mob_sound("block.frog_spawn.hatch", center(p), "minecraft:tadpole"), None);
            }
            Kind::SnifferEgg => {
                let moss = world.block_at([p[0], p[1] - 1, p[2]], &shared.blocks, shared.air, shared.fallback_block).is_some_and(|r| state::short(&shared.blocks, r) == "moss_block");
                // ランダム tick と同じで randomtickspeed が大きいほど早い（BDS 1.26.70.3 12/22・speed 20: 苔の上 約 200 tick・石の上 約 400 tick で 1 段）
                let rts = crate::game::world_state::rule_int(&shared.body.gamerules, "randomtickspeed", 1).max(0) as u64;
                if rts == 0 {
                    w.due.remove(&(d, p));
                    continue;
                }
                let step = if f { 60 } else if moss { 4000 } else { 8000 };
                let due = *w.due.entry((d, p)).or_insert_with(|| now + (step + rng.range(0, if f { 20 } else { 300 }) as u64) / if f { 1 } else { rts });
                if now < due {
                    continue;
                }
                w.due.remove(&(d, p));
                let next = match state::get_s(&shared.blocks, rid, "cracked_state") {
                    Some("no_cracks") => Some("cracked"),
                    Some("cracked") => Some("max_cracked"),
                    _ => None,
                };
                match next {
                    Some(n) => {
                        put_block(shared, sessions, out, p, state::set(&shared.blocks, rid, &[("cracked_state", V::S(n))]));
                        out.broadcast(sessions, &mob_sound("block.sniffer_egg.crack", center(p), "minecraft:sniffer"), None);
                    }
                    None => {
                        put_block(shared, sessions, out, p, shared.air);
                        if let Some(def) = tables().find("minecraft:sniffer") {
                            let rid = m.spawn(shared, def, [p[0] as f32 + 0.5, p[1] as f32, p[2] as f32 + 0.5], rng.f32() * 360.0, true);
                            if let Some(b) = m.list.get_mut(&rid) {
                                b.baby_ticks = b.def().baby.as_ref().map(|x| x.duration).unwrap_or(2400) * 20;
                            }
                        }
                        out.broadcast(sessions, &mob_sound("block.sniffer_egg.hatch", center(p), "minecraft:sniffer"), None);
                    }
                }
            }
            Kind::Hive => {
                // 中のハチはブロックエンティティ（Occupants）に持つ（hive.rs）
                super::hive::tick(m, shared, sessions, out, rng, p, rid, bee_light(shared, d, sky), 20);
            }
            _ => {}
        }
    }
}

/// パンダが恋をする条件: 5 マス以内に竹 8 本
pub fn bamboo_near(shared: &Shared, pos: [f32; 3], dim: i32) -> bool {
    let _dim = crate::game::dim::enter(dim);
    let Some(world) = shared.world() else { return true };
    let c = [pos[0].floor() as i32, pos[1].floor() as i32, pos[2].floor() as i32];
    let mut n = 0;
    for x in -5..=5 {
        for y in -5..=5 {
            for z in -5..=5 {
                if world.block_at([c[0] + x, c[1] + y, c[2] + z], &shared.blocks, shared.air, shared.fallback_block).is_some_and(|r| state::short(&shared.blocks, r) == "bamboo") {
                    n += 1;
                    if n >= 8 {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// 身ごもったカメ（1 秒に 1 回）: 足元が砂なら卵を 1〜4 個産む。違えば 5 秒ごとに近く（横 8・縦 2）の砂へ向かう
/// （turtle.json の lay_egg: search_range 16・search_height 4。生まれた浜へ帰る動きは入れていない）
fn turtle_lay(m: &mut Mobs, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng) {
    let list: Vec<(u64, [f32; 3], i32, bool)> =
        m.list.values().filter(|x| x.ai.x.flag && x.dead.is_none() && x.on_ground && x.def().id == "minecraft:turtle").map(|x| (x.rid, x.pos, x.dim, (x.age / 20 + x.rid) % 5 == 0)).collect();
    for (rid, pos, dim, scan) in list {
        let _dim = crate::game::dim::enter(dim);
        let Some(world) = shared.world() else { continue };
        let at = |p: P| world.block_at(p, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
        let ok = |p: P| at(p) == shared.air && matches!(state::short(&shared.blocks, at([p[0], p[1] - 1, p[2]])), "sand" | "red_sand");
        let c = [pos[0].floor() as i32, (pos[1] + 0.1).floor() as i32, pos[2].floor() as i32];
        if ok(c) {
            let n = ["one_egg", "two_egg", "three_egg", "four_egg"][rng.range(0, 3) as usize];
            if let Some(b) = shared.blocks.default_of("minecraft:turtle_egg") {
                put_block(shared, sessions, out, c, state::set(&shared.blocks, b.network_hash, &[("turtle_egg_count", V::S(n))]));
                out.broadcast(sessions, &mob_sound("lay_egg", pos, "minecraft:turtle"), None);
            }
            if let Some(x) = m.list.get_mut(&rid) {
                x.ai.x.flag = false;
            }
        } else if scan {
            let mut best: Option<(i32, P)> = None;
            for x in -8..=8 {
                for z in -8..=8 {
                    let d = x * x + z * z;
                    if best.is_some_and(|b| b.0 <= d) {
                        continue;
                    }
                    for y in -2..=2 {
                        let p = [c[0] + x, c[1] + y, c[2] + z];
                        if ok(p) {
                            best = Some((d, p));
                            break;
                        }
                    }
                }
            }
            if let (Some((_, p)), Some(x)) = (best, m.list.get_mut(&rid)) {
                x.ai.goal = Some(([p[0] as f32 + 0.5, p[1] as f32, p[2] as f32 + 0.5], 1.0));
            }
        }
    }
}

pub(super) fn put_block(shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, p: P, rid: u32) {
    let Some(w) = shared.world() else { return };
    if w.set_block(p, rid, &shared.blocks, shared.air, shared.fallback_block) {
        out.broadcast(sessions, &pk::update_block(p, rid), None);
    }
}

fn center(p: P) -> [f32; 3] {
    [p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5]
}

fn d2(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum()
}

/// 振る舞いを持つモブの、ほかのモブ・物・ブロックを見る所（種類ごとに間引く）
#[allow(clippy::too_many_arguments)]
fn mobs_tick(m: &mut Mobs, w: &mut World, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, sky: i32) {
    let now = m.tick;
    let list: Vec<(u64, Special)> = m.list.values().filter(|x| x.dead.is_none() && x.def().special != Special::None).map(|x| (x.rid, x.def().special)).collect();
    for (rid, sp) in list {
        let Some(mb) = m.list.get(&rid) else { continue };
        let dim = mb.dim;
        let _dim = crate::game::dim::enter(dim);
        if sp == Special::Bee {
            super::crops::pollinate(m, rid, shared, sessions, out, rng);
        }
        let Some(mb) = m.list.get(&rid) else { continue };
        match sp {
            Special::Frog if (now + rid) % 10 == 0 => frog_tick(m, rid, shared, sessions, out, rng),
            Special::Wither => super::wither::tick_one(m, rid, shared, ents, sessions, out, rng, shared.body.difficulty()),
            Special::Guardian => super::guardian::tick_one(m, rid, shared, sessions, out, rng, shared.body.difficulty()),
            Special::Tadpole => {
                if mb.ai.x.flag {
                    let (pos, yaw, persistent, name) = (mb.pos, mb.yaw, mb.persistent, mb.name.clone());
                    m.remove(shared, rid, out);
                    if let Some(def) = tables().find("minecraft:frog") {
                        let f = m.spawn(shared, def, pos, yaw, persistent);
                        if let Some(fm) = m.list.get_mut(&f) {
                            fm.name = name;
                        }
                        out.broadcast(sessions, &mob_sound("convert_to_frog", pos, "minecraft:tadpole"), None);
                    }
                }
            }
            Special::Armadillo if (now + rid) % 4 == 0 => {
                let (pos, last) = (mb.pos, mb.last_player_hit.filter(|h| mb.age < h.1 + 400).map(|h| h.0)); // 殴った人は 20 秒脅威のまま（BDS 1.26.70.3 12/23: 殴られて 406 tick でゆるめ始める。前は 5 秒）
                let near = |a: [f32; 3]| ((a[0] - pos[0]).powi(2) + (a[2] - pos[2]).powi(2)) <= 49.0 && (a[1] - pos[1]).abs() <= 2.0;
                let threat = sessions.values().any(|s| {
                    s.state == State::InGame && s.dim == dim && !s.dead && s.game_mode != 6 && near([s.position[0], s.position[1] - 1.62, s.position[2]]) && (s.body.sprinting || s.body.riding.is_some() || last.is_some_and(|l| sessions.get(&l).is_some_and(|x| std::ptr::eq(x, s))))
                }) || m.list.values().any(|o| o.dim == dim && o.dead.is_none() && o.def().undead && near(o.pos));
                let mb = m.list.get_mut(&rid).unwrap();
                if mb.fire_ticks > 0 || mb.ai.panic_until > mb.age {
                    armadillo_run(mb);
                } else if threat {
                    mb.ai.x.calm = mb.age;
                    armadillo_peek(mb, rng);
                    if mb.ai.x.st == 0 {
                        roll(mb, true);
                        send_to(out, &mb.viewers, &said(mb, "mob.armadillo.roll", pos));
                    }
                } else if mb.ai.x.st != 0 && mb.age < mb.ai.x.calm + 86 {
                    // 6 tick でゆるみ・58 でほどけ始め・87 でほどける（BDS 1.26.70.3 12/23 に armadillo_state を毎 tick 読んだ）
                    let k = mb.age - mb.ai.x.calm;
                    let p = if k >= 57 { 4 } else if k >= 5 { 3 } else { 1 };
                    if mb.ai.x.prop != p {
                        mb.ai.x.prop = p;
                        mb.meta_dirty = true;
                    }
                } else if mb.ai.x.st != 0 {
                    roll(mb, false);
                    send_to(out, &mb.viewers, &said(mb, "mob.armadillo.unroll", pos));
                }
            }
            Special::Allay if (now + rid) % 5 == 0 => allay_tick(m, rid, shared, ents, sessions, out),
            Special::Sniffer if (now + rid) % 10 == 0 => sniffer_tick(m, rid, shared, ents, sessions, out, rng),
            Special::Bee if (now + rid) % 10 == 0 => bee_tick(m, w, rid, shared, out, rng, sky),
            Special::Camel | Special::CamelHusk if mb.ai.x.hi >> (F_DASH_TIMEOUT - 64) & 1 != 0 && mb.age >= mb.ai.x.cd => {
                // ダッシュの待ちが終わった
                let mb = m.list.get_mut(&rid).unwrap();
                set_flag(mb, F_DASH_TIMEOUT, false);
            }
            Special::Warden | Special::Breeze | Special::Frog | Special::Armadillo | Special::Allay | Special::Camel | Special::Sniffer | Special::Bee => {}
            Special::Creaking => {
                super::heart::creaking(m, &w.spots, &mut w.hearts, rid, shared, out);
                super::tame::tick_one(m, rid, shared, ents, sessions, out, rng, sky);
            }
            _ => super::tame::tick_one(m, rid, shared, ents, sessions, out, rng, sky),
        }
    }
}

/// 脅威がいる間: 5〜20 秒ごとに 2.5 秒のぞく（armadillo.json の rolled_up_with_threats。BDS 1.26.70.3 12/23: 232〜311 tick 後から 51 tick）
fn armadillo_peek(m: &mut Mob, rng: &mut Rng) {
    if m.ai.x.st == 0 {
        return;
    }
    let p = m.ai.x.prop;
    if p != 1 && p != 2 || m.ai.x.cd == 0 {
        m.ai.x.prop = 1;
        m.ai.x.cd = m.age + rng.range(100, 400) as u64;
    } else if m.age >= m.ai.x.cd {
        m.ai.x.prop = 3 - p;
        m.ai.x.cd = m.age + if p == 1 { 50 } else { rng.range(100, 400) as u64 };
    }
    if m.ai.x.prop != p {
        m.meta_dirty = true;
    }
}

/// 火・相手のいない傷: 丸まりをほどいて 3 秒走って逃げる（armadillo.json の panic は ignore_mob_damage。rolled_up の environment_sensor の
/// on_fire・is_panicking → unroll。BDS 1.26.70.3 12/23: 火の傷の次の tick にほどけ、60 tick 走り、脅威がいればまた丸まる。前は丸まったまま焼けた）
fn armadillo_run(m: &mut Mob) {
    if m.ai.panic_until <= m.age {
        m.ai.panic_until = m.age + 60;
    }
    if m.ai.x.st != 0 {
        roll(m, false);
    }
}

const ARMADILLO_STATES: [&str; 5] = ["unrolled", "rolled_up", "rolled_up_peeking", "rolled_up_relaxing", "rolled_up_unrolling"];

/// アルマジロの丸まりを書く（vanilla の armadillo.json の property。独自モブの properties と同じ形）。
/// 前は書かず、チャンクを読み直すたびにほどけた状態で始まって、サボテンの傷を 1 ずつ受けて倒れた（12/22 #1545。
/// BDS 1.26.70.3: 離れて戻っても丸まったままで、体力は減らない）
pub(super) fn save(m: &Mob, c: &mut Compound) {
    match m.def().special {
        Special::Armadillo => {}
        Special::Creaking => return super::heart::save(m, c),
        Special::HappyGhast => return super::fly::save(m, c),
        _ => return super::farm::save(m, c),
    }
    let mut p = Compound::new();
    p.insert("minecraft:armadillo_state", Value::String(ARMADILLO_STATES[(m.ai.x.prop.clamp(0, 4)) as usize].into()));
    c.insert("properties", Value::Compound(p));
}

pub(super) fn load(m: &mut Mob, c: &Compound) {
    match m.def().special {
        Special::Armadillo => {}
        Special::Creaking => return super::heart::load(m, c),
        Special::HappyGhast => return super::fly::load(m, c),
        _ => return super::farm::load(m, c),
    }
    let Some(Value::Compound(p)) = c.get("properties") else { return };
    if let Some(Value::String(s)) = p.get("minecraft:armadillo_state") {
        if s != "unrolled" {
            roll(m, true);
            m.ai.x.calm = m.age;
        }
    }
}

/// アルマジロなら今の armadillo_state
pub(crate) fn armadillo_state(m: &Mob) -> Option<&'static str> {
    (m.def().special == Special::Armadillo).then(|| ARMADILLO_STATES[m.ai.x.prop.clamp(0, 4) as usize])
}

fn roll(m: &mut Mob, on: bool) {
    m.ai.x.st = on as u8;
    m.ai.x.cd = 0;
    m.ai.x.prop = on as i32; // armadillo_state: 0 unrolled・1 rolled_up
    set_flag(m, super::more::F_ROT_BLOCKED, on);
    m.ai.goal = None;
    m.meta_dirty = true;
}

fn frog_tick(m: &mut Mobs, rid: u64, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng) {
    let mb = &m.list[&rid];
    let (pos, dim, variant) = (mb.pos, mb.dim, mb.variant);
    // 身ごもっていれば、10 以内の水面（上が空気）にカエルの卵
    if mb.ai.x.flag {
        let Some(world) = shared.world() else { return };
        let spawn_rid = shared.blocks.default_of("minecraft:frog_spawn").map(|b| b.network_hash);
        for _ in 0..12 {
            let p = [pos[0].floor() as i32 + rng.range(-10, 10), pos[1].floor() as i32 + rng.range(-3, 1), pos[2].floor() as i32 + rng.range(-10, 10)];
            let b = world.block_at(p, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
            let above = world.block_at([p[0], p[1] + 1, p[2]], &shared.blocks, shared.air, shared.fallback_block).unwrap_or(0);
            if state::short(&shared.blocks, b) == "water" && above == shared.air {
                if let Some(r) = spawn_rid {
                    // karo.blockChange（Mob。source はカエル）: 止められたら産まない
                    let q = [p[0], p[1] + 1, p[2]];
                    let src = m.list.get(&rid).map(crate::script::kevents_blocks::mob_src);
                    if crate::script::kevents_blocks::guard(shared, dim, q, r, crate::script::kevents_blocks::MOB, &|| src.clone().unwrap_or_default(), || true).is_none() {
                        break;
                    }
                    put_block(shared, sessions, out, q, r);
                    out.broadcast(sessions, &mob_sound("lay_spawn", center(p), "minecraft:frog"), None);
                    m.list.get_mut(&rid).unwrap().ai.x.flag = false;
                }
                break;
            }
        }
    }
    let mb = &m.list[&rid];
    // 獲物（スライム・マグマキューブ。見える 16 以内）
    let prey = mb.ai.x.prey.and_then(|p| m.list.get(&p)).filter(|p| p.dead.is_none()).map(|p| (p.rid, p.pos));
    let prey = prey.or_else(|| {
        m.list
            .values()
            .filter(|o| o.dim == dim && o.dead.is_none() && matches!(o.def().id.as_str(), "minecraft:slime" | "minecraft:magma_cube") && o.variant <= 1 && d2(o.pos, pos) < 16.0 * 16.0)
            .min_by(|a, b| d2(a.pos, pos).total_cmp(&d2(b.pos, pos)))
            .map(|o| (o.rid, o.pos))
    });
    let mb = m.list.get_mut(&rid).unwrap();
    let Some((pr, ppos)) = prey else {
        mb.ai.x.prey = None;
        mb.ai.x.spot = None;
        return;
    };
    mb.ai.x.prey = Some(pr);
    mb.ai.x.spot = Some(ppos);
    if d2(ppos, pos) > 1.75 * 1.75 + 1.0 {
        return;
    }
    // 食べる（舌・ドロップは frog.json の条件: 食べた種類と自分の種類）
    mb.ai.x.prey = None;
    mb.ai.x.spot = None;
    mb.ai.goal = None;
    let viewers = mb.viewers.clone();
    send_to(out, &viewers, &mob_sound("tongue", pos, "minecraft:frog"));
    let eaten = m.list.get(&pr).map(|x| x.def().id.clone()).unwrap_or_default();
    m.remove(shared, pr, out);
    if let Some(item) = frog_drop(&eaten, variant) {
        if let Some(info) = shared.tables.by_name(item) {
            let block_rid = shared.tables.item_block(item, 0);
            let st = Stack { id: info.id, meta: 0, count: 1, block_rid, nbt: None, stack_id: 0 };
            pending_items().push((dim, st, ppos));
        }
    }
    if dbg() {
        eprintln!("カエル: {rid}（種類 {variant}）が {eaten} を食べた");
    }
}

/// 落とす物を mobs_tick の外で出す（frog_tick は ents を持たない）
static PENDING: std::sync::Mutex<Vec<(i32, Stack, [f32; 3])>> = std::sync::Mutex::new(Vec::new());
pub(super) fn pending_items() -> std::sync::MutexGuard<'static, Vec<(i32, Stack, [f32; 3])>> {
    PENDING.lock().unwrap()
}

/// loot_tables/entities/frog.json を読む（entity_killed と has_variant の条件）
fn frog_drop(eaten: &str, variant: i32) -> Option<&'static str> {
    static T: std::sync::OnceLock<Vec<(String, Option<i32>, String)>> = std::sync::OnceLock::new();
    let t = T.get_or_init(|| {
        let j: serde_json::Value = serde_json::from_str(include_str!("../../../data/vanilla/1.26.66/bp/loot_tables/entities/frog.json")).unwrap_or_default();
        let mut v = vec![];
        for p in j["pools"].as_array().into_iter().flatten() {
            let mut kill = String::new();
            let mut var = None;
            for c in p["conditions"].as_array().into_iter().flatten() {
                match c["condition"].as_str() {
                    Some("entity_killed") => kill = c["entity_type"].as_str().unwrap_or("").to_string(),
                    Some("has_variant") => var = c["value"].as_i64().map(|x| x as i32),
                    _ => {}
                }
            }
            if let Some(n) = p["entries"][0]["name"].as_str() {
                v.push((kill, var, n.to_string()));
            }
        }
        v
    });
    t.iter().find(|(k, var, _)| k == eaten && var.is_none_or(|x| x == variant)).map(|x| x.2.as_str())
}

/// アレイが、向かっていた所を忘れてそこで漂う
fn forget_spot(m: &mut Mob) {
    if m.ai.x.spot.take().is_some() {
        m.ai.goal = None;
        m.ai.path.clear();
    }
}

fn allay_tick(m: &mut Mobs, rid: u64, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox) {
    let mb = &m.list[&rid];
    let Some(want) = mb.equipment.clone() else { return };
    let (pos, dim, age) = (mb.pos, mb.dim, mb.age);
    let owner = mb.ai.x.owner.and_then(|o| sessions.get(&o)).filter(|s| s.state == State::InGame && s.dim == dim && !s.dead).map(|s| [s.position[0], s.position[1] - 1.0, s.position[2]]);
    let note = mb.ai.x.home.filter(|_| age < mb.ai.x.cd2).map(|p| [p[0] as f32 + 0.5, p[1] as f32 + 1.0, p[2] as f32 + 0.5]);
    let carried = mb.ai.x.carry.as_ref().map(|c| c.count as i32).unwrap_or(0);
    let max = shared.tables.info(want.id).map(|i| i.max_count as i32).unwrap_or(64).max(1);
    // 拾う物を探す（32 以内・同じ物・拾える）。投げたあと 3 秒は拾わない
    let target_item = if carried < max && age >= mb.ai.x.cd {
        ents.items
            .values()
            .filter(|it| it.dim == dim && it.stack.id == want.id && it.stack.meta == want.meta && it.pickup_delay == 0 && d2(it.pos, pos) < 32.0 * 32.0)
            .min_by(|a, b| d2(a.pos, pos).total_cmp(&d2(b.pos, pos)))
            .map(|it| (it.rid, it.pos))
    } else {
        None
    };
    let mb = m.list.get_mut(&rid).unwrap();
    if let Some((irid, ipos)) = target_item {
        if d2(ipos, pos) < 2.2 * 2.2 {
            // 拾う
            if let Some(it) = ents.items.remove(&irid) {
                crate::script::events::owner_gone(irid);
                let take = (it.stack.count as i32).min(max - carried);
                let mut c = mb.ai.x.carry.take().unwrap_or_else(|| Stack { count: 0, ..it.stack.clone() });
                c.count = (c.count as i32 + take) as u8;
                mb.ai.x.carry = Some(c);
                out.broadcast(sessions, &crate::game::entities::take_item_actor(irid, rid), None);
                out.broadcast(sessions, &pk::remove_actor(irid as i64), None);
                if (it.stack.count as i32) > take {
                    let mut rest = it.stack.clone();
                    rest.count = (it.stack.count as i32 - take) as u8;
                    ents.spawn_item(shared, sessions, out, rest, it.pos, [0.0; 3], 0);
                }
            }
            forget_spot(mb);
        } else {
            mb.ai.x.spot = Some(ipos);
            mb.ai.x.fly.haste = 6.0; // pickup_items
        }
        return;
    }
    // 届ける（音符ブロックが先）
    let dest = note.or(owner);
    let Some(to) = dest else {
        forget_spot(mb);
        return;
    };
    // go_and_give_items_to_noteblock・go_and_give_items_to_owner・stay_near_noteblock・follow_owner
    mb.ai.x.fly.haste = 8.0;
    if mb.ai.x.carry.is_some() {
        if d2(to, pos) < 3.0 * 3.0 {
            let st = mb.ai.x.carry.take().unwrap();
            forget_spot(mb);
            mb.ai.x.cd = age + 60;
            let viewers = mb.viewers.clone();
            send_to(out, &viewers, &mob_sound("item_thrown", pos, "minecraft:allay"));
            let (dx, dz) = (to[0] - pos[0], to[2] - pos[2]);
            let l = (dx * dx + dz * dz).sqrt().max(0.1);
            ents.spawn_item(shared, sessions, out, st, [pos[0], pos[1] + 0.3, pos[2]], [dx / l * 0.2, 0.2, dz / l * 0.2], 10);
            if dbg() {
                eprintln!("アレイ: {rid} が物を届けた");
            }
        } else {
            mb.ai.x.spot = Some(to);
        }
    } else if d2(to, pos) < 4.0 * 4.0 {
        forget_spot(mb);
    } else if d2(to, pos) > 16.0 * 16.0 || mb.ai.x.spot.is_some() {
        // 16 より離れたら、4 まで寄る
        mb.ai.x.spot = Some(to);
    }
}

const DIG_BLOCKS: [&str; 9] = ["dirt", "coarse_dirt", "grass_block", "podzol", "dirt_with_roots", "moss_block", "pale_moss_block", "mud", "muddy_mangrove_roots"];

fn sniffer_tick(m: &mut Mobs, rid: u64, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng) {
    let mb = &m.list[&rid];
    if mb.is_baby() || mb.ai.panic_until > mb.age || mb.ai.tempted.is_some() {
        return;
    }
    let (pos, age, st) = (mb.pos, mb.age, mb.ai.x.st);
    match st {
        0 if age >= mb.ai.x.cd => {
            // 嗅ぎ当てる: 20×3 以内の掘れるブロック（上が空気）
            let Some(world) = shared.world() else { return };
            // 20 以内の列を 6 本、上下 3 を見る（掘れるブロックで上が空気）
            let mut found = None;
            'cols: for _ in 0..6 {
                let (x, z) = (pos[0].floor() as i32 + rng.range(-20, 20), pos[2].floor() as i32 + rng.range(-20, 20));
                for dy in -3..=3 {
                    let p = [x, pos[1].floor() as i32 + dy, z];
                    let b = world.block_at(p, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
                    if !DIG_BLOCKS.contains(&state::short(&shared.blocks, b)) {
                        continue;
                    }
                    let above = world.block_at([p[0], p[1] + 1, p[2]], &shared.blocks, shared.air, shared.fallback_block).unwrap_or(0);
                    if above == shared.air {
                        found = Some([p[0] as f32 + 0.5, p[1] as f32 + 1.0, p[2] as f32 + 0.5]);
                        break 'cols;
                    }
                }
            }
            let mb = m.list.get_mut(&rid).unwrap();
            match found {
                Some(s) => {
                    mb.ai.x.st = 1;
                    mb.ai.x.spot = Some(s);
                    mb.ai.x.until = age + 600;
                    set_flag(mb, F_SCENTING, true);
                    set_flag(mb, F_SEARCHING, true);
                    send_to(out, &mb.viewers.clone(), &said(mb, "scenting", pos));
                    if dbg() {
                        eprintln!("スニッファー: {rid} が {:?} を嗅ぎ当てた", s);
                    }
                }
                None => mb.ai.x.cd = age + 100,
            }
        }
        1 => {
            let mb = m.list.get_mut(&rid).unwrap();
            let s = mb.ai.x.spot.unwrap_or(pos);
            if ((s[0] - pos[0]).powi(2) + (s[2] - pos[2]).powi(2)) < 2.0 * 2.0 {
                mb.ai.x.st = 2;
                mb.ai.x.spot = None;
                mb.ai.goal = None;
                mb.ai.x.cd2 = age + 120; // 6 秒で出す
                mb.ai.x.until = age + rng.range(160, 200) as u64;
                set_flag(mb, F_SCENTING, false);
                set_flag(mb, F_SEARCHING, false);
                set_flag(mb, F_DIGGING, true);
            } else if age >= mb.ai.x.until {
                mb.ai.x.st = 0;
                mb.ai.x.spot = None;
                mb.ai.x.cd = age + 200;
                set_flag(mb, F_SCENTING, false);
                set_flag(mb, F_SEARCHING, false);
            }
        }
        2 => {
            if age >= mb.ai.x.cd2 && mb.ai.x.cd2 > 0 {
                let a = mb.yaw.to_radians();
                let at = [pos[0] - a.sin() * 2.25, pos[1] + 0.3, pos[2] + a.cos() * 2.25];
                let ctx = defs::LootCtx { killed_by_player: false, looting: 0, on_fire: false, color: 0, difficulty: shared.body.difficulty(), luck: 0 };
                for st in tables().roll("loot_tables/gameplay/entities/sniffer_seeds.json", &ctx, &shared.tables, rng) {
                    ents.spawn_item(shared, sessions, out, st, at, [0.0, 0.2, 0.0], 10);
                }
                if dbg() {
                    eprintln!("スニッファー: {rid} が掘り出した");
                }
                m.list.get_mut(&rid).unwrap().ai.x.cd2 = 0;
            }
            let mb = m.list.get_mut(&rid).unwrap();
            if age >= mb.ai.x.until {
                mb.ai.x.st = 0;
                mb.ai.x.cd = age + if fast() { 200 } else { rng.range(400, 500) as u64 * 20 };
                set_flag(mb, F_DIGGING, false);
            }
        }
        _ => {}
    }
}

fn bee_tick(m: &mut Mobs, w: &mut World, rid: u64, shared: &Shared, out: &mut Outbox, rng: &mut Rng, sky: i32) {
    let mb = m.list.get_mut(&rid).unwrap();
    let sky = bee_light(shared, mb.dim, sky);
    // 花を探している間だけ羽音がする（look_for_food の ambient.pollinate）。蜜を持った・夜と雨・刺したあとは鳴かない
    let seeking = !mb.ai.x.flag && mb.ai.x.st != 9 && sky >= 8;
    super::ambient::shift(mb, seeking as u16);
    if mb.ai.target.is_some() || mb.ai.x.st == 9 {
        return;
    }
    let (pos, dim, age) = (mb.pos, mb.dim, mb.age);
    // 巣（22 以内）
    let home = mb.ai.x.home.filter(|h| w.spots.at.get(&(dim, *h)) == Some(&Kind::Hive)).or_else(|| {
        w.spots.near(dim, pos, 22.0, &[Kind::Hive]).into_iter().min_by(|a, b| super::spots::dist2(a.0, pos).total_cmp(&super::spots::dist2(b.0, pos))).map(|x| x.0)
    });
    let nectar = mb.ai.x.flag;
    let st = mb.ai.x.st;
    let flowers: &'static [String] = mb.def().breed.as_ref().map(|b| b.items.as_slice()).unwrap_or(&[]);
    let mb = m.list.get_mut(&rid).unwrap();
    mb.ai.x.home = home;
    // 帰る（蜜を持つ・夜・雨）
    if (nectar || sky < 8) && st != 2 {
        if let Some(h) = home {
            let c = [h[0] as f32 + 0.5, h[1] as f32, h[2] as f32 + 0.5];
            mb.ai.x.st = 3;
            mb.ai.x.spot = Some(c);
            if d2(c, pos) < 1.5 * 1.5 {
                // 巣に入る
                // BDS 1.26.70.3 の TicksLeftToStay（蜜なしで入ると 600 から減っていた）
                let stay = if fast() { 100 } else if nectar { 2400 } else { 600 };
                if super::hive::enter(m, shared, rid, h, stay, out) && dbg() {
                    eprintln!("ミツバチ: {rid} が巣 {:?} に入った（蜜 {nectar}）", h);
                }
            }
            return;
        }
    }
    match st {
        0 | 3 if !nectar && age >= mb.ai.x.cd => {
            mb.ai.x.st = 0;
            mb.ai.x.spot = None;
            // 花を探す（6×4 以内をいくつか）
            // 6 以内の列を 8 本、上下（−4〜+2）を見る（move_to_block の search_range 6・search_height 4）
            let t = m.terrain_in(dim);
            'cols: for _ in 0..8 {
                let (x, z) = (pos[0].floor() as i32 + rng.range(-6, 6), pos[2].floor() as i32 + rng.range(-6, 6));
                // 近い高さから。上が空気の花だけ（埋まった花へ行かない）
                for dy in [0, -1, 1, -2, 2, -3, -4] {
                    let p = [x, pos[1].floor() as i32 + dy, z];
                    let b = t.block(shared, p);
                    let n = state::name(&shared.blocks, b);
                    if flowers.iter().any(|f| f == n) && t.block(shared, [p[0], p[1] + 1, p[2]]) == shared.air {
                        let mb = m.list.get_mut(&rid).unwrap();
                        mb.ai.x.st = 1;
                        mb.ai.x.until = 0;
                        mb.ai.x.spot = Some([p[0] as f32 + 0.5, p[1] as f32 + 0.25, p[2] as f32 + 0.5]);
                        if dbg() {
                            eprintln!("ミツバチ: {rid} が花 {n} {:?} へ", p);
                        }
                        break 'cols;
                    }
                }
            }
        }
        1 => {
            let s = mb.ai.x.spot.unwrap_or(pos);
            if (s[0] - pos[0]).powi(2) + (s[2] - pos[2]).powi(2) < 1.2 * 1.2 && (s[1] - pos[1]).abs() < 1.5 {
                mb.ai.x.st = 2;
                mb.ai.x.until = age + if fast() { 40 } else { 400 };
            } else if mb.ai.x.until == 0 {
                mb.ai.x.until = age + 600;
            } else if age >= mb.ai.x.until {
                // 30 秒で着かなければあきらめる
                mb.ai.x.st = 0;
                mb.ai.x.spot = None;
                mb.ai.x.until = 0;
                mb.ai.x.cd = age + 100;
            }
        }
        2 if age >= mb.ai.x.until => {
            mb.ai.x.st = 0;
            mb.ai.x.until = 0;
            mb.ai.x.spot = None;
            mb.ai.x.flag = true;
            mb.ai.x.crops = 0;
            mb.ai.x.prop = 1;
            mb.meta_dirty = true;
        }
        _ => {}
    }
}

/// 落とす物を出す（mod.rs の tick から。frog_tick のぶん）
pub fn flush_items(ents: &mut Entities, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox) {
    let v = std::mem::take(&mut *pending_items());
    for (d, st, at) in v {
        let _dim = crate::game::dim::enter(d);
        ents.spawn_item(shared, sessions, out, st, at, [0.0, 0.2, 0.0], 10);
    }
}

/// 巣・保管庫などに使う（blocks/mod.rs の use_on から）。片付けたら true。
#[allow(clippy::too_many_arguments)]
pub fn use_block(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, p: P, rid: u32, held: Option<&Stack>, slot: Option<u8>, out: &mut Outbox, rng: &mut Rng) -> bool {
    let n = state::short(&shared.blocks, rid);
    match n {
        "beehive" | "bee_nest" => {
            let Some(h) = held else { return false };
            let hn = shared.tables.name(h.id);
            let level = state::get_i(&shared.blocks, rid, "honey_level").unwrap_or(0);
            if level < 5 || !(hn == "minecraft:shears" || hn == "minecraft:glass_bottle") {
                return false;
            }
            let Some(s) = sessions.get(&id) else { return false };
            let dim = s.dim;
            if hn == "minecraft:shears" {
                // BDS 1.26.70.3: ハニカムは 1 つずつ 3 つ・音は block.beehive.shear（位置はブロックの角 + 1）・ハサミの耐久 −1
                if let Some(info) = shared.tables.by_name("minecraft:honeycomb") {
                    for _ in 0..3 {
                        let st = Stack { id: info.id, meta: 0, count: 1, block_rid: 0, nbt: None, stack_id: 0 };
                        let v = [(rng.f32() - 0.5) * 0.2, 0.2, (rng.f32() - 0.5) * 0.2];
                        ents.spawn_item(shared, sessions, out, st, center(p), v, 10);
                    }
                }
                out.broadcast(sessions, &crate::game::blocks::sound_at("block.beehive.shear", [p[0] as f32 + 1.0, p[1] as f32 + 1.0, p[2] as f32 + 1.0], -1), None);
                crate::game::ticking::tool_use::wear(sessions, shared, id, slot, h, out);
            } else if let Some(info) = shared.tables.by_name("minecraft:honey_bottle") {
                let st = Stack { id: info.id, meta: 0, count: 1, block_rid: 0, nbt: None, stack_id: 0 };
                life::use_held(sessions, shared, id, Some(st), out);
                // BDS の音は bucket.fill.water（同じ位置）
                out.broadcast(sessions, &crate::game::blocks::sound_at("bucket.fill.water", [p[0] as f32 + 1.0, p[1] as f32 + 1.0, p[2] as f32 + 1.0], -1), None);
            }
            put_block(shared, sessions, out, p, state::set(&shared.blocks, rid, &[("honey_level", V::I(0))]));
            // 下 5 段に焚き火が無ければ、まわりのミツバチが怒る
            let world = shared.world();
            let smoked = world.is_some_and(|w| (1..=5).any(|dy| w.block_at([p[0], p[1] - dy, p[2]], &shared.blocks, shared.air, shared.fallback_block).is_some_and(|r| state::short(&shared.blocks, r).ends_with("campfire"))));
            if !smoked {
                let c = center(p);
                for mb in ents.mobs.list.values_mut() {
                    if mb.dim == dim && mb.def().special == Special::Bee && mb.ai.x.st != 9 && d2(mb.pos, c) < 8.0 * 8.0 {
                        mb.ai.target = Some(id);
                    }
                }
                // 中にいる子も出てきて怒る（ブロックエンティティの Occupants から。hive.rs）
                super::hive::release_from_block(&mut ents.mobs, shared, p, Some(id), rng);
            }
            true
        }
        "vault" => trial::use_vault(ents, sessions, shared, id, p, rid, held, slot, out, rng),
        _ => false,
    }
}

/// 鳴く（frog.json の behavior.croak: 4.5 秒・10〜20 秒おき・水と溶岩の外だけ。priority 9 で、獲物〔7・8〕・恋・誘いより後、跳ぶ〔10〕・
/// 歩き回る・人を見るより先）。止まって喉をふくらませる（印 101）。音は送られない（BDS 1.26.70.3 12/24 bp/KaroSn1）。前は鳴かなかった
fn frog_croak(m: &mut Mob, c: &mut Ctx) -> bool {
    if m.ai.x.t2 == 0 {
        m.ai.x.t2 = m.age + c.rng.range(200, 400) as u64;
    }
    let on = m.ai.x.t1 != 0;
    if !on && m.age < m.ai.x.t2 {
        return false;
    }
    let free = m.on_ground
        && m.ai.panic_until <= m.age
        && m.ai.tempted.is_none()
        && m.love == 0
        && m.leash.is_none()
        && !super::physics::in_water(c.t, c.sh, m.pos, m.size().1)
        && !super::physics::in_lava(c.t, c.sh, m.pos);
    if on && (!free || m.age >= m.ai.x.t1) {
        m.ai.x.t1 = 0;
        m.ai.x.t2 = m.age + c.rng.range(200, 400) as u64;
        set_flag(m, super::look::F_CROAKING, false);
        return false;
    }
    if !on && free {
        m.ai.x.t1 = m.age + 90;
        set_flag(m, super::look::F_CROAKING, true);
    }
    if m.ai.x.t1 == 0 {
        return false;
    }
    m.ai.goal = None;
    m.ai.path.clear();
    true
}

/// jump_to_block（frog.json: cooldown 5〜7 秒・search_width 8・search_height 4・水には跳ばない・スイレンの葉と大きなドリップリーフを 50% で好む）。
/// BDS 1.26.66 で見たもの: 跳ぶ時に足の位置で jump_to_block の音と FlagsTwo の 103（JumpGoalJump）、およそ 5 ブロックを 1 秒弱で跳び、
/// 着くと ActorEvent 38（GroundDust）・103 を消す・fall.small と fall（extra は下のブロック）。次に跳ぶのは着いてから 7〜9 秒（BDS で 3 回見た間隔に合わせた）
const F_JUMP_GOAL: u32 = 103;

fn frog_jump(m: &mut Mob, c: &mut Ctx) -> bool {
    const JUMPING: u8 = 1;
    if m.ai.x.st == JUMPING {
        if m.on_ground && m.age >= m.ai.x.until {
            m.ai.x.st = 0;
            set_flag(m, F_JUMP_GOAL, false);
            m.ai.x.cd = m.age + 140 + c.rng.next() % 41;
            c.actions.push(Action::New { mob: m.rid, act: Act::FrogLand });
            return false;
        }
        m.ai.goal = None;
        m.ai.path.clear();
        return true;
    }
    if m.ai.x.cd == 0 {
        m.ai.x.cd = m.age + 140 + c.rng.next() % 41;
        return false;
    }
    if m.age < m.ai.x.cd || m.ai.x.t1 != 0 || !m.on_ground || m.ai.x.prey.is_some() || m.leash.is_some() || m.rider.is_some() || m.ai.target.is_some() {
        return false;
    }
    let base = [m.pos[0].floor() as i32, m.pos[1].floor() as i32, m.pos[2].floor() as i32];
    if c.t.is_water(c.sh, base) {
        return false;
    }
    // 行き先を探す（何回か試す）
    let mut plain: Option<[f32; 3]> = None;
    let mut liked: Option<[f32; 3]> = None;
    for _ in 0..16 {
        let (dx, dz) = (c.rng.range(-8, 8), c.rng.range(-8, 8));
        let h2 = dx * dx + dz * dz;
        if !(4..=36).contains(&h2) {
            continue;
        }
        for dy in (-4..=4).rev() {
            let p = [base[0] + dx, base[1] + dy, base[2] + dz];
            let here = c.t.block(c.sh, p);
            let name = state::short(&c.sh.blocks, here);
            if matches!(name, "waterlily" | "big_dripleaf") && c.t.passable(c.sh, [p[0], p[1] + 1, p[2]]) {
                let top = c.t.boxes(c.sh, p).iter().map(|b| b[4]).fold(0.0f32, f32::max);
                liked.get_or_insert([p[0] as f32 + 0.5, p[1] as f32 + top, p[2] as f32 + 0.5]);
                break;
            }
            let below = [p[0], p[1] - 1, p[2]];
            if c.t.passable(c.sh, p) && !c.t.is_water(c.sh, p) && c.t.standable(c.sh, below) && !c.t.is_water(c.sh, below) {
                plain.get_or_insert([p[0] as f32 + 0.5, p[1] as f32, p[2] as f32 + 0.5]);
                break;
            }
        }
        if liked.is_some() {
            break;
        }
    }
    let goal = match (liked, plain) {
        (Some(l), Some(p)) => if c.rng.next() % 2 == 0 { l } else { p },
        (Some(l), None) => l,
        (None, Some(p)) => p,
        (None, None) => {
            m.ai.x.cd = m.age + 20;
            return false;
        }
    };
    // 跳ぶ速さ: 重力 0.08・空気 0.98 で、上がって行き先の高さへ落ちてくるまでの tick を数え、横は 0.91 の抵抗で届く速さ
    let dy = goal[1] - m.pos[1];
    let mut found = None;
    let mut vy0 = 0.75f32;
    while vy0 <= 1.0 && found.is_none() {
        let (mut y, mut v, mut n) = (0.0f32, vy0, 0u32);
        while n < 60 {
            y += v;
            n += 1;
            v = (v - 0.08) * 0.98;
            if v < 0.0 && y <= dy {
                found = Some((vy0, n));
                break;
            }
        }
        vy0 += 0.05;
    }
    let Some((vy, n)) = found else {
        m.ai.x.cd = m.age + 20;
        return false;
    };
    let (hx, hz) = (goal[0] - m.pos[0], goal[2] - m.pos[2]);
    let hd = (hx * hx + hz * hz).sqrt().max(0.01);
    let v0 = (hd * 0.09 / (1.0 - 0.91f32.powi(n as i32))).min(1.0);
    m.vel = [hx / hd * v0, vy, hz / hd * v0];
    m.yaw = (-hx).atan2(hz).to_degrees();
    m.head_yaw = m.yaw;
    m.ai.goal = None;
    m.ai.path.clear();
    m.ai.x.st = JUMPING;
    m.ai.x.until = m.age + 3;
    set_flag(m, F_JUMP_GOAL, true);
    c.actions.push(Action::New { mob: m.rid, act: Act::FrogJump(m.pos) });
    true
}

/// 死因に出す名前（%entity.<名前>.name）
pub fn entity_name(id: &str) -> String {
    format!("%entity.{}.name", id.strip_prefix("minecraft:").unwrap_or(id))
}

#[cfg(test)]
mod breeze_tests {
    use super::*;

    #[test]
    fn leap_lands_on_the_spot() {
        let mut rng = Rng::seeded(7);
        for to in [[6.0f32, 0.0, 3.0], [12.0, 2.0, 0.0], [4.0, -3.0, -4.0], [17.0, 0.0, 0.0]] {
            for _ in 0..30 {
                let v = breeze_leap([0.0; 3], to, &mut rng).unwrap();
                assert!(v[0].hypot(v[1]).hypot(v[2]) <= 1.401, "{v:?}");
                let t = to[0].hypot(to[2]) / v[0].hypot(v[2]);
                let y = v[1] * t - 0.04 * t * t;
                assert!((y - to[1]).abs() < 0.01, "{to:?} {y}");
            }
        }
        // 1.4 では届かない所へは跳ばない
        assert!(breeze_leap([0.0; 3], [30.0, 0.0, 0.0], &mut rng).is_none());
    }
}
