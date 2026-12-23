//! 小さな動物・残りのモブの決まった振る舞い（12/7 mobs3。tame.rs から呼ばれる）。
//! 値は BDS 1.26.66 の behavior_packs/vanilla/entities/*.json。フラグは BDS を gt-join で見て合わせた。
//!
//! - キツネ: 赤/雪（雪の積もる所）・口に物（大人 95% のうち fox_equipment の 20%）・落ちている物を拾う・食べ物は 28 秒で食べる・
//!   人（10。信頼していない）とオオカミ・シロクマ（10）から逃げる・ウサギ/ニワトリ/魚を忍び寄って跳びかかる（12・5 で跳ぶ）・
//!   昼の日陰で眠る（12 以内に動く者がいると起きる）・スイートベリーの茂みから食べる。
//! - パンダ: 遺伝子 2 つ（0〜15）で性格（怠け・心配性・遊び好き・攻撃的・弱い・茶色・ふつう）・竹/ケーキを持つと座って食べる・
//!   怠け者は寝転ぶ・遊び好きは転がる・心配性は雷で怯えてほかのモブを避ける・攻撃的は殴り返す（6・仲間 41 も怒る）・
//!   弱い子はくしゃみ（スライムボール）。
//! - ホッキョクグマ: 殴られると怒る（500 tick・6）・子の 16 以内に人が来ると大人が怒る・キツネを狙う・立ち上がって殴る。
//! - ウサギ: 毛色（土地）・跳ねて進む・人（8）・オオカミ（4）・敵（4）から逃げる・ニンジン畑を食べる。
//! - シルバーフィッシュ: 殴られると 20 以内の仲間も怒る・近くの虫食いブロックから仲間を呼ぶ・暇なら石に潜る。
//! - 洞窟グモ: 噛むと毒（ノーマル 7 秒・ハード 15 秒）。
//! - スノーゴーレム: 6 以内の敵に雪玉（1 秒ごと・10 まで）・歩いた跡に雪（温度 0.81 未満）・暑い所（1.0 より上）と水で傷む・
//!   ハサミでかぼちゃを外す。
//! - コウモリ: 飛び回る（float_wander: 横 10・縦 7・下寄り 2）・落ちても傷まない。

use super::ai::Ctx;
use super::newmob::{set_flag, Special};
use super::*;
use crate::game::blocks::state::{self, V};
use std::sync::Mutex;

pub const F_SITTING: u32 = 24;
pub const F_INTERESTED: u32 = 26;
pub const F_TRANSITION_SIT: u32 = 62;
pub const F_STANDING: u32 = 39;
pub const F_EATING: u32 = 63;
pub const F_LAYING: u32 = 64;
pub const F_SNEEZING: u32 = 65;
pub const F_ROLLING: u32 = 67;
pub const F_SCARED: u32 = 68;
pub const F_SLEEPING: u32 = 76;
pub const F_STALKING: u32 = 91;

/// st の値（キツネ）
const FOX_SLEEP: u8 = 1;
const FOX_POUNCE: u8 = 2;
/// st の値（パンダ）
const PANDA_SIT: u8 = 1;
const PANDA_LAY: u8 = 2;
const PANDA_ROLL: u8 = 3;
const PANDA_SNEEZE: u8 = 4;

pub fn fix_def(d: &mut MobDef) {
    match d.special {
        Special::CaveSpider => d.attack = 2.0, // spider_poison_* の attack
        Special::PolarBear => d.attack = 6.0, // adult_hostile
        Special::Bat => {
            d.flies = true;
            d.gravity = false;
            // float_wander は move_control なしで速さを直に決める（BDS のコウモリは 1 秒に 2〜3 ブロック飛ぶ）
            d.speed = 0.35;
        }
        _ => super::more::fix_def(d),
    }
}

pub fn props(m: &Mob) -> Vec<(u32, i32)> {
    super::more::props(m)
}

/// 生き物の狙い・逃げる相手になるプレイヤー（サバイバル・アドベンチャー）
fn live(s: &Session) -> bool {
    s.state == State::InGame && !s.dead && matches!(s.game_mode, 0 | 2)
}

fn sfeet(s: &Session) -> [f32; 3] {
    [s.position[0], s.position[1] - 1.62, s.position[2]]
}

fn held<'a>(shared: &'a Shared, s: &Session) -> &'a str {
    s.inv.held().map(|h| shared.tables.name(h.id)).unwrap_or("")
}

fn stack_of(shared: &Shared, name: &str) -> Option<Stack> {
    let info = shared.tables.by_name(name)?;
    Some(Stack { id: info.id, meta: 0, count: 1, block_rid: shared.tables.item_block(name, 0), nbt: None, stack_id: 0 })
}

/// バイオームの温度（behavior_packs/vanilla/biomes の minecraft:climate）
const TEMPS: [(&str, f32); 89] = [("bamboo_jungle", 0.95), ("bamboo_jungle_hills", 0.95), ("basalt_deltas", 2.0), ("beach", 0.8), ("birch_forest", 0.6), ("birch_forest_hills", 0.6), ("birch_forest_hills_mutated", 0.7), ("birch_forest_mutated", 0.6), ("cherry_grove", 0.3), ("cold_beach", 0.05), ("cold_ocean", 0.5), ("cold_taiga", -0.5), ("cold_taiga_hills", -0.5), ("cold_taiga_mutated", -0.5), ("crimson_forest", 2.0), ("dappled_forest", 0.6), ("deep_cold_ocean", 0.5), ("deep_dark", 0.8), ("deep_frozen_ocean", 0.5), ("deep_lukewarm_ocean", 0.5), ("deep_ocean", 0.5), ("deep_warm_ocean", 0.5), ("desert", 2.0), ("desert_hills", 2.0), ("desert_mutated", 2.0), ("dripstone_caves", 0.2), ("extreme_hills", 0.2), ("extreme_hills_edge", 0.2), ("extreme_hills_mutated", 0.2), ("extreme_hills_plus_trees", 0.2), ("extreme_hills_plus_trees_mutated", 0.2), ("flower_forest", 0.7), ("forest", 0.7), ("forest_hills", 0.7), ("frozen_ocean", 0.0), ("frozen_peaks", -0.7), ("frozen_river", 0.0), ("grove", -0.2), ("hell", 2.0), ("ice_mountains", 0.0), ("ice_plains", 0.0), ("ice_plains_spikes", 0.0), ("jagged_peaks", -0.7), ("jungle", 0.95), ("jungle_edge", 0.95), ("jungle_edge_mutated", 0.95), ("jungle_hills", 0.95), ("jungle_mutated", 0.95), ("legacy_frozen_ocean", 0.0), ("lukewarm_ocean", 0.5), ("lush_caves", 0.9), ("mangrove_swamp", 0.8), ("meadow", 0.3), ("mega_taiga", 0.3), ("mega_taiga_hills", 0.3), ("mesa", 2.0), ("mesa_bryce", 2.0), ("mesa_plateau", 2.0), ("mesa_plateau_mutated", 2.0), ("mesa_plateau_stone", 2.0), ("mesa_plateau_stone_mutated", 2.0), ("mushroom_island", 0.9), ("mushroom_island_shore", 0.9), ("ocean", 0.5), ("pale_garden", 0.7), ("plains", 0.8), ("redwood_taiga_hills_mutated", 0.3), ("redwood_taiga_mutated", 0.25), ("river", 0.5), ("roofed_forest", 0.7), ("roofed_forest_mutated", 0.7), ("savanna", 1.2), ("savanna_mutated", 2.0), ("savanna_plateau", 1.0), ("savanna_plateau_mutated", 1.0), ("snowy_slopes", -0.3), ("soulsand_valley", 2.0), ("stone_beach", 0.2), ("stony_peaks", 1.0), ("sulfur_caves", 0.8), ("sunflower_plains", 0.8), ("swampland", 0.8), ("swampland_mutated", 0.8), ("taiga", 0.25), ("taiga_hills", 0.25), ("taiga_mutated", 0.25), ("the_end", 0.5), ("warm_ocean", 0.5), ("warped_forest", 2.0)];

fn temp_at(shared: &Shared, p: [i32; 3]) -> f32 {
    static T: std::sync::OnceLock<HashMap<u32, f32>> = std::sync::OnceLock::new();
    let t = T.get_or_init(|| {
        let raw: &[u8] = include_bytes!("../../../data/vanilla/1.26.66/biomes.json");
        let v: serde_json::Value = serde_json::from_slice(raw).unwrap_or(serde_json::Value::Null);
        let mut m = HashMap::new();
        for (name, b) in v.as_object().into_iter().flatten() {
            let Some(id) = b.get(0).and_then(|x| x.as_u64()) else { continue };
            if let Some((_, t)) = TEMPS.iter().find(|(n, _)| n == name) {
                m.insert(id as u32, *t);
            }
        }
        m
    });
    spawn::biome_at(shared, p).and_then(|id| t.get(&id).copied().or_else(|| crate::game::bp::biome::by_id(id).map(|d| d.temperature))).unwrap_or(0.8)
}

fn weather(shared: &Shared) -> (bool, bool) {
    shared.ws.weather.lock().map(|w| (w.rain, w.thunder)).unwrap_or((false, false))
}

fn tags_at(shared: &Shared, p: [f32; 3]) -> Vec<String> {
    spawn::biome_tags_at(shared, [p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32]).map(|t| t.to_vec()).unwrap_or_default()
}

/// 雪の積もる土地（is_snow_covered の代わり。BDS の biome の tag で見る）
fn snowy(tags: &[String]) -> bool {
    tags.iter().any(|t| matches!(t.as_str(), "frozen" | "ice" | "ice_plains" | "snowy_slopes" | "grove" | "frozen_peaks" | "jagged_peaks")) || (tags.iter().any(|t| t == "cold") && tags.iter().any(|t| t == "taiga"))
}

/// パンダの性格（遺伝子 2 つから。panda.json の genetics）。variant の値で返す
pub fn panda_kind(a: i32, b: i32) -> i32 {
    match a {
        0 => 1, // lazy
        1 => 2, // worried
        2 => 3, // playful
        3 => 6, // aggressive
        4..=7 if (4..=7).contains(&b) => 5, // weak（両方）
        8..=9 if (8..=9).contains(&b) => 4, // brown（両方）
        _ => 0,
    }
}

pub fn init(m: &mut Mob, shared: &Shared, event: Option<&str>, rng: &mut Rng) {
    let sp = m.def().special;
    let ev = event.unwrap_or("").trim_start_matches("minecraft:");
    let baby_by = |chance: f32, rng: &mut Rng| match ev {
        "entity_born" => true,
        "entity_spawned" | "" => rng.f32() < chance,
        _ => false,
    };
    let make_baby = |m: &mut Mob| {
        if let Some(b) = m.def().baby.as_ref() {
            m.baby_ticks = b.duration * 20;
        }
    };
    match sp {
        Special::Fox => {
            let tags = tags_at(shared, m.pos);
            m.variant = snowy(&tags) as i32;
            // 95% 大人（口に物）・5% 子（物なし）
            if baby_by(0.05, rng) {
                make_baby(m);
                m.equipment = None;
            }
        }
        Special::Panda => {
            // panda_lazy などの event は性格を決める（両方の遺伝子をそれにする）
            let gene = match ev {
                "panda_lazy" => Some(0),
                "panda_worried" => Some(1),
                "panda_playful" => Some(2),
                "panda_aggressive" => Some(3),
                "panda_weak" => Some(4),
                "panda_brown" => Some(8),
                _ => None,
            };
            if let Some(g) = gene {
                m.ai.x.props2 = [g, g, 0];
            } else if ev != "entity_born" {
                m.ai.x.props2 = [rng.range(0, 15), rng.range(0, 15), 0];
            }
            m.variant = panda_kind(m.ai.x.props2[0], m.ai.x.props2[1]);
            if ev == "entity_born" {
                make_baby(m);
            }
        }
        Special::PolarBear => {
            if baby_by(0.1, rng) {
                make_baby(m);
            }
        }
        Special::Rabbit => {
            if baby_by(0.25, rng) {
                make_baby(m);
            }
            let tags = tags_at(shared, m.pos);
            let r = rng.range(0, 99);
            m.variant = if tags.iter().any(|t| t == "desert") {
                4
            } else if snowy(&tags) {
                if r < 80 {
                    1
                } else {
                    3
                }
            } else if r < 50 {
                0
            } else if r < 90 {
                2
            } else {
                5
            };
        }
        _ => super::more::init(m, shared, event, rng),
    }
}

/// 読み込み（パンダの遺伝子は tame.rs が KaroProps に入れている）
pub fn load(m: &mut Mob, c: &Compound) {
    if m.def().special == Special::Panda {
        m.variant = panda_kind(m.ai.x.props2[0], m.ai.x.props2[1]);
    }
    super::more::load(m, c);
}

pub fn save(m: &Mob, c: &mut Compound) {
    super::more::save(m, c);
}

/// 殴られた（true = ほかの振る舞いを止める）
pub fn on_hurt(m: &mut Mob, by: Option<ConnId>) -> bool {
    let sp = m.def().special;
    match sp {
        Special::Fox => {
            wake(m);
            false
        }
        Special::Panda => {
            stop_panda(m);
            // 攻撃的でなくても 1 回だけ殴り返す（BDS 1.26.70.3: 2 を 1 回。仲間は呼ばない）
            if m.variant != 6 && by.is_some() && !m.is_baby() {
                m.ai.target = by;
                m.ai.angry_until = m.age + 200;
                return true;
            }
            if m.variant == 6 && by.is_some() && !m.is_baby() {
                m.ai.target = by;
                m.ai.angry_until = m.age + 500;
                if let (Ok(mut v), Some(p)) = (ANGER.lock(), by) {
                    v.push((m.rid, p, 41.0));
                }
                return true;
            }
            false
        }
        Special::PolarBear => {
            if let Some(p) = by {
                if m.is_baby() {
                    // baby_scared: 大人へ知らせて自分は逃げる
                    if let Ok(mut v) = ANGER.lock() {
                        v.push((m.rid, p, 20.0));
                    }
                    return false;
                }
                m.ai.target = Some(p);
                m.ai.angry_until = m.age + 500;
                m.ai.goal = None;
                return true;
            }
            false
        }
        Special::Silverfish => {
            if let Some(p) = by {
                m.ai.target = Some(p);
                m.ai.angry_until = u64::MAX; // duration -1
                if let Ok(mut v) = ANGER.lock() {
                    v.push((m.rid, p, 20.0));
                }
                if let Ok(mut v) = WAKE.lock() {
                    v.push(m.rid);
                }
                return true;
            }
            false
        }
        _ => super::more::on_hurt(m, by),
    }
}

/// 怒りを広げる（怒った者・相手・広さ）・虫食いから仲間を呼ぶシルバーフィッシュ
static ANGER: Mutex<Vec<(u64, ConnId, f32)>> = Mutex::new(Vec::new());
static WAKE: Mutex<Vec<u64>> = Mutex::new(Vec::new());
/// 石に潜って消えるシルバーフィッシュ
static GONE: Mutex<Vec<u64>> = Mutex::new(Vec::new());

/// 殴られて怒ったことを同じ種類の仲間へ広げる（ai::on_hurt から。ゾンビピグリンの minecraft:angry の broadcast_anger。r は箱を広げる幅）
/// at は殴られた時の位置（測るのはそこから。tick でまとめる時には吹き飛んで高くなっていて、上 14 の仲間まで届いていた）
pub fn broadcast_anger(from: u64, p: ConnId, r: f32, at: [f32; 3]) {
    if let Ok(mut v) = ANGER.lock() {
        if v.len() < 64 {
            v.push((from, p, r));
            if let Ok(mut a) = HIT_AT.lock() {
                a.push((from, at));
            }
        }
    }
}

/// broadcast_anger の殴られた時の位置
static HIT_AT: Mutex<Vec<(u64, [f32; 3])>> = Mutex::new(Vec::new());

/// まとめて行う（tame::tick から。モブを足す・消すのは一覧を回していない時に）
pub fn tick(m: &mut Mobs, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox) {
    let anger = ANGER.lock().map(|mut v| std::mem::take(&mut *v)).unwrap_or_default();
    let hit_at = HIT_AT.lock().map(|mut v| std::mem::take(&mut *v)).unwrap_or_default();
    for (from, p, r) in anger {
        let Some(f) = m.list.get(&from) else { continue };
        let fp = hit_at.iter().find(|x| x.0 == from).map(|x| x.1).unwrap_or(f.pos);
        let (fd, fsp, fdef) = (f.dim, f.def().special, f.def());
        // ゾンビピグリン（Special なし）は同じ種類なら子も怒る（子にも pig_zombie_angry が付く）
        let same_id = fsp == Special::None;
        // 殴られた者も、知らせた順に狙い直す（BDS 1.26.70.3 12/23: 別々の人に殴られた 2 体は、どちらも最後に殴った人へ向かう。前は互いの相手が
        // 入れ替わり、目の前の人を 1 回殴っただけでやめた）
        if same_id {
            if let Some(f) = m.list.get_mut(&from).filter(|f| f.ai.target.is_some()) {
                f.ai.target = Some(p);
            }
        }
        for t in m.list.values_mut() {
            if t.rid == from || t.dim != fd || t.dead.is_some() || t.health <= 0.0 {
                continue;
            }
            if same_id {
                // 殴られた者の当たりの箱を r だけ広げた箱に、当たりの箱が掛かる仲間（BDS 1.26.70.3 で測った: 横は中心の差 12 まで・13 から外、
                // 上は足の差 13 まで・14 から外。斜め (12,12) も届くので球ではなく箱）
                let td = t.def();
                let (hw, thw) = (fdef.width / 2.0 + r, td.width / 2.0);
                let reach = (t.pos[0] - fp[0]).abs() <= hw + thw
                    && (t.pos[2] - fp[2]).abs() <= hw + thw
                    && t.pos[1] <= fp[1] + fdef.height + r
                    && t.pos[1] + td.height >= fp[1] - r;
                if td.id != fdef.id || !reach {
                    continue;
                }
            } else if ai::dist2(t.pos, fp) > r * r {
                continue;
            } else if t.def().special != fsp || t.is_baby() {
                continue;
            }
            if fsp == Special::Panda && t.variant != 6 {
                continue; // broadcast_filters: panda_aggressive
            }
            // 知らされて狙い始めたゾンビピグリンは mob.warning（BDS 1.26.70.3: 殴られた 1 体のまわりの全員が鳴らす）
            if same_id && t.ai.target != Some(p) {
                let id = &t.def().id;
                send_to(out, &t.viewers, &mob_sound(if t.is_baby() { "mob.warning.baby" } else { "mob.warning" }, t.eye(), id));
            }
            if same_id && t.ai.target.is_none() {
                t.ai.attack_cd = t.ai.attack_cd.max(20);
            }
            t.ai.target = Some(p);
            t.ai.angry_until = if fsp == Special::Silverfish { u64::MAX } else { t.age + 500 };
            t.ai.goal = None;
        }
    }
    let wake = WAKE.lock().map(|mut v| std::mem::take(&mut *v)).unwrap_or_default();
    for from in wake {
        if let Some(f) = m.list.get(&from) {
            let (fp, fd) = (f.pos, f.dim);
            let _g = crate::game::dim::enter(fd);
            silverfish_wake(m, shared, sessions, out, fp);
        }
    }
    let gone = GONE.lock().map(|mut v| std::mem::take(&mut *v)).unwrap_or_default();
    for rid in gone {
        if let Some(mb) = m.list.get(&rid) {
            send_to(out, &mb.viewers, &pk::actor_event(rid, 27, 0)); // 潜る（BDS 12/8: ActorEvent 27 の後にブロック・RemoveActor）
            m.remove(shared, rid, out);
        }
    }
    super::more::tick(m, shared, sessions, out);
}

pub fn damage(m: &mut Mob, dmg: f32, cause: &str) -> Option<f32> {
    let dmg = super::more2::damage(m, dmg, cause)?;
    match (m.def().special, cause) {
        (Special::Bat | Special::SnowGolem, "fall") => None,
        // キツネはスイートベリーの茂みで傷まない
        (Special::Fox, "sweet_berry_bush") => None,
        // 銅のゴーレムは落ちても傷まない・ラクダハスクは落下が 4 少ない（damage_sensor）
        (Special::CopperGolem, "fall") => None,
        (Special::CamelHusk, "fall") => Some((dmg - 4.0).max(0.0)).filter(|x| *x > 0.0),
        _ => Some(dmg),
    }
}

/// 洞窟グモの毒（spider_poison_normal 7 秒・hard 15 秒・easy なし）
pub fn on_melee_hit(s: &mut Session, d: &MobDef, difficulty: i32) {
    // フロストバイト: 殴ると凍結 II を 3 秒（bp の attack: effect freezing・amplifier 1・3 秒。BDS 1.26.70.3 で MobEffect 強さ 1・60 tick を見た 12/9）
    if d.id == "minecraft:frostbite" {
        s.add_effect(crate::game::effects::FREEZING, 1, 60, true);
    }
    // ハスク: 空腹 30 秒（bp の attack: effect hunger・30 秒）
    if d.id == "minecraft:husk" {
        s.add_effect(crate::game::effects::HUNGER, 0, 600, true);
    }
    if d.special == Special::CaveSpider {
        let secs = match difficulty {
            2 => 7,
            3 => 15,
            _ => 0,
        };
        if secs > 0 {
            s.add_effect(crate::game::effects::POISON, 0, secs * 20, true);
        }
    }
}

/// パンダの子の遺伝子（親から 1 つずつ・1/32 で入れ替わる）
pub fn born(m: &mut Mobs, child: u64, a: u64, b: u64) {
    let ga = m.list.get(&a).map(|x| x.ai.x.props2);
    let gb = m.list.get(&b).map(|x| x.ai.x.props2);
    let rng = &mut m.rng;
    let mut pick = |g: [i32; 3]| {
        let v = g[(rng.next() % 2) as usize];
        if rng.f32() < 0.03125 {
            rng.range(0, 15)
        } else {
            v
        }
    };
    let (Some(ga), Some(gb)) = (ga, gb) else { return };
    let (x, y) = (pick(ga), pick(gb));
    let Some(c) = m.list.get_mut(&child) else { return };
    if c.def().special != Special::Panda {
        return;
    }
    c.ai.x.props2 = [x, y, 0];
    c.variant = panda_kind(x, y);
    c.meta_dirty = true;
}

fn wake(m: &mut Mob) {
    if m.ai.x.st == FOX_SLEEP {
        m.ai.x.st = 0;
        m.ai.x.t1 = m.age + 40 + (m.rid % 100);
        set_flag(m, F_SLEEPING, false);
    }
}

fn stop_panda(m: &mut Mob) {
    m.ai.x.st = 0;
    for f in [F_SITTING, F_EATING, F_LAYING, F_ROLLING, F_SNEEZING] {
        set_flag(m, f, false);
    }
}

/// flags を見る（64 からは flags2）
fn has_flag(m: &Mob, bit: u32) -> bool {
    if bit >= 64 {
        m.ai.x.hi & (1 << (bit - 64)) != 0
    } else {
        m.ai.x.lo & (1 << bit) != 0
    }
}

fn day(shared: &Shared) -> bool {
    let t = shared.time.load(std::sync::atomic::Ordering::Relaxed).rem_euclid(24000);
    !(12542..23460).contains(&t)
}

fn block_name(shared: &Shared, p: [i32; 3]) -> Option<(u32, &str)> {
    let w = shared.world()?;
    let rid = w.block_at(p, &shared.blocks, shared.air, shared.fallback_block)?;
    Some((rid, state::short(&shared.blocks, rid)))
}

/// モブがブロックを変える（karo.blockChange の Mob。src はモブ）。before に止められたら None
fn set_block(shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, p: [i32; 3], rid: u32, src: &dyn Fn() -> serde_json::Value) -> Option<bool> {
    let w = shared.world()?;
    let ok = crate::script::kevents_blocks::guard(shared, crate::game::dim::current(), p, rid, crate::script::kevents_blocks::MOB, src, || w.set_block(p, rid, &shared.blocks, shared.air, shared.fallback_block))?;
    if ok {
        out.broadcast(sessions, &pk::update_block(p, rid), None);
    }
    Some(ok)
}

fn feet(p: [f32; 3]) -> [i32; 3] {
    [p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32]
}

#[allow(clippy::too_many_arguments)]
pub fn tick_one(m: &mut Mobs, rid: u64, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, _sky: i32) {
    let Some(mb) = m.list.get(&rid) else { return };
    let sp = mb.def().special;
    let now = m.tick;
    let Some(mb) = m.list.get_mut(&rid) else { return };
    match sp {
        Special::Fox => {
            if (now + rid) % 5 == 0 {
                fox_tick(m, rid, shared, ents, sessions, out, rng);
            }
        }
        Special::Panda => panda_tick(mb, shared, out, rng),
        Special::PolarBear => {
            // BDS 12/8: 狙う間は Angry 25。殴る 0.5 秒前に立ち上がり（Standing 39）、殴った時に下ろす
            let tgt = mb.ai.target.and_then(|t| sessions.get(&t)).map(|s| [s.position[0], s.position[1] - 1.62, s.position[2]]);
            let angry = tgt.is_some();
            let reach = mb.def().width / 2.0 + 1.3 + 1.5;
            let near = tgt.is_some_and(|p| ((p[0] - mb.pos[0]).powi(2) + (p[2] - mb.pos[2]).powi(2)).sqrt() <= reach) && mb.ai.attack_cd <= 10 && mb.ai.attack_cd > 0;
            set_flag(mb, 25, angry);
            set_flag(mb, F_STANDING, near);
            if (now + rid) % 10 == 0 {
                bear_tick(m, rid, sessions);
            }
        }
        Special::Rabbit => {
            if (now + rid) % 10 == 0 {
                rabbit_tick(m, rid, shared, sessions, out);
            }
        }
        Special::Silverfish => {
            if (now + rid) % 20 == 0 {
                silverfish_merge(m, rid, shared, sessions, out, rng);
            }
        }
        Special::SnowGolem => snow_tick(m, rid, shared, ents, sessions, out, rng),
        _ => super::more::tick_one(m, rid, shared, ents, sessions, out, rng, _sky),
    }
    let _ = rng;
}

/// キツネ: 逃げる相手・獲物・拾う物・茂み・食べる・眠り（5 tick ごと）
#[allow(clippy::too_many_arguments)]
fn fox_tick(m: &mut Mobs, rid: u64, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng) {
    let mb = &m.list[&rid];
    let (pos, dim, baby) = (mb.pos, mb.dim, mb.is_baby());
    // オオカミ・ホッキョクグマから逃げる（10・走る 1.5）
    let near: Vec<([f32; 3], [f32; 3])> = m
        .list
        .values()
        .filter(|t| t.dim == dim && t.dead.is_none() && matches!(t.def().special, Special::Wolf | Special::PolarBear) && !(t.def().special == Special::Wolf && t.tamed) && ai::dist2(t.pos, pos) < 100.0)
        .map(|t| (t.pos, t.eye()))
        .collect();
    // 見えている相手からだけ（BDS 1.26.70.3 12/23: 壁の向こうの部屋にオオカミがいても、ウサギ・ニワトリを噛み続けた。前は逃げ回って狩らなかった）
    let eye = mb.eye();
    let tr = m.terrain_in(dim);
    let threat = near.iter().find(|t| super::more::clear_line(tr, shared, eye, t.1)).map(|t| t.0);
    // 獲物（nearest_prioritized_attackable_target: ウサギ・ニワトリ 12、魚 12）
    let prey_now = m.list[&rid].ai.x.prey;
    let mut prey = None;
    // 10 tick ごとに選び直す（reselect_targets）。見えている獲物を先に（前は初めに選んだ 1 匹を、壁の向こうでも追い続けて、目の前のウサギや
    // ニワトリを噛まなかった。BDS 1.26.70.3 12/23: 4 組とも 22〜66 tick で噛み始め、20 tick ごとに続けた）
    if (prey_now.is_none() || (m.tick + rid) % 10 < 5) && !baby && threat.is_none() {
        let mut found: Vec<(f32, u64, [f32; 3])> = m
            .list
            .values()
            .filter(|t| t.rid != rid && t.dim == dim && t.dead.is_none() && ai::dist2(t.pos, pos) < 144.0 && (t.pos[1] - pos[1]).abs() < 5.0)
            .filter(|t| t.def().families.iter().any(|f| matches!(f.as_str(), "rabbit" | "chicken" | "cod" | "salmon" | "tropicalfish")) || t.is_baby() && t.def().id == "minecraft:turtle")
            .map(|t| (ai::dist2(t.pos, pos), t.rid, t.eye()))
            .collect();
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        let eye = m.list[&rid].eye();
        let tr = m.terrain_in(dim);
        prey = found.iter().take(4).find(|t| super::more::clear_line(tr, shared, eye, t.2)).or(found.first().filter(|_| prey_now.is_none())).map(|t| t.1);
    }
    let prey_pos = prey.or(prey_now).and_then(|p| m.list.get(&p)).filter(|t| t.dead.is_none() && t.health > 0.0 && t.dim == dim).map(|t| t.pos);
    // 眠りを覚ます者（nap の mob_detect: 12・高さ 6。キツネと信頼している人は除く）
    let disturb = sessions.values().any(|s| live(s) && s.dim == dim && ai::dist2(sfeet(s), pos) < 144.0 && (sfeet(s)[1] - pos[1]).abs() < 6.0)
        || m.list.values().any(|t| t.rid != rid && t.dim == dim && t.def().hostile && ai::dist2(t.pos, pos) < 144.0);
    let is_day = day(shared);
    let mb = m.list.get_mut(&rid).unwrap();
    if let Some(t) = threat {
        wake(mb);
        mb.ai.x.flee_from = Some(t);
        mb.ai.x.flee_until = mb.age + 20;
        mb.ai.x.flee_speed = 1.5;
    }
    if prey.is_some() {
        mb.ai.x.prey = prey;
    }
    match prey_pos {
        Some(tp) => mb.ai.x.spot = Some(tp),
        None if mb.ai.x.prey.is_some() => {
            mb.ai.x.prey = None;
            mb.ai.x.spot = None;
            mb.ai.goal = None;
            if mb.ai.x.st == FOX_POUNCE {
                mb.ai.x.st = 0;
            }
            set_flag(mb, F_STALKING, false);
        }
        _ => {}
    }
    // 眠る（昼・日陰・地面・6 秒に 1 回くらい）・起きる（夜・動く者）
    if mb.ai.x.st == FOX_SLEEP {
        if !is_day || disturb {
            wake(mb);
        }
    } else if is_day && !disturb && mb.on_ground && mb.ai.x.prey.is_none() && mb.ai.target.is_none() && mb.age >= mb.ai.x.t1 && rng.next() % 24 == 0 && shaded(shared, mb.pos) {
        mb.ai.x.st = FOX_SLEEP;
        mb.ai.goal = None;
        mb.ai.path.clear();
        set_flag(mb, F_SLEEPING, true);
    } else if mb.ai.x.st != FOX_SLEEP && mb.age >= mb.ai.x.t1 && rng.next() % 40 == 0 {
        mb.ai.x.t1 = mb.age + 40 + rng.range(0, 100) as u64; // cooldown 2〜7 秒
    }
    // 食べ物をくわえていれば 28 秒で食べる（eat_carried_item）
    let held = mb.equipment.as_ref().map(|s| s.id);
    if let Some(h) = held {
        // eat_carried_item: 拾って 28 tick 後に食べ始め、2 秒ほど噛む（BDS: Eating 63・ActorEvent 57 の data = 物の番号 << 16）
        let food = shared.body.foods.by_id.contains_key(&h);
        if food && mb.ai.x.t2 == 0 {
            mb.ai.x.t2 = mb.age + 28;
        } else if food && mb.ai.x.t2 <= mb.age {
            let k = mb.age - mb.ai.x.t2;
            set_flag(mb, F_EATING, true);
            send_to(out, &mb.viewers, &pk::actor_event(rid, 57, (h as i32) << 16)); // 5 tick ごと（fox_tick の間）
            if k >= 40 {
                mb.ai.x.t2 = 0;
                mb.equipment = None;
                mb.health = (mb.health + 2.0).min(mb.max_hp());
                set_flag(mb, F_EATING, false);
                send_to(out, &mb.viewers, &crate::game::inventory::mob_equipment(rid, &None, 0, 0, &shared.tables));
            }
        }
    } else {
        mb.ai.x.t2 = 0;
        // 拾う（pickup_items: 3 以内・1 つだけ・食べ物を先に）
        let mp = mb.pos;
        let it = ents
            .items
            .values()
            .filter(|it| it.dim == dim && it.pickup_delay == 0 && ai::dist2(it.pos, mp) < 9.0)
            .min_by_key(|it| (!shared.body.foods.by_id.contains_key(&it.stack.id), (ai::dist2(it.pos, mp) * 10.0) as i32))
            .map(|it| it.rid);
        if let Some(it) = it.and_then(|i| ents.items.remove(&i)) {
            crate::script::events::owner_gone(it.rid);
            let mut one = it.stack.clone();
            one.count = 1;
            mb.equipment = Some(one);
            send_to(out, &mb.viewers, &crate::game::inventory::mob_equipment(rid, &mb.equipment, 0, 0, &shared.tables));
            out.broadcast(sessions, &crate::game::entities::take_item_actor(it.rid, rid), None);
            out.broadcast(sessions, &pk::remove_actor(it.rid as i64), None);
            if it.stack.count > 1 {
                let mut rest = it.stack.clone();
                rest.count -= 1;
                ents.spawn_item(shared, sessions, out, rest, it.pos, [0.0; 3], 0);
            }
        }
    }
    // 茂みのスイートベリーを食べる（raid_garden: 12 以内・高さ 2。着いたら実を 1 段減らす）
    if mb.ai.x.st == 0 && mb.ai.x.prey.is_none() && held.is_none() {
        fox_berries(mb, shared, sessions, out, rng);
    }
}

/// 頭の上 6 マスにブロックがある（nap の is_underground の代わり）
fn shaded(shared: &Shared, p: [f32; 3]) -> bool {
    let f = feet(p);
    (2..8).any(|dy| block_name(shared, [f[0], f[1] + dy, f[2]]).is_some_and(|(_, n)| n != "air" && !n.contains("leaves") && !n.contains("glass")))
}

fn fox_berries(mb: &mut Mob, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng) {
    let f = feet(mb.pos);
    // 着いた
    if let Some(s) = mb.ai.x.spot.filter(|_| mb.ai.x.cd2 == 1) {
        let b = feet(s);
        if ai::dist2(s, mb.pos) < 1.6 * 1.6 {
            mb.ai.x.cd2 = 0;
            mb.ai.x.spot = None;
            mb.ai.goal = None;
            if let Some((rid, n)) = block_name(shared, b) {
                let g = state::get_i(&shared.blocks, rid, "growth").unwrap_or(0);
                if n == "sweet_berry_bush" && g >= 2 {
                    if set_block(shared, sessions, out, b, state::set(&shared.blocks, rid, &[("growth", V::I(1))]), &|| crate::script::kevents_blocks::mob_src(mb)).is_none() {
                        return;
                    }
                    mb.equipment = stack_of(shared, "minecraft:sweet_berries");
                    send_to(out, &mb.viewers, &crate::game::inventory::mob_equipment(mb.rid, &mb.equipment, 0, 0, &shared.tables));
                }
            }
        }
        return;
    }
    if rng.next() % 20 != 0 {
        return;
    }
    for _ in 0..12 {
        let p = [f[0] + rng.range(-12, 12), f[1] + rng.range(-2, 2), f[2] + rng.range(-12, 12)];
        if let Some((rid, "sweet_berry_bush")) = block_name(shared, p) {
            if state::get_i(&shared.blocks, rid, "growth").unwrap_or(0) >= 2 {
                mb.ai.x.spot = Some([p[0] as f32 + 0.5, p[1] as f32, p[2] as f32 + 0.5]);
                mb.ai.x.cd2 = 1;
                return;
            }
        }
    }
}

/// パンダ: 座って食べる・寝転ぶ・転がる・くしゃみ・怯える（毎 tick）
fn panda_tick(mb: &mut Mob, shared: &Shared, out: &mut Outbox, rng: &mut Rng) {
    let age = mb.age;
    let kind = mb.variant;
    let baby = mb.is_baby();
    let busy = mb.ai.target.is_some() || mb.ai.panic_until > age || mb.leash.is_some() || mb.ai.mate.is_some();
    if busy && mb.ai.x.st != 0 {
        stop_panda(mb);
    }
    // 雷の間は心配性が怯える（behavior.scared）
    if kind == 2 {
        // 雷: Scared 68・TransitionSitting 62 → 座る 24（BDS。SittingAmount 89 も 0.15 ずつ上がる）
        let thunder = weather(shared).1;
        if thunder != has_flag(mb, F_SCARED) {
            set_flag(mb, F_SCARED, thunder);
            set_flag(mb, F_TRANSITION_SIT, thunder);
            set_flag(mb, F_SITTING, thunder);
            mb.ai.x.st = 0;
        }
    }
    let holding = mb.equipment.as_ref().map(|s| shared.tables.name(s.id)).filter(|n| matches!(*n, "minecraft:bamboo" | "minecraft:cake")).is_some();
    match mb.ai.x.st {
        PANDA_SIT => {
            // snacking: 持っている竹を食べる（食べ終わると座ったまま・stop_chance で立つ）
            if holding {
                set_flag(mb, F_EATING, true);
                if age >= mb.ai.x.t2 {
                    mb.equipment = None;
                    send_to(out, &mb.viewers, &crate::game::inventory::mob_equipment(mb.rid, &None, 0, 0, &shared.tables));
                    set_flag(mb, F_EATING, false);
                    mb.ai.x.t2 = age + 200;
                }
            } else if age >= mb.ai.x.t2 && rng.f32() < if kind == 1 { 0.2 } else { 0.3 } / 20.0 {
                stop_panda(mb);
                mb.ai.x.cd = age + if kind == 1 { 25 * 20 } else { 30 * 20 };
            }
        }
        PANDA_LAY => {
            if age >= mb.ai.x.t2 {
                stop_panda(mb);
            }
        }
        PANDA_ROLL => {
            if age >= mb.ai.x.t2 || !mb.on_ground {
                stop_panda(mb);
            }
        }
        PANDA_SNEEZE => {
            if age >= mb.ai.x.t2 {
                stop_panda(mb);
                // 子のくしゃみはスライムボール（1/700 → 1 回ごとに 1/1）
                if baby {
                    if let Some(st) = stack_of(shared, "minecraft:slime_ball") {
                        super::newmob::pending_items().push((mb.dim, st, mb.pos));
                    }
                }
            }
        }
        _ if !busy && mb.on_ground => {
            if holding {
                mb.ai.x.st = PANDA_SIT;
                mb.ai.x.t2 = age + rng.range(100, 300) as u64;
                mb.ai.goal = None;
                set_flag(mb, F_SITTING, true);
            } else if kind == 1 && !baby && age >= mb.ai.x.cd && rng.next() % 400 == 0 {
                // lay_down: interval 400・random_stop 2000
                mb.ai.x.st = PANDA_LAY;
                mb.ai.x.t2 = age + rng.range(200, 2000) as u64;
                mb.ai.goal = None;
                set_flag(mb, F_LAYING, true);
            } else if (kind == 3 || baby) && rng.f32() < if baby { 0.0016 } else { 0.013 } {
                // roll: 向いている方へ転がる
                mb.ai.x.st = PANDA_ROLL;
                mb.ai.x.t2 = age + 30;
                let y = mb.yaw.to_radians();
                mb.vel = [-y.sin() * 0.35, 0.25, y.cos() * 0.35];
                mb.on_ground = false;
                set_flag(mb, F_ROLLING, true);
            } else if baby && (kind == 5 || rng.next() % 6000 == 0) && rng.f32() < 0.002 {
                mb.ai.x.st = PANDA_SNEEZE;
                mb.ai.x.t2 = age + 20;
                set_flag(mb, F_SNEEZING, true);
                send_to(out, &mb.viewers, &mob_sound("sneeze", mb.center(), "minecraft:panda"));
            } else if age >= mb.ai.x.cd && rng.f32() < if kind == 1 { 0.02 } else { 0.01 } / 20.0 {
                // random_sitting
                mb.ai.x.st = PANDA_SIT;
                mb.ai.x.t2 = age + if kind == 1 { 15 * 20 } else { 10 * 20 };
                mb.ai.goal = None;
                set_flag(mb, F_SITTING, true);
            }
        }
        _ => {}
    }
}

/// ホッキョクグマ: 子の 16 以内の人に大人が怒る・キツネを狙う（10 tick ごと）
fn bear_tick(m: &mut Mobs, rid: u64, sessions: &HashMap<ConnId, Session>) {
    let mb = &m.list[&rid];
    let (pos, dim) = (mb.pos, mb.dim);
    if mb.is_baby() {
        let near = sessions.iter().filter(|(_, s)| live(s) && s.dim == dim && ai::dist2(sfeet(s), pos) < 256.0).map(|(&id, _)| id).next();
        if let (Some(p), Ok(mut v)) = (near, ANGER.lock()) {
            v.push((rid, p, 20.0));
        }
        return;
    }
    if mb.ai.target.is_some() {
        return;
    }
    // 追っている間は相手の今の位置を見る（前は狙い始めた時の位置へ行くだけで、相手が動くと噛めなかった）
    if let Some(p) = mb.ai.x.prey {
        let at = m.list.get(&p).filter(|t| t.dead.is_none() && t.dim == dim && ai::dist2(t.pos, pos) < 1024.0).map(|t| t.pos);
        let mb = m.list.get_mut(&rid).unwrap();
        mb.ai.x.spot = at;
        if at.is_none() {
            mb.ai.x.prey = None;
        }
        return;
    }
    let fox = m.list.values().filter(|t| t.dim == dim && t.dead.is_none() && t.def().special == Special::Fox && ai::dist2(t.pos, pos) < 256.0).map(|t| (t.rid, t.pos)).next();
    if let Some((f, fp)) = fox {
        let mb = m.list.get_mut(&rid).unwrap();
        mb.ai.x.prey = Some(f);
        mb.ai.x.spot = Some(fp);
    }
}

/// ウサギ: 逃げる相手・ニンジン畑（10 tick ごと）
fn rabbit_tick(m: &mut Mobs, rid: u64, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox) {
    let mb = &m.list[&rid];
    let (pos, dim) = (mb.pos, mb.dim);
    let player = sessions.values().filter(|s| live(s) && s.dim == dim && ai::dist2(sfeet(s), pos) < 64.0 && !tempting(held(shared, s))).map(sfeet).next();
    let other = m
        .list
        .values()
        .filter(|t| t.dim == dim && t.dead.is_none() && ai::dist2(t.pos, pos) < 16.0 && (t.def().families.iter().any(|f| f == "wolf") || t.def().category == "monster"))
        .map(|t| t.pos)
        .next();
    let mb = m.list.get_mut(&rid).unwrap();
    if let Some(f) = player.or(other) {
        mb.ai.x.flee_from = Some(f);
        mb.ai.x.flee_until = mb.age + 20;
        mb.ai.x.flee_speed = if player.is_some() { 1.8 } else { 1.5 };
        mb.ai.x.cd2 = 0;
        return;
    }
    // ニンジン（raid_garden: 16 以内。着いたら育ちを 1 つ戻す・0 なら消す）
    let f = feet(mb.pos);
    if let Some(s) = mb.ai.x.spot.filter(|_| mb.ai.x.cd2 == 1) {
        if ai::dist2(s, mb.pos) < 1.5 * 1.5 {
            mb.ai.x.cd2 = 0;
            mb.ai.x.spot = None;
            mb.ai.goal = None;
            let b = feet(s);
            if let Some((rid, "carrots")) = block_name(shared, b) {
                let g = state::get_i(&shared.blocks, rid, "growth").unwrap_or(0);
                let to = if g > 0 { state::set(&shared.blocks, rid, &[("growth", V::I(g - 1))]) } else { shared.air };
                if set_block(shared, sessions, out, b, to, &|| crate::script::kevents_blocks::mob_src(mb)).is_some() {
                    send_to(out, &mb.viewers, &pk::actor_event(mb.rid, 57, 0));
                }
            }
        }
        return;
    }
    if mb.age % 40 != 0 {
        return;
    }
    for dy in [-1, 0] {
        for dx in -16..=16 {
            for dz in -16..=16 {
                if (dx + dz + mb.age as i32) % 3 != 0 {
                    continue;
                }
                let p = [f[0] + dx, f[1] + dy, f[2] + dz];
                if let Some((rid, "carrots")) = block_name(shared, p) {
                    if state::get_i(&shared.blocks, rid, "growth").unwrap_or(0) >= 7 {
                        mb.ai.x.spot = Some([p[0] as f32 + 0.5, p[1] as f32, p[2] as f32 + 0.5]);
                        mb.ai.x.cd2 = 1;
                        return;
                    }
                }
            }
        }
    }
}

fn tempting(h: &str) -> bool {
    matches!(h.trim_start_matches("minecraft:"), "carrot" | "golden_carrot" | "dandelion")
}

/// 虫食いのブロック（石 → 虫食いの石）
fn infested_of(n: &str) -> Option<&'static str> {
    Some(match n {
        "stone" => "infested_stone",
        "cobblestone" => "infested_cobblestone",
        "stone_bricks" => "infested_stone_bricks",
        "mossy_stone_bricks" => "infested_mossy_stone_bricks",
        "cracked_stone_bricks" => "infested_cracked_stone_bricks",
        "chiseled_stone_bricks" => "infested_chiseled_stone_bricks",
        "deepslate" => "infested_deepslate",
        _ => return None,
    })
}

/// 暇なシルバーフィッシュは隣の石に潜る（silverfish_merge_with_stone: 1/10・狙っていない時）
fn silverfish_merge(m: &mut Mobs, rid: u64, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng) {
    let mb = &m.list[&rid];
    if mb.ai.target.is_some() || !mb.on_ground || mb.persistent || rng.next() % 10 != 0 || !shared.body.gamerules.bool("mobgriefing") {
        return;
    }
    let f = feet(mb.pos);
    let dirs = [[1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1], [0, -1, 0]];
    let d = dirs[(rng.next() % 5) as usize];
    let p = [f[0] + d[0], f[1] + d[1], f[2] + d[2]];
    let Some((_, n)) = block_name(shared, p) else { return };
    let Some(inf) = infested_of(n) else { return };
    let Some(b) = shared.blocks.default_of(&format!("minecraft:{inf}")).map(|b| b.network_hash) else { return };
    if set_block(shared, sessions, out, p, b, &|| crate::script::kevents_blocks::mob_src(mb)).is_none() {
        return;
    }
    if let Ok(mut v) = GONE.lock() {
        v.push(rid);
    }
}

/// 殴られたシルバーフィッシュの近く（10・高さ 5）の虫食いブロックから仲間が出る（silverfish_wake_up_friends）
fn silverfish_wake(m: &mut Mobs, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, at: [f32; 3]) {
    let f = feet(at);
    let Some(def) = tables().find("minecraft:silverfish") else { return };
    let mut n = 0;
    for dy in -5..=5 {
        for dx in -10..=10 {
            for dz in -10..=10 {
                let p = [f[0] + dx, f[1] + dy, f[2] + dz];
                let Some((_, name)) = block_name(shared, p) else { continue };
                if !name.starts_with("infested_") || m.rng.next() % 2 != 0 {
                    continue;
                }
                let back = name.trim_start_matches("infested_");
                let to = shared.blocks.default_of(&format!("minecraft:{back}")).map(|b| b.network_hash).unwrap_or(shared.air);
                if set_block(shared, sessions, out, p, if shared.body.gamerules.bool("mobgriefing") { shared.air } else { to }, &|| serde_json::Value::Null).is_none() {
                    continue;
                }
                m.spawn_ex(shared, def, [p[0] as f32 + 0.5, p[1] as f32, p[2] as f32 + 0.5], 0.0, false, Some("minecraft:become_angry"));
                n += 1;
                if n >= 8 {
                    return;
                }
            }
        }
    }
}

/// スノーゴーレム: 雪玉・雪の跡・暑さと水で傷む
#[allow(clippy::too_many_arguments)]
fn snow_tick(m: &mut Mobs, rid: u64, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng) {
    let mb = &m.list[&rid];
    let (pos, dim, age) = (mb.pos, mb.dim, mb.age);
    // 狙う敵（6 以内の monster。撃つのは 10 まで）
    if (age + rid) % 10 == 0 {
        let tgt = m
            .list
            .values()
            .filter(|t| t.rid != rid && t.dim == dim && t.dead.is_none() && t.def().category == "monster" && ai::dist2(t.pos, pos) < 36.0)
            .min_by(|a, b| ai::dist2(a.pos, pos).total_cmp(&ai::dist2(b.pos, pos)))
            .map(|t| t.rid);
        let mb = m.list.get_mut(&rid).unwrap();
        if mb.ai.x.prey.is_none() {
            mb.ai.x.prey = tgt;
        }
    }
    let prey = m.list[&rid].ai.x.prey;
    let tp = prey.and_then(|p| m.list.get(&p)).filter(|t| t.dead.is_none() && t.health > 0.0 && t.dim == dim && ai::dist2(t.pos, pos) < 100.0).map(|t| [t.pos[0], t.pos[1] + t.def().height * 0.3, t.pos[2]]);
    let mb = m.list.get_mut(&rid).unwrap();
    mb.ai.x.spot = tp;
    if tp.is_none() {
        mb.ai.x.prey = None;
    }
    // 1 秒ごとに雪玉（ranged_attack attack_interval 1）
    if let Some(to) = tp {
        if age >= mb.ai.x.cd {
            mb.ai.x.cd = age + 20;
            let from = mb.eye();
            let (dx, dz) = (to[0] - from[0], to[2] - from[2]);
            // 上へ持ち上げない（前は 距離×0.2 上を狙い、体の真ん中から 0.8 ほど上を通って、クモ・クリーパーなど背の低い敵の上を越えていた。
            // 12/17 運営「敵対モブに雪玉を打たない」。BDS 1.26.70.3 で撮ると、雪玉は下向きに出て敵の体の下のほうに当たる: 距離 4 でゾンビ 7・クモ 5・クリーパー 3 回。
            // 狙う高さ「体の 3 割」は撮った数発から決めた近い値）
            let dy = to[1] - from[1];
            let l = (dx * dx + dy * dy + dz * dz).sqrt().max(1e-3);
            let v = [dx / l * 1.6, dy / l * 1.6, dz / l * 1.6];
            let from = [from[0] + dx / l * 0.5, from[1], from[2] + dz / l * 0.5];
            send_to(out, &mb.viewers, &mob_sound("shoot", mb.center(), "minecraft:snow_golem"));
            let _g = crate::game::dim::enter(dim);
            thrown::dispense_by(ents, sessions, shared, thrown::Kind::Snowball, from, v, rid, out);
        }
    }
    let mb = m.list.get_mut(&rid).unwrap();
    // 暑い所（温度 1.0 より上）と水で 1 ずつ傷む（hurt_on_condition）
    if (age + rid) % 10 == 0 {
        let temp = temp_at(shared, feet(mb.pos));
        let wet = weather(shared).0 && temp < 1.0 && temp > 0.15 && sky_open(shared, mb.pos);
        let hot = temp > 1.0 && !mb.effects.has(crate::game::effects::FIRE_RESISTANCE);
        if hot || wet {
            mb.hurt(1.0, &Hit { player: None, fire: false, from: None, kb: 0.0, cause: if hot { "temperature" } else { "drowning" } }, out);
        }
        // 雪の跡（trail: 足元が空気・下が固い・温度 0.81 未満）
        let f = feet(mb.pos);
        if temp < 0.81 && shared.body.gamerules.bool("mobgriefing") {
            if let (Some((_, "air")), Some((_, below))) = (block_name(shared, f), block_name(shared, [f[0], f[1] - 1, f[2]])) {
                if below != "air" && !below.contains("water") && !below.contains("snow_layer") && !below.contains("slab") {
                    // 雪の載らない床（氷・柵など）には置かない（置くとすぐ崩れて、毎回置き直す）
                    let stays = |s: u32| crate::game::blocks::place::Ctx::new(shared).is_some_and(|c| crate::game::blocks::place::can_stay(&c, f, s));
                    if let Some(s) = shared.blocks.default_of("minecraft:snow_layer").map(|b| b.network_hash).filter(|&s| stays(s)) {
                        set_block(shared, sessions, out, f, s, &|| crate::script::kevents_blocks::mob_src(mb));
                    }
                }
            }
        }
    }
    let _ = rng;
}

fn sky_open(shared: &Shared, p: [f32; 3]) -> bool {
    let f = feet(p);
    shared.world().and_then(|w| w.top_y(f[0], f[2], &shared.blocks, shared.air, shared.fallback_block)).is_none_or(|t| t <= f[1] + 1)
}

pub fn think(m: &mut Mob, c: &mut Ctx) -> bool {
    let sp = m.def().special;
    let age = m.age;
    match sp {
        Special::Fox => {
            if m.ai.x.st == FOX_SLEEP {
                m.ai.goal = None;
                m.ai.path.clear();
                return true;
            }
            if m.ai.panic_until > age {
                return false;
            }
            // 信頼していない人から逃げる（10。スニークは見ない）
            if !m.tamed {
                let near = c.players.iter().filter(|p| p.targetable && p.dim == m.dim).map(|p| (p.feet, ai::dist2(p.feet, m.pos))).filter(|x| x.1 < 100.0).min_by(|a, b| a.1.total_cmp(&b.1));
                if let Some((f, d2)) = near {
                    if !ai::tempt(m, c) {
                        m.ai.x.flee_from = Some(f);
                        m.ai.x.flee_until = age + 10;
                        m.ai.x.flee_speed = if d2 < 36.0 { 1.5 } else { 1.0 };
                        set_flag(m, F_STALKING, false);
                        return true;
                    }
                    return true;
                }
            }
            // 獲物へ忍び寄って跳ぶ（stalk_and_pounce_on_target: 12 まで 1.2・5 で跳ぶ・2 で噛む）
            if let (Some(prey), Some(s)) = (m.ai.x.prey, m.ai.x.spot) {
                let h = ((s[0] - m.pos[0]).powi(2) + (s[2] - m.pos[2]).powi(2)).sqrt();
                m.ai.look_at = Some([s[0], s[1] + 0.3, s[2]]);
                // 触れる近さなら跳ばずに噛む（BDS 1.26.70.3: となりのニワトリを 20 tick ごとに 2 ずつ）
                if m.ai.attack_cd == 0 && h <= m.def().width / 2.0 + 0.8 + 0.3 && (s[1] - m.pos[1]).abs() < 1.5 {
                    m.ai.attack_cd = 20;
                    c.actions.push(Action::New { mob: m.rid, act: super::newmob::Act::MobHit(prey, m.def().attack) });
                    return true;
                }
                if m.ai.x.st == FOX_POUNCE {
                    if m.on_ground && m.age > m.ai.x.until {
                        m.ai.x.st = 0;
                        if h <= 2.0 && m.ai.attack_cd == 0 {
                            m.ai.attack_cd = 20;
                            c.actions.push(Action::New { mob: m.rid, act: super::newmob::Act::MobHit(prey, m.def().attack) });
                        }
                    }
                    return true;
                }
                // 跳ぶ前に構える（BDS: Interested 26）
                set_flag(m, F_INTERESTED, h <= 5.0);
                if h <= 5.0 && m.on_ground && age % 10 == 0 {
                    // 跳ぶ: leap_height 0.9・leap_dist 0.8
                    m.ai.x.st = FOX_POUNCE;
                    m.ai.x.until = age + 5;
                    m.ai.goal = None;
                    m.ai.path.clear();
                    let k = (h / 5.0).clamp(0.3, 1.0);
                    m.vel = [(s[0] - m.pos[0]) / h.max(0.1) * 0.8 * k, 0.6, (s[2] - m.pos[2]) / h.max(0.1) * 0.8 * k];
                    m.on_ground = false;
                    return true;
                }
                set_flag(m, F_STALKING, true);
                ai::go_to(m, c, s, if h > 5.0 { 1.2 } else { 0.6 });
                return true;
            }
            set_flag(m, F_STALKING, false);
            set_flag(m, F_INTERESTED, false);
            // 茂みへ
            if m.ai.x.cd2 == 1 {
                if let Some(s) = m.ai.x.spot {
                    ai::go_to(m, c, s, 1.2);
                    return true;
                }
            }
            false
        }
        Special::Panda => {
            if m.ai.x.st != 0 {
                m.ai.goal = None;
                m.ai.path.clear();
                if m.ai.x.st == PANDA_ROLL {
                    return true;
                }
                ai::look_near(m, c);
                return true;
            }
            // 攻撃的: 殴った人へ続けて。ほかは 1 回で気が済む。傷は 2（panda.json の attack。BDS 1.26.70.3 で 2）
            if m.variant == 6 || m.ai.target.is_some() {
                if let Some(p) = m.ai.target.and_then(|id| c.players.iter().find(|p| p.id == id && p.targetable)).cloned() {
                    if m.ai.angry_until <= age {
                        m.ai.target = None;
                        return false;
                    }
                    let h = ((p.feet[0] - m.pos[0]).powi(2) + (p.feet[2] - m.pos[2]).powi(2)).sqrt();
                    m.ai.look_at = Some(p.eye);
                    if h <= m.def().width + 1.0 && (p.feet[1] - m.pos[1]).abs() < 2.0 {
                        m.ai.goal = None;
                        if m.ai.attack_cd == 0 {
                            m.ai.attack_cd = 20;
                            c.actions.push(Action::Melee { mob: m.rid, target: p.id, dmg: if m.variant == 6 { 6.0 } else { 2.0 } });
                            if m.variant != 6 {
                                m.ai.target = None;
                                return true;
                            }
                        }
                    } else {
                        ai::go_to(m, c, p.feet, 1.2);
                    }
                    return true;
                }
            }
            // 心配性: 雷の間は止まる・ほかのモブ（人も）を 16 から避ける
            if m.variant == 2 && !m.is_baby() {
                if has_flag(m, F_SCARED) {
                    m.ai.goal = None;
                    m.ai.path.clear();
                    return true;
                }
                let near = c.players.iter().filter(|p| p.targetable && p.dim == m.dim && !p.held.ends_with("bamboo")).map(|p| p.feet).find(|f| ai::dist2(*f, m.pos) < 64.0);
                if let Some(f) = near {
                    m.ai.x.flee_from = Some(f);
                    m.ai.x.flee_until = age + 20;
                    m.ai.x.flee_speed = 1.5;
                    return true;
                }
            }
            false
        }
        Special::PolarBear => {
            // 怒っている: 立ち上がって殴る（stomp_attack）
            if let Some(p) = m.ai.target.and_then(|id| c.players.iter().find(|p| p.id == id && p.targetable)).cloned() {
                if m.ai.angry_until <= age {
                    m.ai.target = None;
                    return false;
                }
                ai::chase_and_hit(m, c, &p);
                return true;
            }
            if m.ai.target.is_some() {
                m.ai.target = None;
            }
            // キツネを狙う
            if let (Some(prey), Some(s)) = (m.ai.x.prey, m.ai.x.spot) {
                let h = ((s[0] - m.pos[0]).powi(2) + (s[2] - m.pos[2]).powi(2)).sqrt();
                m.ai.look_at = Some([s[0], s[1] + 0.5, s[2]]);
                if h <= m.def().width + 0.8 {
                    m.ai.goal = None;
                    if m.ai.attack_cd == 0 {
                        m.ai.attack_cd = 20;
                        c.actions.push(Action::New { mob: m.rid, act: super::newmob::Act::MobHit(prey, 6.0) });
                    }
                } else {
                    ai::go_to(m, c, s, 1.25);
                }
                return true;
            }
            false
        }
        Special::Rabbit => {
            // 跳ねて進む（jump.dynamic: ふだん 15 tick ごと 0.25・逃げる時は毎回）
            if m.on_ground && m.ai.goal.is_some() {
                let fast = m.ai.x.flee_until > age || m.ai.panic_until > age;
                if fast || age % 15 == 0 {
                    m.vel[1] = if fast { 0.3 } else { 0.35 };
                    m.on_ground = false;
                }
            }
            if m.ai.x.cd2 == 1 {
                if let Some(s) = m.ai.x.spot {
                    ai::go_to(m, c, s, 0.6);
                    return true;
                }
            }
            false
        }
        Special::Bat => {
            // float_wander: 横 10・縦 7・-2 下寄り、0.1〜0.35 秒ごとに選び直す
            if m.ai.goal.is_none() || c.rng.next() % 6 == 0 {
                if let Some(mut pt) = ai::random_spot(m, c, 10, 7) {
                    pt[1] -= 2.0;
                    if c.t.boxes(c.sh, [pt[0].floor() as i32, pt[1].floor() as i32, pt[2].floor() as i32]).is_empty() {
                        ai::go_to(m, c, pt, 1.0);
                    }
                }
            }
            true
        }
        Special::SnowGolem => {
            if let Some(s) = m.ai.x.spot {
                m.ai.look_at = Some(s);
                m.ai.goal = None;
                m.ai.path.clear();
                return true;
            }
            false
        }
        _ => super::more::think(m, c),
    }
}

/// metadata の足し（パンダの座り具合 89 SittingAmount・90 前の値。BDS は座ると 0.15 ずつ 1.05 まで上げる）
pub fn meta_count(m: &Mob) -> u32 {
    (m.def().special == Special::Panda) as u32 * 2 + super::more::meta_count(m)
}

pub fn write_meta(m: &Mob, w: &mut Writer) {
    super::more::write_meta(m, w);
    if m.def().special != Special::Panda {
        return;
    }
    let v = if has_flag(m, F_SITTING) { 1.05 } else { 0.0 };
    w.varu32(89).varu32(3).u8(3).f32(v);
    w.varu32(90).varu32(3).u8(3).f32(v);
}

pub fn after_hit(_m: &mut Mobs, _mob: u64, _target: u64, _dealt: f32, _out: &mut Outbox) {}

/// 触った（パンダに竹・ケーキを渡す。giveable）
pub fn interact(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, target: u64, out: &mut Outbox) -> bool {
    let Some(s) = sessions.get(&id) else { return false };
    let held = held(shared, s).to_string();
    let Some(mb) = ents.mobs.list.get_mut(&target) else { return false };
    if mb.def().special != Special::Panda {
        return super::more::interact(ents, sessions, shared, id, target, out);
    }
    if mb.is_baby() || !matches!(held.as_str(), "minecraft:bamboo" | "minecraft:cake") || mb.equipment.is_some() {
        return false;
    }
    // 竹を手で渡すと恋をする（life.rs へ。BDS 1.26.70.3: まわりに竹が無くても恋をした。12/10 まで、竹が 8 本無いと食べさせていた）
    if held == "minecraft:bamboo" {
        return false;
    }
    // 大人で恋をしていない・持っていない時に渡す（恋は life.rs が先に見る）
    mb.equipment = stack_of(shared, &held);
    send_to(out, &mb.viewers, &crate::game::inventory::mob_equipment(target, &mb.equipment, 0, 0, &shared.tables));
    super::tame::use_one(sessions, id);
    true
}

pub fn on_event(m: &mut Mob, ev: &str) -> bool {
    let ev = ev.trim_start_matches("minecraft:");
    match (m.def().special, ev) {
        (Special::Panda, "panda_lazy" | "panda_worried" | "panda_playful" | "panda_aggressive" | "panda_weak" | "panda_brown") => {
            let a = match ev {
                "panda_lazy" => 0,
                "panda_worried" => 1,
                "panda_playful" => 2,
                "panda_aggressive" => 3,
                "panda_weak" => 4,
                _ => 8,
            };
            m.ai.x.props2 = [a, a, 0];
            m.variant = panda_kind(a, a);
            m.meta_dirty = true;
            true
        }
        _ => super::more::on_event(m, ev),
    }
}
