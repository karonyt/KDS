//! 残りのモブの続き（12/8 区切り 4。more.rs から呼ばれる）。
//!
//! - 行商人の自然湧き: 24000 tick ごとに 25%→50%→75%（外れるたびに上がる・当たれば 25% へ）、当たったら
//!   ランダムな人を選び 10% で、その人から ±48 の地上（水でない・立てる所）を 10 回探して湧かせる（ラマ 2 頭つき）。
//!   BDS では長い時間を測れないので minecraft.wiki の値（統合版と Java で共通とされている）。鐘のそばに湧く分は入れていない。
//! - 硫黄キューブ: 中（variant 2）は archetype の付いたブロック（BDS の item tag をスクリプトで書き出した
//!   data/vanilla/1.26.66/sulfur_archetypes.json・337 品）を手渡し/拾うと取り込み（手に持つ・音 absorb_block・
//!   sulfur_cube_archetype を 1〜12）、AI が止まり、弾み・滑り・ノックバックの効き・蹴られやすさが archetype の値になる。
//!   ハサミで取り出す。殴る・落ちる・矢などでは傷まない（damage_sensor）。hot は触れたモブ/人に毎 tick 1（magma）。
//!   explosive は火・爆発・燃えた矢で点火し、6 秒（爆発からは 0.75〜3 秒）で威力 3 の爆発。
//!   跳ねの合図: 跳ぶときに ClientEvent（metadata 24）= 2、0.5 秒後に 1（BDS で見た）。跳ぶ間は 0.5〜1.5 秒（追う間は 0.16〜0.5）。
//! - 銅のゴーレム: 銅のチェスト（32・高さ 8）から 16 個まで取り、チェスト/トラップチェストの同じ物か空きへ入れる
//!   （開く BlockEvent 1・chest.open/closed・chest_interaction 1 take/2 take_fail/3 put/4 put_fail・3 秒待つ。BDS で見た）。
//!   全部錆びて蝋が無いと、1 tick 0.58% で向きに合う oxidized_copper_golem_statue になる（音 deactivate・持ち物を落とす・
//!   花を持っていればポピー）。素手で触ると持ち物を落とす。花を持っているときハサミで切るとポピー。
//!   花: 昼に、鉄のゴーレムがそばにいると受け取る（take_flower。BDS では 60 秒で起きず、確かめていない）。
//! - ハッピーガスト: ハーネスを付けて乗ると、乗った人の向き（上下も）へ飛ぶ。跳ぶキーで上へ（vertical_movement_action 0.5）。
//!   子は雪玉で育つ（ageable は life.rs）。
//! - オウムガイ: 怒ると突進（aquatic_charge_attack: 16 以内・4 秒おき・突き飛ばし 2）。乗ってダッシュ（水中 154・陸 42・2 秒おき）。
//! - ホグリン/ゾグリン: 殴った相手を放り上げる（Java の throwTarget と同じ式。BDS ではプレイヤーが殴られず確かめていない。
//!   BDS でゾグリンがウシを殴った時はウシの SetActorMotion が届かず、放り上げの値は取れていない）。
//! - 区切り 1・2 の BDS 照合（12/8）: シルバーフィッシュが潜る ActorEvent は 27（21 から直した）・ホッキョクグマは狙う間 Angry 25、
//!   殴る 0.5 秒前に Standing 39 を立て殴った時に下ろす（critters.rs）・オウムの鳴きまねと ambient の音は BDS から届かない（tame.rs で送るのをやめた）。

use super::ai::Ctx;
use super::newmob::{set_flag, Special};
use super::*;
use std::sync::{LazyLock, Mutex};

pub const F_MOVING: u32 = 34;

// ---- 行商人の自然湧き ----

struct Sched {
    timer: i64,
    chance: i32,
}
static SCHED: LazyLock<Mutex<Sched>> = LazyLock::new(|| Mutex::new(Sched { timer: if trader_fast() { 100 } else { 24000 }, chance: 25 }));

/// 試験用（KARO_TRADER_FAST=1: 5 秒後に必ず 1 度だけ・8 以内に湧く）
fn trader_fast() -> bool {
    static F: LazyLock<bool> = LazyLock::new(|| std::env::var("KARO_TRADER_FAST").is_ok_and(|v| v == "1"));
    *F
}

pub fn trader_schedule(m: &mut Mobs, shared: &Shared, sessions: &HashMap<ConnId, Session>) {
    let fast = trader_fast();
    let Ok(mut s) = SCHED.lock() else { return };
    s.timer -= 1;
    if s.timer > 0 {
        return;
    }
    // 試験: 人がいて湧くまで 5 秒ごとに試す
    s.timer = if fast { 100 } else { 24000 };
    if !fast && !shared.body.gamerules.bool("domobspawning") {
        return;
    }
    let mut rng = Rng::new();
    // 引く前の確率で引き、確率は毎回 25 上げる（75 まで）。湧けたら 25 へ戻す（Java の WanderingTraderSpawner と同じ）
    let chance = s.chance;
    s.chance = (s.chance + 25).min(75);
    if !fast && rng.range(0, 99) >= chance {
        return;
    }
    drop(s);
    let ps: Vec<[f32; 3]> = sessions.values().filter(|x| x.state == State::InGame && !x.dead && x.dim == 0).map(|x| [x.position[0], x.position[1] - 1.62, x.position[2]]).collect();
    if ps.is_empty() {
        return;
    }
    let p = ps[rng.range(0, ps.len() as i32 - 1) as usize];
    if !fast && rng.range(0, 9) != 0 {
        return;
    }
    let Some(def) = super::tables().find("minecraft:wandering_trader") else { return };
    let r = if fast { 8 } else { 48 };
    for _ in 0..10 {
        let x = p[0].floor() as i32 + rng.range(-r, r - 1);
        let z = p[2].floor() as i32 + rng.range(-r, r - 1);
        let t = m.terrain_in(0);
        let top = t.sky_top(shared, x, z);
        let y = top + 1;
        if t.is_water(shared, [x, top, z]) {
            continue;
        }
        let Some(up) = super::spawn::stand(t, shared, [x, y, z], 2) else { continue };
        let nid = m.spawn_ex(shared, def, [x as f32 + 0.5, y as f32 + up, z as f32 + 0.5], rng.f32() * 360.0, false, Some("minecraft:entity_spawned"));
        if let Some(t) = m.list.get_mut(&nid) {
            t.dim = 0;
        }
        if let Ok(mut s) = SCHED.lock() {
            s.chance = 25;
            s.timer = 24000;
        }
        if dbg() {
            eprintln!("残りのモブ: 行商人 {nid} が {x},{y},{z} に湧いた");
        }
        return;
    }
}

// ---- 硫黄キューブ ----

pub const ARCH_NAMES: [&str; 13] = ["none", "bouncy", "regular", "slow_bouncy", "slow_flat", "fast_flat", "light", "fast_sliding", "slow_sliding", "sticky", "high_resistance", "explosive", "hot"];

/// archetype の値（bounciness・friction_modifier・knockback_resistance・air_drag_modifier・push_scale_self・浮く）
struct Arch {
    bounce: f32,
    friction: f32,
    kb_res: f32,
    drag: f32,
    push: f32,
}
const ARCHS: [Arch; 13] = [
    Arch { bounce: 0.0, friction: 1.0, kb_res: 0.0, drag: 1.0, push: 1.0 },
    Arch { bounce: 0.9, friction: 0.3, kb_res: -2.0, drag: 0.01, push: 3.0 },
    Arch { bounce: 0.5, friction: 0.3, kb_res: -1.0, drag: 0.1, push: 2.0 },
    Arch { bounce: 0.6, friction: 0.3, kb_res: 0.4, drag: 0.05, push: 0.3 },
    Arch { bounce: 0.4, friction: 0.4, kb_res: 0.5, drag: 0.1, push: 0.3 },
    Arch { bounce: 0.5, friction: 0.2, kb_res: -1.0, drag: 0.01, push: 3.0 },
    Arch { bounce: 1.0, friction: 0.3, kb_res: -1.0, drag: 1.8, push: 2.0 },
    Arch { bounce: 0.1, friction: 0.05, kb_res: 0.5, drag: 0.01, push: 0.5 },
    Arch { bounce: 0.1, friction: 0.05, kb_res: 0.8, drag: 0.01, push: 0.2 },
    Arch { bounce: 0.0, friction: 2.0, kb_res: -2.0, drag: 0.01, push: 3.0 },
    Arch { bounce: 0.2, friction: 1.0, kb_res: 0.7, drag: 0.01, push: 0.3 },
    Arch { bounce: 0.5, friction: 0.3, kb_res: -1.0, drag: 0.3, push: 2.0 },
    Arch { bounce: 0.5, friction: 0.3, kb_res: -1.0, drag: 0.1, push: 2.0 },
];
const A_EXPLOSIVE: i32 = 11;
const A_HOT: i32 = 12;

static ARCH_OF: LazyLock<HashMap<String, i32>> = LazyLock::new(|| {
    let j: serde_json::Value = serde_json::from_str(include_str!("../../../data/vanilla/1.26.66/sulfur_archetypes.json")).unwrap_or_default();
    j.as_object().map(|o| o.iter().filter_map(|(k, v)| Some((k.clone(), ARCH_NAMES.iter().position(|a| Some(*a) == v.as_str())? as i32))).collect()).unwrap_or_default()
});

/// その物の archetype（無ければ 0）
pub fn archetype(name: &str) -> i32 {
    ARCH_OF.get(name).copied().unwrap_or(0)
}

fn has_block(m: &Mob) -> bool {
    m.variant == 2 && m.equipment.is_some()
}

/// 取り込む（手渡し・拾う）
fn absorb(m: &mut Mob, one: Stack, arch: i32, shared: &Shared, out: &mut Outbox) {
    m.equipment = Some(one);
    m.ai.x.prop = arch;
    m.ai.goal = None;
    m.ai.path.clear();
    m.ai.x.props2[2] = 0;
    m.meta_dirty = true;
    send_to(out, &m.viewers, &crate::game::inventory::mob_equipment(m.rid, &m.equipment, 0, 0, &shared.tables));
    send_to(out, &m.viewers, &said(m, "absorb_block", m.center()));
    if dbg() {
        eprintln!("残りのモブ: 硫黄キューブ {} が {} を取り込んだ（{}）", m.rid, shared.tables.name(m.equipment.as_ref().unwrap().id), ARCH_NAMES[arch as usize]);
    }
}

/// 取り出す（ハサミ・入れ替え）
fn eject(m: &mut Mob, shared: &Shared, out: &mut Outbox) -> Option<Stack> {
    let b = m.equipment.take()?;
    m.ai.x.prop = 0;
    m.ai.x.props2[2] = 0;
    // on_pickup_timeout: 5 秒は拾わない
    m.ai.x.t2 = m.age + 100;
    m.meta_dirty = true;
    send_to(out, &m.viewers, &crate::game::inventory::mob_equipment(m.rid, &None, 0, 0, &shared.tables));
    Some(b)
}

/// 触った（more::interact から）。片付けたら true
pub fn interact(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, target: u64, out: &mut Outbox) -> bool {
    let Some(s) = sessions.get(&id) else { return false };
    let creative = s.game_mode == 1;
    let sneaking = s.body.sneaking;
    let Some(h) = s.inv.held().cloned() else {
        return copper_drop(ents, sessions, shared, target, out);
    };
    let item = shared.tables.name(h.id).to_string();
    let Some(mb) = ents.mobs.list.get_mut(&target) else { return false };
    let pos = mb.center();
    match mb.def().special {
        Special::SulfurCube if mb.variant == 2 => {
            let arch = archetype(&item);
            if item == "minecraft:shears" && !sneaking && has_block(mb) {
                let b = eject(mb, shared, out);
                send_to(out, &mb.viewers, &said(mb, "shear", pos));
                if let Some(b) = b {
                    ents.spawn_item(shared, sessions, out, b, pos, [0.0, 0.2, 0.0], 10);
                }
                super::more::wear_held(sessions, shared, id);
                return true;
            }
            if arch == 0 || mb.equipment.as_ref().is_some_and(|e| e.id == h.id && e.meta == h.meta) {
                return false;
            }
            // 入れ替え: 前のブロックは落とす
            let old = eject(mb, shared, out);
            let mut one = h.clone();
            one.count = 1;
            one.stack_id = 0;
            absorb(mb, one, arch, shared, out);
            if let Some(b) = old {
                ents.spawn_item(shared, sessions, out, b, pos, [0.0, 0.2, 0.0], 10);
            }
            if !creative {
                super::tame::use_one(sessions, id);
            }
            true
        }
        Special::CopperGolem if item == "minecraft:shears" && mb.ai.x.props2[2] != 0 => {
            // 花を切る（copper_golem_shear.json: ポピー）
            mb.ai.x.props2[2] = 0;
            mb.meta_dirty = true;
            send_to(out, &mb.viewers, &said(mb, "shear", pos));
            if let Some(p) = stack(shared, "minecraft:poppy") {
                ents.spawn_item(shared, sessions, out, p, pos, [0.0, 0.2, 0.0], 10);
            }
            super::more::wear_held(sessions, shared, id);
            true
        }
        _ => false,
    }
}

fn stack(shared: &Shared, name: &str) -> Option<Stack> {
    let info = shared.tables.by_name(name)?;
    Some(Stack { id: info.id, meta: 0, count: 1, block_rid: shared.tables.item_block(name, 0), nbt: None, stack_id: 0 })
}

/// 素手で銅のゴーレムに触ると持ち物を落とす（drop_item_slot）
fn copper_drop(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, target: u64, out: &mut Outbox) -> bool {
    let Some(mb) = ents.mobs.list.get_mut(&target) else { return false };
    if mb.def().special != Special::CopperGolem || mb.equipment.is_none() {
        return false;
    }
    let pos = mb.center();
    let b = mb.equipment.take();
    send_to(out, &mb.viewers, &crate::game::inventory::mob_equipment(target, &None, 0, 0, &shared.tables));
    if mb.ai.x.st != 0 {
        mb.ai.x.st = 0;
        mb.ai.x.until = mb.age + 140;
    }
    if let Some(b) = b {
        ents.spawn_item(shared, sessions, out, b, pos, [0.0, 0.2, 0.0], 10);
    }
    true
}

/// 受けるダメージ（with_block の damage_sensor・explosive の点火）。None なら受けない
pub fn damage(m: &mut Mob, dmg: f32, cause: &str) -> Option<f32> {
    if m.def().special != Special::SulfurCube || !has_block(m) {
        return Some(dmg);
    }
    let explosion = matches!(cause, "block_explosion" | "entity_explosion");
    if m.ai.x.prop == A_EXPLOSIVE && m.ai.x.props2[2] == 0 && (explosion || matches!(cause, "fire" | "fire_tick" | "magma")) {
        // 点火（primed: 6 秒・爆発からは 0.75〜3 秒）
        let mut r = Rng::new();
        m.ai.x.props2[2] = if explosion { r.range(15, 60) } else { 120 };
        set_flag(m, 10, true); // Ignited
        m.meta_dirty = true;
        if dbg() {
            eprintln!("残りのモブ: 硫黄キューブ {} に火が付いた（{}）", m.rid, cause);
        }
    }
    match cause {
        "fire" | "fire_tick" => Some(dmg),
        "anvil" | "block_explosion" | "entity_explosion" | "charging" | "contact" | "entity_attack" | "fall" | "falling_block" | "freezing" | "piston" | "projectile" | "ram_attack" | "stalactite" | "stalagmite" | "temperature" | "mace_smash" | "magma" | "player_attack" => None,
        _ => Some(dmg),
    }
}

/// 吹き飛びにくさ（archetype の knockback_resistance。負なら大きく飛ぶ）。動けないクリーキングは 1（immobile の組）
pub fn kb_resist(m: &Mob) -> Option<f32> {
    if super::heart::still(m) {
        return Some(1.0);
    }
    (m.def().special == Special::SulfurCube && has_block(m)).then(|| ARCHS[m.ai.x.prop.clamp(0, 12) as usize].kb_res)
}

/// 毒が効かない（with_block）
pub fn immune(m: &Mob, effect: i32) -> bool {
    m.def().special == Special::SulfurCube && has_block(m) && effect == crate::game::effects::POISON
}

/// metadata（ClientEvent 24。硫黄キューブだけ）
pub fn meta_count(m: &Mob) -> u32 {
    (m.def().special == Special::SulfurCube) as u32
}

pub fn write_meta(m: &Mob, w: &mut Writer) {
    if meta_count(m) == 0 {
        return;
    }
    w.varu32(24).varu32(0).u8(0);
    w.u8(m.ai.x.props2[0].clamp(0, 255) as u8);
}

/// 硫黄キューブの毎 tick（more::tick_one から）
#[allow(clippy::too_many_arguments)]
pub fn sulfur_tick(m: &mut Mobs, rid: u64, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng) {
    let difficulty = shared.body.difficulty();
    let mb = m.list.get_mut(&rid).unwrap();
    let (pos, dim, age, w) = (mb.pos, mb.dim, mb.age, mb.def().width);
    if has_block(mb) {
        let a = &ARCHS[mb.ai.x.prop.clamp(0, 12) as usize];
        // 弾む（前の tick に落ちていた速さを返す）
        let prev = f32::from_bits(mb.ai.x.props2[1] as u32);
        if mb.on_ground && prev < -0.15 && a.bounce > 0.0 {
            mb.vel[1] = -prev * a.bounce;
            mb.on_ground = false;
        }
        mb.ai.x.props2[1] = mb.vel[1].to_bits() as i32;
        // 滑る（地面の摩擦 0.546 を friction_modifier で変える）
        if mb.on_ground {
            let keep = (1.0 - 0.454 * a.friction).clamp(0.0, 0.98);
            let k = (keep / 0.546).clamp(0.0, 1.8);
            mb.vel[0] *= k;
            mb.vel[2] *= k;
        } else if a.drag > 1.0 {
            // 軽い（light: 空気の抵抗 1.8）はゆっくり落ちる
            mb.vel[1] = mb.vel[1].max(-0.08);
        }
        // 人に蹴られる（pushable_by_entity の ball: 1 以内・蹴る速さ 0.3×・最大 0.5・上へ 0.3×）
        if age % 2 == 0 {
            for s in sessions.values() {
                if s.state != State::InGame || s.dead || s.dim != dim || matches!(s.game_mode, 3 | 4 | 6) {
                    continue;
                }
                let f = [s.position[0], s.position[1] - 1.62, s.position[2]];
                let (dx, dz) = (pos[0] - f[0], pos[2] - f[2]);
                let d = (dx * dx + dz * dz).sqrt();
                if d > w / 2.0 + 0.3 + 0.7 || (f[1] - pos[1]).abs() > 1.2 || d < 0.01 {
                    continue;
                }
                let kick = (0.3 * a.push * 0.4).min(0.5);
                mb.vel[0] += dx / d * kick;
                mb.vel[2] += dz / d * kick;
                mb.vel[1] = mb.vel[1].max(kick * 0.3);
            }
        }
        // 火の付いた explosive
        if mb.ai.x.props2[2] > 0 {
            mb.ai.x.props2[2] -= 1;
            if mb.ai.x.props2[2] == 0 {
                let c = mb.pos;
                let grief = shared.body.gamerules.bool("mobgriefing");
                m.boom_from = Some((super::blast_from(mb), true));
                m.remove(shared, rid, out);
                super::explode(m, shared, ents, sessions, out, rng, c, 3.0, grief, difficulty, Some(rid));
                return;
            }
        }
        // hot: 触れたモブ・人に 1（magma。frost walker の靴は除く）
        if mb.ai.x.prop == A_HOT {
            let reach = w / 2.0 + 0.4;
            for s in sessions.values_mut() {
                if s.state != State::InGame || s.dead || s.dim != dim || !matches!(s.game_mode, 0 | 2) {
                    continue;
                }
                let f = [s.position[0], s.position[1] - 1.62, s.position[2]];
                if (f[0] - pos[0]).abs() < reach + 0.3 && (f[2] - pos[2]).abs() < reach + 0.3 && f[1] < pos[1] + w + 0.4 && f[1] + 1.8 > pos[1] - 0.4 {
                    let src = crate::game::survival::Source { key: "death.attack.sulfurCube.hot", armour: true, resistance: true, fire: false, attacker: None };
                    crate::game::survival::hurt(s, shared, 1.0, src);
                }
            }
            let hit: Vec<u64> = m
                .list
                .values()
                .filter(|o| o.rid != rid && o.dim == dim && o.dead.is_none() && (o.pos[0] - pos[0]).abs() < reach + o.def().width / 2.0 && (o.pos[2] - pos[2]).abs() < reach + o.def().width / 2.0 && (o.pos[1] - pos[1]).abs() < 1.0)
                .filter(|o| o.def().special != Special::SulfurCube || matches!(o.ai.x.prop, 0 | A_EXPLOSIVE))
                .map(|o| o.rid)
                .collect();
            for o in hit {
                if let Some(o) = m.list.get_mut(&o) {
                    o.hurt(1.0, &Hit { player: None, fire: false, from: None, kb: 0.0, cause: "magma" }, out);
                }
            }
        }
        return;
    }
    // 跳ねの合図（ClientEvent: 跳ぶとき 2・0.5 秒後に 1）
    if mb.ai.x.props2[0] == 2 && age >= mb.ai.x.until {
        mb.ai.x.props2[0] = 1;
        set_flag(mb, F_MOVING, false);
        mb.meta_dirty = true;
    }
    if mb.on_ground && age >= mb.ai.x.t1 && mb.dead.is_none() {
        let chasing = mb.ai.goal.is_some();
        let (lo, hi) = if chasing { (3, 10) } else { (10, 30) };
        mb.ai.x.t1 = age + rng.range(lo, hi) as u64;
        // 行き先（拾う物・誘う人）があればそちらへ跳ぶ
        if let Some((g, _)) = mb.ai.goal {
            let (dx, dz) = (g[0] - pos[0], g[2] - pos[2]);
            if dx * dx + dz * dz > 0.01 {
                mb.yaw = (-dx).atan2(dz).to_degrees();
                mb.head_yaw = mb.yaw;
            }
        }
        let a = mb.yaw.to_radians();
        // 1 回で 1〜2 ブロック（スライムと同じくらい。0.42 で 12 tick ほど宙にいる）
        let sp = if chasing { 0.15 } else { 0.1 };
        mb.vel = [-a.sin() * sp, 0.42, a.cos() * sp];
        mb.on_ground = false;
        mb.ai.x.props2[0] = 2;
        mb.ai.x.until = age + 10;
        set_flag(mb, F_MOVING, true);
        mb.meta_dirty = true;
    }
    // 中は archetype のブロックを拾う（8 以内。投げ捨てた後 5 秒は拾わない）
    if mb.variant == 2 && age >= mb.ai.x.t2 && age % 10 == rid % 10 {
        let near = ents
            .items
            .values()
            .filter(|it| it.dim == dim && it.pickup_delay == 0 && ai::dist2(it.pos, pos) < 64.0)
            .filter(|it| archetype(shared.tables.name(it.stack.id)) != 0)
            .min_by(|a, b| ai::dist2(a.pos, pos).total_cmp(&ai::dist2(b.pos, pos)))
            .map(|it| (it.rid, it.pos));
        if let Some((iid, ip)) = near {
            if dbg() {
                eprintln!("残りのモブ: 硫黄キューブ {rid} が {:.1} 先のブロックへ", ai::dist2(ip, pos).sqrt());
            }
            if ai::dist2(ip, pos) < 2.0 * 2.0 {
                if let Some(it) = ents.items.remove(&iid) {
                    crate::script::events::owner_gone(iid);
                    let mut one = it.stack.clone();
                    one.count = 1;
                    one.stack_id = 0;
                    let arch = archetype(shared.tables.name(one.id));
                    out.broadcast(sessions, &crate::game::entities::take_item_actor(iid, rid), None);
                    out.broadcast(sessions, &pk::remove_actor(iid as i64), None);
                    if it.stack.count > 1 {
                        let mut rest = it.stack.clone();
                        rest.count -= 1;
                        ents.spawn_item(shared, sessions, out, rest, it.pos, [0.0; 3], 0);
                    }
                    let mb = m.list.get_mut(&rid).unwrap();
                    absorb(mb, one, arch, shared, out);
                }
            } else {
                let mb = m.list.get_mut(&rid).unwrap();
                mb.ai.goal = Some((ip, 1.0));
                let (dx, dz) = (ip[0] - pos[0], ip[2] - pos[2]);
                mb.yaw = (-dx).atan2(dz).to_degrees();
            }
        }
    }
}

// ---- 銅のゴーレム: 運ぶ・像になる・花 ----

const CG_IDLE: u8 = 0;
const CG_TO_SRC: u8 = 1;
const CG_AT_SRC: u8 = 2;
const CG_TO_DST: u8 = 3;
const CG_AT_DST: u8 = 4;

/// chest_interaction（0 none・1 take・2 take_fail・3 put・4 put_fail）
pub fn chest_interaction(m: &Mob) -> i32 {
    m.ai.x.t2 as i32
}

/// 入れ物の一覧（チャンクのブロックエンティティから）。copper: 銅のチェスト / それ以外: チェスト・トラップチェスト
fn containers(shared: &Shared, pos: [f32; 3], copper: bool) -> Vec<[i32; 3]> {
    let Some(w) = shared.world() else { return vec![] };
    let (fx, fy, fz) = (pos[0].floor() as i32, pos[1].floor() as i32, pos[2].floor() as i32);
    let mut v = vec![];
    for cx in ((fx - 32) >> 4)..=((fx + 32) >> 4) {
        for cz in ((fz - 32) >> 4)..=((fz + 32) >> 4) {
            let Some(raw) = w.block_entities_raw(cx, cz, &shared.blocks, shared.fallback_block) else { continue };
            for (q, _) in crate::world::source::index_block_entities(&raw) {
                let Some(q) = q else { continue };
                if (q[0] - fx).abs() > 32 || (q[2] - fz).abs() > 32 || (q[1] - fy).abs() > 8 {
                    continue;
                }
                let Some(rid) = w.block_at(q, &shared.blocks, shared.air, shared.fallback_block) else { continue };
                let n = crate::game::blocks::state::short(&shared.blocks, rid);
                let ok = if copper { n.ends_with("copper_chest") } else { n == "chest" || n == "trapped_chest" };
                if ok {
                    v.push(q);
                }
            }
        }
    }
    // 空のチェストはブロックエンティティがまだ無いことがある: 16 以内（高さ ±4）はブロックも見る
    if !copper {
        for x in fx - 16..=fx + 16 {
            for z in fz - 16..=fz + 16 {
                for y in fy - 4..=fy + 4 {
                    let q = [x, y, z];
                    if v.contains(&q) {
                        continue;
                    }
                    let Some(rid) = w.block_at(q, &shared.blocks, shared.air, shared.fallback_block) else { continue };
                    let n = crate::game::blocks::state::short(&shared.blocks, rid);
                    if n == "chest" || n == "trapped_chest" {
                        v.push(q);
                    }
                }
            }
        }
    }
    v.sort_by_key(|q| (q[0] - fx).pow(2) + (q[1] - fy).pow(2) + (q[2] - fz).pow(2));
    v
}

/// 入れ物を開いて f で中を変える（変えたら true）
pub(super) fn with_container(shared: &Shared, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, p: [i32; 3], f: impl FnOnce(&mut Vec<Option<Stack>>) -> bool) -> bool {
    let Some(c) = crate::game::blocks::place::Ctx::new(shared) else { return false };
    let mut acc = crate::game::blocks::hopper::Acc::new(&c);
    let cont = {
        let mut bw = shared.bw().lock().unwrap();
        acc.open(&mut bw, p)
    };
    let Some(mut cont) = cont else { return false };
    let done = f(&mut cont.items);
    let mut bw = shared.bw().lock().unwrap();
    acc.close(&mut bw, sessions, out, cont);
    drop(bw);
    acc.finish();
    done
}

fn chest_anim(shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, p: [i32; 3], open: bool) {
    out.broadcast(sessions, &crate::game::blocks::block_event(p, 1, open as i32), None);
    // 音の data はチェストのブロックの番号（人が開けたときと同じ。BDS 1.26.70.3: 銅のチェストで -327497521。12/10 までは -1）
    let h = shared.world().and_then(|w| w.block_at(p, &shared.blocks, shared.air, shared.fallback_block)).map(|h| h as i32).unwrap_or(-1);
    out.broadcast(sessions, &crate::game::blocks::sound(if open { "chest.open" } else { "chest.closed" }, p, h), None);
}

fn block_of(p: [f32; 3]) -> [i32; 3] {
    [p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32]
}

/// 銅のゴーレムの毎 tick（more::copper_tick の後）
pub fn copper_tick(m: &mut Mobs, rid: u64, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng) {
    let fast = super::newmob::fast();
    let mb = m.list.get_mut(&rid).unwrap();
    let (pos, age, dim) = (mb.pos, mb.age, mb.dim);
    // 像になる（becoming_statue: 全部錆びて蝋なし。place_block の chance 0.0058）
    if mb.ai.x.props2[0] >= 3 && mb.ai.x.props2[1] == 0 && rng.f32() < if fast { 0.02 } else { 0.0058 } {
        let y = mb.yaw.rem_euclid(360.0);
        let y = if y > 180.0 { y - 360.0 } else { y };
        let dir = if !(-135.0..135.0).contains(&y) {
            "north"
        } else if y < -45.0 {
            "east"
        } else if y < 45.0 {
            "south"
        } else {
            "west"
        };
        let p = block_of(pos);
        let Some(base) = shared.blocks.default_of("minecraft:oxidized_copper_golem_statue").map(|b| b.network_hash) else { return };
        let b = crate::game::blocks::state::set(&shared.blocks, base, &[("minecraft:cardinal_direction", crate::game::blocks::state::V::S(dir))]);
        let flower = mb.ai.x.props2[2] != 0;
        let held = mb.equipment.take();
        let c = mb.center();
        send_to(out, &mb.viewers, &said(mb, "deactivate", pos));
        if let Some(w) = shared.world() {
            if w.set_block(p, b, &shared.blocks, shared.air, shared.fallback_block) {
                out.broadcast(sessions, &pk::update_block(p, b), None);
            }
        }
        m.remove(shared, rid, out);
        let _ = dim;
        let mut drops = vec![];
        drops.extend(held);
        if flower {
            drops.extend(stack(shared, "minecraft:poppy"));
        }
        if !drops.is_empty() {
            if let Some(e) = ENTS_DROPS.lock().ok().as_mut() {
                for d in drops {
                    e.push((d, c, dim));
                }
            }
        }
        if dbg() {
            eprintln!("残りのモブ: 銅のゴーレム {rid} が像になった（{dir}）");
        }
        return;
    }
    // 花（take_flower: 昼・持っていない・鉄のゴーレムが 3 以内。1 tick 1/400）
    let day = !(12542..23460).contains(&shared.time.load(std::sync::atomic::Ordering::Relaxed).rem_euclid(24000));
    if day && mb.ai.x.props2[2] == 0 && age % 20 == rid % 20 {
        let golem = m.list.values().any(|o| o.dim == dim && o.dead.is_none() && o.def().id == "minecraft:iron_golem" && ai::dist2(o.pos, pos) < 9.0);
        if golem && rng.range(0, 19) == 0 {
            let mb = m.list.get_mut(&rid).unwrap();
            mb.ai.x.props2[2] = 1;
            mb.meta_dirty = true;
        }
    }
    let mb = m.list.get_mut(&rid).unwrap();
    if mb.ai.target.is_some() || mb.ai.panic_until > age || mb.leash.is_some() {
        return;
    }
    let st = mb.ai.x.st;
    match st {
        CG_IDLE => {
            if age < mb.ai.x.until || age % 20 != rid % 20 {
                return;
            }
            let holding = mb.equipment.is_some();
            let list = containers(shared, pos, !holding);
            let mb = m.list.get_mut(&rid).unwrap();
            match list.first() {
                Some(q) => {
                    mb.ai.x.spot = Some([q[0] as f32 + 0.5, q[1] as f32, q[2] as f32 + 0.5]);
                    mb.ai.x.st = if holding { CG_TO_DST } else { CG_TO_SRC };
                    mb.ai.x.cd = age + 400; // 20 秒で着かなければやめる
                }
                None => mb.ai.x.until = age + 140, // idle_cooldown 7 秒
            }
        }
        CG_TO_SRC | CG_TO_DST => {
            let Some(s) = mb.ai.x.spot else {
                mb.ai.x.st = CG_IDLE;
                return;
            };
            if age > mb.ai.x.cd {
                mb.ai.x.st = CG_IDLE;
                mb.ai.x.until = age + 140;
                mb.ai.goal = None;
                return;
            }
            let h = ((s[0] - pos[0]).powi(2) + (s[2] - pos[2]).powi(2)).sqrt();
            if h > 1.6 || (s[1] - pos[1]).abs() > 1.5 {
                return; // more::think が歩かせる
            }
            mb.ai.goal = None;
            mb.ai.path.clear();
            mb.ai.look_at = Some([s[0], s[1] + 0.5, s[2]]);
            let q = block_of(s);
            let take = st == CG_TO_SRC;
            // 開く・中を見て take/take_fail・put/put_fail
            let held = mb.equipment.clone();
            let ok = with_container(shared, sessions, out, q, |items| {
                if take {
                    items.iter().any(|x| x.as_ref().is_some_and(|y| !y.is_empty()))
                } else {
                    let h = held.as_ref();
                    items.iter().any(|x| x.as_ref().is_none_or(|y| y.is_empty() || h.is_some_and(|h| y.same_kind(h) && y.count < shared.tables.max_count(y.id))))
                }
            });
            chest_anim(shared, sessions, out, q, true);
            let mb = m.list.get_mut(&rid).unwrap();
            mb.ai.x.t2 = match (take, ok) {
                (true, true) => 1,
                (true, false) => 2,
                (false, true) => 3,
                (false, false) => 4,
            };
            mb.ai.x.st = if take { CG_AT_SRC } else { CG_AT_DST };
            mb.ai.x.until = age + 60;
            mb.meta_dirty = true;
        }
        CG_AT_SRC | CG_AT_DST => {
            if age < mb.ai.x.until {
                return;
            }
            let Some(s) = mb.ai.x.spot else {
                mb.ai.x.st = CG_IDLE;
                return;
            };
            let q = block_of(s);
            let take = st == CG_AT_SRC;
            let success = matches!(mb.ai.x.t2, 1 | 3);
            let mut held = mb.equipment.take();
            if success {
                with_container(shared, sessions, out, q, |items| {
                    if take {
                        // 最初の山から 16 個まで
                        if let Some(k) = items.iter().position(|x| x.as_ref().is_some_and(|y| !y.is_empty())) {
                            let y = items[k].as_mut().unwrap();
                            let n = y.count.min(16);
                            let mut got = y.clone();
                            got.count = n;
                            got.stack_id = 0;
                            y.count -= n;
                            if y.count == 0 {
                                items[k] = None;
                            }
                            held = Some(got);
                        }
                    } else if let Some(h) = held.as_mut() {
                        // with_matching_or_empty: 同じ物の山 → 空き
                        let max = shared.tables.max_count(h.id);
                        for k in 0..items.len() {
                            if h.count == 0 {
                                break;
                            }
                            if let Some(y) = items[k].as_mut().filter(|y| !y.is_empty() && y.same_kind(h) && y.count < max) {
                                let n = (max - y.count).min(h.count);
                                y.count += n;
                                h.count -= n;
                            }
                        }
                        for k in 0..items.len() {
                            if h.count == 0 {
                                break;
                            }
                            if items[k].as_ref().is_none_or(|y| y.is_empty()) {
                                let mut put = h.clone();
                                put.stack_id = 0;
                                items[k] = Some(put);
                                h.count = 0;
                            }
                        }
                        if h.count == 0 {
                            held = None;
                        }
                    }
                    true
                });
            }
            chest_anim(shared, sessions, out, q, false);
            let mb = m.list.get_mut(&rid).unwrap();
            mb.equipment = held;
            send_to(out, &mb.viewers, &crate::game::inventory::mob_equipment(rid, &mb.equipment, 0, 0, &shared.tables));
            mb.ai.x.t2 = 0;
            mb.meta_dirty = true;
            mb.ai.x.st = CG_IDLE;
            mb.ai.x.spot = None;
            // 取れたらすぐ入れに行く・それ以外は 7 秒休む
            mb.ai.x.until = if take && success { age + 10 } else { age + 140 };
            if dbg() {
                eprintln!("残りのモブ: 銅のゴーレム {rid} が {} {}（{:?}）", if take { "取る" } else { "入れる" }, if success { "できた" } else { "できない" }, q);
            }
        }
        _ => mb.ai.x.st = CG_IDLE,
    }
}

/// 像になったゴーレムの落とし物（Entities が要るので tick の外で出す）
static ENTS_DROPS: Mutex<Vec<(Stack, [f32; 3], i32)>> = Mutex::new(Vec::new());

pub fn flush_drops(ents: &mut Entities, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox) {
    let v = ENTS_DROPS.lock().map(|mut v| std::mem::take(&mut *v)).unwrap_or_default();
    for (st, p, d) in v {
        let _g = crate::game::dim::enter(d);
        ents.spawn_item(shared, sessions, out, st, p, [0.0, 0.2, 0.0], 10);
    }
}

/// 考え（more::think から）
pub fn think(m: &mut Mob, c: &mut Ctx) -> bool {
    match m.def().special {
        Special::SulfurCube if has_block(m) => {
            m.ai.goal = None;
            m.ai.path.clear();
            m.ai.look_at = None;
            true
        }
        Special::CopperGolem if matches!(m.ai.x.st, CG_TO_SRC | CG_TO_DST) => {
            let Some(s) = m.ai.x.spot else { return false };
            ai::go_to(m, c, s, 1.0);
            true
        }
        Special::CopperGolem if matches!(m.ai.x.st, CG_AT_SRC | CG_AT_DST) => {
            m.ai.goal = None;
            m.ai.path.clear();
            true
        }
        Special::Nautilus | Special::ZombieNautilus if m.ai.target.is_some() && !m.tamed => {
            // aquatic_charge_attack: 16 以内へ 4 秒おきに突進（速さ 1.2）・当たれば 3 と突き飛ばし
            let Some(p) = m.ai.target.and_then(|id| c.players.iter().find(|p| p.id == id && p.targetable)).cloned() else { return false };
            let d2 = ai::dist2(p.feet, m.pos);
            if d2 > 16.0 * 16.0 {
                return false;
            }
            m.ai.look_at = Some(p.eye);
            m.ai.goal = None;
            m.ai.path.clear();
            let v = [p.feet[0] - m.pos[0], p.feet[1] + 0.5 - m.pos[1], p.feet[2] - m.pos[2]];
            let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(0.01);
            if m.ai.attack_cd == 0 {
                m.ai.attack_cd = 80;
                m.ai.x.t2 = m.age + 30; // 突進している間
            }
            if m.age < m.ai.x.t2 {
                let sp = 0.15 * 1.2 * 2.0;
                m.vel = [v[0] / l * sp, v[1] / l * sp, v[2] / l * sp];
                if l < m.def().width / 2.0 + 1.0 {
                    m.ai.x.t2 = 0;
                    c.actions.push(Action::Melee { mob: m.rid, target: p.id, dmg: m.def().attack.max(3.0) });
                }
            }
            true
        }
        _ => false,
    }
}

/// ホグリン/ゾグリンの放り上げ（Java の HoglinBase.throwTarget。knockback 1.0 − 相手の耐性）
pub fn toss(d: &MobDef, baby: bool, base: [f32; 3], kb_res: f32) -> [f32; 3] {
    if baby || !matches!(d.id.as_str(), "minecraft:hoglin" | "minecraft:zoglin") {
        return base;
    }
    let f = 1.0 - kb_res;
    if f <= 0.0 {
        return base;
    }
    let mut r = Rng::new();
    let l = (base[0] * base[0] + base[2] * base[2]).sqrt().max(1e-3);
    let j = f * (r.f32() * 0.5 + 0.2);
    let a = ((r.range(0, 20) - 10) as f32).to_radians();
    let (x, z) = (base[0] / l * j, base[2] / l * j);
    let (x, z) = (x * a.cos() - z * a.sin(), x * a.sin() + z * a.cos());
    let k = f * r.f32() * 0.5;
    [base[0] + x, base[1] + k, base[2] + z]
}

// ---- 乗る（ride.rs から） ----

/// ハッピーガストの加速（movement・flying_speed 0.016。BDS 1.26.70.3 の実測も 1 tick に 0.016）
const GHAST_ACCEL: f32 = 0.016;

/// 体が乗った人の向きへ回る割合（残りの角度 d に掛ける）。BDS 1.26.70.3 で 150 度を回る間の毎 tick の向きから:
/// 残りが大きい間は 0.126、約 29 度より小さくなると 0.35×(1 − d/45) で増えて 0.35 に近づく
fn ghast_turn(d: f32) -> f32 {
    d * (0.35 * (1.0 - d.abs() / 45.0)).max(0.126)
}

/// ハッピーガストに乗った人の操縦（サーバーが動かす。free_camera_controlled・vertical_movement_action）。
/// BDS 1.26.70.3 で毎 tick の位置を測った（12/23 par/bp/KaroGhA・KaroGhB）: 速さは「前の速さ × 0.91 + 加速 0.016」で、
/// 前・横は 0.178（毎秒 3.6。https://minecraft.wiki/w/Happy_Ghast の「about 3.6 m/s」と同じ）・後ろと跳ぶキーの上昇は半分。
/// 離すと 0.91 倍ずつ止まる。進む向きは、横がガストの体の向き、上下は人の見ている角度。体は人の向きへ少しずつ回る。
/// 斜めの入力は長さ 1 まで。抵抗の 0.91 は mod.rs（重力なしの体）が動いたあとに掛ける
pub fn ghast_drive(x: &mut Mob, yaw: f32, pitch: f32, fwd: f32, side: f32, up: bool) {
    // 上に人が立っている間は動かない・回らない（adult_immobile: movement 0・body_rotation_blocked）
    if x.ai.x.prop == 0 {
        x.vel = [0.0; 3];
        return;
    }
    x.yaw = super::ai::wrap(x.yaw + ghast_turn(super::ai::wrap(yaw - x.yaw)));
    x.head_yaw = x.yaw;
    // 体の上下の傾き: 20 度を超えた分の半分（BDS: 見上げ 45 度で −12.5・60 度で −20、見下ろし 40 度で 10）
    x.pitch = (pitch.abs() - 20.0).max(0.0) * 0.5 * pitch.signum();
    let l = fwd.hypot(side).max(1.0);
    let (fwd, side) = (fwd / l * if fwd < 0.0 { 0.5 } else { 1.0 }, side / l);
    let (a, p) = (x.yaw.to_radians(), pitch.to_radians());
    x.vel[0] += (-a.sin() * p.cos() * fwd + a.cos() * side) * GHAST_ACCEL;
    x.vel[1] += (-p.sin() * fwd + if up { 0.5 } else { 0.0 }) * GHAST_ACCEL;
    x.vel[2] += (a.cos() * p.cos() * fwd + a.sin() * side) * GHAST_ACCEL;
}

#[cfg(test)]
mod ghast_tests {
    use super::ghast_turn;
    /// BDS 1.26.70.3: 0 度から 150 度へ（見る向きを変えた次の tick から）
    #[test]
    fn turns_like_bds() {
        let bds = [18.9, 35.419, 49.856, 62.474, 73.502, 83.141, 91.565, 98.928, 105.363, 110.987, 115.903, 120.199, 123.954, 127.794, 131.731, 135.529, 138.965, 141.88, 144.209, 145.975];
        let mut y = 0.0f32;
        for (i, b) in bds.into_iter().enumerate() {
            y += ghast_turn(150.0 - y);
            assert!((y - b).abs() < 0.15, "{i}: {y} BDS {b}");
        }
    }
}

/// オウムガイのダッシュ（dash_action: 水中 154・陸 42・上へ 0.1・2 秒おき）。した時 true
pub fn nautilus_dash(x: &mut Mob, yaw: f32, water: bool) -> bool {
    if x.age < x.ai.x.cd {
        return false;
    }
    x.ai.x.cd = x.age + 40;
    let a = yaw.to_radians();
    let h = ((if water { 154.0 } else { 42.0 }) * x.def().speed / 20.0).min(1.8);
    x.vel = [-a.sin() * h, 0.1, a.cos() * h];
    x.on_ground = false;
    true
}
