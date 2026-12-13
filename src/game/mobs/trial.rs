//! トライアルチャンバー: トライアルスポナー・保管庫（vault）・トライアルの鍵/不吉なトライアルの鍵。
//! 値は Java の既定（TrialSpawnerConfig）: 人を見つける距離 14・出す数 6＋2×(人数−1)・同時 2＋1×(人数−1)・40 tick おき・まわり 4・
//! 片付いたら 40 tick 待って人ごとに 1 つ（鍵 3 : 消耗品 7）を 30 tick おきに出す・休み 36000 tick（30 分）。
//! 試練の予感（Trial Omen）の人がいれば不吉（ominous=1）になり、不吉の鍵・消耗品の表を使う。不吉な予感（Bad Omen）は近づくと試練の予感へ。
//! 出すモブはブロックエンティティの中のモブの名前（無ければ動かない。BDS で /setblock trial_spawner したものは中身が空で湧かない。12/8 撮影）。
//! 保管庫: 4 以内に人がいれば active。鍵（不吉なら不吉の鍵）で 1 人 1 回開き、chests/trial_chambers/reward(_ominous).json を 20 tick おきに出す。
//! 開けた人はブロックエンティティの karo_rewarded（名前の並び）に残す。
//! 状態（trial_spawner_state）: 0 inactive・1 waiting_for_players・2 active・3 waiting_for_reward_ejection・4 ejecting_reward・5 cooldown。

use super::spots::{Kind, Spots, P};
use super::*;
use crate::game::blocks::state::{self, V};
use crate::game::effects as fx;

#[derive(Default)]
struct Sp {
    phase: u8,
    players: Vec<ConnId>,
    spawned: Vec<u64>,
    total: u32,
    done: u32,
    next: u64,
    until: u64,
    ominous: bool,
    eject: Vec<Stack>,
    mob: Option<usize>,
}

#[derive(Default)]
pub struct Trials {
    sp: HashMap<(i32, P), Sp>,
    /// 保管庫が出している物と、次に出す tick
    vaults: HashMap<(i32, P), (Vec<Stack>, u64)>,
    /// 中に物を浮かべている保管庫（vault_show.rs）
    shown: HashSet<(i32, P)>,
}

fn fast() -> bool {
    std::env::var_os("KARO_NEWMOB_FAST").is_some()
}

fn center(p: P) -> [f32; 3] {
    [p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5]
}

fn put(shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, p: P, rid: u32) {
    let Some(w) = shared.world() else { return };
    if w.set_block(p, rid, &shared.blocks, shared.air, shared.fallback_block) {
        out.broadcast(sessions, &pk::update_block(p, rid), None);
    }
}

/// ブロックエンティティの中から、モブの名前らしい文字を探す
fn mob_in(v: &nbt::Value) -> Option<usize> {
    match v {
        nbt::Value::String(s) if s.starts_with("minecraft:") => tables().find(s).filter(|&i| tables().defs[i].summonable && tables().defs[i].brain != Brain::Vehicle),
        nbt::Value::Compound(c) => c.0.iter().find_map(|(_, x)| mob_in(x)),
        nbt::Value::List(_, l) => l.iter().find_map(mob_in),
        _ => None,
    }
}

/// c から r 以内の、サバイバル・アドベンチャーで生きている人
fn near(sessions: &HashMap<ConnId, Session>, d: i32, c: [f32; 3], r: f32) -> Vec<ConnId> {
    sessions
        .iter()
        .filter(|(_, s)| s.state == State::InGame && s.dim == d && !s.dead && matches!(s.game_mode, 0 | 2))
        .filter(|(_, s)| {
            let f = [s.position[0], s.position[1] - 1.62, s.position[2]];
            (0..3).map(|i| (f[i] - c[i]).powi(2)).sum::<f32>() <= r * r
        })
        .map(|(&id, _)| id)
        .collect()
}

/// 毎 tick（newmob::tick から）
#[allow(clippy::too_many_arguments)]
pub fn tick(m: &mut Mobs, sp: &Spots, tr: &mut Trials, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, difficulty: i32) {
    let now = m.tick;
    if now % 10 != 7 {
        return;
    }
    tr.sp.retain(|k, _| sp.at.get(k) == Some(&Kind::Spawner));
    tr.vaults.retain(|k, _| sp.at.get(k) == Some(&Kind::Vault));
    let list: Vec<((i32, P), Kind)> = sp.at.iter().filter(|(_, k)| matches!(k, Kind::Spawner | Kind::Vault)).map(|(a, b)| (*a, *b)).collect();
    for ((d, p), k) in list {
        let _dim = crate::game::dim::enter(d);
        let Some(w) = shared.world() else { continue };
        let Some(rid) = w.block_at(p, &shared.blocks, shared.air, shared.fallback_block) else { continue };
        let c = center(p);
        if k == Kind::Vault {
            let ps = near(sessions, d, c, 4.0);
            if now % 20 == 7 {
                super::vault_show::show(shared, sessions, out, p, rid, &ps, rng, &mut tr.shown, d);
            }
            vault_tick(tr, shared, ents, sessions, out, d, p, rid, ps, now);
            continue;
        }
        let first = !tr.sp.contains_key(&(d, p));
        let s = tr.sp.entry((d, p)).or_default();
        if first {
            let st = state::get_i(&shared.blocks, rid, "trial_spawner_state").unwrap_or(1);
            s.phase = if st == 5 { 5 } else { 1 };
            s.until = now + if fast() { 200 } else { 36000 };
            s.ominous = state::get_i(&shared.blocks, rid, "ominous") == Some(1);
            s.mob = w.block_entity(p, &shared.blocks, shared.fallback_block).and_then(|be| mob_in(&nbt::Value::Compound(be)));
        }
        if difficulty == 0 {
            continue;
        }
        let phase_before = s.phase;
        let ominous_before = s.ominous;
        match s.phase {
            1 => {
                let ps = near(sessions, d, c, 14.0);
                // 中のモブを読み直す（スポーンエッグで変わる）。BDS どおり、モブの決まっていないトライアルスポナーは動かない
                if !ps.is_empty() {
                    s.mob = w.block_entity(p, &shared.blocks, shared.fallback_block).and_then(|be| mob_in(&nbt::Value::Compound(be)));
                }
                if !ps.is_empty() && s.mob.is_some() {
                    // 不吉な予感 → 試練の予感（段×15 分）。試練の予感の人がいれば不吉
                    for id in &ps {
                        let Some(pl) = sessions.get_mut(id) else { continue };
                        if let Some(e) = pl.body.effects.list.iter().find(|e| e.id == fx::BAD_OMEN).cloned() {
                            pl.body.effects.remove(fx::BAD_OMEN);
                            pl.queue(fx::mob_effect_remove(pl.runtime_id, fx::BAD_OMEN, 0));
                            pl.add_effect(fx::TRIAL_OMEN, 0, 18000 * (e.amplifier + 1), true);
                        }
                        if pl.body.effects.has(fx::TRIAL_OMEN) {
                            s.ominous = true;
                        }
                    }
                    let n = ps.len() as u32;
                    s.players = ps;
                    s.total = 6 + 2 * (n - 1);
                    s.done = 0;
                    s.spawned.clear();
                    s.next = now;
                    s.phase = 2;
                }
            }
            2 => {
                // 来た人を足す
                for id in near(sessions, d, c, 14.0) {
                    if !s.players.contains(&id) {
                        s.players.push(id);
                        s.total += 2;
                    }
                }
                s.spawned.retain(|r| m.list.get(r).is_some_and(|x| x.dead.is_none()));
                let simul = 2 + s.players.len().saturating_sub(1);
                if s.done >= s.total && s.spawned.is_empty() {
                    s.phase = 3;
                    s.until = now + 40;
                } else if s.done < s.total && s.spawned.len() < simul && now >= s.next {
                    let def = s.mob;
                    let t = m.terrain_in(d);
                    let mut at = None;
                    for _ in 0..10 {
                        let q = [p[0] + rng.range(-4, 4), p[1] + rng.range(-1, 1), p[2] + rng.range(-4, 4)];
                        if path::walkable(t, shared, q, 2, true) {
                            at = Some([q[0] as f32 + 0.5, q[1] as f32, q[2] as f32 + 0.5]);
                            break;
                        }
                    }
                    // karo の entitySpawn（before）: 取消すると、その回は出さない（数えない。script/kevents_dmg.rs）
                    let at = match (def, at) {
                        (Some(def), Some(a)) if crate::script::kevents_dmg::spawn_before(def, a, d, "Spawner") => {
                            s.next = now + 40;
                            None
                        }
                        _ => at,
                    };
                    if let (Some(def), Some(at)) = (def, at) {
                        let r = m.spawn(shared, def, at, rng.f32() * 360.0, true);
                        s.spawned.push(r);
                        s.done += 1;
                        s.next = now + 40;
                        out.broadcast(sessions, &pk::level_event(2004, at, 0), None);
                        out.broadcast(sessions, &mob_sound("trial_spawner.spawn_mob", c, ""), None);
                    }
                }
            }
            3 if now >= s.until => {
                // 人ごとに 1 つ（鍵 3 : 消耗品 7）
                let ctx = defs::LootCtx { killed_by_player: true, looting: 0, on_fire: false, color: 0, difficulty, luck: 0 };
                let (key, cons) = if s.ominous {
                    ("loot_tables/spawners/ominous/trial_chamber/key.json", "loot_tables/spawners/ominous/trial_chamber/consumables.json")
                } else {
                    ("loot_tables/spawners/trial_chamber/key.json", "loot_tables/spawners/trial_chamber/consumables.json")
                };
                s.eject.clear();
                for _ in 0..s.players.len().max(1) {
                    let t = if rng.range(0, 9) < 3 { key } else { cons };
                    s.eject.extend(tables().roll(t, &ctx, &shared.tables, rng));
                }
                s.phase = 4;
                s.next = now;
            }
            4 => {
                if now >= s.next {
                    if let Some(st) = s.eject.pop() {
                        ents.spawn_item(shared, sessions, out, st, [c[0], c[1] + 0.8, c[2]], [(rng.f32() - 0.5) * 0.1, 0.3, (rng.f32() - 0.5) * 0.1], 10);
                        out.broadcast(sessions, &mob_sound("trial_spawner.eject_item", c, ""), None);
                        s.next = now + 30;
                    }
                }
                if s.eject.is_empty() {
                    s.phase = 5;
                    s.until = now + if fast() { 200 } else { 36000 };
                    s.players.clear();
                }
            }
            5 if now >= s.until => {
                s.phase = 1;
                s.ominous = false;
            }
            _ => {}
        }
        if s.phase != phase_before || s.ominous != ominous_before || first {
            let want = state::set(&shared.blocks, rid, &[("trial_spawner_state", V::I(s.phase as i32)), ("ominous", V::B(s.ominous))]);
            if want != rid {
                put(shared, sessions, out, p, want);
            }
            if dbg() || s.phase != phase_before {
                eprintln!("トライアルスポナー: {:?} の状態 {} → {}（不吉 {}・出した {}/{}）", p, phase_before, s.phase, s.ominous, s.done, s.total);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn vault_tick(tr: &mut Trials, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, d: i32, p: P, rid: u32, near: Vec<ConnId>, now: u64) {
    let st = state::get_s(&shared.blocks, rid, "vault_state").unwrap_or("inactive");
    let c = center(p);
    if let Some((items, next)) = tr.vaults.get_mut(&(d, p)) {
        if now >= *next {
            if st == "unlocking" {
                put(shared, sessions, out, p, state::set(&shared.blocks, rid, &[("vault_state", V::S("ejecting"))]));
            } else if let Some(it) = items.pop() {
                // 前（cardinal_direction）へ出す
                let f = match state::get_s(&shared.blocks, rid, "minecraft:cardinal_direction").unwrap_or("south") {
                    "north" => [0.0, -1.0],
                    "east" => [1.0, 0.0],
                    "west" => [-1.0, 0.0],
                    _ => [0.0, 1.0],
                };
                ents.spawn_item(shared, sessions, out, it, [c[0] + f[0] * 0.7, c[1] + 0.2, c[2] + f[1] * 0.7], [f[0] * 0.1, 0.15, f[1] * 0.1], 10);
                out.broadcast(sessions, &mob_sound("vault.eject_item", c, ""), None);
            }
            *next = now + 20;
            if items.is_empty() && st == "ejecting" {
                tr.vaults.remove(&(d, p));
                let s = if near.is_empty() { "inactive" } else { "active" };
                put(shared, sessions, out, p, state::set(&shared.blocks, rid, &[("vault_state", V::S(s))]));
            }
        }
        return;
    }
    let want = if near.is_empty() { "inactive" } else { "active" };
    if (st == "active" || st == "inactive") && st != want {
        put(shared, sessions, out, p, state::set(&shared.blocks, rid, &[("vault_state", V::S(want))]));
        out.broadcast(sessions, &mob_sound(if want == "active" { "vault.activate" } else { "vault.deactivate" }, c, ""), None);
    } else if st == "unlocking" || st == "ejecting" {
        // 出し終わったのに残っている（起こし直しなど）
        put(shared, sessions, out, p, state::set(&shared.blocks, rid, &[("vault_state", V::S(want))]));
    }
}

/// 保管庫に鍵を使う（newmob::use_block から）
#[allow(clippy::too_many_arguments)]
pub fn use_vault(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, p: P, rid: u32, held: Option<&Stack>, slot: Option<u8>, out: &mut Outbox, rng: &mut Rng) -> bool {
    let _ = slot;
    let st = state::get_s(&shared.blocks, rid, "vault_state").unwrap_or("inactive");
    let ominous = state::get_i(&shared.blocks, rid, "ominous") == Some(1);
    let key = if ominous { "minecraft:ominous_trial_key" } else { "minecraft:trial_key" };
    let Some(h) = held else { return false };
    if shared.tables.name(h.id) != key {
        return false;
    }
    let Some(s) = sessions.get(&id) else { return false };
    let (name, dim) = (s.identity.display_name.clone(), s.dim);
    let c = center(p);
    if st != "active" {
        return true;
    }
    let Some(w) = shared.world() else { return false };
    let mut be = w.block_entity(p, &shared.blocks, shared.fallback_block).unwrap_or_default();
    let mut done: Vec<nbt::Value> = match be.get("karo_rewarded") {
        Some(nbt::Value::List(_, l)) => l.clone(),
        _ => vec![],
    };
    if done.iter().any(|v| matches!(v, nbt::Value::String(x) if *x == name)) {
        out.broadcast(sessions, &mob_sound("vault.reject_rewarded_player", c, ""), None);
        return true;
    }
    done.push(nbt::Value::String(name.clone()));
    be.insert("id", nbt::Value::String("Vault".into()));
    be.insert("x", nbt::Value::Int(p[0]));
    be.insert("y", nbt::Value::Int(p[1]));
    be.insert("z", nbt::Value::Int(p[2]));
    be.insert("karo_rewarded", nbt::Value::List(8, done));
    w.set_block_entity(p, Some(be), &shared.blocks, shared.fallback_block);
    // 鍵を 1 つ使う
    life::use_held(sessions, shared, id, None, out);
    let table = if ominous { "loot_tables/chests/trial_chambers/reward_ominous.json" } else { "loot_tables/chests/trial_chambers/reward.json" };
    let ctx = defs::LootCtx { killed_by_player: true, looting: 0, on_fire: false, color: 0, difficulty: shared.body.difficulty(), luck: 0 };
    let items = tables().roll(table, &ctx, &shared.tables, rng);
    eprintln!("保管庫: {name} が {:?} を開けた（不吉 {ominous}・{} 個）", p, items.len());
    put(shared, sessions, out, p, state::set(&shared.blocks, rid, &[("vault_state", V::S("unlocking"))]));
    out.broadcast(sessions, &mob_sound("vault.insert_item", c, ""), None);
    let now = ents.mobs.tick;
    ents.mobs.newworld.trial.vaults.insert((dim, p), (items, now + 20));
    true
}
