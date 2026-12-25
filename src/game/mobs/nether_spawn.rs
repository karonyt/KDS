//! ネザーの自然湧き（ゾンビピグリン・ガスト・マグマキューブ・ストライダー・ピグリン・ホグリン・エンダーマン・スケルトン、要塞のブレイズ・ウィザースケルトン）。
//!
//! 湧き方は地上（mod.rs の natural_spawn）と同じ作り: チャンクごとに 1 tick 11/2000 の割合で 1 列を選び、その列の床ごとに 1 回試す（columns・spawn。人から 24〜44 ブロック）。
//! 条件は BDS の spawn_rules（ネザーのものは全部 underground・バイオームのタグ・明るさ・難しさ・重み・群れ）。
//! - バイオーム: チャンクの Data3D（BDS から変換したワールドのネザー）があれば、その場所の本当のバイオームのタグ（light.rs・spawn::tags_of）。
//!   Data3D の無いチャンク（このサーバーの地形生成 terrain_gen.rs はバイオームを 1 つしか持たない）だけ、64×64 ブロックの区画ごとに
//!   ネザーの荒地 40%・真紅の森 20%・歪んだ森 15%・ソウルサンドの谷 15%・玄武岩の三角州 10% を決める（タグは BDS の biomes/*.json）。
//! - 明るさ: light.rs のブロックの光（ネザーに空の光は無い）。
//! - ネザー要塞（12/19 統合版の「構造物の湧き」に）: 要塞の湧き場所（部品の箱をチャンクで切った真ん中の列）でだけ、
//!   チャンクの湧きで床が見つかるたびに試す（fortress_spawn）。場所は KDS の地形生成の要塞の部品と、移る前のワールドは
//!   BDS で数えた湧き場所の表（<ワールド>/fortress-spots.txt）。表の無い移る前のチャンクだけ前の「要塞の範囲の中」の湧き（in_fortress）。
//! - ストライダーは溶岩の上の空気に、ほかは立てるブロックの上に湧く。ガストは上に 4 段の空気が要る。
//! - 上限: プレイヤーのまわり 9×9 チャンクのネザーで 敵 16・動物（ストライダー・ホグリン）4。全体の上限 200 は地上と共通。
//!
//! 重さ: 1 列で 125 段読む（地形の覚えに乗る）・明るさはサブチャンクごとに覚えたものを引く（light.rs）。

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

/// ネザー要塞の湧き（名前・重み・群れ・足元がネザーレンガのときだけ）。12/19 BDS 1.26.70.3 で資源1 の古い要塞を 10 分ずつ数えた:
/// - ウィザースケルトントラップ（湧き場所の床が石のハーフブロック）: 群れ ブレイズ 47・スケルトン 49・ウィザースケルトン 39（2〜3 体）、
///   ゾンビピグリン・マグマキューブは 0（ソウルサンドの谷と真紅の森）。
/// - 手つかずの要塞（床が全部ネザーレンガ・真紅の森）: 群れ ブレイズ 93・ウィザースケルトン 74・ゾンビピグリン 72（1 体）・スケルトン 70・マグマキューブ 13。
/// minecraft.wiki Nether_Fortress の統合版の表（ブレイズ 10・ウィザースケルトン 8・ゾンビピグリン 5・マグマキューブ 3・スケルトン 2）とは
/// スケルトンとゾンビピグリンが合わないので、数えた値に合わせた。ゾンビピグリンとマグマキューブがトラップで 0 なのは、
/// 足元がネザーレンガのときだけ湧くとした（推測。2 つの数え方の違いは床だけ）。マグマキューブは 2×2 の空きも見る（1 マスの穴に出ない）。
const FORTRESS: &[(&str, u32, (i32, i32), bool)] = &[
    ("minecraft:blaze", 10, (2, 3), false),
    ("minecraft:skeleton", 10, (2, 3), false),
    ("minecraft:wither_skeleton", 8, (2, 3), false),
    ("minecraft:zombie_pigman", 8, (1, 1), true),
    ("minecraft:magma_cube", 3, (2, 3), true),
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

/// 統合版の湧きの試し: チャンクごとに 1 tick 11/2000 の割合で、チャンクの中の 1 列を選ぶ
/// （minecraft.wiki Mob_spawning の Bedrock: "There is a 11⁄2000 chance of the mob spawning algorithm attempting to run per chunk, per tick"）。
/// 1 人の番は 10 tick に 1 回なので、その間に 1 回でも当たる割合で選ぶ。何人いても 1 チャンク 1 回（いちばん近い人の番で試す）。
/// 返すのは選んだ列 (x, z)。横の距離（in_reach）は呼ぶ側で見る（要塞の湧きは列の距離によらずチャンクごと）。前は人ごとに 1 秒 2 か所だけで、部屋の高さが人と違うと床に当たらず、
/// BDS 1.26.70.3 の 1/5〜1/100 しか湧かなかった（12/23 ソウルサンドの谷・荒地・真紅の森で 50 秒ずつ）
pub fn columns(p: &PlayerView, all: &[PlayerView], rng: &mut Rng, tick_dist: i32, reach: f32) -> Vec<(i32, i32)> {
    let r = ((reach as i32 + 15) >> 4).min(tick_dist);
    let (pcx, pcz) = ((p.feet[0].floor() as i32) >> 4, (p.feet[2].floor() as i32) >> 4);
    let chance = 1.0 - (1.0f32 - 11.0 / 2000.0).powi(10);
    let d2 = |q: &PlayerView, x: f32, z: f32| (q.feet[0] - x).powi(2) + (q.feet[2] - z).powi(2);
    let mut v = vec![];
    for cx in pcx - r..=pcx + r {
        for cz in pcz - r..=pcz + r {
            if rng.f32() >= chance {
                continue;
            }
            let (mx, mz) = (cx as f32 * 16.0 + 8.0, cz as f32 * 16.0 + 8.0);
            let mine = d2(p, mx, mz);
            if all.iter().any(|q| q.id != p.id && { let o = d2(q, mx, mz); o < mine || (o == mine && q.id < p.id) }) {
                continue;
            }
            let (x, z) = ((cx << 4) + rng.range(0, 15), (cz << 4) + rng.range(0, 15));
            v.push((x, z));
        }
    }
    v
}

/// 24〜44 ブロックの殻（いちばん近い人から。シミュレーション距離 4。minecraft.wiki Mob_spawning の Bedrock:
/// "between 24 and 44 blocks spherical radius from the player"）
pub const NEAR: f32 = 24.0;
pub const REACH: f32 = 44.0;

/// シミュレーション距離ごとの遠い方の端（5 以上は 128。同じ wiki）
pub(super) fn reach_of(tick_dist: i32) -> f32 {
    if tick_dist <= 4 { REACH } else { 128.0 }
}

/// 列（x, z）が、横の距離だけで見て誰かの湧く範囲に入るか
pub fn in_reach(all: &[PlayerView], x: i32, z: i32, reach: f32) -> bool {
    all.iter().any(|q| (q.feet[0] - x as f32 - 0.5).powi(2) + (q.feet[2] - z as f32 - 0.5).powi(2) <= reach * reach)
}

pub fn nearest(all: &[PlayerView], at: [f32; 3]) -> f32 {
    all.iter().map(|q| (0..3).map(|i| (q.feet[i] - at[i]).powi(2)).sum::<f32>()).fold(f32::MAX, f32::min).sqrt()
}

/// ネザーの自然湧き。players: この tick に試す人（組。mod.rs の spawn_slot）。all: ネザーにいる全員（近くに人がいるかを見る）。
/// 選んだ列を上から下へ見て、床（立てるブロック・溶岩の面）ごとに 1 回ずつ湧かせる（minecraft.wiki Mob_spawning の Cluster spawning:
/// "Cave spawn attempts continue until the Y coordinate reaches the world bottom, and do not stop even if a cave herd was spawned"）
pub fn spawn(m: &mut Mobs, shared: &Shared, players: &[PlayerView], all: &[PlayerView], rng: &mut Rng, difficulty: i32, tick_dist: i32) {
    if players.is_empty() || shared.world().is_none() || m.spawn_full() {
        return;
    }
    let reach = reach_of(tick_dist);
    for p in players {
        // 要塞の湧き場所は別のスレッドで調べる。くじに当たる前から、近くのチャンクの分を頼んでおく（当たってから頼むと、新しい所の 1 回目が必ず外れる）
        if difficulty > 0 {
            let r = ((reach as i32 + 15) >> 4).min(tick_dist);
            let (pcx, pcz) = ((p.feet[0].floor() as i32) >> 4, (p.feet[2].floor() as i32) >> 4);
            for c in (pcx - r..=pcx + r).flat_map(|cx| (pcz - r..=pcz + r).map(move |cz| (cx, cz))) {
                let _ = spots_in_chunk(shared, c);
            }
        }
        for (x, z) in columns(p, all, rng, tick_dist, reach) {
            fortress_spawn(m, shared, (x >> 4, z >> 4), all, rng, difficulty, tick_dist);
            if !in_reach(all, x, z, reach) {
                continue;
            }
            m.spawn_why[0] += 1;
            let mut any = false;
            let mut y = 125;
            while y >= 2 {
                let terrain = &mut m.terrain_x[0];
                let mut floor = None;
                if terrain.passable(shared, [x, y, z]) && terrain.passable(shared, [x, y + 1, z]) {
                    let below = [x, y - 1, z];
                    if terrain.standable(shared, below) && super::spawn::floor_ok(terrain, shared, below) {
                        floor = Some(Floor::Solid);
                    } else if matches!(terrain.kind(shared, below), Some(crate::game::survival::Kind::Lava)) {
                        floor = Some(Floor::Lava);
                    }
                }
                if let Some(floor) = floor {
                    any = true;
                    // 溶岩は底で距離を見る（12/23 BDS 1.26.70.3: ストライダーは溶岩の底、面の 0〜8 下の固い床の上に出て、底が 44 より
                    // 遠い溶岩の海には 1 体も湧かなかった）。出す所は溶岩の面のまま
                    let mut fy = y;
                    if floor == Floor::Lava {
                        fy -= 1;
                        while fy > 1 && matches!(terrain.kind(shared, [x, fy - 1, z]), Some(crate::game::survival::Kind::Lava)) {
                            fy -= 1;
                        }
                    }
                    let d = nearest(all, [x as f32 + 0.5, fy as f32, z as f32 + 0.5]);
                    if (NEAR..=reach).contains(&d) {
                        herd_spawn(m, shared, [x, y, z], floor, d, rng, difficulty);
                    } else {
                        m.spawn_why[3] += 1;
                    }
                }
                y -= 1;
            }
            if !any {
                m.spawn_why[2] += 1;
            }
        }
    }
}

/// 上限（population control）で数える種類（"monster"・"animal" など。湧き方の表が無い種類は "" = どこにも数えない）
pub fn population(t: &MobTables, id: &str) -> &'static str {
    match t.spawn.get(id).map_or("", |r| r.population.as_str()) {
        "monster" => "monster",
        "animal" => "animal",
        "water_animal" => "water_animal",
        "ambient" => "ambient",
        "pillager" => "pillager",
        _ => "",
    }
}

/// 上限に近いほど湧きにくい（残り ÷ 上限 の割合で湧く）。minecraft.wiki Mob_spawning の Bedrock: "the probability of a mob spawning can be
/// calculated using the formula: (mob density cap − current mob density count) ÷ mob density cap"。群れごとに 1 回見る
/// （12/23 BDS 1.26.70.3 の要塞で、2〜3 体の群れ 850 のうち 1 体だけの群れは 0）。
/// 前は上限いっぱいまで必ず湧いていて、90 秒ためた数が BDS より多かった（要塞 24〜25 対 17〜18）
pub fn under_cap(left: i32, cap: i32, rng: &mut Rng) -> bool {
    left > 0 && rng.f32() * (cap as f32) < left as f32
}

/// 床の 1 か所で 1 群れ
fn herd_spawn(m: &mut Mobs, shared: &Shared, at: [i32; 3], floor: Floor, dist: f32, rng: &mut Rng, difficulty: i32) {
    let [x, y, z] = at;
    let t = tables();
    // 湧くチャンクのまわり 9×9 チャンクの中の数（ネザーのモブだけ。population control）
    let (mut monsters, mut animals) = (0, 0);
    let mut same: Vec<(usize, i32)> = vec![];
    for mb in m.list.values() {
        if mb.dim != crate::game::dim::NETHER || mb.dead.is_some() {
            continue;
        }
        let (cx, cz) = mb.chunk();
        if (cx - (x >> 4)).abs() > 4 || (cz - (z >> 4)).abs() > 4 {
            continue;
        }
        // 数えるのは湧き方の表（spawn_rules）のある種類だけ、その population で（ホグリンは animal）。12/23 BDS 1.26.70.3 で、
        // そばに 24 体置いて数えた: ピグリン（残るもの）・名札つきのゾンビピグリン → 敵が 1 体も湧かない、ホグリン → ストライダーが湧かない、
        // ピグリンブルート・村人（表が無い）→ 置かないときと同じだけ湧く。前はブルートも敵に数え、砦の遺跡のまわりで湧きが減っていた
        let pop = population(t, &mb.def().id);
        match pop {
            "monster" => monsters += 1,
            "animal" => animals += 1,
            _ => {}
        }
        match same.iter_mut().find(|v| v.0 == mb.def) {
            Some(v) => v.1 += 1,
            None => same.push((mb.def, 1)),
        }
    }
    let count_of = |def: usize| same.iter().find(|v| v.0 == def).map_or(0, |v| v.1);
    let terrain = &mut m.terrain_x[0];
    // 要塞の範囲（12/16）: 前は「足元がネザーレンガ」で、人が置いたレンガでも湧き、KDS に移る前の要塞のトラップ（足元が別のブロック）では湧かなかった。
    // 12/19: 要塞のモブは fortress_spawn（湧き場所の列）で湧く。ここで要塞の湧きにするのは、湧き場所の表の無い移る前のチャンクだけ（前の範囲の判定）
    let fortress = floor == Floor::Solid && in_fortress(shared, x, y, z);
    // バイオーム: チャンクの Data3D（本当のバイオーム）、無ければ区画の割り当て
    let real = shared.world().and_then(|w| m.light[1].biome(shared, w, [x, y, z])).and_then(|id| spawn::tags_of(id).map(|t| (id, t)));
    let biome = biome_at(x, z);
    let has = |t: &str| match real {
        Some((_, l)) => l.iter().any(|x| x == t),
        None => BIOMES[biome].1.contains(&t),
    };
    let below = terrain.block(shared, [x, y - 1, z]);
    let below = shared.blocks.by_hash(below).map(|b| b.name.as_str()).unwrap_or("");
    // 明るさ（条件のあるモブだけが使う。1 回だけ読む。ネザーはブロックの光だけ）
    let mut light: Option<i32> = None;
    let lights = &mut m.light[1];
    let mut light_at = |sh: &Shared| *light.get_or_insert_with(|| sh.world().map(|w| lights.at(sh, w, [x, y, z]).1).unwrap_or(0));
    // ネザーの上限: 敵 16・動物 4（minecraft.wiki Mob_spawning の Population control caps の Nether / Cave。12/23 BDS 1.26.70.3 で 90 秒ためても
    // ストライダーは 4〜5 体。前は動物 8 で、ストライダーが 9〜12 体いた）
    let (monster_left, animal_left) = (16 - monsters, 4 - animals);
    let left = |pop: &str| match pop {
        "monster" => monster_left,
        "animal" => animal_left,
        _ => 0,
    };
    // 重みで 1 種類を選んでから、床・体の大きさ・上限を見る（だめならその回は湧かない）。minecraft.wiki Mob_spawning の Cluster spawning の順
    // （"Picks a random mob" → "Make sure the spawn location has suitable spawn conditions" → 上限）。12/23 BDS 1.26.70.3 で、固い床で湧けない
    // ストライダーと体の入らないガストの重みの分だけ、ほかのモブの群れが少なかった（ソウルサンドの谷で 86/146・真紅の森で 26/46 くらい）
    // (表の番号, 重み, 群れ, 残りの枠, その枠の上限)
    let mut cands: Vec<(usize, u32, (i32, i32), i32, i32)> = vec![];
    if fortress {
        if left("monster") > 0 && difficulty > 0 && light_at(shared) <= 11 {
            for &(name, w, herd, _) in FORTRESS {
                if let Some(&idx) = t.by_id.get(name) {
                    cands.push((idx, w, herd, left("monster"), 16));
                }
            }
        }
    } else {
        for name in NETHER_MOBS {
            let (Some(&idx), Some(r)) = (t.by_id.get(*name), t.spawn.get(*name)) else { continue };
            let left = left(&r.population);
            // 溶岩ではストライダーだけ
            if floor == Floor::Lava && *name != "minecraft:strider" {
                continue;
            }
            for c in &r.conds {
                // 骨や黒いモブは地上と共通の表（biome_filter の木）で書かれている。前は tags だけを見ていて、12/22 に表を元の JSON から
                // 読むようにした時から、スケルトンとエンダーマンがネザーのどのバイオームでも湧いた
                if !c.underground || c.weight == 0 || !tags_ok(&c.tags, &has) || c.biome.as_ref().is_some_and(|f| !f.eval(&has)) {
                    continue;
                }
                if c.not_on.iter().any(|b| b == below) || (!c.on.is_empty() && !c.on.iter().any(|b| b == below)) {
                    continue;
                }
                if c.difficulty.is_some_and(|(lo, hi)| difficulty < lo || difficulty > hi) || c.distance.is_some_and(|(lo, hi)| dist < lo || dist > hi) {
                    continue;
                }
                if c.light.is_some_and(|(lo, hi)| {
                    let l = light_at(shared);
                    l < lo || l > hi
                }) {
                    continue;
                }
                // 種類ごとの上限（density_limit。ガストは 2 など）と population の上限の、残りの割合が小さい方
                let (mut left, mut cap) = (left, if r.population == "animal" { 4 } else { 16 });
                if c.density.1 >= 0 {
                    let own = c.density.1 - count_of(idx);
                    if own * cap < left * c.density.1 {
                        (left, cap) = (own, c.density.1);
                    }
                }
                cands.push((idx, c.weight, c.herd, left, cap));
            }
        }
    }
    let total: u32 = cands.iter().map(|c| c.1).sum();
    if total == 0 {
        m.spawn_why[4] += 1;
        return;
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
    let (def, _, herd, left, cap) = chosen;
    if !under_cap(left, cap, rng) {
        m.spawn_why[4] += 1;
        return;
    }
    if left <= 0 || (floor == Floor::Solid && t.defs[def].id == "minecraft:strider") || !spawn::roomy(&mut m.terrain_x[0], shared, &t.defs[def], [x, y, z], 0.0) {
        m.spawn_why[4] += 1;
        return;
    }
    // ゾンビピグリンは表の群れが 2〜4 だが、BDS 1.26.70.3 では 1 つの床に 1 体ずつだった（12/23 荒地 110 群れ・12/19 要塞 72 群れ、全部 1 体）
    let herd = if t.defs[def].id == "minecraft:zombie_pigman" { (1, 1) } else { herd };
    let herd = rng.range(herd.0, herd.1.max(herd.0)).clamp(1, left.max(1));
    m.spawn_why[5] += 1;
    let d = &t.defs[def];
    // 群れは全員が同じ場所に出る（12/23 BDS 1.26.70.3: ピグリン 4 体・ホグリン 4 体・ストライダー 2〜4 体・スケルトン 2 体が、どれも同じ座標）。
    // 前はまわり ±3 に散らしていて、立てない所の分だけ減っていた
    let n = herd;
    // ストライダーは溶岩の面に立つ
    let pos = [x as f32 + 0.5, if floor == Floor::Lava { y as f32 - 0.1 } else { y as f32 }, z as f32 + 0.5];
    for _ in 0..herd {
        // karo の entitySpawn（before。script/kevents_dmg.rs）
        if crate::script::kevents_dmg::spawn_before(def, pos, crate::game::dim::current(), "Natural") {
            continue;
        }
        let rid = m.spawn(shared, def, pos, rng.f32() * 360.0, false);
        if let Some(mb) = m.list.get_mut(&rid) {
            mb.cave = true;
            mb.on_ground = floor == Floor::Solid;
        }
    }
    if dbg() && n > 0 {
        let bname = match real {
            Some((id, _)) => format!("{id}（チャンクの記録）"),
            None => format!("{}（区画の割り当て）", BIOMES[biome].0),
        };
        eprintln!("モブ: ネザーに {} を {n} 体 湧かせた {:?} バイオーム {bname}{}", d.id, [x, y, z], if fortress { "（要塞）" } else { "" });
    }
}

/// エンドの自然湧き（BDS の spawn_rules: エンダーマン・the_end のタグ・地上・群れ 4・明るさを問わない）。
/// 地上と同じ作り: 1 秒に 2 回、エンドにいるプレイヤーごとに 1 か所（24〜44 ブロック・プレイヤーの高さ +16 から下へ 32 段）。
/// 上限: プレイヤーのまわり 9×9 チャンクのエンドで 敵 16（ドラゴン・水晶は数えない）。
/// players: この tick に試す人（組）。all: エンドにいる全員
pub fn end_spawn(m: &mut Mobs, shared: &Shared, players: &[PlayerView], all: &[PlayerView], rng: &mut Rng, difficulty: i32, tick_dist: i32) {
    if players.is_empty() || m.spawn_full() || shared.world().is_none() || difficulty == 0 {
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
    fn spots_file() {
        let o = parse_spots("S -20789 -28196 59 68\nS -20791 -28179 59 68\nD -1300 -1760\n# x\n");
        assert_eq!(o.by_chunk.get(&(-1300, -1763)), Some(&vec![[-20789, -28196, 59, 68]]));
        assert_eq!(o.by_chunk.get(&(-1300, -1762)), Some(&vec![[-20791, -28179, 59, 68]]));
        assert!(o.surveyed.contains(&(-1300, -1760)) && o.surveyed.contains(&(-1300, -1763)));
        assert_eq!(o.surveyed.len(), 3);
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
    if difficulty == 0 || players.is_empty() || m.spawn_full() {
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
        let Some(boxes) = crate::worldgen::server::MONUMENTS.get(x >> 4, z >> 4) else {
            // 初めての所: 別のスレッドで調べ始める（まわりも一緒に。人のまわりの湧く範囲は 24〜44 ブロック）
            for cx in pcx - 3..=pcx + 3 {
                for cz in pcz - 3..=pcz + 3 {
                    let _ = crate::worldgen::server::MONUMENTS.get(cx, cz);
                }
            }
            continue;
        };
        if !boxes.iter().any(|b| (b[0]..=b[3]).contains(&x) && (b[1]..=b[4]).contains(&y) && (b[2]..=b[5]).contains(&z)) {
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

/// 要塞の湧きの範囲か（前の判定。12/19 からは、湧き場所の表 fortress-spots.txt で数えていない、移る前からあるチャンクだけ）。
/// KDS が作ったチャンクと表のあるチャンクは fortress_spawn が湧かせるので false
fn in_fortress(shared: &Shared, x: i32, y: i32, z: i32) -> bool {
    let c = (x >> 4, z >> 4);
    if let Some(o) = OLD_FORTRESS.get_or_init(|| load_old_fortress(shared)) {
        if o.old.contains(&c) && !old_spots(shared).is_some_and(|s| s.surveyed.contains(&c)) {
            return o.areas.get(&c).is_some_and(|&(a, b)| y >= a && y <= b);
        }
    }
    false
}

/// 移る前のワールドの要塞の湧き場所（<ワールド>/fortress-spots.txt。12/19）。BDS で古いワールドを動かし、
/// 要塞のモブがブロックの北西の角（x・z が整数）に湧いた所を数えて作る（tools/fortress-spots.py）。
/// 「S x z 下y 上y」= 湧き場所の列、「D cx cz」= 数えたチャンク（湧き場所が 0 のチャンクも書く）
struct OldSpots {
    by_chunk: HashMap<(i32, i32), Vec<[i32; 4]>>,
    surveyed: std::collections::HashSet<(i32, i32)>,
}

static OLD_SPOTS: std::sync::OnceLock<Option<OldSpots>> = std::sync::OnceLock::new();

fn old_spots(shared: &Shared) -> Option<&'static OldSpots> {
    OLD_SPOTS
        .get_or_init(|| {
            let path = shared.players_dir.parent()?.join("fortress-spots.txt");
            let text = std::fs::read_to_string(&path).ok()?;
            let o = parse_spots(&text);
            crate::console::log(crate::console::Level::Info, &format!("[karo] ネザー要塞: 移る前の湧き場所 {} 列・数えたチャンク {}（{}）", o.by_chunk.values().map(Vec::len).sum::<usize>(), o.surveyed.len(), path.display()));
            Some(o)
        })
        .as_ref()
}

fn parse_spots(text: &str) -> OldSpots {
    let mut o = OldSpots { by_chunk: HashMap::new(), surveyed: Default::default() };
    for l in text.lines() {
        let v: Vec<i32> = l.split_whitespace().skip(1).filter_map(|x| x.parse().ok()).collect();
        match (l.split_whitespace().next(), v.as_slice()) {
            (Some("S"), &[x, z, a, b]) => {
                o.by_chunk.entry((x >> 4, z >> 4)).or_default().push([x, z, a.min(b), a.max(b)]);
                o.surveyed.insert((x >> 4, z >> 4));
            }
            (Some("D"), &[cx, cz]) => {
                o.surveyed.insert((cx, cz));
            }
            _ => {}
        }
    }
    o
}

/// そのチャンクの要塞の湧き場所。移る前のチャンクで表に無いものは None（前の範囲の判定 in_fortress に任せる）
fn spots_in_chunk(shared: &Shared, c: (i32, i32)) -> Option<Vec<[i32; 4]>> {
    if let Some(s) = old_spots(shared) {
        if s.surveyed.contains(&c) {
            return Some(s.by_chunk.get(&c).cloned().unwrap_or_default());
        }
    }
    if OLD_FORTRESS.get_or_init(|| load_old_fortress(shared)).as_ref().is_some_and(|o| o.old.contains(&c)) {
        return None;
    }
    // まだ調べていなければ空（別のスレッドで調べ始める。次に試すときには答えがある）
    Some(crate::worldgen::server::FORTRESS_SPOTS.get(c.0, c.1).unwrap_or_default())
}

/// 統合版のネザー要塞の湧き（構造物の湧き。12/19・12/23 に試す回数を直した）。
/// - いつ: チャンクの湧き（11/2000）が回るたびに、湧き場所の数の半分（切り捨て・少なくとも 1）回。床の数や、選んだ列の距離には関係しない。
///   12/23 BDS 1.26.70.3（種 12345 の要塞・240 秒を 3 回・16 チャンク）で数えた: 1 回の湧きで同時に湧く群れは、湧き場所が 1〜3 か所の
///   チャンクは床が 3 つあっても 1 つ、4 か所は 2 つまで、6・7 か所は 3 つまで。湧いた回はどれもチャンクの湧きの回数の 8 割ほど。
///   minecraft.wiki Mob_spawning の Bedrock は "Whenever a successful cluster spawn attempt occurs within a chunk that contains a hard-coded
///   spawn spot, the environmental spawning algorithm also attempts a structure spawn"。
///   前（12/19〜12/23）はチャンクごとに 1 tick 11/4000 だけで、BDS の 1/3 しか湧かなかった
/// - 場所: チャンクの湧き場所の列から 1 つ。列の上から下へ、最初に湧ける所（足元が湧ける床・2 段の空き）。モブはブロックの北西の角に立つ
///   （BDS で x・z が整数の位置に湧いた。minecraft.wiki Nether_Fortress "structure spawns occur in the northwest corner of blocks"）。
/// - 距離: いちばん近い人から 24〜44 ブロック（シミュレーション距離 4。5 以上は 24〜128。Mob_spawning の Bedrock）。
/// - 数: 湧き場所のチャンクのまわり 9×9 チャンクの敵が 17 未満（"The population control caps are effectively 1 higher for structure spawn attempts"）。
/// - 明るさはブロックの光 11 以下（前の要塞の湧きと同じ）。平和では湧かない。群れは同じ場所に 2〜3 体（BDS で 592 群れが 2 体・251 群れが 3 体）。
fn fortress_spawn(m: &mut Mobs, shared: &Shared, (cx, cz): (i32, i32), all: &[PlayerView], rng: &mut Rng, difficulty: i32, tick_dist: i32) {
    if difficulty == 0 {
        return;
    }
    let reach = reach_of(tick_dist);
    let Some(spots) = spots_in_chunk(shared, (cx, cz)) else { return };
    for _ in 0..(spots.len() / 2).max(1).min(spots.len()) {
        spot_spawn(m, shared, (cx, cz), &spots, all, rng, reach);
    }
}

/// 湧き場所のどれか 1 つで 1 回試す
fn spot_spawn(m: &mut Mobs, shared: &Shared, (cx, cz): (i32, i32), spots: &[[i32; 4]], all: &[PlayerView], rng: &mut Rng, reach: f32) {
    let [x, z, y0, y1] = spots[(rng.next() % spots.len() as u64) as usize];
    let terrain = &mut m.terrain_x[0];
    let mut found = None;
    let mut y = y1.min(127);
    while y >= y0.max(1) {
        if terrain.passable(shared, [x, y, z]) && terrain.passable(shared, [x, y + 1, z]) {
            let below = [x, y - 1, z];
            if terrain.standable(shared, below) && super::spawn::floor_ok(terrain, shared, below) {
                found = Some(y);
                break;
            }
        }
        y -= 1;
    }
    let Some(y) = found else { return };
    let at = [x as f32, y as f32, z as f32];
    if !(NEAR..=reach).contains(&nearest(all, at)) {
        return;
    }
    let t = tables();
    let monsters = m
        .list
        .values()
        .filter(|mb| mb.dim == crate::game::dim::NETHER && mb.dead.is_none() && population(t, &mb.def().id) == "monster" && {
            let (mx, mz) = mb.chunk();
            (mx - cx).abs() <= 4 && (mz - cz).abs() <= 4
        })
        .count() as i32;
    if !under_cap(17 - monsters, 17, rng) {
        return;
    }
    let light = shared.world().map(|w| m.light[1].at(shared, w, [x, y, z]).1).unwrap_or(0);
    if light > 11 {
        return;
    }
    let terrain = &mut m.terrain_x[0];
    let brick = matches!(shared.blocks.by_hash(terrain.block(shared, [x, y - 1, z])).map(|b| b.name.as_str()), Some("minecraft:nether_brick"));
    let list: Vec<_> = FORTRESS.iter().filter(|f| brick || !f.3).collect();
    let total: u32 = list.iter().map(|f| f.1).sum();
    let mut pick = (rng.next() % total.max(1) as u64) as u32;
    let &&(name, _, herd, _) = list.iter().find(|f| if pick < f.1 { true } else { pick -= f.1; false }).unwrap_or(&list[0]);
    let Some(&def) = t.by_id.get(name) else { return };
    let d = &t.defs[def];
    let tall = (d.height.ceil() as i32).clamp(1, 3);
    // 北西の角に立つので、幅が 1 を超えるもの（マグマキューブ）は角のまわり 2×2 の列が空いていること
    let cells: &[(i32, i32)] = if d.width > 1.0 { &[(0, 0), (-1, 0), (0, -1), (-1, -1)] } else { &[(0, 0)] };
    if !cells.iter().all(|&(dx, dz)| path::walkable(terrain, shared, [x + dx, y, z + dz], tall, true)) {
        return;
    }
    let herd = if herd.1 > herd.0 && rng.f32() < 0.3 { herd.1 } else { herd.0 }.min(17 - monsters);
    let mut n = 0;
    for _ in 0..herd {
        if crate::script::kevents_dmg::spawn_before(def, at, crate::game::dim::current(), "Natural") {
            continue;
        }
        let rid = m.spawn(shared, def, at, rng.f32() * 360.0, false);
        if let Some(mb) = m.list.get_mut(&rid) {
            mb.cave = true;
            mb.on_ground = true;
        }
        n += 1;
    }
    m.spawn_why[5] += 1;
    if dbg() && n > 0 {
        eprintln!("モブ: ネザー要塞の湧き場所 {:?} に {} を {n} 体", [x, y, z], d.id);
    }
}

#[cfg(test)]
mod rules_tests {
    use super::*;

    /// ネザーのバイオームで、スケルトンとエンダーマンの地上と共通の表がどれだけ通るか（重みの合計）。
    /// 12/22 に表を元の JSON から読むようにしたとき、ここが biome_filter を見ておらず、スケルトンがネザーのどこでも湧いた
    #[test]
    fn skeleton_and_enderman_biomes() {
        let w = |name: &str, biome: &str| -> u32 {
            let raw = std::fs::read_to_string(format!("{}/data/vanilla/1.26.66/bp/spawn_rules/{name}.json", env!("CARGO_MANIFEST_DIR"))).unwrap();
            let raw: String = raw.lines().map(|l| if l.trim_start().starts_with("//") { "" } else { l }).collect::<Vec<_>>().join("\n");
            let (_, r) = spawn::Rules::from_bp(&serde_json::from_str(&raw).unwrap()).unwrap();
            let tags = BIOMES.iter().find(|b| b.0 == biome).map(|b| b.1).unwrap_or(&["monster", "animal", "overworld", "plains"]);
            let has = |t: &str| tags.contains(&t);
            r.conds.iter().filter(|c| c.underground && tags_ok(&c.tags, &has) && c.biome.as_ref().is_none_or(|f| f.eval(&has))).map(|c| c.weight).sum()
        };
        assert_eq!(w("skeleton", "soulsand_valley"), 80);
        for b in ["hell", "crimson_forest", "warped_forest", "basalt_deltas"] {
            assert_eq!(w("skeleton", b), 0, "{b}");
        }
        assert_eq!(w("skeleton", "plains"), 80);
        assert_eq!(w("enderman", "crimson_forest"), 0);
        assert_eq!(w("enderman", "basalt_deltas"), 0);
        assert_eq!(w("enderman", "hell"), 6);
    }
}
