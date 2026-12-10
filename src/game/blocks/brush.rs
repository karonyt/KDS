//! ブラシと、怪しげな砂・砂利（minecraft:suspicious_sand / suspicious_gravel）。
//!
//! BDS 1.26.70.3 で測ったこと（2026-12-10。tools/use-cmp/brush.py）:
//! - ブラシでブロックをクリックするたびに音 "brush"（当てたブロックの真ん中。ふつうのブロックでも鳴る）。
//!   押し続けている間、クライアントがクリックを繰り返し送ってくる（サーバーは視線を見ない。1 回のクリック = 1 回はく）。
//! - 怪しげなブロックは、クリックのたびにブロックエンティティの brush_count が 1 増える。brush_direction は当てた面。
//!   状態 brushed_progress は 1 回め → 1・3 回め → 2・6 回め → 3。変わったときだけ UpdateBlock と BlockActorData を送る。
//! - 10 回めで掘り終わる: LevelEvent 2021（data = 掘る前の状態。位置はブロックの角）→ 砂・砂利になる → 音 "brush_completed" →
//!   中の物（あれば）が出る。ブラシの耐久が 1 減る（クリエイティブは減らない）。
//! - 途中でやめると 2〜3 秒で戻りはじめ、2 tick ごとに brush_count が 2 ずつ減る（6 → 4 → 2 → 0。状態も戻る）。
//! - /setblock で置いた物のブロックエンティティは {LootTable: loot_tables/entities/empty_brushable_block.json, LootTableSeed: 0,
//!   brush_count: 0, brush_direction: 6, id: BrushableBlock, type: <ブロックの名前>}。最初にはいたとき LootTable は消える
//!   （表から 1 つ選んで item に入れる。空の表なら何も入らない）。
//! 戻りはじめるまでの時間と、続けてはけるまでの間隔（10 tick）は Java 26.4 の BrushableBlockEntity から（BDS は 45〜60 tick で戻った）。

use super::{block_actor_data, put, sound, sound_at, with_pos, Ctx};
use crate::game::entities::Entities;
use crate::game::inventory as inv;
use crate::game::items::{Rng, Stack};
use crate::game::players::Outbox;
use crate::game::session::{Session, Shared};
use crate::nethernet::server::ConnId;
use crate::proto::nbt::{Compound, Value};
use crate::proto::packets as pk;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

/// 掘り終わるまでの回数
const DONE: i32 = 10;
/// はいたあと、戻りはじめるまで
const RESET_AFTER: u64 = 40;
/// 続けてはけるまで（これより早いクリックは数えない）
const COOLDOWN: u64 = 8;

static NOW: AtomicU64 = AtomicU64::new(0);

struct Active {
    /// これを過ぎて、はかれていなければ戻りはじめる
    reset_at: u64,
    /// 次に数えてよい tick
    next_ok: u64,
    /// 戻っている途中（次に減らす tick）
    decay_at: Option<u64>,
}

fn active() -> &'static Mutex<HashMap<(i32, [i32; 3]), Active>> {
    static A: OnceLock<Mutex<HashMap<(i32, [i32; 3]), Active>>> = OnceLock::new();
    A.get_or_init(Default::default)
}

pub fn is_brushable(n: &str) -> bool {
    matches!(n, "suspicious_sand" | "suspicious_gravel")
}

fn progress_of(count: i32) -> i32 {
    match count {
        ..=0 => 0,
        1..=2 => 1,
        3..=5 => 2,
        _ => 3,
    }
}

fn fresh_be(name: &str) -> Compound {
    let mut be = Compound::new();
    be.insert("BlockEntityVersion", Value::Int(0));
    be.insert("brush_count", Value::Int(0));
    be.insert("brush_direction", Value::Byte(6));
    be.insert("id", Value::String("BrushableBlock".into()));
    be.insert("type", Value::String(format!("minecraft:{name}")));
    be
}

/// /setblock で置いたときのブロックエンティティ（BDS 1.26.70.3: 空の表が付く）
pub fn placed_be(name: &str) -> Compound {
    let mut be = fresh_be(name);
    be.insert("LootTable", Value::String("loot_tables/entities/empty_brushable_block.json".into()));
    be.insert("LootTableSeed", Value::Int(0));
    be
}

/// ブラシでブロックをクリックした（blocks/touch.rs から）。怪しげなブロックをはいたら true（置く・ふつうの触るへ進まない）。
#[allow(clippy::too_many_arguments)]
pub(super) fn use_on(c: &Ctx, sessions: &mut HashMap<ConnId, Session>, id: ConnId, p: [i32; 3], face: u8, rid: u32, held: &Stack, slot: Option<u8>, out: &mut Outbox, ents: &mut Entities, rng: &mut Rng) -> bool {
    let shared = c.shared;
    let n = c.name(rid).to_string();
    // 音はどのブロックでも鳴る（掘り終わる回だけは、終わりの音のあと）
    let brush_sound = sound("brush", p, rid as i32);
    if !is_brushable(&n) {
        out.broadcast(sessions, &brush_sound, None);
        return false;
    }
    let Some(s) = sessions.get(&id) else { return true };
    if !crate::game::players::may_edit(s, shared, p) {
        out.broadcast(sessions, &brush_sound, None);
        return true;
    }
    let (dim, creative) = (s.dim, s.game_mode == 1);
    let now = NOW.load(Ordering::Relaxed);
    {
        let mut a = active().lock().unwrap();
        let e = a.entry((dim, p)).or_insert(Active { reset_at: 0, next_ok: 0, decay_at: None });
        e.reset_at = now + RESET_AFTER;
        e.decay_at = None;
        if now < e.next_ok {
            drop(a);
            out.broadcast(sessions, &brush_sound, None);
            return true;
        }
        e.next_ok = now + COOLDOWN;
    }
    let mut be = c.w.block_entity(p, &shared.blocks, shared.fallback_block).filter(|b| b.str("id") == Some("BrushableBlock")).unwrap_or_else(|| fresh_be(&n));
    // 最初にはいたとき、表から中の物を決める
    if let Some(path) = be.str("LootTable").map(String::from) {
        let seed = match be.int("LootTableSeed").unwrap_or(0) {
            0 => rng.next() as i64,
            s => s,
        };
        be.0.retain(|(k, _)| k != "LootTable" && k != "LootTableSeed");
        let mut got: [Option<Stack>; 1] = [None];
        crate::game::loot::fill(shared, &path, seed, &mut got, p);
        if let Some(st) = got[0].take().filter(|s| !s.is_empty()) {
            let mut nbt = inv::stack_to_nbt(&st, 0, &shared.tables, &shared.blocks);
            nbt.0.retain(|(k, _)| k != "Slot");
            be.insert("item", Value::Compound(nbt));
        }
    }
    // 前の版が入れ物と同じに開けてしまった物（Items に表の中身が並ぶ）は、先頭の 1 つを中の物にする
    if let Some(Value::List(_, l)) = be.get("Items") {
        let first = l.iter().find_map(|v| match v {
            Value::Compound(i) if i.int("Count").unwrap_or(0) > 0 => Some(i.clone()),
            _ => None,
        });
        be.0.retain(|(k, _)| k != "Items" && k != "Findable");
        if let (Some(mut i), None) = (first, be.get("item")) {
            i.0.retain(|(k, _)| k != "Slot");
            i.insert("Count", Value::Byte(1));
            be.insert("item", Value::Compound(i));
        }
    }
    let count = be.int("brush_count").unwrap_or(0) as i32 + 1;
    let before = progress_of(count - 1);
    be.0.retain(|(k, _)| k != "brush_count" && k != "brush_direction");
    be.insert("brush_count", Value::Int(count));
    be.insert("brush_direction", Value::Byte(face.min(5) as i8));
    if count >= DONE {
        // 掘り終わった
        active().lock().unwrap().remove(&(dim, p));
        let item = be.compound("item").and_then(|i| inv::stack_from_nbt(i, &shared.tables)).map(|(_, s)| s).filter(|s| !s.is_empty());
        out.broadcast(sessions, &pk::level_event(2021, [p[0] as f32, p[1] as f32, p[2] as f32], rid as i32), None);
        let plain = if n == "suspicious_sand" { "minecraft:sand" } else { "minecraft:gravel" };
        let next = shared.blocks.default_of(plain).map(|b| b.network_hash).unwrap_or(shared.air);
        c.w.set_block_entity(p, None, &shared.blocks, shared.fallback_block);
        put(c, sessions, out, p, next);
        let mid = [p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5];
        out.broadcast(sessions, &sound_at("brush_completed", mid, -1), None);
        out.broadcast(sessions, &brush_sound, None);
        if let Some(st) = item {
            // はいた面の外へ出す
            let d: [f32; 3] = match face {
                0 => [0.0, -1.0, 0.0],
                1 => [0.0, 1.0, 0.0],
                2 => [0.0, 0.0, -1.0],
                3 => [0.0, 0.0, 1.0],
                4 => [-1.0, 0.0, 0.0],
                _ => [1.0, 0.0, 0.0],
            };
            let at = [mid[0] + d[0] * 0.6, mid[1] + d[1] * 0.6 - 0.125, mid[2] + d[2] * 0.6];
            ents.spawn_item(shared, sessions, out, st, at, [d[0] * 0.05, 0.1, d[2] * 0.05], 10);
        }
        crate::game::ticking::tool_use::wear(sessions, shared, id, if creative { None } else { slot }, held, out);
        return true;
    }
    out.broadcast(sessions, &brush_sound, None);
    c.w.set_block_entity(p, Some(be.clone()), &shared.blocks, shared.fallback_block);
    let after = progress_of(count);
    if after != before {
        let nr = super::state::set(&shared.blocks, rid, &[("brushed_progress", super::state::V::I(after))]);
        put(c, sessions, out, p, nr);
        // put でブロックエンティティが消える作りでも残るように、もう一度書く
        c.w.set_block_entity(p, Some(be.clone()), &shared.blocks, shared.fallback_block);
        out.broadcast(sessions, &block_actor_data(p, &with_pos(&be, p)), None);
    }
    true
}

/// 毎 tick（main.rs から）: はくのをやめたブロックを戻す。
pub fn tick(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, now: u64) {
    NOW.store(now, Ordering::Relaxed);
    let mut a = active().lock().unwrap();
    if a.is_empty() {
        return;
    }
    let mut done: Vec<(i32, [i32; 3])> = vec![];
    for (&(dim, p), e) in a.iter_mut() {
        match e.decay_at {
            // 戻りはじめるかは 20 tick ごとに見る（BDS: やめてから 45〜60 tick）
            None if now % 20 == 0 && now >= e.reset_at => e.decay_at = Some(now),
            None => continue,
            Some(t) if now < t => continue,
            Some(_) => {}
        }
        let _d = crate::game::dim::enter(dim);
        let Some(w) = shared.world() else { continue };
        let rid = w.block_at(p, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
        let name = shared.blocks.by_hash(rid).map(|b| b.name.trim_start_matches("minecraft:").to_string()).unwrap_or_default();
        let be = w.block_entity(p, &shared.blocks, shared.fallback_block).filter(|b| b.str("id") == Some("BrushableBlock"));
        let (true, Some(mut be)) = (is_brushable(&name), be) else {
            done.push((dim, p));
            continue;
        };
        let count = (be.int("brush_count").unwrap_or(0) as i32 - 2).max(0);
        be.0.retain(|(k, _)| k != "brush_count");
        be.insert("brush_count", Value::Int(count));
        let nr = super::state::set(&shared.blocks, rid, &[("brushed_progress", super::state::V::I(progress_of(count)))]);
        if nr != rid && w.set_block(p, nr, &shared.blocks, shared.air, shared.fallback_block) {
            for (&cid, _) in sessions.iter().filter(|(_, s)| s.dim == dim) {
                out.push(cid, pk::update_block(p, nr));
            }
        }
        w.set_block_entity(p, Some(be.clone()), &shared.blocks, shared.fallback_block);
        let pkt = block_actor_data(p, &with_pos(&be, p));
        for (&cid, _) in sessions.iter().filter(|(_, s)| s.dim == dim) {
            out.push(cid, pkt.clone());
        }
        if count == 0 {
            done.push((dim, p));
        } else {
            e.decay_at = Some(now + 2);
        }
    }
    for k in done {
        a.remove(&k);
    }
}

#[cfg(test)]
mod tests {
    use crate::game::items::{Rng, Tables};
    use crate::game::mobs::defs::LootCtx;

    #[test]
    fn progress_steps() {
        assert_eq!([0, 1, 2, 3, 5, 6, 9].map(super::progress_of), [0, 1, 1, 2, 2, 3, 3]);
    }

    /// 怪しげな砂・砂利の中身の表が読めて、1 回で 1 つ出る（空の表は何も出ない）
    #[test]
    fn brushable_tables_give_one_item() {
        let t = Tables::load(&crate::data::vanilla_items());
        let ctx = LootCtx { killed_by_player: false, looting: 0, on_fire: false, color: 0, difficulty: 2, luck: 0 };
        for name in ["desert_pyramid", "desert_well", "cold_ocean_ruins", "warm_ocean_ruins"] {
            let path = format!("loot_tables/entities/{name}_brushable_block.json");
            let got = crate::game::mobs::tables().roll_at(&path, &ctx, &t, &mut Rng::seeded(7), None);
            assert_eq!(got.len(), 1, "{path}");
        }
        for path in ["loot_tables/entities/trail_ruins_brushable_block_common.json", "loot_tables/entities/trail_ruins_brushable_block_rare.json"] {
            let got = crate::game::mobs::tables().roll_at(path, &ctx, &t, &mut Rng::seeded(7), None);
            assert_eq!(got.len(), 1, "{path}");
        }
        let none = crate::game::mobs::tables().roll_at("loot_tables/entities/empty_brushable_block.json", &ctx, &t, &mut Rng::seeded(7), None);
        assert!(none.is_empty());
    }
}
