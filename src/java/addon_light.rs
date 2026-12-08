//! 光る独自ブロック（アドオンの minecraft:light_emission）を Java の人の画面でも光らせる。
//!
//! - 独自ブロックは Java のバニラの状態（音符ブロック・葉など）を借りて見せる（rpack.rs）。その状態はバニラでは光らないので、
//!   表を作るとき（data.rs init）に、借りた状態の光（emit）を独自ブロックの光にする → チャンクの光の配列（chunk.rs light）が光る。
//! - Java のクライアントは、ブロックが変わると自分で光を計算し直す（借りた状態の光＝0 で）。なので、光る独自ブロックのある
//!   チャンク・置いた／壊したチャンクでブロックが変わったら、サーバーの光（LIGHT_UPDATE）を送り直して上書きする。
//! - 光はチャンクの中だけで広げる（chunk.rs light と同じ。境目の向こうへは届かない）。

use super::data::JavaData;
use crate::game::session::Shared;
use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

/// Java の状態ごと: 独自ブロックの光で光らせたか
static CUSTOM: OnceLock<Vec<bool>> = OnceLock::new();

/// 光る独自ブロックのあるチャンク（次元・cx・cz）
fn lit() -> &'static Mutex<HashSet<(i32, i32, i32)>> {
    static L: OnceLock<Mutex<HashSet<(i32, i32, i32)>>> = OnceLock::new();
    L.get_or_init(Default::default)
}

/// 表を作るとき（data.rs init）: 独自ブロックの統合版の状態（network hash）→ 借りた Java の状態 の対応から、借りた状態の光を独自ブロックの光にする
pub(super) fn apply(d: &mut JavaData, blocks: &crate::data::Blocks, light: &dyn Fn(u32) -> u8) {
    let mut best: std::collections::HashMap<u32, u8> = Default::default();
    for (&h, &j) in &d.from_bedrock {
        if !blocks.by_hash(h).is_some_and(|b| !b.name.starts_with("minecraft:")) || !super::rpack::custom_state(d, j) {
            continue;
        }
        let e = best.entry(j).or_insert(0);
        *e = (*e).max(light(h).min(15));
    }
    let mut custom = vec![false; d.emit.len()];
    let mut n = 0;
    for (j, l) in best {
        if let Some(x) = d.emit.get_mut(j as usize) {
            *x = l;
            if l > 0 {
                custom[j as usize] = true;
                n += 1;
            }
        }
    }
    if n > 0 {
        eprintln!("java: 光る独自ブロック {n} 状態（借りた状態を同じ明るさで光らせる）");
    }
    let _ = CUSTOM.set(custom);
}

/// その Java の状態は、光る独自ブロックか
pub(super) fn is_custom(st: u32) -> bool {
    CUSTOM.get().is_some_and(|c| c.get(st as usize).copied().unwrap_or(false))
}

/// チャンクを送るとき（chunk.rs build）: 光る独自ブロックがあれば覚える
pub(super) fn note_chunk(dim: i32, cx: i32, cz: i32, states: &[u32]) {
    let Some(c) = CUSTOM.get() else { return };
    if !c.contains(&true) {
        return;
    }
    let has = states.iter().any(|&s| c.get(s as usize).copied().unwrap_or(false));
    let mut l = lit().lock().unwrap();
    if has {
        l.insert((dim, cx, cz));
    } else {
        l.remove(&(dim, cx, cz));
    }
}

/// ブロックが変わったチャンク: 光る独自ブロックがある（あった・置いた）なら、光を送り直す LIGHT_UPDATE を返す
pub(super) fn after_change(shared: &Shared, data: &JavaData, dim: i32, cx: i32, cz: i32, now_custom: bool) -> Option<super::codec::W> {
    if !now_custom && !lit().lock().unwrap().contains(&(dim, cx, cz)) {
        return None;
    }
    let g = super::chunk::grid(shared, data, dim, cx, cz);
    note_chunk(dim, cx, cz, &g.states);
    let (sky, blk) = super::chunk::light(&g, data);
    let mut w = super::codec::W::packet(data.pid("play", "clientbound", "CLIENTBOUND_LIGHT_UPDATE"));
    w.varint(cx).varint(cz);
    super::chunk::write_light(&mut w, &sky, &blk, super::chunk::has_sky(dim));
    Some(w)
}
