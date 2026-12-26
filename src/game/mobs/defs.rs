//! モブの表（data/vanilla/<版>/mobs.json。tools/mobs-from-bp.py で BDS の behavior_packs から作る）と、ドロップ表を振る。
//! 起動時に一度読んで型にし、JSON は捨てる。

use crate::game::items::{Rng, Stack, Tables};
use serde_json::Value;
use std::collections::HashMap;

/// AI の型（振る舞いの組み合わせ。新しいモブは表の値と、この型のどれかで足せる）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Brain {
    /// 近づいて殴る（ゾンビなど）
    Melee,
    /// 離れて撃つ（スケルトンなど）
    Ranged,
    /// 近づいて爆発（クリーパー）
    Exploder,
    /// 暗い所でだけ敵（クモ）
    Spider,
    /// 殴られるか目を見られたら怒る・テレポート（エンダーマン）
    Enderman,
    /// 歩き回る・殴られたら逃げる（動物）
    Animal,
    /// 立っている・見るだけ（村人など）
    Idle,
    /// 動かない（独自モブで歩く振る舞いが無いもの。look_at_player があれば見るだけ）
    Still,
    /// 乗り物（ボート・トロッコ。自分では動かない）
    Vehicle,
    /// 防具立て（考えない・歩かない。落ちるだけ。armor_stand.rs）
    Stand,
    /// 壁や柵に掛かる物（絵画・首ひもの結び目。動かない・落ちない。hanging.rs）
    Hang,
}

/// 繁殖（BDS の minecraft:breedable）
#[derive(Clone, Debug, Default)]
pub struct Breed {
    pub items: Vec<String>,
    /// 一緒に子を作れる相手
    pub with: Vec<String>,
    /// 飼い慣らしてからでないと繁殖しない（馬・オオカミなど）
    pub tame: bool,
}

/// 子供（minecraft:is_baby の群・minecraft:ageable）
#[derive(Clone, Debug, Default)]
pub struct BabyDef {
    pub scale: f32,
    /// 子供だけの体の箱（幅・高さ。scale を掛ける前。無ければ大人と同じ）
    pub size: Option<(f32, f32)>,
    /// 大人になるまでの秒
    pub duration: i32,
    /// 食べさせると育つ物と、育つ割合（0.1 = 残りの 10%）
    pub feed: Vec<(String, f32)>,
}

/// 乗る（minecraft:rideable の席・操り方）
#[derive(Clone, Debug, PartialEq)]
pub enum Control {
    /// 乗った人が動かす（馬・ラクダ: input_ground_controlled）
    Ground,
    /// その物を持っていると動かせる（ブタ: ニンジン付きの棒）
    Item(String),
    /// 乗るだけ（ラマなど）
    None,
    /// ボート・トロッコ
    Vehicle,
}

#[derive(Clone, Debug)]
pub struct RideDef {
    pub seat: [f32; 3],
    pub control: Control,
    /// 鞍が要る
    pub saddle: bool,
    /// minecraft:rideable の seats（BDS 1.26.70.3 と同じ扱い。seat_for）
    pub seats: Vec<Seat>,
    /// seat_count（乗れる人数）
    pub seat_count: usize,
    /// family_types（乗れる種類。空なら何でも）
    pub families: Vec<String>,
}

/// 席 1 つ（minecraft:rideable の seats の 1 つ）
#[derive(Clone, Debug, PartialEq)]
pub struct Seat {
    pub pos: [f32; 3],
    /// min_rider_count・max_rider_count（この席を使う人数。BDS の既定は 0・seat_count）
    pub min: u8,
    pub max: u8,
    /// lock_rider_rotation（度。無ければ None = BDS の 181）
    pub lock: Option<f32>,
    /// rotate_rider_by（度。人に対して決まる値。Molang の式はプレイヤーとして計算した値）
    pub rotate: Option<f32>,
    /// rotate_rider_by が `query.has_any_family(…) ? a : b` のとき（仲間の名前・当たったときの値・外れたときの値）。
    /// モブが乗ったときはその仲間で決める（バニラのボートの 2 人乗りの席: ブタは 0、ゾンビ・プレイヤーは −90）
    pub rotate_fam: Option<(Vec<String>, f32, f32)>,
}

impl Seat {
    /// 乗る者の仲間（type_family）で決まる rotate_rider_by
    pub fn rotate_for(&self, families: &[String]) -> Option<f32> {
        match &self.rotate_fam {
            Some((fams, yes, no)) => Some(if families.iter().any(|f| fams.contains(f)) { *yes } else { *no }),
            None => self.rotate,
        }
    }
}

impl RideDef {
    /// 席 1 つだけの乗り物（mobs.json の seat）
    pub fn single(seat: [f32; 3], control: Control, saddle: bool) -> Self {
        RideDef { seat, control, saddle, seats: vec![Seat { pos: seat, min: 0, max: 1, lock: None, rotate: None, rotate_fam: None }], seat_count: 1, families: vec![] }
    }

    /// i 番目（乗った順・0 から）の人の席。n 人乗っているとき。
    /// BDS 1.26.70.3 で測った（12/13）: min_rider_count ≤ n ≤ max_rider_count の席を書いた順に並べ、その i 番目。
    /// 無ければ None（BDS は位置 [0,0,0]・向きの固定なしで乗せる。3 席の試験で 3 人目）
    pub fn seat_for(&self, i: usize, n: usize) -> Option<&Seat> {
        self.seats.iter().filter(|s| (s.min as usize) <= n && n <= s.max as usize).nth(i)
    }
}

/// バニラの乗り物の席（BDS 1.26.70 の行動パックの minecraft:rideable。mobs.json には 1 つめの席しか無い）
pub fn vanilla_seats(id: &str) -> Option<(usize, Vec<Seat>)> {
    let s = |pos: [f32; 3], min: u8, max: u8, lock: Option<f32>, rotate: Option<f32>| Seat { pos, min, max, lock, rotate, rotate_fam: None };
    // ボートの 2 人乗りの席の rotate_rider_by（`query.has_any_family(…) ? -90 : 0`）
    let fam = |list: &[&str]| Some((list.iter().map(|x| x.to_string()).collect::<Vec<_>>(), -90.0, 0.0));
    const BOAT_FAMS: [&str; 15] = ["blaze", "creeper", "enderman", "illager", "magmacube", "piglin", "player", "skeleton", "slime", "villager", "wandering_trader", "witch", "zombie", "zombie_pigman", "happy_ghast"];
    Some(match id {
        // 竹のいかだは高さが違う（[0, 0.1, 0]）が、KDS は木の種類（Variant）で分けていないので普通のボートの値
        "minecraft:boat" => (
            2,
            vec![
                s([0.0, -0.2, 0.0], 0, 1, Some(90.0), Some(-90.0)),
                Seat { rotate_fam: fam(&BOAT_FAMS), ..s([0.2, -0.2, 0.0], 2, 2, Some(90.0), Some(-90.0)) },
                Seat { rotate_fam: fam(&BOAT_FAMS), ..s([-0.6, -0.2, 0.0], 2, 2, Some(90.0), Some(-90.0)) },
            ],
        ),
        // チェスト付きボートの式には happy_ghast が無い
        "minecraft:chest_boat" => (1, vec![Seat { rotate_fam: fam(&BOAT_FAMS[..14]), ..s([0.2, -0.2, 0.0], 0, 1, Some(90.0), Some(-90.0)) }]),
        "minecraft:camel" | "minecraft:camel_husk" => (2, vec![s([0.0, 1.905, 0.5], 0, 2, None, None), s([0.0, 1.905, -0.5], 1, 2, None, None)]),
        "minecraft:happy_ghast" => (
            4,
            vec![s([0.0, 3.8, 1.7], 0, 4, None, None), s([-1.7, 3.8, 0.0], 1, 4, None, None), s([0.0, 3.8, -1.7], 2, 4, None, None), s([1.7, 3.8, 0.0], 3, 4, None, None)],
        ),
        "minecraft:cushion" => (1, vec![s([0.0, 0.0625, 0.0], 0, 1, None, Some(-90.0))]),
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VehicleKind {
    Boat,
    Minecart,
}

/// 村人の職業（Variant の値・取引の表・表示名）
#[derive(Clone, Debug)]
pub struct Profession {
    pub variant: i32,
    pub table: String,
    pub name: String,
}

/// 湧いたときに選ばれる見た目の 1 つ（重みと、決まる値）
#[derive(Clone, Debug, Default)]
pub struct LookPick {
    pub w: f32,
    pub variant: Option<i32>,
    pub mark: Option<i32>,
    pub color: Option<i32>,
    pub color2: Option<i32>,
}

#[derive(Clone, Debug)]
pub struct MobDef {
    pub id: String,
    pub category: String,
    pub summonable: bool,
    pub families: Vec<String>,
    pub health: f32,
    pub speed: f32,
    /// 速さが個体ごとに違うモブの範囲（馬 0.1125〜0.3375・ゾンビ馬 0.205〜0.275。BDS は一様）。speed はその真ん中
    pub speed_range: Option<(f32, f32)>,
    pub width: f32,
    pub height: f32,
    pub attack: f32,
    pub xp: (i32, i32),
    /// 装備 1 つごとに足す経験値（ゾンビ・スケルトンの仲間: 5 + 装備の数 × 1〜3）
    pub xp_equip: Option<(i32, i32)>,
    pub burns: bool,
    pub fire_immune: bool,
    pub kb_resist: f32,
    pub follow: f32,
    pub stroll: f32,
    pub panic: f32,
    pub hostile: bool,
    pub melee_speed: f32,
    /// (矢の種類, 間隔の秒 min・max, 届く距離)
    pub ranged: Option<(String, f32, f32, f32)>,
    /// (強さ, 導火線の秒, ブロックを壊すか)
    pub explode: Option<(f32, f32, bool)>,
    /// 独自エンティティの minecraft:inventory（大きさ, container_type, 吸い出せる, private, restrict_to_owner, 強さごとの追加）
    pub inventory: Option<(usize, String, bool, bool, bool, i32)>,
    pub swell: (f32, f32),
    pub teleport: bool,
    pub angry_speed: f32,
    pub loot: Option<String>,
    pub equipment: Option<String>,
    /// 装備の落とす確率・拾う（gear.rs）
    pub gear: Option<Box<super::gear::GearDef>>,
    pub shear: Option<String>,
    pub sheared_loot: Option<String>,
    /// (アイテム, 間隔の秒 min・max)
    pub lays: Option<(String, i32, i32)>,
    pub color: Option<i32>,
    /// 湧いたとき（minecraft:entity_spawned）に乱数で決まる見た目。組ごとに 1 つ選ぶ（馬の色 7 と模様 5・熱帯魚・ラマ・ウーパールーパー）
    pub spawn_random: Vec<Vec<LookPick>>,
    /// 湧いたときに子供になる確率（ウシ・ブタ・ヒツジ・ニワトリ 5%・馬の仲間 20%・ラマ 10%…）。コードで決めているモブは使わない
    pub baby_spawn: f32,
    pub avoid_water: bool,
    pub brain: Brain,
    pub undead: bool,
    pub arthropod: bool,
    // ---- ここから下は独自モブ（addon_entities.rs）のための値。バニラは既定の値 ----
    /// 行動パックの独自モブなら、その番号（addon::Addons::entities）
    pub custom: Option<u32>,
    pub gravity: bool,
    pub collide: bool,
    /// 人・モブに押される（push.rs。バニラは push::NOT_PUSHABLE 以外・行動パックは pushable / pushable_by_entity）
    pub pushable: bool,
    /// 押す範囲に余白 0.2 がある（push.rs。バニラは push::NO_SLACK 以外・行動パックは format_version が 1.26.40 より前）
    pub push_slack: bool,
    /// 飛ぶ（can_fly か重力なし。道を探さずまっすぐ）
    pub flies: bool,
    pub climbs: bool,
    pub scale: f32,
    pub variant: i32,
    pub mark_variant: i32,
    pub skin_id: i32,
    /// 殴る間隔（tick）
    pub melee_cd: u32,
    /// 自分からは狙わない（hurt_by_target の仕返しだけ）
    pub retaliate: bool,
    /// 見えている相手だけ狙う
    pub must_see: bool,
    /// 近くのプレイヤーを見る（Still のとき）
    pub look: bool,
    /// 出てきたときの体力（health の value）
    pub init_health: f32,
    /// 体力が個体ごとに違うモブの範囲（馬・ロバ・ラバ・ラマは 15〜30。BDS は整数で決める）。health はその上限
    pub health_range: Option<(f32, f32)>,
    pub hitboxes: Vec<crate::game::addon_entities::HitBox>,
    pub sensors: Vec<crate::game::addon_entities::Sensor>,
    pub on_attack: Option<String>,
    pub timer: Option<crate::game::addon_entities::Timer>,
    /// instant_despawn（すぐ消える）
    pub despawn_now: bool,
    pub breed: Option<Breed>,
    pub baby: Option<BabyDef>,
    /// 持っていると付いてくる物・速さの倍率
    pub tempt: Option<(Vec<String>, f32)>,
    pub ride: Option<RideDef>,
    /// 飼い慣らす物と確率（オオカミの骨など）
    pub tame: Option<(Vec<String>, f32)>,
    pub professions: Vec<Profession>,
    pub vehicle: Option<VehicleKind>,
    /// 決まった振る舞いを持つ新しいモブ（newmob.rs。ウォーデン・ブリーズ・カエルなど）
    pub special: super::newmob::Special,
    /// 見た目の印・陸での跳ね方（look.rs。独自モブは空）
    pub signs: super::look::Signs,
    /// 水の生き物の泳ぎ方（swim.rs。独自モブは無し）
    pub swim: Option<&'static super::swim::Swim>,
    /// 独自モブの部品（振る舞い・センサーなど。custom.rs・custom_ai.rs）。バニラは None
    pub bpx: Option<Box<crate::game::bp::entity::X>>,
}

#[derive(Clone, Debug)]
enum Cond {
    KilledByPlayer,
    Chance(f32),
    ChanceLooting(f32, f32),
    /// 難しさごとの割合（0 ピースフル〜3 ハード）
    Difficulty([f32; 4]),
    Regional(f32),
    /// biome_has_tag（タグ, != なら true）。入れ物の場所のバイオーム
    BiomeTag(String, bool),
    /// killed_by_player_or_pets（飼っているモブが倒したときも）
    KilledByPets,
    /// killed_by_entity・damaged_by_entity・passenger_of_entity（種類）・is_baby。倒れ方は KILL（on_death が置く）
    KilledBy(String),
    DamagedBy(String),
    PassengerOf(String),
    IsBaby,
    /// 分からない条件（通らない）
    Never,
}

#[derive(Clone, Debug)]
enum Func {
    Count(i32, i32),
    /// looting_enchant: 1 レベルごとの加算の範囲・合計の上限（limit。0 = 上限なし）
    Looting(i32, i32, i32),
    Smelt,
    ColorData,
    /// 耐久の傷みを最大の割合 (min, max) で（釣りのがらくた・宝）
    Damage(f32, f32),
    /// エンチャントテーブルと同じ付け方で（レベルの幅, 宝も出す）
    EnchantLevels(i32, i32, bool),
    /// ポーションの種類（set_potion の id → 統合版の meta）
    Potion(u32),
    /// set_data の幅（{min, max} なら振る）
    DataRange(u32, u32),
    /// enchant_randomly（付けられるエンチャントから 1 つ・レベルは 1〜最大。本はエンチャントの本に）
    EnchantRandom,
    EnchantGear(f32),
    /// specific_enchants（(番号, 下, 上)）
    Specific(Vec<(i32, i32, i32)>),
    /// enchant_book_for_trading（候補 (番号, 下, 上) から 1 つ）
    BookTrade(Vec<(i32, i32, i32)>),
    /// random_aux_value / set_stew_effect / set_ominous_bottle_amplifier（meta を候補から）
    Aux(Vec<u32>),
    /// exploration_map（行き先）
    ExploreMap(String),
    Other,
}

#[derive(Clone, Debug)]
enum Kind {
    Item(String, Vec<Func>),
    Table(String),
    Empty,
}

#[derive(Clone, Debug)]
struct Entry {
    weight: u32,
    /// 幸運で重みが変わる量（釣り: 重み + quality × 幸運。統合版の loot の quality）
    quality: i32,
    kind: Kind,
    /// 項目の条件（通らなければ候補に入れない）
    conds: Vec<Cond>,
    /// 項目の中の pools（BDS の armor_set_*.json: 兜が出たら次の段で胸当て…）。選ばれたら続けて振る
    sub: Vec<Pool>,
}

#[derive(Clone, Debug)]
struct Pool {
    rolls: (i32, i32),
    conds: Vec<Cond>,
    entries: Vec<Entry>,
    /// tiers（装備の段）: 段の数を 1〜initial_range で選び、上の段へ bonus_chance で上がる
    tiers: Option<(i32, i32, f32)>,
}

#[derive(Clone, Debug, Default)]
pub struct LootTable {
    pools: Vec<Pool>,
}

/// 振るときの文脈。
pub struct LootCtx {
    pub killed_by_player: bool,
    pub looting: i32,
    pub on_fire: bool,
    pub color: i32,
    pub difficulty: i32,
    /// 幸運（釣りの宝釣り＋幸運の効果）。entry の quality に掛ける
    pub luck: i32,
}

/// 倒れ方（落とし物の条件: 倒したモブの種類・当たった飛び道具・乗っていたモブ・子供）。on_death が表を振る間だけ置く
#[derive(Clone, Copy, Default)]
pub struct Kill {
    pub by: &'static str,
    pub proj: &'static str,
    pub vehicle: &'static str,
    pub pet: bool,
    pub baby: bool,
}

thread_local! {
    pub static KILL: std::cell::RefCell<Kill> = const { std::cell::RefCell::new(Kill { by: "", proj: "", vehicle: "", pet: false, baby: false }) };
}

pub struct MobTables {
    pub defs: Vec<MobDef>,
    /// 取引の表（表の道 → 中身。trade.rs が読む）
    pub trades: HashMap<String, super::trade::TradeTable>,
    pub by_id: HashMap<String, usize>,
    loot: HashMap<String, LootTable>,
    pub spawn: HashMap<String, super::spawn::Rules>,
    /// 自然に湧かせるモブ（バニラは spawn::NATURAL、独自モブは行動パックに spawn_rules のあるもの）
    pub natural: Vec<usize>,
}

const COLORS: [&str; 16] = [
    "white", "orange", "magenta", "light_blue", "yellow", "lime", "pink", "gray", "light_gray", "cyan", "purple", "blue", "brown", "green", "red", "black",
];

fn f(v: &Value, k: &str, d: f32) -> f32 {
    v.get(k).and_then(|x| x.as_f64()).map(|x| x as f32).unwrap_or(d)
}

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(|x| x.as_str()).map(String::from)
}

fn range(v: &Value) -> (i32, i32) {
    match v {
        Value::Number(n) => {
            let x = n.as_f64().unwrap_or(1.0) as i32;
            (x, x)
        }
        Value::Object(_) => (f(v, "min", 0.0) as i32, f(v, "max", 0.0) as i32),
        _ => (1, 1),
    }
}

pub(super) fn parse_table(v: &Value) -> LootTable {
    let mut pools = vec![];
    for p in v.get("pools").and_then(|x| x.as_array()).into_iter().flatten() {
        let conds = p
            .get("conditions")
            .and_then(|x| x.as_array())
            .into_iter()
            .flatten()
            .map(parse_cond)
            .collect();
        let entries = p
            .get("entries")
            .and_then(|x| x.as_array())
            .into_iter()
            .flatten()
            .map(|e| parse_entry(e))
            .collect();
        let tiers = p.get("tiers").map(|t| (f(t, "initial_range", 1.0) as i32, f(t, "bonus_rolls", 0.0) as i32, f(t, "bonus_chance", 0.0)));
        pools.push(Pool { rolls: range(p.get("rolls").unwrap_or(&Value::Null)), conds, entries, tiers });
    }
    LootTable { pools }
}

/// 地域の難しさ（0〜1。random_regional_difficulty_chance の max_chance に掛ける・装備のエンチャント・拾えるか）。
/// BDS 1.26.66 で、ゾンビ 400 体ずつ湧かせて防具（max 0.15）と手の物（max 0.05）の率を数えて決めた（12/8・gt-join gearstat）:
///   やさしい 防具 0%・手 0% → 0 ／ ふつう 防具 8.4%（1612 体）・手 2.5% → 0.5 ／ むずかしい 防具 15.3% → 1。
/// ワールドの時間（/time set 1600000 = 66 日目）でも 7.0% と変わらず、BDS はチャンクに InhabitedTime を保存しない
/// （LevelDB のキーにも bedrock_server の文字列にも無い）ので、Java の式（住んだ時間・月・日数）は使わない。
/// むずかしいの手の物だけは 2.7%（405 体）で 1 の 5% より少なかった（数が少なく確かめきれていない）
pub fn regional(difficulty: i32) -> f32 {
    match difficulty {
        2 => 0.5,
        3 => 1.0,
        _ => 0.0,
    }
}

fn parse_cond(c: &Value) -> Cond {
    match c.get("condition").and_then(|x| x.as_str()).unwrap_or("").trim_start_matches("minecraft:") {
                "killed_by_player" => Cond::KilledByPlayer,
                "killed_by_player_or_pets" => Cond::KilledByPets,
                "killed_by_entity" => Cond::KilledBy(s(c, "entity_type").unwrap_or_default()),
                "damaged_by_entity" => Cond::DamagedBy(s(c, "entity_type").unwrap_or_default()),
                "passenger_of_entity" => Cond::PassengerOf(s(c, "entity_type").unwrap_or_default()),
                "is_baby" => Cond::IsBaby,
                "random_chance" => Cond::Chance(f(c, "chance", 1.0)),
                "random_chance_with_looting" => Cond::ChanceLooting(f(c, "chance", 1.0), f(c, "looting_multiplier", 0.0)),
                "random_difficulty_chance" => {
                    let d = f(c, "default_chance", 1.0);
                    Cond::Difficulty([f(c, "peaceful", d), f(c, "easy", d), f(c, "normal", d), f(c, "hard", d)])
                }
                "random_regional_difficulty_chance" => Cond::Regional(f(c, "max_chance", 0.0)),
                "biome_has_tag" => Cond::BiomeTag(s(c, "tag").unwrap_or_default(), c.get("operator").and_then(|x| x.as_str()) == Some("!=")),
                _ => Cond::Never,
    }
}

fn ench_id(name: &str) -> Option<i32> {
    let n = name.trim_start_matches("minecraft:");
    crate::game::enchant::DEFS.iter().find(|d| d.name == n).map(|d| d.id)
}

fn parse_entry(e: &Value) -> Entry {
                let weight = e.get("weight").and_then(|x| x.as_u64()).unwrap_or(1) as u32;
                let kind = match e.get("type").and_then(|x| x.as_str()).unwrap_or("") {
                    "item" => {
                        let funcs = e
                            .get("functions")
                            .and_then(|x| x.as_array())
                            .into_iter()
                            .flatten()
                            .map(|fu| match fu.get("function").and_then(|x| x.as_str()).unwrap_or("").trim_start_matches("minecraft:") {
                                "set_count" => {
                                    let (a, b) = range(fu.get("count").unwrap_or(&Value::Null));
                                    Func::Count(a, b)
                                }
                                "looting_enchant" => {
                                    let (a, b) = range(fu.get("count").unwrap_or(&Value::Null));
                                    let lim = fu.get("limit").and_then(|x| x.as_f64()).unwrap_or(0.0) as i32;
                                    Func::Looting(a, b, lim)
                                }
                                "furnace_smelt" => Func::Smelt,
                                "set_data" => {
                                    let (a, b) = range(fu.get("data").unwrap_or(&Value::Null));
                                    Func::DataRange(a.max(0) as u32, b.max(a).max(0) as u32)
                                }
                                "enchant_randomly" => Func::EnchantRandom,
                                // 湧いたモブの装備: chance × 地域の難しさで、レベル 5 + random(18 × 地域の難しさ)（Java の enchantSpawnedEquipment）
                                "enchant_random_gear" => Func::EnchantGear(f(fu, "chance", 0.0)),
                                "specific_enchants" => Func::Specific(
                                    fu.get("enchants")
                                        .and_then(|x| x.as_array())
                                        .into_iter()
                                        .flatten()
                                        .filter_map(|en| match en {
                                            Value::String(n) => ench_id(n).map(|i| (i, 1, 1)),
                                            _ => {
                                                let id = ench_id(en.get("id").and_then(|x| x.as_str()).unwrap_or(""))?;
                                                let (a, b) = match en.get("level") {
                                                    Some(Value::Array(l)) => (l.first().and_then(|x| x.as_i64()).unwrap_or(1) as i32, l.get(1).and_then(|x| x.as_i64()).unwrap_or(1) as i32),
                                                    Some(v) => range(v),
                                                    None => (1, 1),
                                                };
                                                Some((id, a, b.max(a)))
                                            }
                                        })
                                        .collect(),
                                ),
                                "enchant_book_for_trading" => Func::BookTrade(
                                    fu.get("enchantments")
                                        .and_then(|x| x.as_array())
                                        .into_iter()
                                        .flatten()
                                        .filter_map(|en| {
                                            let id = ench_id(en.get("name").and_then(|x| x.as_str()).unwrap_or(""))?;
                                            let a = en.get("min").and_then(|x| x.as_i64()).unwrap_or(1) as i32;
                                            let b = en.get("max").and_then(|x| x.as_i64()).unwrap_or(a as i64) as i32;
                                            Some((id, a, b.max(a)))
                                        })
                                        .collect(),
                                ),
                                "random_aux_value" => {
                                    let (a, b) = range(fu.get("values").unwrap_or(&Value::Null));
                                    Func::Aux((a.max(0)..=b.max(a).max(0)).map(|x| x as u32).collect())
                                }
                                "set_ominous_bottle_amplifier" => {
                                    let (a, b) = range(fu.get("amplifier").unwrap_or(&Value::Null));
                                    Func::Aux((a.max(0)..=b.max(a).max(0)).map(|x| x as u32).collect())
                                }
                                "set_stew_effect" => Func::Aux(fu.get("effects").and_then(|x| x.as_array()).into_iter().flatten().filter_map(|x| x.get("id").and_then(|i| i.as_u64()).map(|i| i as u32)).collect()),
                                "exploration_map" => Func::ExploreMap(s(fu, "destination").unwrap_or_default()),
                                "set_data_from_color_index" => Func::ColorData,
                                "set_damage" => {
                                    let d = fu.get("damage").unwrap_or(&Value::Null);
                                    match d {
                                        Value::Number(n) => {
                                            let x = n.as_f64().unwrap_or(0.0) as f32;
                                            Func::Damage(x, x)
                                        }
                                        _ => Func::Damage(f(d, "min", 0.0), f(d, "max", 0.0)),
                                    }
                                }
                                "enchant_with_levels" => {
                                    let (a, b) = range(fu.get("levels").unwrap_or(&Value::Null));
                                    Func::EnchantLevels(a, b.max(a), fu.get("treasure").and_then(|x| x.as_bool()).unwrap_or(false))
                                }
                                "set_potion" => match potion_meta(fu.get("id").and_then(|x| x.as_str()).unwrap_or("")) {
                                    Some(m) => Func::Potion(m),
                                    None => Func::Other,
                                },
                                _ => Func::Other,
                            })
                            .collect();
                        Kind::Item(s(e, "name").unwrap_or_default(), funcs)
                    }
                    "loot_table" => Kind::Table(s(e, "name").unwrap_or_default()),
                    _ => Kind::Empty,
                };
                let quality = e.get("quality").and_then(|x| x.as_i64()).unwrap_or(0) as i32;
                let conds = e.get("conditions").and_then(|x| x.as_array()).into_iter().flatten().map(parse_cond).collect();
                let sub = if e.get("pools").is_some() { parse_table(e).pools } else { vec![] };
                Entry { weight, quality, kind, conds, sub }
}

/// set_potion の id → ポーションの meta（統合版の番号）
pub(super) fn potion_meta(id: &str) -> Option<u32> {
    Some(match id.trim_start_matches("minecraft:") {
        "water" => 0,
        "mundane" => 1,
        "thick" => 3,
        "awkward" => 4,
        // 矢師の表は下線なしの nightvision
        "night_vision" | "nightvision" => 5,
        "invisibility" => 7,
        "leaping" => 9,
        "fire_resistance" => 12,
        "swiftness" => 14,
        "slowness" => 17,
        "water_breathing" => 19,
        "healing" => 21,
        "harming" => 23,
        "poison" => 25,
        "regeneration" => 28,
        "strength" => 31,
        "weakness" => 34,
        "wither" => 36,
        "turtle_master" => 37,
        "slow_falling" => 40,
        "wind_charged" => 43,
        "weaving" => 44,
        "oozing" => 45,
        "infested" => 46,
        _ => return None,
    })
}

fn def_of(v: &Value) -> MobDef {
    let id = s(v, "id").unwrap_or_default();
    let families: Vec<String> = v.get("families").and_then(|x| x.as_array()).into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
    let ranged = v.get("ranged").map(|r| {
        let iv = r.get("interval").and_then(|x| x.as_array()).cloned().unwrap_or_default();
        let a = iv.first().and_then(|x| x.as_f64()).unwrap_or(1.0) as f32;
        let b = iv.get(1).and_then(|x| x.as_f64()).unwrap_or(a as f64) as f32;
        (s(r, "projectile").unwrap_or_default(), a, b, f(r, "range", 15.0))
    });
    let explode = v.get("explode").map(|e| (f(e, "power", 3.0), f(e, "fuse", 1.5), e.get("griefing").and_then(|x| x.as_bool()).unwrap_or(true)));
    let swell = v.get("swell").and_then(|x| x.as_array()).map(|a| (a[0].as_f64().unwrap_or(2.5) as f32, a[1].as_f64().unwrap_or(6.0) as f32)).unwrap_or((2.5, 6.0));
    let xp = v.get("xp").and_then(|x| x.as_array()).map(|a| (a[0].as_i64().unwrap_or(0) as i32, a[1].as_i64().unwrap_or(0) as i32)).unwrap_or((0, 0));
    let lays = v.get("lays").map(|l| (s(l, "item").unwrap_or_default(), f(l, "min", 300.0) as i32, f(l, "max", 600.0) as i32));
    let hostile = v.get("hostile").and_then(|x| x.as_bool()).unwrap_or(false);
    let melee = v.get("melee").and_then(|x| x.as_f64()).map(|x| x as f32);
    let teleport = v.get("teleport").is_some();
    let has = |n: &str| families.iter().any(|x| x == n);
    let strs = |x: Option<&Value>| -> Vec<String> { x.and_then(|x| x.as_array()).into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect() };
    let breed = v.get("breed").map(|b| Breed { items: strs(b.get("items")), with: strs(b.get("with")), tame: b.get("tame").and_then(|x| x.as_bool()).unwrap_or(false) });
    let baby = v.get("baby").map(|b| BabyDef {
        scale: baby_scale(&id, f(b, "scale", 0.5)),
        size: baby_box(&id),
        duration: f(b, "duration", 1200.0) as i32,
        feed: b.get("feed").and_then(|x| x.as_array()).into_iter().flatten().filter_map(|x| Some((x.get(0)?.as_str()?.to_string(), x.get(1)?.as_f64()? as f32))).collect(),
    });
    let tempt = v.get("tempt").map(|t| (strs(t.get("items")), f(t, "speed", 1.0)));
    let tame = v.get("tame").map(|t| (strs(t.get("items")), f(t, "chance", 1.0)));
    let ride = v.get("ride").map(|r| {
        let seat = r.get("seat").and_then(|x| x.as_array()).map(|a| [0, 1, 2].map(|i| a.get(i).and_then(|x| x.as_f64()).unwrap_or(0.0) as f32)).unwrap_or([0.0, 1.0, 0.0]);
        let c = s(r, "control").unwrap_or_default();
        let control = match c.as_str() {
            "ground" => Control::Ground,
            "vehicle" => Control::Vehicle,
            x if x.starts_with("item:") => Control::Item(x[5..].to_string()),
            _ => Control::None,
        };
        let mut rd = RideDef::single(seat, control, r.get("saddle").and_then(|x| x.as_bool()).unwrap_or(false));
        if let Some((n, seats)) = v.get("id").and_then(|x| x.as_str()).and_then(vanilla_seats) {
            rd.seat_count = n;
            rd.seats = seats;
        }
        rd
    });
    let professions = v
        .get("trades")
        .and_then(|x| x.as_array())
        .into_iter()
        .flatten()
        .map(|t| Profession { variant: f(t, "variant", 0.0) as i32, table: s(t, "table").unwrap_or_default(), name: s(t, "name").unwrap_or_default() })
        .collect();
    let vehicle = match v.get("vehicle").and_then(|x| x.as_str()) {
        Some("boat") => Some(VehicleKind::Boat),
        Some("minecart") => Some(VehicleKind::Minecart),
        _ => None,
    };
    let brain = if vehicle.is_some() {
        Brain::Vehicle
    } else if id == "minecraft:armor_stand" {
        Brain::Stand
    } else if explode.is_some() && hostile {
        Brain::Exploder
    } else if teleport && id.ends_with("enderman") {
        Brain::Enderman
    } else if has("spider") || has("cavespider") {
        Brain::Spider
    } else if ranged.is_some() && hostile {
        Brain::Ranged
    } else if hostile && melee.is_some() {
        Brain::Melee
    } else if f(v, "panic", 0.0) > 0.0 && !has("villager") {
        Brain::Animal
    } else if f(v, "stroll", 0.0) > 0.0 && !has("villager") {
        Brain::Animal
    } else {
        Brain::Idle
    };
    let mut d = MobDef {
        category: s(v, "category").unwrap_or_default(),
        summonable: v.get("summonable").and_then(|x| x.as_bool()).unwrap_or(false),
        health: v.get("health").and_then(|h| h.get("range_max")).and_then(|x| x.as_f64()).map(|x| x as f32).unwrap_or_else(|| f(v, "health", 10.0)),
        health_range: v.get("health").and_then(|h| Some((h.get("range_min")?.as_f64()? as f32, h.get("range_max")?.as_f64()? as f32))),
        speed: match v.get("speed").and_then(|h| Some((h.get("range_min")?.as_f64()? as f32, h.get("range_max")?.as_f64()? as f32))) {
            Some((lo, hi)) => (lo + hi) / 2.0,
            None => f(v, "speed", 0.25),
        },
        speed_range: v.get("speed").and_then(|h| Some((h.get("range_min")?.as_f64()? as f32, h.get("range_max")?.as_f64()? as f32))),
        width: f(v, "width", 0.6),
        height: f(v, "height", 1.8),
        attack: f(v, "attack", 0.0),
        xp,
        burns: v.get("burns").and_then(|x| x.as_bool()).unwrap_or(false),
        fire_immune: v.get("fire_immune").and_then(|x| x.as_bool()).unwrap_or(false),
        kb_resist: f(v, "kb_resist", 0.0),
        follow: f(v, "follow", 16.0),
        stroll: f(v, "stroll", 0.0),
        panic: f(v, "panic", 0.0),
        hostile,
        melee_speed: melee.unwrap_or(1.0),
        ranged,
        explode,
        swell,
        inventory: None,
        teleport,
        angry_speed: f(v, "angry_speed", f(v, "speed", 0.25)),
        loot: s(v, "loot"),
        equipment: s(v, "equipment"),
        gear: super::gear::parse_def(v),
        shear: s(v, "shear"),
        sheared_loot: s(v, "sheared_loot"),
        lays,
        color: v.get("color").and_then(|x| x.as_i64()).map(|x| x as i32),
        avoid_water: v.get("avoid_water").and_then(|x| x.as_bool()).unwrap_or(false),
        brain,
        undead: has("undead"),
        arthropod: has("arthropod"),
        custom: None,
        gravity: true,
        collide: true,
        flies: false,
        climbs: has("spider") || has("cavespider"),
        scale: f(v, "scale", 1.0),
        baby_spawn: f(v, "baby_spawn", 0.0),
        xp_equip: v.get("xp_equip").and_then(|x| Some((x.get(0)?.as_i64()? as i32, x.get(1)?.as_i64()? as i32))),
        variant: f(v, "variant", 0.0) as i32,
        mark_variant: f(v, "mark_variant", 0.0) as i32,
        spawn_random: v
            .get("spawn_random")
            .and_then(|x| x.as_array())
            .map(|sets| {
                sets.iter()
                    .map(|set| {
                        let int = |o: &Value, k: &str| o.get(k).and_then(|x| x.as_i64()).map(|x| x as i32);
                        set.as_array().into_iter().flatten().map(|o| LookPick { w: f(o, "w", 1.0), variant: int(o, "variant"), mark: int(o, "mark_variant"), color: int(o, "color"), color2: int(o, "color2") }).collect()
                    })
                    .collect()
            })
            .unwrap_or_default(),
        skin_id: 0,
        melee_cd: 20,
        retaliate: false,
        must_see: true,
        look: false,
        init_health: v.get("health").and_then(|h| h.get("range_max")).and_then(|x| x.as_f64()).map(|x| x as f32).unwrap_or_else(|| f(v, "health", 10.0)),
        hitboxes: vec![],
        sensors: vec![],
        on_attack: None,
        timer: None,
        despawn_now: false,
        breed,
        baby,
        tempt,
        ride,
        tame,
        professions,
        vehicle,
        special: super::newmob::Special::of(&id),
        signs: super::look::of(&id),
        swim: super::swim::of(&id),
        bpx: None,
        pushable: true,
        push_slack: true,
        families,
        id,
    };
    if let Some(r) = notice(&d.id) {
        d.follow = r;
    }
    nether_end_fixes(&mut d);
    super::newmob::fix_def(&mut d);
    d.pushable = !super::push::NOT_PUSHABLE.contains(&d.id.as_str());
    d.push_slack = !super::push::NO_SLACK.contains(&d.id.as_str());
    d
}

/// 子供の体の箱（1.26.70 の entities/*.json の …_baby の minecraft:collision_box。scale を掛ける前。書いてないモブは大人の箱のまま）。
/// BDS 1.26.70.3 の getAABB で全部確かめた（12/22）: 子狐 0.36×0.42・子馬 0.98×1.12・子亀 0.64×0.21 など
fn baby_box(id: &str) -> Option<(f32, f32)> {
    Some(match id.strip_prefix("minecraft:")? {
        "drowned" | "husk" | "piglin" | "villager_v2" | "zombie" | "zombie_pigman" | "zombie_villager_v2" => (0.98, 1.96),
        "zombie_villager" | "villager" => (0.6, 1.9),
        "frostbite" => (0.49, 0.98),
        "fox" => (0.72, 0.84),
        "squid" | "glow_squid" => (1.0, 1.0),
        "hoglin" | "zoglin" => (1.5, 1.7),
        "horse" | "skeleton_horse" | "zombie_horse" => (1.96, 2.24),
        "nautilus" => (0.44, 0.5),
        "rabbit" => (0.6, 1.0),
        "camel" => (2.11, 3.11),
        "turtle" => (4.0, 1.333333),
        _ => return None,
    })
}

/// 目の高さ（体の高さに対する割合）。BDS 1.26.70.3 の getHeadLocation で測った（12/22 78 種）。鳴き声の出る所も同じ（12/24 bp/KaroSn1）。
/// 前はどのモブも 0.85 で、ガスト・ハッピーガスト（体の真ん中）・パンダ・ブリーズの声と見通しの高さが違った
pub fn head_rate(id: &str) -> f32 {
    match id.strip_prefix("minecraft:").unwrap_or(id) {
        "boat" | "chest_boat" => 0.822,
        "breeze" => 0.7,
        "panda" => 0.95,
        "nautilus" | "zombie_nautilus" => 0.25,
        "ghast" | "happy_ghast" | "minecart" | "chest_minecart" | "hopper_minecart" | "tnt_minecart" | "command_block_minecart" | "tnt" => 0.5,
        "cushion" | "ender_crystal" | "endermite" | "pufferfish" | "fireworks_rocket" | "xp_orb" => 0.0,
        _ => 0.85,
    }
}

/// 人に気づく距離で、表（tools/mobs-from-bp.py。within_radius を使っている）と違うもの。
/// BDS 1.26.70.3（12/24 bp/KaroRg1: 人のまわり 9〜35 に 14 体ずつ並べた）は、follow_range（書いていなければ 16）と、狙う相手の max_dist（同じく 16）の小さいほう。
/// ゾンビ・ハスク・フロストバイト・ドラウンドは 16（within_radius の 25・12 は効いていない）、ウィッチは 10、エヴォーカーは 20（JSON の値。BDS では向かず動かずで
/// 測れていない）、ガストは 28。前はゾンビが 25・ウィッチとエヴォーカーとガストが 32 先の人に気づいた。追うのをやめる距離は ai::gives_up
fn notice(id: &str) -> Option<f32> {
    Some(match id.strip_prefix("minecraft:")? {
        "zombie" | "husk" | "frostbite" | "drowned" => 16.0,
        "witch" => 10.0,
        "evocation_illager" => 20.0,
        "ghast" => 28.0,
        _ => return None,
    })
}

/// 子供の大きさ。フロストバイトとオウムガイの子供は minecraft:scale が無い（箱だけ小さい）
fn baby_scale(id: &str, v: f32) -> f32 {
    if matches!(id, "minecraft:frostbite" | "minecraft:nautilus") { 1.0 } else { v }
}

/// ネザー・エンドのモブの手直し（BDS の表は component_groups の切り替えで決まるものが多く、tools/mobs-from-bp.py の値だけでは動かない）。
fn nether_end_fixes(d: &mut MobDef) {
    match d.id.as_str() {
        // ゾンビピグリン: 自分からは狙わず、殴られたら仕返し（hurt_by_target）
        "minecraft:zombie_pigman" => {
            d.brain = Brain::Melee;
            d.retaliate = true;
        }
        // マグマキューブ: 中の大きさ（slime_medium: variant 2・体力 4・攻撃 4・1.04×1.02）で近づいて当たる
        "minecraft:magma_cube" => {
            d.brain = Brain::Melee;
            d.melee_speed = 1.0;
            d.variant = 2;
            d.health = 4.0;
            d.init_health = 4.0;
            d.attack = 4.0;
            d.width = 1.04;
            d.height = 1.02;
            d.speed = 0.66;
            if d.loot.is_none() {
                d.loot = Some("loot_tables/entities/magma_cube.json".into());
            }
            d.xp = (2, 2);
        }
        // ファントム: 飛ぶ・回る・急降下は phantom.rs の think（circle_around_anchor・swoop_attack・movement.glide）。湧かせるのも phantom.rs
        "minecraft:phantom" => {
            d.brain = Brain::Melee;
            d.hostile = true;
            d.flies = true;
            d.gravity = false;
            d.must_see = false;
            d.speed = d.speed.max(0.3);
            d.melee_speed = 1.0;
        }
        // ゾグリン: 人にも近づいて殴る（nearest_attackable_target はゾグリンとクリーパー以外すべて。表は hostile: false・attack 0 で、
        // 12/13 までは人を狙わなかった。BDS 1.26.70.3 は人を殴る。傷は more.rs の zoglin_damage が 3〜8 に置き換える）
        "minecraft:zoglin" => {
            d.brain = Brain::Melee;
            d.hostile = true;
            if d.attack <= 0.0 {
                d.attack = 3.0;
            }
        }
        // ピグリンブルート: 近づいて殴る（表は hostile: false のままで、人が隣にいても殴らなかった。BDS 1.26.70.3: 金の斧で 10・20 tick ごと）
        "minecraft:piglin_brute" => {
            d.brain = Brain::Melee;
            d.hostile = true;
            d.melee_speed = 1.0;
        }
        // シルバーフィッシュ: 8 以内の人を自分から狙う（nearest_attackable_target の max_dist 8。melee が怒りの組にあるため表では動かない型に
        // なっていて、殴られても噛まなかった。BDS 1.26.70.3: 1・20 tick ごと）
        "minecraft:silverfish" => {
            d.brain = Brain::Melee;
            d.melee_speed = 1.0;
            d.follow = 8.0;
            // must_see は書いていない（壁の向こうの人も狙う。BDS 1.26.70.3 12/24 bp/KaroVis1）
            d.must_see = false;
        }
        // シュルカー: 落ちない・動かない（くっつく所とテレポートは shulker.rs）
        "minecraft:shulker" => {
            d.gravity = false;
            d.must_see = true;
        }
        // ガスト: 飛んで火の玉（大）を撃つ
        "minecraft:ghast" => {
            d.flies = true;
            d.gravity = false;
            d.speed = d.speed.max(0.1);
        }
        // ブレイズ: 浮いて小さな火の玉（ranged_mode: 3〜5 秒・届く 48 だが狙うのは follow の 48 → 32 まで）
        "minecraft:blaze" => {
            // 重力あり・ゆっくり降りる（mod.rs）
            d.ranged = Some(("minecraft:small_fireball".into(), 3.0, 5.0, 16.0));
            d.brain = Brain::Ranged;
        }
        // 襲撃のモブ（raid.rs）: BDS の表は component_groups で決まるので、型を当てる
        // ラヴェジャー: 近づいて殴る
        "minecraft:ravager" => {
            d.brain = Brain::Melee;
            d.melee_speed = 1.0;
        }
        // ヴェックス: 飛んで壁を抜け、近づいて殴る
        "minecraft:vex" => {
            d.brain = Brain::Melee;
            d.flies = true;
            d.gravity = false;
            d.collide = false;
            d.must_see = true;
            d.follow = 70.0;
            d.melee_speed = 1.0;
        }
        // ウィッチ: ポーションを投げる（3 秒おき・10 ブロック）
        "minecraft:witch" => {
            d.brain = Brain::Ranged;
            d.hostile = true;
            d.ranged = Some(("minecraft:splash_potion".into(), 3.0, 3.0, 10.0));
            // must_see は書いていない（壁の向こうの人も狙う。投げるのは見えてから）
            d.must_see = false;
        }
        // エヴォーカー: 動きと呪文は evoker.rs
        "minecraft:evocation_illager" => {
            d.brain = Brain::Ranged;
            d.hostile = true;
        }
        // エンダードラゴン・エンドクリスタル: 動きは dragon.rs が持つ（重力なし）
        "minecraft:ender_dragon" | "minecraft:ender_crystal" => {
            d.gravity = false;
        }
        _ => {}
    }
}

pub(crate) fn raw_json() -> Vec<u8> {
    if let Some(bp) = crate::data::vanilla().bp_dir.as_ref() {
        if let Some(dir) = bp.parent() {
            if let Ok(b) = std::fs::read(dir.join("mobs.json")) {
                return b;
            }
        }
    }
    include_bytes!("../../../data/vanilla/1.26.66/mobs.json").to_vec()
}

impl MobTables {
    pub fn load() -> Self {
        let v: Value = serde_json::from_slice(&raw_json()).expect("mobs.json");
        let mut defs = vec![];
        let mut by_id = HashMap::new();
        if let Some(m) = v.get("mobs").and_then(|x| x.as_object()) {
            for d in m.values() {
                let d = def_of(d);
                by_id.insert(d.id.clone(), defs.len());
                defs.push(d);
            }
        }
        // 古い mobs.json（付きのトロッコが無い）: トロッコの表を写して乗れないものにする
        if let Some(&base) = by_id.get("minecraft:minecart") {
            for n in ["minecraft:chest_minecart", "minecraft:hopper_minecart", "minecraft:tnt_minecart", "minecraft:command_block_minecart"] {
                if !by_id.contains_key(n) {
                    let mut d: MobDef = defs[base].clone();
                    d.id = n.to_string();
                    d.ride = None;
                    by_id.insert(d.id.clone(), defs.len());
                    defs.push(d);
                }
            }
        }
        // 絵画・首ひもの結び目（行動パックに定義が無い。hanging.rs が動かす）
        if let Some(&base) = by_id.get("minecraft:armor_stand") {
            for (n, w, h, summon) in [("minecraft:painting", 0.5, 0.5, false), ("minecraft:leash_knot", 0.375, 0.5, true)] {
                if !by_id.contains_key(n) {
                    let mut d: MobDef = defs[base].clone();
                    d.id = n.to_string();
                    d.brain = Brain::Hang;
                    d.width = w;
                    d.height = h;
                    d.health = 1.0;
                    d.init_health = 1.0;
                    d.summonable = summon;
                    d.gravity = false;
                    d.collide = false;
                    d.loot = None;
                    d.families = vec![n.trim_start_matches("minecraft:").to_string()];
                    d.category = String::new();
                    by_id.insert(d.id.clone(), defs.len());
                    defs.push(d);
                }
            }
        }
        // クッション（1.26.70。行動パックの定義に minecraft:health が無く mobs.json に入らない。hanging.rs が動かす）
        // 当たりの箱 0.999×0.249・席 [0, 0.0625, 0]（bedrock-samples の cushion.json）
        if let Some(&base) = by_id.get("minecraft:armor_stand") {
            if !by_id.contains_key(super::hanging::CUSHION) {
                let mut d: MobDef = defs[base].clone();
                d.id = super::hanging::CUSHION.to_string();
                d.brain = Brain::Hang;
                d.width = 0.999;
                d.height = 0.249;
                d.health = 1.0;
                d.init_health = 1.0;
                d.summonable = true;
                d.gravity = false;
                d.collide = false;
                d.loot = None;
                d.families = vec!["cushion".into(), "inanimate".into(), "actor".into()];
                d.category = String::new();
                let mut rd = RideDef::single([0.0, 0.0625, 0.0], Control::None, false);
                if let Some((n, seats)) = vanilla_seats("minecraft:cushion") {
                    rd.seat_count = n;
                    rd.seats = seats;
                }
                d.ride = Some(rd);
                by_id.insert(d.id.clone(), defs.len());
                defs.push(d);
            }
        }
        // NPC（行動パックの npc.json に minecraft:health が無く mobs.json から落ちる。npc.rs）
        if let Some(&base) = by_id.get("minecraft:armor_stand") {
            if !by_id.contains_key(super::npc::ID) {
                let d = super::npc::def(&defs[base]);
                by_id.insert(d.id.clone(), defs.len());
                defs.push(d);
            }
        }
        let mut loot: HashMap<String, LootTable> = v.get("loot_tables").and_then(|x| x.as_object()).map(|m| m.iter().map(|(k, t)| (k.clone(), parse_table(t))).collect()).unwrap_or_default();
        // mobs.json に入っていない表（大きさで変わるマグマキューブ・釣り）
        // 釣り（fishing.rs。宝・がらくた・魚の 3 つの表を quality と幸運で選ぶ）
        macro_rules! bp_loot {
            ($p:literal) => {
                ($p, include_str!(concat!("../../../data/vanilla/1.26.66/bp/", $p)))
            };
        }
        for (path, text) in [
            bp_loot!("loot_tables/entities/magma_cube.json"),
            // 沼地のスケルトンを刈る（more.rs）
            bp_loot!("loot_tables/entities/bogged_shear.json"),
            // ピグリンの物々交換（barter.rs）
            bp_loot!("loot_tables/entities/piglin_barter.json"),
            bp_loot!("loot_tables/gameplay/fishing.json"),
            bp_loot!("loot_tables/gameplay/fishing/fish.json"),
            bp_loot!("loot_tables/gameplay/fishing/junk.json"),
            bp_loot!("loot_tables/gameplay/fishing/treasure.json"),
            bp_loot!("loot_tables/gameplay/jungle_fishing.json"),
            bp_loot!("loot_tables/gameplay/fishing/jungle_fish.json"),
            bp_loot!("loot_tables/gameplay/fishing/jungle_junk.json"),
            // スニッファーの掘り出し物・トライアルスポナー/保管庫（newmob.rs・trial.rs）
            bp_loot!("loot_tables/gameplay/entities/sniffer_seeds.json"),
            bp_loot!("loot_tables/spawners/trial_chamber/key.json"),
            bp_loot!("loot_tables/spawners/trial_chamber/consumables.json"),
            bp_loot!("loot_tables/spawners/trial_chamber/items_to_drop_when_ominous.json"),
            bp_loot!("loot_tables/spawners/ominous/trial_chamber/key.json"),
            bp_loot!("loot_tables/spawners/ominous/trial_chamber/consumables.json"),
            bp_loot!("loot_tables/chests/trial_chambers/reward.json"),
            bp_loot!("loot_tables/chests/trial_chambers/reward_common.json"),
            bp_loot!("loot_tables/chests/trial_chambers/reward_rare.json"),
            bp_loot!("loot_tables/chests/trial_chambers/reward_unique.json"),
            bp_loot!("loot_tables/chests/trial_chambers/reward_ominous.json"),
            bp_loot!("loot_tables/chests/trial_chambers/reward_ominous_common.json"),
            bp_loot!("loot_tables/chests/trial_chambers/reward_ominous_rare.json"),
            bp_loot!("loot_tables/chests/trial_chambers/reward_ominous_unique.json"),
            // ブラシではく怪しげな砂・砂利の中身（blocks/brush.rs）
            bp_loot!("loot_tables/entities/desert_pyramid_brushable_block.json"),
            bp_loot!("loot_tables/entities/desert_well_brushable_block.json"),
            bp_loot!("loot_tables/entities/cold_ocean_ruins_brushable_block.json"),
            bp_loot!("loot_tables/entities/warm_ocean_ruins_brushable_block.json"),
            bp_loot!("loot_tables/entities/trail_ruins_brushable_block_common.json"),
            bp_loot!("loot_tables/entities/trail_ruins_brushable_block_rare.json"),
            bp_loot!("loot_tables/entities/empty_brushable_block.json"),
        ] {
            if !loot.contains_key(path) {
                if let Ok(j) = serde_json::from_str::<Value>(text) {
                    loot.insert(path.to_string(), parse_table(&j));
                }
            }
        }
        // 入れ物の宝の表（loot.rs）
        for (path, text) in crate::game::loot::TABLES {
            if !loot.contains_key(*path) {
                if let Ok(j) = serde_json::from_str::<Value>(text) {
                    loot.insert(path.to_string(), parse_table(&j));
                }
            }
        }
        let mut pack_trades: Vec<(String, Value)> = vec![];
        let mut spawn: HashMap<String, super::spawn::Rules> = v.get("spawn_rules").and_then(|x| x.as_object()).map(|m| m.iter().map(|(k, r)| (k.clone(), super::spawn::Rules::parse(r))).collect()).unwrap_or_default();
        // 行動パックの独自モブ（minecraft: の上書きは表を変えない。番号はバニラの後ろ）
        if let Some(a) = crate::game::addon::get() {
            for (i, e) in a.entities.iter().enumerate() {
                if e.id.starts_with("minecraft:") {
                    continue;
                }
                let d = super::custom::build(e, i as u32, &[]);
                by_id.insert(d.id.clone(), defs.len());
                defs.push(d);
            }
            for (path, j) in a.entity_loot.lock().unwrap().take().unwrap_or_default() {
                if path.starts_with("trading/") {
                    pack_trades.push((path, j));
                } else {
                    loot.insert(path, parse_table(&j));
                }
            }
            // 行動パックの湧き方（バニラの上書きも）
            for j in a.spawn_rules.lock().unwrap().take().unwrap_or_default() {
                if let Some((id, r)) = super::spawn::Rules::from_bp(&j) {
                    spawn.insert(id, r);
                }
            }
        }
        let mut natural: Vec<usize> = super::spawn::NATURAL.iter().filter_map(|n| by_id.get(*n).copied()).collect();
        for (id, &i) in &by_id {
            if defs[i].custom.is_some() && spawn.contains_key(id) && !natural.contains(&i) {
                natural.push(i);
            }
        }
        if natural.len() > super::spawn::NATURAL.len() {
            eprintln!("モブ: 行動パックの湧き方 {} 種（{}）", natural.len() - super::spawn::NATURAL.len(), natural.iter().skip(super::spawn::NATURAL.len()).map(|&i| defs[i].id.as_str()).collect::<Vec<_>>().join("・"));
        }
        let mut trades: HashMap<String, super::trade::TradeTable> = v.get("trade_tables").and_then(|x| x.as_object()).map(|m| m.iter().map(|(k, t)| (k.clone(), super::trade::TradeTable::parse(t))).collect()).unwrap_or_default();
        // 行動パックの取引の表（同じパスはパックが勝つ）
        for (path, j) in pack_trades {
            trades.insert(path, super::trade::TradeTable::parse(&j));
        }
        Self { defs, by_id, loot, spawn, trades, natural }
    }

    /// 名前から（minecraft: は無くてよい。villager は villager_v2 など BDS と同じ別名も）。
    pub fn find(&self, name: &str) -> Option<usize> {
        let n = name.to_ascii_lowercase();
        let n = if n.contains(':') { n } else { format!("minecraft:{n}") };
        let n = match n.as_str() {
            "minecraft:villager" => "minecraft:villager_v2".to_string(),
            "minecraft:zombie_villager" => "minecraft:zombie_villager_v2".to_string(),
            "minecraft:zombified_piglin" => "minecraft:zombie_pigman".to_string(),
            _ => n,
        };
        self.by_id.get(&n).copied()
    }

    pub fn has_loot(&self, path: &str) -> bool {
        self.loot.contains_key(path)
    }

    /// その表（中で呼ぶ表も）に、宝の地図（exploration_map）を作る項目があるか。
    /// 地図は行き先の構造物を探すので重い（1 つ 0.6〜2.6 秒）。チャンクを読んだときには開けず、入れ物を開けたときに作る
    pub fn loot_makes_map(&self, path: &str) -> bool {
        fn pools(t: &MobTables, ps: &[Pool], depth: u8) -> bool {
            ps.iter().any(|p| {
                p.entries.iter().any(|e| {
                    pools(t, &e.sub, depth)
                        || match &e.kind {
                            Kind::Item(_, f) => f.iter().any(|x| matches!(x, Func::ExploreMap(_))),
                            Kind::Table(n) => depth < 4 && t.loot.get(n.as_str()).is_some_and(|l| pools(t, &l.pools, depth + 1)),
                            Kind::Empty => false,
                        }
                })
            })
        }
        self.loot.get(path).is_some_and(|l| pools(self, &l.pools, 0))
    }

    /// ドロップ表を振る。
    pub fn roll(&self, path: &str, ctx: &LootCtx, t: &Tables, rng: &mut Rng) -> Vec<Stack> {
        let mut out = vec![];
        self.roll_into(path, ctx, t, rng, &mut out, 0, None);
        out
    }

    /// 入れ物の表を振る（biome_has_tag の条件に、入れ物の場所のバイオームのタグを使う）
    pub fn roll_at(&self, path: &str, ctx: &LootCtx, t: &Tables, rng: &mut Rng, tags: Option<&[String]>) -> Vec<Stack> {
        let mut out = vec![];
        self.roll_into(path, ctx, t, rng, &mut out, 0, tags);
        out
    }

    fn cond_ok(c: &Cond, ctx: &LootCtx, rng: &mut Rng, tags: Option<&[String]>) -> bool {
        match c {
            Cond::KilledByPlayer => ctx.killed_by_player,
            Cond::KilledByPets => ctx.killed_by_player || KILL.with(|k| k.borrow().pet),
            Cond::KilledBy(n) => KILL.with(|k| k.borrow().by == n) || n == "minecraft:player" && ctx.killed_by_player,
            Cond::DamagedBy(n) => KILL.with(|k| k.borrow().proj == n),
            Cond::PassengerOf(n) => KILL.with(|k| k.borrow().vehicle == n),
            Cond::IsBaby => KILL.with(|k| k.borrow().baby),
            Cond::Chance(x) => rng.f32() < *x,
            Cond::ChanceLooting(x, m) => rng.f32() < x + m * ctx.looting as f32,
            Cond::Difficulty(d) => rng.f32() < d[ctx.difficulty.clamp(0, 3) as usize],
            Cond::Regional(x) => rng.f32() < x * regional(ctx.difficulty),
            Cond::BiomeTag(tag, neg) => tags.is_some_and(|ts| ts.iter().any(|t| t == tag)) != *neg,
            Cond::Never => false,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn roll_into(&self, path: &str, ctx: &LootCtx, t: &Tables, rng: &mut Rng, out: &mut Vec<Stack>, depth: u32, tags: Option<&[String]>) {
        let Some(table) = self.loot.get(path) else { return };
        if depth > 4 {
            return;
        }
        self.roll_pools(&table.pools, ctx, t, rng, out, depth, tags);
    }

    #[allow(clippy::too_many_arguments)]
    fn roll_pools(&self, pools: &[Pool], ctx: &LootCtx, t: &Tables, rng: &mut Rng, out: &mut Vec<Stack>, depth: u32, tags: Option<&[String]>) {
        if depth > 8 {
            return;
        }
        for p in pools {
            let ok = p.conds.iter().all(|c| Self::cond_ok(c, ctx, rng, tags));
            if !ok || p.entries.is_empty() {
                continue;
            }
            if let Some((initial, bonus, chance)) = p.tiers {
                // 段: 1〜initial、bonus 回まで bonus_chance で上がる
                let mut tier = rng.range(1, initial.max(1));
                for _ in 0..bonus {
                    if rng.f32() < chance {
                        tier += 1;
                    }
                }
                if let Some(e) = p.entries.get((tier as usize).saturating_sub(1).min(p.entries.len() - 1)) {
                    self.entry(e, ctx, t, rng, out, depth, tags);
                }
                continue;
            }
            let n = rng.range(p.rolls.0, p.rolls.1.max(p.rolls.0));
            // 重み（幸運があれば 重み + quality × 幸運、0 より下は 0）
            let weight = |e: &Entry| -> u32 { if ctx.luck == 0 { e.weight } else { (e.weight as i32 + e.quality * ctx.luck).max(0) as u32 } };
            for _ in 0..n {
                // 条件のある項目は、振るたびに通るものだけ候補にする
                let cands: Vec<&Entry> = p.entries.iter().filter(|e| e.conds.iter().all(|c| Self::cond_ok(c, ctx, rng, tags))).collect();
                let total: u32 = cands.iter().map(|e| weight(e)).sum();
                if total == 0 {
                    continue;
                }
                let mut x = (rng.next() % total as u64) as u32;
                let mut pick = cands[0];
                for e in cands {
                    let w = weight(e);
                    if x < w {
                        pick = e;
                        break;
                    }
                    x -= w;
                }
                self.entry(pick, ctx, t, rng, out, depth, tags);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn entry(&self, e: &Entry, ctx: &LootCtx, t: &Tables, rng: &mut Rng, out: &mut Vec<Stack>, depth: u32, tags: Option<&[String]>) {
        self.entry_one(e, ctx, t, rng, out, depth, tags);
        if !e.sub.is_empty() {
            self.roll_pools(&e.sub, ctx, t, rng, out, depth + 1, tags);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn entry_one(&self, e: &Entry, ctx: &LootCtx, t: &Tables, rng: &mut Rng, out: &mut Vec<Stack>, depth: u32, tags: Option<&[String]>) {
        match &e.kind {
            Kind::Table(p) => self.roll_into(p, ctx, t, rng, out, depth + 1, tags),
            Kind::Empty => {}
            Kind::Item(name, funcs) => {
                let mut name = name.clone();
                let mut count = 1i32;
                let mut meta = 0u32;
                let mut damage: Option<f32> = None;
                let mut ench: Option<(i32, bool)> = None;
                // そのまま付けるエンチャント（番号, レベル）
                let mut fixed: Vec<(i32, i32)> = vec![];
                let mut random_ench = false;
                let mut map_to: Option<&str> = None;
                for fu in funcs {
                    match *fu {
                        Func::Count(a, b) => count = rng.range(a, b.max(a)),
                        Func::Looting(a, b, lim) => {
                            if ctx.looting > 0 {
                                count += rng.range(a, b.max(a)) * ctx.looting;
                                if lim > 0 {
                                    count = count.min(lim);
                                }
                            }
                        }
                        Func::Smelt => {
                            if ctx.on_fire {
                                // 昔の名前（muttonRaw・fish）は今の名前に直してから「cooked_」を付ける
                                let (base, _) = modern_name(t, name.clone(), meta);
                                let cooked = format!("minecraft:cooked_{}", base.trim_start_matches("minecraft:"));
                                if t.by_name(&cooked).is_some() {
                                    name = cooked;
                                }
                            }
                        }
                        Func::ColorData => meta = ctx.color.clamp(0, 15) as u32,
                        Func::Damage(a, b) => damage = Some(a + (b - a).max(0.0) * rng.f32()),
                        Func::EnchantLevels(a, b, tr) => ench = Some((rng.range(a, b), tr)),
                        Func::Potion(m) => meta = m,
                        Func::DataRange(a, b) => meta = rng.range(a as i32, b as i32) as u32,
                        Func::EnchantRandom => random_ench = true,
                        Func::EnchantGear(c) => {
                            let r = regional(ctx.difficulty);
                            if rng.f32() < c * r {
                                ench = Some((5 + rng.below((18.0 * r) as i32 + 1), false));
                            }
                        }
                        Func::Specific(ref l) => {
                            for &(id, a, b) in l {
                                fixed.push((id, rng.range(a, b)));
                            }
                        }
                        Func::BookTrade(ref l) => {
                            if !l.is_empty() {
                                let (id, a, b) = l[rng.below(l.len() as i32) as usize];
                                fixed.push((id, rng.range(a, b)));
                            }
                        }
                        Func::Aux(ref l) => {
                            if !l.is_empty() {
                                meta = l[rng.below(l.len() as i32) as usize];
                            }
                        }
                        Func::ExploreMap(ref d) => map_to = Some(d.as_str()),
                        Func::Other => {}
                    }
                }
                (name, meta) = modern_name(t, name, meta);
                if count <= 0 {
                    return;
                }
                // 空気は物にならない（BDS 1.26.70.3 は何も落とさない。12/12 アドオンの「10 回に 1 回だけ出る」表の外れの欄で確かめた）
                if name == "minecraft:air" {
                    return;
                }
                let Some(info) = t.by_name(&name) else { return };
                let max = info.max_count.max(1) as i32;
                let block_rid = t.item_block(&name, meta);
                // 宝の地図: 白紙の地図に行き先の印（karo_map_dest）を付けて返す。箱の中身にするとき（loot::fill）に、行き先を探した地図に替える。
                // 替えられないとき（印が残ったまま）は白紙の地図のまま
                if let Some(d) = map_to {
                    if let Some(m) = t.by_name("minecraft:empty_map") {
                        let nbt = crate::proto::nbt::Compound::new().with("karo_map_dest", crate::proto::nbt::Value::String(d.to_string()));
                        out.push(Stack { id: m.id, meta: 0, count: 1, block_rid: 0, nbt: Some(nbt), stack_id: 0 });
                    }
                    return;
                }
                // 耐久の傷み・エンチャント（1 個ずつの物）
                if damage.is_some() || ench.is_some() || random_ench || !fixed.is_empty() {
                    let mut st = Stack { id: info.id, meta, count: 1, block_rid, nbt: None, stack_id: 0 };
                    if let Some(f) = damage {
                        let d = (info.durability as f32 * f.clamp(0.0, 1.0)) as i32;
                        if info.durability > 0 && d > 0 {
                            crate::game::enchant::set_damage(&mut st, d.min(info.durability - 1));
                        }
                    }
                    if let Some((lv, treasure)) = ench {
                        st = crate::game::enchant::enchant_with_levels(t, &st, lv, treasure, rng);
                    }
                    if random_ench {
                        // enchant_randomly は「レベル 1〜30 の enchant_with_levels（宝なし）」と同じ分布。treasure を書いても宝は出ず、何も付かないこともある
                        // （BDS 1.26.70.3 で本・ダイヤの剣・釣り竿・鉄のブーツ・エリトラを 1215 個ずつ出して比べた。12/22 par-craft KaroCrF）
                        st = crate::game::enchant::enchant_with_levels(t, &st, rng.range(1, 30), false, rng);
                    }
                    if !fixed.is_empty() {
                        let mut l = crate::game::enchant::list(&st);
                        l.extend(fixed.iter().copied());
                        st = crate::game::enchant::apply_table(t, &st, &l);
                    }
                    out.push(st);
                    return;
                }
                while count > 0 {
                    let c = count.min(max);
                    out.push(Stack { id: info.id, meta, count: c as u8, block_rid, nbt: None, stack_id: 0 });
                    count -= c;
                }
            }
        }
    }

    /// 表で使うアイテムの名前のうち、アイテムの一覧に無いもの（起動時の点検用）。
    pub fn unknown_items(&self, t: &Tables) -> Vec<String> {
        let mut v = vec![];
        for table in self.loot.values() {
            for p in &table.pools {
                for e in &p.entries {
                    if let Kind::Item(n, _) = &e.kind {
                        if n != "minecraft:wool" && t.by_name(n).is_none() && !v.contains(n) {
                            v.push(n.clone());
                        }
                    }
                }
            }
        }
        v
    }
}

/// SetLastHurtBy などに使う ActorType（番号の下 8 ビットは AvailableActorIdentifiers の rid、上は種類の印）。
/// BDS 1.26.66 で撮った値: ゾンビ 0x30B20・ハスク 0x30B2F・スケルトン 0x110B22・ウィザースケルトン 0x110B30・ヴィンディケーター 0xB39・独自モブ 0x100。
/// 印は種類の家族から: スケルトン 0x110B00・ゾンビ（アンデッド）0x30B00・アンデッド 0x10B00・節足動物 0x40B00・敵 0xB00・
/// 飼える動物 0x5300・動物 0x1300・水の動物 0x2300・ほか 0x100（Mob）。プレイヤーは 0x13F。
pub fn actor_type(id: &str) -> i32 {
    if id == "minecraft:player" {
        return 0x13f;
    }
    if !id.starts_with("minecraft:") {
        return 0x100;
    }
    static RID: std::sync::OnceLock<std::collections::HashMap<String, i32>> = std::sync::OnceLock::new();
    let rids = RID.get_or_init(|| {
        use crate::proto::nbt::{Enc, Value};
        let mut m = std::collections::HashMap::new();
        let base = crate::data::vanilla().bds.get(&119).map(|b| b.to_vec()).unwrap_or_default();
        if let Ok(root) = crate::proto::nbt::read_compound(&mut crate::proto::io::Reader::new(&base), Enc::Network) {
            if let Some(Value::List(_, list)) = root.get("idlist") {
                for v in list {
                    if let Value::Compound(c) = v {
                        if let (Some(i), Some(r)) = (c.str("id"), c.int("rid")) {
                            m.insert(i.to_string(), r as i32);
                        }
                    }
                }
            }
        }
        m
    });
    let low = rids.get(id).copied().unwrap_or(0) & 0xff;
    let t = super::tables();
    let Some(d) = t.find(id).map(|i| &t.defs[i]) else { return 0x100 | low };
    let fam = |f: &str| d.families.iter().any(|x| x == f);
    let flags = if fam("skeleton") {
        0x110b00
    } else if d.undead && fam("zombie") {
        0x30b00
    } else if d.undead {
        0x10b00
    } else if d.arthropod && (d.hostile || fam("monster")) {
        0x40b00
    } else if d.hostile || fam("monster") {
        0xb00
    } else if matches!(id, "minecraft:wolf" | "minecraft:cat" | "minecraft:parrot" | "minecraft:ocelot") {
        0x5300
    } else if fam("fish") || matches!(id, "minecraft:squid" | "minecraft:glow_squid" | "minecraft:dolphin") {
        0x2300
    } else if fam("animal") || d.category == "creature" {
        0x1300
    } else {
        0x100
    };
    flags | low
}

/// 戦利品の表の昔の名前を、今のアイテムの名前に直す（BDS の表は昔の名前のまま。BDS は読み替える。
/// 直さないと by_name で見つからず、その物だけ黙って出ない）。全部の表の名前が直ることは loot_names::loot_names_resolve で見張る。
pub fn modern_name(t: &Tables, mut name: String, mut meta: u32) -> (String, u32) {
    const DYES: [&str; 16] = [
        "ink_sac", "red_dye", "green_dye", "cocoa_beans", "lapis_lazuli", "purple_dye", "cyan_dye", "light_gray_dye", "gray_dye", "pink_dye", "lime_dye", "yellow_dye", "light_blue_dye", "magenta_dye",
        "orange_dye", "bone_meal",
    ];
    const WOODS: [&str; 6] = ["oak", "spruce", "birch", "jungle", "acacia", "dark_oak"];
    const SKULLS: [&str; 7] = ["skeleton_skull", "wither_skeleton_skull", "zombie_head", "player_head", "creeper_head", "dragon_head", "piglin_head"];
    let short = name.trim_start_matches("minecraft:").to_string();
    let new: Option<String> = match short.as_str() {
        "fish" => Some("cod".into()),
        "cooked_fish" => Some("cooked_cod".into()),
        "clownfish" => Some("tropical_fish".into()),
        "netherStar" => Some("nether_star".into()),
        "waterlily" => Some("lily_pad".into()),
        "muttonRaw" => Some("mutton".into()),
        "muttonCooked" => Some("cooked_mutton".into()),
        "appleEnchanted" => Some("enchanted_golden_apple".into()),
        "horsearmoriron" => Some("iron_horse_armor".into()),
        "horsearmorgold" => Some("golden_horse_armor".into()),
        "horsearmordiamond" => Some("diamond_horse_armor".into()),
        "horsearmorleather" => Some("leather_horse_armor".into()),
        "fireball" => Some("fire_charge".into()),
        "speckled_melon" => Some("glistering_melon_slice".into()),
        "totem" => Some("totem_of_undying".into()),
        "chain" => Some("iron_chain".into()),
        // 宝の地図（exploration_map の印が付く。白紙の地図に行き先を書いて返す）
        // 地図の名前だけの項目（行き先なし）は BDS 1.26.70.3 では描いた地図（tag は map_uuid だけ・meta 0。12/14 /loot で撮った）。行き先つきは上の map_to で白紙の地図の印に替える
        "map" => Some("filled_map".into()),
        "emptyMap" => Some("empty_map".into()),
        "turtle_shell_piece" => Some("turtle_scute".into()),
        // バケツは値で中身が決まっていた（取引の表の bucket:10 = 溶岩・bucket:5 = フグ入り など）
        "bucket" if meta != 0 => match meta {
            1 => Some("milk_bucket".into()),
            2 => Some("cod_bucket".into()),
            3 => Some("salmon_bucket".into()),
            4 => Some("tropical_fish_bucket".into()),
            5 => Some("pufferfish_bucket".into()),
            8 => Some("water_bucket".into()),
            10 => Some("lava_bucket".into()),
            _ => None,
        },
        // 原木は種類ごとの名前になり、値は使わない（取引の表の birch_log:2 など）
        n if n.ends_with("_log") && meta != 0 => Some(n.to_string()),
        "dye" => Some(DYES[meta as usize & 15].into()),
        "wool" => Some(format!("{}_wool", COLORS[meta as usize & 15])),
        "sapling" => Some(format!("{}_sapling", WOODS[(meta as usize & 7).min(5)])),
        "sign" => Some(format!("{}_sign", WOODS[(meta as usize).min(5)])),
        "skull" => Some(SKULLS[(meta as usize).min(6)].into()),
        n if n.starts_with("record_") => Some(format!("music_disc_{}", &n[7..])),
        _ => None,
    };
    if let Some(n) = new {
        let full = format!("minecraft:{n}");
        // 版によっては昔の名前のほうが表にある。今の名前が無ければ、そのままにする
        if t.by_name(&full).is_some() || t.by_name(&name).is_none() {
            name = full;
            meta = 0;
        }
    }
    (name, meta)
}

#[cfg(test)]
mod loot_names {
    use super::*;

    fn walk(v: &serde_json::Value, out: &mut Vec<(String, u32)>) {
        match v {
            serde_json::Value::Object(o) => {
                if o.get("type").and_then(|x| x.as_str()) == Some("item") {
                    if let Some(n) = o.get("name").and_then(|x| x.as_str()) {
                        let mut metas = vec![0u32];
                        for f in o.get("functions").and_then(|x| x.as_array()).into_iter().flatten() {
                            if f["function"].as_str() == Some("set_data") {
                                if let Some(d) = f["data"].as_u64() {
                                    metas = vec![d as u32];
                                } else if let (Some(a), Some(b)) = (f["data"]["min"].as_u64(), f["data"]["max"].as_u64()) {
                                    metas = (a as u32..=b as u32).collect();
                                }
                            }
                        }
                        let n = if n.contains(':') { n.to_string() } else { format!("minecraft:{n}") };
                        out.extend(metas.into_iter().map(|m| (n.clone(), m)));
                    }
                }
                o.values().for_each(|x| walk(x, out));
            }
            serde_json::Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
            _ => {}
        }
    }

    fn files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                files(&p, out);
            } else if p.extension().is_some_and(|x| x == "json") {
                out.push(p);
            }
        }
    }

    #[test]
    fn old_names_with_values() {
        let t = Tables::load(&crate::data::vanilla_items());
        let m = |n: &str, v: u32| modern_name(&t, n.to_string(), v);
        assert_eq!(m("minecraft:dye", 4), ("minecraft:lapis_lazuli".to_string(), 0));
        assert_eq!(m("minecraft:dye", 15), ("minecraft:bone_meal".to_string(), 0));
        assert_eq!(m("minecraft:bucket", 10), ("minecraft:lava_bucket".to_string(), 0));
        assert_eq!(m("minecraft:bucket", 5), ("minecraft:pufferfish_bucket".to_string(), 0));
        assert_eq!(m("minecraft:bucket", 0), ("minecraft:bucket".to_string(), 0));
        assert_eq!(m("minecraft:birch_log", 2), ("minecraft:birch_log".to_string(), 0));
        assert_eq!(m("minecraft:skull", 1), ("minecraft:wither_skeleton_skull".to_string(), 0));
        assert_eq!(m("minecraft:wool", 14), ("minecraft:red_wool".to_string(), 0));
        assert_eq!(m("minecraft:muttonRaw", 0), ("minecraft:mutton".to_string(), 0));
        assert_eq!(m("minecraft:record_13", 0), ("minecraft:music_disc_13".to_string(), 0));
        // 値に意味のある物はそのまま
        assert_eq!(m("minecraft:potion", 8), ("minecraft:potion".to_string(), 8));
        assert_eq!(m("minecraft:banner", 11), ("minecraft:banner".to_string(), 11));
        assert_eq!(m("minecraft:emerald", 0), ("minecraft:emerald".to_string(), 0));
    }

    /// バニラの戦利品の表（箱・モブ・釣り・交換）の名前が、全部アイテム表にある
    #[test]
    fn loot_names_resolve() {
        let t = Tables::load(&crate::data::vanilla_items());
        let mut list = vec![];
        files(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data/vanilla/1.26.66/bp/loot_tables"), &mut list);
        assert!(list.len() > 300, "表が見つからない: {}", list.len());
        let mut bad = std::collections::BTreeSet::new();
        let mut old = std::collections::BTreeSet::new();
        for f in list {
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(&f).unwrap_or_default()) else { continue };
            let mut names = vec![];
            walk(&v, &mut names);
            for (n, m) in names {
                let (nn, _) = modern_name(&t, n.clone(), m);
                if t.by_name(&nn).is_none() {
                    bad.insert(format!("{n}:{m}"));
                }
                if t.by_name(&n).is_none() {
                    old.insert(n.clone());
                }
            }
        }
        println!("読み替えている昔の名前: {old:?}");
        assert!(bad.is_empty(), "アイテム表に無い名前: {bad:?}");
    }
}

#[cfg(test)]
mod seat_tests {
    use super::*;

    /// 席の選び方（BDS 1.26.70.3 で撮った 12/13 の並びと同じ）
    #[test]
    fn seat_for_like_bds() {
        let (n, seats) = vanilla_seats("minecraft:boat").unwrap();
        let mut b = RideDef::single([0.0, -0.2, 0.0], Control::Vehicle, false);
        b.seat_count = n;
        b.seats = seats;
        // 1 人: 真ん中。2 人: 1 人目が前 0.2・2 人目が後ろ −0.6
        assert_eq!(b.seat_for(0, 1).unwrap().pos, [0.0, -0.2, 0.0]);
        assert_eq!(b.seat_for(0, 2).unwrap().pos, [0.2, -0.2, 0.0]);
        assert_eq!(b.seat_for(1, 2).unwrap().pos, [-0.6, -0.2, 0.0]);
        // 3 席（0〜1 人の席・2〜3 人の席 2 つ）: 3 人目は合う席が無い（BDS は [0,0,0]）
        let s = |pos: [f32; 3], min, max| Seat { pos, min, max, lock: None, rotate: None, rotate_fam: None };
        let mut r = RideDef::single([0.0; 3], Control::None, false);
        r.seats = vec![s([0.0, 0.5, 0.0], 0, 1), s([0.4, 0.6, 0.3], 2, 3), s([-0.4, 0.7, -0.3], 2, 3)];
        assert_eq!(r.seat_for(0, 2).unwrap().pos, [0.4, 0.6, 0.3]);
        assert_eq!(r.seat_for(1, 2).unwrap().pos, [-0.4, 0.7, -0.3]);
        assert!(r.seat_for(2, 3).is_none());
    }

    /// ボートの 2 人乗りの席の rotate_rider_by は乗る者の仲間で決まる（BDS 1.26.70.3: ゾンビ −90・ブタ 0。1 人の席は誰でも −90）
    #[test]
    fn boat_rotate_by_family() {
        let (_, seats) = vanilla_seats("minecraft:boat").unwrap();
        let f = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(seats[0].rotate_for(&f(&["pig", "mob"])), Some(-90.0));
        assert_eq!(seats[1].rotate_for(&f(&["zombie", "undead", "monster", "mob"])), Some(-90.0));
        assert_eq!(seats[1].rotate_for(&f(&["pig", "mob"])), Some(0.0));
        assert_eq!(seats[2].rotate_for(&f(&["player"])), Some(-90.0));
    }
}
