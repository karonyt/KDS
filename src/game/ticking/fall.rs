//! 落ちるブロック（砂・砂利・コンクリートパウダー・金床・ドラゴンの卵など）。
//! 本来は落下するエンティティ（falling_block）になるが、それは担当 E のモブの土台ができてから。
//! 今は「下の止まる所まで一気に移す」（fall_instant）。エンティティに置き換えるときは fall_instant だけを差し替える。
//! コンクリートパウダーは水に触れると固まる（dragonfly の ConcretePowder.NeighbourUpdateTick）。

use super::kind::K;
use super::{add, Tk, FACES, UNLOADED};

/// 通り抜けて落ちる（空気・液体・置き換えられるもの。dragonfly の replaceableWith）
fn passable(tk: &mut Tk, p: [i32; 3]) -> bool {
    if p[1] < -64 {
        return false;
    }
    let r = tk.get(p);
    if r == tk.air() {
        return true;
    }
    if r == UNLOADED {
        return false;
    }
    let i = tk.info(r);
    matches!(i.k, K::Liquid { .. }) || i.replaceable
}

pub fn neighbour(tk: &mut Tk, p: [i32; 3], rid: u32) {
    if passable(tk, add(p, [0, -1, 0])) {
        fall_instant(tk, p, rid);
    }
}

pub fn powder(tk: &mut Tk, p: [i32; 3], rid: u32, concrete: u32) {
    for f in FACES {
        if let Some((r, _)) = tk.liquid(add(p, f)) {
            if matches!(tk.info(r).k, K::Liquid { t: super::kind::Liq::Water, .. }) {
                tk.set(p, concrete);
                return;
            }
        }
    }
    neighbour(tk, p, rid);
}

/// 下の止まる所まで一気に移す（落下するエンティティの代わり）。
pub fn fall_instant(tk: &mut Tk, p: [i32; 3], rid: u32) {
    let mut y = p[1] - 1;
    while y - 1 >= -64 && passable(tk, [p[0], y - 1, p[2]]) {
        y -= 1;
    }
    let to = [p[0], y, p[2]];
    if !tk.set(p, tk.air()) {
        return;
    }
    let landed = tk.get(to);
    if landed != tk.air() && tk.k.liq(landed).is_none() {
        // 草などは消える（落とし物は出さない: 落下するエンティティが着地して置き換えるのと同じ）
        tk.set(to, tk.air());
    }
    // 液体は置き換える（2 層目に残らないように）
    if tk.layers(to).1 != tk.air() {
        tk.set_l(to, 1, tk.air());
    }
    tk.set(to, rid);
    let n = crate::game::blocks::state::short(&tk.sh.blocks, rid);
    if n.ends_with("anvil") {
        tk.sound("random.anvil_land", to);
    }
}
