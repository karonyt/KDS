//! N.* の イベント（A）: 購読を Rust へ知らせる。登録は host/mod.rs の PARTS。出す所は src/script/events.rs。

use super::*;

pub(super) fn register<'js>(ctx: &Ctx<'js>, o: &Object<'js>, _p: &Pk) -> Result<()> {
    // Signal.subscribe のたびに（"WorldAfterEvents.entityDie" など）。購読の無いイベントは Rust の側で何もしない
    o.set("ev_sub", Function::new(ctx.clone(), |key: String| super::super::events::sub(&key))?)?;
    // karo だけのイベント（src/script/kevents.rs・js/api/99-karo.js）
    use super::super::kevents as kv;
    o.set("k_names", Function::new(ctx.clone(), || kv::NAMES.iter().map(|s| s.to_string()).collect::<Vec<_>>())?)?;
    o.set("k_inputs", Function::new(ctx.clone(), || kv::INPUT_NAMES.iter().map(|s| s.to_string()).collect::<Vec<_>>())?)?;
    o.set("k_unsub", Function::new(ctx.clone(), |key: String| kv::unsub(&key))?)?;
    o.set("k_opts", Function::new(ctx.clone(), |j: String| kv::set_opts(&j))?)?;
    o.set("k_region_set", Function::new(ctx.clone(), |id: String, j: String| kv::region_set(&id, &j).err().unwrap_or_default())?)?;
    o.set("k_region_del", Function::new(ctx.clone(), |id: String| kv::region_del(&id))?)?;
    o.set("k_region_ids", Function::new(ctx.clone(), kv::region_ids)?)?;
    o.set("k_region_of", Function::new(ctx.clone(), |rid: String| kv::region_of(rid.parse().unwrap_or(0)))?)?;
    o.set("k_region_at", Function::new(ctx.clone(), |d: i32, x: f64, y: f64, z: f64| kv::region_at(d, [x, y, z]))?)?;
    o.set("k_near_set", Function::new(ctx.clone(), |id: String, j: String| kv::near_set(&id, &j).err().unwrap_or_default())?)?;
    o.set("k_near_del", Function::new(ctx.clone(), |id: String| kv::near_del(&id))?)?;
    Ok(())
}

/// イベントで渡す持ち物の 1 つ（C の inventory::item_json と同じ形。JS は ItemStack._from(d)）
pub(crate) fn item(t: &crate::game::items::Tables, s: &crate::game::items::Stack) -> serde_json::Value {
    super::inventory::item_json_t(t, s)
}

/// JS から返った持ち物（ItemStack._to() の形）→ Stack
pub(crate) fn item_from(t: &crate::game::items::Tables, j: &serde_json::Value) -> Option<crate::game::items::Stack> {
    super::inventory::item_from_json_t(t, j)
}
