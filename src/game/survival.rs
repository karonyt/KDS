//! サバイバルの体: 空腹・自然回復・ダメージ（奈落・溺れる・溶岩・火・燃える・窒息・サボテン・マグマ・甘いベリー）・
//! 食べる・効果の働き・経験値・ゲームルール・保存。
//! 数値は BDS の behavior_packs/entities/player.json（exhaustion_values・breathable・hurt_on_condition・experience_reward）と
//! dragonfly の player/player.go・player/hunger.go・block/ にそろえる。
//!
//! 軽さ: 毎 tick やるのは入っている人ごとの軽い計算だけ。ブロックは体の周りの数個だけを、動いたときか 1 秒ごとに見る。

use super::effects::{self, Effect, Effects};
use super::players::Outbox;
use super::session::{Event, Session, Shared, State};
use crate::nethernet::server::ConnId;
use crate::proto::nbt::{Compound, Value};
use crate::proto::packets::{self as pk, input};
use std::collections::HashMap;
use std::sync::RwLock;
use std::sync::atomic::{AtomicI32, Ordering};

// ---- ゲームルール（読み取り用の置き場。/gamerule は別の担当が書き込む） ----

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RuleValue {
    Bool(bool),
    Int(i32),
}

/// ゲームルールの値（名前は小文字。BDS の level.dat と同じ）。
pub struct GameRuleValues {
    map: RwLock<HashMap<String, RuleValue>>,
}

/// 体まわりで使うゲームルールと BDS の既定値。
pub const BODY_RULES: [(&str, RuleValue); 9] = [
    ("keepinventory", RuleValue::Bool(false)),
    ("naturalregeneration", RuleValue::Bool(true)),
    ("falldamage", RuleValue::Bool(true)),
    ("firedamage", RuleValue::Bool(true)),
    ("drowningdamage", RuleValue::Bool(true)),
    ("showdeathmessages", RuleValue::Bool(true)),
    ("doimmediaterespawn", RuleValue::Bool(false)),
    ("pvp", RuleValue::Bool(true)),
    // KDS だけのルール: ベッドで眠ったとき、ほかの人へ「〜がベッドで眠っています」を出すか（12/13 運営の要望。BDS には無い）
    ("showbedmessages", RuleValue::Bool(true)),
];

/// KDS だけのゲームルール（BDS に無い。GameRulesChanged で送らない）
pub const KDS_ONLY_RULES: [&str; 1] = ["showbedmessages"];

impl Default for GameRuleValues {
    fn default() -> Self {
        // BDS の全部のルールの既定値（/gamerule の一覧・sendcommandfeedback などのため）に、体の分を重ねる
        let mut m: HashMap<String, RuleValue> = super::world_state::bds_rules().iter().map(|(k, v)| (k.to_ascii_lowercase(), *v)).collect();
        m.extend(BODY_RULES.iter().map(|(k, v)| (k.to_string(), *v)));
        Self { map: RwLock::new(m) }
    }
}

impl GameRuleValues {
    pub fn get(&self, name: &str) -> Option<RuleValue> {
        self.map.read().ok()?.get(&name.to_ascii_lowercase()).copied()
    }
    pub fn bool(&self, name: &str) -> bool {
        match self.get(name) {
            Some(RuleValue::Bool(b)) => b,
            Some(RuleValue::Int(i)) => i != 0,
            None => BODY_RULES.iter().find(|(k, _)| *k == name).is_some_and(|(_, v)| *v == RuleValue::Bool(true)),
        }
    }
    pub fn set(&self, name: &str, v: RuleValue) {
        if let Ok(mut m) = self.map.write() {
            m.insert(name.to_ascii_lowercase(), v);
        }
    }
    pub fn all(&self) -> Vec<(String, RuleValue)> {
        let mut v: Vec<_> = self.map.read().map(|m| m.iter().map(|(k, v)| (k.clone(), *v)).collect()).unwrap_or_default();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v
    }

    /// level.dat の直下にあるゲームルール（小文字の名前の Byte/Int）を読む。
    pub fn load_level_dat(&self, c: &Compound) {
        const KNOWN: [&str; 40] = [
            "commandblockoutput", "commandblocksenabled", "dodaylightcycle", "doentitydrops", "dofiretick", "doimmediaterespawn", "doinsomnia",
            "dolimitedcrafting", "domobloot", "domobspawning", "dotiledrops", "doweathercycle", "drowningdamage", "falldamage", "firedamage",
            "freezedamage", "functioncommandlimit", "keepinventory", "maxcommandchainlength", "mobgriefing", "naturalregeneration",
            "playerssleepingpercentage", "projectilescanbreakblocks", "pvp", "randomtickspeed", "recipesunlock", "respawnblocksexplode",
            "sendcommandfeedback", "showbordereffect", "showcoordinates", "showdaysplayed", "showdeathmessages", "showrecipemessages",
            "showtags", "spawnradius", "tntexplodes", "tntexplosiondropdecay", "locatorbar", "playerwaypoints", "spawnMobs",
        ];
        let mut n = 0;
        for k in KNOWN {
            match c.get(k) {
                Some(Value::Byte(b)) => self.set(k, RuleValue::Bool(*b != 0)),
                Some(Value::Int(i)) => self.set(k, RuleValue::Int(*i)),
                _ => continue,
            }
            n += 1;
        }
        eprintln!("ゲームルール: level.dat から {n} 個（keepinventory={} showdeathmessages={} pvp={}）", self.bool("keepinventory"), self.bool("showdeathmessages"), self.bool("pvp"));
    }

    /// StartGame に入れるゲームルール（BDS と同じく全部・BDS の名前・今の値。12/8 前は空だった）
    pub fn start_rules(&self) -> Vec<crate::proto::packets::GameRule> {
        let cur = self.all();
        super::world_state::bds_rules()
            .iter()
            .map(|(k, d)| {
                let v = cur.iter().find(|(c, _)| c.eq_ignore_ascii_case(k)).map(|(_, v)| *v).unwrap_or(*d);
                crate::proto::packets::GameRule {
                    name: k.as_str(),
                    editable: false,
                    value: match v {
                        RuleValue::Bool(b) => crate::proto::packets::GameRuleValue::Bool(b),
                        RuleValue::Int(i) => crate::proto::packets::GameRuleValue::Int(i as u32),
                    },
                }
            })
            .collect()
    }

    /// GameRulesChanged（クライアントが見るもの: doimmediaterespawn・showcoordinates など全部）。
    /// 名前は BDS の書き方（keepInventory など）で、並びも BDS の入室時と同じ。level.dat に無いものは BDS の既定値。
    /// （前は小文字の名前で送り、その前に BDS の既定値の束を送っていたので、ロビーで BDS と違っていた。12/8）
    pub fn packet(&self) -> Vec<u8> {
        let mine = self.all();
        let mut all: Vec<(String, RuleValue)> = super::world_state::bds_rules()
            .iter()
            .map(|(k, v)| (k.clone(), mine.iter().find(|(m, _)| m.eq_ignore_ascii_case(k)).map(|(_, x)| *x).unwrap_or(*v)))
            .collect();
        for (k, v) in &mine {
            // KDS だけのルールはクライアントへ送らない
            if KDS_ONLY_RULES.contains(&k.as_str()) {
                continue;
            }
            if !all.iter().any(|(a, _)| a.eq_ignore_ascii_case(k)) {
                all.push((super::world_state::rule_canonical(k), *v));
            }
        }
        pk::packet(72, |w| {
            w.varu32(all.len() as u32);
            for (k, v) in &all {
                w.string(k).bool(false);
                match v {
                    RuleValue::Bool(b) => {
                        w.varu32(1).bool(*b);
                    }
                    RuleValue::Int(i) => {
                        w.varu32(2).u32(*i as u32);
                    }
                }
            }
        })
    }
}

// ---- 起動時に作る表 ----

/// 体が触れると何か起きるブロック。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// 水（liquid_depth）
    Water(u8),
    Lava,
    /// 火（ダメージ）
    Fire(f32),
    /// 火の付いた焚き火（ダメージ）
    Campfire(f32),
    Cactus,
    /// ウィザーローズ（触れている間、衰弱 I を付け直す）
    WitherRose,
    Magma,
    /// 甘いベリーの茂み（growth）
    SweetBerry(u8),
    /// 水の入った大釜（中に入ると火が消えて 1 目盛り減る）
    CauldronWater,
    /// 溶岩の入った大釜（中に入ると溶岩と同じ）
    CauldronLava,
}

/// 燃えている物が水の大釜（cell）に入った: 1 目盛り減らして、配るパケット（UpdateBlock と音 fizz）を返す。
/// BDS 1.26.70.3: 日光で燃え続けるゾンビを満杯の大釜に入れると、2 tick ごとに 1 目盛りずつ減って 0.6 秒で空になった。
/// 1 回ごとに LevelEvent 2029（fizz の粒。data 513・位置は体の箱の角 = 位置 − 幅の半分）・UpdateBlock・
/// 大釜のブロックエンティティ・音 fizz（入った物の位置）。half_w は体の幅の半分。
pub fn cauldron_douse(shared: &Shared, cell: [i32; 3], at: [f32; 3], half_w: f32) -> Vec<Vec<u8>> {
    use super::blocks::state::{self, V};
    let Some(w) = shared.world() else { return vec![] };
    let Some(r) = w.block_at(cell, &shared.blocks, shared.air, shared.fallback_block) else { return vec![] };
    let lvl = state::get_i(&shared.blocks, r, "fill_level").unwrap_or(0);
    if state::short(&shared.blocks, r) != "cauldron" || lvl <= 0 {
        return vec![];
    }
    let nr = state::set(&shared.blocks, r, &[("fill_level", V::I(lvl - 1))]);
    if !w.set_block(cell, nr, &shared.blocks, shared.air, shared.fallback_block) {
        return vec![];
    }
    let mut v = vec![crate::proto::packets::level_event(2029, [at[0] - half_w, at[1], at[2] - half_w], 513), crate::proto::packets::update_block(cell, nr)];
    v.extend(super::blocks::cauldron_be(shared, cell));
    v.push(super::mobs::mob_sound("fizz", at, ""));
    v
}

/// 体まわりの、起動時に一度作る表と、全体の値。
pub struct BodyShared {
    pub foods: super::food::Foods,
    pub kinds: crate::game::redstone::kind::Map<u32, Kind>,
    pub gamerules: GameRuleValues,
    /// 今の難しさ（0 ピースフル〜3 ハード。/difficulty で変わる）
    pub difficulty: AtomicI32,
}

impl BodyShared {
    pub fn new(blocks: &crate::data::Blocks, tables: &super::items::Tables, difficulty: i32) -> Self {
        let mut kinds = HashMap::new();
        for b in &blocks.states {
            let st = |k: &str| b.states.int(k).unwrap_or(0);
            let k = match b.name.as_str() {
                "minecraft:water" | "minecraft:flowing_water" => Kind::Water(st("liquid_depth") as u8),
                // 泡の柱は水（12/13 水流エレベーター: 水と扱わず、表の当たり判定で「目が埋まった」として窒息していた）
                "minecraft:bubble_column" => Kind::Water(0),
                "minecraft:lava" | "minecraft:flowing_lava" => Kind::Lava,
                "minecraft:fire" => Kind::Fire(1.0),
                "minecraft:soul_fire" => Kind::Fire(2.0),
                "minecraft:campfire" if st("extinguished") == 0 => Kind::Campfire(1.0),
                "minecraft:soul_campfire" if st("extinguished") == 0 => Kind::Campfire(2.0),
                "minecraft:cactus" => Kind::Cactus,
                "minecraft:wither_rose" => Kind::WitherRose,
                "minecraft:magma" => Kind::Magma,
                "minecraft:cauldron" if st("fill_level") > 0 => match b.states.str("cauldron_liquid") {
                    Some("lava") => Kind::CauldronLava,
                    Some("water") => Kind::CauldronWater,
                    _ => continue,
                },
                "minecraft:sweet_berry_bush" => Kind::SweetBerry(st("growth") as u8),
                _ => continue,
            };
            kinds.insert(b.network_hash, k);
        }
        let foods = super::food::Foods::load(tables);
        eprintln!("体: 食べ物 {}・触れると何か起きるブロックの状態 {}", foods.by_id.len(), kinds.len());
        Self { foods, kinds: kinds.into_iter().collect(), gamerules: GameRuleValues::default(), difficulty: AtomicI32::new(difficulty) }
    }
    pub fn difficulty(&self) -> i32 {
        self.difficulty.load(Ordering::Relaxed)
    }
}

// ---- ダメージの出どころ ----

#[derive(Clone, Debug)]
pub struct Source {
    /// 死因の翻訳キー（death.attack.*）
    pub key: &'static str,
    /// 防具で減る
    pub armour: bool,
    /// 耐性の効果・防護のエンチャントで減る
    pub resistance: bool,
    /// 火（火炎耐性で無効、firedamage で止まる）
    pub fire: bool,
    /// 殴った人
    pub attacker: Option<String>,
}

impl Source {
    pub const fn new(key: &'static str, armour: bool, resistance: bool, fire: bool) -> Self {
        Self { key, armour, resistance, fire, attacker: None }
    }
    pub fn fall() -> Self {
        Self::new("death.attack.fall", false, true, false)
    }
    pub fn void() -> Self {
        Self::new("death.attack.outOfWorld", false, false, false)
    }
    pub fn player(name: &str) -> Self {
        Self { key: "death.attack.player", armour: true, resistance: true, fire: false, attacker: Some(name.to_string()) }
    }
    /// ActorEvent 2（hurt）の data に入る ActorDamageCause の番号。BDS 1.26.66 で撮ったのは 殴る 2・矢 3・火 7・ウィザー 15。ほかは番号の並びから（未確認）
    pub fn cause(&self) -> i32 {
        let k = self.key.strip_prefix("death.attack.").unwrap_or(self.key);
        match k {
            "sweetBerry" | "cactus" => 1,
            "mob" | "player" => 2,
            "arrow" | "thrown" | "trident" | "windCharge" | "witherSkull" | "fireball" => 3,
            "inWall" => 4,
            "fall" => 5,
            "inFire" => 6,
            "onFire" => 7,
            "lava" => 8,
            "drown" => 9,
            "outOfWorld" => 12,
            "magic" | "indirectMagic" => 14,
            "wither" => 15,
            "starve" => 16,
            "anvil" => 17,
            "thorns" => 18,
            "fallingBlock" => 19,
            "flyIntoWall" => 21,
            "magma" => 22,
            "fireworks" => 23,
            "lightningBolt" => 24,
            "freeze" => 27,
            "stalactite" => 28,
            "stalagmite" => 29,
            "sonicBoom" => 31,
            _ if k.starts_with("explosion") => 11,
            _ => 0,
        }
    }
    /// 飛び道具（矢・投げた物・トライデント・花火）。飛び道具耐性が効く
    pub fn projectile(&self) -> bool {
        matches!(self.key, "death.attack.arrow" | "death.attack.thrown" | "death.attack.trident" | "death.attack.fireworks")
    }
}

/// 死んだときの知らせ（Event::Died で全体へ）。
pub struct Death {
    pub key: &'static str,
    pub killer: Option<String>,
    pub drops: Vec<super::items::Stack>,
    pub xp: i32,
    pub pos: [f32; 3],
    /// 死んだときに起きる効果（風の力・機織り・滲み出し。mobs/effect_fx.rs）
    pub fx: Vec<(i32, i32)>,
}

// ---- 体の状態 ----

pub struct Body {
    /// 水の大釜で火が消えた（その大釜。tick の呼び出し側が 1 目盛り減らして配る）
    pub douse: Option<[i32; 3]>,
    /// エンチャントテーブルの種（エンチャントするたびに変わる）
    pub enchant_seed: u32,
    /// 目の所にオーブで出す経験値（かまどの取り出し。次の Orbs::tick で出す）
    pub orb_xp: i32,
    pub food: i32,
    pub saturation: f32,
    pub exhaustion: f32,
    food_tick: u32,
    /// 空気（tick。最大 300 = 15 秒）
    pub air: i32,
    pub max_air: i32,
    /// 燃えている残り tick
    pub fire_ticks: i32,
    /// エンダーパールを次に投げられる時（age）
    pub pearl_ready: u64,
    /// 釣り竿を次に使える時（age。同じクリックが 2 通りで来ても 1 回だけ）
    pub rod_ready: u64,
    /// クロスボウを引き始めたときのクライアントの tick（PlayerAuthInput の tick。サーバーが遅れていても引いた長さを正しく数える）
    pub xbow_ctick: u64,
    /// クロスボウを撃った時（age+1。同じクリックが InventoryTransaction と PlayerAuthInput の両方で来ても、撃ったすぐあとに引き始めない）
    pub xbow_shot: u64,
    /// 額縁の物を叩き落とした（位置, age）。すぐあとの「壊す」で額縁ごと壊さない
    pub frame_pop: Option<([i32; 3], u64)>,
    pub effects: Effects,
    pub absorption: f32,
    /// 経験値: レベルと、そのレベルで得た分（BDS と同じ持ち方。合計だけで持つと「満タンでまだ上がっていない」
    /// （スクリプトの addLevels で起きる）と、合計が i32 を超えるレベル（2 万台）を表せなかった）
    pub xp_level: i32,
    pub xp_earned: i32,
    /// この体の tick（無敵時間・食べる時間に使う）
    pub age: u64,
    pub immune_until: u64,
    last_damage: f32,
    /// 最後の傷の原因（ActorEvent 2 の data。ActorDamageCause の番号）
    pub hurt_cause: i32,
    pub sprinting: bool,
    pub sneaking: bool,
    /// 盾で守っている（しゃがんで盾を持つ）
    pub blocking: bool,
    /// スペクテイター（重力・当たり判定なし）
    pub spectator: bool,
    /// 壊している途中（位置・始めた tick・要る tick）。長押しで続けて壊すとき、クライアントは「壊した」を送らないのでサーバーが壊す
    pub breaking: Option<([i32; 3], u64, u64)>,
    /// 最近叩いた・壊したブロックと tick。少しあとにサーバーの実際のブロックを送り直す（ゴーストブロックの安全網。12/16）
    pub touched: Vec<([i32; 3], u64)>,
    /// 最近「壊したと予測」(26) を送ってきた所と tick（送り直したとき、まだブロックが残っていたら記録する。ゴーストブロックの調べ用）
    pub last26: Vec<([i32; 3], u64)>,
    /// 盾を使えるようになる時（age。斧で殴られると 5 秒）
    pub shield_ready: u64,
    /// 盾を構えた・下ろした tick の次まで（旗 73 TransitionBlocking。BDS 26.70.3 は変わった tick だけ立てる）
    pub block_transition_until: u64,
    pub swimming: bool,
    /// 這っている（トラップドアの下など 1 マスの高さ。入力の StartCrawling・StopCrawling）
    pub crawling: bool,
    pub flying: bool,
    pub gliding: bool,
    /// エリトラで飛んでいる tick（20 tick ごとに耐久を 1 減らす）
    glide_ticks: u32,
    /// 前の入力での横の速さ（ブロック/tick。エリトラで壁にぶつかった傷に使う）
    last_hspeed: f32,
    /// 激流で回っている間（age がこれより前）。回っている間は近くのモブに当たる
    pub spin_until: u64,
    /// この回転で当てたモブ
    pub spin_hit: Vec<u64>,
    /// 虫食いで出すシルバーフィッシュの数（mobs/effect_fx.rs が出す）
    pub infest: u8,
    /// 乗っている（乗り物の番号・席の位置・向きの固定）。mobs/ride.rs が決める
    pub riding: Option<(u64, [f32; 3], Option<f32>)>,
    /// 乗っている席の rotate_rider_by（度。mobs/ride.rs が決める）
    pub riding_rot: Option<f32>,
    /// 眠っているベッド（頭の側）と、眠ってからの tick（sleep.rs）
    pub sleeping: Option<[i32; 3]>,
    pub sleep_ticks: u32,
    /// 眠っていない tick（ファントム。mobs/phantom.rs。保存は TimeSinceRest）
    pub since_rest: i32,
    /// ヤギの角笛を次に吹ける age（7 秒の待ち）
    pub horn_ready: u64,
    /// コーラスフルーツをまた食べられる age（食べるたびに 20 tick）
    pub chorus_ready: u64,
    /// 槍で次に突ける age（統合版の使用のクールダウン。カテゴリ minecraft:spear は全部の槍で共通。spear.rs）
    pub spear_ready: u64,
    breathing: bool,
    /// 食べている（始めた tick, アイテム番号）
    pub using: Option<(u64, i16)>,
    /// 使い始めた時に手にあった物（始めた tick, 物）。持ち替えたあとの itemStopUse に渡す
    using_item: Option<(u64, super::items::Stack)>,
    /// 最後に食べ終わった（tick, アイテム番号）。押し続けて続けて食べるとき用
    last_consume: Option<(u64, i16)>,
    /// 最後に殴った人（死因の「〜から逃げようとして」に使う）
    pub last_attacker: Option<(String, u64)>,
    last_xp_pick: u64,
    /// 最後にレベルの音を鳴らした時の age（level_up_sound）
    level_sound_at: Option<u64>,
    /// 即時の効果（次の tick で効かせる）
    pending_instant: Vec<Effect>,
    rng: super::items::Rng,
    // 送るもの
    send_health: bool,
    send_food: bool,
    send_xp: bool,
    send_move: bool,
    sent_meta: Option<pk::PlayerMeta>,
    started: bool,
    // 周りのブロックの覚え（動いたときか 20 tick ごとに見直す）
    env_key: [i32; 3],
    /// 前の tick の横の位置（スイートベリーの「動いた」）
    last_xz: [f32; 2],
    env_age: u64,
    env: Env,
    /// 目がまるごとのブロックに入ったままの tick（窒息は 10 tick 続いてから）
    pub in_wall: u32,
}

#[derive(Default, Clone, Copy)]
struct Env {
    lava: bool,
    water_feet: bool,
    eye_water: bool,
    eye_solid: bool,
    fire: f32,
    cactus: bool,
    berry: bool,
    wither_rose: bool,
    snow: bool,
    /// 火・魂の火（燃え移る。焚き火は移らない）
    flame: bool,
    magma_below: bool,
    /// 足が水の大釜の中（その位置）
    cauldron: Option<[i32; 3]>,
}

impl Default for Body {
    fn default() -> Self {
        Self {
            douse: None,
            enchant_seed: 0,
            orb_xp: 0,
            riding: None,
            riding_rot: None,
            sleeping: None,
            sleep_ticks: 0,
            since_rest: 0,
            horn_ready: 0,
            chorus_ready: 0,
            spear_ready: 0,
            food: 20,
            saturation: crate::game::bp::entity::player_vals().saturation.0,
            exhaustion: 0.0,
            food_tick: 1,
            air: 300,
            max_air: 300,
            fire_ticks: 0,
            pearl_ready: 0,
            rod_ready: 0,
            xbow_ctick: 0,
            xbow_shot: 0,
            frame_pop: None,
            effects: Effects::default(),
            absorption: 0.0,
            xp_level: 0,
            xp_earned: 0,
            age: 0,
            immune_until: 0,
            last_damage: 0.0,
            hurt_cause: 0,
            sprinting: false,
            sneaking: false,
            blocking: false,
            spectator: false,
            breaking: None,
            touched: Vec::new(),
            last26: Vec::new(),
            shield_ready: 0,
            block_transition_until: 0,
            swimming: false,
            crawling: false,
            flying: false,
            gliding: false,
            glide_ticks: 0,
            last_hspeed: 0.0,
            spin_until: 0,
            spin_hit: vec![],
            infest: 0,
            breathing: true,
            using: None,
            using_item: None,
            last_consume: None,
            last_attacker: None,
            last_xp_pick: 0,
            level_sound_at: None,
            pending_instant: vec![],
            rng: super::items::Rng::new(),
            send_health: false,
            send_food: false,
            send_xp: false,
            send_move: false,
            sent_meta: None,
            started: false,
            env_key: [i32::MIN; 3],
            last_xz: [f32::NAN; 2],
            env_age: 0,
            env: Env::default(),
            in_wall: 0,
        }
    }
}

impl Body {
    /// 足が水の中か（周りの覚え。スクリプトの Entity.isInWater）
    pub fn in_water(&self) -> bool {
        self.env.water_feet
    }

    /// 生き返ったとき（dragonfly の respawn: 体力・空腹・火・空気を戻す）。
    pub fn reset(&mut self) {
        self.food = 20;
        self.saturation = crate::game::bp::entity::player_vals().saturation.0;
        self.exhaustion = 0.0;
        self.food_tick = 1;
        self.air = self.max_air;
        self.fire_ticks = 0;
        self.absorption = 0.0;
        self.breathing = true;
        self.using = None;
        self.last_attacker = None;
        self.gliding = false;
        self.crawling = false;
        self.glide_ticks = 0;
        self.spin_until = 0;
        self.infest = 0;
        self.sleeping = None;
        self.sleep_ticks = 0;
        self.send_health = true;
        self.send_food = true;
        self.send_xp = true;
        self.send_move = true;
        self.sent_meta = None;
    }
    pub fn level(&self) -> (i32, f32) {
        let need = super::xp::for_level(self.xp_level).max(1);
        (self.xp_level, (self.xp_earned as f32 / need as f32).clamp(0.0, 1.0))
    }
    /// 経験値の合計（そのレベルまでの分 + 得た分）。大きいレベルでは i32 を超えるので f64
    pub fn xp_total_f(&self) -> f64 {
        super::xp::for_levels_f(self.xp_level) + self.xp_earned as f64
    }
    pub fn xp_total(&self) -> i32 {
        self.xp_total_f().min(i32::MAX as f64) as i32
    }
    /// 合計から決め直す
    pub fn set_xp_total(&mut self, total: i32) {
        let (l, _) = super::xp::level_of(total.max(0));
        self.xp_level = l;
        self.xp_earned = (total.max(0) - super::xp::for_levels(l)).max(0);
    }
    /// 足す（オーブ・/xp・スクリプト）。満ちたらレベルを上げる（上限 24791）
    /// 戻り値: 通ったうち最初の 5 の倍数のレベル（鳴らす音。1 回に何度越えても鳴るのは 1 つ。level_up_sound）
    pub fn gain_xp(&mut self, n: i32) -> Option<i32> {
        let mut five = None;
        self.xp_earned = self.xp_earned.saturating_add(n.max(0));
        loop {
            let need = super::xp::for_level(self.xp_level).max(1);
            if self.xp_earned < need || self.xp_level >= 24791 {
                break;
            }
            self.xp_earned -= need;
            self.xp_level += 1;
            if self.xp_level % 5 == 0 {
                five = five.or(Some(self.xp_level));
            }
        }
        five
    }
    /// 体力の最大（体力増強で増える）
    pub fn max_health(&self) -> f32 {
        self.effects.max_health()
    }
    pub fn can_pick_xp(&self) -> bool {
        self.age >= self.last_xp_pick + 2
    }
    pub fn xp_picked(&mut self) {
        self.last_xp_pick = self.age;
    }
    pub fn mark_all_dirty(&mut self) {
        self.send_health = true;
        self.send_food = true;
        self.send_xp = true;
        self.send_move = true;
        self.sent_meta = None;
    }

    pub fn meta(&self) -> pk::PlayerMeta {
        let mut f = 0i64;
        if self.fire_ticks > 0 {
            f |= 1 << 0;
        }
        if self.sneaking {
            f |= 1 << 1;
        }
        if self.sprinting {
            f |= 1 << 3;
        }
        if self.using.is_some() {
            f |= 1 << 4;
        }
        if self.effects.has(effects::INVISIBILITY) {
            f |= 1 << 5;
        }
        if self.gliding {
            f |= 1 << 32;
        }
        if self.swimming {
            f |= 1 << 57;
        }
        // 56 = 激流で回っている（DamageNearbyMobs）
        if self.age < self.spin_until {
            f |= 1 << 56;
        }
        // 64 番以降: 72 盾で守る・73 構えの途中・114 這う（BDS 1.26.70.3）
        let flags2 = (if self.blocking { 1 << 8 } else { 0 }) | (if self.age < self.block_transition_until { 1 << 9 } else { 0 }) | (if self.crawling { 1 << 50 } else { 0 });
        pk::PlayerMeta { extra_flags: f, breathing: self.breathing || self.air >= self.max_air, air: self.air.clamp(-20, 32767) as i16, air_max: self.max_air as i16, effect_bits: self.effects.visible(), effect_colour: self.effects.colour().0, effect_ambient: self.effects.colour().1, flags2, ghost: self.spectator, seat: self.riding.map(|r| (r.1, r.2)), seat_rot: self.riding.and(self.riding_rot), bed: self.sleeping, freeze: self.effects.freeze, height: self.height() }
    }

    /// 体の高さ（BDS 1.26.70.3 の BoundingBoxHeight: 泳ぐ・這う 0.6、しゃがむ 1.49、ほか 1.8）。
    /// 滑空中はまだ撮っていないので立った高さのまま
    pub fn height(&self) -> f32 {
        if self.swimming || self.crawling {
            0.6
        } else if self.sneaking {
            1.49
        } else {
            pk::PLAYER_HEIGHT
        }
    }
}

fn hunger_attrs(b: &Body) -> [pk::Attr<'static>; 3] {
    [
        pk::Attr { name: "minecraft:player.hunger", min: 0.0, max: 20.0, value: b.food as f32, default: 20.0 },
        pk::Attr { name: "minecraft:player.saturation", min: 0.0, max: crate::game::bp::entity::player_vals().saturation.1, value: b.saturation, default: crate::game::bp::entity::player_vals().saturation.0 },
        pk::Attr { name: "minecraft:player.exhaustion", min: 0.0, max: crate::game::bp::entity::player_vals().exhaustion.1, value: b.exhaustion, default: crate::game::bp::entity::player_vals().exhaustion.0 },
    ]
}

fn health_attrs(s: &Session) -> [pk::Attr<'static>; 2] {
    [
        // BDS 1.26.66 は端数のまま送る（力 I のダイヤ剣で 20 → 8.6、素手のクリティカルで 18.5）
        pk::Attr { name: "minecraft:health", min: 0.0, max: s.body.max_health(), value: s.health.max(0.0), default: 20.0 },
        pk::Attr { name: "minecraft:absorption", min: 0.0, max: f32::MAX, value: s.body.absorption, default: 0.0 },
    ]
}

fn xp_attrs(b: &Body) -> [pk::Attr<'static>; 2] {
    let (lvl, prog) = b.level();
    [
        pk::Attr { name: "minecraft:player.level", min: 0.0, max: crate::game::bp::entity::player_vals().level.1, value: lvl as f32, default: crate::game::bp::entity::player_vals().level.0 },
        pk::Attr { name: "minecraft:player.experience", min: 0.0, max: crate::game::bp::entity::player_vals().experience.1, value: prog, default: crate::game::bp::entity::player_vals().experience.0 },
    ]
}

/// 入ったときに送る値（UpdateAttributes 1 つ）。
pub fn all_attributes(s: &Session) -> Vec<u8> {
    let mut v: Vec<pk::Attr> = vec![];
    v.extend(health_attrs(s));
    v.extend(hunger_attrs(&s.body));
    v.push(pk::Attr { name: "minecraft:movement", min: 0.0, max: f32::MAX, value: s.body.effects.movement(), default: 0.1 });
    v.extend(xp_attrs(&s.body));
    // BDS が入ったときに送るほかの値（029_UpdateAttributes と同じ）
    let a = |name, min, max, value| pk::Attr { name, min, max, value, default: value };
    v.extend([
        a("minecraft:follow_range", 0.0, 2048.0, 16.0),
        a("minecraft:knockback_resistance", -2.0, 1.0, 0.0),
        a("minecraft:underwater_movement", 0.0, f32::MAX, 0.02),
        a("minecraft:lava_movement", 0.0, f32::MAX, 0.02),
        a("minecraft:attack_damage", 1.0, 1.0, 1.0),
        a("minecraft:luck", -1024.0, 1024.0, 0.0),
        a("minecraft:friction_modifier", 0.0, 256.0, 1.0),
        a("minecraft:bounciness", 0.0, 1.0, 0.0),
        a("minecraft:air_drag_modifier", 0.0, 256.0, 1.0),
    ]);
    pk::update_attributes_mods(s.runtime_id, &v, &s.body.effects.movement_mods(), s.tick)
}

/// ウィザーローズに触れている: 衰弱 I（2 秒）を毎 tick 付け直す（BDS 1.26.70.3: 触れた tick に op=1 で 40 tick、そのあと毎 tick
/// op=2 で残り 40 に戻す。離れると 2 秒で切れる。残り 40 の tick に傷が入るので、触れている間は無敵時間の 0.5 秒ごとに 1。
/// tools/eye-water/contact.py）。強い・長い衰弱が付いていればそのまま
fn wither_rose(s: &mut Session) {
    const TICKS: i32 = 40;
    if let Some(e) = s.body.effects.list.iter_mut().find(|e| e.id == effects::WITHER) {
        if e.amplifier != 0 || e.ticks < 0 || e.ticks > TICKS {
            return;
        }
        e.ticks = TICKS;
        let e = e.clone();
        s.queue(effects::mob_effect(s.runtime_id, 2, &e, s.client_tick));
        return;
    }
    s.add_effect(effects::WITHER, 0, TICKS, true);
}

fn takes_damage(s: &Session) -> bool {
    matches!(s.game_mode, 0 | 2)
}

// ---- 空腹 ----

/// 疲れを足す（dragonfly の Exhaust。クリエイティブ・ピースフルでは増えない）。
pub fn exhaust(s: &mut Session, shared: &Shared, points: f32) {
    if !takes_damage(s) || shared.body.difficulty() == 0 || s.dead {
        return;
    }
    s.body.exhaustion += points;
}

/// 疲れが 4 たまっていたら満腹度を 1 減らす。1 tick に 1 回だけ（BDS 1.26.70.3: 疲れ 2 に回復の 6 が足されて 8 になると、
/// その tick に 4 → 隠し満腹度 −1、次の tick に 0 → −1）
fn hunger_step(b: &mut Body) {
    if b.exhaustion >= 4.0 {
        b.exhaustion -= 4.0;
        if b.saturation <= 0.0 && b.food > 0 {
            b.food -= 1;
        } else if b.saturation > 0.0 {
            b.saturation = (b.saturation - 1.0).max(0.0);
        }
        b.send_food = true;
    }
}

/// 満腹度と隠し満腹度を足す（隠し満腹度は満腹度を超えない）。
pub fn saturate(s: &mut Session, food: i32, sat: f32) {
    let b = &mut s.body;
    b.food = (b.food + food).clamp(0, 20);
    b.saturation = (b.saturation + sat).clamp(0.0, b.food as f32);
    b.send_food = true;
}

/// 回復する。回復した量を返す。cause はスクリプトの EntityHealCause（Heal・Regeneration・SelfHeal）
pub fn heal(s: &mut Session, amount: f32, cause: &str) -> f32 {
    if s.dead || amount <= 0.0 {
        return 0.0;
    }
    let amount = crate::script::events::healing(|| crate::script::events::pdesc(s), amount, cause);
    if amount <= 0.0 {
        return 0.0;
    }
    let before = s.health;
    s.health = (s.health + amount).min(s.body.max_health().max(before));
    if s.health != before {
        s.body.send_health = true;
        crate::script::events::healed(|| crate::script::events::pdesc(s), before, s.health, cause);
    }
    s.health - before
}

/// 体力を決める（スクリプトの EntityHealthComponent.setCurrentValue。0 にはしない＝死なせるのは hurt）
pub fn set_health(s: &mut Session, v: f32) {
    if s.dead {
        return;
    }
    s.health = v.clamp(0.5, s.body.max_health().max(1.0));
    s.body.send_health = true;
}

// ---- ダメージ・死亡 ----

// 防具の値・タフネス・防護のエンチャント（BDS 1.26.66 で測って合わせた。表は tools/gt-join/cmbcap.go の結果）。
thread_local! {
    /// 殴っている武器のブリーチの段（combat.rs が殴る間だけ入れる）
    static BREACH: std::cell::Cell<i32> = const { std::cell::Cell::new(0) };
}

/// ブリーチの段を入れて f を呼ぶ（防具で減る割合が 1 段ごとに 15 ポイント減る。BDS 1.26.66: メイス 6 を鉄の防具で受けると
/// 3.12（48% 減）・ブリーチ II 4.92（18% 減）・ブリーチ IV 6（0%）。12/8 gt-join cmb）
pub fn with_breach<T>(lvl: i32, f: impl FnOnce() -> T) -> T {
    BREACH.with(|b| b.set(lvl));
    let r = f();
    BREACH.with(|b| b.set(0));
    r
}

/// 原因（DamageCause の名前）の傷が防具で減るか。BDS 1.26.70.3 の applyDamage 10 を鉄の防具で受けて全部測った（12/22）。
/// 減らない: 溺れ・落下・火だるま・壁に激突・凍え・魔法・override・自爆・ソニックブーム・石筍・飢え・窒息・奈落・ウィザー
pub fn cause_armour(c: &str) -> bool {
    !matches!(
        c,
        "drowning" | "fall" | "fire_tick" | "fly_into_wall" | "freezing" | "magic" | "override" | "self_destruct" | "sonic_boom" | "stalagmite" | "starve" | "suffocation" | "void" | "wither"
    )
}

/// 原因の傷が防護のエンチャントと耐性の効果で減るか（同じ測り方。override は防護だけ効く。
/// override の防護を足すのと、ソニックブームの防護を除くのは armour_reduction）
pub fn cause_resisted(c: &str) -> bool {
    !matches!(c, "override" | "self_destruct" | "starve" | "void")
}

/// 頭に落ちてくる物の傷か
fn from_above(key: &str) -> bool {
    matches!(key, "death.attack.anvil" | "death.attack.fallingBlock" | "death.attack.stalactite")
}

/// 防具 1 つの丈夫さ（ダイヤ 2・ネザライト 3）
pub fn toughness(name: &str) -> f32 {
    match name {
        n if n.starts_with("minecraft:diamond_") => 2.0,
        n if n.starts_with("minecraft:netherite_") => 3.0,
        _ => 0.0,
    }
}

/// いま殴っている武器のブリーチの段
pub fn breach() -> i32 {
    BREACH.with(|b| b.get())
}

fn armour_reduction(s: &Session, shared: &Shared, dmg: f32, src: &Source) -> f32 {
    let (mut def, mut tough, mut prot) = (0.0f32, 0.0f32, 0.0f32);
    // override は防具と耐性では減らず、防護だけが効く（BDS 1.26.70.3 の applyDamage 10: 鉄＋防護 IV で 3.6・鉄だけと耐性 II は 10。12/23 KaroPl_armor）
    let over = src.key == "death.attack.generic" && crate::script::events::cause_of_key(src.key) == "override";
    for a in s.inv.armor.iter().flatten() {
        if let Some(info) = shared.tables.info(a.id) {
            def += info.defence;
            tough += toughness(&info.name);
        }
        // 防護 0.04・火炎耐性 0.08・落下耐性 0.12・爆発耐性 0.08・飛び道具耐性 0.08（1 レベルあたり、合わせて 80% まで）
        for (id, lvl) in enchantments(a) {
            let m = match id {
                // ソニックブームは防護では減らない（耐性は効く。BDS 1.26.70.3 の applyDamage 10: 鉄＋防護 IV で 10・耐性 II で 6）
                0 if (src.resistance || over) && src.key != "death.attack.sonicBoom" => 0.04,
                1 if src.fire => 0.08,
                2 if src.key == "death.attack.fall" => 0.12,
                3 if src.key.starts_with("death.attack.explosion") || src.key == "death.attack.fireworks" => 0.08,
                4 if src.projectile() => 0.08,
                _ => 0.0,
            };
            prot += lvl as f32 * m;
        }
    }
    // 防具が先・エンチャントが後（BDS 1.26.66: ダイヤ剣 8 を鉄の防具＋防護 IV×4 で受けると 8×0.56×0.36 = 1.613）
    let mut d = dmg;
    // 落ちてくる物（金床・落ちるブロック・鍾乳石）は兜を被っていると先に 3/4 にする（BDS 1.26.66: 鉄の兜だけで 10 → 7.38、
    // 鉄の防具 4 つで 10 → 4.125 = 7.5 に防具。12/8 gt-join cmb probe）
    if from_above(src.key) && s.inv.armor[0].is_some() {
        d *= 0.75;
    }
    if src.armour {
        let breach = breach() as f32;
        d -= d * (0.04 * (def * 0.2).max(def - d / (2.0 + tough / 4.0)).min(20.0) - 0.15 * breach).max(0.0);
    }
    d -= d * prot.min(0.8);
    dmg - d
}

/// 防具の damage_absorption（行動パック）: 当てはまる死因なら、耐久のある防具が受けた分を丸ごと耐久で受ける。
/// BDS 1.26.66: 耐久 50・4 の傷 → 体力はそのまま・防具の Damage が 4 増える。耐久なしは効かない。落下だけの物は殴りを受けない
fn absorb(s: &mut Session, shared: &Shared, dmg: f32, src: &Source) -> bool {
    let cause = crate::script::events::cause_of_key(src.key);
    let snake: String = cause.chars().flat_map(|c| if c.is_ascii_uppercase() { vec!['_', c.to_ascii_lowercase()] } else { vec![c] }).collect();
    for slot in 0..s.inv.armor.len() {
        let Some(a) = s.inv.armor[slot].clone() else { continue };
        let Some(info) = shared.tables.info(a.id) else { continue };
        if info.durability <= 0 {
            continue;
        }
        let Some(x) = crate::game::bp::item::get(&info.name) else { continue };
        if !x.absorb.iter().any(|c| c == "all" || *c == snake) {
            continue;
        }
        let n = dmg.ceil().max(1.0) as i32;
        s.inv.set(super::inventory::Inv::Armor, slot, damage_stack(a, n, info.durability));
        let p = super::inventory::inventory_content(super::inventory::window::ARMOUR, &s.inv.armor, &shared.tables);
        s.queue(p);
        return true;
    }
    false
}

/// アイテムのエンチャント（NBT の ench: id・lvl）。
pub fn enchantments(st: &super::items::Stack) -> Vec<(i32, i32)> {
    super::enchant::list(st)
}

/// 棘の鎧が当たった音（当たった防具の数だけ、返された相手の体の真ん中で鳴る。種類も番号も書かない）
pub fn thorns_sound(at: [f32; 3]) -> Vec<u8> {
    super::mobs::mob_sound("thorns", at, "")
}

/// 棘の鎧（5）: 殴られたあとに呼ぶ。返すのは（返す傷, 当たった防具の数）。防具 1 つにつき 15%×レベルで 1〜4。
/// 2 つ以上当たっても傷は足さない: 本家は 1 つずつ別の傷として返し、無敵の間なのでいちばん大きい分だけ効く
/// （BDS 1.26.70.3・KaroTot3: 4 点 3 段の 300 回で 0〜4 が 32・22・46・85・115。足す形だと 4 が 6 割になる）。
/// 棘の付いた防具は、殴られるたびに 1 つずつ、当たれば 3・外れても 1 傷む（ふつうの傷みとは別。BDS 1.26.70.3・KaroTot3:
/// 4 点 3 段で、当たらなかった防具は合わせて 2、当たった防具は 4。かろん 12/25 に本家へ合わせると決定。前は 1 つだけ 2 傷めた）。
pub fn thorns(s: &mut Session, shared: &Shared) -> (f32, usize) {
    let mut dmg = 0.0f32;
    let mut hits = 0;
    let mut worn = false;
    let wears = matches!(s.game_mode, 0 | 2);
    for slot in 0..s.inv.armor.len() {
        let Some(a) = s.inv.armor[slot].clone() else { continue };
        let lvl = super::enchant::level(&a, 5);
        if lvl <= 0 {
            continue;
        }
        let hit = s.body.rng.f32() < lvl as f32 * 0.15;
        if hit {
            dmg = dmg.max(s.body.rng.range(1, 4) as f32);
            hits += 1;
        }
        let dur = shared.tables.info(a.id).map(|i| i.durability).unwrap_or(-1);
        // 耐久力の抽選は 1 点ずつではなく、3 と 1 のそれぞれをまとめて 1 回（KaroTot4: 耐久力 III で 0・1・2・3・4 が 8・33・25・11・24%）
        let unb = super::enchant::level(&a, 17).max(0) as f32;
        if wears && dur > 0 && s.body.rng.f32() < 0.6 + 0.4 / (unb + 1.0) {
            s.inv.set(super::inventory::Inv::Armor, slot, wear_plain(a, if hit { 3 } else { 1 }, dur));
            worn = true;
        }
    }
    if worn {
        let p = super::inventory::inventory_content(super::inventory::window::ARMOUR, &s.inv.armor, &shared.tables);
        s.queue(p);
    }
    (dmg, hits)
}

/// 防具の耐久を減らす（dragonfly: max(floor(dmg/4), 1)）。
/// 頭に落ちる物（金床・落ちるブロック・鍾乳石）では、兜が傷の 4〜6 倍よけいに傷む（BDS 1.26.70.3: 10 で 44〜58・20 で 89〜105、
/// ほかの防具は 2・5。Java の ItemStack.hurtAndBreak((int)(amount*4 + random*amount*2)) と同じ範囲）
fn wear_armour(s: &mut Session, shared: &Shared, dmg: f32, on_head: bool) {
    let n = ((dmg / 4.0).floor() as i32).max(1);
    let helmet = if on_head { (dmg * 4.0 + s.body.rng.f32() * dmg * 2.0) as i32 } else { 0 };
    let mut changed = false;
    for slot in 0..s.inv.armor.len() {
        let Some(a) = s.inv.armor[slot].clone() else { continue };
        let Some(info) = shared.tables.info(a.id) else { continue };
        // エリトラは殴られても傷まない（飛んでいる間だけ減る）
        if info.durability <= 0 || shared.tables.name(a.id) == "minecraft:elytra" {
            continue;
        }
        let n = if slot == 0 { n.saturating_add(helmet) } else { n };
        s.inv.set(super::inventory::Inv::Armor, slot, damage_worn(a, n, info.durability));
        changed = true;
    }
    if changed {
        let p = super::inventory::inventory_content(super::inventory::window::ARMOUR, &s.inv.armor, &shared.tables);
        s.queue(p);
    }
}

/// 耐久を n 減らした物（壊れたら None）。耐久力のエンチャントは確率で減らない（dragonfly と同じ 1/(lvl+1)）。
pub fn damage_stack(st: super::items::Stack, n: i32, durability: i32) -> Option<super::items::Stack> {
    damage_stack_min(st, n, durability, 0.0)
}

/// 着ている防具の耐久を減らす。バニラの防具は耐久力が付いていても 60% + 40%/(lvl+1) で減る（BDS 1.26.70.3 の
/// getDamageChance: 100・80・73・70。minecraft.wiki「Unbreaking」も同じ）。12/22 まで道具と同じ 1/(lvl+1) で、III だと約 2.8 倍長持ちした。
/// アドオンの防具も同じ式にする（運営の決定 12/23。BDS の定義どおりなら、damage_chance を書いていない物には耐久力がまったく効かず 100% 減る）
fn damage_worn(st: super::items::Stack, n: i32, durability: i32) -> Option<super::items::Stack> {
    damage_stack_min(st, n, durability, 0.6)
}

fn damage_stack_min(st: super::items::Stack, n: i32, durability: i32, min: f32) -> Option<super::items::Stack> {
    let unbreaking = enchantments(&st).iter().find(|(id, _)| *id == 17).map(|e| e.1).unwrap_or(0);
    let mut n = n;
    if unbreaking > 0 {
        let mut r = super::items::Rng::new();
        n = (0..n).filter(|_| r.f32() < min + (1.0 - min) / (unbreaking as f32 + 1.0)).count() as i32;
    }
    wear_plain(st, n, durability)
}

/// 抽選なしで n 傷める（壊れたら None）
fn wear_plain(mut st: super::items::Stack, n: i32, durability: i32) -> Option<super::items::Stack> {
    let mut tag = st.nbt.clone().unwrap_or_default();
    let dmg = tag.int("Damage").unwrap_or(0) as i32 + n;
    if dmg >= durability {
        return None;
    }
    tag.insert("Damage", Value::Int(dmg));
    st.nbt = Some(tag);
    Some(st)
}

/// 殴った手の物の耐久を減らす（剣 1・ほかの道具 2・独自アイテムの耐久つき 2（BDS 1.26.66 で撮った: dur-probe の t:blade）。サバイバル・アドベンチャーだけ呼ぶ）。
/// 独自アイテムは ItemCustomComponent.onBeforeDurabilityDamage を通す（JS が durabilityDamage を変えられる。hit は殴られた実体の写し）
pub fn wear_on_hit(a: &mut Session, shared: &Shared, held: Option<super::items::Stack>, info: Option<&super::items::ItemInfo>, hit: serde_json::Value) {
    let (Some(h), Some(i)) = (held, info) else { return };
    let custom = !shared.tables.name(h.id).starts_with("minecraft:");
    // トライデント・メイス・槍は道具の表に無いが、殴ると 1 傷む（BDS 1.26.70.3）
    let weapon = i.name == "minecraft:trident" || i.name == "minecraft:mace" || i.name.ends_with("_spear");
    if i.durability <= 0 || (i.tool.is_none() && !custom && !weapon) {
        return;
    }
    let mut n = match &i.tool {
        Some(t) if t.0 == "sword" => 1,
        Some(_) => 2,
        None if weapon => 1,
        None => 2,
    };
    if custom && crate::script::events::item_dd_on() {
        n = crate::script::events::item_durability_before(shared, &h, crate::script::events::pdesc(a), hit, n).max(0);
    }
    if n == 0 {
        return;
    }
    let slot = a.inv.held_slot as usize;
    // JS の中で手の物が変わっていたら減らさない
    if a.inv.main[slot].as_ref().map(|x| x.id) != Some(h.id) {
        return;
    }
    a.inv.set(super::inventory::Inv::Main, slot, damage_stack(h, n, i.durability));
    a.resend_slot(slot);
    if a.inv.main[slot].is_none() {
        a.events.push(super::session::Event::Equipment);
    }
}

/// ダメージを受ける。与えた量を返す（0 なら効かなかった）。スクリプトの entityHurt（before・after）を通す（src/script/events.rs）
pub fn hurt(s: &mut Session, shared: &Shared, dmg: f32, src: Source) -> f32 {
    hurt_raw(s, shared, dmg, dmg, src)
}

/// hurt と同じ。raw は beforeEvents.entityHurt で書き換えられる前の量（防具の傷みはこちらで数える。
/// script の applyDamage は入れ子の before で先に書き換えてから来るので、元の量を別に渡す。script/host/entity.rs の edmg）
pub fn hurt_raw(s: &mut Session, shared: &Shared, dmg: f32, raw: f32, src: Source) -> f32 {
    // 入った直後の読み込み画面の間は傷を受けない（BDS と同じ。/kill は通す）
    if s.join_loading() && dmg < f32::MAX / 8.0 {
        crate::script::events::clear_damager();
        return 0.0;
    }
    if s.dead || !takes_damage(s) || dmg <= 0.0 {
        crate::script::events::clear_damager();
        return 0.0;
    }
    // 入れ替えで引き継いだ人は、起動から SWAP_GUARD_SECS 秒は傷を受けない（/kill は通す）。新しい本体ではアドオンが
    // ハンター HP やダンジョンの部屋を読み直すまで数秒かかり、その間はバニラの体力 20 で殴られて死んだ
    // （12/18 21:55 #1577・12/19 00:07 ダンジョン鯖 1。どちらも入れ替えから 5〜10 秒後）
    // ふつうに入った人・別のサーバーから移ってきた人も、入ってから JOIN_GUARD_SECS 秒は同じ（12/19 #1587）。
    let join_guard = s.join_guard_until.is_some_and(|t| std::time::Instant::now() < t);
    if ((s.resumed || s.late_join) && super::players::uptime_secs() < super::players::SWAP_GUARD_SECS || join_guard) && dmg < f32::MAX / 8.0 {
        crate::script::events::clear_damager();
        return 0.0;
    }
    if !crate::script::active() {
        return hurt_inner(s, shared, dmg, raw, src).unwrap_or(0.0);
    }
    let key = src.key;
    let Some(dmg) = crate::script::events::player_hurt_before(s, dmg, key) else { return 0.0 };
    let dealt = hurt_inner(s, shared, dmg, raw, src);
    crate::script::events::player_hurt_after(s, dealt, key);
    dealt.unwrap_or(0.0)
}

/// 殴った者の SetLastHurtBy（BDS は傷を受けるたびに送る。火や落下など殴った者の無い傷では送らない。12/8 BDS で撮った）
fn send_hurt_by(s: &mut Session, src: &Source) {
    let Some(a) = &src.attacker else { return };
    let id = match a.strip_prefix("%entity.").and_then(|x| x.strip_suffix(".name")) {
        Some(x) if x.contains(':') => x.to_string(),
        Some(x) => format!("minecraft:{x}"),
        None => "minecraft:player".to_string(),
    };
    s.queue(crate::proto::packets::set_last_hurt_by(super::mobs::defs::actor_type(&id)));
}

/// 直前の傷の無敵の間か（スクリプトの applyDamage の返り値）
pub fn in_iframe(s: &Session) -> bool {
    !s.dead && s.body.age < s.body.immune_until && s.body.last_damage > 0.0
}

/// 傷 0 の当たり（attack 0 のモブが殴る）。BDS は体力を変えずに hurt（ActorEvent 2）・SetLastHurtBy・吹き飛ばしを出す
/// （12/8 BDS 1.26.66 で attack 0 の独自モブを撮った）。無敵時間の中なら効かない。効いたら true
pub fn hurt_zero(s: &mut Session, src: &Source) -> bool {
    if s.dead || !takes_damage(s) || s.body.age < s.body.immune_until {
        return false;
    }
    s.body.immune_until = s.body.age + 10;
    s.body.last_damage = 0.0;
    s.body.sleeping = None;
    if let Some(a) = &src.attacker {
        s.body.last_attacker = Some((a.clone(), s.body.age));
    }
    send_hurt_by(s, src);
    s.body.hurt_cause = src.cause();
    s.events.push(Event::Hurt);
    true
}

fn hurt_inner(s: &mut Session, shared: &Shared, dmg: f32, raw: f32, src: Source) -> Option<f32> {
    if s.dead || !takes_damage(s) || dmg <= 0.0 {
        return None;
    }
    let rules = &shared.body.gamerules;
    if src.fire && (s.body.effects.has(effects::FIRE_RESISTANCE) || !rules.bool("firedamage")) {
        return None;
    }
    if (src.key == "death.attack.fall" && !rules.bool("falldamage")) || (src.key == "death.attack.drown" && !rules.bool("drowningdamage")) {
        return None;
    }
    if absorb(s, shared, dmg, &src) {
        return None;
    }
    let mut total = dmg - armour_reduction(s, shared, dmg, &src);
    if src.resistance {
        let lvl = s.body.effects.level(effects::RESISTANCE);
        if lvl > 0 {
            total *= (1.0 - 0.2 * lvl as f32).max(0.0);
        }
    }
    let total = total.max(0.0);
    // 耐性 V で 0 になった傷も「当たった」（BDS 1.26.70.3: entityHurt が量 0 で出る）
    let nullified = total <= 0.0 && src.resistance && s.body.effects.level(effects::RESISTANCE) >= 5;
    // karo の entityDamage（before）: 防具・耐性で減らした後の量を書き換え・取消（script/kevents_dmg.rs）
    let Some(total) = crate::script::kevents_dmg::player_damage(s, dmg, total, src.key) else { return None };
    // 無敵時間 10 tick: その間は前より大きい分だけ効く。entityHurt の量もその差（BDS 1.26.70.3: 4 のあと 7 → 3）
    let mut left = total;
    if s.body.age < s.body.immune_until {
        left -= s.body.last_damage;
        if left <= 0.0 {
            return None;
        }
    } else if left <= 0.0 && !nullified {
        return None;
    }
    let dealt = left;
    s.body.immune_until = s.body.age + 10;
    s.body.last_damage = total;
    if s.body.absorption > 0.0 {
        let a = s.body.absorption;
        s.body.absorption = (a - left).max(0.0);
        left = (left - a).max(0.0);
        if s.body.absorption <= 0.0 && s.body.effects.has(effects::ABSORPTION) {
            s.remove_effect(effects::ABSORPTION);
        }
    }
    s.health = (s.health - left).max(0.0);
    s.body.send_health = true;
    // 眠っていたら起きる（後始末は sleep.rs の tick）
    s.body.sleeping = None;
    if let Some(a) = &src.attacker {
        s.body.last_attacker = Some((a.clone(), s.body.age));
    }
    // 傷を受けても疲れは増えない（BDS 1.26.66: /damage 4・メイスで殴られても exhaustion は動かない。Java は 0.1）
    // 防具の傷みは下（死んだかが決まってから）
    send_hurt_by(s, &src);
    s.body.hurt_cause = src.cause();
    s.events.push(Event::Hurt);
    // 虫食い: 10% で 1〜2 匹（Java の InfestedMobEffect）
    if left > 0.0 && s.body.effects.has(effects::INFESTED) && s.body.rng.f32() < 0.1 {
        s.body.infest = s.body.infest.saturating_add(1 + (s.body.rng.f32() < 0.5) as u8);
    }
    // /kill（とても大きな傷）と奈落ではトーテムは効かない
    if s.health <= 0.0 && (dmg >= f32::MAX / 8.0 || !use_totem(s, shared, &src)) {
        die(s, shared, &src);
        // 死ぬ傷では防具は傷まない。前は死ぬ前に傷めていたので、ハンターの大きな傷（数千）で着ている 4 点が 1 回で壊れ、
        // keepInventory で生き返ると防具だけ無くなっていた（12/19 #1595）。
        return Some(dealt);
    }
    // 防具の傷み: 書き換え前の量（raw）÷4 の切り捨て・最低 1・上限なし。生き残ったとき（トーテムで助かったときを含む）だけ。
    // BDS 1.26.70.3 で測った（tools/armor-wear/。ダイヤ 8→2・耐性で 0 にした 800→200・独自防具 10000→4 点とも壊れる・
    // 死ぬ 80/800/10000 は 0・トーテムで助かった 800 は 200・before で 40→2 にしても 10・12→15 にしても 3・magic は 0）。
    // minecraft.wiki「Armor」の Durability: 防具で防げる傷は、4 につき 1（切り捨て・最低 1）各防具の耐久を減らす。
    if src.armour {
        wear_armour(s, shared, raw, from_above(src.key));
    }
    Some(dealt)
}

/// 不死のトーテム（利き手かオフハンド）。奈落では効かない。
fn use_totem(s: &mut Session, shared: &Shared, src: &Source) -> bool {
    if src.key == "death.attack.outOfWorld" {
        return false;
    }
    let Some(totem) = shared.tables.by_name("minecraft:totem_of_undying").map(|i| i.id) else { return false };
    let off = s.inv.offhand.first().and_then(|x| x.as_ref()).is_some_and(|x| x.id == totem);
    let main = s.inv.held().is_some_and(|x| x.id == totem);
    if std::env::var_os("KARO_DEBUG").is_some() {
        eprintln!("トーテム: {} 手={:?}（{}） オフハンド={:?} totem={totem}", s.identity.display_name, s.inv.held().map(|x| x.id), s.inv.held_slot, s.inv.offhand.first());
    }
    if !off && !main {
        return false;
    }
    // 演出（65）と音（1052・目の高さ）は、手の中のトーテムを消すより先に本人へ送る。本家も 65 → 1052 → 手の中 → 傷（2）の順
    // （BDS 1.26.70.3・KaroTot1）。前は音が無く、先に手の中が空になっていた（#1643）
    let show = [crate::proto::packets::actor_event(s.runtime_id, 65, 0), crate::proto::packets::level_event(1052, s.position, 0)];
    for p in show {
        s.queue(p.clone());
        s.events.push(Event::BroadcastOthers(p));
    }
    if off {
        s.inv.offhand[0] = None;
    } else {
        let slot = s.inv.held_slot as usize;
        s.inv.main[slot] = None;
        s.resend_slot(slot);
        s.events.push(Event::Equipment);
    }
    if off {
        s.send_inventory(shared);
    }
    s.health = 1.0;
    s.body.send_health = true;
    for e in s.body.effects.list.clone() {
        s.remove_effect(e.id);
    }
    s.add_effect(effects::REGENERATION, 1, 900, true);
    s.add_effect(effects::ABSORPTION, 1, 100, true);
    s.add_effect(effects::FIRE_RESISTANCE, 0, 800, true);
    true
}

/// 「〜から逃げようとして」の形がある死因（en_US.lang の death.attack.<x>.player）。
fn with_player(key: &'static str) -> Option<&'static str> {
    Some(match key {
        "death.attack.drown" => "death.attack.drown.player",
        "death.attack.lava" => "death.attack.lava.player",
        "death.attack.inFire" => "death.attack.inFire.player",
        "death.attack.onFire" => "death.attack.onFire.player",
        "death.attack.cactus" => "death.attack.cactus.player",
        "death.attack.magma" => "death.attack.magma.player",
        _ => return None,
    })
}

fn die(s: &mut Session, shared: &Shared, src: &Source) {
    s.dead = true;
    s.reset_fall();
    let keep = shared.body.gamerules.bool("keepinventory");
    let mut drops = vec![];
    let mut xp = 0;
    if !keep {
        for v in [&mut s.inv.main, &mut s.inv.armor, &mut s.inv.offhand, &mut s.inv.ui] {
            for st in v.iter_mut() {
                if let Some(x) = st.take() {
                    // 消滅の呪い（28）は落とさない
                    if !enchantments(&x).iter().any(|(id, _)| *id == 28) {
                        drops.push(x);
                    }
                }
            }
        }
        // player.json の experience_reward: Math.Min(query.player_level * 7, 100)
        xp = (s.body.level().0 * 7).min(100);
        s.body.xp_level = 0;
        s.body.xp_earned = 0;
        s.body.send_xp = true;
    }
    let fx = s.body.effects.on_death();
    for e in std::mem::take(&mut s.body.effects.list) {
        s.queue(effects::mob_effect_remove(s.runtime_id, e.id, s.client_tick));
    }
    s.body.absorption = 0.0;
    s.body.gliding = false;
    s.body.spin_until = 0;
    s.body.fire_ticks = 0;
    s.body.using = None;
    s.body.send_move = true;
    let (mut key, mut killer) = (src.key, src.attacker.clone());
    if killer.is_none() {
        if let (Some(k), Some((name, at))) = (with_player(key), s.body.last_attacker.as_ref()) {
            if s.body.age < at + 200 {
                key = k;
                killer = Some(name.clone());
            }
        }
    }
    let pos = s.position;
    s.events.push(Event::Died(Death { key, killer, drops, xp, pos, fx }));
}

// ---- 入力（PlayerAuthInput） ----

/// 入力の印と動いた量から、走る・泳ぐ・ジャンプの疲れ（player.json の exhaustion_values）。
pub fn on_input(s: &mut Session, shared: &Shared, flags: u128, before: [f32; 3]) {
    let has = |f: u32| flags & (1u128 << f) != 0;
    let b = &mut s.body;
    if has(input::START_SPRINTING) {
        b.sprinting = true;
    }
    if has(input::STOP_SPRINTING) || b.food <= 6 {
        b.sprinting = false;
    }
    // ブロックの座席に乗っている人が降りる合図（Interact LeaveVehicle）を送った直後は、しゃがんでいる扱い（アドオンはしゃがみで降ろす。session.rs）
    b.sneaking = has(input::SNEAKING) || s.seat_sneak_until >= s.tick;
    // スクリプトの playerButtonInput は、ボタンの印（JumpDown・SneakDown）の変わり目で出す（events::buttons。統合版 session.rs・Java java/input.rs）
    if has(input::START_JUMPING) {
        crate::script::kevents::jump(s);
    }
    let shield = shared.tables.shield_id;
    let holds = s.inv.offhand.first().and_then(|x| x.as_ref()).is_some_and(|x| x.id == shield) || s.inv.held().is_some_and(|x| x.id == shield);
    let b = &mut s.body;
    // 盾を構える（旗 72 Blocking。前は 1 << 7 = 71 DescendThroughBlock を立てていて、実機で構えなかった）。BDS 26.70.3 はしゃがんだ
    // その tick に 72 と 73（TransitionBlocking）を立て、次の tick に 73 を消す。下ろすときは 72 を消して 73 を 1 tick（12/12 gt-join ohe）
    let now = b.sneaking && holds && b.age >= b.shield_ready && b.using.is_none();
    if now != b.blocking {
        b.block_transition_until = b.age + 2;
    }
    b.blocking = now;
    if has(input::START_SWIMMING) {
        b.swimming = true;
    }
    if has(input::STOP_SWIMMING) {
        b.swimming = false;
    }
    if has(input::START_CRAWLING) {
        b.crawling = true;
    }
    if has(input::STOP_CRAWLING) {
        b.crawling = false;
    }
    if has(input::START_GLIDING) && !b.gliding {
        // エリトラ（耐久が 2 以上残っている）を着ていなければ断る（クライアントの飛ぶ印を消す）。karo.beforeEvents.playerGlide で止めても同じ
        if elytra_ok(s, shared) && !crate::script::kevents::glide_before(s) {
            let b = &mut s.body;
            b.gliding = true;
            b.glide_ticks = 0;
        } else {
            stop_gliding(s);
        }
    }
    let b = &mut s.body;
    if has(input::STOP_GLIDING) {
        b.gliding = false;
        b.glide_ticks = 0;
    }
    // 激流: クライアントが自分で飛んで回り始めた（動きはクライアントが持つので送り返さない）
    if has(input::START_SPIN_ATTACK) {
        riptide(s, shared, false);
    }
    let b = &mut s.body;
    if has(input::STOP_SPIN_ATTACK) && b.spin_until > b.age {
        b.spin_until = b.age;
    }
    if s.game_mode == 6 {
        // スペクテイターは飛ぶのをやめられない。BDS 1.26.70.3 は StartFlying・StopFlying のたびに能力を送り直す
        if has(input::START_FLYING) || has(input::STOP_FLYING) {
            s.body.flying = true;
            s.send_abilities();
        }
    } else {
        let b = &mut s.body;
        if has(input::START_FLYING) {
            b.flying = true;
        }
        if has(input::STOP_FLYING) {
            b.flying = false;
        }
    }
    if s.dead || !takes_damage(s) {
        return;
    }
    let (dx, dz) = (s.position[0] - before[0], s.position[2] - before[2]);
    let d = (dx * dx + dz * dz).sqrt();
    // エリトラで横の壁にぶつかった: ぶつかって落ちた横の速さ ×10 − 3（Java・BDS の「運動エネルギー」）。
    // 前は「前の速さ」をそのまま使っていたので、壁に沿って滑る（速さがほとんど落ちない）と、触れている間ずっと毎 tick 当たっていた
    if s.body.gliding && has(input::HORIZONTAL_COLLISION) {
        let force = wall_force(s.body.last_hspeed, d);
        if force > 0.0 {
            let p = s.position;
            s.events.push(Event::Broadcast(super::mobs::mob_sound(if force > 4.0 { "fall.big" } else { "fall.small" }, p, "minecraft:player")));
            hurt(s, shared, force, Source::new("death.attack.flyIntoWall", false, true, false));
        }
    }
    // テレポートなどの大きな動きは速さに入れない
    s.body.last_hspeed = if d < 5.0 { d } else { 0.0 };
    // テレポートなどの大きな動きは数えない
    if d > 0.0 && d < 2.0 && !s.body.flying {
        if s.body.swimming {
            exhaust(s, shared, crate::game::bp::entity::player_vals().ex.swim * d);
        } else if s.body.sprinting && (s.position[1] - before[1]).abs() < 1e-4 {
            // 走って地面を進んだ分だけ（跳んで空中にいる間は数えない。BDS 1.26.66: 走る 100 tick で 2.77・走って跳ぶと 2.04）
            exhaust(s, shared, crate::game::bp::entity::player_vals().ex.sprint * d);
        } else if crate::game::bp::entity::player_vals().ex.walk > 0.0 && (s.position[1] - before[1]).abs() < 1e-4 {
            // 歩く（バニラの player.json は 0）
            exhaust(s, shared, crate::game::bp::entity::player_vals().ex.walk * d);
        }
    }
    if has(input::START_JUMPING) {
        let p = if s.body.sprinting { crate::game::bp::entity::player_vals().ex.sprint_jump } else { crate::game::bp::entity::player_vals().ex.jump };
        exhaust(s, shared, p);
    }
}

// ---- エリトラ・激流 ----

/// エリトラの壁の衝突の強さ: 前の tick の横の速さ − 今の横の速さ（落ちた分）×10 − 3。0 以下なら当たらない
fn wall_force(before: f32, now: f32) -> f32 {
    (before - now) * 10.0 - 3.0
}

#[cfg(test)]
mod wall_tests {
    #[test]
    fn wall_force() {
        // 壁に沿って滑る（1.5→1.45）: 当たらない
        assert!(super::wall_force(1.5, 1.45) <= 0.0);
        // 正面からぶつかって止まる（1.5→0）: 12
        assert!((super::wall_force(1.5, 0.0) - 12.0).abs() < 1e-4);
    }
}

/// 胸にエリトラを着ていて、耐久が 2 以上残っている（dragonfly の StartGliding）。
fn elytra_ok(s: &Session, shared: &Shared) -> bool {
    let Some(chest) = s.inv.armor.get(1).and_then(|x| x.as_ref()) else { return false };
    if shared.tables.name(chest.id) != "minecraft:elytra" {
        return false;
    }
    let dur = shared.tables.info(chest.id).map(|i| i.durability).unwrap_or(432);
    let dmg = chest.nbt.as_ref().and_then(|t| t.int("Damage")).unwrap_or(0) as i32;
    dur - dmg >= 2
}

/// 滑空が続けられない状態か: 足元に立てる面がある（ゲームモードによらず）・足か目が水か溶岩の中・乗っている・飛んでいる・浮遊。
fn glide_should_end(s: &Session, shared: &Shared) -> bool {
    if s.body.riding.is_some() || s.body.flying || s.body.effects.has(effects::LEVITATION) {
        return true;
    }
    let Some(w) = shared.world() else { return false };
    let get = |p: [i32; 3]| w.block_at(p, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
    let feet = s.position[1] - 1.62;
    let (x, z) = (s.position[0].floor() as i32, s.position[2].floor() as i32);
    let kinds = &shared.body.kinds;
    if [feet.floor() as i32, s.position[1].floor() as i32].iter().any(|&y| matches!(kinds.get(&get([x, y, z])), Some(Kind::Water(_) | Kind::Lava))) {
        return true;
    }
    // 足元（体の幅 0.6 の下にある箱の上面が足から 0.06 以内）。session.rs の update_fall と同じ見方
    for bx in [(s.position[0] - 0.3).floor() as i32, (s.position[0] + 0.3).floor() as i32] {
        for bz in [(s.position[2] - 0.3).floor() as i32, (s.position[2] + 0.3).floor() as i32] {
            for by in [(feet - 0.05).floor() as i32, feet.floor() as i32] {
                for b in crate::game::mobs::physics::shape_with(shared, &mut |q| get(q), [bx, by, bz], get([bx, by, bz])) {
                    let top = by as f32 + b[4];
                    let overlap = s.position[0] + 0.3 > bx as f32 + b[0] && s.position[0] - 0.3 < bx as f32 + b[3] && s.position[2] + 0.3 > bz as f32 + b[2] && s.position[2] - 0.3 < bz as f32 + b[5];
                    if overlap && (feet - top).abs() < 0.06 {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// エリトラの飛行をやめさせる（クライアントにも飛ぶ印を消した状態を送り直す）。
fn stop_gliding(s: &mut Session) {
    s.body.gliding = false;
    s.body.glide_ticks = 0;
    s.body.sent_meta = None;
}

/// エリトラで飛んでいる間の 1 tick: 脱いだら止める。サバイバルでは 1 秒に耐久 1（耐久力のエンチャントが効く）、残り 1 で止まる。
fn tick_glide(s: &mut Session, shared: &Shared) {
    if !elytra_ok(s, shared) {
        stop_gliding(s);
        return;
    }
    // クライアントが StopGliding を送らずに滑空をやめる所（着地・水・溶岩・乗る・飛ぶ・浮遊）では、こちらでも終える。
    // 前は着地（サバイバル・アドベンチャーだけ）と StopGliding でしか終えず、水に飛び込む・クリエイティブで降りるなどのあと
    // 「滑空中」が残り、あとで走る・しゃがむなど体の印を送り直すたびに滑空の印も本人へ届いて、落ちているだけで
    // 滑空に切り替わっていた（12/13 Earth「落ちると勝手に滑空」）
    if glide_should_end(s, shared) {
        stop_gliding(s);
        return;
    }
    if !takes_damage(s) {
        return;
    }
    s.body.glide_ticks += 1;
    if s.body.glide_ticks % 20 != 0 {
        return;
    }
    let Some(chest) = s.inv.armor[1].clone() else { return };
    let dur = shared.tables.info(chest.id).map(|i| i.durability).unwrap_or(432);
    s.inv.set(super::inventory::Inv::Armor, 1, damage_stack(chest, 1, dur));
    let p = super::inventory::inventory_content(super::inventory::window::ARMOUR, &s.inv.armor, &shared.tables);
    s.queue(p);
    if !elytra_ok(s, shared) {
        stop_gliding(s);
    }
}

/// そのマスに水があるか（1 層目の水・気泡・昆布・海草か、水の入ったブロックの 2 層目）
pub(crate) fn watery(shared: &Shared, (l0, l1): (u32, u32)) -> bool {
    let water = |h: u32| matches!(shared.body.kinds.get(&h), Some(Kind::Water(_)));
    water(l0) || water(l1) || matches!(super::blocks::state::short(&shared.blocks, l0), "kelp" | "seagrass")
}

/// 濡れている（体が水の中・雨が空から当たっている）。激流・コンジットパワーを使えるか。
/// 12/25 までは 1 層目の水だけを見ていて、昆布や海草の中・水の入ったブロックの中では激流が使えなかった
pub(crate) fn wet(s: &Session, shared: &Shared) -> bool {
    wet_at(shared, s.dim, [s.position[0], s.position[1] - 1.62, s.position[2]], 1.62)
}

/// 足元 p・高さ tall の体が濡れているか。今の次元（dim::enter）は dim に合わせておく
pub(crate) fn wet_at(shared: &Shared, dim: i32, p: [f32; 3], tall: f32) -> bool {
    let Some(w) = shared.world() else { return false };
    let (x, z) = (p[0].floor() as i32, p[2].floor() as i32);
    let (feet, head) = (p[1].floor() as i32, (p[1] + tall).floor() as i32);
    let get = |y: i32| w.layers_at([x, y, z], &shared.blocks, shared.air, shared.fallback_block).unwrap_or((shared.air, shared.air));
    if (feet..=head).any(|y| watery(shared, get(y))) {
        return true;
    }
    // 雨: 地上で、頭の上に当たり判定のあるブロックが無い（ネザー・エンドは降らない）
    if dim != 0 || !shared.ws.weather.lock().map(|w| w.rain).unwrap_or(false) {
        return false;
    }
    ((head + 1)..crate::world::terrain_gen::y_cur().1).all(|y| {
        let h = get(y).0;
        h == shared.air || shared.tables.blocks.get(&h).is_none_or(|p| p.boxes.is_empty())
    })
}

/// 激流のトライデントを使った: 濡れていれば向いた方へ飛び、1 秒回る（回っている間に当たったモブに 8。mobs/effect_fx.rs）。
/// send_motion: サーバーが速さを送る（クライアントが自分で飛んだ合図 START_SPIN_ATTACK のときは送らない）。
/// 速さは Java の TridentItem.releaseUsing: 3 × (1 + 段) / 4。耐久 1・音 item.trident.riptide_<段>。
pub fn riptide(s: &mut Session, shared: &Shared, send_motion: bool) -> bool {
    if s.dead || s.game_mode == 6 {
        return false;
    }
    let slot = s.inv.held_slot as usize;
    let Some(held) = s.inv.main.get(slot).cloned().flatten() else { return false };
    if shared.tables.name(held.id) != "minecraft:trident" {
        return false;
    }
    let lvl = super::enchant::level(&held, 30);
    if lvl <= 0 {
        return false;
    }
    // 同じ回転の合図が 2 回来た（放した・START_SPIN_ATTACK の両方）
    if s.body.spin_until > s.body.age + 15 {
        return true;
    }
    if !wet(s, shared) {
        return false;
    }
    s.body.using = None;
    if s.game_mode != 1 {
        let dur = shared.tables.info(held.id).map(|i| i.durability).unwrap_or(250);
        let left = damage_stack(held, 1, dur);
        let broke = left.is_none();
        s.inv.set(super::inventory::Inv::Main, slot, left);
        s.resend_slot(slot);
        if broke {
            s.events.push(Event::Equipment);
        }
    }
    s.body.spin_until = s.body.age + 20;
    s.body.spin_hit.clear();
    let p = s.position;
    let name = match lvl {
        1 => "item.trident.riptide_1",
        2 => "item.trident.riptide_2",
        _ => "item.trident.riptide_3",
    };
    s.events.push(Event::Broadcast(super::mobs::mob_sound(name, p, "minecraft:player")));
    if send_motion {
        let (y, pt) = (s.yaw.to_radians(), s.pitch.to_radians());
        let dir = [-y.sin() * pt.cos(), -pt.sin(), y.cos() * pt.cos()];
        let f = 3.0 * (1.0 + lvl.min(5) as f32) / 4.0; // オーバーエンチャントは 5 段で頭打ち
        let v = dir.map(|x| x * f);
        s.queue(pk::set_actor_motion(s.runtime_id, v, s.client_tick));
    }
    if std::env::var_os("KARO_DEBUG").is_some() {
        eprintln!("激流: {} 段 {lvl} 速さを送る={send_motion}", s.identity.display_name);
    }
    true
}

// ---- 食べる ----

/// 手で使うと着る物（防具・カメの甲羅・エリトラ）の、着る枠（0 頭・1 胴・2 脚・3 足）
pub fn armour_slot(shared: &Shared, id: i16) -> Option<usize> {
    match shared.tables.info(id).and_then(|i| i.armour.as_deref()) {
        Some("head") => Some(0),
        Some("chest") => Some(1),
        Some("legs") => Some(2),
        Some("feet") => Some(3),
        _ => match shared.tables.name(id) {
            "minecraft:turtle_helmet" => Some(0),
            "minecraft:elytra" => Some(1),
            _ => None,
        },
    }
}

/// 何もない所へ使った（UseItem の ClickAir）。食べ物なら食べ始める。食べている途中にもう一度来たら、食べ終わり。
pub fn click_air(s: &mut Session, shared: &Shared) {
    if s.dead || s.game_mode == 6 {
        return;
    }
    let Some(held) = s.inv.held().cloned() else { return };
    // 本と羽ペンを開いた（books.rs: ページの無い本に pages = [] を付けて送り直す）
    super::books::open(s, shared);
    // 防具を手で使うと着る（着ていた物と入れ替える）。BDS 1.26.66 は ClickAir で防具の欄へ移す（12/8 gt-join cmb で確かめた）
    if let Some(slot) = armour_slot(shared, held.id) {
        // 束縛の呪いの物を着ているなら着替えない（クリエイティブは外せる）。その枠に固定された物（item_lock slot）も、
        // 手の物・着ている物のどちらでも動かさない（12/21 #1613: アドオンが鯖を移る前に固定した物を、使って着替えられた）
        let slot_locked = |x: Option<&super::items::Stack>| x.is_some_and(|x| super::inventory::lock_of(x) == 1);
        if (s.game_mode != 1 && s.inv.armor[slot].as_ref().is_some_and(super::inventory::bound)) || slot_locked(Some(&held)) || slot_locked(s.inv.armor[slot].as_ref()) {
            // 画面が入れ替えを見込んでいるかもしれないので、今の中身を送り直す
            s.send_inventory(shared);
            return;
        }
        let hs = s.inv.held_slot as usize;
        let worn = s.worn();
        let old = s.inv.armor[slot].take();
        s.inv.set(super::inventory::Inv::Armor, slot, Some(held));
        s.inv.set(super::inventory::Inv::Main, hs, old);
        // 着る音（BDS 1.26.70.3 で全部の防具を測った: 素材ごとの armor.equip_*。頭は目の 0.1 下・胴と脚は足元 +0.9・靴は足元）
        s.equip_sounds(&worn, &shared.tables);
        // 変えた 2 枠だけを送る。BDS 1.26.70.3（12/17 に撮った）は、着た枠を InventorySlot(120, 枠) で送る（クライアントの見込みどおり
        // なら、これだけ。全部の窓の InventoryContent は取引を断ったときだけ）。前は InventoryContent を 4 つ送っていたが、
        // 見込みと同じ物なのでクライアントは防具の枠の番号を取り直さず、legacy の番号で指してきた（その番号は note_legacy で受ける）
        {
            use super::inventory::{inventory_slot, window};
            let (a, m) = (inventory_slot(window::ARMOUR, slot as u32, &s.inv.armor[slot], &shared.tables), inventory_slot(window::INVENTORY, hs as u32, &s.inv.main[hs], &shared.tables));
            s.queue(a);
            s.queue(m);
        }
        s.events.push(Event::Equipment);
        return;
    }
    // パックが新しい形式で定義し直したバニラの物は、バニラの使い方（投げる・釣る・弓など）をしない（BDS と同じ。名前を空にして下の分かれ道に当てない）
    let vname = if shared.tables.replaced.contains(&held.id) { "" } else { shared.tables.name(held.id) };
    // 釣り竿: 投げる・巻く（mobs/fishing.rs）
    if vname == "minecraft:fishing_rod" {
        if s.body.age >= s.body.rod_ready {
            s.body.rod_ready = s.body.age + 4;
            s.events.push(Event::Fish);
        }
        return;
    }
    // 投げる物: すぐ投げる（パールは 1 秒待つ）
    if let Some(kind) = super::mobs::thrown::Kind::of(vname, held.meta) {
        if kind == super::mobs::thrown::Kind::Pearl {
            if s.body.age < s.body.pearl_ready {
                return;
            }
            s.body.pearl_ready = s.body.age + 20;
        }
        if s.game_mode != 1 {
            let slot = s.inv.held_slot as usize;
            let mut h = held.clone();
            h.count -= 1;
            s.inv.set(super::inventory::Inv::Main, slot, (h.count > 0).then_some(h));
            s.resend_slot(slot);
            if s.inv.main[slot].is_none() {
                s.events.push(Event::Equipment);
            }
        }
        s.events.push(Event::Throw(kind));
        return;
    }
    let hname_full = shared.tables.name(held.id);
    // 行動パックの throwable・shooter・cooldown（bp/item.rs）
    if let Some(x) = crate::game::bp::item::get(hname_full) {
        if crate::game::bp::item::cooling(s.runtime_id, x, s.body.age) {
            return;
        }
        if let (Some(p), Some(pw)) = (&x.projectile, x.throw_power) {
            if s.game_mode != 1 {
                let slot = s.inv.held_slot as usize;
                let mut h = held.clone();
                h.count -= 1;
                s.inv.set(super::inventory::Inv::Main, slot, (h.count > 0).then_some(h));
                s.resend_slot(slot);
            }
            crate::game::bp::item::start_cooldown(s.runtime_id, x, s.body.age);
            s.events.push(Event::BpShoot(p.clone(), pw));
            return;
        }
        if !x.ammo.is_empty() {
            if s.body.using.is_some_and(|u| u.1 == held.id) {
                // 2 回目の ClickAir は放したのと同じ（release で撃つ）
                return;
            }
            s.body.using = Some((s.body.age, held.id));
            return;
        }
        // 食べ物でない use_modifiers の物（Earth のワイヤー機動装置 mc:wire_gear など）: 使い始め。
        // 使う時間が過ぎたら tick_all が itemCompleteUse を出す（BDS 1.26.66: ClickAir だけで itemUse → itemStartUse → itemCompleteUse）
        if let Some(t) = x.use_ticks {
            if !shared.body.foods.by_id.contains_key(&held.id) {
                if !s.body.using.is_some_and(|u| u.1 == held.id) {
                    s.body.using = Some((s.body.age, held.id));
                    crate::script::events::item_use(crate::script::events::k::USE_START, s, shared, Some(&held), t as i64);
                }
                return;
            }
        }
    }
    // エンダーアイ: 要塞へ投げる（mobs/eye.rs。減らすのもそちら）
    let hname = vname;
    if hname == "minecraft:ender_eye" {
        if s.body.age >= s.body.pearl_ready {
            s.body.pearl_ready = s.body.age + 4;
            s.events.push(Event::EnderEye(s.inv.held_slot));
        }
        return;
    }
    // 白紙の地図 → 描いた地図（maps.rs）
    if hname == "minecraft:empty_map" {
        if super::maps::use_empty(s, shared) {
            // 地図ができた音（BDS 1.26.70.3: 目のあるブロックの角から）
            let at = [s.position[0].floor(), s.position[1].floor(), s.position[2].floor()];
            s.events.push(Event::Broadcast(super::mobs::mob_sound("ui.cartography_table.take_result", at, "")));
        }
        return;
    }
    // クロスボウ: 込めてあれば撃つ。引いている途中の 2 回目なら、引き終わっていれば込める。なければ引き始める
    if hname == "minecraft:crossbow" {
        if s.body.xbow_shot == s.body.age + 1 {
            return;
        }
        if super::mobs::arrows::charged(&held, &shared.tables).is_some() {
            s.body.xbow_shot = s.body.age + 1;
            s.body.using = None;
            s.events.push(Event::CrossbowShoot);
            return;
        }
        if let Some((start, id)) = s.body.using {
            if id == held.id {
                s.body.using = None;
                if xbow_drawn(s, start, &held) {
                    super::mobs::arrows::crossbow_load(s, shared);
                }
                return;
            }
        }
        if s.game_mode == 1 || has_crossbow_ammo(s, shared) {
            s.body.using = Some((s.body.age, held.id));
            s.body.xbow_ctick = s.client_tick;
            crate::script::events::item_use(crate::script::events::k::USE_START, s, shared, Some(&held), use_len(shared, &held));
            let p = [s.position[0], s.position[1] - 1.62 + 0.9, s.position[2]];
            s.events.push(Event::Broadcast(super::mobs::mob_sound("crossbow.loading.start", p, "")));
        }
        return;
    }
    // 槍: 構える（構えて走ると突進で当たる。spear.rs。放すまで続く）
    if super::spear::kinetic(hname).is_some() {
        if !s.body.using.is_some_and(|u| u.1 == held.id) {
            s.body.using = Some((s.body.age, held.id));
            crate::script::events::item_use(crate::script::events::k::USE_START, s, shared, Some(&held), 72000);
        }
        return;
    }
    // トライデント: 構える（放すと投げる。激流つきは投げずに、濡れていれば自分が飛ぶ）
    if hname == "minecraft:trident" {
        let fresh = !s.body.using.is_some_and(|u| u.1 == held.id);
        s.body.using = Some((s.body.age, held.id));
        if fresh {
            crate::script::events::item_use(crate::script::events::k::USE_START, s, shared, Some(&held), use_len(shared, &held));
        }
        return;
    }
    // 花火: エリトラで飛んでいるときだけ、付いて進む
    if hname == "minecraft:firework_rocket" {
        if s.body.gliding && elytra_ok(s, shared) {
            if s.game_mode != 1 {
                let slot = s.inv.held_slot as usize;
                let mut h = held.clone();
                h.count -= 1;
                s.inv.set(super::inventory::Inv::Main, slot, (h.count > 0).then_some(h));
                s.resend_slot(slot);
            }
            s.events.push(Event::Firework(None, held.nbt.clone()));
        }
        return;
    }
    // ヤギの角笛: 楽器の音を鳴らす（7 秒待ち。PlayerStartItemCooldown で手の絵も待たせる）
    if hname == "minecraft:goat_horn" {
        // 「使っている」の印が立つ（BDS 1.26.70.3。待ちの間に押しても立つ。放すか 7 秒で解く）
        s.body.using = Some((s.body.age, held.id));
        if s.body.age < s.body.horn_ready {
            return;
        }
        s.body.horn_ready = s.body.age + HORN_COOLDOWN as u64;
        crate::script::events::item_use(crate::script::events::k::USE_START, s, shared, Some(&held), use_len(shared, &held));
        let i = horn_instrument(&held);
        s.queue(crate::proto::packets::packet(176, |w| {
            w.string("goat_horn").vari32(HORN_COOLDOWN);
        }));
        // 音は目の 0.1 下から（BDS 1.26.70.3）
        let p = [s.position[0], s.position[1] - 0.1, s.position[2]];
        s.events.push(Event::Broadcast(super::mobs::mob_sound(&format!("horn_call{i}"), p, "minecraft:player")));
        return;
    }
    // 望遠鏡: のぞいている間「使っている」の印が立つ（BDS 1.26.70.3。放すと解く）
    if hname == "minecraft:spyglass" {
        let fresh = !s.body.using.is_some_and(|u| u.1 == held.id);
        s.body.using = Some((s.body.age, held.id));
        if fresh {
            crate::script::events::item_use(crate::script::events::k::USE_START, s, shared, Some(&held), use_len(shared, &held));
        }
        return;
    }
    let potion = hname == "minecraft:potion" || hname == "minecraft:ominous_bottle";
    // 弓: 引き始める（サバイバルでは矢が要る）
    if vname == "minecraft:bow" {
        if s.game_mode == 1 || has_arrow(s, shared) {
            s.body.using = Some((s.body.age, held.id));
            crate::script::events::item_use(crate::script::events::k::USE_START, s, shared, Some(&held), 72000);
        }
        return;
    }
    let foods = &shared.body.foods;
    let milk = !vname.is_empty() && foods.milk == Some(held.id);
    let Some(use_ticks) = foods.by_id.get(&held.id).map(|f| f.use_ticks).or((milk || potion).then_some(32)) else { return };
    if std::env::var_os("KARO_DEBUG").is_some() {
        eprintln!("食べる: {} ClickAir age={} using={:?}", s.identity.display_name, s.body.age, s.body.using);
    }
    if let Some((start, id)) = s.body.using {
        if id == held.id {
            // 時間が足りていれば食べる（遅れのぶん 4 tick の余裕）。食べ終わったら「使っている」を解く
            // （押し続けているなら、次の ClickAir で食べ始めたことにする: last_consume）
            if s.body.age + 4 >= start + use_ticks as u64 {
                consume(s, shared);
                s.body.using = None;
                s.body.last_consume = Some((s.body.age, held.id));
            }
            return;
        }
    }
    // コーラスフルーツは食べてから 1 秒は次を食べ始められない（持ち物の中の分も全部。https://minecraft.wiki/w/Chorus_Fruit）
    if hname == "minecraft:chorus_fruit" && s.body.age < s.body.chorus_ready {
        s.body.using = None;
        s.body.last_consume = None;
        s.resend_slot(s.inv.held_slot as usize);
        return;
    }
    // 押し続けて 2 個目を食べ終わった（前に食べ終わってから、使う時間が過ぎている）
    let always = milk || potion || foods.by_id.get(&held.id).is_some_and(|f| f.can_always_eat);
    if let Some((t, id)) = s.body.last_consume {
        if id == held.id && s.body.age + 4 >= t + use_ticks as u64 && s.body.age <= t + use_ticks as u64 + 8 {
            // 満腹になったら、押し続けていても次は食べない（12/12 資源4: 満腹のあとも食べ物が減り続けた）
            if !always && takes_damage(s) && s.body.food >= 20 {
                s.body.last_consume = None;
                s.resend_slot(s.inv.held_slot as usize);
                return;
            }
            consume(s, shared);
            s.body.last_consume = Some((s.body.age, held.id));
            return;
        }
    }
    if !always && takes_damage(s) && s.body.food >= 20 {
        s.resend_slot(s.inv.held_slot as usize);
        return;
    }
    s.body.using = Some((s.body.age, held.id));
    crate::script::events::item_use(crate::script::events::k::USE_START, s, shared, Some(&held), use_ticks as i64);
}

/// ヤギの角笛の待ち（tick）
const HORN_COOLDOWN: i32 = 140;

/// ヤギの角笛の楽器（0 ponder〜7 dream）。統合版は meta、NBT の instrument（"minecraft:ponder_goat_horn" など）があればそちら。
pub fn horn_instrument(h: &super::items::Stack) -> u32 {
    const NAMES: [&str; 8] = ["ponder", "sing", "seek", "feel", "admire", "call", "yearn", "dream"];
    if let Some(n) = h.nbt.as_ref().and_then(|t| t.str("instrument")) {
        let n = n.trim_start_matches("minecraft:").trim_end_matches("_goat_horn");
        if let Some(i) = NAMES.iter().position(|x| *x == n) {
            return i as u32;
        }
    }
    h.meta.min(7)
}

/// 使い始めの長さ（itemStartUse の useDuration）。放した・やめた知らせには、ここから使った tick を引いた残りを渡す。
/// BDS 1.26.70.3（12/25 par/bp/KaroMsA）: 弓・トライデント・望遠鏡 72000、クロスボウ 25、角笛 20、食べ物は食べる時間。9 tick で放すと 71991・16・23
pub(crate) fn use_len(shared: &Shared, st: &super::items::Stack) -> i64 {
    if let Some(f) = shared.body.foods.by_id.get(&st.id) {
        return f.use_ticks as i64;
    }
    let name = shared.tables.name(st.id);
    if let Some(t) = crate::game::bp::item::get(name).and_then(|x| x.use_ticks) {
        return t as i64;
    }
    match name {
        "minecraft:crossbow" => super::mobs::arrows::charge_ticks(st) as i64,
        "minecraft:goat_horn" => 20,
        "minecraft:potion" | "minecraft:ominous_bottle" => 32,
        _ if shared.body.foods.milk == Some(st.id) => 32,
        _ => 72000,
    }
}

/// 使うのをやめた知らせ。let_go = 放した（itemReleaseUse と itemStopUse）。違えば、持ち替えた・手の物が無くなった（itemStopUse だけ）
fn tell_stop(s: &Session, shared: &Shared, let_go: bool) {
    use crate::script::events as ev;
    let Some((start, id)) = s.body.using else { return };
    if !ev::wants_any(&[ev::k::USE_REL, ev::k::USE_STOP]) {
        return;
    }
    // 角笛の待ちの間に押したのは、使い始めていない（BDS も itemUse だけ）
    if shared.tables.name(id) == "minecraft:goat_horn" && s.body.horn_ready != start + HORN_COOLDOWN as u64 {
        return;
    }
    let kept = s.body.using_item.as_ref().filter(|x| x.0 == start && x.1.id == id).map(|x| &x.1);
    let h = s.inv.held().filter(|h| h.id == id).or(kept).cloned();
    let left = (h.as_ref().map_or(0, |h| use_len(shared, h)) - s.body.age.saturating_sub(start) as i64).max(0);
    if let_go {
        ev::item_use(ev::k::USE_REL, s, shared, h.as_ref(), left);
    }
    ev::item_stop(s, shared, h.as_ref(), left);
}

/// 使っている途中で、放さずにやめた（Java の人が使いながら持ち替えた・左手と入れ替えた・捨てた。Java のクライアントは何も知らせない）。
/// 弓は撃たず、食べ物は減らない。スクリプトへは itemStopUse だけを出す
pub fn stop_using(s: &mut Session, shared: &Shared) {
    s.body.last_consume = None;
    tell_stop(s, shared, false);
    s.body.using = None;
}

/// 使うのをやめた（ReleaseItem）。action 1 = 食べ終わった。
pub fn release(s: &mut Session, shared: &Shared, action: i32) {
    if std::env::var_os("KARO_DEBUG").is_some() {
        eprintln!("食べる: {} Release action={action} age={} using={:?}", s.identity.display_name, s.body.age, s.body.using);
    }
    s.body.last_consume = None;
    if let Some((start, id)) = s.body.using {
        let held_now = s.inv.held().is_some_and(|h| h.id == id);
        // スクリプトの itemReleaseUse（放した）・itemStopUse（やめた）
        tell_stop(s, shared, true);
        // クロスボウ: 引き終わってから放したら込める
        if shared.tables.name(id) == "minecraft:crossbow" {
            s.body.using = None;
            if held_now && s.inv.held().cloned().is_some_and(|h| xbow_drawn(s, start, &h)) {
                super::mobs::arrows::crossbow_load(s, shared);
            }
            return;
        }
        // トライデント: 0.5 秒以上構えてから放したら投げる（激流つきは飛ぶ）
        if shared.tables.name(id) == "minecraft:trident" {
            s.body.using = None;
            if held_now && s.body.age >= start + 10 {
                if s.inv.held().is_some_and(|h| super::enchant::level(h, 30) > 0) {
                    riptide(s, shared, true);
                } else {
                    s.events.push(Event::ThrowTrident);
                }
            }
            return;
        }
        // 行動パックの shooter: 引いた長さで強さ（scale_power_by_draw_duration）、ammunition を 1 つ使う
        if let Some(x) = crate::game::bp::item::get(shared.tables.name(id)).filter(|x| !x.ammo.is_empty()) {
            s.body.using = None;
            if held_now {
                bp_shoot(s, shared, x, s.body.age.saturating_sub(start) as u32);
            }
            return;
        }
        if shared.tables.name(id) == "minecraft:bow" {
            s.body.using = None;
            // 引いた長さ（Java/統合版と同じ式）: f = t/20、力 = (f² + 2f)/3（最大 1）
            let f = (s.body.age.saturating_sub(start)) as f32 / 20.0;
            let power = ((f * f + 2.0 * f) / 3.0).min(1.0);
            if power >= 0.1 && s.inv.held().is_some_and(|h| h.id == id) {
                s.events.push(Event::Shoot(power));
            }
            return;
        }
    }
    if let Some((start, id)) = s.body.using.take() {
        let use_ticks = shared.body.foods.by_id.get(&id).map(|f| f.use_ticks).unwrap_or(32);
        if action == 1 && s.inv.held().is_some_and(|h| h.id == id) && s.body.age + 4 >= start + use_ticks as u64 {
            consume(s, shared);
        }
    }
}

/// 使う時間が過ぎたら食べ終わる（毎 tick。Java の人は java/mod.rs の tick からも呼ぶ）。
/// BDS 1.26.70.3 で測った: 統合版も、押し続けるだけで（もう一度使う合図が無くても）サーバーが時間で食べ終える。
/// 12/10 までは統合版の人は 2 回めの ClickAir を待っていて、来なければ食べ終わらなかった。
pub fn java_finish_use(s: &mut Session, shared: &Shared) {
    let Some((start, id)) = s.body.using else { return };
    let name = shared.tables.name(id);
    let foods = &shared.body.foods;
    let drink = foods.milk == Some(id) || name == "minecraft:potion" || name == "minecraft:ominous_bottle";
    let Some(use_ticks) = foods.by_id.get(&id).map(|f| f.use_ticks).or(drink.then_some(32)) else { return };
    if s.body.age >= start + use_ticks as u64 {
        if s.inv.held().is_some_and(|h| h.id == id) {
            consume(s, shared);
            s.body.last_consume = Some((s.body.age, id));
        }
        s.body.using = None;
    }
}

/// コーラスフルーツのコーラス待ち（tick）。バニラの chorus_fruit は minecraft:food の cooldown_time 20・cooldown_type chorusfruit
/// （data/vanilla/1.26.66/bp/items/chorus_fruit.json）。出典: https://minecraft.wiki/w/Chorus_Fruit （使うたびに 1 秒の待ち・持ち物の中の分も全部）
const CHORUS_COOLDOWN: u64 = 20;

/// コーラスフルーツの行き先を決める（外に副作用なし。試験できるように分けてある）。
/// 出典: https://minecraft.wiki/w/Chorus_Fruit ・Java の LivingEntity.randomTeleport（エンダーマンと同じ決め方）:
/// まわり ±8 の x・y・z を 16 回まで試す。y は ±8 を整数で振って世界の高さに収める。そこから下が動きを止める物（当たり箱がある）まで下り、
/// その足の位置に体（幅 0.6・高さ 1.8）の箱を置いて、ブロックの当たり箱と重ならず、水・溶岩に触れないときだけ飛ぶ。
/// x・z は小数のまま（ブロックの真ん中ではない）なので、箱の幅ぶんの隣のブロックも調べる。
/// boxes_at: ブロックの当たり箱（0〜1 の座標） / liquid_at: 水か溶岩か / range: 次元の高さ（下端, 上端の次）
fn chorus_spot(
    feet: [f32; 3],
    rnd: &mut dyn FnMut() -> f32,
    boxes_at: &dyn Fn([i32; 3]) -> Vec<[f32; 6]>,
    liquid_at: &dyn Fn([i32; 3]) -> bool,
    range: (i32, i32),
) -> Option<[f32; 3]> {
    let (lo, hi) = range;
    for _ in 0..16 {
        let x = feet[0] + (rnd() - 0.5) * 16.0;
        let z = feet[2] + (rnd() - 0.5) * 16.0;
        let mut y = (feet[1].floor() as i32 + (rnd() * 16.0) as i32 - 8).clamp(lo, hi - 1);
        let (bx, bz) = (x.floor() as i32, z.floor() as i32);
        while y > lo && boxes_at([bx, y - 1, bz]).is_empty() {
            y -= 1;
        }
        // 立てる物の上で、液体の中ではない（床が世界の底の外なら立てない）
        if boxes_at([bx, y - 1, bz]).is_empty() || y + 2 > hi {
            continue;
        }
        let (x0, x1, z0, z1) = (x - 0.3, x + 0.3, z - 0.3, z + 0.3);
        let (y0, y1) = (y as f32, y as f32 + 1.8);
        let mut ok = true;
        'cells: for cx in x0.floor() as i32..=x1.floor() as i32 {
            for cz in z0.floor() as i32..=z1.floor() as i32 {
                for cy in y..=(y1.floor() as i32) {
                    if liquid_at([cx, cy, cz]) {
                        ok = false;
                        break 'cells;
                    }
                    for b in boxes_at([cx, cy, cz]) {
                        let hit = x0 < cx as f32 + b[3] && x1 > cx as f32 + b[0] && z0 < cz as f32 + b[5] && z1 > cz as f32 + b[2] && y0 < cy as f32 + b[4] && y1 > cy as f32 + b[1];
                        if hit {
                            ok = false;
                            break 'cells;
                        }
                    }
                }
            }
        }
        if ok {
            return Some([x, y as f32, z]);
        }
    }
    None
}

/// コーラスフルーツ: まわり ±8 のどこかへ飛ぶ（16 回まで。行き先の決め方は chorus_spot）。
/// 音は元いた所と行き先の目の高さで teleport（BDS 1.26.70.3）。karo の playerWarp（ChorusFruit）を通す。
/// 乗り物に乗っていたら先に降りる（Java 16w21a: 乗っている物から離れて飛ぶ）。落下の高さは teleport が 0 に戻す。
fn chorus_teleport(s: &mut Session, shared: &Shared) {
    // 食べるたびに 1 秒の待ち（飛べなくても始まる。クライアントの手の絵も PlayerStartItemCooldown で待たせる）
    s.body.chorus_ready = s.body.age + CHORUS_COOLDOWN;
    s.queue(crate::proto::packets::packet(176, |w| {
        w.string("chorusfruit").vari32(CHORUS_COOLDOWN as i32);
    }));
    let Some(w) = shared.world() else { return };
    let get = |p: [i32; 3]| w.block_at(p, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
    let boxes_at = |p: [i32; 3]| shared.tables.boxes(get(p), shared.air);
    let liquid_at = |p: [i32; 3]| {
        let h = get(p);
        h != shared.air && shared.blocks.by_hash(h).is_some_and(|b| matches!(b.name.as_str(), "minecraft:water" | "minecraft:flowing_water" | "minecraft:lava" | "minecraft:flowing_lava"))
    };
    let old = s.position;
    let feet = [old[0], old[1] - 1.62, old[2]];
    let spot = chorus_spot(feet, &mut || s.body.rng.f32(), &boxes_at, &liquid_at, crate::world::terrain_gen::y_cur());
    let Some(mut to) = spot else { return };
    // karo の playerWarp（before で取消・行き先の書き換え、after。script/kevents_dmg.rs）
    if crate::script::kevents_dmg::warp_before(s, &mut to, "ChorusFruit") {
        return;
    }
    let dest = [to[0], to[1] + 1.62, to[2]];
    if s.body.riding.is_some() && s.block_seat.is_none() {
        // 乗り物から降ろして（降りた所へ移されるので）、そのあとで行き先へ
        s.events.push(Event::DismountTp(dest));
    }
    s.teleport(dest);
    crate::script::kevents_dmg::warped(s, feet, to, "ChorusFruit");
    let new = s.position;
    s.events.push(Event::Broadcast(super::mobs::mob_sound("teleport", old, "minecraft:player")));
    s.events.push(Event::Broadcast(super::mobs::mob_sound("teleport", new, "minecraft:player")));
}

/// 怪しげなシチューの効果（meta 0〜12 → 効果の番号・tick）。BDS 1.26.70.3 で 1 つずつ食べて測った（13 以上は効果なし）。
/// 0 ポピー 暗視・1 ヤグルマギク 跳躍・2 チューリップ 弱体・3 ヒナソウ 盲目・4 スズラン 毒・5 タンポポ/6 ヒスイラン 満腹・
/// 7 アリウム 耐火・8 フランスギク 再生・9 ウィザーローズ 衰弱・10 トーチフラワー 暗視・11 開いた/12 閉じたアイブロッサム 盲目/吐き気
const STEW: [(i32, i32); 13] = [(16, 100), (8, 100), (18, 140), (15, 140), (19, 220), (23, 6), (23, 6), (12, 60), (10, 140), (20, 140), (16, 100), (15, 140), (9, 140)];

/// 口の前（飲み終わりの音の位置）
fn mouth(s: &Session) -> [f32; 3] {
    let yaw = s.yaw.to_radians();
    [s.position[0] - yaw.sin() * 0.2, s.position[1] - 0.2, s.position[2] + yaw.cos() * 0.2]
}

/// 手に持つ食べ物を 1 つ食べる。
fn consume(s: &mut Session, shared: &Shared) {
    let slot = s.inv.held_slot as usize;
    let Some(held) = s.inv.main[slot].clone() else { return };
    if std::env::var_os("KARO_DEBUG").is_some() {
        eprintln!("食べる: {} が {} を食べた（満腹度 {}）", s.identity.display_name, shared.tables.name(held.id), s.body.food);
    }
    // スクリプトの itemCompleteUse
    let used = s.body.using.map(|u| (s.body.age.saturating_sub(u.0)) as i64).unwrap_or(0);
    crate::script::events::item_use(crate::script::events::k::USE_DONE, s, shared, Some(&held), used);
    let foods = &shared.body.foods;
    let leftover;
    if foods.milk == Some(held.id) {
        for e in s.body.effects.list.clone() {
            s.remove_effect(e.id);
        }
        leftover = foods.bucket;
    } else if shared.tables.name(held.id) == "minecraft:ominous_bottle" {
        // 不吉な瓶: 不吉な予感（強さ = meta 0〜4、100 分）。瓶は残らない
        s.add_effect(effects::BAD_OMEN, held.meta.min(4) as i32, 120000, true);
        // 音は口の前（目の 0.2 下・向いている方へ 0.2。BDS 1.26.70.3）
        let at = mouth(s);
        s.events.push(Event::Broadcast(super::mobs::mob_sound("apply_effect.bad_omen", at, "minecraft:player")));
        s.events.push(Event::Broadcast(super::mobs::mob_sound("ominous_bottle.end_use", at, "")));
        leftover = None;
    } else if shared.tables.name(held.id) == "minecraft:potion" {
        for (id, amp, ticks) in effects::potion_effects(held.meta) {
            s.add_effect(id, amp, ticks, true);
        }
        let at = mouth(s);
        s.events.push(Event::Broadcast(super::mobs::mob_sound("bottle.empty", at, "")));
        leftover = shared.tables.by_name("minecraft:glass_bottle").map(|i| i.id);
    } else if let Some(f) = foods.by_id.get(&held.id).cloned() {
        if shared.tables.name(held.id) == "minecraft:chorus_fruit" {
            chorus_teleport(s, shared);
        }
        // 怪しげなシチュー: 材料の花（meta）で効果が決まる
        if shared.tables.name(held.id) == "minecraft:suspicious_stew" {
            if let Some((id, ticks)) = STEW.get(held.meta as usize).copied() {
                s.add_effect(id, 0, ticks, true);
            }
        }
        // げっぷ（目の 0.1 下。BDS 1.26.70.3: 食べ物はどれも burp。牛乳は音なし）
        let at = [s.position[0], s.position[1] - 0.1, s.position[2]];
        s.events.push(Event::Broadcast(super::mobs::mob_sound("burp", at, "minecraft:player")));
        saturate(s, f.nutrition, f.saturation);
        for e in &f.effects {
            if s.body.rng.f32() < e.chance {
                s.add_effect(e.id, e.amplifier, e.ticks, true);
            }
        }
        for id in &f.remove_effects {
            s.remove_effect(*id);
        }
        leftover = f.converts_to;
    } else {
        return;
    }
    if s.game_mode != 1 {
        let mut h = held;
        h.count = h.count.saturating_sub(1);
        let rest = (h.count > 0).then_some(h);
        let empty = rest.is_none();
        s.inv.set(super::inventory::Inv::Main, slot, rest);
        if let Some(id) = leftover {
            let st = super::items::Stack { id, meta: 0, count: 1, block_rid: 0, nbt: None, stack_id: 0 };
            if empty {
                s.inv.set(super::inventory::Inv::Main, slot, Some(st));
            } else {
                let (rest, touched) = s.inv.add(st, &shared.tables);
                for t in touched {
                    s.resend_slot(t);
                }
                if let Some(r) = rest {
                    s.events.push(Event::Drop(vec![r]));
                }
            }
        }
        s.resend_slot(slot);
        s.events.push(Event::Equipment);
    }
}

// ---- 毎 tick ----

/// 頭がつかえて足もとが空いている（サーバーが這う姿勢にする所。look_around の説明を参照）。
fn forced_crawl(s: &Session, shared: &Shared, get: &dyn Fn([i32; 3]) -> u32) -> bool {
    let (x, z) = (s.position[0], s.position[2]);
    let feet = s.position[1] - 1.62;
    let (bx, bz) = (x.floor() as i32, z.floor() as i32);
    let fy = feet - feet.floor();
    let (lx, lz) = (x - bx as f32, z - bz as f32);
    let in_foot = |b: &[f32; 6]| b[0] < lx + 0.3 && b[3] > lx - 0.3 && b[2] < lz + 0.3 && b[5] > lz - 0.3;
    let boxes = |r: u32| shared.tables.blocks.get(&r).map(|p| p.boxes.as_slice()).unwrap_or(&[]);
    let feet_free = !boxes(get([bx, feet.floor() as i32, bz])).iter().any(|b| in_foot(b) && b[1] < fy + 0.6 && b[4] > fy);
    let head_low = boxes(get([bx, (feet + 1.0).floor() as i32, bz])).iter().any(|b| in_foot(b) && b[1] <= 0.01);
    feet_free && head_low
}

/// 体が横になっている（泳ぐ・這う・エリトラで滑空・頭がつかえて這わされる）。このときの体は高さ 0.6・目は足もと +0.4。
/// 出典: https://minecraft.wiki/w/Player （Hitbox: Gliding, swimming, or crawling 0.6×0.6・Trivia: eye height 0.4 m when swimming, crawling, or gliding）
pub fn low_pose(s: &Session, shared: &Shared) -> bool {
    if s.body.swimming || s.body.crawling || s.body.gliding {
        return true;
    }
    let Some(w) = shared.world() else { return false };
    let get = |p: [i32; 3]| w.block_at(p, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
    forced_crawl(s, shared, &get)
}

/// 本当の目の高さ（位置はいつも足もと +1.62 で届くので、体が横になっているときは足もと +0.4、しゃがむと +1.27 に直す）。
/// BDS 1.26.70.3（12/23・gt-ops/OpTs・OpTt）: getHeadLocation は立ち 1.52・しゃがみ 1.17・はう 0.3（目の 0.1 下）。トライデント・弓・
/// クロスボウ・雪玉・卵・真珠・瓶・釣り竿とも、その分だけ下から出る。前は立った高さのままで、しゃがむと照準の上へ飛び（#1610）、
/// はっていると天井の中から出て、その場で刺さっていた
pub fn eye_pos(s: &Session, shared: &Shared) -> [f32; 3] {
    let p = s.position;
    if low_pose(s, shared) {
        [p[0], p[1] - 1.62 + 0.4, p[2]]
    } else if s.body.sneaking {
        [p[0], p[1] - 1.62 + 1.27, p[2]]
    } else {
        p
    }
}

/// 周りのブロックを見る（体の箱に重なるブロック・目の高さ・足の下）。
fn look_around(s: &Session, shared: &Shared) -> Env {
    let mut env = Env::default();
    let Some(w) = shared.world() else { return env };
    let get = |p: [i32; 3]| w.block_at(p, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
    let kinds = &shared.body.kinds;
    let (x, z) = (s.position[0], s.position[2]);
    let feet = s.position[1] - 1.62;
    // 泳ぐ・滑空中は体が横になり、目は足元から 0.4（Java の Pose.SWIMMING の目の高さ）。位置（足元 +1.62）のままだと、
    // 深さ 1 の水を泳いでいても目が水の上に出て息ができた（12/12 資源4）
    // 這うときも同じ（BDS 1.26.70.3: 頭の高さに石があっても這っていれば窒息しない）
    // 頭がつかえて足もとが空いていれば這う姿勢になる（BDS 1.26.70.3 はサーバーが決める。這う合図を送らない bot でも、
    // 足 +1.0 のマスに底から当たり判定がある＝石・下付きハーフ・階段・柵・ろうそくなどで、足のマスが空いていれば
    // 息は足もと +0.4 で決まり、石でも窒息しなかった。上付きハーフ・ドア・はしご・看板・昆布では這わない）
    let (bx, bz) = (x.floor() as i32, z.floor() as i32);
    let boxes = |r: u32| shared.tables.blocks.get(&r).map(|p| p.boxes.as_slice()).unwrap_or(&[]);
    let forced_crawl = forced_crawl(s, shared, &get);
    let eye = if s.body.swimming || s.body.gliding || s.body.crawling || forced_crawl { feet + 0.4 } else { s.position[1] };
    // 2 層目が水か（水を含んだブロック）
    let wet_l1 = |p: [i32; 3]| {
        let (_, l1) = w.layers_at(p, &shared.blocks, shared.air, shared.fallback_block).unwrap_or((shared.air, shared.air));
        matches!(kinds.get(&l1), Some(Kind::Water(_)))
    };
    // 体の箱（幅 0.6・高さ 1.8）を少し広げて重なるブロック
    let (x0, x1) = ((x - 0.31).floor() as i32, (x + 0.31).floor() as i32);
    let (z0, z1) = ((z - 0.31).floor() as i32, (z + 0.31).floor() as i32);
    let (y0, y1) = ((feet + 0.01).floor() as i32, (feet + 1.79).floor() as i32);
    // 体の箱（半幅 0.3）がそのマスに重なるか（上の 0.31 の広げ分だけで入ったマスは除く）
    let touches = |bx: i32, bz: i32| (x - 0.299) < (bx + 1) as f32 && (x + 0.299) > bx as f32 && (z - 0.299) < (bz + 1) as f32 && (z + 0.299) > bz as f32;
    for bx in x0..=x1 {
        for bz in z0..=z1 {
            for by in y0..=y1 {
                let h = get([bx, by, bz]);
                let inside = bx == x.floor() as i32 && bz == z.floor() as i32;
                let Some(k) = kinds.get(&h) else {
                    env.snow |= inside && h != shared.air && shared.blocks.by_hash(h).is_some_and(|b| b.name == "minecraft:powder_snow");
                    continue;
                };
                match *k {
                    // 溶岩は体の箱がかかるマスなら（12/12 資源4: 流れた溶岩の端で燃えないかの指摘。前は足の高さだけ広く見ていた）
                    Kind::Lava => env.lava |= touches(bx, bz),
                    Kind::Water(_) if by == y0 && inside => env.water_feet = true,
                    Kind::CauldronLava if by == y0 && inside => env.lava = true,
                    Kind::CauldronWater if by == y0 && inside => env.cauldron = Some([bx, by, bz]),
                    // 火は体の箱（幅 0.6）がかかるマスなら燃える（12/12 資源4: ブロックの端に立つと燃えなかった）。焚き火は真ん中で踏んだときだけ
                    Kind::Fire(d) if touches(bx, bz) => {
                        env.fire = env.fire.max(d);
                        env.flame = true;
                    }
                    // 水を含んだ焚き火では燃えない（BDS 1.26.70.3: 水の中に置いた焚き火に入っても傷を受けなかった）
                    Kind::Campfire(d) if inside && !wet_l1([bx, by, bz]) => env.fire = env.fire.max(d),
                    Kind::Cactus => env.cactus = true,
                    Kind::SweetBerry(g) if touches(bx, bz) && g > 0 => env.berry = true,
                    // ウィザーローズは体の箱がかかるマスなら（足元でも顔の高さでも。BDS 1.26.70.3: 横に 0.05 かかると付き、0.1 離れると付かない）
                    Kind::WitherRose if touches(bx, bz) => env.wither_rose = true,
                    _ => {}
                }
            }
        }
    }
    // 目の高さ（溺れる・窒息）
    let ep = [x.floor() as i32, eye.floor() as i32, z.floor() as i32];
    let (eh, eh2) = w.layers_at(ep, &shared.blocks, shared.air, shared.fallback_block).unwrap_or((shared.air, shared.air));
    let ename = shared.blocks.by_hash(eh).map(|b| b.name.as_str()).unwrap_or("");
    // dragonfly の insideOfWater: 水面の高さより目が下なら水の中（BDS 1.26.70.3 で測った: 深さ 4 の流れで目 0.5・深さ 2 で目 0.75 も水の中）
    let under = |depth: u8| {
        let d = if depth >= 8 { 1.0 } else { depth as f32 + 1.0 };
        eye < (ep[1] + 1) as f32 - (d / 9.0 - 0.111_111_11)
    };
    match kinds.get(&eh) {
        // 泡の柱の中は息ができる（水流エレベーターで溺れない。Java・統合版とも泡の柱で空気が戻る）
        Some(Kind::Water(_)) if ename == "minecraft:bubble_column" => {}
        Some(Kind::Water(depth)) => env.eye_water = under(*depth),
        _ => {
            if let Some(Kind::Water(depth)) = kinds.get(&eh2) {
                // 水を含んだブロック（2 層目が水）は形にかかわらず水の中（BDS 1.26.70.3: 足のマスがふさがって這えないとき、
                // 目が水入りのろうそく・階段・柵・ハーフ・ランタンなどに入ると息が減った。足もとが空いていれば上の這う姿勢で目が下がる）
                env.eye_water = under(*depth);
            } else if matches!(ename, "minecraft:kelp" | "minecraft:seagrass") {
                // 昆布・海草は 2 層目が無くても水の中
                env.eye_water = true;
            }
        }
    }
    // 窒息（BDS 1.26.70.3 で測った）: 這えず（足のマスがふさがっている）、足 +1.0 のマスが光を通さないまるごとのブロック
    // （石・土など。ガラスは違う）のとき。目だけ埋まって足もとが空いていれば這って窒息しない。前は目のマスの当たり判定に
    // 目が入れば足もとに関係なく傷を受けた（12/13 Earth「水に当たって窒息した」）
    if !s.body.swimming && !s.body.crawling && !s.body.gliding && !forced_crawl {
        let up_b = get([bx, (feet + 1.0).floor() as i32, bz]);
        // 水・溶岩・泡の柱（表では当たり判定がまるごとの箱）は埋まりではない。12/13 23:18 Earth: 水流エレベーターで
        // 「壁の中で窒息した」（742761c は目の水だけ直し、0886c1b の新しい埋まりの判定が泡の柱を石と同じに見ていた）
        let liquid = matches!(kinds.get(&up_b), Some(Kind::Water(_)) | Some(Kind::Lava))
            || shared.blocks.by_hash(up_b).is_some_and(|b| b.name == "minecraft:bubble_column");
        env.eye_solid = !liquid && shared.tables.blocks.get(&up_b).is_some_and(|p| {
            p.diffuse.is_none() && p.boxes.iter().any(|b| b[0] <= 0.0 && b[1] <= 0.0 && b[2] <= 0.0 && b[3] >= 1.0 && b[4] >= 1.0 && b[5] >= 1.0)
        });
    }
    // 足の下（マグマ）
    let below = get([x.floor() as i32, (feet - 0.05).floor() as i32, z.floor() as i32]);
    // マグマは足の下で体の箱がかかるマスのどれか（12/12 資源4: ブロックの端に立つと効かなかった）
    let by = (feet - 0.05).floor() as i32;
    // BDS 1.26.70.3 で測った（tools/use-cmp/magma.txt）: 体の真ん中の下のマスで決まる（真ん中が石の上ならマグマに 0.29 かかっても効かず、
    // 真ん中がマグマの上なら端でも効く）。真ん中の下が空いている（崖の縁にはみ出して立つ）ときは、体がかかっているマグマで効く
    // （12/12 資源4 の「端で効かない」はこちら。前は体が少しでもかかると効いた 12/14 運営の報告）
    let center = get([bx, by, bz]);
    let on_magma = if kinds.get(&center) == Some(&Kind::Magma) {
        true
    } else if boxes(center).is_empty() {
        (x0..=x1).any(|bx| (z0..=z1).any(|bz| touches(bx, bz) && kinds.get(&get([bx, by, bz])) == Some(&Kind::Magma)))
    } else {
        false
    };
    env.magma_below = on_magma && (feet - feet.floor()) < 0.06;
    // 溶岩の大釜は縁に立っても燃える（BDS 1.26.70.3: 中に入れない幅の牛を上に出すと燃えて死んだ）
    if kinds.get(&below) == Some(&Kind::CauldronLava) && (feet - feet.floor()) < 0.06 {
        env.lava = true;
    }
    // 焚き火は上に立っても燃える（足の下が焚き火）
    if let Some(Kind::Campfire(d)) = kinds.get(&below) {
        if !wet_l1([x.floor() as i32, (feet - 0.05).floor() as i32, z.floor() as i32]) {
            env.fire = env.fire.max(*d);
        }
    }
    env
}

/// 1 人分の 1 tick。
fn tick_one(s: &mut Session, shared: &Shared) {
    s.body.age += 1;
    let age = s.body.age;
    // 即時の効果
    for e in std::mem::take(&mut s.body.pending_instant) {
        apply_instant(s, shared, &e);
    }
    if s.dead {
        return;
    }
    // 食べている物が手から変わったら、または使う時間を大きく過ぎても終わりの合図が来なければやめる
    // （「使っている」の印が残ると、食べる動きが続いて見える）
    // 時間で切るのは食べ物・飲み物・角笛だけ。弓・クロスボウ・トライデント・望遠鏡は放すまで続く
    // （12/10 までは何でも 42 tick で切っていて、弓を 2.1 秒より長く引くと、放しても矢が出なかった）
    if let Some((start, id)) = s.body.using {
        let name = shared.tables.name(id);
        let limit = match shared.body.foods.by_id.get(&id) {
            Some(f) => Some(f.use_ticks as u64 + 10),
            None if shared.body.foods.milk == Some(id) || name == "minecraft:potion" || name == "minecraft:ominous_bottle" => Some(42),
            None if name == "minecraft:goat_horn" => Some(HORN_COOLDOWN as u64),
            None => None,
        };
        let kept = s.inv.held().is_some_and(|h| h.id == id);
        if !kept {
            // 使いながら持ち替えた・手の物が無くなった: 次の tick に、使っていた物で itemStopUse だけが 1 回出る
            // （BDS 1.26.70.3・12/25 par/bp/KaroMsA: 弓・パン・クロスボウ・トライデント・望遠鏡・角笛・金のリンゴとも同じ）。
            // 前は何も出さず、構えている印をこれで消すアドオンでは、持ち替えても印が残った
            tell_stop(s, shared, false);
        }
        if !kept || limit.is_some_and(|l| age > start + l) {
            s.body.using = None;
        } else if s.body.using_item.as_ref().is_none_or(|x| x.0 != start) {
            s.body.using_item = s.inv.held().cloned().map(|h| (start, h));
        }
    }
    // 凍え（凍結の効果。1.26.70・粉雪）。粉雪は 1 つ前の tick に見た周り（look_around）で決める。
    // 革の防具を 1 つでも着ていれば粉雪では凍えない（https://minecraft.wiki/w/Powder_Snow）
    let snow = s.body.env.snow && takes_damage(s) && !matches!(shared.body.gamerules.get("freezedamage"), Some(crate::game::survival::RuleValue::Bool(false)))
        && !s.inv.armor.iter().flatten().any(|a| shared.tables.name(a.id).starts_with("minecraft:leather_"));
    if snow || s.body.effects.freeze > 0 || s.body.effects.has(effects::FREEZING) {
        let mut ap = effects::Applied::default();
        if s.body.effects.tick_freeze_in(snow, s.body.fire_ticks > 0, s.tick, &mut ap) {
            s.body.send_move = true;
        }
        for (d, key, _) in ap.hurt {
            hurt(s, shared, d, Source::new(key, false, true, false));
        }
    }
    // 効果
    if !s.body.effects.list.is_empty() {
        let mut ap = effects::Applied::default();
        let ended = s.body.effects.tick(s.health, &mut ap);
        for e in ended {
            s.queue(effects::mob_effect_remove(s.runtime_id, e.id, s.client_tick));
            end_effect(s, &e);
        }
        if ap.heal > 0.0 {
            heal(s, ap.heal, "Regeneration");
        }
        for (d, key, _) in ap.hurt {
            hurt(s, shared, d, Source::new(key, false, true, false));
        }
        if let Some((food, sat)) = ap.saturate {
            saturate(s, food, sat);
        }
        if ap.exhaust > 0.0 {
            exhaust(s, shared, ap.exhaust);
        }
    }
    if s.dead {
        return;
    }
    if s.body.gliding {
        tick_glide(s, shared);
    }
    // 空腹（dragonfly の tickFood）
    let diff = shared.body.difficulty();
    let natural = shared.body.gamerules.bool("naturalregeneration");
    let peaceful = diff == 0;
    let ft = s.body.food_tick;
    // 満腹で隠し満腹度があるときの速い回復（Java の 1 秒ごと）は統合版には無い。BDS 1.26.66 で確かめた: 満腹・隠し満腹度 4 でも 4 秒（80 tick）に 1 回だけ
    if ft % 10 == 0 && peaceful {
        if peaceful && s.body.food < 20 {
            saturate(s, 1, 0.0);
        }
        if ft % 20 == 0 && natural {
            regenerate(s, shared, true);
        }
    }
    if ft == 1 {
        if s.body.food >= 18 && natural {
            regenerate(s, shared, !peaceful);
        } else if s.body.food == 0 && takes_damage(s) {
            // 飢え: イージーは 10・ノーマルは 1 まで、ハードは死ぬまで（BDS 1.26.70.3: ノーマルで体力 2 → 1 で止まる）
            let limit = match diff {
                0 => 20.0,
                1 => 10.0,
                2 => 1.0,
                _ => -1.0,
            };
            if s.health > limit {
                hurt(s, shared, 1.0, Source::new("death.attack.starve", false, false, false));
            }
        }
    }
    hunger_step(&mut s.body);
    // 回復・飢えの 80 tick は、条件（18 以上で減っている・満腹度 0）がそろってから数える（BDS 1.26.70.3: 満腹度を 0 にして 81 tick めに最初の飢え。
    // 前は世界の拍子で 80 tick ごとに来て、傷を受けてすぐ回復することがあった）
    let counting = peaceful || s.body.food == 0 || (s.body.food >= 18 && natural && s.health < s.body.max_health());
    s.body.food_tick = if !counting { 2 } else if ft >= 80 { 1 } else { ft + 1 };
    if !takes_damage(s) {
        s.body.fire_ticks = 0;
        if s.body.air != s.body.max_air {
            s.body.air = s.body.max_air;
        }
        return;
    }
    // 周りのブロック（動いたときか 1 秒ごと）
    let key = [(s.position[0] * 8.0).floor() as i32, (s.position[1] * 8.0).floor() as i32, (s.position[2] * 8.0).floor() as i32];
    let moved = key != s.body.env_key;
    if moved || age >= s.body.env_age + 20 {
        s.body.env = look_around(s, shared);
        s.body.env_key = key;
        s.body.env_age = age;
    }
    let env = s.body.env;
    // 奈落: 下限の 16 マス下より下で 4（間隔は無敵時間の 10 tick。防具・耐性・トーテムは効かない）。統合版に合わせる（12/23 運営の指定）。
    // 落ちるのは下限の 40 マス下の床で止まるが、そこも傷の範囲なので必ず死ぬ（12/13 までは床より下の −128 からで、死ななかった）
    if crate::world::terrain_gen::in_void(s.position[1]) {
        hurt(s, shared, 4.0, Source::void());
    }
    if env.lava {
        // player.json の hurt_on_condition: 溶岩 4/tick（無敵時間で 0.5 秒に 1 回）・出たあと 8 秒燃える（BDS 1.26.70.3: 出たあと 7 回・残り 159 tick。前は 15 秒だった）
        // 溶岩・マグマは防具で減る（BDS で鉄の防具: /damage lava 10 → 6・溶岩に 2 秒 12 → 9.6）
        hurt(s, shared, 4.0, Source::new("death.attack.lava", true, true, true));
        set_on_fire(s, 160);
    }
    if env.fire > 0.0 {
        // 火・焚き火は防具で減る（BDS 1.26.70.3: 鉄の防具で火 1 → 0.42。火だるまの 1 は減らない）
        hurt(s, shared, env.fire, Source::new("death.attack.inFire", true, true, true));
        // 焚き火は触れている間だけで、燃え移らない（BDS 1.26.70.3: 魂の焚き火も。人・牛・クリーパー）
        if env.flame && s.body.fire_ticks < 160 {
            set_on_fire(s, 160);
        }
    }
    if env.cactus {
        hurt(s, shared, 1.0, Source::new("death.attack.cactus", true, true, false));
    }
    // 氷渡り（25）の靴を履いているとマグマブロックで傷つかない
    let frost = s.inv.armor[3].as_ref().is_some_and(|b| super::enchant::level(b, 25) > 0);
    if env.magma_below && !s.body.sneaking && !frost {
        hurt(s, shared, 1.0, Source::new("death.attack.magma", true, true, true));
    }
    // スイートベリーは前の tick から横に 0.003 以上動いたとき（Java の SweetBerryBushBlock と同じ。前は 1/8 マスの升目が
    // 変わったときだけで、茂みの中で小さく動いても傷を受けなかった。BDS 1.26.70.3: 止まっていると 0・0.1 ずつ左右に動くと
    // 0.5 秒ごとに 1。テレポートで入ったときは傷なし。tools/eye-water/contact.py）。1 tick に 2 マス以上はテレポートとみなす
    let (dx, dz) = ((s.position[0] - s.body.last_xz[0]).abs(), (s.position[2] - s.body.last_xz[1]).abs());
    s.body.last_xz = [s.position[0], s.position[2]];
    let walked = (dx >= 0.003 || dz >= 0.003) && dx < 2.0 && dz < 2.0;
    if env.berry && walked {
        hurt(s, shared, 1.0, Source::new("death.attack.sweetBerry", true, true, false));
    }
    if env.wither_rose {
        wither_rose(s);
    }
    // 窒息（埋まり方は look_around）。BDS 1.26.70.3: 埋まって 5 tick 後に最初の傷
    s.body.in_wall = if env.eye_solid { s.body.in_wall.saturating_add(1) } else { 0 };
    if env.eye_solid && s.body.in_wall >= 6 && s.game_mode != 6 {
        if let Some(w) = shared.world() {
            let ep = [s.position[0].floor() as i32, s.position[1].floor() as i32, s.position[2].floor() as i32];
            let h = w.block_at(ep, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
            eprintln!("窒息: {} 目 {:?} ブロック {:?} {}", s.identity.display_name, s.position, ep, shared.blocks.by_hash(h).map(|b| b.name.as_str()).unwrap_or("?"));
        }
        // BDS: 埋まって 5 tick 後から 2 ずつ（無敵時間で 0.5 秒に 1 回。難易度で変わらない）
        // 耐性・防護は効く（BDS 1.26.70.3: 埋まった牛に耐性 II で 2 → 1.2）
        hurt(s, shared, 2.0, Source::new("death.attack.inWall", false, true, false));
    }
    // 燃える: 1 秒に 1。水に入ったら消える
    if s.body.fire_ticks > 0 {
        if env.water_feet || env.eye_water {
            s.body.fire_ticks = 0;
        } else if let Some(c) = env.cauldron {
            // 水の大釜で消える（1 目盛り減る。配るのは呼び出し側）
            s.body.fire_ticks = 0;
            s.body.douse = Some(c);
        } else {
            // 減らす前の残りが 20 の倍数なら 1（BDS 1.26.70.3: setOnFire(8) はすぐ 1 回め、あと 20 tick ごとに合わせて 8 回。
            // 火の中では毎 tick 160 に戻るので、鉄の防具なら火 0.42 のあとに火だるまの差 0.58 も入る）
            let burn = s.body.fire_ticks % 20 == 0;
            s.body.fire_ticks -= 1;
            if burn {
                hurt(s, shared, 1.0, Source::new("death.attack.onFire", false, true, true));
            }
        }
    }
    // カメの甲羅をかぶっていて目が水の外: 水中呼吸 10 秒を付け直す（BDS 1.26.70.3 で測った: 水の外では毎 tick 時間 200 の
    // MobEffect(付け直し) が届き、水に入ると付け直しが止まって 10 秒で切れる。前は何も付かなかった 12/14 運営の報告）
    if !env.eye_water && !s.dead && s.inv.armor[0].as_ref().is_some_and(|h| shared.tables.name(h.id) == "minecraft:turtle_helmet") {
        let rid = s.runtime_id;
        let ct = s.client_tick;
        if let Some(e) = s.body.effects.list.iter_mut().find(|e| e.id == effects::WATER_BREATHING && e.amplifier == 0 && e.ticks >= 0 && e.ticks < 200) {
            e.ticks = 200;
            let e = e.clone();
            s.queue(effects::mob_effect(rid, 2, &e, ct));
        } else if !s.body.effects.has(effects::WATER_BREATHING) {
            s.add_effect(effects::WATER_BREATHING, 0, 200, false);
        }
    }
    // 空気（player.json の breathable: 15 秒・-1 秒で 2 ダメージ・3.75 秒で満タン）
    // 埋まっている間も息が減る（BDS: 石に埋まると 1 tick に 1 ずつ）
    let breathe = (!env.eye_water && !env.eye_solid) || s.body.effects.has(effects::WATER_BREATHING) || s.body.effects.has(effects::CONDUIT_POWER) || s.body.effects.has(effects::BREATH_OF_THE_NAUTILUS)
        // underwater_mount_breathing の乗り物に乗っている（mobs/bp_parts.rs）
        || s.body.riding.is_some_and(|r| crate::game::mobs::bp_parts::rider_breathes(r.0));
    s.body.breathing = breathe;
    if !breathe {
        let resp = s.inv.armor.first().and_then(|h| h.as_ref()).map(|h| enchantments(h).iter().find(|(id, _)| *id == 6).map(|e| e.1).unwrap_or(0)).unwrap_or(0);
        if resp == 0 || s.body.rng.f32() >= resp as f32 / (resp as f32 + 1.0) {
            s.body.air -= 1;
            if s.body.air <= -20 {
                s.body.air = 0;
                // 耐性・防護は効く（BDS 1.26.70.3 の applyDamage drowning 10: 耐性 II で 6・防護 IV×4 で 3.6）
                hurt(s, shared, 2.0, Source::new("death.attack.drown", false, true, false));
            }
        }
    } else if s.body.air < s.body.max_air {
        s.body.air = (s.body.air + 4).min(s.body.max_air);
    }
}

/// 自然回復（満腹度で回復するときは疲れ 6）。
fn regenerate(s: &mut Session, shared: &Shared, exhausts: bool) {
    if s.health >= s.body.max_health() {
        return;
    }
    if heal(s, 1.0, "SelfHeal") > 0.0 && exhausts {
        exhaust(s, shared, crate::game::bp::entity::player_vals().ex.heal);
    }
}

pub fn set_on_fire(s: &mut Session, ticks: i32) {
    if s.body.effects.has(effects::FIRE_RESISTANCE) || !takes_damage(s) {
        return;
    }
    // 火炎耐性は燃える時間も縮める: 着ている分の合計 1 段につき 15%（BDS 1.26.70.3 の setOnFire(8): 胴だけ IV で 64 tick・
    // 4 つとも IV なら燃えない）
    let lvl: i32 = s.inv.armor.iter().flatten().map(|a| super::enchant::level(a, 1)).sum();
    let ticks = (ticks as f32 * (1.0 - 0.15 * lvl as f32).max(0.0)) as i32;
    s.body.fire_ticks = s.body.fire_ticks.max(ticks);
}

/// スプラッシュポーションの即時回復・即時ダメージ（k = 効き目の割合。量は四捨五入）。
pub fn instant_scaled(s: &mut Session, shared: &Shared, id: i32, amplifier: i32, k: f32) {
    let lvl = (amplifier + 1).clamp(1, 30);
    match id {
        effects::INSTANT_HEALTH => {
            let h = ((2i32 << lvl) as f32 * k).round();
            if h > 0.0 {
                heal(s, h, "Heal");
            }
        }
        effects::INSTANT_DAMAGE => {
            let d = ((3i32 << lvl) as f32 * k).round();
            if d > 0.0 {
                hurt(s, shared, d, Source::new("death.attack.magic", false, true, false));
            }
        }
        _ => {}
    }
}

fn apply_instant(s: &mut Session, shared: &Shared, e: &Effect) {
    let lvl = e.level().clamp(1, 30);
    match e.id {
        effects::INSTANT_HEALTH => {
            heal(s, (2i32 << lvl) as f32, "Heal");
        }
        effects::INSTANT_DAMAGE => {
            hurt(s, shared, (3i32 << lvl) as f32, Source::new("death.attack.magic", false, true, false));
        }
        effects::SATURATION => saturate(s, lvl, 0.0),
        _ => {}
    }
}

fn start_effect(s: &mut Session, e: &Effect) {
    match e.id {
        // 体力増強: 最大だけ増える（増えた分は空のハート。dragonfly と同じ）
        effects::HEALTH_BOOST => s.body.send_health = true,
        // 衝撃吸収は足し算（BDS 1.26.70.3 で測った: 金のリンゴを続けて食べると 4→8→12→16、傷で 6 に減ってから食べると 10、
        // 上限 16（属性の最大）。エンチャントされた金のリンゴ（IV）は 10 から 16。弱い段の付け直しは効かない）。前は 4×段に置き換えていた
        effects::ABSORPTION => {
            let cap = (4.0 * e.level() as f32).max(16.0);
            s.body.absorption = (s.body.absorption + 4.0 * e.level() as f32).min(cap).max(s.body.absorption);
            s.body.send_health = true;
        }
        effects::SPEED | effects::SLOWNESS => {
            // スクリプトが書いた速さは、効果が変わると消える（BDS: 0.1 × 効果 へ計算し直す）
            s.body.effects.move_set = None;
            s.body.send_move = true;
        }
        _ => {}
    }
}

fn end_effect(s: &mut Session, e: &Effect) {
    match e.id {
        // 体力増強が切れた: 最大を超えた分を削る（effects から外したあとに呼ばれる）
        effects::HEALTH_BOOST => {
            let max = s.body.max_health();
            if s.health > max {
                s.health = max;
            }
            s.body.send_health = true;
        }
        effects::ABSORPTION => {
            s.body.absorption = 0.0;
            s.body.send_health = true;
        }
        effects::SPEED | effects::SLOWNESS => {
            s.body.effects.move_set = None;
            s.body.send_move = true;
        }
        _ => {}
    }
}

impl Session {
    /// 効果を付ける（/effect からも使う）。ticks = -1 でずっと。付いたら true。
    pub fn add_effect(&mut self, id: i32, amplifier: i32, ticks: i32, show_particles: bool) -> bool {
        if self.dead {
            return false;
        }
        // もう付いている効果の付け直しでは、effectAdd は before も after も出ない。即時の効果は出る（BDS 1.26.70.3）
        let had = self.body.effects.list.iter().any(|e| e.id == id);
        let Some(ticks) = (if had { Some(ticks) } else { crate::script::events::effect_before(|| crate::script::events::pdesc(self), id, ticks) }) else { return false };
        let e = Effect { id, amplifier: amplifier.clamp(0, 255), ticks, age: 0, particles: show_particles, ambient: false };
        // 満腹は長さがあれば毎 tick 効く（effects.rs の tick）
        if effects::is_instant(id) && !(id == effects::SATURATION && ticks > 1) {
            if crate::script::events::wants(crate::script::events::k::EFFECT) {
                crate::script::events::effect_added(crate::script::events::pdesc(self), id, e.amplifier, ticks);
            }
            self.body.pending_instant.push(e);
            return true;
        }
        let Some((new, old)) = self.body.effects.add(e) else { return false };
        if !had && crate::script::events::wants(crate::script::events::k::EFFECT) {
            crate::script::events::effect_added(crate::script::events::pdesc(self), new.id, new.amplifier, new.ticks);
        }
        // 同じ効果の付け直し（ビーコンの 4 秒ごとなど）は「変える」(2) だけ送る。前は外す→付けるを送り、
        // そのたびに移動の速さの属性も送り直して、走っている人の速さが 4 秒ごとに上がったり下がったりした（12/13 Earth のビーコン）。
        // 強さが同じなら速さなどは変わらないので、start/end もしない（BDS も付け直しは MobEffect の modify）
        if let Some(o) = &old {
            if o.amplifier == new.amplifier {
                self.queue(effects::mob_effect(self.runtime_id, 2, &new, self.client_tick));
                // 衝撃吸収は付け直すと黄色いハートを満たし直す（金のリンゴをもう一度食べたとき）
                if new.id == effects::ABSORPTION {
                    start_effect(self, &new);
                }
                // BDS は速さの効果の付け直し（ビーコンの 4 秒ごと）でも移動の速さ（修正つき）を送り直す
                if matches!(new.id, effects::SPEED | effects::SLOWNESS) {
                    self.body.send_move = true;
                }
                return true;
            }
            self.queue(effects::mob_effect(self.runtime_id, 2, &new, self.client_tick));
            // 衝撃吸収は強い段に変わっても今の黄色いハートに足す（BDS: 傷で残り 10 → エンチャントされた金のリンゴで 16）
            if new.id != effects::ABSORPTION {
                end_effect(self, o);
            }
            start_effect(self, &new);
            return true;
        }
        self.queue(effects::mob_effect(self.runtime_id, 1, &new, self.client_tick));
        start_effect(self, &new);
        true
    }

    /// 効果を消す（/effect clear からも使う）。
    pub fn remove_effect(&mut self, id: i32) -> bool {
        let Some(e) = self.body.effects.remove(id) else { return false };
        self.queue(effects::mob_effect_remove(self.runtime_id, id, self.client_tick));
        end_effect(self, &e);
        true
    }

    /// 効果を全部消す。
    pub fn clear_effects(&mut self) {
        for e in self.body.effects.list.clone() {
            self.remove_effect(e.id);
        }
    }

    // ---- スクリプトの経験値（Player.resetLevel・addLevels・addExperience）。BDS 1.26.70.3 で測った（tools/use-cmp/item-probe の player） ----
    /// レベルも進み具合も 0 にする（前は /xp -<レベル>L で、進み具合の割合が残っていた → 鯖移動の読み込みで経験値が増え得た）。
    pub fn script_reset_level(&mut self) {
        self.body.xp_level = 0;
        self.body.xp_earned = 0;
        self.body.level_sound_at = None;
        self.body.send_xp = true;
    }

    /// レベルを足す・引く。進み具合は割合のまま（四捨五入）。0 より下へ行くとレベルも進み具合も 0。
    /// 例: (37, 50/175) −5 → (32, 37/130)・+2 → (39, 55/193)。(5, 3) −10 → (0, 0)
    pub fn script_add_levels(&mut self, n: i32) {
        let lvl = self.body.xp_level;
        let earned = self.body.xp_earned;
        let to = lvl as i64 + n as i64;
        if to < 0 {
            self.body.xp_level = 0;
            self.body.xp_earned = 0;
            self.body.level_sound_at = None;
        } else {
            let to = to.min(24791) as i32;
            let need = super::xp::for_level(to);
            // 割合のまま四捨五入。満タン（得た分 = 要る分）でもレベルは上がらない（BDS: (37, 174/175) −36 → (1, 9/9)）
            let e = (earned as f64 / super::xp::for_level(lvl).max(1) as f64 * need as f64).round() as i32;
            self.body.xp_level = to;
            self.body.xp_earned = e.clamp(0, need.max(0));
            if n > 0 && to % 5 == 0 {
                self.level_up_sound(to);
            }
        }
        self.body.send_xp = true;
    }

    /// その人の所から LevelSoundEvent を鳴らす（up は足もとからの高さ。本人と周りの人へ）
    pub fn sound(&mut self, name: &str, up: f32, data: i32, entity: &str) {
        let at = [self.position[0], self.position[1] - 1.62 + up, self.position[2]];
        self.events.push(Event::Broadcast(super::mobs::mob_sound_x(name, at, data, entity)));
    }

    /// レベルが上がった音。BDS 1.26.70.3（12/23・par/SndA・SndC）: 着いたレベルが 5 の倍数のときだけ（4→5 は鳴る・5→12 と 9→19 は鳴らない）。
    /// 点数で上がるときは通るレベルを 1 つずつ見て、最初の 5 の倍数で 1 回だけ。オーブ・/xp・addLevels・addExperience とも同じ。
    /// 前に鳴らしてから 100 tick 以内は鳴らさない（100 tick 後は鳴らず 101 tick 後は鳴った）。resetLevel と、0 より下まで引いたときは
    /// その待ちも消える（par/SndE・SndF）。
    /// 高さは足もと +0.9・種類は空・data は 5 → 2097151・10 → 4194303・…・30 から上は 12582911（大きいほど大きな音）
    fn level_up_sound(&mut self, level: i32) {
        if self.body.level_sound_at.is_some_and(|t| self.body.age <= t + 100) {
            return;
        }
        self.body.level_sound_at = Some(self.body.age);
        self.sound("levelup", 0.9, level_sound_data(level), "");
    }

    /// 防具・左手が別の物になっていたら、着た音を鳴らす（before = 変える前の [頭, 胴, 脚, 足, 左手]）。
    /// 画面（ItemStackRequest）・スクリプトの setEquipment・/replaceitem・手で使う・ディスペンサーの全部がここを通る。
    /// BDS 1.26.70.3（12/23・par/SndB・SndD）: 着た枠ごとに 1 つ。外したとき・同じ物のとき・見物の人は鳴らない。
    /// 左手は盾だけ generic（矢・トーテムは鳴らない）。
    /// 12/23 まで、画面とスクリプトと /replaceitem では送っていなかった（手で使ったときとディスペンサーだけ）
    pub fn equip_sounds(&mut self, before: &[Option<super::items::Stack>; 5], t: &super::items::Tables) {
        use super::mobs::armor_stand::{equip_sound, Slot};
        if self.game_mode == 6 {
            return;
        }
        for (i, old) in before.iter().enumerate() {
            let now = if i < 4 { self.inv.armor[i].as_ref() } else { self.inv.offhand[0].as_ref() };
            let Some(now) = now.filter(|x| !x.is_empty()) else { continue };
            if old.as_ref().is_some_and(|o| !o.is_empty() && same_worn(o, now)) {
                continue;
            }
            if i == 4 && t.name(now.id) != "minecraft:shield" {
                continue;
            }
            let slot = if i < 4 { Slot::Armor(i) } else { Slot::Off };
            if let Some((snd, _)) = equip_sound(t.name(now.id), t.info(now.id), slot) {
                self.sound(snd, [1.52, 0.9, 0.9, 0.0, 0.9][i], -1, "minecraft:player");
            }
        }
    }

    /// equip_sounds に渡す、今着ている物
    pub fn worn(&self) -> [Option<super::items::Stack>; 5] {
        let a = &self.inv.armor;
        [a[0].clone(), a[1].clone(), a[2].clone(), a[3].clone(), self.inv.offhand[0].clone()]
    }

    /// 経験値を足す。マイナスは今のレベルの中だけで減らす（レベルは下がらない。(37, 50) −100 → (37, 0)）。
    pub fn script_add_experience(&mut self, n: i32) {
        if n >= 0 {
            if let Some(l) = self.body.gain_xp(n) {
                self.level_up_sound(l);
            }
        } else {
            self.body.xp_earned = self.body.xp_earned.saturating_add(n).max(0);
        }
        self.body.send_xp = true;
    }

    /// 経験値を足す（マイナスで減らす）。
    pub fn add_experience(&mut self, n: i32) {
        if n >= 0 {
            if let Some(l) = self.body.gain_xp(n) {
                self.level_up_sound(l);
            }
        } else {
            let t = self.body.xp_total().saturating_add(n).max(0);
            self.body.set_xp_total(t);
        }
        self.body.send_xp = true;
    }

    /// レベルを足す（進み具合はそのまま。/xp <n>L 用）。
    pub fn add_levels(&mut self, n: i32) {
        let (lvl, prog) = self.body.level();
        let raw = lvl.saturating_add(n);
        let to = raw.clamp(0, 24791);
        self.body.xp_level = to;
        self.body.xp_earned = (super::xp::for_level(to) as f32 * prog) as i32;
        if raw < 0 {
            self.body.level_sound_at = None;
        }
        if n > 0 && to % 5 == 0 {
            self.level_up_sound(to);
        }
        self.body.send_xp = true;
    }

    /// 満腹度などを決める（/effect や管理用）。
    pub fn set_food(&mut self, food: i32, saturation: f32) {
        self.body.food = food.clamp(0, 20);
        self.body.saturation = saturation.clamp(0.0, self.body.food as f32);
        self.body.send_food = true;
    }

    /// ダメージを受ける（/kill や /damage 用。死因は翻訳キー）。
    pub fn damage(&mut self, shared: &Shared, dmg: f32, key: &'static str) -> f32 {
        hurt(self, shared, dmg, Source::new(key, false, false, false))
    }
}

/// levelup の data（BDS 1.26.70.3 で 5〜300 を測った。12/23）
fn level_sound_data(level: i32) -> i32 {
    (1 << 21) * (level / 5).clamp(0, 6) - 1
}

/// 着ている物が「同じ物」か（同じなら着た音を鳴らさない）。BDS 1.26.70.3（12/23・par/SndD）は、名前・lore・傷み・エンチャント・
/// 動的プロパティのどれか 1 つだけ違っても鳴り、全部同じ物の入れ直しでは鳴らない
fn same_worn(a: &super::items::Stack, b: &super::items::Stack) -> bool {
    a.count == b.count && a.same_kind(b)
}

/// 入っている全員の 1 tick（main の tick ごとに呼ぶ）。
pub fn tick_all(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox) {
    let mut to_all: Vec<(ConnId, Vec<u8>)> = vec![];
    for (&id, s) in sessions.iter_mut() {
        if s.state != State::InGame {
            continue;
        }
        if !s.body.started {
            s.body.started = true;
            s.body.mark_all_dirty();
            for e in s.body.effects.list.clone() {
                s.queue(effects::mob_effect(s.runtime_id, 1, &e, s.client_tick));
                start_effect(s, &e);
            }
        }
        // レシピの解放（持ち物に新しい物が入った。BDS は入ったすぐあとに送る）
        if s.tick % 5 == 0 {
            s.check_recipe_unlocks(shared);
        }
        {
            // この人の次元で（環境のダメージ・空気など。src/game/dim.rs）
            let _dim = super::dim::enter(s.dim);
            tick_one(s, shared);
        }
        if let Some(c) = s.body.douse.take() {
            // 位置は目の高さで持っているので足へ
            let feet = [s.position[0], s.position[1] - 1.62, s.position[2]];
            for pkt in cauldron_douse(shared, c, feet, 0.3) {
                s.queue(pkt.clone());
                to_all.push((id, pkt));
            }
        }
        // クロスボウを引いている音（BDS 1.26.66: 引き始め start・10 tick で middle・引き終わりで end。12/8 gt-join cmb の音）
        if let Some((start, item)) = s.body.using {
            if let Some(held) = s.inv.held().filter(|h| h.id == item && shared.tables.name(h.id) == "minecraft:crossbow").cloned() {
                let n = s.body.age - start;
                let full = super::mobs::arrows::charge_ticks(&held);
                // 引き終わった（サーバーの tick か、サーバーが遅れているときはクライアントの tick で）
                let drawn = n >= full || (s.body.xbow_ctick > 0 && s.client_tick >= s.body.xbow_ctick + full);
                let name = if drawn { Some("crossbow.loading.end") } else if n == 10 && full > 12 { Some("crossbow.loading.middle") } else { None };
                if let Some(name) = name {
                    // 音は足元 +0.9（BDS 1.26.70.3）
                    let p = [s.position[0], s.position[1] - 1.62 + 0.9, s.position[2]];
                    // 引いている本人にも聞こえる（BDS）。to_all は本人を除くので、本人には別に送る
                    let pkt = super::mobs::mob_sound(name, p, "");
                    s.queue(pkt.clone());
                    to_all.push((id, pkt));
                }
                // 引き終わったら、放すのを待たずに込める（統合版は押したままでも込めた見た目になり、放しても何もしない）。
                // 前は放したときだけ込めていて、押したままだと込めた見た目にならず、サーバーが遅れていると放しても込められなかった
                if drawn {
                    s.body.using = None;
                    super::mobs::arrows::crossbow_load(s, shared);
                }
            }
        }
        // 行動パックの use_modifiers の物（食べ物でない）: 使う時間が過ぎたら使い終わり（itemCompleteUse）
        if let Some((start, item)) = s.body.using {
            let t = crate::game::bp::item::get(shared.tables.name(item)).and_then(|x| x.use_ticks).filter(|_| !shared.body.foods.by_id.contains_key(&item));
            if let Some(t) = t {
                if s.body.age >= start + t as u64 {
                    s.body.using = None;
                    let held = s.inv.held().filter(|h| h.id == item).cloned();
                    if held.is_some() {
                        crate::script::events::item_use(crate::script::events::k::USE_DONE, s, shared, held.as_ref(), t as i64);
                    }
                }
            }
        }
        // 使う時間が過ぎたら食べ終わる（BDS と同じ。もう一度使う合図は要らない）
        java_finish_use(s, shared);
        // 食べている粒・音（ActorEvent 57）はサーバーからは送らない。BDS 26.70.3 と同じく、クライアントが送ってくる 57 を
        // 本人を含む周りへ流す（session.rs の ActorEvent）。前は 4 tick ごとに本人以外へだけ送っていて、本人には何も届かなかった
        // 変わった値を送る
        if s.body.send_health {
            s.body.send_health = false;
            let p = pk::update_attributes(s.runtime_id, &health_attrs(s), s.tick);
            s.queue(p);
        }
        if s.body.send_food {
            s.body.send_food = false;
            let p = pk::update_attributes(s.runtime_id, &hunger_attrs(&s.body), s.tick);
            s.queue(p);
        }
        if s.body.send_xp {
            s.body.send_xp = false;
            let p = pk::update_attributes(s.runtime_id, &xp_attrs(&s.body), s.tick);
            s.queue(p);
        }
        // 走り始め・やめで移動の速さ（走りの修正つき）を送る（BDS 1.26.70.3 と同じ）。走っている間に送る速さにも修正を入れる
        if s.body.effects.sprinting != s.body.sprinting {
            s.body.effects.sprinting = s.body.sprinting;
            s.body.send_move = true;
        }
        if s.body.send_move {
            s.body.send_move = false;
            let p = pk::update_attributes_mods(s.runtime_id, &[pk::Attr { name: "minecraft:movement", min: 0.0, max: f32::MAX, value: s.body.effects.movement(), default: 0.1 }], &s.body.effects.movement_mods(), s.tick);
            s.queue(p);
        }
        let m = s.body.meta();
        let before = s.body.sent_meta;
        if before != Some(m) {
            s.body.sent_meta = Some(m);
            // 高さ（54）は変わったときだけ（BDS と同じ。毎回入れるとクライアントが体を立った大きさに戻す）
            let send_height = before.map_or(pk::PLAYER_HEIGHT, |b| b.height) != m.height;
            let p = pk::set_actor_data_player_update(s.runtime_id, s.client_tick, &m, send_height);
            // 空気だけ変わったなら自分だけ。フラグ・色が変わったら全員へ
            let only_air = before.is_some_and(|b| b.extra_flags == m.extra_flags && b.effect_bits == m.effect_bits && b.breathing == m.breathing && b.flags2 == m.flags2 && b.ghost == m.ghost && b.bed == m.bed && b.freeze == m.freeze && b.height == m.height);
            // 自分へはクライアントの tick で（古い tick だと自分の画面に当てない）、ほかの人へは 0
            s.queue(p);
            if !only_air {
                to_all.push((id, pk::set_actor_data_player_update(s.runtime_id, 0, &m, send_height)));
            }
        }
    }
    for (id, p) in to_all {
        let _dim = super::dim::enter(sessions.get(&id).map(|s| s.dim).unwrap_or(0));
        out.broadcast(sessions, &p, Some(id));
    }
}

// ---- 保存（BDS の player_server_* と同じ名前） ----

fn attr(name: &str, cur: f32, base: f32, max: f32) -> Value {
    let mut c = Compound::new();
    c.insert("Name", Value::String(name.into()));
    c.insert("Current", Value::Float(cur));
    c.insert("Base", Value::Float(base));
    c.insert("Max", Value::Float(max));
    c.insert("Min", Value::Float(0.0));
    Value::Compound(c)
}

/// Attributes・PlayerLevel・PlayerLevelProgress・ActiveEffects・Air・Fire を書く。
pub fn to_nbt(s: &Session, c: &mut Compound) {
    let b = &s.body;
    let (lvl, prog) = b.level();
    let dead = s.dead;
    c.insert(
        "Attributes",
        Value::List(
            10,
            vec![
                attr("minecraft:health", if dead { 20.0 } else { s.health }, 20.0, b.max_health()),
                attr("minecraft:absorption", b.absorption, 0.0, 16.0),
                attr("minecraft:player.hunger", if dead { 20.0 } else { b.food as f32 }, 20.0, 20.0),
                attr("minecraft:player.saturation", if dead { crate::game::bp::entity::player_vals().saturation.0 } else { b.saturation }, crate::game::bp::entity::player_vals().saturation.0, crate::game::bp::entity::player_vals().saturation.1),
                attr("minecraft:player.exhaustion", b.exhaustion, crate::game::bp::entity::player_vals().exhaustion.0, crate::game::bp::entity::player_vals().exhaustion.1),
                attr("minecraft:player.level", lvl as f32, crate::game::bp::entity::player_vals().level.0, crate::game::bp::entity::player_vals().level.1),
                attr("minecraft:player.experience", prog, crate::game::bp::entity::player_vals().experience.0, crate::game::bp::entity::player_vals().experience.1),
                attr("minecraft:movement", 0.1, 0.1, f32::MAX),
            ],
        ),
    );
    c.insert("PlayerLevel", Value::Int(lvl));
    c.insert("PlayerLevelProgress", Value::Float(prog));
    c.insert("Air", Value::Short(b.air.clamp(0, 300) as i16));
    c.insert("Fire", Value::Short(b.fire_ticks.clamp(0, 32767) as i16));
    c.insert("TimeSinceRest", Value::Int(b.since_rest.max(0)));
    if let Some(e) = b.effects.to_nbt() {
        c.insert("ActiveEffects", e);
    }
}

pub fn from_nbt(s: &mut Session, c: &Compound) {
    let b = &mut s.body;
    if let Some(Value::List(_, l)) = c.get("Attributes") {
        for a in l {
            let Value::Compound(a) = a else { continue };
            let Some(Value::String(n)) = a.get("Name") else { continue };
            let Some(Value::Float(v)) = a.get("Current") else { continue };
            match n.as_str() {
                "minecraft:player.hunger" => b.food = (*v as i32).clamp(0, 20),
                "minecraft:player.saturation" => b.saturation = v.clamp(0.0, 20.0),
                "minecraft:player.exhaustion" => b.exhaustion = v.clamp(0.0, 4.0),
                "minecraft:absorption" => b.absorption = v.clamp(0.0, 1000.0),
                _ => {}
            }
        }
    }
    let lvl = c.int("PlayerLevel").unwrap_or(0).clamp(0, 24791) as i32;
    let prog = match c.get("PlayerLevelProgress") {
        Some(Value::Float(f)) => f.clamp(0.0, 1.0),
        _ => 0.0,
    };
    // 四捨五入（12/8: 切り捨てで 29×0.4483=12.99→12 になり、BDS との往復で 1 ずつ減っていた）
    b.xp_level = lvl;
    b.xp_earned = ((super::xp::for_level(lvl) as f32 * prog).round() as i32).clamp(0, super::xp::for_level(lvl).max(0));
    if let Some(a) = c.int("Air") {
        b.air = (a as i32).clamp(0, 300);
    }
    if let Some(f) = c.int("Fire") {
        b.fire_ticks = (f as i32).max(0);
    }
    if let Some(t) = c.int("TimeSinceRest") {
        b.since_rest = (t as i32).max(0);
    }
    b.effects = Effects::from_nbt(c);
}

/// クロスボウに込める物があるか（オフハンドの花火・矢、持ち物の矢）
/// クロスボウを引き終わったか: サーバーの tick かクライアントの tick のどちらかで、引く時間（25・高速装填で短く）が過ぎた
fn xbow_drawn(s: &Session, start: u64, held: &super::items::Stack) -> bool {
    let full = super::mobs::arrows::charge_ticks(held);
    s.body.age + 2 >= start + full || (s.body.xbow_ctick > 0 && s.client_tick + 2 >= s.body.xbow_ctick + full)
}

pub fn has_crossbow_ammo(s: &Session, shared: &Shared) -> bool {
    let fw = shared.tables.by_name("minecraft:firework_rocket").map(|i| i.id);
    has_arrow(s, shared) || s.inv.offhand.first().and_then(|x| x.as_ref()).is_some_and(|x| Some(x.id) == fw)
}

/// 持ち物に矢があるか
pub fn has_arrow(s: &Session, shared: &Shared) -> bool {
    let Some(arrow) = shared.tables.by_name("minecraft:arrow").map(|i| i.id) else { return false };
    s.inv.main.iter().chain(s.inv.offhand.iter()).flatten().any(|x| x.id == arrow)
}

/// 矢を 1 本使う（オフハンドが先）。無限のエンチャント（22）ならサバイバルでも減らさない
pub fn take_arrow(s: &mut Session, shared: &Shared) -> bool {
    take_arrow_stack(s, shared).is_some()
}

/// 矢を 1 本使い、使った矢（1 本）を返す。クリエイティブはふつうの矢。
pub fn take_arrow_stack(s: &mut Session, shared: &Shared) -> Option<super::items::Stack> {
    let infinity = s.inv.held().map(enchantments).unwrap_or_default().iter().any(|e| e.0 == 22);
    take_ammo(s, shared, &["minecraft:arrow"], infinity)
}

/// クロスボウに込める物（オフハンドの花火か矢 → 持ち物の矢）。クリエイティブは減らさない。
pub fn take_crossbow_ammo(s: &mut Session, shared: &Shared) -> Option<super::items::Stack> {
    take_ammo(s, shared, &["minecraft:firework_rocket", "minecraft:arrow"], false)
}

/// names のどれかをオフハンド → 持ち物の順に探して 1 つ使う（keep なら減らさない）。
fn take_ammo(s: &mut Session, shared: &Shared, names: &[&str], keep: bool) -> Option<super::items::Stack> {
    let ids: Vec<i16> = names.iter().filter_map(|n| shared.tables.by_name(n).map(|i| i.id)).collect();
    let arrow = shared.tables.by_name("minecraft:arrow").map(|i| i.id)?;
    let creative = s.game_mode == 1;
    let one = |x: &super::items::Stack| {
        let mut o = x.clone();
        o.count = 1;
        o.stack_id = 0;
        o
    };
    if let Some(Some(x)) = s.inv.offhand.first_mut() {
        if ids.contains(&x.id) {
            let got = one(x);
            if !keep && !creative {
                x.count -= 1;
                if x.count == 0 {
                    s.inv.offhand[0] = None;
                }
                s.send_inventory(shared);
            }
            return Some(got);
        }
    }
    // 持ち物は矢だけ（花火はオフハンドから）
    for slot in 0..s.inv.main.len() {
        if s.inv.main[slot].as_ref().is_some_and(|x| x.id == arrow) {
            let got = one(s.inv.main[slot].as_ref().unwrap());
            if !keep && !creative {
                let x = s.inv.main[slot].as_mut().unwrap();
                x.count -= 1;
                if x.count == 0 {
                    s.inv.main[slot] = None;
                }
                s.resend_slot(slot);
            }
            return Some(got);
        }
    }
    creative.then_some(super::items::Stack { id: arrow, meta: 0, count: 1, block_rid: 0, nbt: None, stack_id: 0 })
}

/// 盾で防げるか（from = 当ててきた所）。防げたら盾を傷め、斧なら 5 秒使えなくする。
pub fn try_block(s: &mut Session, shared: &Shared, from: [f32; 3], dmg: f32, axe: bool) -> bool {
    if !s.body.blocking || s.dead {
        return false;
    }
    // 前（向いている方の左右 90 度ずつ）から来たものだけ
    let yaw = s.yaw.to_radians();
    let look = [-yaw.sin(), yaw.cos()];
    let to = [from[0] - s.position[0], from[2] - s.position[2]];
    if look[0] * to[0] + look[1] * to[1] <= 0.0 {
        return false;
    }
    let shield = shared.tables.shield_id;
    let durability = shared.tables.info(shield).map(|i| i.durability).filter(|d| *d > 0).unwrap_or(336);
    if matches!(s.game_mode, 0 | 2) && dmg >= 3.0 {
        let n = 1 + dmg.floor() as i32;
        if s.inv.offhand.first().and_then(|x| x.as_ref()).is_some_and(|x| x.id == shield) {
            let st = s.inv.offhand[0].take().unwrap();
            s.inv.offhand[0] = damage_stack(st, n, durability);
            s.send_inventory(shared);
        } else if let Some(h) = s.inv.held().cloned() {
            let slot = s.inv.held_slot as usize;
            s.inv.set(super::inventory::Inv::Main, slot, damage_stack(h, n, durability));
            s.resend_slot(slot);
        }
        s.events.push(Event::Equipment);
    }
    if axe {
        s.body.shield_ready = s.body.age + 100;
        s.body.blocking = false;
    }
    let p = s.position;
    s.events.push(Event::Broadcast(crate::game::mobs::mob_sound(if axe { "break" } else { "item.shield.block" }, p, "minecraft:player")));
    true
}

/// 行動パックの shooter で撃つ（release から）。矢ならバニラの矢、ほかは弾の projectile_entity
fn bp_shoot(s: &mut Session, shared: &Shared, x: &crate::game::bp::item::ItemX, draw: u32) {
    let power = if x.scale_by_draw && x.max_draw > 0 { (draw as f32 / x.max_draw as f32).min(1.0) } else { 1.0 };
    if power < 0.1 || crate::game::bp::item::cooling(s.runtime_id, x, s.body.age) {
        return;
    }
    let creative = s.game_mode == 1;
    // 弾を探す（持っている物以外の全部の枠）
    let held_slot = s.inv.held_slot as usize;
    // 左手（use_offhand の弾）が先。ふつうの弓の take_ammo と同じ順
    let off = s.inv.offhand.first().and_then(|x| x.as_ref()).map(|x| shared.tables.name(x.id).to_string()).filter(|n| x.ammo_off.contains(n));
    let from_off = off.is_some();
    let mut found = off.map(|n| (usize::MAX, n));
    for (i, st) in s.inv.main.iter().enumerate() {
        if found.is_some() {
            break;
        }
        if let Some(st) = st {
            let n = shared.tables.name(st.id);
            if i != held_slot && x.ammo.iter().any(|a| a == n) {
                found = Some((i, n.to_string()));
                break;
            }
        }
    }
    let Some((slot, ammo)) = found.or_else(|| creative.then(|| (usize::MAX, x.ammo[0].clone()))) else { return };
    if ammo == "minecraft:arrow" {
        s.events.push(Event::Shoot(power));
        return;
    }
    let Some(def) = crate::game::bp::item::get(&ammo).and_then(|a| a.projectile.clone()) else { return };
    if !creative && from_off {
        if let Some(Some(st)) = s.inv.offhand.first_mut() {
            st.count -= 1;
            if st.count == 0 {
                s.inv.offhand[0] = None;
            }
            s.send_inventory(shared);
        }
    } else if !creative && slot != usize::MAX {
        if let Some(mut st) = s.inv.main[slot].clone() {
            st.count -= 1;
            s.inv.set(super::inventory::Inv::Main, slot, (st.count > 0).then_some(st));
            s.resend_slot(slot);
        }
    }
    crate::game::bp::item::start_cooldown(s.runtime_id, x, s.body.age);
    s.events.push(Event::BpShoot(def, power));
}

#[cfg(test)]
mod chorus_tests {
    use super::chorus_spot;

    const FULL: [f32; 6] = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];

    fn floor_world(p: [i32; 3]) -> Vec<[f32; 6]> {
        // y=63 以下が石、y=64 以上は空気
        if p[1] <= 63 { vec![FULL] } else { vec![] }
    }

    fn seq(v: Vec<f32>) -> impl FnMut() -> f32 {
        let mut i = 0;
        move || {
            let r = v[i % v.len()];
            i += 1;
            r
        }
    }

    #[test]
    fn 平らな地面へ飛び小数の位置のまま() {
        let mut r = seq(vec![0.75, 0.25, 0.5]);
        let p = chorus_spot([0.0, 64.0, 0.0], &mut r, &floor_world, &|_| false, (-64, 320)).unwrap();
        assert_eq!(p, [4.0, 64.0, -4.0]);
    }

    #[test]
    fn 空中から地面まで下りる() {
        // y 乱数 0.999 → +7 → 71。下の地面 64 まで下りる
        let mut r = seq(vec![0.5, 0.5, 0.999]);
        let p = chorus_spot([0.0, 64.0, 0.0], &mut r, &floor_world, &|_| false, (-64, 320)).unwrap();
        assert_eq!(p[1], 64.0);
    }

    #[test]
    fn 壁にめり込む位置は選ばない() {
        // x=3.9 の右の x=4 に高い壁。幅 0.6 の体は 4.2 まで出るのでだめ。16 回ともそこなら失敗
        let w = |p: [i32; 3]| if p[0] == 4 && p[1] >= 64 { vec![FULL] } else { floor_world(p) };
        let mut r = seq(vec![0.74375, 0.5, 0.5]);
        assert!(chorus_spot([0.0, 64.0, 0.0], &mut r, &w, &|_| false, (-64, 320)).is_none());
        // x=3.5 なら体は 3.2〜3.8 で壁に触れない
        let mut r = seq(vec![0.71875, 0.5, 0.5]);
        assert!(chorus_spot([0.0, 64.0, 0.0], &mut r, &w, &|_| false, (-64, 320)).is_some());
    }

    #[test]
    fn 柵のように上面が固くなくても立てる物の上に着く() {
        // 当たり箱が高さ 1.5 の柵の上（y=64）は体が重なるので飛ばない
        let w = |p: [i32; 3]| if p[1] == 64 { vec![[0.375, 0.0, 0.375, 0.625, 1.5, 0.625]] } else { floor_world(p) };
        // x・z とも 0.5（柱の真上）
        let mut r = seq(vec![0.53125, 0.53125, 0.5]);
        assert!(chorus_spot([0.0, 64.0, 0.0], &mut r, &w, &|_| false, (-64, 320)).is_none());
    }

    #[test]
    fn 水の中や世界の外には飛ばない() {
        let mut r = seq(vec![0.5, 0.5, 0.5]);
        assert!(chorus_spot([0.0, 64.0, 0.0], &mut r, &floor_world, &|p| p[1] == 64, (-64, 320)).is_none());
        // 天井ぎりぎり（上端の次が 65 なら y=64 は頭が出る）
        let mut r = seq(vec![0.5, 0.5, 0.5]);
        assert!(chorus_spot([0.0, 64.0, 0.0], &mut r, &floor_world, &|_| false, (-64, 65)).is_none());
    }
}

/// 着る音・レベルの音（値は全部 BDS 1.26.70.3 の記録。12/23・par/SndA〜SndD）
#[cfg(test)]
mod sound_tests {
    use super::*;
    use crate::game::items::{Stack, Tables};

    /// たまった音（名前・足もとからの高さ×100・data・種類）
    fn sounds(s: &mut Session) -> Vec<(String, i32, i32, String)> {
        let feet = s.position[1] - 1.62;
        let mut v = vec![];
        for e in std::mem::take(&mut s.events) {
            let Event::Broadcast(p) = e else { continue };
            let mut r = crate::proto::io::Reader::new(&p);
            if crate::proto::batch::read_header(&mut r).unwrap() != 123 {
                continue;
            }
            let n = r.string().unwrap();
            let (_, y, _) = (r.f32().unwrap(), r.f32().unwrap(), r.f32().unwrap());
            let d = r.vari32().unwrap();
            v.push((n.to_string(), ((y - feet) * 100.0).round() as i32, d, r.string().unwrap().to_string()));
        }
        v
    }
    fn player() -> Session {
        Session::new(7, [0.5, 101.62, 0.5])
    }
    fn up(d: i32) -> Vec<(String, i32, i32, String)> {
        vec![("levelup".into(), 90, d, "".into())]
    }

    #[test]
    fn レベルの音は五の倍数に着いたときだけ() {
        for (l, d) in [(5, 2097151), (10, 4194303), (15, 6291455), (20, 8388607), (25, 10485759), (30, 12582911), (35, 12582911), (300, 12582911)] {
            for script in [true, false] {
                let mut s = player();
                s.script_add_levels(l - 1);
                sounds(&mut s);
                if script { s.script_add_levels(1) } else { s.add_levels(1) }
                assert_eq!(sounds(&mut s), up(d), "レベル {l}");
            }
        }
        // 通り過ぎる・引いて着く・0 を足すでは鳴らない（5→12・7→5・5→5）
        let mut s = player();
        s.script_add_levels(5);
        sounds(&mut s);
        s.script_add_levels(7);
        s.script_add_levels(-2);
        s.script_add_levels(-5);
        s.script_add_levels(0);
        s.add_levels(0);
        assert_eq!(sounds(&mut s), vec![]);
        // 点数: 5・10・15 を一度に越えても、最初の 5 の音が 1 つ
        for script in [true, false] {
            let mut s = player();
            if script { s.script_add_experience(400) } else { s.add_experience(400) }
            assert_eq!(s.body.level().0, 17);
            assert_eq!(sounds(&mut s), up(2097151));
        }
        // 100 tick 以内の 2 つ目は鳴らない。resetLevel・0 より下まで引くと待ちが消える
        let mut s = player();
        s.script_add_levels(5);
        assert_eq!(sounds(&mut s).len(), 1);
        s.body.age += 100;
        s.script_add_levels(5);
        assert_eq!(sounds(&mut s), vec![]);
        s.script_add_levels(-5);
        s.body.age += 1;
        s.script_add_levels(5);
        assert_eq!(sounds(&mut s), up(4194303));
        s.script_add_levels(-5);
        s.script_add_levels(5);
        assert_eq!(sounds(&mut s), vec![]);
        s.script_reset_level();
        s.script_add_levels(5);
        assert_eq!(sounds(&mut s), up(2097151));
        s.script_add_levels(-6);
        s.script_add_levels(5);
        assert_eq!(sounds(&mut s), up(2097151));
        // 越えなければ鳴らない
        let mut s = player();
        s.add_experience(8);
        assert_eq!((s.body.level().0, sounds(&mut s)), (1, vec![]));
    }

    #[test]
    fn 着た音は別の物を着たときだけ() {
        let t = Tables::load(&crate::data::vanilla_items());
        let mk = |n: &str| Stack { id: t.by_name(&format!("minecraft:{n}")).unwrap_or_else(|| panic!("{n} が無い")).id, meta: 0, count: 1, block_rid: 0, nbt: None, stack_id: 0 };
        let mut s = player();
        // 枠 i（4 は左手）を st にして、鳴った音を返す
        let mut wear = |s: &mut Session, i: usize, st: Option<Stack>| {
            let b = s.worn();
            if i < 4 { s.inv.armor[i] = st } else { s.inv.offhand[0] = st }
            s.equip_sounds(&b, &t);
            sounds(s).into_iter().map(|x| { assert_eq!((x.2, x.3.as_str()), (-1, "minecraft:player")); (x.0, x.1) }).collect::<Vec<_>>()
        };
        let one = |n: &str, h: i32| vec![(format!("armor.equip_{n}"), h)];
        for (i, n, h) in [(0, "helmet", 152), (1, "chestplate", 90), (2, "leggings", 90), (3, "boots", 0)] {
            assert_eq!(wear(&mut s, i, Some(mk(&format!("netherite_{n}")))), one("netherite", h));
        }
        for (i, n, snd, h) in [
            (1, "leather_chestplate", "leather", 90), (1, "chainmail_chestplate", "chain", 90), (1, "iron_chestplate", "iron", 90),
            (1, "golden_chestplate", "gold", 90), (1, "copper_chestplate", "copper", 90), (1, "diamond_chestplate", "diamond", 90),
            (1, "elytra", "elytra", 90), (0, "turtle_helmet", "leather", 152), (0, "carved_pumpkin", "generic", 152), (0, "skeleton_skull", "generic", 152),
            (4, "shield", "generic", 90),
        ] {
            assert_eq!(wear(&mut s, i, Some(mk(n))), one(snd, h), "{n}");
        }
        // 左手の矢・トーテムは鳴らない
        assert!(wear(&mut s, 4, Some(mk("arrow"))).is_empty());
        assert!(wear(&mut s, 4, Some(mk("totem_of_undying"))).is_empty());
        // 同じ物の入れ直し（番号だけ違う）・外したときは鳴らない。傷みだけ違えば鳴る
        let mut a = mk("netherite_chestplate");
        assert_eq!(wear(&mut s, 1, Some(a.clone())).len(), 1);
        a.stack_id = 99;
        assert!(wear(&mut s, 1, Some(a.clone())).is_empty());
        a.nbt = Some(Compound::new().with("Damage", Value::Int(5)));
        assert_eq!(wear(&mut s, 1, Some(a.clone())), one("netherite", 90));
        assert!(wear(&mut s, 1, None).is_empty());
        // 見物の人は鳴らない
        s.game_mode = 6;
        assert!(wear(&mut s, 1, Some(a)).is_empty());
    }
}

/// 奈落（傷の高さは terrain_gen::in_void。BDS 1.26.70.3 で測った）
#[cfg(test)]
mod void_tests {
    use super::*;
    use crate::game::items::Stack;
    use crate::world::terrain_gen::{void_floor, y_range};

    /// 床（下限の 40 マス下）に止まったままでも必ず死ぬ。耐性 V と両手のトーテムでは助からず、トーテムも減らない。境目のすぐ上では傷を受けない
    #[test]
    fn 奈落の床に止まっても必ず死ぬ() {
        let _ = crate::data::vanilla();
        let sh = Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap());
        let totem = sh.tables.by_name("minecraft:totem_of_undying").unwrap().id;
        let at = |d: i32, feet: f32| {
            let mut s = Session::new(7, [0.5, feet + 1.62, 0.5]);
            s.dim = d;
            s.game_mode = 0;
            for v in [&mut s.inv.main[0], &mut s.inv.offhand[0]] {
                *v = Some(Stack { id: totem, meta: 0, count: 1, block_rid: 0, nbt: None, stack_id: 0 });
            }
            s.add_effect(effects::RESISTANCE, 4, 4000, false);
            s
        };
        for d in [0, 1, 2] {
            let _dim = crate::game::dim::enter(d);
            let mut s = at(d, y_range(d).0 as f32 - 17.6);
            for _ in 0..100 {
                tick_one(&mut s, &sh);
            }
            assert!(!s.dead && s.health == 20.0, "次元 {d}: 境目の上で傷を受けた（体力 {}）", s.health);
            let mut s = at(d, void_floor(d));
            let mut n = 0;
            while !s.dead {
                tick_one(&mut s, &sh);
                n += 1;
                assert!(n <= 50, "次元 {d}: 床で死なない（体力 {}）", s.health);
            }
            let died = s.events.iter().find_map(|e| if let Event::Died(x) = e { Some(x) } else { None }).unwrap();
            assert_eq!(died.key, "death.attack.outOfWorld");
            assert_eq!(died.drops.iter().filter(|x| x.id == totem).count(), 2, "次元 {d}: トーテムが減った");
        }
    }
}
