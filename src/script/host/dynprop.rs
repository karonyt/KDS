//! N.* の 動的プロパティ（store.rs）。登録は host/mod.rs の PARTS。

use super::*;

pub(super) fn register<'js>(ctx: &Ctx<'js>, o: &Object<'js>, p: &Pk) -> Result<()> {
    #[allow(unused_variables)]
    let (pi, uuid, pack_name) = (p.pi, p.uuid.clone(), p.name.clone());
    // 動的プロパティ（持ち主 "" = ワールド）
    let u = uuid.clone();
    o.set(
        "dp_get",
        Function::new(ctx.clone(), move |c: Ctx<'js>, owner: String, key: String| -> Result<Value<'js>> {
            let v = st(|s| s.store.get(&u, &owner, &key).cloned()).flatten();
            match v {
                None => Ok(undef(&c)),
                Some(Dv::B(b)) => b.into_js(&c),
                Some(Dv::N(n)) => n.into_js(&c),
                Some(Dv::S(s)) => s.into_js(&c),
                Some(Dv::V(v)) => v.to_vec().into_js(&c),
            }
        })?,
    )?;
    let u = uuid.clone();
    o.set(
        "dp_set",
        Function::new(ctx.clone(), move |c: Ctx<'js>, owner: String, key: String, v: Value<'js>| -> Result<()> {
            let d = if v.is_undefined() || v.is_null() {
                None
            } else if let Some(b) = v.as_bool() {
                Some(Dv::B(b))
            } else if let Some(n) = v.as_number() {
                Some(Dv::N(n))
            } else if let Some(s) = v.as_string() {
                Some(Dv::S(s.to_string()?))
            } else if let Some(a) = v.as_array() {
                let x: Vec<f64> = a.iter::<f64>().collect::<Result<_>>()?;
                if x.len() != 3 {
                    return Err(rquickjs::Exception::throw_type(&c, "dynamic property: vector3 が要る"));
                }
                Some(Dv::V([x[0], x[1], x[2]]))
            } else {
                return Err(rquickjs::Exception::throw_type(&c, "dynamic property: 使えない値"));
            };
            st(|s| s.store.set(&u, &owner, &key, d));
            Ok(())
        })?,
    )?;
    let u = uuid.clone();
    o.set("dp_keys", Function::new(ctx.clone(), move |owner: String| st(|s| s.store.keys(&u, &owner)).unwrap_or_default())?)?;
    let u = uuid.clone();
    o.set("dp_bytes", Function::new(ctx.clone(), move |owner: String| st(|s| s.store.bytes(&u, &owner) as f64).unwrap_or(0.0))?)?;
    let u = uuid.clone();
    o.set("dp_clear", Function::new(ctx.clone(), move |owner: String| st(|s| s.store.clear(&u, &owner)))?)?;

    Ok(())
}
