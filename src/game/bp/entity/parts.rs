//! 12/13 まで READ_ONLY（名前を読むだけ）だったモブの部品の読み込み。動かし方は mobs/custom_ai/parts.rs と、
//! それぞれの場所（mod.rs の metadata・吹き飛び・落ちる傷、push.rs、path.rs、door_break.rs、brittle.rs、raid.rs、ride.rs など）。
//!
//! 値の名前と既定値はバニラ 1.26.66 の行動パック（data/vanilla/1.26.66/bp/entities）の書き方から。
//! 送る印（flag）の番号は gophertunnel 1.26.70 の entity_metadata.go（EntityDataFlag*）と、BDS 1.26.70.3 で撮った AddActor から。

use super::{b_or, f_or, fl, item_name, strs, trig, Trig};
use crate::game::bp::filter::{self, PropLookup, F};
use serde_json::Value as J;

/// apply_knockback_rules の 1 組（このモブが殴った相手の飛び方）
#[derive(Clone, Debug, PartialEq)]
pub struct Knock {
    pub filter: F,
    pub h: f32,
    pub v: f32,
    pub cap: f32,
    /// check_if_target_is_immersed_in_water（相手が水に浸かっている時だけ）
    pub in_water: bool,
}

/// flocking（群れ）
#[derive(Clone, Debug, PartialEq)]
pub struct Flock {
    pub in_water: bool,
    pub match_variants: bool,
    pub low: u32,
    pub high: u32,
    pub goal_w: f32,
    pub loner: f32,
    pub radius: f32,
    pub breach: f32,
    pub sep_w: f32,
    pub sep_t: f32,
    pub coh_w: f32,
    pub coh_t: f32,
    pub inner_t: f32,
    pub min_h: f32,
    pub max_h: f32,
    pub block_d: f32,
    pub block_w: f32,
    pub center: bool,
}

/// trail（通った所にブロックを置く）
#[derive(Clone, Debug, PartialEq)]
pub struct Trail {
    pub block: String,
    pub offset: [i32; 3],
    /// shape circle の extent（半径。無ければ 1 マス）
    pub extent: i32,
    pub only_on_change: bool,
    pub filter: F,
    pub spawn_filter: F,
    /// placement_conditions の (y_offset, 置いてよいブロックの名前, liquid_depth 0 だけか)
    pub conds: Vec<(i32, Vec<String>, bool)>,
}

/// preferred_path（道を探すときのブロックごとの重さ）
#[derive(Clone, Debug, PartialEq)]
pub struct PrefPath {
    pub default_cost: f32,
    pub jump_cost: f32,
    pub max_fall: i32,
    pub blocks: Vec<(Vec<String>, f32)>,
}

/// 12/13 に動かした部品（全部 Option = このかたまりには無い）
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Parts {
    pub hidden_invisible: Option<bool>,
    pub renders_invisible: Option<bool>,
    pub push_through: Option<f32>,
    pub body_blocked: Option<bool>,
    pub body_axis: Option<bool>,
    pub body_follows_head: Option<bool>,
    pub move_sound_offset: Option<f32>,
    pub legacy_friction: Option<bool>,
    pub uniform_air_drag: Option<bool>,
    /// variable_max_auto_step の (base, controlled, jump_prevented)
    pub auto_step: Option<(f32, f32, f32)>,
    pub spawn_egg: Option<bool>,
    /// annotation.break_door の (tick, いちばん低い難しさ)
    pub break_door: Option<(u32, u8)>,
    pub pref_path: Option<PrefPath>,
    pub knock: Option<Vec<Knock>>,
    pub slow_immune: Option<Vec<String>>,
    pub dim_bound: Option<bool>,
    pub trail: Option<Trail>,
    pub item_hopper: Option<bool>,
    pub flock: Option<Flock>,
    pub join_raid: Option<bool>,
    pub out_of_control: Option<bool>,
    /// free_camera_controlled の (strafe, backwards)
    pub free_cam: Option<(f32, f32)>,
    pub mount_breathing: Option<bool>,
    pub rot_locked: Option<bool>,
    pub suspect: Option<bool>,
    /// sittable の (sit_event, stand_event)
    pub sittable: Option<(Option<Trig>, Option<Trig>)>,
    pub hide: Option<bool>,
    /// grows_crop の (charges, chance)
    pub grows_crop: Option<(i32, f32)>,
    /// peek の (on_open, on_close, on_target_open)
    pub peek: Option<(Option<Trig>, Option<Trig>, Option<Trig>)>,
    /// strength の (value, max)
    pub strength: Option<(i32, i32)>,
    pub fall_damage: Option<f32>,
    pub luck: Option<f32>,
    pub default_look: Option<f32>,
    pub interact_text: Option<String>,
    pub block_climber: Option<bool>,
    pub brittle_ice: Option<bool>,
    pub not_pickable_inside: Option<bool>,
    pub on_wake: Option<Trig>,
    /// conditional_bandwidth_optimization の default_values（max_optimized_distance, max_dropped_ticks）
    pub bandwidth: Option<(f32, u32)>,
    /// entity_armor_equipment_slot_mapping の armor_slot（slot の番号。体の防具をどこに着せるか）
    pub armor_slot: Option<u8>,
    /// player.saturation・exhaustion・level・experience の (value, max)（minecraft:player だけ）
    pub p_saturation: Option<(f32, f32)>,
    pub p_exhaustion: Option<(f32, f32)>,
    pub p_level: Option<(f32, f32)>,
    pub p_experience: Option<(f32, f32)>,
}

fn names(v: &J) -> Vec<String> {
    match v {
        J::Array(a) => a.iter().filter_map(|x| x.as_str().or_else(|| x["name"].as_str()).map(item_name)).collect(),
        J::String(s) => vec![item_name(s)],
        _ => vec![],
    }
}

impl Parts {
    /// 読めたら true（k は minecraft: を外した名前）
    pub fn parse(&mut self, k: &str, v: &J, props: PropLookup) -> bool {
        let ev = |kk: &str| v.get(kk).and_then(|e| trig(e, props));
        let flt = |kk: &str| v.get(kk).map(|f| filter::parse(f, props)).unwrap_or_default();
        let vm = |d: f32, m: f32| (f_or(v, "value", d), f_or(v, "max", m));
        match k {
            "is_hidden_when_invisible" => self.hidden_invisible = Some(true),
            "renders_when_invisible" => self.renders_invisible = Some(true),
            "push_through" => self.push_through = Some(fl(&v["value"]).or(fl(v)).unwrap_or(0.0)),
            "body_rotation_blocked" => self.body_blocked = Some(true),
            "rotation_axis_aligned" => self.body_axis = Some(true),
            "body_rotation_always_follows_head" => self.body_follows_head = Some(true),
            "movement_sound_distance_offset" => self.move_sound_offset = Some(f_or(v, "value", 1.0)),
            "uses_legacy_friction" => self.legacy_friction = Some(true),
            "uses_uniform_air_drag" => self.uniform_air_drag = Some(true),
            "variable_max_auto_step" => {
                let b = f_or(v, "base_value", 0.5625);
                self.auto_step = Some((b, f_or(v, "controlled_value", b), f_or(v, "jump_prevented_value", 0.5625)));
            }
            "spawn_egg_interaction" => self.spawn_egg = Some(true),
            "annotation.break_door" => {
                let d = match v["min_difficulty"].as_str().unwrap_or("hard") {
                    "peaceful" => 0,
                    "easy" => 1,
                    "normal" => 2,
                    _ => 3,
                };
                self.break_door = Some(((f_or(v, "break_time", 12.0) * 20.0) as u32, d));
            }
            "preferred_path" => {
                let blocks = v["preferred_path_blocks"].as_array().into_iter().flatten().map(|b| (names(&b["blocks"]), f_or(b, "cost", 0.0))).collect();
                self.pref_path = Some(PrefPath {
                    default_cost: f_or(v, "default_block_cost", 0.0),
                    jump_cost: f_or(v, "jump_cost", 0.0),
                    max_fall: v["max_fall_blocks"].as_i64().unwrap_or(3) as i32,
                    blocks,
                });
            }
            "apply_knockback_rules" => {
                let p = v["presets"].as_array().cloned().unwrap_or_default();
                self.knock = Some(
                    p.iter()
                        .map(|x| Knock {
                            filter: x.get("filter").or(x.get("filters")).map(|f| filter::parse(f, props)).unwrap_or_default(),
                            h: f_or(x, "horizontal_power", 0.4),
                            v: f_or(x, "vertical_power", 0.4),
                            cap: f_or(x, "vertical_velocity_cap", 0.4),
                            in_water: b_or(x, "check_if_target_is_immersed_in_water", false),
                        })
                        .collect(),
                );
            }
            "block_movement_slowdown_immunity" => self.slow_immune = Some(names(&v["blocks"])),
            "dimension_bound" => self.dim_bound = Some(true),
            "trail" => {
                let off = v["offset"].as_array().map(|a| [0, 1, 2].map(|i| a.get(i).and_then(|x| x.as_f64()).unwrap_or(0.0) as i32)).unwrap_or([0; 3]);
                let conds = v["placement_conditions"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|c| {
                        let bt = c["block_types"].as_array().cloned().unwrap_or_default();
                        let still = bt.iter().any(|b| b["states"]["liquid_depth"].as_i64() == Some(0));
                        (c["y_offset"].as_i64().unwrap_or(0) as i32, names(&c["block_types"]), still)
                    })
                    .collect();
                self.trail = Some(Trail {
                    block: item_name(v["block_type"].as_str().unwrap_or("minecraft:air")),
                    offset: off,
                    extent: if v["shape"].as_str() == Some("circle") { v["extent"].as_i64().unwrap_or(1) as i32 } else { 0 },
                    only_on_change: b_or(v, "place_only_on_block_position_change", false),
                    filter: flt("placement_filter"),
                    spawn_filter: flt("spawn_filter"),
                    conds,
                });
            }
            "item_hopper" => self.item_hopper = Some(true),
            "flocking" => {
                self.flock = Some(Flock {
                    in_water: b_or(v, "in_water", false),
                    match_variants: b_or(v, "match_variants", false),
                    low: v["low_flock_limit"].as_u64().unwrap_or(8) as u32,
                    high: v["high_flock_limit"].as_u64().unwrap_or(0) as u32,
                    goal_w: f_or(v, "goal_weight", 2.0),
                    loner: f_or(v, "loner_chance", 0.0),
                    radius: f_or(v, "influence_radius", 3.0),
                    breach: f_or(v, "breach_influence", 0.0),
                    sep_w: f_or(v, "separation_weight", 1.0),
                    sep_t: f_or(v, "separation_threshold", 2.0),
                    coh_w: f_or(v, "cohesion_weight", 1.0),
                    coh_t: f_or(v, "cohesion_threshold", 1.0),
                    inner_t: f_or(v, "innner_cohesion_threshold", 0.0),
                    min_h: f_or(v, "min_height", 0.0),
                    max_h: f_or(v, "max_height", 0.0),
                    block_d: f_or(v, "block_distance", 0.0),
                    block_w: f_or(v, "block_weight", 0.0),
                    center: b_or(v, "use_center_of_mass", false),
                })
            }
            "can_join_raid" => self.join_raid = Some(true),
            "out_of_control" => self.out_of_control = Some(true),
            "free_camera_controlled" => self.free_cam = Some((f_or(v, "strafe_speed_modifier", 1.0), f_or(v, "backwards_movement_modifier", 1.0))),
            "underwater_mount_breathing" => self.mount_breathing = Some(true),
            "rotation_locked_to_vehicle" => self.rot_locked = Some(true),
            "suspect_tracking" => self.suspect = Some(true),
            "sittable" => self.sittable = Some((ev("sit_event"), ev("stand_event"))),
            "hide" => self.hide = Some(true),
            "grows_crop" => self.grows_crop = Some((v["charges"].as_i64().unwrap_or(10) as i32, f_or(v, "chance", 0.0))),
            "peek" => self.peek = Some((ev("on_open"), ev("on_close"), ev("on_target_open"))),
            "strength" => self.strength = Some((v["value"].as_i64().unwrap_or(1) as i32, v["max"].as_i64().unwrap_or(5) as i32)),
            "fall_damage" => self.fall_damage = Some(fl(&v["value"]).or(fl(v)).unwrap_or(1.0)),
            "luck" => self.luck = Some(f_or(v, "value", 0.0)),
            "default_look_angle" => self.default_look = Some(fl(&v["value"]).or(fl(v)).unwrap_or(0.0)),
            "interact_text" => self.interact_text = Some(v.as_str().or(v["value"].as_str()).unwrap_or("").to_string()),
            "block_climber" => self.block_climber = Some(true),
            "can_stand_on_brittle_ice" => self.brittle_ice = Some(true),
            "not_pickable_from_inside" => self.not_pickable_inside = Some(true),
            "on_wake" => self.on_wake = trig(v, props),
            "conditional_bandwidth_optimization" | "conditional_bandwidth" => {
                let d = &v["default_values"];
                self.bandwidth = Some((f_or(d, "max_optimized_distance", 0.0), d["max_dropped_ticks"].as_u64().unwrap_or(0) as u32));
            }
            "entity_armor_equipment_slot_mapping" => {
                self.armor_slot = Some(v["armor_slot"].as_str().and_then(super::slot_no).or_else(|| strs(&v["armor_slot"]).first().and_then(|s| super::slot_no(s))).unwrap_or(3));
            }
            "player.saturation" => self.p_saturation = Some(vm(5.0, 20.0)),
            "player.exhaustion" => self.p_exhaustion = Some(vm(0.0, 5.0)),
            "player.level" => self.p_level = Some(vm(0.0, 24791.0)),
            "player.experience" => self.p_experience = Some(vm(0.0, 1.0)),
            _ => return false,
        }
        true
    }

    pub fn overlay(&mut self, o: &Parts) {
        macro_rules! ov {
            ($($f:ident),*) => { $( if o.$f.is_some() { self.$f = o.$f.clone(); } )* };
        }
        ov!(
            hidden_invisible, renders_invisible, push_through, body_blocked, body_axis, body_follows_head, move_sound_offset, legacy_friction, uniform_air_drag, auto_step, spawn_egg,
            break_door, pref_path, knock, slow_immune, dim_bound, trail, item_hopper, flock, join_raid, out_of_control, free_cam, mount_breathing, rot_locked, suspect, sittable, hide, grows_crop,
            peek, strength, fall_damage, luck, default_look, interact_text, block_climber, brittle_ice, not_pickable_inside, on_wake, bandwidth, armor_slot, p_saturation, p_exhaustion, p_level,
            p_experience
        );
    }

    /// FlagsTwo（92 番。64 から数える）に立てる印: HiddenWhenInvisible 89・OutOfControl 96・BodyRotationBlocked 118・RenderWhenInvisible 119・
    /// BodyRotationAxisAligned 120・BodyRotationAlwaysFollowsHead 124・RotationLockedToVehicle 126・UsesLegacyFriction 127
    /// （128 UsesUniformAirDrag・130 NotPickableFromInside は 64 ビットに入らない。BDS 1.26.70.3 も送っていない）
    pub fn flags2(&self) -> i64 {
        let mut f = 0i64;
        let mut on = |b: Option<bool>, n: u32| {
            if b == Some(true) {
                f |= 1i64 << (n - 64);
            }
        };
        on(self.hidden_invisible, 89);
        on(self.out_of_control, 96);
        on(self.body_blocked, 118);
        on(self.renders_invisible, 119);
        on(self.body_axis, 120);
        on(self.body_follows_head, 124);
        on(self.rot_locked, 126);
        on(self.legacy_friction, 127);
        f
    }
}
