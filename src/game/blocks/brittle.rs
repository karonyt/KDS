//! もろい氷（minecraft:brittle_ice。1.26.70 の氷の洞窟のクレバスのふた）。
//!
//! 生き物が上に乗ると、24 tick ごとにひびが 1 段ずつ進み（age 0 → 3）、4 回目で割れて消える（落とす物は無い）。
//! 割れるとき、隣（6 方向）のもろい氷にもひびが 1 段入る。フロストバイトとストレイは割らない。モブは mobgriefing のときだけ。
//!
//! BDS 1.26.70.3 で見たこと（2026-12-09。牛を乗せた）: 1 回目は LevelEvent 2021（割れる前の状態の粒子）→ UpdateBlock age 1 →
//! LevelSoundEvent "crack"。2・3 回目は UpdateBlock と "crack" だけ。4 回目は 2021 が 5 つ（自分と横の 4 つ）と "break"。
//! 間隔は Java 26.4 の BrittleIceBlock（TICK_DELAY 24）から。BDS の間隔は測っていない。

use crate::nethernet::server::ConnId;
use crate::game::entities::Entities;
use crate::game::players::Outbox;
use crate::game::session::{Session, Shared, State};
use crate::proto::packets as pk;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

const DELAY: u64 = 24;

/// age 0〜3 の状態（無ければ None。古い版のデータ）
fn states(shared: &Shared) -> Option<&'static [u32; 4]> {
    static S: OnceLock<Option<[u32; 4]>> = OnceLock::new();
    S.get_or_init(|| {
        let mut a = [0u32; 4];
        let mut n = 0;
        for b in shared.blocks.states.iter().filter(|b| b.name == "minecraft:brittle_ice") {
            let age = b.states.int("age").unwrap_or(0) as usize;
            if age < 4 {
                a[age] = b.network_hash;
                n += 1;
            }
        }
        (n == 4).then_some(a)
    })
    .as_ref()
}

/// 次にひびが進んでよい tick（場所ごと）
fn cooldown() -> &'static Mutex<HashMap<[i32; 3], u64>> {
    static C: OnceLock<Mutex<HashMap<[i32; 3], u64>>> = OnceLock::new();
    C.get_or_init(Default::default)
}

pub fn tick(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, ents: &Entities, now: u64) {
    // 4 tick に 1 回見る（乗ってから割れるまでの間隔は 24 tick のまま）
    if now % 4 != 0 {
        return;
    }
    let Some(st) = states(shared) else { return };
    let Some(w) = shared.world() else { return };
    let get = |p: [i32; 3]| w.block_at(p, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
    // 乗っている場所（足のすぐ下のブロック）。地上の次元だけ
    let mut on: Vec<[i32; 3]> = vec![];
    let below = |pos: [f32; 3]| [pos[0].floor() as i32, (pos[1] - 0.05).floor() as i32, pos[2].floor() as i32];
    for s in sessions.values() {
        if s.state == State::InGame && s.dim == 0 && !s.dead && s.game_mode != 6 {
            on.push(below([s.position[0], s.position[1] - 1.62, s.position[2]]));
        }
    }
    if shared.body.gamerules.bool("mobgriefing") {
        for m in ents.mobs.list.values() {
            let d = m.def();
            // can_stand_on_brittle_ice（行動パック。バニラはフロストバイト・ストレイ）
            if m.dim != 0 || d.vehicle.is_some() || matches!(d.id.as_str(), "minecraft:frostbite" | "minecraft:stray") || d.bpx.as_deref().is_some_and(|x| x.parts.brittle_ice.is_some()) {
                continue;
            }
            on.push(below(m.pos));
        }
    }
    if on.is_empty() {
        return;
    }
    on.sort_unstable();
    on.dedup();
    let mut cd = cooldown().lock().unwrap();
    if cd.len() > 4096 {
        cd.retain(|_, until| *until > now);
    }
    let center = |p: [i32; 3]| [p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5];
    for p in on {
        let cur = get(p);
        let Some(age) = st.iter().position(|h| *h == cur) else { continue };
        if cd.get(&p).is_some_and(|until| *until > now) {
            continue;
        }
        // slightlyMelt: 1 段進める。age 3 なら割れる。割れたら true
        // sound: 隣へ広がったひびは音を鳴らさない（BDS で "crack" は届かなかった）
        let melt = |p: [i32; 3], age: usize, sound: bool, out: &mut Outbox| -> bool {
            if age == 0 || age == 3 {
                out.broadcast(sessions, &pk::level_event(2021, center(p), st[0] as i32), None);
            }
            let next = if age < 3 { st[age + 1] } else { shared.air };
            if w.set_block(p, next, &shared.blocks, shared.air, shared.fallback_block) {
                out.broadcast(sessions, &pk::update_block(p, next), None);
            }
            if sound || age == 3 {
                out.broadcast(sessions, &super::sound(if age < 3 { "crack" } else { "break" }, p, st[0] as i32), None);
            }
            age == 3
        };
        if melt(p, age, true, out) {
            // propagateMelting: 隣のもろい氷も 1 段。割れなかった隣は、次まで 24 tick 待つ
            for d in [[0, -1, 0], [0, 1, 0], [0, 0, -1], [0, 0, 1], [-1, 0, 0], [1, 0, 0]] {
                let n = [p[0] + d[0], p[1] + d[1], p[2] + d[2]];
                let Some(a) = st.iter().position(|h| *h == get(n)) else { continue };
                if !melt(n, a, false, out) {
                    cd.insert(n, now + DELAY);
                }
            }
        }
        cd.insert(p, now + DELAY);
    }
}
