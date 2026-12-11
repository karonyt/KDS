//! 食べ物の表（BDS の behavior_packs/items の minecraft:food から作った foods.json。tools/foods-from-bp.py）。
//! 起動時に一度だけ読んで、アイテムの番号で引けるようにする。

use std::collections::HashMap;

#[derive(Clone, Debug)]
pub struct FoodEffect {
    pub id: i32,
    pub chance: f32,
    pub ticks: i32,
    pub amplifier: i32,
}

#[derive(Clone, Debug)]
pub struct Food {
    pub use_ticks: u32,
    pub nutrition: i32,
    /// 隠し満腹度 = nutrition × saturation_modifier × 2
    pub saturation: f32,
    /// saturation_modifier（定義のまま。空腹度 0 の物でも ItemFoodComponent.saturationModifier に出す）
    pub modifier: f32,
    pub can_always_eat: bool,
    /// 食べたあとに残る物（ボウル・瓶）
    pub converts_to: Option<i16>,
    pub effects: Vec<FoodEffect>,
    pub remove_effects: Vec<i32>,
}

#[derive(Default)]
pub struct Foods {
    pub by_id: HashMap<i16, Food>,
    /// 牛乳（飲むと効果が全部消える。食べ物ではないが同じ流れで使う）
    pub milk: Option<i16>,
    pub bucket: Option<i16>,
}

impl Foods {
    pub fn load(t: &super::items::Tables) -> Self {
        let raw: std::borrow::Cow<'static, [u8]> = match std::env::var("KARO_VANILLA_DIR") {
            Ok(d) => match std::fs::read(std::path::Path::new(&d).join("foods.json")) {
                Ok(b) => b.into(),
                Err(_) => include_bytes!("../../data/vanilla/1.26.66/foods.json")[..].into(),
            },
            Err(_) => include_bytes!("../../data/vanilla/1.26.66/foods.json")[..].into(),
        };
        let v: serde_json::Value = serde_json::from_slice(&raw).expect("foods.json");
        let mut by_id = HashMap::new();
        for f in v.as_array().into_iter().flatten() {
            let name = f["name"].as_str().unwrap_or("");
            let Some(info) = t.by_name(name) else {
                eprintln!("食べ物: {name} がアイテムに無い");
                continue;
            };
            // パックが定義し直したバニラの物はバニラの食べ物ではない（定義に minecraft:food があれば下の addon_foods で入る）
            if t.replaced.contains(&info.id) {
                continue;
            }
            let nutrition = f["nutrition"].as_i64().unwrap_or(0) as i32;
            let m = f["saturation_modifier"].as_f64().unwrap_or(0.6) as f32;
            let effects = f["effects"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|e| {
                    Some(FoodEffect {
                        id: super::effects::id_of(e["name"].as_str()?)?,
                        chance: e["chance"].as_f64().unwrap_or(1.0) as f32,
                        ticks: (e["seconds"].as_f64().unwrap_or(0.0) * 20.0) as i32,
                        amplifier: e["amplifier"].as_i64().unwrap_or(0) as i32,
                    })
                })
                .collect();
            let remove_effects = f["remove_effects"].as_array().into_iter().flatten().filter_map(|e| super::effects::id_of(e.as_str()?)).collect();
            by_id.insert(
                info.id,
                Food {
                    use_ticks: f["use_ticks"].as_u64().unwrap_or(32) as u32,
                    nutrition,
                    saturation: nutrition as f32 * m * 2.0,
                    modifier: m,
                    can_always_eat: f["can_always_eat"].as_bool().unwrap_or(false),
                    converts_to: f["converts_to"].as_str().and_then(|n| t.by_name(n)).map(|i| i.id),
                    effects,
                    remove_effects,
                },
            );
        }
        // アドオンの食べ物（minecraft:food）。効果は定義に無い（アドオンはスクリプトの itemCompleteUse で付ける）
        for (&id, (nutrition, m, always, conv, ticks)) in &t.addon_foods {
            by_id.insert(
                id,
                Food {
                    use_ticks: *ticks,
                    nutrition: *nutrition,
                    saturation: *nutrition as f32 * m * 2.0,
                    modifier: *m,
                    can_always_eat: *always,
                    converts_to: conv.as_deref().and_then(|n| t.by_name(n)).map(|i| i.id),
                    effects: vec![],
                    remove_effects: vec![],
                },
            );
        }
        let milk = t.by_name("minecraft:milk_bucket").map(|i| i.id);
        let bucket = t.by_name("minecraft:bucket").map(|i| i.id);
        Foods { by_id, milk, bucket }
    }
}
