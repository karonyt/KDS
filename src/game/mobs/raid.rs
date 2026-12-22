//! 襲撃（Raid）・ピリジャーのパトロール・エヴォーカーの魔法（バニラの統合版/Java 1.21 に近い形で、軽く）。
//!
//! - 不吉な予感（Bad Omen）: 不吉な瓶を飲む（survival.rs）か /effect。パトロールの隊長を倒すと不吉な瓶（強さ 0〜4）を落とす（1.21）。
//! - 村: ベッドを持つ村人がいる所（vlife.rs の in_village）。鐘の村（bell.rs の village_at）の中なら中心は鐘、無ければ人の場所。
//!   不吉な予感を持つ人がいるときだけ見る。パトロールが避ける村は、ベッドと仕事場のブロックが近く（5×5 チャンク）にある所。
//! - 村に入ると不吉な予感 → 襲撃の予感（Raid Omen、30 秒）→ 切れたらその人の場所で襲撃が始まる。
//! - 波: 難しさで 3/5/7 回、強さ 2 以上なら最後にもう 1 回。中身は Java の表（ピリジャー・ヴィンディケーター・エヴォーカー・ウィッチ・ラヴェジャー）。
//!   村の中心から 24〜32 ブロック離れた地面に湧き、プレイヤーを狙い（いまの AI の型）、いなければ近くの村人へ歩いて殴る。
//! - ボスバー（BossEvent 74・赤）: 中心から 96 ブロック以内の人へ。残りの体力の割合、波の合間は溜まっていく。
//! - 勝ち: 最後の波を倒す → 近くの人に村の英雄（強さ = 強さ-1、40 分）。負け: 始めにいた村人が全員死ぬ・40 分たつ・
//!   村が無くなる（中心のまわりのベッドが 0。village_gone。12/19 #1545）。
//! - パトロール: 10〜11 分に 1 回、夜に 1/5 で、地上のだれかから 24〜48 ブロック離れた所（村でない）に 2〜5 体。先頭が隊長。
//!
//! - 隊長: 波ごとに先頭の 1 体（ピリジャーかヴィンディケーター）・パトロールの先頭。頭に不吉な旗（MobArmorEquipment の頭。banner の Type 1）。
//! - 残す: 襲撃の状態（中心・強さ・波・経過・待ち）は karo-state.json の "raids"（world_state.rs）へ 5 秒ごとに写す。
//!   襲撃者はモブの記録に KaroRaid（番号）・KaroCaptain を書き、読み込まれたら番号で襲撃に戻す。
//!   起こし直したあとは、人が近く（96）に来てから 5 秒待って（チャンクの読み込み）続ける。人が近くにいない間は進めない。
//!
//! 鐘: 鳴らすと 48 以内の襲撃者が 40 tick 後に光る・32 以内の村人が家へ隠れる（bell.rs）。
//! - ラヴェジャーに乗る（12/7・Java の Raid と同じ）: 普通の難しさの波の数（5）の波はピリジャー、難しいの数（7）以上の波は
//!   1 体目にエヴォーカー・ほかにヴィンディケーターが乗る（ride.rs の mob_riders）。
//! - お祝い（12/7）: 勝ったあとの 10 秒、中心から 32 以内の村人が 1 秒ごとに跳ね、1/3 で花火を上げる（Java の CelebrateVillagersSurvivedRaid）。
//!   負けたら残った襲撃者が跳ねて celebrate の声。

use super::{send_to, Mobs, PlayerView};
use crate::game::effects as fx;
use crate::game::entities::Entities;
use crate::game::items::{Rng, Stack};
use crate::game::players::Outbox;
use crate::game::session::{Session, Shared, State};
use crate::nethernet::server::ConnId;
use crate::proto::packets::{self as pk, packet};
use std::collections::{HashMap, HashSet};

const BAR_RANGE: f32 = 96.0;
const WAVE_GAP: u32 = 300;
const RAID_TIMEOUT: u64 = 48000;
const OMEN_TICKS: i32 = 600;

/// 波ごとの数（Java の Raid.RaiderType。添字は波の番号、ボーナスの波は通常の波の数の所）
const WAVES: &[(&str, [i32; 8])] = &[
    ("minecraft:pillager", [0, 4, 3, 3, 4, 4, 4, 2]),
    ("minecraft:vindicator", [0, 0, 2, 0, 1, 4, 2, 5]),
    ("minecraft:evocation_illager", [0, 0, 0, 0, 0, 1, 1, 2]),
    ("minecraft:witch", [0, 0, 0, 0, 3, 0, 0, 1]),
    ("minecraft:ravager", [0, 0, 0, 1, 0, 1, 0, 2]),
];

pub struct Raid {
    /// 番号（襲撃者の KaroRaid。1 から）
    pub id: u32,
    /// 起こし直したあとの待ち（tick）
    wait: u32,
    pub center: [f32; 3],
    pub level: i32,
    pub total: i32,
    pub wave: i32,
    pub raiders: Vec<u64>,
    max_hp: f32,
    cooldown: u32,
    age: u64,
    viewers: HashSet<ConnId>,
    /// 終わり（勝ったか, 残りの tick）
    end: Option<(bool, u32)>,
    villagers_at_start: usize,
    sent_hp: f32,
    title: &'static str,
}

#[derive(Default)]
pub struct Raids {
    pub list: Vec<Raid>,
    /// 村か見た最後のチャンク（不吉な予感を持つ人だけ）
    checked: HashMap<ConnId, (i32, i32)>,
    /// 襲撃の予感（人, 中心, 強さ, 始まる tick, 中心が鐘か）
    pending: Vec<(ConnId, [f32; 3], i32, u64, bool)>,
    /// パトロールの隊長（倒すと不吉な瓶）
    pub captains: HashSet<u64>,
    /// 時間で消えるモブ（ヴェックス）: (rid, 消える tick)
    pub timed: Vec<(u64, u64)>,
    /// 牙の見た目（rid, 消す tick, 見ている人）
    fangs: Vec<(u64, u64, HashSet<ConnId>)>,
    next_patrol: u64,
    next_id: u32,
    /// karo-state.json から戻した
    restored: bool,
    beds: Option<HashSet<u32>>,
    jobs: Option<HashSet<u32>>,
}

fn patrol_test_ticks() -> Option<u64> {
    static T: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *T.get_or_init(|| std::env::var("KARO_PATROL_TICKS").ok().and_then(|v| v.parse().ok()).filter(|&v: &u64| v > 0))
}

/// BossEvent（74）。0 出す・2 消す・4 割合・5 題。色 2 = 赤。uid は見る人の番号（クライアントにいるエンティティ）
fn boss(uid: u64, ev: u8, title: &str, hp: f32) -> Vec<u8> {
    packet(74, |w| {
        w.vari64(uid as i64).u8(ev).string(title).string(title).f32(hp).u8(2).u8(0);
    })
}

fn def_index(name: &str) -> Option<usize> {
    super::tables().by_id.get(name).copied()
}

/// 不吉な旗（隊長の頭）
pub fn ominous_banner(t: &crate::game::items::Tables) -> Option<Stack> {
    let info = t.by_name("minecraft:banner")?;
    let tag = crate::proto::nbt::Compound::new().with("Type", crate::proto::nbt::Value::Int(1));
    Some(Stack { id: info.id, meta: 15, count: 1, block_rid: 0, nbt: Some(tag), stack_id: 0 })
}

/// 襲撃を karo-state.json の形に
fn save_json(list: &[Raid]) -> serde_json::Value {
    serde_json::Value::Array(
        list.iter()
            .filter(|r| r.end.is_none())
            .map(|r| {
                serde_json::json!({
                    "id": r.id, "center": r.center, "level": r.level, "total": r.total, "wave": r.wave,
                    "age": r.age, "cooldown": r.cooldown, "villagers": r.villagers_at_start, "max_hp": r.max_hp,
                })
            })
            .collect(),
    )
}

/// karo-state.json から戻す
fn load_json(v: &serde_json::Value) -> Vec<Raid> {
    let mut out = vec![];
    for r in v.as_array().into_iter().flatten() {
        let f = |k: &str| r.get(k).and_then(|x| x.as_f64()).unwrap_or(0.0);
        let c = r.get("center").and_then(|x| x.as_array()).map(|a| [0, 1, 2].map(|i| a.get(i).and_then(|x| x.as_f64()).unwrap_or(0.0) as f32));
        let Some(center) = c else { continue };
        out.push(Raid {
            id: f("id") as u32,
            wait: 100,
            center,
            level: f("level") as i32,
            total: f("total") as i32,
            wave: f("wave") as i32,
            raiders: vec![],
            max_hp: (f("max_hp") as f32).max(1.0),
            cooldown: f("cooldown") as u32,
            age: f("age") as u64,
            viewers: HashSet::new(),
            end: None,
            villagers_at_start: f("villagers") as usize,
            sent_hp: -1.0,
            title: "Raid",
        });
    }
    out
}

fn is_villager(m: &super::Mob) -> bool {
    matches!(m.def().id.as_str(), "minecraft:villager_v2" | "minecraft:villager")
}

impl Raids {
    /// パトロールが避ける、村らしい所か。そのチャンクのまわり（5×5）が村か: ベッドのあるチャンクと仕事場のブロックのあるチャンクがどちらもある。
    pub fn is_village(&mut self, shared: &Shared, cx: i32, cz: i32) -> bool {
        let Some(w) = shared.world_in(0) else { return false };
        let beds = self.beds.get_or_insert_with(|| shared.blocks.states.iter().filter(|b| b.name == "minecraft:bed").map(|b| b.network_hash).collect());
        let mut bed = false;
        for x in cx - 2..=cx + 2 {
            for z in cz - 2..=cz + 2 {
                if w.chunk_has_any(x, z, beds, &shared.blocks, shared.fallback_block) {
                    bed = true;
                    break;
                }
            }
            if bed {
                break;
            }
        }
        if !bed {
            return false;
        }
        let jobs = self.jobs.get_or_insert_with(|| shared.blocks.states.iter().filter(|b| super::villager::job_of_block(&b.name).is_some()).map(|b| b.network_hash).collect());
        for x in cx - 2..=cx + 2 {
            for z in cz - 2..=cz + 2 {
                if w.chunk_has_any(x, z, jobs, &shared.blocks, shared.fallback_block) {
                    return true;
                }
            }
        }
        false
    }
}

/// 村が無くなったか: 中心のまわり（横 80・縦 ±64。襲撃を始めるときの is_village の 5×5 チャンクより広く）にベッドが 1 つも無い。
/// 統合版: 村に数えられなくなる（持ち主のいるベッド・鐘・仕事場のブロックがすべて壊された）と襲撃は「Raid - Defeat」で終わる
/// （https://minecraft.wiki/w/Raid の Defeat。2026-12-19 に読んだ）。仕事場だけの建物は統合版では村にならない
/// （https://minecraft.wiki/w/Village_mechanics）ので、ベッドが 0 なら無くなったとみなす（推測。BDS では未確かめ）。
/// 中心のチャンクをまだ調べていない（spots に無い）ときは分からないので false。
pub fn village_gone(spots: &super::spots::Spots, c: [f32; 3]) -> bool {
    use super::spots::Kind;
    let cb = [c[0].floor() as i32, c[1].floor() as i32, c[2].floor() as i32];
    if spots.known(0, cb).is_none() {
        return false;
    }
    spots.near_f(0, c, 80.0, 64.0, |k| k == Kind::Bed).is_empty()
}

/// 村人の数（中心から 64 ブロック・地上）
fn villagers_near(m: &Mobs, c: [f32; 3]) -> Vec<(u64, [f32; 3])> {
    m.list
        .values()
        .filter(|x| x.dim == 0 && x.dead.is_none() && x.health > 0.0 && is_villager(x) && (x.pos[0] - c[0]).powi(2) + (x.pos[2] - c[2]).powi(2) <= 64.0 * 64.0)
        .map(|x| (x.rid, x.pos))
        .collect()
}

/// 襲撃者・パトロールが立てない床（minecraft.wiki「Raid」統合版: 湧く床は「葉と足場以外のブロック（上に空きがあること）」。
/// レッドストーンの部品・柵・ベッドのような変わった物でもよい）
fn raid_floor_bad(shared: &Shared, h: u32) -> bool {
    let n = crate::game::blocks::state::short(&shared.blocks, h);
    n.ends_with("leaves") || n == "scaffolding"
}

/// 襲撃の波の湧く所: その列で、村の中心の高さ ±16 の中（minecraft.wiki「Raid」統合版: 村の中心の 128×32×128 の中・地上でも地下でもよい）の、
/// 上から見ていちばん高い「下が立てる床（葉・足場でない）・体の 2 マスが空き・水や溶岩でない」所。無ければ None。
/// 前は列のいちばん上のブロックの上に置いていて、木の葉の上にも湧き、地下の村でも地上に湧いていた（12/19 #1545 資源1 の襲撃者トラップ）
fn wave_spot(m: &mut Mobs, shared: &Shared, x: i32, z: i32, cy: i32) -> Option<[f32; 3]> {
    let t = m.terrain_in(0);
    for y in ((cy - 16)..=(cy + 16)).rev() {
        let below = [x, y - 1, z];
        if !t.passable(shared, [x, y, z]) || !t.passable(shared, [x, y + 1, z]) || t.is_water(shared, [x, y, z]) || t.is_water(shared, [x, y + 1, z]) {
            continue;
        }
        if !t.standable(shared, below) || t.is_water(shared, below) {
            continue;
        }
        let h = t.block(shared, below);
        if raid_floor_bad(shared, h) {
            continue;
        }
        return Some([x as f32 + 0.5, y as f32, z as f32 + 0.5]);
    }
    None
}

/// パトロールの湧く所（地上: その列のいちばん上のブロックの 1 つ上）。水・溶岩・自然に湧かない床（葉・ガラスなど。spawn::floor_ok）・
/// 体の 2 マスがふさがっている所なら None（BDS の spawn_rules/pillager_patrol.json は spawns_on_surface。湧く床の決まりはほかのモブと同じ）
fn ground(m: &mut Mobs, shared: &Shared, x: i32, z: i32) -> Option<[f32; 3]> {
    let w = shared.world_in(0)?;
    let y = w.top_y(x, z, &shared.blocks, shared.air, shared.fallback_block)?;
    let top = w.block_at([x, y, z], &shared.blocks, shared.air, shared.fallback_block)?;
    let n = crate::game::blocks::state::short(&shared.blocks, top);
    if n.contains("water") || n.contains("lava") {
        return None;
    }
    let t = m.terrain_in(0);
    if !t.standable(shared, [x, y, z]) || !super::spawn::floor_ok(t, shared, [x, y, z]) || !t.passable(shared, [x, y + 1, z]) || !t.passable(shared, [x, y + 2, z]) {
        return None;
    }
    Some([x as f32 + 0.5, (y + 1) as f32, z as f32 + 0.5])
}

/// 1 tick ごと（mobs::tick から）。
#[allow(clippy::too_many_arguments)]
pub fn tick(m: &mut Mobs, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, difficulty: i32, players: &[PlayerView]) {
    let _ = ents;
    let now = m.tick;
    let mut r = std::mem::take(&mut m.raids);
    // 起こし直した: karo-state.json の襲撃を戻す（1 回だけ）
    if !r.restored {
        r.restored = true;
        let saved = shared.ws.raids.lock().unwrap().clone();
        r.list = load_json(&saved);
        r.next_id = r.list.iter().map(|x| x.id).max().unwrap_or(0) + 1;
        for x in &r.list {
            eprintln!("襲撃: 続きを戻した 番号 {} {:?} 波 {}/{}", x.id, x.center, x.wave, x.total);
        }
    }
    let _dim = crate::game::dim::enter(0);
    // ヴェックスの寿命・牙の見た目
    if !r.timed.is_empty() {
        let (due, keep): (Vec<_>, Vec<_>) = r.timed.drain(..).partition(|x| x.1 <= now);
        r.timed = keep;
        for (rid, _) in due {
            if let Some(x) = m.list.get_mut(&rid) {
                x.health = 0.0; // 次の tick の「体力 0」で死ぬ
            }
        }
    }
    if !r.fangs.is_empty() {
        let (due, keep): (Vec<_>, Vec<_>) = r.fangs.drain(..).partition(|x| x.1 <= now);
        r.fangs = keep;
        for (rid, _, viewers) in due {
            send_to(out, &viewers, &pk::remove_actor(rid as i64));
        }
    }
    // パトロール（KARO_PATROL_TICKS は試験用: その間隔で、時刻と確率を見ずに湧かせる）
    let test_every = patrol_test_ticks();
    let every = |rng: &mut Rng| test_every.unwrap_or_else(|| 12000 + rng.range(0, 1200) as u64);
    if r.next_patrol == 0 {
        r.next_patrol = now + every(rng);
    }
    if now >= r.next_patrol {
        r.next_patrol = now + every(rng);
        patrol(m, &mut r, shared, rng, difficulty, players, test_every.is_some());
    }
    // 不吉な予感を持つ人が村に入ったか（0.5 秒に 1 回。試練のスポナー（trial.rs）と同じ tick で、こちらが先: BDS 1.26.70.3 実測で、
    // 村と試練のスポナーの両方の条件を満たすと襲撃の予感になった）
    if now % 10 == 7 && difficulty > 0 {
        let mut seen = HashSet::new();
        let mut villages = None;
        for (&id, s) in sessions.iter_mut() {
            if s.state != State::InGame || s.dead || s.dim != 0 || s.game_mode == 6 {
                continue;
            }
            let Some(amp) = s.body.effects.get(fx::BAD_OMEN).map(|e| e.amplifier) else { continue };
            seen.insert(id);
            let c = ((s.position[0].floor() as i32) >> 4, (s.position[2].floor() as i32) >> 4);
            if r.checked.get(&id) == Some(&c) {
                continue;
            }
            let feet = [s.position[0], s.position[1] - 1.62, s.position[2]];
            // 村はベッドを持つ村人がいる所だけ（BDS 1.26.70.3 実測 12/22: ベッドだけ・ベッド＋職業ブロック・さらに鐘、では何も起きず、
            // 村人が 1 人ベッドを持つと襲撃の予感。前はベッドと職業ブロックが近くにあれば村と見ていて、寝室と樽などのある
            // 試練の間で不吉な瓶を飲むと、試練の予感でなく襲撃になった）。鐘の村（bell.rs）の中なら中心は鐘・無ければ人の場所
            let bell = super::bell::village_at(&m.newworld.spots, 0, feet);
            if !super::vlife::in_village(villages.get_or_insert_with(|| super::vlife::villages(m)), bell.as_ref(), 0, feet) {
                continue;
            }
            r.checked.insert(id, c);
            // 行動パックの player.json の spell_effects（raid_trigger の出来事で足す組）。無ければバニラと同じ 不吉な予感 → 襲撃の予感 30 秒
            match &crate::game::bp::entity::player_vals().raid_spell {
                Some(sp) => {
                    for r in &sp.remove {
                        if let Some(id) = fx::id_of(r) {
                            s.remove_effect(id);
                        }
                    }
                    for (name, ticks, a) in &sp.add {
                        if let Some(id) = fx::id_of(name) {
                            s.add_effect(id, if id == fx::RAID_OMEN { amp } else { *a }, *ticks, true);
                        }
                    }
                }
                None => {
                    s.remove_effect(fx::BAD_OMEN);
                    s.add_effect(fx::RAID_OMEN, amp, OMEN_TICKS, true);
                }
            }
            r.pending.push((id, bell.as_ref().map(|v| v.center()).unwrap_or(feet), amp + 1, now + OMEN_TICKS as u64, bell.is_some()));
            eprintln!("襲撃: {} が村に入った（強さ {}）→ 30 秒後に始まる {:?}（{}）", s.identity.display_name, amp + 1, feet, match &bell {
                Some(v) => format!("鐘 {:?} の村・ベッド {}・仕事場 {}・範囲 {:?}〜{:?}", v.bell, v.beds, v.jobs, v.lo, v.hi),
                None => "鐘の無い村".to_string(),
            });
        }
        r.checked.retain(|k, _| seen.contains(k));
    }
    // 行動パックのモブの raid_trigger: 村（上と同じ）に入ったら triggered_event（チャンクが変わったときだけ見る）
    if now % 20 == 7 {
        let ids: Vec<u64> = m.list.values().filter(|x| x.dead.is_none() && x.dim == 0 && x.def().bpx.as_ref().is_some_and(|b| b.raid_trigger.is_some())).map(|x| x.rid).collect();
        let mut villages = None;
        for rid in ids {
            let Some(x) = m.list.get(&rid) else { continue };
            let (pos, c) = (x.pos, ((x.pos[0].floor() as i32) >> 4, (x.pos[2].floor() as i32) >> 4));
            if x.bpx.as_ref().and_then(|s| s.raid_chunk) == Some(c) {
                continue;
            }
            let bell = super::bell::village_at(&m.newworld.spots, 0, pos);
            let inside = super::vlife::in_village(villages.get_or_insert_with(|| super::vlife::villages(m)), bell.as_ref(), 0, pos);
            let Some(x) = m.list.get_mut(&rid) else { continue };
            x.bpx.get_or_insert_with(Default::default).raid_chunk = Some(c);
            if inside {
                if let Some(t) = x.def().bpx.as_ref().and_then(|b| b.raid_trigger.clone()) {
                    let mut w = super::custom::Wd::sh(shared);
                    super::custom::fire_trig(x, &t, rng, &mut w);
                }
            }
        }
    }
    // 襲撃の予感が切れた → 始まる
    if !r.pending.is_empty() {
        let (due, keep): (Vec<_>, Vec<_>) = r.pending.drain(..).partition(|x| x.3 <= now);
        r.pending = keep;
        for (id, mut c, level, _, at_bell) in due {
            if let Some(s) = sessions.get_mut(&id) {
                s.remove_effect(fx::RAID_OMEN);
                if s.dim == 0 && !s.dead && !at_bell {
                    c = [s.position[0], s.position[1] - 1.62, s.position[2]];
                }
            }
            start(m, &mut r, c, level, difficulty);
        }
    }
    if !r.list.is_empty() {
        let mut raids = std::mem::take(&mut r.list);
        // 読み込まれた襲撃者を番号で戻す（1 秒に 1 回）
        if now % 20 == 9 {
            for raid in raids.iter_mut() {
                for x in m.list.values_mut() {
                    // can_join_raid: 襲撃の中心から 96 ブロック以内に来た襲撃に属さないモブは、始まった襲撃に加わる（Java の Raider.aiStep の getRaidAt。
                    // 1 秒に 1 回。バニラの略奪者・ヴィンディケーター・エヴォーカー・ウィッチ・ラヴェジャーと、部品を持つ独自モブ）
                    if x.raid_id == 0 && x.dead.is_none() && x.dim == 0 && raid.end.is_none() && raid.wave > 0 && can_join(x) {
                        let (dx, dy, dz) = (x.pos[0] - raid.center[0], x.pos[1] - raid.center[1], x.pos[2] - raid.center[2]);
                        if dx * dx + dy * dy + dz * dz < 96.0 * 96.0 {
                            x.raid_id = raid.id;
                            x.persistent = true;
                        }
                    }
                    if x.raid_id == raid.id && x.dead.is_none() && !raid.raiders.contains(&x.rid) {
                        raid.raiders.push(x.rid);
                    }
                }
            }
        }
        let before = raids.len();
        raids.retain_mut(|raid| tick_one(m, raid, shared, sessions, out, rng, difficulty, now));
        if now % 100 == 0 || raids.len() != before {
            *shared.ws.raids.lock().unwrap() = save_json(&raids);
        }
        r.list = raids;
    } else if now % 100 == 0 {
        let mut g = shared.ws.raids.lock().unwrap();
        if !g.as_array().is_some_and(|a| a.is_empty()) {
            *g = serde_json::Value::Array(vec![]);
        }
    }
    m.raids = r;
}

/// 襲撃を始める（近くに襲撃があれば強さを上げるだけ）。
pub fn start(m: &Mobs, r: &mut Raids, c: [f32; 3], level: i32, difficulty: i32) {
    if let Some(x) = r.list.iter_mut().find(|x| x.end.is_none() && (x.center[0] - c[0]).powi(2) + (x.center[2] - c[2]).powi(2) <= BAR_RANGE * BAR_RANGE) {
        x.level = x.level.max(level).min(5);
        return;
    }
    let waves = match difficulty {
        0 | 1 => 3,
        2 => 5,
        _ => 7,
    };
    let level = level.clamp(1, 5);
    let total = waves + (level > 1) as i32;
    let v = villagers_near(m, c).len();
    r.next_id = r.next_id.max(1);
    let id = r.next_id;
    r.next_id += 1;
    eprintln!("襲撃: 始まる {:?} 強さ {level} 波 {total}・村人 {v}（番号 {id}）", c);
    r.list.push(Raid { id, wait: 0, center: c, level, total, wave: 0, raiders: vec![], max_hp: 1.0, cooldown: WAVE_GAP, age: 0, viewers: HashSet::new(), end: None, villagers_at_start: v, sent_hp: -1.0, title: "Raid" });
}

/// 1 つの襲撃を進める。続けるなら true。
#[allow(clippy::too_many_arguments)]
fn tick_one(m: &mut Mobs, raid: &mut Raid, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, difficulty: i32, now: u64) -> bool {
    raid.age += 1;
    // 見ている人（中心から 96 ブロック・地上）
    if now % 10 == 0 || raid.age == 1 {
        let c = raid.center;
        let near: HashSet<ConnId> = sessions
            .iter()
            .filter(|(_, s)| s.state == State::InGame && s.dim == 0 && (s.position[0] - c[0]).powi(2) + (s.position[2] - c[2]).powi(2) <= BAR_RANGE * BAR_RANGE)
            .map(|(&i, _)| i)
            .collect();
        for &v in near.difference(&raid.viewers) {
            if let Some(s) = sessions.get(&v) {
                out.push(v, boss(s.runtime_id, 0, raid.title, raid.sent_hp.max(0.0)));
            }
        }
        for &v in raid.viewers.difference(&near) {
            if let Some(s) = sessions.get(&v) {
                out.push(v, boss(s.runtime_id, 2, raid.title, 0.0));
            }
        }
        raid.viewers = near;
    }
    // 人が近くにいない間は進めない（チャンクが読まれず襲撃者がいないように見えるため）
    if raid.viewers.is_empty() && raid.end.is_none() {
        raid.age -= 1;
        return true;
    }
    // 起こし直したあと: 襲撃者のチャンクが読まれるまで待つ
    if raid.wait > 0 {
        raid.wait -= 1;
        return true;
    }
    let set_bar = |raid: &mut Raid, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, title: &'static str, hp: f32| {
        let retitle = title != raid.title;
        raid.title = title;
        if retitle || (hp - raid.sent_hp).abs() > 0.005 {
            raid.sent_hp = hp;
            for &v in &raid.viewers {
                if let Some(s) = sessions.get(&v) {
                    if retitle {
                        out.push(v, boss(s.runtime_id, 5, title, hp));
                    }
                    out.push(v, boss(s.runtime_id, 4, title, hp));
                }
            }
        }
    };
    // 終わったあと 10 秒は勝ち/負けを出しておく（その間お祝い）
    if let Some((won, left)) = raid.end {
        let left = left.saturating_sub(1);
        raid.end = Some((won, left));
        if left % 20 == 10 {
            celebrate(m, raid, won, shared, sessions, out, rng);
        }
        if left == 0 {
            for &v in &raid.viewers {
                if let Some(s) = sessions.get(&v) {
                    out.push(v, boss(s.runtime_id, 2, raid.title, 0.0));
                }
            }
            eprintln!("襲撃: 終わり（{}）", if won { "勝ち" } else { "負け" });
            return false;
        }
        return true;
    }
    raid.raiders.retain(|rid| m.list.get(rid).is_some_and(|x| x.dead.is_none() && x.health > 0.0));
    if raid.raiders.is_empty() {
        if raid.wave >= raid.total {
            // 勝ち: 近くの人に村の英雄
            for &v in &raid.viewers {
                if let Some(s) = sessions.get_mut(&v) {
                    if !s.dead {
                        s.add_effect(fx::VILLAGE_HERO, (raid.level - 1).clamp(0, 4), 48000, true);
                    }
                }
            }
            set_bar(raid, sessions, out, "Raid - Victory", 1.0);
            raid.end = Some((true, 200));
            eprintln!("襲撃: 勝ち（波 {}）", raid.wave);
            return true;
        }
        raid.cooldown = raid.cooldown.saturating_sub(1);
        set_bar(raid, sessions, out, "Raid", 1.0 - raid.cooldown as f32 / WAVE_GAP as f32);
        if raid.cooldown == 0 {
            spawn_wave(m, raid, shared, rng, difficulty);
            raid.cooldown = WAVE_GAP;
            for &v in &raid.viewers {
                if let Some(s) = sessions.get(&v) {
                    out.push(v, super::mob_sound("raid.horn", s.position, "minecraft:player"));
                }
            }
        }
    } else {
        let hp: f32 = raid.raiders.iter().filter_map(|r| m.list.get(r)).map(|x| x.health.max(0.0)).sum();
        set_bar(raid, sessions, out, "Raid", (hp / raid.max_hp).clamp(0.0, 1.0));
    }
    // 1 秒に 1 回: 村人を狙う・負けの判定
    if now % 20 == 11 {
        let vil = villagers_near(m, raid.center);
        let gone = village_gone(&m.newworld.spots, raid.center);
        if (raid.villagers_at_start > 0 && vil.is_empty()) || raid.age > RAID_TIMEOUT || gone {
            set_bar(raid, sessions, out, "Raid - Defeat", 0.0);
            raid.end = Some((false, 200));
            eprintln!("襲撃: 負け（村人 {}・{} tick・村が無くなった {gone}）", vil.len(), raid.age);
            return true;
        }
        let mut hits: Vec<(u64, f32, [f32; 3])> = vec![];
        for rid in &raid.raiders {
            let Some(x) = m.list.get_mut(rid) else { continue };
            if x.ai.target.is_some() {
                continue; // 人か、モブ（mobfight.rs）と戦っている
            }
            let near = vil.iter().map(|(v, p)| (*v, *p, (p[0] - x.pos[0]).powi(2) + (p[2] - x.pos[2]).powi(2))).filter(|t| t.2 <= 32.0 * 32.0 && (t.1[1] - x.pos[1]).abs() < 4.0).min_by(|a, b| a.2.total_cmp(&b.2));
            match near {
                Some((v, p, d2)) if d2 <= 2.0 * 2.0 => {
                    let dmg = if x.def().attack > 0.0 { x.def().attack } else { 4.0 };
                    hits.push((v, dmg, x.pos));
                    x.ai.look_at = Some([p[0], p[1] + 1.5, p[2]]);
                    send_to(out, &x.viewers, &pk::animate(1, x.rid, 0.0));
                }
                Some((_, p, _)) => {
                    x.ai.goal = Some((p, 1.0));
                    x.ai.path.clear();
                    x.ai.path_goal = None;
                }
                None => {
                    let c = raid.center;
                    if x.ai.goal.is_none() && (c[0] - x.pos[0]).powi(2) + (c[2] - x.pos[2]).powi(2) > 16.0 * 16.0 {
                        x.ai.goal = Some((c, 1.0));
                    }
                }
            }
        }
        for (v, dmg, from) in hits {
            if let Some(x) = m.list.get_mut(&v) {
                x.hurt(dmg, &super::Hit { player: None, fire: false, from: Some(from), kb: 0.0, cause: "entity_attack" }, out);
                // 逃げる
                x.ai.panic_until = x.age + 60;
            }
        }
    }
    true
}

/// 波を出す（中心から 24〜32 ブロックの地面に、まとまって）
fn spawn_wave(m: &mut Mobs, raid: &mut Raid, shared: &Shared, rng: &mut Rng, difficulty: i32) {
    raid.wave += 1;
    let normal = raid.total - (raid.level > 1) as i32;
    let idx = if raid.wave > normal { normal } else { raid.wave }.clamp(1, 7) as usize;
    let c = raid.center;
    let mut at = None;
    for _ in 0..20 {
        let a = rng.f32() * std::f32::consts::TAU;
        let d = 24.0 + rng.f32() * 8.0;
        let (x, z) = ((c[0] + a.cos() * d).floor() as i32, (c[2] + a.sin() * d).floor() as i32);
        if let Some(p) = wave_spot(m, shared, x, z, c[1].floor() as i32) {
            at = Some(p);
            break;
        }
    }
    let at = at.unwrap_or([c[0], c[1] + 1.0, c[2]]);
    let mut total_hp = 0.0;
    let mut captain = false;
    let mut riders = 0;
    for (name, counts) in WAVES {
        let Some(def) = def_index(name) else { continue };
        let mut n = counts[idx];
        if matches!(*name, "minecraft:pillager" | "minecraft:vindicator") && n > 0 {
            n += match difficulty {
                3 => rng.range(0, 2),
                2 => rng.range(0, 1),
                _ => 0,
            };
        }
        for _ in 0..n {
            // まとまって湧く: 見つけた所のまわり ±2 の列で、同じ決まりの所（無ければ見つけた所）
            let (bx, bz) = (at[0].floor() as i32 + rng.range(-2, 2), at[2].floor() as i32 + rng.range(-2, 2));
            let p = wave_spot(m, shared, bx, bz, at[1].floor() as i32).filter(|q| (q[1] - at[1]).abs() <= 2.0).unwrap_or(at);
            let yaw = (c[2] - p[2]).atan2(c[0] - p[0]).to_degrees() - 90.0;
            let rid = m.spawn(shared, def, p, yaw, true);
            if let Some(x) = m.list.get_mut(&rid) {
                x.ai.goal = Some((c, 1.0));
                x.raid_id = raid.id;
                // 波の隊長（ピリジャーかヴィンディケーターの最初の 1 体）
                if !captain && matches!(*name, "minecraft:pillager" | "minecraft:vindicator") {
                    captain = true;
                    x.captain = true;
                }
                total_hp += x.health;
            }
            raid.raiders.push(rid);
            // ラヴェジャーに乗る襲撃者
            if *name == "minecraft:ravager" {
                let rider = if idx == 5 {
                    Some("minecraft:pillager")
                } else if idx >= 7 {
                    Some(if riders == 0 { "minecraft:evocation_illager" } else { "minecraft:vindicator" })
                } else {
                    None
                };
                if let Some(rd) = rider.and_then(def_index) {
                    riders += 1;
                    let r2 = m.spawn(shared, rd, [p[0], p[1] + 2.1, p[2]], yaw, true);
                    if let Some(x) = m.list.get_mut(&r2) {
                        x.mount = Some(rid);
                        x.raid_id = raid.id;
                        total_hp += x.health;
                    }
                    raid.raiders.push(r2);
                }
            }
        }
    }
    raid.max_hp = total_hp.max(1.0);
    eprintln!("襲撃: 波 {}/{} に {} 体 {:?}", raid.wave, raid.total, raid.raiders.len(), at);
}

/// パトロールを湧かせる（force は試験用: 時刻と確率を見ない）。湧いた数。
pub fn patrol(m: &mut Mobs, r: &mut Raids, shared: &Shared, rng: &mut Rng, difficulty: i32, players: &[PlayerView], force: bool) -> usize {
    if difficulty == 0 || !shared.body.gamerules.bool("domobspawning") {
        return 0;
    }
    {
        let ev = shared.ws.mob_events.lock().unwrap();
        if !ev.get("events_enabled").copied().unwrap_or(true) || !ev.get("minecraft:pillager_patrols_event").copied().unwrap_or(true) {
            return 0;
        }
    }
    let t = shared.time.load(std::sync::atomic::Ordering::Relaxed).rem_euclid(24000);
    if !force && (!(13000..23000).contains(&t) || rng.range(0, 4) != 0) {
        return 0;
    }
    let cand: Vec<&PlayerView> = players.iter().filter(|p| p.dim == 0 && p.targetable).collect();
    if cand.is_empty() {
        return 0;
    }
    let p = cand[rng.range(0, cand.len() as i32 - 1) as usize];
    let sign = |rng: &mut Rng| if rng.range(0, 1) == 0 { -1.0 } else { 1.0 };
    let x = (p.feet[0] + (24.0 + rng.range(0, 24) as f32) * sign(rng)).floor() as i32;
    let z = (p.feet[2] + (24.0 + rng.range(0, 24) as f32) * sign(rng)).floor() as i32;
    if r.is_village(shared, x >> 4, z >> 4) {
        return 0;
    }
    let Some(at) = ground(m, shared, x, z) else { return 0 };
    let Some(def) = def_index("minecraft:pillager") else { return 0 };
    let n = (difficulty + 1 + rng.range(0, 1)).clamp(2, 5);
    for i in 0..n {
        let (bx, bz) = (at[0].floor() as i32 + rng.range(-2, 2), at[2].floor() as i32 + rng.range(-2, 2));
        let q = ground(m, shared, bx, bz).filter(|q| (q[1] - at[1]).abs() <= 2.0).unwrap_or(at);
        let rid = m.spawn(shared, def, q, rng.f32() * 360.0, false);
        if i == 0 {
            r.captains.insert(rid);
            if let Some(x) = m.list.get_mut(&rid) {
                x.captain = true;
            }
        }
    }
    r.captains.retain(|c| m.list.contains_key(c));
    eprintln!("パトロール: ピリジャー {n} 体 {:?}（隊長つき）", at);
    n as usize
}

/// 隊長が死んだ（mobs::tick の死ぬ所から）: プレイヤーが倒したなら不吉な瓶（強さ 0〜4）を落とす。
pub fn captain_died(r: &mut Raids, mob: &super::Mob, shared: &Shared, ents: &mut Entities, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng) {
    // パトロールの隊長（襲撃の隊長は落とさない。起こし直したあとは KaroCaptain で分かる）
    let patrol_captain = r.captains.remove(&mob.rid) || (mob.captain && mob.raid_id == 0);
    if !patrol_captain {
        return;
    }
    let by_player = mob.last_player_hit.is_some_and(|(_, at, _)| mob.age < at + 100);
    if !by_player || !shared.body.gamerules.bool("domobloot") {
        return;
    }
    let Some(info) = shared.tables.by_name("minecraft:ominous_bottle") else { return };
    let st = Stack { id: info.id, meta: rng.range(0, 4) as u32, count: 1, block_rid: 0, nbt: None, stack_id: 0 };
    ents.spawn_item(shared, sessions, out, st, mob.center(), [0.0, 0.2, 0.0], 10);
}

/// 牙の見た目（AddActor minecraft:evocation_fang）
fn fang_add(rid: u64, pos: [f32; 3], yaw: f32) -> Vec<u8> {
    packet(13, |w| {
        w.vari64(rid as i64).varu64(rid).string("minecraft:evocation_fang");
        w.vec3(pos).vec3([0.0; 3]).f32(0.0).f32(yaw).f32(yaw).f32(yaw);
        w.varu32(0);
        w.varu32(1);
        w.varu32(0).varu32(7).u8(7);
        w.vari64(0);
        w.varu32(0).varu32(0);
        w.varu32(0);
        w.bool(false);
    })
}

/// エヴォーカーの魔法（Shoot の代わり）: ヴェックスが少なければ 3 体呼ぶ、でなければ相手までの線に牙（当たると 6）。
#[allow(clippy::too_many_arguments)]
pub fn evoker_cast(m: &mut Mobs, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, mob: u64, to: [f32; 3], out: &mut Outbox, rng: &mut Rng) {
    let Some(mb) = m.list.get(&mob) else { return };
    let (from, viewers, d, dim) = (mb.pos, mb.viewers.clone(), mb.def(), mb.dim);
    send_to(out, &viewers, &super::mob_sound("cast.spell", mb.eye(), &d.id));
    let vexes = m.list.values().filter(|x| x.def().id == "minecraft:vex" && x.dead.is_none() && (x.pos[0] - from[0]).powi(2) + (x.pos[2] - from[2]).powi(2) < 16.0 * 16.0).count();
    if vexes < 4 && rng.range(0, 2) == 0 {
        if let Some(def) = def_index("minecraft:vex") {
            let _dim = crate::game::dim::enter(dim);
            for _ in 0..3 {
                let p = [from[0] + rng.f32() * 2.0 - 1.0, from[1] + 1.0, from[2] + rng.f32() * 2.0 - 1.0];
                let rid = m.spawn(shared, def, p, 0.0, false);
                let life = 20 * (30 + rng.range(0, 89)) as u64;
                m.raids.timed.push((rid, m.tick + life));
            }
            send_to(out, &viewers, &super::mob_sound("prepare.summon", from, &d.id));
        }
        return;
    }
    // 牙: 相手まで 1 ブロックおきに最大 16 本
    let (dx, dz) = (to[0] - from[0], to[2] - from[2]);
    let len = (dx * dx + dz * dz).sqrt().max(0.1);
    let n = (len.ceil() as i32).clamp(1, 16);
    let yaw = dz.atan2(dx).to_degrees() - 90.0;
    let mut pts = vec![];
    for i in 1..=n {
        let k = i as f32 / len;
        let p = [from[0] + dx * k.min(1.0), from[1], from[2] + dz * k.min(1.0)];
        let rid = shared.next_entity_id();
        send_to(out, &viewers, &fang_add(rid, p, yaw));
        m.raids.fangs.push((rid, m.tick + 22, viewers.clone()));
        pts.push(p);
    }
    send_to(out, &viewers, &super::mob_sound("fang", to, "minecraft:evocation_fang"));
    for s in sessions.values_mut() {
        if s.state != State::InGame || s.dim != dim || s.dead {
            continue;
        }
        let f = [s.position[0], s.position[1] - 1.62, s.position[2]];
        if pts.iter().any(|p| (p[0] - f[0]).powi(2) + (p[2] - f[2]).powi(2) <= 1.0 && (p[1] - f[1]).abs() < 2.0) {
            let src = crate::game::survival::Source { key: "death.attack.indirectMagic", armour: false, resistance: true, fire: false, attacker: Some("%entity.evocation_illager.name".into()) };
            crate::game::survival::hurt(s, shared, 6.0, src);
        }
    }
    // 牙はモブにも 6（BDS 1.26.70.3: 村人・スノーゴーレムに magic 6）。襲撃の仲間（illager）には当たらない
    let hit: Vec<u64> = m
        .list
        .values()
        .filter(|x| x.rid != mob && x.dim == dim && x.dead.is_none() && x.stand.is_none() && x.hang.is_none() && x.def().vehicle.is_none() && !x.def().families.iter().any(|f| f == "illager" || f == "vex"))
        .filter(|x| pts.iter().any(|p| (p[0] - x.pos[0]).powi(2) + (p[2] - x.pos[2]).powi(2) <= (0.5 + x.def().width / 2.0).powi(2) && (p[1] - x.pos[1]).abs() < 2.0))
        .map(|x| x.rid)
        .collect();
    let diff = shared.body.difficulty();
    for r in hit {
        super::mobfight::strike(m, mob, r, 6.0, "magic", diff, out, rng);
    }
}

/// 牙を 1 本その場に出す（/summon evocation_fang。BDS 1.26.70.3 で出せる）。近く（64 ブロック）の人に見え、
/// 1 ブロック以内の人とモブに 6（エヴォーカーの牙と同じ）。22 tick で消える。
pub fn fang_at(m: &mut Mobs, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, pos: [f32; 3], dim: i32, out: &mut Outbox) {
    let viewers: HashSet<ConnId> = sessions
        .iter()
        .filter(|(_, s)| s.state == State::InGame && s.dim == dim && (s.position[0] - pos[0]).powi(2) + (s.position[2] - pos[2]).powi(2) < 64.0 * 64.0)
        .map(|(id, _)| *id)
        .collect();
    let rid = shared.next_entity_id();
    send_to(out, &viewers, &fang_add(rid, pos, 0.0));
    send_to(out, &viewers, &super::mob_sound("fang", pos, "minecraft:evocation_fang"));
    m.raids.fangs.push((rid, m.tick + 22, viewers));
    let near = |f: [f32; 3]| (pos[0] - f[0]).powi(2) + (pos[2] - f[2]).powi(2) <= 1.0 && (pos[1] - f[1]).abs() < 2.0;
    for s in sessions.values_mut() {
        if s.state != State::InGame || s.dim != dim || s.dead || matches!(s.game_mode, 1 | 6) {
            continue;
        }
        if near([s.position[0], s.position[1] - 1.62, s.position[2]]) {
            let src = crate::game::survival::Source { key: "death.attack.indirectMagic", armour: false, resistance: true, fire: false, attacker: None };
            crate::game::survival::hurt(s, shared, 6.0, src);
        }
    }
    for mb in m.list.values_mut() {
        // 邪悪な村人の仲間には当たらない（evocation_fang の damage は illager を除く）
        if mb.dim != dim || mb.dead.is_some() || mb.def().families.iter().any(|f| f == "illager") || !near(mb.pos) {
            continue;
        }
        mb.hurt(6.0, &super::Hit { player: None, fire: false, from: None, kb: 0.0, cause: "magic" }, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn village_gone_rules() {
        use crate::game::mobs::spots::{Kind, Spots};
        let c = [8.5, 64.0, 8.5];
        let mut sp = Spots::default();
        // 中心のチャンクを調べていない → 分からないので終わらせない
        assert!(!village_gone(&sp, c));
        sp.mark_scanned(0, 0, 0);
        // 調べた・ベッドが無い → 村が無い
        assert!(village_gone(&sp, c));
        // 仕事場と鐘だけ → 村が無い（統合版は仕事場だけでは村にならない）
        sp.at.insert((0, [10, 64, 10]), Kind::Job(1));
        sp.at.insert((0, [12, 64, 10]), Kind::Bell);
        assert!(village_gone(&sp, c));
        // 横 80・縦 64 の外のベッドは数えない（ネザーのベッドも）
        sp.at.insert((0, [100, 64, 8]), Kind::Bed);
        sp.at.insert((0, [8, 140, 8]), Kind::Bed);
        sp.at.insert((-1, [8, 64, 8]), Kind::Bed);
        assert!(village_gone(&sp, c));
        // 中のベッドが 1 つでもあれば続く
        sp.at.insert((0, [60, 30, 40]), Kind::Bed);
        assert!(!village_gone(&sp, c));
        // そのベッドを壊す → 終わる
        sp.at.remove(&(0, [60, 30, 40]));
        assert!(village_gone(&sp, c));
    }

    #[test]
    fn wave_table() {
        // 普通（5 波）の 1 波目はピリジャー 4、強さ 2 以上のボーナスは 5 番目の数
        let n: i32 = WAVES.iter().map(|w| w.1[1]).sum();
        assert_eq!(n, 4);
        let bonus: i32 = WAVES.iter().map(|w| w.1[5]).sum();
        assert_eq!(bonus, 10);
    }
}

/// お祝い（終わったあと 1 秒ごと）: 勝ったら村人が跳ねて花火、負けたら襲撃者が跳ねて声。
fn celebrate(m: &mut Mobs, raid: &Raid, won: bool, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng) {
    let c = raid.center;
    let who: Vec<u64> = if won {
        m.list.values().filter(|x| x.dim == 0 && x.vl.is_some() && x.dead.is_none() && (x.pos[0] - c[0]).powi(2) + (x.pos[2] - c[2]).powi(2) <= 32.0 * 32.0).map(|x| x.rid).collect()
    } else {
        raid.raiders.iter().copied().filter(|r| m.list.get(r).is_some_and(|x| x.dead.is_none())).collect()
    };
    let mut rockets = vec![];
    for r in who {
        let Some(x) = m.list.get_mut(&r) else { continue };
        if x.on_ground && x.mount.is_none() {
            x.vel[1] = 0.42;
        }
        if won {
            if rng.range(0, 2) == 0 {
                rockets.push([x.pos[0], x.pos[1] + 1.0, x.pos[2]]);
            }
        } else {
            send_to(out, &x.viewers, &super::mob_sound("celebrate", x.pos, &x.def().id));
        }
    }
    let n = rockets.len();
    for p in rockets {
        super::firework::celebrate(m, shared, sessions, p, out, rng);
    }
    if super::dbg() {
        eprintln!("襲撃: お祝い（{}）花火 {n}", if won { "村人" } else { "襲撃者" });
    }
}

/// can_join_raid を持つか（行動パックの部品。バニラは襲撃者 5 種）
fn can_join(x: &super::Mob) -> bool {
    let d = x.def();
    match d.bpx.as_deref() {
        Some(b) if d.custom.is_some() => b.parts.join_raid.is_some(),
        _ => matches!(d.id.as_str(), "minecraft:pillager" | "minecraft:vindicator" | "minecraft:evocation_illager" | "minecraft:witch" | "minecraft:ravager"),
    }
}
