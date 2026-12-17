//! ネザーの自然湧き（ゾンビピグリン・ガスト・マグマキューブ・ストライダー・ピグリン・ホグリン・エンダーマン・スケルトン、要塞のブレイズ・ウィザースケルトン）。
//!
//! 湧き方は地上（mod.rs の natural_spawn）と同じ作り: 1 秒に 2 回、ネザーにいるプレイヤーごとに 1 か所だけ試す（24〜44 ブロック・高さ ±16）。
//! 条件は BDS の spawn_rules（ネザーのものは全部 underground・バイオームのタグ・明るさ・難しさ・重み・群れ）。
//! - バイオーム: チャンクの Data3D（BDS から変換したワールドのネザー）があれば、その場所の本当のバイオームのタグ（light.rs・spawn::tags_of）。
//!   Data3D の無いチャンク（このサーバーの地形生成 terrain_gen.rs はバイオームを 1 つしか持たない）だけ、64×64 ブロックの区画ごとに
//!   ネザーの荒地 40%・真紅の森 20%・歪んだ森 15%・ソウルサンドの谷 15%・玄武岩の三角州 10% を決める（タグは BDS の biomes/*.json）。
//! - 明るさ: light.rs のブロックの光（ネザーに空の光は無い）。
//! - ネザー要塞: 足元がネザーレンガなら要塞の湧き（Java の fortress spawns: ブレイズ 10・ゾンビピグリン 5・ウィザースケルトン 8・スケルトン 2・マグマキューブ 3）。
//!   要塞そのものはまだ作らない（変換したワールドの要塞・プレイヤーが建てたネザーレンガの上で湧く）。
//! - ストライダーは溶岩の上の空気に、ほかは立てるブロックの上に湧く。ガストは上に 4 段の空気が要る。
//! - 上限: プレイヤーのまわり 9×9 チャンクのネザーで 敵 16・動物（ストライダー・ホグリン）8。全体の上限 200 は地上と共通。
//!
//! 重さ: 1 回の試みで列を最大 24 段読む（地形の覚えに乗る）・明るさはサブチャンクごとに覚えたものを引く（light.rs）。

use super::*;

/// ネザーで自然に湧くモブ（BDS の spawn_rules を使う）
const NETHER_MOBS: &[&str] = &[
    "minecraft:zombie_pigman",
    "minecraft:ghast",
    "minecraft:magma_cube",
    "minecraft:strider",
    "minecraft:piglin",
    "minecraft:hoglin",
    "minecraft:enderman",
    "minecraft:skeleton",
];

/// ネザー要塞の湧き（名前・重み・群れ）
const FORTRESS: &[(&str, u32, (i32, i32))] = &[
    ("minecraft:blaze", 10, (2, 3)),
    ("minecraft:zombie_pigman", 5, (4, 4)),
    ("minecraft:wither_skeleton", 8, (1, 2)),
    ("minecraft:skeleton", 2, (2, 4)),
    ("minecraft:magma_cube", 3, (2, 4)),
];

/// ネザーのバイオーム（BDS の名前）とタグ
pub const BIOMES: &[(&str, &[&str])] = &[
    ("hell", &["nether", "nether_wastes", "spawn_endermen", "spawn_few_piglins", "spawn_ghast", "spawn_magma_cubes", "spawns_nether_mobs", "spawn_zombified_piglin"]),
    ("crimson_forest", &["nether", "netherwart_forest", "crimson_forest", "spawn_few_zombified_piglins", "spawn_piglin"]),
    ("warped_forest", &["nether", "netherwart_forest", "warped_forest", "spawn_endermen"]),
    ("soulsand_valley", &["nether", "soulsand_valley", "spawn_ghast", "spawn_endermen"]),
    ("basalt_deltas", &["nether", "basalt_deltas", "spawn_many_magma_cubes", "spawn_ghast"]),
];

/// その場所のネザーのバイオーム（BIOMES の番号）。64×64 の区画ごとに決まる。
pub fn biome_at(x: i32, z: i32) -> usize {
    let (cx, cz) = (x >> 6, z >> 6);
    let mut h = (cx as u32).wrapping_mul(0x9e37_79b1) ^ (cz as u32).wrapping_mul(0x85eb_ca6b) ^ 0x6e65_7468;
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    match h % 100 {
        0..=39 => 0,
        40..=59 => 1,
        60..=74 => 2,
        75..=89 => 3,
        _ => 4,
    }
}

fn tags_ok(tags: &[(String, bool)], have: &dyn Fn(&str) -> bool) -> bool {
    tags.iter().all(|(t, req)| {
        let has = match t.strip_prefix("any:") {
            Some(any) => any.split(',').any(have),
            None => have(t.as_str()),
        };
        has == *req
    })
}

/// 湧く場所の種類
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Floor {
    Solid,
    Lava,
}

/// players: この tick に試す人（組。mod.rs の spawn_slot）。all: ネザーにいる全員（近くに人がいるかを見る）
pub fn spawn(m: &mut Mobs, shared: &Shared, players: &[PlayerView], all: &[PlayerView], rng: &mut Rng, difficulty: i32, tick_dist: i32) {
    if players.is_empty() || m.list.len() >= 200 || shared.world().is_none() {
        return;
    }
    let t = tables();
    for p in players {
        let (pcx, pcz) = ((p.feet[0].floor() as i32) >> 4, (p.feet[2].floor() as i32) >> 4);
        // 9×9 チャンクの中の数（ネザーのモブだけ）
        let (mut monsters, mut animals) = (0, 0);
        for mb in m.list.values() {
            if mb.dim != crate::game::dim::NETHER || mb.dead.is_some() {
                continue;
            }
            let (cx, cz) = mb.chunk();
            if (cx - pcx).abs() > 4 || (cz - pcz).abs() > 4 {
                continue;
            }
            // 数えるのは湧き方の population（ホグリンは category が monster でも animal）
            let d = mb.def();
            let pop = t.spawn.get(&d.id).map(|r| r.population.as_str()).unwrap_or(match d.category.as_str() {
                "creature" => "animal",
                c => c,
            });
            match pop {
                "monster" => monsters += 1,
                "animal" => animals += 1,
                _ => {}
            }
        }
        let ang = rng.f32() * std::f32::consts::TAU;
        let dist = 24.0 + rng.f32() * 20.0;
        let x = (p.feet[0] + ang.cos() * dist).floor() as i32;
        let z = (p.feet[2] + ang.sin() * dist).floor() as i32;
        m.spawn_why[0] += 1;
        if ((x >> 4) - pcx).abs() > tick_dist || ((z >> 4) - pcz).abs() > tick_dist {
            m.spawn_why[1] += 1;
            continue;
        }
        // 高さ: プレイヤーの ±16 から下へ 24 段、空気の下が「立てる」か「溶岩」の所
        let terrain = &mut m.terrain_x[0];
        let mut y = (p.feet[1].floor() as i32 + rng.range(-16, 16)).clamp(2, 125);
        let mut floor = None;
        for _ in 0..24 {
            if y < 2 {
                break;
            }
            if terrain.passable(shared, [x, y, z]) && terrain.passable(shared, [x, y + 1, z]) {
                let below = [x, y - 1, z];
                if terrain.standable(shared, below) && super::spawn::floor_ok(terrain, shared, below) {
                    floor = Some(Floor::Solid);
                    break;
                }
                if matches!(terrain.kind(shared, below), Some(crate::game::survival::Kind::Lava)) {
                    floor = Some(Floor::Lava);
                    break;
                }
            }
            y -= 1;
        }
        let Some(floor) = floor else {
            m.spawn_why[2] += 1;
            continue;
        };
        if all.iter().any(|q| (0..3).map(|i| (q.feet[i] - [x as f32, y as f32, z as f32][i]).powi(2)).sum::<f32>() < 24.0 * 24.0) {
            m.spawn_why[3] += 1;
            continue;
        }
        // 要塞の範囲（12/16）: 前は「足元がネザーレンガ」で、人が置いたレンガでも湧き、KDS に移る前の要塞のトラップ（足元が別のブロック）では湧かなかった。
        // BDS と同じく、要塞の範囲の中の立てる所で湧く。範囲は 移る前のワールドの要塞（fortress-areas.txt）と、KDS の地形生成が作った要塞の部品の箱
        let fortress = floor == Floor::Solid && in_fortress(shared, x, y, z);
        let tall4 = (2..4).all(|dy| terrain.passable(shared, [x, y + dy, z]));
        // バイオーム: チャンクの Data3D（本当のバイオーム）、無ければ区画の割り当て
        let real = shared.world().and_then(|w| m.light[1].biome(shared, w, [x, y, z])).and_then(|id| spawn::tags_of(id).map(|t| (id, t)));
        let biome = biome_at(x, z);
        let has = |t: &str| match real {
            Some((_, l)) => l.iter().any(|x| x == t),
            None => BIOMES[biome].1.contains(&t),
        };
        // 明るさ（条件のあるモブだけが使う。1 回だけ読む。ネザーはブロックの光だけ）
        let mut light: Option<i32> = None;
        let lights = &mut m.light[1];
        let mut light_at = |sh: &Shared| *light.get_or_insert_with(|| sh.world().map(|w| lights.at(sh, w, [x, y, z]).1).unwrap_or(0));
        let cap_ok = |pop: &str| match pop {
            "monster" => monsters < 16,
            "animal" => animals < 8,
            _ => false,
        };
        // (表の番号, 重み, 群れ)
        let mut cands: Vec<(usize, u32, (i32, i32))> = vec![];
        if fortress {
            if cap_ok("monster") && difficulty > 0 && light_at(shared) <= 11 {
                for &(name, w, herd) in FORTRESS {
                    if let Some(&idx) = t.by_id.get(name) {
                        cands.push((idx, w, herd));
                    }
                }
            }
        } else {
            for name in NETHER_MOBS {
                let (Some(&idx), Some(r)) = (t.by_id.get(*name), t.spawn.get(*name)) else { continue };
                if !cap_ok(&r.population) {
                    continue;
                }
                let strider = *name == "minecraft:strider";
                // ストライダーは溶岩の上だけ、ほかは固い床の上だけ
                if strider != (floor == Floor::Lava) {
                    continue;
                }
                if *name == "minecraft:ghast" && !tall4 {
                    continue;
                }
                for c in &r.conds {
                    if !c.underground || c.weight == 0 || !tags_ok(&c.tags, &has) {
                        continue;
                    }
                    if c.difficulty.is_some_and(|(lo, hi)| difficulty < lo || difficulty > hi) {
                        continue;
                    }
                    if c.light.is_some_and(|(lo, hi)| {
                        let l = light_at(shared);
                        l < lo || l > hi
                    }) {
                        continue;
                    }
                    cands.push((idx, c.weight, c.herd));
                }
            }
        }
        let total: u32 = cands.iter().map(|c| c.1).sum();
        if total == 0 {
            m.spawn_why[4] += 1;
            continue;
        }
        let mut pick = (rng.next() % total as u64) as u32;
        let mut chosen = cands[0];
        for c in &cands {
            if pick < c.1 {
                chosen = *c;
                break;
            }
            pick -= c.1;
        }
        let (def, _, herd) = chosen;
        let herd = rng.range(herd.0, herd.1.max(herd.0));
        m.spawn_why[5] += 1;
        let d = &t.defs[def];
        let mut n = 0;
        for i in 0..herd.max(1) {
            let (hx, hz) = if i == 0 { (x, z) } else { (x + rng.range(-3, 3), z + rng.range(-3, 3)) };
            let terrain = &mut m.terrain_x[0];
            let mut spot = None;
            for dy in [0, 1, -1, 2, -2] {
                let q = [hx, y + dy, hz];
                let ok = match floor {
                    Floor::Lava => terrain.passable(shared, q) && matches!(terrain.kind(shared, [q[0], q[1] - 1, q[2]]), Some(crate::game::survival::Kind::Lava)),
                    Floor::Solid => path::walkable(terrain, shared, q, (d.height.ceil() as i32).clamp(1, 3), true) && super::spawn::floor_ok(terrain, shared, [q[0], q[1] - 1, q[2]]),
                };
                if ok {
                    spot = Some(q);
                    break;
                }
            }
            let Some(q) = spot else { continue };
            // ストライダーは溶岩の面に立つ
            let fy = if floor == Floor::Lava { q[1] as f32 - 0.1 } else { q[1] as f32 };
            // karo の entitySpawn（before。script/kevents_dmg.rs）
            if crate::script::kevents_dmg::spawn_before(def, [q[0] as f32 + 0.5, fy, q[2] as f32 + 0.5], crate::game::dim::current(), "Natural") {
                continue;
            }
            let rid = m.spawn(shared, def, [q[0] as f32 + 0.5, fy, q[2] as f32 + 0.5], rng.f32() * 360.0, false);
            if let Some(mb) = m.list.get_mut(&rid) {
                mb.cave = true;
                mb.on_ground = floor == Floor::Solid;
            }
            n += 1;
        }
        if dbg() && n > 0 {
            let bname = match real {
                Some((id, _)) => format!("{id}（チャンクの記録）"),
                None => format!("{}（区画の割り当て）", BIOMES[biome].0),
            };
            eprintln!("モブ: ネザーに {} を {n} 体 湧かせた {:?} バイオーム {bname}{}", d.id, [x, y, z], if fortress { "（要塞）" } else { "" });
        }
    }
}

/// エンドの自然湧き（BDS の spawn_rules: エンダーマン・the_end のタグ・地上・群れ 4・明るさを問わない）。
/// 地上と同じ作り: 1 秒に 2 回、エンドにいるプレイヤーごとに 1 か所（24〜44 ブロック・プレイヤーの高さ +16 から下へ 32 段）。
/// 上限: プレイヤーのまわり 9×9 チャンクのエンドで 敵 16（ドラゴン・水晶は数えない）。
/// players: この tick に試す人（組）。all: エンドにいる全員
pub fn end_spawn(m: &mut Mobs, shared: &Shared, players: &[PlayerView], all: &[PlayerView], rng: &mut Rng, difficulty: i32, tick_dist: i32) {
    if players.is_empty() || m.list.len() >= 200 || shared.world().is_none() || difficulty == 0 {
        return;
    }
    let t = tables();
    let Some(&def) = t.by_id.get("minecraft:enderman") else { return };
    for p in players {
        let (pcx, pcz) = ((p.feet[0].floor() as i32) >> 4, (p.feet[2].floor() as i32) >> 4);
        let monsters = m
            .list
            .values()
            .filter(|mb| {
                let (cx, cz) = mb.chunk();
                mb.dim == 2 && mb.dead.is_none() && !mb.boss && mb.def().category == "monster" && (cx - pcx).abs() <= 4 && (cz - pcz).abs() <= 4
            })
            .count();
        m.spawn_why[0] += 1;
        if monsters >= 16 {
            m.spawn_why[4] += 1;
            continue;
        }
        let ang = rng.f32() * std::f32::consts::TAU;
        let dist = 24.0 + rng.f32() * 20.0;
        let x = (p.feet[0] + ang.cos() * dist).floor() as i32;
        let z = (p.feet[2] + ang.sin() * dist).floor() as i32;
        if ((x >> 4) - pcx).abs() > tick_dist || ((z >> 4) - pcz).abs() > tick_dist {
            m.spawn_why[1] += 1;
            continue;
        }
        let terrain = &mut m.terrain_x[1];
        let mut y = (p.feet[1].floor() as i32 + 16).clamp(1, 250);
        let mut found = false;
        for _ in 0..32 {
            if y < 1 {
                break;
            }
            if path::walkable(terrain, shared, [x, y, z], 3, true) && super::spawn::floor_ok(terrain, shared, [x, y - 1, z]) {
                found = true;
                break;
            }
            y -= 1;
        }
        if !found {
            m.spawn_why[2] += 1;
            continue;
        }
        let here = [x as f32 + 0.5, y as f32, z as f32 + 0.5];
        if all.iter().any(|q| (0..3).map(|i| (q.feet[i] - here[i]).powi(2)).sum::<f32>() < 24.0 * 24.0) {
            m.spawn_why[3] += 1;
            continue;
        }
        m.spawn_why[5] += 1;
        let mut n = 0;
        for i in 0..4 {
            let (hx, hz) = if i == 0 { (x, z) } else { (x + rng.range(-3, 3), z + rng.range(-3, 3)) };
            let terrain = &mut m.terrain_x[1];
            let Some(hy) = [0, 1, -1, 2, -2].into_iter().map(|dy| y + dy).find(|&yy| path::walkable(terrain, shared, [hx, yy, hz], 3, true) && super::spawn::floor_ok(terrain, shared, [hx, yy - 1, hz])) else { continue };
            if crate::script::kevents_dmg::spawn_before(def, [hx as f32 + 0.5, hy as f32, hz as f32 + 0.5], crate::game::dim::current(), "Natural") {
                continue;
            }
            let rid = m.spawn(shared, def, [hx as f32 + 0.5, hy as f32, hz as f32 + 0.5], rng.f32() * 360.0, false);
            if let Some(mb) = m.list.get_mut(&rid) {
                mb.on_ground = true;
            }
            n += 1;
        }
        if dbg() && n > 0 {
            eprintln!("モブ: エンドにエンダーマンを {n} 体 湧かせた {:?}", [x, y, z]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn biomes_spread() {
        let mut n = [0; 5];
        for x in -40..40 {
            for z in -40..40 {
                n[biome_at(x * 64, z * 64)] += 1;
            }
        }
        assert!(n.iter().all(|&c| c > 200), "{n:?}");
        // 区画の中は同じ
        assert_eq!(biome_at(0, 0), biome_at(63, 63));
    }
    #[test]
    fn tags_match_any_and_negation() {
        let have = |t: &str| BIOMES[3].1.contains(&t);
        assert!(tags_ok(&[("any:soulsand_valley".into(), true)], &have));
        assert!(tags_ok(&[("nether".into(), true), ("spawn_ghast".into(), true)], &have));
        assert!(!tags_ok(&[("crimson_forest".into(), true)], &have));
    }
}

/// 海底神殿のガーディアン（地上の自然湧きとは別）。
/// BDS の spawn_rules にガーディアンは無く、海底神殿の箱の中の水でだけ湧く（構造物の湧き。Java も monument の spawn_overrides:
/// guardian 重み 1・群れ 2〜4）。地上の natural_spawn は水を水面でしか試さないので、深い神殿の中には湧かなかった。
/// 試し方: 1 人ずつ（地上と同じ 10 tick に 1 回）、24〜44 ブロック・高さはプレイヤー ±16 の 1 か所。そこが水で、
/// 海底神殿（minecraft:monument の始まりの箱）の中なら 2〜4 体。上限はプレイヤーのまわり 9×9 チャンクのガーディアン 16（Claude が決めた値）。
/// 明るさは問わない。平和（難しさ 0）では湧かない。
pub fn monument_spawn(m: &mut Mobs, shared: &Shared, players: &[PlayerView], all: &[PlayerView], rng: &mut Rng, difficulty: i32, tick_dist: i32) {
    if difficulty == 0 || players.is_empty() || m.list.len() >= 200 {
        return;
    }
    let t = tables();
    let Some(&def) = t.by_id.get("minecraft:guardian") else { return };
    for p in players {
        let (pcx, pcz) = ((p.feet[0].floor() as i32) >> 4, (p.feet[2].floor() as i32) >> 4);
        let ang = rng.f32() * std::f32::consts::TAU;
        let dist = 24.0 + rng.f32() * 20.0;
        let x = (p.feet[0] + ang.cos() * dist).floor() as i32;
        let z = (p.feet[2] + ang.sin() * dist).floor() as i32;
        let y = p.feet[1].floor() as i32 + rng.range(-16, 16);
        if ((x >> 4) - pcx).abs() > tick_dist || ((z >> 4) - pcz).abs() > tick_dist {
            continue;
        }
        // 先に軽いもの（水か）を見て、構造物の箱は水のときだけ引く
        if !m.terrain.is_water(shared, [x, y, z]) {
            continue;
        }
        if !crate::worldgen::server::structures_at(0, x, y, z).iter().any(|k| k == "minecraft:monument") {
            continue;
        }
        let here = [x as f32 + 0.5, y as f32, z as f32 + 0.5];
        if all.iter().any(|q| (0..3).map(|i| (q.feet[i] - here[i]).powi(2)).sum::<f32>() < 24.0 * 24.0) {
            continue;
        }
        let near = m.list.values().filter(|mb| mb.dim == 0 && mb.dead.is_none() && mb.def == def && {
            let (cx, cz) = mb.chunk();
            (cx - pcx).abs() <= 4 && (cz - pcz).abs() <= 4
        }).count();
        if near >= 16 {
            continue;
        }
        let herd = rng.range(2, 4);
        let mut n = 0;
        for i in 0..herd {
            let (hx, hz) = if i == 0 { (x, z) } else { (x + rng.range(-3, 3), z + rng.range(-3, 3)) };
            let Some(hy) = [0, 1, -1, 2, -2].into_iter().map(|dy| y + dy).find(|&hy| m.terrain.is_water(shared, [hx, hy, hz])) else { continue };
            let at = [hx as f32 + 0.5, hy as f32, hz as f32 + 0.5];
            if crate::script::kevents_dmg::spawn_before(def, at, crate::game::dim::current(), "Natural") {
                continue;
            }
            let rid = m.spawn(shared, def, at, rng.f32() * 360.0, false);
            if let Some(mb) = m.list.get_mut(&rid) {
                mb.cave = true;
                mb.on_ground = false;
            }
            n += 1;
        }
        m.spawn_why[5] += 1;
        if dbg() && n > 0 {
            eprintln!("モブ: 海底神殿にガーディアンを {n} 体 湧かせた {:?}", [x, y, z]);
        }
    }
}

/// KDS に移る前のワールドの要塞の範囲（<ワールド>/fortress-areas.txt。karonsub2 で移る前の LevelDB の
/// ネザーレンガ・柵・階段の塊から作った。「A cx cz 下y 上y」= 要塞のあるチャンクと高さ、「C cx cz」= 移る前からあるネザーのチャンク）
struct OldFortress {
    areas: HashMap<(i32, i32), (i32, i32)>,
    old: std::collections::HashSet<(i32, i32)>,
}

static OLD_FORTRESS: std::sync::OnceLock<Option<OldFortress>> = std::sync::OnceLock::new();

fn load_old_fortress(shared: &Shared) -> Option<OldFortress> {
    let path = shared.players_dir.parent()?.join("fortress-areas.txt");
    let text = std::fs::read_to_string(&path).ok()?;
    let mut o = OldFortress { areas: HashMap::new(), old: Default::default() };
    for l in text.lines() {
        let v: Vec<&str> = l.split_whitespace().collect();
        let n = |i: usize| v.get(i).and_then(|x| x.parse::<i32>().ok());
        match (v.first().copied(), n(1), n(2)) {
            (Some("A"), Some(x), Some(z)) => {
                if let (Some(a), Some(b)) = (n(3), n(4)) {
                    o.areas.insert((x, z), (a, b));
                }
            }
            (Some("C"), Some(x), Some(z)) => {
                o.old.insert((x, z));
            }
            _ => {}
        }
    }
    crate::console::log(crate::console::Level::Info, &format!("[karo] ネザー要塞: 移る前の要塞 {} チャンク・移る前のネザー {} チャンク（{}）", o.areas.len(), o.old.len(), path.display()));
    Some(o)
}

/// 要塞の湧きの範囲か。移る前からあるチャンクは移る前の要塞の範囲、KDS が作ったチャンクは地形生成の要塞の部品
fn in_fortress(shared: &Shared, x: i32, y: i32, z: i32) -> bool {
    let c = (x >> 4, z >> 4);
    if let Some(o) = OLD_FORTRESS.get_or_init(|| load_old_fortress(shared)) {
        if o.old.contains(&c) {
            return o.areas.get(&c).is_some_and(|&(a, b)| y >= a && y <= b);
        }
    }
    crate::worldgen::server::fortress_piece_at(x, y, z)
}
