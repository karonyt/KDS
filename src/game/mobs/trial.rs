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
    /// 人ごとに引いた物（1 回ぶんずつ）
    eject: Vec<Vec<Stack>>,
    mob: Option<usize>,
    /// 設定の名前（BDS の normal_config/ominous_config・KDS の生成の karo_config/karo_ominous_config）
    cfg: (String, String),
}

#[derive(Default)]
pub struct Trials {
    sp: HashMap<(i32, P), Sp>,
    /// 保管庫が出している物・次に出す tick・開けたときにつながっていた人
    vaults: HashMap<(i32, P), (Vec<Stack>, u64, Vec<ConnId>)>,
    /// 中に物を浮かべている保管庫（vault_show.rs）
    shown: HashSet<(i32, P)>,
}

fn fast() -> bool {
    std::env::var_os("KARO_NEWMOB_FAST").is_some()
}

/// クールダウン（30 分。出典: https://minecraft.wiki/w/Trial_Spawner の Cooldown「30 minutes … decreases even if the trial spawner is unloaded」）
const COOLDOWN_TICKS: u64 = 36000;
/// クールダウンの終わる時刻（UNIX ミリ秒）を入れる実体の鍵。読み込まれていない間も時間が進む（wiki と同じ）
const COOLDOWN_KEY: &str = "karo_cooldown_until_ms";

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// 読み込んだときの状態（段・不吉・クールダウンの残り tick）。st はブロックの trial_spawner_state。
/// クールダウン（5）で終わる時刻が残っていれば続きから。時刻が無い（BDS から来た・この直しの前に入った）か過ぎていれば、
/// クールダウンは終わったとして待ち（1）・不吉でない に戻す（wiki: クールダウンが終わると普通のスポナーに戻る）
fn resume(st: i32, ominous: bool, until_ms: Option<i64>, now_ms: i64) -> (u8, bool, u64) {
    match (st, until_ms) {
        (5, Some(u)) if u > now_ms => (5, ominous, ((u - now_ms) / 50).max(1) as u64),
        (5, _) => (1, false, 0),
        _ => (1, ominous, 0),
    }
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

/// スポナー p（中心 c）から to まで、視線を遮るブロックが無いか（Java/BDS の TrialSpawner.inLineOfSight: 中心から目/湧く所へ当たり判定で clip）。
/// スポナー自身のマスと行き先のマスは見ない。0.25 刻み。
fn sight(t: &mut super::physics::Terrain, sh: &Shared, p: P, c: [f32; 3], to: [f32; 3]) -> bool {
    let d = [to[0] - c[0], to[1] - c[1], to[2] - c[2]];
    let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    let n = ((l / 0.25).ceil() as i32).clamp(1, 160);
    let end = [to[0].floor() as i32, to[1].floor() as i32, to[2].floor() as i32];
    for i in 1..n {
        let k = i as f32 / n as f32;
        let q = [(c[0] + d[0] * k).floor() as i32, (c[1] + d[1] * k).floor() as i32, (c[2] + d[2] * k).floor() as i32];
        if q == p || q == end {
            continue;
        }
        if t.boxes(sh, q).iter().any(|x| x[4] - x[1] > 0.5 && x[3] - x[0] > 0.5) {
            return false;
        }
    }
    true
}

/// 人を見つける（Java/BDS の PlayerDetector: 範囲 r 以内・サバイバル/アドベンチャーで生きている人・スポナーから目まで視線が通る人だけ）。
/// 前は距離だけで、壁や床の向こう（となりの部屋・上下の階）の人でも起動していた（12/14 運営の報告）。
fn near(t: &mut super::physics::Terrain, sh: &Shared, sessions: &HashMap<ConnId, Session>, d: i32, p: P, r: f32) -> Vec<ConnId> {
    let c = center(p);
    sessions
        .iter()
        .filter(|(_, s)| s.state == State::InGame && s.dim == d && !s.dead && matches!(s.game_mode, 0 | 2))
        .filter(|(_, s)| {
            let f = [s.position[0], s.position[1] - 1.62, s.position[2]];
            (0..3).map(|i| (f[i] - c[i]).powi(2)).sum::<f32>() <= r * r
        })
        .filter(|(_, s)| sight(t, sh, p, c, s.position))
        .map(|(&id, _)| id)
        .collect()
}

/// 近くの人の不吉な予感を試練の予感（段×15 分）に変える。試練の予感の人が 1 人でもいれば true
fn omen(sessions: &mut HashMap<ConnId, Session>, ps: &[ConnId]) -> bool {
    let mut any = false;
    for id in ps {
        let Some(pl) = sessions.get_mut(id) else { continue };
        if let Some(e) = pl.body.effects.list.iter().find(|e| e.id == fx::BAD_OMEN).cloned() {
            pl.body.effects.remove(fx::BAD_OMEN);
            pl.queue(fx::mob_effect_remove(pl.runtime_id, fx::BAD_OMEN, 0));
            pl.add_effect(fx::TRIAL_OMEN, 0, 18000 * (e.amplifier + 1), true);
        }
        any |= pl.body.effects.has(fx::TRIAL_OMEN);
    }
    any
}

/// 保管庫をもう開けた人（名前の並び）
fn rewarded(be: &nbt::Compound) -> Vec<nbt::Value> {
    match be.get("karo_rewarded") {
        Some(nbt::Value::List(_, l)) => l.clone(),
        _ => vec![],
    }
}

fn has_name(l: &[nbt::Value], name: &str) -> bool {
    l.iter().any(|v| matches!(v, nbt::Value::String(x) if x == name))
}

/// 保管庫の近くの人（4 以内。視線は見ない）
fn near_vault(sessions: &HashMap<ConnId, Session>, d: i32, c: [f32; 3], r: f32) -> Vec<ConnId> {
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

/// 設定（Java 26.3 の data/minecraft/trial_spawner/trial_chamber/*.json と同じ値。BDS は実行ファイルに持っている）:
/// (出す数, 同時, 1 人ごとに足す数, 1 人ごとに足す同時, 出す間隔 tick)。書いていない所は Java の既定 6・2・2・1・40
fn config(name: &str) -> (f32, f32, f32, f32, u64) {
    let n = name.trim_start_matches("minecraft:").trim_start_matches("trial_chamber/");
    let om = n.ends_with("/ominous");
    let kind = n.split('/').next().unwrap_or("");
    let mob = n.split('/').nth(1).unwrap_or("");
    match kind {
        "breeze" if om => (4.0, 2.0, 1.0, 0.5, 20),
        "breeze" => (2.0, 1.0, 1.0, 0.5, 20),
        "slow_ranged" => (6.0, 4.0, 2.0, 2.0, 160),
        "small_melee" if mob == "baby_zombie" => (6.0, 2.0, 2.0, 0.5, 20),
        "small_melee" | "melee" if om && mob != "zombie" && mob != "husk" => (12.0, 4.0, 2.0, 0.5, 20),
        "melee" | "ranged" | "small_melee" => (6.0, 3.0, 2.0, 0.5, 20),
        _ => (6.0, 2.0, 2.0, 1.0, 40),
    }
}

/// BDS 時代のスポナーは normal_config/ominous_config（例 minecraft:trial_chamber/slow_ranged/skeleton/normal）と spawn_data.TypeId を持つ。
/// KDS の生成は karo_config/karo_ominous_config
fn cfg_of(be: &nbt::Compound) -> (String, String) {
    let g = |k: &str| match be.get(k) {
        Some(nbt::Value::String(x)) => x.clone(),
        _ => String::new(),
    };
    let n = if g("normal_config").is_empty() { g("karo_config") } else { g("normal_config") };
    let o = if g("ominous_config").is_empty() { g("karo_ominous_config") } else { g("ominous_config") };
    (n, o)
}

/// Java の RandomSource.triangle（平均 a・幅 b）
fn tri(rng: &mut Rng, a: f32, b: f32) -> f32 {
    a + b * (rng.f32() - rng.f32())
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
            // もう開けた人は数えない（BDS 1.26.70.3 実測: connected_players に入らず、まだの人が近くにいなければ inactive＝暗いまま。
            // 見た目は全員に同じ物が送られ、人ごとの送り分けは無い。前は開けた人だけでも active に戻り、開けたあとも光っていた）
            let mut ps = near_vault(sessions, d, c, 4.0);
            if !ps.is_empty() {
                let done = rewarded(&w.block_entity(p, &shared.blocks, shared.fallback_block).unwrap_or_default());
                ps.retain(|i| sessions.get(i).is_some_and(|s| !has_name(&done, &s.identity.display_name)));
            }
            let new = vault_tick(tr, shared, ents, sessions, out, d, p, rid, &ps, now, rng);
            if now % 20 == 7 || new != rid {
                super::vault_show::show(shared, sessions, out, p, new, &ps, rng, &mut tr.shown, d);
            }
            continue;
        }
        let first = !tr.sp.contains_key(&(d, p));
        let s = tr.sp.entry((d, p)).or_default();
        if first {
            let st = state::get_i(&shared.blocks, rid, "trial_spawner_state").unwrap_or(1);
            let be = w.block_entity(p, &shared.blocks, shared.fallback_block);
            // クールダウンの終わりは時刻で持つ（下の COOLDOWN_KEY）。前はチャンクを読み直すたびに 30 分を数え直し、
            // 人が離れて戻るとずっとクールダウンのまま・不吉のクールダウンなら不吉な予感も試練の予感に変わらなかった（12/20 運営）
            let until_ms = be.as_ref().and_then(|b| match b.get(COOLDOWN_KEY) {
                Some(nbt::Value::Long(x)) => Some(*x),
                _ => None,
            });
            let (phase, ominous, left) = resume(st, state::get_i(&shared.blocks, rid, "ominous") == Some(1), until_ms, now_ms());
            s.phase = phase;
            s.ominous = ominous;
            s.until = now + left;
            s.cfg = be.as_ref().map(cfg_of).unwrap_or_default();
            s.mob = be.and_then(|be| mob_in(&nbt::Value::Compound(be)));
        }
        let cf = config(if s.ominous { &s.cfg.1 } else { &s.cfg.0 });
        if difficulty == 0 {
            continue;
        }
        // BDS 1.26.70.3 / Java の canSpawnInLevel: domobspawning が false なら人を探さない・出している途中なら待ちへ戻す
        // （12/14 BDS で確かめた: false の間は目の前に立っても起動せず、true にした直後に起動した）
        if !shared.body.gamerules.bool("domobspawning") && matches!(s.phase, 1 | 2) {
            if s.phase == 2 {
                s.phase = 1;
                s.players.clear();
                s.done = 0;
                s.total = 0;
                let want = state::set(&shared.blocks, rid, &[("trial_spawner_state", V::I(1))]);
                if want != rid {
                    put(shared, sessions, out, p, want);
                }
            }
            continue;
        }
        let phase_before = s.phase;
        let ominous_before = s.ominous;
        match s.phase {
            1 => {
                let ps = near(m.terrain_in(d), shared, sessions, d, p, 14.0);
                // 中のモブを読み直す（スポーンエッグで変わる）。BDS どおり、モブの決まっていないトライアルスポナーは動かない
                if !ps.is_empty() {
                    s.mob = w.block_entity(p, &shared.blocks, shared.fallback_block).and_then(|be| mob_in(&nbt::Value::Compound(be)));
                }
                // 不吉な予感 → 試練の予感（段×15 分）。試練の予感の人がいれば不吉。
                // 前はモブの決まったスポナーが待っている間しか変えず、片付けたあと（クールダウン中）の部屋や
                // 戦っている最中に瓶を飲んでも試練の予感が付かなかった（12/17 運営）。待ち・戦闘中のどちらでも変える（Java の findPlayersInRange と同じ）
                if omen(sessions, &ps) {
                    s.ominous = true;
                }
                if !ps.is_empty() && s.mob.is_some() {
                    let n = ps.len() as u32;
                    s.players = ps;
                    let cf = config(if s.ominous { &s.cfg.1 } else { &s.cfg.0 });
                    s.total = (cf.0 + cf.2 * (n - 1) as f32).floor() as u32;
                    s.done = 0;
                    s.spawned.clear();
                    // BDS 1.26.70.3 実測: 見つけたとき出来事 3611（data=人数）、最初の 1 体は 40 tick あと
                    s.next = now + 40;
                    s.phase = 2;
                    out.broadcast(sessions, &pk::level_event(3611, [p[0] as f32, p[1] as f32, p[2] as f32], n as i32), None);
                }
            }
            2 => {
                // 来た人を足す
                let ps = near(m.terrain_in(d), shared, sessions, d, p, 14.0);
                for id in &ps {
                    if !s.players.contains(id) {
                        s.players.push(*id);
                        s.total = (cf.0 + cf.2 * (s.players.len() - 1) as f32).floor() as u32;
                    }
                }
                // 戦闘中に不吉な予感・試練の予感の人が来たら、その場で不吉に切り替えてやり直す（Java の applyOminous →
                // resetAfterBecomingOminous: 出ているモブを消し、出した数を 0 に戻す）
                if omen(sessions, &ps) && !s.ominous {
                    s.ominous = true;
                    for r in std::mem::take(&mut s.spawned) {
                        m.remove(shared, r, out);
                    }
                    let cf = config(&s.cfg.1);
                    s.done = 0;
                    s.total = (cf.0 + cf.2 * (s.players.len().max(1) - 1) as f32).floor() as u32;
                    s.next = now + 40;
                    if dbg() {
                        eprintln!("トライアルスポナー: {:?} が戦闘中に不吉になった（出していたモブを消してやり直し）", p);
                    }
                }
                s.spawned.retain(|r| m.list.get(r).is_some_and(|x| x.dead.is_none()));
                let simul = (cf.1 + cf.3 * s.players.len().saturating_sub(1) as f32).floor() as usize;
                if s.done >= s.total && s.spawned.is_empty() {
                    // BDS 実測: 最後の 1 体が倒れるとすぐ open_shutter・40 tick で ejecting_reward・その 20 tick あとに 1 つめ
                    s.phase = 3;
                    s.until = now + 40;
                    out.broadcast(sessions, &mob_sound("trial_spawner.open_shutter", [p[0] as f32, p[1] as f32, p[2] as f32], ""), None);
                } else if s.done < s.total && s.spawned.len() < simul && now >= s.next {
                    let def = s.mob;
                    let t = m.terrain_in(d);
                    // 湧く所（Java/BDS の TrialSpawner.spawnMob）: x・z は中心 ±spawn_range（4）の三角分布・高さは ±1・
                    // 体が入る（2 段空き）・足もとに立てる・スポナーの中心から視線が通る所だけ。
                    // 前は視線を見ず、壁の向こう（となりの通路・部屋）にも湧いていた（12/14 運営の報告）
                    let mut at = None;
                    for _ in 0..10 {
                        let x = c[0] + 4.0 * (rng.f32() - rng.f32());
                        let z = c[2] + 4.0 * (rng.f32() - rng.f32());
                        let q = [x.floor() as i32, p[1] + rng.range(-1, 1), z.floor() as i32];
                        if path::walkable(t, shared, q, 2, true) && sight(t, shared, p, c, [x, q[1] as f32 + 0.5, z]) {
                            at = Some([x, q[1] as f32, z]);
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
                        if dbg() {
                            eprintln!("トライアルスポナー: {:?} が湧かせた {:?}（{}/{}・tick {now}）", p, at, s.done + 1, s.total);
                        }
                        s.done += 1;
                        s.next = now + cf.4;
                        // BDS 実測: 出来事 3612 はスポナーの場所・音はモブの場所
                        out.broadcast(sessions, &pk::level_event(3612, [p[0] as f32, p[1] as f32, p[2] as f32], 0), None);
                        out.broadcast(sessions, &mob_sound("trial_spawner.spawn_mob", at, ""), None);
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
                // 表は 1 回ごとに 1 つ選び（Java の ejectingLootTable）、人ごとに 1 回引く。1 回に出た物は同じ時にまとめて出す
                let t = if rng.range(0, 9) < 3 { key } else { cons };
                s.eject.clear();
                for _ in 0..s.players.len().max(1) {
                    s.eject.push(tables().roll(t, &ctx, &shared.tables, rng));
                }
                s.phase = 4;
                s.next = now + 20;
            }
            4 => {
                if now >= s.next {
                    if let Some(roll) = s.eject.pop() {
                        // BDS 1.26.70.3 実測（12/22・6 台）: AddItemActor は (x+0.5, y+1, z+0.5)。物の箱の下 0.125 がスポナーに埋まっているので、
                        // 次の tick に速さが 0 になって上へ押し出され、スポナーの上面の真ん中に載ったまま動かない。
                        // KDS は同じ y+1 に速さつきで出し、埋まった物の押し出しが横へ働いて床まで飛んでいた（12/22 運営の報告）。
                        // 初めから載った所へ、速さ無しで出す。出来事 3613 はスポナーの場所・音 trial_spawner.eject_item は物の場所。次は 30 tick あと
                        let pos = [c[0], p[1] as f32 + 1.0 + crate::game::entities::ITEM_HALF, c[2]];
                        out.broadcast(sessions, &pk::level_event(3613, [p[0] as f32, p[1] as f32, p[2] as f32], 0), None);
                        for st in roll {
                            if dbg() {
                                eprintln!("トライアルスポナー: {:?} が出した {:?}（tick {now}）", p, pos);
                            }
                            ents.spawn_item(shared, sessions, out, st, pos, [0.0; 3], 10);
                        }
                        out.broadcast(sessions, &mob_sound("trial_spawner.eject_item", pos, ""), None);
                        s.next = now + 30;
                    } else {
                        // BDS 実測: 最後の物から 30 tick で close_shutter と cooldown
                        out.broadcast(sessions, &mob_sound("trial_spawner.close_shutter", [p[0] as f32, p[1] as f32, p[2] as f32], ""), None);
                        s.phase = 5;
                        let len = if fast() { 200 } else { COOLDOWN_TICKS };
                        s.until = now + len;
                        s.players.clear();
                        // 終わる時刻を実体に書く（読み直しても続きから数える。Java/BDS の cooldown_ends_at と同じ役目）
                        if let Some(w) = shared.world() {
                            let mut be = w.block_entity(p, &shared.blocks, shared.fallback_block).unwrap_or_default();
                            be.insert(COOLDOWN_KEY, nbt::Value::Long(now_ms() + len as i64 * 50));
                            w.set_block_entity(p, Some(be), &shared.blocks, shared.fallback_block);
                        }
                    }
                }
            }
            5 if now >= s.until => {
                s.phase = 1;
                s.ominous = false;
            }
            5 => {
                // クールダウン中でも、試練の予感の人が来たら不吉になって待ちへ戻る（Java 1.21: 片付けた試練の間を不吉でやり直せる）
                if !s.ominous {
                    let ps = near(m.terrain_in(d), shared, sessions, d, p, 14.0);
                    if omen(sessions, &ps) {
                        s.ominous = true;
                        s.phase = 1;
                        s.players.clear();
                    }
                }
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

/// 保管庫の 1 回ぶん。今のブロックを返す。near はまだ開けていない近くの人
#[allow(clippy::too_many_arguments)]
fn vault_tick(tr: &mut Trials, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, d: i32, p: P, rid: u32, near: &[ConnId], now: u64, rng: &mut Rng) -> u32 {
    let st = state::get_s(&shared.blocks, rid, "vault_state").unwrap_or("inactive");
    let c = center(p);
    let to = |s: &'static str| state::set(&shared.blocks, rid, &[("vault_state", V::S(s))]);
    if let Some((items, next, who)) = tr.vaults.get_mut(&(d, p)) {
        if now < *next {
            return rid;
        }
        *next = now + 20;
        if st == "unlocking" {
            let new = to("ejecting");
            put(shared, sessions, out, p, new);
            super::vault_show::send(shared, sessions, out, p, who, items.last());
            tr.shown.insert((d, p));
            return new;
        }
        if let Some(it) = items.pop() {
            // BDS 1.26.70.3 実測: 物は保管庫の上（x+0.5, y+1.2, z+0.5）から、試練のスポナーと同じ速さ（横 ±0.03 ほど・上 0.2 ほど）で出て上に載る。
            // 20 tick おき。中に浮かぶ物は次に出る物になる（最後は空）。前は前の面から床へ投げていた
            let v = [tri(rng, 0.0, 0.034455), tri(rng, 0.2, 0.034455), tri(rng, 0.0, 0.034455)];
            super::vault_show::send(shared, sessions, out, p, who, items.last());
            ents.spawn_item(shared, sessions, out, it, [c[0], p[1] as f32 + 1.2, c[2]], v, 10);
            out.broadcast(sessions, &mob_sound("vault.eject_item", c, ""), None);
            return rid;
        }
        // 最後の物から 20 tick で、まだの人がいれば active・いなければ inactive（下で）
        tr.vaults.remove(&(d, p));
    }
    let want = if near.is_empty() { "inactive" } else { "active" };
    if st == want {
        return rid;
    }
    let new = to(want);
    put(shared, sessions, out, p, new);
    if st == "active" || st == "inactive" {
        out.broadcast(sessions, &mob_sound(if want == "active" { "vault.activate" } else { "vault.deactivate" }, c, ""), None);
    }
    new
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
    let mut done = rewarded(&be);
    if has_name(&done, &name) {
        out.broadcast(sessions, &mob_sound("vault.reject_rewarded_player", c, ""), None);
        return true;
    }
    let who: Vec<ConnId> = near_vault(sessions, dim, c, 4.0).into_iter().filter(|i| sessions.get(i).is_some_and(|s| !has_name(&done, &s.identity.display_name))).collect();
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
    ents.mobs.newworld.trial.vaults.insert((dim, p), (items, now + 10, who));
    true
}

#[cfg(test)]
mod tests {
    use super::config;
    #[test]
    fn trial_config_java() {
        assert_eq!(config("minecraft:trial_chamber/breeze/normal"), (2.0, 1.0, 1.0, 0.5, 20));
        assert_eq!(config("minecraft:trial_chamber/slow_ranged/skeleton/normal").4, 160);
        assert_eq!(config("minecraft:trial_chamber/small_melee/cave_spider/ominous").0, 12.0);
        assert_eq!(config("minecraft:trial_chamber/melee/zombie/ominous"), (6.0, 3.0, 2.0, 0.5, 20));
        assert_eq!(config(""), (6.0, 2.0, 2.0, 1.0, 40));
    }
}

#[cfg(test)]
mod resume_tests {
    use super::*;

    /// クールダウン中に読み直しても、残りから数える（前は毎回 30 分に戻った）
    #[test]
    fn cooldown_continues_after_reload() {
        assert_eq!(resume(5, true, Some(10_000 + 60_000), 10_000), (5, true, 1200));
    }

    /// 時刻が過ぎた・時刻が無い（BDS から来た物）クールダウンは、待ち・不吉でないに戻る（不吉な予感が試練の予感に変わる）
    #[test]
    fn finished_or_unknown_cooldown_resets() {
        assert_eq!(resume(5, true, Some(5_000), 10_000), (1, false, 0));
        assert_eq!(resume(5, true, None, 10_000), (1, false, 0));
        assert_eq!(resume(1, false, None, 10_000), (1, false, 0));
        assert_eq!(resume(2, true, None, 10_000).0, 1);
    }
}
