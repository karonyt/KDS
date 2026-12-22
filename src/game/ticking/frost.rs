//! 氷渡り（frost_walker・25）と薄氷（frosted_ice）。
//! - 靴に氷渡りを付けて地面に立っている人の足の 1 つ下の段で、半径 2+段（16 まで）の中の水源（上が空気）を薄氷（age 0）にする。
//! - 薄氷は 20〜39 tick ÷ randomtickspeed ごとに（0 なら止まる）、明るさ（空は時刻の分を引く）が 10−age より明るければ、
//!   上下左右前後の薄氷が 2 つ未満なら必ず・2 つ以上なら 1/3 で age が 1 進み、age 3 の次で水源に戻る。戻ったとき隣の薄氷は明るさによらず 1 進む。
//! BDS 1.26.70.3 の測定（12/23・bp/KaroB2fd・KaroB2fs・KaroB2fw）: 隣 0〜1 個は 1 回目で全部・隣 2 個と 4 個は 1 回目で 1/3 が進んだ。
//! 間は randomtickspeed 1 で 20〜39・4 で 5〜9・100 で 1 tick・0 では 400 tick 動かない。夜の空の下と暗い所では 1 つもとけず、灯から遠い
//! 薄氷は隣がとけたときに 1 つだけ進んで止まった。形は Java の FrostedIceBlock（隣 4 つ未満・60〜119 tick 待ってから）に近い。
//! 前は明るさを見ず、夜でもとけていた。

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
                    let delay = pause(tk);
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

/// 次に見直すまでの tick。randomtickspeed 0 の間は進まない（戻したら続くように、1 秒ごとに見直すだけ）
fn pause(tk: &mut Tk) -> u64 {
    let v = speed(tk).max(1) as u64;
    ((20 + tk.rand(20) as u64) / v).max(1)
}

fn speed(tk: &Tk) -> i32 {
    crate::game::world_state::rule_int(&tk.sh.body.gamerules, "randomtickspeed", 1)
}

/// age を 1 進める（3 の次は水源）。水になったら true
fn melt(tk: &mut Tk, p: [i32; 3], rid: u32, delay: u64) -> bool {
    let age = state::get_i(&tk.sh.blocks, rid, "age").unwrap_or(0);
    if age < 3 {
        let next = state::set(&tk.sh.blocks, rid, &[("age", state::V::I(age + 1))]);
        if tk.set(p, next) {
            tk.schedule(p, next, delay);
        }
        return false;
    }
    let w = tk.k.liquid_rid(Liq::Water, 8, false, true);
    tk.set(p, w)
}

/// 予約を持っていない薄氷（スクリプトやコマンドで置いた・読み込み直した）に予約を入れる
pub fn wake(tk: &mut Tk, p: [i32; 3], rid: u32) {
    let delay = pause(tk);
    tk.schedule_once(p, rid, delay);
}

/// 薄氷の予約 tick
pub fn scheduled(tk: &mut Tk, p: [i32; 3], rid: u32) {
    let age = state::get_i(&tk.sh.blocks, rid, "age").unwrap_or(0);
    let go = speed(tk) > 0 && (fewer(tk, p, 2) || tk.rand(3) == 0) && super::light::on_frosted(tk, p) as i32 > 10 - age;
    let delay = pause(tk);
    if !go {
        tk.schedule(p, rid, delay);
        return;
    }
    if melt(tk, p, rid, delay) {
        for f in super::FACES {
            let q = super::add(p, f);
            let r = tk.get(q);
            if matches!(tk.info(r).k, K::FrostedIce) {
                // 隣の予約は元の時刻のまま
                let left = tk.left(q, r).unwrap_or(delay);
                melt(tk, q, r, left);
            }
        }
    }
}
