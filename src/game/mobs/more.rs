//! 残りのモブの決まった振る舞い（12/7 mobs3 の区切り 3。critters.rs から呼ばれる）。
//! 値は BDS 1.26.66 の behavior_packs/vanilla/entities/*.json。flags・property は BDS を gt-join petcap で見て合わせた。
//!
//! - 行商人: 取引（wandering_trader_trades.json。職業の variant 0）・湧いたら行商人のラマを 2 頭つなぐ（LeashHolder 37・Leashed 30）・
//!   ゾンビなど（6）から逃げ、逃げている間に透明化の薬（夜 7・夕方 8）を飲む・昼に見えないなら牛乳を飲む・
//!   殴られるとつないだラマが相手を狙う（5 秒）・2400 か 3600 秒たち、24 より近くに人がいなければ消える（ラマは放される）。
//! - ピグリンブルート: 12 以内の人を狙う（Angry 25）・オーバーワールド/エンドでは震え（Shaking 40）、15 秒でゾンビピグリンになる（持ち物そのまま）。
//! - ゾグリン: ゾグリン・クリーパー以外の 16 以内のモブも狙う（Angry 25）。
//! - 沼地のスケルトン: ハサミで刈ると Sheared 31・キノコ（bogged_shear.json）。矢に毒（aux 26）。乾いたスケルトン: 矢に弱体化（aux 35）・弱体化が効かない。
//! - クリーキング: creaking_state（0 中立・1 見られている・2 見られていない・3 けいれん・4 崩れる）。中立で 12 以内の人に見られると敵対（activate）。
//!   敵対の間は 24 以内の人の目を見る。見られている間は動かない（BodyRotationBlocked 118）・見られていないと追って殴る（2 秒おき）・
//!   相手が 24 より遠い/死んだら中立へ（deactivate）。心臓とのつながり・揺れ・崩れるのは heart.rs。
//! - ハッピーガスト: 雪玉で育つ子（scale 0.2375）・ハーネスを付けると 4 人乗れる・上に人が乗ると止まる（can_move 0）。
//! - 銅のゴーレム: oxidation_level（25200〜27600 秒ごとに錆びる）・斧で削る・ハニカムで蝋・蝋は斧で落とす・雷で錆が 1 段取れる。
//! - オウムガイ: 野生の大人はフグを狙う・殴られると怒って突進（4 秒おき）・フグで手なずける（33%。life.rs）。
//!   ゾンビオウムガイ: 暖かい浅い海でサンゴの姿（variant 1）・昼に燃える。
//! - ラクダハスク: spawn_with_rider でハスク（前）と乾いたスケルトン（後ろ）が乗る。
//! - 硫黄キューブ: 中（variant 2）と小（1。子・スライムボールで育つ）。中は倒すと小 2 つに分かれる。

use super::ai::Ctx;
use super::newmob::{set_flag, Special};
use super::*;
use std::sync::Mutex;

pub const F_LEASHED: u32 = 30;
pub const F_SHEARED: u32 = 31;
pub const F_SHAKING: u32 = 40;
pub const F_ROT_BLOCKED: u32 = 118;
pub const F_RENDERS_INVIS: u32 = 119;

/// クリーキングの creaking_state
pub(super) const CR_NEUTRAL: i32 = 0;
const CR_OBSERVED: i32 = 1;
pub(super) const CR_UNOBSERVED: i32 = 2;
pub(super) const CR_TWITCHING: i32 = 3;
pub(super) const CR_CRUMBLING: i32 = 4;

/// 行商人の st
const WT_NEED_LLAMAS: u8 = 1;
const WT_DRINKING: u8 = 2;

/// 倒れた行商人（mod.rs の on_death から。tick で片付ける）: (rid, 位置)
static DIED: Mutex<Vec<(u64, [f32; 3])>> = Mutex::new(Vec::new());
/// 殴られた行商人（つないだラマが相手を狙う）
static SCARED: Mutex<Vec<(u64, ConnId)>> = Mutex::new(Vec::new());

pub fn fix_def(d: &mut MobDef) {
    match d.special {
        // alert_for_attack_targets: 12 以内の人（must_see）
        Special::PiglinBrute => {
            d.hostile = true;
            d.follow = 12.0;
        }
        // nearest_attackable_target: ゾグリン・クリーパー以外（人も）。attack は [3,8]（表では 0 になる。人へは平均、モブへは振る）
        Special::Zoglin => {
            d.hostile = true;
            if d.attack <= 0.0 {
                d.attack = 5.5;
            }
        }
        // ホグリンも attack が [3,9]（表では 0 になり殴らなかった）。人へは平均、モブへは振る
        // 殴る間隔は 2 秒（melee_box_attack の cooldown_time 2。BDS 1.26.70.3 でも 40 tick。前は 20）
        _ if d.id == "minecraft:hoglin" => {
            d.melee_cd = 40;
            if d.attack <= 0.0 {
                d.attack = 6.0;
            }
        }
        // ラヴェジャーは 31 tick ごと（delayed_attack。BDS 1.26.70.3 で人にもゴーレムにも 31。前は 20）
        _ if d.id == "minecraft:ravager" => d.melee_cd = 31,
        // フロストバイトの殴る間隔は 1.5 秒（frostbite.json の melee_mode: melee_box_attack の cooldown_time 1.5。ほかのゾンビは既定の 1 秒。
        // バニラの定義から。BDS では未確認）
        _ if d.id == "minecraft:frostbite" => d.melee_cd = 30,
        Special::Creaking => d.hostile = false,
        // 小の硫黄キューブ: スライムボールに誘われ、食べると育つ（ageable 1200 秒・tempt slime_ball）
        Special::SulfurCube => {
            d.baby = Some(defs::BabyDef { scale: 1.0, duration: 1200, size: None, feed: vec![("minecraft:slime_ball".into(), 0.1)] });
            d.tempt = Some((vec!["minecraft:slime_ball".into()], 1.0));
        }
        Special::HappyGhast => {
            d.flies = true;
            d.gravity = false;
            d.stroll = 1.0;
            // 子は、傷つくと逃げ、雪玉に誘われる（大人の動きは think が全部決める）
            d.brain = defs::Brain::Animal;
            d.panic = 2.0;
        }
        _ => {}
    }
}

pub fn props(m: &Mob) -> Vec<(u32, i32)> {
    match m.def().special {
        // creaking_state・creaking_swaying_ticks
        Special::Creaking => vec![(0, m.ai.x.prop), (1, m.ai.x.props2[0])],
        // can_move
        Special::HappyGhast => vec![(0, m.ai.x.prop)],
        // chest_interaction・has_flower・oxidation_level（SyncActorProperty の並び）
        Special::CopperGolem => vec![(0, super::more2::chest_interaction(m)), (1, m.ai.x.props2[2]), (2, m.ai.x.props2[0])],
        // variant（default・coral）
        Special::ZombieNautilus => vec![(0, m.ai.x.prop)],
        // sulfur_cube_archetype
        Special::SulfurCube => vec![(0, m.ai.x.prop)],
        _ => vec![],
    }
}

fn live(s: &Session) -> bool {
    s.state == State::InGame && !s.dead && matches!(s.game_mode, 0 | 2)
}

fn sfeet(s: &Session) -> [f32; 3] {
    [s.position[0], s.position[1] - 1.62, s.position[2]]
}

fn held<'a>(shared: &'a Shared, s: &Session) -> &'a str {
    s.inv.held().map(|h| shared.tables.name(h.id)).unwrap_or("")
}

/// ディスペンサーのハサミ: 沼地のスケルトンを刈る（音は出す所で ent なし。BDS 1.26.70.3: キノコ 2 つ）
pub fn shear_bogged(ents: &mut Entities, sessions: &HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, rid: u64, at: [f32; 3]) -> bool {
    let Some(mb) = ents.mobs.list.get_mut(&rid) else { return false };
    if mb.def().special != Special::Bogged || mb.sheared || mb.dead.is_some() {
        return false;
    }
    mb.sheared = true;
    set_flag(mb, F_SHEARED, true);
    mb.meta_dirty = true;
    let pos = mb.center();
    send_to(out, &mb.viewers, &mob_sound("shear", at, ""));
    let ctx = defs::LootCtx { killed_by_player: true, looting: 0, on_fire: false, color: 0, difficulty: shared.body.difficulty(), luck: 0 };
    let drops = super::tables().roll("loot_tables/entities/bogged_shear.json", &ctx, &shared.tables, &mut Rng::new());
    for st in drops {
        ents.spawn_item(shared, sessions, out, st, pos, [0.0, 0.2, 0.0], 10);
    }
    true
}

/// ディスペンサーのハーネス: 前のハッピーガスト（大人・ハーネスなし）に付ける（BDS 1.26.70.3: 音は出す所で armor.equip_generic）
pub fn harness(ents: &mut Entities, shared: &Shared, out: &mut Outbox, rid: u64, st: &Stack) -> bool {
    let Some(mb) = ents.mobs.list.get_mut(&rid) else { return false };
    if mb.def().special != Special::HappyGhast || mb.decor.is_some() || mb.is_baby() || mb.dead.is_some() {
        return false;
    }
    let mut one = st.clone();
    one.count = 1;
    one.stack_id = 0;
    mb.decor = Some(one);
    super::fly::settle(mb);
    mb.meta_dirty = true;
    send_to(out, &mb.viewers, &super::ride::body_packet(mb, &shared.tables));
    mb.persistent = true;
    true
}

fn stack_of(shared: &Shared, name: &str, meta: u32) -> Option<Stack> {
    let info = shared.tables.by_name(name)?;
    Some(Stack { id: info.id, meta, count: 1, block_rid: shared.tables.item_block(name, meta), nbt: None, stack_id: 0 })
}

fn time_of_day(shared: &Shared) -> i64 {
    shared.time.load(std::sync::atomic::Ordering::Relaxed).rem_euclid(24000)
}

/// 持っている道具を 1 傷める（クリエイティブは傷めない）
pub(super) fn wear_held(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId) {
    let Some(s) = sessions.get_mut(&id) else { return };
    if s.game_mode == 1 {
        return;
    }
    let Some(h) = s.inv.held().cloned() else { return };
    if let Some(i) = shared.tables.info(h.id) {
        let slot = s.inv.held_slot as usize;
        s.inv.set(crate::game::inventory::Inv::Main, slot, crate::game::survival::damage_stack(h, 1, i.durability));
        s.resend_slot(slot);
    }
}

/// 間に見えなくするブロックが無いか（ai::sees と同じ）
pub(super) fn clear_line(t: &mut super::physics::Terrain, sh: &Shared, from: [f32; 3], to: [f32; 3]) -> bool {
    super::physics::sees(t, sh, from, to)
}

/// 子供が居るゾンビの仲間（育たない子供・速さ 0.35・経験値 12）
pub fn zombie_family(id: &str) -> bool {
    matches!(id, "minecraft:zombie" | "minecraft:husk" | "minecraft:drowned" | "minecraft:frostbite" | "minecraft:zombie_villager_v2" | "minecraft:zombie_pigman")
}

/// 湧いたとき子供にするか（entity_spawned の randomize: 大人 9500・子供 425・子供のジョッキー 75 → 子供 5%。
/// 子供の 15% はジョッキーで、近くのモブへ乗りに行く: jockey.rs）。子供のままで育たない（ageable ではなく is_baby の component group）
pub fn zombie_baby_on_spawn(id: &str, event: &str, rng: &mut Rng) -> bool {
    let ev = event.trim_start_matches("minecraft:");
    // ゾンビピグリンだけは、呼ばれる側の spawn_baby_jockey がバニラの定義に無い（zombie_pigman.json の events にあるのは spawn_adult・spawn_baby・
    // as_baby だけ）。だから 0.75% は何も起きず大人の姿のまま・子供は 4.25%・大人に乗る子供はいない（jockey.rs の on_spawn も）
    if id == "minecraft:zombie_pigman" {
        return matches!(ev, "as_baby" | "entity_born" | "spawn_baby") || (ev == "entity_spawned" && rng.f32() < 0.0425);
    }
    zombie_family(id) && (matches!(ev, "as_baby" | "as_baby_jockey" | "as_ranged_baby" | "as_ranged_baby_jockey" | "spawn_baby" | "spawn_baby_jockey") || (ev == "entity_spawned" && rng.f32() < 0.05))
}

/// 子供のゾンビの速さの倍率（movement 0.35 ÷ 大人の値。ゾンビピグリンの子供は大人と同じ）
pub fn zombie_baby_speed(m: &Mob) -> f32 {
    let d = m.def();
    if m.is_baby() && d.speed > 0.0 && d.id != "minecraft:zombie_pigman" && zombie_family(&d.id) {
        0.35 / d.speed
    } else {
        1.0
    }
}

/// 出てきたとき
pub fn init(m: &mut Mob, shared: &Shared, event: Option<&str>, rng: &mut Rng) {
    if let Some(e) = event {
        super::raider::on_event(m, e);
    }
    let ev = event.unwrap_or("").trim_start_matches("minecraft:");
    match m.def().special {
        Special::WanderingTrader => {
            m.variant = 0;
            // spawn_entity（single_use）: 湧いた時だけラマを連れる（読み込みは event なし）
            if event.is_some() {
                m.ai.x.st = WT_NEED_LLAMAS;
            }
            // timer: 2400 か 3600 秒で start_despawn
            let secs = if rng.f32() < 0.5 { 2400 } else { 3600 };
            m.ai.x.t1 = m.age + if super::newmob::fast() { 400 } else { secs * 20 };
        }
        Special::PiglinBrute => m.variant = 1,
        Special::Creaking => {
            m.ai.x.prop = CR_NEUTRAL;
            set_flag(m, F_RENDERS_INVIS, true);
        }
        Special::HappyGhast => {
            if ev == "entity_born" || ev == "spawn_baby" || (ev == "entity_spawned" && rng.f32() < 0.05) {
                if let Some(b) = m.def().baby.as_ref() {
                    m.baby_ticks = b.duration * 20;
                }
            }
            m.ai.x.prop = 1; // can_move
        }
        Special::CopperGolem => {
            // oxidation_level: from_player_exposed などの event で決まる
            m.ai.x.props2[0] = match ev {
                "from_player_exposed" => 1,
                "from_player_weathered" => 2,
                "from_player_oxidized" => 3,
                _ => 0,
            };
            m.ai.x.t1 = m.age + oxidize_ticks(rng);
        }
        Special::ZombieNautilus => {
            // 暖かい浅い海はサンゴの姿
            let tags = spawn::biome_tags_at(shared, [m.pos[0].floor() as i32, m.pos[1].floor() as i32, m.pos[2].floor() as i32]).map(|t| t.to_vec()).unwrap_or_default();
            let has = |t: &str| tags.iter().any(|x| x == t);
            m.ai.x.prop = (ev == "entity_spawned" && has("ocean") && has("warm") && !has("deep")) as i32;
        }
        Special::Nautilus => {
            if ev == "entity_born" || ev == "spawn_wild_baby" || (ev == "entity_spawned" && rng.f32() < 0.1) {
                if let Some(b) = m.def().baby.as_ref() {
                    m.baby_ticks = b.duration * 20;
                }
            }
        }
        Special::CamelHusk => {
            if ev == "spawn_with_rider" {
                m.ai.x.st = 1; // tick_one が乗せる
            }
        }
        Special::SulfurCube => {
            set_flag(m, F_RENDERS_INVIS, true);
            let small = ev == "entity_born" || ev == "spawn_small" || (ev == "entity_spawned" && rng.f32() < 0.05);
            m.variant = if small { 1 } else { 2 };
            if small {
                m.baby_ticks = 1200 * 20;
            }
            sulfur_size(m);
        }
        _ => {}
    }
}

/// 銅のゴーレムが錆びる間（copper_oxidizing の timer 25200〜27600 秒）
fn oxidize_ticks(rng: &mut Rng) -> u64 {
    if super::newmob::fast() {
        200
    } else {
        rng.range(25200, 27600) as u64 * 20
    }
}

/// 硫黄キューブの大きさ（中 0.98・小 0.49。体力 8・4）
fn sulfur_size(m: &mut Mob) {
    if m.variant == 1 {
        m.health = m.health.min(4.0);
    }
}

pub fn max_health(m: &Mob) -> Option<f32> {
    match m.def().special {
        Special::SulfurCube if m.variant == 1 => Some(4.0),
        _ => None,
    }
}

pub fn load(m: &mut Mob, c: &Compound) {
    match m.def().special {
        Special::Creaking | Special::SulfurCube => set_flag(m, F_RENDERS_INVIS, true),
        Special::Bogged => set_flag(m, F_SHEARED, m.sheared),
        Special::CopperGolem => m.ai.x.t1 = m.age + oxidize_ticks(&mut Rng::new()),
        Special::WanderingTrader => {
            m.variant = 0;
            m.ai.x.t1 = m.age + c.int("KaroDespawnIn").map(|x| x as u64).unwrap_or(2400 * 20);
        }
        _ => {}
    }
}

pub fn save(m: &Mob, c: &mut Compound) {
    if m.def().special == Special::WanderingTrader {
        c.insert("KaroDespawnIn", crate::proto::nbt::Value::Int(m.ai.x.t1.saturating_sub(m.age) as i32));
    }
}

/// 殴られた（true = ふつうの逃げる・仕返しをしない）
pub fn on_hurt(m: &mut Mob, by: Option<ConnId>) -> bool {
    match m.def().special {
        Special::WanderingTrader => {
            // become_scared: つないだラマへ怒りを伝える（minecraft:scared の angry。5 秒）
            if let (Some(p), Ok(mut v)) = (by, SCARED.lock()) {
                v.push((m.rid, p));
            }
            false
        }
        // 仕返しも逃げもしない（creaking.json に hurt_by_target・panic が無い）。揺れるのは、心臓から出た物だけ（heart::struck）
        Special::Creaking => true,
        Special::Nautilus | Special::ZombieNautilus => {
            // hurt_by_target → become_angry（20 秒）
            if let Some(p) = by {
                if !m.tamed {
                    m.ai.target = Some(p);
                    m.ai.angry_until = m.age + 400;
                    m.ai.x.cd = 0;
                }
            }
            true
        }
        _ => false,
    }
}

/// モブに殴られた人への追加（なし。矢の効果は arrows.rs）
pub fn arrow_aux(id: &str) -> u8 {
    match id {
        "minecraft:bogged" => 26,  // 毒の矢
        "minecraft:parched" => 35, // 弱体化の矢
        _ => 0,
    }
}

/// 死んだ（mod.rs の on_death から）
pub fn on_death(m: &Mob) {
    if m.def().special == Special::WanderingTrader {
        if let Ok(mut v) = DIED.lock() {
            v.push((m.rid, m.pos));
        }
    }
}

/// 毎 tick（全体）: 死んだモブの片付け・行商人の怒り・つながれたラマ
pub fn tick(m: &mut Mobs, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox) {
    super::more2::trader_schedule(m, shared, sessions);
    zombify_all(m, shared, out);
    zconv_all(m, shared, out);
    let died = DIED.lock().map(|mut v| std::mem::take(&mut *v)).unwrap_or_default();
    for (rid, pos) in died {
        release_llamas(m, rid, Some([pos[0], pos[1] + 0.95, pos[2]]), out);
    }
    let scared = SCARED.lock().map(|mut v| std::mem::take(&mut *v)).unwrap_or_default();
    for (trader, p) in scared {
        // 行商人と、つないだラマが、怒り始めた時に mob.warning（BDS 1.26.70.3 12/24 bp/KaroSn1: 殴られた 2 tick 後に 3 回。狙えない
        // クリエイティブの人でも、殴るたびに鳴る）。怒りは行商人 5 秒・ラマ 10 秒（wandering_trader.json・trader_llama.json の angry）
        let seen = super::huntable(p);
        let Some(t) = m.list.get_mut(&trader).filter(|t| t.dead.is_none()) else { continue };
        if !seen || t.ai.angry_until <= t.age {
            send_to(out, &t.viewers, &super::voice(t, "mob.warning"));
        }
        t.ai.angry_until = t.age + 100;
        for l in m.list.values_mut() {
            if l.ai.x.tether == trader && l.dead.is_none() {
                if !seen || l.ai.target != Some(p) {
                    send_to(out, &l.viewers, &super::voice(l, "mob.warning"));
                }
                l.ai.target = Some(p);
                l.ai.angry_until = l.age + 200;
            }
        }
    }
    // つながれたラマ: 行商人へ引く（life.rs のリードと同じ: 4 より離れたら歩く）
    if m.tick % 5 == 0 {
        let tied: Vec<(u64, u64)> = m.list.values().filter(|x| x.ai.x.tether != 0 && x.ai.x.tether != RELEASED).map(|x| (x.rid, x.ai.x.tether)).collect();
        for (rid, holder) in tied {
            let hp = m.list.get(&holder).filter(|h| h.dead.is_none()).map(|h| h.pos);
            let Some(l) = m.list.get_mut(&rid) else { continue };
            let Some(hp) = hp else {
                untether(l);
                continue;
            };
            let d2 = ai::dist2(l.pos, hp);
            if d2 > 4.0 * 4.0 {
                let (dx, dz) = (hp[0] - l.pos[0], hp[2] - l.pos[2]);
                let len = (dx * dx + dz * dz).sqrt().max(0.01);
                l.vel[0] = dx / len * 0.25;
                l.vel[2] = dz / len * 0.25;
                l.ai.goal = Some((hp, 1.2));
            }
        }
    }
}

/// 放されたラマ（LeashHolder を -1 で送るための印）
const RELEASED: u64 = u64::MAX;

fn untether(l: &mut Mob) {
    l.ai.x.tether = RELEASED;
    set_flag(l, F_LEASHED, false);
    l.meta_dirty = true;
}

/// 行商人がいなくなった: つないだラマを放す（BDS: ActorEvent 63・LeashHolder -1）。at があれば（倒れた時）、1 頭ごとに、そこ（行商人の真ん中）で
/// リードの切れる音（BDS 1.26.70.3 12/24 bp/KaroSn1: 倒した行商人の 2 頭で 2 回）。去る時に鳴るかは測っていない
fn release_llamas(m: &mut Mobs, trader: u64, at: Option<[f32; 3]>, out: &mut Outbox) {
    for l in m.list.values_mut() {
        if l.ai.x.tether == trader {
            send_to(out, &l.viewers, &pk::actor_event(l.rid, 63, 1));
            if let Some(p) = at {
                send_to(out, &l.viewers, &mob_sound("lead.break", p, ""));
            }
            untether(l);
            if dbg() {
                eprintln!("残りのモブ: 行商人 {trader} のラマ {} を放した", l.rid);
            }
        }
    }
}

/// 1 体ずつ（newmob の tick から。生きているものだけ）
#[allow(clippy::too_many_arguments)]
pub fn tick_one(m: &mut Mobs, rid: u64, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, sky: i32) {
    let Some(mb) = m.list.get(&rid) else { return };
    let sp = mb.def().special;
    let now = m.tick;
    match sp {
        Special::WanderingTrader => trader_tick(m, rid, shared, sessions, out, rng),
        Special::PiglinBrute => brute_tick(m, rid, shared, out),
        Special::Zoglin => {
            if (now + rid) % 5 == 0 {
                hunt(m, rid, shared, sessions);
            }
        }
        Special::Nautilus | Special::ZombieNautilus => {
            if (now + rid) % 5 == 0 {
                hunt(m, rid, shared, sessions);
            }
            let mb = m.list.get_mut(&rid).unwrap();
            if mb.ai.target.is_some() && mb.ai.angry_until <= mb.age {
                mb.ai.target = None; // on_calm
            }
        }
        Special::Creaking => {
            if (now + rid) % 2 == 0 {
                creaking_tick(m, rid, shared, sessions, out);
            }
        }
        Special::CopperGolem => {
            copper_tick(m, rid, out, rng);
            super::more2::copper_tick(m, rid, shared, sessions, out, rng);
            super::more2::flush_drops(ents, shared, sessions, out);
        }
        Special::SulfurCube => super::more2::sulfur_tick(m, rid, shared, ents, sessions, out, rng),
        Special::HappyGhast => {
            ghast_tick(m, rid, sessions, out);
        }
        Special::CamelHusk => {
            let mb = m.list.get_mut(&rid).unwrap();
            if mb.ai.x.st == 1 {
                mb.ai.x.st = 0;
                camel_riders(m, rid, shared);
            }
        }
        _ => {}
    }
    let _ = (ents, sky);
}

/// 行商人: ラマを連れる・逃げる・薬・消える
fn trader_tick(m: &mut Mobs, rid: u64, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng) {
    let mb = &m.list[&rid];
    let (pos, dim, age, st) = (mb.pos, mb.dim, mb.age, mb.ai.x.st);
    if st == WT_NEED_LLAMAS {
        m.list.get_mut(&rid).unwrap().ai.x.st = 0;
        let Some(def) = super::tables().find("minecraft:trader_llama") else { return };
        for _ in 0..2 {
            let nid = m.spawn_ex(shared, def, [pos[0], pos[1] + 0.5, pos[2]], 0.0, true, Some("minecraft:from_wandering_trader"));
            if let Some(l) = m.list.get_mut(&nid) {
                l.dim = dim;
                l.ai.x.tether = rid;
                set_flag(l, F_LEASHED, true);
            }
        }
        // ラマを出したときの音（spawn_entity の spawn_sound の既定。2 頭で 1 回。BDS 1.26.70.3 12/23・par/OpVa）
        if let Some(x) = m.list.get_mut(&rid) {
            let at = x.center();
            x.first_sounds.push(("plop", at));
            let v = x.viewers.clone();
            super::send_to(out, &v, &super::mob_sound("plop", at, "minecraft:wandering_trader"));
        }
        if dbg() {
            eprintln!("残りのモブ: 行商人 {rid} がラマを 2 頭連れた");
        }
        return;
    }
    if (m.tick + rid) % 10 != 0 {
        return;
    }
    let tod = time_of_day(shared);
    let near_player = sessions.values().any(|s| s.state == State::InGame && s.dim == dim && ai::dist2(sfeet(s), pos) < 24.0 * 24.0);
    let mb = m.list.get_mut(&rid).unwrap();
    // 敵から離れている（avoid.rs。drink_potion の is_avoiding_mobs）
    let hunted = mb.ai.x.scared != 0;
    let invisible = mb.effects.has(crate::game::effects::INVISIBILITY);
    // 飲み終わり（1.6 秒）
    if mb.ai.x.st == WT_DRINKING {
        if age >= mb.ai.x.until {
            mb.ai.x.st = 0;
            let drank = mb.equipment.take();
            send_to(out, &mb.viewers, &crate::game::inventory::mob_equipment(rid, &None, 0, 0, &shared.tables));
            match drank.map(|s| (shared.tables.name(s.id).to_string(), s.meta)) {
                Some((n, meta)) if n == "minecraft:potion" => {
                    // 透明化 3 分（7）・8 分（8）
                    let ticks = if meta == 8 { 9600 } else { 3600 };
                    mb.add_effect(crate::game::effects::INVISIBILITY, 0, ticks, true, out);
                }
                Some((n, _)) if n == "minecraft:milk_bucket" => {
                    mb.remove_effect(crate::game::effects::INVISIBILITY, out);
                }
                _ => {}
            }
        }
        return;
    }
    let drink = if hunted && !invisible {
        // drink_potion: 夕方（12000〜18000）は 8・ほかは 7
        Some(("minecraft:potion", if (12000..18000).contains(&tod) { 8 } else { 7 }))
    } else if !hunted && invisible && !(12000..24000).contains(&tod) {
        // drink_milk: 昼で見えない・逃げていない
        Some(("minecraft:milk_bucket", 0))
    } else {
        None
    };
    if let Some((item, meta)) = drink {
        mb.equipment = stack_of(shared, item, meta);
        mb.ai.x.st = WT_DRINKING;
        mb.ai.x.until = age + 32;
        send_to(out, &mb.viewers, &crate::game::inventory::mob_equipment(rid, &mb.equipment, 0, 0, &shared.tables));
        send_to(out, &mb.viewers, &said(mb, "drink", mb.eye()));
        return;
    }
    // 消える（despawn: start_despawn の後・24 より近くに人がいない）
    if age >= mb.ai.x.t1 && !near_player {
        if dbg() {
            eprintln!("残りのモブ: 行商人 {rid} が去った");
        }
        release_llamas(m, rid, None, out);
        // remove_child_entities: つないでいたラマも消える
        let kids: Vec<u64> = m.list.values().filter(|x| x.def().id == "minecraft:trader_llama" && ai::dist2(x.pos, pos) < 16.0 * 16.0 && x.name.is_none() && !x.tamed).map(|x| x.rid).collect();
        m.remove(shared, rid, out);
        for k in kids {
            m.remove(shared, k, out);
        }
    }
    let _ = rng;
}

/// ピグリンブルート: オーバーワールド・エンドで震え、15 秒でゾンビピグリン
fn brute_tick(m: &mut Mobs, rid: u64, shared: &Shared, out: &mut Outbox) {
    zombify_tick(m, rid, shared, out);
}

/// ネザーの外で震え、15 秒（300 tick）でゾンビ化する種類（ピグリン・ピグリンブルート・ホグリン）。
/// (変わる先, 音)。BDS の piglin/piglin_brute/hoglin.json の become_zombie
fn zombify_into(id: &str) -> Option<(&'static str, &'static str)> {
    match id {
        "minecraft:piglin" | "minecraft:piglin_brute" => Some(("minecraft:zombie_pigman", "converted_to_zombified")),
        "minecraft:hoglin" => Some(("minecraft:zoglin", "mob.hoglin.converted_to_zombified")),
        _ => None,
    }
}

/// ピグリン・ホグリンのゾンビ化（more::tick から毎 tick。ブルートは brute_tick から）
fn zombify_all(m: &mut Mobs, shared: &Shared, out: &mut Outbox) {
    let list: Vec<u64> = m
        .list
        .values()
        .filter(|x| x.dead.is_none() && x.stand.is_none() && x.hang.is_none() && matches!(x.def().id.as_str(), "minecraft:piglin" | "minecraft:hoglin"))
        .map(|x| x.rid)
        .collect();
    for rid in list {
        zombify_tick(m, rid, shared, out);
    }
}

/// ゾンビの仲間の変化（bp の zombie・husk・drowned・frostbite.json の transformation。粉雪の変化は 1.26.70 から）。
/// (水の中か（false = 粉雪の中）) → (変わる先, 音, 入ってから震え始めるまでの秒)。震え始めてから 15 秒で変わる。
fn zconv_into(id: &str, wet: bool) -> Option<(&'static str, &'static str, u64)> {
    Some(match (id, wet) {
        ("minecraft:zombie", true) => ("minecraft:drowned", "convert_to_drowned", 30),
        ("minecraft:husk", true) => ("minecraft:zombie", "mob.husk.convert_to_zombie", 30),
        ("minecraft:frostbite", true) => ("minecraft:zombie", "convert_to_zombie", 30),
        ("minecraft:zombie", false) => ("minecraft:frostbite", "convert_to_frostbite", 7),
        // ハスクは粉雪でもまずゾンビになる（BDS 1.26.70.3: 22 秒でゾンビ・もう 22 秒でフロストバイト）
        ("minecraft:husk", false) => ("minecraft:zombie", "mob.husk.convert_to_zombie", 7),
        // スケルトン → ストレイ: 入るとすぐ震え、20 秒（skeleton.json の in_powder_snow。BDS 1.26.70.3 で 400 tick）
        ("minecraft:skeleton", false) => ("minecraft:stray", "convert_to_stray", 0),
        ("minecraft:drowned", false) => ("minecraft:zombie", "convert_to_zombie", 7),
        _ => return None,
    })
}

/// 変化の途中（モブ → (水の中か, 震え始める age, 変わる age)）
static ZCONV: std::sync::Mutex<Vec<(u64, bool, u64, u64)>> = std::sync::Mutex::new(Vec::new());

/// ゾンビの仲間の変化（more::tick から。10 tick に 1 回見る）:
/// 頭まで水の中（is_underwater）か、体が粉雪の中（革の防具なし）に居続けると、時間のあと震えて（15 秒）別の種類になる。
/// 震え始める前に出れば取りやめ（stop_transforming）。震え始めたら止まらない。手の物・名前・子供はそのまま（preserve_equipment）。
fn zconv_all(m: &mut Mobs, shared: &Shared, out: &mut Outbox) {
    if m.tick % 10 != 0 {
        return;
    }
    let list: Vec<u64> = m
        .list
        .values()
        .filter(|x| x.dead.is_none() && matches!(x.def().id.as_str(), "minecraft:zombie" | "minecraft:husk" | "minecraft:drowned" | "minecraft:frostbite" | "minecraft:skeleton"))
        .map(|x| x.rid)
        .collect();
    let mut st = ZCONV.lock().unwrap();
    st.retain(|e| list.contains(&e.0));
    for rid in list {
        let (id, pos, dim, h, age) = {
            let mb = &m.list[&rid];
            (mb.def().id.clone(), mb.pos, mb.dim, mb.head(), mb.age)
        };
        let cell = |y: f32| [pos[0].floor() as i32, y.floor() as i32, pos[2].floor() as i32];
        let t = m.terrain_in(dim);
        // is_underwater: 目の高さが水の中
        let wet = t.is_water(shared, cell(pos[1] + h));
        // 粉雪の中で、革の防具を 1 つも着ていない（has_equipment_tag armor leather_tier の否定）
        let snow = !wet && {
            let b = t.block(shared, cell(pos[1] + 0.1));
            shared.blocks.by_hash(b).is_some_and(|x| x.name == "minecraft:powder_snow")
                && !m.list[&rid].gear.as_ref().is_some_and(|g| g.armor.iter().flatten().any(|a| shared.tables.name(a.id).trim_start_matches("minecraft:").starts_with("leather_")))
        };
        let cur = st.iter().position(|e| e.0 == rid);
        if let Some(i) = cur {
            let (_, w, shake_at, done_at) = st[i];
            if age < shake_at {
                // まだ震えていない: 出たら取りやめ
                if (w && !wet) || (!w && !snow) {
                    st.remove(i);
                    if let Some(mb) = m.list.get_mut(&rid) {
                        set_flag(mb, F_SHAKING, false);
                    }
                }
                continue;
            }
            if age < done_at {
                if let Some(mb) = m.list.get_mut(&rid) {
                    set_flag(mb, F_SHAKING, true);
                }
                continue;
            }
            st.remove(i);
            let Some((into, sound, _)) = zconv_into(&id, w) else { continue };
            let Some(def) = super::tables().find(into) else { continue };
            let mb = &m.list[&rid];
            let (yaw, eq, name, baby, gear) = (mb.yaw, mb.equipment.clone(), mb.name.clone(), mb.baby_ticks, mb.gear.clone());
            let viewers = mb.viewers.clone();
            m.remove(shared, rid, out);
            let nid = m.spawn_ex(shared, def, pos, yaw, true, None);
            let mut at = pos;
            if let Some(z) = m.list.get_mut(&nid) {
                z.dim = dim;
                z.equipment = eq;
                if gear.is_some() {
                    z.gear = gear;
                }
                z.name = name;
                z.baby_ticks = baby;
                z.on_ground = true;
                z.meta_dirty = true;
                at[1] += z.size().1 * 0.5;
            }
            send_to(out, &viewers, &mob_sound(sound, at, ""));
            if dbg() {
                eprintln!("残りのモブ: {rid}（{id}）が {into} {nid} になった");
            }
            continue;
        }
        let Some((_, _, secs)) = (if wet { zconv_into(&id, true) } else if snow { zconv_into(&id, false) } else { None }) else { continue };
        let secs = if super::newmob::fast() { 2 } else { secs };
        // スケルトンだけは震えている間も出れば取りやめ（shake_at を変わる時に置く。震えの印は下の set_flag）
        if id == "minecraft:skeleton" {
            if let Some(mb) = m.list.get_mut(&rid) {
                set_flag(mb, F_SHAKING, true);
            }
            st.push((rid, wet, age + 400, age + 400));
            continue;
        }
        st.push((rid, wet, age + secs * 20, age + secs * 20 + if super::newmob::fast() { 40 } else { 300 }));
    }
}

/// BDS で見たもの（1.26.66）: 出てすぐ震え（flag 40）、300 tick で新しいモブが AddActor（手の物・名前・子供はそのまま、
/// 体力は新しいモブの満タン）→ 古いモブを RemoveActor → 音（ent は空・位置は体の真ん中）
fn zombify_tick(m: &mut Mobs, rid: u64, shared: &Shared, out: &mut Outbox) {
    let mb = m.list.get_mut(&rid).unwrap();
    let Some((into, sound)) = zombify_into(&mb.def().id) else { return };
    // environment_sensor: in_nether なら止める（stop_zombification_event）
    if mb.dim == 1 {
        mb.ai.x.t1 = 0;
        set_flag(mb, F_SHAKING, false);
        return;
    }
    if mb.ai.x.t1 == 0 {
        mb.ai.x.t1 = mb.age + 300;
        set_flag(mb, F_SHAKING, true);
        return;
    }
    if mb.age < mb.ai.x.t1 {
        return;
    }
    // become_zombie（transformation: preserve_equipment・keep_level）
    let Some(def) = super::tables().find(into) else { return };
    let (pos, yaw, dim, eq, name, baby) = (mb.pos, mb.yaw, mb.dim, mb.equipment.clone(), mb.name.clone(), mb.baby_ticks);
    let viewers = mb.viewers.clone();
    // 防具は引き継ぎ（拾って着けた印ごと）、持ち物と左手の物はその場に落とす（drop_inventory）。前は防具も拾った物も消えていた
    let mut gear = mb.gear.take();
    let bag = mb.inv.take().into_iter().flatten().flatten().chain(gear.as_mut().and_then(|g| g.off.take()));
    super::newmob::pending_items().extend(bag.map(|st| (dim, st, [pos[0], pos[1] + 0.5, pos[2]])));
    m.remove(shared, rid, out);
    let nid = m.spawn_ex(shared, def, pos, yaw, true, None);
    let mut at = pos;
    if let Some(z) = m.list.get_mut(&nid) {
        z.dim = dim;
        z.equipment = eq;
        if gear.is_some() {
            z.gear = gear;
            super::gear::refresh(z, &shared.tables);
        }
        z.name = name;
        z.baby_ticks = baby;
        z.on_ground = true;
        z.meta_dirty = true;
        at[1] += z.size().1 * 0.5;
    }
    send_to(out, &viewers, &mob_sound(sound, at, ""));
    if dbg() {
        eprintln!("残りのモブ: {rid} が {into} {nid} になった");
    }
}

/// 狙うモブを探す（ゾグリン: ゾグリン・クリーパー以外 16・オウムガイ: フグ 25）
fn hunt(m: &mut Mobs, rid: u64, shared: &Shared, sessions: &HashMap<ConnId, Session>) {
    let mb = &m.list[&rid];
    let (pos, dim, sp) = (mb.pos, mb.dim, mb.def().special);
    if let Some(p) = mb.ai.x.prey {
        let alive = m.list.get(&p).filter(|t| t.dead.is_none() && t.health > 0.0 && t.dim == dim && ai::dist2(t.pos, pos) < 32.0 * 32.0).map(|t| t.pos);
        let mb = m.list.get_mut(&rid).unwrap();
        match alive {
            Some(tp) => mb.ai.x.spot = Some(tp),
            None => {
                mb.ai.x.prey = None;
                mb.ai.x.spot = None;
                mb.ai.goal = None;
            }
        }
        return;
    }
    if mb.ai.target.is_some() || mb.is_baby() || mb.tamed || mb.leash.is_some() {
        return;
    }
    let range = if sp == Special::Zoglin { 16.0 } else { 25.0 };
    // ゾグリンは人も同じ列で見る（いちばん近い、見える相手。must_see）。近くに人がいればそちら（ai.rs）
    let eye = mb.eye();
    let man = if sp == Special::Zoglin { sessions.values().filter(|s| live(s) && s.dim == dim).map(|s| ai::dist2(s.position, eye)).fold(f32::MAX, f32::min) } else { f32::MAX };
    let mut found: Vec<(f32, u64, [f32; 3], [f32; 3])> = m
        .list
        .values()
        .filter(|t| t.rid != rid && t.dim == dim && t.dead.is_none() && t.stand.is_none() && t.hang.is_none() && ai::dist2(t.pos, pos) < range * range && (t.pos[1] - pos[1]).abs() < 8.0)
        .filter(|t| {
            let d = t.def();
            if d.vehicle.is_some() || t.boss {
                return false;
            }
            match sp {
                Special::Zoglin => !d.families.iter().any(|f| f == "zoglin" || f == "creeper") && d.families.iter().any(|f| f == "mob"),
                _ => d.families.iter().any(|f| f == "pufferfish"),
            }
        })
        .map(|t| (ai::dist2(t.eye(), eye), t.rid, t.pos, t.eye()))
        .filter(|t| t.0 < man)
        .collect();
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    let found = found.into_iter().take(4).find(|t| sp != Special::Zoglin || clear_line(m.terrain_in(dim), shared, eye, t.3)).map(|t| (t.1, t.2));
    if let Some((t, tp)) = found {
        let mb = m.list.get_mut(&rid).unwrap();
        mb.ai.x.prey = Some(t);
        mb.ai.x.spot = Some(tp);
        if dbg() {
            eprintln!("残りのモブ: {} {rid} が {t} を狙う", mb.def().id);
        }
    }
}

/// クリーキング: 見られているか（looked_at: 視野 120 度・間に物がない。中立は 12 以内。敵対の間は 24 以内で、頭にくり抜いたカボチャを
/// 被った人は見ていることにならない。12/25 まではどちらも 12 で、カボチャの人はいつも外していた）
fn creaking_tick(m: &mut Mobs, rid: u64, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox) {
    let mb = &m.list[&rid];
    let (pos, dim, h, state) = (mb.pos, mb.dim, mb.def().height, mb.ai.x.prop);
    if matches!(state, CR_TWITCHING | CR_CRUMBLING) {
        return;
    }
    let radius = if state == CR_NEUTRAL { 12.0 } else { 24.0 };
    let parts = [[pos[0], pos[1] + h - 0.2, pos[2]], [pos[0], pos[1] + h * 0.5, pos[2]], [pos[0], pos[1] + 0.5, pos[2]]];
    // 見ている人（先に調べる: 地形を借りるため）
    let mut seers: Vec<(ConnId, bool)> = vec![];
    {
        let terrain = m.terrain_in(dim);
        for (&id, s) in sessions.iter() {
            if !live(s) || s.dim != dim {
                continue;
            }
            // 頭にくり抜いたカボチャ
            if state != CR_NEUTRAL && s.inv.armor.first().cloned().flatten().is_some_and(|a| shared.tables.name(a.id) == "minecraft:carved_pumpkin") {
                continue;
            }
            let eye = s.position;
            let (yaw, pitch) = (s.yaw.to_radians(), s.pitch.to_radians());
            let look = [-yaw.sin() * pitch.cos(), -pitch.sin(), yaw.cos() * pitch.cos()];
            let seen = parts.iter().any(|p| {
                let v = [p[0] - eye[0], p[1] - eye[1], p[2] - eye[2]];
                let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
                if l > radius {
                    return false;
                }
                // field_of_view 120: 見ている向きから 60 度以内
                l < 0.01 || ((v[0] * look[0] + v[1] * look[1] + v[2] * look[2]) / l > 0.5 && clear_line(terrain, shared, eye, *p))
            });
            seers.push((id, seen));
        }
    }
    let mb = m.list.get_mut(&rid).unwrap();
    // どの音も足元で鳴る（BDS 1.26.70.3 12/24 bp/KaroSn1・KaroCh1）
    let sound = |mb: &Mob, out: &mut Outbox, s: &str| send_to(out, &mb.viewers, &said(mb, s, mb.pos));
    match state {
        CR_NEUTRAL => {
            // looked_at（12・見られたら become_hostile。狙いはその人）
            if let Some(&(id, _)) = seers.iter().find(|x| x.1) {
                mb.ai.x.prop = CR_OBSERVED;
                mb.ai.target = Some(id);
                mb.ai.goal = None;
                mb.ai.path.clear();
                set_flag(mb, F_ROT_BLOCKED, true);
                mb.meta_dirty = true;
                sound(mb, out, "activate");
            }
        }
        _ => {
            let tgt = mb.ai.target.and_then(|id| sessions.get(&id).map(|s| (s, id)));
            let far = tgt.is_none_or(|(s, _)| !live(s) || s.dim != dim || ai::dist2(sfeet(s), pos) > 24.0 * 24.0);
            if far {
                // become_neutral
                mb.ai.x.prop = CR_NEUTRAL;
                mb.ai.target = None;
                set_flag(mb, F_ROT_BLOCKED, false);
                mb.meta_dirty = true;
                sound(mb, out, "deactivate");
                return;
            }
            let seen = seers.iter().any(|x| x.1);
            if seen && state == CR_UNOBSERVED {
                mb.ai.x.prop = CR_OBSERVED;
                mb.ai.goal = None;
                mb.ai.path.clear();
                mb.vel[0] = 0.0;
                mb.vel[2] = 0.0;
                set_flag(mb, F_ROT_BLOCKED, true);
                mb.meta_dirty = true;
                sound(mb, out, "freeze");
            } else if !seen && state == CR_OBSERVED {
                mb.ai.x.prop = CR_UNOBSERVED;
                set_flag(mb, F_ROT_BLOCKED, false);
                mb.meta_dirty = true;
                sound(mb, out, "unfreeze");
            }
        }
    }
}

/// 銅のゴーレム: 錆びる
fn copper_tick(m: &mut Mobs, rid: u64, out: &mut Outbox, rng: &mut Rng) {
    let mb = m.list.get_mut(&rid).unwrap();
    let waxed = mb.ai.x.props2[1] != 0;
    if waxed || mb.ai.x.props2[0] >= 3 || mb.age < mb.ai.x.t1 {
        return;
    }
    mb.ai.x.props2[0] += 1;
    mb.ai.x.t1 = mb.age + oxidize_ticks(rng);
    mb.meta_dirty = true;
    let _ = out;
    if dbg() {
        eprintln!("残りのモブ: 銅のゴーレム {rid} が錆びた（{}）", mb.ai.x.props2[0]);
    }
}

/// ハッピーガスト: 上に人が立つと止まる（entity_sensor → become_immobile・become_mobile。happy_ghast.json: 高さ 4.5 を中心に、
/// 横 3.0・縦 1.5 に入ると止まり、横 3.5・縦 2.0 から誰もいなくなると動く）。
/// 止まっている間は、立てる印（is_collidable = FlagsTwo の 57）・movement 0・向きは近い東西南北（rotation_axis_aligned）。
/// BDS 1.26.70.3 は降りた次の tick に全部そろう（12/23）。前は印 57 が無く、乗っても背中をすり抜けて落ちた
fn ghast_tick(m: &mut Mobs, rid: u64, sessions: &HashMap<ConnId, Session>, out: &mut Outbox) {
    let mb = m.list.get_mut(&rid).unwrap();
    // 初めて動く所を家にする
    if mb.ai.x.fly.home.is_none() {
        super::fly::settle(mb);
    }
    if mb.is_baby() || mb.dead.is_some() {
        return;
    }
    // ゴーグルを上げる音（ride.rs の dismount_in から 2 tick 後）
    if mb.ai.x.fly.detach_at != 0 && mb.age >= mb.ai.x.fly.detach_at {
        mb.ai.x.fly.detach_at = 0;
        send_to(out, &mb.viewers, &said(mb, "detach", mb.pos));
    }
    let (pos, dim, still) = (mb.pos, mb.dim, mb.ai.x.prop == 0);
    let (rh, rv) = if still { (3.5, 2.0) } else { (3.0, 1.5) };
    let on_top = sessions.values().any(|s| {
        let f = sfeet(s);
        s.state == State::InGame && !s.dead && s.game_mode != 6 && s.dim == dim && s.body.riding.is_none() && ghast_top(pos, f, rh, rv)
    });
    ghast_hold(mb, on_top, out);
}

/// 上に人が立った（on_top）・いなくなった: 立てる印・movement・向きを変える。もうその形なら何もしない。
/// 降りた時はすぐ呼ぶ（ride.rs の dismount_in。行動パックの on_passenger_dismount も、降りたらすぐ on_player_detected_above を起こす）
pub(super) fn ghast_hold(mb: &mut Mob, on_top: bool, out: &mut Outbox) {
    if on_top == (mb.ai.x.prop == 0) || mb.is_baby() || mb.dead.is_some() {
        return;
    }
    mb.ai.x.prop = !on_top as i32;
    for f in F_STILL {
        set_flag(mb, f, on_top);
    }
    mb.meta_dirty = true;
    let base = mb.move_speed.unwrap_or(mb.def().speed);
    let v = if on_top { 0.0 } else { base };
    send_to(out, &mb.viewers, &pk::update_attributes(mb.rid, &[pk::Attr { name: "minecraft:movement", min: 0.0, max: f32::MAX, value: v, default: v }], 0));
    if on_top {
        mb.vel = [0.0; 3];
        super::fly::head_for(mb, None);
        mb.ai.goal = None;
        mb.ai.look_at = None;
        mb.yaw = super::ai::wrap((mb.yaw / 90.0).round() * 90.0);
        mb.head_yaw = mb.yaw;
    }
}

/// 止まっている間の印（BDS 1.26.70.3: FlagsTwo の 54・56・57）: 体の向きを変えない 118・東西南北に合わせる 120・上に立てる 121
const F_STILL: [u32; 3] = [118, 120, 121];

/// 人（足もと f）の体の箱が、ガスト（位置 g）の上の見張りの箱に触れているか（BDS 1.26.70.3 12/23 par/bp/KaroGhC:
/// 横は 3.2 で入り 3.35 で入らない・3.7 まで残り 3.9 で外れる。角も丸くない。縦は足もと 1.4〜5.9 で入り、6.3 まで残る）
fn ghast_top(g: [f32; 3], f: [f32; 3], rh: f32, rv: f32) -> bool {
    let y = f[1] - g[1];
    (f[0] - g[0]).abs() < rh + 0.3 && (f[2] - g[2]).abs() < rh + 0.3 && y < 4.5 + rv && y + 1.8 > 4.5 - rv
}

#[cfg(test)]
mod ghast_tests {
    use super::ghast_top;
    #[test]
    fn sensor_like_bds() {
        let t = |x: f32, y: f32, z: f32, rh, rv| ghast_top([0.0; 3], [x, y, z], rh, rv);
        for (x, y, on) in [(3.2, 4.0, true), (3.35, 4.0, false), (0.0, 5.9, true), (0.0, 6.1, false), (2.9, 1.0, false), (2.9, 1.4, true)] {
            assert_eq!(t(x, y, 0.0, 3.0, 1.5), on, "入る {x} {y}");
        }
        for (x, y, z, on) in [(3.7, 4.0, 0.0, true), (3.9, 4.0, 0.0, false), (3.4, 4.0, 3.4, true), (0.0, 6.3, 0.0, true), (0.0, 6.7, 0.0, false)] {
            assert_eq!(t(x, y, z, 3.5, 2.0), on, "残る {x} {y} {z}");
        }
    }
}

/// ラクダハスクに乗る（spawn_with_rider: 前にハスク・後ろに乾いたスケルトン）
fn camel_riders(m: &mut Mobs, rid: u64, shared: &Shared) {
    let mb = &m.list[&rid];
    let (pos, dim, yaw) = (mb.pos, mb.dim, mb.yaw);
    for (i, id) in ["minecraft:husk", "minecraft:parched"].iter().enumerate() {
        let Some(def) = super::tables().find(id) else { continue };
        let nid = m.spawn_ex(shared, def, [pos[0], pos[1] + 1.4, pos[2]], yaw, false, Some("minecraft:entity_spawned"));
        if let Some(r) = m.list.get_mut(&nid) {
            r.dim = dim;
            r.mount = Some(rid);
            r.ai.x.cd2 = i as u64; // 席（0 前・1 後ろ）
        }
    }
    if let Some(c) = m.list.get_mut(&rid) {
        c.saddled = false;
    }
}

/// ラクダハスクの席（ride.rs の mob_riders から）: (上・前後, リンクの型)
pub fn seat(vehicle: &Mob, rider: &Mob) -> Option<([f32; 2], u8)> {
    if vehicle.def().special != Special::CamelHusk {
        return None;
    }
    let back = rider.ai.x.cd2 == 1;
    Some(([1.4, if back { -0.5 } else { 0.5 }], if back { 2 } else { 1 }))
}

/// 考え（critters::think から）。振る舞いを持っていれば true
pub fn think(m: &mut Mob, c: &mut Ctx) -> bool {
    if super::more2::think(m, c) {
        return true;
    }
    let sp = m.def().special;
    let d = m.def();
    match sp {
        Special::Creaking => match m.ai.x.prop {
            CR_OBSERVED | CR_TWITCHING | CR_CRUMBLING => {
                // immobile: 動かない・向きも変えない
                m.ai.goal = None;
                m.ai.path.clear();
                m.ai.look_at = None;
                m.vel[0] = 0.0;
                m.vel[2] = 0.0;
                true
            }
            CR_UNOBSERVED => {
                // melee_box_attack（2 秒おき）
                let tgt = m.ai.target.and_then(|id| c.players.iter().find(|p| p.id == id && p.targetable)).cloned();
                if let Some(p) = tgt {
                    // 心臓から 32 より外の相手は、ふちまで追う
                    if let Some(to) = super::heart::edge(m, p.feet) {
                        ai::go_to(m, c, to, 1.0);
                        return true;
                    }
                    ai::chase_and_hit(m, c, &p);
                    if m.ai.attack_cd > 0 && m.ai.attack_cd < 20 {
                        m.ai.attack_cd += 20;
                    }
                }
                true
            }
            _ => false,
        },
        Special::Zoglin | Special::Nautilus | Special::ZombieNautilus => {
            if m.ai.target.is_some() {
                return false;
            }
            let (Some(prey), Some(s)) = (m.ai.x.prey, m.ai.x.spot) else { return false };
            let h = ((s[0] - m.pos[0]).powi(2) + (s[2] - m.pos[2]).powi(2)).sqrt();
            m.ai.look_at = Some([s[0], s[1] + 0.5, s[2]]);
            let reach = d.width / 2.0 + 1.3;
            if h <= reach && (s[1] - m.pos[1]).abs() < 1.5 {
                m.ai.goal = None;
                m.ai.path.clear();
                if m.ai.attack_cd == 0 {
                    m.ai.attack_cd = if sp == Special::Zoglin { 20 } else { 80 };
                    let dmg = zoglin_damage(m, c.rng.f32()).unwrap_or(d.attack);
                    c.actions.push(Action::New { mob: m.rid, act: super::newmob::Act::MobHit(prey, dmg) });
                    if dbg() {
                        eprintln!("残りのモブ: {} {} が {prey} を襲う", d.id, m.rid);
                    }
                }
            } else if sp != Special::Zoglin && c.t.is_water(c.sh, [m.pos[0].floor() as i32, (m.pos[1] + 0.3).floor() as i32, m.pos[2].floor() as i32]) {
                // 水の中は道を探さずまっすぐ泳ぐ（navigation.swim）
                m.ai.goal = None;
                m.ai.path.clear();
                let v = [s[0] - m.pos[0], s[1] - m.pos[1], s[2] - m.pos[2]];
                let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(0.01);
                let sp = 0.12 * if m.ai.angry_until > m.age { 1.6 } else { 1.2 };
                m.vel = v.map(|x| x / l * sp);
            } else {
                ai::go_to(m, c, s, if sp == Special::Zoglin { 1.15 } else { 1.2 });
            }
            true
        }
        Special::WanderingTrader if m.ai.x.st == WT_DRINKING => {
            // 飲んでいる間は止まる（speed_modifier -0.2）
            m.ai.goal = None;
            m.ai.path.clear();
            true
        }
        Special::HappyGhast if !m.is_baby() && (m.ai.x.prop == 0 || m.rider.is_some()) => {
            m.ai.goal = None;
            m.vel = [0.0; 3];
            // 乗る前に見ていた所（ハーネスや雪玉を持っていた人）を忘れる。残っていると、降りたとたんに首と体がそこへ回った
            // （BDS 1.26.70.3 は東西南北に合わせて止まったまま。12/23 par/bp/KaroGhC）
            m.ai.look_at = None;
            true
        }
        // 雪玉（ハーネスの無いものはハーネスでも）を持つ人へ寄り、7 で止まる（happy_ghast.json の float_tempt: within_radius 16・stop_distance 7）。
        // BDS 1.26.70.3（12/22 bp/Karo1545aS）: 14 離れた人へ寄り、足もとどうし 7.6 で止まる。20 では寄らない。
        // ハーネスつきはハーネスには寄らない。前は 10 以内・雪玉だけ・1 tick 0.02 だった。
        // ほかの間は漂う（float_wander）。大人には、人を見る動きも逃げる動きも無い
        Special::HappyGhast if !m.is_baby() => {
            let bare = m.decor.is_none();
            let near = c.players.iter().filter(|p| (p.held == "minecraft:snowball" || bare && p.held.ends_with("_harness")) && ai::dist2(m.pos, p.feet) < 256.0).min_by(|a, b| ai::dist2(m.pos, a.feet).total_cmp(&ai::dist2(m.pos, b.feet)));
            m.ai.look_at = None;
            if let Some(p) = near {
                m.ai.tempted = Some(p.id);
                m.ai.goal = None;
                let far = ai::dist2(m.pos, p.eye) > super::fly::TEMPT_STOP * super::fly::TEMPT_STOP;
                super::fly::head_for(m, far.then_some(p.eye));
                return true;
            }
            if m.ai.tempted.take().is_some() {
                super::fly::head_for(m, None);
                super::fly::settle(m); // on_stop_tempting
            }
            super::fly::roam(m, c, super::fly::Fly::Ghast);
            true
        }
        _ => false,
    }
}

/// 殴る間隔。子のホグリンは 0.75 秒（hoglin.json の hoglin_baby の cooldown_time 0.75。BDS 1.26.70.3 12/23 でも 15 tick・3 つの難しさで同じ）
pub fn melee_cd(m: &Mob) -> u32 {
    if m.is_baby() && m.def().id == "minecraft:hoglin" { 15 } else { m.def().melee_cd }
}

/// 自分から狙って、初めて殴るまでの待ち（BDS 1.26.70.3: ゾンビ・ハスクは出て 0.9〜1.05 秒。ホグリンの大人は出て 43〜48 tick・子は 16〜21。12/23）
pub fn first_hit(m: &Mob) -> u32 {
    match (m.def().id.as_str(), m.is_baby()) {
        ("minecraft:hoglin", false) => 40,
        ("minecraft:hoglin", true) => 13,
        _ => 14,
    }
}

/// 傷は端数つき（BDS 1.26.70.3: ホグリン 3.52〜6.87・ゾグリン 4.92〜7.55）。
/// ゾグリンの一撃（大人 3〜8・子 0.5）・ホグリン（3〜9・子 1）
pub fn zoglin_damage(m: &Mob, r: f32) -> Option<f32> {
    if m.def().id == "minecraft:hoglin" {
        // ホグリン: 大人 3〜9・子 1
        return Some(if m.is_baby() { 1.0 } else { 3.0 + r * 6.0 });
    }
    if m.def().special != Special::Zoglin {
        return None;
    }
    Some(if m.is_baby() { 0.5 } else { 3.0 + r * 5.0 })
}

/// metadata の足し（行商人のラマ: LeashHolder 37）
pub fn meta_count(m: &Mob) -> u32 {
    tether_meta(m) + super::more2::meta_count(m)
}

fn tether_meta(m: &Mob) -> u32 {
    (m.ai.x.tether != 0 && m.leash.is_none() && m.knot.is_none()) as u32
}

pub fn write_meta(m: &Mob, w: &mut Writer) {
    super::more2::write_meta(m, w);
    if tether_meta(m) == 0 {
        return;
    }
    w.varu32(37).varu32(7).u8(7);
    w.vari64(if m.ai.x.tether == RELEASED { -1 } else { m.ai.x.tether as i64 });
}

/// 触った（critters::interact から）。片付けたら true
pub fn interact(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, target: u64, out: &mut Outbox) -> bool {
    if super::more2::interact(ents, sessions, shared, id, target, out) {
        return true;
    }
    let Some(s) = sessions.get(&id) else { return false };
    let item = held(shared, s).to_string();
    let Some(mb) = ents.mobs.list.get_mut(&target) else { return false };
    let sp = mb.def().special;
    let pos = mb.center();
    match sp {
        // 刈る（bogged_shear.json）
        Special::Bogged if item == "minecraft:shears" && !mb.sheared => {
            mb.sheared = true;
            set_flag(mb, F_SHEARED, true);
            mb.meta_dirty = true;
            send_to(out, &mb.viewers, &said(mb, "shear", pos));
            let ctx = defs::LootCtx { killed_by_player: true, looting: 0, on_fire: false, color: 0, difficulty: shared.body.difficulty(), luck: 0 };
            let drops = super::tables().roll("loot_tables/entities/bogged_shear.json", &ctx, &shared.tables, &mut Rng::new());
            for st in drops {
                ents.spawn_item(shared, sessions, out, st, pos, [0.0, 0.2, 0.0], 10);
            }
            wear_held(sessions, shared, id);
            true
        }
        Special::CopperGolem => {
            let ox = mb.ai.x.props2[0];
            let waxed = mb.ai.x.props2[1] != 0;
            let axe = item.ends_with("_axe");
            let (ev, sound) = if item == "minecraft:honeycomb" && !waxed {
                mb.ai.x.props2[1] = 1;
                ("wax_on", "")
            } else if axe && waxed {
                mb.ai.x.props2[1] = 0;
                ("wax_off", "")
            } else if axe && ox > 0 {
                mb.ai.x.props2[0] = ox - 1;
                ("scrape", "")
            } else {
                return false;
            };
            let mut rng = Rng::new();
            mb.ai.x.t1 = mb.age + oxidize_ticks(&mut rng);
            mb.meta_dirty = true;
            send_to(out, &mb.viewers, &pk::animate(1, target, 0.0));
            // 蝋を塗る・はがす・錆を削る粒（BDS 1.26.70.3: 塗ると出来事 2030。体の真ん中）
            let code = match ev {
                "wax_on" => 2030,
                "wax_off" => 2031,
                _ => 2032,
            };
            send_to(out, &mb.viewers, &pk::level_event(code, mb.center(), 0));
            let _ = sound;
            if ev == "wax_on" {
                super::tame::use_one(sessions, id);
            } else {
                wear_held(sessions, shared, id);
            }
            if dbg() {
                eprintln!("残りのモブ: 銅のゴーレム {target} {ev}（錆 {}・蝋 {}）", mb.ai.x.props2[0], mb.ai.x.props2[1]);
            }
            true
        }
        // ハーネス（体の場所）を付ける
        Special::HappyGhast if item.ends_with("_harness") && mb.decor.is_none() && !mb.is_baby() => {
            mb.decor = stack_of(shared, &item, 0);
            super::fly::settle(mb);
            mb.meta_dirty = true; // 乗った人が動かす印（mod.rs GHAST_DRIVE）を送り直す
            send_to(out, &mb.viewers, &super::ride::body_packet(mb, &shared.tables));
            send_to(out, &mb.viewers, &said(mb, "armor.equip_generic", pos));
            mb.persistent = true;
            super::tame::use_one(sessions, id);
            true
        }
        // ハサミでハーネスを外す（誰も乗っていない時）
        Special::HappyGhast if item == "minecraft:shears" && mb.decor.is_some() && mb.rider.is_none() => {
            let h = mb.decor.take();
            super::fly::settle(mb);
            mb.meta_dirty = true;
            send_to(out, &mb.viewers, &super::ride::body_packet(mb, &shared.tables));
            // happy_ghast.json の interact: play_sounds・drop_item_y_offset 5・hurt_item 1（前は、音もハサミの傷も無かった）
            send_to(out, &mb.viewers, &said(mb, "armor.unequip_generic", pos));
            let at = [mb.pos[0], mb.pos[1] + 5.0, mb.pos[2]];
            if let Some(st) = h {
                ents.spawn_item(shared, sessions, out, st, at, [0.0, 0.2, 0.0], 10);
            }
            wear_held(sessions, shared, id);
            true
        }
        _ => false,
    }
}

/// 出来事（/event entity）。片付けたら true
pub fn on_event(m: &mut Mob, ev: &str) -> bool {
    let ev = ev.trim_start_matches("minecraft:");
    if super::raider::on_event(m, ev) {
        return true;
    }
    match (m.def().special, ev) {
        (Special::Bogged, "be_sheared") => {
            m.sheared = true;
            set_flag(m, F_SHEARED, true);
            true
        }
        (Special::CopperGolem, "oxidize_copper") => {
            m.ai.x.props2[0] = (m.ai.x.props2[0] + 1).min(3);
            m.meta_dirty = true;
            true
        }
        (Special::Creaking, "become_hostile" | "become_neutral") => {
            m.ai.x.prop = if ev == "become_neutral" { CR_NEUTRAL } else { CR_OBSERVED };
            set_flag(m, F_ROT_BLOCKED, ev != "become_neutral");
            m.meta_dirty = true;
            true
        }
        (Special::Creaking, "start_twitching") => {
            super::heart::twitch(m, super::heart::TWITCH);
            true
        }
        (Special::Creaking, "crumble" | "crumble_and_notify_creaking_heart") => {
            super::heart::twitch(m, 0);
            true
        }
        (Special::Creaking, "increment_swaying_ticks" | "damaged_by_entity" | "damaged_by_player") => {
            super::heart::sway(m, ev == "damaged_by_player");
            true
        }
        (Special::Bee, "collected_nectar") => {
            m.ai.x.flag = true;
            m.ai.x.prop = 1;
            m.ai.x.crops = 0;
            m.meta_dirty = true;
            true
        }
        (_, "become_pregnant" | "go_lay_egg" | "laid_egg") if m.def().id == super::turtle::ID => super::turtle::event(m, ev),
        (_, "born_screamer" | "born_default") if m.def().id == super::goat::ID => {
            super::goat::set_screamer(m, ev == "born_screamer");
            true
        }
        // 子が大人になる（次の tick に life.rs が育てる）
        (_, "ageable_grow_up" | "grow_up") if m.baby_ticks > 0 => {
            m.baby_ticks = 1;
            true
        }
        (_, "start_exploding" | "start_exploding_forced") if m.def().id == "minecraft:creeper" => {
            m.ai.lit = true;
            true
        }
        // TNT 付きトロッコの導火線（tnt_minecart.json。BDS 1.26.70.3 12/24 bp/KaroFw1: on_prime から 80 tick で爆発）
        (_, "on_prime" | "on_instant_prime") if m.def().id == "minecraft:tnt_minecart" => {
            m.ai.fuse = if ev == "on_prime" { super::cart::TNT_FUSE } else { 0 };
            m.meta_dirty = true;
            true
        }
        (_, "become_charged") if m.def().id == "minecraft:creeper" => {
            m.charged = true;
            m.meta_dirty = true;
            true
        }
        _ => false,
    }
}

/// 雷（銅のゴーレムの錆が 1 段取れる）
pub fn struck(m: &mut Mob) {
    if m.def().special == Special::CopperGolem && m.ai.x.props2[0] > 0 {
        m.ai.x.props2[0] -= 1;
        m.meta_dirty = true;
    }
}

/// 効果を受け付けない（乾いたスケルトンは弱体化・オウムガイは毒）
pub fn immune(m: &Mob, effect: i32) -> bool {
    if super::more2::immune(m, effect) {
        return true;
    }
    // 行動パックのモブ: mob_effect_immunity・freezing_immune
    if let Some(x) = m.def().bpx.as_deref() {
        if x.effect_immune.as_ref().is_some_and(|v| v.contains(&effect)) || (effect == crate::game::effects::FREEZING && x.flags & crate::game::bp::entity::flag::FREEZE_IMMUNE != 0) {
            return true;
        }
    }
    // BDS 1.26.70.3 で付かなかったもの（12/22）
    {
        use crate::game::effects as fx;
        // 心臓から出たクリーキングには付かない（minecraft.wiki「Creaking」）
        if super::heart::guarded(m) && matches!(effect, fx::INFESTED | fx::OOZING | fx::WEAVING | fx::WIND_CHARGED) {
            return true;
        }
        // ウィザーは即時回復・即時ダメージのほか、どの効果も付かない
        if m.def().id == super::wither::ID && !matches!(effect, fx::INSTANT_HEALTH | fx::INSTANT_DAMAGE) {
            return true;
        }
        if matches!((m.def().id.as_str(), effect), ("minecraft:wither_skeleton" | "minecraft:wither", fx::WITHER) | ("minecraft:slime", fx::OOZING) | ("minecraft:silverfish", fx::INFESTED) | ("minecraft:spider" | "minecraft:cave_spider", fx::POISON)) {
            return true;
        }
    }
    // 凍結が効かないもの（bp の mob_effect_immunity に freezing があるもの・freezing_immune だけのウィザー/エンダードラゴンなど。1.26.70）
    if effect == crate::game::effects::FREEZING {
        return matches!(
            m.def().id.trim_start_matches("minecraft:"),
            "bogged" | "camel_husk" | "creaking" | "drowned" | "ender_dragon" | "frostbite" | "husk" | "parched" | "phantom" | "polar_bear" | "skeleton" | "skeleton_horse"
                | "snow_golem" | "stray" | "sulfur_cube" | "wither" | "wither_skeleton" | "zoglin" | "zombie" | "zombie_horse" | "zombie_nautilus" | "zombie_pigman"
                | "zombie_villager_v2"
        );
    }
    match m.def().special {
        Special::Parched => effect == crate::game::effects::WEAKNESS,
        Special::Nautilus | Special::ZombieNautilus => effect == crate::game::effects::POISON,
        _ => false,
    }
}

/// 乗れるか（ride.rs の can_ride から）: ハッピーガストはハーネス・オウムガイは飼っていること
pub fn can_ride(m: &Mob) -> Option<bool> {
    match m.def().special {
        Special::HappyGhast => Some(m.decor.is_some() && !m.is_baby()),
        Special::Nautilus | Special::ZombieNautilus => Some(m.tamed && !m.is_baby()),
        _ => None,
    }
}
