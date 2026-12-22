//! ベッドで眠る・出現地点・夜を飛ばす・リスポーンアンカー（バニラの統合版に合わせる）。
//!
//! - ベッド: 地上で触ると出現地点になる（「リスポーン地点を設定しました」）。夜（雨は少し早く・雷はいつでも）で、
//!   近く（横 8・縦 5）に敵がいなければ眠る。眠っている姿は PlayerFlags（26）の眠る・BedPosition（28）で、ほかの人にも見える。
//!   眠った人が playerssleepingpercentage（既定 100）% 以上、5 秒眠ると朝（時刻 0）になり、雨がやむ。
//!   起きる: クライアントの StopSleeping（PlayerAction 6）・殴られた・朝になった・ベッドが壊れた。Animate 3（StopSleep）を配る。
//!   ネザー・エンドでは爆発する（respawnblocksexplode が切ってあれば何もしない）。
//! - 生き返る: ベッドが残っていて、まわりに立てる所があればそこへ。無い・ふさがっていれば世界の出現地点へ「ベッドが無いか、ふさがれています」。
//! - リスポーンアンカー: グロウストーンで充填（4 まで）。ネザーで触ると出現地点、ほかの次元で触ると爆発。生き返るたびに 1 減る。
//!
//! 軽さ: 毎 tick 見るのは眠っている人だけ（いなければ何もしない）。爆発はブロックの処理の外（次の tick）で起こす。

use super::blocks::place::{other_half, side, Ctx};
use super::blocks::state::{self, V};
use super::dim;
use super::entities::Entities;
use super::items::Rng;
use super::players::Outbox;
use super::session::{Event, Session, Shared, State};
use crate::nethernet::server::ConnId;
use crate::proto::packets as pk;
use std::collections::HashMap;
use std::sync::Mutex;

#[derive(Default)]
struct Sleep {
    /// 眠っている人 → (ベッドの頭の位置, 次元)
    sleepers: HashMap<ConnId, ([i32; 3], i32)>,
    /// 起こす爆発（次元, 中心, 強さ）
    booms: Vec<(i32, [f32; 3], f32)>,
    /// 「〜人が眠っています」（tell）を送るか: 眠った・起きた
    changed: bool,
    /// 最後に見た、数に入る人の顔ぶれ（数・runtime id の足し算）。入った・出た・次元を移った・死んだ・生き返ったで変わる
    crowd: (usize, u64),
}

static STATE: Mutex<Option<Sleep>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut Sleep) -> R) -> R {
    let mut g = STATE.lock().unwrap();
    f(g.get_or_insert_with(Default::default))
}

/// 眠れる時刻か（晴れ 12542〜23459・雨 12010〜23991・雷はいつでも）。
pub fn can_sleep_now(t: i64, rain: bool, thunder: bool) -> bool {
    if thunder {
        return true;
    }
    let t = t.rem_euclid(24000);
    if rain {
        (12010..=23991).contains(&t)
    } else {
        (12542..=23459).contains(&t)
    }
}

/// 爆発を予約する（次の tick に起こす）。
pub fn queue_boom(d: i32, c: [f32; 3], power: f32) {
    with(|s| s.booms.push((d, c, power)));
}

fn put(c: &Ctx, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, p: [i32; 3], rid: u32) {
    let s = c.shared;
    if c.w.set_block(p, rid, &s.blocks, s.air, s.fallback_block) {
        out.broadcast(sessions, &pk::update_block(p, c.get(p)), None);
    }
}

fn center(p: [i32; 3]) -> [f32; 3] {
    [p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5]
}

/// 眠れるブロックか（ベッド・わらのベッド）
fn is_bed(n: &str) -> bool {
    matches!(n, "bed" | "straw_bed")
}

/// ベッドの頭の側の位置（足を触ったら頭へ）
fn bed_head(c: &Ctx, p: [i32; 3], rid: u32) -> [i32; 3] {
    if state::get_i(&c.shared.blocks, rid, "head_piece_bit") == Some(1) {
        return p;
    }
    other_half(c, p, rid).unwrap_or(p)
}

/// ベッドの occupied_bit を変える。立てるのは頭の側だけ（BDS 1.26.70.3: 足の側は変わらない）。
/// 下ろすときは、前の版が足の側にも立てていた物のために両方を見る。ふつうのベッドは頭のブロックエンティティも送り直す。
fn set_occupied(c: &Ctx, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, head: [i32; 3], on: bool) {
    let rid = c.get(head);
    if !is_bed(c.name(rid)) {
        return;
    }
    let mut parts = vec![head];
    if !on {
        parts.extend(other_half(c, head, rid));
    }
    for p in parts {
        let r = c.get(p);
        if is_bed(c.name(r)) && state::get_i(&c.shared.blocks, r, "occupied_bit") != Some(on as i32) {
            put(c, sessions, out, p, state::set(&c.shared.blocks, r, &[("occupied_bit", V::B(on))]));
            if p == head {
                if let Some(mut be) = c.w.block_entity(p, &c.shared.blocks, c.shared.fallback_block) {
                    use crate::proto::nbt::Value;
                    be.insert("BlockEntityVersion", Value::Int(0));
                    be.insert("x", Value::Int(p[0]));
                    be.insert("y", Value::Int(p[1]));
                    be.insert("z", Value::Int(p[2]));
                    out.broadcast(sessions, &super::blocks::block_actor_data(p, &be), None);
                }
            }
        }
    }
}

/// ベッドの知らせ（BDS 1.26.70.3: Text の type 10 で、灰色の印 §7 のあとに翻訳のキー）
fn bed_text(key: &str) -> Vec<u8> {
    let j = serde_json::json!({ "rawtext": [{ "text": "§7" }, { "translate": key }] });
    crate::proto::packets_cmd::text_object(10, &format!("{j}\n"))
}

/// 出現地点を決める（ベッド・アンカー）。変わったら true。
fn set_spawn(s: &mut Session, p: [i32; 3], d: i32) -> bool {
    if s.extra.bed == Some((p, d)) && s.extra.spawn_point.is_none() {
        return false;
    }
    s.extra.bed = Some((p, d));
    s.extra.spawn_point = None;
    s.queue(pk::set_spawn_position(0, p, d, p));
    true
}

/// 地上で眠っている人・地上にいる人（スペクテイターと死んでいる人は数えない）・眠りの必要な数（割合 0 でも 1 人）
fn counts(sessions: &HashMap<ConnId, Session>, shared: &Shared, deep_only: bool) -> (usize, usize, usize) {
    let players: Vec<&Session> = sessions.values().filter(|s| s.state == State::InGame && s.dim == dim::OVERWORLD && s.game_mode != 6 && !s.dead).collect();
    let sleeping = players.iter().filter(|s| s.body.sleeping.is_some() && (!deep_only || s.body.sleep_ticks >= 100)).count();
    let pct = super::world_state::rule_int(&shared.body.gamerules, "playerssleepingpercentage", 100).max(0) as usize;
    let need = ((players.len() * pct).div_ceil(100)).max(1);
    (sleeping, players.len(), need)
}

/// 「1/3 人が眠っています」の表示。文を作るのは端末で（multiplayer.playersSleeping）、サーバーは LevelEventGeneric 9801 で数だけを送る。
/// BDS 1.26.70.3 の実測（12/22・3 人・割合 100/50/34/0/101）: 中身は ableToSleep（割合が 100 を超えると 0）・overworldPlayerCount（要る人数
/// ＝ 地上の人数 × 割合の切り上げ。割合 0 は 1）・sleepingPlayerCount。ネザーの人にも全員に送る。送るのは眠った・起きた・入った・出た・
/// 次元を移った・死んだとき。夜を飛ばして起きたときは送らない。チャットの文（chat.type.sleeping）は BDS は送らない
/// （前の KDS はこの文だけをほかの人のチャットに出していて、画面の表示が出なかった #1545）
fn tell(sessions: &HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox) {
    if !shared.body.gamerules.bool("showbedmessages") {
        return;
    }
    use crate::proto::nbt::Value;
    let (sleeping, _, need) = counts(sessions, shared, false);
    let able = super::world_state::rule_int(&shared.body.gamerules, "playerssleepingpercentage", 100) <= 100;
    let p = pk::level_event_generic(
        9801,
        &[("ableToSleep", Value::Int(able as i32)), ("overworldPlayerCount", Value::Int(need as i32)), ("sleepingPlayerCount", Value::Int(sleeping as i32))],
    );
    out.broadcast_all(sessions, &p, None);
}

/// ベッドを右クリック（blocks の use_on から。ブロックの錠を持ったまま）。処理したら true。
#[allow(clippy::too_many_arguments)]
pub fn use_bed(c: &Ctx, sessions: &mut HashMap<ConnId, Session>, id: ConnId, p: [i32; 3], rid: u32, ents: &Entities, out: &mut Outbox) -> bool {
    let shared = c.shared;
    let Some(me) = sessions.get(&id) else { return false };
    let d = me.dim;
    let head = bed_head(c, p, rid);
    let foot = other_half(c, head, c.get(head)).unwrap_or(head);
    // ネザー・エンドでは爆発する（強さ 5）
    if d != dim::OVERWORLD {
        if !shared.body.gamerules.bool("respawnblocksexplode") {
            return true;
        }
        put(c, sessions, out, foot, shared.air);
        put(c, sessions, out, head, shared.air);
        for q in [head, foot] {
            c.w.set_block_entity(q, None, &shared.blocks, shared.fallback_block);
        }
        queue_boom(d, center(head), 5.0);
        return true;
    }
    // 遠すぎる（どちらかの場所から横 3・縦 2 まで）
    let feet = [me.position[0], me.position[1] - 1.62, me.position[2]];
    let near = [head, foot].iter().any(|q| (q[0] as f32 + 0.5 - feet[0]).abs() <= 3.5 && (q[2] as f32 + 0.5 - feet[2]).abs() <= 3.5 && (q[1] as f32 - feet[1]).abs() <= 2.5);
    if !near {
        out.push(id, bed_text("tile.bed.tooFar"));
        return true;
    }
    // 出現地点（眠れなくても決まる。統合版と同じ）。わらのベッドは 1 回で壊れるので決めない（BDS では確かめていない）
    let straw = c.name(c.get(head)) == "straw_bed";
    let me = sessions.get_mut(&id).unwrap();
    if !straw && set_spawn(me, head, d) {
        out.push(id, bed_text("tile.bed.respawnSet"));
    }
    if me.body.sleeping.is_some() {
        return true;
    }
    if state::get_i(&shared.blocks, c.get(head), "occupied_bit") == Some(1) {
        out.push(id, bed_text("tile.bed.occupied"));
        return true;
    }
    let t = shared.time.load(std::sync::atomic::Ordering::Relaxed);
    let (rain, thunder) = shared.ws.weather.lock().map(|w| (w.rain, w.thunder)).unwrap_or((false, false));
    if !can_sleep_now(t, rain, thunder) {
        out.push(id, bed_text("tile.bed.noSleep"));
        return true;
    }
    // 近くの敵（横 8・縦 5）。ゾンビピグリンは怒っていなくても眠れない（BDS 1.26.70.3 12/22。エンダーマンは眠れる）
    let hc = center(head);
    let unsafe_ = ents.mobs.list.values().any(|m| {
        m.dim == d && m.dead.is_none() && m.health > 0.0 && (m.def().category == "monster" && m.def().hostile || m.def().id == "minecraft:zombie_pigman") && (m.pos[0] - hc[0]).abs() <= 8.0 && (m.pos[2] - hc[2]).abs() <= 8.0 && (m.pos[1] - hc[1]).abs() <= 5.0
    });
    if unsafe_ {
        out.push(id, bed_text("tile.bed.notSafe"));
        return true;
    }
    // karo.beforeEvents.playerSleep（止めたら眠らない。出現地点はもう決まっている＝統合版でも眠れなくても決まる）
    if crate::script::kevents_work::sleep_before(&sessions[&id], shared, d, head, c.get(head)) {
        return true;
    }
    // 眠る: ベッドの上へ（PMMP と同じく +0.5, +0.5625, +0.5）、occupied_bit を立てる
    let me = sessions.get_mut(&id).unwrap();
    me.body.sleeping = Some(head);
    me.body.sleep_ticks = 0;
    me.teleport([head[0] as f32 + 0.5, head[1] as f32 + 0.5625 + 1.62, head[2] as f32 + 0.5]);
    let name = me.identity.display_name.clone();
    with(|s| s.sleepers.insert(id, (head, d)));
    set_occupied(c, sessions, out, head, true);
    let (sleeping, _, need) = counts(sessions, shared, false);
    with(|s| s.changed = true);
    eprintln!("眠る: {name} {:?}（{sleeping}/{need}）", head);
    crate::script::kevents_work::slept(&sessions[&id], shared, d, head, c.get(head));
    true
}

/// リスポーンアンカーを右クリック。処理したら true（何もしないなら false で、ふつうに置く）。
#[allow(clippy::too_many_arguments)]
pub fn use_anchor(c: &Ctx, sessions: &mut HashMap<ConnId, Session>, id: ConnId, p: [i32; 3], rid: u32, held: Option<&super::items::Stack>, slot: Option<u8>, out: &mut Outbox) -> bool {
    let shared = c.shared;
    let Some(me) = sessions.get(&id) else { return false };
    let d = me.dim;
    let charge = state::get_i(&shared.blocks, rid, "respawn_anchor_charge").unwrap_or(0);
    let glow = held.is_some_and(|h| shared.tables.name(h.id) == "minecraft:glowstone");
    if glow && charge < 4 {
        put(c, sessions, out, p, state::set(&shared.blocks, rid, &[("respawn_anchor_charge", V::I(charge + 1))]));
        out.broadcast(sessions, &super::mobs::mob_sound("respawn_anchor.charge", center(p), ""), None);
        // サバイバルならグロウストーンを 1 つ使う
        if let (Some(slot), true) = (slot, me.game_mode != 1) {
            let me = sessions.get_mut(&id).unwrap();
            let next = me.inv.main[slot as usize].clone().and_then(|mut x| {
                x.count = x.count.saturating_sub(1);
                (x.count > 0).then_some(x)
            });
            me.inv.set(super::inventory::Inv::Main, slot as usize, next);
            me.resend_slot(slot as usize);
            me.events.push(Event::Equipment);
        }
        return true;
    }
    if charge <= 0 {
        return false;
    }
    if d != dim::NETHER {
        if !shared.body.gamerules.bool("respawnblocksexplode") {
            return true;
        }
        put(c, sessions, out, p, shared.air);
        queue_boom(d, center(p), 5.0);
        return true;
    }
    let me = sessions.get_mut(&id).unwrap();
    if set_spawn(me, p, d) {
        out.push(id, pk::text_translate("tile.respawn_anchor.respawnSet", &[]));
        out.broadcast(sessions, &super::mobs::mob_sound("respawn_anchor.set_spawn", center(p), ""), None);
    }
    true
}

/// ベッド・アンカーのまわりで立てる所（足もとの位置）。無ければ None。
fn stand_spot(c: &Ctx, parts: &[[i32; 3]], top: f32) -> Option<[f32; 3]> {
    let free = |q: [i32; 3]| c.replaceable(q) && !matches!(c.name(c.get(q)), "water" | "flowing_water" | "lava" | "flowing_lava" | "fire");
    for &b in parts {
        for dy in [0, -1, 1] {
            for (dx, dz) in [(0, -1), (-1, 0), (0, 1), (1, 0), (-1, -1), (1, -1), (-1, 1), (1, 1)] {
                let q = [b[0] + dx, b[1] + dy, b[2] + dz];
                if parts.contains(&q) {
                    continue;
                }
                if free(q) && free(side(q, 1)) && c.solid(side(q, 0), 1) {
                    return Some([q[0] as f32 + 0.5, q[1] as f32, q[2] as f32 + 0.5]);
                }
            }
        }
    }
    // まわりが全部ふさがっていれば上に立つ
    let b = parts[0];
    let up = side(b, 1);
    (free(up) && free(side(up, 1))).then_some([b[0] as f32 + 0.5, b[1] as f32 + top, b[2] as f32 + 0.5])
}

/// 生き返る次元と場所（目の高さ）。ベッド・アンカーが無ければ世界の出現地点（/spawnpoint）へ、知らせを出す。
pub fn respawn_target(s: &mut Session, shared: &Shared) -> (i32, [f32; 3]) {
    if s.extra.bed.is_some_and(|(p, d)| !super::world_state::sane_block(p) || !dim::known(d)) {
        s.extra.bed = None;
    }
    if let Some((bp, d)) = s.extra.bed {
        let _dim = dim::enter(d);
        if let Some(c) = Ctx::new(shared) {
            let rid = c.get(bp);
            match c.name(rid) {
                "bed" if d == dim::OVERWORLD => {
                    let mut parts = vec![bp];
                    parts.extend(other_half(&c, bp, rid));
                    if let Some(f) = stand_spot(&c, &parts, 0.5625) {
                        return (d, [f[0], f[1] + 1.62, f[2]]);
                    }
                }
                "respawn_anchor" if d == dim::NETHER => {
                    let charge = state::get_i(&shared.blocks, rid, "respawn_anchor_charge").unwrap_or(0);
                    if charge > 0 {
                        if let Some(f) = stand_spot(&c, &[bp], 1.0) {
                            // 1 つ減らす（生き返ったあと、その次元の人へ配る）
                            let next = state::set(&shared.blocks, rid, &[("respawn_anchor_charge", V::I(charge - 1))]);
                            if c.w.set_block(bp, next, &shared.blocks, shared.air, shared.fallback_block) {
                                s.events.push(Event::Broadcast(pk::update_block(bp, next)));
                                s.events.push(Event::Broadcast(super::mobs::mob_sound("respawn_anchor.deplete", center(bp), "")));
                            }
                            return (d, [f[0], f[1] + 1.62, f[2]]);
                        }
                    }
                }
                _ => {}
            }
            let anchor = d == dim::NETHER;
            s.extra.bed = None;
            s.queue(pk::text_translate(if anchor { "tile.respawn_anchor.notValid" } else { "tile.bed.notValid" }, &[]));
        }
    }
    // /spawnpoint・setSpawnPoint で別の次元を決めていればそこ（無くなった独自の次元はオーバーワールド）
    // 使えない出現地点（BDS の「無し」= i32::MIN など）は捨てて世界の出現地点へ（world_state::spawn_point も同じ所で飛ばす）
    if s.extra.spawn_point.is_some_and(|p| !super::world_state::sane_block(p)) {
        s.extra.spawn_point = None;
    }
    let d = if s.extra.spawn_point.is_some() && dim::known(s.extra.spawn_dim) { s.extra.spawn_dim } else { dim::OVERWORLD };
    // 世界の出現地点へ: gamerule spawnradius のまわりの安全な地面へ散らばる（BDS と同じ。0 なら出現地点そのまま。src/game/respawn.rs）
    if s.extra.spawn_point.is_none() {
        if let Some(p) = super::respawn::around_world_spawn(shared, &mut crate::game::items::Rng::new()) {
            return (d, p);
        }
    }
    (d, super::world_state::spawn_point(shared.spawn, &shared.ws, Some(&s.extra)))
}

/// 起きた人の後始末（ベッドを空ける・起きる動き）。reason は karo.afterEvents.playerWake の理由
fn woke(sessions: &HashMap<ConnId, Session>, shared: &Shared, id: ConnId, bed: [i32; 3], d: i32, out: &mut Outbox, reason: &str) {
    let _dim = dim::enter(d);
    if let Some(c) = Ctx::new(shared) {
        // わらのベッドは、起きると壊れる（BDS 1.26.70.3: 両方の場所にかけら 2021 → 空気 → 音 straw_bed.break_leave。頭の角から）
        let head = c.get(bed);
        if c.name(head) == "straw_bed" {
            let clear = state::set(&c.shared.blocks, head, &[("occupied_bit", V::B(false))]);
            let foot = other_half(&c, bed, head);
            let corner = |p: [i32; 3]| [p[0] as f32, p[1] as f32, p[2] as f32];
            out.broadcast(sessions, &pk::level_event(2021, corner(bed), clear as i32), None);
            if let Some(f) = foot {
                let fr = state::set(&c.shared.blocks, c.get(f), &[("occupied_bit", V::B(false))]);
                out.broadcast(sessions, &pk::level_event(2021, corner(f), fr as i32), None);
            }
            put(&c, sessions, out, bed, clear);
            put(&c, sessions, out, bed, shared.air);
            if let Some(f) = foot {
                put(&c, sessions, out, f, shared.air);
            }
            out.broadcast(sessions, &super::blocks::sound_at("straw_bed.break_leave", corner(bed), -1), None);
        } else {
            set_occupied(&c, sessions, out, bed, false);
        }
    }
    if let Some(s) = sessions.get(&id) {
        out.broadcast(sessions, &pk::animate(3, s.runtime_id, 0.0), None);
        eprintln!("起きる: {}", s.identity.display_name);
        crate::script::kevents_work::woke(s, shared, d, bed, reason);
    }
}

/// 1 tick ごと（main から）: 爆発・眠っている人・夜を飛ばす。
pub fn tick(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, ents: &mut Entities, rng: &mut Rng) {
    let crowd = sessions.values().filter(|s| s.state == State::InGame && s.dim == dim::OVERWORLD && !s.dead).fold((0, 0u64), |a, s| (a.0 + 1, a.1.wrapping_add(s.runtime_id)));
    let (booms, sleepers, changed) = with(|s| {
        let changed = std::mem::take(&mut s.changed) | (std::mem::replace(&mut s.crowd, crowd) != crowd);
        (std::mem::take(&mut s.booms), (!s.sleepers.is_empty()).then(|| s.sleepers.clone()), changed)
    });
    if changed {
        tell(sessions, shared, out);
    }
    for (d, c, power) in booms {
        let _dim = dim::enter(d);
        let mut m = std::mem::take(&mut ents.mobs);
        let grief = shared.body.gamerules.bool("mobgriefing");
        super::mobs::explode(&mut m, shared, ents, sessions, out, rng, c, power, grief, shared.body.difficulty(), None);
        ents.mobs = m;
        boom_fire(sessions, shared, out, rng, d, c, power);
    }
    let Some(sleepers) = sleepers else { return };
    let t = shared.time.load(std::sync::atomic::Ordering::Relaxed);
    let (rain, thunder) = shared.ws.weather.lock().map(|w| (w.rain, w.thunder)).unwrap_or((false, false));
    let night = can_sleep_now(t, rain, thunder);
    let mut gone = vec![];
    for (&id, &(bed, d)) in &sleepers {
        let Some(s) = sessions.get_mut(&id) else {
            gone.push((id, bed, d, "Left"));
            continue;
        };
        if s.state != State::InGame || s.dead || s.dim != d || s.body.sleeping != Some(bed) || !night {
            // 理由（karo.afterEvents.playerWake）: 死んだ・次元を移った・自分で起きた（降りる・ほかの所へ動かされた）・朝（雨が止んだ）
            let reason = if s.dead {
                "Died"
            } else if s.state != State::InGame || s.body.sleeping != Some(bed) || s.dim != d {
                "Left"
            } else {
                "Morning"
            };
            s.body.sleeping = None;
            gone.push((id, bed, d, reason));
            continue;
        }
        s.body.sleep_ticks += 1;
        // ベッドが壊れた（1 秒に 1 回見る）
        if s.body.sleep_ticks % 20 == 0 {
            let _dim = dim::enter(d);
            let ok = Ctx::new(shared).is_some_and(|c| is_bed(c.name(c.get(bed))));
            if !ok {
                s.body.sleeping = None;
                gone.push((id, bed, d, "BedBroken"));
            }
        }
    }
    if !gone.is_empty() {
        with(|s| s.changed = true);
    }
    for (id, bed, d, reason) in gone {
        with(|s| s.sleepers.remove(&id));
        woke(sessions, shared, id, bed, d, out, reason);
    }
    // 夜を飛ばす: 5 秒以上眠っている人が必要な数に届いた（割合が 100 を超えると飛ばない）
    let pct = super::world_state::rule_int(&shared.body.gamerules, "playerssleepingpercentage", 100);
    let (deep, _, need) = counts(sessions, shared, true);
    if pct > 100 || deep == 0 || deep < need {
        return;
    }
    // 時刻が止まっている（dodaylightcycle false）なら、起きるだけで朝にはならない（BDS 1.26.70.3 12/22）
    let next = if shared.body.gamerules.bool("dodaylightcycle") { (t.div_euclid(24000) + 1) * 24000 } else { t };
    eprintln!("眠る: 朝にする（{deep}/{need}人）時刻 {t} → {next}");
    shared.time.store(next, std::sync::atomic::Ordering::Relaxed);
    out.broadcast_all(sessions, &pk::set_time(next as i32), None);
    if rain || thunder {
        let ps = {
            let mut w = shared.ws.weather.lock().unwrap();
            w.rain = false;
            w.thunder = false;
            w.timer = 12000 + rng.range(0, 168000);
            w.packets()
        };
        shared.ws.mark_dirty();
        for p in ps {
            out.broadcast_all(sessions, &p, None);
        }
    }
    let all: Vec<(ConnId, ([i32; 3], i32))> = with(|s| s.sleepers.drain().collect());
    for (id, (bed, d)) in all {
        if let Some(s) = sessions.get_mut(&id) {
            s.body.sleeping = None;
        }
        woke(sessions, shared, id, bed, d, out, "Morning");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn night_window() {
        assert!(!can_sleep_now(6000, false, false));
        assert!(!can_sleep_now(12541, false, false));
        assert!(can_sleep_now(12542, false, false));
        assert!(can_sleep_now(18000 + 24000 * 3, false, false));
        assert!(!can_sleep_now(23460, false, false));
        assert!(can_sleep_now(12010, true, false));
        assert!(can_sleep_now(1000, true, true));
    }
}

/// ベッド・リスポーンアンカーの爆発は火を付ける（Java の Explosion の createFire と同じ: 範囲の空気で、下が燃えないものでない固いブロックなら 1/3）
fn boom_fire(sessions: &HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, rng: &mut Rng, d: i32, c: [f32; 3], power: f32) {
    let Some(w) = shared.world_in(d) else { return };
    let Some(fire) = shared.blocks.default_of("minecraft:fire").map(|b| b.network_hash) else { return };
    let r = power.ceil() as i32;
    let b = [c[0].floor() as i32, c[1].floor() as i32, c[2].floor() as i32];
    let get = |p: [i32; 3]| w.block_at(p, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
    let mut list = vec![];
    for dx in -r..=r {
        for dy in -r..=r {
            for dz in -r..=r {
                if dx * dx + dy * dy + dz * dz > r * r || rng.range(0, 2) != 0 {
                    continue;
                }
                let p = [b[0] + dx, b[1] + dy, b[2] + dz];
                if get(p) != shared.air {
                    continue;
                }
                let under = get([p[0], p[1] - 1, p[2]]);
                let n = state::name(&shared.blocks, under);
                if under == shared.air || n.ends_with("water") || n.ends_with("lava") || n == "minecraft:fire" {
                    continue;
                }
                list.push((p, fire));
            }
        }
    }
    if !list.is_empty() {
        eprintln!("爆発の火: {} 個", list.len());
        super::dimension::put_blocks(sessions, shared, d, &list, out);
    }
}
