//! 氷渡り（frost_walker・25）と薄氷（frosted_ice）。
//! - 靴に氷渡りを付けて地面に立っている人の足の 1 つ下の段で、半径 2+段（16 まで）の中の水源（上が空気）を薄氷（age 0）にする。
//! - 薄氷は置いてから 60〜119 tick、そのあと 20〜40 tick ごとに、1/3 か「上下左右前後の薄氷が 4 つ未満」なら age が 1 進み、
//!   age 3 の次で水源に戻る（戻ったとき周りの薄氷も早めに見直す）。
//! 式は Java の FrostWalkerEnchantment・FrostedIceBlock（minecraft.wiki の Frost Walker / Frosted Ice と同じ）。
//! ※ BDS とは比べていない。Java の「明るさ 11−age より明るいときだけとける」は省いた（夜でもとける）。

use super::kind::{Liq, K};
use super::Tk;
use crate::game::blocks::state;
use crate::game::session::State;

/// 氷渡りを履いて地面に立っている人の足もとを凍らせる（毎 tick）。
pub fn walkers(tk: &mut Tk) {
    let d = crate::game::dim::current();
    let mut list: Vec<([f32; 3], i32)> = vec![];
    for s in tk.sessions.values() {
        if s.state != State::InGame || s.dim != d || s.dead || s.game_mode == 6 || s.body.riding.is_some() {
            continue;
        }
        let Some(boots) = s.inv.armor[3].as_ref() else { continue };
        let l = crate::game::enchant::level(boots, 25);
        if l <= 0 || !crate::game::anticheat::movement::on_ground(s) {
            continue;
        }
        list.push(([s.position[0], s.position[1] - 1.62, s.position[2]], l));
    }
    if list.is_empty() {
        return;
    }
    let Some(ice) = state::of(&tk.sh.blocks, "minecraft:frosted_ice", &[("age", state::V::I(0))]) else { return };
    for (feet, l) in list {
        let r = (2 + l).min(16);
        let (cx, cz) = (feet[0].floor() as i32, feet[2].floor() as i32);
        let y = (feet[1] + 0.01).floor() as i32 - 1;
        let r2 = (r * r) as f32;
        for x in cx - r..=cx + r {
            for z in cz - r..=cz + r {
                let (dx, dy, dz) = (x as f32 + 0.5 - feet[0], y as f32 + 0.5 - feet[1], z as f32 + 0.5 - feet[2]);
                if dx * dx + dy * dy + dz * dz >= r2 {
                    continue;
                }
                let p = [x, y, z];
                if tk.get([x, y + 1, z]) != tk.air() {
                    continue;
                }
                let (a, b) = tk.layers(p);
                // 水源だけ（2 層目に水がある物＝水浸しのブロックは凍らせない）
                if b != tk.air() || !matches!(tk.k.liq(a), Some((Liq::Water, 8, false, _))) {
                    continue;
                }
                if tk.set(p, ice) {
                    let delay = 60 + tk.rand(60) as u64;
                    tk.schedule(p, ice, delay);
                }
            }
        }
    }
}

/// 上下左右前後の薄氷の数が n 未満か
fn fewer(tk: &mut Tk, p: [i32; 3], n: usize) -> bool {
    let mut c = 0;
    for f in super::FACES {
        let q = super::add(p, f);
        let r = tk.get(q);
        if matches!(tk.info(r).k, K::FrostedIce) {
            c += 1;
            if c >= n {
                return false;
            }
        }
    }
    true
}

/// 薄氷の予約 tick
pub fn scheduled(tk: &mut Tk, p: [i32; 3], rid: u32) {
    let b = &tk.sh.blocks;
    let age = state::get_i(b, rid, "age").unwrap_or(0);
    if tk.rand(3) == 0 || fewer(tk, p, 4) {
        if age < 3 {
            let next = state::set(&tk.sh.blocks, rid, &[("age", state::V::I(age + 1))]);
            if tk.set(p, next) {
                let delay = 20 + tk.rand(21) as u64;
                tk.schedule(p, next, delay);
            }
        } else {
            let w = tk.k.liquid_rid(Liq::Water, 8, false, true);
            tk.set(p, w);
            // 周りの薄氷も見直す（つながりの少ない物から早くとける）
            for f in super::FACES {
                let q = super::add(p, f);
                let r = tk.get(q);
                if matches!(tk.info(r).k, K::FrostedIce) {
                    tk.schedule(q, r, 1);
                }
            }
        }
        return;
    }
    let delay = 20 + tk.rand(21) as u64;
    tk.schedule(p, rid, delay);
}
