//! モンスタースポナー（mob_spawner）が湧かせる。ブロックエンティティの読み書き・スポーンエッグ・経験値は src/game/blocks/spawner.rs。
//!
//! 動き（Java の BaseSpawner と同じ順。BDS でも同じ値の名前を持つ）:
//! - RequiredPlayerRange（16）以内にスペクテイター以外の人がいる間だけ動く。
//! - Delay を毎 tick 1 ずつ減らし、0 になったら SpawnCount（4）回試す。場所はスポナーから水平 ±SpawnRange（4）・上下 −1〜+1。
//! - まわり（スポナーの 1 ブロックを SpawnRange 広げた箱）に同じモブが MaxNearbyEntities（6）以上いたら、そこでやめて待ち直す。
//! - 1 体でも出たら Delay を MinSpawnDelay〜MaxSpawnDelay（200〜800）から選び直す。出なければ次の tick にまた試す。
//! - 置ける場所: モブの高さぶん空いている。泳ぐモブは水の中・飛ぶモブはどこでも・ほかは下に立てるブロック。
//! - 明るさ: 地上の敵（hostile か spawn_rules の population が monster）は、明るさ（空とブロックの大きいほう）が 11 以下。ネザー・エンドは見ない。
//!   難しさがピースフルなら敵は出ない。動物などは明るさを見ない。
//!   （BDS では湧く所を撮れていない。明るさ 11 は Java 1.18 からの dungeon のスポナーの値に合わせた推測）
//! - 出したモブは消えることがある（persistent でない）。出すときに粒（LevelEvent 2004）。
use super::spots::{Kind, Spots, P};
use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

/// ブロックエンティティが書き換わった回数（スポーンエッグなど。覚えている設定を読み直す）
static GEN: AtomicU64 = AtomicU64::new(0);

/// スポナーの中身が変わった（blocks::spawner から）
pub fn changed(_p: [i32; 3]) {
    GEN.fetch_add(1, Ordering::Relaxed);
}

#[derive(Clone, Debug)]
struct Cfg {
    mob: Option<usize>,
    min: i32,
    max: i32,
    count: i32,
    nearby: i32,
    range: f32,
    spread: i32,
}

#[derive(Default)]
pub struct Spawners {
    /// (次元, 位置) → (設定, 残りの Delay, 読んだときの GEN)
    at: HashMap<(i32, P), (Cfg, i32, u64)>,
}

fn read(shared: &Shared, p: P) -> (Cfg, i32) {
    let be = shared.world().and_then(|w| w.block_entity(p, &shared.blocks, shared.fallback_block));
    let be = crate::game::blocks::spawner::filled(be);
    let i = |k: &str, d: i32| be.int(k).map(|v| v as i32).unwrap_or(d);
    let mob = be.str("EntityIdentifier").filter(|s| !s.is_empty()).and_then(|s| tables().find(s)).filter(|&i| tables().defs[i].brain != Brain::Vehicle);
    let cfg = Cfg { mob, min: i("MinSpawnDelay", 200), max: i("MaxSpawnDelay", 800), count: i("SpawnCount", 4), nearby: i("MaxNearbyEntities", 6), range: i("RequiredPlayerRange", 16) as f32, spread: i("SpawnRange", 4) };
    (cfg, i("Delay", 20))
}

/// c から r 以内に、スペクテイター以外の生きている人がいるか
fn someone_near(sessions: &HashMap<ConnId, Session>, d: i32, c: [f32; 3], r: f32) -> bool {
    sessions.values().any(|s| {
        s.state == State::InGame && s.dim == d && !s.dead && s.game_mode != 6 && {
            let f = [s.position[0], s.position[1] - 1.62, s.position[2]];
            (0..3).map(|i| (f[i] - c[i]).powi(2)).sum::<f32>() <= r * r
        }
    })
}

fn is_enemy(def: usize) -> bool {
    let t = tables();
    t.defs[def].hostile || t.spawn.get(&t.defs[def].id).is_some_and(|r| r.population == "monster")
}

/// 毎 tick（newmob::tick から）
#[allow(clippy::too_many_arguments)]
pub fn tick(m: &mut Mobs, sp: &Spots, st: &mut Spawners, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, difficulty: i32, sky: i32) {
    st.at.retain(|k, _| sp.at.get(k) == Some(&Kind::MobSpawner));
    let list: Vec<(i32, P)> = sp.at.iter().filter(|(_, k)| **k == Kind::MobSpawner).map(|(a, _)| *a).collect();
    if list.is_empty() {
        return;
    }
    let gen_now = GEN.load(Ordering::Relaxed);
    for (d, p) in list {
        let _dim = crate::game::dim::enter(d);
        let c = [p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5];
        let e = st.at.entry((d, p)).or_insert_with(|| {
            let (cfg, delay) = read(shared, p);
            if dbg() {
                eprintln!("スポナー: {:?}（次元 {d}）を見つけた: {:?}・Delay {delay}", p, cfg.mob.map(|i| tables().defs[i].id.as_str()));
            }
            (cfg, delay, gen_now)
        });
        if e.2 != gen_now {
            e.0 = read(shared, p).0;
            e.2 = gen_now;
        }
        let Some(def) = e.0.mob else { continue };
        if !someone_near(sessions, d, c, e.0.range) {
            continue;
        }
        if e.1 > 0 {
            e.1 -= 1;
            continue;
        }
        let cfg = e.0.clone();
        let enemy = is_enemy(def);
        if enemy && difficulty == 0 {
            continue;
        }
        let md = &tables().defs[def];
        let tall = md.height.ceil().max(1.0) as i32;
        let water_mob = tables().spawn.get(&md.id).is_some_and(|r| r.conds.iter().any(|c| c.water));
        let r = cfg.spread as f32;
        let mut spawned = 0;
        for _ in 0..cfg.count {
            // まわりの同じモブ
            let near = m.list.values().filter(|x| x.def == def && x.dim == d && x.dead.is_none()).filter(|x| (0..3).all(|i| x.pos[i] >= p[i] as f32 - r && x.pos[i] <= p[i] as f32 + 1.0 + r)).count();
            if near as i32 >= cfg.nearby {
                break;
            }
            let at = [p[0] as f32 + (rng.f32() - rng.f32()) * r + 0.5, (p[1] + rng.range(-1, 1)) as f32, p[2] as f32 + (rng.f32() - rng.f32()) * r + 0.5];
            let q = [at[0].floor() as i32, at[1] as i32, at[2].floor() as i32];
            let t = m.terrain_in(d);
            let room = (0..tall).all(|dy| t.passable(shared, [q[0], q[1] + dy, q[2]]));
            let place_ok = room
                && if water_mob {
                    t.is_water(shared, q)
                } else if md.flies {
                    true
                } else {
                    t.standable(shared, [q[0], q[1] - 1, q[2]]) || t.is_water(shared, q)
                };
            if !place_ok {
                continue;
            }
            // ネザー・エンドは明るさを見ない（Java の monster_spawn_block_light_limit はネザー 15。要塞のブレイズは溶岩のそばでも湧く）
            if enemy && d == 0 {
                let Some(w) = shared.world_in(d) else { continue };
                let (sky_raw, block_l) = m.light[crate::game::dim::idx(d)].at(shared, w, q);
                if spawn::sky_now(sky_raw, sky).max(block_l) > 11 {
                    continue;
                }
            }
            // karo の entitySpawn（before。script/kevents_dmg.rs）
            if crate::script::kevents_dmg::spawn_before(def, at, d, "Spawner") {
                continue;
            }
            m.spawn(shared, def, at, rng.f32() * 360.0, false);
            spawned += 1;
            // 粒: 出した数だけ・位置はスポナーの角・data 257（BDS 1.26.70.3）
            out.broadcast(sessions, &pk::level_event(2004, [p[0] as f32, p[1] as f32, p[2] as f32], 257), None);
        }
        let e = st.at.get_mut(&(d, p)).unwrap();
        if spawned > 0 {
            e.1 = if cfg.max <= cfg.min { cfg.min } else { rng.range(cfg.min, cfg.max - 1) };
            if dbg() {
                eprintln!("スポナー: {:?} で {} を {} 体（次まで {} tick）", p, tables().defs[def].id, spawned, e.1);
            }
        }
    }
}
