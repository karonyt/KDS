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
    // ブロックの動的プロパティ（block_dyp.rs）。
    // bdp_cap(名前): その種類に dynamic_properties があるか（block_entity に dynamic_properties: true）
    o.set("bdp_cap", Function::new(ctx.clone(), |name: String| crate::game::addon_blocks::has_dynamic_properties(&name))?)?;
    // bes_cap(名前): その種類に entity_storage があるか（block_entity に entity_storage。欄の名前は BDS 未確認）
    o.set("bes_cap", Function::new(ctx.clone(), |name: String| crate::game::addon_blocks::has_entity_storage(&name))?)?;
    // bcomp_addon(名前): 独自ブロックの [movable の種類, 地図の色 [r, g, b] or null]（パックの minecraft:movable・minecraft:map_color）
    o.set(
        "bcomp_addon",
        Function::new(ctx.clone(), |name: String| -> Vec<Option<Vec<u8>>> {
            use crate::game::bp::block::Movement as Mv;
            let x = crate::game::bp::block::get(&name);
            let mv = match x.and_then(|x| x.movement) {
                Some(Mv::Immovable) => "Immovable",
                Some(Mv::Popped) => "Popped",
                Some(Mv::Push) => "Push",
                None => "PushPull",
            };
            // [movable の種類の文字（UTF-8 のバイト）, 地図の色]
            vec![Some(mv.as_bytes().to_vec()), x.and_then(|x| x.map_color).map(|c| c.to_vec())]
        })?,
    )?;
    // bdp_check(次元, x, y, z, 今の種類): 値を置いた後で違う種類になっていたら、このパックの分を捨てて false
    let u = uuid.clone();
    o.set(
        "bdp_check",
        Function::new(ctx.clone(), move |dim: i32, x: i32, y: i32, z: i32, ty: String| -> bool {
            let owner = format!("block:{dim}:{x}:{y}:{z}");
            let rec = st(|s| match s.store.get(&u, &owner, crate::script::block_dyp::TYPE_KEY) {
                Some(Dv::S(t)) => Some(t.clone()),
                _ => None,
            })
            .flatten();
            let Some(rec) = rec else { return true };
            let away = rec != ty
                || with_w(|w| crate::script::block_dyp::changed_away(dim, [x, y, z], &rec, |r| w.shared.blocks.by_hash(r).map(|b| b.name.clone()))).unwrap_or(false);
            if away {
                st(|s| s.store.clear(&u, &owner));
                if st(|s| s.store.owners().iter().all(|o| o != &owner)).unwrap_or(true) {
                    crate::script::block_dyp::unwatch(dim, [x, y, z]);
                }
            }
            !away
        })?,
    )?;
    // bdp_mark(次元, x, y, z, 種類): 値を置いた。種類を覚えて見張る（空になったら null で外す）
    let u = uuid.clone();
    o.set(
        "bdp_mark",
        Function::new(ctx.clone(), move |dim: i32, x: i32, y: i32, z: i32, ty: Option<String>| {
            let owner = format!("block:{dim}:{x}:{y}:{z}");
            match ty {
                Some(t) => {
                    st(|s| s.store.set(&u, &owner, crate::script::block_dyp::TYPE_KEY, Some(Dv::S(t))));
                    crate::script::block_dyp::watch(dim, [x, y, z]);
                }
                None => {
                    st(|s| s.store.clear(&u, &owner));
                    if st(|s| s.store.owners().iter().all(|o| o != &owner)).unwrap_or(true) {
                        crate::script::block_dyp::unwatch(dim, [x, y, z]);
                    }
                }
            }
        })?,
    )?;
    let u = uuid.clone();
    o.set("dp_clear", Function::new(ctx.clone(), move |owner: String| st(|s| s.store.clear(&u, &owner)))?)?;

    Ok(())
}
