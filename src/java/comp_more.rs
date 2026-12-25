//! I3・I8: 物の部品の残り（comp.rs の上に足す）。番号は 26.3 の jar の DataComponents の登録順。
//! - ポーション・スプラッシュ・残留（統合版は meta）→ potion_contents（53。Potions の登録順）
//! - 効能付きの矢（統合版は arrow の meta = ポーション + 1）→ Java の tipped_arrow ＋ potion_contents
//! - 染めた革（tag の customColor）→ dyed_color（47）
//! - 花火（tag の Fireworks）→ fireworks（71）・花火の星（FireworksItem）→ firework_explosion（70）
//! - 旗の模様（tag の Patterns）→ banner_patterns（74）
//! - シュルカーボックスの中身（tag の Items）→ container（77）
//! - 込めたクロスボウ（tag の chargedItem）→ charged_projectiles（51。C7）
//! - バンドルの中身（bundle.rs の storage_item_component_content）→ bundle_contents（52）
//! 色: 統合版の染料の番号は Java と逆の順（0 = 黒）。花火の色は Java の DyeColor の fireworkColor。

use super::codec::W;
use super::data::JavaData;
use crate::game::items::Stack;
use crate::game::session::Shared;
use crate::proto::nbt::{Compound, Value};
use std::sync::OnceLock;

const DYED_COLOR: i32 = 47;
const CHARGED_PROJECTILES: i32 = 51;
const BUNDLE_CONTENTS: i32 = 52;
const POTION_CONTENTS: i32 = 53;
const FIREWORK_EXPLOSION: i32 = 70;
const FIREWORKS: i32 = 71;
const BANNER_PATTERNS: i32 = 74;
const CONTAINER: i32 = 77;

/// Java の染料の順の花火の色
const FIREWORK_RGB: [i32; 16] = [
    0xF0F0F0, 0xEB8844, 0xC354CD, 0x6689D3, 0xDECF2A, 0x41CD34, 0xD88198, 0x434343, 0xABABAB, 0x287697, 0x7B2FBE, 0x253192, 0x51301A, 0x3B511A, 0xB3312C, 0x1E1B1B,
];

/// 統合版のポーションの番号 → Java の Potions の番号（統合版だけの decay は None）
fn potion(meta: u32) -> Option<i32> {
    const T: [i8; 47] = [
        0, 1, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, -1, 19, 20, 21, 40, 41, 18, 42, 43, 44, 45,
    ];
    T.get(meta as usize).copied().filter(|&x| x >= 0).map(|x| x as i32)
}

/// Potions の登録順の名前（26.3 の jar）
#[rustfmt::skip]
const POTIONS: [&str; 46] = [
    "water", "mundane", "thick", "awkward", "night_vision", "long_night_vision", "invisibility", "long_invisibility",
    "leaping", "long_leaping", "strong_leaping", "fire_resistance", "long_fire_resistance", "swiftness", "long_swiftness", "strong_swiftness",
    "slowness", "long_slowness", "strong_slowness", "turtle_master", "long_turtle_master", "strong_turtle_master", "water_breathing", "long_water_breathing",
    "healing", "strong_healing", "harming", "strong_harming", "poison", "long_poison", "strong_poison", "regeneration",
    "long_regeneration", "strong_regeneration", "strength", "long_strength", "strong_strength", "weakness", "long_weakness", "luck",
    "slow_falling", "long_slow_falling", "wind_charged", "weaving", "oozing", "infested",
];

/// 統合版のポーションの番号 → Java の名前（minecraft: なし）
pub(crate) fn potion_name(meta: u32) -> Option<&'static str> {
    POTIONS.get(potion(meta)? as usize).copied()
}

fn java_item(data: &JavaData, name: &str) -> Option<i32> {
    data.items.iter().position(|i| i.name == name || i.name.strip_prefix("minecraft:") == Some(name)).map(|i| i as i32)
}

pub(crate) fn tipped_arrow(data: &JavaData) -> Option<i32> {
    static T: OnceLock<Option<i32>> = OnceLock::new();
    *T.get_or_init(|| java_item(data, "tipped_arrow"))
}

fn bytes(c: &Compound, k: &str) -> Vec<u8> {
    match c.get(k) {
        Some(Value::ByteArray(v)) => v.clone(),
        Some(Value::List(_, l)) => l.iter().filter_map(|v| if let Value::Byte(b) = v { Some(*b as u8) } else { None }).collect(),
        _ => vec![],
    }
}

fn byte(c: &Compound, k: &str) -> i64 {
    c.int(k).unwrap_or(0)
}

fn explosion(w: &mut W, c: &Compound) {
    let shape = byte(c, "FireworkType").clamp(0, 4);
    w.varint(shape as i32);
    for k in ["FireworkColor", "FireworkFade"] {
        let v = bytes(c, k);
        w.varint(v.len() as i32);
        for b in v {
            w.i32(FIREWORK_RGB[15 - (b as usize & 15)]);
        }
    }
    w.bool(byte(c, "FireworkTrail") != 0).bool(byte(c, "FireworkFlicker") != 0);
}

/// ItemStackTemplate（番号・数・部品）。表せない物は None
fn template(w: &mut W, data: &JavaData, shared: &Shared, st: &Stack) -> bool {
    let Some((id, n, c)) = super::play::jitem(data, shared, Some(st)) else { return false };
    w.varint(id).varint(n as i32);
    super::comp::write(w, c);
    true
}

/// jitem の結果に、ここの部品を足す（番号が変わるものは番号も）
pub(crate) fn apply(data: &JavaData, shared: &Shared, st: &Stack, x: (i32, u8, u32)) -> (i32, u8, u32) {
    let t = &shared.tables;
    let name = t.name(st.id).trim_start_matches("minecraft:");
    let tag = st.nbt.as_ref();
    let (mut id, count, idx) = x;
    let mut w = W::new();
    let mut n = 0;
    match name {
        "potion" | "splash_potion" | "lingering_potion" => {
            if let Some(p) = potion(st.meta) {
                w.varint(POTION_CONTENTS).bool(true).varint(p).bool(false).varint(0).bool(false);
                n += 1;
            }
        }
        "arrow" if st.meta > 0 => {
            if let (Some(ta), Some(p)) = (tipped_arrow(data), potion(st.meta - 1)) {
                id = ta;
                w.varint(POTION_CONTENTS).bool(true).varint(p).bool(false).varint(0).bool(false);
                n += 1;
            }
        }
        "firework_rocket" => {
            if let Some(f) = tag.and_then(|t| t.compound("Fireworks")) {
                let ex: Vec<&Compound> = match f.get("Explosions") {
                    Some(Value::List(_, l)) => l.iter().filter_map(|v| if let Value::Compound(c) = v { Some(c) } else { None }).take(256).collect(),
                    _ => vec![],
                };
                w.varint(FIREWORKS).varint(byte(f, "Flight").clamp(0, 255) as i32).varint(ex.len() as i32);
                for c in ex {
                    explosion(&mut w, c);
                }
                n += 1;
            }
        }
        "firework_star" => {
            if let Some(c) = tag.and_then(|t| t.compound("FireworksItem")) {
                w.varint(FIREWORK_EXPLOSION);
                explosion(&mut w, c);
                n += 1;
            }
        }
        _ => {}
    }
    // 染めた革など（customColor）
    if let Some(c) = tag.and_then(|t| t.int("customColor")) {
        if name.starts_with("leather_") || name == "wolf_armor" {
            w.varint(DYED_COLOR).i32(c as i32 & 0xFFFFFF);
            n += 1;
        }
    }
    // 旗の模様
    if name == "banner" || name.ends_with("_banner") {
        if let Some(Value::List(_, l)) = tag.and_then(|t| t.get("Patterns")) {
            let mut layers = vec![];
            for v in l {
                let Value::Compound(c) = v else { continue };
                let Some(code) = c.str("Pattern") else { continue };
                let Some(pat) = super::be_look::pattern_name(code) else { continue };
                let Some(pi) = data.registry_index("minecraft:banner_pattern", &format!("minecraft:{pat}")) else { continue };
                layers.push((pi, 15 - c.int("Color").unwrap_or(0).clamp(0, 15) as i32));
            }
            if !layers.is_empty() {
                w.varint(BANNER_PATTERNS).varint(layers.len() as i32);
                for (pi, col) in layers {
                    w.varint(pi as i32 + 1).varint(col);
                }
                n += 1;
            }
        }
    }
    // シュルカーボックスの中身（27 か所。空きは None）
    if name.ends_with("shulker_box") {
        if let Some(Value::List(_, l)) = tag.and_then(|t| t.get("Items")) {
            let mut slots: Vec<Option<Stack>> = vec![None; 27];
            for v in l {
                let Value::Compound(c) = v else { continue };
                if let Some((slot, s)) = crate::game::inventory::stack_from_nbt(c, t) {
                    if (slot as usize) < 27 {
                        slots[slot as usize] = Some(s);
                    }
                }
            }
            if let Some(last) = slots.iter().rposition(|s| s.is_some()) {
                w.varint(CONTAINER).varint(last as i32 + 1);
                for s in &slots[..=last] {
                    let mut one = W::new();
                    let okk = s.as_ref().is_some_and(|s| template(&mut one, data, shared, s));
                    w.bool(okk);
                    if okk {
                        w.0.extend_from_slice(&one.0);
                    }
                }
                n += 1;
            }
        }
    }
    // 込めたクロスボウ（C7: Java は charged_projectiles があると構えた絵になる）
    if name == "crossbow" {
        if let Some(c) = tag.and_then(|t| t.compound("chargedItem")) {
            if let Some((_, it)) = crate::game::inventory::stack_from_nbt(c, t).filter(|(_, x)| !x.is_empty()) {
                let mut one = W::new();
                if template(&mut one, data, shared, &it) {
                    w.varint(CHARGED_PROJECTILES).varint(1);
                    w.0.extend_from_slice(&one.0);
                    n += 1;
                }
            }
        }
    }
    // バンドルの中身（I8: 見た目と重さの表示。出し入れは play.rs の bundle）
    if crate::game::bundle::is_bundle(t, st.id) {
        let v: Vec<Stack> = crate::game::bundle::contents(st, t).into_iter().flatten().collect();
        let mut body = W::new();
        let mut k = 0;
        for s in v.iter().take(64) {
            if template(&mut body, data, shared, s) {
                k += 1;
            }
        }
        if k > 0 {
            w.varint(BUNDLE_CONTENTS).varint(k);
            w.0.extend_from_slice(&body.0);
            n += 1;
        }
    }
    if n == 0 {
        return (id, count, idx);
    }
    (id, count, super::comp::with(idx, n, &w.0))
}
