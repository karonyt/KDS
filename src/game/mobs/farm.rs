//! 牛・豚・ニワトリの、土地で変わる姿（minecraft:climate_variant）と、声の種類（minecraft:sound_variant）。
//!
//! BDS の定義（entities/cow.json・pig.json・chicken.json）のとおり:
//! - 出た時（entity_spawned）: 姿はその場所のバイオームのタグ（spawns_warm_variant_farm_animals → 暑い所・
//!   spawns_cold_variant_farm_animals → 寒い所・どちらも無ければふつう）。声は大人だけ、同じ重みで選ぶ（子は default のまま）。
//! - 生まれた時（entity_born）: 声を選ぶ。姿は親のどちらか（minecraft:offspring の property_inheritance。minecraft.wiki「Cow」:
//!   半々で、土地によらない）。スポーンエッグを親に使った子も親と同じにする（羊の色と同じ扱い。こちらは推測）
//! - 投げた卵: 卵の色で決まる（egg.json の on_spawn: hatch_warm・hatch_cold）。産む卵も姿で決まる（chicken.json の spawn_entity）。
//!
//! 12/25 までの KDS には無くて、寒い所・暑い所でもふつうの姿で出て、産むのもふつうの卵だけだった。前からいるモブはふつうの姿のまま
//! （BDS も、この項目ができる前からいたモブは変えない）。
//! 値は ai.x.prop（姿）と ai.x.props2[0]（声）。見せるときの番号は姿 0・声 1（BDS 1.26.70.3 の AddActor。SyncActorProperty の並び）。

use super::*;

/// climate_variant: 0 ふつう（temperate）
pub const WARM: i32 = 1;
pub const COLD: i32 = 2;

const CLIMATES: [&str; 3] = ["temperate", "warm", "cold"];

/// 声の種類（番号の順）。None = 姿も声も変わらない種類
fn voices(id: &str) -> Option<&'static [&'static str]> {
    match id {
        "minecraft:cow" => Some(&["default", "moody"]),
        "minecraft:pig" => Some(&["default", "big", "mini"]),
        "minecraft:chicken" => Some(&["default", "picky"]),
        _ => None,
    }
}

/// この動物の声の種類（姿と声のある種類で、行動パックが作り替えていない物だけ）
fn kind(m: &Mob) -> Option<&'static [&'static str]> {
    let d = m.def();
    if d.custom.is_some() { None } else { voices(&d.id) }
}

/// AddActor・SetActorData の property
pub fn props(m: &Mob) -> Vec<(u32, i32)> {
    if kind(m).is_none() {
        return vec![];
    }
    vec![(0, m.ai.x.prop), (1, m.ai.x.props2[0])]
}

/// その土地で出る姿
fn climate(tags: &[String]) -> i32 {
    let has = |t: &str| tags.iter().any(|x| x == t);
    if has("spawns_warm_variant_farm_animals") {
        WARM
    } else if has("spawns_cold_variant_farm_animals") {
        COLD
    } else {
        0
    }
}

/// 出たとき（spawn_ex から。読み込みは event なし）
pub fn init(m: &mut Mob, shared: &Shared, event: Option<&str>, rng: &mut Rng) {
    let (Some(v), Some(ev)) = (kind(m), event) else { return };
    let ev = ev.trim_start_matches("minecraft:");
    if matches!(ev, "spawn_adult" | "entity_born" | "randomize_sound_variant") || ev == "entity_spawned" && !m.is_baby() {
        m.ai.x.props2[0] = rng.range(0, v.len() as i32 - 1);
    }
    match ev {
        "entity_spawned" => {
            let p = [m.pos[0].floor() as i32, m.pos[1].floor() as i32, m.pos[2].floor() as i32];
            m.ai.x.prop = spawn::biome_tags_at(shared, p).map_or(0, climate);
        }
        "hatch_warm" => m.ai.x.prop = WARM,
        "hatch_cold" => m.ai.x.prop = COLD,
        _ => {}
    }
}

/// 親 a・b から生まれた子（critters::born から）。姿はどちらかの親・声は選び直す。この種類でなければ false
pub fn born(m: &mut Mobs, child: u64, a: u64, b: u64) -> bool {
    let Some(v) = m.list.get(&child).and_then(|c| kind(c)) else { return false };
    let of = |r: u64| m.list.get(&r).filter(|x| kind(x).is_some()).map(|x| x.ai.x.prop);
    let (pa, pb) = (of(a), of(b));
    let (first, second) = if m.rng.next() % 2 == 0 { (pa, pb) } else { (pb, pa) };
    let voice = m.rng.range(0, v.len() as i32 - 1);
    if let Some(c) = m.list.get_mut(&child) {
        c.ai.x.prop = first.or(second).unwrap_or(0);
        c.ai.x.props2[0] = voice;
        c.meta_dirty = true;
    }
    true
}

/// 産む卵（姿で決まる。ふつうの姿と、ほかの種類は None）
pub fn egg(m: &Mob) -> Option<&'static str> {
    if m.def().id != "minecraft:chicken" {
        return None;
    }
    match m.ai.x.prop {
        WARM => Some("minecraft:brown_egg"),
        COLD => Some("minecraft:blue_egg"),
        _ => None,
    }
}

/// 書く（BDS と同じ properties）
pub fn save(m: &Mob, c: &mut Compound) {
    let Some(v) = kind(m) else { return };
    let mut p = Compound::new();
    p.insert("minecraft:climate_variant", Value::String(CLIMATES[m.ai.x.prop.clamp(0, 2) as usize].into()));
    p.insert("minecraft:sound_variant", Value::String(v.get(m.ai.x.props2[0].max(0) as usize).copied().unwrap_or("default").into()));
    c.insert("properties", Value::Compound(p));
}

pub fn load(m: &mut Mob, c: &Compound) {
    let Some(v) = kind(m) else { return };
    let Some(Value::Compound(p)) = c.get("properties") else { return };
    let of = |key: &str, l: &[&str]| match p.get(key) {
        Some(Value::String(s)) => l.iter().position(|x| x == s).unwrap_or(0) as i32,
        _ => 0,
    };
    m.ai.x.prop = of("minecraft:climate_variant", &CLIMATES);
    m.ai.x.props2[0] = of("minecraft:sound_variant", v);
}

/// Java 版の名前: 姿（minecraft:cow_variant など）と声（minecraft:cow_sound_variant など）の項目の名前（minecraft: は無し）
pub fn java_keys(m: &Mob) -> Option<(&'static str, &'static str)> {
    let v = kind(m)?;
    let voice = v.get(m.ai.x.props2[0].max(0) as usize).copied().unwrap_or("default");
    Some((CLIMATES[m.ai.x.prop.clamp(0, 2) as usize], if voice == "default" { "classic" } else { voice }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn climate_from_tags() {
        let t = |l: &[&str]| climate(&l.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(t(&["animal", "plains"]), 0);
        assert_eq!(t(&["animal", "spawns_warm_variant_farm_animals"]), WARM);
        assert_eq!(t(&["spawns_cold_variant_farm_animals"]), COLD);
    }

    #[test]
    fn biomes_have_both_tags() {
        // バイオームの表に、寒い所と暑い所の印がどちらもある
        let any = |t: &str| (0..512u32).any(|i| spawn::tags_of(i).is_some_and(|l| l.iter().any(|x| x == t)));
        assert!(any("spawns_warm_variant_farm_animals") && any("spawns_cold_variant_farm_animals"));
    }
}
