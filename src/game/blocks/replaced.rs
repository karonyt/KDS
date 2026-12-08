//! コマンド（setblock・fill・clone）・構造物の読み込み・スクリプトでブロックを置き換えたときの、古いブロックエンティティの後始末。
//!
//! BDS どおり: destroy は壊したときと同じ落とし方（入れ物の中身・額縁や書見台の物も落ちる）、
//! replace・既定などは中身を落とさずに消す。どちらも開いている人の窓を閉じ、読み込み中の中身（BlockWorld）も捨てる
//! （捨てないと閉じたときに書き戻されて、消したはずの中身が生き返る）。ラージチェストの相手は組を解く。
use super::*;
use std::collections::HashSet;

/// ps のうちブロックエンティティのある位置（チャンクごとにまとめて読む）。開いている入れ物の位置も含める
pub fn with_be(shared: &Shared, ps: &[[i32; 3]]) -> HashSet<[i32; 3]> {
    let mut found = HashSet::new();
    let Some(w) = shared.world() else { return found };
    let want: HashSet<[i32; 3]> = ps.iter().copied().collect();
    let mut chunks: Vec<(i32, i32)> = ps.iter().map(|p| (p[0] >> 4, p[2] >> 4)).collect();
    chunks.sort_unstable();
    chunks.dedup();
    for (cx, cz) in chunks {
        for be in w.block_entities_in(cx, cz, &shared.blocks, shared.fallback_block) {
            if let (Some(x), Some(y), Some(z)) = (be.int("x"), be.int("y"), be.int("z")) {
                let p = [x as i32, y as i32, z as i32];
                if want.contains(&p) {
                    found.insert(p);
                }
            }
        }
    }
    if let Ok(bw) = shared.bw().try_lock() {
        found.extend(bw.part_of.keys().filter(|p| want.contains(*p)));
    }
    found
}

/// ps のブロックエンティティ（clone で写す）
pub fn read_all(shared: &Shared, ps: &[[i32; 3]]) -> HashMap<[i32; 3], Compound> {
    let mut m = HashMap::new();
    let Some(w) = shared.world() else { return m };
    // 開いている入れ物は中身を書き出してから読む
    if let (Some(c), Ok(mut bw)) = (Ctx::new(shared), shared.bw().try_lock()) {
        let keys: Vec<[i32; 3]> = ps.iter().filter_map(|p| bw.part_of.get(p).copied()).collect();
        for k in keys {
            flush_one(&c, &mut bw, k);
        }
    }
    for p in with_be(shared, ps) {
        if let Some(be) = w.block_entity(p, &shared.blocks, shared.fallback_block) {
            m.insert(p, be);
        }
    }
    m
}

/// p の古いブロックエンティティを片付ける（old は置き換える前のブロック）。
/// destroy なら壊したときと同じく中身を落とし、drops（そのブロックの落とし物）も壊したときと同じに直す
#[allow(clippy::too_many_arguments)]
pub fn clear(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, p: [i32; 3], old: u32, destroy: bool, drops: &mut Vec<Stack>, out: &mut Outbox, ents: &mut Entities, rng: &mut Rng) {
    let Some(c) = Ctx::new(shared) else { return };
    let Ok(mut bw) = shared.bw().try_lock() else {
        // 入れ物の処理の途中（ありえないはず）: 消すだけ
        c.w.set_block_entity(p, None, &shared.blocks, shared.fallback_block);
        return;
    };
    let bw = &mut *bw;
    // 開いている人を閉じる（入れ物は中身を書き出して捨てる・書見台などの窓も）
    force_close_at(&c, bw, sessions, p, out);
    let viewers: Vec<ConnId> = sessions.iter().filter(|(_, s)| s.container.is_some_and(|o| o.pos == p)).map(|(k, _)| *k).collect();
    for v in viewers {
        close_container(&c, bw, sessions, v, out, true);
    }
    if !destroy {
        // 中身を落とさない: 組（ラージチェスト）だけ残して、あとは壊したときと同じ後始末
        if let Some(be) = c.w.block_entity(p, &shared.blocks, shared.fallback_block) {
            let mut keep = Compound::new();
            for (k, v) in be.0 {
                if matches!(k.as_str(), "id" | "pairx" | "pairz" | "pairlead") {
                    keep.insert(&k, v);
                }
            }
            c.w.set_block_entity(p, Some(keep), &shared.blocks, shared.fallback_block);
        }
        let mut none = vec![];
        after_remove(&c, bw, sessions, p, old, &mut none, out, ents, rng);
        return;
    }
    after_remove(&c, bw, sessions, p, old, drops, out, ents, rng);
}
