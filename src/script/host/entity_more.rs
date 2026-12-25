//! N.* のエンティティ・プレイヤーの残り（受け持ち 2、12/7〜）。登録は host/mod.rs の PARTS。
//! - 部品の定義（getComponent の値）: バニラは src/script/data/ents-comps.json（tools/scriptapi-survey/ents-comps.py が作る）、
//!   アドオンは初めて聞かれたときにパックの entities/ を一度だけ読み、COMP_KEEP の部品だけを覚える。
//! - プロパティ（独自モブの properties）・出来事（triggerEvent）・飼い慣らす・リード・乗せる。
//! - プレイヤーへ送るだけのパケット（HUD・クールダウン・ScriptMessage・操作方式・粒・カメラの FOV/スプライン/くっつく）。

use super::*;
use crate::game::addon_entities::{PKind, PVal};
use crate::proto::packets::packet;
use std::collections::HashMap;
use std::sync::OnceLock;

/// ScriptAPI の EntityComponentTypes にある部品（index.d.ts）。ents-comps.py もこの表を読む
const COMP_KEEP: &[&str] = &[
    "minecraft:addrider", "minecraft:ageable", "minecraft:breathable", "minecraft:can_climb", "minecraft:can_fly", "minecraft:can_power_jump",
    "minecraft:color", "minecraft:color2", "minecraft:equippable", "minecraft:fire_immune", "minecraft:floats_in_liquid", "minecraft:flying_speed",
    "minecraft:friction_modifier", "minecraft:healable", "minecraft:health", "minecraft:inventory", "minecraft:is_baby", "minecraft:is_charged",
    "minecraft:is_chested", "minecraft:is_dyeable", "minecraft:is_hidden_when_invisible", "minecraft:is_ignited", "minecraft:is_illager_captain",
    "minecraft:is_saddled", "minecraft:is_shaking", "minecraft:is_sheared", "minecraft:is_stackable", "minecraft:is_stunned", "minecraft:is_tamed",
    "minecraft:lava_movement", "minecraft:leashable", "minecraft:mark_variant", "minecraft:movement", "minecraft:movement.amphibious",
    "minecraft:movement.basic", "minecraft:movement.fly", "minecraft:movement.generic", "minecraft:movement.glide", "minecraft:movement.hover",
    "minecraft:movement.jump", "minecraft:movement.skip", "minecraft:movement.sway", "minecraft:navigation.climb", "minecraft:navigation.float",
    "minecraft:navigation.fly", "minecraft:navigation.generic", "minecraft:navigation.hover", "minecraft:navigation.walk", "minecraft:npc",
    "minecraft:player.exhaustion", "minecraft:player.hunger", "minecraft:player.saturation", "minecraft:projectile", "minecraft:push_through",
    "minecraft:rideable", "minecraft:scale", "minecraft:skin_id", "minecraft:strength", "minecraft:tameable", "minecraft:tamemount",
    "minecraft:type_family", "minecraft:underwater_movement", "minecraft:variant", "minecraft:wants_jockey",
];

const VANILLA: &str = include_str!("../data/ents-comps.json");

fn filter_comps(v: &serde_json::Value) -> serde_json::Value {
    let mut m = serde_json::Map::new();
    if let Some(o) = v.as_object() {
        for (k, x) in o {
            if COMP_KEEP.contains(&k.as_str()) {
                m.insert(k.clone(), x.clone());
            }
        }
    }
    serde_json::Value::Object(m)
}

/// アドオンのモブの部品（種類 → {"c":{…},"g":{…}}）。起動時に addon_entities::load が入れる（KARO_SCRIPTS のときだけ）
pub(crate) static PACK_COMPS: OnceLock<HashMap<String, String>> = OnceLock::new();

/// モブの定義の JSON（minecraft:entity の中）から、スクリプトが読む部品だけの JSON
pub(crate) fn pack_comp_json(e: &serde_json::Value) -> String {
    let mut g = serde_json::Map::new();
    for (gn, gv) in e["component_groups"].as_object().into_iter().flatten() {
        let f = filter_comps(gv);
        if f.as_object().is_some_and(|x| !x.is_empty()) {
            g.insert(gn.clone(), f);
        }
    }
    serde_json::json!({"c": filter_comps(&e["components"]), "g": g}).to_string()
}

/// 種類 → {"c":{…},"g":{…}} の JSON（バニラのあとにアドオンを重ねる。上のパックが勝つ）
fn comp_defs() -> &'static HashMap<String, String> {
    static T: OnceLock<HashMap<String, String>> = OnceLock::new();
    T.get_or_init(|| {
        let t0 = std::time::Instant::now();
        let mut out: HashMap<String, String> = HashMap::new();
        if let Ok(serde_json::Value::Object(o)) = serde_json::from_str::<serde_json::Value>(VANILLA) {
            for (k, v) in o {
                out.insert(k, v.to_string());
            }
        }
        // アドオンのものは起動時に addon_entities::load が entities/ を読むついでに作ってある（ここで読み直すと HDD で数秒止まる）
        let mut n = 0;
        for (id, v) in PACK_COMPS.get().into_iter().flatten() {
            out.insert(id.clone(), v.clone());
            n += 1;
        }
        eprintln!("script: エンティティの部品の表 {} 種（アドオン {n}）{:?}", out.len(), t0.elapsed());
        out
    })
}

fn sess_of<'a>(w: &'a W<'_>, rid: u64) -> Option<(ConnId, &'a crate::game::session::Session)> {
    super::sess_by_rid(w, rid)
}

/// プレイヤーの runtime id → Entity.id
fn pid(rid: u64) -> Option<String> {
    st(|s| s.id_of.get(&rid).cloned()).flatten()
}

fn rid_of_id(id: &str) -> Option<u64> {
    st(|s| s.rid_of.get(id).copied()).flatten().or_else(|| id.parse().ok())
}

fn pval_js<'js>(c: &Ctx<'js>, k: &PKind, v: PVal) -> Result<Value<'js>> {
    match (k, v) {
        (PKind::Bool(_), PVal::I(i)) => (i != 0).into_js(c),
        (PKind::Enum(names, _), PVal::I(i)) => names.get(i as usize).cloned().unwrap_or_default().into_js(c),
        (_, PVal::I(i)) => (i as f64).into_js(c),
        (_, PVal::F(f)) => (f as f64).into_js(c),
    }
}

// HUD 要素の番号のビット（プレイヤーの runtime id → 隠したもの）。ScreenDisplay.getHiddenHudElements のため
thread_local! {
    /// setProperty で書いて、まだ入れていない値（runtime id, 何番目, 値）
    static PENDING_PROPS: std::cell::RefCell<Vec<(u64, usize, PVal)>> = const { std::cell::RefCell::new(Vec::new()) };
    /// プレイヤーの書いたプロパティ（tick の終わりに入れる）
    static PENDING_PLAYER_PROPS: std::cell::RefCell<Vec<(u64, usize, PVal)>> = const { std::cell::RefCell::new(Vec::new()) };
    /// チャットの名前の飾り（Entity.id → (名前の前, 表示名, 名前の後, 文の前)）
    static CHAT: std::cell::RefCell<HashMap<String, [String; 4]>> = std::cell::RefCell::new(HashMap::new());
    static HUD: std::cell::RefCell<HashMap<u64, u32>> = std::cell::RefCell::new(HashMap::new());
}

pub(super) fn register<'js>(ctx: &Ctx<'js>, o: &Object<'js>, _p: &Pk) -> Result<()> {
    let pack_uuid = crate::game::block_seat::uuid_bytes(&_p.uuid);
    // 種類の部品の定義（JSON。無ければ ""）
    o.set("ecomp_def", Function::new(ctx.clone(), |t: String| -> String { comp_defs().get(&t).cloned().unwrap_or_default() })?)?;
    // 独自モブの今の component_groups（名前を改行でつなぐ。無ければ ""）
    o.set(
        "egroups",
        Function::new(ctx.clone(), |rid: f64| -> String {
            with_w(|w| {
                let m = w.ents.mobs.list.get(&(rid as u64))?;
                let e = crate::game::mobs::custom::entity(m.def().custom?)?;
                let s = m.groups.iter().filter_map(|&g| e.groups.get(g as usize).map(|x| x.0.as_str())).collect::<Vec<_>>().join("\n");
                // 独自モブでグループが 1 つも入っていないときは "\u{1}"（JS がバニラの推測に回さないように。12/12）
                Some(if s.is_empty() { "\u{1}".to_string() } else { s })
            })
            .flatten()
            .unwrap_or_default()
        })?,
    )?;
    // プロパティを読む（独自モブ。無ければ undefined）
    o.set(
        "eprop",
        Function::new(ctx.clone(), move |c: Ctx<'js>, rid: f64, name: String| -> Result<Value<'js>> {
            let mut arma = None;
            let mut nectar = None;
            let r = with_w(|w| {
                let Some(m) = w.ents.mobs.list.get(&(rid as u64)) else {
                    // プレイヤー: 定義にある名前なら今の値（書いた値は tick の終わりに入る）か既定
                    if !w.sessions.values().any(|s| s.runtime_id == rid as u64) {
                        return None;
                    }
                    let e = player_def()?;
                    let i = e.prop_index(&name)? as usize;
                    let v = player_props().get(&(rid as u64)).and_then(|v| v.get(i).copied()).unwrap_or(e.default_props()[i]);
                    return Some((e.props[i].kind.clone(), v));
                };
                // ハチの蜜・アルマジロの丸まり（BDS 1.26.70.3 は getProperty で読める。前は undefined）
                if name == "minecraft:has_nectar" && m.def().id == "minecraft:bee" {
                    nectar = Some(m.ai.x.flag);
                    return None;
                }
                if name == "minecraft:armadillo_state" {
                    if let Some(s) = crate::game::mobs::newmob::armadillo_state(m) {
                        arma = Some(s);
                        return None;
                    }
                }
                let e = crate::game::mobs::custom::entity(m.def().custom?)?;
                let i = e.prop_index(&name)? as usize;
                Some((e.props[i].kind.clone(), *m.props.get(i)?))
            })
            .flatten();
            if let Some(s) = arma {
                return s.into_js(&c);
            }
            if let Some(b) = nectar {
                return b.into_js(&c);
            }
            match r {
                Some((k, v)) => pval_js(&c, &k, v),
                None => Ok(undef(&c)),
            }
        })?,
    )?;
    // プロパティの名前（独自モブ。JSON の配列）
    o.set(
        "eprop_names",
        Function::new(ctx.clone(), |rid: f64| -> String {
            with_w(|w| {
                let m = w.ents.mobs.list.get(&(rid as u64))?;
                let e = crate::game::mobs::custom::entity(m.def().custom?)?;
                Some(serde_json::to_string(&e.props.iter().map(|p| p.name.as_str()).collect::<Vec<_>>()).unwrap_or_default())
            })
            .flatten()
            .unwrap_or_else(|| "[]".into())
        })?,
    )?;
    // プロパティを書く。0 書いた・1 そのプロパティが無い・2 型が違う・3 範囲の外。reset なら既定の値へ
    o.set(
        "eprop_set",
        Function::new(ctx.clone(), |rid: f64, name: String, v: Value<'js>, reset: bool| -> i32 {
            with_w(|w| {
                let Some(m) = w.ents.mobs.list.get_mut(&(rid as u64)) else {
                    // プレイヤー: 定義（minecraft:player の上書き）にある名前なら、値を確かめて送る。JS も覚える（1）
                    if w.sessions.values().any(|s| s.runtime_id == rid as u64) {
                        if let Some(e) = player_def() {
                            if let Some(i) = e.prop_index(&name).map(|i| i as usize) {
                                let new = if reset {
                                    e.default_props()[i]
                                } else {
                                    match pval_of(&e.props[i].kind, &v) {
                                        Ok(x) => x,
                                        Err(c) => return c,
                                    }
                                };
                                PENDING_PLAYER_PROPS.with(|q| q.borrow_mut().push((rid as u64, i, new)));
                            }
                        }
                    }
                    return 1;
                };
                let Some(e) = m.def().custom.and_then(crate::game::mobs::custom::entity) else { return 1 };
                // 独自モブで無い名前は 4（BDS は投げる）。バニラ・プレイヤーは 1（JS が覚える）
                let Some(i) = e.prop_index(&name).map(|i| i as usize) else { return 4 };
                let p = &e.props[i];
                let new = if reset {
                    e.default_props()[i]
                } else {
                    match pval_of(&p.kind, &v) {
                        Ok(x) => x,
                        Err(c) => return c,
                    }
                };
                // BDS 1.26.66: 書いた値は tick の終わりに入る（同じ tick の getProperty は前の値。12/8 ent2-probe）。
                // 次の tick の頭で flush_props が入れる
                let _ = m;
                PENDING_PROPS.with(|q| q.borrow_mut().push((rid as u64, i, new)));
                0
            })
            .unwrap_or(1)
        })?,
    )?;
    // プロパティの既定の値（resetProperty の返す値）
    o.set(
        "eprop_def",
        Function::new(ctx.clone(), move |c: Ctx<'js>, rid: f64, name: String| -> Result<Value<'js>> {
            let r = with_w(|w| {
                let m = w.ents.mobs.list.get(&(rid as u64))?;
                let e = crate::game::mobs::custom::entity(m.def().custom?)?;
                let i = e.prop_index(&name)? as usize;
                Some((e.props[i].kind.clone(), e.default_props()[i]))
            })
            .flatten();
            match r {
                Some((k, v)) => pval_js(&c, &k, v),
                None => Ok(undef(&c)),
            }
        })?,
    )?;
    // 数のプロパティの範囲 [min, max]（setProperty の範囲外の文に使う）
    o.set(
        "eprop_bounds",
        Function::new(ctx.clone(), |rid: f64, name: String| -> Vec<f64> {
            with_w(|w| {
                let m = w.ents.mobs.list.get(&(rid as u64))?;
                let e = crate::game::mobs::custom::entity(m.def().custom?)?;
                let p = &e.props[e.prop_index(&name)? as usize];
                match p.kind {
                    PKind::Int { min, max, .. } => Some(vec![min as f64, max as f64]),
                    PKind::Float { min, max, .. } => Some(vec![min as f64, max as f64]),
                    _ => None,
                }
            })
            .flatten()
            .unwrap_or_default()
        })?,
    )?;
    // 見る人ごとのプロパティの上書き（Player.setPropertyOverrideForEntity ほか）。mode 0 置く・1 外す・2 全部外す。
    // BDS 1.26.66 と同じく PlayerUpdateEntityOverrides（325）をその人へだけ送る（クライアントが上書きを覚える。dur-probe で撮った）。
    // 返す値: 0 よい・1 そのプロパティが無い・2 型が違う・3 範囲の外・4 プロパティを持たない実体・5 client_sync でない
    o.set(
        "epo",
        Function::new(ctx.clone(), |viewer: String, tid: String, name: String, v: Value<'js>, mode: i32| -> i32 {
            with_w(|w| {
                let Some(conn) = player_conn(w, &viewer) else { return 0 };
                let Some(Ent::Mob(rid)) = target(w, &tid) else { return if mode == 2 { 0 } else { 4 } };
                let Some(m) = w.ents.mobs.list.get_mut(&rid) else { return 4 };
                if mode == 2 {
                    crate::game::mobs::custom::override_clear(m, conn, w.out);
                    return 0;
                }
                let Some(e) = m.def().custom.and_then(crate::game::mobs::custom::entity) else { return 4 };
                let Some(i) = e.prop_index(&name).map(|i| i as usize) else { return 1 };
                let p = &e.props[i];
                if !p.sync {
                    return 5;
                }
                let val = if mode == 0 {
                    match pval_of(&p.kind, &v) {
                        Ok(x) => Some(x),
                        Err(c) => return c,
                    }
                } else {
                    None
                };
                crate::game::mobs::custom::override_set(m, conn, p.net_index, val, w.out);
                0
            })
            .unwrap_or(0)
        })?,
    )?;
    // ItemCustomComponent.onBeforeDurabilityDamage が登録された（63-item-more.js。Rust はこれから耐久の前に JS を呼ぶ）
    o.set("idd_on", Function::new(ctx.clone(), || crate::script::events::want_item_dd())?)?;
    // 出来事を起こす（独自モブは entity.json の events。バニラは /event entity と同じ物: mobs/tame.rs の on_event から）。起きたら true
    o.set(
        "eevent",
        Function::new(ctx.clone(), |rid: f64, name: String| -> bool {
            with_w(|w| {
                let m = w.ents.mobs.list.get_mut(&(rid as u64))?;
                if let Some(e) = m.def().custom.and_then(crate::game::mobs::custom::entity) {
                    if !e.events.contains_key(&name) {
                        return Some(false);
                    }
                    crate::game::mobs::custom::fire(m, &name, w.rng);
                    return Some(true);
                }
                if crate::game::mobs::tame::on_event(m, &name) {
                    return Some(true);
                }
                if name == "minecraft:on_tame" && (m.def().ride.is_some() || m.def().tame.is_some()) {
                    m.tamed = true;
                    m.meta_dirty = true;
                    return Some(true);
                }
                Some(false)
            })
            .flatten()
            .unwrap_or(false)
        })?,
    )?;
    // そのほかの読み: target（狙っている人の id）・leash（[持ち主の id, プレイヤーなら 1]）・owner（飼い主の id）・spawn（[x,y,z,次元]）・
    //   riders（乗っている人とモブの [[id, プレイヤーなら 1], …]）・mount（乗っている物の id。モブも）・air（[今, 最大]）
    o.set(
        "einfo2",
        Function::new(ctx.clone(), |rid: f64, what: String| -> String {
            with_w(|w| {
                let r = rid as u64;
                let m = w.ents.mobs.list.get(&r);
                let s = if m.is_none() { sess_of(w, r).map(|x| x.1) } else { None };
                let j = match what.as_str() {
                    "target" => {
                        let c = m?.ai.target?;
                        serde_json::json!(pid(w.sessions.get(&c)?.runtime_id)?)
                    }
                    "leash" => {
                        let m = m?;
                        if let Some((c, _)) = m.leash {
                            serde_json::json!([pid(w.sessions.get(&c)?.runtime_id)?, 1])
                        } else {
                            serde_json::json!([m.knot?.to_string(), 0])
                        }
                    }
                    "owner" => {
                        let o = m?.owner? as u64;
                        match pid(o) {
                            Some(id) => serde_json::json!(id),
                            None => serde_json::json!(o.to_string()),
                        }
                    }
                    "spawn" => {
                        let s = s?;
                        if let Some((p, d)) = s.extra.bed {
                            serde_json::json!([p[0], p[1], p[2], d])
                        } else {
                            let p = s.extra.spawn_point?;
                            serde_json::json!([p[0], p[1], p[2], s.extra.spawn_dim])
                        }
                    }
                    "riders" => {
                        let mut v = vec![];
                        if let Some(m) = m {
                            for c in m.people().map(|x| x.0) {
                                if let Some(id) = w.sessions.get(&c).and_then(|s| pid(s.runtime_id)) {
                                    v.push(serde_json::json!([id, 1]));
                                }
                            }
                            for x in w.ents.mobs.list.values().filter(|x| x.mount == Some(r) && x.dead.is_none()) {
                                v.push(serde_json::json!([x.rid.to_string(), 0]));
                            }
                        }
                        serde_json::Value::Array(v)
                    }
                    "mount" => {
                        if let Some(m) = m {
                            serde_json::json!(m.mount?.to_string())
                        } else {
                            serde_json::json!(s?.body.riding?.0.to_string())
                        }
                    }
                    "air" => {
                        let s = s?;
                        serde_json::json!([s.body.air, s.body.max_air])
                    }
                    _ => return None,
                };
                Some(j.to_string())
            })
            .flatten()
            .unwrap_or_default()
        })?,
    )?;
    // ブロックに乗る（Entity.startPassengerOfBlock。プレイヤーだけ。src/game/block_seat.rs）。乗せたら true
    o.set(
        "seatStart",
        // a = [次元, x, y, z, ox, oy, oz, rotation, rotationLimit, emote]
        Function::new(ctx.clone(), move |id: String, a: Vec<f64>| -> bool {
            if a.len() < 10 {
                return false;
            }
            let (dim, x, y, z, ox, oy, oz, rot, lim, emote) = (a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7], a[8], a[9]);
            with_w(|w| {
                let c = player_conn(w, &id)?;
                let (dim, pos) = (dim as i32, [x.floor() as i32, y.floor() as i32, z.floor() as i32]);
                let rid = super::block::rid_at(w, dim, pos);
                // BlockType: BDS 1.26.70.3 はブロックごとの 64 ビットの値（名前の表。実測 12/14）。表に無ければ 0
                let net: u64 = rid
                    .and_then(|r| w.shared.blocks.by_hash(super::view_rid(w.shared, r)))
                    .and_then(|b| crate::game::block_seat_types::lookup(&b.name))
                    .unwrap_or(0);
                let seat = crate::game::block_seat::Seat { dim, pos, offset: [ox as f32, oy as f32, oz as f32], rotation: rot as f32, limit: lim as f32, emote: emote as u8, rid, net, pack: pack_uuid, ent: 0 };
                for (to, p) in crate::game::block_seat::start(w.sessions, c, seat) {
                    w.send(to, p);
                }
                Some(true)
            })
            .flatten()
            .unwrap_or(false)
        })?,
    )?;
    o.set(
        "seatStop",
        Function::new(ctx.clone(), |id: String| -> bool {
            with_w(|w| {
                let c = player_conn(w, &id)?;
                for (to, p) in crate::game::block_seat::stop(w.sessions, c) {
                    w.send(to, p);
                }
                Some(true)
            })
            .flatten()
            .unwrap_or(false)
        })?,
    )?;
    // 乗っているか（プレイヤー）。プレイヤーでなければ -1
    o.set(
        "seatIs",
        Function::new(ctx.clone(), |id: String| -> i32 {
            with_w(|w| {
                let c = player_conn(w, &id)?;
                Some(w.sessions.get(&c)?.block_seat.is_some() as i32)
            })
            .flatten()
            .unwrap_or(-1)
        })?,
    )?;
    // プレイヤーの空気（tick。-20〜最大）。EntityBreathableComponent.airSupply= 。書けたら true
    o.set(
        "pair",
        Function::new(ctx.clone(), |id: String, ticks: f64| -> bool {
            with_w(|w| {
                let c = player_conn(w, &id)?;
                let s = w.sessions.get_mut(&c)?;
                s.body.air = (ticks.round() as i32).clamp(-20, s.body.max_air);
                Some(true)
            })
            .flatten()
            .unwrap_or(false)
        })?,
    )?;
    // 飼い慣らす（相手のプレイヤーの id。"" なら持ち主なし）。飼い慣らしたら true
    o.set(
        "etame",
        Function::new(ctx.clone(), |rid: f64, by: String| -> bool {
            with_w(|w| {
                let r = rid as u64;
                let pc = player_conn(w, &by);
                let prid = pc.and_then(|c| w.sessions.get(&c)).map(|s| s.runtime_id);
                let okey = pc.and_then(|c| w.sessions.get(&c)).map(|s| (crate::game::mobs::tame::owner_key(s), s.runtime_id));
                let m = w.ents.mobs.list.get_mut(&r)?;
                if m.dead.is_some() {
                    return Some(false);
                }
                m.tamed = true;
                // オオカミ・ネコ・オウムは飼い主を鍵で覚え、体力（40・20）と首輪（赤 14）が付く（tame.rs。BDS 1.26.70.3 12/23:
                // tame() のあと狼 40/40・猫 20/20・color 14。前は印だけで、体力 8・10 のまま、入り直すと飼い主でなくなっていた）
                if !crate::game::mobs::tame::tamed_by_script(m, okey) {
                    if let Some(p) = prid {
                        m.owner = Some(p as i64);
                    }
                }
                m.persistent = true;
                m.meta_dirty = true;
                let pk = crate::proto::packets::actor_event(r, 7, 0); // TamingSucceeded
                for &c in &m.viewers {
                    w.out.push(c, pk.clone());
                }
                let m = &w.ents.mobs.list[&r];
                crate::script::events::tamed(m, pc.and_then(|c| w.sessions.get(&c)));
                Some(true)
            })
            .flatten()
            .unwrap_or(false)
        })?,
    )?;
    // 色（minecraft:color の value=。0〜15）: 羊の毛・首輪の本当の色を変える（刈った毛・子の色・保存にも効く）。
    // 前は読み返しの値だけで、見た目も子の色も変わらなかった（BDS 1.26.70.3 12/23: 色を変えた羊に卵を使うと子は同じ色）。変えたら true
    o.set(
        "ecolor",
        Function::new(ctx.clone(), |rid: f64, v: i32| -> bool {
            with_w(|w| {
                let m = w.ents.mobs.list.get_mut(&(rid as u64)).filter(|_| (0..16).contains(&v))?;
                if m.color != v {
                    m.color = v;
                    m.meta_dirty = true;
                }
                Some(true)
            })
            .flatten()
            .unwrap_or(false)
        })?,
    )?;
    // リード: holder がプレイヤーならつなぐ、"" なら外す
    o.set(
        "eleash",
        Function::new(ctx.clone(), |rid: f64, holder: String| -> bool {
            with_w(|w| {
                let r = rid as u64;
                if holder.is_empty() {
                    let m = w.ents.mobs.list.get_mut(&r)?;
                    return Some(crate::game::mobs::life::unleash(m, w.out));
                }
                // プレイヤー以外（モブ・乗り物・自分も）にもつなげる（BDS 1.26.66 で撮った。結び目と同じ道: knot に持つモブの番号）
                let Some(c) = player_conn(w, &holder) else {
                    let Some(Ent::Mob(hr)) = target(w, &holder) else { return Some(false) };
                    w.ents.mobs.list.get(&hr).filter(|h| h.dead.is_none())?;
                    let m = w.ents.mobs.list.get_mut(&r)?;
                    if m.dead.is_some() {
                        return Some(false);
                    }
                    m.leash = None;
                    m.knot_wait = None;
                    m.knot = Some(hr);
                    m.persistent = true;
                    m.meta_dirty = true;
                    return Some(true);
                };
                let prid = w.sessions.get(&c)?.runtime_id;
                let m = w.ents.mobs.list.get_mut(&r)?;
                if m.dead.is_some() {
                    return Some(false);
                }
                m.knot = None;
                m.knot_wait = None;
                m.leash = Some((c, prid));
                m.persistent = true;
                m.meta_dirty = true;
                Some(true)
            })
            .flatten()
            .unwrap_or(false)
        })?,
    )?;
    // 乗せる・降ろす: op 0 = rider を mount に乗せる・1 = rider を降ろす・2 = mount の乗り手を全部降ろす
    o.set(
        "eride",
        Function::new(ctx.clone(), |rider: String, mount: f64, op: f64| -> bool {
            with_w(|w| {
                let m = mount as u64;
                match op as i32 {
                    0 => match target(w, &rider)? {
                        Ent::Mob(x) => Some(crate::game::cmd_extra::mob_on_mob(w, x, m)),
                        Ent::Player(c) => Some(crate::game::mobs::ride::mount(w.ents, w.sessions, c, m, w.out, w.rng)),
                        _ => Some(false),
                    },
                    1 => match target(w, &rider)? {
                        Ent::Mob(x) => {
                            let mb = w.ents.mobs.list.get_mut(&x)?;
                            let was = mb.mount.is_some();
                            crate::game::cmd_extra::unlink(mb, w.out);
                            Some(was)
                        }
                        Ent::Player(c) => {
                            let was = w.sessions.get(&c)?.body.riding.is_some();
                            crate::game::mobs::ride::dismount(w.ents, w.sessions, c, w.out);
                            Some(was)
                        }
                        _ => Some(false),
                    },
                    _ => {
                        let riders: Vec<u64> = w.ents.mobs.list.values().filter(|x| x.mount == Some(m)).map(|x| x.rid).collect();
                        for x in riders {
                            if let Some(mb) = w.ents.mobs.list.get_mut(&x) {
                                crate::game::cmd_extra::unlink(mb, w.out);
                            }
                        }
                        let people: Vec<ConnId> = w.ents.mobs.list.get(&m).map(|x| x.people().map(|y| y.0).collect()).unwrap_or_default();
                        for c in people {
                            crate::game::mobs::ride::dismount(w.ents, w.sessions, c, w.out);
                        }
                        Some(true)
                    }
                }
            })
            .flatten()
            .unwrap_or(false)
        })?,
    )?;
    // プレイヤーへパケットを送る（id は Entity.id。a は JSON の配列）。送ったら true
    o.set(
        "psend",
        Function::new(ctx.clone(), |id: String, kind: String, a: String| -> bool {
            with_w(|w| {
                let c = player_conn(w, &id)?;
                let rid = w.sessions.get(&c)?.runtime_id;
                let a: serde_json::Value = serde_json::from_str(&a).unwrap_or(serde_json::Value::Null);
                let f = |i: usize| a[i].as_f64().unwrap_or(0.0);
                let s = |i: usize| a[i].as_str().unwrap_or("").to_string();
                let pk = match kind.as_str() {
                    // SetHud（[[要素…], 0 隠す/1 戻す]）
                    "hud" => {
                        let els: Vec<i32> = a[0].as_array().into_iter().flatten().filter_map(|x| x.as_i64().map(|v| v as i32)).collect();
                        let vis = f(1) as i32;
                        HUD.with(|h| {
                            let mut h = h.borrow_mut();
                            let e = h.entry(rid).or_insert(0);
                            for &x in &els {
                                if vis == 0 {
                                    *e |= 1 << x;
                                } else {
                                    *e &= !(1 << x);
                                }
                            }
                        });
                        crate::proto::packets_cmd::set_hud(&els, vis)
                    }
                    // LocatorBar（341）: [[道しるべの UUID, 動き 1 足す/2 外す/3 変える, 変えた欄のビット, 見える|null, [x,y,z,次元]|null,
                    //   絵の道|null, [幅,高さ]|null, ARGB|null, クライアントが位置を持つ|null, 追う実体の unique id|null], …]（BDS 1.26.66 で撮った形。12/8 lb-probe）
                    "locbar" => packet(341, |b| {
                        let l = a.as_array().cloned().unwrap_or_default();
                        b.varu32(l.len() as u32);
                        for e in &l {
                            let hex: String = e[0].as_str().unwrap_or("").chars().filter(|c| c.is_ascii_hexdigit()).collect();
                            let mut u = [0u8; 16];
                            for (i, x) in u.iter_mut().enumerate() {
                                *x = u8::from_str_radix(hex.get(i * 2..i * 2 + 2).unwrap_or("00"), 16).unwrap_or(0);
                            }
                            b.uuid(u);
                            b.u32(e[2].as_u64().unwrap_or(0) as u32);
                            match e[3].as_bool() {
                                Some(v) => b.bool(true).bool(v),
                                None => b.bool(false),
                            };
                            match e[4].as_array() {
                                Some(p) => {
                                    let g = |i: usize| p.get(i).and_then(|x| x.as_f64()).unwrap_or(0.0);
                                    b.bool(true).vec3([g(0) as f32, g(1) as f32, g(2) as f32]).vari32(g(3) as i32)
                                }
                                None => b.bool(false),
                            };
                            match e[5].as_str() {
                                Some(t) => b.bool(true).string(t),
                                None => b.bool(false),
                            };
                            match e[6].as_array() {
                                Some(z) => b.bool(true).f32(z.first().and_then(|x| x.as_f64()).unwrap_or(1.0) as f32).f32(z.get(1).and_then(|x| x.as_f64()).unwrap_or(1.0) as f32),
                                None => b.bool(false),
                            };
                            match e[7].as_i64() {
                                Some(c) => b.bool(true).i32(c as u32 as i32),
                                None => b.bool(false),
                            };
                            match e[8].as_bool() {
                                Some(v) => b.bool(true).bool(v),
                                None => b.bool(false),
                            };
                            match e[9].as_i64() {
                                Some(v) => b.bool(true).vari64(v),
                                None => b.bool(false),
                            };
                            b.u8(e[1].as_u64().unwrap_or(0) as u8);
                        }
                    }),
                    // ClientStartItemCooldown（[分類, tick]）
                    "cooldown" => packet(176, |b| {
                        b.string(&s(0)).vari32(f(1) as i32);
                    }),
                    // ScriptMessage（[id, 値]）
                    "scriptmsg" => packet(177, |b| {
                        b.string(&s(0)).string(&s(1));
                    }),
                    // ClientBoundControlSchemeSet（[番号]）
                    "scheme" => packet(327, |b| {
                        b.u8(f(0) as u8);
                    }),
                    // CameraAimAssist（[preset, 角度 x, 角度 y, 距離, 0 角度/1 距離, 0 付ける/1 外す]）
                    "aim" => packet(316, |b| {
                        b.string(&s(0)).f32(f(1) as f32).f32(f(2) as f32).f32(f(3) as f32).u8(f(4) as u8).u8(f(5) as u8).bool(false);
                    }),
                    // CameraAimAssistPresets の AddToExisting（[[分類…], [設定…]]。中身は 89-s2-late.js の aimJson）
                    "aim_presets" => packet(320, |b| {
                        let strs = |b: &mut crate::proto::io::Writer, v: &serde_json::Value| {
                            let l = v.as_array().cloned().unwrap_or_default();
                            b.varu32(l.len() as u32);
                            for x in &l {
                                b.string(x.as_str().unwrap_or(""));
                            }
                        };
                        let prio = |b: &mut crate::proto::io::Writer, v: &serde_json::Value| {
                            let m = v.as_object().cloned().unwrap_or_default();
                            b.varu32(m.len() as u32);
                            for (k, x) in &m {
                                b.string(k).i32(x.as_i64().unwrap_or(0) as i32);
                            }
                        };
                        let opt_i = |b: &mut crate::proto::io::Writer, v: &serde_json::Value| match v.as_i64() {
                            Some(x) => {
                                b.bool(true).i32(x as i32);
                            }
                            None => {
                                b.bool(false);
                            }
                        };
                        let opt_s = |b: &mut crate::proto::io::Writer, v: &serde_json::Value| match v.as_str() {
                            Some(x) => {
                                b.bool(true).string(x);
                            }
                            None => {
                                b.bool(false);
                            }
                        };
                        let cats = a[0].as_array().cloned().unwrap_or_default();
                        b.varu32(cats.len() as u32);
                        for c in &cats {
                            b.string(c["id"].as_str().unwrap_or(""));
                            prio(b, &c["ent"]);
                            prio(b, &c["blk"]);
                            prio(b, &c["btag"]);
                            prio(b, &c["fam"]);
                            opt_i(b, &c["de"]);
                            opt_i(b, &c["db"]);
                        }
                        let pre = a[1].as_array().cloned().unwrap_or_default();
                        b.varu32(pre.len() as u32);
                        for p in &pre {
                            b.string(p["id"].as_str().unwrap_or(""));
                            strs(b, &p["xblk"]);
                            strs(b, &p["xent"]);
                            strs(b, &p["xbtag"]);
                            strs(b, &p["xfam"]);
                            strs(b, &p["liquid"]);
                            let it = p["items"].as_object().cloned().unwrap_or_default();
                            b.varu32(it.len() as u32);
                            for (k, x) in &it {
                                b.string(k).string(x.as_str().unwrap_or(""));
                            }
                            opt_s(b, &p["def"]);
                            opt_s(b, &p["hand"]);
                        }
                        b.u8(1);
                    }),
                    // CameraInstruction の FieldOfView（[fov, 秒, ease の名前, clear]）・AttachToEntity（[unique id]）・DetachFromEntity・Spline
                    "cam_fov" | "cam_attach" | "cam_detach" | "cam_spline" => packet(300, |b| {
                        b.bool(false).bool(false).bool(false).bool(false).bool(false); // Set・Clear・Fade・Target・RemoveTarget
                        if kind == "cam_fov" {
                            b.bool(true).f32(f(0) as f32).f32(f(1) as f32).string(&s(2)).bool(a[3].as_bool().unwrap_or(false));
                        } else {
                            b.bool(false);
                        }
                        if kind == "cam_spline" {
                            // [合計の秒, 種類（0 catmull_rom・1 linear）, [[x,y,z]…], [[値, 秒, ease]…], [[x,y,z, 秒, ease]…]]
                            // 種類は Optional ではなく u8 そのまま（BDS 1.26.66 を撮って確かめた: CatmullRom 0・Linear 1。
                            // gophertunnel v1.63 は Optional[uint8] と読んでいて、Linear の回は読めない）
                            b.bool(true).f32(f(0) as f32);
                            b.u8(f(1) as u8);
                            let pts = a[2].as_array().cloned().unwrap_or_default();
                            b.varu32(pts.len() as u32);
                            for p in &pts {
                                b.vec3([p[0].as_f64().unwrap_or(0.0) as f32, p[1].as_f64().unwrap_or(0.0) as f32, p[2].as_f64().unwrap_or(0.0) as f32]);
                            }
                            let pr = a[3].as_array().cloned().unwrap_or_default();
                            b.varu32(pr.len() as u32);
                            for p in &pr {
                                b.f32(p[0].as_f64().unwrap_or(0.0) as f32).f32(p[1].as_f64().unwrap_or(0.0) as f32).string(p[2].as_str().unwrap_or("linear"));
                            }
                            let ro = a[4].as_array().cloned().unwrap_or_default();
                            b.varu32(ro.len() as u32);
                            for p in &ro {
                                let g = |i: usize| p[i].as_f64().unwrap_or(0.0) as f32;
                                b.vec3([g(0), g(1), g(2)]).f32(g(3)).string(p[4].as_str().unwrap_or("linear"));
                            }
                            b.bool(false).bool(false); // SplineIdentifier・LoadFromJson
                        } else {
                            b.bool(false);
                        }
                        if kind == "cam_attach" {
                            b.bool(true).i64(f(0) as i64);
                        } else {
                            b.bool(false);
                        }
                        if kind == "cam_detach" {
                            b.bool(true).bool(true);
                        } else {
                            b.bool(false);
                        }
                    }),
                    _ => return None,
                };
                w.out.push(c, pk);
                Some(true)
            })
            .flatten()
            .unwrap_or(false)
        })?,
    )?;
    // 隠している HUD 要素のビット
    o.set(
        "phud",
        Function::new(ctx.clone(), |id: String| -> f64 {
            let Some(r) = rid_of_id(&id) else { return 0.0 };
            HUD.with(|h| h.borrow().get(&r).copied().unwrap_or(0)) as f64
        })?,
    )?;
    // チャットの名前の飾り（Player.chatNamePrefix など）。全部空なら消す
    o.set(
        "pchat",
        Function::new(ctx.clone(), |id: String, np: String, d: String, ns: String, mp: String| {
            CHAT.with(|c| {
                let mut c = c.borrow_mut();
                if np.is_empty() && d.is_empty() && ns.is_empty() && mp.is_empty() {
                    c.remove(&id);
                } else {
                    c.insert(id, [np, d, ns, mp]);
                }
            });
        })?,
    )?;
    // 種類があるか・全部（EntityTypes）。モブの表と独自モブ
    // BDS 1.26.70 の EntityTypes.getAll には、KDS のモブの表に無い投げ物など 22 種も入り、絵画・リードの結び目は入らない（資源4 で比べた 12/12）
    const EXTRA_TYPES: [&str; 22] = [
        "minecraft:area_effect_cloud", "minecraft:arrow", "minecraft:breeze_wind_charge_projectile", "minecraft:dragon_fireball", "minecraft:egg",
        "minecraft:ender_pearl", "minecraft:eye_of_ender_signal", "minecraft:fireball", "minecraft:fireworks_rocket", "minecraft:ice_ball",
        "minecraft:lingering_potion", "minecraft:llama_spit", "minecraft:ominous_item_spawner", "minecraft:small_fireball", "minecraft:snowball",
        "minecraft:splash_potion", "minecraft:thrown_trident", "minecraft:tnt", "minecraft:wind_charge_projectile", "minecraft:wither_skull",
        "minecraft:wither_skull_dangerous", "minecraft:xp_bottle",
    ];
    const NOT_LISTED: [&str; 2] = ["minecraft:leash_knot", "minecraft:painting"];
    o.set(
        "etype_ok",
        Function::new(ctx.clone(), |t: String| -> bool {
            t == "minecraft:player" || EXTRA_TYPES.contains(&t.as_str()) || crate::game::mobs::tables().find(&t).is_some()
        })?,
    )?;
    o.set(
        "etype_all",
        Function::new(ctx.clone(), || -> String {
            let mut v: Vec<&str> = crate::game::mobs::tables().defs.iter().map(|d| d.id.as_str()).collect();
            v.push("minecraft:player");
            v.extend(EXTRA_TYPES);
            v.retain(|t| !NOT_LISTED.contains(t));
            v.sort_unstable();
            v.dedup();
            serde_json::to_string(&v).unwrap_or_default()
        })?,
    )?;
    // 効果の種類（EffectTypes）
    o.set("effect_ok", Function::new(ctx.clone(), |n: String| -> bool { crate::game::effects::id_of(&n).is_some() })?)?;
    o.set(
        "effect_all",
        Function::new(ctx.clone(), || -> String {
            let v: Vec<&str> = (1..64).map(crate::script::events::effect_name).filter(|n| *n != "unknown").collect();
            serde_json::to_string(&v).unwrap_or_default()
        })?,
    )?;
    // 食べさせる（Player.eatItem。満腹度・効果だけ。持ち物は減らさない）。食べ物でなければ false
    o.set(
        "peat",
        Function::new(ctx.clone(), |id: String, item: String| -> bool {
            with_w(|w| {
                let c = player_conn(w, &id)?;
                let sh = w.shared;
                let iid = sh.tables.by_name(&item)?.id;
                let foods = &sh.body.foods;
                let s = w.sessions.get_mut(&c)?;
                if foods.milk == Some(iid) {
                    for e in s.body.effects.list.clone() {
                        s.remove_effect(e.id);
                    }
                    return Some(true);
                }
                let f = foods.by_id.get(&iid)?.clone();
                crate::game::survival::saturate(s, f.nutrition, f.saturation);
                for e in &f.effects {
                    if w.rng.f32() < e.chance {
                        s.add_effect(e.id, e.amplifier, e.ticks, true);
                    }
                }
                for x in &f.remove_effects {
                    s.remove_effect(*x);
                }
                Some(true)
            })
            .flatten()
            .unwrap_or(false)
        })?,
    )?;
    Ok(())
}

/// チャットを配るときの名前と文（mod.rs の Ev::Chat）。飾りが無ければそのまま
pub(crate) fn chat_fmt(id: &str, name: String, msg: String) -> (String, String) {
    CHAT.with(|c| match c.borrow().get(id) {
        Some([np, d, ns, mp]) => (format!("{np}{}{ns}", if d.is_empty() { &name } else { d }), format!("{mp}{msg}")),
        None => (name, msg),
    })
}

/// 抜けた人の HUD の覚えを捨てる
#[allow(dead_code)]
pub(crate) fn forget(rid: u64) {
    HUD.with(|h| h.borrow_mut().remove(&rid));
}

/// スクリプトの値をプロパティの値へ（Err: 2 型が違う・3 範囲の外）
fn pval_of(kind: &PKind, v: &Value<'_>) -> std::result::Result<PVal, i32> {
    Ok(match kind {
        PKind::Int { min, max, .. } => {
            let Some(x) = v.as_number().or_else(|| v.as_int().map(|i| i as f64)) else { return Err(2) };
            // BDS 1.26.66 は int に 7.6 を入れても投げない（切り捨てるのは推測）
            if x.trunc() < *min as f64 || x.trunc() > *max as f64 {
                return Err(3);
            }
            PVal::I(x.trunc() as i32)
        }
        PKind::Float { min, max, .. } => {
            let Some(x) = v.as_number().or_else(|| v.as_int().map(|i| i as f64)) else { return Err(2) };
            if (x as f32) < *min || (x as f32) > *max {
                return Err(3);
            }
            PVal::F(x as f32)
        }
        PKind::Bool(_) => match v.as_bool() {
            Some(b) => PVal::I(b as i32),
            None => return Err(2),
        },
        PKind::Enum(names, _) => {
            let Some(s) = v.as_string().and_then(|s| s.to_string().ok()) else { return Err(2) };
            match names.iter().position(|n| *n == s) {
                Some(x) => PVal::I(x as i32),
                None => return Err(5),
            }
        }
    })
}

/// setProperty の値を入れる（スクリプトの tick の頭。前の tick に書いた分）
/// 行動パックの minecraft:player の定義（プロパティのあるもの）
fn player_def() -> Option<&'static crate::game::addon_entities::EntityDef> {
    crate::game::addon::get()?.entities.iter().find(|e| e.id == "minecraft:player" && !e.props.is_empty())
}

/// プレイヤーのプロパティ（runtime id → 値。行動パックが minecraft:player を上書きしたときの定義の並び。12/8）。
/// AddPlayer を作る所からも読むので、スレッドをまたげる形にする
static PLAYER_PROPS: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<u64, Vec<PVal>>>> = std::sync::LazyLock::new(Default::default);

fn player_props() -> std::sync::MutexGuard<'static, std::collections::HashMap<u64, Vec<PVal>>> {
    PLAYER_PROPS.lock().unwrap_or_else(|e| e.into_inner())
}

type Wire = (Vec<(u32, i32)>, Vec<(u32, f32)>);

fn wire_of(e: &crate::game::addon_entities::EntityDef, vals: &[PVal], only: Option<&std::collections::BTreeSet<usize>>) -> Wire {
    let (mut ints, mut floats) = (vec![], vec![]);
    for (i, (p, v)) in e.props.iter().zip(vals).enumerate() {
        if !p.sync || only.is_some_and(|o| !o.contains(&i)) {
            continue;
        }
        match v {
            PVal::I(x) => ints.push((p.net_index, *x)),
            PVal::F(x) => floats.push((p.net_index, *x)),
        }
    }
    (ints, floats)
}

/// AddPlayer に入れるプロパティ（BDS 1.26.66: 同期するものを全部、書いていなければ既定の値。12/8 pp-probe）
pub(crate) fn player_props_wire(rid: u64) -> Option<Wire> {
    let e = player_def()?;
    let vals = player_props().get(&rid).cloned().unwrap_or_else(|| e.default_props());
    Some(wire_of(e, &vals, None))
}

/// 抜けた人のプロパティを忘れる
pub(crate) fn player_props_forget(rid: u64) {
    player_props().remove(&rid);
}

pub(crate) fn flush_props(w: &mut W) {
    // プレイヤー: BDS 1.26.66 は、この tick に setProperty した名前だけ（同じ値でも）を、メタデータなしの SetActorData で
    // 本人とまわりへ送る。tick はその人の入力の tick（12/8 pp-probe）
    let pq = PENDING_PLAYER_PROPS.with(|q| std::mem::take(&mut *q.borrow_mut()));
    if !pq.is_empty() {
        if let Some(e) = player_def() {
            let mut touched: std::collections::BTreeMap<u64, std::collections::BTreeSet<usize>> = Default::default();
            {
                let mut m = player_props();
                for (rid, i, v) in pq {
                    let vals = m.entry(rid).or_insert_with(|| e.default_props());
                    if let Some(x) = vals.get_mut(i) {
                        *x = v;
                        if e.props[i].sync {
                            touched.entry(rid).or_default().insert(i);
                        }
                    }
                }
            }
            for (rid, idx) in touched {
                let Some(vals) = player_props().get(&rid).cloned() else { continue };
                let Some((dim, ctick)) = w.sessions.values().find(|s| s.runtime_id == rid).map(|s| (s.dim, s.client_tick)) else { continue };
                let (ints, floats) = wire_of(e, &vals, Some(&idx));
                let pk = crate::proto::packets::packet(crate::proto::packets::id5::SET_ACTOR_DATA, |w| {
                    w.varu64(rid);
                    w.varu32(0); // メタデータなし
                    w.varu32(ints.len() as u32);
                    for (i, v) in &ints {
                        w.varu32(*i).vari32(*v);
                    }
                    w.varu32(floats.len() as u32);
                    for (i, v) in &floats {
                        w.varu32(*i).f32(*v);
                    }
                    w.varu64(ctick);
                });
                let to: Vec<_> = w.sessions.iter().filter(|(_, s)| s.runtime_id == rid || s.dim == dim).map(|(&c, _)| c).collect();
                for c in to {
                    w.out.push(c, pk.clone());
                }
            }
        }
    }
    let q = PENDING_PROPS.with(|q| std::mem::take(&mut *q.borrow_mut()));
    for (rid, i, v) in q {
        let Some(m) = w.ents.mobs.list.get_mut(&rid) else { continue };
        let Some(e) = m.def().custom.and_then(crate::game::mobs::custom::entity) else { continue };
        let sync = e.props.get(i).is_some_and(|p| p.sync);
        if let Some(slot) = m.props.get_mut(i) {
            if *slot != v {
                *slot = v;
                if sync {
                    m.meta_dirty = true;
                }
            }
        }
    }
}
