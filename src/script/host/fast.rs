//! N.* の速い道（よく呼ばれる ScriptAPI を、文字の id・JSON・配列を通さずに読む）。登録は host/mod.rs の PARTS。
//!
//! - 引数は runtime id（数）。JS の Entity が覚えている `_rc` をそのまま渡す（文字の id から探し直さない）。
//! - 数をいくつも返すものは、パックごとの共有の Float64Array（`N.fbuf`）に書き、返り値は「書いたか」だけ。
//!   JS は呼んだ直後に読む（同じスレッドで、間に別の呼び出しは入らない）。
//! - 生きているかの判定は `ef(rid, 18)`（Entity.isValid の速い道）と同じ順・同じ結果にする（ent_of_rid）。
//!   読めなかったとき（-1・0）は、JS が前からの遅い道へ回る（例外の文・_snap の扱いはそちらのまま）。

use super::*;
use rquickjs::ArrayBuffer;

/// 共有の Float64Array の大きさ（f64 の数）
const FB_LEN: usize = 16;

/// runtime id → 物。entity.rs の flag（N.ef）と同じ順: 生きているモブ（死んだモブは無し）・落ちている物・プレイヤー・飛び道具
pub(super) fn ent_of_rid(w: &W, rid: u64) -> Option<Ent> {
    if let Some(m) = w.ents.mobs.list.get(&rid) {
        return m.dead.is_none().then_some(Ent::Mob(rid));
    }
    if w.ents.items.contains_key(&rid) {
        return Some(Ent::Item(rid));
    }
    if let Some((c, _)) = sess_by_rid(w, rid) {
        return Some(Ent::Player(c));
    }
    w.ents.mobs.proj(rid).is_some().then_some(Ent::Proj(rid))
}

/// 共有の Float64Array の先頭へ書く（JS が持つ ArrayBuffer の中身。パックごと）
#[derive(Clone, Copy)]
struct Fb(*mut f64);
impl Fb {
    fn put(self, i: usize, v: f64) {
        debug_assert!(i < FB_LEN);
        // SAFETY: register で作った ArrayBuffer（FB_LEN 個の f64）の中を指す。N.fbuf として JS が持ち続け、
        // __karo_native はつないだ JS を動かした後にグローバルから外す（アドオンからは届かず、切り離されない）。
        // 呼ぶのは JS と同じ main スレッドだけ。
        unsafe { self.0.add(i).write(v) }
    }
}

pub(super) fn register<'js>(ctx: &Ctx<'js>, o: &Object<'js>, _p: &Pk) -> Result<()> {
    let ab = ArrayBuffer::new(ctx.clone(), vec![0f64; FB_LEN])?;
    let raw = ab.as_raw().ok_or_else(|| rquickjs::Error::new_from_js("ArrayBuffer", "fbuf"))?;
    if raw.len() < FB_LEN * 8 || (raw.as_ptr() as *mut u8 as usize) % std::mem::align_of::<f64>() != 0 {
        return Err(rquickjs::Error::new_from_js("ArrayBuffer", "fbuf"));
    }
    let fb = Fb(raw.as_ptr() as *mut u8 as *mut f64);
    o.set("fbuf", ab)?;

    // Entity.location: 足もとを fbuf[0..3] へ。書けたら 1、無い・死んでいるなら 0（JS は前の道へ）
    o.set(
        "eloc",
        Function::new(ctx.clone(), move |rid: f64| -> f64 {
            with_w(|w| {
                let e = ent_of_rid(w, rid as u64)?;
                let f = w.feet(e)?;
                fb.put(0, f[0]);
                fb.put(1, f[1]);
                fb.put(2, f[2]);
                Some(1.0)
            })
            .flatten()
            .unwrap_or(0.0)
        })?,
    )?;
    // Entity.hasTag: 1 = ある・0 = 無い・-1 = 物が無い（JS は前の道へ。例外の文はそちら）
    o.set(
        "htag",
        Function::new(ctx.clone(), |rid: f64, tag: String| -> f64 {
            with_w(|w| {
                let r = rid as u64;
                let has = match ent_of_rid(w, r)? {
                    Ent::Player(cn) => w.sessions.get(&cn).is_some_and(|s| s.extra.tags.contains(&tag)),
                    Ent::Mob(r) | Ent::Item(r) | Ent::Proj(r) => w.shared.ws.entity_tags.lock().unwrap().get(&r).is_some_and(|v| v.contains(&tag)),
                };
                Some(if has { 1.0 } else { 0.0 })
            })
            .flatten()
            .unwrap_or(-1.0)
        })?,
    )?;
    // Entity.getTags: 名前の配列（並びは前の eget "tags" と同じ）。物が無ければ null（JS は前の道へ）
    o.set(
        "etags",
        Function::new(ctx.clone(), |rid: f64| -> Option<Vec<String>> { with_w(|w| ent_of_rid(w, rid as u64).map(|e| w.tags(e))).flatten() })?,
    )?;
    Ok(())
}
