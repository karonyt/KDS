//! 落ちるブロック（砂・砂利・コンクリートパウダー・金床・ドラゴンの卵など）。
//! 本来は落下するエンティティ（falling_block）になるが、それは担当 E のモブの土台ができてから。
//! 今は「下の止まる所まで一気に移す」（fall_instant）。エンティティに置き換えるときは fall_instant だけを差し替える。
//! コンクリートパウダーは水に触れると固まる（dragonfly の ConcretePowder.NeighbourUpdateTick）。

use super::kind::K;
use super::{add, Tk, FACES, UNLOADED};

/// 落ちてきた砂などの受け方で、形からは決まらない物（BDS 1.26.70.3 で全ブロックの上へ砂を落とした。12/22・bp/Tickfa）
enum Rest {
    /// 上に乗る
    Top,
    /// 乗らずにアイテムになる
    Item,
}

fn rest_on(n: &str) -> Option<Rest> {
    match n {
        "bell" | "dried_ghast" | "enchanting_table" | "end_portal_frame" | "farmland" | "grass_path" | "lectern" | "powder_snow" | "stonecutter_block" | "brewing_stand" | "icicle" | "pointed_dripstone" | "sulfur_spike" => Some(Rest::Top),
        "chest" | "trapped_chest" | "ender_chest" | "trip_wire" => Some(Rest::Item),
        _ if n.ends_with("copper_chest") || n.ends_with("_head") || n.ends_with("_skull") => Some(Rest::Item),
        _ => None,
    }
}

/// 通り抜けて落ちる（空気・液体・置き換えられるもの。dragonfly の replaceableWith）
pub(super) fn passable(tk: &mut Tk, p: [i32; 3]) -> bool {
    if p[1] < crate::world::terrain_gen::y_cur().0 {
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

/// 1 tick に落とし始める数・同時に落ちている数の上限（次元ごと）。超えた分は次の tick へ回す。
/// 統合版は 1 チャンク・1 tick に 100 個ほどずつ（記録に残った予約の遅れから）。落ちている間は毎 tick 位置を送るので、
/// 大きい崩れで人の回線と画面が詰まらないように、全体で抑える
const CAP: usize = 100;
const IN_AIR: usize = 1500;

pub(super) fn full(tk: &Tk) -> bool {
    tk.q.falls.begun >= CAP || tk.ents.mobs.falling.len() >= IN_AIR
}

/// 変わる前がピストンの途中の物だったか
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Old {
    Moving,
    Arm,
}

impl Old {
    pub(super) fn of(n: &str) -> Option<Old> {
        match n {
            "moving_block" => Some(Old::Moving),
            "piston_arm_collision" | "sticky_piston_arm_collision" => Some(Old::Arm),
            _ => None,
        }
    }
}

/// 隣が変わった砂などが落ち始めるまでの tick（BDS 1.26.70.3・12/25 bp/KaroFb1・KaroFb2。0 はその場で）。
/// - 宙に置かれた物は 1・ピストンで宙へ押し出された物は、着いてから 2
/// - 下のブロックがピストンで横へ引かれた時は 3。その間に次の床が来れば落ちない。下へ引かれた・下の頭が縮んだ時は 1
/// - 下が壊れた・消えただけなら、その場で落ちる
pub(super) fn wait(tk: &mut Tk, q: [i32; 3], changed: [i32; 3], old: Option<Old>) -> u64 {
    if q == changed {
        return if old == Some(Old::Moving) { 2 } else { 1 };
    }
    let below = add(q, [0, -1, 0]);
    if changed != below {
        return 0;
    }
    let mut moving = |f: [i32; 3]| {
        let r = tk.get(add(below, f));
        r != tk.air() && r != UNLOADED && crate::game::blocks::state::short(&tk.sh.blocks, r) == "moving_block"
    };
    if super::HORIZ.iter().any(|f| moving(*f)) {
        3
    } else if old == Some(Old::Arm) || moving([0, -1, 0]) {
        1
    } else {
        0
    }
}

/// 下が空いていれば落とす。人の近くでないチャンクでは、近くに来るまで待つ（Queue::falls）。落ちる・待つなら true
pub fn neighbour(tk: &mut Tk, p: [i32; 3], rid: u32) -> bool {
    if !passable(tk, add(p, [0, -1, 0])) {
        return false;
    }
    if !tk.ticks(p) {
        tk.q.fall_later(p, rid);
    } else if tk.fall_wait > 0 {
        tk.q.schedule(p, rid, tk.now, tk.fall_wait);
    } else if full(tk) {
        tk.q.fall_next(p, rid);
    } else {
        tk.q.falls.begun += 1;
        start(tk, p, rid);
    }
    true
}

/// 待っていた物の番が来た（まだ同じブロックなら、もう一度見る）
pub(super) fn again(tk: &mut Tk, p: [i32; 3], rid: u32) {
    if !tk.ticks(p) {
        tk.q.fall_later(p, rid);
        return;
    }
    if tk.get(p) != rid {
        return;
    }
    match tk.info(rid).k {
        K::Powder(c) => {
            powder(tk, p, rid, c);
        }
        K::Snow if snow_stays(tk, p, rid) => {}
        _ => {
            neighbour(tk, p, rid);
        }
    }
}

/// 雪の層がそこに載っていられるか
pub(super) fn snow_stays(tk: &Tk, p: [i32; 3], rid: u32) -> bool {
    crate::game::blocks::place::Ctx::new(tk.sh).is_some_and(|c| crate::game::blocks::place::can_stay(&c, p, rid))
}

/// コンクリートパウダー: 水に触れていれば固まる。固まる・落ちる・待つなら true
pub fn powder(tk: &mut Tk, p: [i32; 3], rid: u32, concrete: u32) -> bool {
    for f in FACES {
        if let Some((r, _)) = tk.liquid(add(p, f)) {
            if matches!(tk.info(r).k, K::Liquid { t: super::kind::Liq::Water, .. }) {
                return tk.set(p, concrete);
            }
        }
    }
    neighbour(tk, p, rid)
}

/// 落とし始める: ブロックを消して、落ちるエンティティ（mobs/falling.rs）にする。金床は当たると痛い（1 ブロック 2・上限 40）。
pub(super) fn start(tk: &mut Tk, p: [i32; 3], rid: u32) {
    if !tk.set(p, tk.air()) {
        return;
    }
    let n = crate::game::blocks::state::short(&tk.sh.blocks, rid);
    let hurt = n.ends_with("anvil").then_some(crate::game::mobs::falling::Hurt::ANVIL);
    crate::game::mobs::falling::spawn(&mut tk.ents.mobs, tk.sh, &*tk.sessions, tk.out, p, rid, hurt, false);
}

/// 着いた落ちるブロックを置く（毎 tick。今の次元の分）。置けない所（固いブロック・たいまつ・ハーフの上など）ではアイテムになる。
/// 鍾乳石・つららは置かれず、かけら（2021）・音（1064）とアイテム。
pub fn land_all(tk: &mut Tk) {
    if tk.ents.mobs.falling_landed.is_empty() {
        return;
    }
    let dim = crate::game::dim::current();
    let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut tk.ents.mobs.falling_landed).into_iter().partition(|l| l.dim == dim);
    tk.ents.mobs.falling_landed = rest;
    for l in mine {
        let (mut to, rid) = (l.cell, l.block);
        let item = tk.sh.tables.pick_item(rid, &tk.sh.blocks);
        if l.speleothem {
            tk.level_event(2021, to, rid as i32);
            tk.level_event(1064, to, rid as i32);
            // 落ちるブロックはエンティティなので doentitydrops（12/22 BDS）
            if let Some(st) = item.filter(|_| tk.sh.body.gamerules.bool("doentitydrops")) {
                tk.drop_item(to, st);
            }
            continue;
        }
        // 怪しい砂・砂利は、着くと壊れて何も残らない（BDS 1.26.70.3 12/22。前はそのまま置いていた）
        if matches!(crate::game::blocks::state::short(&tk.sh.blocks, rid), "suspicious_sand" | "suspicious_gravel") {
            tk.level_event(2001, to, rid as i32);
            continue;
        }
        let here = tk.get(to);
        // 雪の層: 雪の上なら段を足す・空気以外（ハーフ・たいまつ・水など）では消える（BDS 1.26.70.3 12/22・bp/Tickmx: 3 段の雪に 4 段が落ちて 7 段）
        if tk.info(rid).k == K::Snow && here != tk.air() {
            use crate::game::blocks::state::{self, V};
            if tk.info(here).k == K::Snow {
                let h = |r| state::get_i(&tk.sh.blocks, r, "height").unwrap_or(0) + 1;
                let sum = h(here) + h(rid);
                tk.set(to, state::set(&tk.sh.blocks, here, &[("height", V::I(sum.min(8) - 1))]));
                let up = add(to, [0, 1, 0]);
                if sum > 8 && tk.get(up) == tk.air() {
                    tk.set(up, state::set(&tk.sh.blocks, here, &[("height", V::I(sum - 9))]));
                }
            }
            continue;
        }
        let below = tk.get(add(to, [0, -1, 0]));
        let blocks = &tk.sh.blocks;
        let (hn, bn) = (crate::game::blocks::state::short(blocks, here), crate::game::blocks::state::short(blocks, below));
        let mut item_only = false;
        if here != UNLOADED && here != tk.air() {
            match rest_on(hn) {
                Some(Rest::Top) => to = add(to, [0, 1, 0]),
                Some(Rest::Item) => item_only = true,
                // 1 段だけの雪は置き換わる
                None if hn == "snow_layer" && crate::game::blocks::state::get_i(blocks, here, "height") == Some(0) => {
                    tk.set(to, tk.air());
                }
                // 2 段からの雪の上ではアイテムになる
                None if hn == "snow_layer" => item_only = true,
                None => {}
            }
        } else if below != UNLOADED && (matches!(rest_on(bn), Some(Rest::Item)) || (bn == "snow_layer" && tk.info(rid).k != K::Snow)) {
            // 頭・チェストのような低い物の上
            item_only = true;
        }
        let cur = tk.get(to);
        if cur == UNLOADED {
            continue;
        }
        if item_only || !passable(tk, to) {
            // 落ちるブロックはエンティティなので doentitydrops（12/22 BDS）
            if let Some(st) = item.filter(|_| tk.sh.body.gamerules.bool("doentitydrops")) {
                tk.drop_item(to, st);
            }
            continue;
        }
        // コンクリートパウダーは水の中に着くと固まる（Java の ConcretePowderBlock.onLand）
        let in_water = tk.liquid(to).is_some_and(|(r, _)| matches!(tk.info(r).k, K::Liquid { t: super::kind::Liq::Water, .. }));
        let rid = match tk.info(rid).k {
            K::Powder(c) if in_water => c,
            _ => rid,
        };
        if cur != tk.air() && tk.k.liq(cur).is_none() {
            // 草などは消える（落とし物は出さない）
            tk.set(to, tk.air());
        }
        // 液体は置き換える（2 層目に残らないように）
        if tk.layers(to).1 != tk.air() {
            tk.set_l(to, 1, tk.air());
        }
        // 金床: 落ちた高さ n（切り上げ − 1）が 1 以上なら 5% + n × 5% で 1 段階傷む。いちばん傷んだ物は壊れて消える
        // （Java の FallingBlockEntity.causeFallDamage。BDS 1.26.70.3 で 30 ブロック落とすと 8 個とも 1 段階傷んだ）。
        // 着地の音は LevelEvent 1022（位置はブロックの角。BDS で見た）・壊れたときは 1020。
        let n = crate::game::blocks::state::short(&tk.sh.blocks, rid);
        let mut rid = rid;
        if n.ends_with("anvil") {
            let at = [to[0] as f32, to[1] as f32, to[2] as f32];
            if l.fell > 0 && tk.rng.f32() < 0.05 + l.fell as f32 * 0.05 {
                let next = match n {
                    "anvil" => Some("minecraft:chipped_anvil"),
                    "chipped_anvil" => Some("minecraft:damaged_anvil"),
                    _ => None,
                };
                let dir = crate::game::blocks::state::get_s(&tk.sh.blocks, rid, "minecraft:cardinal_direction").map(str::to_string);
                match next.and_then(|x| tk.sh.blocks.default_of(x).map(|s| s.network_hash)) {
                    Some(nr) => {
                        rid = match dir {
                            Some(d) => crate::game::blocks::state::set(&tk.sh.blocks, nr, &[("minecraft:cardinal_direction", crate::game::blocks::state::V::S(match d.as_str() { "north" => "north", "east" => "east", "west" => "west", _ => "south" }))]),
                            None => nr,
                        };
                    }
                    None => {
                        tk.send_near(to, crate::proto::packets::level_event(1020, at, 0));
                        continue;
                    }
                }
            }
            tk.set(to, rid);
            tk.send_near(to, crate::proto::packets::level_event(1022, at, 0));
            continue;
        }
        tk.set(to, rid);
    }
}
