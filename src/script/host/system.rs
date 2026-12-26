//! N.* の system（scriptevent・独自コマンドの登録）。登録は host/mod.rs の PARTS。

use super::*;

pub(super) fn register<'js>(ctx: &Ctx<'js>, o: &Object<'js>, p: &Pk) -> Result<()> {
    #[allow(unused_variables)]
    let (pi, uuid, pack_name) = (p.pi, p.uuid.clone(), p.name.clone());
    o.set(
        "script_event",
        Function::new(ctx.clone(), |id: String, msg: String| {
            st(|s| s.queue.push(crate::script::Ev::ScriptEvent { id, msg, source: Default::default() }));
        })?,
    )?;
    o.set(
        "cmd_register",
        Function::new(ctx.clone(), move |name: String, perm: f64| {
            st(|s| s.commands.insert(name.to_ascii_lowercase(), (pi, perm.clamp(0.0, 4.0) as u8)));
        })?,
    )?;
    Ok(())
}
