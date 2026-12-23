//! N.* の ブロック・次元（D 担当）。登録は host/mod.rs の PARTS。JS 側は js/api/40-dimension.js。
//!
//! - ブロックは通信用ハッシュ（rid）の数で JS へ渡す。名前・状態は JS が rid ごとに 1 回だけ聞いて覚える（getBlock が毎 tick 多いので、
//!   1 回の呼び出しで返すのは数 1 つだけ。文字やオブジェクトを作らない）。
//! - 書くときはコマンドと同じ道（set_block → send_changes）。次元は dim::enter で切り替える。

use super::*;
use crate::game::cmd_blocks::send_changes;
use std::cell::RefCell;
use crate::world::upgrade::Alias;
use serde_json::Value as J;
use std::collections::HashMap;

thread_local! {
    /// 名前 → 既定の状態の rid（Blocks::default_of は全部をなめるので覚える）
    static DEFAULTS: RefCell<Option<HashMap<String, u32>>> = const { RefCell::new(None) };
}

fn default_rid(sh: &crate::game::session::Shared, name: &str) -> Option<u32> {
    DEFAULTS.with(|d| {
        let mut d = d.borrow_mut();
        let m = d.get_or_insert_with(|| {
            let mut m = HashMap::new();
            for s in &sh.blocks.states {
                m.entry(s.name.clone()).or_insert(s.network_hash);
            }
            m
        });
        m.get(name).copied()
    })
}

/// KDS の表にあって BDS 1.26.70.3 の ScriptAPI に無いブロック（BlockTypes.getAll に無く、get は undefined・resolve は失敗した。
/// tools/eye-water/script-flow.sh）
const NOT_IN_BDS: &[&str] = &["minecraft:disc_press"];

fn full_name(n: &str) -> String {
    if n.contains(':') { n.to_string() } else { format!("minecraft:{n}") }
}

fn in_height(dim: i32, y: i32) -> bool {
    match dim {
        1 => (0..128).contains(&y),
        2 => (0..256).contains(&y),
        d => { let r = crate::world::terrain_gen::y_range(d); (r.0..r.1).contains(&y) }
    }
}

pub(super) fn rid_at(w: &W, dim: i32, p: [i32; 3]) -> Option<u32> {
    if !in_height(dim, p[1]) {
        return None;
    }
    let sh = w.shared;
    sh.world_in(dim)?.block_at(p, &sh.blocks, sh.air, sh.fallback_block)
}

/// ブロックを置き換えて、持っている人へ送る。変わったら true
pub(super) fn set_rid(w: &mut W, dim: i32, p: [i32; 3], rid: u32) -> bool {
    if !in_height(dim, p[1]) {
        return false;
    }
    let _d = crate::game::dim::enter(dim);
    let sh = w.shared;
    let Some(world) = sh.world() else { return false };
    let old = world.block_at(p, &sh.blocks, sh.air, sh.fallback_block);
    if old == Some(rid) {
        return true;
    }
    // ブロックの種類が変わるなら古いブロックエンティティは消す（setType・setPermutation。blocks/replaced.rs）
    let old = old.unwrap_or(sh.air);
    let renamed = crate::game::blocks::state::name(&sh.blocks, old) != crate::game::blocks::state::name(&sh.blocks, rid);
    if renamed && !crate::game::blocks::replaced::with_be(sh, &[p]).is_empty() {
        crate::game::blocks::replaced::clear(w.sessions, sh, p, old, false, &mut vec![], w.out, w.ents, w.rng);
    }
    if !world.set_block(p, rid, &sh.blocks, sh.air, sh.fallback_block) {
        return false;
    }
    if rid == sh.air {
        super::blockcomp::broken(dim, p, old);
    }
    crate::game::ticking::mark_script_placed(dim, p);
    crate::game::mobs::sculk::quiet(dim, p);
    send_changes(w, &[(p, rid)]);
    true
}

/// JS の値 → JSON（数は整数なら整数）
fn js_json(v: &Value) -> Option<J> {
    if let Some(b) = v.as_bool() {
        return Some(J::Bool(b));
    }
    if let Some(s) = v.as_string() {
        return s.to_string().ok().map(J::String);
    }
    let n = v.as_number()?;
    Some(if n.fract() == 0.0 && n.abs() < 9e15 { J::from(n as i64) } else { J::from(n) })
}

/// JSON の値を、元の状態の型に合わせて NBT に（合わなければ None）
fn j_nbt(old: &Nbt, v: &J) -> Option<Nbt> {
    let num = || v.as_f64().or_else(|| v.as_bool().map(|b| b as i64 as f64));
    Some(match old {
        Nbt::Byte(_) => Nbt::Byte(num()? as i8),
        Nbt::Short(_) => Nbt::Short(num()? as i16),
        Nbt::Int(_) => Nbt::Int(num()? as i32),
        Nbt::String(_) => Nbt::String(v.as_str()?.to_string()),
        _ => return None,
    })
}

/// 状態の JSON（文字）に、BDS が見せる消えた状態（red_wool の color・brick_slab の top_slot_bit など。src/world/upgrade.rs の aliases）を足し、
/// BDS の並び（upgrade::state_order。無ければ名前順）で書く。JS の JSON.parse は並びを保つので getAllStates の並びが BDS と同じになる。
fn states_json_bds(name: &str, c: &Compound) -> String {
    let mut j = states_json(c);
    let Some(m) = j.as_object_mut() else { return "{}".into() };
    for (k, a) in crate::world::upgrade::aliases(name) {
        let v = match a {
            Alias::Fixed(v, _) => v,
            Alias::Mirror(r, map) => match map.into_iter().find(|(rv, _)| Some(rv) == m.get(&r)) {
                Some((_, av)) => av,
                None => continue,
            },
        };
        m.insert(k.to_string(), v);
    }
    let mut keys: Vec<&String> = vec![];
    if let Some(o) = crate::world::upgrade::state_order(name) {
        keys.extend(o.iter().filter(|k| m.contains_key(k.as_str())));
    }
    for k in m.keys() {
        if !keys.contains(&k) {
            keys.push(k);
        }
    }
    let mut out = String::from("{");
    for (i, k) in keys.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&serde_json::to_string(k).unwrap_or_default());
        out.push(':');
        out.push_str(&m[k.as_str()].to_string());
    }
    out.push('}');
    out
}

/// 名前と状態 → rid（BlockPermutation.resolve・withState。BDS 1.26.66 で撮った動きに合わせる）:
/// - 今の名前: 合わない値・型は捨てて既定のまま（pillar_axis "q" → y）。無い状態の名前は Err(2)。
///   消えた状態（color など）を変えると行き先の名前へ（red_wool + color blue → blue_wool。今の状態は行き先にあれば持っていく）。
/// - 古い名前（planks・wool・log・stone_slab…）: Blocks::resolve（読み替え表。足りない状態は 1.12 の既定）。読めなければ Err(1)。
///
/// `base` は変える前の状態（withState は今の状態、resolve は既定）。
fn resolve_with(sh: &crate::game::session::Shared, name: &str, base: Option<&Compound>, given: &[(String, J)], depth: u8) -> std::result::Result<u32, u8> {
    let full = full_name(name);
    let Some(def) = default_rid(sh, &full) else {
        let mut c = Compound::new();
        for (k, v) in given {
            let n = match v {
                J::Bool(b) => Nbt::Byte(*b as i8),
                J::String(s) => Nbt::String(s.clone()),
                J::Number(n) => Nbt::Int(n.as_f64().unwrap_or(0.0) as i32),
                _ => continue,
            };
            c.insert(k.clone(), n);
        }
        return sh.blocks.resolve(&full, &c, 0).map(|b| b.network_hash).ok_or(1);
    };
    let b = sh.blocks.by_hash(def).ok_or(1u8)?;
    let mut c = base.cloned().unwrap_or_else(|| b.states.clone());
    let al = crate::world::upgrade::aliases(&full);
    let mut to: Option<&str> = None;
    let mut mirrors = vec![];
    for (k, v) in given {
        if let Some(old) = c.get(k).cloned() {
            if let Some(nv) = j_nbt(&old, v) {
                let mut t = c.clone();
                t.insert(k.clone(), nv);
                if sh.blocks.find(&full, &t).is_some() {
                    c = t;
                }
            }
            continue;
        }
        match al.iter().find(|(a, _)| a == k) {
            None => return Err(2),
            Some((_, Alias::Fixed(fv, dest))) => {
                if v != fv {
                    if let Some(n) = dest.get(&v.to_string()) {
                        to = Some(n.as_str());
                    }
                }
            }
            Some((_, Alias::Mirror(r, map))) => mirrors.push((r, v, map)),
        }
    }
    // 写しの状態は、元の状態が一緒に渡されていなければ元へ戻して当てる（top_slot_bit true → minecraft:vertical_half top）
    for (r, v, map) in mirrors {
        if given.iter().any(|(k, _)| k == r) {
            continue;
        }
        if let (Some(old), Some((rv, _))) = (c.get(r).cloned(), map.iter().find(|(_, av)| av == v)) {
            if let Some(nv) = j_nbt(&old, rv) {
                let mut t = c.clone();
                t.insert(r.clone(), nv);
                if sh.blocks.find(&full, &t).is_some() {
                    c = t;
                }
            }
        }
    }
    if let (Some(n), 0) = (to, depth) {
        // 行き先へ: 今の状態のうち行き先にあるものを持っていき、渡された状態をもう一度当てる
        let nd = default_rid(sh, n).and_then(|r| sh.blocks.by_hash(r)).ok_or(1u8)?;
        let mut nc = nd.states.clone();
        for (k, v) in &c.0 {
            if nc.get(k).is_some() {
                let mut t = nc.clone();
                t.insert(k.clone(), v.clone());
                if sh.blocks.find(n, &t).is_some() {
                    nc = t;
                }
            }
        }
        return resolve_with(sh, n, Some(&nc), given, 1);
    }
    sh.blocks.find(&full, &c).map(|s| s.network_hash).ok_or(2)
}

fn js_states(states: Option<&Object>) -> Vec<(String, J)> {
    let Some(st) = states else { return vec![] };
    st.keys::<String>().filter_map(|k| k.ok()).filter_map(|k| Some((k.clone(), js_json(&st.get::<_, Value>(&k).ok()?)?))).collect()
}

fn names_of<'js>(o: &Object<'js>, k: &str) -> Vec<String> {
    o.get::<_, Option<Vec<String>>>(k).ok().flatten().unwrap_or_default().into_iter().map(|n| full_name(&n)).collect()
}

/// BlockFilter（名前・rid。タグは見ない）
struct Filter {
    inc_t: Vec<String>,
    exc_t: Vec<String>,
    inc_p: Vec<u32>,
    exc_p: Vec<u32>,
    inc_g: Vec<String>,
    exc_g: Vec<String>,
}

impl Filter {
    fn from(o: Option<Object>) -> Option<Filter> {
        let o = o?;
        let rids = |k: &str| o.get::<_, Option<Vec<f64>>>(k).ok().flatten().unwrap_or_default().into_iter().map(|x| x as u32).collect::<Vec<u32>>();
        let tags = |k: &str| o.get::<_, Option<Vec<String>>>(k).ok().flatten().unwrap_or_default();
        Some(Filter { inc_t: names_of(&o, "includeTypes"), exc_t: names_of(&o, "excludeTypes"), inc_p: rids("includePermutations"), exc_p: rids("excludePermutations"), inc_g: tags("includeTags"), exc_g: tags("excludeTags") })
    }
    fn ok(&self, sh: &crate::game::session::Shared, rid: u32) -> bool {
        let name = || sh.blocks.by_hash(rid).map(|b| b.name.as_str()).unwrap_or("");
        // タグ（Block.getTags と同じ表。world1.rs block_tags）は使うときだけ引く
        let tags = || if self.inc_g.is_empty() && self.exc_g.is_empty() { vec![] } else { super::world1::block_tags(sh, rid, name()) };
        let tg = tags();
        if !self.inc_t.is_empty() || !self.inc_p.is_empty() || !self.inc_g.is_empty() {
            if !(self.inc_p.contains(&rid) || self.inc_t.iter().any(|t| t == name()) || self.inc_g.iter().any(|g| tg.contains(g))) {
                return false;
            }
        }
        !(self.exc_p.contains(&rid) || self.exc_t.iter().any(|t| t == name()) || self.exc_g.iter().any(|g| tg.contains(g)))
    }
}

pub(super) fn register<'js>(ctx: &Ctx<'js>, o: &Object<'js>, p: &Pk) -> Result<()> {
    #[allow(unused_variables)]
    let (pi, uuid, pack_name) = (p.pi, p.uuid.clone(), p.name.clone());
    // 前からの形（{t, s}）。ほかの部品が使っていれば残す
    o.set(
        "block",
        Function::new(ctx.clone(), |c: Ctx<'js>, dim: f64, x: f64, y: f64, z: f64| -> Result<Value<'js>> {
            let j = with_w(|w| {
                let rid = super::view_rid(w.shared, rid_at(w, dim as i32, [x as i32, y as i32, z as i32])?);
                let b = w.shared.blocks.by_hash(rid)?;
                Some(format!("{{\"t\":{},\"s\":{}}}", serde_json::to_string(&b.name).unwrap_or_default(), states_json_bds(&b.name, &b.states)))
            })
            .flatten();
            match j {
                Some(j) => c.json_parse(j),
                None => Ok(Value::new_null(c.clone())),
            }
        })?,
    )?;
    // その位置のブロックの rid（高さの外・読めなければ -1）。毎 tick 多いので数だけ
    o.set(
        "brid",
        Function::new(ctx.clone(), |dim: f64, x: f64, y: f64, z: f64| -> f64 {
            with_w(|w| rid_at(w, dim as i32, [x.floor() as i32, y.floor() as i32, z.floor() as i32]).map(|r| super::view_rid(w.shared, r))).flatten().map(|r| r as f64).unwrap_or(-1.0)
        })?,
    )?;
    // そのブロックのチャンクが読み込まれているか（Dimension.isChunkLoaded・非プレイヤーの tryTeleport）。
    // BDS はプレイヤーのまわり（送っているチャンク）と /tickingarea だけを持つ。高さは見ない
    o.set(
        "cloaded",
        Function::new(ctx.clone(), |dim: f64, x: f64, z: f64| -> bool {
            let (dim, cx, cz) = (dim as i32, (x.floor() as i32) >> 4, (z.floor() as i32) >> 4);
            with_w(|w| {
                w.sessions.values().any(|s| s.state == crate::game::session::State::InGame && s.wants_chunk_in(dim, cx, cz))
                    || w.shared.ws.ticking_in(dim).contains(&(cx, cz))
            })
            .unwrap_or(false)
        })?,
    )?;
    // 箱の中のチャンクのエンティティを読み終えたか（createTickingArea の Promise。BDS は読み込みが済んでから解く）
    o.set(
        "taloaded",
        Function::new(ctx.clone(), |dim: f64, x0: f64, z0: f64, x1: f64, z1: f64| -> bool {
            let d = dim as i32;
            let (a, b) = (((x0.min(x1)).floor() as i32) >> 4, ((x0.max(x1)).floor() as i32) >> 4);
            let (c, e) = (((z0.min(z1)).floor() as i32) >> 4, ((z0.max(z1)).floor() as i32) >> 4);
            // 12/18: まだ作っていないチャンク（ワールドに無い）は読むエンティティが無いので、読み終えた扱いにする。
            // KDS は人のいないティック領域のチャンクを作らないので、前は 600 tick の上限まで待ち、
            // ダンジョンの生成が 1 区画ごとに 30 秒止まっていた（E 級 121 区画で 1 時間）。ブロックを書くときに地形は作られる。
            with_w(|w| {
                let world = w.shared.world_in(d);
                let mut all = true;
                for cx in a..=b {
                    for cz in c..=e {
                        if w.ents.mobs.chunk_entities_loaded(d, cx, cz) {
                            continue;
                        }
                        let missing = world.is_some_and(|wd| !wd.has_chunk(crate::world::bedrock::ChunkPos { x: cx, z: cz, dim: d }, &w.shared.blocks, w.shared.fallback_block));
                        all &= missing;
                    }
                }
                all
            })
            .unwrap_or(true)
        })?,
    )?;
    // rid → [名前, 状態, 固い, 空気, 液体, 水を含める(状態)]（JS が覚える）
    o.set(
        "perm",
        Function::new(ctx.clone(), |c: Ctx<'js>, rid: f64| -> Result<Value<'js>> {
            let Some(sh) = crate::script::shared() else { return Ok(Value::new_null(c.clone())) };
            let rid = rid as u32;
            let Some(b) = sh.blocks.by_hash(rid) else { return Ok(Value::new_null(c.clone())) };
            let props = sh.tables.blocks.get(&rid);
            let solid = props.is_some_and(|p| p.solid.iter().any(|&s| s) || p.boxes.iter().any(|b| b[4] - b[1] >= 0.99 && b[3] - b[0] >= 0.99));
            let n = b.name.as_str();
            let liquid = matches!(n, "minecraft:water" | "minecraft:flowing_water" | "minecraft:lava" | "minecraft:flowing_lava");
            let air = rid == sh.air || matches!(n, "minecraft:cave_air" | "minecraft:void_air");
            // 6 番目は当たり判定の箱（0〜1。性質が無ければ丸ごと 1 つ。空気は空）
            let boxes = if air { vec![] } else { sh.tables.boxes(rid, sh.air) };
            let j = format!("[{},{},{},{},{},{}]", serde_json::to_string(n).unwrap_or_default(), states_json_bds(n, &b.states), solid && !liquid && !air, air, liquid, serde_json::to_string(&boxes).unwrap_or_else(|_| "[]".into()));
            c.json_parse(j)
        })?,
    )?;
    // 名前と状態 → rid
    o.set(
        "perm_find",
        // base（rid）があれば、その状態から変える（withState）。無い名前は -1、無い状態の名前は -2
        Function::new(ctx.clone(), |name: String, states: Option<Object<'js>>, base: rquickjs::function::Opt<f64>| -> f64 {
            let Some(sh) = crate::script::shared() else { return -1.0 };
            if NOT_IN_BDS.contains(&full_name(&name).as_str()) {
                return -1.0;
            }
            let given = js_states(states.as_ref());
            let base = base.0.and_then(|r| sh.blocks.by_hash(r as u32)).map(|b| b.states.clone());
            match resolve_with(sh, &name, base.as_ref(), &given, 0) {
                Ok(r) => r as f64,
                Err(e) => -(e as f64),
            }
        })?,
    )?;
    // BDS 1.26.70.3 の性質の表・初期の状態（40-dimension.js が 1 回だけ読む）
    o.set("block_props", Function::new(ctx.clone(), || include_str!("../../../data/vanilla/1.26.70/block_props.tsv"))?)?;
    o.set("block_defaults", Function::new(ctx.clone(), || include_str!("../../../data/vanilla/1.26.70/block_defaults.tsv"))?)?;
    // 名前の一覧（BlockTypes.getAll）
    o.set(
        "block_all",
        Function::new(ctx.clone(), |c: Ctx<'js>| -> Result<Value<'js>> {
            let mut v: Vec<String> = vec![];
            if let Some(sh) = crate::script::shared() {
                let mut seen = std::collections::HashSet::new();
                for s in &sh.blocks.states {
                    if seen.insert(s.name.as_str()) && !NOT_IN_BDS.contains(&s.name.as_str()) {
                        v.push(s.name.clone());
                    }
                }
            }
            v.into_js(&c)
        })?,
    )?;
    // 置く（rid）。置けたら true
    o.set(
        "bset",
        Function::new(ctx.clone(), |dim: f64, x: f64, y: f64, z: f64, rid: f64| -> bool {
            with_w(|w| set_rid(w, dim as i32, [x.floor() as i32, y.floor() as i32, z.floor() as i32], rid as u32)).unwrap_or(false)
        })?,
    )?;
    // 箱を埋める（filter は BlockFilter）。置いた位置を [x,y,z,x,y,z,…] で返す
    o.set(
        "bfill",
        Function::new(ctx.clone(), |c: Ctx<'js>, dim: f64, a: Vec<f64>, rid: f64, filter: Option<Object<'js>>| -> Result<Value<'js>> {
            let f = Filter::from(filter);
            let r = with_w(|w| -> std::result::Result<Vec<i32>, String> {
                let dim = dim as i32;
                let min = [a[0].min(a[3]) as i32, a[1].min(a[4]) as i32, a[2].min(a[5]) as i32];
                let max = [a[0].max(a[3]) as i32, a[1].max(a[4]) as i32, a[2].max(a[5]) as i32];
                let n: i64 = (0..3).map(|i| (max[i] - min[i] + 1) as i64).product();
                if n > 32768 {
                    return Err(format!("fillBlocks: {n} blocks is more than 32768"));
                }
                let _d = crate::game::dim::enter(dim);
                let sh = w.shared;
                let world = sh.world().ok_or("no world")?;
                let new = rid as u32;
                let mut changes = vec![];
                let mut placed = vec![];
                for x in min[0]..=max[0] {
                    for z in min[2]..=max[2] {
                        for y in min[1].max(crate::world::terrain_gen::y_range(dim).0)..=max[1].min(crate::world::terrain_gen::y_range(dim).1 - 1) {
                            let cur = world.block_at([x, y, z], &sh.blocks, sh.air, sh.fallback_block).unwrap_or(sh.air);
                            if f.as_ref().is_some_and(|f| !f.ok(sh, cur)) {
                                continue;
                            }
                            placed.extend([x, y, z]);
                            if cur != new {
                                changes.push(([x, y, z], new));
                            }
                        }
                    }
                }
                let ps: Vec<[i32; 3]> = changes.iter().map(|c| c.0).collect();
                for p in crate::game::blocks::replaced::with_be(sh, &ps) {
                    let o0 = world.block_at(p, &sh.blocks, sh.air, sh.fallback_block).unwrap_or(sh.air);
                    if crate::game::blocks::state::name(&sh.blocks, o0) != crate::game::blocks::state::name(&sh.blocks, new) {
                        crate::game::blocks::replaced::clear(w.sessions, sh, p, o0, false, &mut vec![], w.out, w.ents, w.rng);
                    }
                }
                world.set_blocks(&changes, &sh.blocks, sh.air, sh.fallback_block);
                send_changes(w, &changes);
                Ok(placed)
            });
            match r {
                Some(Ok(v)) => v.into_js(&c),
                Some(Err(e)) => Err(rquickjs::Exception::throw_message(&c, &e)),
                None => Ok(Value::new_null(c.clone())),
            }
        })?,
    )?;
    // karo.blocks.fillBatch: 箱（7 つずつ x1,y1,z1,x2,y2,z2,rid・整数・小さい角が先）を順に重ねた結果を 1 回で書き、1 回で送る。
    // fillBlocks を続けると、256 個以下は 1 ブロック 1 通・それより多いとチャンク丸ごとを毎回送る（レッドゲートの地形 1 区画で約 7,000 通）。
    // 変わったブロックの数を返す。
    o.set(
        "bfills",
        Function::new(ctx.clone(), |c: Ctx<'js>, dim: f64, a: Vec<f64>| -> Result<f64> {
            let r = with_w(|w| -> std::result::Result<usize, String> {
                let dim = dim as i32;
                if a.len() % 7 != 0 {
                    return Err("fillBatch: 箱は 7 つずつ".into());
                }
                let _d = crate::game::dim::enter(dim);
                let sh = w.shared;
                let world = sh.world().ok_or("no world")?;
                let (lo, hi) = crate::world::terrain_gen::y_range(dim);
                let boxes: Vec<([i32; 3], [i32; 3], u32)> = a
                    .chunks_exact(7)
                    .map(|b| ([b[0] as i32, (b[1] as i32).max(lo), b[2] as i32], [b[3] as i32, (b[4] as i32).min(hi - 1), b[5] as i32], b[6] as u32))
                    .collect();
                let n: i64 = boxes.iter().map(|(p, q, _)| (0..3).map(|i| (q[i] as i64 - p[i] as i64 + 1).max(0)).product::<i64>()).sum();
                if n > 262_144 {
                    return Err(format!("fillBatch: {n} blocks is more than 262144"));
                }
                // あとの箱が勝つ
                let mut last: HashMap<[i32; 3], u32> = HashMap::with_capacity(n as usize);
                for &(p, q, rid) in &boxes {
                    for x in p[0]..=q[0] {
                        for z in p[2]..=q[2] {
                            for y in p[1]..=q[1] {
                                last.insert([x, y, z], rid);
                            }
                        }
                    }
                }
                let mut changes: Vec<([i32; 3], u32)> =
                    last.into_iter().filter(|&(p, rid)| world.block_at(p, &sh.blocks, sh.air, sh.fallback_block).unwrap_or(sh.air) != rid).collect();
                changes.sort_unstable();
                let ps: Vec<[i32; 3]> = changes.iter().map(|c| c.0).collect();
                for p in crate::game::blocks::replaced::with_be(sh, &ps) {
                    let o0 = world.block_at(p, &sh.blocks, sh.air, sh.fallback_block).unwrap_or(sh.air);
                    let new = changes[changes.binary_search_by(|c| c.0.cmp(&p)).map_err(|_| "fillBatch: block entity")?].1;
                    if crate::game::blocks::state::name(&sh.blocks, o0) != crate::game::blocks::state::name(&sh.blocks, new) {
                        crate::game::blocks::replaced::clear(w.sessions, sh, p, o0, false, &mut vec![], w.out, w.ents, w.rng);
                    }
                }
                world.set_blocks(&changes, &sh.blocks, sh.air, sh.fallback_block);
                send_changes(w, &changes);
                Ok(changes.len())
            });
            match r {
                Some(Ok(v)) => Ok(v as f64),
                Some(Err(e)) => Err(rquickjs::Exception::throw_message(&c, &e)),
                None => Ok(0.0),
            }
        })?,
    )?;
    // いちばん上の空気でないブロックの高さ（minY より下なら NaN）
    o.set(
        "btop",
        Function::new(ctx.clone(), |dim: f64, x: f64, z: f64, min_y: f64| -> f64 {
            with_w(|w| {
                let dim = dim as i32;
                let sh = w.shared;
                let world = sh.world_in(dim)?;
                let (lo, hi) = match dim {
                    1 => (0, 127),
                    2 => (0, 255),
                    d => { let r = crate::world::terrain_gen::y_range(d); (r.0, r.1 - 1) }
                };
                let lo = if min_y.is_nan() { lo } else { (min_y as i32).max(lo) };
                let (x, z) = (x.floor() as i32, z.floor() as i32);
                (lo..=hi).rev().find(|&y| world.block_at([x, y, z], &sh.blocks, sh.air, sh.fallback_block).is_some_and(|b| b != sh.air)).map(|y| y as f64)
            })
            .flatten()
            .unwrap_or(f64::NAN)
        })?,
    )?;
    // 看板の文字（front: true 表）。無ければ undefined
    o.set(
        "sign_get",
        Function::new(ctx.clone(), |c: Ctx<'js>, dim: f64, x: f64, y: f64, z: f64, front: bool| -> Result<Value<'js>> {
            let t = with_w(|w| {
                let sh = w.shared;
                let be = sh.world_in(dim as i32)?.block_entity([x as i32, y as i32, z as i32], &sh.blocks, sh.fallback_block)?;
                Some(be.compound(if front { "FrontText" } else { "BackText" })?.str("Text").unwrap_or("").to_string())
            })
            .flatten();
            match t {
                Some(t) => t.into_js(&c),
                None => Ok(undef(&c)),
            }
        })?,
    )?;
    o.set(
        "sign_set",
        Function::new(ctx.clone(), |dim: f64, x: f64, y: f64, z: f64, front: bool, text: String, extra: Option<String>| -> bool {
            with_w(|w| {
                let p = [x as i32, y as i32, z as i32];
                let _d = crate::game::dim::enter(dim as i32);
                let sh = w.shared;
                let world = sh.world()?;
                let name = sh.blocks.by_hash(world.block_at(p, &sh.blocks, sh.air, sh.fallback_block)?)?.name.clone();
                if !name.ends_with("_sign") {
                    return None;
                }
                let mut be = world.block_entity(p, &sh.blocks, sh.fallback_block).unwrap_or_default();
                if be.str("id").is_none() {
                    be.insert("id", Nbt::String(if name.ends_with("hanging_sign") { "HangingSign" } else { "Sign" }.into()));
                }
                let k = if front { "FrontText" } else { "BackText" };
                let mut side = be.compound(k).cloned().unwrap_or_default();
                match extra.as_deref() {
                    // 色（ARGB の数）・ろう
                    Some("color") => {
                        side.insert("SignTextColor", Nbt::Int(text.parse::<i64>().unwrap_or(-16777216) as i32));
                    }
                    Some("waxed") => {
                        be.insert("IsWaxed", Nbt::Byte((text == "1") as i8));
                    }
                    _ => {
                        side.insert("Text", Nbt::String(text));
                        if side.get("SignTextColor").is_none() {
                            side.insert("SignTextColor", Nbt::Int(-16777216));
                        }
                    }
                }
                be.insert(k, Nbt::Compound(side));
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
    o.set(
        "sign_info",
        Function::new(ctx.clone(), |c: Ctx<'js>, dim: f64, x: f64, y: f64, z: f64, front: bool| -> Result<Value<'js>> {
            let r = with_w(|w| {
                let sh = w.shared;
                let be = sh.world_in(dim as i32)?.block_entity([x as i32, y as i32, z as i32], &sh.blocks, sh.fallback_block)?;
                let col = be.compound(if front { "FrontText" } else { "BackText" }).and_then(|s| s.int("SignTextColor")).unwrap_or(-16777216);
                Some(vec![col as f64, be.int("IsWaxed").unwrap_or(0) as f64])
            })
            .flatten();
            r.unwrap_or_else(|| vec![-16777216.0, 0.0]).into_js(&c)
        })?,
    )?;

    // ---- 次元 ----

    // 音（その次元の全員へ。player が空でなければその人だけ）
    o.set(
        "sound",
        // handle（> 0）: SoundInstance の番号。PlaySound に付けて、あとで sound_upd で動かす
        Function::new(ctx.clone(), |dim: f64, name: String, at: Vec<f64>, vol: f64, pitch: f64, player: String, handle: rquickjs::function::Opt<f64>| {
            with_w(|w| {
                let pos = [at[0] as f32, at[1] as f32, at[2] as f32];
                let pkt = match handle.0.filter(|h| *h > 0.0) {
                    Some(h) => crate::proto::packets_cmd::play_sound_handle(&name, pos, vol as f32, pitch as f32, h as u64),
                    None => crate::proto::packets_cmd::play_sound(&name, pos, vol as f32, pitch as f32),
                };
                if !player.is_empty() {
                    if let Some(cn) = player_conn(w, &player) {
                        w.out.push(cn, pkt);
                    }
                    return;
                }
                let _d = crate::game::dim::enter(dim as i32);
                w.out.broadcast(w.sessions, &pkt, None);
            });
        })?,
    )?;
    // 鳴っている音を動かす（SoundInstance の fade・seekTo・setPitch・setVolume・pause・resume・stop）。
    // players が空ならその次元の全員へ（Dimension.playSound の音）
    o.set(
        "sound_upd",
        Function::new(ctx.clone(), |dim: f64, players: Vec<String>, handle: f64, kind: f64, a: f64, b: f64| {
            with_w(|w| {
                let pkt = crate::proto::packets_cmd::update_sound_data(handle as u64, kind as u8, a as f32, b as f32);
                if players.is_empty() {
                    let _d = crate::game::dim::enter(dim as i32);
                    w.out.broadcast(w.sessions, &pkt, None);
                    return;
                }
                for p in &players {
                    if let Some(cn) = player_conn(w, p) {
                        w.out.push(cn, &pkt);
                    }
                }
            });
        })?,
    )?;
    // 粒（同じ）
    o.set(
        "particle",
        Function::new(ctx.clone(), |dim: f64, name: String, x: f64, y: f64, z: f64, player: String, molang: Option<String>| {
            with_w(|w| {
                let pos = [x as f32, y as f32, z as f32];
                let pkt = match &molang {
                    Some(m) => crate::proto::packets_cmd::spawn_particle_molang(dim as u8, pos, &name, m),
                    None => crate::proto::packets_cmd::spawn_particle(dim as u8, pos, &name),
                };
                if !player.is_empty() {
                    if let Some(cn) = player_conn(w, &player) {
                        w.out.push(cn, pkt);
                    }
                    return;
                }
                let _d = crate::game::dim::enter(dim as i32);
                w.out.broadcast(w.sessions, &pkt, None);
            });
        })?,
    )?;
    // モブを出す → id（出せなければ ""）
    o.set(
        "spawn_mob",
        Function::new(ctx.clone(), |dim: f64, ty: String, x: f64, y: f64, z: f64, yaw: f64, event: Option<String>| -> String {
            with_w(|w| {
                let _d = crate::game::dim::enter(dim as i32);
                let Some(def) = crate::game::mobs::tables().find(&full_name(&ty)) else {
                    // 矢・火の玉（モブでない飛び道具。止まった状態で出る。ProjectileComponent.shoot で飛ぶ）
                    let r = crate::game::mobs::arrows::spawn_plain(w.ents, w.sessions, w.shared, &full_name(&ty), [x as f32, y as f32, z as f32], w.out)?;
                    return Some(r.to_string());
                };
                // 経験値オーブは本物のオーブ（経験値 1。BDS 1.26.70.3 12/23・bp/OpXo・OpVd）。前は寄らず拾えないモブだった
                if crate::game::mobs::tables().defs[def].id == crate::game::xp::ORB_ID {
                    return Some(w.ents.orbs.spawn_one(w.shared, w.sessions, w.out, [x as f32, y as f32, z as f32], 1, w.rng).to_string());
                }
                let rid = crate::game::mobs::summon_ex(w.ents, w.shared, def, [x as f32, y as f32, z as f32], if yaw.is_nan() { 0.0 } else { yaw as f32 }, None, event.as_deref());
                if let Some(m) = w.ents.mobs.list.get_mut(&rid) {
                    m.dim = dim as i32;
                    // BDS はスクリプトが出したモブにも LevelSoundEvent spawn を鳴らす（/summon と同じ。12/8 ロビーの比べ）
                    // 目の高さ・子供の印つき。出たときの出来事（spawnEvent）を書くと鳴らない（12/23 par/OpVc。commands.rs の /summon と同じ）
                    let snd = crate::game::mobs::summon_sound(w.shared, m);
                    if snd != "spawn" || event.is_none() {
                        let pk = crate::game::mobs::voice(m, snd);
                        w.out.broadcast(w.sessions, &pk, None);
                    }
                }
                Some(rid.to_string())
            })
            .flatten()
            .unwrap_or_default()
        })?,
    )?;
    // 物を落とす → id
    o.set(
        "spawn_item",
        Function::new(ctx.clone(), |dim: f64, json: String, x: f64, y: f64, z: f64| -> String {
            with_w(|w| {
                let j: serde_json::Value = serde_json::from_str(&json).ok()?;
                let st = super::inventory::item_from_json(w, &j)?;
                let _d = crate::game::dim::enter(dim as i32);
                let before = w.ents.items.keys().copied().max().unwrap_or(0);
                // 渡された高さは物の底（BDS 1.26.70.3: spawnItem で y 102.5 に出すと AddItemActor は 102.625）。真ん中（ITEM_HALF 上）にして渡す。
                // 前は足しておらず、ブロックの角（block.location）に出した物が下のブロックにめり込み、50586e77 からは横へ押し出されながら
                // 耕地を抜けて 0.9 下に沈んでいた（クワの品質ボーナスが拾えない。12/22）
                let c = [x as f32, y as f32 + crate::game::entities::ITEM_HALF, z as f32];
                w.ents.spawn_item(w.shared, w.sessions, w.out, st, c, [0.0, 0.0, 0.0], 10);
                let rid = w.ents.items.keys().copied().max().filter(|&r| r > before)?;
                Some(rid.to_string())
            })
            .flatten()
            .unwrap_or_default()
        })?,
    )?;
    // 爆発
    o.set(
        "explode",
        Function::new(ctx.clone(), |c: Ctx<'js>, dim: f64, at: Vec<f64>, power: f64, breaks: bool, source: String| -> bool {
            let &[x, y, z] = &at[..] else { return false };
            let _ = crate::script::events::take_explosion_cancelled();
            crate::script::events::nested(&c, || with_w(|w| {
                let _d = crate::game::dim::enter(dim as i32);
                let src = match target(w, &source) {
                    Some(Ent::Mob(r)) => Some(r),
                    _ => None,
                };
                let mut m = std::mem::take(&mut w.ents.mobs);
                let diff = w.shared.body.difficulty();
                crate::game::mobs::explode(&mut m, w.shared, w.ents, w.sessions, w.out, w.rng, [x as f32, y as f32, z as f32], power as f32, breaks, diff, src);
                w.ents.mobs = m;
            }));
            !crate::script::events::take_explosion_cancelled()
        })?,
    )?;
    // 天気（0 晴れ・1 雨・2 雷雨）
    o.set(
        "weather",
        Function::new(ctx.clone(), |set: f64, dur: f64| -> f64 {
            with_w(|w| {
                if set >= 0.0 {
                    let d = if dur.is_nan() || dur <= 0.0 { 6000 + w.rng.range(0, 12000) } else { dur as i32 };
                    commands::set_weather(w, set >= 1.0, set >= 2.0, d);
                }
                let wt = w.shared.ws.weather.lock().unwrap();
                if wt.thunder {
                    2.0
                } else if wt.rain {
                    1.0
                } else {
                    0.0
                }
            })
            .unwrap_or(0.0)
        })?,
    )?;
    // 構造物の大きさ（無ければ null）。/structure と同じ保存先
    o.set(
        "struct_size",
        Function::new(ctx.clone(), |c: Ctx<'js>, name: String| -> Result<Value<'js>> {
            let r = with_w(|w| {
                let root = w.shared.players_dir.parent()?.to_path_buf();
                let s = crate::game::structures::load(w.shared, &root, &crate::game::structures::full_name(&name))?;
                Some(s.size.to_vec())
            })
            .flatten();
            match r {
                Some(v) => v.into_js(&c),
                None => Ok(Value::new_null(c.clone())),
            }
        })?,
    )?;
    Ok(())
}
