//! 額縁（統合版の minecraft:frame・glow_frame）を Java の人に見せる・触らせる。
//! 統合版はブロック＋ブロックエンティティ（ItemFrame / GlowItemFrame: Item・ItemRotation）、Java はエンティティ（item_frame / glow_item_frame）。
//! - チャンクの中のブロックは空気にする（data.rs の fill_unmatched）。ここでは見える範囲の額縁をエンティティとして出す。
//! - 番号（entity id）は額縁の座標から作る（FRAME_BASE | x 10 ビット・z 10 ビット・y 9 ビット）。見える範囲（最大 33 チャンク = 528 ブロック）では重ならない。
//!   ほかのエンティティの番号（本物は正の側・見た目だけの物の分け方は ents.rs の label_id の上）とも重ならない。
//! - 中の物・回転が変わった（統合版の BlockActorData が届いた・ブロックが変わった）ら送り直す。壊れたら REMOVE_ENTITIES。
//! - 叩く（ATTACK）→ 統合版の「壊す」（物が入っていれば物だけ落とす・空なら額縁を壊す。players.rs の Event::Break）、
//!   使う（INTERACT）→ 額縁のブロックへの UseOn（入れる・回す。blocks の frame_use）。
//! 地図（filled_map）が入っている額縁が見える間は、maps::watch でその人へ地図の中身（MAP_ITEM_DATA）を送ってもらう（maps.rs）。

use super::codec::W;
use super::data::JavaData;
use super::fast::{FastMap, FastSet};
use crate::game::blocks::BlockEv;
use crate::game::session::{Event, Session, Shared};
use crate::proto::nbt::{Compound, Value};
use std::collections::HashMap;

macro_rules! pk {
    ($d:expr, $n:literal) => {{
        static P: std::sync::OnceLock<i32> = std::sync::OnceLock::new();
        W::packet(*P.get_or_init(|| $d.pid("play", "clientbound", $n)))
    }};
}

const FRAME_BASE: i32 = 0xA000_0000u32 as i32;
/// 1 tick に読む（ブロックエンティティを調べる）チャンクの数の上限
const SCAN_PER_TICK: usize = 16;

/// 額縁の entity id（座標から。見える範囲で重ならない）
pub fn eid_of(p: [i32; 3]) -> i32 {
    FRAME_BASE | ((p[0] & 0x3ff) << 19) | ((p[2] & 0x3ff) << 9) | (p[1] & 0x1ff)
}

/// 見せている額縁 1 つ
#[derive(Clone, PartialEq)]
struct View {
    glow: bool,
    /// Java の向き（0 下・1 上・2 北・3 南・4 西・5 東。統合版の facing_direction と同じ並び）
    facing: u8,
    item: Option<(i32, u8, u32)>,
    /// 0〜7（45 度ずつ）
    rot: u8,
    /// 中の物が地図なら統合版の map_uuid
    map: Option<i64>,
}

/// Java の人 1 人の額縁の状態（JP に持たせる）
#[derive(Default)]
pub struct Frames {
    dim: i32,
    /// 調べ終えたチャンクと、その中の額縁の位置
    scanned: FastMap<(i32, i32), Vec<[i32; 3]>>,
    /// 見せている額縁（位置 → 見た目）
    shown: HashMap<[i32; 3], View>,
    /// entity id → 位置
    by_eid: FastMap<i32, [i32; 3]>,
    /// 統合版の BlockActorData が届いた位置（次の sync で読み直す）
    dirty: Vec<[i32; 3]>,
    /// 前の tick に頼んだ地図（新しく入った地図はすぐ頼む）
    mapped: std::collections::HashSet<i64>,
}

/// 統合版のブロックエンティティ（BlockActorData）が届いた: 額縁なら読み直す印を付ける
pub fn on_block_actor(f: &mut Frames, p: [i32; 3], be: &Compound) {
    if matches!(be.str("id"), Some("ItemFrame" | "GlowItemFrame")) {
        f.dirty.push(p);
    }
}

/// Java の人が叩いた・使ったエンティティが額縁なら、その位置と向き
pub fn hit(f: &Frames, eid: i32) -> Option<([i32; 3], u8)> {
    let p = *f.by_eid.get(&eid)?;
    Some((p, f.shown.get(&p)?.facing))
}

/// ATTACK が額縁なら統合版の「壊す」（物があれば物だけ落ちる）にして true
pub fn attack(f: &Frames, s: &mut Session, eid: i32) -> bool {
    let Some((p, _)) = hit(f, eid) else { return false };
    if !s.dead && matches!(s.game_mode, 0 | 1) {
        s.events.push(Event::Break(p));
    }
    true
}

/// INTERACT が額縁なら額縁のブロックへの UseOn（入れる・回す）にして true
pub fn interact(f: &Frames, s: &mut Session, eid: i32, hand: i32) -> bool {
    let Some((pos, facing)) = hit(f, eid) else { return false };
    if hand != 0 || s.dead || matches!(s.game_mode, 3 | 6) {
        return true;
    }
    let slot = s.inv.held_slot;
    let held = s.inv.held().cloned();
    let slot = (held.is_some() && s.game_mode != 1).then_some(slot);
    if std::env::var_os("KARO_DEBUG").is_some() {
        eprintln!("java 額縁: {} が {:?} を使った（手 {:?}・欄 {:?}）", s.identity.display_name, pos, held.as_ref().map(|h| h.id), slot);
    }
    s.events.push(Event::Block(BlockEv::UseOn { pos, face: facing, click: [0.5, 0.5, 0.5], held, slot, first: true, quiet: false, at: None }));
    true
}

/// 額縁のブロックの状態（統合版の番号）全部
fn frame_rids(shared: &Shared) -> &'static std::collections::HashSet<u32> {
    static S: std::sync::OnceLock<std::collections::HashSet<u32>> = std::sync::OnceLock::new();
    S.get_or_init(|| shared.blocks.states.iter().filter(|b| is_frame_name(&b.name)).map(|b| b.network_hash).collect())
}

fn is_frame_name(n: &str) -> bool {
    matches!(n, "minecraft:frame" | "minecraft:glow_frame")
}

fn float_of(be: &Compound, k: &str) -> f32 {
    match be.get(k) {
        Some(Value::Float(x)) => *x,
        Some(Value::Double(x)) => *x as f32,
        Some(Value::Byte(x)) => *x as f32,
        Some(Value::Int(x)) => *x as f32,
        _ => 0.0,
    }
}

/// その位置の額縁の見た目（額縁でなければ None）
fn view_at(shared: &Shared, data: &JavaData, dim: i32, p: [i32; 3], be: Option<Compound>) -> Option<View> {
    let w = shared.world_in(dim)?;
    let rid = w.block_at(p, &shared.blocks, shared.air, shared.fallback_block)?;
    let b = shared.blocks.by_hash(rid)?;
    if !is_frame_name(&b.name) {
        return None;
    }
    let facing = match b.states.get("facing_direction") {
        Some(Value::Int(d)) => (*d).clamp(0, 5) as u8,
        Some(Value::Byte(d)) => (*d as i32).clamp(0, 5) as u8,
        _ => 2,
    };
    let be = be.or_else(|| w.block_entity(p, &shared.blocks, shared.fallback_block));
    let (item, rot, map) = match &be {
        Some(be) => {
            let st = be.compound("Item").and_then(|i| crate::game::inventory::stack_from_nbt(i, &shared.tables)).map(|(_, s)| s).filter(|s| !s.is_empty());
            let map = st.as_ref().and_then(|st| super::maps::uuid_of(&shared.tables, st));
            // 持ち物と同じ変換（独自アイテムの item_model も）。額縁の中は 1 個
            let item = super::play::jitem(data, shared, st.as_ref()).map(|(id, _, c)| (id, 1u8, c));
            let rot = ((float_of(be, "ItemRotation") / 45.0).round() as i32).rem_euclid(8) as u8;
            (item, if item.is_some() { rot } else { 0 }, map)
        }
        None => (None, 0, None),
    };
    Some(View { glow: b.name == "minecraft:glow_frame", facing, item, rot, map })
}

fn entity_type(data: &JavaData, glow: bool) -> Option<(usize, u8, u8)> {
    let name = if glow { "glow_item_frame" } else { "item_frame" };
    let ty = data.entities.iter().position(|e| e.name == name || e.name == format!("minecraft:{name}"))?;
    let e = &data.entities[ty];
    Some((ty, e.meta_index("item").unwrap_or(9), e.meta_index("rotation").unwrap_or(10)))
}

fn uuid_of(eid: i32) -> [u8; 16] {
    let mut u = [0u8; 16];
    u[0..8].copy_from_slice(&0x6b61_726f_6672_616du64.to_be_bytes());
    u[8..16].copy_from_slice(&(eid as u32 as u64).to_be_bytes());
    u[6] = (u[6] & 0x0f) | 0x40;
    u[8] = (u[8] & 0x3f) | 0x80;
    u
}

/// 中の物・回転（SET_ENTITY_DATA）
fn meta(data: &JavaData, eid: i32, v: &View) -> Option<W> {
    let (_, item_idx, rot_idx) = entity_type(data, v.glow)?;
    let mut w = pk!(data, "CLIENTBOUND_SET_ENTITY_DATA");
    w.varint(eid);
    // ITEM_STACK（7）: 数・番号・部品（0 = 空）
    w.u8(item_idx).varint(7);
    match v.item {
        Some((id, n, c)) => {
            w.varint(n as i32).varint(id);
            super::comp::write(&mut w, c);
        }
        None => {
            w.varint(0);
        }
    }
    // INT（1）
    w.u8(rot_idx).varint(1).varint(v.rot as i32);
    w.u8(0xff);
    Some(w)
}

fn add(data: &JavaData, p: [i32; 3], v: &View, send: &mut dyn FnMut(W)) {
    let Some((ty, _, _)) = entity_type(data, v.glow) else { return };
    let eid = eid_of(p);
    let mut w = pk!(data, "CLIENTBOUND_ADD_ENTITY");
    // 位置はブロックの位置（本物のサーバーも BlockPos を送る。クライアントが壁の側へ寄せる）。data = 向き（ItemFrame.recreateFromPacket）
    w.varint(eid).uuid(&uuid_of(eid)).varint(ty as i32).f64(p[0] as f64).f64(p[1] as f64).f64(p[2] as f64).u8(0).u8(0).u8(0).u8(0).varint(v.facing.min(5) as i32);
    send(w);
    if v.item.is_some() || v.rot != 0 {
        if let Some(w) = meta(data, eid, v) {
            send(w);
        }
    }
}

fn remove(data: &JavaData, eids: &[i32], send: &mut dyn FnMut(W)) {
    if eids.is_empty() {
        return;
    }
    let mut w = pk!(data, "CLIENTBOUND_REMOVE_ENTITIES");
    w.varint(eids.len() as i32);
    for &e in eids {
        w.varint(e);
    }
    send(w);
}

impl Frames {
    /// 1 つの位置を読み直して、出す・直す・消す
    fn refresh(&mut self, shared: &Shared, data: &JavaData, p: [i32; 3], be: Option<Compound>, send: &mut dyn FnMut(W), gone: &mut Vec<i32>) {
        let now = view_at(shared, data, self.dim, p, be);
        let old = self.shown.get(&p).cloned();
        match (old, now) {
            (None, None) => {}
            (Some(_), None) => {
                self.shown.remove(&p);
                self.by_eid.remove(&eid_of(p));
                gone.push(eid_of(p));
                if let Some(list) = self.scanned.get_mut(&(p[0] >> 4, p[2] >> 4)) {
                    list.retain(|q| *q != p);
                }
            }
            (None, Some(v)) => {
                add(data, p, &v, send);
                self.by_eid.insert(eid_of(p), p);
                self.shown.insert(p, v);
                if let Some(list) = self.scanned.get_mut(&(p[0] >> 4, p[2] >> 4)) {
                    if !list.contains(&p) {
                        list.push(p);
                    }
                }
            }
            (Some(o), Some(v)) => {
                if o.glow != v.glow || o.facing != v.facing {
                    // 種類・向きが変わった: 出し直す（同じ番号の ADD_ENTITY はクライアントが前のものを消してから出す）
                    add(data, p, &v, send);
                } else if o != v {
                    if let Some(w) = meta(data, eid_of(p), &v) {
                        send(w);
                    }
                }
                self.shown.insert(p, v);
            }
        }
    }

    /// 毎 tick（play::sync から。maps::sync より先）。rid = その人の runtime id、loaded = クライアントが持っているチャンク、changed = この tick に変わったブロック（全次元）
    #[allow(clippy::too_many_arguments)]
    pub fn sync(&mut self, shared: &Shared, data: &JavaData, rid: u64, tick: u64, dim: i32, loaded: &FastSet<(i32, i32)>, changed: &HashMap<super::Key, Vec<[i32; 3]>>, send: &mut dyn FnMut(W)) {
        if dim != self.dim {
            // 次元が変わった（RESPAWN でクライアントは全部忘れている）
            *self = Frames { dim, ..Default::default() };
        }
        let mut gone: Vec<i32> = vec![];
        // 外れたチャンクの額縁を消す
        if self.scanned.len() > loaded.len() || self.scanned.keys().any(|k| !loaded.contains(k)) {
            let out: Vec<(i32, i32)> = self.scanned.keys().copied().filter(|k| !loaded.contains(k)).collect();
            for k in out {
                for p in self.scanned.remove(&k).unwrap_or_default() {
                    if self.shown.remove(&p).is_some() {
                        self.by_eid.remove(&eid_of(p));
                        gone.push(eid_of(p));
                    }
                }
            }
        }
        // 新しく持ったチャンクを調べる（額縁のブロック。ブロックエンティティの無い額縁（/setblock など）も出す）
        if self.scanned.len() < loaded.len() {
            let todo: Vec<(i32, i32)> = loaded.iter().copied().filter(|k| !self.scanned.contains_key(k)).take(SCAN_PER_TICK).collect();
            let want = frame_rids(shared);
            let mut found = vec![];
            for (cx, cz) in todo {
                self.scanned.insert((cx, cz), vec![]);
                let Some(w) = shared.world_in(dim) else { continue };
                found.clear();
                w.find_blocks(cx, cz, want, &mut found, &shared.blocks, shared.fallback_block);
                for &(p, _) in &found {
                    self.refresh(shared, data, p, None, send, &mut gone);
                }
            }
        }
        // 変わったブロック・届いたブロックエンティティ
        let mut ps: Vec<[i32; 3]> = std::mem::take(&mut self.dirty);
        for (k, list) in changed {
            if k.0 == dim && self.scanned.contains_key(&(k.1, k.2)) {
                ps.extend_from_slice(list);
            }
        }
        if !ps.is_empty() {
            ps.sort_unstable();
            ps.dedup();
            for p in ps {
                if self.scanned.contains_key(&(p[0] >> 4, p[2] >> 4)) {
                    self.refresh(shared, data, p, None, send, &mut gone);
                }
            }
        }
        remove(data, &gone, send);
        // 見えている額縁の地図: maps.rs に送り続けてもらう（頼まなくなって 10 秒で止まる。新しく頼んだ地図は同じ tick の maps::sync で全体が届く）
        let renew = tick % 20 == 0;
        for v in self.shown.values() {
            if let Some(u) = v.map {
                if renew || !self.mapped.contains(&u) {
                    super::maps::watch(rid, u, tick);
                }
            }
        }
        self.mapped = self.shown.values().filter_map(|v| v.map).collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eid_distinct_in_view() {
        // 見える範囲（528 ブロック四方・高さ 384）で重ならない
        let mut seen = std::collections::HashSet::new();
        for x in (-264..264).step_by(7) {
            for z in (-264..264).step_by(5) {
                for y in (-64..320).step_by(3) {
                    assert!(seen.insert(eid_of([x + 1000, y, z - 3000])));
                }
            }
        }
        assert!(seen.iter().all(|&e| e >= FRAME_BASE));
    }
}
