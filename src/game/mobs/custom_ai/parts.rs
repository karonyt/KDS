//! 12/13 まで READ_ONLY だった部品のうち、モブの考え（think）の中で tick ごとに動くもの（読み込みは bp/entity/parts.rs）。
//!
//! - on_wake: 眠っている印（SLEEPING 76）が消えた tick に出来事。
//! - default_look_angle: 見る相手がいない間は縦の向き（pitch）をこの値に。
//! - grows_crop: 部品がある間、tick ごとに chance で、足元から 2 段下までの育ちきっていない作物を 1 段育てる（charges 回まで）。
//!   Java のハチの GrowCropGoal（1/30 ≒ バニラの 0.03・10 回）と同じ数。作物は growth の状態を持つもの（小麦・ニンジン・ジャガイモ・
//!   ビートルート・カボチャ/スイカの茎 0〜7、スイートベリー 0〜3）。
//! - peek: 相手がいない時は 1/40 で開き（on_open）20〜60 tick で閉じる（on_close）。相手がいれば開いたまま（on_target_open）。
//!   Java の ShulkerPeekGoal と ShulkerAttackGoal の数。
//! - trail: placement_filter が通る tick に、足元 + offset（shape circle なら extent の円）へ block_type を置く。placement_conditions が
//!   あればその段のブロック（liquid_depth 0 なら止まった水だけ）、無ければ空気で下に立てる所だけ。place_only_on_block_position_change は
//!   マスが変わった tick だけ。
//! - flocking: 同じ種類（match_variants なら同じ variant）の influence_radius の仲間と、まとまる（cohesion）・離れる（separation）・
//!   同じ向き（goal）の重みで速さを少し変える。loner_chance で群れに入らない個体。力の大きさ（重み × 0.005/tick）は推測。
//! - suspect_tracking: 振動の所（sculk.rs が覚える）へ、相手がいない間に歩いて見に行く（着いたら忘れる）。
//! - rotation_locked_to_vehicle: 乗っている間、体の向きを乗り物と同じに。

use super::*;
use crate::game::blocks::state::{self, V};

pub(super) fn tick(m: &mut Mob, c: &mut Ctx, x: &X) {
    let p = &x.parts;
    let age = m.age;
    // on_wake
    let asleep = m.ai.x.hi & (1 << (76 - 64)) != 0;
    let was = std::mem::replace(&mut m.bpx.as_mut().unwrap().p_asleep, asleep);
    if was && !asleep {
        if let Some(t) = &p.on_wake {
            let mut w = wd!(c);
            custom::fire_trig(m, t, c.rng, &mut w);
        }
    }
    // default_look_angle
    if let Some(a) = p.default_look {
        if m.ai.look_at.is_none() && m.ai.target.is_none() {
            m.pitch = a;
        }
    }
    // rotation_locked_to_vehicle
    if p.rot_locked.is_some() {
        if let Some(v) = m.mount.and_then(|r| SNAPS.with(|s| s.borrow().iter().find(|q| q.id == Id::M(r)).map(|q| q.yaw))) {
            m.yaw = v;
        }
    }
    // grows_crop
    match p.grows_crop {
        Some((charges, chance)) => {
            if m.bpx.as_ref().unwrap().p_crop < charges && c.rng.f32() < chance {
                let f = [m.pos[0].floor() as i32, m.pos[1].floor() as i32, m.pos[2].floor() as i32];
                for dy in 1..=2 {
                    let q = [f[0], f[1] - dy, f[2]];
                    let h = c.t.block(c.sh, q);
                    let Some(b) = c.sh.blocks.by_hash(h) else { continue };
                    let max = match b.name.as_str() {
                        "minecraft:wheat" | "minecraft:carrots" | "minecraft:potatoes" | "minecraft:beetroot" | "minecraft:pumpkin_stem" | "minecraft:melon_stem" => 7,
                        "minecraft:sweet_berry_bush" => 3,
                        _ => continue,
                    };
                    let g = state::get_i(&c.sh.blocks, h, "growth").unwrap_or(max);
                    if g < max {
                        op(Op::SetHash { at: q, hash: state::set(&c.sh.blocks, h, &[("growth", V::I(g + 1))]), force: true, fx: None });
                        m.bpx.as_mut().unwrap().p_crop += 1;
                    }
                    break;
                }
            }
        }
        None => m.bpx.as_mut().unwrap().p_crop = 0,
    }
    // peek
    if let Some((on_open, on_close, on_target)) = &p.peek {
        let has_target = m.ai.target.is_some() || m.bpx.as_ref().unwrap().prey.is_some();
        let (open, until) = m.bpx.as_ref().unwrap().p_peek;
        if has_target {
            if !open {
                m.bpx.as_mut().unwrap().p_peek = (true, u64::MAX);
                fire(m, c, on_target);
            }
        } else if open {
            if until == u64::MAX {
                // 相手がいなくなった: 閉じる
                m.bpx.as_mut().unwrap().p_peek = (false, 0);
                fire(m, c, on_close);
            } else if age >= until {
                m.bpx.as_mut().unwrap().p_peek = (false, 0);
                fire(m, c, on_close);
            }
        } else if c.rng.next() % 40 == 0 {
            m.bpx.as_mut().unwrap().p_peek = (true, age + 20 * (1 + c.rng.next() % 3));
            fire(m, c, on_open);
        }
    }
    // trail
    if let Some(t) = &p.trail {
        trail(m, c, t);
    }
    // flocking
    if let Some(f) = &p.flock {
        flock(m, c, f);
    }
    // suspect_tracking
    if p.suspect.is_some() {
        if let Some(to) = m.bpx.as_ref().unwrap().p_suspect {
            if m.ai.target.is_some() || m.bpx.as_ref().unwrap().prey.is_some() || d2(to, m.pos) < 2.0 * 2.0 {
                m.bpx.as_mut().unwrap().p_suspect = None;
            } else if m.ai.goal.is_none() {
                go(m, c, to, 0.7);
            }
        }
    }
}

fn trail(m: &mut Mob, c: &mut Ctx, t: &crate::game::bp::entity::parts::Trail) {
    let f = [m.pos[0].floor() as i32 + t.offset[0], (m.pos[1] + 0.01).floor() as i32 + t.offset[1], m.pos[2].floor() as i32 + t.offset[2]];
    let prev = std::mem::replace(&mut m.bpx.as_mut().unwrap().p_trail, Some(f));
    if t.only_on_change && prev == Some(f) {
        return;
    }
    let mut w = wd!(c);
    if !custom::check(m, &t.filter, c.rng, &mut w) || !custom::check(m, &t.spawn_filter, c.rng, &mut w) {
        return;
    }
    let Some(hash) = c.sh.blocks.default_of(&t.block).map(|b| b.network_hash) else { return };
    let r = t.extent;
    for dx in -r..=r {
        for dz in -r..=r {
            if dx * dx + dz * dz > r * r {
                continue;
            }
            let q = [f[0] + dx, f[1], f[2] + dz];
            let ok = if t.conds.is_empty() {
                c.t.block(c.sh, q) == c.sh.air && c.t.standable(c.sh, [q[0], q[1] - 1, q[2]])
            } else {
                t.conds.iter().all(|(dy, names, still)| {
                    let h = c.t.block(c.sh, [q[0], q[1] + dy, q[2]]);
                    c.sh.blocks.by_hash(h).is_some_and(|b| names.iter().any(|n| *n == b.name) && (!still || state::get_i(&c.sh.blocks, h, "liquid_depth").unwrap_or(0) == 0))
                })
            };
            if ok {
                op(Op::SetHash { at: q, hash, force: true, fx: None });
            }
        }
    }
}

fn flock(m: &mut Mob, c: &mut Ctx, f: &crate::game::bp::entity::parts::Flock) {
    if m.bpx.as_ref().unwrap().p_loner.is_none() {
        let l = c.rng.f32() < f.loner;
        m.bpx.as_mut().unwrap().p_loner = Some(l);
    }
    if m.bpx.as_ref().unwrap().p_loner == Some(true) || (f.in_water && !c.t.is_water(c.sh, [m.pos[0].floor() as i32, (m.pos[1] + 0.2).floor() as i32, m.pos[2].floor() as i32])) {
        return;
    }
    let me = m.def().id.as_str();
    let (pos, var, rid) = (m.pos, m.variant, m.rid);
    let mates: Vec<([f32; 3], f32)> = SNAPS.with(|s| {
        s.borrow()
            .iter()
            .filter(|q| q.id != Id::M(rid) && q.dim == m.dim && q.def.is_some_and(|d| d.id == me) && (!f.match_variants || q.variant == var) && d2(q.pos, pos) < f.radius * f.radius)
            .map(|q| (q.pos, q.yaw))
            .collect()
    });
    if mates.is_empty() {
        return;
    }
    let n = mates.len() as f32;
    let k = 0.005;
    let mut acc = [0.0f32; 3];
    // まとまる（use_center_of_mass なら重心、ちがえば一番近い仲間へ）
    let center = if f.center {
        let mut c3 = [0.0f32; 3];
        for (p, _) in &mates {
            for i in 0..3 {
                c3[i] += p[i] / n;
            }
        }
        c3
    } else {
        mates.iter().min_by(|a, b| d2(a.0, pos).total_cmp(&d2(b.0, pos))).map(|x| x.0).unwrap_or(pos)
    };
    let dc = d2(center, pos).sqrt();
    if (f.high == 0 || mates.len() < f.high as usize) && dc > f.coh_t.max(f.inner_t) {
        for i in 0..3 {
            acc[i] += (center[i] - pos[i]) / dc * f.coh_w;
        }
    }
    // 離れる
    for (p, _) in &mates {
        let d = d2(*p, pos).sqrt();
        if d < f.sep_t && d > 1e-3 {
            for i in 0..3 {
                acc[i] -= (p[i] - pos[i]) / d * f.sep_w;
            }
        }
    }
    // 同じ向きへ（goal_weight）
    let yaw = mates.iter().map(|x| x.1).sum::<f32>() / n;
    let r = yaw.to_radians();
    acc[0] += -r.sin() * f.goal_w;
    acc[2] += r.cos() * f.goal_w;
    // 水の中では高さを min_height〜max_height の間に（下のブロックから。推測）
    for i in 0..3 {
        m.vel[i] += acc[i] * k;
    }
    let _ = c;
}

/// 見つかる距離の割合: しゃがんだ人は 0.8・透明化した相手（is_hidden_when_invisible を持つ相手だけ。人は minecraft:player の部品）は 0.7 × 防具の割合
pub(super) fn visibility(o: &Snap, players: &[PlayerView]) -> f32 {
    let mut low = 1.0;
    let (invisible, armor, hidden) = match o.id {
        Id::P(p) => match players.iter().find(|q| q.id == p) {
            Some(q) => {
                low = if q.sneaking { 0.8 } else { 1.0 };
                (q.invisible, q.armor, player_hidden())
            }
            None => return 1.0,
        },
        Id::M(_) => (
            o.effects.contains(&crate::game::effects::INVISIBILITY),
            0,
            o.def.is_some_and(|d| d.bpx.as_deref().map_or(d.custom.is_none(), |x| x.parts.hidden_invisible.is_some())),
        ),
    };
    if !invisible || !hidden {
        return low;
    }
    low * 0.7 * (armor as f32 / 4.0).max(0.1)
}

fn player_hidden() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| {
        crate::game::addon::get()
            .and_then(|a| a.entities.iter().find(|e| e.id == "minecraft:player"))
            .map_or(true, |e| e.base.x.parts.hidden_invisible.is_some())
    })
}

fn fire(m: &mut Mob, c: &mut Ctx, t: &Option<Trig>) {
    if let Some(t) = t {
        let mut w = wd!(c);
        custom::fire_trig(m, t, c.rng, &mut w);
    }
}
