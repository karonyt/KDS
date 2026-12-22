//! 泡の柱（bubble_column）。前の KDS はできている柱を残すだけで、作りも消しもしなかった。
//! BDS 1.26.70.3（12/22・bp/Tickmx・Tickbb）: 水源の柱の下をソウルサンド・マグマブロックにすると、下から 1 tick に 1 マスずつ泡になり、
//! 土台を変えると下から 5〜6 tick に 1 マスずつ水に戻る。ソウルサンドは上向き（drag_down false）・マグマは下向き。
//! 柱になるのは、真下がソウルサンド・マグマ・泡の柱に変わったときだけ。先に土台があって、あとから水を入れた所（スクリプト・ディスペンサー・
//! 人のバケツ）や、横・上が変わっただけの所は水のまま（どれも BDS でそうなった）。

use super::kind::{Liq, K};
use super::{add, Tk, UNLOADED};
use crate::game::blocks::state::{self, V};

/// p の下の土台が作る柱の向き（drag_down）。柱にならなければ None
fn base(tk: &mut Tk, p: [i32; 3]) -> Option<bool> {
    let r = tk.get(add(p, [0, -1, 0]));
    if r == UNLOADED {
        return None;
    }
    match state::short(&tk.sh.blocks, r) {
        "soul_sand" => Some(false),
        "magma" => Some(true),
        "bubble_column" => Some(state::get_i(&tk.sh.blocks, r, "drag_down") == Some(1)),
        _ => None,
    }
}

fn source(tk: &mut Tk, r: u32) -> bool {
    tk.k.liq(r).is_some_and(|(t, d, f, _)| t == Liq::Water && d == 8 && !f)
}

/// 泡の柱にする（2 層目に水源を持つ）
fn fill(tk: &mut Tk, p: [i32; 3], down: bool) {
    let Some(r) = state::of(&tk.sh.blocks, "minecraft:bubble_column", &[("drag_down", V::B(down))]) else { return };
    let water = tk.k.liquid_rid(Liq::Water, 8, false, true);
    if tk.set(p, r) {
        tk.set_l(p, 1, water);
    }
}

/// 水源の隣が変わった
pub fn water_neighbour(tk: &mut Tk, p: [i32; 3], changed: [i32; 3]) {
    if changed != add(p, [0, -1, 0]) {
        return;
    }
    let r = tk.get(p);
    if !source(tk, r) {
        return;
    }
    if let Some(down) = base(tk, p) {
        fill(tk, p, down);
    }
}

/// 泡の柱の隣が変わった
pub fn neighbour(tk: &mut Tk, p: [i32; 3], rid: u32) {
    match base(tk, p) {
        Some(down) if Some(down as i32) == state::get_i(&tk.sh.blocks, rid, "drag_down") => {}
        _ => tk.schedule_once(p, rid, 5),
    }
}

/// 土台の無くなった柱は水源に戻る。土台が別の物になったら、柱の上まで一度に向きが変わる（BDS: 5 tick 後に 4 マスとも）
pub fn scheduled(tk: &mut Tk, p: [i32; 3], rid: u32) {
    match base(tk, p) {
        Some(down) => {
            if Some(down as i32) == state::get_i(&tk.sh.blocks, rid, "drag_down") {
                return;
            }
            let mut q = p;
            loop {
                let r = tk.get(q);
                if r == UNLOADED || tk.info(r).k != K::Bubble {
                    break;
                }
                fill(tk, q, down);
                q = add(q, [0, 1, 0]);
            }
        }
        None => {
            let water = tk.k.liquid_rid(Liq::Water, 8, false, true);
            tk.set_l(p, 1, tk.air());
            tk.set(p, water);
        }
    }
}
