//! 行動パックの filters（エンティティ・出来事・湧き方・センサーで使う条件）。起動時に JSON を木（F）にし、毎 tick は木をたどるだけ。
//!
//! - 形: {"test", "subject", "operator", "domain", "value"}・配列（all_of と同じ）・all_of・any_of・none_of。
//! - subject: self（既定）・other・player・target・parent・baby・damager・block・item。
//! - operator: == != < <= > >=（equals・not・<> の書き方も）。value の既定は true。
//! - test の答えは呼ぶ側（FEnv）が出す。ここでは名前を T に直し、値を前もって型にしておく（文字列は Sym）。
//!   知らない test は false（読み込みのときに 1 度だけ出す）。

use super::molang::{sym, Sym};
use serde_json::Value as J;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Subj {
    Me,
    Other,
    Player,
    Target,
    Parent,
    Baby,
    Damager,
    Block,
    Item,
}

pub fn subj_of(s: &str) -> Subj {
    match s {
        "other" => Subj::Other,
        "player" => Subj::Player,
        "target" => Subj::Target,
        "parent" => Subj::Parent,
        "baby" => Subj::Baby,
        "damager" => Subj::Damager,
        "block" => Subj::Block,
        "item" => Subj::Item,
        _ => Subj::Me,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Val {
    B(bool),
    N(f32),
    S(Sym),
}

impl Val {
    pub fn n(self) -> f32 {
        match self {
            Val::B(b) => b as i32 as f32,
            Val::N(x) => x,
            Val::S(_) => 0.0,
        }
    }
    pub fn s(self) -> Sym {
        match self {
            Val::S(s) => s,
            _ => Sym(0),
        }
    }
    pub fn b(self) -> bool {
        match self {
            Val::B(b) => b,
            Val::N(x) => x != 0.0,
            Val::S(s) => s.0 != 0,
        }
    }
}

/// test の種類（minecraft の名前の順ではなく、似たものをまとめた）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum T {
    // 持っているか（value は名前）
    IsFamily,
    HasComponent,
    HasTag,
    HasEquipment,
    HasEquipmentTag,
    HasMobEffect,
    HasAbility,
    HasDamage,
    HasProperty,
    HasBiomeTag,
    IsBiome,
    IsBlock,
    IsVariant,
    IsMarkVariant,
    IsSkinId,
    IsColor,
    IsDifficulty,
    IsGameRule,
    Weather,
    WeatherAtPosition,
    IsTemperatureType,
    InBlock,
    IsControllingPassengerFamily,
    IsVehicleFamily,
    IsRidingSelf,
    IsLeashedTo,
    Trusts,
    IsOwner,
    IsTarget,
    HasSilkTouch,
    ActorHasItemWithEnchantmentInSlot,
    HasDamagedEquipment,
    HasSameEquipmentInSlotAs,
    // 真偽
    IsDaytime,
    IsUnderwater,
    InWater,
    InWaterOrRain,
    InContactWithWater,
    InLava,
    OnGround,
    OnFire,
    OnHotBlock,
    OnLadder,
    TakingFireDamage,
    IsUnderground,
    IsSnowCovered,
    InNether,
    InOverworld,
    InEnd,
    IsBaby,
    IsTamed,
    IsSitting,
    IsSleeping,
    IsSneaking,
    IsSneakHeld,
    IsSprinting,
    IsMoving,
    IsRiding,
    IsLeashed,
    IsPersistent,
    IsPanicking,
    IsAvoidingMobs,
    IsClimbing,
    IsNavigating,
    IsMissingHealth,
    IsRaider,
    InCaravan,
    IsInVillage,
    HasNametag,
    HasTarget,
    HasRangedWeapon,
    HasContainerOpen,
    HasTradeSupply,
    AllSlotsEmpty,
    AnySlotEmpty,
    IsVisible,
    IsWaterlogged,
    IsAltitudeOk,
    IsJumpGoalActive,
    IsAngry,
    WasLastHurtBy,
    IsBoundToCreakingHeart,
    // 数
    RiderCount,
    DistanceToNearestPlayer,
    TargetDistance,
    OwnerDistance,
    HomeDistance,
    ActorHealth,
    IsAltitude,
    IsBrightness,
    LightLevel,
    IsTemperatureValue,
    HourlyClockTime,
    ClockTime,
    MoonPhase,
    MoonIntensity,
    RandomChance,
    YRotation,
    InactivityTimer,
    RedstoneStrength,
    IsBlockProperty,
    // property（domain が名前）
    BoolProperty,
    IntProperty,
    FloatProperty,
    EnumProperty,
    Unknown,
}

fn t_of(s: &str) -> T {
    use T::*;
    match s {
        "is_family" => IsFamily,
        "has_component" => HasComponent,
        "has_tag" => HasTag,
        "has_equipment" => HasEquipment,
        "has_equipment_tag" => HasEquipmentTag,
        "has_mob_effect" => HasMobEffect,
        "has_ability" => HasAbility,
        "has_damage" => HasDamage,
        "has_property" => HasProperty,
        "has_biome_tag" => HasBiomeTag,
        "is_biome" => IsBiome,
        "is_block" => IsBlock,
        "is_variant" => IsVariant,
        "is_mark_variant" => IsMarkVariant,
        "is_skin_id" => IsSkinId,
        "is_color" => IsColor,
        "is_difficulty" => IsDifficulty,
        "is_game_rule" => IsGameRule,
        "weather" => Weather,
        "weather_at_position" => WeatherAtPosition,
        "is_temperature_type" => IsTemperatureType,
        "in_block" => InBlock,
        "is_controlling_passenger_family" => IsControllingPassengerFamily,
        "is_vehicle_family" => IsVehicleFamily,
        "is_riding_self" => IsRidingSelf,
        "is_leashed_to" => IsLeashedTo,
        "trusts" => Trusts,
        "is_owner" => IsOwner,
        "is_target" => IsTarget,
        "has_silk_touch" => HasSilkTouch,
        "actor_has_item_with_enchantment_in_slot" => ActorHasItemWithEnchantmentInSlot,
        "has_same_equipment_in_slot_as" => HasSameEquipmentInSlotAs,
        "is_daytime" => IsDaytime,
        "is_underwater" => IsUnderwater,
        "in_water" => InWater,
        "in_water_or_rain" => InWaterOrRain,
        "in_contact_with_water" => InContactWithWater,
        "in_lava" => InLava,
        "on_ground" => OnGround,
        "on_fire" => OnFire,
        "on_hot_block" => OnHotBlock,
        "on_ladder" => OnLadder,
        "taking_fire_damage" => TakingFireDamage,
        "is_underground" => IsUnderground,
        "is_snow_covered" => IsSnowCovered,
        "in_nether" => InNether,
        "in_overworld" => InOverworld,
        "in_end" => InEnd,
        "is_baby" => IsBaby,
        "is_tamed" => IsTamed,
        "is_sitting" => IsSitting,
        "is_sleeping" => IsSleeping,
        "is_sneaking" => IsSneaking,
        "is_sneak_held" => IsSneakHeld,
        "is_sprinting" => IsSprinting,
        "is_moving" => IsMoving,
        "is_riding" => IsRiding,
        "is_leashed" => IsLeashed,
        "is_persistent" => IsPersistent,
        "is_panicking" => IsPanicking,
        "is_avoiding_mobs" => IsAvoidingMobs,
        "is_climbing" => IsClimbing,
        "is_navigating" => IsNavigating,
        "is_missing_health" => IsMissingHealth,
        "is_raider" => IsRaider,
        "in_caravan" => InCaravan,
        "is_in_village" => IsInVillage,
        "has_nametag" => HasNametag,
        "has_target" => HasTarget,
        "has_ranged_weapon" => HasRangedWeapon,
        "has_container_open" => HasContainerOpen,
        "has_trade_supply" => HasTradeSupply,
        "all_slots_empty" => AllSlotsEmpty,
        "any_slot_empty" => AnySlotEmpty,
        "is_visible" => IsVisible,
        "is_waterlogged" => IsWaterlogged,
        "is_angry" => IsAngry,
        "is_jump_goal_active" => IsJumpGoalActive,
        "rider_count" => RiderCount,
        "distance_to_nearest_player" => DistanceToNearestPlayer,
        "target_distance" => TargetDistance,
        "owner_distance" => OwnerDistance,
        "home_distance" => HomeDistance,
        "was_last_hurt_by" => WasLastHurtBy,
        "is_bound_to_creaking_heart" => IsBoundToCreakingHeart,
        "has_damaged_equipment" => HasDamagedEquipment,
        "actor_health" => ActorHealth,
        "is_altitude" => IsAltitude,
        "is_brightness" => IsBrightness,
        "light_level" => LightLevel,
        "is_temperature_value" => IsTemperatureValue,
        "hourly_clock_time" => HourlyClockTime,
        "clock_time" => ClockTime,
        "moon_phase" => MoonPhase,
        "moon_intensity" => MoonIntensity,
        "random_chance" => RandomChance,
        "y_rotation" => YRotation,
        "inactivity_timer" => InactivityTimer,
        "redstone_strength_at_position" => RedstoneStrength,
        "is_block_property" | "is_block_state" => IsBlockProperty,
        "bool_property" => BoolProperty,
        "int_property" => IntProperty,
        "float_property" => FloatProperty,
        "enum_property" => EnumProperty,
        _ => Unknown,
    }
}

impl T {
    /// 「持っているか」の test（答えは真偽。value は名前）
    pub fn is_member(self) -> bool {
        (self as u32) <= (T::HasSameEquipmentInSlotAs as u32)
    }
    /// 数を比べる test
    pub fn is_number(self) -> bool {
        (self as u32) >= (T::RiderCount as u32) && (self as u32) <= (T::IsBlockProperty as u32)
    }
}

/// 1 つの test
#[derive(Clone, Debug, PartialEq)]
pub struct Test {
    pub t: T,
    pub subj: Subj,
    pub op: Op,
    /// domain（has_equipment の hand・property の名前・has_damage など）
    pub domain: Sym,
    pub val: Val,
    /// property の番号（BoolProperty など。読み込みのときに引ける場合）
    pub prop: Option<u16>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub enum F {
    #[default]
    True,
    False,
    T(Box<Test>),
    All(Box<[F]>),
    Any(Box<[F]>),
    NoneOf(Box<[F]>),
}

/// test の答えを出すもの（モブ・湧き方・ブロック）
pub trait FEnv {
    /// 対象がいなければ None（その test は false）。
    /// 持っている系は Val::B（持っているか）。数の系は Val::N（今の値）。真偽の系は Val::B。property は今の値。
    fn get(&mut self, t: &Test) -> Option<Val>;
}

fn cmp(a: Val, op: Op, b: Val) -> bool {
    match (a, b) {
        (Val::S(x), Val::S(y)) => match op {
            Op::Ne => x != y,
            _ => x == y,
        },
        _ => {
            let (x, y) = (a.n(), b.n());
            match op {
                Op::Eq => (x - y).abs() < 1e-6,
                Op::Ne => (x - y).abs() >= 1e-6,
                Op::Lt => x < y,
                Op::Le => x <= y,
                Op::Gt => x > y,
                Op::Ge => x >= y,
            }
        }
    }
}

impl F {
    /// other が持っていなければならない family（どれか 1 つ）。決まらなければ None。
    /// 相手を探すときに、filters を評価する前に軽く絞るのに使う（is_family の == だけを見る）
    pub fn other_families(&self) -> Option<Vec<Sym>> {
        match self {
            F::T(t) if t.t == T::IsFamily && t.subj == Subj::Other && t.op == Op::Eq => Some(vec![t.val.s()]),
            F::All(v) => v.iter().find_map(|f| f.other_families()),
            F::Any(v) if !v.is_empty() => {
                let mut out = vec![];
                for f in v.iter() {
                    out.extend(f.other_families()?);
                }
                Some(out)
            }
            _ => None,
        }
    }

    pub fn is_true(&self) -> bool {
        matches!(self, F::True)
    }

    pub fn eval(&self, env: &mut dyn FEnv) -> bool {
        match self {
            F::True => true,
            F::False => false,
            F::All(v) => v.iter().all(|x| x.eval(env)),
            F::Any(v) => v.iter().any(|x| x.eval(env)),
            F::NoneOf(v) => !v.iter().any(|x| x.eval(env)),
            F::T(t) => {
                let Some(have) = env.get(t) else { return false };
                if t.t.is_member() {
                    // 持っているか: (持っている == true) を op で
                    return cmp(have, t.op, Val::B(true));
                }
                cmp(have, t.op, t.val)
            }
        }
    }

    /// 木の中の test を全部（読み込み後の見張り・試験用）
    pub fn tests(&self, out: &mut Vec<Test>) {
        match self {
            F::T(t) => out.push((**t).clone()),
            F::All(v) | F::Any(v) | F::NoneOf(v) => v.iter().for_each(|x| x.tests(out)),
            _ => {}
        }
    }

    /// その subject の test があるか（other がいなくても評価できるか見る）
    pub fn uses(&self, s: Subj) -> bool {
        match self {
            F::T(t) => t.subj == s,
            F::All(v) | F::Any(v) | F::NoneOf(v) => v.iter().any(|x| x.uses(s)),
            _ => false,
        }
    }
}

fn op_of(s: &str) -> Op {
    match s {
        "!=" | "<>" | "not" => Op::Ne,
        "<" => Op::Lt,
        "<=" => Op::Le,
        ">" => Op::Gt,
        ">=" => Op::Ge,
        _ => Op::Eq,
    }
}

/// property の名前 → (番号, enum の値の一覧)
pub type PropLookup<'a> = &'a dyn Fn(&str) -> Option<(u16, Option<Vec<String>>)>;

fn unknown_once(name: &str) {
    static SEEN: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let mut g = SEEN.lock().unwrap();
    if !g.iter().any(|x| x == name) {
        g.push(name.to_string());
        eprintln!("filters: 知らない test（false にする）: {name}");
    }
}

/// JSON → 木
pub fn parse(v: &J, props: PropLookup) -> F {
    match v {
        J::Array(a) => simplify(F::All(a.iter().map(|x| parse(x, props)).collect())),
        J::Object(o) => {
            if let Some(x) = o.get("all_of") {
                return simplify(F::All(list(x).iter().map(|y| parse(y, props)).collect()));
            }
            if let Some(x) = o.get("any_of") {
                return simplify(F::Any(list(x).iter().map(|y| parse(y, props)).collect()));
            }
            if let Some(x) = o.get("none_of") {
                return F::NoneOf(list(x).iter().map(|y| parse(y, props)).collect());
            }
            let Some(name) = o.get("test").and_then(|x| x.as_str()) else { return F::True };
            let t = t_of(name);
            if t == T::Unknown {
                unknown_once(name);
                return F::False;
            }
            let subj = subj_of(o.get("subject").and_then(|x| x.as_str()).unwrap_or("self"));
            let op = op_of(o.get("operator").and_then(|x| x.as_str()).unwrap_or("=="));
            let dom = o.get("domain").and_then(|x| x.as_str()).unwrap_or("");
            let raw = o.get("value");
            let mut prop = None;
            let val = match t {
                T::BoolProperty | T::IntProperty | T::FloatProperty | T::EnumProperty | T::HasProperty => {
                    let (i, vals) = props(dom).map(|(i, v)| (Some(i), v)).unwrap_or((None, None));
                    prop = i;
                    match (t, raw) {
                        (T::EnumProperty, Some(J::String(s))) => match vals.as_ref().and_then(|v| v.iter().position(|x| x == s)) {
                            Some(k) => Val::N(k as f32),
                            None => Val::N(-1.0),
                        },
                        (T::HasProperty, Some(J::String(s))) => {
                            prop = props(s).map(|x| x.0);
                            Val::S(sym(s))
                        }
                        (_, Some(J::Bool(b))) => Val::B(*b),
                        (_, Some(J::Number(n))) => Val::N(n.as_f64().unwrap_or(0.0) as f32),
                        (_, None) => Val::B(true),
                        _ => Val::B(true),
                    }
                }
                _ => match raw {
                    None => Val::B(true),
                    Some(J::Bool(b)) => Val::B(*b),
                    Some(J::Number(n)) => Val::N(n.as_f64().unwrap_or(0.0) as f32),
                    Some(J::String(s)) => {
                        let s = s.as_str();
                        // 難しさ・天気・時刻などの名前は数に直さず Sym のまま（答える側が比べる）
                        if t.is_number() {
                            s.parse::<f32>().map(Val::N).unwrap_or(Val::S(sym(s)))
                        } else {
                            // 部品の名前は minecraft: つきにそろえる
                            if t == T::HasComponent && !s.contains(':') {
                                Val::S(sym(&format!("minecraft:{s}")))
                            } else {
                                Val::S(sym(s))
                            }
                        }
                    }
                    _ => Val::B(true),
                },
            };
            F::T(Box::new(Test { t, subj, op, domain: sym(dom), val, prop }))
        }
        _ => F::True,
    }
}

fn list(x: &J) -> Vec<J> {
    match x {
        J::Array(a) => a.clone(),
        J::Object(_) => vec![x.clone()],
        _ => vec![],
    }
}

fn simplify(f: F) -> F {
    match f {
        F::All(v) if v.is_empty() => F::True,
        F::All(v) if v.len() == 1 => v.into_vec().into_iter().next().unwrap(),
        F::Any(v) if v.len() == 1 => v.into_vec().into_iter().next().unwrap(),
        x => x,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct E;
    impl FEnv for E {
        fn get(&mut self, t: &Test) -> Option<Val> {
            match (t.t, t.subj) {
                (T::IsFamily, Subj::Other) => Some(Val::B(t.val.s() == sym("player"))),
                (T::IsFamily, Subj::Me) => Some(Val::B(t.val.s() == sym("monster"))),
                (T::DistanceToNearestPlayer, _) => Some(Val::N(5.0)),
                (T::BoolProperty, _) => Some(Val::B(t.prop == Some(1))),
                (T::EnumProperty, _) => Some(Val::N(1.0)),
                (T::IsDaytime, _) => Some(Val::B(false)),
                (_, Subj::Target) => None,
                _ => Some(Val::B(false)),
            }
        }
    }

    fn f(s: &str) -> bool {
        let j: J = serde_json::from_str(s).unwrap();
        let props = |n: &str| match n {
            "a:x" => Some((1u16, None)),
            "a:e" => Some((2u16, Some(vec!["p".to_string(), "q".to_string()]))),
            _ => None,
        };
        parse(&j, &props).eval(&mut E)
    }

    #[test]
    fn filters() {
        assert!(f(r#"{"test":"is_family","subject":"other","value":"player"}"#));
        assert!(!f(r#"{"test":"is_family","subject":"other","operator":"!=","value":"player"}"#));
        assert!(f(r#"{"all_of":[{"test":"is_family","value":"monster"},{"test":"distance_to_nearest_player","operator":"<","value":6}]}"#));
        assert!(!f(r#"{"all_of":[{"test":"is_family","value":"monster"},{"test":"distance_to_nearest_player","operator":">","value":6}]}"#));
        assert!(f(r#"{"any_of":[{"test":"is_daytime"},{"test":"bool_property","domain":"a:x"}]}"#));
        assert!(f(r#"{"none_of":[{"test":"is_daytime"}]}"#));
        assert!(f(r#"{"test":"is_daytime","value":false}"#));
        assert!(f(r#"{"test":"enum_property","domain":"a:e","value":"q"}"#));
        assert!(!f(r#"{"test":"enum_property","domain":"a:e","value":"p"}"#));
        // target がいない → false
        assert!(!f(r#"{"test":"is_family","subject":"target","value":"player"}"#));
        assert!(!f(r#"{"test":"no_such_test_xyz"}"#));
        assert!(f(r#"[]"#));
    }
}
