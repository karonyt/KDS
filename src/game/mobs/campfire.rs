//! 焚き火で焼く。置くのは blocks/touch.rs（use_on）、ここは時間を進めて焼けた物を出す。
//!
//! - 焼ける物はかまどのレシピ表の tags に campfire / soul_campfire があるもの（data/vanilla/<版>/furnace.json）。
//! - 枠は 4 つ（ブロックエンティティ Campfire の Item1〜4・ItemTime1〜4）。火が点いている間だけ進み、600 tick（30 秒）で
//!   焼けた物がブロックの上に出る。
//! - 進み具合はここ（メモリ）で数える。ブロックエンティティの ItemTime は、置いたときは 0・焼けた物を出すときに今の値を書く
//!   （BDS は置いたときも今の値を送る。見た目には使われない）。サーバーを起動し直すと、途中の物は書いてある値から焼き直す。
//! - BDS 1.26.70.3 で撮った（12/10。usecmp の cases7）: 置くと LevelEvent 1040（角）とブロックエンティティ。消えた焚き火にも置ける
//!   （進まない）。5 つめ・焼けない物は何も起きない。600 tick で焼けた物がブロックの中心（y+0.5）から速さ (±0.07, 0.2, ±0.07) で出て、
//!   ブロックエンティティが送り直される。魂の焚き火も同じ。
//! - 焚き火の位置は spots.rs の一覧（人の近くのチャンクだけ）。人が離れている間は進まない。
//! - パチパチという音（block.campfire.crackle）は、統合版ではサーバーが鳴らす（BDS 1.26.70.3 12/24 bp/KaroStp6・KaroStp9: 火の点いた焚き火 1 つ
//!   につき 45〜52 tick に 1 回。ブロックの x・z の真ん中、y +0.2）。前は一度も送っていなくて、焚き火に音が無かった。Java 版はクライアントが
//!   自分で鳴らす（java/fx.rs で捨てる）
use super::spots::{Kind, Spots, P};
use super::*;
use crate::game::blocks::entity::SmeltTable;
use crate::game::blocks::state;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;

/// 焼ける時間（tick）
pub const COOK_TICKS: i32 = 600;

/// ブロックエンティティが書き換わった回数（食べ物を置いた。覚えている枠を読み直す）
static GEN: AtomicU64 = AtomicU64::new(1);

pub fn changed() {
    GEN.fetch_add(1, Ordering::Relaxed);
}

fn table() -> &'static SmeltTable {
    static T: OnceLock<SmeltTable> = OnceLock::new();
    T.get_or_init(SmeltTable::load)
}

/// 焚き火で焼いてできる物（焼けない物は None）
pub fn cooked(shared: &Shared, input: &Stack, soul: bool) -> Option<Stack> {
    table().output(input, if soul { "SoulCampfire" } else { "Campfire" }, &shared.tables)
}

#[derive(Default)]
pub struct Campfires {
    /// (次元, 位置) → 枠ごとの焼いた時間（-1 は空）・読んだときの GEN
    at: HashMap<(i32, P), ([i32; 4], u64)>,
}

/// 枠ごとの、書いてある進み具合（物が無い枠は None）
fn slots(shared: &Shared, p: P) -> [Option<i32>; 4] {
    let be = shared.world().and_then(|w| w.block_entity(p, &shared.blocks, shared.fallback_block));
    let mut has = [None; 4];
    if let Some(be) = be {
        for (i, h) in has.iter_mut().enumerate() {
            if be.compound(&format!("Item{}", i + 1)).is_some() {
                *h = Some(be.int(&format!("ItemTime{}", i + 1)).map(|v| v as i32).unwrap_or(0).clamp(0, COOK_TICKS - 1));
            }
        }
    }
    has
}

/// 火が点いていれば、聞こえる所の人へパチパチ。音量は 0.5〜1.5（公式の sounds.json）なので、遠くても 24 マスまで
fn crackle(shared: &Shared, d: i32, p: P, sessions: &HashMap<ConnId, Session>, out: &mut Outbox) {
    let _dim = crate::game::dim::enter(d);
    let lit = shared.world().and_then(|w| w.block_at(p, &shared.blocks, shared.air, shared.fallback_block)).is_some_and(|b| !state::get_b(&shared.blocks, b, "extinguished"));
    if lit {
        crate::game::blocks::sound_near("block.campfire.crackle", [p[0] as f32 + 0.5, p[1] as f32 + 0.2, p[2] as f32 + 0.5], 24.0, sessions, out);
    }
}

pub fn tick(sp: &Spots, st: &mut Campfires, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng) {
    st.at.retain(|k, _| sp.at.get(k) == Some(&Kind::Campfire));
    let gen_now = GEN.load(Ordering::Relaxed);
    for (&(d, p), _) in sp.at.iter().filter(|(_, k)| **k == Kind::Campfire) {
        if rng.below(50) == 0 {
            crackle(shared, d, p, sessions, out);
        }
        let e = st.at.entry((d, p)).or_insert(([-1; 4], 0));
        if e.1 != gen_now {
            // 枠の有無だけ合わせる（進み具合は覚えているほうを使う）
            let _dim = crate::game::dim::enter(d);
            let has = slots(shared, p);
            for i in 0..4 {
                e.0[i] = match (has[i], e.0[i]) {
                    (None, _) => -1,
                    (Some(t), -1) => t,
                    (Some(_), old) => old,
                };
            }
            e.1 = gen_now;
        }
        if e.0.iter().all(|&t| t < 0) {
            continue;
        }
        let _dim = crate::game::dim::enter(d);
        let Some(w) = shared.world() else { continue };
        let Some(rid) = w.block_at(p, &shared.blocks, shared.air, shared.fallback_block) else { continue };
        if state::get_b(&shared.blocks, rid, "extinguished") {
            continue;
        }
        let mut done = vec![];
        for (i, t) in e.0.iter_mut().enumerate() {
            if *t >= 0 {
                *t += 1;
                if *t >= COOK_TICKS {
                    *t = -1;
                    done.push(i);
                }
            }
        }
        if done.is_empty() {
            continue;
        }
        let Some(mut be) = w.block_entity(p, &shared.blocks, shared.fallback_block) else { continue };
        let soul = state::short(&shared.blocks, rid) == "soul_campfire";
        for i in done {
            let key = format!("Item{}", i + 1);
            let raw = be.compound(&key).and_then(|c| crate::game::inventory::stack_from_nbt(c, &shared.tables)).map(|(_, s)| s);
            be.0.retain(|(k, _)| *k != key);
            be.insert(&format!("ItemTime{}", i + 1), Value::Int(0));
            if let Some(raw) = raw.filter(|s| !s.is_empty()) {
                let res = cooked(shared, &raw, soul).unwrap_or(raw);
                // BDS 1.26.70.3: ブロックの中心から、上へ 0.2・横は ±0.07 ほど
                let v = [(rng.f32() - 0.5) * 0.14, 0.2, (rng.f32() - 0.5) * 0.14];
                ents.spawn_item(shared, sessions, out, res, [p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5], v, 10);
            }
        }
        // 残っている枠の進み具合も書く（BDS は出すたびに今の値を送る）
        for (i, t) in e.0.iter().enumerate() {
            be.insert(&format!("ItemTime{}", i + 1), Value::Int((*t).max(0)));
        }
        w.set_block_entity(p, Some(be.clone()), &shared.blocks, shared.fallback_block);
        be.insert("x", Value::Int(p[0]));
        be.insert("y", Value::Int(p[1]));
        be.insert("z", Value::Int(p[2]));
        out.broadcast(sessions, &crate::game::blocks::block_actor_data(p, &be), None);
    }
}
