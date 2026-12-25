//! JS から呼ぶ Rust の関数（`__karo_native` の中身。パックごとに作る）。
//! API ごとにファイルを分けてある（host/*.rs）。足すときは、ファイルを作って下の PARTS に 1 行足す。
//! ゲームの世界は tick などの間だけ `with_w` で借りる。返す値は JS の値か、まとめて JSON の文字。

use super::store::Dv;
use super::{st, with_w};
use crate::game::commands::{self, Ent, W};
use crate::game::session::State;
use crate::nethernet::server::ConnId;
use crate::proto::nbt::{Compound, Value as Nbt};
use rquickjs::{Ctx, Function, IntoJs, Object, Result, Value};

thread_local! {
    /// runtime id → 接続（プレイヤーを毎回探さない。違っていたら探し直す）
    static RCONN: std::cell::RefCell<std::collections::HashMap<u64, ConnId>> = std::cell::RefCell::new(std::collections::HashMap::new());
}

/// runtime id のプレイヤー
pub(super) fn sess_by_rid<'a>(w: &'a W<'_>, rid: u64) -> Option<(ConnId, &'a crate::game::session::Session)> {
    if let Some(c) = RCONN.with(|m| m.borrow().get(&rid).copied()) {
        if let Some(s) = w.sessions.get(&c).filter(|s| s.runtime_id == rid && s.state == State::InGame) {
            return Some((c, s));
        }
    }
    let (&c, s) = w.sessions.iter().find(|(_, s)| s.runtime_id == rid && s.state == State::InGame)?;
    RCONN.with(|m| m.borrow_mut().insert(rid, c));
    Some((c, s))
}

/// Entity.id → ゲームの物
pub(super) fn target(w: &W, id: &str) -> Option<Ent> {
    if id.is_empty() {
        return None;
    }
    if let Some(rid) = st(|s| s.rid_of.get(id).copied()).flatten() {
        // 前は毎回全員を順に見ていた（1 tick に何千回も呼ばれ、人数の 2 乗で重くなる）
        return sess_by_rid(w, rid).map(|(c, _)| Ent::Player(c));
    }
    let r: u64 = id.parse().ok()?;
    // 倒れたモブも、体が消えるまで（20 tick）は読める・有効（BDS 1.26.70.3・12/25 par/bp/KaroMsA: 体力 0 のまま isValid・位置・タグ・getEntity が
    // 21 tick 通る。getEntities と @e には、倒れた瞬間から出ない → query.rs・selector.rs）。前は倒れた瞬間に無効で、
    // entityDie の中で deadEntity.isValid を見るアドオンが何もせずに終わっていた
    if w.ents.mobs.list.contains_key(&r) {
        return Some(Ent::Mob(r));
    }
    if w.ents.items.contains_key(&r) {
        return Some(Ent::Item(r));
    }
    if w.ents.proj(r).is_some() {
        return Some(Ent::Proj(r));
    }
    None
}

pub(super) fn player_conn(w: &W, id: &str) -> Option<ConnId> {
    match target(w, id)? {
        Ent::Player(c) => Some(c),
        _ => None,
    }
}

pub(super) fn missing(name: &str) {
    st(|s| {
        let n = s.missing.entry(name.to_string()).or_insert(0);
        *n += 1;
        if *n == 1 {
            eprintln!("script: 未実装: {name}");
        }
    });
}

/// サーバーとして動かす文脈（runCommand・rawtext）
pub(crate) fn server_ctx_pub(dim: i32) -> commands::Ctx {
    server_ctx(dim)
}

pub(super) fn server_ctx(dim: i32) -> commands::Ctx {
    commands::Ctx { executor: None, pos: [0.0, 0.0, 0.0], rot: [0.0, 0.0], eyes: false, level: 4, name: "Server".into(), dim }
}

pub(super) fn ent_ctx(w: &W, e: Ent) -> commands::Ctx {
    let pos = w.feet(e).unwrap_or_default();
    commands::Ctx { executor: Some(e), pos, rot: w.rot(e), eyes: false, level: 4, name: w.name(e), dim: w.dim_of(e) }
}

pub(super) fn undef<'js>(c: &Ctx<'js>) -> Value<'js> {
    Value::new_undefined(c.clone())
}

pub(super) fn js_str<'js>(c: &Ctx<'js>, s: &str) -> Result<Value<'js>> {
    s.into_js(c)
}

/// ワールドから読んだ rid を ScriptAPI に見せる形へ（流れる水・溶岩は、同じ liquid_depth の water・lava に）。
/// BDS 1.26.70.3: 流れている水（liquid_depth 1〜6）・溶岩も、setblock・setType で置いた flowing_water・flowing_lava も、
/// Block.typeId・type・permutation・matches・getBlocks の includeTypes では minecraft:water・lava（flowing_* には合わない）。
/// BlockPermutation.resolve("minecraft:flowing_water") と BlockTypes.get・getAll では flowing_* のまま
/// （tools/eye-water/script-flow.sh）。
pub(crate) fn view_rid(sh: &crate::game::session::Shared, rid: u32) -> u32 {
    let k = crate::game::ticking::kind::kinds(sh);
    match k.liq(rid) {
        Some((t, depth, falling, false)) => k.liquid_rid(t, depth, falling, true),
        _ => rid,
    }
}

pub(super) fn states_json(c: &Compound) -> serde_json::Value {
    let mut m = serde_json::Map::new();
    for (k, v) in &c.0 {
        let x = match v {
            Nbt::Byte(b) => serde_json::Value::Bool(*b != 0),
            Nbt::Short(n) => (*n as i64).into(),
            Nbt::Int(n) => (*n as i64).into(),
            Nbt::String(s) => s.clone().into(),
            _ => continue,
        };
        m.insert(k.clone(), x);
    }
    serde_json::Value::Object(m)
}

/// server-admin の variables.json・secrets.json（config/<uuid>/ を先に、無ければ config/default/）
/// 前は呼ぶたびにファイルを 2 つ読んで JSON を読んでいた（Earth の MakeCountry は 1 tick に 7 回・1 回 10 µs）。
/// 読んだものを 1 秒だけ使い回す（BDS は起動時に 1 回だけ読む。KDS はファイルを書き換えたら 1 秒で見える）
pub(super) fn read_vars(pack: usize, secret: bool) -> std::rc::Rc<serde_json::Map<String, serde_json::Value>> {
    thread_local! {
        static VARS: std::cell::RefCell<std::collections::HashMap<(usize, bool), (std::time::Instant, std::rc::Rc<serde_json::Map<String, serde_json::Value>>)>> = std::cell::RefCell::new(std::collections::HashMap::new());
    }
    let now = std::time::Instant::now();
    if let Some(m) = VARS.with(|v| v.borrow().get(&(pack, secret)).filter(|(t, _)| now.duration_since(*t) < std::time::Duration::from_secs(1)).map(|(_, m)| m.clone())) {
        return m;
    }
    let m = std::rc::Rc::new(read_vars_disk(pack, secret));
    VARS.with(|v| v.borrow_mut().insert((pack, secret), (now, m.clone())));
    m
}

fn read_vars_disk(pack: usize, secret: bool) -> serde_json::Map<String, serde_json::Value> {
    let (root, uuid) = st(|s| (s.root.clone(), s.pack_uuids.get(pack).cloned().unwrap_or_default())).unwrap_or_default();
    let file = if secret { "secrets.json" } else { "variables.json" };
    let mut out = serde_json::Map::new();
    for d in ["default", uuid.as_str()] {
        if let Ok(b) = std::fs::read(root.join("config").join(d).join(file)) {
            if let Ok(serde_json::Value::Object(o)) = serde_json::from_slice(&b) {
                out.extend(o);
            }
        }
    }
    out
}

mod core;
pub(crate) mod entity;
mod dynprop;
mod scoreboard;
mod ui;
mod net;
mod inventory;
mod block;
pub(crate) mod query;
mod system;
pub mod admin;
pub(crate) mod events;
pub(crate) mod entity_more;
mod item_more;
pub(crate) mod world1;
/// 入れ替え・移動の前に、出している図形（TextPrimitive）を消すパケット
pub use world1::shape_clear_packets;
pub(crate) mod blockcomp;
pub(crate) mod feature1;
pub(crate) mod jigsaw1;
pub mod sim1;
mod dims;
mod fast;
/// 見る人ごとの見え方（karo.view。host/view.rs）
mod view;

/// パックの情報（register に渡す）
pub(super) struct Pk {
    pub pi: usize,
    pub uuid: String,
    pub name: String,
}

/// 登録の表。ここに足せば N.* に入る（JS 側の表は mod.rs の JS_PARTS）
type Reg = for<'js> fn(&Ctx<'js>, &Object<'js>, &Pk) -> Result<()>;
const PARTS: &[(&str, Reg)] = &[
    ("core", core::register),
    ("entity", entity::register),
    ("dynprop", dynprop::register),
    ("scoreboard", scoreboard::register),
    ("ui", ui::register),
    ("net", net::register),
    ("inventory", inventory::register),
    ("block", block::register),
    ("query", query::register),
    ("system", system::register),
    ("admin", admin::register),
    ("events", events::register),
    ("entity_more", entity_more::register),
    ("item_more", item_more::register),
    ("world1", world1::register),
    ("blockcomp", blockcomp::register),
    ("feature1", feature1::register),
    ("jigsaw1", jigsaw1::register),
    ("sim1", sim1::register),
    ("dims", dims::register),
    ("fast", fast::register),
    // karo.display（src/script/kdisplay.rs）
    ("kdisplay", super::kdisplay::register),
    // karo.view（src/script/host/view.rs）
    ("view", view::register),
];

pub fn natives<'js>(ctx: &Ctx<'js>, pi: usize) -> Result<Object<'js>> {
    let o = Object::new(ctx.clone())?;
    let p = Pk { pi, uuid: st(|s| s.pack_uuids[pi].clone()).unwrap_or_default(), name: format!("#{pi}") };
    for (_, reg) in PARTS {
        reg(ctx, &o, &p)?;
    }
    Ok(o)
}
