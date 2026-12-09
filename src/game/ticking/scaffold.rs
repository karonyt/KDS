//! 足場（scaffolding）の安定度。
//!
//! BDS 1.26.70.3 で撮った（12/10。setblock で地面の上・積む・横へ伸ばす・支えを消す）:
//! - 下が足場ならその stability、下が固ければ 0、どちらでもなければ横の足場の最小 + 1（上限 7）。
//! - bottom（26.70 で増えた状態。底の板）: 下が足場でも固いブロックでもないとき 1。
//! - 確かめ終わると stability_check が 1 になる（BDS は置いた直後 0 → 次の更新で 1。ここでは 1 回で書く）。
//! - プレイヤーが置くとき（blocks/place.rs）: 置いた瞬間から stability と bottom が入る（stability_check は 0 → あとで 1）。
//!   足場の上の面に足場を使うと柱のてっぺんに積む。横の面はふつうに隣へ（ふさがっていれば何もしない）。支えの無い所にも置けて、落ちる。
//! - stability が 7 になったとき: 置いたばかり（stability_check 0）なら落ちるブロックになり、着いた所で 0 に戻る。
//!   前からあった物（stability_check 1）は壊れてアイテムになる（支えを消すと、遠い順に 7 になって全部壊れる）。
use super::{add, fall, Tk, HORIZ, UNLOADED};
use crate::game::blocks::state::{self, V};

fn is(tk: &Tk, r: u32) -> bool {
    state::short(&tk.sh.blocks, r) == "scaffolding"
}

fn stability(tk: &Tk, r: u32) -> i32 {
    state::get_i(&tk.sh.blocks, r, "stability").unwrap_or(0)
}

/// (安定度, 底の板)
fn eval(tk: &mut Tk, p: [i32; 3]) -> Option<(i32, bool)> {
    let below = tk.get(add(p, [0, -1, 0]));
    if below == UNLOADED {
        return None;
    }
    if is(tk, below) {
        return Some((stability(tk, below), false));
    }
    if below != tk.air() && tk.sh.tables.blocks.get(&below).map(|x| x.solid[1]).unwrap_or(true) {
        return Some((0, false));
    }
    let mut d = 7;
    for h in HORIZ {
        let n = tk.get(add(p, h));
        if n == UNLOADED {
            return None;
        }
        if is(tk, n) {
            d = d.min(stability(tk, n) + 1);
        }
    }
    Some((d, true))
}

/// 自分か隣（changed）が変わった
pub fn neighbour(tk: &mut Tk, p: [i32; 3], rid: u32, changed: [i32; 3]) {
    // 隣に置かれたばかりの足場（まだ確かめていない＝stability 0 のまま）は、その足場が自分を確かめてから見る
    // （先に見ると、いったん近い値になってから上がり直す）
    if changed != p {
        let c = tk.get(changed);
        if c != UNLOADED && is(tk, c) && !state::get_b(&tk.sh.blocks, c, "stability_check") {
            return;
        }
    }
    let Some((st, bottom)) = eval(tk, p) else { return };
    if st >= 7 {
        let fresh = !state::get_b(&tk.sh.blocks, rid, "stability_check");
        if fresh && fall::passable(tk, add(p, [0, -1, 0])) {
            // 着いた所でも 7・底の板なしのまま置かれ、すぐ確かめ直して 0 になる（BDS は 7 → 0（check 0）→ check 1 の 3 段）
            let r = state::set(&tk.sh.blocks, rid, &[("stability", V::I(7)), ("bottom", V::B(false)), ("stability_check", V::B(false))]);
            fall::start(tk, p, r);
        } else {
            tk.break_block(p, true);
        }
        return;
    }
    let nr = state::set(&tk.sh.blocks, rid, &[("stability", V::I(st)), ("bottom", V::B(bottom)), ("stability_check", V::B(true))]);
    if nr != rid {
        tk.set(p, nr);
    }
}
