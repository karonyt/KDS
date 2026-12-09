//! StructureManager.placeJigsaw・placeJigsawStructure（受け持ち 1）。行動パックの worldgen/template_pools と
//! worldgen/jigsaw_structures を読み、ジグソーブロックをつないで構造物を組み、/structure load と同じ道で置く。
//!
//! - つなぎ方: 置いた部品のジグソー（向き F・target T・pool P）の 1 つ先に、P の部品のうち name が T で向きが F の逆のジグソーを
//!   重ねる。部品の回転は 4 通りを順不同で試す。箱が重ならず、始まりから max_distance_from_center 以内のものだけ。
//! - 深さは max_depth（1〜20）、部品は 256 個まで。重みは element の weight。fallback の池も見る。
//! - 置いたあと、ジグソーブロックは final_state（無ければ空気）に置き換える（keepJigsaws なら残す）。
//! - processors（worldgen/processors の minecraft:processor_list か、その場の {processors: […]}）: rule・block_ignore・
//!   protected_blocks・capped。rule の述語は always_true・block_match・blockstate_match・random_block_match・
//!   random_blockstate_match・tag_match、位置は always_true・axis_aligned_linear_pos。処理のある部品は /structure load の
//!   あとに 1 つずつ直す（置く前の世界のブロックを覚えておき、ignore・protected はそれに戻す）。
//! - projection が minecraft:terrain_matching の部品は、柱ごとに置く前の地表（WORLD_SURFACE）− 1 + 型の中の y に 1 つずつ置く
//!   （Java の GravityProcessor と同じ）。ブロックエンティティ・実体・2 層目（水）は置かない。
//! - liquid_settings・地形への合わせ（terrain_adaptation）・block_entity_modifier は見ない。

use super::*;
use crate::game::blocks::state;
use crate::game::structures as st;
use serde_json::Value as J;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

struct Defs {
    pools: HashMap<String, J>,
    structs: HashMap<String, J>,
    procs: HashMap<String, J>,
}

fn defs() -> &'static Defs {
    static D: OnceLock<Defs> = OnceLock::new();
    D.get_or_init(|| {
        let mut d = Defs { pools: HashMap::new(), structs: HashMap::new(), procs: HashMap::new() };
        let Some(a) = crate::game::addon::get() else { return d };
        for p in a.packs.iter() {
            for (sub, key) in [
                ("worldgen/template_pools", "minecraft:template_pool"),
                ("worldgen/jigsaw_structures", "minecraft:jigsaw"),
                ("worldgen/structures", "minecraft:jigsaw"),
                ("worldgen/processors", "minecraft:processor_list"),
            ] {
                let mut stack = vec![p.dir.join(sub)];
                while let Some(dir) = stack.pop() {
                    let Ok(rd) = std::fs::read_dir(&dir) else { continue };
                    for e in rd.flatten() {
                        let path = e.path();
                        if path.is_dir() {
                            stack.push(path);
                            continue;
                        }
                        let Some(j) = std::fs::read(&path).ok().and_then(|b| crate::game::addon::parse_json(&b)) else { continue };
                        let v = &j[key];
                        let Some(id) = v["description"]["identifier"].as_str() else { continue };
                        if key == "minecraft:jigsaw" {
                            d.structs.insert(id.to_string(), v.clone());
                        } else if key == "minecraft:processor_list" {
                            d.procs.insert(id.to_string(), v["processors"].clone());
                        } else {
                            d.pools.insert(id.to_string(), v.clone());
                        }
                    }
                }
            }
        }
        d
    })
}

/// 部品の中のジグソー（回したあとの位置・向き）
#[derive(Clone)]
struct Jig {
    at: [i32; 3],
    face: i32,
    name: String,
    target: String,
    pool: String,
    final_state: String,
}

/// 池の部品（場所・処理・地形に合わせるか）
#[derive(Clone)]
struct El {
    loc: String,
    procs: Vec<J>,
    terrain: bool,
}

/// element の processors（名前・{processors: […]}・並び）を処理の並びに
fn procs_of(v: &J) -> Vec<J> {
    match v {
        J::String(id) => defs().procs.get(id).and_then(|p| p.as_array().cloned()).unwrap_or_else(|| {
            if id != "minecraft:empty" {
                missing(&format!("jigsaw の processors（{id} が無い）"));
            }
            vec![]
        }),
        J::Object(o) => o.get("processors").map(procs_of).unwrap_or_default(),
        J::Array(a) => a.clone(),
        _ => vec![],
    }
}

struct Piece {
    name: String,
    procs: Vec<J>,
    terrain: bool,
    rot: u8,
    min: [i32; 3],
    size: [i32; 3],
    jigs: Vec<Jig>,
}

/// facing_direction の向き（0 下・1 上・2 北・3 南・4 西・5 東）
const DIR: [[i32; 3]; 6] = [[0, -1, 0], [0, 1, 0], [0, 0, -1], [0, 0, 1], [-1, 0, 0], [1, 0, 0]];
fn opposite(f: i32) -> i32 {
    f ^ 1
}

fn jigs_of(w: &W, s: &st::Structure, rot: u8) -> Vec<Jig> {
    let blocks = &w.shared.blocks;
    let mut out = vec![];
    for (&i, be) in &s.block_entities {
        let Some(Some(rid)) = s.blocks.get(i) else { continue };
        if state::name(blocks, *rid) != "minecraft:jigsaw" {
            continue;
        }
        let (sy, sz) = (s.size[1] as usize, s.size[2] as usize);
        let (x, y, z) = ((i / sz / sy) as i32, ((i / sz) % sy) as i32, (i % sz) as i32);
        let at = st::transform([x, y, z], s.size, rot, (false, false));
        let r2 = st::rotate_block(blocks, *rid, rot, (false, false));
        let face = state::get_i(blocks, r2, "facing_direction").unwrap_or(1).clamp(0, 5);
        let g = |k: &str| be.str(k).map(|v| v.to_string()).unwrap_or_default();
        out.push(Jig { at, face, name: g("name"), target: g("target"), pool: g("target_pool"), final_state: g("final_state") });
    }
    out.sort_by_key(|j| (j.at[1], j.at[0], j.at[2]));
    out
}

struct Ctx2<'a, 'b> {
    w: &'a mut W<'b>,
    root: std::path::PathBuf,
    rng: u64,
}

impl Ctx2<'_, '_> {
    fn rand(&mut self) -> f64 {
        let mut x = self.rng | 1;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng = x;
        (x >> 11) as f64 / (1u64 << 53) as f64
    }
    fn load(&self, name: &str) -> Option<Arc<st::Structure>> {
        st::load(self.w.shared, &self.root, &st::full_name(name))
    }
    /// 池の部品の名前（重みで並べ替えた順。空の部品は None）。fallback も後ろに足す
    fn pool_order(&mut self, pool: &str, depth: u32) -> Vec<Option<El>> {
        let Some(p) = defs().pools.get(pool) else { return vec![] };
        let mut es: Vec<(f64, Option<El>)> = vec![];
        for e in p["elements"].as_array().into_iter().flatten() {
            let el = &e["element"];
            let w = e["weight"].as_f64().unwrap_or(1.0).max(0.0);
            let loc = match el["element_type"].as_str().unwrap_or("minecraft:single_pool_element") {
                "minecraft:empty_pool_element" => None,
                _ => el["location"].as_str().map(|s| El {
                    loc: s.to_string(),
                    procs: procs_of(&el["processors"]),
                    terrain: el["projection"].as_str() == Some("minecraft:terrain_matching"),
                }),
            };
            // 重みつきの順（Efraimidis–Spirakis）
            let key = if w > 0.0 { self.rand().powf(1.0 / w) } else { 0.0 };
            es.push((key, loc));
        }
        es.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut v: Vec<Option<El>> = es.into_iter().map(|e| e.1).collect();
        if let Some(fb) = p["fallback"].as_str() {
            if fb != pool && depth < 8 {
                v.extend(self.pool_order(fb, depth + 1));
            }
        }
        v
    }
}

fn overlaps(a: &Piece, min: [i32; 3], size: [i32; 3]) -> bool {
    (0..3).all(|i| min[i] < a.min[i] + a.size[i] && a.min[i] < min[i] + size[i])
}

/// 組む。start は (池, 始まりのジグソーの名前, 位置)。戻りは置く部品
fn assemble(c: &mut Ctx2, pool: &str, start_jig: Option<&str>, at: [i32; 3], max_depth: u32, max_dist: i32) -> Option<Vec<Piece>> {
    let mut pieces: Vec<Piece> = vec![];
    // 始まりの部品
    'start: for el in c.pool_order(pool, 0).into_iter().flatten() {
        let Some(s) = c.load(&el.loc) else { continue };
        let r0 = (c.rand() * 4.0) as u8;
        for k in 0..4u8 {
            let rot = (r0 + k) & 3;
            let jigs = jigs_of(c.w, &s, rot);
            let off = match start_jig {
                Some(n) => match jigs.iter().find(|j| j.name == n) {
                    Some(j) => j.at,
                    None => continue,
                },
                None => [0, 0, 0],
            };
            let min = [at[0] - off[0], at[1] - off[1], at[2] - off[2]];
            let size = st::rotated_size(s.size, rot);
            pieces.push(Piece { name: el.loc.clone(), procs: el.procs.clone(), terrain: el.terrain, rot, min, size, jigs });
            break 'start;
        }
    }
    let first = pieces.first()?;
    let center = [first.min[0] + first.size[0] / 2, first.min[2] + first.size[2] / 2];
    // (部品の番号, ジグソーの番号, 深さ)
    let mut queue: Vec<(usize, usize, u32)> = (0..pieces[0].jigs.len()).map(|j| (0, j, 1)).collect();
    let mut qi = 0;
    let mut used: Vec<(usize, usize)> = vec![];
    while qi < queue.len() && pieces.len() < 256 {
        let (pi, ji, depth) = queue[qi];
        qi += 1;
        if depth > max_depth || used.contains(&(pi, ji)) {
            continue;
        }
        let src = pieces[pi].jigs[ji].clone();
        let pmin = pieces[pi].min;
        let sp = [pmin[0] + src.at[0], pmin[1] + src.at[1], pmin[2] + src.at[2]];
        let d = DIR[src.face as usize];
        let q = [sp[0] + d[0], sp[1] + d[1], sp[2] + d[2]];
        let want_face = opposite(src.face);
        'el: for el in c.pool_order(&src.pool, 0) {
            let Some(el) = el else { break };
            let Some(s) = c.load(&el.loc) else { continue };
            let r0 = (c.rand() * 4.0) as u8;
            for k in 0..4u8 {
                let rot = (r0 + k) & 3;
                let jigs = jigs_of(c.w, &s, rot);
                let size = st::rotated_size(s.size, rot);
                for (ki, kj) in jigs.iter().enumerate() {
                    if kj.name != src.target || kj.face != want_face {
                        continue;
                    }
                    let min = [q[0] - kj.at[0], q[1] - kj.at[1], q[2] - kj.at[2]];
                    if pieces.iter().any(|p| overlaps(p, min, size)) {
                        continue;
                    }
                    let far = [(min[0] - center[0]).abs(), (min[0] + size[0] - center[0]).abs(), (min[2] - center[1]).abs(), (min[2] + size[2] - center[1]).abs()];
                    if far.iter().any(|&f| f > max_dist) {
                        continue;
                    }
                    let n = pieces.len();
                    used.push((pi, ji));
                    used.push((n, ki));
                    for j in 0..jigs.len() {
                        if j != ki {
                            queue.push((n, j, depth + 1));
                        }
                    }
                    pieces.push(Piece { name: el.loc.clone(), procs: el.procs.clone(), terrain: el.terrain, rot, min, size, jigs });
                    break 'el;
                }
            }
        }
    }
    Some(pieces)
}

/// 処理の述語（ブロック）
fn pred_block(c: &mut Ctx2, p: &J, rid: u32) -> bool {
    let blocks = &c.w.shared.blocks;
    let norm = |n: &str| if n.contains(':') { n.to_string() } else { format!("minecraft:{n}") };
    let prob = |c: &mut Ctx2| c.rand() < p["probability"].as_f64().unwrap_or(1.0);
    let state_is = |c: &Ctx2| {
        let bs = &p["block_state"];
        let (n, st) = match bs {
            J::String(n) => (n.as_str(), None),
            J::Object(o) => (o.get("name").and_then(|v| v.as_str()).unwrap_or(""), o.get("states")),
            _ => ("", None),
        };
        super::feature1::resolve_in(&c.w.shared.blocks, n, st) == Some(rid)
    };
    match p["predicate_type"].as_str().unwrap_or("minecraft:always_true") {
        "minecraft:always_true" => true,
        "minecraft:block_match" => state::name(blocks, rid) == norm(p["block"].as_str().unwrap_or("")),
        "minecraft:random_block_match" => state::name(blocks, rid) == norm(p["block"].as_str().unwrap_or("")) && prob(c),
        "minecraft:blockstate_match" => state_is(c),
        "minecraft:random_blockstate_match" => state_is(c) && prob(c),
        "minecraft:tag_match" => {
            let name = state::name(blocks, rid).to_string();
            let tag = p["tag"].as_str().unwrap_or("");
            super::world1::block_tags(c.w.shared, rid, &name).iter().any(|t| t == tag || t.strip_prefix("minecraft:") == Some(tag))
        }
        t => {
            missing(&format!("jigsaw の processors の述語 {t}"));
            false
        }
    }
}

/// 処理の述語（位置）。origin は部品の角
fn pred_pos(c: &mut Ctx2, p: &J, pos: [i32; 3], origin: [i32; 3]) -> bool {
    match p["predicate_type"].as_str().unwrap_or("minecraft:always_true") {
        "minecraft:always_true" => true,
        "minecraft:axis_aligned_linear_pos" => {
            let ax = match p["axis"].as_str().unwrap_or("y") {
                "x" => 0,
                "z" => 2,
                _ => 1,
            };
            let f = |k: &str, d: f64| p[k].as_f64().unwrap_or(d);
            let (c0, c1, d0, d1) = (f("min_chance", 0.0), f("max_chance", 0.0), f("min_dist", 0.0), f("max_dist", 0.0));
            let dist = (pos[ax] - origin[ax]).abs() as f64;
            // Java の clampedMap（d0==d1 なら c0）
            let chance = if d1 <= d0 { c0 } else { c0 + (c1 - c0) * ((dist - d0) / (d1 - d0)).clamp(0.0, 1.0) };
            c.rand() <= chance
        }
        t => {
            missing(&format!("jigsaw の processors の位置の述語 {t}"));
            false
        }
    }
}

/// 1 つの位置に処理を当てる。None = 置かない（世界のブロックのまま）
fn process_one(c: &mut Ctx2, procs: &[J], input: u32, pre: u32, pos: [i32; 3], origin: [i32; 3]) -> Option<u32> {
    let mut cur = input;
    for pr in procs {
        match pr["processor_type"].as_str().unwrap_or("") {
            "minecraft:block_ignore" => {
                let n = state::name(&c.w.shared.blocks, cur).to_string();
                for b in pr["blocks"].as_array().into_iter().flatten() {
                    let hit = match b {
                        J::String(x) => n == if x.contains(':') { x.clone() } else { format!("minecraft:{x}") },
                        J::Object(o) => {
                            let bn = o.get("name").and_then(|v| v.as_str()).unwrap_or("");
                            match o.get("states") {
                                Some(st) => super::feature1::resolve_in(&c.w.shared.blocks, bn, Some(st)) == Some(cur),
                                None => n == if bn.contains(':') { bn.to_string() } else { format!("minecraft:{bn}") },
                            }
                        }
                        _ => false,
                    };
                    if hit {
                        return None;
                    }
                }
            }
            "minecraft:protected_blocks" => {
                let tag = pr["value"].as_str().unwrap_or("");
                let n = state::name(&c.w.shared.blocks, pre).to_string();
                if super::world1::block_tags(c.w.shared, pre, &n).iter().any(|t| t == tag || t.strip_prefix("minecraft:") == Some(tag)) {
                    return None;
                }
            }
            "minecraft:rule" => {
                for r in pr["rules"].as_array().into_iter().flatten() {
                    if !pred_block(c, &r["input_predicate"], cur) {
                        continue;
                    }
                    if !r["location_predicate"].is_null() && !pred_block(c, &r["location_predicate"], pre) {
                        continue;
                    }
                    if !r["position_predicate"].is_null() && !pred_pos(c, &r["position_predicate"], pos, origin) {
                        continue;
                    }
                    let o = &r["output_state"];
                    let (n, st) = match o {
                        J::String(n) => (n.as_str(), None),
                        _ => (o["name"].as_str().unwrap_or(""), o.get("states")),
                    };
                    if let Some(rid) = super::feature1::resolve_in(&c.w.shared.blocks, n, st) {
                        cur = rid;
                    }
                    break;
                }
            }
            // capped は部品全体で（put_piece の最後）
            "minecraft:capped" => {}
            t => missing(&format!("jigsaw の processors の種類 {t}")),
        }
    }
    Some(cur)
}

/// 処理・地形合わせのある部品を置く。heights は柱ごとの置く前の地表
fn put_piece(c: &mut Ctx2, dim: i32, p: &Piece, heights: &HashMap<(i32, i32), i32>, ents: bool) -> bool {
    let Some(s) = c.load(&p.name) else { return false };
    let blocks_rot = |c: &Ctx2, rid: u32| st::rotate_block(&c.w.shared.blocks, rid, p.rot, (false, false));
    let (sx, sy, sz) = (s.size[0], s.size[1], s.size[2]);
    // (世界の位置, 型のブロック（回したもの）, 置く前)
    let mut list: Vec<([i32; 3], u32, u32)> = vec![];
    for x in 0..sx {
        for y in 0..sy {
            for z in 0..sz {
                let Some(Some(rid)) = s.blocks.get(s.idx(x, y, z)) else { continue };
                let t = st::transform([x, y, z], s.size, p.rot, (false, false));
                let wx = p.min[0] + t[0];
                let wz = p.min[2] + t[2];
                let wy = if p.terrain { heights.get(&(wx, wz)).copied().unwrap_or(p.min[1]) - 1 + t[1] } else { p.min[1] + t[1] };
                let pos = [wx, wy, wz];
                let pre = block::rid_at(c.w, dim, pos).unwrap_or(c.w.shared.air);
                list.push((pos, blocks_rot(c, *rid), pre));
            }
        }
    }
    // 型どおりはそのまま /structure load（ブロックエンティティ・実体・水の 2 層目も）。地形合わせは 1 つずつ
    if !p.terrain {
        let line = format!("structure load \"{}\" {} {} {} {}_degrees none {ents} true", st::full_name(&p.name), p.min[0], p.min[1], p.min[2], p.rot as u32 * 90);
        let mut o = crate::game::commands::Out::default();
        crate::game::commands::run_line(c.w, &server_ctx(dim), &line, &mut o);
        if o.success == 0 {
            return false;
        }
    }
    let mut fin: Vec<Option<u32>> = Vec::with_capacity(list.len());
    for &(pos, t, pre) in &list {
        fin.push(process_one(c, &p.procs, t, pre, pos, p.min));
    }
    // capped: 部品全体のうち limit 個までだけ delegate を当てる（場所は乱数で選ぶ）
    for pr in p.procs.iter().filter(|x| x["processor_type"].as_str() == Some("minecraft:capped")) {
        let lim = match &pr["limit"] {
            J::Number(n) => n.as_i64().unwrap_or(0),
            J::Object(o) => {
                let lo = o.get("min_inclusive").or(o.get("min")).and_then(|v| v.as_i64()).unwrap_or(0);
                let hi = o.get("max_inclusive").or(o.get("max")).and_then(|v| v.as_i64()).unwrap_or(lo);
                lo + (c.rand() * ((hi - lo + 1).max(1)) as f64) as i64
            }
            _ => 0,
        };
        let del = vec![pr["delegate"].clone()];
        let mut order: Vec<usize> = (0..list.len()).collect();
        for i in (1..order.len()).rev() {
            let j = (c.rand() * (i + 1) as f64) as usize;
            order.swap(i, j.min(i));
        }
        let mut n = 0;
        for i in order {
            if n >= lim {
                break;
            }
            let Some(cur) = fin[i] else { continue };
            let (pos, _, pre) = list[i];
            if let Some(nv) = process_one(c, &del, cur, pre, pos, p.min) {
                if nv != cur {
                    fin[i] = Some(nv);
                    n += 1;
                }
            }
        }
    }
    for (i, &(pos, t, pre)) in list.iter().enumerate() {
        let want = fin[i].unwrap_or(pre);
        // structure load で t が置かれている（地形合わせは何も置いていない）
        if p.terrain || want != t {
            block::set_rid(c.w, dim, pos, want);
        }
    }
    true
}

/// 置く（/structure load と同じ）。戻りは全体の箱（最小・最大）
fn put(c: &mut Ctx2, dim: i32, pieces: &[Piece], keep: bool, entities: bool) -> Option<([i32; 3], [i32; 3])> {
    let mut lo = [i32::MAX; 3];
    let mut hi = [i32::MIN; 3];
    // 地形合わせの柱の高さは、どれも置く前に量る（あとの部品が前の部品の上に乗らないように）
    let mut heights: HashMap<(i32, i32), i32> = HashMap::new();
    for p in pieces.iter().filter(|p| p.terrain) {
        for x in p.min[0]..p.min[0] + p.size[0] {
            for z in p.min[2]..p.min[2] + p.size[2] {
                heights.entry((x, z)).or_insert_with(|| height_at(c.w, dim, x, z));
            }
        }
    }
    // ジグソーの置き換えの位置（地形合わせは柱の高さに合わせる）
    let jig_pos = |p: &Piece, j: &Jig| -> [i32; 3] {
        let (x, z) = (p.min[0] + j.at[0], p.min[2] + j.at[2]);
        let y = if p.terrain { heights.get(&(x, z)).copied().unwrap_or(p.min[1]) - 1 + j.at[1] } else { p.min[1] + j.at[1] };
        [x, y, z]
    };
    for p in pieces {
        let ok = if p.procs.is_empty() && !p.terrain {
            let line = format!("structure load \"{}\" {} {} {} {}_degrees none {entities} true", st::full_name(&p.name), p.min[0], p.min[1], p.min[2], p.rot as u32 * 90);
            let mut o = crate::game::commands::Out::default();
            crate::game::commands::run_line(c.w, &server_ctx(dim), &line, &mut o);
            o.success != 0
        } else {
            put_piece(c, dim, p, &heights, entities)
        };
        if !ok {
            continue;
        }
        for i in 0..3 {
            lo[i] = lo[i].min(p.min[i]);
            hi[i] = hi[i].max(p.min[i] + p.size[i] - 1);
        }
    }
    if lo[0] == i32::MAX {
        return None;
    }
    if !keep {
        for p in pieces {
            for j in &p.jigs {
                let fs = if j.final_state.is_empty() { "minecraft:air" } else { j.final_state.as_str() };
                let name = if fs.contains(':') { fs.to_string() } else { format!("minecraft:{fs}") };
                if let Some(b) = c.w.shared.blocks.default_of(&name) {
                    let rid = b.network_hash;
                    block::set_rid(c.w, dim, jig_pos(p, j), rid);
                }
            }
        }
    }
    Some((lo, hi))
}

fn height_at(w: &W, dim: i32, x: i32, z: i32) -> i32 {
    let (lo, top) = match dim {
        1 => (0, 127),
        2 => (0, 255),
        d => { let r = crate::world::terrain_gen::y_range(d); (r.0, r.1 - 1) }
    };
    let air = w.shared.air;
    let mut y = top;
    while y >= lo {
        if block::rid_at(w, dim, [x, y, z]).is_some_and(|r| r != air) {
            return y + 1;
        }
        y -= 1;
    }
    lo
}

fn seed() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(7) | 1
}

/// 箱の 6 つの数の JSON か、"!" で始まる失敗の文
fn out(f: impl FnOnce() -> std::result::Result<Vec<i32>, String>) -> String {
    match f() {
        Ok(v) => serde_json::to_string(&v).unwrap_or_default(),
        Err(e) => format!("!{e}"),
    }
}

pub(super) fn register<'js>(ctx: &Ctx<'js>, o: &Object<'js>, _p: &Pk) -> Result<()> {
    // placeJigsaw(池, 始まりのジグソーの名前, 深さ, 次元, 位置, keep, entities) → [x0,y0,z0,x1,y1,z1] か文字（失敗の理由）
    o.set(
        "w1_jigsaw",
        Function::new(ctx.clone(), |pool: String, target: String, depth: u32, dim: i32, at: Vec<i32>, keep: bool, ents: bool| -> String {
            out(|| {
            if !defs().pools.contains_key(&pool) {
                return Err(format!("Template pool '{pool}' does not exist"));
            }
            with_w(|w| {
                let root = w.shared.players_dir.parent().map(|p| p.to_path_buf()).unwrap_or_default();
                let mut c = Ctx2 { w, root, rng: seed() };
                let ps = assemble(&mut c, &pool, Some(&target), [at[0], at[1], at[2]], depth.clamp(1, 20), 128).ok_or_else(|| format!("No piece in pool '{pool}' has a jigsaw named '{target}'"))?;
                let (lo, hi) = put(&mut c, dim, &ps, keep, ents).ok_or("Failed to place the jigsaw pieces")?;
                Ok(vec![lo[0], lo[1], lo[2], hi[0], hi[1], hi[2]])
            })
            .unwrap_or_else(|| Err("world is not ready".into()))
            })
        })?,
    )?;
    // placeJigsawStructure(名前, 次元, 位置, ignoreStartHeight, keep, entities)
    o.set(
        "w1_jigsaw_struct",
        Function::new(ctx.clone(), |id: String, dim: i32, at: Vec<i32>, ignore_h: bool, keep: bool, ents: bool| -> String {
            out(|| {
            let Some(d) = defs().structs.get(&id) else { return Err(format!("Jigsaw structure '{id}' does not exist")) };
            let pool = d["start_pool"].as_str().unwrap_or("").to_string();
            let depth = d["max_depth"].as_u64().unwrap_or(7).clamp(1, 20) as u32;
            let dist = d["max_distance_from_center"].as_i64().or_else(|| d["max_distance_from_center"]["horizontal"].as_i64()).unwrap_or(80) as i32;
            let start_jig = d["start_jigsaw_name"].as_str().map(|s| s.to_string());
            with_w(|w| {
                let mut y = at[1];
                if !ignore_h {
                    // start_height: {type: constant, value: {absolute: n}} などの数だけ読む。heightmap_projection があれば地表からのずれ
                    let sh = &d["start_height"];
                    let v = sh["value"]["absolute"].as_i64().or_else(|| sh["value"].as_i64()).or_else(|| sh["absolute"].as_i64()).unwrap_or(0) as i32;
                    y = match d["heightmap_projection"].as_str() {
                        Some("world_surface") | Some("ocean_floor") => height_at(w, dim, at[0], at[2]) + v,
                        _ if sh.is_null() => at[1],
                        _ => v,
                    };
                }
                let root = w.shared.players_dir.parent().map(|p| p.to_path_buf()).unwrap_or_default();
                let mut c = Ctx2 { w, root, rng: seed() };
                let ps = assemble(&mut c, &pool, start_jig.as_deref(), [at[0], y, at[2]], depth, dist).ok_or_else(|| format!("Start pool '{pool}' has no usable piece"))?;
                let (lo, hi) = put(&mut c, dim, &ps, keep, ents).ok_or("Failed to place the jigsaw pieces")?;
                Ok(vec![lo[0], lo[1], lo[2], hi[0], hi[1], hi[2]])
            })
            .unwrap_or_else(|| Err("world is not ready".into()))
            })
        })?,
    )?;
    Ok(())
}
