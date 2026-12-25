//! 12/13 まで READ_ONLY だった行動パックの部品のうち、metadata・体の動き・傷で効くもの（読み込みは bp/entity/parts.rs）。
//! 振る舞いのように tick ごとに動くものは custom_ai/parts.rs。
//!
//! BDS 1.26.70.3 で全モブを summon して AddActor を撮った（tools/use-cmp/mobmeta.py。12/13）:
//! - FlagsTwo（92）: is_hidden_when_invisible → 89・renders_when_invisible → 119・body_rotation_blocked → 118・
//!   body_rotation_always_follows_head → 124・rotation_locked_to_vehicle → 126。バニラのモブは部品に関係なく下の VANILLA の印（127 は
//!   uses_legacy_friction の無い牛・オオカミ・経験値オーブにも立つので、バニラは撮ったまま使う）。
//! - 124（MovementSoundDistanceOffset）: ストライダー 0.6・ウォーデン 0.55（movement_sound_distance_offset の値）。
//! - 75/76（Strength/StrengthMax）: ラマ 2/5（strength）。
//! - 111（FallDamageMultiplier）: 落ちても傷つかないモブは 0、ほかは 1。fall_damage の value を送る。

use super::*;
use crate::game::bp::entity::parts::Parts;

pub(crate) fn parts(d: &'static defs::MobDef) -> Option<&'static Parts> {
    d.bpx.as_deref().map(|x| &x.parts)
}

/// BDS 1.26.70.3 で撮ったバニラのモブの FlagsTwo の印（64 からの番号ではなく、もとの番号）
fn vanilla(id: &str) -> &'static [u32] {
    match id.strip_prefix("minecraft:").unwrap_or(id) {
        "armor_stand" | "blaze" | "bogged" | "camel" | "camel_husk" | "donkey" | "endermite" | "evocation_illager" | "fox" | "glow_squid" | "hoglin" | "horse" | "iron_golem" | "llama"
        | "magma_cube" | "mule" | "nautilus" | "ocelot" | "panda" | "parched" | "pig" | "piglin" | "pillager" | "rabbit" | "sheep" | "silverfish" | "skeleton_horse" | "snow_golem"
        | "squid" | "stray" | "strider" | "trader_llama" | "turtle" | "villager_v2" | "vindicator" | "wither_skeleton" | "zoglin" | "zombie_horse" | "zombie_nautilus" | "zombie_pigman"
        | "zombie_villager_v2" => &[89],
        "allay" | "axolotl" | "bat" | "bee" | "breeze" | "cat" | "chicken" | "cod" | "copper_golem" | "cow" | "creeper" | "dolphin" | "elder_guardian" | "frog" | "ghast" | "goat"
        | "guardian" | "mooshroom" | "parrot" | "piglin_brute" | "polar_bear" | "pufferfish" | "ravager" | "salmon" | "slime" | "sniffer" | "tadpole" | "tropicalfish" | "vex"
        | "wandering_trader" | "warden" | "witch" | "wolf" => &[89, 127],
        "cave_spider" | "creaking" | "enderman" | "phantom" | "shulker" | "spider" | "sulfur_cube" => &[89, 119],
        "drowned" | "frostbite" | "husk" | "skeleton" | "zombie" => &[89, 126],
        "happy_ghast" => &[89, 119, 124],
        // 118 は丸まっている間だけ（newmob.rs。BDS 1.26.70.3 12/24: 傷ついて丸まった次の tick から）
        "armadillo" => &[89, 127],
        "xp_orb" => &[127],
        _ => &[],
    }
}

/// FlagsTwo に足す印（部品から・バニラは撮った表から）
pub(super) fn flags2(m: &Mob) -> i64 {
    let d = m.def();
    let mut f = 0i64;
    if d.custom.is_some() {
        if let Some(x) = d.bpx.as_deref() {
            f |= x.parts.flags2();
            // annotation.open_door → DoorOpener 81・annotation.break_door（難しさが足りる時）→ DoorBreaker 79
            if x.open_door == Some(true) {
                f |= 1 << (81 - 64);
            }
            if x.flags & crate::game::bp::entity::flag::COLLIDABLE != 0 {
                f |= 1 << (121 - 64);
            }
        }
        if door_breaker(m) {
            f |= 1 << (79 - 64);
        }
    } else {
        for b in vanilla(&d.id) {
            f |= 1i64 << (b - 64);
        }
    }
    f
}

/// FlagsTwo を送るか（印が 1 つでもあれば）
pub(super) fn has_flags2(m: &Mob) -> bool {
    flags2(m) != 0
}

/// annotation.break_door が今効くか（難しさは write_meta から読めないので、読み込んだときの難しさ DIFF を使う）
pub(super) fn door_breaker(m: &Mob) -> bool {
    parts(m.def()).and_then(|p| p.break_door).is_some_and(|(_, min)| DIFF.load(std::sync::atomic::Ordering::Relaxed) >= min)
}

/// 今の難しさ（mobs::tick の頭で入れる）
pub(super) static DIFF: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(2);

/// 足す metadata の数
pub(super) fn meta_count(m: &Mob) -> u32 {
    let d = m.def();
    let p = parts(d);
    let snd = p.and_then(|p| p.move_sound_offset).is_some() || matches!(d.id.as_str(), "minecraft:strider" | "minecraft:warden");
    snd as u32 + p.and_then(|p| p.strength).is_some() as u32 * 2 + p.and_then(|p| p.fall_damage).is_some() as u32 + p.and_then(|p| p.interact_text.as_ref()).is_some() as u32
}

pub(super) fn write_meta(m: &Mob, w: &mut crate::proto::io::Writer) {
    let d = m.def();
    let p = parts(d);
    let ty = |w: &mut crate::proto::io::Writer, key: u32, t: u32| {
        w.varu32(key).varu32(t).u8(t as u8);
    };
    let snd = p.and_then(|p| p.move_sound_offset).or(match d.id.as_str() {
        "minecraft:strider" => Some(0.6),
        "minecraft:warden" => Some(0.55),
        _ => None,
    });
    if let Some(v) = snd {
        ty(w, 124, 3);
        w.f32(v);
    }
    if let Some((v, max)) = p.and_then(|p| p.strength) {
        ty(w, 75, 2);
        w.vari32(if m.strength > 0 { m.strength as i32 } else { v.clamp(0, max.max(0)) });
        ty(w, 76, 2);
        w.vari32(max);
    }
    if let Some(v) = p.and_then(|p| p.fall_damage) {
        ty(w, 111, 3);
        w.f32(v);
    }
    if let Some(t) = p.and_then(|p| p.interact_text.as_ref()) {
        ty(w, 100, 4);
        w.string(t);
    }
}

/// fall_damage の倍（落ちる傷にかける。BDS の式は確かめていない＝推測: 落ちた高さ − 3 に掛ける）
pub(super) fn fall_mult(d: &'static defs::MobDef) -> f32 {
    parts(d).and_then(|p| p.fall_damage).unwrap_or(1.0)
}

/// push_through（ほかのモブ・人から押される強さを 1 − 値 にする。Java Beta の entityCollisionReduction と同じ扱い＝推測）
pub(super) fn push_keep(d: &'static defs::MobDef) -> f32 {
    (1.0 - parts(d).and_then(|p| p.push_through).unwrap_or(0.0)).clamp(0.0, 1.0)
}

/// variable_max_auto_step の段差（乗って操られている時 controlled・跳べない時 jump_prevented。無ければ 0.6）
pub(super) fn step_height(m: &Mob) -> f32 {
    let Some((base, ctrl, prevented)) = parts(m.def()).and_then(|p| p.auto_step) else { return 0.6 };
    if m.rider.is_some() {
        ctrl
    } else if m.def().bpx.as_deref().and_then(|x| x.navx).is_some_and(|n| !n.can_jump) {
        prevented
    } else {
        base
    }
}

/// block_movement_slowdown_immunity: このブロックで遅くならないか
pub(crate) fn slow_immune(d: &'static defs::MobDef, block: &str) -> bool {
    if let Some(l) = parts(d).and_then(|p| p.slow_immune.as_ref()) {
        return l.iter().any(|b| b == block);
    }
    // バニラのモブ（行動パックの表 data/vanilla/1.26.66/bp と Java: キツネ・ハチはベリーで遅くならない）
    matches!(
        (d.id.as_str(), block),
        ("minecraft:spider" | "minecraft:cave_spider", "minecraft:web") | ("minecraft:frostbite", "minecraft:powder_snow") | ("minecraft:fox" | "minecraft:bee", "minecraft:sweet_berry_bush")
    )
}

/// 体の向き: body_rotation_blocked は向きを変えない・always_follows_head は頭と同じ・rotation_axis_aligned は 90 度ごと
pub(super) fn body_yaw(m: &Mob, want: f32, before: f32) -> f32 {
    let Some(p) = parts(m.def()) else { return want };
    if p.body_blocked == Some(true) {
        return before;
    }
    let y = if p.body_follows_head == Some(true) { m.head_yaw } else { want };
    if p.body_axis == Some(true) {
        (y / 90.0).round() * 90.0
    } else {
        y
    }
}

/// 体のいるマスが登れるブロック（はしご・ツタ・足場・ねじれツタ・しだれツタ・洞窟のツタ）か（block_climber）
pub(super) fn in_climbable(t: &mut physics::Terrain, sh: &Shared, pos: [f32; 3]) -> bool {
    let b = t.block(sh, [pos[0].floor() as i32, pos[1].floor() as i32, pos[2].floor() as i32]);
    sh.blocks.by_hash(b).is_some_and(|x| {
        let n = x.name.as_str();
        matches!(n, "minecraft:ladder" | "minecraft:vine" | "minecraft:scaffolding" | "minecraft:twisting_vines" | "minecraft:weeping_vines" | "minecraft:cave_vines" | "minecraft:cave_vines_body_with_berries" | "minecraft:cave_vines_head_with_berries")
    })
}

/// 体が触れているマスに足止めのブロックがあれば (横, 縦) の倍（Java の makeStuckInBlock の値。巣と粉雪は BDS 1.26.70.3 で同じ 12/24 bp/KaroSt1）
pub(super) fn stuck(t: &mut physics::Terrain, sh: &Shared, pos: [f32; 3], w: f32, h: f32, d: &'static defs::MobDef) -> Option<[f32; 2]> {
    let r = w / 2.0 - 0.001;
    for x in (pos[0] - r).floor() as i32..=(pos[0] + r).floor() as i32 {
        for z in (pos[2] - r).floor() as i32..=(pos[2] + r).floor() as i32 {
            for y in (pos[1] + 0.001).floor() as i32..=(pos[1] + h - 0.001).floor() as i32 {
                let b = t.block(sh, [x, y, z]);
                // 空気なら名前を引かない（体のまわりのほとんど）
                if b == sh.air {
                    continue;
                }
                let Some(n) = sh.blocks.by_hash(b).map(|x| x.name.as_str()) else { continue };
                let k = match n {
                    "minecraft:web" => [0.25, 0.05],
                    "minecraft:powder_snow" => [0.9, 1.5],
                    "minecraft:sweet_berry_bush" => [0.8, 0.75],
                    _ => continue,
                };
                // ボート・トロッコはベリーの茂みでは遅くならない（BDS 1.26.70.3 12/24 bp/KaroSt1）
                if slow_immune(d, n) || d.vehicle.is_some() && n == "minecraft:sweet_berry_bush" {
                    continue;
                }
                return Some(k);
            }
        }
    }
    None
}

/// apply_knockback_rules: 殴った相手（人）の飛び方。filter は相手（other）の部品の値を見るものが多いが、ここでは filter の無い組か、
/// 最初の組を使う（推測）。上向きは vertical_power、vertical_velocity_cap で抑える（下向きの値なら下の限り）。
/// check_if_target_is_immersed_in_water の組は相手が水の中の時だけ。
pub(super) fn knock_rule(d: &'static defs::MobDef, dir: [f32; 2], resist: f32, target_in_water: bool) -> Option<[f32; 3]> {
    let rules = parts(d)?.knock.as_ref()?;
    let r = rules
        .iter()
        .filter(|k| !k.in_water || target_in_water)
        .find(|k| matches!(k.filter, crate::game::bp::filter::F::True))
        .or_else(|| rules.iter().find(|k| !k.in_water || target_in_water))?;
    let f = (1.0 - resist).clamp(0.0, 1.0);
    let v = r.v * f;
    let v = if r.cap >= 0.0 { v.min(r.cap) } else { v.max(r.cap) };
    Some([dir[0] * r.h * f, v, dir[1] * r.h * f])
}

/// underwater_mount_breathing を持つ、人が乗っている乗り物（mobs::tick が 10 tick ごとに作り直す）
pub static BREATH_MOUNTS: std::sync::Mutex<Vec<u64>> = std::sync::Mutex::new(Vec::new());

/// underwater_mount_breathing（バニラはオウムガイ・ゾンビオウムガイ）
pub(super) fn mount_breathing(d: &'static defs::MobDef) -> bool {
    match parts(d) {
        Some(p) if d.custom.is_some() => p.mount_breathing.is_some(),
        _ => matches!(d.id.as_str(), "minecraft:nautilus" | "minecraft:zombie_nautilus"),
    }
}

/// 人が乗っている乗り物で水の中でも息ができるか（survival.rs）
pub fn rider_breathes(mount: u64) -> bool {
    BREATH_MOUNTS.lock().unwrap().contains(&mount)
}
