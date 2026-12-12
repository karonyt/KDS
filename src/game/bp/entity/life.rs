//! 暮らしの振る舞い（behavior.*）の読み込み: 繁殖・食事・取引・村の仕事・物の受け渡しなど（12/12）。
//! 動かし方は mobs/custom_ai/life.rs。引数の名前と既定値は BDS 1.26.66 の entities/*.json と、書いていないものは BDS の既定。
//! goal_of から GoalKind::Life で入る（ほかの振る舞いと同じく優先の順に試す）。

use super::{b_or, ent_types, f_or, fl, item_name, range, strs, trig, EntType, Trig};
use crate::game::bp::filter::{self, PropLookup, F};
use serde_json::Value as J;

/// 暮らしの振る舞い
#[derive(Clone, Debug, PartialEq)]
pub enum Life {
    /// admire_item（手に持った物を眺める）
    Admire { sound: Option<&'static str>, interval: (f32, f32), on_start: Option<Trig>, on_stop: Option<Trig> },
    /// barter（眺め終わった物・渡された物を barter 部品の表と換える）
    Barter,
    /// celebrate・celebrate_survive（跳ねて鳴く・花火）
    Celebrate { sound: Option<&'static str>, duration: f32, jump: (f32, f32), sound_iv: (f32, f32), fireworks: Option<(f32, f32)>, on_end: Option<Trig> },
    Croak { duration: (f32, f32), interval: (f32, f32), filters: F },
    DrinkMilk { filters: F, cooldown: f32 },
    /// drink_potion の (ポーションの番号, 割合, filters)
    DrinkPotion { potions: Vec<(u32, f32, F)> },
    DropItemFor { types: Vec<EntType>, table: String, chance: f32, cooldown: f32, range: f32, time: (f32, f32), speed: f32, radius: f32, on_attempt: Option<Trig> },
    EatCarried { delay: f32 },
    EatMob { speed: f32, anim: f32, reach: f32, sound: Option<&'static str>, table: Option<String> },
    EquipItem,
    Fertilize { range: i32, height: i32, speed: f32, radius: f32, max_use: i32 },
    Treasure { range: f32, speed: f32, stop: f32 },
    /// go_and_give_items_to_noteblock・go_and_give_items_to_owner
    GiveItems { noteblock: bool, speed: f32, sound: Option<&'static str>, on_throw: Option<Trig> },
    StayNoteblock { speed: f32, start: f32, stop: f32 },
    Harvest { speed: f32, range: i32, height: i32 },
    InspectBookshelf { range: i32, height: i32, speed: f32, radius: f32 },
    Investigate { speed: f32, radius: f32 },
    LayEgg { egg: String, targets: Vec<String>, above: Vec<String>, range: i32, height: i32, radius: f32, speed: f32, secs: f32, on_lay: Option<Trig>, sound: Option<&'static str> },
    Nap { cd: (f32, f32), dist: f32, height: f32, filters: F, wake_except: F },
    OfferFlower { filters: F, chance: f32, area: [f32; 3] },
    PlaceBlock { blocks: Vec<(String, F)>, carried: bool, chance: f32, xz: i32, y: i32, griefing: bool, on_place: Option<Trig> },
    Play { speed: f32, chance: f32, follow: f32, friends: Vec<EntType>, range: i32 },
    PlayDead { duration: f32, below: f32, chance: f32, dmg: (f32, f32), causes: Vec<String>, regen: bool, filters: F },
    RaidGarden { blocks: Vec<String>, range: i32, height: i32, radius: f32, speed: f32, max_eat: i32, delay: f32 },
    ReceiveLove,
    ShareItems { types: Vec<EntType>, max_dist: f32, radius: f32, speed: f32 },
    Sleep { speed: f32, cooldown: f32 },
    Snacking { items: Vec<String>, cd: f32, cd_min: f32, stop: f32 },
    Sneeze { prob: f32, cooldown: f32, radius: f32, types: Vec<EntType>, drop: f32, table: Option<String>, prep_sound: Option<&'static str>, prep: f32, sound: Option<&'static str> },
    Sniff { duration: f32, radius: f32, h: f32, v: f32, cd: (f32, f32) },
    TakeFlower { filters: F, on_take: Option<Trig>, area: [f32; 3] },
    TradeInterest { radius: f32, time: f32, cd: f32 },
    TradeWithPlayer { filters: F },
    Transport { src: Vec<String>, dst: Vec<String>, range: (i32, i32), max: u32, cd: f32 },
    /// work・work_composter（仕事場へ行って働く）
    Work { composter: bool, active: u32, speed: f32, cooldown: u32, rain: bool, on_arrival: Option<Trig> },
}

fn snd(v: &J, k: &str) -> Option<&'static str> {
    v[k].as_str().filter(|s| !s.is_empty()).map(|s| &*Box::leak(s.to_string().into_boxed_str()))
}

fn flt(v: &J, k: &str, props: PropLookup) -> F {
    v.get(k).map(|f| filter::parse(f, props)).unwrap_or_default()
}

fn tr(v: &J, k: &str, props: PropLookup) -> Option<Trig> {
    match &v[k] {
        J::Array(a) => a.first().and_then(|x| trig(x, props)),
        x => trig(x, props),
    }
}

fn names(v: &J) -> Vec<String> {
    match v {
        J::Array(a) => a.iter().filter_map(|x| x.as_str().or_else(|| x["name"].as_str()).map(item_name)).collect(),
        _ => strs(v).iter().map(|s| item_name(s)).collect(),
    }
}

fn v3(v: &J, d: [f32; 3]) -> [f32; 3] {
    match v.as_array() {
        Some(a) if a.len() == 3 => [fl(&a[0]).unwrap_or(d[0]), fl(&a[1]).unwrap_or(d[1]), fl(&a[2]).unwrap_or(d[2])],
        _ => d,
    }
}

/// behavior.<name> を読む（暮らしのものでなければ None）
pub fn parse(name: &str, v: &J, props: PropLookup) -> Option<Life> {
    let speed = f_or(v, "speed_multiplier", 1.0);
    Some(match name {
        "admire_item" => Life::Admire {
            sound: snd(v, "admire_item_sound"),
            interval: v.get("sound_interval").and_then(range).unwrap_or((0.0, 0.0)),
            on_start: tr(v, "on_admire_item_start", props),
            on_stop: tr(v, "on_admire_item_stop", props),
        },
        "barter" => Life::Barter,
        "celebrate" | "celebrate_survive" => Life::Celebrate {
            sound: snd(v, "celebration_sound"),
            duration: f_or(v, "duration", 30.0),
            jump: v.get("jump_interval").and_then(range).unwrap_or((1.0, 3.5)),
            sound_iv: v.get("sound_interval").and_then(range).unwrap_or((2.0, 7.0)),
            fireworks: if name == "celebrate_survive" { Some(v.get("fireworks_interval").and_then(range).unwrap_or((10.0, 20.0))) } else { None },
            on_end: tr(v, "on_celebration_end_event", props),
        },
        "croak" => Life::Croak { duration: v.get("duration").and_then(range).unwrap_or((4.5, 4.5)), interval: v.get("interval").and_then(range).unwrap_or((10.0, 20.0)), filters: flt(v, "filters", props) },
        "drink_milk" => Life::DrinkMilk { filters: flt(v, "filters", props), cooldown: f_or(v, "cooldown_seconds", 5.0) },
        "drink_potion" => Life::DrinkPotion {
            potions: v["potions"].as_array().into_iter().flatten().filter_map(|p| Some((p["id"].as_u64()? as u32, f_or(p, "chance", 1.0), flt(p, "filters", props)))).collect(),
        },
        "drop_item_for" => Life::DropItemFor {
            types: ent_types(&v["entity_types"], props, f_or(v, "search_range", 5.0)),
            table: v["loot_table"].as_str().unwrap_or("").to_string(),
            chance: f_or(v, "drop_item_chance", 1.0),
            cooldown: f_or(v, "cooldown", 0.2),
            range: f_or(v, "search_range", 0.0).max(f_or(v, "offering_distance", 1.0)),
            time: v.get("time_of_day_range").and_then(range).unwrap_or((0.0, 1.0)),
            speed,
            radius: f_or(v, "goal_radius", 0.5),
            on_attempt: tr(v, "on_drop_attempt", props),
        },
        "eat_carried_item" => Life::EatCarried { delay: f_or(v, "delay_before_eating", 28.0) },
        "eat_mob" => Life::EatMob {
            speed: f_or(v, "run_speed", 1.0),
            anim: f_or(v, "eat_animation_time", 1.0),
            reach: f_or(v, "reach_mob_distance", 1.0),
            sound: snd(v, "eat_mob_sound"),
            table: v["loot_table"].as_str().map(String::from),
        },
        "equip_item" => Life::EquipItem,
        "fertilize_farm_block" => Life::Fertilize {
            range: (f_or(v, "search_range", 8.0) as i32).clamp(1, 16),
            height: (f_or(v, "search_height", 1.0) as i32).clamp(0, 4),
            speed: f_or(v, "speed_multiplier", 0.5),
            radius: f_or(v, "goal_radius", 1.5),
            max_use: v["max_fertilizer_usage"].as_i64().unwrap_or(1) as i32,
        },
        "find_underwater_treasure" => Life::Treasure { range: f_or(v, "search_range", 0.0), speed, stop: f_or(v, "stop_distance", 50.0) },
        "go_and_give_items_to_noteblock" | "go_and_give_items_to_owner" => Life::GiveItems {
            noteblock: name == "go_and_give_items_to_noteblock",
            speed: f_or(v, "run_speed", 1.0),
            sound: snd(v, "throw_sound"),
            on_throw: tr(v, "on_item_throw", props),
        },
        "stay_near_noteblock" => Life::StayNoteblock { speed: f_or(v, "speed", 1.0), start: f_or(v, "start_distance", 10.0), stop: f_or(v, "stop_distance", 2.0) },
        "harvest_farm_block" => Life::Harvest { speed: f_or(v, "speed_multiplier", 0.5), range: 9, height: 1 },
        "inspect_bookshelf" => Life::InspectBookshelf {
            range: (f_or(v, "search_range", 10.0) as i32).clamp(1, 16),
            height: (f_or(v, "search_height", 1.0) as i32).clamp(0, 4),
            speed,
            radius: f_or(v, "goal_radius", 0.5),
        },
        "investigate_suspicious_location" => Life::Investigate { speed, radius: f_or(v, "goal_radius", 1.5) },
        "lay_egg" => Life::LayEgg {
            egg: item_name(v["egg_type"].as_str().unwrap_or("minecraft:turtle_egg")),
            targets: names(&v["target_blocks"]),
            above: strs(&v["target_materials_above_block"]),
            range: (f_or(v, "search_range", 0.0) as i32).clamp(1, 16),
            height: (f_or(v, "search_height", 1.0) as i32).clamp(0, 4),
            radius: f_or(v, "goal_radius", 0.5),
            speed,
            secs: f_or(v, "lay_seconds", 10.0),
            on_lay: tr(v, "on_lay", props),
            sound: snd(v, "lay_egg_sound").or(Some("lay_egg")),
        },
        "nap" => Life::Nap {
            cd: (f_or(v, "cooldown_min", 0.0), f_or(v, "cooldown_max", 0.0)),
            dist: f_or(v, "mob_detect_dist", 6.0),
            height: f_or(v, "mob_detect_height", 6.0),
            filters: flt(v, "can_nap_filters", props),
            wake_except: flt(v, "wake_mob_exceptions", props),
        },
        "offer_flower" => Life::OfferFlower { filters: flt(v, "filters", props), chance: f_or(v, "chance_to_start", 0.00133), area: v3(&v["search_area"], [6.0, 2.0, 6.0]) },
        "place_block" => Life::PlaceBlock {
            blocks: v["randomly_placeable_blocks"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|b| {
                    let n = b["block"].as_str().or_else(|| b["block"]["name"].as_str())?;
                    Some((item_name(n), b.get("filter").or_else(|| b.get("filters")).map(|f| filter::parse(f, props)).unwrap_or_default()))
                })
                .collect(),
            carried: v.get("placeable_carried_blocks").is_some() || v.get("randomly_placeable_blocks").is_none(),
            chance: fl(&v["chance"]).unwrap_or(1.0),
            xz: v["xz_range"].as_array().and_then(|a| a.last()).and_then(|x| x.as_i64()).or_else(|| v["xz_range"].as_i64()).unwrap_or(1) as i32,
            y: v["y_range"].as_array().and_then(|a| a.last()).and_then(|x| x.as_i64()).or_else(|| v["y_range"].as_i64()).unwrap_or(1) as i32,
            griefing: b_or(v, "affected_by_griefing_rule", true),
            on_place: tr(v, "on_place", props),
        },
        "play" => Life::Play {
            speed,
            chance: f_or(v, "chance_to_start", 0.0),
            follow: f_or(v, "follow_distance", 2.0),
            friends: ent_types(&v["friend_types"], props, 16.0),
            range: v["random_pos_search_range"].as_i64().unwrap_or(16) as i32,
        },
        "play_dead" => Life::PlayDead {
            duration: f_or(v, "duration", 1.0),
            below: f_or(v, "force_below_health", 0.0),
            chance: f_or(v, "random_start_chance", 1.0),
            dmg: v.get("random_damage_range").and_then(range).unwrap_or((1.0, 1.0)),
            causes: strs(&v["damage_sources"]),
            regen: b_or(v, "apply_regeneration", true),
            filters: flt(v, "filters", props),
        },
        "raid_garden" => Life::RaidGarden {
            blocks: names(&v["blocks"]),
            range: (f_or(v, "search_range", 0.0) as i32).clamp(1, 16),
            height: (f_or(v, "search_height", 0.0) as i32).clamp(0, 4),
            radius: f_or(v, "goal_radius", 0.5),
            speed,
            max_eat: v["max_to_eat"].as_i64().unwrap_or(6) as i32,
            delay: f_or(v, "initial_eat_delay", 0.0),
        },
        "receive_love" => Life::ReceiveLove,
        "share_items" => Life::ShareItems { types: ent_types(&v["entity_types"], props, f_or(v, "max_dist", 0.0)), max_dist: f_or(v, "max_dist", 0.0), radius: f_or(v, "goal_radius", 0.5), speed },
        "sleep" => Life::Sleep { speed, cooldown: f_or(v, "timeout_cooldown", 8.0) },
        "snacking" => Life::Snacking {
            items: v["items"].as_array().into_iter().flatten().filter_map(|x| x["name"].as_str().or_else(|| x.as_str()).map(item_name)).collect(),
            cd: f_or(v, "snacking_cooldown", 7.5),
            cd_min: f_or(v, "snacking_cooldown_min", 0.5),
            stop: f_or(v, "snacking_stop_chance", 0.0017),
        },
        "sneeze" => Life::Sneeze {
            prob: f_or(v, "probability", 0.02),
            cooldown: f_or(v, "cooldown_time", 0.0),
            radius: f_or(v, "within_radius", 0.0),
            types: ent_types(&v["entity_types"], props, f_or(v, "within_radius", 0.0)),
            drop: f_or(v, "drop_item_chance", 1.0),
            table: v["loot_table"].as_str().map(String::from),
            prep_sound: snd(v, "prepare_sound"),
            prep: f_or(v, "prepare_time", 1.0),
            sound: snd(v, "sound"),
        },
        "sniff" => Life::Sniff {
            duration: f_or(v, "duration", 1.0),
            radius: f_or(v, "sniffing_radius", 5.0),
            h: f_or(v, "suspicion_radius_horizontal", 3.0),
            v: f_or(v, "suspicion_radius_vertical", 3.0),
            cd: v.get("cooldown_range").and_then(range).unwrap_or((3.0, 10.0)),
        },
        "take_flower" => Life::TakeFlower { filters: flt(v, "filters", props), on_take: tr(v, "on_take_flower", props), area: v3(&v["search_area"], [6.0, 2.0, 6.0]) },
        "trade_interest" => Life::TradeInterest { radius: f_or(v, "within_radius", 0.0), time: f_or(v, "interest_time", 45.0), cd: f_or(v, "cooldown", 2.0) },
        "trade_with_player" => Life::TradeWithPlayer { filters: flt(v, "filters", props) },
        "transport_items" => Life::Transport {
            src: names(&v["source_container_types"]),
            dst: names(&v["destination_container_types"]),
            range: v["search_distance"].as_array().map(|a| (a.first().and_then(|x| x.as_i64()).unwrap_or(32) as i32, a.get(1).and_then(|x| x.as_i64()).unwrap_or(8) as i32)).unwrap_or((32, 8)),
            max: v["max_stack_size"].as_u64().unwrap_or(16) as u32,
            cd: f_or(v, "idle_cooldown", 7.0),
        },
        "work" | "work_composter" => Life::Work {
            composter: name == "work_composter",
            active: v["active_time"].as_u64().unwrap_or(0) as u32,
            speed: f_or(v, "speed_multiplier", 0.5),
            cooldown: v["goal_cooldown"].as_u64().unwrap_or(0) as u32,
            rain: b_or(v, "can_work_in_rain", false),
            on_arrival: tr(v, "on_arrival", props),
        },
        _ => return None,
    })
}

/// admire_item・barter の部品（behavior ではない方）
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Comps {
    /// admire_item の (秒, 殴られてから待つ秒)
    pub admire: Option<(f32, f32)>,
    /// barter の (表, 殴られてから待つ秒)
    pub barter: Option<(String, f32)>,
}

impl Comps {
    pub fn overlay(&mut self, o: &Comps) {
        if o.admire.is_some() {
            self.admire = o.admire;
        }
        if o.barter.is_some() {
            self.barter = o.barter.clone();
        }
    }
    /// 部品を読む（読んだら true）
    pub fn parse(&mut self, k: &str, v: &J) -> bool {
        match k {
            "admire_item" => self.admire = Some((f_or(v, "duration", 10.0), f_or(v, "cooldown_after_being_attacked", 0.0))),
            "barter" => self.barter = Some((v["barter_table"].as_str().unwrap_or("").to_string(), f_or(v, "cooldown_after_being_attacked", 0.0))),
            // 印だけ（has_component で見る。lay_egg は is_pregnant を見る）・行商人の数の管理（more2.rs の湧きが自分で数える）
            "is_pregnant" | "managed_wandering_trader" => {}
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::super::{GoalKind, X};
    use super::Life;

    /// バニラの定義のとおりの引数で読める
    #[test]
    fn parse_life_goals() {
        let props = |_: &str| None;
        let mut x = X::default();
        let j: serde_json::Value = serde_json::from_str(
            r#"{"minecraft:behavior.admire_item":{"priority":2,"admire_item_sound":"admire","sound_interval":{"min":8.0,"max":8.0},"on_admire_item_start":{"event":"a","target":"self"}},
                "minecraft:behavior.celebrate":{"celebration_sound":"celebrate","duration":30,"jump_interval":{"max":3.5,"min":1},"priority":5},
                "minecraft:behavior.lay_egg":{"egg_type":"minecraft:frog_spawn","target_blocks":["minecraft:water"],"target_materials_above_block":["air"],"search_range":10,"lay_seconds":2},
                "minecraft:behavior.work_composter":{"active_time":250,"goal_cooldown":200,"on_arrival":{"event":"minecraft:resupply_trades","target":"self"}},
                "minecraft:barter":{"barter_table":"loot_tables/entities/piglin_barter.json","cooldown_after_being_attacked":20},
                "minecraft:admire_item":{"duration":8},"minecraft:is_pregnant":{}}"#,
        )
        .unwrap();
        for (k, v) in j.as_object().unwrap() {
            assert!(x.parse(k, v, &props), "{k}");
        }
        let life: Vec<&Life> = x.goals.iter().filter_map(|g| if let GoalKind::Life(l) = &g.kind { Some(l) } else { None }).collect();
        assert_eq!(life.len(), 4);
        assert!(life.iter().any(|l| matches!(l, Life::Admire { sound: Some("admire"), interval: (8.0, 8.0), on_start: Some(_), .. })));
        assert!(life.iter().any(|l| matches!(l, Life::Celebrate { jump: (1.0, 3.5), fireworks: None, .. })));
        assert!(life.iter().any(|l| matches!(l, Life::LayEgg { egg, range: 10, .. } if egg == "minecraft:frog_spawn")));
        assert!(life.iter().any(|l| matches!(l, Life::Work { composter: true, active: 250, cooldown: 200, on_arrival: Some(_), .. })));
        assert_eq!(x.life.admire, Some((8.0, 0.0)));
        assert_eq!(x.life.barter.as_ref().map(|b| b.1), Some(20.0));
    }
}
