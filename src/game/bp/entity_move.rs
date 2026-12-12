//! 移動・水まわり・見回りの振る舞い（behavior.*）を読む。動かし方は src/game/mobs/custom_move.rs。
//! entity.rs の goal_of から先に呼ばれる（ここで読めた名前はここの形で動く）。

use super::*;

/// 移動・水まわりの振る舞い（GoalKind::Move）
#[derive(Clone, Debug, PartialEq)]
pub enum MoveKind {
    /// follow_parent（子供が、親か近くの同じ種類の大人を追う。BDS: 8×4×8 で探し、3〜16 の間で追う）
    FollowParent { speed: f32 },
    /// random_swim・swim_wander・squid_idle（水の中だけでうろつく）。wander は続ける秒（0 = 着くまで）
    Swim { speed: f32, xz: i32, y: i32, interval: u32, avoid_surface: bool, wander: f32 },
    /// swim_idle（水の中で止まる）
    SwimIdle { secs: f32, rate: f32 },
    /// random_breach（水面から跳び出す）
    Breach { interval: u32, cooldown: f32, xz: i32 },
    /// swim_up_for_breath（息が少ないと水面へ）
    UpForBreath { speed: f32 },
    /// rise_to_liquid_level（液体の面に浮かぶ）
    RiseToLiquid { offset: f32, rise: f32, sink: f32 },
    /// slime_keep_on_jumping（向いている方へ跳び続ける）
    SlimeKeep { speed: f32 },
    /// slime_random_direction（たまに向きを変える）
    SlimeDir { add: f32, turn: f32, min: f32 },
    /// slime_float（水・溶岩の中で浮く）
    SlimeFloat { chance: f32 },
    /// squid_out_of_water（陸でばたばた）
    SquidOut,
    /// squid_move_away_from_ground（水底から離れる）
    SquidAwayGround,
    /// squid_dive（下へ潜る）
    SquidDive,
    /// squid_flee（殴られたら逃げる）
    SquidFlee,
    /// hold_ground（相手が近いとその場で構える）
    HoldGround { min_radius: f32, event: Option<Trig> },
    /// circle_around_anchor（空の 1 点の周りを回る）
    Circle { radius: f32, goal_radius: f32, hoff: (f32, f32), above: (f32, f32), speed: f32 },
    /// lay_down（たまに伏せる）
    LayDown { interval: u32, stop: u32 },
    /// roll（転がる）
    Roll { prob: f32 },
    /// dig（何もしていないと潜って消える）
    Dig { secs: f32, idle: f32, on_start: Option<Trig> },
    /// emerge（出てきた最初だけ止まる）
    Emerge { secs: f32, on_done: Option<Trig> },
    /// move_to_village・move_through_village・mingle など村を前提にするもの（KDS は村の記録が無いので、家の周りを遠くまで歩く）
    Village { speed: f32, radius: f32 },
}

pub(super) fn parse(name: &str, v: &J, props: PropLookup) -> Option<GoalKind> {
    let speed = f_or(v, "speed_multiplier", 1.0);
    let ev = |k: &str| v.get(k).and_then(|x| trig(x, props));
    let ival = |k: &str, d: u64| v[k].as_u64().or_else(|| v[k].as_f64().map(|f| f as u64)).unwrap_or(d) as u32;
    let k = match name {
        "follow_parent" => MoveKind::FollowParent { speed: f_or(v, "speed_multiplier", 1.1) },
        "random_swim" => MoveKind::Swim {
            speed,
            xz: v["xz_dist"].as_i64().unwrap_or(10) as i32,
            y: v["y_dist"].as_i64().unwrap_or(7) as i32,
            interval: ival("interval", 120),
            avoid_surface: b_or(v, "avoid_surface", true),
            wander: 0.0,
        },
        "swim_wander" => MoveKind::Swim {
            speed,
            xz: (f_or(v, "look_ahead", 5.0) * 2.0).max(2.0) as i32,
            y: 2,
            interval: ival("interval", 10).max(1),
            avoid_surface: false,
            wander: f_or(v, "wander_time", 5.0),
        },
        "squid_idle" => MoveKind::Swim { speed: 0.4, xz: 6, y: 3, interval: 50, avoid_surface: false, wander: 0.0 },
        "swim_idle" => MoveKind::SwimIdle { secs: f_or(v, "idle_time", 5.0), rate: f_or(v, "success_rate", 0.1) },
        "random_breach" => MoveKind::Breach { interval: ival("interval", 120).max(1), cooldown: f_or(v, "cooldown_time", 0.0), xz: v["xz_dist"].as_i64().unwrap_or(10) as i32 },
        "swim_up_for_breath" => MoveKind::UpForBreath { speed: f_or(v, "speed_mod", 1.4) },
        "rise_to_liquid_level" => MoveKind::RiseToLiquid { offset: f_or(v, "liquid_y_offset", 0.0), rise: f_or(v, "rise_delta", 0.0), sink: f_or(v, "sink_delta", 0.0) },
        "slime_keep_on_jumping" => MoveKind::SlimeKeep { speed },
        "slime_random_direction" => MoveKind::SlimeDir {
            add: f_or(v, "add_random_time_range", 3.0),
            turn: f_or(v, "turn_range", 360.0),
            min: f_or(v, "min_change_direction_time", 2.0),
        },
        "slime_float" => MoveKind::SlimeFloat { chance: f_or(v, "jump_chance_percentage", 0.8) },
        "squid_out_of_water" => MoveKind::SquidOut,
        "squid_move_away_from_ground" => MoveKind::SquidAwayGround,
        "squid_dive" => MoveKind::SquidDive,
        "squid_flee" => MoveKind::SquidFlee,
        "hold_ground" => MoveKind::HoldGround { min_radius: f_or(v, "min_radius", 10.0), event: ev("within_radius_event") },
        "circle_around_anchor" => MoveKind::Circle {
            radius: v.get("radius_range").and_then(range).map(|r| (r.0 + r.1) / 2.0).unwrap_or(f_or(v, "radius", 15.0)),
            goal_radius: f_or(v, "goal_radius", 0.5),
            hoff: v.get("height_offset_range").and_then(range).unwrap_or((0.0, 0.0)),
            above: v.get("height_above_target_range").and_then(range).unwrap_or((0.0, 0.0)),
            speed,
        },
        "lay_down" => MoveKind::LayDown { interval: ival("interval", 120).max(1), stop: ival("random_stop_interval", 120).max(1) },
        "roll" => MoveKind::Roll { prob: f_or(v, "probability", 0.0) },
        "dig" => MoveKind::Dig { secs: f_or(v, "duration", 0.0), idle: f_or(v, "idle_time", 0.0), on_start: ev("on_start") },
        "emerge" => MoveKind::Emerge { secs: f_or(v, "duration", 5.0), on_done: ev("on_done") },
        "move_to_village" | "move_through_village" | "stroll_towards_village" | "explore_outskirts" | "mingle" => {
            MoveKind::Village { speed, radius: f_or(v, "goal_radius", 0.5).max(f_or(v, "dist_from_boundary", 0.0)) }
        }
        // 水面で浮く・追う物は既にある形で
        "float_tempt" => return Some(GoalKind::Tempt { items: strs(&v["items"]).iter().map(|s| item_name(s)).collect(), speed, within: f_or(v, "within_radius", 10.0) }),
        "follow_target_leader" => return Some(GoalKind::FollowMob { speed, stop: f_or(v, "follow_distance", 5.0), range: f_or(v, "within_radius", 64.0) }),
        _ => return None,
    };
    Some(GoalKind::Move(k))
}

/// 動きと関係なく裏で動くもの（優先の順に入らない）
pub fn is_side(k: &MoveKind) -> bool {
    matches!(k, MoveKind::RiseToLiquid { .. } | MoveKind::SlimeFloat { .. } | MoveKind::SlimeDir { .. })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn x_of(s: &str) -> X {
        let j: J = serde_json::from_str(s).unwrap();
        let mut x = X::default();
        let props = |_: &str| None;
        for (k, v) in j.as_object().unwrap() {
            x.parse(k, v, &props);
        }
        x
    }

    #[test]
    fn parse_move_parts() {
        let x = x_of(
            r#"{"minecraft:behavior.random_swim":{"priority":7,"speed_multiplier":0.5,"avoid_surface":false},
                "minecraft:behavior.swim_wander":{"priority":7,"interval":10,"look_ahead":2.0,"speed_multiplier":1.5,"wander_time":5.0},
                "minecraft:behavior.swim_idle":{"priority":8,"idle_time":5,"success_rate":0.1},
                "minecraft:behavior.rise_to_liquid_level":{"priority":0,"liquid_y_offset":0.25,"rise_delta":0.01,"sink_delta":0.01},
                "minecraft:behavior.circle_around_anchor":{"goal_radius":1,"height_offset_range":{"min":-4,"max":5},"height_above_target_range":{"min":20,"max":40},"priority":3},
                "minecraft:behavior.hold_ground":{"min_radius":10,"priority":6,"within_radius_event":{"event":"minecraft:ranged_mode","target":"self"}},
                "minecraft:behavior.follow_parent":{"priority":6,"speed_multiplier":1.1},
                "minecraft:behavior.slime_float":{"priority":1},
                "minecraft:behavior.dig":{"duration":5.5,"idle_time":60,"priority":1,"on_start":{"event":"on_digging_event"}}}"#,
        );
        let k = |n: &str| x.goals.iter().find(|g| super::molang::sym_str(g.name) == n).map(|g| g.kind.clone()).unwrap();
        assert_eq!(k("random_swim"), GoalKind::Move(MoveKind::Swim { speed: 0.5, xz: 10, y: 7, interval: 120, avoid_surface: false, wander: 0.0 }));
        assert!(matches!(k("swim_wander"), GoalKind::Move(MoveKind::Swim { interval: 10, wander, .. }) if wander == 5.0));
        assert_eq!(k("swim_idle"), GoalKind::Move(MoveKind::SwimIdle { secs: 5.0, rate: 0.1 }));
        assert!(matches!(k("circle_around_anchor"), GoalKind::Move(MoveKind::Circle { above, hoff, .. }) if above == (20.0, 40.0) && hoff == (-4.0, 5.0)));
        assert!(matches!(k("hold_ground"), GoalKind::Move(MoveKind::HoldGround { min_radius, event: Some(_) }) if min_radius == 10.0));
        assert!(matches!(k("dig"), GoalKind::Move(MoveKind::Dig { on_start: Some(_), .. })));
        assert_eq!(k("follow_parent"), GoalKind::Move(MoveKind::FollowParent { speed: 1.1 }));
        let rise = x.goals.iter().find(|g| super::molang::sym_str(g.name) == "rise_to_liquid_level").unwrap();
        assert!(rise.is_side());
        assert!(x.goals.iter().find(|g| super::molang::sym_str(g.name) == "slime_float").unwrap().is_side());
    }
}
