//! 独自モブの部品のうち、addon_entities.rs の Comps の決まった欄に入らないもの（振る舞い・センサー・on_*・乗る/なつく/子供など）を型にする。
//! 読み込みのときに一度だけ JSON から作り、Comps.x に入れる（component_groups ごとに作り、足した順に重ねる）。
//!
//! 重ね方（BDS と同じ）: 同じ名前の部品は後から足したものが勝つ。振る舞い（behavior.*）も名前ごと。
//! 動かし方は mobs/custom.rs（出来事・センサー）と mobs/custom_ai.rs（振る舞い・世界とのやり取り）。

use super::filter::{self, PropLookup, Subj, F};
use super::molang::{self, sym, Expr, Sym};
use serde_json::Value as J;

pub mod life;
/// 12/13 まで読むだけだった部品（READ_ONLY から移したもの）
pub mod parts;
#[path = "entity_move.rs"]
mod mv;
pub use mv::MoveKind;

fn fl(v: &J) -> Option<f32> {
    v.as_f64().map(|x| x as f32)
}

fn f_or(v: &J, k: &str, d: f32) -> f32 {
    fl(&v[k]).unwrap_or(d)
}

fn b_or(v: &J, k: &str, d: bool) -> bool {
    v[k].as_bool().unwrap_or(d)
}

/// 数か [min,max] か {range_min,range_max}
pub fn range(v: &J) -> Option<(f32, f32)> {
    match v {
        J::Number(n) => n.as_f64().map(|x| (x as f32, x as f32)),
        J::Array(a) if a.len() == 2 => Some((fl(&a[0])?, fl(&a[1])?)),
        J::Object(_) => Some((fl(&v["range_min"]).or(fl(&v["min"]))?, fl(&v["range_max"]).or(fl(&v["max"]))?)),
        _ => None,
    }
}

fn strs(v: &J) -> Vec<String> {
    match v {
        J::String(s) => vec![s.clone()],
        J::Array(a) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
        _ => vec![],
    }
}

/// アイテムの名前（minecraft: を付け、:0 などの meta は外す）
pub fn item_name(s: &str) -> String {
    let base = match s.rsplit_once(':') {
        Some((a, b)) if b.chars().all(|c| c.is_ascii_digit()) && a.contains(':') => a,
        Some((a, b)) if b.chars().all(|c| c.is_ascii_digit()) && !a.contains(':') => a,
        _ => s,
    };
    if base.contains(':') {
        base.to_string()
    } else {
        format!("minecraft:{base}")
    }
}

/// 出来事を起こす口（{"event","target","filters"} か "名前"）
#[derive(Clone, Debug, PartialEq)]
pub struct Trig {
    pub event: Option<String>,
    pub target: Subj,
    pub filters: F,
}

pub fn trig(v: &J, props: PropLookup) -> Option<Trig> {
    match v {
        J::String(s) => Some(Trig { event: Some(s.clone()), target: Subj::Me, filters: F::True }),
        J::Object(_) => Some(Trig {
            event: v["event"].as_str().map(String::from),
            target: filter::subj_of(v["target"].as_str().unwrap_or("self")),
            filters: v.get("filters").map(|f| filter::parse(f, props)).unwrap_or_default(),
        }),
        _ => None,
    }
}

/// 狙う・逃げる相手の種類（entity_types の 1 つ）
#[derive(Clone, Debug, PartialEq)]
pub struct EntType {
    pub filters: F,
    /// other が持たねばならない family（filters から。None は絞れない）
    pub fams: Option<Vec<super::molang::Sym>>,
    pub max_dist: f32,
    pub must_see: bool,
    pub walk: f32,
    pub sprint: f32,
    pub sprint_dist: f32,
    pub priority: i32,
}

fn ent_types(v: &J, props: PropLookup, def_dist: f32) -> Vec<EntType> {
    let list = match v {
        J::Array(a) => a.clone(),
        J::Object(_) => vec![v.clone()],
        _ => vec![],
    };
    list.iter()
        .map(|e| {
            let filters: F = e.get("filters").map(|f| filter::parse(f, props)).unwrap_or_default();
            (e, filters.other_families(), filters)
        })
        .map(|(e, fams, filters)| EntType {
            filters,
            fams,
            max_dist: fl(&e["max_dist"]).unwrap_or(def_dist),
            must_see: b_or(e, "must_see", false),
            walk: f_or(e, "walk_speed_multiplier", 1.0),
            sprint: f_or(e, "sprint_speed_multiplier", 1.0),
            sprint_dist: f_or(e, "sprint_distance", 0.0),
            priority: e["priority"].as_i64().unwrap_or(0) as i32,
        })
        .collect()
}

/// 振る舞い（behavior.*）。動かし方は custom_ai.rs
#[derive(Clone, Debug, PartialEq)]
pub enum GoalKind {
    /// nearest_attackable_target・nearest_prioritized_attackable_target
    NearestTarget { types: Vec<EntType>, must_see: bool, reselect: bool, scan: u32, within: f32, attack_interval: u32, must_reach: bool },
    /// hurt_by_target（殴った相手を狙う）
    HurtBy { types: Vec<EntType>, alert_same_type: bool },
    OwnerHurtBy,
    OwnerHurtTarget,
    /// defend_trusted_target・defend_village_target（近くで仲間を殴った相手を狙う）
    Defend { types: Vec<EntType>, within: f32 },
    /// melee_attack・melee_box_attack・delayed_attack・ocelotattack・stomp_attack など
    Melee { speed: f32, cooldown: u32, on_attack: Option<Trig>, reach: f32, track: bool },
    /// ranged_attack（shooter の物を撃つ）
    Ranged { lo: f32, hi: f32, radius: f32, speed: f32, burst: u32 },
    MoveTowardsTarget { speed: f32, within: f32 },
    /// avoid_mob_type
    Avoid { types: Vec<EntType>, max_dist: f32, max_flee: f32, walk: f32, sprint: f32, on_escape: Option<Trig> },
    /// avoid_block（近くのその種類のブロックから離れる）
    AvoidBlock { blocks: Vec<String>, range: i32, walk: f32, sprint: f32 },
    Panic { speed: f32, causes: Vec<String>, force: bool },
    /// random_stroll・random_swim・random_fly・random_hover・float_wander・swim_wander・stroll_towards_village など
    Stroll { speed: f32, xz: i32, y: i32, interval: u32, fly: bool },
    Tempt { items: Vec<String>, speed: f32, within: f32 },
    FollowOwner { speed: f32, start: f32, stop: f32, teleport: bool },
    FollowParent { speed: f32 },
    FollowMob { speed: f32, stop: f32, range: f32 },
    Breed { speed: f32 },
    StaySitting,
    LookAtPlayer { dist: f32, prob: f32, time: (f32, f32) },
    LookAround { time: (f32, f32) },
    LookAtTarget,
    LookAtEntity { dist: f32, prob: f32, filters: F },
    FleeSun { speed: f32 },
    /// move_to_water・move_to_land・move_to_lava・move_to_liquid
    MoveToLiquid { water: bool, land: bool, lava: bool, range: i32, speed: f32 },
    GoHome { speed: f32, on_home: Option<Trig>, radius: f32 },
    MoveTowardsHome { speed: f32 },
    MoveToBlock { blocks: Vec<String>, range: i32, speed: f32, radius: f32, on_reach: Option<Trig>, interval: u32 },
    EatBlock { pairs: Vec<(String, String)>, on_eat: Option<Trig>, chance: f32 },
    /// timer_flag_1〜3
    TimerFlag { cooldown: (f32, f32), duration: (f32, f32), on_start: Option<Trig>, on_end: Option<Trig> },
    /// summon_entity（魔法で出す）
    Summon { spells: Vec<Spell> },
    /// leap_at_target
    Leap { yd: f32, must_be_on_ground: bool },
    /// random_sitting・random_look_around_and_sit（たまに座る）
    RandomSit { chance: f32, min: f32, start: f32 },
    /// pickup_items（拾う。bp_gear.rs）
    Pickup { range: f32, speed: f32, radius: f32, any: bool, to_hand: bool, excluded: Vec<String> },
    /// mount_pathing・player_ride_tamed など乗っている間のもの（乗り物の側が動かす）
    Riding,
    /// float（水に浮く。体の動きが浮かすので何もしない）
    Float,
    /// 暮らしの振る舞い（繁殖・食事・取引・村の仕事・物の受け渡し。life.rs・mobs/custom_ai/life.rs）
    Life(life::Life),
    /// 移動・水まわり・見回り（entity_move.rs・mobs/custom_move.rs）
    Move(MoveKind),
    /// ---- 戦い・狙い・飼い主（custom_ai.rs の fight の所） ----
    /// target_when_pushed（押してきた相手を percent_chance % で狙う）
    WhenPushed { types: Vec<EntType>, chance: f32 },
    /// swell（start_distance 以内で導火線に火・stop_distance より離れると消える）
    Swell { start: f32, stop: f32 },
    /// stomp_turtle_egg（カメの卵へ行って踏む）
    StompEgg { range: i32, height: i32, speed: f32, radius: f32, interval: u32 },
    /// beg（好きな物を持った人を見つめる）
    Beg { items: Vec<String>, dist: f32, time: (f32, f32) },
    /// fire_at_target（溜めてから撃つ。projectile_def）
    FireAt { def: String, range: (f32, f32), cooldown: f32, pre: f32, post: f32 },
    /// move_around_target（相手の周りの離れた所へ）
    MoveAround { range: (f32, f32), speed: f32 },
    /// jump_around_target（相手の周りへ跳ぶ）
    JumpAround { cooldown: f32 },
    /// knockback_roar（周りを吹き飛ばす）
    Roar { duration: f32, attack: f32, dmg: f32, h: f32, v: f32, range: f32, cooldown: f32, kb_filters: crate::game::bp::filter::F, dmg_filters: crate::game::bp::filter::F, on_end: Option<Trig> },
    /// roar（相手を見つけて吠える間止まる）
    Shout { duration: f32 },
    /// sonic_boom（溜めてから見えない傷と吹き飛び）
    SonicBoom { duration: f32, dmg: f32, h: f32, v: f32, cooldown: f32, speed: f32 },
    /// guardian_attack（レーザー）
    Beam { elder: bool },
    /// stalk_and_pounce_on_target（忍び寄って飛びかかる）
    Pounce { stalk: f32, max_stalk: f32, leap_h: f32, leap_d: f32, pounce: f32, strike: f32 },
    /// ocelot_sit_on_block（チェスト・かまど・ベッドに座る）
    SitOnBlock { speed: f32 },
    /// silverfish_merge_with_stone・silverfish_wake_up_friends
    MergeStone,
    WakeFriends,
    /// charge_held_item: 狙う相手がいてクロスボウを持ち、まだ溜まっていなければ溜める（items は弾。モブは減らさない）
    ChargeHeld { items: Vec<String> },
    /// send_event: 近くの filters に合う相手へ、溜め（cast_duration）のあと出来事を送る（エヴォーカーの wololo）
    SendEvent { choices: Vec<EventChoice> },
    /// scared: 雷雨のあいだ怖がって止まる（actor flag SCARED）
    Scared,
    /// take_block: 狙いが無いとき chance でまわりの blocks を 1 つ持ち上げる（mobGriefing）
    TakeBlock { blocks: Vec<String>, chance: f32, xz: (i32, i32), y: (i32, i32) },
    /// move_indoors・move_outdoors: 空の見えない所・見える所へ歩く（timeout_cooldown 秒おきに探す）
    MoveInOut { indoors: bool, speed: f32, cooldown: f32 },
    /// run_around_like_crazy: 飼われていない乗られた体が暴れて振り落とす（ride.rs の buck_at・tamemount の temper）
    RunCrazy { speed: f32 },
    /// use_kinetic_weapon: 槍（kinetic_weapon の物）を持って、離れて→突っ込んで→離れる
    Kinetic { approach: f32, repo: (f32, f32), cool: (f32, f32), reach: f32, min_speed: f32, speed: f32 },
    /// jump_to_block: cooldown_range おきに search_width・search_height の中のブロックへ跳ぶ（カエル・ヤギ）
    JumpToBlock { cd: (f32, f32), max_v: f32, forbidden: Vec<String>, min_dist: f32, preferred: Vec<String>, pref_chance: f32, scale: f32, h: i32, w: i32 },
    /// hide: 鐘が鳴った・襲撃のとき、近くの poi_type（bed）へ逃げて duration 秒いる
    Hide { duration: f32, poi: String, speed: f32 },
    /// open_door: 通る扉を開ける（close_door_after で閉める）。restrict_open_door: 夜は開けない
    OpenDoor { close_after: bool },
    RestrictOpenDoor,
    /// pet_sleep_with_owner: 飼い主がベッドで寝ていれば、ベッドへ行って一緒に寝る
    PetSleep { speed: f32, h: i32, radius: f32 },
    /// random_search_and_dig（スニッファー）
    SearchDig(Box<SearchDig>),
    /// skeleton_horse_trap: within_radius に人が来たら雷と骨の騎手 4 組。duration 秒で消える
    HorseTrap { radius: f32, duration: f32 },
    /// wither_random_attack_pos_goal: 相手がいないとき、まわりのでたらめな所へ頭蓋骨を撃つ
    WitherRandom,
    /// dragon*（エンダードラゴンの動き。段階ごとに 1 つ）
    Dragon(DragonPhase),
    /// 読むだけ（今は動かさない）
    Other(Sym),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragonPhase {
    Holding,
    Scanning,
    Charge,
    Landing,
    Flaming,
    Takeoff,
    Death,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SearchDig {
    pub speed: f32,
    pub retries: u32,
    pub blocks: Vec<String>,
    pub radius: f32,
    pub xz: i32,
    pub y: i32,
    pub cd: (f32, f32),
    pub dig: (f32, f32),
    pub table: String,
    pub spawn_after: f32,
    pub offset: f32,
    pub on_search: Option<Trig>,
    pub on_fail_search: Option<Trig>,
    pub on_dig: Option<Trig>,
    pub on_found: Option<Trig>,
    pub on_fail_dig: Option<Trig>,
    pub on_success: Option<Trig>,
}

/// send_event の候補（1 つ）
#[derive(Clone, Debug, PartialEq)]
pub struct EventChoice {
    pub weight: f32,
    pub min: f32,
    pub max: f32,
    pub cast: f32,
    pub cooldown: f32,
    pub filters: F,
    /// (遅れ 秒, 出来事)
    pub seq: Vec<(f32, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Spell {
    pub cooldown: f32,
    pub range: f32,
    pub filters: F,
    pub entity: String,
    pub count: u32,
    pub event: Option<String>,
    pub lifespan: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Goal {
    pub name: Sym,
    pub prio: i32,
    pub kind: GoalKind,
}

impl Goal {
    /// 狙う相手を決める振る舞い（動きとは別に動く）
    pub fn is_target(&self) -> bool {
        matches!(self.kind, GoalKind::NearestTarget { .. } | GoalKind::HurtBy { .. } | GoalKind::OwnerHurtBy | GoalKind::OwnerHurtTarget | GoalKind::Defend { .. } | GoalKind::WhenPushed { .. })
    }
    /// 見る向きだけの振る舞い（動きとは別に動く）
    pub fn is_look(&self) -> bool {
        matches!(self.kind, GoalKind::LookAtPlayer { .. } | GoalKind::LookAround { .. } | GoalKind::LookAtTarget | GoalKind::LookAtEntity { .. })
    }
    /// 動きと関係なく裏で数える振る舞い
    pub fn is_side(&self) -> bool {
        matches!(self.kind, GoalKind::TimerFlag { .. } | GoalKind::Float | GoalKind::TakeBlock { .. } | GoalKind::OpenDoor { .. } | GoalKind::RestrictOpenDoor | GoalKind::RunCrazy { .. }) || matches!(&self.kind, GoalKind::Move(k) if mv::is_side(k))
    }
}

fn goal_of(name: &str, v: &J, props: PropLookup) -> Option<GoalKind> {
    let speed = f_or(v, "speed_multiplier", 1.0);
    if let Some(k) = mv::parse(name, v, props) {
        return Some(k);
    }
    let ev = |k: &str| v.get(k).and_then(|x| trig(x, props));
    Some(match name {
        "nearest_attackable_target" | "nearest_prioritized_attackable_target" => {
            let within = f_or(v, "within_radius", 0.0);
            GoalKind::NearestTarget {
                types: ent_types(&v["entity_types"], props, if within > 0.0 { within } else { 16.0 }),
                must_see: b_or(v, "must_see", false),
                reselect: b_or(v, "reselect_targets", false),
                scan: (fl(&v["scan_interval"]).unwrap_or(10.0) as u32).max(1),
                within,
                attack_interval: (fl(&v["attack_interval"]).or(fl(&v["attack_interval_min"])).unwrap_or(0.0) * 20.0) as u32,
                must_reach: b_or(v, "must_reach", false),
            }
        }
        "hurt_by_target" => GoalKind::HurtBy { types: ent_types(&v["entity_types"], props, 16.0), alert_same_type: b_or(v, "alert_same_type", false) },
        "owner_hurt_by_target" => GoalKind::OwnerHurtBy,
        "owner_hurt_target" => GoalKind::OwnerHurtTarget,
        "defend_trusted_target" | "defend_village_target" => GoalKind::Defend { types: ent_types(&v["entity_types"], props, 16.0), within: f_or(v, "within_radius", 16.0) },
        "melee_attack" | "melee_box_attack" | "delayed_attack" | "ocelotattack" | "stomp_attack" | "slime_attack" | "charge_attack" | "ram_attack" | "aquatic_charge_attack" | "dragonstrafeplayer" => GoalKind::Melee {
            speed,
            cooldown: ((fl(&v["cooldown_time"]).unwrap_or(1.0)) * 20.0).max(1.0) as u32,
            on_attack: ev("on_attack"),
            reach: f_or(v, "reach_multiplier", 2.0),
            track: b_or(v, "track_target", false),
        },
        "swoop_attack" => GoalKind::Melee { speed, cooldown: 20, on_attack: None, reach: 2.0, track: true },
        "ranged_attack" => {
            let lo = fl(&v["attack_interval_min"]).or(fl(&v["attack_interval"])).unwrap_or(1.0);
            GoalKind::Ranged { lo, hi: fl(&v["attack_interval_max"]).unwrap_or(lo), radius: f_or(v, "attack_radius", 15.0), speed, burst: v["burst_shots"].as_u64().unwrap_or(1) as u32 }
        }
        "move_towards_target" => GoalKind::MoveTowardsTarget { speed, within: f_or(v, "within_radius", 0.0) },
        "avoid_mob_type" => GoalKind::Avoid {
            types: ent_types(&v["entity_types"], props, f_or(v, "max_dist", 3.0)),
            max_dist: f_or(v, "max_dist", 3.0),
            max_flee: f_or(v, "max_flee", 10.0),
            walk: f_or(v, "walk_speed_multiplier", 1.0),
            sprint: f_or(v, "sprint_speed_multiplier", 1.0),
            on_escape: v["on_escape_event"].as_array().and_then(|a| a.first()).and_then(|x| trig(x, props)).or_else(|| ev("on_escape_event")),
        },
        "avoid_block" => GoalKind::AvoidBlock {
            blocks: strs(&v["target_blocks"]).iter().map(|b| item_name(b)).collect(),
            range: (fl(&v["search_range"]).unwrap_or(8.0) as i32).clamp(1, 16),
            walk: f_or(v, "walk_speed_modifier", 1.0),
            sprint: f_or(v, "sprint_speed_modifier", 1.0),
        },
        "panic" => GoalKind::Panic { speed: f_or(v, "speed_multiplier", 1.25), causes: strs(&v["damage_sources"]), force: b_or(v, "force", false) },
        "random_stroll" | "random_swim" | "swim_wander" | "stroll_towards_village" | "move_to_random_block" | "explore_outskirts" | "random_breach" => GoalKind::Stroll {
            speed,
            xz: v["xz_dist"].as_i64().unwrap_or(10) as i32,
            y: v["y_dist"].as_i64().unwrap_or(7) as i32,
            interval: v["interval"].as_u64().unwrap_or(120) as u32,
            fly: false,
        },
        "random_fly" | "random_hover" | "float_wander" | "swim_idle" => GoalKind::Stroll {
            speed,
            xz: v["xz_dist"].as_i64().unwrap_or(10) as i32,
            y: v["y_dist"].as_i64().unwrap_or(7) as i32,
            interval: v["interval"].as_u64().unwrap_or(120) as u32,
            fly: true,
        },
        "tempt" => GoalKind::Tempt { items: strs(&v["items"]).iter().map(|s| item_name(s)).collect(), speed, within: f_or(v, "within_radius", 10.0) },
        "follow_owner" | "teleport_to_owner" => GoalKind::FollowOwner { speed, start: f_or(v, "start_distance", 10.0), stop: f_or(v, "stop_distance", 2.0), teleport: true },
        "follow_parent" => GoalKind::FollowParent { speed: f_or(v, "speed_multiplier", 1.1) },
        "follow_mob" | "follow_caravan" | "follow_target_captain" | "swim_with_entity" => GoalKind::FollowMob { speed, stop: f_or(v, "stop_distance", 2.0), range: f_or(v, "search_range", 16.0) },
        "breed" | "make_love" => GoalKind::Breed { speed },
        "stay_while_sitting" => GoalKind::StaySitting,
        "look_at_player" | "look_at_trading_player" => GoalKind::LookAtPlayer {
            dist: f_or(v, "look_distance", 8.0),
            prob: f_or(v, "probability", 0.02),
            time: v.get("look_time").and_then(range).unwrap_or((2.0, 4.0)),
        },
        "random_look_around" => GoalKind::LookAround { time: v.get("look_time").and_then(range).unwrap_or((2.0, 4.0)) },
        "look_at_target" => GoalKind::LookAtTarget,
        "look_at_entity" => GoalKind::LookAtEntity { dist: f_or(v, "look_distance", 8.0), prob: f_or(v, "probability", 0.02), filters: v.get("filters").map(|f| filter::parse(f, props)).unwrap_or_default() },
        "flee_sun" | "find_cover" | "restrict_sun" => GoalKind::FleeSun { speed },
        "move_to_water" | "move_to_land" | "move_to_lava" | "move_to_liquid" => GoalKind::MoveToLiquid {
            water: name == "move_to_water" || name == "move_to_liquid",
            land: name == "move_to_land",
            lava: name == "move_to_lava",
            range: (fl(&v["search_range"]).unwrap_or(16.0) as i32).clamp(1, 32),
            speed,
        },
        "go_home" => GoalKind::GoHome { speed, on_home: ev("on_home"), radius: f_or(v, "goal_radius", 0.5) },
        "move_towards_home_restriction" | "move_towards_dwelling_restriction" | "move_towards_restriction" => GoalKind::MoveTowardsHome { speed },
        "move_to_block" => GoalKind::MoveToBlock {
            blocks: strs(&v["target_blocks"]).iter().map(|b| item_name(b)).collect(),
            range: (fl(&v["search_range"]).unwrap_or(16.0) as i32).clamp(1, 32),
            speed,
            radius: f_or(v, "goal_radius", 0.5),
            on_reach: v["on_reach"].as_array().and_then(|a| a.first()).and_then(|x| trig(x, props)).or_else(|| ev("on_reach")),
            interval: v["tick_interval"].as_u64().unwrap_or(20) as u32,
        },
        "eat_block" => GoalKind::EatBlock {
            pairs: v["eat_and_replace_block_pairs"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|p| Some((item_name(p["eat_block"].as_str()?), item_name(p["replace_block"].as_str().unwrap_or("air")))))
                .collect(),
            on_eat: ev("on_eat"),
            chance: fl(&v["success_chance"]).unwrap_or(0.02),
        },
        "timer_flag_1" | "timer_flag_2" | "timer_flag_3" => GoalKind::TimerFlag {
            cooldown: v.get("cooldown_range").and_then(range).unwrap_or((10.0, 10.0)),
            duration: v.get("duration_range").and_then(range).unwrap_or((2.0, 2.0)),
            on_start: ev("on_start"),
            on_end: ev("on_end"),
        },
        "summon_entity" => GoalKind::Summon {
            spells: v["summon_choices"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|s| {
                    let seq = s["sequence"].as_array().and_then(|a| a.first()).cloned().unwrap_or(J::Null);
                    Spell {
                        cooldown: f_or(s, "cooldown_time", 5.0),
                        range: f_or(s, "max_activation_range", 16.0),
                        filters: s.get("filters").map(|f| filter::parse(f, props)).unwrap_or_default(),
                        entity: seq["entity_type"].as_str().unwrap_or("").to_string(),
                        count: seq["num_entities_spawned"].as_u64().unwrap_or(1) as u32,
                        event: seq["summon_event"].as_str().map(String::from),
                        lifespan: f_or(&seq, "entity_lifespan", -1.0),
                    }
                })
                .filter(|s| !s.entity.is_empty())
                .collect(),
        },
        "leap_at_target" => GoalKind::Leap { yd: f_or(v, "yd", 0.4), must_be_on_ground: b_or(v, "must_be_on_ground", true) },
        "random_sitting" | "random_look_around_and_sit" => GoalKind::RandomSit { chance: f_or(v, "start_chance", 0.1), min: f_or(v, "min_sit_time", 10.0), start: f_or(v, "stop_chance", 0.3) },
        "pickup_items" => GoalKind::Pickup {
            range: f_or(v, "max_dist", 0.0),
            speed,
            radius: f_or(v, "goal_radius", 0.5),
            any: b_or(v, "can_pickup_any_item", false),
            to_hand: b_or(v, "can_pickup_to_hand_or_equipment", true),
            excluded: strs(&v["excluded_items"]).iter().map(|s| item_name(s)).collect(),
        },
        "mount_pathing" | "player_ride_tamed" | "controlled_by_player" | "find_mount" => GoalKind::Riding,
        "float" | "slime_float" => GoalKind::Float,
        "admire_item" | "barter" | "celebrate" | "celebrate_survive" | "croak" | "drink_milk" | "drink_potion" | "drop_item_for" | "eat_carried_item" | "eat_mob" | "equip_item"
        | "fertilize_farm_block" | "find_underwater_treasure" | "go_and_give_items_to_noteblock" | "go_and_give_items_to_owner" | "harvest_farm_block" | "inspect_bookshelf"
        | "investigate_suspicious_location" | "lay_egg" | "nap" | "offer_flower" | "place_block" | "play" | "play_dead" | "raid_garden" | "receive_love" | "share_items" | "sleep"
        | "snacking" | "sneeze" | "sniff" | "stay_near_noteblock" | "take_flower" | "trade_interest" | "trade_with_player" | "transport_items" | "work" | "work_composter" => {
            return life::parse(name, v, props).map(GoalKind::Life)
        }
        // 一番多く傷を与えた相手 → 最後に殴った相手で代える
        "wither_target_highest_damage" => GoalKind::HurtBy { types: vec![], alert_same_type: false },
        "target_when_pushed" => GoalKind::WhenPushed { types: ent_types(&v["entity_types"], props, 2.0), chance: f_or(v, "percent_chance", 5.0) },
        "swell" => GoalKind::Swell { start: f_or(v, "start_distance", 10.0), stop: f_or(v, "stop_distance", 2.0) },
        "stomp_turtle_egg" => GoalKind::StompEgg {
            range: (fl(&v["search_range"]).unwrap_or(0.0) as i32).clamp(1, 16),
            height: (fl(&v["search_height"]).unwrap_or(1.0) as i32).clamp(1, 8),
            speed,
            radius: f_or(v, "goal_radius", 0.5),
            interval: v["interval"].as_u64().unwrap_or(120).max(1) as u32,
        },
        "beg" => GoalKind::Beg {
            items: v["items"].as_array().into_iter().flatten().filter_map(|i| i.as_str().or(i["name"].as_str()).or(i["item"].as_str())).map(item_name).collect(),
            dist: f_or(v, "look_distance", 8.0),
            time: v.get("look_time").and_then(range).unwrap_or((2.0, 4.0)),
        },
        "fire_at_target" => GoalKind::FireAt {
            def: v["projectile_def"].as_str().unwrap_or("").to_string(),
            range: v.get("attack_range").and_then(range).unwrap_or((0.0, 16.0)),
            cooldown: f_or(v, "attack_cooldown", 0.5),
            pre: f_or(v, "pre_shoot_delay", 0.75),
            post: f_or(v, "post_shoot_delay", 0.2),
        },
        "move_around_target" => GoalKind::MoveAround { range: v.get("destination_position_range").and_then(range).unwrap_or((4.0, 8.0)), speed: f_or(v, "movement_speed", 1.2) },
        "jump_around_target" => GoalKind::JumpAround { cooldown: f_or(v, "jump_cooldown_duration", 0.5) },
        "knockback_roar" => GoalKind::Roar {
            duration: f_or(v, "duration", 1.0),
            attack: f_or(v, "attack_time", 0.5),
            dmg: f_or(v, "knockback_damage", 6.0),
            h: f_or(v, "knockback_horizontal_strength", 4.0),
            v: f_or(v, "knockback_vertical_strength", 4.0),
            range: f_or(v, "knockback_range", 4.0),
            cooldown: f_or(v, "cooldown_time", 0.1),
            kb_filters: v.get("knockback_filters").map(|f| filter::parse(f, props)).unwrap_or_default(),
            dmg_filters: v.get("damage_filters").map(|f| filter::parse(f, props)).unwrap_or_default(),
            on_end: ev("on_roar_end"),
        },
        "roar" => GoalKind::Shout { duration: f_or(v, "duration", 0.0) },
        "sonic_boom" => GoalKind::SonicBoom {
            duration: f_or(v, "duration", 3.0),
            dmg: f_or(v, "attack_damage", 30.0),
            h: f_or(v, "knockback_horizontal_strength", 2.5),
            v: f_or(v, "knockback_vertical_strength", 0.5),
            cooldown: f_or(v, "attack_cooldown", 5.0),
            speed: f_or(v, "speed_multiplier", 1.0),
        },
        "guardian_attack" => GoalKind::Beam { elder: false },
        "stalk_and_pounce_on_target" => GoalKind::Pounce {
            stalk: f_or(v, "stalk_speed", 1.2),
            max_stalk: f_or(v, "max_stalk_dist", 10.0),
            leap_h: f_or(v, "leap_height", 0.65),
            leap_d: f_or(v, "leap_distance", f_or(v, "leap_dist", 0.8)),
            pounce: f_or(v, "pounce_max_dist", 5.0),
            strike: f_or(v, "strike_dist", 2.0),
        },
        "ocelot_sit_on_block" => GoalKind::SitOnBlock { speed },
        "charge_held_item" => GoalKind::ChargeHeld { items: strs(&v["items"]).iter().map(|s| item_name(s)).collect() },
        "send_event" => GoalKind::SendEvent {
            choices: v["event_choices"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|c| EventChoice {
                    weight: f_or(c, "weight", 1.0),
                    min: f_or(c, "min_activation_range", 0.0),
                    max: f_or(c, "max_activation_range", 16.0),
                    cast: f_or(c, "cast_duration", 0.0),
                    cooldown: f_or(c, "cooldown_time", 0.0),
                    filters: c.get("filters").map(|f| filter::parse(f, props)).unwrap_or_default(),
                    seq: c["sequence"].as_array().into_iter().flatten().filter_map(|x| Some((f_or(x, "base_delay", 0.0), x["event"].as_str()?.to_string()))).collect(),
                })
                .filter(|c| !c.seq.is_empty())
                .collect(),
        },
        "scared" => GoalKind::Scared,
        "take_block" => {
            let r = |k: &str, d: (f32, f32)| v.get(k).and_then(range).unwrap_or(d);
            let (x0, x1) = r("xz_range", (-1.0, 1.0));
            let (y0, y1) = r("y_range", (0.0, 1.0));
            GoalKind::TakeBlock { blocks: strs(&v["blocks"]).iter().map(|s| item_name(s)).collect(), chance: f_or(v, "chance", 0.05), xz: (x0 as i32, x1 as i32), y: (y0 as i32, y1 as i32) }
        }
        "run_around_like_crazy" => GoalKind::RunCrazy { speed: f_or(v, "speed_multiplier", 1.0) },
        "use_kinetic_weapon" => GoalKind::Kinetic {
            approach: f_or(v, "approach_distance", 10.0),
            repo: v.get("reposition_distance").and_then(range).unwrap_or((6.0, 7.0)),
            cool: v.get("cooldown_distance").and_then(range).unwrap_or((9.0, 11.0)),
            reach: f_or(v, "weapon_reach_multiplier", 0.5),
            min_speed: f_or(v, "weapon_min_speed_multiplier", 0.2),
            speed,
        },
        "jump_to_block" => {
            let names = |k: &str| v[k].as_array().into_iter().flatten().filter_map(|x| x.as_str().or(x["name"].as_str())).map(item_name).collect::<Vec<_>>();
            GoalKind::JumpToBlock {
                cd: v.get("cooldown_range").and_then(range).unwrap_or((5.0, 7.0)),
                max_v: f_or(v, "max_velocity", 1.5),
                forbidden: names("forbidden_blocks"),
                min_dist: f_or(v, "minimum_distance", 2.0),
                preferred: names("preferred_blocks"),
                pref_chance: f_or(v, "preferred_blocks_chance", 1.0),
                scale: f_or(v, "scale_factor", 0.7),
                h: (f_or(v, "search_height", 10.0) as i32).clamp(1, 16),
                w: (f_or(v, "search_width", 8.0) as i32).clamp(1, 16),
            }
        }
        "hide" => GoalKind::Hide { duration: f_or(v, "duration", 1.0), poi: v["poi_type"].as_str().unwrap_or("bed").to_string(), speed },
        "open_door" => GoalKind::OpenDoor { close_after: b_or(v, "close_door_after", true) },
        "restrict_open_door" => GoalKind::RestrictOpenDoor,
        "pet_sleep_with_owner" => GoalKind::PetSleep { speed, h: (f_or(v, "search_height", 1.0) as i32).clamp(1, 16), radius: f_or(v, "goal_radius", 1.0) },
        "random_search_and_dig" => GoalKind::SearchDig(Box::new(SearchDig {
            speed,
            retries: v["find_valid_position_retries"].as_u64().unwrap_or(5).clamp(1, 32) as u32,
            blocks: strs(&v["target_blocks"]).iter().map(|s| item_name(s)).collect(),
            radius: f_or(v, "goal_radius", 1.5),
            xz: (f_or(v, "search_range_xz", 20.0) as i32).clamp(1, 32),
            y: (f_or(v, "search_range_y", 3.0) as i32).clamp(0, 16),
            cd: v.get("cooldown_range").and_then(range).unwrap_or((0.0, 0.0)),
            dig: v.get("digging_duration_range").and_then(range).unwrap_or((5.0, 10.0)),
            table: v["item_table"].as_str().unwrap_or("").to_string(),
            spawn_after: f_or(v, "spawn_item_after_seconds", 0.0),
            offset: f_or(v, "spawn_item_pos_offset", 0.0),
            on_search: ev("on_searching_start"),
            on_fail_search: ev("on_fail_during_searching"),
            on_dig: ev("on_digging_start"),
            on_found: ev("on_item_found"),
            on_fail_dig: ev("on_fail_during_digging"),
            on_success: ev("on_success"),
        })),
        "skeleton_horse_trap" => GoalKind::HorseTrap { radius: f_or(v, "within_radius", 10.0), duration: f_or(v, "duration", 900.0) },
        "wither_random_attack_pos_goal" => GoalKind::WitherRandom,
        "dragonholdingpattern" => GoalKind::Dragon(DragonPhase::Holding),
        "dragonscanning" => GoalKind::Dragon(DragonPhase::Scanning),
        "dragonchargeplayer" => GoalKind::Dragon(DragonPhase::Charge),
        "dragonlanding" => GoalKind::Dragon(DragonPhase::Landing),
        "dragonflaming" => GoalKind::Dragon(DragonPhase::Flaming),
        "dragontakeoff" => GoalKind::Dragon(DragonPhase::Takeoff),
        "dragondeath" => GoalKind::Dragon(DragonPhase::Death),
        "move_indoors" | "move_outdoors" => GoalKind::MoveInOut { indoors: name == "move_indoors", speed: f_or(v, "speed_multiplier", 0.8), cooldown: f_or(v, "timeout_cooldown", 8.0) },
        "silverfish_merge_with_stone" => GoalKind::MergeStone,
        "silverfish_wake_up_friends" => GoalKind::WakeFriends,
        _ => return None,
    })
}

/// 何かが起きたときの出来事（on_*）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum On {
    TargetAcquired,
    TargetEscape,
    Death,
    Hurt,
    HurtByPlayer,
    FriendlyAnger,
    StartLanding,
    StartTakeoff,
    WakeWithOwner,
    Ignite,
}
pub const ON_N: usize = 10;

fn on_of(n: &str) -> Option<On> {
    Some(match n {
        "on_target_acquired" => On::TargetAcquired,
        "on_target_escape" => On::TargetEscape,
        "on_death" => On::Death,
        "on_hurt" => On::Hurt,
        "on_hurt_by_player" => On::HurtByPlayer,
        "on_friendly_anger" => On::FriendlyAnger,
        "on_start_landing" => On::StartLanding,
        "on_start_takeoff" => On::StartTakeoff,
        "on_wake_with_owner" => On::WakeWithOwner,
        "on_ignite" => On::Ignite,
        _ => return None,
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Interact {
    pub on: Option<Trig>,
    pub cooldown: u32,
    pub use_item: bool,
    pub hurt_item: i32,
    pub transform_to: Option<String>,
    pub spawn_items: Option<String>,
    pub swing: bool,
    /// admire・barter（手の物を 1 つ渡す。behavior.admire_item・barter が見る）
    pub give: bool,
    /// equip_item_slot（equippable のその番号の場所へ手の物を着ける）
    pub equip: Option<u8>,
    /// interact_text（触るボタンの文字）
    pub text: String,
}

/// equippable の 1 つの場所
#[derive(Clone, Debug, PartialEq)]
pub struct EquipSlot {
    pub slot: u8,
    pub accepted: Vec<String>,
    pub on_equip: Option<Trig>,
    pub on_unequip: Option<Trig>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Despawn {
    pub filters: F,
    /// (min, max) の距離
    pub dist: Option<(f32, f32)>,
    pub chance: Option<f32>,
    pub inactivity: Option<u32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Ageable {
    pub duration: f32,
    pub feed: Vec<(String, f32)>,
    pub grow_up: Option<Trig>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Breedable {
    pub items: Vec<String>,
    pub require_tame: bool,
    /// (相手, 子供, 生まれた子に起こす出来事)
    pub with: Vec<(String, String, Option<String>)>,
    pub love_filters: F,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tameable {
    pub items: Vec<String>,
    pub chance: f32,
    pub on_tame: Option<Trig>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rideable {
    pub seats: Vec<[f32; 3]>,
    /// 席の全部（位置・min/max_rider_count・lock_rider_rotation・rotate_rider_by）
    pub seat_list: Vec<crate::game::mobs::defs::Seat>,
    pub seat_count: usize,
    pub families: Vec<String>,
    pub interact_text: String,
    pub pull_in: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SpawnEnt {
    pub wait: (f32, f32),
    pub entity: Option<String>,
    pub item: Option<String>,
    pub event: Option<String>,
    pub filters: F,
    pub count: u32,
    pub single_use: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Transform {
    pub into: String,
    pub event: Option<String>,
    pub delay: f32,
    pub drop_equipment: bool,
    pub keep_owner: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Projectile {
    pub power: f32,
    pub gravity: f32,
    pub inertia: f32,
    pub liquid_inertia: f32,
    pub damage: f32,
    pub knockback: bool,
    pub catch_fire: bool,
    pub remove_on_hit: bool,
    pub stick: bool,
    pub explode: Option<f32>,
    pub hit_event: Option<String>,
    pub mob_effect: Option<(String, u32, u32)>,
    pub spawn_chance: Option<(String, f32)>,
    pub hit_ground_sound: bool,
    pub uncertainty: (f32, f32),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Breath {
    pub total: f32,
    pub suffocate: f32,
    pub water: bool,
    pub air: bool,
    pub lava: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HurtOn {
    pub filters: F,
    pub cause: String,
    pub dmg: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AreaAttack {
    pub dmg: f32,
    pub range: f32,
    pub cause: String,
    pub filters: F,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MobEffect {
    pub range: f32,
    pub time: u32,
    pub effect: String,
    pub filters: F,
    pub cooldown: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Boss {
    pub name: String,
    pub range: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Angry {
    pub duration: f32,
    pub broadcast: bool,
    pub broadcast_range: f32,
    pub calm: Option<Trig>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Nameable {
    pub actions: Vec<(Vec<String>, Option<Trig>)>,
    pub default: Option<Trig>,
    pub always_show: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Healable {
    pub items: Vec<(String, f32)>,
    pub filters: F,
}

/// 見た目の印（is_baby など。SetActorData の flags）
pub mod flag {
    pub const BABY: u32 = 1;
    pub const TAMED: u32 = 2;
    pub const SADDLED: u32 = 4;
    pub const SHEARED: u32 = 8;
    pub const CHARGED: u32 = 16;
    pub const CHESTED: u32 = 32;
    pub const IGNITED: u32 = 64;
    pub const CAPTAIN: u32 = 128;
    pub const STUNNED: u32 = 256;
    pub const SHAKING: u32 = 512;
    pub const STACKABLE: u32 = 1024;
    pub const PERSISTENT: u32 = 2048;
    pub const LEASHABLE: u32 = 4096;
    pub const NAMEABLE: u32 = 8192;
    pub const DWELLER: u32 = 16384;
    pub const INSTANT_DESPAWN: u32 = 32768;
    /// cannot_be_attacked（殴る・撃つの傷を受けない）
    pub const NO_ATTACK: u32 = 1 << 20;
    /// reflect_projectiles（飛び道具の傷を受けない）
    pub const REFLECT: u32 = 1 << 21;
    /// vibration_damper（自分の出来事が振動を出さない）
    pub const DAMPER: u32 = 1 << 22;
    /// freezing_immune（凍結の効果を受けない）
    pub const FREEZE_IMMUNE: u32 = 1 << 23;
    /// freezing_vulnerable（凍えの傷が 5 倍。BDS のバニラではブレイズ・マグマキューブ・ストライダー）
    pub const FREEZE_WEAK: u32 = 1 << 24;
    /// transient（チャンクの記録へ保存しない）
    pub const TRANSIENT: u32 = 1 << 25;
    /// pushable_by_entity（近くのモブ・人に押される）
    pub const PUSH_ENTITY: u32 = 1 << 26;
    /// can_stand_on_powder_snow（粉雪に沈まない）
    pub const ON_POWDER: u32 = 1 << 27;
    /// trade_resupply（付いたときに取引を補充する）
    pub const RESUPPLY: u32 = 1 << 28;
    /// trust（信じる人＝繁殖させた人・trusting で懐いた人を defend_trusted_target で守る）
    pub const TRUST: u32 = 1 << 29;
    /// vibration_listener（振動を聞く。anger_level と合わせて怒る）
    pub const VIB: u32 = 1 << 30;
    /// is_collidable（ほかのモブがこの上に立てる・横はぶつかる。physics.rs の SOLIDS）
    pub const COLLIDABLE: u32 = 1 << 31;
}

/// Comps の決まった欄に入らないもの（全部 Option = このかたまりには無い）
#[derive(Clone, Debug, Default, PartialEq)]
pub struct X {
    pub goals: Vec<Goal>,
    pub ons: [Option<Trig>; ON_N],
    /// 持っている印（flag の和）
    pub flags: u32,
    /// 持っている部品の名前（has_component の答え）
    pub comps: Vec<Sym>,
    /// pushable の is_pushable_by_piston（Some(false) ならピストンで押されない。custom.rs が Comps から入れる）
    pub piston: Option<bool>,
    pub attack_effect: Option<(String, f32)>,
    pub jump: Option<f32>,
    pub breath: Option<Breath>,
    pub underwater_speed: Option<f32>,
    pub flying_speed: Option<f32>,
    /// navigation の (泳げる, 水を避ける, 飛ぶ, 歩ける)
    pub nav: Option<(bool, bool, bool, bool)>,
    pub hurt_on: Option<Vec<HurtOn>>,
    pub env: Option<Vec<(F, Trig)>>,
    pub interacts: Option<Vec<Interact>>,
    pub despawn: Option<Despawn>,
    pub nameable: Option<Nameable>,
    pub rideable: Option<Rideable>,
    pub tameable: Option<Tameable>,
    pub breedable: Option<Breedable>,
    pub ageable: Option<Ageable>,
    pub color: Option<i32>,
    pub color2: Option<i32>,
    pub spawn: Option<Vec<SpawnEnt>>,
    pub transform: Option<Transform>,
    pub projectile: Option<Projectile>,
    /// shooter の (物, aux, 強さ)
    pub shooter: Option<(String, i32, f32)>,
    pub area: Option<AreaAttack>,
    pub mob_effect: Option<MobEffect>,
    pub boss: Option<Boss>,
    pub angry: Option<Angry>,
    pub healable: Option<Healable>,
    /// damage_over_time の (傷, 間隔 tick)
    pub dot: Option<(f32, u32)>,
    /// drying_out_timer の (秒, 乾いた出来事, 水に入った出来事)
    pub drying: Option<(f32, Option<Trig>, Option<Trig>)>,
    /// addrider の (種類, 出来事)
    pub addrider: Option<(String, Option<String>)>,
    /// home の半径
    pub home: Option<f32>,
    /// scale_by_age の (はじめ, 終わり)
    pub scale_by_age: Option<(f32, f32)>,
    pub input_ground: Option<bool>,
    /// minecraft:npc（触ると /dialogue change で決めた場面を開く。cmd_dialogue.rs）
    pub npc: Option<bool>,
    pub item_control: Option<Vec<String>>,
    /// attack_cooldown の (秒, 終わりの出来事)
    pub attack_cd: Option<(f32, Option<Trig>)>,
    /// entity_sensor の (範囲, 最小数, 最大数, 出来事, 相手の filters)
    pub entity_sensor: Option<Vec<(f32, i32, i32, Trig, F)>>,
    /// target_nearby_sensor の (内, 外, 内の出来事, 外の出来事, 見えるか)
    pub target_sensor: Option<(f32, f32, Option<Trig>, Option<Trig>, bool)>,
    /// inside_block_notifier・block_sensor の (ブロック, 出来事)
    pub block_sensor: Option<Vec<(Vec<String>, Trig)>>,
    /// equippable は読むだけ・buoyant（液体に浮く）
    pub buoyant: Option<bool>,
    /// experience_reward の (on_death, on_bred)
    pub xp_expr: Option<(Option<Expr>, Option<Expr>)>,
    /// break_blocks の名前
    pub break_blocks: Option<Vec<String>>,
    /// explode の fuse_lit（足したらすぐ導火線に火が付く）
    pub explode_lit: Option<bool>,
    /// horse.jump_strength の (下, 上)
    pub jump_strength: Option<(f32, f32)>,
    pub power_jump: Option<bool>,
    /// navigation の細かい値
    pub navx: Option<Nav>,
    /// inventory の (大きさ, 人から見えない)
    pub inventory: Option<(u32, bool)>,
    pub shareables: Option<Shareables>,
    /// equipment の slot_drop_chance（slot の番号 0 手・1 左手・2 頭・3 胸・4 脚・5 足, 落とす割合）
    pub drop_chance: Option<Vec<(u8, f32)>>,
    /// trade_table・economy_trade_table
    pub trade: Option<TradeComp>,
    /// admire_item・barter など暮らしの部品（life.rs）
    pub life: life::Comps,
    /// on_equipment_changed の (slot の番号, 着けた, 外した)
    pub on_equip: Option<Vec<(u8, Option<Trig>, Option<Trig>)>>,
    /// movement.*（basic・amphibious・hover・fly・generic・skip・sway・glide・jump・dolphin）の max_turn（1 tick に回る度。既定 30 は推測）
    pub max_turn: Option<f32>,
    /// movement.* のうち basic か（歩く速さの助走がある。mobs/ai.rs の stride）
    pub basic_move: Option<bool>,
    /// spell_effects（部品が付いたときに足す・消す効果。add は (効果, tick, 強さ)）
    pub spell: Option<SpellFx>,
    /// annotation.open_door（木の扉を開けて通る。vdoor.rs）
    pub open_door: Option<bool>,
    /// equip_item の (拾わない物, 防具を着るか)
    pub equip: Option<(Vec<String>, bool)>,
    /// exhaustion_values（minecraft:player だけ。survival.rs が player_vals で読む）
    pub exhaustion: Option<Exhaustion>,
    /// insomnia の days_until_insomnia（minecraft:player だけ。phantom.rs）
    pub insomnia: Option<f32>,
    /// raid_trigger の triggered_event（村に入ったら。raid.rs）
    pub raid_trigger: Option<Trig>,
    /// group_size の (半径, 数える相手の filters)
    pub group_size: Option<(f32, F)>,
    pub celebrate: Option<Celebrate>,
    /// game_event_movement_tracking の (歩く, 泳ぐ, 羽ばたく)
    pub move_track: Option<(bool, bool, bool)>,
    /// mob_effect_immunity の効果の番号
    pub effect_immune: Option<Vec<i32>>,
    /// friction_modifier・bounciness・air_drag_modifier（AddActor の属性と体の動き）
    pub friction_mod: Option<f32>,
    pub bounce: Option<f32>,
    pub air_drag: Option<f32>,
    /// water_movement の drag_factor（既定 0.8）・lava_movement の value（既定 0.02）
    pub water_drag: Option<f32>,
    pub lava_speed: Option<f32>,
    /// ambient_sound_interval
    pub ambient: Option<Ambient>,
    /// scheduler の (最短 tick, 最長 tick, 出来事の並び)
    pub scheduler: Option<(u32, u32, Vec<Trig>)>,
    pub teleport: Option<Teleport>,
    pub equippable: Option<Vec<EquipSlot>>,
    /// offspring の offspring_pairs（相手の種類 → 子の種類）
    pub offspring: Option<Vec<(String, String)>>,
    /// rail_movement（トロッコと同じにレールを走る。max_speed は読まない）
    pub rail: Option<bool>,
    /// rail_movement の max_speed（1 tick に動く上限。既定はトロッコの 0.4）
    pub rail_max: Option<f32>,
    /// rail_sensor の (on_activate, on_deactivate)
    pub rail_sensor: Option<(Option<Trig>, Option<Trig>)>,
    /// dash_action の (横, 縦, 間の tick, 水の中でも)
    pub dash: Option<(f32, f32, u32, bool)>,
    /// giveable の [(物, 間の tick, on_give)]
    pub giveable: Option<Vec<(Vec<String>, u32, Option<Trig>)>>,
    /// bribeable の (物, 間の tick)
    pub bribe: Option<(Vec<String>, u32)>,
    /// boostable の (速さの倍, tick, [(物, 減る耐久, 壊れたら替わる物)])
    pub boost: Option<(f32, u32, Vec<(String, i32, Option<String>)>)>,
    pub genetics: Option<Genetics>,
    /// trusting の (確率, 物, trust_event)
    pub trusting: Option<(f32, Vec<String>, Option<Trig>)>,
    /// heartbeat の interval（秒。Molang）
    pub heartbeat: Option<crate::game::bp::molang::Expr>,
    pub anger: Option<AngerLevel>,
    /// 12/13 まで READ_ONLY だった部品（parts.rs）
    pub parts: parts::Parts,
}

/// anger_level（人ごとの怒り）
#[derive(Clone, Debug, PartialEq)]
pub struct AngerLevel {
    pub threshold: i32,
    pub boost: i32,
    pub interval: u32,
    pub default: i32,
    pub projectile: i32,
    pub max: i32,
    /// (この値以上なら, 音)。上から最初に合うもの
    pub sounds: Vec<(i32, String)>,
    pub remove_below: bool,
    pub nuisance: F,
}

/// genetics（遺伝子ごとに main・hidden の 2 つの値）
#[derive(Clone, Debug, PartialEq)]
pub struct Genetics {
    pub mutation: f32,
    pub genes: Vec<Gene>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Gene {
    pub range: (i32, i32),
    /// (main_allele, hidden_allele, both_allele, birth_event)。範囲は (下, 上)
    pub variants: Vec<(Option<(i32, i32)>, Option<(i32, i32)>, Option<(i32, i32)>, Option<Trig>)>,
}

impl Gene {
    /// (main, hidden) に合う最初の birth_event
    pub fn event(&self, main: i32, hidden: i32) -> Option<&Trig> {
        let ok = |r: &Option<(i32, i32)>, v: i32| r.is_none_or(|r| (r.0..=r.1).contains(&v));
        self.variants
            .iter()
            .find(|(m, h, b, _)| (m.is_some() || h.is_some() || b.is_some()) && ok(m, main) && ok(h, hidden) && ok(b, main) && ok(b, hidden))
            .and_then(|v| v.3.as_ref())
    }
}

/// minecraft:teleport（BDS の文書の既定値）
#[derive(Clone, Debug, PartialEq)]
pub struct Teleport {
    pub random: bool,
    /// random_teleport_cube の半分（ブロック）
    pub half: [i32; 3],
    /// 跳ぶ間の秒（min・max_random_teleport_time）
    pub time: (f32, f32),
    pub target_distance: f32,
    pub target_chance: f32,
    pub light_chance: f32,
    pub dark_chance: f32,
}

/// celebrate_hunt（狙った相手を倒したら祝う）
#[derive(Clone, Debug, PartialEq)]
pub struct Celebrate {
    pub targets: F,
    pub broadcast: bool,
    pub radius: f32,
    pub duration: f32,
    pub sound: &'static str,
    pub interval: (f32, f32),
    pub on_end: Option<Trig>,
}

/// spell_effects
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SpellFx {
    pub add: Vec<(String, i32, i32)>,
    pub remove: Vec<String>,
}

/// exhaustion_values（BDS のバニラ player.json の値が既定）
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Exhaustion {
    pub heal: f32,
    pub jump: f32,
    pub sprint_jump: f32,
    pub mine: f32,
    pub attack: f32,
    pub walk: f32,
    pub sprint: f32,
    pub swim: f32,
}

impl Default for Exhaustion {
    fn default() -> Self {
        Exhaustion { heal: 6.0, jump: 0.05, sprint_jump: 0.2, mine: 0.005, attack: 0.1, walk: 0.0, sprint: 0.1, swim: 0.01 }
    }
}

/// minecraft:player の部品の値（行動パックが player.json を上書きしていればその値。無ければバニラ）
#[derive(Clone, Debug, PartialEq)]
pub struct PlayerVals {
    pub ex: Exhaustion,
    /// ファントムが湧くまでの眠らない tick（days_until_insomnia × 24000）
    pub insomnia_ticks: i32,
    /// 村に入ったときの spell_effects（player.json の組にある spell_effects。raid.rs）
    pub raid_spell: Option<SpellFx>,
    /// player.saturation・player.level・player.experience・player.exhaustion の (はじめの値, 上限)
    pub saturation: (f32, f32),
    pub level: (f32, f32),
    pub experience: (f32, f32),
    pub exhaustion: (f32, f32),
}

pub fn player_vals() -> &'static PlayerVals {
    static V: std::sync::OnceLock<PlayerVals> = std::sync::OnceLock::new();
    V.get_or_init(|| {
        let x = crate::game::addon::get().and_then(|a| a.entities.iter().find(|e| e.id == "minecraft:player")).map(|e| &e.base.x);
        PlayerVals {
            ex: x.and_then(|x| x.exhaustion).unwrap_or_default(),
            insomnia_ticks: (x.and_then(|x| x.insomnia).unwrap_or(3.0) * 24000.0) as i32,
            raid_spell: crate::game::addon::get()
                .and_then(|a| a.entities.iter().find(|e| e.id == "minecraft:player"))
                .and_then(|e| e.groups.iter().find_map(|g| g.1.x.spell.clone()).or_else(|| e.base.x.spell.clone())),
            saturation: x.and_then(|x| x.parts.p_saturation).unwrap_or((5.0, 20.0)),
            level: x.and_then(|x| x.parts.p_level).unwrap_or((0.0, 24791.0)),
            experience: x.and_then(|x| x.parts.p_experience).unwrap_or((0.0, 1.0)),
            // 上限は KDS が送ってきた 5（BDS の属性の上限。バニラの JSON の max 20 は使わない）。はじめの値だけ JSON から
            exhaustion: (x.and_then(|x| x.parts.p_exhaustion).map_or(0.0, |v| v.0), 5.0),
        }
    })
}

/// ambient_sound_interval（metadata 108〜110 でクライアントが鳴らす）
#[derive(Clone, Debug, PartialEq)]
pub struct Ambient {
    pub value: f32,
    pub range: f32,
    pub event: String,
    /// event_names のうち query.is_baby・query.head_is_in_water の名前（ほかの条件は読まない）
    pub baby: Option<String>,
    pub water: Option<String>,
}

/// navigation.*（BDS の既定値。walk のもの）
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Nav {
    pub avoid_damage_blocks: bool,
    pub avoid_portals: bool,
    pub avoid_sun: bool,
    pub avoid_water: bool,
    pub can_break_doors: bool,
    pub can_jump: bool,
    pub can_open_doors: bool,
    pub can_pass_doors: bool,
    pub can_path_over_lava: bool,
    pub can_path_over_water: bool,
    pub can_sink: bool,
    pub can_swim: bool,
    pub can_walk: bool,
    pub can_walk_in_lava: bool,
    pub is_amphibious: bool,
    pub can_float: bool,
    /// blocks_to_avoid（名前）
    pub avoid: &'static [String],
}

/// shareables の 1 つ
#[derive(Clone, Debug, PartialEq)]
pub struct Share {
    pub item: String,
    pub want: i32,
    pub surplus: i32,
    pub max: i32,
    pub priority: i32,
    pub stored: bool,
    pub pickup_limit: i32,
    /// 拾ったら眺める・交換する（behavior.admire_item・barter）
    pub admire: bool,
    pub barter: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shareables {
    pub items: Vec<Share>,
    /// all_items の (する, 最大の数)
    pub all: Option<i32>,
}

impl Shareables {
    pub fn find(&self, name: &str) -> Option<&Share> {
        self.items.iter().find(|s| s.item == name)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TradeComp {
    pub table: String,
    pub name: String,
    pub economy: bool,
    pub new_screen: bool,
    pub persist: bool,
    /// 治したときの値下げ（economy のもの）
    pub cured: Option<(i32, i32)>,
}

impl X {
    /// open_door（close_door_after）・restrict_open_door があるか
    pub fn door_goals(&self) -> (Option<bool>, bool) {
        let open = self.goals.iter().find_map(|g| if let GoalKind::OpenDoor { close_after } = g.kind { Some(close_after) } else { None });
        (open, self.goals.iter().any(|g| g.kind == GoalKind::RestrictOpenDoor))
    }

    pub fn overlay(&mut self, o: &X) {
        macro_rules! ov {
            ($($f:ident),*) => { $( if o.$f.is_some() { self.$f = o.$f.clone(); } )* };
        }
        ov!(
            attack_effect, jump, breath, underwater_speed, flying_speed, nav, hurt_on, env, interacts, despawn, nameable, rideable, tameable, breedable, ageable, color, color2, spawn,
            transform, projectile, shooter, area, mob_effect, boss, angry, healable, dot, drying, addrider, home, scale_by_age, input_ground, npc, item_control, attack_cd,
            entity_sensor, target_sensor, block_sensor, buoyant, xp_expr, break_blocks, explode_lit, jump_strength, power_jump, navx, inventory, shareables, drop_chance, trade, on_equip, max_turn, basic_move, spell, open_door, equip,
            exhaustion, insomnia, raid_trigger, group_size, celebrate, move_track, effect_immune, friction_mod, bounce, air_drag, water_drag, lava_speed, ambient, scheduler, teleport, equippable, offspring, rail, rail_max, rail_sensor, dash, boost, giveable, bribe, genetics, trusting, heartbeat, anger
        );
        self.life.overlay(&o.life);
        self.parts.overlay(&o.parts);
        for g in &o.goals {
            if let Some(x) = self.goals.iter_mut().find(|x| x.name == g.name) {
                *x = g.clone();
            } else {
                self.goals.push(g.clone());
            }
        }
        for (i, t) in o.ons.iter().enumerate() {
            if t.is_some() {
                self.ons[i] = t.clone();
            }
        }
        self.flags |= o.flags;
        for c in &o.comps {
            if !self.comps.contains(c) {
                self.comps.push(*c);
            }
        }
    }

    pub fn on(&self, k: On) -> Option<&Trig> {
        self.ons[k as usize].as_ref()
    }

    /// 部品を 1 つ読む（読んだら true。知らないものは false）
    pub fn parse(&mut self, full: &str, v: &J, props: PropLookup) -> bool {
        self.comps.push(sym(full));
        let k = full.strip_prefix("minecraft:").unwrap_or(full);
        if let Some(g) = k.strip_prefix("behavior.") {
            let kind = goal_of(g, v, props).unwrap_or_else(|| GoalKind::Other(sym(g)));
            let prio = v["priority"].as_i64().unwrap_or(0) as i32;
            self.goals.push(Goal { name: sym(g), prio, kind });
            return true;
        }
        if let Some(o) = on_of(k) {
            self.ons[o as usize] = trig(v, props);
            return true;
        }
        let ev = |kk: &str| v.get(kk).and_then(|x| trig(x, props));
        match k {
            "is_baby" => self.flags |= flag::BABY,
            "is_tamed" => self.flags |= flag::TAMED,
            "is_saddled" => self.flags |= flag::SADDLED,
            "is_sheared" => self.flags |= flag::SHEARED,
            "is_charged" => self.flags |= flag::CHARGED,
            "is_chested" => self.flags |= flag::CHESTED,
            "is_ignited" => self.flags |= flag::IGNITED,
            "is_illager_captain" => self.flags |= flag::CAPTAIN,
            "is_stunned" => self.flags |= flag::STUNNED,
            "is_shaking" => self.flags |= flag::SHAKING,
            "is_stackable" => self.flags |= flag::STACKABLE,
            "persistent" => self.flags |= flag::PERSISTENT,
            "leashable" | "leashable_to" => self.flags |= flag::LEASHABLE,
            "dweller" => self.flags |= flag::DWELLER,
            "cannot_be_attacked" => self.flags |= flag::NO_ATTACK,
            "reflect_projectiles" => self.flags |= flag::REFLECT,
            "vibration_damper" => self.flags |= flag::DAMPER,
            "freezing_immune" => self.flags |= flag::FREEZE_IMMUNE,
            "freezing_vulnerable" => self.flags |= flag::FREEZE_WEAK,
            "transient" => self.flags |= flag::TRANSIENT,
            "pushable_by_entity" => self.flags |= flag::PUSH_ENTITY,
            // ピストンで押される（redstone/mod.rs の shove）。BDS 1.26.70.3 はこれの無い NPC も押したので、印は要らない
            "pushable_by_block" => {}
            "can_stand_on_powder_snow" => self.flags |= flag::ON_POWDER,
            "trade_resupply" => self.flags |= flag::RESUPPLY,
            "trust" => self.flags |= flag::TRUST,
            "vibration_listener" => self.flags |= flag::VIB,
            "is_collidable" => self.flags |= flag::COLLIDABLE,
            "trusting" => self.trusting = Some((f_or(v, "probability", 1.0), strs(&v["trust_items"]).iter().map(|s| item_name(s)).collect(), v.get("trust_event").and_then(|e| trig(e, props)))),
            "heartbeat" => self.heartbeat = crate::game::bp::molang::from_json(&v["interval"]).or_else(|| crate::game::bp::molang::from_json(&serde_json::json!(1.0))),
            "anger_level" => {
                // on_increase_sounds の condition は「query.anger_level(this) >= N」の形だけ読む（ほかは常に合う）
                let sounds = v["on_increase_sounds"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|s| {
                        let c = s["condition"].as_str().unwrap_or("").replace(' ', "");
                        let min = c.split(">=").nth(1).and_then(|n| n.parse::<f32>().ok()).unwrap_or(f32::MIN) as i32;
                        Some((min, s["sound"].as_str()?.to_string()))
                    })
                    .collect();
                self.anger = Some(AngerLevel {
                    threshold: v["angry_threshold"].as_i64().unwrap_or(80) as i32,
                    boost: v["angry_boost"].as_i64().unwrap_or(20) as i32,
                    interval: ((f_or(v, "anger_decrement_interval", 1.0) * 20.0) as u32).max(1),
                    default: v["default_annoyingness"].as_i64().unwrap_or(0) as i32,
                    projectile: v["default_projectile_annoyingness"].as_i64().unwrap_or(0) as i32,
                    max: v["max_anger"].as_i64().unwrap_or(100) as i32,
                    sounds,
                    remove_below: b_or(v, "remove_targets_below_angry_threshold", true),
                    nuisance: v.get("nuisance_filter").map(|f| filter::parse(f, props)).unwrap_or_default(),
                });
            }
            "mob_effect_immunity" => self.effect_immune = Some(strs(&v["mob_effects"]).iter().filter_map(|n| crate::game::effects::id_of(n.trim_start_matches("minecraft:"))).collect()),
            "rail_movement" => {
                self.rail = Some(true);
                self.rail_max = v.get("max_speed").and_then(|x| x.as_f64()).map(|x| x as f32);
            }
            "dash_action" => self.dash = Some((f_or(v, "horizontal_momentum", 1.0), f_or(v, "vertical_momentum", 0.1), (f_or(v, "cooldown_time", 1.0) * 20.0) as u32, b_or(v, "can_dash_underwater", false))),
            "giveable" => {
                let t = match &v["triggers"] {
                    J::Array(a) => a.clone(),
                    J::Object(_) => vec![v["triggers"].clone()],
                    _ => vec![],
                };
                self.giveable = Some(t.iter().map(|g| (strs(&g["items"]).iter().map(|s| item_name(s)).collect(), (f_or(g, "cooldown", 0.0) * 20.0) as u32, g.get("on_give").and_then(|e| trig(e, props)))).collect());
            }
            "genetics" => {
                let rg = |j: &J| -> Option<(i32, i32)> {
                    match j {
                        J::Number(n) => n.as_i64().map(|n| (n as i32, n as i32)),
                        J::Object(_) => Some((j["range_min"].as_i64().unwrap_or(0) as i32, j["range_max"].as_i64().unwrap_or(0) as i32)),
                        _ => None,
                    }
                };
                self.genetics = Some(Genetics {
                    mutation: f_or(v, "mutation_rate", 0.03125),
                    genes: v["genes"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|g| Gene {
                            range: rg(&g["allele_range"]).unwrap_or((0, 0)),
                            variants: g["genetic_variants"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .map(|x| (rg(&x["main_allele"]), rg(&x["hidden_allele"]), rg(&x["both_allele"]), x.get("birth_event").and_then(|e| trig(e, props))))
                                .collect(),
                        })
                        .collect(),
                });
            }
            "bribeable" => self.bribe = Some((strs(&v["bribe_items"]).iter().map(|s| item_name(s)).collect(), (f_or(v, "bribe_cooldown", 2.0) * 20.0) as u32)),
            "boostable" => {
                self.boost = Some((
                    f_or(v, "speed_multiplier", 1.0),
                    (f_or(v, "duration", 3.0) * 20.0) as u32,
                    v["boost_items"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|b| Some((item_name(b["item"].as_str()?), b["damage"].as_i64().unwrap_or(1) as i32, b["replace_item"].as_str().map(item_name))))
                        .collect(),
                ))
            }
            "rail_sensor" => self.rail_sensor = Some((v.get("on_activate").and_then(|t| trig(t, props)), v.get("on_deactivate").and_then(|t| trig(t, props)))),
            "offspring" => {
                self.offspring = Some(v["offspring_pairs"].as_object().map(|o| o.iter().filter_map(|(k, b)| Some((k.clone(), b.as_str()?.to_string()))).collect()).unwrap_or_default())
            }
            "equippable" => {
                self.equippable = Some(
                    v["slots"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|s| EquipSlot {
                            slot: s["slot"].as_u64().unwrap_or(0) as u8,
                            accepted: {
                                let mut a: Vec<String> = strs(&s["accepted_items"]).iter().chain(s["item"].as_str().map(String::from).iter()).map(|n| item_name(n)).collect();
                                a.dedup();
                                a
                            },
                            on_equip: s.get("on_equip").and_then(|t| trig(t, props)),
                            on_unequip: s.get("on_unequip").and_then(|t| trig(t, props)),
                        })
                        .collect(),
                )
            }
            "teleport" => {
                let cube = v["random_teleport_cube"].as_array().map(|a| [0, 1, 2].map(|i| a.get(i).and_then(|x| x.as_f64()).unwrap_or(32.0) as f32)).unwrap_or([32.0; 3]);
                self.teleport = Some(Teleport {
                    random: b_or(v, "random_teleports", true),
                    half: cube.map(|c| (c / 2.0).max(1.0) as i32),
                    time: (f_or(v, "min_random_teleport_time", 0.0), f_or(v, "max_random_teleport_time", 20.0)),
                    target_distance: f_or(v, "target_distance", 16.0),
                    target_chance: f_or(v, "target_teleport_chance", 1.0),
                    light_chance: f_or(v, "light_teleport_chance", 0.01),
                    dark_chance: f_or(v, "dark_teleport_chance", 0.01),
                });
            }
            "scheduler" => {
                let (a, b) = ((f_or(v, "min_delay_secs", 0.0) * 20.0) as u32, (f_or(v, "max_delay_secs", 0.0) * 20.0) as u32);
                self.scheduler = Some((a, b.max(a), v["scheduled_events"].as_array().into_iter().flatten().filter_map(|e| trig(e, props)).collect()));
            }
            "friction_modifier" => self.friction_mod = Some(f_or(v, "value", 1.0)),
            "bounciness" => self.bounce = Some(f_or(v, "value", 0.0)),
            "air_drag_modifier" => self.air_drag = Some(f_or(v, "value", 1.0)),
            "water_movement" => self.water_drag = Some(f_or(v, "drag_factor", 0.8)),
            "lava_movement" => self.lava_speed = Some(f_or(v, "value", 0.02)),
            "ambient_sound_interval" => {
                let mut a = Ambient { value: f_or(v, "value", 8.0), range: f_or(v, "range", 16.0), event: v["event_name"].as_str().unwrap_or("ambient").to_string(), baby: None, water: None };
                for e in v["event_names"].as_array().into_iter().flatten() {
                    let (c, n) = (e["condition"].as_str().unwrap_or("").replace(' ', ""), e["event_name"].as_str().map(String::from));
                    match c.trim_start_matches('!').replace("query.", "q.").as_str() {
                        "q.is_baby" if !c.starts_with('!') => a.baby = n,
                        "q.head_is_in_water" if !c.starts_with('!') => a.water = n,
                        _ => {}
                    }
                }
                self.ambient = Some(a);
            }
            "on_equipment_changed" => {
                self.on_equip = Some(
                    v["slots"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|s| {
                            let slot = match s["slot"].as_str().unwrap_or("") {
                                "slot.weapon.offhand" => 1,
                                "slot.armor.head" => 2,
                                "slot.armor.chest" => 3,
                                "slot.armor.legs" => 4,
                                "slot.armor.feet" => 5,
                                _ => 0,
                            };
                            (slot, s.get("on_equip").and_then(|x| trig(x, props)), s.get("on_unequip").and_then(|x| trig(x, props)))
                        })
                        .collect(),
                )
            }
            "attack" => {
                if let Some(e) = v["effect_name"].as_str() {
                    self.attack_effect = Some((e.to_string(), f_or(v, "effect_duration", 0.0)));
                }
                return false; // 傷の値は Comps.attack
            }
            "jump.static" => self.jump = Some(f_or(v, "jump_power", 0.42)),
            "jump.dynamic" => self.jump = Some(0.42),
            "breathable" => {
                self.breath = Some(Breath {
                    total: f_or(v, "total_supply", 15.0),
                    suffocate: f_or(v, "suffocate_time", -20.0),
                    water: b_or(v, "breathes_water", false),
                    air: b_or(v, "breathes_air", true),
                    lava: b_or(v, "breathes_lava", true),
                })
            }
            "underwater_movement" => self.underwater_speed = fl(&v["value"]),
            "flying_speed" => self.flying_speed = fl(&v["value"]),
            k if k.starts_with("navigation.") => {
                let kind = &k[11..];
                self.navx = Some(nav_of(kind, v));
                self.nav = Some((
                    b_or(v, "can_swim", kind == "swim" || kind == "generic"),
                    b_or(v, "avoid_water", false),
                    kind == "fly" || kind == "hover" || kind == "float",
                    b_or(v, "can_walk", kind != "fly" && kind != "swim" && kind != "float"),
                ));
            }
            "hurt_on_condition" => {
                self.hurt_on = Some(
                    v["damage_conditions"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|c| HurtOn {
                            filters: c.get("filters").map(|f| filter::parse(f, props)).unwrap_or_default(),
                            cause: c["cause"].as_str().unwrap_or("none").to_string(),
                            dmg: f_or(c, "damage_per_tick", 1.0),
                        })
                        .collect(),
                )
            }
            "environment_sensor" => {
                let t = match &v["triggers"] {
                    J::Array(a) => a.clone(),
                    J::Object(_) => vec![v["triggers"].clone()],
                    _ => vec![],
                };
                self.env = Some(t.iter().filter_map(|x| Some((x.get("filters").map(|f| filter::parse(f, props)).unwrap_or_default(), trig(x, props)?))).collect());
            }
            "interact" => {
                let list = match &v["interactions"] {
                    J::Array(a) => a.clone(),
                    J::Object(_) => vec![v["interactions"].clone()],
                    _ => vec![v.clone()],
                };
                self.interacts = Some(
                    list.iter()
                        .map(|i| Interact {
                            on: i.get("on_interact").and_then(|x| trig(x, props)),
                            cooldown: (f_or(i, "cooldown", 0.0) * 20.0) as u32,
                            use_item: b_or(i, "use_item", false),
                            hurt_item: i["hurt_item"].as_i64().unwrap_or(0) as i32,
                            transform_to: i["transform_to_item"].as_str().map(|s| item_name(s.split(':').take(2).collect::<Vec<_>>().join(":").as_str())),
                            spawn_items: i["spawn_items"]["table"].as_str().map(String::from),
                            swing: b_or(i, "swing", false),
                            give: b_or(i, "admire", false) || b_or(i, "barter", false),
                            equip: i["equip_item_slot"].as_str().and_then(|s| s.parse().ok()).or_else(|| i["equip_item_slot"].as_u64().map(|n| n as u8)),
                            text: i["interact_text"].as_str().unwrap_or("").to_string(),
                        })
                        .collect(),
                )
            }
            "despawn" => {
                self.despawn = Some(Despawn {
                    filters: v.get("filters").map(|f| filter::parse(f, props)).unwrap_or_default(),
                    dist: v.get("despawn_from_distance").map(|d| (f_or(d, "min_distance", 32.0), f_or(d, "max_distance", 128.0))),
                    chance: v.get("despawn_from_chance").and_then(|x| x.as_bool()).filter(|b| *b).map(|_| 1.0 / 800.0),
                    inactivity: v.get("despawn_from_inactivity").and_then(|x| x.as_bool()).filter(|b| *b).map(|_| (f_or(v, "min_range_inactivity_timer", 30.0) * 20.0) as u32),
                })
            }
            "nameable" => {
                self.flags |= flag::NAMEABLE;
                self.nameable = Some(Nameable {
                    actions: v["name_actions"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|a| (strs(&a["name_filter"]), a.get("on_named").and_then(|x| trig(x, props))))
                        .collect(),
                    default: ev("default_trigger"),
                    always_show: b_or(v, "always_show", false),
                })
            }
            "rideable" => {
                let list: Vec<&J> = match &v["seats"] {
                    J::Array(a) => a.iter().collect(),
                    o @ J::Object(_) => vec![o],
                    _ => vec![],
                };
                // seat_count の既定は 1（BDS）。席の max_rider_count の既定は seat_count
                let seat_count = v["seat_count"].as_u64().map(|n| n as usize).unwrap_or(1).max(1);
                let seat_list: Vec<crate::game::mobs::defs::Seat> = list
                    .iter()
                    .map(|s| crate::game::mobs::defs::Seat {
                        pos: s["position"].as_array().map(|p| [0, 1, 2].map(|i| p.get(i).and_then(fl).unwrap_or(0.0))).unwrap_or([0.0; 3]),
                        min: s["min_rider_count"].as_u64().unwrap_or(0).min(255) as u8,
                        max: s["max_rider_count"].as_u64().unwrap_or(seat_count as u64).min(255) as u8,
                        lock: s.get("lock_rider_rotation").and_then(fl),
                        rotate: s.get("rotate_rider_by").and_then(|r| fl(r).or_else(|| r.as_str().and_then(rotate_for_player))),
                        rotate_fam: s.get("rotate_rider_by").and_then(|r| r.as_str()).and_then(rotate_by_family),
                    })
                    .collect();
                let seats: Vec<[f32; 3]> = if seat_list.is_empty() { vec![[0.0, 1.0, 0.0]] } else { seat_list.iter().map(|s| s.pos).collect() };
                self.rideable = Some(Rideable {
                    seats,
                    seat_list,
                    seat_count,
                    families: strs(&v["family_types"]),
                    interact_text: v["interact_text"].as_str().unwrap_or("").to_string(),
                    pull_in: b_or(v, "pull_in_entities", false),
                });
            }
            "tameable" | "tamemount" => {
                self.tameable = Some(Tameable {
                    items: strs(&v["tame_items"]).iter().chain(strs(&v["feed_items"]).iter()).map(|s| item_name(s)).collect(),
                    chance: f_or(v, "probability", 1.0),
                    on_tame: ev("tame_event"),
                })
            }
            "breedable" => {
                let with = match &v["breeds_with"] {
                    J::Array(a) => a.clone(),
                    J::Object(_) => vec![v["breeds_with"].clone()],
                    _ => vec![],
                };
                self.breedable = Some(Breedable {
                    items: strs(&v["breed_items"]).iter().map(|s| item_name(s)).collect(),
                    require_tame: b_or(v, "require_tame", true),
                    with: with
                        .iter()
                        .map(|w| {
                            (
                                w["mate_type"].as_str().unwrap_or("").to_string(),
                                w["baby_type"].as_str().unwrap_or("").to_string(),
                                w.get("breed_event").and_then(|e| e["event"].as_str().or(e.as_str())).map(String::from),
                            )
                        })
                        .collect(),
                    love_filters: v.get("love_filters").map(|f| filter::parse(f, props)).unwrap_or_default(),
                })
            }
            "ageable" => {
                self.ageable = Some(Ageable {
                    duration: f_or(v, "duration", 1200.0),
                    feed: v["feed_items"]
                        .as_array()
                        .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| (item_name(s), 0.1)).or_else(|| Some((item_name(x["item"].as_str()?), f_or(x, "growth", 0.1))))).collect())
                        .unwrap_or_else(|| strs(&v["feed_items"]).iter().map(|s| (item_name(s), 0.1)).collect()),
                    grow_up: ev("grow_up"),
                })
            }
            "color" => self.color = v["value"].as_i64().map(|x| x as i32),
            "color2" => self.color2 = v["value"].as_i64().map(|x| x as i32),
            "spawn_entity" => {
                let list = match &v["entities"] {
                    J::Array(a) => a.clone(),
                    J::Object(_) => vec![v["entities"].clone()],
                    _ => vec![v.clone()],
                };
                self.spawn = Some(
                    list.iter()
                        .map(|e| SpawnEnt {
                            wait: (f_or(e, "min_wait_time", 300.0), f_or(e, "max_wait_time", 600.0)),
                            entity: e["spawn_entity"].as_str().filter(|s| !s.is_empty()).map(String::from),
                            item: e["spawn_item"].as_str().filter(|s| !s.is_empty()).map(item_name),
                            event: e["spawn_event"].as_str().map(String::from),
                            filters: e.get("filters").map(|f| filter::parse(f, props)).unwrap_or_default(),
                            count: e["num_to_spawn"].as_u64().unwrap_or(1) as u32,
                            single_use: b_or(e, "single_use", false),
                        })
                        .collect(),
                )
            }
            "transformation" => {
                let into = v["into"].as_str().unwrap_or("");
                let (id, event) = match into.split_once('<') {
                    Some((a, b)) => (a.to_string(), Some(b.trim_end_matches('>').to_string())),
                    None => (into.to_string(), None),
                };
                let delay = match &v["delay"] {
                    J::Number(n) => n.as_f64().unwrap_or(0.0) as f32,
                    J::Object(_) => f_or(&v["delay"], "value", 0.0),
                    _ => 0.0,
                };
                self.transform = Some(Transform { into: id, event, delay, drop_equipment: b_or(v, "drop_equipment", false), keep_owner: b_or(v, "keep_owner", false) });
            }
            "projectile" => {
                let h = &v["on_hit"];
                let imp = &h["impact_damage"];
                self.projectile = Some(Projectile {
                    power: f_or(v, "power", 1.3),
                    gravity: f_or(v, "gravity", 0.05),
                    inertia: f_or(v, "inertia", 0.99),
                    liquid_inertia: f_or(v, "liquid_inertia", 0.6),
                    damage: match &imp["damage"] {
                        J::Number(n) => n.as_f64().unwrap_or(0.0) as f32,
                        J::Array(a) => a.iter().filter_map(fl).sum::<f32>() / a.len().max(1) as f32,
                        _ => 0.0,
                    },
                    knockback: b_or(imp, "knockback", true),
                    catch_fire: b_or(imp, "catch_fire", false) || h.get("catch_fire").is_some(),
                    remove_on_hit: h.get("remove_on_hit").is_some() || b_or(imp, "destroy_on_hit", false),
                    stick: h.get("stick_in_ground").is_some(),
                    explode: h.get("explode").map(|e| f_or(e, "power", 1.0)),
                    hit_event: h["definition_event"]["event_trigger"]["event"].as_str().map(String::from),
                    mob_effect: h.get("mob_effect").map(|e| (e["effect"].as_str().unwrap_or("").to_string(), e["duration"].as_u64().unwrap_or(0) as u32, e["amplifier"].as_u64().unwrap_or(0) as u32)),
                    spawn_chance: h.get("spawn_chance").and_then(|s| Some((s["spawn_definition"].as_str()?.to_string(), 1.0 / f_or(s, "first_spawn_chance", 8.0).max(1.0)))),
                    hit_ground_sound: true,
                    uncertainty: (f_or(v, "uncertainty_base", 0.0), f_or(v, "uncertainty_multiplier", 0.0)),
                });
            }
            "shooter" => {
                self.shooter = Some((v["def"].as_str().unwrap_or("").to_string(), v["aux_val"].as_i64().unwrap_or(-1) as i32, f_or(v, "power", 0.0)));
                return false; // 名前は Comps.shooter にも
            }
            "area_attack" => {
                self.area = Some(AreaAttack {
                    dmg: f_or(v, "damage_per_tick", 2.0),
                    range: f_or(v, "damage_range", 0.2),
                    cause: v["cause"].as_str().unwrap_or("contact").to_string(),
                    filters: v.get("entity_filter").map(|f| filter::parse(f, props)).unwrap_or_default(),
                })
            }
            "mob_effect" => {
                self.mob_effect = Some(MobEffect {
                    range: f_or(v, "effect_range", 0.2),
                    time: (f_or(v, "effect_time", 10.0) * 20.0) as u32,
                    effect: v["mob_effect"].as_str().unwrap_or("").to_string(),
                    filters: v.get("entity_filter").map(|f| filter::parse(f, props)).unwrap_or_default(),
                    cooldown: (f_or(v, "cooldown_time", 0.0) * 20.0) as u32,
                })
            }
            "boss" => self.boss = Some(Boss { name: v["name"].as_str().unwrap_or("").to_string(), range: f_or(v, "hud_range", 55.0) }),
            "angry" => {
                self.angry = Some(Angry {
                    duration: f_or(v, "duration", 25.0),
                    broadcast: b_or(v, "broadcast_anger", false),
                    broadcast_range: f_or(v, "broadcast_range", 20.0),
                    calm: ev("calm_event"),
                })
            }
            "healable" => {
                self.healable = Some(Healable {
                    items: v["items"].as_array().into_iter().flatten().filter_map(|i| Some((item_name(i["item"].as_str()?), f_or(i, "heal_amount", 1.0)))).collect(),
                    filters: v.get("filters").map(|f| filter::parse(f, props)).unwrap_or_default(),
                })
            }
            "damage_over_time" => self.dot = Some((f_or(v, "damage_per_hurt", 1.0), (f_or(v, "time_between_hurt", 0.0) * 20.0).max(1.0) as u32)),
            "drying_out_timer" => self.drying = Some((f_or(v, "total_time", 0.0), ev("dried_out_event"), ev("recover_after_dried_out_event").or_else(|| ev("stopped_drying_out_event")))),
            "addrider" => self.addrider = v["entity_type"].as_str().map(|e| (e.to_string(), v["spawn_event"].as_str().map(String::from))),
            "home" => self.home = Some(f_or(v, "restriction_radius", 0.0)),
            "scale_by_age" => self.scale_by_age = Some((f_or(v, "start_scale", 1.0), f_or(v, "end_scale", 1.0))),
            "input_ground_controlled" => self.input_ground = Some(true),
            "npc" => self.npc = Some(true),
            "item_controllable" => self.item_control = Some(strs(&v["control_items"]).iter().map(|s| item_name(s)).collect()),
            "attack_cooldown" => self.attack_cd = Some((v.get("attack_cooldown_time").and_then(range).map(|r| r.0).unwrap_or(0.0), ev("attack_cooldown_complete_event"))),
            "entity_sensor" => {
                let list = match &v["subsensors"] {
                    J::Array(a) => a.clone(),
                    _ => vec![v.clone()],
                };
                self.entity_sensor = Some(
                    list.iter()
                        .filter_map(|s| {
                            let r = s.get("range").and_then(range).map(|r| r.0).or(fl(&s["sensor_range"])).unwrap_or(10.0);
                            Some((r, s["minimum_count"].as_i64().unwrap_or(1) as i32, s["maximum_count"].as_i64().unwrap_or(-1) as i32, trig(&s["event"], props).or_else(|| s.get("event").and_then(|e| trig(e, props)))?, s.get("event_filters").map(|f| filter::parse(f, props)).unwrap_or_default()))
                        })
                        .collect(),
                )
            }
            "target_nearby_sensor" => {
                self.target_sensor = Some((f_or(v, "inside_range", 1.0), f_or(v, "outside_range", 5.0), ev("on_inside_range"), ev("on_outside_range"), b_or(v, "must_see", false)))
            }
            "inside_block_notifier" | "block_sensor" => {
                let list = v["block_list"].as_array().cloned().unwrap_or_default();
                self.block_sensor = Some(
                    list.iter()
                        .filter_map(|b| {
                            let names: Vec<String> = match &b["block"] {
                                J::String(s) => vec![item_name(s)],
                                J::Object(o) => o.get("name").and_then(|n| n.as_str()).map(|s| vec![item_name(s)]).unwrap_or_default(),
                                _ => strs(&b["block"]).iter().map(|s| item_name(s)).collect(),
                            };
                            let t = b.get("entered_block_event").or(b.get("on_block_broken")).and_then(|e| trig(e, props))?;
                            Some((names, t))
                        })
                        .collect(),
                )
            }
            "buoyant" => self.buoyant = Some(true),
            "explode" => {
                self.explode_lit = Some(b_or(v, "fuse_lit", false));
                return false; // 強さは Comps.explode
            }
            "experience_reward" => {
                self.xp_expr = Some((v.get("on_death").and_then(molang::from_json), v.get("on_bred").and_then(molang::from_json)));
                return false;
            }
            "horse.jump_strength" => {
                self.jump_strength = match &v["value"] {
                    J::Object(_) => Some((f_or(&v["value"], "range_min", 0.4), f_or(&v["value"], "range_max", 1.0))),
                    x => fl(x).map(|a| (a, a)),
                }
            }
            "can_power_jump" => self.power_jump = Some(true),
            "inventory" => self.inventory = Some((v["inventory_size"].as_u64().unwrap_or(5) as u32, b_or(v, "private", false))),
            "shareables" => {
                let all = b_or(v, "all_items", false).then(|| v["all_items_max_amount"].as_i64().unwrap_or(-1) as i32);
                let items = v["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|x| {
                        let item = item_name(x["item"].as_str()?);
                        let want = x["want_amount"].as_i64().unwrap_or(-1) as i32;
                        Some(Share {
                            item,
                            want,
                            surplus: x["surplus_amount"].as_i64().unwrap_or(-1) as i32,
                            max: x["max_amount"].as_i64().unwrap_or(-1) as i32,
                            priority: x["priority"].as_i64().unwrap_or(0) as i32,
                            stored: b_or(x, "stored_in_inventory", false),
                            pickup_limit: x["pickup_limit"].as_i64().unwrap_or(-1) as i32,
                            admire: b_or(x, "admire", false),
                            barter: b_or(x, "barter", false),
                        })
                    })
                    .collect();
                self.shareables = Some(Shareables { items, all });
            }
            "equipment" => {
                self.drop_chance = Some(
                    v["slot_drop_chance"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|x| Some((slot_no(x["slot"].as_str()?)?, f_or(x, "drop_chance", 0.0))))
                        .collect(),
                );
                return false; // 表は Comps.equipment
            }
            "trade_table" | "economy_trade_table" => {
                let economy = k == "economy_trade_table";
                let r = |kk: &str| match &v[kk] {
                    J::Array(a) => Some((a.first().and_then(|x| x.as_i64()).unwrap_or(0) as i32, a.get(1).and_then(|x| x.as_i64()).unwrap_or(0) as i32)),
                    J::Number(n) => n.as_i64().map(|n| (n as i32, n as i32)),
                    _ => None,
                };
                self.trade = Some(TradeComp {
                    table: v["table"].as_str().unwrap_or_default().to_string(),
                    name: v["display_name"].as_str().unwrap_or_default().to_string(),
                    economy,
                    new_screen: b_or(v, "new_screen", false),
                    persist: b_or(v, "persist_trades", false),
                    cured: if economy { r("cured_discount") } else { None },
                });
            }
            "admire_item" | "barter" | "is_pregnant" | "managed_wandering_trader" => {
                self.life.parse(k, v);
            }
            "movement.basic" | "movement.amphibious" | "movement.hover" | "movement.fly" | "movement.generic" | "movement.skip" | "movement.sway"
            | "movement.glide" | "movement.jump" | "movement.dolphin" => {
                self.max_turn = Some(f_or(v, "max_turn", 30.0));
                self.basic_move = Some(k == "movement.basic");
            }
            "spell_effects" => {
                let add = v["add_effects"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|e| Some((e["effect"].as_str()?.to_string(), (f_or(e, "duration", 0.0) * 20.0) as i32, e["amplifier"].as_i64().unwrap_or(0) as i32)))
                    .collect();
                let remove = match &v["remove_effects"] {
                    J::String(s) => vec![s.clone()],
                    x => strs(x),
                };
                self.spell = Some(SpellFx { add, remove });
            }
            "annotation.open_door" => self.open_door = Some(true),
            "equip_item" => {
                let ex = v["excluded_items"].as_array().into_iter().flatten().filter_map(|i| i["item"].as_str().or(i.as_str()).map(item_name)).collect();
                self.equip = Some((ex, b_or(v, "can_wear_armor", true)));
            }
            "exhaustion_values" => {
                let d = Exhaustion::default();
                self.exhaustion = Some(Exhaustion {
                    heal: f_or(v, "heal", d.heal),
                    jump: f_or(v, "jump", d.jump),
                    sprint_jump: f_or(v, "sprint_jump", d.sprint_jump),
                    mine: f_or(v, "mine", d.mine),
                    attack: f_or(v, "attack", d.attack),
                    walk: f_or(v, "walk", d.walk),
                    sprint: f_or(v, "sprint", d.sprint),
                    swim: f_or(v, "swim", d.swim),
                });
            }
            "raid_trigger" => self.raid_trigger = ev("triggered_event").or(Some(Trig { event: None, target: Subj::Me, filters: F::True })),
            "group_size" => self.group_size = Some((f_or(v, "radius", 16.0), v.get("filters").map(|f| filter::parse(f, props)).unwrap_or_default())),
            "celebrate_hunt" => {
                let snd = v["celebrate_sound"].as_str().unwrap_or("celebrate");
                self.celebrate = Some(Celebrate {
                    targets: v.get("celebration_targets").map(|f| filter::parse(f, props)).unwrap_or_default(),
                    broadcast: b_or(v, "broadcast", true),
                    radius: f_or(v, "radius", 16.0),
                    duration: f_or(v, "duration", 4.0),
                    sound: Box::leak(snd.to_string().into_boxed_str()),
                    interval: v.get("sound_interval").and_then(range).unwrap_or((0.0, 0.0)),
                    on_end: ev("on_celebration_end_event"),
                });
            }
            "game_event_movement_tracking" => self.move_track = Some((b_or(v, "emit_move", true), b_or(v, "emit_swim", true), b_or(v, "emit_flap", false))),
            "insomnia" => self.insomnia = Some(f_or(v, "days_until_insomnia", 3.0)),
            "break_blocks" => self.break_blocks = Some(strs(&v["breakable_blocks"]).iter().map(|s| item_name(s)).collect()),
            // 12/13 まで読むだけだった部品（parts.rs）
            k if self.parts.parse(k, v, props) => {}
            // 読むだけのもの（READ_ONLY。クライアントだけで決まるもの）
            k if READ_ONLY.contains(&k) => {}
            _ => return false,
        }
        true
    }
}

/// slot の名前 → 番号（0 手・1 左手・2 頭・3 胸・4 脚・5 足）
pub fn slot_no(s: &str) -> Option<u8> {
    Some(match s {
        "slot.weapon.mainhand" => 0,
        "slot.weapon.offhand" => 1,
        "slot.armor.head" => 2,
        "slot.armor.chest" => 3,
        "slot.armor.legs" => 4,
        "slot.armor.feet" => 5,
        _ => return None,
    })
}

/// navigation.<kind> の値（BDS の既定値）
fn nav_of(kind: &str, v: &J) -> Nav {
    let avoid: Vec<String> = v["blocks_to_avoid"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|b| b.as_str().or_else(|| b["name"].as_str()).map(item_name))
        .collect();
    Nav {
        avoid_damage_blocks: b_or(v, "avoid_damage_blocks", false),
        avoid_portals: b_or(v, "avoid_portals", false),
        avoid_sun: b_or(v, "avoid_sun", false),
        avoid_water: b_or(v, "avoid_water", false),
        can_break_doors: b_or(v, "can_break_doors", false),
        can_jump: b_or(v, "can_jump", true),
        can_open_doors: b_or(v, "can_open_doors", false),
        can_pass_doors: b_or(v, "can_pass_doors", true),
        can_path_over_lava: b_or(v, "can_path_over_lava", false),
        can_path_over_water: b_or(v, "can_path_over_water", false),
        can_sink: b_or(v, "can_sink", true),
        can_swim: b_or(v, "can_swim", kind == "swim" || kind == "generic"),
        can_walk: b_or(v, "can_walk", kind != "fly" && kind != "swim" && kind != "float"),
        can_walk_in_lava: b_or(v, "can_walk_in_lava", false),
        is_amphibious: b_or(v, "is_amphibious", false),
        can_float: b_or(v, "can_float", false),
        avoid: if avoid.is_empty() { &[] } else { Box::leak(avoid.into_boxed_slice()) },
    }
}

/// 読むだけの部品（効かない）。tools/bp-inventory.py もここを見る。12/13 に残りを parts.rs へ移し、残したのは次の 2 つ（理由は 1 行ずつ）:
pub const READ_ONLY: &[&str] = &[
    // 乗った人のクライアントが自分で乗り物を動かす（横・後ろの速さの倍はクライアントが使う。乗っていないハッピーガストの AddActor に印は無かった 12/13 BDS 実測。乗った時は未測定）
    "free_camera_controlled",
    // 風船は教育版のアイテムで、バニラ 1.26.66 の言語ファイルにも KDS のアイテムの表にも無く、付ける手段がない
    "balloonable",
];

static UNKNOWN: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// 部品の名前で、読んでいないもの（Comps の欄でも X でも読まないもの）を覚える（読み込みの報告用）
pub fn note_unknown(name: &str) {
    let mut g = UNKNOWN.lock().unwrap();
    if !g.iter().any(|x| x == name) {
        g.push(name.to_string());
    }
}

/// 読まなかった部品の一覧（読み込みの最後に 1 行で出す）
pub fn unknown_list() -> Vec<String> {
    let mut v = UNKNOWN.lock().unwrap().clone();
    v.sort();
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interact_empty_object() {
        // KaroEarthDungeon のゲート（mc:gate_*）は "minecraft:interact": {}（interactions なし）。BDS では触れる
        let mut x = X::default();
        let props = |_: &str| None;
        assert!(x.parse("minecraft:interact", &serde_json::json!({}), &props));
        let l = x.interacts.as_ref().unwrap();
        assert_eq!(l.len(), 1);
        assert!(l[0].on.is_none() && l[0].text.is_empty());
    }

    #[test]
    fn parse_parts() {
        let j: J = serde_json::from_str(
            r#"{"minecraft:behavior.avoid_mob_type":{"priority":2,"entity_types":[{"filters":{"test":"is_family","subject":"other","value":"player"},"max_dist":6,"walk_speed_multiplier":1.2,"sprint_speed_multiplier":1.5}]},
                "minecraft:on_target_acquired":{"event":"x:angry","target":"self"},
                "minecraft:is_baby":{},"minecraft:is_tamed":{},
                "minecraft:transformation":{"into":"minecraft:zombie<minecraft:as_baby>","delay":{"value":5}},
                "minecraft:environment_sensor":{"triggers":[{"filters":{"test":"is_daytime"},"event":"day"}]}}"#,
        )
        .unwrap();
        let mut x = X::default();
        let props = |_: &str| None;
        for (k, v) in j.as_object().unwrap() {
            assert!(x.parse(k, v, &props), "{k}");
        }
        assert_eq!(x.goals.len(), 1);
        assert!(matches!(&x.goals[0].kind, GoalKind::Avoid { types, .. } if types[0].max_dist == 6.0 && types[0].sprint == 1.5));
        assert_eq!(x.on(On::TargetAcquired).unwrap().event.as_deref(), Some("x:angry"));
        assert_eq!(x.flags, flag::BABY | flag::TAMED);
        let t = x.transform.as_ref().unwrap();
        assert_eq!((t.into.as_str(), t.event.as_deref(), t.delay), ("minecraft:zombie", Some("minecraft:as_baby"), 5.0));
        assert_eq!(x.env.as_ref().unwrap().len(), 1);
        // 重ねる: 同じ振る舞いは上書き
        let mut y = X::default();
        y.parse("minecraft:behavior.avoid_mob_type", &serde_json::json!({"priority": 7}), &props);
        x.overlay(&y);
        assert_eq!(x.goals[0].prio, 7);
        assert_eq!(item_name("apple"), "minecraft:apple");
        assert_eq!(item_name("minecraft:wool:3"), "minecraft:wool");
    }

    /// 戦い・狙い・飼い主の部品（バニラの定義の引数の形）
    #[test]
    fn parse_vanilla_parts() {
        // バニラの行動パックの形（data/vanilla/1.26.66/bp/entities の zombie・sulfur_cube・blaze・fishing_hook・sheep から）
        let j: J = serde_json::from_str(
            r#"{"minecraft:mob_effect_immunity":{"mob_effects":["freezing","poison"]},"minecraft:freezing_immune":{},"minecraft:freezing_vulnerable":{},
                "minecraft:transient":{},"minecraft:friction_modifier":{"value":0.3},"minecraft:bounciness":{"value":0.5},"minecraft:air_drag_modifier":{"value":0.01},
                "minecraft:water_movement":{"drag_factor":0.9},"minecraft:lava_movement":{"value":0.32},"minecraft:pushable_by_entity":{},"minecraft:can_stand_on_powder_snow":{},"minecraft:trade_resupply":{},"minecraft:trust":{},"minecraft:vibration_listener":{},
                "minecraft:trusting":{"probability":0.33,"trust_items":["salmon"],"trust_event":{"event":"x:trust"}},"minecraft:heartbeat":{"interval":"2.0 - math.clamp(query.anger_level / 80 * 1.5, 0, 1.5)"},
                "minecraft:anger_level":{"angry_threshold":80,"angry_boost":20,"anger_decrement_interval":1.0,"default_annoyingness":35,"default_projectile_annoyingness":10,"max_anger":150,"on_increase_sounds":[{"condition":"query.anger_level(this) >= 40","sound":"listening_angry"},{"condition":"query.anger_level(this) >= 0","sound":"listening"}]},
                "minecraft:dash_action":{"vertical_momentum":0.1,"cooldown_time":2,"horizontal_momentum":42},
                "minecraft:boostable":{"speed_multiplier":1.35,"duration":3.0,"boost_items":[{"item":"carrotOnAStick","damage":2,"replace_item":"fishing_rod"}]},
                "minecraft:giveable":{"triggers":{"cooldown":3.0,"items":["bamboo"],"on_give":{"event":"x:calm"}}},"minecraft:bribeable":{"bribe_items":["salmon"]},
                "minecraft:genetics":{"mutation_rate":0.03125,"genes":[{"name":"g","allele_range":{"range_min":0,"range_max":15},"genetic_variants":[{"main_allele":0,"birth_event":{"event":"x:lazy"}},{"both_allele":{"range_min":4,"range_max":7},"birth_event":{"event":"x:weak"}}]}]},"minecraft:rail_movement":{},"minecraft:rail_sensor":{"on_activate":{"event":"x:on"}},
                "minecraft:offspring":{"offspring_pairs":{"x:a":"x:b"}},
                "minecraft:equippable":{"slots":[{"slot":0,"item":"saddle","accepted_items":["saddle"],"on_equip":{"event":"x:saddled"}}]},
                "minecraft:teleport":{"random_teleports":true,"max_random_teleport_time":30,"random_teleport_cube":[32,32,32],"target_distance":16,"target_teleport_chance":0.05,"light_teleport_chance":0.05},
                "minecraft:scheduler":{"max_delay_secs":10,"scheduled_events":[{"event":"x:a","filters":{"test":"hourly_clock_time","operator":"<","value":8000}},{"event":"x:b"}]},
                "minecraft:ambient_sound_interval":{"event_name":"ambient","event_names":[{"condition":"query.is_baby","event_name":"ambient.baby"}],"range":16.0,"value":6.0}}"#,
        )
        .unwrap();
        let mut x = X::default();
        let props = |_: &str| None;
        for (k, v) in j.as_object().unwrap() {
            assert!(x.parse(k, v, &props), "{k}");
        }
        use crate::game::effects as fx;
        assert_eq!(x.effect_immune.as_deref(), Some(&[fx::FREEZING, fx::POISON][..]));
        assert_eq!(x.flags, flag::FREEZE_IMMUNE | flag::FREEZE_WEAK | flag::TRANSIENT | flag::PUSH_ENTITY | flag::ON_POWDER | flag::RESUPPLY | flag::TRUST | flag::VIB);
        let an = x.anger.as_ref().unwrap();
        assert_eq!((an.threshold, an.boost, an.interval, an.default, an.projectile, an.max), (80, 20, 20, 35, 10, 150));
        assert_eq!(an.sounds, vec![(40, "listening_angry".to_string()), (0, "listening".to_string())]);
        assert!(x.heartbeat.is_some() && x.trusting.as_ref().is_some_and(|t| t.0 == 0.33));
        assert_eq!(x.dash, Some((42.0, 0.1, 40, false)));
        let b = x.boost.as_ref().unwrap();
        assert_eq!((b.0, b.1, b.2[0].1, b.2[0].2.as_deref()), (1.35, 60, 2, Some("minecraft:fishing_rod")));
        assert_eq!(x.giveable.as_ref().unwrap()[0].1, 60);
        let g = &x.genetics.as_ref().unwrap().genes[0];
        assert_eq!((g.event(0, 9).and_then(|t| t.event.as_deref()), g.event(5, 6).and_then(|t| t.event.as_deref()), g.event(5, 2).is_none()), (Some("x:lazy"), Some("x:weak"), true));
        assert_eq!(x.offspring.as_deref(), Some(&[("x:a".to_string(), "x:b".to_string())][..]));
        assert_eq!((x.rail, x.rail_sensor.as_ref().and_then(|r| r.0.as_ref()).and_then(|t| t.event.as_deref())), (Some(true), Some("x:on")));
        let eq = &x.equippable.as_ref().unwrap()[0];
        assert_eq!((eq.slot, eq.accepted.as_slice(), eq.on_equip.as_ref().and_then(|t| t.event.as_deref())), (0, &["minecraft:saddle".to_string()][..], Some("x:saddled")));
        let tp = x.teleport.as_ref().unwrap();
        assert_eq!((tp.half, tp.time, tp.target_chance), ([16, 16, 16], (0.0, 30.0), 0.05));
        let sc = x.scheduler.as_ref().unwrap();
        assert_eq!((sc.0, sc.1, sc.2.len(), sc.2[1].event.as_deref()), (0, 200, 2, Some("x:b")));
        assert_eq!((x.friction_mod, x.bounce, x.air_drag, x.water_drag, x.lava_speed), (Some(0.3), Some(0.5), Some(0.01), Some(0.9), Some(0.32)));
        let a = x.ambient.as_ref().unwrap();
        assert_eq!((a.value, a.range, a.event.as_str(), a.baby.as_deref(), a.water.as_deref()), (6.0, 16.0, "ambient", Some("ambient.baby"), None));
        for k in ["freezing_immune", "transient", "teleport", "equippable", "offspring", "rail_movement", "rail_sensor", "can_stand_on_powder_snow", "scheduler", "pushable_by_entity", "bounciness", "mob_effect_immunity", "ambient_sound_interval", "lava_movement"] {
            assert!(!READ_ONLY.contains(&k), "{k}");
        }
    }

    /// 12/13 に READ_ONLY から移した部品（バニラの書き方）
    #[test]
    fn parse_readonly_parts() {
        let j: J = serde_json::from_str(
            r#"{"minecraft:is_hidden_when_invisible":{},"minecraft:renders_when_invisible":{},"minecraft:body_rotation_blocked":{},
                "minecraft:rotation_locked_to_vehicle":{},"minecraft:movement_sound_distance_offset":{"value":0.6},"minecraft:strength":{"value":2,"max":5},
                "minecraft:variable_max_auto_step":{"base_value":1.0625,"jump_prevented_value":0.5625},"minecraft:push_through":{"value":1},
                "minecraft:preferred_path":{"default_block_cost":3,"jump_cost":20,"max_fall_blocks":1,"preferred_path_blocks":[{"blocks":["grass_path"],"cost":0}]},
                "minecraft:apply_knockback_rules":{"presets":[{"horizontal_power":0.52,"vertical_power":0.39,"vertical_velocity_cap":0.8}]},
                "minecraft:block_movement_slowdown_immunity":{"blocks":["minecraft:web"]},"minecraft:grows_crop":{"charges":10,"chance":0.03},
                "minecraft:peek":{"on_open":{"event":"minecraft:on_open"}},"minecraft:sittable":{"sit_event":{"event":"x:sit"}},
                "minecraft:trail":{"block_type":"minecraft:frosted_ice","shape":"circle","extent":3,"offset":[0,-1,0],"placement_conditions":[{"y_offset":0,"block_types":[{"name":"minecraft:water","states":{"liquid_depth":0}}]}]},
                "minecraft:annotation.break_door":{},"minecraft:conditional_bandwidth_optimization":{},"minecraft:free_camera_controlled":{}}"#,
        )
        .unwrap();
        let mut x = X::default();
        let props = |_: &str| None;
        for (k, v) in j.as_object().unwrap() {
            assert!(x.parse(k, v, &props), "{k}");
        }
        let p = &x.parts;
        assert_eq!(p.flags2(), (1 << (89 - 64)) | (1 << (118 - 64)) | (1 << (119 - 64)) | (1 << (126 - 64)));
        assert_eq!(p.move_sound_offset, Some(0.6));
        assert_eq!(p.strength, Some((2, 5)));
        assert_eq!(p.auto_step, Some((1.0625, 1.0625, 0.5625)));
        assert_eq!(p.push_through, Some(1.0));
        let pp = p.pref_path.as_ref().unwrap();
        assert_eq!((pp.default_cost, pp.jump_cost, pp.max_fall, pp.blocks[0].0[0].as_str()), (3.0, 20.0, 1, "minecraft:grass_path"));
        assert_eq!(p.knock.as_ref().unwrap()[0].cap, 0.8);
        assert_eq!(p.slow_immune.as_deref(), Some(&["minecraft:web".to_string()][..]));
        assert_eq!(p.grows_crop, Some((10, 0.03)));
        let t = p.trail.as_ref().unwrap();
        assert_eq!((t.extent, t.offset, t.conds[0].2), (3, [0, -1, 0], true));
        assert_eq!(p.break_door, Some((240, 3)));
        assert_eq!(p.bandwidth, Some((0.0, 0)));
        assert!(p.sittable.as_ref().unwrap().0.is_some());
        assert!(p.peek.as_ref().unwrap().0.is_some());
    }

    #[test]
    fn parse_fight() {
        let j: J = serde_json::from_str(
            r#"{"minecraft:behavior.swell":{"priority":2,"start_distance":2.5,"stop_distance":6},
                "minecraft:behavior.stomp_turtle_egg":{"goal_radius":1.14,"priority":4,"search_height":2,"interval":20,"search_range":10,"speed_multiplier":1},
                "minecraft:behavior.beg":{"priority":9,"look_distance":8,"look_time":{"min":20,"max":40},"items":[{"name":"minecraft:bone"},"porkchop"]},
                "minecraft:behavior.fire_at_target":{"post_shoot_delay":0.2,"attack_cooldown":0.5,"attack_range":{"min":0,"max":16},"pre_shoot_delay":0.75,"priority":2,"projectile_def":"minecraft:breeze_wind_charge_projectile"},
                "minecraft:behavior.knockback_roar":{"priority":1,"duration":1,"attack_time":0.5,"knockback_damage":6,"knockback_horizontal_strength":3,"knockback_vertical_strength":3,"knockback_range":4,"knockback_filters":{"test":"is_family","subject":"other","operator":"!=","value":"ravager"},"on_roar_end":{"event":"minecraft:end_roar"}},
                "minecraft:behavior.sonic_boom":{"duration":3,"speed_multiplier":1.2,"attack_damage":10,"attack_cooldown":2,"knockback_vertical_strength":0.5,"knockback_horizontal_strength":2.5,"priority":3},
                "minecraft:behavior.target_when_pushed":{"entity_types":[{"filters":{"subject":"other","test":"is_family","value":"monster"}}],"percent_chance":5.0,"priority":1},
                "minecraft:behavior.owner_hurt_by_target":{"priority":1},
                "minecraft:cannot_be_attacked":{},"minecraft:vibration_damper":{},
                "minecraft:on_equipment_changed":{"slots":[{"slot":"slot.weapon.mainhand","on_equip":"minecraft:on_block_absorbed","on_unequip":"minecraft:on_block_ejected"}]}}"#,
        )
        .unwrap();
        let mut x = X::default();
        let props = |_: &str| None;
        for (k, v) in j.as_object().unwrap() {
            x.parse(k, v, &props);
        }
        let g = |n: &str| x.goals.iter().find(|g| g.name == sym(n)).map(|g| g.kind.clone()).unwrap();
        assert_eq!(g("swell"), GoalKind::Swell { start: 2.5, stop: 6.0 });
        assert!(matches!(g("stomp_turtle_egg"), GoalKind::StompEgg { range: 10, height: 2, interval: 20, .. }));
        assert!(matches!(g("beg"), GoalKind::Beg { items, time: (20.0, 40.0), .. } if items == ["minecraft:bone", "minecraft:porkchop"]));
        assert!(matches!(g("fire_at_target"), GoalKind::FireAt { range: (0.0, 16.0), pre, .. } if pre == 0.75));
        assert!(matches!(g("knockback_roar"), GoalKind::Roar { dmg, range, on_end: Some(_), .. } if dmg == 6.0 && range == 4.0));
        assert!(matches!(g("sonic_boom"), GoalKind::SonicBoom { dmg, cooldown, .. } if dmg == 10.0 && cooldown == 2.0));
        assert!(matches!(g("target_when_pushed"), GoalKind::WhenPushed { chance, .. } if chance == 5.0));
        assert!(x.goals.iter().find(|g| g.name == sym("target_when_pushed")).unwrap().is_target());
        assert_eq!(g("owner_hurt_by_target"), GoalKind::OwnerHurtBy);
        assert_eq!(x.flags, flag::NO_ATTACK | flag::DAMPER);
        assert_eq!(x.on_equip.as_ref().unwrap()[0].0, 0);
    }

    #[test]
    fn parse_extra_goals() {
        // バニラ 1.26.66 の pillager・evocation_illager・panda・enderman・villager から
        let j: J = serde_json::from_str(
            r#"{"minecraft:behavior.charge_held_item":{"items":["minecraft:arrow"],"priority":3},
                "minecraft:behavior.send_event":{"event_choices":[{"cast_duration":3,"max_activation_range":16,"filters":{"all_of":[{"subject":"other","test":"is_family","value":"sheep"}]},"cooldown_time":5,"min_activation_range":0,"sequence":[{"base_delay":2,"event":"wololo","sound_event":"prepare.wololo"}],"weight":3}],"priority":3},
                "minecraft:behavior.scared":{"priority":1},
                "minecraft:behavior.take_block":{"priority":11,"xz_range":{"min":-2,"max":2},"y_range":{"min":0,"max":3},"chance":0.05,"blocks":["dirt","grass_block"]},
                "minecraft:behavior.move_indoors":{"priority":6,"speed_multiplier":0.8,"timeout_cooldown":8},
                "minecraft:behavior.move_outdoors":{"priority":2,"speed_multiplier":0.8,"timeout_cooldown":8}}"#,
        )
        .unwrap();
        let mut x = X::default();
        let props = |_: &str| None;
        for (k, v) in j.as_object().unwrap() {
            x.parse(k, v, &props);
        }
        let g = |n: &str| x.goals.iter().find(|g| g.name == sym(n)).map(|g| g.kind.clone()).unwrap();
        assert_eq!(g("charge_held_item"), GoalKind::ChargeHeld { items: vec!["minecraft:arrow".into()] });
        assert!(matches!(g("send_event"), GoalKind::SendEvent { choices } if choices.len() == 1 && choices[0].seq == vec![(2.0, "wololo".to_string())] && choices[0].cast == 3.0 && choices[0].max == 16.0 && choices[0].weight == 3.0));
        assert_eq!(g("scared"), GoalKind::Scared);
        assert!(matches!(g("take_block"), GoalKind::TakeBlock { blocks, xz: (-2, 2), y: (0, 3), .. } if blocks == ["minecraft:dirt", "minecraft:grass_block"]));
        assert!(x.goals.iter().find(|g| g.name == sym("take_block")).unwrap().is_side());
        assert_eq!(g("move_indoors"), GoalKind::MoveInOut { indoors: true, speed: 0.8, cooldown: 8.0 });
        assert_eq!(g("move_outdoors"), GoalKind::MoveInOut { indoors: false, speed: 0.8, cooldown: 8.0 });
    }

    #[test]
    fn parse_extra_goals2() {
        // バニラ 1.26.66 の horse・zombie・frog・villager_v2・villager・cat・sniffer・skeleton_horse・wither・ender_dragon から
        let j: J = serde_json::from_str(
            r#"{"minecraft:behavior.run_around_like_crazy":{"priority":1,"speed_multiplier":1.2},
                "minecraft:behavior.use_kinetic_weapon":{"approach_distance":10,"reposition_distance":{"min":6,"max":7},"cooldown_distance":{"min":9,"max":11},"weapon_reach_multiplier":0.5,"weapon_min_speed_multiplier":0.2,"hijack_mount_navigation":true,"track_target":true,"priority":6},
                "minecraft:behavior.jump_to_block":{"cooldown_range":{"min":5,"max":7},"priority":10,"max_velocity":1,"forbidden_blocks":[{"name":"minecraft:water"}],"minimum_distance":1,"minimum_path_length":2,"preferred_blocks":[{"name":"minecraft:waterlily"}],"preferred_blocks_chance":0.5,"scale_factor":0.6,"search_height":4,"search_width":8},
                "minecraft:behavior.hide":{"duration":30,"poi_type":"bed","priority":0,"speed_multiplier":0.8},
                "minecraft:behavior.open_door":{"close_door_after":true,"priority":6},
                "minecraft:behavior.restrict_open_door":{"priority":5},
                "minecraft:behavior.pet_sleep_with_owner":{"priority":2,"speed_multiplier":1.2,"search_height":10,"goal_radius":1.0},
                "minecraft:behavior.random_search_and_dig":{"priority":5,"speed_multiplier":1.25,"find_valid_position_retries":5,"target_blocks":["minecraft:dirt"],"goal_radius":2.0,"search_range_xz":20,"search_range_y":3,"cooldown_range":{"min":0.0,"max":0.0},"digging_duration_range":{"min":8.0,"max":10.0},"item_table":"loot_tables/gameplay/entities/sniffer_seeds.json","spawn_item_after_seconds":6.0,"spawn_item_pos_offset":2.25,"on_success":{"event":"on_search_and_digging_success","target":"self"}},
                "minecraft:behavior.skeleton_horse_trap":{"within_radius":10.0,"duration":900.0,"priority":2},
                "minecraft:behavior.wither_random_attack_pos_goal":{"priority":3},
                "minecraft:behavior.dragonholdingpattern":{"priority":3},
                "minecraft:behavior.dragondeath":{"priority":0}}"#,
        )
        .unwrap();
        let mut x = X::default();
        let props = |_: &str| None;
        for (k, v) in j.as_object().unwrap() {
            x.parse(k, v, &props);
        }
        let g = |n: &str| x.goals.iter().find(|g| g.name == sym(n)).map(|g| g.kind.clone()).unwrap();
        assert_eq!(g("run_around_like_crazy"), GoalKind::RunCrazy { speed: 1.2 });
        assert!(matches!(g("use_kinetic_weapon"), GoalKind::Kinetic { approach, repo: (6.0, 7.0), cool: (9.0, 11.0), .. } if approach == 10.0));
        assert!(matches!(g("jump_to_block"), GoalKind::JumpToBlock { forbidden, preferred, h: 4, w: 8, .. } if forbidden == ["minecraft:water"] && preferred == ["minecraft:waterlily"]));
        assert!(matches!(g("hide"), GoalKind::Hide { poi, .. } if poi == "bed"));
        assert_eq!(x.door_goals(), (Some(true), true));
        assert!(matches!(g("pet_sleep_with_owner"), GoalKind::PetSleep { h: 10, .. }));
        assert!(matches!(g("random_search_and_dig"), GoalKind::SearchDig(s) if s.xz == 20 && s.dig == (8.0, 10.0) && s.on_success.is_some() && s.offset == 2.25));
        assert!(matches!(g("skeleton_horse_trap"), GoalKind::HorseTrap { radius, duration } if radius == 10.0 && duration == 900.0));
        assert_eq!(g("wither_random_attack_pos_goal"), GoalKind::WitherRandom);
        assert_eq!(g("dragonholdingpattern"), GoalKind::Dragon(DragonPhase::Holding));
        assert_eq!(g("dragondeath"), GoalKind::Dragon(DragonPhase::Death));
        assert!(x.goals.iter().all(|g| !matches!(g.kind, GoalKind::Other(_))));
    }

    #[test]
    fn parse_gear_nav_trade() {
        let j: J = serde_json::from_str(
            r#"{"minecraft:navigation.walk":{"can_open_doors":true,"avoid_sun":true,"blocks_to_avoid":["minecraft:magma"]},
                "minecraft:horse.jump_strength":{"value":{"range_min":0.4,"range_max":1.0}},"minecraft:can_power_jump":{},
                "minecraft:inventory":{"inventory_size":8,"private":true},
                "minecraft:shareables":{"items":[{"item":"minecraft:diamond_sword","want_amount":1,"priority":0},{"item":"bread","max_amount":6,"stored_in_inventory":true}]},
                "minecraft:equipment":{"table":"loot_tables/x.json","slot_drop_chance":[{"slot":"slot.weapon.mainhand","drop_chance":1.0},{"slot":"slot.armor.head","drop_chance":0.5}]},
                "minecraft:behavior.pickup_items":{"priority":2,"max_dist":6,"goal_radius":1.5,"excluded_items":["stick"]},
                "minecraft:trade_table":{"display_name":"Tess","table":"trading/t.json","persist_trades":true}}"#,
        )
        .unwrap();
        let mut x = X::default();
        let props = |_: &str| None;
        for (k, v) in j.as_object().unwrap() {
            x.parse(k, v, &props);
        }
        let n = x.navx.unwrap();
        assert!(n.can_open_doors && n.avoid_sun && n.can_jump && n.can_walk && !n.can_swim);
        assert_eq!(n.avoid, &["minecraft:magma".to_string()][..]);
        assert_eq!(x.jump_strength, Some((0.4, 1.0)));
        assert_eq!(x.power_jump, Some(true));
        assert_eq!(x.inventory, Some((8, true)));
        let sh = x.shareables.as_ref().unwrap();
        assert_eq!(sh.find("minecraft:bread").map(|s| (s.max, s.stored)), Some((6, true)));
        assert_eq!(sh.find("minecraft:diamond_sword").map(|s| s.priority), Some(0));
        assert_eq!(x.drop_chance.as_deref(), Some(&[(0u8, 1.0f32), (2, 0.5)][..]));
        assert!(x.goals.iter().any(|g| matches!(&g.kind, GoalKind::Pickup { range, excluded, .. } if *range == 6.0 && excluded == &["minecraft:stick".to_string()])));
        let t = x.trade.as_ref().unwrap();
        assert_eq!((t.table.as_str(), t.name.as_str(), t.economy, t.persist), ("trading/t.json", "Tess", false, true));
    }

    /// movement.* の max_turn・spell_effects・annotation.open_door・equip_item・player の exhaustion_values/insomnia（Earth と BDS のバニラの形）
    #[test]
    fn parse_move_spell_player() {
        let j: J = serde_json::from_str(
            r#"{"minecraft:movement.amphibious":{"max_turn":30},
                "minecraft:spell_effects":{"add_effects":[{"effect":"raid_omen","duration":30,"display_on_screen_animation":true}],"remove_effects":"bad_omen"},
                "minecraft:annotation.open_door":{},
                "minecraft:equip_item":{"excluded_items":[{"item":"minecraft:banner:15"},{"tags":"q.any_tag('minecraft:horse_armor')"}],"can_wear_armor":false},
                "minecraft:exhaustion_values":{"heal":6,"jump":0.05,"sprint_jump":0.2,"mine":0.005,"attack":0.1,"damage":0.1,"walk":0,"sprint":0.1,"swim":0.01},
                "minecraft:insomnia":{"days_until_insomnia":3}}"#,
        )
        .unwrap();
        let mut x = X::default();
        let props = |_: &str| None;
        for (k, v) in j.as_object().unwrap() {
            assert!(x.parse(k, v, &props), "{k}");
        }
        assert_eq!(x.max_turn, Some(30.0));
        assert_eq!(x.spell, Some(SpellFx { add: vec![("raid_omen".into(), 600, 0)], remove: vec!["bad_omen".into()] }));
        assert_eq!(x.open_door, Some(true));
        assert_eq!(x.equip, Some((vec!["minecraft:banner".to_string()], false)));
        assert_eq!(x.exhaustion, Some(Exhaustion::default()));
        assert_eq!(x.insomnia, Some(3.0));
        let mut q = X::default();
        let j2: J = serde_json::from_str(
            r#"{"minecraft:raid_trigger":{"triggered_event":{"event":"minecraft:remove_raid_trigger","target":"self"}},
                "minecraft:group_size":{"radius":32,"filters":{"test":"is_family","value":"piglin"}},
                "minecraft:celebrate_hunt":{"celebration_targets":{"all_of":[{"test":"is_family","value":"hoglin"}]},"broadcast":true,"duration":10,"celebrate_sound":"celebrate","sound_interval":{"range_min":2.0,"range_max":5.0},"radius":16},
                "minecraft:game_event_movement_tracking":{"emit_flap":true}}"#,
        )
        .unwrap();
        for (k, v) in j2.as_object().unwrap() {
            assert!(q.parse(k, v, &props), "{k}");
        }
        assert_eq!(q.raid_trigger.as_ref().and_then(|t| t.event.as_deref()), Some("minecraft:remove_raid_trigger"));
        assert_eq!(q.group_size.as_ref().map(|g| g.0), Some(32.0));
        let c = q.celebrate.as_ref().unwrap();
        assert_eq!((c.duration, c.sound, c.interval, c.broadcast), (10.0, "celebrate", (2.0, 5.0), true));
        assert_eq!(q.move_track, Some((true, true, true)));
        // 値の無い movement.hover は既定（推測の 30）
        let mut y = X::default();
        y.parse("minecraft:movement.hover", &serde_json::json!({}), &props);
        assert_eq!(y.max_turn, Some(30.0));
        // 重ねる
        let mut z = X::default();
        z.parse("minecraft:movement.basic", &serde_json::json!({"max_turn": 180}), &props);
        y.overlay(&z);
        assert_eq!(y.max_turn, Some(180.0));
    }
}

/// rotate_rider_by が Molang の式のとき、プレイヤーが乗ったときの値（バニラのボート:
/// `query.has_any_family('blaze', …, 'player', …) ? -90 : 0`）。読めない式は None
fn rotate_for_player(e: &str) -> Option<f32> {
    if let Ok(x) = e.trim().parse::<f32>() {
        return Some(x);
    }
    let (fams, a, b) = rotate_by_family(e)?;
    Some(if fams.iter().any(|f| f == "player") { a } else { b })
}

/// rotate_rider_by の `query.has_any_family('a', 'b', …) ? x : y` を（仲間の名前・x・y）に。モブが乗ったときはその仲間で決める
fn rotate_by_family(e: &str) -> Option<(Vec<String>, f32, f32)> {
    let (cond, rest) = e.trim().split_once('?')?;
    let (a, b) = rest.split_once(':')?;
    let fams = cond.split_once("has_any_family(")?.1;
    let list = fams.split(')').next()?.split(',').map(|f| f.trim().trim_matches(|c| c == '\'' || c == '"').to_string()).filter(|f| !f.is_empty()).collect();
    let num = |x: &str| x.trim().trim_end_matches(';').trim().parse::<f32>().ok();
    Some((list, num(a)?, num(b)?))
}

#[cfg(test)]
mod rotate_tests {
    #[test]
    fn boat_rotate_rider_by() {
        let e = "query.has_any_family('blaze', 'creeper', 'player', 'zombie') ? -90 : 0";
        assert_eq!(super::rotate_for_player(e), Some(-90.0));
        assert_eq!(super::rotate_for_player("query.has_any_family('zombie') ? -90 : 0"), Some(0.0));
        assert_eq!(super::rotate_for_player("30"), Some(30.0));
        let (f, a, b) = super::rotate_by_family(e).unwrap();
        assert_eq!(f, ["blaze", "creeper", "player", "zombie"]);
        assert_eq!((a, b), (-90.0, 0.0));
    }
}
