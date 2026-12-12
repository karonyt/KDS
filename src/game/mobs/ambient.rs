//! いつもの鳴き声の設定（metadata 108 AmbientSoundInterval・109 AmbientSoundIntervalRange・110 AmbientSoundEventName）。
//!
//! 統合版のクライアントはこの 3 つを見て自分で鳴き声を鳴らす（BDS 12/8: 鳴き声の LevelSoundEvent は 1 つも届かず、
//! この 3 つを全部のモブに付けていた）。値は ambient_sound_interval（data/vanilla/1.26.66/ambient_sounds.json。
//! 振る舞いの JSON の components から tools で抜いたもの）。無いモブは BDS で見た既定:
//! 動物（creature・water_creature）は 6・16・ambient、ほかは 8・16・ambient。ミツバチは default_sound の 0・0。
//! 子は ambient.baby、頭が水の中なら ambient.in.water（event_names の is_baby・head_is_in_water）。

use super::defs::MobDef;
use super::Mob;
use std::collections::HashMap;
use std::sync::LazyLock;

struct Amb {
    value: f32,
    range: f32,
    event: String,
    baby: Option<String>,
    water: Option<String>,
}

static TABLE: LazyLock<HashMap<String, Amb>> = LazyLock::new(|| {
    let j: serde_json::Value = serde_json::from_str(include_str!("../../../data/vanilla/1.26.66/ambient_sounds.json")).unwrap_or_default();
    let s = |v: &serde_json::Value, k: &str| v.get(k).and_then(|x| x.as_str()).map(String::from);
    j.as_object()
        .map(|o| {
            o.iter()
                .map(|(k, v)| {
                    let f = |n: &str, d: f64| v.get(n).and_then(|x| x.as_f64()).unwrap_or(d) as f32;
                    (k.clone(), Amb { value: f("value", 8.0), range: f("range", 16.0), event: s(v, "event").unwrap_or_else(|| "ambient".into()), baby: s(v, "baby"), water: s(v, "water") })
                })
                .collect()
        })
        .unwrap_or_default()
});

/// 鳴くモブか（乗り物・防具立て・結晶・独自モブは除く）
fn has(d: &MobDef) -> bool {
    // 独自モブは ambient_sound_interval を書いたときだけ（書いていない独自モブに BDS が付けるかは確かめていない）
    if d.custom.is_some() {
        return d.bpx.as_deref().is_some_and(|x| x.ambient.is_some());
    }
    d.custom.is_none() && d.vehicle.is_none() && !matches!(d.id.as_str(), "minecraft:armor_stand" | "minecraft:ender_crystal" | "minecraft:tripod_camera" | "minecraft:xp_orb")
}

/// 頭が水に入ると名前が変わるモブ（mod.rs が水の出入りで metadata を送り直す）
pub fn water_variant(d: &MobDef) -> bool {
    if let Some(a) = d.bpx.as_deref().and_then(|x| x.ambient.as_ref()) {
        return a.water.is_some();
    }
    TABLE.get(&d.id).is_some_and(|a| a.water.is_some())
}

pub fn meta_count(m: &Mob) -> u32 {
    if has(m.def()) {
        3
    } else {
        0
    }
}

/// (間・幅・名前)
fn values(m: &Mob) -> (f32, f32, &str) {
    let d = m.def();
    if let Some(a) = d.bpx.as_deref().and_then(|x| x.ambient.as_ref()) {
        let name = match (&a.baby, &a.water) {
            (Some(b), _) if m.is_baby() => b.as_str(),
            (_, Some(w)) if m.head_wet => w.as_str(),
            _ => a.event.as_str(),
        };
        return (a.value, a.range, name);
    }
    if let Some(a) = TABLE.get(&d.id) {
        let name = match (&a.baby, &a.water) {
            (Some(b), _) if m.is_baby() => b.as_str(),
            (_, Some(w)) if m.head_wet => w.as_str(),
            _ => a.event.as_str(),
        };
        return (a.value, a.range, name);
    }
    match d.id.as_str() {
        "minecraft:bee" => (0.0, 0.0, "ambient"),
        _ if matches!(d.category.as_str(), "creature" | "water_creature" | "underground_water_creature") => (6.0, 16.0, "ambient"),
        _ => (8.0, 16.0, "ambient"),
    }
}

pub fn write_meta(m: &Mob, w: &mut crate::proto::io::Writer) {
    if meta_count(m) == 0 {
        return;
    }
    let (v, r, name) = values(m);
    w.varu32(108).varu32(3).u8(3);
    w.f32(v);
    w.varu32(109).varu32(3).u8(3);
    w.f32(r);
    w.varu32(110).varu32(4).u8(4);
    w.string(name);
}
