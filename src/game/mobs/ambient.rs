//! いつもの鳴き声の設定（metadata 108 AmbientSoundInterval・109 AmbientSoundIntervalRange・110 AmbientSoundEventName）。
//!
//! 統合版のクライアントはこの 3 つを見て自分で鳴き声を鳴らす（BDS 12/8: 鳴き声の LevelSoundEvent は 1 つも届かず、
//! この 3 つを全部のモブに付けていた）。値は ambient_sound_interval（data/vanilla/1.26.66/ambient_sounds.json。
//! 振る舞いの JSON の components から tools で抜いたもの）。無いモブは BDS で見た既定:
//! 動物（creature・water_creature）は 6・16・ambient、ほかは 8・16・ambient。ミツバチは default_sound の 0・0。
//! 子は ambient.baby、頭が水の中なら ambient.in.water（event_names の is_baby・head_is_in_water）。
//!
//! 様子で変わる種類（by_mood）は、変わった tick に metadata を送り直す（look.rs の voiced・キツネは critters.rs・ミツバチは newmob.rs）。
//! 値は BDS 1.26.70.3 の AddActor・SetActorData（12/24 bp/KaroSn1・KaroFl1・KaroCh1・KaroAv2）と entities/*.json の component_groups。前は、敵になった
//! クリーキングがふだんの声で鳴き続け、蜜を探すミツバチは無音、襲撃の敵はふだんの間隔、怒ったウォーデンは静かなままだった。

use super::defs::MobDef;
use super::newmob::Special;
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

/// 様子の番号が変わったら覚えて、metadata を送り直す
pub(super) fn shift(m: &mut Mob, v: u16) {
    if m.ai.x.amb != v {
        m.ai.x.amb = v;
        m.meta_dirty = true;
    }
}

/// いまの様子の番号（by_mood の v）。キツネは critters::fox_tick、ミツバチは newmob::bee_tick が決める
pub(super) fn mood(m: &Mob) -> u16 {
    let x = &m.ai.x;
    match m.def().special {
        // is_using_item: 物を持っている（Java のアレイも、持っている物で声を選ぶ。BDS では測っていない）
        Special::Allay => m.equipment.is_some() as u16,
        Special::Armadillo => (x.st != 0) as u16,
        Special::Breeze => !m.on_ground as u16,
        Special::Creaking => (x.prop != 0) as u16,
        Special::HappyGhast if m.is_baby() => 0,
        Special::HappyGhast => 1 + (m.seated() > 0) as u16,
        Special::Warden => {
            let a = top_anger(m);
            (((a >= 40) as u16 + (a >= 80) as u16) << 8) | (40 - heartbeat(a)) as u16
        }
        _ => (m.raid_id != 0) as u16,
    }
}

/// ウォーデンのいちばん大きい怒り
pub(super) fn top_anger(m: &Mob) -> i32 {
    m.ai.x.anger.iter().map(|a| a.1).max().unwrap_or(0).max(0)
}

/// ウォーデンの心音の間（tick。metadata 125）。warden.json の heartbeat: 2.0 − clamp(怒り / 80 × 1.5, 0, 1.5) 秒。
/// BDS の記録は 40・27（怒り 35）・14（怒り 70）。クライアントが、この間と 126（音の番号）を見て鳴らす
pub(super) fn heartbeat(anger: i32) -> i32 {
    (20.0 * (2.0 - (anger as f32 / 80.0 * 1.5).clamp(0.0, 1.5))).round() as i32
}

/// 126（HeartbeatSoundEvent）の値。BDS 1.26.70.3 のウォーデンは 376（ほかのモブは 620 = 無し）
pub(super) const HEARTBEAT_SOUND: i32 = 376;

/// 様子で変わる種類と、JSON の components に無くて既定とも違う種類
fn by_mood(id: &str, v: u16) -> Option<(f32, f32, &'static str)> {
    Some(match (id.strip_prefix("minecraft:")?, v) {
        ("allay", 1) => (5.0, 5.0, "ambient.tame"),
        // 丸まると unrolled の部品が外れて、動物の既定へ戻る
        ("armadillo", 0) => (8.0, 16.0, "ambient"),
        ("armadillo", _) => (6.0, 16.0, "ambient"),
        ("bee", 1) => (2.0, 3.0, "ambient.pollinate"),
        ("breeze", 1) => (8.0, 16.0, "ambient.in.air"),
        ("creaking", 1) => (8.0, 16.0, "undefined"),
        ("fox", 0) => (8.0, 16.0, "ambient"),
        ("fox", 1) => (80.0, 160.0, "screech"),
        // fox_ambient_defending_target
        ("fox", 3) => (8.0, 16.0, "mad"),
        ("fox", _) => (8.0, 16.0, "sleep"),
        ("happy_ghast", 1) => (5.0, 16.0, "ambient"),
        ("happy_ghast", 2) => (30.0, 16.0, "ambient"),
        ("warden", v) => (2.0, 4.0, match v >> 8 {
            0 => "ambient",
            1 => "agitated",
            _ => "angry",
        }),
        ("pillager" | "vindicator" | "evocation_illager" | "witch", 1) => (2.0, 4.0, "ambient.in.raid"),
        ("ravager", 1) => (4.0, 8.0, "ambient.in.raid"),
        ("ghast", _) => (4.0, 16.0, "ambient"),
        ("camel_husk", _) => (6.0, 16.0, "ambient"),
        ("tadpole" | "wandering_trader", _) => (8.0, 16.0, "ambient"),
        _ => return None,
    })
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
    if let Some(v) = by_mood(&d.id, m.ai.x.amb) {
        return v;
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

#[cfg(test)]
mod tests {
    use super::*;

    /// 心音の間は、BDS の記録と同じ（怒り 0・35・70）。80 からは 10 で止まる
    #[test]
    fn heartbeat_like_bds() {
        assert_eq!([0, 35, 70, 80, 150].map(heartbeat), [40, 27, 14, 10, 10]);
    }

    /// 様子ごとの名前
    #[test]
    fn names_by_mood() {
        let n = |id: &str, v: u16| by_mood(id, v).map(|x| x.2);
        assert_eq!(n("minecraft:creaking", 0), None);
        assert_eq!(n("minecraft:creaking", 1), Some("undefined"));
        assert_eq!(n("minecraft:warden", 0), Some("ambient"));
        assert_eq!(n("minecraft:warden", 1 << 8 | 13), Some("agitated"));
        assert_eq!(n("minecraft:warden", 2 << 8 | 30), Some("angry"));
        assert_eq!(n("minecraft:cow", 1), None);
        assert_eq!(by_mood("minecraft:ravager", 1), Some((4.0, 8.0, "ambient.in.raid")));
        assert_eq!(by_mood("minecraft:pillager", 0), None);
    }
}
