//! モンスタースポナー（mob_spawner）が湧かせる。ブロックエンティティの読み書き・スポーンエッグ・経験値は src/game/blocks/spawner.rs。
//!
//! 動き（Java の BaseSpawner と同じ順。BDS でも同じ値の名前を持つ）:
//! - RequiredPlayerRange（16）以内にスペクテイター以外の人がいる間だけ動く。
//! - Delay を毎 tick 1 ずつ減らし、0 になったら SpawnCount（4）回試す。場所はスポナーから水平 ±SpawnRange（4）・上下 −1〜+1 で、
//!   離れの合計が SpawnRange を超えたら、その回は湧かない（in_reach。BDS だけの決まり）。
//! - まわり（スポナーの 1 ブロックを SpawnRange 広げた箱）に同じモブが MaxNearbyEntities（6）以上いたら、そこでやめて待ち直す。
//! - 1 体でも出たら Delay を MinSpawnDelay〜MaxSpawnDelay（200〜800）から選び直す。出なければ次の tick にまた試す。
//! - 置ける場所: 体の箱がどのブロックの箱にも当たらない所。足場は要らない（宙でも湧く）。魚・イカ・イルカ・オタマジャクシは水の中だけ。
//!   12/22 #1545 まで「飛ばないモブは下に立てるブロックが要る」としていて、床から離したスポナー（ブレイズトラップなど）が 1 体も湧かなかった。
//! - 明るさ・足元はモブごと（Light。12/22 BDS 1.26.70.3 で約 70 種を宙・床の上・光の強さ・時刻を変えて数えた）。
//!   難しさがピースフルなら敵は出ない。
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
pub(super) fn someone_near(sessions: &HashMap<ConnId, Session>, d: i32, c: [f32; 3], r: f32) -> bool {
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

/// スポナーから湧ける明るさ・足元（BDS 1.26.70.3 で 12/22 に数えた）。エンドの明るさは測っていない（ネザーと同じにしてある）
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Light {
    /// 地上はブロックの光 0・空の光 7 以下、ネザーは 7 以下
    Dark,
    /// 地上は 11 以下（ブロック・空とも）、ネザーは 10 以下
    Dim,
    /// 草ブロックの上か、明るさ 12 以上
    Animal,
    /// 菌糸の上だけ（宙は明るさによらず 0 体）
    Mycelium,
    Any,
    /// 測っていない敵（行動パックのモブなど）: 前のまま、地上だけ 11 以下
    Unknown,
}

fn light_of(id: &str, enemy: bool) -> Light {
    match id.strip_prefix("minecraft:").unwrap_or("") {
        "zombie" | "zombie_villager_v2" | "husk" | "drowned" | "skeleton" | "stray" | "bogged" | "parched" | "wither_skeleton" | "spider" | "cave_spider" | "creeper" | "enderman" | "witch" | "vindicator" | "evocation_illager" | "vex" | "ravager" | "phantom" | "breeze" => Light::Dark,
        "blaze" | "silverfish" | "piglin" => Light::Dim,
        "magma_cube" | "slime" | "ghast" | "zombie_pigman" | "hoglin" | "pillager" | "endermite" | "creaking" | "warden" | "shulker" | "guardian" | "elder_guardian" => Light::Any,
        "pig" | "cow" | "chicken" | "sheep" | "wolf" | "rabbit" | "horse" | "donkey" | "goat" | "frog" | "panda" | "polar_bear" | "cat" | "ocelot" | "llama" | "armadillo" | "camel" | "sniffer" | "fox" | "bee" => Light::Animal,
        "mooshroom" => Light::Mycelium,
        _ if enemy => Light::Unknown,
        _ => Light::Any,
    }
}

/// l の (空の光（時刻を引いた後）, ブロックの光) で湧けるか。d は次元、below は足元のブロック（minecraft: なし）
fn light_ok(l: Light, d: i32, (sky, block): (i32, i32), below: &str) -> bool {
    let m = sky.max(block);
    match l {
        Light::Dark if d == 0 => block == 0 && sky <= 7,
        Light::Dark => m <= 7,
        Light::Dim => m <= if d == 0 { 11 } else { 10 },
        Light::Animal => below == "grass_block" || m >= 12,
        Light::Mycelium => below == "mycelium",
        Light::Any => true,
        Light::Unknown => d != 0 || m <= 11,
    }
}

/// 選んだマス q がスポナー p から湧ける近さか: マスで数えた縦横高さの離れの合計が SpawnRange 以内。外れた回は湧かない（選び直さない）。
/// BDS 1.26.70.3（12/23・bp/KaroB2sq。宙のスポナー 16 個で 1353 体の位置）: (2,2,0)(3,1,0)(4,0,0) には湧き、(2,2,1)(3,1,1)(3,2,0)(4,0,1)
/// には湧かない。前はこの決まりが無く、4 回のうち平均 3.7 体（BDS は 2.8 体）湧いていた
fn in_reach(p: P, q: [i32; 3], spread: i32) -> bool {
    (0..3).map(|i| (q[i] - p[i]).abs()).sum::<i32>() <= spread
}

/// 水の中だけに湧くか（BDS: ドラウンド・ウーパールーパー・ガーディアンは宙にも湧いた）
fn water_only(id: &str) -> bool {
    match id {
        "minecraft:tadpole" => true,
        "minecraft:drowned" | "minecraft:axolotl" | "minecraft:guardian" | "minecraft:elder_guardian" => false,
        _ => tables().spawn.get(id).is_some_and(|r| r.conds.iter().any(|c| c.water)),
    }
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
        let water_mob = water_only(&md.id);
        let light = light_of(&md.id, enemy);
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
            if !in_reach(p, q, cfg.spread) {
                continue;
            }
            let t = m.terrain_in(d);
            let room = (0..tall).all(|dy| t.passable(shared, [q[0], q[1] + dy, q[2]]));
            if !room || (water_mob && !t.is_water(shared, q)) || !physics::box_free(t, shared, at, md.width, md.height) {
                continue;
            }
            if light != Light::Any {
                let h = t.block(shared, [q[0], q[1] - 1, q[2]]);
                let below = shared.blocks.by_hash(h).map(|b| b.name.trim_start_matches("minecraft:")).unwrap_or("");
                let Some(w) = shared.world_in(d) else { continue };
                let (sky_raw, block_l) = m.light[crate::game::dim::idx(d)].at(shared, w, q);
                if !light_ok(light, d, (spawn::sky_now(sky_raw, sky), block_l), below) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reach_is_manhattan() {
        let p = [10, -5, -20];
        for (o, want) in [([2, 0, 2], true), ([3, 1, 0], true), ([-4, 0, 0], true), ([2, 1, -2], false), ([3, -1, 1], false), ([4, 1, 0], false), ([3, 0, -2], false)] {
            assert_eq!(in_reach(p, [p[0] + o[0], p[1] + o[1], p[2] + o[2]], 4), want, "{o:?}");
        }
    }

    /// BDS 1.26.70.3 で湧いた・湧かなかった明るさの境目（12/22 #1545）
    #[test]
    fn light_edges() {
        let ok = |id: &str, d: i32, l: (i32, i32), below: &str| light_ok(light_of(id, true), d, l, below);
        for (d, l, want) in [(0, (0, 0), true), (0, (0, 1), false), (0, (7, 0), true), (0, (9, 0), false), (1, (0, 7), true), (1, (0, 8), false)] {
            assert_eq!(ok("minecraft:zombie", d, l, "air"), want, "zombie {d} {l:?}");
        }
        for (d, l, want) in [(0, (0, 11), true), (0, (0, 12), false), (0, (11, 0), true), (0, (12, 0), false), (1, (0, 10), true), (1, (0, 11), false)] {
            assert_eq!(ok("minecraft:blaze", d, l, "air"), want, "blaze {d} {l:?}");
        }
        assert!(ok("minecraft:magma_cube", 0, (0, 14), "air"));
        assert!(ok("minecraft:pig", 0, (4, 0), "grass_block") && !ok("minecraft:pig", 0, (4, 0), "stone"));
        assert!(ok("minecraft:pig", 0, (12, 0), "air") && !ok("minecraft:pig", 0, (11, 0), "air"));
        assert!(!ok("minecraft:mooshroom", 0, (15, 0), "air") && ok("minecraft:mooshroom", 0, (4, 0), "mycelium"));
    }
}
