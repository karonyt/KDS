//! 村人の暮らし: 仕事場のブロックで職業に就く・仕事場を失う・取引の補充・ゾンビ村人を治す。
//! 値段の計算（需要・治療・村の英雄）は trade.rs。
//!
//! BDS（entities/villager_v2.json）と同じにしたこと:
//! - /summon（minecraft:entity_spawned）は職業 13 種＋ニートから 1 つ。spawn_from_village は無職 90%・ニート 10%。
//!   spawn_farmer（農民系 4 種）・spawn_librarian・spawn_cleric・spawn_armorer・spawn_butcher・become_<職業>・become_unskilled も同じ。
//! - 無職（Variant 0）は近くの、ほかの村人が使っていない仕事場のブロックへ就く（composter → 農民 など。表は JOB_SITES）。
//! - 仕事場が壊れたら手放す。まだ一度も取引していなければ無職に戻る（取引した村人は職業を保ち、同じ仕事場を探す）。
//! - 補充: 仕事場を持つ村人は、働く時間（朝 2000〜夕 9000）に 5 分（6000 tick）ごと、使った取引があれば補充（1 日 2 回まで）。
//!   補充のたびに需要（demand）が変わり、値段が上下する（trade.rs）。
//! - ゾンビ村人: 弱体化の効果がある間に金のリンゴ → 震える（ActorEvent 16）→ 180〜300 秒で村人へ（職業・名前・取引・子供を保ち、持ち物は落とす）。
//!   治した村人は値段が下がる（治した回数。Bedrock は全員に効く）。
//!
//! 軽さ: 20 tick に 1 回、村人とゾンビ村人だけを見る。1 体あたり 100 tick に 1 回。
//! 仕事場を探すのは無職か仕事場の無い村人だけで、spots.rs の POI の一覧（半径 12・高さ ±4）から選ぶ（ワールドは読まない）。

use super::defs::MobDef;
use super::{mob_sound, send_to, Mobs};
use crate::game::entities::Entities;
use crate::game::items::Rng;
use crate::game::players::Outbox;
use crate::game::session::{Session, Shared};
use crate::nethernet::server::ConnId;
use crate::proto::packets as pk;
use std::collections::{HashMap, HashSet};

pub const UNEMPLOYED: i32 = 0;
pub const NITWIT: i32 = 14;

/// 仕事場のブロック → 職業（Variant）
const JOB_SITES: &[(&str, i32)] = &[
    ("composter", 1),
    ("barrel", 2),
    ("loom", 3),
    ("fletching_table", 4),
    ("lectern", 5),
    ("cartography_table", 6),
    ("brewing_stand", 7),
    ("blast_furnace", 8),
    ("lit_blast_furnace", 8),
    ("grindstone", 9),
    ("smithing_table", 10),
    ("smoker", 11),
    ("lit_smoker", 11),
    ("cauldron", 12),
    ("stonecutter_block", 13),
];

/// become_<名前> の名前 → 職業（BP の綴りのまま。sheperd は BDS の綴り）
const BECOME: &[(&str, i32)] = &[
    ("farmer", 1),
    ("fisherman", 2),
    ("sheperd", 3),
    ("shepherd", 3),
    ("fletcher", 4),
    ("librarian", 5),
    ("cartographer", 6),
    ("cleric", 7),
    ("armorer", 8),
    ("weaponsmith", 9),
    ("toolsmith", 10),
    ("butcher", 11),
    ("leatherworker", 12),
    ("mason", 13),
    ("unskilled", UNEMPLOYED),
];

/// 仕事場を探す広さ（Java の AcquirePoi は 48。BDS でも 20 ブロック先の堆肥箱を取った。前は 12 で届かなかった）
const SEARCH_R: i32 = 48;
const SEARCH_DY: i32 = 16;

/// 仕事場のブロックの名前（minecraft: あり・なし）→ 職業
pub fn job_of_block(name: &str) -> Option<i32> {
    let n = name.trim_start_matches("minecraft:");
    JOB_SITES.iter().find(|(b, _)| *b == n).map(|x| x.1)
}

fn is_villager(d: &MobDef) -> bool {
    // 行商人も取引の表（professions）を持つが、仕事場は探さない（仕事場を取って variant が変わり、歩いて行ってしまった）
    !d.professions.is_empty() && d.id != "minecraft:wandering_trader"
}

fn is_zombie_villager(d: &MobDef) -> bool {
    d.id == "minecraft:zombie_villager_v2"
}

/// 湧いたときの職業（Variant）。event は /summon の出来事（読み込みは None）。
pub fn initial_variant(d: &MobDef, event: Option<&str>, rng: &mut Rng) -> i32 {
    let mut pick = |vs: &[i32]| vs[(rng.next() % vs.len() as u64) as usize];
    if is_zombie_villager(d) {
        // ゾンビ村人も職業を持つ（無職・ニート・13 種から 1 つ。spawn_skilled_adult は職業 13 種から）
        if event.is_some_and(|e| e.ends_with("spawn_skilled_adult")) {
            return pick(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13]);
        }
        return pick(&[0, 14, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13]);
    }
    if !is_villager(d) {
        return 0;
    }
    let Some(ev) = event else { return UNEMPLOYED };
    let e = ev.trim_start_matches("minecraft:");
    match e {
        "spawn_from_village" => {
            if rng.next() % 10 == 0 {
                NITWIT
            } else {
                UNEMPLOYED
            }
        }
        "entity_born" | "become_unskilled" => UNEMPLOYED,
        "spawn_farmer" => pick(&[1, 2, 3, 4]),
        "spawn_librarian" => pick(&[5, 6]),
        "spawn_cleric" => 7,
        "spawn_armorer" => pick(&[8, 9, 10]),
        "spawn_butcher" => pick(&[11, 12]),
        _ => {
            if let Some(name) = e.strip_prefix("become_") {
                if let Some((_, v)) = BECOME.iter().find(|(n, _)| *n == name) {
                    return *v;
                }
            }
            // entity_spawned（/summon・スポーンエッグ）: 職業 13 種とニートから
            pick(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, NITWIT])
        }
    }
}

/// 種類（MarkVariant）を持つ村人（村人・ゾンビ村人）
pub fn has_mark(d: &MobDef) -> bool {
    is_villager(d) || is_zombie_villager(d)
}

/// バイオームのタグ → 村人の種類（BDS の villager_v2.json の spawn_from_village・entity_spawned の並び。あとのものが勝つ）
pub fn mark_of_biome(tags: &[String]) -> i32 {
    let has = |t: &str| tags.iter().any(|x| x == t);
    let mut m = 0;
    if has("desert") || has("mesa") {
        m = 1;
    }
    if has("jungle") {
        m = 2;
    }
    if has("savanna") {
        m = 3;
    }
    if (has("cold") && !has("ocean")) || has("frozen") {
        m = 4;
    }
    if has("swamp") || has("mangrove_swamp") {
        m = 5;
    }
    if (has("taiga") || has("extreme_hills")) && !has("cold") {
        m = 6;
    }
    m
}

/// 職業のある村人か（取引できる）
pub fn employed(variant: i32) -> bool {
    variant != UNEMPLOYED && variant != NITWIT
}

/// 触る: ゾンビ村人に金のリンゴ（弱体化の間だけ）。何かしたら true。
pub fn interact(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, target: u64, out: &mut Outbox, rng: &mut Rng) -> bool {
    let Some(s) = sessions.get(&id) else { return false };
    let Some(h) = s.inv.held() else { return false };
    if shared.tables.name(h.id) != "minecraft:golden_apple" {
        return false;
    }
    let Some(m) = ents.mobs.list.get_mut(&target) else { return false };
    if !is_zombie_villager(m.def()) || m.dead.is_some() || m.convert_at > 0 || !m.effects.has(crate::game::effects::WEAKNESS) {
        return false;
    }
    // BDS の transformation の delay: value 100 秒 ＋ range 80〜200 秒 = 180〜300 秒（12/22 までは value を足し忘れて 80〜200 秒だった）
    let secs = std::env::var("KARO_CURE_TICKS").ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or_else(|| rng.range(180, 300) as u64 * 20);
    m.convert_at = m.age + secs.max(1);
    m.persistent = true;
    m.remove_effect(crate::game::effects::WEAKNESS, out);
    m.add_effect(crate::game::effects::STRENGTH, 0, 300 * 20, true, out);
    send_to(out, &m.viewers, &pk::actor_event(target, 16, 0)); // ZombieConverting（震える）
    send_to(out, &m.viewers, &mob_sound("remedy", m.center(), "")); // 体の真ん中・種類は空（BDS 1.26.70.3 12/23・par/OpVc）
    if super::dbg() {
        eprintln!("村人: ゾンビ村人 {target} を治し始めた（{secs} tick）");
    }
    super::life::use_held(sessions, shared, id, None, out);
    true
}

/// 20 tick に 1 回（mod.rs の tick から）。
pub fn tick(m: &mut Mobs, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng) {
    let now = m.tick;
    if now % 20 != 11 {
        return;
    }
    let slot = (now / 20) % 5;
    let due: Vec<u64> = m
        .list
        .values()
        .filter(|x| x.dead.is_none() && ((x.rid % 5) == slot || super::vlife::just_woke(x)) && (is_villager(x.def()) || x.convert_at > 0))
        .map(|x| x.rid)
        .collect();
    if due.is_empty() {
        return;
    }
    // 使われている仕事場（次元ごと。探すときだけ作る）
    let mut claimed: Option<HashSet<(i32, [i32; 3])>> = None;
    let mut moves = 0;
    for rid in due {
        let Some(x) = m.list.get(&rid) else { continue };
        let (dim, convert_at, age, baby, variant, job_site, pos) = (x.dim, x.convert_at, x.age, x.is_baby(), x.variant, x.job_site, x.pos);
        let _dim = crate::game::dim::enter(dim);
        if convert_at > 0 {
            if age >= convert_at {
                let (at, drops) = convert(m, shared, rid, out);
                for st in drops {
                    let v = [(rng.f32() - 0.5) * 0.2, 0.2, (rng.f32() - 0.5) * 0.2];
                    ents.spawn_item(shared, sessions, out, st, at, v, 10);
                }
            }
            continue;
        }
        if baby || variant == NITWIT {
            continue;
        }
        // 仕事場がまだあるか
        if let Some(site) = job_site {
            let h = m.terrain_in(dim).block(shared, site);
            let mut still = shared.blocks.by_hash(h).and_then(|b| job_of_block(&b.name));
            if still != Some(variant) {
                // 覚えを通さずワールドから読み直す。チャンクを読めないときは分からないので外さない（家のベッドと同じ。vlife.rs）
                // （#1610 資源1: 同じチャンクの書見台 20 台を一度に失い、司書 19 人が出来た順に別の書見台を取り直した）
                match shared.world().map(|w| w.block_at(site, &shared.blocks, shared.air, shared.fallback_block)) {
                    Some(None) => continue,
                    Some(Some(h2)) => still = shared.blocks.by_hash(h2).and_then(|b| job_of_block(&b.name)),
                    None => {}
                }
            }
            let x = m.list.get_mut(&rid).unwrap();
            if still != Some(x.variant) {
                x.job_site = None;
                let traded = x.trade.as_ref().is_some_and(|t| t.exp > 0);
                if !traded {
                    // まだ取引していない: 無職に戻る
                    x.variant = UNEMPLOYED;
                    x.trade = None;
                    x.meta_dirty = true;
                    send_to(out, &x.viewers, &pk::actor_event(rid, 22, 0)); // VillagerAngry
                }
                if super::dbg() {
                    eprintln!("村人: {rid} が仕事場 {site:?} を失った（{}）", if traded { "職業はそのまま" } else { "無職へ" });
                }
            }
            // 取引の補充は vlife.rs（仕事の時間に仕事場に着いたら。BDS の behavior.work の on_arrival）
            // 30 秒に 1 回、いまの仕事場へ歩いて行けるか見直す（道探しは 1 回の呼び出しで 3 人まで）
            let x = &m.list[&rid];
            if moves < 3 && (now / 100 + rid / 5) % 6 == 0 && x.variant == variant && x.mount.is_none() && !super::vlife::is_sleeping(x) && !super::vlife::job_reached([pos[0].floor() as i32, (pos[1] + 0.01).floor() as i32, pos[2].floor() as i32], site).0 {
                moves += 1;
                move_to_reachable(m, shared, rid);
            }
            continue;
        }
        // 寝ている村人は仕事場を取らず、起きてすぐ取る（BDS 1.26.70.3: 寝ている横に堆肥箱を置いて 24 秒は無職のまま、起きて 0.6 秒で農民。12/22）
        if super::vlife::is_sleeping(&m.list[&rid]) {
            continue;
        }
        // 仕事場を探す（無職と、まだ取引していない村人はどれでも。取引した村人は同じ職業の物だけ）
        // BDS 1.26.70.3: 出したばかりの武器鍛冶・漁師・革細工師が、書見台を置くと司書になった（12/22）。
        // 前は職業があると同じ職業の物しか探さず、BDS から移した村人・治した村人が転職できなかった
        let traded = m.list[&rid].trade.as_ref().is_some_and(|t| t.exp > 0);
        let want = if variant == UNEMPLOYED || !traded { None } else { Some(variant) };
        let claimed = claimed.get_or_insert_with(|| m.list.values().filter_map(|y| y.job_site.map(|j| (y.dim, j))).collect());
        let Some(_) = pick_site(m, shared, dim, pos, variant, want, claimed) else { continue };
        // BDS 1.26.70.3: 仕事場を取るのは「近い村人」ではなく、仕事場を取れる村人のうち出来た順（rid の小さい方）が先
        // （ブロックを置く・壊すを繰り返しても毎回同じ村人。村人を並べ替えても出来た順のまま）。tools/use-cmp/jobsite-gen.py で比べた
        let mut cands: Vec<(u64, [f32; 3], i32, bool)> = m
            .list
            .values()
            .filter(|y| y.dead.is_none() && y.dim == dim && y.job_site.is_none() && y.convert_at == 0 && is_villager(y.def()) && !y.is_baby() && y.variant != NITWIT && !super::vlife::is_sleeping(y))
            .map(|y| (y.rid, y.pos, y.variant, y.trade.as_ref().is_some_and(|t| t.exp > 0)))
            .collect();
        cands.sort_by_key(|c| c.0);
        let mut win = None;
        for (crid, cpos, cvar, ctraded) in cands {
            let cw = if cvar == UNEMPLOYED || !ctraded { None } else { Some(cvar) };
            if let Some(f) = pick_site(m, shared, dim, cpos, cvar, cw, claimed) {
                win = Some((crid, f));
                break;
            }
        }
        let Some((rid, (site, v))) = win else { continue };
        claimed.insert((dim, site));
        // 歩いて行くのは仕事場の横（真ん中へ行かせると書見台の上・堆肥箱の中に入る。vlife.rs の work_spot）
        let from = m.list.get(&rid).map(|x| x.pos).unwrap_or(pos);
        let spot = super::vlife::work_spot(m.terrain_in(dim), shared, site, from);
        let x = m.list.get_mut(&rid).unwrap();
        x.job_site = Some(site);
        x.persistent = true;
        if x.variant != v {
            x.variant = v;
            x.trade = None;
            x.meta_dirty = true;
        }
        // 仕事場へ顔を向けて歩く
        let to = [site[0] as f32 + 0.5, site[1] as f32, site[2] as f32 + 0.5];
        x.ai.goal = spot.map(|p| (p, 0.6));
        x.ai.look_at = Some(to);
        // 緑のキラキラ（BDS 1.26.70.3 は ActorEvent 23 ではなく、LevelEvent 2009 の data 41 を村人と仕事場に 5 つずつ。vlife.rs の claim_particles）
        super::vlife::claim_particles(out, &x.viewers, x.pos, x.eye(), site, rid ^ now);
        if super::dbg() {
            eprintln!("村人: {rid} が仕事場 {site:?} で職業 {v} に就いた");
        }
    }
}

/// その村人が取る仕事場。未取引でも、いまの職業の物が届く所にあればそちらを先に取る（並べてある村人の職業が入れ替わらないように）
fn pick_site(m: &mut Mobs, shared: &Shared, dim: i32, pos: [f32; 3], variant: i32, want: Option<i32>, claimed: &HashSet<(i32, [i32; 3])>) -> Option<([i32; 3], i32)> {
    if want.is_none() && employed(variant) {
        if let Some(f) = reachable_site(m, shared, dim, pos, Some(variant), claimed) {
            return Some(f);
        }
    }
    reachable_site(m, shared, dim, pos, want, claimed)
}

/// 近い順の仕事場のうち、その村人が歩いてそばまで行ける最初のもの。壁・柵の向こうの仕事場は取らない
/// （12/16 運営「仕事場を置き直すと毎回別の村人が就職する」。別の部屋の村人が 12 ブロック以内なら壁越しに取れていた）
fn reachable_site(m: &mut Mobs, shared: &Shared, dim: i32, pos: [f32; 3], want: Option<i32>, claimed: &HashSet<(i32, [i32; 3])>) -> Option<([i32; 3], i32)> {
    let mut v: Vec<([i32; 3], i32)> = m
        .newworld
        .spots
        .near_f(dim, pos, SEARCH_R as f32 + 0.5, SEARCH_DY as f32 + 0.5, |k| matches!(k, super::spots::Kind::Job(v) if want.is_none_or(|w| w == v)))
        .into_iter()
        .filter(|(p, _)| !claimed.contains(&(dim, *p)))
        .filter_map(|(p, k)| if let super::spots::Kind::Job(v) = k { Some((p, v)) } else { None })
        .collect();
    v.sort_by(|a, b| super::spots::dist2(a.0, pos).total_cmp(&super::spots::dist2(b.0, pos)));
    let start = [pos[0].floor() as i32, (pos[1] + 0.01).floor() as i32, pos[2].floor() as i32];
    v.into_iter().take(4).find(|&(p, _)| can_reach(m, shared, dim, start, p))
}

/// start から歩いて、仕事場 p の隣（横 1 マス・高さ 2 段まで。天井の仕事場も）へ行けるか。
/// 前は「道の終わりから距離 √5 以内」で、壁 1 枚の向こう（横に 2 マス）の隣の部屋の仕事場も取れた。#1545 資源1 の取引所では
/// 司書が 1 部屋ずつずれて隣の書見台を取り、自分の書見台は空いたまま・押し出された司書は仕事場なしで、どちらも補充されなかった（12/23）
fn can_reach(m: &mut Mobs, shared: &Shared, dim: i32, start: [i32; 3], p: [i32; 3]) -> bool {
    let next_to = |c: [i32; 3]| (c[0] - p[0]).abs() <= 1 && (c[2] - p[2]).abs() <= 1 && (c[1] - p[1]).abs() <= 2;
    if next_to(start) {
        return true;
    }
    super::path::find(m.terrain_in(dim), shared, start, p, 2, true, 600).last().is_some_and(|&e| next_to(e))
}

/// 前の版で壁の向こうの仕事場を取ってしまった村人（取引済みも）を、歩いて行ける同じ職業の仕事場へ移す。
/// 移る先は、空いているか、持ち主がそこへ行けない仕事場だけ。無ければ今のまま（一度に手放すと #1610 のように並びが入れ替わる）
fn move_to_reachable(m: &mut Mobs, shared: &Shared, rid: u64) {
    let Some(x) = m.list.get(&rid) else { return };
    let (dim, pos, variant, Some(site)) = (x.dim, x.pos, x.variant, x.job_site) else { return };
    let foot = |p: [f32; 3]| [p[0].floor() as i32, (p[1] + 0.01).floor() as i32, p[2].floor() as i32];
    if can_reach(m, shared, dim, foot(pos), site) {
        return;
    }
    let owners: std::collections::HashMap<[i32; 3], u64> = m.list.values().filter(|y| y.dim == dim).filter_map(|y| y.job_site.map(|j| (j, y.rid))).collect();
    let mut v: Vec<[i32; 3]> = m.newworld.spots.near_f(dim, pos, 16.5, SEARCH_DY as f32 + 0.5, |k| k == super::spots::Kind::Job(variant)).into_iter().map(|x| x.0).filter(|p| *p != site).collect();
    v.sort_by(|a, b| super::spots::dist2(*a, pos).total_cmp(&super::spots::dist2(*b, pos)));
    for p in v.into_iter().take(4) {
        if !can_reach(m, shared, dim, foot(pos), p) {
            continue;
        }
        if let Some(&o) = owners.get(&p) {
            let Some(y) = m.list.get(&o) else { continue };
            // 寝ている・乗っている持ち主は、行けるか分からないので取らない
            if y.dead.is_some() || y.mount.is_some() || super::vlife::is_sleeping(y) {
                continue;
            }
            let op = foot(y.pos);
            if can_reach(m, shared, dim, op, p) {
                continue;
            }
            let give = can_reach(m, shared, dim, op, site).then_some(site);
            if let Some(y) = m.list.get_mut(&o) {
                y.job_site = give;
            }
        }
        if let Some(x) = m.list.get_mut(&rid) {
            x.job_site = Some(p);
        }
        eprintln!("村人: {rid} の仕事場を、行けない {site:?} から行ける {p:?} へ移した");
        return;
    }
}

/// 近くの仕事場を探す（近い順。want があればその職業のものだけ）。spots.rs の一覧から。
fn find_site(spots: &super::spots::Spots, dim: i32, pos: [f32; 3], want: Option<i32>, taken: impl Fn([i32; 3]) -> bool) -> Option<([i32; 3], i32)> {
    spots
        .near_f(dim, pos, SEARCH_R as f32 + 0.5, SEARCH_DY as f32 + 0.5, |k| matches!(k, super::spots::Kind::Job(v) if want.is_none_or(|w| w == v)))
        .into_iter()
        .filter(|(p, _)| !taken(*p))
        .filter_map(|(p, k)| if let super::spots::Kind::Job(v) = k { Some((p, v)) } else { None })
        .min_by(|a, b| super::spots::dist2(a.0, pos).total_cmp(&super::spots::dist2(b.0, pos)))
}

/// 治したとき、そばの村人にも割引（LowTierCuredDiscount -25）が付く範囲（ブロック）。
/// BDS 1.26.70.3: 横に 6・10・14 ブロック先の村人は付き、18・22・26・34・42 ブロック先は付かなかった。14〜18 の間と高さの向きは未確認なので 16 にした
const NEAR_CURE_R: f32 = 16.0;

/// ゾンビ村人 → 村人（職業・名前・向きを保つ。治療の割引: BDS 1.26.70.3 と同じく、治った村人は -25・-20、そばの村人は Low -25）
/// 返り値は落とす物（持っていた物・着ていた防具。transformation の drop_equipment）と、落とす所
fn convert(m: &mut Mobs, shared: &Shared, rid: u64, out: &mut Outbox) -> ([f32; 3], Vec<crate::game::items::Stack>) {
    let Some(z) = m.list.get_mut(&rid) else { return ([0.0; 3], vec![]) };
    let Some(def) = super::tables().find("minecraft:villager_v2") else { return ([0.0; 3], vec![]) };
    let mut drops: Vec<_> = z.equipment.take().into_iter().collect();
    if let Some(g) = z.gear.as_mut() {
        drops.extend(g.armor.iter_mut().filter_map(|a| a.take()));
    }
    let at = z.center();
    let (pos, yaw, variant, name, cure, mark, dim) = (z.pos, z.yaw, z.variant, z.name.clone(), z.cure, z.mark, z.dim);
    // 取引の内容と経験・子供（BDS の transformation の keep_level。12/22 までは消えて、治すと取引が引き直しになっていた）
    let (trade, baby) = (z.trade.clone(), z.baby_ticks);
    let eye = z.eye();
    send_to(out, &z.viewers, &mob_sound("unfect", eye, "minecraft:zombie_villager_v2"));
    m.remove(shared, rid, out);
    let nid = m.spawn_ex(shared, def, pos, yaw, true, None);
    if let Some(v) = m.list.get_mut(&nid) {
        v.variant = variant;
        v.name = name;
        v.cure = [cure[0].min(-super::trade::CURE_CAP[0]), cure[1].min(-super::trade::CURE_CAP[1])];
        v.mark = mark;
        v.dim = dim;
        v.trade = trade;
        v.baby_ticks = baby;
        v.meta_dirty = true;
        v.on_ground = true;
    }
    for (&r, v) in m.list.iter_mut() {
        if r == nid || v.dim != dim || !matches!(v.def().id.as_str(), "minecraft:villager_v2" | "minecraft:villager") {
            continue;
        }
        let d = [v.pos[0] - pos[0], v.pos[1] - pos[1], v.pos[2] - pos[2]];
        if d[0] * d[0] + d[1] * d[1] + d[2] * d[2] <= NEAR_CURE_R * NEAR_CURE_R {
            v.cure[0] = v.cure[0].min(-super::trade::CURE_CAP[0]);
        }
    }
    if super::dbg() {
        eprintln!("村人: ゾンビ村人 {rid} が村人 {nid} に治った（職業 {variant}）");
    }
    (at, drops)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mark_by_biome_tags() {
        let t = |v: &[&str]| mark_of_biome(&v.iter().map(|x| x.to_string()).collect::<Vec<_>>());
        assert_eq!(t(&["plains", "overworld"]), 0);
        assert_eq!(t(&["desert", "overworld"]), 1);
        assert_eq!(t(&["mesa"]), 1);
        assert_eq!(t(&["jungle"]), 2);
        assert_eq!(t(&["savanna"]), 3);
        assert_eq!(t(&["cold", "taiga"]), 4); // 雪のタイガは雪
        assert_eq!(t(&["cold", "ocean"]), 0);
        assert_eq!(t(&["frozen", "ocean"]), 4);
        assert_eq!(t(&["swamp"]), 5);
        assert_eq!(t(&["mangrove_swamp"]), 5);
        assert_eq!(t(&["taiga"]), 6);
        assert_eq!(t(&["extreme_hills"]), 6);
    }

    #[test]
    fn job_blocks() {
        assert_eq!(job_of_block("minecraft:composter"), Some(1));
        assert_eq!(job_of_block("minecraft:lectern"), Some(5));
        assert_eq!(job_of_block("stonecutter_block"), Some(13));
        assert_eq!(job_of_block("minecraft:lit_smoker"), Some(11));
        assert_eq!(job_of_block("minecraft:stone"), None);
    }

    #[test]
    fn employed_variants() {
        assert!(!employed(UNEMPLOYED));
        assert!(!employed(NITWIT));
        assert!(employed(5));
    }
}
