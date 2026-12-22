//! ブロックのコマンド: setblock・fill・clone・testforblock・testforblocks（上限 32768 ブロック）。
//! 読むのも書くのもチャンクごとにまとめる（KwfWorld::read_box・set_blocks）。
//! 変えたブロックが多いときは UpdateBlock を並べず、そのチャンクを送り直す。

use super::cmd_parse::{block_states, Args, StateVal};
use super::commands::{block_of, resolve, syntax, Ctx, Out, W};
use crate::proto::nbt::{Compound, Value};
use crate::proto::packets as pk;
use crate::sv;

/// fill・clone・testforblocks で一度に扱える数（BDS と同じ）。
pub const MAX_BLOCKS: i64 = 32768;

/// 名前と状態で指したブロック（状態は書いたものだけ）。
#[derive(Clone, Debug)]
pub struct BlockSpec {
    pub name: String,
    pub states: Vec<(String, StateVal)>,
}

type Fail = (&'static str, Vec<String>);

/// ブロックの名前と、続く状態 [..] を読む。
/// BDS のコマンドの Block の列挙に載っているか（バニラの名前だけを見る。独自ブロックはいつも true）。
/// 載っていないバニラの名前（教育版のブロック・element_*・色つきの *_double_slab・古い内部用など）は、BDS では setblock・fill
/// などで構文の誤り（BDS 1.26.70.3: KDS の表にあって列挙に無い 218 個がすべて commands.generic.syntax で、その名前を指した。
/// 列挙にある 10 個は置けた。tools/eye-water/edu.py）
pub fn vanilla_command_block(n: &str) -> bool {
    static NAMES: std::sync::OnceLock<std::collections::HashSet<String>> = std::sync::OnceLock::new();
    let full = if n.contains(':') { n.to_string() } else { format!("minecraft:{n}") };
    let Some(short) = full.strip_prefix("minecraft:") else { return true };
    let names = NAMES.get_or_init(|| super::command_tree::tree().enum_values("Block").into_iter().map(|v| v.trim_start_matches("minecraft:").to_string()).collect());
    names.is_empty() || names.contains(short)
}

pub fn read_block(a: &mut Args) -> Result<BlockSpec, Fail> {
    // 数字の ID（`setblock ~ ~ ~ 35`）と、名前の後の数字の data 値（`wool 14`）は BDS 1.26.66 では構文エラー（その数字を指す）
    let digits = |a: &Args| a.peek().is_some_and(|t| !t.is_empty() && t.bytes().all(|c| c.is_ascii_digit()));
    if digits(a) {
        return Err(("commands.generic.syntax", a.syntax_params()));
    }
    if a.peek().is_some_and(|t| {
        let n = t.split('[').next().unwrap_or("").to_ascii_lowercase();
        crate::game::addon_blocks::hidden_in_commands(&n) || !vanilla_command_block(&n)
    }) {
        return Err(("commands.generic.syntax", a.syntax_params()));
    }
    let Some(tok) = a.next() else { return Err(("commands.generic.syntax", a.syntax_params())) };
    let (name, attached) = match tok.find('[') {
        Some(i) => (tok[..i].to_string(), Some(tok[i..].to_string())),
        None => (tok, None),
    };
    let st = match attached {
        Some(s) => Some(s),
        None if a.peek().is_some_and(|p| p.starts_with('[')) => a.next(),
        None => None,
    };
    let states = match st {
        Some(s) => block_states(&s).ok_or(("commands.blockstate.invalidState", sv![s]))?,
        None => vec![],
    };
    if digits(a) {
        return Err(("commands.generic.syntax", a.syntax_params()));
    }
    let name = name.to_ascii_lowercase();
    let name = if name.contains(':') { name } else { format!("minecraft:{name}") };
    Ok(BlockSpec { name, states })
}

/// true/false の状態に数は書けない（12/22 BDS: lever ["open_bit"=1] は valueError）
fn state_value(cur: &Value, v: &StateVal) -> Option<Value> {
    Some(match (cur, v) {
        (Value::Byte(_), StateVal::Bool(b)) => Value::Byte(*b as i8),
        (Value::Int(_), StateVal::Int(i)) => Value::Int(*i),
        (Value::String(_), StateVal::Str(s)) => Value::String(s.clone()),
        _ => return None,
    })
}

/// 今の表に無い名前（minecraft:planks＋wood_type など）を、書いた状態ごと今の版へ読み替える（Blocks::resolve）。
fn legacy<'a>(blocks: &'a crate::data::Blocks, spec: &BlockSpec) -> Option<&'a crate::data::BlockState> {
    if blocks.default_of(&spec.name).is_some() {
        return None;
    }
    let mut c = Compound::new();
    for (k, v) in &spec.states {
        c.insert(
            k.clone(),
            match v {
                StateVal::Bool(b) => Value::Byte(*b as i8),
                StateVal::Int(i) => Value::Int(*i),
                StateVal::Str(s) => Value::String(s.clone()),
            },
        );
    }
    let b = blocks.resolve(&spec.name, &c, 0)?;
    // 読み替えで名前が変わったものだけ（同じ名前のまま近い状態を当てたものは「無い名前」のまま）
    (b.name != spec.name).then_some(b)
}

fn state_json(v: &StateVal) -> serde_json::Value {
    match v {
        StateVal::Bool(b) => (*b).into(),
        StateVal::Int(i) => (*i as i64).into(),
        StateVal::Str(s) => s.clone().into(),
    }
}

/// 今の名前 + 書いた状態 → ブロック。BDS 1.26.66 で撮った動き:
/// - 消えた状態（red_wool の color など。src/world/upgrade.rs の aliases）も書ける: `red_wool ["color"="blue"]` → blue_wool、
///   `oak_log ["old_log_type"="birch"]` → birch_log、`brick_slab ["top_slot_bit"=true]` → 上付き。今の状態は行き先にあれば持っていく。
/// - 無い状態・合わない値・型はコマンドの失敗（ScriptAPI は捨てるが、コマンドは失敗する）。
///
/// 返す 2 つ目は、書いた状態で決まった今の状態の名前（testforblock などで比べる所）。
fn apply_spec<'a>(blocks: &'a crate::data::Blocks, def: &'a crate::data::BlockState, spec: &BlockSpec) -> Result<(&'a crate::data::BlockState, Vec<String>), Fail> {
    use crate::world::upgrade::{aliases, Alias};
    let mut name = spec.name.as_str();
    let mut st: Compound = def.states.clone();
    let al = aliases(&spec.name);
    let mut touched = vec![];
    // 消えた状態を先に当てる（名前が変わることがある）
    let mut mirrored = vec![];
    for (k, v) in &spec.states {
        if st.get(k).is_some() {
            continue;
        }
        match al.iter().find(|(a, _)| a == k) {
            None => return Err(("commands.blockstate.stateError", sv![k, spec.name])),
            Some((_, Alias::Fixed(fv, dest))) => {
                let j = state_json(v);
                if &j != fv {
                    let n = dest.get(&j.to_string()).ok_or(("commands.blockstate.valueError", sv![spec.name]))?;
                    name = n.as_str();
                }
            }
            Some((_, Alias::Mirror(r, map))) => {
                if spec.states.iter().any(|(k2, _)| k2 == r) {
                    continue;
                }
                let j = state_json(v);
                let (rv, _) = map.iter().find(|(_, av)| *av == j).ok_or(("commands.blockstate.valueError", sv![spec.name]))?;
                mirrored.push((r.clone(), rv.clone()));
            }
        }
    }
    if name != spec.name {
        let nd = blocks.default_of(name).ok_or(("commands.blockstate.valueError", sv![spec.name]))?;
        let mut nc = nd.states.clone();
        for (k, v) in &st.0 {
            if nc.get(k).is_some() {
                let mut t = nc.clone();
                t.insert(k.clone(), v.clone());
                if blocks.find(name, &t).is_some() {
                    nc = t;
                }
            }
        }
        st = nc;
    }
    for (r, rv) in mirrored {
        let Some(cur) = st.get(&r).cloned() else { continue };
        let nv = match (&cur, &rv) {
            (Value::String(_), serde_json::Value::String(s)) => Value::String(s.clone()),
            (Value::Byte(_), serde_json::Value::Bool(b)) => Value::Byte(*b as i8),
            (Value::Byte(_), serde_json::Value::Number(n)) => Value::Byte(n.as_i64().unwrap_or(0) as i8),
            (Value::Int(_), serde_json::Value::Number(n)) => Value::Int(n.as_i64().unwrap_or(0) as i32),
            _ => continue,
        };
        st.insert(r.clone(), nv);
        touched.push(r);
    }
    for (k, v) in &spec.states {
        let Some(cur) = st.get(k).cloned() else { continue };
        let nv = state_value(&cur, v).ok_or_else(|| ("commands.blockstate.valueError", sv![k, spec.name]))?;
        st.insert(k.clone(), nv);
        touched.push(k.clone());
    }
    // 引数は [状態の名前, ブロック]（12/8 BDS で確かめた）
    let key = spec.states.first().map(|(k, _)| k.clone()).unwrap_or_default();
    blocks.find(name, &st).map(|b| (b, touched)).ok_or(("commands.blockstate.valueError", sv![key, spec.name]))
}

/// コマンドで状態を書かなかったときの既定。表の最初の状態と BDS の既定が違うものだけ、ここで合わせる。
/// BDS 1.26.70.3 に全ブロックを setblock させて比べた（12/10。tools/use-cmp/defaults.py の「状態だけ違う」）:
/// 鍾乳石・つらら・硫黄のとげは hanging の tip、チェスト類と石切台は北向き、アメジストの芽・氷の結晶は上向き、
/// グロウライケン・スカルクヴェイン・樹脂のかたまりは全部の面（63）、ツタは横 4 面（15）、怪しい砂・砂利は hanging、
/// 額縁は 5・はしごは 3、大きなドリップリーフは頭、ベッドは頭の側、など。
/// （洞窟のツタ・ウィーピングバイン・ツイスティングバインの age は BDS では乱数。ここでは 0 のまま）
fn cmd_default<'a>(blocks: &'a crate::data::Blocks, name: &str) -> Option<&'a crate::data::BlockState> {
    let def = blocks.default_of(name)?;
    let s = |v: &str| Value::String(v.into());
    let short = name.strip_prefix("minecraft:").unwrap_or(name);
    let over: Vec<(&str, Value)> = match short {
        "pointed_dripstone" | "icicle" | "sulfur_spike" => vec![("hanging", Value::Byte(1)), ("dripstone_thickness", s("tip"))],
        "stonecutter_block" => vec![("minecraft:cardinal_direction", s("north"))],
        n if n == "chest" || n.ends_with("_chest") => vec![("minecraft:cardinal_direction", s("north"))],
        "small_amethyst_bud" | "medium_amethyst_bud" | "large_amethyst_bud" | "amethyst_cluster" | "ice_crystal" => vec![("minecraft:block_face", s("up"))],
        "resin_clump" | "glow_lichen" | "sculk_vein" => vec![("multi_face_direction_bits", Value::Int(63))],
        "vine" => vec![("vine_direction_bits", Value::Int(15))],
        "suspicious_sand" | "suspicious_gravel" => vec![("hanging", Value::Byte(1))],
        "frame" => vec![("facing_direction", Value::Int(5))],
        "ladder" => vec![("facing_direction", Value::Int(3))],
        "small_dripleaf_block" => vec![("minecraft:cardinal_direction", s("east")), ("upper_block_bit", Value::Byte(1))],
        "big_dripleaf" => vec![("big_dripleaf_head", Value::Byte(1))],
        "pale_hanging_moss" => vec![("tip", Value::Byte(1))],
        "mushroom_stem" => vec![("huge_mushroom_bits", Value::Int(15))],
        "bed" | "straw_bed" => vec![("head_piece_bit", Value::Byte(1))],
        "trip_wire" => vec![("suspended_bit", Value::Byte(1))],
        "scaffolding" => vec![("bottom", Value::Byte(1))],
        _ => vec![],
    };
    if !over.is_empty() {
        let mut st = def.states.clone();
        for (k, v) in over {
            if st.get(k).is_some() {
                st.insert(k, v);
            }
        }
        if let Some(b) = blocks.find(name, &st) {
            return Some(b);
        }
    }
    Some(def)
}

/// 置くブロックのハッシュ（書いていない状態は既定のまま）。
pub fn spec_hash(w: &W, spec: &BlockSpec) -> Result<u32, Fail> {
    let blocks = &w.shared.blocks;
    let Some(def) = cmd_default(blocks, &spec.name) else {
        return legacy(blocks, spec).map(|b| b.network_hash).ok_or(("commands.setblock.notFound", sv![spec.name.trim_start_matches("minecraft:")]));
    };
    apply_spec(blocks, def, spec).map(|(b, _)| b.network_hash)
}

/// 書いた状態がそのブロックにあるか（無い名前・合わない値は BDS では比べる前に失敗。12/22: testforblock … dirt ["a"="b"] は stateError）
pub fn check_states(w: &W, spec: &BlockSpec) -> Result<(), Fail> {
    if spec.states.is_empty() {
        return Ok(());
    }
    match spec_hash(w, spec) {
        Err(e) if e.0.starts_with("commands.blockstate.") => Err(e),
        _ => Ok(()),
    }
}

/// そのブロックが spec に合うか（名前と、書いた状態だけを見る）。
pub fn spec_matches(w: &W, spec: &BlockSpec, hash: u32) -> bool {
    let blocks = &w.shared.blocks;
    let Some(b) = blocks.by_hash(hash) else { return false };
    let plain = b.name == spec.name && spec.states.iter().all(|(k, _)| b.states.get(k).is_some());
    if plain {
        return spec.states.iter().all(|(k, v)| b.states.get(k).is_some_and(|cur| state_value(cur, v).as_ref() == Some(cur)));
    }
    if spec.states.is_empty() {
        return b.name != spec.name && legacy(blocks, spec).is_some_and(|l| l.name == b.name);
    }
    match blocks.default_of(&spec.name) {
        // 消えた状態を書いたとき（blue_wool ["color"="red"] は red_wool に合う）: 読み替えた名前と、書いて決まった状態で比べる
        Some(def) => apply_spec(blocks, def, spec).is_ok_and(|(t, touched)| t.name == b.name && touched.iter().all(|k| t.states.get(k) == b.states.get(k))),
        // 古い名前で書いたとき: 読み替えた名前（状態を書いていれば状態も）で比べる
        None => legacy(blocks, spec).is_some_and(|l| if spec.states.is_empty() { l.name == b.name } else { l.network_hash == hash }),
    }
}

fn world_or_err<'a>(shared: &'a super::session::Shared, o: &mut Out) -> Option<&'a crate::world::source::KwfWorld> {
    if shared.world().is_none() {
        o.err("§cワールド（KARO_WORLD）が読み込まれていないので、ブロックを変えられません", vec![]);
    }
    shared.world()
}

fn block_name(w: &W, h: u32) -> String {
    w.shared.blocks.by_hash(h).map(|b| b.name.trim_start_matches("minecraft:").to_string()).unwrap_or_else(|| "unknown".into())
}

/// コマンド（setblock・fill・clone・structure load）で置いたあと、置いた所と 6 方向の隣の「つながりで決まる形」
/// （塀・板ガラス・鉄格子・柵・柵のゲートの塀の中）を計算し直し、changes に足す。BDS 1.26.70.3 は fill・setblock・clone・
/// structure load のどれでも、置いた鉄格子・塀と隣を計算し直す（fill で並べた鉄格子がつながり、structure load で置いた 1 本も
/// 両隣とつながった。12/18 ゲートの墓室の鉄格子がつながらない件。前の KDS は書いたまま＝表の既定のつながりなし）。
/// 上の物で下の塀の形が決まるので、高い所から順に計算する
pub fn reshape_changes(w: &W, changes: &mut Vec<([i32; 3], u32)>) {
    use crate::game::blocks::place;
    let shared = w.shared;
    let Some(c) = place::Ctx::new(shared) else { return };
    if changes.is_empty() || changes.len() > 200_000 {
        return;
    }
    let mut ps: Vec<[i32; 3]> = Vec::with_capacity(changes.len() * 2);
    for &(p, _) in changes.iter() {
        ps.push(p);
        for f in 0..6u8 {
            ps.push(place::side(p, f));
        }
    }
    ps.sort_by(|a, b| b[1].cmp(&a[1]).then(a[0].cmp(&b[0])).then(a[2].cmp(&b[2])));
    ps.dedup();
    let mut idx: std::collections::HashMap<[i32; 3], usize> = changes.iter().enumerate().map(|(i, (p, _))| (*p, i)).collect();
    for _ in 0..2 {
        let mut any = false;
        for &p in &ps {
            let r = c.get(p);
            if c.is_air(r) || !place::shape_by_neighbours(&c, r) {
                continue;
            }
            let d = place::derive(&c, p, r);
            if d == r {
                continue;
            }
            if !c.w.set_block(p, d, &shared.blocks, shared.air, shared.fallback_block) {
                continue;
            }
            any = true;
            crate::game::ticking::mark_cmd_reshaped(c.w.dim, std::iter::once(p));
            match idx.get(&p) {
                Some(&i) => changes[i].1 = d,
                None => {
                    idx.insert(p, changes.len());
                    changes.push((p, d));
                }
            }
        }
        if !any {
            break;
        }
    }
}

/// 変えたブロックを、そのチャンクを持っている人へ送る。
pub fn send_changes(w: &mut W, changes: &[([i32; 3], u32)]) {
    if changes.is_empty() {
        return;
    }
    let ids = w.players();
    if changes.len() <= 256 {
        for &(p, rid) in changes {
            let pkt = pk::update_block(p, rid);
            for &id in &ids {
                if w.sessions[&id].wants_chunk(p[0] >> 4, p[2] >> 4) {
                    w.out.push(id, pkt.clone());
                }
            }
        }
        return;
    }
    let Some(world) = w.shared.world() else { return };
    let mut chunks: Vec<(i32, i32)> = changes.iter().map(|(p, _)| (p[0] >> 4, p[2] >> 4)).collect();
    chunks.sort();
    chunks.dedup();
    for (x, z) in chunks {
        let holders: Vec<u64> = ids.iter().copied().filter(|id| w.sessions[id].wants_chunk(x, z)).collect();
        if holders.is_empty() {
            continue;
        }
        let pos = crate::world::bedrock::ChunkPos { x, z, dim: world.dim };
        let Ok(Some(c)) = world.network_chunk(pos, &w.shared.blocks, w.shared.air, w.shared.fallback_block) else { continue };
        let pkt = pk::level_chunk(x, z, world.dim, c.sub_count, &c.payload);
        for id in holders {
            w.out.push(id, pkt.clone());
        }
    }
}

/// 壊したときと同じく、粒を出して物を落とす（doTileDrops のとき）。
/// has_be: その位置にブロックエンティティがあった（中身も壊したときと同じに落とす。blocks/replaced.rs）
fn destroy_effects(w: &mut W, p: [i32; 3], old: u32, drops_left: &mut usize, has_be: bool) {
    if old == w.shared.air {
        return;
    }
    let c = [p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5];
    if *drops_left > 0 {
        let e = pk::level_event(2001, c, old as i32);
        w.broadcast(&e);
    }
    if !w.shared.body.gamerules.bool("dotiledrops") {
        if has_be {
            // ブロック自身は落とさないが、中身は落とす（12/22 BDS）
            crate::game::blocks::replaced::clear(w.sessions, w.shared, p, old, true, &mut vec![], w.out, w.ents, w.rng);
        }
        return;
    }
    let mut drops = w.shared.tables.drops_with_right_tool(old, w.rng);
    if has_be {
        crate::game::blocks::replaced::clear(w.sessions, w.shared, p, old, true, &mut drops, w.out, w.ents, w.rng);
    }
    for d in drops {
        if *drops_left == 0 {
            return;
        }
        *drops_left -= 1;
        let v = [(w.rng.f32() - 0.5) * 0.2, 0.2, (w.rng.f32() - 0.5) * 0.2];
        w.ents.spawn_item(w.shared, w.sessions, w.out, d, c, v, 10);
    }
}

fn in_world_y(y: i32) -> bool {
    crate::world::terrain_gen::y_in(y)
}

/// 置いたチェストを隣と組にする（BDS の /setblock・/fill は組にする。12/8 撮った）
fn pair_chests(w: &mut W, changes: &[([i32; 3], u32)]) {
    let ps: Vec<[i32; 3]> = changes
        .iter()
        .filter(|(_, r)| {
            let n = state_name(w, *r).trim_start_matches("minecraft:");
            matches!(n, "chest" | "trapped_chest") || n.ends_with("copper_chest")
        })
        .map(|c| c.0)
        .collect();
    if !ps.is_empty() {
        super::blocks::pair_placed_chests(w.shared, w.sessions, &ps, w.out);
    }
}

fn state_name<'a>(w: &'a W, rid: u32) -> &'a str {
    super::blocks::state::name(&w.shared.blocks, rid)
}

pub fn setblock(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    let Some(c) = a.pos() else { return syntax(a, o) };
    let p = block_of(resolve(ctx, &c, false));
    let spec = match read_block(a) {
        Ok(s) => s,
        Err((k, v)) => return o.err(k, v),
    };
    let mode = a.next().unwrap_or_else(|| "replace".into());
    if !matches!(mode.as_str(), "replace" | "destroy" | "keep") {
        a.i -= 1;
        return syntax(a, o);
    }
    let new = match spec_hash(w, &spec) {
        Ok(h) => h,
        Err((k, v)) => return o.err(k, v),
    };
    // 高さの外は BDS では noChange（12/8 BDS 1.26.66 で確かめた）
    if !in_world_y(p[1]) {
        return o.err("commands.setblock.noChange", vec![]);
    }
    let shared = w.shared;
    let Some(world) = world_or_err(shared, o) else { return };
    let old = world.block_at(p, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
    // 読み込んでいない所には置けない。destroy は同じブロックでも（空気でも）壊して置き直すので成功（12/22 BDS）
    if !w.loaded_box(p, p) {
        return o.err("commands.setblock.outOfWorld", vec![]);
    }
    if (old == new && mode != "destroy") || (mode == "keep" && old != shared.air) {
        return o.err("commands.setblock.noChange", vec![]);
    }
    let has_be = !crate::game::blocks::replaced::with_be(shared, &[p]).is_empty();
    if !world.set_block(p, new, &shared.blocks, shared.air, shared.fallback_block) {
        return o.err("commands.setblock.failed", vec![]);
    }
    // 古いブロックエンティティ: destroy は中身も落とし、ほかは落とさずに消す（BDS どおり。blocks/replaced.rs）
    if mode == "destroy" {
        let mut left = 64;
        destroy_effects(w, p, old, &mut left, has_be);
        crate::script::host::blockcomp::broken(world.dim, p, old);
    } else if has_be {
        crate::game::blocks::replaced::clear(w.sessions, shared, p, old, false, &mut vec![], w.out, w.ents, w.rng);
    }
    // ベッド・わらのベッドの片方を置き換えると、相方も消える（BDS 1.26.70.3: 相方の角からかけら 2021。落とす物は無い）
    {
        use crate::game::blocks::state;
        let on = state::name(&shared.blocks, old).trim_start_matches("minecraft:").to_string();
        if matches!(on.as_str(), "bed" | "straw_bed") && state::name(&shared.blocks, new) != state::name(&shared.blocks, old) {
            let other = crate::game::blocks::place::Ctx::new(shared).and_then(|c| crate::game::blocks::place::other_half(&c, p, old));
            if let Some(q) = other {
                let qr = world.block_at(q, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
                if world.set_block(q, shared.air, &shared.blocks, shared.air, shared.fallback_block) {
                    world.set_block_entity(q, None, &shared.blocks, shared.fallback_block);
                    w.broadcast(&pk::level_event(2021, [q[0] as f32, q[1] as f32, q[2] as f32], qr as i32));
                    send_changes(w, &[(q, shared.air)]);
                }
            }
        }
    }
    crate::game::ticking::mark_cmd_placed(world.dim, std::iter::once(p));
    // 扉・背の高い草花は、下半分を置くと上半分も置かれる（BDS 1.26.70.3。12/10 tools/use-cmp/touch.py の記録）
    let mut changes = vec![(p, new)];
    let up = [p[0], p[1] + 1, p[2]];
    if tall_lower(shared, new) && in_world_y(up[1]) && world.block_at(up, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air) == shared.air {
        use crate::game::blocks::state::{self, V};
        let upper = state::set(&shared.blocks, new, &[("upper_block_bit", V::B(true))]);
        if upper != new && world.set_block(up, upper, &shared.blocks, shared.air, shared.fallback_block) {
            crate::game::ticking::mark_cmd_placed(world.dim, std::iter::once(up));
            changes.push((up, upper));
        }
    }
    // ベッド・わらのベッドは、頭の側を置くと足の側も置かれる（BDS 1.26.70.3: 向きの逆の隣。ふつうのベッドは赤 = color 14 の
    // ブロックエンティティが両方に付く）
    let mut bed_parts: Vec<[i32; 3]> = vec![];
    {
        use crate::game::blocks::place::{side, Dir};
        use crate::game::blocks::state::{self, V};
        let n = state_name(w, new).trim_start_matches("minecraft:").to_string();
        if matches!(n.as_str(), "bed" | "straw_bed") && state::get_i(&shared.blocks, new, "head_piece_bit") == Some(1) {
            let d = if n == "bed" {
                Dir::from_horizontal(state::get_i(&shared.blocks, new, "direction").unwrap_or(0))
            } else {
                Dir::from_name(state::get_s(&shared.blocks, new, "minecraft:cardinal_direction").unwrap_or("south")).unwrap_or(Dir::S)
            };
            let foot_pos = side(p, d.opposite().face());
            let foot = state::set(&shared.blocks, new, &[("head_piece_bit", V::B(false))]);
            if in_world_y(foot_pos[1]) && world.block_at(foot_pos, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air) == shared.air && world.set_block(foot_pos, foot, &shared.blocks, shared.air, shared.fallback_block) {
                crate::game::ticking::mark_cmd_placed(world.dim, std::iter::once(foot_pos));
                changes.insert(0, (foot_pos, foot));
                bed_parts.push(foot_pos);
            }
            if n == "bed" {
                bed_parts.push(p);
            } else {
                bed_parts.clear();
            }
        }
    }
    reshape_changes(w, &mut changes);
    send_changes(w, &changes);
    for q in bed_parts {
        let mut be = crate::proto::nbt::Compound::new();
        be.insert("id", Value::String("Bed".into()));
        be.insert("color", Value::Byte(14));
        world.set_block_entity(q, Some(be.clone()), &shared.blocks, shared.fallback_block);
        be.insert("BlockEntityVersion", Value::Int(0));
        be.insert("x", Value::Int(q[0]));
        be.insert("y", Value::Int(q[1]));
        be.insert("z", Value::Int(q[2]));
        w.broadcast(&crate::game::blocks::block_actor_data(q, &be));
    }
    // 怪しげな砂・砂利は、空の表の付いたブロックエンティティも置く（BDS 1.26.70.3。blocks/brush.rs）
    {
        let n = state_name(w, new).trim_start_matches("minecraft:").to_string();
        if crate::game::blocks::brush::is_brushable(&n) {
            let be = crate::game::blocks::brush::placed_be(&n);
            world.set_block_entity(p, Some(be.clone()), &shared.blocks, shared.fallback_block);
            let mut shown = be;
            shown.insert("x", Value::Int(p[0]));
            shown.insert("y", Value::Int(p[1]));
            shown.insert("z", Value::Int(p[2]));
            w.broadcast(&crate::game::blocks::block_actor_data(p, &shown));
        }
        // 棚は、空のブロックエンティティを送る（BDS 1.26.70.3）
        if n.ends_with("_shelf") && n != state_name(w, old).trim_start_matches("minecraft:") {
            let mut shown = crate::proto::nbt::Compound::new();
            shown.insert("id", Value::String("Shelf".into()));
            shown.insert("x", Value::Int(p[0]));
            shown.insert("y", Value::Int(p[1]));
            shown.insert("z", Value::Int(p[2]));
            w.broadcast(&crate::game::blocks::block_actor_data(p, &shown));
        }
    }
    // ストラクチャーブロックは置いたらすぐ中身を作って送る（BDS は BlockActorData と save への直しを送る。12/8 確かめた）
    if super::structure_block::is_name(state_name(w, new)) {
        super::structure_block::ensure(w.shared, w.sessions, w.out, p);
    }
    pair_chests(w, &[(p, new)]);
    o.ok("commands.setblock.success", vec![]);
}

/// 上半分も一緒に置くブロックの下半分か（扉・背の高い草花）
fn tall_lower(shared: &super::session::Shared, rid: u32) -> bool {
    use crate::game::blocks::state;
    let n = state::name(&shared.blocks, rid).trim_start_matches("minecraft:");
    (n.ends_with("_door") || matches!(n, "sunflower" | "lilac" | "rose_bush" | "peony" | "tall_grass" | "large_fern" | "pitcher_plant")) && state::get_i(&shared.blocks, rid, "upper_block_bit") == Some(0)
}

/// 2 つの座標から箱（min, max, 数）。
fn read_box(w: &W, ctx: &Ctx, a: &mut Args) -> Option<([i32; 3], [i32; 3], i64)> {
    let _ = w;
    let c1 = a.pos()?;
    let c2 = a.pos()?;
    let (p1, p2) = (block_of(resolve(ctx, &c1, false)), block_of(resolve(ctx, &c2, false)));
    let min = [p1[0].min(p2[0]), p1[1].min(p2[1]), p1[2].min(p2[2])];
    let max = [p1[0].max(p2[0]), p1[1].max(p2[1]), p1[2].max(p2[2])];
    let n = (0..3).map(|i| (max[i] - min[i] + 1) as i64).product();
    Some((min, max, n))
}

fn idx(min: [i32; 3], max: [i32; 3], p: [i32; 3]) -> usize {
    let (sy, sz) = ((max[1] - min[1] + 1) as usize, (max[2] - min[2] + 1) as usize);
    (((p[0] - min[0]) as usize) * sz + (p[2] - min[2]) as usize) * sy + (p[1] - min[1]) as usize
}

fn each(min: [i32; 3], max: [i32; 3]) -> impl Iterator<Item = [i32; 3]> {
    (min[0]..=max[0]).flat_map(move |x| (min[2]..=max[2]).flat_map(move |z| (min[1]..=max[1]).map(move |y| [x, y, z])))
}

pub fn fill(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    let Some((min, max, n)) = read_box(w, ctx, a) else { return syntax(a, o) };
    let spec = match read_block(a) {
        Ok(s) => s,
        Err((k, v)) => return o.err(k, v),
    };
    let mode = a.next().unwrap_or_else(|| "replace".into());
    let filter = if mode == "replace" && !a.done() {
        let at = a.i;
        match read_block(a) {
            // 知らないブロックは構文の誤り（12/8 BDS で確かめた）
            Ok(s) if w.shared.blocks.default_of(&s.name).is_none() && spec_hash(w, &s).is_err() => {
                a.i = at;
                return syntax(a, o);
            }
            Ok(s) => match check_states(w, &s) {
                Ok(()) => Some(s),
                Err((k, v)) => return o.err(k, v),
            },
            Err((k, v)) => return o.err(k, v),
        }
    } else {
        None
    };
    if !matches!(mode.as_str(), "replace" | "destroy" | "keep" | "hollow" | "outline") || !a.done() {
        return syntax(a, o);
    }
    if n > MAX_BLOCKS {
        return o.err("commands.fill.tooManyBlocks", sv![n, MAX_BLOCKS]);
    }
    if !in_world_y(min[1]) || !in_world_y(max[1]) || !w.loaded_box(min, max) {
        return o.err("commands.fill.outOfWorld", vec![]);
    }
    let new = match spec_hash(w, &spec) {
        Ok(h) => h,
        Err((k, v)) => return o.err(k, v),
    };
    let shared = w.shared;
    let Some(world) = world_or_err(shared, o) else { return };
    let (blocks, air, fb) = (&shared.blocks, shared.air, shared.fallback_block);
    let old = world.read_box(min, max, blocks, air, fb);
    let mut changes: Vec<([i32; 3], u32)> = vec![];
    let mut destroyed: Vec<([i32; 3], u32)> = vec![];
    for p in each(min, max) {
        let cur = old[idx(min, max, p)];
        let border = (0..3).any(|i| p[i] == min[i] || p[i] == max[i]);
        let to = match mode.as_str() {
            "keep" if cur != air => continue,
            "outline" if !border => continue,
            "hollow" if !border => air,
            "replace" => {
                if let Some(f) = &filter {
                    if !spec_matches(w, f, cur) {
                        continue;
                    }
                }
                new
            }
            _ => new,
        };
        if mode == "destroy" && cur != air {
            destroyed.push((p, cur));
        }
        if to != cur {
            changes.push((p, to));
        }
    }
    if changes.is_empty() && destroyed.is_empty() {
        return o.err("commands.fill.success", sv![0]);
    }
    let ps: Vec<[i32; 3]> = changes.iter().map(|c| c.0).chain(destroyed.iter().map(|d| d.0)).collect();
    let bes = crate::game::blocks::replaced::with_be(shared, &ps);
    let mut done = world.set_blocks(&changes, blocks, air, fb);
    // destroy は同じブロックの所も数える（12/22 BDS: 硝子 4 個を含む 48 個を硝子で destroy して 48）
    if mode == "destroy" {
        done += destroyed.iter().filter(|d| d.1 == new).count();
    }
    crate::game::ticking::mark_cmd_placed(world.dim, changes.iter().map(|c| c.0));
    // 落とす物は多くなりすぎないように（エンティティは 256 個まで）
    let mut left = 256usize;
    for &(p, old) in &destroyed {
        destroy_effects(w, p, old, &mut left, bes.contains(&p));
    }
    // destroy でない置き換え: 古いブロックエンティティは中身を落とさずに消す
    if mode != "destroy" {
        for &(p, _) in &changes {
            if bes.contains(&p) {
                let o0 = old[idx(min, max, p)];
                crate::game::blocks::replaced::clear(w.sessions, shared, p, o0, false, &mut vec![], w.out, w.ents, w.rng);
            }
        }
    }
    reshape_changes(w, &mut changes);
    send_changes(w, &changes);
    pair_chests(w, &changes);
    // 1 つも変わらなければ同じ文の失敗（12/8 BDS で確かめた）
    if done == 0 {
        return o.err("commands.fill.success", sv![0]);
    }
    o.ok("commands.fill.success", sv![done]);
}

pub fn clone(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    let Some((min, max, n)) = read_box(w, ctx, a) else { return syntax(a, o) };
    let Some(dc) = a.pos() else { return syntax(a, o) };
    let dst = block_of(resolve(ctx, &dc, false));
    let mask = a.next().unwrap_or_else(|| "replace".into());
    let mode = a.next().unwrap_or_else(|| "normal".into());
    let filter = if mask == "filtered" {
        match read_block(a) {
            // 無い名前は構文の誤り・合わない状態は blockstate の誤り（12/22 BDS）
            Ok(s) if w.shared.blocks.default_of(&s.name).is_some() || spec_hash(w, &s).is_ok() => match check_states(w, &s) {
                Ok(()) => Some(s),
                Err((k, v)) => return o.err(k, v),
            },
            Ok(_) => {
                a.i -= 1;
                return syntax(a, o);
            }
            Err((k, v)) => return o.err(k, v),
        }
    } else {
        None
    };
    if !matches!(mask.as_str(), "replace" | "masked" | "filtered") || !matches!(mode.as_str(), "normal" | "force" | "move") || !a.done() {
        return syntax(a, o);
    }
    let dmax = [dst[0] + max[0] - min[0], dst[1] + max[1] - min[1], dst[2] + max[2] - min[2]];
    // 高さの外・読み込んでいない所は、数より先に断る（12/22 BDS）
    if !in_world_y(min[1]) || !in_world_y(max[1]) || !in_world_y(dst[1]) || !in_world_y(dmax[1]) || !w.loaded_box(min, max) || !w.loaded_box(dst, dmax) {
        return o.err("commands.generic.outOfWorld", vec![]);
    }
    if n > MAX_BLOCKS {
        return o.err("commands.clone.tooManyBlocks", sv![n, MAX_BLOCKS]);
    }
    let overlap = (0..3).all(|i| dst[i] <= max[i] && dmax[i] >= min[i]);
    if overlap && mode != "force" {
        return o.err("commands.clone.noOverlap", vec![]);
    }
    let shared = w.shared;
    let Some(world) = world_or_err(shared, o) else { return };
    let (blocks, air, fb) = (&shared.blocks, shared.air, shared.fallback_block);
    let src = world.read_box(min, max, blocks, air, fb);
    let mut writes: Vec<([i32; 3], u32)> = vec![];
    let mut moved: Vec<[i32; 3]> = vec![];
    for p in each(min, max) {
        let b = src[idx(min, max, p)];
        let ok = match mask.as_str() {
            "masked" => b != air,
            "filtered" => filter.as_ref().is_some_and(|f| spec_matches(w, f, b)),
            _ => true,
        };
        if !ok {
            continue;
        }
        writes.push(([dst[0] + p[0] - min[0], dst[1] + p[1] - min[1], dst[2] + p[2] - min[2]], b));
        moved.push(p);
    }
    if writes.is_empty() {
        return o.err("commands.clone.failed", vec![]);
    }
    let mut changes: Vec<([i32; 3], u32)> = vec![];
    if mode == "move" {
        let in_dst = |p: [i32; 3]| (0..3).all(|i| p[i] >= dst[i] && p[i] <= dmax[i]);
        changes.extend(moved.into_iter().filter(|&p| !in_dst(p)).map(|p| (p, air)));
    }
    changes.extend(writes.iter().copied());
    // ブロックエンティティ: 元のものを写し（BDS の clone は中身ごと写す）、置き換える場所の古いものは消す
    let src_ps: Vec<[i32; 3]> = writes.iter().map(|(q, _)| [q[0] - dst[0] + min[0], q[1] - dst[1] + min[1], q[2] - dst[2] + min[2]]).collect();
    let src_bes = crate::game::blocks::replaced::read_all(shared, &src_ps);
    let ps: Vec<[i32; 3]> = changes.iter().map(|c| c.0).collect();
    for p in crate::game::blocks::replaced::with_be(shared, &ps) {
        let o0 = world.block_at(p, blocks, air, fb).unwrap_or(air);
        crate::game::blocks::replaced::clear(w.sessions, shared, p, o0, false, &mut vec![], w.out, w.ents, w.rng);
    }
    world.set_blocks(&changes, blocks, air, fb);
    crate::game::ticking::mark_cmd_placed(world.dim, changes.iter().map(|c| c.0));
    reshape_changes(w, &mut changes);
    send_changes(w, &changes);
    for (sp, mut be) in src_bes {
        let q = [dst[0] + sp[0] - min[0], dst[1] + sp[1] - min[1], dst[2] + sp[2] - min[2]];
        be.insert("x", crate::proto::nbt::Value::Int(q[0]));
        be.insert("y", crate::proto::nbt::Value::Int(q[1]));
        be.insert("z", crate::proto::nbt::Value::Int(q[2]));
        // ラージチェストの相手も同じだけずらす
        if let (Some(px), Some(pz)) = (be.int("pairx"), be.int("pairz")) {
            be.insert("pairx", crate::proto::nbt::Value::Int(px as i32 + dst[0] - min[0]));
            be.insert("pairz", crate::proto::nbt::Value::Int(pz as i32 + dst[2] - min[2]));
        }
        world.set_block_entity(q, Some(be.clone()), blocks, fb);
        w.broadcast(&crate::game::blocks::block_actor_data(q, &be));
    }
    o.ok("commands.clone.success", sv![writes.len()]);
}

/// その位置のブロックが spec に合うか（execute if block でも使う）。
pub fn test_block(w: &W, p: [i32; 3], spec: &BlockSpec) -> Option<bool> {
    let world = w.shared.world()?;
    let h = world.block_at(p, &w.shared.blocks, w.shared.air, w.shared.fallback_block).unwrap_or(w.shared.air);
    Some(spec_matches(w, spec, h))
}

pub fn testforblock(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    let Some(c) = a.pos() else { return syntax(a, o) };
    let p = block_of(resolve(ctx, &c, false));
    let spec = match read_block(a) {
        Ok(s) => s,
        Err((k, v)) => return o.err(k, v),
    };
    if let Err((k, v)) = check_states(w, &spec) {
        return o.err(k, v);
    }
    // 高さの外は空気として比べる。読み込んでいない所だけ outOfWorld（12/22 BDS: y=400・-65 の air は成功）
    if !w.loaded_box(p, p) {
        return o.err("commands.testforblock.outOfWorld", vec![]);
    }
    let shared = w.shared;
    let Some(world) = world_or_err(shared, o) else { return };
    let h = world.block_at(p, &w.shared.blocks, w.shared.air, w.shared.fallback_block).unwrap_or(w.shared.air);
    if spec_matches(w, &spec, h) {
        o.ok("commands.testforblock.success", sv![p[0], p[1], p[2]]);
    } else if w.shared.blocks.by_hash(h).is_some_and(|b| b.name == spec.name) {
        o.err("commands.testforblock.failed.data", sv![p[0], p[1], p[2]]);
    } else {
        o.err("commands.testforblock.failed.tile", sv![p[0], p[1], p[2], crate::game::cmd_lang::tile_key(&block_name(w, h)), crate::game::cmd_lang::tile_key(&spec.name)]);
    }
}

/// 2 つの箱を比べる（masked は元の空気を見ない）。Ok(比べた数) か Err(違う)。
pub fn compare(w: &W, min: [i32; 3], max: [i32; 3], dst: [i32; 3], masked: bool) -> Result<usize, ()> {
    let Some(world) = w.shared.world() else { return Err(()) };
    let (blocks, air, fb) = (&w.shared.blocks, w.shared.air, w.shared.fallback_block);
    let dmax = [dst[0] + max[0] - min[0], dst[1] + max[1] - min[1], dst[2] + max[2] - min[2]];
    let a = world.read_box(min, max, blocks, air, fb);
    let b = world.read_box(dst, dmax, blocks, air, fb);
    let mut n = 0;
    for i in 0..a.len() {
        if masked && a[i] == air {
            continue;
        }
        if a[i] != b[i] {
            return Err(());
        }
        n += 1;
    }
    Ok(n)
}

pub fn testforblocks(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    let Some((min, max, n)) = read_box(w, ctx, a) else { return syntax(a, o) };
    let Some(dc) = a.pos() else { return syntax(a, o) };
    let dst = block_of(resolve(ctx, &dc, false));
    let masked = match a.next().as_deref() {
        None | Some("all") => false,
        Some("masked") => true,
        Some(_) => {
            a.i -= 1;
            return syntax(a, o);
        }
    };
    let dmax = [dst[0] + max[0] - min[0], dst[1] + max[1] - min[1], dst[2] + max[2] - min[2]];
    if ![min[1], max[1], dst[1], dmax[1]].into_iter().all(in_world_y) || !w.loaded_box(min, max) || !w.loaded_box(dst, dmax) {
        return o.err("commands.generic.outOfWorld", vec![]);
    }
    // 比べるほうの上限は 524288（minecraft.wiki「Commands/testforblocks」。12/22 BDS: 68921 個は比べて failed を返した）
    const MAX_COMPARE: i64 = 524_288;
    if n > MAX_COMPARE {
        return o.err("commands.compare.tooManyBlocks", sv![n, MAX_COMPARE]);
    }
    if world_or_err(w.shared, o).is_none() {
        return;
    }
    match compare(w, min, max, dst, masked) {
        Ok(c) => o.ok("commands.compare.success", sv![c]),
        Err(()) => o.err("commands.compare.failed", vec![]),
    }
}

/// execute if blocks 用: 箱を読む（数も返す）。
pub fn read_box_pub(w: &W, ctx: &Ctx, a: &mut Args) -> Option<([i32; 3], [i32; 3], i64)> {
    read_box(w, ctx, a)
}
