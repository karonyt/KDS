//! 雷雨のスケルトンホースの罠（統合版）。
//!
//! - 出る: 自然の雷が（避雷針でない所に）落ちた時、地域の難しさ × 1%。minecraft.wiki「Skeleton Horse」: イージー 0.75〜1.5%・
//!   ノーマル 1.5〜4%・ハード 2.25〜6.75%。統合版は住んだ時間を持たない（defs::regional）ので、難しさごとに 1 つの値（1.5・3・4.5%）にした。
//!   ピースフルと、モブの自然湧きを止めている鯖（domobspawning）では出さない。
//! - 開く: 10 より近くに人が来る（クリエイティブの人でも開く）（skeleton_horse.json の behavior.skeleton_horse_trap の within_radius）。雷が光り、罠の馬は消えて、
//!   スケルトン（付呪した弓と鉄の兜）の乗った馬が 4 頭、ばらばらの向きへ飛び出す（BDS 1.26.70.3 12/25 bp/KaroJk2）。
//! - 900 秒（duration）で消える。罠の馬は雷で傷まない（lightning_immune）。
//! - 乗り手のいる馬は、乗り手の狙う相手へ、4 まで近づく（behavior.mount_pathing）。乗り手が足を止めて撃つ間
//!   （ai::close_in）は止まる: 本家の馬も 1.0〜1.5 進んで、相手まで 6〜10 残したまま動かなくなった。乗り手がいなくなればふつうの馬で、人が乗れる。
//!
//! 保存: 罠の残り（KaroTrap。tick）と、BDS と同じ definitions の組。BDS の記録の「+minecraft:skeleton_trap」も罠として読む。

use super::*;

pub const ID: &str = "minecraft:skeleton_horse";
const RADIUS: f32 = 10.0;
const DURATION: u64 = 900 * 20;
/// 近づくのをやめる距離と速さ。mount_pathing の speed_multiplier は 1.5 だが、本家の馬は 1 tick に 0.11 しか進まない（12/25
/// bp/KaroJk2 で tick ごとに撮った）。KDS の歩き方（ai::steer）で同じ速さになる倍率にした
const NEAR: f32 = 4.0;
const SPEED: f32 = 1.13;
/// ai.x.st: 罠・開いた（雷で傷まない）
const TRAP: u8 = 1;
const SPRUNG: u8 = 2;

/// 自然の雷 1 つで罠が出る割合
fn chance(difficulty: i32) -> f32 {
    difficulty.clamp(0, 3) as f32 * 0.015
}

/// 自然の雷が落ちたあと（ticking/storm.rs）。at は落ちた所
pub fn after_storm(m: &mut Mobs, shared: &Shared, at: [f32; 3]) {
    if !shared.body.gamerules.bool("domobspawning") {
        return;
    }
    // KARO_TEST_TRAP=1 は試験用（必ず出す）
    static ALWAYS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let p = chance(shared.body.difficulty());
    if p <= 0.0 || m.rng.f32() >= p && !*ALWAYS.get_or_init(|| std::env::var("KARO_TEST_TRAP").is_ok()) {
        return;
    }
    let Some(def) = tables().find(ID) else { return };
    if crate::script::kevents_dmg::spawn_before(def, at, crate::game::dim::current(), "Natural") {
        return;
    }
    let yaw = m.rng.f32() * 360.0;
    m.spawn_ex(shared, def, at, yaw, true, Some("minecraft:set_trap"));
    if dbg() {
        eprintln!("モブ: スケルトンホースの罠を出した");
    }
}

/// 出たときの出来事（spawn_ex の終わり。/summon skeleton_horse ~ ~ ~ ~ ~ minecraft:set_trap も）
pub(super) fn on_spawn(x: &mut Mob, event: &str) {
    match event.trim_start_matches("minecraft:") {
        "set_trap" => {
            x.ai.x.st = TRAP;
            x.ai.x.until = x.age + DURATION;
            // 罠のままの馬は loot・経験値の組（skeleton_horse_adult）を持たない
            x.no_drop = true;
        }
        "spring_trap" => x.ai.x.st = SPRUNG,
        _ => {}
    }
}

/// 雷で傷まないモブか（lightning.rs）: 罠の馬・開いた罠の馬と、その乗り手
pub(super) fn storm_proof(m: &Mobs, x: &Mob) -> bool {
    let of = |x: &Mob| x.def().id == ID && x.ai.x.st != 0;
    of(x) || x.mount.and_then(|v| m.list.get(&v)).is_some_and(of)
}

pub(super) fn save(m: &Mob, c: &mut Compound) {
    if m.def().id != ID || m.ai.x.st == 0 {
        return;
    }
    let mut g = vec![Value::String(format!("+{ID}"))];
    if m.ai.x.st == TRAP {
        c.insert("KaroTrap", Value::Int(m.ai.x.until.saturating_sub(m.age) as i32));
        g.push(Value::String("+minecraft:skeleton_trap".into()));
    } else {
        g.push(Value::String("+minecraft:skeleton_horse_adult".into()));
    }
    g.push(Value::String("+minecraft:lightning_immune".into()));
    c.insert("definitions", Value::List(8, g));
}

pub(super) fn load(m: &mut Mob, c: &Compound) {
    if m.def().id != ID {
        return;
    }
    let has = |n: &str| matches!(c.get("definitions"), Some(Value::List(_, l)) if l.iter().any(|v| matches!(v, Value::String(s) if s == n)));
    if let Some(left) = c.int("KaroTrap").or_else(|| has("+minecraft:skeleton_trap").then_some(DURATION as i64)) {
        on_spawn(m, "set_trap");
        m.ai.x.until = m.age + left.clamp(1, DURATION as i64) as u64;
    } else if has("+minecraft:lightning_immune") {
        m.ai.x.st = SPRUNG;
    }
}

/// mod.rs の tick から（jockey::tick の隣）。骨の馬がいなければ何もしない
pub(super) fn tick(m: &mut Mobs, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, players: &[PlayerView]) {
    // 4 tick に 1 回で足りる
    if m.tick % 4 != 0 {
        return;
    }
    let Some(def) = tables().find(ID) else { return };
    let mut open: Vec<u64> = vec![];
    let mut gone: Vec<u64> = vec![];
    let mut ridden: Vec<u64> = vec![];
    // 見物の人・死んでいる人では開かない
    let near: Vec<&PlayerView> = players.iter().filter(|p| p.targetable || sessions.get(&p.id).is_some_and(|s| s.game_mode == 1 && !s.dead)).collect();
    for x in m.list.values().filter(|x| x.def == def && x.dead.is_none()) {
        if x.ai.x.st == TRAP {
            if near.iter().any(|p| p.dim == x.dim && ai::dist2(p.feet, x.pos) < RADIUS * RADIUS) {
                open.push(x.rid);
            } else if x.age >= x.ai.x.until {
                gone.push(x.rid);
            }
        } else if x.mob_riders > 0 && x.rider.is_none() {
            ridden.push(x.rid);
        }
    }
    for rid in gone {
        m.remove(shared, rid, out);
    }
    for rid in open {
        spring(m, shared, sessions, out, def, rid);
    }
    if ridden.is_empty() {
        return;
    }
    // 乗り手（スケルトン）の狙う相手へ。子供のゾンビの仲間は jockey.rs
    let to: Vec<(u64, [f32; 3], bool)> = m
        .list
        .values()
        .filter(|x| x.ai.jockey == 0 && x.dead.is_none())
        .filter_map(|x| {
            let v = x.mount.filter(|v| ridden.contains(v))?;
            let t = x.ai.target?;
            let at = match mobfight::mob_of(t) {
                Some(r) => m.list.get(&r).filter(|t| t.dead.is_none() && t.dim == x.dim)?.pos,
                None => players.iter().find(|p| p.id == t && p.targetable && p.dim == x.dim)?.feet,
            };
            Some((v, at, x.ai.goal.is_some()))
        })
        .collect();
    for (v, at, walk) in to {
        let Some(x) = m.list.get_mut(&v) else { continue };
        let d = ai::dist2(x.pos, at);
        if !walk || d <= NEAR * NEAR {
            x.ai.goal = None;
            x.ai.path.clear();
            continue;
        }
        let node = path::node_of(at, path::wide_of(body_box(x).0));
        if x.ai.path_goal != Some(node) && x.age >= x.ai.path_at + 10 {
            // 前の行き先への道を捨てる → ai::steer が探し直す（jockey.rs と同じ）
            x.ai.path.clear();
            x.ai.path_nocut.clear();
        }
        x.ai.goal = Some((at, SPEED));
    }
}

/// 罠が開く
fn spring(m: &mut Mobs, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, def: usize, rid: u64) {
    let Some(x) = m.list.get(&rid) else { return };
    let (pos, yaw, dim) = (x.pos, x.yaw, x.dim);
    m.remove(shared, rid, out);
    let _dim = crate::game::dim::enter(dim);
    lightning::flash(m, shared, sessions, out, pos);
    let Some(skel) = tables().find("minecraft:skeleton") else { return };
    let mut rng = std::mem::replace(&mut m.rng, Rng::new());
    // 付呪の強さは Java の SkeletonTrapGoal（5〜22 レベル相当）。本家で出た弓も射撃ダメージ増加 I・耐久力 I の強さだった
    let gear = |id: &str, rng: &mut Rng| {
        let i = shared.tables.by_name(id)?.id;
        let one = Stack { id: i, meta: 0, count: 1, block_rid: 0, nbt: None, stack_id: 0 };
        Some(crate::game::enchant::enchant_with_levels(&shared.tables, &one, 5 + rng.below(18), false, rng))
    };
    for _ in 0..4 {
        let h = m.spawn_ex(shared, def, pos, yaw, true, Some("minecraft:spring_trap"));
        // 飛び出す勢い（Java の triangle(0, 1.1485)。本家で届いた速さは横 0.12〜0.67）
        let mut v = || (rng.f32() - rng.f32()) * 1.1485;
        let (vx, vz) = (v(), v());
        if let Some(x) = m.list.get_mut(&h) {
            x.vel[0] += vx;
            x.vel[2] += vz;
            x.on_ground = true; // 初めから地面でこすれる（しないと本家の倍ほど飛ぶ）
        }
        let Some(r) = jockey::seat_new(m, shared, h, skel, "minecraft:entity_spawned") else { continue };
        let (bow, hat) = (gear("minecraft:bow", &mut rng), gear("minecraft:iron_helmet", &mut rng));
        if let Some(x) = m.list.get_mut(&r) {
            x.persistent = false; // 遠くで消えるのはふつうのスケルトンと同じ（推測）
            x.equipment = bow;
            if x.slot(0).is_none() {
                x.set_slot(0, hat);
            }
        }
        out.broadcast(sessions, &mob_sound("armor.equip_iron", [pos[0], pos[1] + 1.615, pos[2]], "minecraft:skeleton"), None);
        out.broadcast(sessions, &mob_sound("mount", pos, ID), None);
    }
    m.rng = rng;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chance_in_wiki_ranges() {
        assert_eq!(chance(0), 0.0);
        for (d, lo, hi) in [(1, 0.0075, 0.015), (2, 0.015, 0.04), (3, 0.0225, 0.0675)] {
            assert!((lo..=hi).contains(&chance(d)), "{d}");
        }
    }

    #[test]
    fn trap_is_kept() {
        let _ = crate::data::vanilla();
        let sh = Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap());
        let mut m = Mobs::default();
        let def = tables().find(ID).unwrap();
        let rid = m.spawn_ex(&sh, def, [0.5, 100.0, 0.5], 0.0, true, Some("minecraft:set_trap"));
        let x = m.list.get_mut(&rid).unwrap();
        assert!(!x.is_baby() && x.ai.x.st == TRAP && x.no_drop);
        x.age = 5000;
        let mut c = Compound::default();
        save(x, &mut c);
        let r2 = m.spawn_ex(&sh, def, [0.5, 100.0, 0.5], 0.0, true, None);
        let y = m.list.get_mut(&r2).unwrap();
        load(y, &c);
        assert_eq!((y.ai.x.st, y.ai.x.until - y.age), (TRAP, DURATION - 5000));
        // BDS の記録
        let mut b = Compound::default();
        b.insert("definitions", Value::List(8, vec![Value::String("+minecraft:skeleton_trap".into())]));
        let r3 = m.spawn_ex(&sh, def, [0.5, 100.0, 0.5], 0.0, true, None);
        let z = m.list.get_mut(&r3).unwrap();
        load(z, &b);
        assert_eq!(z.ai.x.st, TRAP);
    }
}
