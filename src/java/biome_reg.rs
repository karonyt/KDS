//! 行動パックの独自バイオーム（src/game/bp/biome.rs）を Java の minecraft:worldgen/biome レジストリへ足す（JAVA-PARITY.md A7）。
//! - 番号: バニラの後ろに、統合版の番号の順で並べる。チャンクの統合版の番号 → この番号（biome_from）。
//! - 中身: バニラは known pack（minecraft:core）にあるので名前だけ送るが、独自のものは要素の NBT を付ける。
//!   26.3 の Biome の network codec: has_precipitation・temperature・downfall・attributes（visual/sky_color・fog_color・water_fog_color）・
//!   effects（water_color は必須・grass_color・foliage_color）。色は jar の data と同じ "#rrggbb" の文字。
use super::codec::Nbt;
use super::data::JavaData;
use crate::game::bp::biome;

const REG: &str = "minecraft:worldgen/biome";

/// 表を読んだあとに 1 回: 独自バイオームを足す
pub(super) fn apply(d: &mut JavaData) {
    let defs = biome::all();
    if defs.is_empty() {
        return;
    }
    let Some(reg) = d.registries.iter_mut().find(|r| r.0 == REG) else { return };
    for def in defs {
        if reg.1.iter().any(|e| *e == def.name) {
            continue;
        }
        let idx = reg.1.len() as u32;
        reg.1.push(def.name.clone());
        d.biome_from.insert(def.id as u32, idx);
        d.biome_count += 1;
    }
    eprintln!("java: 独自バイオーム {} 個を biome のレジストリへ足した", defs.len());
}

fn hex(c: u32) -> Nbt {
    Nbt::Str(format!("#{:06x}", c & 0xff_ffff))
}

/// 独自バイオームなら、レジストリの要素の NBT
pub(super) fn element(name: &str) -> Option<Nbt> {
    let def = biome::by_name(name)?;
    let c = &def.client;
    let mut attrs = vec![];
    if let Some(v) = c.sky {
        attrs.push(("minecraft:visual/sky_color".to_string(), hex(v)));
    }
    if let Some(v) = c.fog {
        attrs.push(("minecraft:visual/fog_color".to_string(), hex(v)));
    }
    if let Some(v) = c.water_fog {
        attrs.push(("minecraft:visual/water_fog_color".to_string(), hex(v)));
    }
    let mut fx = vec![("water_color".to_string(), hex(c.water.unwrap_or(0x3f76e4)))];
    if let Some(v) = c.grass {
        fx.push(("grass_color".to_string(), hex(v)));
    }
    if let Some(v) = c.foliage {
        fx.push(("foliage_color".to_string(), hex(v)));
    }
    Some(Nbt::Compound(vec![
        ("has_precipitation".into(), Nbt::Byte(def.rain() as i8)),
        ("temperature".into(), Nbt::Float(def.temperature)),
        ("downfall".into(), Nbt::Float(def.downfall)),
        ("attributes".into(), Nbt::Compound(attrs)),
        ("effects".into(), Nbt::Compound(fx)),
    ]))
}
