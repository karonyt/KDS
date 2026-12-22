//! ストラクチャーブロック（統合版）。BDS 1.26.66 と同じ動き・NBT にする。保存先は /structure と同じ（ワールドの structures/）。
//!
//! 確かめたこと（12/8 本物の BDS 1.26.66.1 に gt-join cmdcap の「!sbu・!req・!use」で入って撮った。tools/cmd-parity/lists/sb.txt）:
//! - ブロックエンティティ（BlockActorData）: BlockEntityVersion(int 0)・animationMode(byte)・animationSeconds(float)・data(int: 0 data・1 save・
//!   2 load・3 corner・4 invalid・5 export)・dataField・filteredStructureName（空でないときだけ）・id "StructureBlock"・ignoreEntities(byte)・
//!   includePlayers(byte)・integrity(float)・isPowered(byte)・lastTouchedPlayerId(long)・mirror(byte)・redstoneSaveMode(int)・removeBlocks(byte)・
//!   rotation(byte)・seed(long)・showBoundingBox(byte)・structureName・x/y/zStructureOffset(int)・x/y/zStructureSize(int)・x y z。
//! - 置いた（/setblock）とき: 既定は data 1（save）・大きさ 5,5,5・ずらし 0,-1,0・枠を見せる。ブロックの structure_block_type も save へ直す。
//! - 右クリックしても BDS は何も返さない（画面はクライアントが自分の持つブロックエンティティで開く）。
//! - StructureBlockUpdate（id 90。1.26.66 では「絞った名前」が あるか(bool)+文字）: 中身を保存して BlockActorData を全員へ、ブロックも送り直す。
//!   大きさは 1〜64（y は 384）に収める。返事の文は無い。
//!   - save + 動かす: 範囲（位置+ずらし、大きさ）を名前で保存。名前が空・中が空気だけなら保存しない。
//!   - load + 動かす: 位置+ずらしに置く（回す・映すは /structure load と同じ。90 度で (2,1,2)→(0,1,2) を確かめた）。
//!     大きさは読んだ構造物の大きさに直す（無い名前なら送られたまま 1 以上）。
//!   - corner・data: 保存だけ。
//! - StructureTemplateDataRequest（id 132）→ StructureTemplateDataResponse（id 133）:
//!   1 save から書き出し・2 load から書き出し → 返事の種類 1（export）。3 保存済みを問う → 種類 2（query）。無ければ success false。
//! - 赤石: 信号が立ち上がったとき、save なら保存・load なら置く（レッドストーンブロックを横に置いて確かめた）。
//!
//! 分かっていないこと: BDS は「メモリに保存」（redstoneSaveMode 0）を /structure load から見せない（delete では消せる）。karo は常にワールドへ保存する。
use super::blocks::state::{self, V};
use super::commands::W;
use super::players::Outbox;
use super::session::{Session, Shared};
use crate::config::Permission;
use crate::nethernet::server::ConnId;
use crate::proto::io::{Reader, Writer};
use crate::proto::nbt::{self, Compound, Enc, Value};
use crate::proto::packets as pk;
use std::collections::HashMap;
use std::sync::Mutex;

pub const ID_UPDATE: u32 = 90;
pub const ID_TEMPLATE_REQUEST: u32 = 132;
pub const ID_TEMPLATE_RESPONSE: u32 = 133;

const MAX: [i32; 3] = [64, 384, 64];
const TYPES: [&str; 6] = ["data", "save", "load", "corner", "invalid", "export"];

pub fn is_name(n: &str) -> bool {
    n.trim_start_matches("minecraft:") == "structure_block"
}

/// 設定してよい人（オペレーターでクリエイティブ。コマンドブロックと同じ）
pub fn may_edit(me: &Session) -> bool {
    me.permission == Permission::Operator && me.game_mode == 1
}

#[derive(Clone, Debug, Default)]
pub struct Settings {
    pub palette: String,
    pub ignore_entities: bool,
    pub ignore_blocks: bool,
    pub allow_non_ticking: bool,
    pub size: [i32; 3],
    pub offset: [i32; 3],
    pub last_editor: i64,
    pub rotation: u8,
    pub mirror: u8,
    pub anim_mode: u8,
    pub anim_secs: f32,
    pub integrity: f32,
    pub seed: u32,
    pub pivot: [f32; 3],
}

#[derive(Clone, Debug, Default)]
pub struct Update {
    pub pos: [i32; 3],
    pub name: String,
    pub filtered: Option<String>,
    pub data_field: String,
    pub include_players: bool,
    pub show_bb: bool,
    pub ty: i32,
    pub st: Settings,
    pub rs_mode: u8,
    pub trigger: bool,
    pub waterlogged: bool,
}

#[derive(Clone, Debug, Default)]
pub struct TemplateRequest {
    pub name: String,
    pub pos: [i32; 3],
    pub st: Settings,
    pub kind: u8,
}

fn read_settings(r: &mut Reader) -> crate::proto::io::Result<Settings> {
    Ok(Settings {
        palette: r.string()?,
        ignore_entities: r.bool()?,
        ignore_blocks: r.bool()?,
        allow_non_ticking: r.bool()?,
        size: r.block_pos()?,
        offset: r.block_pos()?,
        last_editor: r.vari64()?,
        rotation: r.u8()?,
        mirror: r.u8()?,
        anim_mode: r.u8()?,
        anim_secs: r.f32()?,
        integrity: r.f32()?,
        seed: r.u32()?,
        pivot: r.vec3()?,
    })
}

pub fn read_update(r: &mut Reader) -> crate::proto::io::Result<Update> {
    let pos = r.block_pos()?;
    let name = r.string()?;
    let filtered = if r.bool()? { Some(r.string()?) } else { None };
    Ok(Update {
        pos,
        name,
        filtered,
        data_field: r.string()?,
        include_players: r.bool()?,
        show_bb: r.bool()?,
        ty: r.vari32()?,
        st: read_settings(r)?,
        rs_mode: r.u8()?,
        trigger: r.bool()?,
        waterlogged: r.bool()?,
    })
}

pub fn read_template_request(r: &mut Reader) -> crate::proto::io::Result<TemplateRequest> {
    Ok(TemplateRequest { name: r.string()?, pos: r.block_pos()?, st: read_settings(r)?, kind: r.u8()? })
}

fn template_response(name: &str, nbt_root: Option<&Compound>, kind: u8) -> Vec<u8> {
    pk::packet(ID_TEMPLATE_RESPONSE, |w: &mut Writer| {
        w.string(name);
        w.bool(nbt_root.is_some());
        if let Some(c) = nbt_root {
            nbt::write_root(w, Enc::Network, "", &Value::Compound(c.clone()));
        }
        w.u8(kind);
    })
}

// ---- ブロックエンティティ ----

/// 置いたときの中身（BDS の既定）
pub fn default_nbt(p: [i32; 3]) -> Compound {
    let b = |v: i8| Value::Byte(v);
    Compound::new()
        .with("BlockEntityVersion", Value::Int(0))
        .with("animationMode", b(0))
        .with("animationSeconds", Value::Float(0.0))
        .with("data", Value::Int(1))
        .with("dataField", Value::String(String::new()))
        .with("id", Value::String("StructureBlock".into()))
        .with("ignoreEntities", b(0))
        .with("includePlayers", b(0))
        .with("integrity", Value::Float(100.0))
        .with("isPowered", b(0))
        .with("lastTouchedPlayerId", Value::Long(-1))
        .with("mirror", b(0))
        .with("redstoneSaveMode", Value::Int(0))
        .with("removeBlocks", b(0))
        .with("rotation", b(0))
        .with("seed", Value::Long(0))
        .with("showBoundingBox", b(1))
        .with("structureName", Value::String(String::new()))
        .with("x", Value::Int(p[0]))
        .with("xStructureOffset", Value::Int(0))
        .with("xStructureSize", Value::Int(5))
        .with("y", Value::Int(p[1]))
        .with("yStructureOffset", Value::Int(-1))
        .with("yStructureSize", Value::Int(5))
        .with("z", Value::Int(p[2]))
        .with("zStructureOffset", Value::Int(0))
        .with("zStructureSize", Value::Int(5))
}

fn i3(be: &Compound, k: [&str; 3]) -> [i32; 3] {
    k.map(|k| be.int(k).unwrap_or(0) as i32)
}

fn float(be: &Compound, k: &str, d: f32) -> f32 {
    match be.get(k) {
        Some(Value::Float(f)) => *f,
        Some(Value::Double(f)) => *f as f32,
        Some(v) => match v {
            Value::Int(i) => *i as f32,
            _ => d,
        },
        None => d,
    }
}

/// 今のブロックエンティティ（無ければ既定で作って書き、全員へ送る。ブロックの種類も save に直す）。ストラクチャーブロックでなければ None
pub fn ensure(shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, p: [i32; 3]) -> Option<Compound> {
    let world = shared.world()?;
    let rid = world.block_at(p, &shared.blocks, shared.air, shared.fallback_block)?;
    if !is_name(state::name(&shared.blocks, rid)) {
        return None;
    }
    if let Some(be) = world.block_entity(p, &shared.blocks, shared.fallback_block).filter(|b| b.str("id") == Some("StructureBlock")) {
        return Some(be);
    }
    let be = default_nbt(p);
    world.set_block_entity(p, Some(be.clone()), &shared.blocks, shared.fallback_block);
    out.broadcast(sessions, &super::blocks::block_actor_data(p, &be), None);
    set_type(shared, sessions, out, p, rid, 1);
    Some(be)
}

/// ブロックの structure_block_type を合わせて送る（同じでも送り直す。BDS は設定のたびに UpdateBlock を 1 つ送る）
fn set_type(shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, p: [i32; 3], rid: u32, ty: i32) {
    let name = TYPES.get(ty as usize).copied().unwrap_or("data");
    let r2 = state::set(&shared.blocks, rid, &[("structure_block_type", V::S(name))]);
    if r2 != rid {
        if let Some(w) = shared.world() {
            w.set_block(p, r2, &shared.blocks, shared.air, shared.fallback_block);
        }
    }
    out.broadcast(sessions, &pk::update_block(p, r2), None);
}

fn clamp_size(s: [i32; 3]) -> [i32; 3] {
    [0, 1, 2].map(|i| s[i].clamp(1, MAX[i]))
}

/// StructureBlockUpdate → ブロックエンティティ
fn to_nbt(p: [i32; 3], u: &Update, size: [i32; 3], powered: bool) -> Compound {
    let st = &u.st;
    let b = |v: bool| Value::Byte(v as i8);
    let mut c = Compound::new()
        .with("BlockEntityVersion", Value::Int(0))
        .with("animationMode", Value::Byte(st.anim_mode as i8))
        .with("animationSeconds", Value::Float(st.anim_secs))
        .with("data", Value::Int(u.ty))
        .with("dataField", Value::String(u.data_field.clone()));
    if let Some(f) = u.filtered.as_ref().filter(|f| !f.is_empty()) {
        c.insert("filteredStructureName", Value::String(f.clone()));
    }
    c.with("id", Value::String("StructureBlock".into()))
        .with("ignoreEntities", b(st.ignore_entities))
        .with("includePlayers", b(u.include_players))
        .with("integrity", Value::Float(st.integrity))
        .with("isPowered", b(powered))
        .with("lastTouchedPlayerId", Value::Long(st.last_editor))
        .with("mirror", Value::Byte(st.mirror as i8))
        .with("redstoneSaveMode", Value::Int(u.rs_mode as i32))
        .with("removeBlocks", b(st.ignore_blocks))
        .with("rotation", Value::Byte(st.rotation as i8))
        .with("seed", Value::Long(st.seed as i64))
        .with("showBoundingBox", b(u.show_bb))
        .with("structureName", Value::String(u.name.clone()))
        .with("x", Value::Int(p[0]))
        .with("xStructureOffset", Value::Int(st.offset[0]))
        .with("xStructureSize", Value::Int(size[0]))
        .with("y", Value::Int(p[1]))
        .with("yStructureOffset", Value::Int(st.offset[1]))
        .with("yStructureSize", Value::Int(size[1]))
        .with("z", Value::Int(p[2]))
        .with("zStructureOffset", Value::Int(st.offset[2]))
        .with("zStructureSize", Value::Int(size[2]))
}

/// ブロックエンティティ → StructureBlockUpdate（赤石で動かすとき）
pub(crate) fn from_nbt(p: [i32; 3], be: &Compound) -> Update {
    let flag = |k: &str| be.int(k).unwrap_or(0) != 0;
    Update {
        pos: p,
        name: be.str("structureName").unwrap_or("").to_string(),
        filtered: be.str("filteredStructureName").map(|s| s.to_string()),
        data_field: be.str("dataField").unwrap_or("").to_string(),
        include_players: flag("includePlayers"),
        show_bb: flag("showBoundingBox"),
        ty: be.int("data").unwrap_or(1) as i32,
        st: Settings {
            palette: "default".into(),
            ignore_entities: flag("ignoreEntities"),
            ignore_blocks: flag("removeBlocks"),
            allow_non_ticking: false,
            size: i3(be, ["xStructureSize", "yStructureSize", "zStructureSize"]),
            offset: i3(be, ["xStructureOffset", "yStructureOffset", "zStructureOffset"]),
            last_editor: be.int("lastTouchedPlayerId").unwrap_or(-1),
            rotation: be.int("rotation").unwrap_or(0) as u8,
            mirror: be.int("mirror").unwrap_or(0) as u8,
            anim_mode: be.int("animationMode").unwrap_or(0) as u8,
            anim_secs: float(be, "animationSeconds", 0.0),
            integrity: float(be, "integrity", 100.0),
            seed: be.int("seed").unwrap_or(0) as u32,
            pivot: [0.0; 3],
        },
        rs_mode: be.int("redstoneSaveMode").unwrap_or(0) as u8,
        trigger: false,
        waterlogged: false,
    }
}

fn origin(u: &Update) -> [i32; 3] {
    [0, 1, 2].map(|i| u.pos[i] + u.st.offset[i])
}

fn mirror_of(m: u8) -> (bool, bool) {
    (m & 1 != 0, m & 2 != 0)
}

/// save: 範囲を保存（名前が空・空気だけなら保存しない）
fn do_save(w: &W, u: &Update, size: [i32; 3]) -> bool {
    if u.name.trim().is_empty() {
        return false;
    }
    let name = super::structures::full_name(&u.name);
    let min = origin(u);
    let Some(s) = super::cmd_more::capture_area(w, min, size, !u.st.ignore_blocks, !u.st.ignore_entities) else { return false };
    let air = w.shared.air;
    if s.blocks.iter().all(|b| b.is_none_or(|h| h == air)) && s.entities.is_empty() {
        return false;
    }
    match super::cmd_more::save_area(w, &name, min, size, !u.st.ignore_blocks, !u.st.ignore_entities) {
        Ok(()) => {
            eprintln!("ストラクチャーブロック: {:?} から {name} を保存（{:?} 大きさ {:?}）", u.pos, min, size);
            true
        }
        Err((k, _)) => {
            eprintln!("ストラクチャーブロック: {name} を保存できない（{k}）");
            false
        }
    }
}

/// load: 置く。読めた構造物の大きさを返す
fn do_load(w: &mut W, u: &Update) -> Option<[i32; 3]> {
    if u.name.trim().is_empty() {
        return None;
    }
    let name = super::structures::full_name(&u.name);
    let root = super::cmd_more::world_root(w)?;
    let size = super::structures::load(w.shared, &root, &name)?.size;
    let op = super::cmd_more::LoadOpts {
        rot: u.st.rotation & 3,
        mirror: mirror_of(u.st.mirror),
        include_entities: !u.st.ignore_entities,
        include_blocks: !u.st.ignore_blocks,
        waterlogged: u.waterlogged,
        integrity: u.st.integrity.clamp(0.0, 100.0),
        seed: (u.st.seed != 0).then(|| u.st.seed.to_string()),
    };
    match super::cmd_more::load_at(w, &name, origin(u), &op) {
        Ok(()) => eprintln!("ストラクチャーブロック: {:?} で {name} を {:?} に置いた", u.pos, origin(u)),
        Err((k, _)) => eprintln!("ストラクチャーブロック: {name} を置けない（{k}）"),
    }
    Some(size)
}

/// 設定を保存して全員へ送る。動かすなら save・load をする
fn apply(w: &mut W, mut u: Update, run: bool, powered: bool, quiet: bool) {
    let p = u.pos;
    let shared = w.shared;
    let Some(world) = shared.world() else { return };
    let Some(rid) = world.block_at(p, &shared.blocks, shared.air, shared.fallback_block).filter(|r| is_name(state::name(&shared.blocks, *r))) else { return };
    u.ty = u.ty.clamp(0, 5);
    // corner は枠を見せない（12/8 BDS で確かめた）
    if u.ty == 3 {
        u.show_bb = false;
    }
    let mut size = clamp_size(u.st.size);
    if run {
        match u.ty {
            1 => {
                do_save(w, &u, size);
            }
            2 => {
                if let Some(s) = do_load(w, &u) {
                    size = clamp_size(s);
                }
            }
            _ => {}
        }
    }
    let be = to_nbt(p, &u, size, powered);
    world.set_block_entity(p, Some(be.clone()), &shared.blocks, shared.fallback_block);
    // 赤石で動いたときは BDS は何も送らない（12/8 確かめた）
    if !quiet {
        w.out.broadcast(w.sessions, &super::blocks::block_actor_data(p, &be), None);
        set_type(shared, w.sessions, w.out, p, rid, u.ty);
    }
}

/// StructureBlockUpdate を受けた（players.rs から）
pub fn update(w: &mut W, id: ConnId, u: Update) {
    let Some(me) = w.sessions.get(&id) else { return };
    let who = me.identity.display_name.clone();
    if !may_edit(me) {
        eprintln!("ストラクチャーブロック: {who} の設定を受けない {:?}（権限 {:?} モード {}）", u.pos, me.permission, me.game_mode);
        return;
    }
    let Some(be) = ensure(w.shared, w.sessions, w.out, u.pos) else { return };
    let powered = be.int("isPowered").unwrap_or(0) != 0;
    eprintln!("ストラクチャーブロック: {who} が {:?} を設定 {} 「{}」 大きさ {:?} ずらし {:?} 動かす={}", u.pos, TYPES.get(u.ty as usize).unwrap_or(&"?"), u.name, u.st.size, u.st.offset, u.trigger);
    let run = u.trigger;
    apply(w, u, run, powered, false);
}

/// .mcstructure のバイト列 → 送る NBT。block_indices の 2 層は int の配列（TAG_Int_Array）にする（BDS の返事がそう。12/8 確かめた）
fn template_nbt(bytes: &[u8]) -> Option<Compound> {
    let mut r = Reader::new(bytes);
    let Value::Compound(mut c) = nbt::read_root(&mut r, Enc::LittleEndian).ok()?.1 else { return None };
    if let Some(Value::Compound(st)) = c.get("structure").cloned() {
        let mut st = st;
        if let Some(Value::List(_, layers)) = st.get("block_indices").cloned() {
            let arrs: Vec<Value> = layers
                .into_iter()
                .map(|l| match l {
                    Value::List(_, v) => Value::IntArray(v.into_iter().map(|x| if let Value::Int(i) = x { i } else { -1 }).collect()),
                    other => other,
                })
                .collect();
            st.insert("block_indices", Value::List(11, arrs));
        }
        c.insert("structure", Value::Compound(st));
    }
    Some(c)
}

/// StructureTemplateDataRequest を受けた
pub fn template_request(w: &mut W, id: ConnId, q: TemplateRequest) {
    let Some(me) = w.sessions.get(&id) else { return };
    if !may_edit(me) {
        return;
    }
    let name = super::structures::full_name(&q.name);
    let root = super::cmd_more::world_root(w);
    let saved = || -> Option<Compound> { template_nbt(&super::structures::raw(w.shared, root.as_ref()?, &name)?) };
    let (nbt, kind) = match q.kind {
        // save の画面から書き出し: いまの範囲
        1 => {
            let min = [0, 1, 2].map(|i| q.pos[i] + q.st.offset[i]);
            let size = clamp_size(q.st.size);
            let c = super::cmd_more::capture_area(w, min, size, !q.st.ignore_blocks, !q.st.ignore_entities).and_then(|s| template_nbt(&super::structures::encode(&s, min, w.shared)));
            (c, 1)
        }
        2 => (saved(), 1),
        _ => (saved(), 2),
    };
    w.send(id, template_response(&q.name, nbt.as_ref(), kind));
}

// ---- 赤石 ----

static SIGNALS: Mutex<Vec<(i32, [i32; 3], bool)>> = Mutex::new(Vec::new());

/// 赤石の信号（redstone/mod.rs の Fx::Cmd から。コマンドブロックと同じ口）
pub fn redstone_signal(p: [i32; 3], on: bool) {
    if let Ok(mut s) = SIGNALS.lock() {
        s.push((super::dim::current(), p, on));
    }
}

/// 毎 tick（command_block::tick から）: たまった信号を見て、立ち上がりで動かす
pub fn tick(w: &mut W) {
    let sig = SIGNALS.lock().map(|mut s| std::mem::take(&mut *s)).unwrap_or_default();
    for (d, p, on) in sig {
        let _dim = super::dim::enter(d);
        let shared = w.shared;
        let Some(world) = shared.world() else { continue };
        let Some(rid) = world.block_at(p, &shared.blocks, shared.air, shared.fallback_block) else { continue };
        if !is_name(state::name(&shared.blocks, rid)) {
            continue;
        }
        let Some(be) = ensure(shared, w.sessions, w.out, p) else { continue };
        let was = be.int("isPowered").unwrap_or(0) != 0;
        if was == on {
            continue;
        }
        let u = from_nbt(p, &be);
        // 立ち上がりで save・load を動かす。下がりは記録だけ
        let run = on && matches!(u.ty, 1 | 2);
        if run {
            eprintln!("ストラクチャーブロック: 赤石で {:?} を動かす（{}）", p, TYPES.get(u.ty as usize).unwrap_or(&"?"));
        }
        apply(w, u, run, on, true);
    }
}
