//! ラヴェジャーが葉・作物・草花を壊す（BDS の minecraft:break_blocks。12/8 に BDS 1.26.66 で撮って合わせた・gt-join griefrav）。
//!
//! BDS: 動いている間、体の箱（幅 1.95・高さ 2.2）に入った表のブロックを毎 tick 壊す。ぶつからない小麦も、頭の高さの葉も壊れる。
//! 壊れるたびに LevelEvent 2001（破片と音。data は壊れたブロック）と、道具なしで壊したときの落とし物（葉なら棒・リンゴ・苗木）。
//! mobGriefing が false なら壊さない。
//!
//! 表は ravager.json の breakable_blocks（古い名前）を今の名前へ広げたもの（leaves → *_leaves、red_flower → 花、double_plant → 背の高い草花 など）。

use super::ai::{self, Ctx};
use super::*;

// ---- 噛みつき（minecraft:behavior.delayed_attack: attack_duration 0.75・hit_delay_pct 0.5・reach_multiplier 1.5） ----
// BDS 1.26.70.3（12/24 bp/KaroSn1）: 届く所へ来た tick に印 85（DelayedAttack。look.rs）と attack.strong（足元）。5 tick ほど立ち止まり、
// 7 tick 目に当てて（ActorEvent 4・attack・傷）、また相手へ歩き出す。印は 15 tick で下り、次は前の始めから 31 tick 後（more.rs の melee_cd）。
// 前は溜めが無く、体が触れるほど近づいた tick に当てていた

/// x.st: 噛みつきの途中（x.until = 始めた時）
const BITE: u8 = 1;
const BITE_LEN: u64 = 15;
const BITE_HIT: u64 = 7;
const BITE_STOP: u64 = 5;

// ---- 気絶と咆哮（ravager.json の stunned・roaring） ----
// BDS 1.26.70.3（12/25 bp/KaroRm1）: 42 tick め（印 83 は 41 tick）に咆哮。吠えて 9 tick めに、体の箱を 4 広げた中の牛が 10→4、横 1.2・縦 0.4 の速さで飛ぶ
// （3 離れた牛も 4.1 離れた牛も同じ速さ）。ピリジャーは傷なしで飛び、仲間のラヴェジャーは何も受けない。
// 傷の種類は 11（entity_explosion）。気絶に音は無く、当たる時に LevelEvent 2022
// 噛みつきを盾で防がれると、半分の割合で 2 秒気絶し（minecraft.wiki「Ravager」Stunning: "a 50% chance to become stunned and unable to move
// or attack for 2 seconds"）、そのあと 1 秒吠える。

/// x.st: 気絶・咆哮の途中（x.until = 始めた時）
const STUN: u8 = 2;
const ROAR: u8 = 3;
/// 咆哮が当たったあと（1 回だけ当てる。間引かれている・人が離れて止まっているモブは age が進まないので、時刻だけでは決めない）
const ROARED: u8 = 4;
const STUN_LEN: u64 = 42;
const ROAR_HIT: u64 = 9;
const ROAR_LEN: u64 = 20;
const ROAR_R: f32 = 4.0;
const F_STUNNED: u32 = 83;
const F_ROARING: u32 = 84;

/// 気絶させる
pub(super) fn stun(m: &mut Mob) {
    if m.dead.is_some() || matches!(m.ai.x.st, STUN | ROAR | ROARED) {
        return;
    }
    m.ai.x.st = STUN;
    m.ai.x.until = m.age;
    newmob::set_flag(m, F_STUNNED, true);
}

/// 噛みつきを盾で防がれた（mod.rs の Action::Melee）
pub(super) fn blocked(m: &mut Mobs, rid: u64, rng: &mut Rng) {
    if let Some(x) = m.list.get_mut(&rid).filter(|x| x.def().id == "minecraft:ravager") {
        if rng.below(2) == 0 {
            stun(x);
        }
    }
}

/// 気絶か咆哮の途中
pub(super) fn reeling(m: &Mob) -> bool {
    matches!(m.ai.x.st, STUN | ROAR | ROARED) && m.def().id == "minecraft:ravager"
}

/// 気絶しているか吠えている（ai::think の頭から）。その間は動かない
pub(super) fn dazed(m: &mut Mob) -> bool {
    if !reeling(m) {
        return false;
    }
    m.ai.goal = None;
    m.ai.path.clear();
    m.ai.look_at = None;
    true
}

/// 次の段（まだなら None）。t = 気絶・咆哮を始めてからの tick
fn next_stage(st: u8, t: u64) -> Option<u8> {
    match st {
        STUN if t >= STUN_LEN => Some(ROAR),
        ROAR if t >= ROAR_HIT => Some(ROARED),
        ROARED if t >= ROAR_LEN => Some(0),
        _ => None,
    }
}

/// 気絶と咆哮を進める（tick から毎 tick）
fn roars(m: &mut Mobs, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng) {
    let mut hits = vec![];
    for x in m.list.values_mut().filter(|x| matches!(x.ai.x.st, STUN | ROAR | ROARED) && x.dead.is_none() && x.def().id == "minecraft:ravager") {
        let Some(next) = next_stage(x.ai.x.st, x.age.saturating_sub(x.ai.x.until)) else { continue };
        x.ai.x.st = next;
        if next == ROAR {
            x.ai.x.until = x.age;
            newmob::set_flag(x, F_STUNNED, false);
            newmob::set_flag(x, F_ROARING, true);
            send_to(out, &x.viewers, &said(x, "roar", x.pos));
        } else if next == ROARED {
            // 土ぼこりの輪（体の真ん中に出る）
            send_to(out, &x.viewers, &pk::level_event(2022, [x.pos[0], x.pos[1] + x.size().1 / 2.0, x.pos[2]], 0));
            hits.push((x.rid, x.dim, x.pos, x.size()));
        } else {
            newmob::set_flag(x, F_ROARING, false);
        }
    }
    let difficulty = shared.body.difficulty();
    for (rid, dim, at, size) in hits {
        let _d = crate::game::dim::enter(dim);
        let near = |p: [f32; 3], sz: (f32, f32)| roar_reaches(at, size, p, sz);
        let targets: Vec<u64> = m.list.values().filter(|x| x.rid != rid && x.dim == dim && x.dead.is_none() && x.stand.is_none() && x.hang.is_none() && x.def().vehicle.is_none() && x.def().id != "minecraft:ravager" && near(x.pos, x.size())).map(|x| x.rid).collect();
        for t in targets {
            if !m.list.get(&t).is_some_and(|x| x.def().families.iter().any(|f| f == "illager")) {
                mobfight::strike(m, rid, t, ROAR_DMG, "entity_explosion", difficulty, out, rng);
            }
            if let Some(x) = m.list.get_mut(&t).filter(|x| x.dead.is_none()) {
                let k = (1.0 - more2::kb_resist(x).unwrap_or(x.def().kb_resist)).max(0.0);
                x.vel = roar_push(at, x.pos, k);
                x.ai.stun = 10;
            }
        }
        let who: Vec<ConnId> = sessions.iter().filter(|(_, s)| s.state == State::InGame && s.dim == dim && !s.dead && matches!(s.game_mode, 0 | 2) && near([s.position[0], s.position[1] - 1.62, s.position[2]], (0.6, 1.8))).map(|(i, _)| *i).collect();
        for id in who {
            let Some(mb) = m.list.get(&rid) else { break };
            let Some(s) = sessions.get_mut(&id) else { continue };
            // 盾で防ぐと傷は無いが、飛ばされる（BDS 1.26.70.3 12/25 bp/KaroRm3: 4 回とも盾の音・傷なし・横 1.2 縦 0.4）
            let dmg = difficulty_scale(ROAR_DMG, difficulty);
            let blocked = crate::game::survival::try_block(s, shared, at, dmg, false);
            let dealt = if blocked {
                0.0
            } else {
                if crate::script::active() {
                    crate::script::events::mob_melee(mb, s);
                }
                let src = crate::game::survival::Source { key: "death.attack.mob", armour: true, resistance: true, fire: false, attacker: Some("%entity.ravager.name".into()) };
                lend(m, ents, || crate::game::survival::hurt(s, shared, dmg, src))
            };
            if (blocked || dealt > 0.0) && !s.dead {
                let v = roar_push(at, [s.position[0], s.position[1] - 1.62, s.position[2]], 1.0 - crate::game::combat::kb_resist(s, shared));
                let p = pk::set_actor_motion(s.runtime_id, v, 0);
                out.broadcast(sessions, &p, None);
            }
        }
    }
}

const ROAR_DMG: f32 = 6.0;

/// 咆哮が届くか: 体の箱（幅・高さ）を 4 広げた中に、相手の箱が入っている
fn roar_reaches(at: [f32; 3], size: (f32, f32), to: [f32; 3], other: (f32, f32)) -> bool {
    let w = ROAR_R + (size.0 + other.0) / 2.0;
    (to[0] - at[0]).abs() < w && (to[2] - at[2]).abs() < w && to[1] < at[1] + size.1 + ROAR_R && to[1] + other.1 > at[1] - ROAR_R
}

/// 咆哮で飛ぶ速さ
fn roar_push(from: [f32; 3], to: [f32; 3], k: f32) -> [f32; 3] {
    let (x, z) = (to[0] - from[0], to[2] - from[2]);
    let l = x.hypot(z).max(0.001);
    [x / l * 1.2 * k, 0.4 * k, z / l * 1.2 * k]
}

/// 噛みつきの途中か（印 85）
pub(super) fn biting(m: &Mob) -> bool {
    m.ai.x.st == BITE && m.age < m.ai.x.until + BITE_LEN
}

/// 狙っている相手がいる間（ai::think から、毎 tick）
pub(super) fn fight(m: &mut Mob, c: &mut Ctx, p: &PlayerView) {
    let d = m.def();
    m.ai.look_at = Some(p.eye);
    // 届く所: 足元どうしの距離の 2 乗 ≤ (幅 × 1.5)² + 相手の幅（reach_multiplier の式）。人には 3.03（BDS は 2.83 で始めた）
    let near = ai::dist2(m.pos, p.feet) <= (d.width * 1.5).powi(2) + p.half * 2.0;
    if biting(m) {
        let t = m.age - m.ai.x.until;
        if t == BITE_HIT && near {
            c.actions.push(Action::Melee { mob: m.rid, target: p.id, dmg: d.attack });
        }
        if t < BITE_STOP {
            m.ai.goal = None;
            m.ai.path.clear();
            return;
        }
    } else if near && m.ai.attack_cd == 0 && d.attack > 0.0 && ai::sees(c, m.eye(), p.eye) {
        m.ai.x.st = BITE;
        m.ai.x.until = m.age;
        m.ai.attack_cd = more::melee_cd(m);
        c.actions.push(Action::Noise { mob: m.rid, name: "attack.strong", at: m.pos, named: true });
        m.ai.goal = None;
        m.ai.path.clear();
        return;
    }
    ai::go_to(m, c, p.feet, d.melee_speed);
}

/// 壊せるブロック（短い名前）
pub fn breakable(n: &str) -> bool {
    n.ends_with("_leaves")
        || n == "azalea_leaves_flowered"
        || n.ends_with("_sapling")
        || matches!(
            n,
            "bamboo" | "beetroot" | "brown_mushroom" | "red_mushroom" | "carrots" | "carved_pumpkin" | "lit_pumpkin" | "pumpkin" | "pumpkin_stem" | "melon_block" | "melon_stem"
                | "chorus_flower" | "chorus_plant" | "deadbush" | "potatoes" | "crimson_fungus" | "warped_fungus" | "reeds" | "sugar_cane" | "snow_layer" | "sweet_berry_bush"
                | "turtle_egg" | "vine" | "waterlily" | "wheat" | "dandelion" | "azalea" | "flowering_azalea" | "cave_vines" | "cave_vines_body_with_berries"
                | "cave_vines_head_with_berries" | "small_dripleaf_block" | "big_dripleaf" | "spore_blossom" | "hanging_roots" | "pale_hanging_moss" | "firefly_bush" | "bush"
                // red_flower
                | "poppy" | "blue_orchid" | "allium" | "azure_bluet" | "red_tulip" | "orange_tulip" | "white_tulip" | "pink_tulip" | "oxeye_daisy" | "cornflower" | "lily_of_the_valley"
                // double_plant
                | "sunflower" | "lilac" | "tall_grass" | "large_fern" | "rose_bush" | "peony"
                // tallgrass
                | "short_grass" | "fern"
        )
}

pub fn tick(m: &mut Mobs, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng) {
    roars(m, shared, ents, sessions, out, rng);
    let ravs: Vec<(i32, [f32; 3], f32, f32, u64)> = m
        .list
        .values()
        .filter(|x| x.dead.is_none() && x.def().id == "minecraft:ravager")
        .map(|x| (x.dim, x.pos, x.def().width, x.def().height, x.rid))
        .collect();
    if ravs.is_empty() || !shared.body.gamerules.bool("mobgriefing") {
        return;
    }
    for (dim, pos, w, h, rav) in ravs {
        let _d = crate::game::dim::enter(dim);
        let Some(world) = shared.world() else { continue };
        let r = w / 2.0;
        let (x0, x1) = ((pos[0] - r).floor() as i32, (pos[0] + r).floor() as i32);
        let (z0, z1) = ((pos[2] - r).floor() as i32, (pos[2] + r).floor() as i32);
        let (y0, y1) = (pos[1].floor() as i32, (pos[1] + h).floor() as i32);
        let mut broke = vec![];
        for x in x0..=x1 {
            for z in z0..=z1 {
                for y in y0..=y1 {
                    let p = [x, y, z];
                    let Some(rid) = world.block_at(p, &shared.blocks, shared.air, shared.fallback_block) else { continue };
                    if rid != shared.air && breakable(crate::game::blocks::state::short(&shared.blocks, rid)) {
                        broke.push((p, rid));
                    }
                }
            }
        }
        // karo.blockChange（Mob）: 止められた所は壊さない
        let mut kb_after = vec![];
        if crate::script::kevents_blocks::on(crate::script::kevents_blocks::MOB) {
            let src = m.list.get(&rav).map(crate::script::kevents_blocks::mob_src).unwrap_or_default();
            let mut l: Vec<([i32; 3], u32, u32)> = broke.iter().map(|&(p, r)| (p, r, shared.air)).collect();
            kb_after = crate::script::kevents_blocks::filter_list(shared, dim, &mut l, crate::script::kevents_blocks::MOB, &|| src.clone());
            broke = l.into_iter().map(|(p, r, _)| (p, r)).collect();
        }
        if broke.is_empty() {
            continue;
        }
        let list: Vec<([i32; 3], u32)> = broke.iter().map(|&(p, _)| (p, shared.air)).collect();
        crate::game::dimension::put_blocks(sessions, shared, dim, &list, out);
        crate::script::kevents_blocks::post_all(kb_after);
        for (p, rid) in broke {
            let c = [p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5];
            out.broadcast(sessions, &pk::level_event(2001, c, rid as i32), None);
            // BDS は 1 個ずつ別の物として落とす（種 3 個なら x1 が 3 つ。12/8 gt-join griefrav）
            for st in crate::game::blocks::natural_drops(shared, rid, rng) {
                for _ in 0..st.count.max(1) {
                    ents.spawn_item(shared, sessions, out, crate::game::items::Stack { count: 1, ..st.clone() }, c, [0.0, 0.1, 0.0], 10);
                }
            }
            if dbg() {
                eprintln!("ラヴェジャーが壊した {p:?}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roar_hits_once() {
        // age が 3 tick ずつ止まっても、当たるのは 1 回
        let (mut st, mut since, mut hits) = (STUN, 0u64, 0);
        for now in (0..200u64).map(|k| k / 4) {
            for age in [now * 2, now * 2] {
                if let Some(n) = next_stage(st, age - since) {
                    st = n;
                    if n == ROAR {
                        since = age;
                    }
                    hits += (n == ROARED) as i32;
                }
            }
        }
        assert_eq!((st, hits), (0, 1));
    }

    #[test]
    fn roar_pushes_away() {
        let v = roar_push([0.0, 64.0, 0.0], [2.0, 64.0, 0.0], 1.0);
        assert_eq!(v, [1.2, 0.4, 0.0]);
        // 本家で届いた牛・ピリジャーと、届かなかった牛
        let (rav, cow) = ((1.95, 2.2), (0.9, 1.3));
        assert!(roar_reaches([0.17, 0.0, 0.22], rav, [0.0, 0.0, 4.3], cow));
        assert!(roar_reaches([0.17, 0.0, 0.22], rav, [-4.32, 0.0, -1.13], (0.6, 1.9)));
        assert!(!roar_reaches([0.17, 0.0, 0.22], rav, [0.45, 0.0, -5.5], cow));
        assert_eq!(roar_push([0.0; 3], [1.0, 0.0, 1.0], 0.0), [0.0; 3]);
    }
}
