//! N.dims・N.dim_reg: 独自の次元（DimensionRegistry.registerCustomDimension、受け持ち 2）。
//! 表と番号の決め方は src/game/dim.rs。番号は BDS 1.26.66 と同じく名前の順に 1000 から（PLAN.md「独自の次元」）。

use super::*;

pub(super) fn register<'js>(ctx: &Ctx<'js>, o: &Object<'js>, p: &Pk) -> Result<()> {
    // 今ある独自の次元 [[番号, 名前], …]（startup が終わるまでは空）
    o.set(
        "dims",
        Function::new(ctx.clone(), || -> String {
            let l: Vec<serde_json::Value> = crate::game::dim::customs().iter().map(|(d, n, _)| serde_json::json!([d, n])).collect();
            serde_json::Value::Array(l).to_string()
        })?,
    )?;
    // 登録（startup の間だけ）。"" は成功、ほかはエラーの名前（CustomDimensionInvalidRegistryError など）
    let uuid = p.uuid.clone();
    o.set(
        "dim_reg",
        Function::new(ctx.clone(), move |name: String| -> String {
            match crate::game::dim::register(&name, &uuid) {
                Ok(()) => String::new(),
                Err(e) => e.to_string(),
            }
        })?,
    )?;
    Ok(())
}
