//! N.w1_*（受け持ち 1: ワールド・ブロックの残り）。登録は host/mod.rs の PARTS。JS 側は js/api/45-world1.js と 99-world1-ev.js。
//!
//! - ブロックの性質（水を含められるか・光・地図の色・タグ）は rid ごとに 1 回だけ返し、JS の BlockPermutation が覚える。
//! - 明るさ・バイオーム・水を含んでいるか は 1 回の呼び出しで数 1 つだけ返す（文字やオブジェクトを作らない）。
//! - ゲームルール・天気の変化（gameRuleChange・weatherChange）は tick（`tick`）で前と比べる。購読しているときだけ。
//! - 構造物の中身（Structure.getBlockPermutation・setBlockPermutation・createEmpty）は、ここで写しを持って直し、保存するときに書く。

use super::*;
use crate::game::ticking::kind;
use serde_json::json;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
type J = serde_json::Value;

/// JS の時間切れ（mod.rs の interrupt handler が立てる）
pub(crate) static WATCHDOG: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

thread_local! {
    /// スクリプトが直している構造物（名前 → 中身）。saveToWorld・place の前に書く
    static EDIT: RefCell<HashMap<String, crate::game::structures::Structure>> = RefCell::new(HashMap::new());
    /// 前の tick のゲームルール・天気（変わったら gameRuleChange・weatherChange）
    static PREV: RefCell<Option<(Vec<(String, crate::game::survival::RuleValue)>, u8)>> = const { RefCell::new(None) };
}

fn world_root(w: &W) -> Option<std::path::PathBuf> {
    Some(w.shared.players_dir.parent()?.to_path_buf())
}

/// NBT → JSON（ブロックエンティティを JS で読む）
pub(crate) fn nbt_json(v: &Nbt) -> serde_json::Value {
    match v {
        Nbt::Byte(b) => (*b as i64).into(),
        Nbt::Short(n) => (*n as i64).into(),
        Nbt::Int(n) => (*n as i64).into(),
        Nbt::Long(n) => (*n as f64).into(),
        Nbt::Float(f) => (*f as f64).into(),
        Nbt::Double(f) => (*f).into(),
        Nbt::String(s) => s.clone().into(),
        Nbt::ByteArray(a) => a.iter().map(|&b| serde_json::Value::from(b as i64)).collect(),
        Nbt::IntArray(a) => a.iter().map(|&b| serde_json::Value::from(b as i64)).collect(),
        Nbt::LongArray(a) => a.iter().map(|&b| serde_json::Value::from(b as f64)).collect(),
        Nbt::List(_, l) => l.iter().map(nbt_json).collect(),
        Nbt::Compound(c) => serde_json::Value::Object(c.0.iter().map(|(k, v)| (k.clone(), nbt_json(v))).collect()),
    }
}

/// バニラのブロックのタグ（BDS の getTags）と、独自ブロックの tag:*・minecraft:tags
pub(super) fn block_tags(sh: &crate::game::session::Shared, rid: u32, name: &str) -> Vec<String> {
    let mut t: Vec<String> = vec![];
    if let Some(nbt) = sh.block_entries.iter().find(|(n, _)| n == name).map(|(_, c)| c) {
        if let Some(Nbt::List(_, l)) = nbt.get("blockTags") {
            t.extend(l.iter().filter_map(|v| if let Nbt::String(s) = v { Some(s.clone()) } else { None }));
        }
        return t;
    }
    // バニラは BDS から書き出した表そのまま（data/vanilla/1.26.66/block_tags.txt。1.26.70.3 の全 1,507 種とも一致。12/22 まで名前から
    // 推し量っていて 703 種が違った: 階段の cornerable_stairs・木の扉の wood などが無く、石レンガなどに無い stone が付いていた）
    let _ = rid;
    t.extend(crate::game::bp::block::vanilla_tags_of(name.strip_prefix("minecraft:").unwrap_or(name)).iter().map(|x| x.to_string()));
    t.sort();
    t.dedup();
    t
}

fn rule_values(w: &W) -> Vec<(String, crate::game::survival::RuleValue)> {
    let rules = &w.shared.body.gamerules;
    crate::game::world_state::bds_rules().iter().map(|(k, d)| (k.clone(), rules.get(k).unwrap_or(*d))).collect()
}

fn weather_now(w: &W) -> u8 {
    let wt = w.shared.ws.weather.lock().unwrap();
    if wt.thunder {
        2
    } else if wt.rain {
        1
    } else {
        0
    }
}

fn rule_json(v: crate::game::survival::RuleValue) -> serde_json::Value {
    match v {
        crate::game::survival::RuleValue::Bool(b) => b.into(),
        crate::game::survival::RuleValue::Int(i) => i.into(),
    }
}

/// 毎 tick（script::tick の中）。gameRuleChange・weatherChange（before は止めたら元へ戻す）
pub(crate) fn tick(w: &mut W) {
    use crate::script::events::{after, before, wants};
    super::blockcomp::tick(w);
    trip_wire(w);
    // 前の tick に時間切れで止めた JS があれば watchdogTerminate（止めるのは JS の実行だけで、サーバーは止めない）
    if WATCHDOG.swap(false, std::sync::atomic::Ordering::Relaxed) {
        let b = bit("SystemBeforeEvents.watchdogTerminate");
        if wants(b) {
            let _ = before(b, json!({ "reason": "Hang" }));
        }
    }
    let gr = bit("WorldAfterEvents.gameRuleChange");
    let wa = bit("WorldAfterEvents.weatherChange");
    let wb = bit("WorldBeforeEvents.weatherChange");
    if !(wants(gr) || wants(wa) || wants(wb)) {
        PREV.with(|p| *p.borrow_mut() = None);
        return;
    }
    let rules = if wants(gr) { rule_values(w) } else { vec![] };
    let wt = weather_now(w);
    let prev = PREV.with(|p| p.borrow_mut().replace((rules.clone(), wt)));
    let Some((old_rules, old_wt)) = prev else { return };
    if wants(gr) && !old_rules.is_empty() {
        for ((k, a), (_, b)) in old_rules.iter().zip(rules.iter()) {
            if a != b {
                after(gr, json!({ "rule": k, "value": rule_json(*b) }));
            }
        }
    }
    if wt != old_wt {
        const N: [&str; 3] = ["Clear", "Rain", "Thunder"];
        let dur = w.shared.ws.weather.lock().unwrap().timer;
        if wants(wb) {
            // FRAME を借りる before と同じ形（読むだけ）。止めたら元の天気へ
            let r = before(wb, json!({ "prev": N[old_wt as usize], "now": N[wt as usize], "dur": dur }));
            if r.as_ref().is_some_and(|j| j["cancel"].as_bool() == Some(true)) {
                commands::set_weather(w, old_wt >= 1, old_wt >= 2, 6000);
                PREV.with(|p| p.borrow_mut().as_mut().map(|x| x.1 = old_wt));
                return;
            }
            if let Some(j) = r {
                let want = N.iter().position(|n| j["now"].as_str() == Some(n)).unwrap_or(wt as usize) as u8;
                let d = j["dur"].as_i64().unwrap_or(dur as i64) as i32;
                if want != wt || d != dur as i32 {
                    commands::set_weather(w, want >= 1, want >= 2, d.max(1));
                    PREV.with(|p| p.borrow_mut().as_mut().map(|x| x.1 = want));
                }
            }
        }
        if wants(wa) {
            for dim in 0..1 {
                after(wa, json!({ "d": dim, "prev": N[old_wt as usize], "now": N[weather_now(w) as usize] }));
            }
        }
    }
}

/// EMITTED の中の位置（events.rs の wants・after に渡す番号）
pub(crate) fn bit(name: &str) -> usize {
    thread_local! {
        static B: RefCell<HashMap<&'static str, usize>> = RefCell::new(HashMap::new());
    }
    B.with(|b| {
        if let Some(&i) = b.borrow().get(name) {
            return i;
        }
        let first = crate::script::EMITTED.iter().position(|k| *k == "WorldAfterEvents.entityDie").unwrap_or(0);
        let (i, k) = crate::script::EMITTED.iter().enumerate().find(|(_, k)| **k == name).map(|(i, k)| (i - first, *k)).unwrap_or((127, "?"));
        b.borrow_mut().insert(k, i);
        i
    })
}

fn structure_mut<R>(w: &W, name: &str, f: impl FnOnce(&mut crate::game::structures::Structure) -> R) -> Option<R> {
    EDIT.with(|e| {
        let mut e = e.borrow_mut();
        if !e.contains_key(name) {
            let s = crate::game::structures::load(w.shared, &world_root(w)?, name)?;
            e.insert(
                name.to_string(),
                crate::game::structures::Structure { size: s.size, blocks: s.blocks.clone(), blocks2: s.blocks2.clone(), block_entities: s.block_entities.clone(), entities: s.entities.clone() },
            );
        }
        e.get_mut(name).map(f)
    })
}

/// 直した構造物をワールドへ書く（あれば）
fn flush_structure(w: &W, name: &str) -> bool {
    let Some(root) = world_root(w) else { return false };
    let bytes = EDIT.with(|e| e.borrow().get(name).map(|s| crate::game::structures::encode(s, [0, 0, 0], w.shared)));
    match bytes {
        Some(b) => crate::game::structures::save_to_world(&root, name, &b).is_ok(),
        None => true,
    }
}

fn list_structures(dir: &std::path::Path, ns: Option<&str>, out: &mut Vec<String>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            if ns.is_none() {
                list_structures(&p, Some(&e.file_name().to_string_lossy()), out);
            }
        } else if let Some(stem) = p.file_stem().filter(|_| p.extension().is_some_and(|x| x == "mcstructure")) {
            out.push(format!("{}:{}", ns.unwrap_or("mystructure"), stem.to_string_lossy()));
        }
    }
}

pub(super) fn register<'js>(ctx: &Ctx<'js>, o: &Object<'js>, _p: &Pk) -> Result<()> {
    // rid → [水を含められる(0..3), 液体で壊れる(0..2), 光, 光の通しにくさ, 置き換えられる, 地図の色 RGB（無ければ -1）, タグ]
    o.set(
        "w1_binfo",
        Function::new(ctx.clone(), |c: Ctx<'js>, rid: f64| -> Result<Value<'js>> {
            let Some(sh) = crate::script::shared() else { return Ok(Value::new_null(c.clone())) };
            let rid = rid as u32;
            let Some(b) = sh.blocks.by_hash(rid) else { return Ok(Value::new_null(c.clone())) };
            let i = kind::kinds(sh).get(rid);
            let rgb = crate::game::maps::map_rgb(&b.name).map(|c| ((c[0] as i64) << 16 | (c[1] as i64) << 8 | c[2] as i64) as f64).unwrap_or(-1.0);
            let j = json!([i.disp, i.removable, i.light, i.diffuse, i.replaceable, rgb, block_tags(sh, rid, &b.name)]);
            c.json_parse(j.to_string())
        })?,
    )?;
    // 水を含んでいるか（2 層目が水）。set: -1 読むだけ・0 抜く・1 入れる。読めなければ -1
    o.set(
        "w1_wl",
        Function::new(ctx.clone(), |dim: f64, x: f64, y: f64, z: f64, set: f64| -> f64 {
            with_w(|w| {
                let p = [x.floor() as i32, y.floor() as i32, z.floor() as i32];
                let _d = crate::game::dim::enter(dim as i32);
                let sh = w.shared;
                let world = sh.world()?;
                if !world.y_ok(p[1]) {
                    return None;
                }
                let (_, l2) = world.layers_at(p, &sh.blocks, sh.air, sh.fallback_block)?;
                let wet = sh.blocks.by_hash(l2).is_some_and(|b| b.name.ends_with("water"));
                if set < 0.0 || (set > 0.0) == wet {
                    return Some(wet as i32 as f64);
                }
                let nr = if set > 0.0 { sh.blocks.default_of("minecraft:water")?.network_hash } else { sh.air };
                if !world.set_block_layer(p, 1, nr, &sh.blocks, sh.air, sh.fallback_block) {
                    return None;
                }
                let pkt = crate::game::ticking::update_block(p, nr, 1);
                w.out.broadcast(w.sessions, &pkt, None);
                Some((set > 0.0) as i32 as f64)
            })
            .flatten()
            .unwrap_or(-1.0)
        })?,
    )?;
    // 明るさ（kind: 0 合わせた明るさ・1 空・2 ブロック）。読めなければ -1
    o.set(
        "w1_light",
        Function::new(ctx.clone(), |dim: f64, x: f64, y: f64, z: f64, which: f64| -> f64 {
            with_w(|w| {
                let p = [x.floor() as i32, y.floor() as i32, z.floor() as i32];
                let dim = dim as i32;
                let sh = w.shared;
                let world = sh.world_in(dim)?;
                if !world.y_ok(p[1]) {
                    return Some(if p[1] > 0 && dim == 0 { 15.0 } else { 0.0 });
                }
                Some(script_light(world, sh, dim, p, which as i32) as f64)
            })
            .flatten()
            .unwrap_or(-1.0)
        })?,
    )?;
    // バイオームの番号（読めなければ -1）。名前の表は w1_biomes（biomes.json: 名前 → [番号, タグ]）
    o.set(
        "w1_biome",
        Function::new(ctx.clone(), |dim: f64, x: f64, y: f64, z: f64| -> f64 {
            with_w(|w| {
                let dim = dim as i32;
                if dim == 1 {
                    return Some(8.0); // hell
                }
                if dim == 2 {
                    return Some(9.0); // the_end
                }
                let _d = crate::game::dim::enter(dim);
                crate::game::mobs::spawn::biome_at(w.shared, [x.floor() as i32, y.floor() as i32, z.floor() as i32]).map(|b| b as f64)
            })
            .flatten()
            .unwrap_or(-1.0)
        })?,
    )?;
    // 生成の仕組み（気候の雑音）から、バイオームに一番近い地点を探す（Dimension.calculateClosestBiomeFromSeed 用）。
    // 返すのは "[x,y,z]" か ""。雑音の種はこのワールドのものだけ（任意の種では計算できない）。バニラの地形のワールドだけ
    o.set(
        "w1_locate_biome",
        Function::new(ctx.clone(), |dim: f64, name: String, x: f64, z: f64, radius: f64, step: f64| -> String {
            let Some((_, want)) = crate::game::mobs::spawn::biome_id_of(&name) else { return String::new() };
            match crate::worldgen::server::locate_biome(dim as i32, want, x.floor() as i32, z.floor() as i32, (radius as i32).clamp(16, 6400), (step as i32).clamp(4, 256)) {
                Some(p) => format!("[{},{},{}]", p[0], p[1], p[2]),
                None => String::new(),
            }
        })?,
    )?;
    o.set("w1_biomes", Function::new(ctx.clone(), || -> &'static str { crate::game::bp::biome::script_json() })?)?;
    // ゲームルール（[名前, 値] の並び）
    o.set(
        "w1_rules",
        Function::new(ctx.clone(), |c: Ctx<'js>| -> Result<Value<'js>> {
            let j = with_w(|w| serde_json::Value::Array(rule_values(w).into_iter().map(|(k, v)| json!([k, rule_json(v)])).collect())).unwrap_or_default();
            c.json_parse(j.to_string())
        })?,
    )?;
    // [難易度, シード（文字）, チート]
    o.set(
        "w1_info",
        Function::new(ctx.clone(), |c: Ctx<'js>| -> Result<Value<'js>> {
            let j = with_w(|w| json!([w.shared.body.difficulty(), w.shared.config.level_seed.to_string(), crate::game::cmd_extra::cheats(&w.shared.config)])).unwrap_or_default();
            c.json_parse(j.to_string())
        })?,
    )?;
    // ブロックエンティティ（JSON の文字。無ければ null）
    o.set(
        "w1_be",
        Function::new(ctx.clone(), |c: Ctx<'js>, dim: f64, x: f64, y: f64, z: f64| -> Result<Value<'js>> {
            let j = with_w(|w| {
                let sh = w.shared;
                let be = sh.world_in(dim as i32)?.block_entity([x.floor() as i32, y.floor() as i32, z.floor() as i32], &sh.blocks, sh.fallback_block)?;
                Some(nbt_json(&Nbt::Compound(be)).to_string())
            })
            .flatten();
            match j {
                Some(j) => j.into_js(&c),
                None => Ok(Value::new_null(c.clone())),
            }
        })?,
    )?;
    // ブロックエンティティの値を書く（ジュークボックスの円盤・大釜の色など）。kind: "record"（JSON の持ち物か null）・"color"（ARGB）・"potion"（番号）
    o.set(
        "w1_be_set",
        Function::new(ctx.clone(), |dim: f64, x: f64, y: f64, z: f64, kind_: String, v: Option<String>| -> bool {
            with_w(|w| {
                let p = [x.floor() as i32, y.floor() as i32, z.floor() as i32];
                let _d = crate::game::dim::enter(dim as i32);
                let sh = w.shared;
                let world = sh.world()?;
                let mut be = world.block_entity(p, &sh.blocks, sh.fallback_block).unwrap_or_default();
                match kind_.as_str() {
                    "record" => {
                        if be.str("id").is_none() {
                            be.insert("id", Nbt::String("Jukebox".into()));
                        }
                        match v.as_deref().and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok()).and_then(|j| super::inventory::item_from_json(w, &j)) {
                            Some(st) => {
                                be.insert("RecordItem", Nbt::Compound(crate::game::inventory::stack_to_nbt(&st, 0, &sh.tables, &sh.blocks)));
                            }
                            None => {
                                be.0.retain(|(k, _)| k != "RecordItem");
                            }
                        }
                    }
                    "color" => {
                        if be.str("id").is_none() {
                            be.insert("id", Nbt::String("Cauldron".into()));
                        }
                        let c = v.as_deref().and_then(|s| s.parse::<i64>().ok()).unwrap_or(-1);
                        if c < 0 {
                            be.0.retain(|(k, _)| k != "CustomColor");
                        } else {
                            be.insert("CustomColor", Nbt::Int(c as u32 as i32));
                        }
                    }
                    // 額縁の中身（BDS 1.26.70.3: 1 個だけ入る・入れると向きは 0 に戻る）。null で空
                    "frame" | "glow_frame" => {
                        be.insert("id", Nbt::String(if kind_ == "frame" { "ItemFrame" } else { "GlowItemFrame" }.into()));
                        match v.as_deref().and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok()).and_then(|j| super::inventory::item_from_json(w, &j)) {
                            Some(mut st) => {
                                st.count = 1;
                                let mut nbt = crate::game::inventory::stack_to_nbt(&st, 0, &sh.tables, &sh.blocks);
                                nbt.0.retain(|(k, _)| k != "Slot");
                                be.insert("Item", Nbt::Compound(nbt));
                                be.insert("ItemDropChance", Nbt::Float(1.0));
                            }
                            None => {
                                be.0.retain(|(k, _)| k != "Item");
                            }
                        }
                        be.insert("ItemRotation", Nbt::Float(0.0));
                    }
                    // クラフターの止めたマス（disabled_slots のビット）
                    "crafter_disabled" => {
                        if be.str("id").is_none() {
                            be.insert("id", Nbt::String("Crafter".into()));
                        }
                        be.insert("disabled_slots", Nbt::Short(v.as_deref().and_then(|s| s.parse::<i16>().ok()).unwrap_or(0) & 0x1ff));
                    }
                    // 額縁の向き（度。45 刻み）
                    "frame_rot" => {
                        if be.str("id").is_none() {
                            return None;
                        }
                        be.insert("ItemRotation", Nbt::Float(v.as_deref().and_then(|s| s.parse::<f32>().ok()).unwrap_or(0.0)));
                    }
                    "potion" => {
                        if be.str("id").is_none() {
                            be.insert("id", Nbt::String("Cauldron".into()));
                        }
                        be.insert("PotionId", Nbt::Short(v.as_deref().and_then(|s| s.parse::<i16>().ok()).unwrap_or(-1)));
                        be.insert("PotionType", Nbt::Short(0));
                    }
                    _ => return None,
                }
                world.set_block_entity(p, Some(be.clone()), &sh.blocks, sh.fallback_block);
                let mut b = be;
                b.insert("x", Nbt::Int(p[0]));
                b.insert("y", Nbt::Int(p[1]));
                b.insert("z", Nbt::Int(p[2]));
                let pkt = crate::game::blocks::block_actor_data(p, &b);
                w.out.broadcast(w.sessions, &pkt, None);
                Some(true)
            })
            .flatten()
            .unwrap_or(false)
        })?,
    )?;
    // 経験値のオーブ
    o.set(
        "w1_xp",
        Function::new(ctx.clone(), |dim: f64, x: f64, y: f64, z: f64, n: f64| {
            with_w(|w| {
                let _d = crate::game::dim::enter(dim as i32);
                let n = (n as i32).clamp(1, 1 << 20);
                w.ents.orbs.spawn(w.shared, w.sessions, w.out, [x as f32, y as f32, z as f32], n, w.rng);
            });
        })?,
    )?;
    // 状態の名前 → 取りうる値（BlockStates）。並びと値は BDS 1.26.66 で撮った表（data/block_states_list.json。消えた状態 color なども入る）、
    // その後ろに表に無い状態（アドオンのブロック）を全部のブロックから集めて足す。JSON.parse は並びを保つ。
    o.set(
        "w1_states",
        Function::new(ctx.clone(), |c: Ctx<'js>| -> Result<Value<'js>> {
            let Some(sh) = crate::script::shared() else { return Ok(Value::new_null(c.clone())) };
            let bds: Vec<(String, Vec<serde_json::Value>)> = serde_json::from_str(include_str!("../../../data/block_states_list.json")).unwrap_or_default();
            let mut extra: Vec<(String, Vec<serde_json::Value>)> = vec![];
            for b in &sh.blocks.states {
                for (k, v) in states_json(&b.states).as_object().into_iter().flatten() {
                    if bds.iter().any(|(n, _)| n == k) {
                        continue;
                    }
                    let i = match extra.iter().position(|(n, _)| n == k) {
                        Some(i) => i,
                        None => {
                            extra.push((k.clone(), vec![]));
                            extra.len() - 1
                        }
                    };
                    if !extra[i].1.contains(v) {
                        extra[i].1.push(v.clone());
                    }
                }
            }
            let mut out = String::from("{");
            for (i, (k, v)) in bds.iter().chain(extra.iter()).enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&format!("{}:{}", serde_json::to_string(k).unwrap_or_default(), serde_json::to_string(v).unwrap_or_default()));
            }
            out.push('}');
            c.json_parse(out)
        })?,
    )?;
    // ---- server-admin の dedicatedServer（サーバーのコマンドを通す。設定ファイルはこのサーバーの root のもの） ----
    // what: "allow_list"（[有効, 名前…]）・"allow add|remove <名前>"・"allow reload"・"perm reload"・"save hold|query|resume"・"stop"
    // → [成功 0/1, 最後の文, 文の並び]
    o.set(
        "w1_adm",
        Function::new(ctx.clone(), |what: String| -> String {
            with_w(|w| {
                if what == "allow_list" {
                    let cfg = &w.shared.config;
                    let names: Vec<String> = cfg.allowlist.read().unwrap().iter().map(|e| e.name.clone()).collect();
                    return json!([cfg.allow_list, names]).to_string();
                }
                let line = match what.split_once(' ') {
                    Some(("allow", rest)) => format!("allowlist {rest}"),
                    Some(("perm", rest)) => format!("permission {rest}"),
                    Some(("save", rest)) => format!("save {rest}"),
                    _ if what == "stop" => "stop".to_string(),
                    _ => return r#"[0,"",[]]"#.to_string(),
                };
                let mut o = commands::Out::default();
                commands::run_line(w, &server_ctx(0), &line, &mut o);
                let msgs: Vec<&String> = o.msgs.iter().map(|m| &m.0).collect();
                json!([o.success.min(1), msgs.last().map(|s| s.as_str()).unwrap_or(""), msgs]).to_string()
            })
            .unwrap_or_else(|| r#"[0,"",[]]"#.to_string())
        })?,
    )?;
    // world.getPackSettings（このパックの manifest の settings の既定値）
    let uuid = _p.uuid.clone();
    o.set(
        "w1_settings",
        Function::new(ctx.clone(), move |c: Ctx<'js>| -> Result<Value<'js>> {
            let j = SETTINGS.lock().unwrap().get(&uuid).cloned().unwrap_or_else(|| json!({}));
            c.json_parse(j.to_string())
        })?,
    )?;
    // ---- 測る（KARO_SCRIPT_PROF=1 のときだけ js/api/99-prof.js が使う） ----
    o.set("w1_prof", Function::new(ctx.clone(), || std::env::var_os("KARO_SCRIPT_PROF").is_some())?)?;
    // KARO_BEFORE_PROF=1 のときだけ js/api/99-hooks.js が before イベントの内訳を数える
    o.set("bprof", Function::new(ctx.clone(), || std::env::var_os("KARO_BEFORE_PROF").is_some())?)?;
    o.set(
        "w1_us",
        Function::new(ctx.clone(), || {
            static T0: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
            T0.get_or_init(std::time::Instant::now).elapsed().as_secs_f64() * 1e6
        })?,
    )?;
    // ---- ルートテーブル ----
    // ブロックのドロップ（tool は持ち物の JSON か null）→ 持ち物の JSON の並び
    o.set(
        "w1_loot_block",
        Function::new(ctx.clone(), |c: Ctx<'js>, rid: f64, tool: Option<String>| -> Result<Value<'js>> {
            let j = with_w(|w| {
                let held = tool.as_deref().and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok()).and_then(|j| super::inventory::item_from_json(w, &j));
                let (mut items, _) = w.shared.tables.drops_for(rid as u32, held.as_ref(), w.rng);
                // 表だけを振るこの口は、壊したときに足される分を返さない: 満杯のコンポスターは骨粉なし・カメの卵は何個でも 1 つ
                // （BDS 1.26.70.3 12/23・bp/KaroLaH・KaroLaS。実際に壊すと骨粉 1・卵 3 つが落ちる＝KaroLaB・KaroLaD。items.rs はそのまま）
                match crate::game::blocks::state::short(&w.shared.blocks, rid as u32) {
                    "composter" => items.retain(|s| w.shared.tables.info(s.id).is_none_or(|i| i.name != "minecraft:bone_meal")),
                    "turtle_egg" => items.iter_mut().for_each(|s| s.count = 1),
                    _ => {}
                }
                serde_json::Value::Array(items.iter().map(|s| super::inventory::item_json(w, s)).collect())
            })
            .unwrap_or_default();
            c.json_parse(j.to_string())
        })?,
    )?;
    // 表を振る（道は "loot_tables/…json"。無ければ null）。entity なら種類の名前からその表
    o.set(
        "w1_loot_table",
        Function::new(ctx.clone(), |c: Ctx<'js>, path: String, entity: bool, looting: f64, by_player: bool| -> Result<Value<'js>> {
            let j = with_w(|w| {
                let t = crate::game::mobs::tables();
                let path = if entity { t.defs.get(t.find(&path)?)?.loot.clone()? } else { path };
                if !t.has_loot(&path) {
                    return None;
                }
                let ctx = crate::game::mobs::defs::LootCtx { killed_by_player: by_player, looting: looting as i32, on_fire: false, color: 0, difficulty: w.shared.body.difficulty(), luck: 0 };
                let items = t.roll(&path, &ctx, &w.shared.tables, w.rng);
                Some(serde_json::Value::Array(items.iter().map(|s| super::inventory::item_json(w, s)).collect()))
            })
            .flatten();
            match j {
                Some(j) => c.json_parse(j.to_string()),
                None => Ok(Value::new_null(c.clone())),
            }
        })?,
    )?;
    // 浮かぶ文字を送る（to が空なら、その次元の全員）
    o.set(
        "w1_shape",
        Function::new(ctx.clone(), |json: String| {
            let Ok(sh) = serde_json::from_str::<J>(&json) else { return };
            note_shape(&sh);
            let pkt = shape_packet(&sh);
            with_w(|w| match sh["to"].as_array() {
                Some(to) if !to.is_empty() => {
                    for id in to.iter().filter_map(|v| v.as_str()) {
                        if let Some(cn) = player_conn(w, id) {
                            w.out.push(cn, &pkt);
                        }
                    }
                }
                _ => {
                    let _d = crate::game::dim::enter(sh["d"].as_i64().unwrap_or(0) as i32);
                    w.out.broadcast(w.sessions, &pkt, None);
                }
            });
        })?,
    )?;
    // その位置にできた構造物（統合版の名前 MinecraftFeatureTypes へ寄せる）
    o.set(
        "w1_gen_structs",
        Function::new(ctx.clone(), |dim: i32, x: i32, y: i32, z: i32| -> Vec<String> {
            let mut v: Vec<String> = crate::worldgen::server::structures_at(dim, x, y, z).iter().map(|k| bedrock_feature(k)).collect();
            v.dedup();
            v
        })?,
    )?;
    // gametest の SculkSpreader.addCursorsWithOffset: 触媒のまわりへ広げる（倒れたモブの経験値と同じ扱い）
    o.set(
        "w1_sculk",
        Function::new(ctx.clone(), |dim: i32, x: f64, y: f64, z: f64, charge: i32| {
            if let Ok(mut q) = crate::game::mobs::sculk::EXTRA_CHARGE.lock() {
                if q.len() < 64 && charge > 0 {
                    q.push((dim, [x as f32, y as f32, z as f32], charge.min(1000)));
                }
            }
        })?,
    )?;
    // gametest の Test.setTntFuse（火のついた TNT の残り tick）。TNT でなければ false
    o.set(
        "w1_tnt_fuse",
        Function::new(ctx.clone(), |id: String, n: i32| -> bool {
            let Some(rid) = st(|x| x.rid_of.get(&id).copied()).flatten().or_else(|| id.parse().ok()) else { return false };
            with_w(|w| match w.ents.mobs.tnt.get_mut(&rid) {
                Some(t) => {
                    t.fuse = n.max(0) as u32;
                    true
                }
                None => false,
            })
            .unwrap_or(false)
        })?,
    )?;
    // gametest の getPlayerSkin: {arm: 0 細い・1 太い, color: ARGB か null, pieces: [[id, 種類の番号, パック, 既定か, 商品]]}。
    // プレイヤーから届いた persona の部品は読み捨てているので、部品が分かるのは SimulatedPlayer.setSkin のものだけ
    o.set(
        "w1_skin",
        Function::new(ctx.clone(), |id: String| -> String {
            with_w(|w| {
                let s = w.sessions.get(&player_conn(w, &id)?)?;
                let k = &s.skin;
                let pieces: Vec<serde_json::Value> = k.persona_pieces.iter().map(|p| json!([p.id, p.kind, uuid_str(p.pack), p.default, p.product])).collect();
                Some(json!({ "arm": k.arm_size, "color": (k.skin_colour != 0).then_some(k.skin_colour), "pieces": pieces }).to_string())
            })
            .flatten()
            .unwrap_or_else(|| r#"{"arm":1,"color":null,"pieces":[]}"#.into())
        })?,
    )?;
    // DimensionRegistry.registerCustomDimension の一覧（登録のたびに全部を渡す）
    o.set(
        "w1_custom_dims",
        Function::new(ctx.clone(), |ids: Vec<String>| {
            let mut g = CUSTOM_DIMS.lock().unwrap();
            for id in ids {
                if !g.contains(&id) {
                    g.push(id);
                }
            }
        })?,
    )?;
    // packetSend を購読した（names は monitoredPacketIds。知らない名前を返す）
    o.set("w1_pk_watch", Function::new(ctx.clone(), |names: Vec<String>| -> Vec<String> { pk_watch(&names) })?)?;
    // 表の元の JSON（無ければ null）
    o.set(
        "w1_loot_json",
        Function::new(ctx.clone(), |c: Ctx<'js>, path: String| -> Result<Value<'js>> {
            match loot_raw(&path) {
                Some(j) => c.json_parse(j.to_string()),
                None => Ok(Value::new_null(c.clone())),
            }
        })?,
    )?;
    o.set("w1_loot_has", Function::new(ctx.clone(), |path: String| -> bool { crate::game::mobs::tables().has_loot(&path) })?)?;
    // ---- 構造物 ----
    // 位置のブロック [rid（空は -1）, 2 層目（無ければ -1）]。外なら null
    o.set(
        "w1_sblock",
        Function::new(ctx.clone(), |c: Ctx<'js>, name: String, x: f64, y: f64, z: f64| -> Result<Value<'js>> {
            let r = with_w(|w| {
                structure_mut(w, &name, |s| {
                    let (x, y, z) = (x as i32, y as i32, z as i32);
                    if x < 0 || y < 0 || z < 0 || x >= s.size[0] || y >= s.size[1] || z >= s.size[2] {
                        return None;
                    }
                    let i = s.idx(x, y, z);
                    Some(vec![s.blocks.get(i).copied().flatten().map(|r| r as f64).unwrap_or(-1.0), s.blocks2.get(i).copied().flatten().map(|r| r as f64).unwrap_or(-1.0)])
                })
                .flatten()
            })
            .flatten();
            match r {
                Some(v) => v.into_js(&c),
                None => Ok(Value::new_null(c.clone())),
            }
        })?,
    )?;
    // 位置のブロックを変える（rid < 0 は空。wl: 水を含める）
    o.set(
        "w1_sset",
        Function::new(ctx.clone(), |name: String, x: f64, y: f64, z: f64, rid: f64, wl: bool| -> bool {
            with_w(|w| {
                let water = w.shared.blocks.default_of("minecraft:water").map(|b| b.network_hash);
                structure_mut(w, &name, |s| {
                    let (x, y, z) = (x as i32, y as i32, z as i32);
                    if x < 0 || y < 0 || z < 0 || x >= s.size[0] || y >= s.size[1] || z >= s.size[2] {
                        return false;
                    }
                    let i = s.idx(x, y, z);
                    s.blocks[i] = (rid >= 0.0).then_some(rid as u32);
                    s.blocks2[i] = if wl { water } else { None };
                    s.block_entities.remove(&i);
                    true
                })
            })
            .flatten()
            .unwrap_or(false)
        })?,
    )?;
    // 空の構造物を作る（すでにあれば false）
    o.set(
        "w1_snew",
        Function::new(ctx.clone(), |name: String, sx: f64, sy: f64, sz: f64| -> bool {
            with_w(|w| {
                let exists = EDIT.with(|e| e.borrow().contains_key(&name)) || world_root(w).and_then(|r| crate::game::structures::load(w.shared, &r, &name)).is_some();
                if exists {
                    return false;
                }
                let size = [(sx as i32).clamp(1, 64), (sy as i32).clamp(1, 384), (sz as i32).clamp(1, 64)];
                let n = (size[0] * size[1] * size[2]) as usize;
                EDIT.with(|e| {
                    e.borrow_mut().insert(name, crate::game::structures::Structure { size, blocks: vec![None; n], blocks2: vec![None; n], block_entities: HashMap::new(), entities: vec![] })
                });
                true
            })
            .unwrap_or(false)
        })?,
    )?;
    // 直したものをワールドへ書く（直していなければ何もしない）。as_name があれば別の名前で
    o.set(
        "w1_ssave",
        Function::new(ctx.clone(), |name: String, as_name: Option<String>| -> bool {
            with_w(|w| {
                if let Some(n) = as_name.filter(|n| *n != name) {
                    let ok = structure_mut(w, &name, |_| ()).is_some();
                    if !ok {
                        return false;
                    }
                    EDIT.with(|e| {
                        let mut e = e.borrow_mut();
                        let s = e.get(&name).map(|s| crate::game::structures::Structure { size: s.size, blocks: s.blocks.clone(), blocks2: s.blocks2.clone(), block_entities: s.block_entities.clone(), entities: s.entities.clone() });
                        if let Some(s) = s {
                            e.insert(n.clone(), s);
                        }
                    });
                    return flush_structure(w, &n);
                }
                flush_structure(w, &name)
            })
            .unwrap_or(false)
        })?,
    )?;
    // 構造物を忘れる（消したとき）
    o.set(
        "w1_sforget",
        Function::new(ctx.clone(), |name: String| {
            EDIT.with(|e| e.borrow_mut().remove(&name));
            crate::game::structures::forget(&name);
        })?,
    )?;
    // 大きさ（直しているものも）。無ければ null
    o.set(
        "w1_ssize",
        Function::new(ctx.clone(), |c: Ctx<'js>, name: String| -> Result<Value<'js>> {
            let r = with_w(|w| structure_mut(w, &name, |s| s.size.to_vec())).flatten();
            match r {
                Some(v) => v.into_js(&c),
                None => Ok(Value::new_null(c.clone())),
            }
        })?,
    )?;
    // 構造物の名前の一覧（world: ワールドに保存したもの、でなければ行動パックのもの）
    o.set(
        "w1_sids",
        Function::new(ctx.clone(), |c: Ctx<'js>, world: bool| -> Result<Value<'js>> {
            let v = with_w(|w| {
                let mut out = vec![];
                if world {
                    if let Some(r) = world_root(w) {
                        list_structures(&r.join("structures"), None, &mut out);
                    }
                    EDIT.with(|e| out.extend(e.borrow().keys().cloned()));
                } else {
                    for d in ["behavior_packs", "development_behavior_packs"] {
                        if let Ok(rd) = std::fs::read_dir(w.shared.config.root.join(d)) {
                            for e in rd.flatten() {
                                list_structures(&e.path().join("structures"), None, &mut out);
                            }
                        }
                    }
                }
                out.sort();
                out.dedup();
                out
            })
            .unwrap_or_default();
            v.into_js(&c)
        })?,
    )?;
    Ok(())
}

/// レッドストーンの音から出す出来事（game/redstone/mod.rs の Fx::Sound から。購読が無ければ何もしない）
/// - piston.out / piston.in → pistonActivate（伸び切った・縮み切ったとき。BDS は動き始め）
/// - power.off（感圧板）→ pressurePlatePop（前の強さは分からないので、木・石は 15、重さで変わる板は 1）
pub(crate) fn redstone_sound(shared: &crate::game::session::Shared, dim: i32, name: &str, p: [i32; 3], data: i32) {
    use crate::script::events::{after, bdesc, wants};
    match name {
        "piston.out" | "piston.in" => {
            let b = bit("WorldAfterEvents.pistonActivate");
            if wants(b) {
                let rid = shared.world().and_then(|w| w.block_at(p, &shared.blocks, shared.air, shared.fallback_block)).unwrap_or(0);
                after(b, serde_json::json!({ "block": bdesc(shared, dim, p, rid), "ext": name == "piston.out" }));
            }
        }
        "power.off" => {
            let b = bit("WorldAfterEvents.pressurePlatePop");
            if wants(b) {
                let rid = data as u32;
                let n = crate::game::blocks::state::name(&shared.blocks, rid);
                if n.ends_with("pressure_plate") {
                    let prev = if n.contains("weighted") { 1 } else { 15 };
                    after(b, serde_json::json!({ "block": bdesc(shared, dim, p, rid), "prev": prev, "power": 0 }));
                }
            }
        }
        _ => {}
    }
}

/// tripWireTrip: プレイヤーの足がトリップワイヤーに入った tick に出す（モブ・アイテムはまだ見ない）
fn trip_wire(w: &mut W) {
    thread_local! {
        static ON: RefCell<HashSet<(i32, [i32; 3])>> = RefCell::new(HashSet::new());
    }
    let b = bit("WorldAfterEvents.tripWireTrip");
    if !crate::script::events::wants(b) {
        return;
    }
    let sh = w.shared;
    let mut now: HashSet<(i32, [i32; 3])> = HashSet::new();
    let mut srcs: HashMap<(i32, [i32; 3]), Vec<J>> = HashMap::new();
    for s in w.sessions.values().filter(|s| s.state == crate::game::session::State::InGame && !s.dead) {
        let feet = [s.position[0].floor() as i32, (s.position[1] - 1.62 + 0.01).floor() as i32, s.position[2].floor() as i32];
        let Some(rid) = sh.world_in(s.dim).and_then(|wd| wd.block_at(feet, &sh.blocks, sh.air, sh.fallback_block)) else { continue };
        if crate::game::blocks::state::name(&sh.blocks, rid) != "minecraft:trip_wire" {
            continue;
        }
        now.insert((s.dim, feet));
        srcs.entry((s.dim, feet)).or_default().push(crate::script::events::pdesc(s));
    }
    let old = ON.with(|o| std::mem::replace(&mut *o.borrow_mut(), now.clone()));
    for k in now.difference(&old) {
        let rid = sh.world_in(k.0).and_then(|wd| wd.block_at(k.1, &sh.blocks, sh.air, sh.fallback_block)).unwrap_or(0);
        crate::script::events::after(b, json!({ "block": crate::script::events::bdesc(sh, k.0, k.1, rid), "on": true, "src": srcs.remove(k).unwrap_or_default() }));
    }
}

// ---- world.getPackSettings（manifest.json の settings の既定値。プレイヤーが変えた値は ServerBoundPackSettingChange で直す） ----
// パケットを読む側（session）と JS の側の両方から触るので Mutex
static SETTINGS: std::sync::LazyLock<std::sync::Mutex<HashMap<String, J>>> = std::sync::LazyLock::new(Default::default);

/// mod.rs の script_packs から（パックの uuid と manifest の settings）
pub(crate) fn note_settings(uuid: &str, settings: &J) {
    let mut m = serde_json::Map::new();
    for e in settings.as_array().into_iter().flatten() {
        let Some(name) = e["name"].as_str() else { continue };
        let v = match e["type"].as_str() {
            Some("toggle") => J::Bool(e["default"].as_bool().unwrap_or(false)),
            Some("slider") => e["default"].as_f64().or_else(|| e["min"].as_f64()).map(J::from).unwrap_or(J::from(0)),
            Some("dropdown") => match &e["default"] {
                J::String(s) => J::String(s.clone()),
                // 番号で書いたものは options の名前へ
                J::Number(n) => e["options"].get(n.as_u64().unwrap_or(0) as usize).and_then(|o| o["name"].as_str()).map(|s| J::String(s.to_string())).unwrap_or(J::Null),
                _ => e["options"].get(0).and_then(|o| o["name"].as_str()).map(|s| J::String(s.to_string())).unwrap_or(J::Null),
            },
            _ => continue,
        };
        if !v.is_null() {
            m.insert(name.to_string(), v);
        }
    }
    SETTINGS.lock().unwrap().insert(uuid.to_string(), J::Object(m));
}

/// ルートテーブルの元の JSON（LootTable.pools 用。行動パック → バニラの bp → mobs.json の順に探す。めったに呼ばれないので覚えない）
fn loot_raw(path: &str) -> Option<J> {
    if path.contains("..") {
        return None;
    }
    if let Some(a) = crate::game::addon::get() {
        for p in a.packs.iter().rev() {
            if let Some(j) = std::fs::read(p.dir.join(path)).ok().and_then(|b| crate::game::addon::parse_json(&b)) {
                return Some(j);
            }
        }
    }
    if let Some(bp) = crate::data::vanilla().bp_dir.as_ref() {
        if let Some(j) = std::fs::read(bp.join(path)).ok().and_then(|b| crate::game::addon::parse_json(&b)) {
            return Some(j);
        }
    }
    let v: J = serde_json::from_slice(&crate::game::mobs::defs::raw_json()).ok()?;
    v.get("loot_tables")?.get(path).cloned()
}

// ---- server-net の packetSend・パケットの名前（受け持ち 1）----

/// PacketId の名前（@minecraft/server-net の PacketId。番号は gophertunnel v1.63 の id.go から）
pub(crate) const PACKET_IDS: &[(u32, &str)] = &[
    (1, "LoginPacket"),
    (2, "PlayStatusPacket"),
    (3, "ServerToClientHandshakePacket"),
    (4, "ClientToServerHandshakePacket"),
    (5, "DisconnectPacket"),
    (6, "ResourcePacksInfoPacket"),
    (7, "ResourcePackStackPacket"),
    (8, "ResourcePackClientResponsePacket"),
    (9, "TextPacket"),
    (10, "SetTimePacket"),
    (11, "StartGamePacket"),
    (12, "AddPlayerPacket"),
    (13, "AddActorPacket"),
    (14, "RemoveActorPacket"),
    (15, "AddItemActorPacket"),
    (16, "ServerPlayerPostMovePositionPacket"),
    (17, "TakeItemActorPacket"),
    (18, "MoveActorAbsolutePacket"),
    (19, "MovePlayerPacket"),
    (21, "UpdateBlockPacket"),
    (22, "AddPaintingPacket"),
    (25, "LevelEventPacket"),
    (26, "BlockEventPacket"),
    (27, "ActorEventPacket"),
    (28, "MobEffectPacket"),
    (29, "UpdateAttributesPacket"),
    (30, "InventoryTransactionPacket"),
    (31, "MobEquipmentPacket"),
    (32, "MobArmorEquipmentPacket"),
    (33, "InteractPacket"),
    (34, "BlockPickRequestPacket"),
    (35, "ActorPickRequestPacket"),
    (36, "PlayerActionPacket"),
    (38, "HurtArmorPacket"),
    (39, "SetActorDataPacket"),
    (40, "SetActorMotionPacket"),
    (41, "SetActorLinkPacket"),
    (42, "SetHealthPacket"),
    (43, "SetSpawnPositionPacket"),
    (44, "AnimatePacket"),
    (45, "RespawnPacket"),
    (46, "ContainerOpenPacket"),
    (47, "ContainerClosePacket"),
    (48, "PlayerHotbarPacket"),
    (49, "InventoryContentPacket"),
    (50, "InventorySlotPacket"),
    (51, "ContainerSetDataPacket"),
    (52, "CraftingDataPacket"),
    (54, "GuiDataPickItemPacket"),
    (56, "BlockActorDataPacket"),
    (58, "LevelChunkPacket"),
    (59, "SetCommandsEnabledPacket"),
    (60, "SetDifficultyPacket"),
    (61, "ChangeDimensionPacket"),
    (62, "SetPlayerGameTypePacket"),
    (63, "PlayerListPacket"),
    (64, "SimpleEventPacket"),
    (65, "LegacyTelemetryEventPacket"),
    (66, "SpawnExperienceOrbPacket"),
    (67, "ClientboundMapItemDataPacket"),
    (68, "MapInfoRequestPacket"),
    (69, "RequestChunkRadiusPacket"),
    (70, "ChunkRadiusUpdatedPacket"),
    (72, "GameRulesChangedPacket"),
    (73, "CameraPacket"),
    (74, "BossEventPacket"),
    (75, "ShowCreditsPacket"),
    (76, "AvailableCommandsPacket"),
    (77, "CommandRequestPacket"),
    (78, "CommandBlockUpdatePacket"),
    (79, "CommandOutputPacket"),
    (80, "UpdateTradePacket"),
    (81, "UpdateEquipPacket"),
    (82, "ResourcePackDataInfoPacket"),
    (83, "ResourcePackChunkDataPacket"),
    (84, "ResourcePackChunkRequestPacket"),
    (85, "TransferPacket"),
    (86, "PlaySoundPacket"),
    (87, "StopSoundPacket"),
    (88, "SetTitlePacket"),
    (89, "AddBehaviorTreePacket"),
    (90, "StructureBlockUpdatePacket"),
    (91, "ShowStoreOfferPacket"),
    (92, "PurchaseReceiptPacket"),
    (93, "PlayerSkinPacket"),
    (94, "SubClientLoginPacket"),
    (95, "AutomationClientConnectPacket"),
    (96, "SetLastHurtByPacket"),
    (97, "BookEditPacket"),
    (98, "NpcRequestPacket"),
    (99, "PhotoTransferPacket"),
    (100, "ModalFormRequestPacket"),
    (101, "ModalFormResponsePacket"),
    (102, "ServerSettingsRequestPacket"),
    (103, "ServerSettingsResponsePacket"),
    (104, "ShowProfilePacket"),
    (105, "SetDefaultGameTypePacket"),
    (106, "RemoveObjectivePacket"),
    (107, "SetDisplayObjectivePacket"),
    (108, "SetScorePacket"),
    (109, "LabTablePacket"),
    (110, "UpdateBlockSyncedPacket"),
    (111, "MoveActorDeltaPacket"),
    (112, "SetScoreboardIdentityPacket"),
    (113, "SetLocalPlayerAsInitializedPacket"),
    (114, "UpdateSoftEnumPacket"),
    (115, "NetworkStackLatencyPacket"),
    (118, "SpawnParticleEffectPacket"),
    (119, "AvailableActorIdentifiersPacket"),
    (121, "NetworkChunkPublisherUpdatePacket"),
    (122, "BiomeDefinitionListPacket"),
    (123, "LevelSoundEventPacket"),
    (124, "LevelEventGenericPacket"),
    (125, "LecternUpdatePacket"),
    (129, "ClientCacheStatusPacket"),
    (130, "OnScreenTextureAnimationPacket"),
    (131, "MapCreateLockedCopyPacket"),
    (132, "StructureTemplateDataRequestPacket"),
    (133, "StructureTemplateDataResponsePacket"),
    (135, "ClientCacheBlobStatusPacket"),
    (136, "ClientCacheMissResponsePacket"),
    (137, "EducationSettingsPacket"),
    (138, "EmotePacket"),
    (139, "MultiplayerSettingsPacket"),
    (140, "SettingsCommandPacket"),
    (141, "AnvilDamagePacket"),
    (142, "CompletedUsingItemPacket"),
    (143, "NetworkSettingsPacket"),
    (144, "PlayerAuthInputPacket"),
    (145, "CreativeContentPacket"),
    (146, "PlayerEnchantOptionsPacket"),
    (147, "ItemStackRequestPacket"),
    (148, "ItemStackResponsePacket"),
    (149, "PlayerArmorDamagePacket"),
    (150, "CodeBuilderPacket"),
    (151, "UpdatePlayerGameTypePacket"),
    (152, "EmoteListPacket"),
    (153, "PositionTrackingDBServerBroadcastPacket"),
    (154, "PositionTrackingDBClientRequestPacket"),
    (155, "DebugInfoPacket"),
    (156, "PacketViolationWarningPacket"),
    (157, "MotionPredictionHintsPacket"),
    (158, "AnimateEntityPacket"),
    (159, "CameraShakePacket"),
    (160, "PlayerFogPacket"),
    (161, "CorrectPlayerMovePredictionPacket"),
    (162, "ItemRegistryPacket"),
    (164, "ClientboundDebugRendererPacket"),
    (165, "SyncActorPropertyPacket"),
    (166, "AddVolumeEntityPacket"),
    (167, "RemoveVolumeEntityPacket"),
    (168, "SimulationTypePacket"),
    (169, "NpcDialoguePacket"),
    (170, "EduUriResourcePacket"),
    (171, "CreatePhotoPacket"),
    (172, "UpdateSubChunkBlocksPacket"),
    (174, "SubChunkPacket"),
    (175, "SubChunkRequestPacket"),
    (176, "PlayerStartItemCooldownPacket"),
    (177, "ScriptMessagePacket"),
    (178, "CodeBuilderSourcePacket"),
    (179, "TickingAreasLoadStatusPacket"),
    (180, "DimensionDataPacket"),
    (181, "AgentActionEventPacket"),
    (182, "ChangeMobPropertyPacket"),
    (183, "LessonProgressPacket"),
    (184, "RequestAbilityPacket"),
    (185, "RequestPermissionsPacket"),
    (186, "ToastRequestPacket"),
    (187, "UpdateAbilitiesPacket"),
    (188, "UpdateAdventureSettingsPacket"),
    (189, "DeathInfoPacket"),
    (190, "EditorNetworkPacket"),
    (191, "FeatureRegistryPacket"),
    (192, "ServerStatsPacket"),
    (193, "RequestNetworkSettingsPacket"),
    (194, "GameTestRequestPacket"),
    (195, "GameTestResultsPacket"),
    (196, "UpdateClientInputLocksPacket"),
    (198, "CameraPresetsPacket"),
    (199, "UnlockedRecipesPacket"),
    (300, "CameraInstructionPacket"),
    (302, "TrimDataPacket"),
    (303, "OpenSignPacket"),
    (304, "AgentAnimationPacket"),
    (305, "RefreshEntitlementsPacket"),
    (306, "PlayerToggleCrafterSlotRequestPacket"),
    (307, "SetPlayerInventoryOptionsPacket"),
    (308, "SetHudPacket"),
    (309, "AwardAchievementPacket"),
    (310, "ClientboundCloseFormPacket"),
    (312, "ServerboundLoadingScreenPacket"),
    (313, "JigsawStructureDataPacket"),
    (314, "CurrentStructureFeaturePacket"),
    (315, "ServerboundDiagnosticsPacket"),
    (316, "CameraAimAssistPacket"),
    (317, "ContainerRegistryCleanupPacket"),
    (318, "MovementEffectPacket"),
    (320, "CameraAimAssistPresetsPacket"),
    (321, "ClientCameraAimAssistPacket"),
    (322, "ClientMovementPredictionSyncPacket"),
    (323, "UpdateClientOptionsPacket"),
    (325, "PlayerUpdateEntityOverridesPacket"),
    (326, "PlayerLocationPacket"),
    (327, "ClientboundControlSchemeSetPacket"),
    (328, "PrimitiveShapesPacket"),
    (329, "ServerboundPackSettingChangePacket"),
    (330, "ClientboundDataStorePacket"),
    (331, "GraphicsOverrideParameterPacket"),
    (332, "ServerboundDataStorePacket"),
    (333, "ClientboundDataDrivenUIShowScreenPacket"),
    (334, "ClientboundDataDrivenUICloseScreenPacket"),
    (335, "ClientboundDataDrivenUIReloadPacket"),
    (336, "ClientboundTextureShiftPacket"),
    (337, "VoxelShapesPacket"),
    (338, "CameraSplinePacket"),
    (339, "CameraAimAssistActorPriorityPacket"),
    (340, "ResourcePacksReadyForValidationPacket"),
    (341, "LocatorBarPacket"),
    (342, "PartyChangedPacket"),
    (343, "ServerboundDataDrivenScreenClosedPacket"),
    (344, "SyncWorldClocksPacket"),
    (345, "ClientboundAttributeLayerSyncPacket"),
    (346, "ServerStoreInfoPacket"),
    (347, "ServerPresenceInfoPacket"),
    // 348〜367 は 1.26.70 の d.ts の PacketId にあるもの（番号は gophertunnel 1.26.70 の packet pool で確かめた。12/13）
    (348, "ClientboundUpdateSoundDataPacket"),
    (349, "SendPartyDestinationCookiePacket"),
    (350, "PartyDestinationCookieResponsePacket"),
    (351, "SetPlayerFurnaceOptionsPacket"),
    (352, "RecordStartedPacket"),
    (353, "ClientboundMatchmakingStatePacket"),
    (354, "ServerboundStonecutterSetRecipePacket"),
    (355, "ClientboundStonecutterSetRecipePacket"),
    (356, "ServerboundMatchmakingCancelPacket"),
    (357, "SetPassengerOfBlockPacket"),
    (358, "ServerboundCursorItemDragPacket"),
    (359, "ClientboundPlayAudioContentPacket"),
    (360, "ServerboundRegisterAudioContentPacket"),
    (361, "ChatPacket"),
    (362, "ServerboundRequestOnlineMusicPlaybackPacket"),
    (363, "ClientboundOnlineMusicPlaybackResponsePacket"),
    (364, "PlayerToggleArmorVisibilityRequestPacket"),
    (365, "ClientboundMusicPlaybackFailurePacket"),
    (366, "VirtualContainerOpenPacket"),
    (367, "VirtualContainerClosePacket"),
];

pub(crate) fn pk_name(id: u32) -> &'static str {
    PACKET_IDS.iter().find(|(i, _)| *i == id).map(|x| x.1).unwrap_or("")
}

pub(crate) fn pk_id(name: &str) -> Option<u32> {
    PACKET_IDS.iter().find(|(_, n)| *n == name).map(|x| x.0)
}

/// 送るパケットを見張るか（packetSend を購読したパックがあるときだけ立つ。立っていなければ送る側は 1 回読むだけ）
pub(crate) static PK_OUT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// 見張る番号（512 未満のビット）。monitoredPacketIds が無ければ全部
static PK_OUT_IDS: [std::sync::atomic::AtomicU64; 8] = [const { std::sync::atomic::AtomicU64::new(0) }; 8];
/// packetSend.subscribe から。names が空なら全部
pub(crate) fn pk_watch(names: &[String]) -> Vec<String> {
    use std::sync::atomic::Ordering::Relaxed;
    let mut bad = vec![];
    if names.is_empty() {
        for a in PK_OUT_IDS.iter() {
            a.store(u64::MAX, Relaxed);
        }
    }
    for n in names {
        match pk_id(n) {
            Some(id) if id < 512 => {
                PK_OUT_IDS[(id / 64) as usize].fetch_or(1 << (id % 64), Relaxed);
            }
            _ => bad.push(n.clone()),
        }
    }
    PK_OUT.store(true, Relaxed);
    bad
}

/// まとめ（batch::append の並び）を 1 つずつ: f(始まり, 終わり, 中身の始まり, 番号)
fn pk_walk(body: &[u8], mut f: impl FnMut(usize, usize, usize, u32)) {
    let mut i = 0;
    while i < body.len() {
        let st = i;
        let mut n = 0usize;
        let mut sh = 0;
        loop {
            let Some(&x) = body.get(i) else { return };
            i += 1;
            n |= ((x & 0x7f) as usize) << sh;
            if x & 0x80 == 0 {
                break;
            }
            sh += 7;
            if sh > 28 {
                return;
            }
        }
        let p0 = i;
        if p0 + n > body.len() {
            return;
        }
        let mut v = 0u32;
        for (k, b) in body[p0..p0 + n].iter().take(5).enumerate() {
            v |= ((b & 0x7f) as u32) << (7 * k);
            if b & 0x80 == 0 {
                break;
            }
        }
        f(st, p0 + n, p0, v & 0x3ff);
        i = p0 + n;
    }
}

/// 送る直前の packetSend（main.rs が送る列を縮める前に script::packet_send から）。
/// BDS と同じく送る前に呼び、cancel されたものは送らない。同じ中身を複数の人へ送るもの（配るもの）は 1 件にまとめて
/// recipients に宛先を並べる（cancel はその全員の分を捨てる）。1 tick に 512 件まで（あふれた分は呼ばずに送る）
pub(crate) fn pk_filter(w: &mut W) {
    use crate::script::events::{before, cancelled, pdesc, wants};
    use std::hash::{Hash, Hasher};
    use std::sync::atomic::Ordering::Relaxed;
    if !PK_OUT.load(Relaxed) {
        return;
    }
    let b = bit("NetworkBeforeEvents.packetSend");
    if !wants(b) {
        return;
    }
    struct G {
        id: u32,
        h: u64,
        size: usize,
        at: Vec<(ConnId, usize, usize)>,
    }
    // 1) 集める（番号・中身・長さが同じものを 1 件に）
    let mut gs: Vec<G> = vec![];
    let mut descs: HashMap<ConnId, serde_json::Value> = HashMap::new();
    for (&c, s) in w.sessions.iter() {
        if c >= super::sim1::SIM_BASE || s.state != crate::game::session::State::InGame || s.out.is_empty() {
            continue;
        }
        let mut any = false;
        pk_walk(&s.out, |st, en, p0, id| {
            if id >= 512 || PK_OUT_IDS[(id / 64) as usize].load(Relaxed) & (1 << (id % 64)) == 0 {
                return;
            }
            let mut hs = std::collections::hash_map::DefaultHasher::new();
            s.out[p0..en].hash(&mut hs);
            let (h, size) = (hs.finish(), en - p0);
            match gs.iter().position(|g| g.id == id && g.h == h && g.size == size) {
                Some(i) => gs[i].at.push((c, st, en)),
                None if gs.len() < 512 => gs.push(G { id, h, size, at: vec![(c, st, en)] }),
                None => return,
            }
            any = true;
        });
        if any {
            descs.insert(c, pdesc(s));
        }
    }
    if gs.is_empty() {
        return;
    }
    // 2) before を呼ぶ（JS 側は読むだけで動かす）
    let mut cut: HashMap<ConnId, Vec<(usize, usize)>> = HashMap::new();
    for g in &gs {
        let to: Vec<serde_json::Value> = g.at.iter().filter_map(|(c, ..)| descs.get(c).cloned()).collect();
        if cancelled(&before(b, json!({ "pid": pk_name(g.id), "size": g.size, "to": to }))) {
            for &(c, st, en) in &g.at {
                cut.entry(c).or_default().push((st, en));
            }
        }
    }
    // 3) cancel されたものを抜く（JS が呼ばれている間に足したものは後ろにあるので、位置は変わらない）
    for (c, mut rs) in cut {
        let Some(s) = w.sessions.get_mut(&c) else { continue };
        rs.sort_unstable();
        let mut o = Vec::with_capacity(s.out.len());
        let mut i = 0;
        for (st, en) in rs {
            if st >= i && en <= s.out.len() {
                o.extend_from_slice(&s.out[i..st]);
                i = en;
            }
        }
        o.extend_from_slice(&s.out[i..]);
        s.out = o;
    }
}

/// ScriptMessage（177）: クライアントからの id と文字 → messageReceive
pub(crate) fn script_message(s: &crate::game::session::Session, mut id: String, mut msg: String) {
    let b = bit("WorldAfterEvents.messageReceive");
    if crate::script::events::wants(b) {
        // クライアントが送るものなので長さを切る
        id.truncate(id.floor_char_boundary(256));
        msg.truncate(msg.floor_char_boundary(32 * 1024));
        crate::script::events::after(b, json!({ "id": id, "message": msg, "player": crate::script::events::pdesc(s) }));
    }
}

/// ServerBoundPackSettingChange（329）: パックの設定を変えた → 覚えている値を直して packSettingChange
pub(crate) fn pack_setting(pack: [u8; 16], name: String, value: J) {
    let uuid = uuid_str(pack);
    {
        let mut m = SETTINGS.lock().unwrap();
        // 知らないパックの設定は覚えない
        if let Some((_, J::Object(o))) = m.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case(&uuid)) {
            o.insert(name.clone(), value.clone());
        }
    }
    let b = bit("WorldAfterEvents.packSettingChange");
    if crate::script::events::wants(b) {
        crate::script::events::after(b, json!({ "name": name, "value": value }));
    }
}

fn uuid_str(u: [u8; 16]) -> String {
    let h: String = u.iter().map(|b| format!("{b:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

// ---- PrimitiveShapesManager（浮かぶ文字。PrimitiveShapes 328 で送る。消すのは種類なしで同じ番号） ----

/// 出している図形の番号（w1_shape で送った物。rm で外す）。本体の入れ替え（SIGUSR1）・アドオンの読み直しのあとの
/// 新しい本体はこれを覚えておらず、JS の番号も 1 から数え直すので、前に出した図形がクライアントに残り続けていた
/// （12/21 運営「入れ替えのときに TextPrimitive の表示が消えない」）。入れ替えとロード画面なしの移動の前に全部消す。
static SHAPES_SENT: std::sync::Mutex<std::collections::BTreeSet<u64>> = std::sync::Mutex::new(std::collections::BTreeSet::new());

fn note_shape(sh: &J) {
    let Some(id) = sh["id"].as_u64() else { return };
    let mut s = SHAPES_SENT.lock().unwrap_or_else(|e| e.into_inner());
    if sh["rm"].as_bool() == Some(true) {
        s.remove(&id);
    } else {
        s.insert(id);
    }
}

/// 出している図形を全部消す PrimitiveShapes（1 つのパケットに並べる。種類なしで同じ番号＝消す）。無ければ空
pub fn shape_clear_packets() -> Vec<Vec<u8>> {
    let ids: Vec<u64> = SHAPES_SENT.lock().unwrap_or_else(|e| e.into_inner()).iter().copied().collect();
    ids.chunks(256)
        .map(|c| {
            crate::proto::packets::packet(328, |w| {
                w.varu32(c.len() as u32);
                for &id in c {
                    w.varu64(id);
                    for _ in 0..9 {
                        w.bool(false);
                    }
                    w.varu32(0);
                }
            })
        })
        .collect()
}

/// 1 つの図形を書く（sh は JS の TextPrimitive を写したもの。rm なら消す）
fn shape_packet(sh: &J) -> Vec<u8> {
    let f = |v: &J| v.as_f64().unwrap_or(0.0) as f32;
    let v3 = |v: &J| [f(&v[0]), f(&v[1]), f(&v[2])];
    crate::proto::packets::packet(328, |w| {
        w.varu32(1);
        w.varu64(sh["id"].as_u64().unwrap_or(0));
        if sh["rm"].as_bool() == Some(true) {
            // 種類が無ければ消える。残りは全部なし
            for _ in 0..9 {
                w.bool(false);
            }
            w.varu32(0);
            return;
        }
        w.bool(true).u8(4); // Text
        w.bool(true).vec3(v3(&sh["l"]));
        w.bool(true).f32(sh["s"].as_f64().unwrap_or(1.0) as f32);
        w.bool(true).vec3(v3(&sh["r"]));
        match sh["t"].as_f64() {
            Some(t) => w.bool(true).f32(t as f32),
            None => w.bool(false),
        };
        match sh["md"].as_f64() {
            Some(t) => w.bool(true).f32(t as f32),
            None => w.bool(false),
        };
        let argb = |c: &J| {
            let b = |i: usize| (c[i].as_f64().unwrap_or(1.0).clamp(0.0, 1.0) * 255.0).round() as i32;
            b(3) | b(0) << 8 | b(1) << 16 | b(2) << 24
        };
        w.bool(true).be_i32(argb(&sh["c"]));
        w.bool(true).vari32(sh["d"].as_i64().unwrap_or(0) as i32);
        match sh["att"].as_str().and_then(|id| st(|x| x.rid_of.get(id).copied()).flatten().or_else(|| id.parse().ok())) {
            Some(r) => w.bool(true).vari64(r as i64),
            None => w.bool(false),
        };
        // ShapeData: 2 = 文字
        w.varu32(2);
        w.string(sh["text"].as_str().unwrap_or(""));
        w.bool(sh["rot"].as_bool().unwrap_or(false));
        if sh["bg"].is_array() {
            w.bool(true).be_i32(argb(&sh["bg"]));
        } else {
            w.bool(false);
        }
        // 行の間（TextPrimitive.lineGapHeight。この位置の f32 と見た: 推測。背景の色と深さの間）
        w.f32(sh["lg"].as_f64().unwrap_or(0.0) as f32);
        w.bool(sh["depth"].as_bool().unwrap_or(true));
        w.bool(sh["bf"].as_bool().unwrap_or(false));
        w.bool(sh["tbf"].as_bool().unwrap_or(false));
    })
}

/// Java の構造物の名前 → 統合版の MinecraftFeatureTypes
fn bedrock_feature(k: &str) -> String {
    let n = k.strip_prefix("minecraft:").unwrap_or(k);
    let b = match n {
        _ if n.starts_with("village") => "village",
        _ if n.starts_with("ruined_portal") => "ruined_portal",
        _ if n.starts_with("shipwreck") => "shipwreck",
        _ if n.starts_with("ocean_ruin") => "ruins",
        _ if n.starts_with("mineshaft") => "mineshaft",
        "desert_pyramid" | "jungle_pyramid" | "swamp_hut" | "igloo" => "temple",
        _ => n,
    };
    format!("minecraft:{b}")
}

/// 独自の次元として登録された名前（DimensionRegistry.registerCustomDimension。登録の順・全パックぶん）。
/// 受け持ち 2 の次元の中身（番号 1000〜）はここを読んで作る
pub(crate) static CUSTOM_DIMS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

#[cfg(test)]
mod pk_walk_tests {
    use super::*;

    /// まとめの中のパケットを、長さの印ごとの範囲と番号で 1 つずつ拾う（packetSend の cancel で抜く範囲）
    /// 入れ替えの前に消す図形: 出した物だけ・消した物は外す・1 つのパケットに並べて、rm の 1 つと同じ形
    #[test]
    fn clears_sent_shapes() {
        let j = |s: &str| serde_json::from_str::<J>(s).unwrap();
        note_shape(&j(r#"{"id":900001,"text":"a","l":[0,0,0]}"#));
        note_shape(&j(r#"{"id":900002,"text":"b","l":[0,0,0]}"#));
        note_shape(&j(r#"{"id":900002,"rm":true}"#));
        let ps = shape_clear_packets();
        let all: Vec<u8> = ps.concat();
        let one = shape_packet(&j(r#"{"id":900001,"rm":true}"#));
        // 消すパケットの中身（頭・数のあと）は rm の 1 つと同じ並び
        let tail_one = &one[one.len() - 13..];
        assert!(all.windows(tail_one.len()).any(|w| w == tail_one), "900001 を消す形が入っていない");
        let other = shape_packet(&j(r#"{"id":900002,"rm":true}"#));
        let tail_other = &other[other.len() - 13..];
        assert!(!all.windows(tail_other.len()).any(|w| w == tail_other), "消した 900002 まで入っている");
        note_shape(&j(r#"{"id":900001,"rm":true}"#));
    }

    #[test]
    fn walks_batch() {
        let mut body = vec![];
        crate::proto::batch::append(&mut body, &crate::proto::packets_cmd::play_sound("a", [0.0; 3], 1.0, 1.0));
        crate::proto::batch::append(&mut body, &crate::proto::packets_cmd::update_sound_data(1, 0, 0.0, 0.0));
        let mut got = vec![];
        pk_walk(&body, |st, en, p0, id| got.push((st, en, p0, id)));
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].3, 86);
        assert_eq!(got[1].3, 348);
        assert_eq!(got[0].0, 0);
        assert_eq!(got[1].0, got[0].1);
        assert_eq!(got[1].1, body.len());
        assert_eq!(pk_name(348), "ClientboundUpdateSoundDataPacket");
    }
}

/// ScriptAPI の明るさ（which 0 = 大きい方・1 = 空・2 = ブロック）。まわり 14 マスを広がりのとおりに計算する:
/// 1 マス進むごとに max(1, 入るブロックの光の通しにくさ) 減る。空の光は真下へは減らずに通る。光を通さないブロックの中は、光る物でも 0。
/// BDS 1.26.70.3 で測った値（石・グロウストーン・シーランタン・溶岩・マグマは 0、葉・氷・水・ハーフは 14、ホッパー 12、ビーコンは空 1）。
fn script_light(world: &crate::world::source::KwfWorld, sh: &crate::game::session::Shared, dim: i32, p: [i32; 3], which: i32) -> u8 {
    const R: i32 = 14;
    const N: usize = (2 * R + 1) as usize;
    let k = kind::kinds(sh);
    let (ymin, ymax) = {
        let r = crate::world::terrain_gen::y_range(dim);
        (r.0, r.1 - 1)
    };
    let own = world.block_at(p, &sh.blocks, sh.air, sh.fallback_block).unwrap_or(sh.air);
    let dif = |r: u32| if r == sh.air { 0u8 } else { k.get(r).diffuse.min(15) as u8 };
    // 耕地と書見台は、それ自身を読むときは光を通す（BDS 1.26.70.3 12/23・bp/KaroApiB2: 日なたで 15）
    let own_d = if matches!(crate::game::blocks::state::name(&sh.blocks, own), "minecraft:farmland" | "minecraft:lectern") { 0 } else { dif(own) };
    if own_d >= 15 {
        return 0;
    }
    // その縦の列の、マス q に真上から届く空の光（q 自身の通しにくさも引く）
    let sky_at = |q: [i32; 3]| -> i32 {
        if dim != 0 {
            return 0;
        }
        let mut att = 0i32;
        for (i, r) in world.read_box(q, [q[0], ymax, q[2]], &sh.blocks, sh.air, sh.fallback_block).into_iter().enumerate() {
            att += if i == 0 && q == p { own_d } else { dif(r) } as i32;
            if att >= 15 {
                return 0;
            }
        }
        15 - att
    };
    let mut best = 0i32;
    if which != 2 {
        best = sky_at(p);
        if best >= 15 {
            return 15;
        }
    }
    let lo = [p[0] - R, (p[1] - R).max(ymin), p[2] - R];
    let hi = [p[0] + R, (p[1] + R).min(ymax), p[2] + R];
    let v = world.read_box(lo, hi, &sh.blocks, sh.air, sh.fallback_block);
    let sy = (hi[1] - lo[1] + 1) as usize;
    let at = |q: [i32; 3]| ((q[0] - lo[0]) as usize * N + (q[2] - lo[2]) as usize) * sy + (q[1] - lo[1]) as usize;
    // p から外へ。cost = そのマスの光が p に着くまでに減る量
    let mut cost = vec![u8::MAX; v.len()];
    let mut buckets: Vec<Vec<[i32; 3]>> = vec![vec![]; 16];
    let mut skyc: std::collections::HashMap<(i32, i32), (i32, i32)> = Default::default(); // 列 → (上から見て初めて何かがある高さ, 0)
    cost[at(p)] = 0;
    buckets[0].push(p);
    for c in 0..15usize {
        if c as i32 >= 15 - best {
            break;
        }
        let mut i = 0;
        while i < buckets[c].len() {
            let q = buckets[c][i];
            i += 1;
            if cost[at(q)] as usize != c {
                continue;
            }
            let r = v[at(q)];
            if which != 1 && r != sh.air {
                best = best.max(k.get(r).light as i32 - c as i32);
            }
            if which != 2 && dim == 0 && q != p {
                // 上に何も無い列は 1 回だけ調べて覚える
                let top = skyc
                    .entry((q[0], q[2]))
                    .or_insert_with(|| {
                        let col = world.read_box([q[0], lo[1], q[2]], [q[0], ymax, q[2]], &sh.blocks, sh.air, sh.fallback_block);
                        (col.iter().rposition(|&r| dif(r) > 0).map(|i| i as i32 + lo[1]).unwrap_or(i32::MIN), 0)
                    })
                    .0;
                let s = if q[1] > top { 15 } else { sky_at(q) };
                best = best.max(s - c as i32);
            }
            // q の光が隣へ出て p へ向かうには q 自身に入る分が要る: 隣 n → q は max(1, q の通しにくさ)
            let step = dif(r).max(1) as usize;
            if c + step >= 15 {
                continue;
            }
            for d in [[1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0], [0, 0, 1], [0, 0, -1]] {
                let n = [q[0] + d[0], q[1] + d[1], q[2] + d[2]];
                if (0..3).any(|a| n[a] < lo[a] || n[a] > hi[a]) {
                    continue;
                }
                // 光らない不透明なマスからは何も来ない
                let nr = v[at(n)];
                if dif(nr) >= 15 && k.get(nr).light == 0 {
                    continue;
                }
                let j = at(n);
                if cost[j] as usize > c + step {
                    cost[j] = (c + step) as u8;
                    buckets[c + step].push(n);
                }
            }
        }
    }
    best.clamp(0, 15) as u8
}
