//! N.* の 記録・未実装・時刻・出現地点。登録は host/mod.rs の PARTS。

use super::*;

pub(super) fn register<'js>(ctx: &Ctx<'js>, o: &Object<'js>, p: &Pk) -> Result<()> {
    #[allow(unused_variables)]
    let (pi, uuid, pack_name) = (p.pi, p.uuid.clone(), p.name.clone());

    let pn = pack_name.clone();
    o.set(
        "log",
        Function::new(ctx.clone(), move |level: f64, msg: String| {
            let Some(msg) = crate::console::throttle(&msg) else { return };
            // BDS の形: 「[時刻 WARN] [Scripting] 本文」と空の行（bds_enhancer が「[Scripting] bds_enhancer:{json}」を読む。src/console.rs）
            if crate::console::bds() {
                let lv = match level as i32 {
                    1 => crate::console::Level::Warn,
                    2 => crate::console::Level::Error,
                    _ => crate::console::Level::Info,
                };
                crate::console::script(lv, &msg);
                // 内蔵の bds_enhancer（KARO_BDS_ENHANCER=1。外の bds_enhancer が無い試験用）。12/11 まで、BDS の形のログのときは
                // ここへ来る前に戻っていて、内蔵の返事が一度も出ていなかった（getplayer に返事が無く、入って 7.5 秒で「認証に失敗」で切られた）
                if msg.starts_with("bds_enhancer:") {
                    crate::script::enhancer::on_log(&msg);
                }
                return;
            }
            let tag = match level as i32 {
                1 => "[Scripting] 警告",
                2 => "[Scripting] エラー",
                _ => "[Scripting]",
            };
            eprintln!("{tag} {pn} {msg}");
            // bds_enhancer の約束（BDS では外のプロセスがこの行を読む）
            if msg.starts_with("bds_enhancer:") {
                crate::script::enhancer::on_log(&msg);
            }
        })?,
    )?;
    o.set("missing", Function::new(ctx.clone(), |name: String| missing(&name))?)?;
    o.set("emitted", Function::new(ctx.clone(), || crate::script::EMITTED.iter().chain(crate::script::kevents::NAMES).map(|s| s.to_string()).collect::<Vec<_>>())?)?;

    // パックの間で同じデータを 1 つにする（share.rs）。無ければ undefined
    o.set(
        "shared_get",
        Function::new(ctx.clone(), |c: Ctx<'js>, h: String| -> Value<'js> { crate::script::share::get(&c, &h).unwrap_or_else(|| undef(&c)) })?,
    )?;
    o.set("shared_put", Function::new(ctx.clone(), |c: Ctx<'js>, h: String, v: Value<'js>| crate::script::share::put(&c, h, v))?)?;
    o.set("time", Function::new(ctx.clone(), || with_w(|w| w.shared.time.load(std::sync::atomic::Ordering::Relaxed) as f64).unwrap_or(0.0))?)?;
    o.set("spawn", Function::new(ctx.clone(), || with_w(|w| commands::spawn_of(w, None).to_vec()).unwrap_or_default())?)?;
    Ok(())
}
