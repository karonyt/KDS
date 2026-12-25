//! 畑・カメの卵・作物への、モブと人の足もとの動き。
//!
//! BDS 1.26.70.3 で測った（12/24: bp/KaroMb1・KaroMb2・KaroZe1）。前の KDS は、人が畑に落ちたときだけだった。
//! - 耕地: 落ちて着くと「落ちた高さ − 0.5」の確率で土になる（高さは、着いた tick に動いた分を入れない）。人と、体の大きいモブだけ。
//!   牛・村人・ゾンビは高さ 1 で 3 割・1.5 で 7 割・2 で 9 割・3 で全部。ニワトリ・ウサギ・落とした物は 5 からでも変えない（Java の
//!   FarmBlock.fallOn の「幅² × 高さが 0.512 より大きい」と同じ分け方）。モブは mobgriefing が false なら変えない（人は変える）
//! - カメの卵: 乗っている間 1 tick に 1/100、落ちて着いたときに 1/3 で 1 つ割れる。ゾンビの仲間は落ちても割らない（乗っていれば割れる）。
//!   割るのは、耕地と同じく体の大きいモブだけ（85 種を 4 匹ずつ: ネコ・ウサギ・ニワトリ・洞窟グモ・スノーゴーレムなど小さい物は 10 秒乗せても 0。
//!   カメも 0）。モブは mobgriefing が false なら割らない（人は割る）
//! - 人の足もとは session.rs（Event::Trample・Event::Egg）→ players.rs。見込みはここと同じ
//! - ゾンビの仲間（ゾンビ・ハスク・ドラウンド・ゾンビ村人・ゾンビピグリン・フロストバイト）は、相手がいない間、10 マス・上下 2 の中の卵を
//!   踏みに行く（stomp_turtle_egg。出てから歩き出すまで平均 179 tick。着くと上で跳ね、3 秒で残りが全部なくなる）。mobgriefing が false なら行かない
//! - ハチ: 蜜を持っている間、1 tick に 3% で、いるマスか 1 つ下の作物を 1 段育てる。10 回まで（bee.json の grows_crop: charges 10・chance 0.03）。
//!   育つのは小麦・ニンジン・ジャガイモ・ビートルート・スイカとカボチャの茎・ベリー・トーチフラワー・ピッチャー（ネザーウォートは育たない）

use super::newmob::{Act, Special};
use super::*;
use crate::game::blocks::state::{self, V};
use crate::script::kevents_blocks as kb;

type P = [i32; 3];

/// 耕地を土にする・卵を割る体の大きさ（幅² × 高さ）
const TRAMPLE_SIZE: f32 = 0.512;
/// 乗っている間に卵が割れる見込み（1 tick に 1/これ）と、落ちたとき
pub const EGG_STEP: u64 = 100;
pub const EGG_FALL: u64 = 3;
/// ゾンビの仲間が卵を探す見込み（1 tick に 1/これ）・見る間隔・着いたとみなす近さ・着いてからつぶし終わるまで
const STOMP_FIND: u64 = 175;
const STOMP_EVERY: u64 = 20;
pub(super) const STOMP_NEAR: f32 = 1.14;
pub(super) const STOMP_TICKS: u64 = 57;
/// ハチが蜜 1 回で育てる数と、1 tick の見込み
const BEE_CHARGES: u8 = 10;
const BEE_CHANCE: f32 = 0.03;

/// 踏み荒らす大きさか
fn heavy(m: &Mob) -> bool {
    let (w, h) = m.size();
    w * w * h > TRAMPLE_SIZE
}

/// 足の下のブロックへの効き目（mod.rs の毎 tick）。`fall` はこの tick に着いたときの落ちた高さ（着いた tick の分は入れない）
pub(super) fn step(m: &Mob, t: &mut Terrain, sh: &Shared, fall: f32, rng: &mut Rng) -> Option<Act> {
    let d = m.def();
    if !m.on_ground || m.dead.is_some() || matches!(d.brain, Brain::Vehicle | Brain::Stand | Brain::Hang) || matches!(d.id.as_str(), "minecraft:xp_orb") {
        return None;
    }
    let landed = fall > 0.5;
    let stood = rng.next() % EGG_STEP == 0;
    if !landed && !stood {
        return None;
    }
    let at = [m.pos[0].floor() as i32, (m.pos[1] - 0.2).floor() as i32, m.pos[2].floor() as i32];
    let b = t.block(sh, at);
    match state::name(&sh.blocks, b) {
        "minecraft:farmland" if landed => (heavy(m) && rng.f32() < fall - 0.5).then_some(Act::Trample(at)),
        "minecraft:turtle_egg" if heavy(m) && d.id != "minecraft:turtle" => (stood || !more::zombie_family(&d.id) && rng.next() % EGG_FALL == 0).then_some(Act::Egg(at)),
        _ => None,
    }
}

/// モブが 1 マス変える（スクリプトの karo.blockChange の Mob。止められたら変えない）
fn change(m: &Mobs, mob: u64, p: P, to: u32, sh: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox) -> bool {
    let (Some(w), Some(mb)) = (sh.world(), m.list.get(&mob)) else { return false };
    let ok = kb::guard(sh, mb.dim, p, to, kb::MOB, &|| kb::mob_src(mb), || w.set_block(p, to, &sh.blocks, sh.air, sh.fallback_block)) == Some(true);
    if ok {
        out.broadcast(sessions, &pk::update_block(p, to), None);
    }
    ok
}

fn block_at(sh: &Shared, p: P) -> u32 {
    sh.world().and_then(|w| w.block_at(p, &sh.blocks, sh.air, sh.fallback_block)).unwrap_or(sh.air)
}

/// モブが畑を踏み荒らす
pub(super) fn trample(m: &Mobs, mob: u64, p: P, sh: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox) {
    if !sh.body.gamerules.bool("mobgriefing") || state::name(&sh.blocks, block_at(sh, p)) != "minecraft:farmland" {
        return;
    }
    if let Some(b) = sh.blocks.default_of("minecraft:dirt") {
        change(m, mob, p, b.network_hash, sh, sessions, out);
    }
}

/// 卵を 1 つ減らしたブロック（最後の 1 つなら空気）。カメの卵でなければ None
pub(crate) fn fewer_eggs(sh: &Shared, h: u32) -> Option<u32> {
    if state::name(&sh.blocks, h) != "minecraft:turtle_egg" {
        return None;
    }
    let next = match state::get_s(&sh.blocks, h, "turtle_egg_count") {
        Some("four_egg") => "three_egg",
        Some("three_egg") => "two_egg",
        Some("two_egg") => "one_egg",
        _ => return Some(sh.air),
    };
    Some(state::set(&sh.blocks, h, &[("turtle_egg_count", V::S(next))]))
}

/// 卵が割れる音と欠片
pub(crate) fn egg_fx(p: P, old: u32) -> Vec<u8> {
    pk::level_event(2001, [p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5], old as i32)
}

/// モブが卵を割る（all = ゾンビの仲間が踏み終えた: 残り全部）
pub(super) fn crack(m: &Mobs, mob: u64, p: P, all: bool, sh: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox) {
    if !sh.body.gamerules.bool("mobgriefing") {
        return;
    }
    let old = block_at(sh, p);
    let Some(next) = fewer_eggs(sh, old) else { return };
    if change(m, mob, p, if all { sh.air } else { next }, sh, sessions, out) {
        out.broadcast(sessions, &egg_fx(p, old), None);
    }
}

/// 相手のいないゾンビの仲間に、近くの卵を選ばせる（newmob.rs から毎 tick）
pub(super) fn stomp_tick(m: &mut Mobs, spots: &super::spots::Spots, sh: &Shared, rng: &mut Rng) {
    if m.tick % STOMP_EVERY != 0 || !sh.body.gamerules.bool("mobgriefing") {
        return;
    }
    let eggs = spots.all(super::spots::Kind::TurtleEgg);
    if eggs.is_empty() {
        return;
    }
    for mb in m.list.values_mut() {
        let idle = mb.dead.is_none() && mb.ai.target.is_none() && mb.ai.x.prey.is_none() && mb.ai.x.egg.is_none() && mb.rider.is_none() && mb.mount.is_none();
        if !idle || !more::zombie_family(&mb.def().id) || rng.next() % STOMP_FIND >= STOMP_EVERY {
            continue;
        }
        let c = [mb.pos[0].floor() as i32, mb.pos[1].floor() as i32, mb.pos[2].floor() as i32];
        let near = eggs.iter().filter(|(d, p)| *d == mb.dim && (p[0] - c[0]).abs() <= 10 && (p[2] - c[2]).abs() <= 10 && (p[1] - c[1]).abs() <= 2);
        mb.ai.x.egg = near.min_by_key(|(_, p)| (0..3).map(|i| (p[i] - c[i]).pow(2)).sum::<i32>()).map(|(_, p)| (*p, 0));
    }
}

/// 選んだ卵へ歩き、着いたら上で跳ねる（ai.rs の相手がいないとき）
pub(super) fn stomp(m: &mut Mob, c: &mut ai::Ctx) {
    let Some((p, since)) = m.ai.x.egg else { return };
    let to = [p[0] as f32 + 0.5, p[1] as f32, p[2] as f32 + 0.5];
    let gone = state::name(&c.sh.blocks, c.t.block(c.sh, p)) != "minecraft:turtle_egg";
    // 30 秒くらいで着けなければあきらめる
    if gone || (since == 0 && c.rng.next() % 600 == 0) {
        m.ai.x.egg = None;
        m.ai.goal = None;
        m.ai.path.clear();
        return;
    }
    let d = ((m.pos[0] - to[0]).powi(2) + (m.pos[2] - to[2]).powi(2)).sqrt();
    let level = (m.pos[1] - to[1]).abs() < 1.6;
    if d < 2.0 && level {
        // 卵の上には道の点が無いので、最後はまっすぐ乗る
        m.ai.goal = Some((to, 1.0));
        m.ai.path = vec![p];
        m.ai.path_nocut = vec![false];
        m.ai.path_floor = vec![0.0];
        m.ai.path_goal = Some(path::node_of(to, path::wide_of(body_box(m).0)));
    } else {
        ai::go_to(m, c, to, 1.0);
    }
    if d > 1.6 || !level {
        // 着く前・押されて離れた
        m.ai.x.egg = Some((p, 0));
    } else if since == 0 {
        if d <= STOMP_NEAR {
            m.ai.x.egg = Some((p, m.age.max(1)));
        }
    } else if m.age >= since + STOMP_TICKS {
        c.actions.push(Action::New { mob: m.rid, act: Act::EggGone(p) });
        m.ai.x.egg = None;
        m.ai.goal = None;
        m.ai.path.clear();
    } else if (m.age - since) % 30 == 10 && m.on_ground {
        m.vel[1] = 0.34;
    }
}

/// 1 段育てたブロック（育ち切った物・育たない物は None）
fn grown(sh: &Shared, h: u32) -> Option<u32> {
    let top = match state::name(&sh.blocks, h).trim_start_matches("minecraft:") {
        "wheat" | "carrots" | "potatoes" | "beetroot" | "pumpkin_stem" | "melon_stem" => 7,
        "sweet_berry_bush" => 3,
        "torchflower_crop" => 1,
        // 上の半分は pollinate で一緒に変える
        "pitcher_crop" if !state::get_b(&sh.blocks, h, "upper_block_bit") => 4,
        _ => return None,
    };
    let g = state::get_i(&sh.blocks, h, "growth")?;
    (g < top).then(|| state::set(&sh.blocks, h, &[("growth", V::I(g + 1))]))
}

/// 蜜を持ったハチ（newmob.rs の mobs_tick から毎 tick）
pub(super) fn pollinate(m: &mut Mobs, rid: u64, sh: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng) {
    let Some(mb) = m.list.get(&rid) else { return };
    if mb.def().special != Special::Bee || !mb.ai.x.flag || mb.ai.x.crops >= BEE_CHARGES || rng.f32() >= BEE_CHANCE {
        return;
    }
    let c = [mb.pos[0].floor() as i32, mb.pos[1].floor() as i32, mb.pos[2].floor() as i32];
    // 自分のマスと 1 つ下だけ（2 つ上を飛んでいるハチは育てなかった。bp/KaroZe1）
    for dy in 0..=1 {
        let p = [c[0], c[1] - dy, c[2]];
        let Some(next) = grown(sh, block_at(sh, p)) else { continue };
        // ピッチャーは 3 段目から 2 マス（上がふさがっていれば育たない）
        let tall = state::name(&sh.blocks, next) == "minecraft:pitcher_crop" && state::get_i(&sh.blocks, next, "growth").is_some_and(|g| g >= 3);
        let up = [p[0], p[1] + 1, p[2]];
        if tall && !matches!(state::name(&sh.blocks, block_at(sh, up)), "minecraft:air" | "minecraft:pitcher_crop") {
            continue;
        }
        if change(m, rid, p, next, sh, sessions, out) {
            if tall {
                change(m, rid, up, state::set(&sh.blocks, next, &[("upper_block_bit", V::B(true))]), sh, sessions, out);
            }
            out.broadcast(sessions, &pk::level_event(2005, [p[0] as f32, p[1] as f32, p[2] as f32], 0), None);
            if let Some(mb) = m.list.get_mut(&rid) {
                mb.ai.x.crops += 1;
                if mb.ai.x.crops >= BEE_CHARGES {
                    return;
                }
            }
        }
    }
}
