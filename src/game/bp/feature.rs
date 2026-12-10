//! 行動パックの生成ルール（feature_rules/*.json）と、置く物（features/*.json）を読んで持っておく。
//! 使うのは地形生成（worldgen/pack_feature.rs）。ここでは JSON のまま組にするだけ。

use crate::game::addon::{walk_json, Pack, J};
use std::sync::OnceLock;

/// (ルールの名前, ルールの中身, 置く物の種類（"minecraft:ore_feature" など）, 置く物の中身)
pub type Def = (String, J, String, J);

static DEFS: OnceLock<Vec<Def>> = OnceLock::new();

pub fn all() -> &'static [Def] {
    DEFS.get().map(|v| v.as_slice()).unwrap_or(&[])
}

/// 起動時に 1 度（addon::load）。上のパックが勝つ
pub fn load(packs: &[Pack]) {
    let mut feats: Vec<(String, String, J)> = vec![];
    let mut out: Vec<Def> = vec![];
    for p in packs {
        for (_, j) in walk_json(&p.dir, "features") {
            let Some(o) = j.as_object() else { continue };
            for (kind, body) in o {
                if kind == "format_version" {
                    continue;
                }
                let Some(id) = body["description"]["identifier"].as_str() else { continue };
                if !feats.iter().any(|f| f.0 == id) {
                    feats.push((id.to_string(), kind.clone(), body.clone()));
                }
            }
        }
    }
    for p in packs {
        for (_, j) in walk_json(&p.dir, "feature_rules") {
            let r = &j["minecraft:feature_rules"];
            let (Some(id), Some(places)) = (r["description"]["identifier"].as_str(), r["description"]["places_feature"].as_str()) else { continue };
            if out.iter().any(|d| d.0 == id) {
                continue;
            }
            let Some(f) = feats.iter().find(|f| f.0 == places) else { continue };
            out.push((id.to_string(), r.clone(), f.1.clone(), f.2.clone()));
        }
    }
    if !out.is_empty() {
        eprintln!("アドオン: 生成ルール {} 個（置く物 {} 個）", out.len(), feats.len());
    }
    let _ = DEFS.set(out);
}
