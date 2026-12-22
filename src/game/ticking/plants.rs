//! 育つ・広がる・孵るもの（作物と苗木のほか）: キノコ・コーラスの花・サボテンの花・目玉の花・カメの卵・乾いたガスト・
//! マングローブの芽・スポンジ。式は Java 26.4 の同じブロック（minecraft.wiki の各ページと同じ）、統合版で違う所は BDS 1.26.70.3 の実測
//! （12/22。道具は bp/Tickxx のパック・randomtickspeed 20〜100 で同じ場面を並べた）。

use super::kind::{Liq, K};
use super::{add, Tk, FACES, HORIZ, UNLOADED};
use crate::game::blocks::state::{self, V};
use crate::game::mobs::tables;

fn gi(tk: &Tk, rid: u32, k: &str) -> i32 {
    state::get_i(&tk.sh.blocks, rid, k).unwrap_or(0)
}
fn name<'a>(tk: &Tk<'a>, rid: u32) -> &'a str {
    state::short(&tk.sh.blocks, rid)
}
fn of(tk: &Tk, n: &str, ch: &[(&str, V)]) -> Option<u32> {
    state::of(&tk.sh.blocks, &format!("minecraft:{n}"), ch)
}

/// 時刻（0〜23999）
fn tod(tk: &Tk) -> i64 {
    tk.sh.time.load(std::sync::atomic::Ordering::Relaxed).rem_euclid(24000)
}

/// ランダム tick の速さ（待ち時間を割る分。0 なら進まない）
fn speed(tk: &Tk) -> u64 {
    crate::game::world_state::rule_int(&tk.sh.body.gamerules, "randomtickspeed", 1).max(0) as u64
}

// ---- キノコ ----

/// キノコが生えていられる所（菌糸・ポドゾル・ナイリウムは明るくてもよい。ほかの固い面は明るさ 12 以下）
fn mushroom_ok(tk: &mut Tk, p: [i32; 3]) -> bool {
    let below = tk.get(add(p, [0, -1, 0]));
    if below == UNLOADED || below == tk.air() {
        return false;
    }
    if matches!(name(tk, below), "mycelium" | "podzol" | "crimson_nylium" | "warped_nylium") {
        return true;
    }
    tk.sh.tables.blocks.get(&below).map(|b| b.solid[1]).unwrap_or(true) && super::light::light(tk, p) < 13
}

/// 1/25 で、9×3×9 の中の同じキノコが 5 個未満なら、4 歩ふらついた先に 1 つ生える
pub fn mushroom_random(tk: &mut Tk, p: [i32; 3], rid: u32) {
    if tk.rand(25) != 0 {
        return;
    }
    let mut n = 0;
    for dx in -4..=4 {
        for dy in -1..=1 {
            for dz in -4..=4 {
                if tk.get(add(p, [dx, dy, dz])) == rid {
                    n += 1;
                    if n >= 5 {
                        return;
                    }
                }
            }
        }
    }
    let step = |tk: &mut Tk| [tk.rand(3) as i32 - 1, tk.rand(2) as i32 - tk.rand(2) as i32, tk.rand(3) as i32 - 1];
    let mut at = p;
    let d = step(tk);
    let mut q = add(at, d);
    for _ in 0..4 {
        if tk.get(q) == tk.air() && mushroom_ok(tk, q) {
            at = q;
        }
        let d = step(tk);
        q = add(at, d);
    }
    if tk.get(q) == tk.air() && mushroom_ok(tk, q) {
        tk.set(q, rid);
    }
}

// ---- コーラスの花 ----

/// 横 4 つが空気か（except の向きは見ない）
fn sides_empty(tk: &mut Tk, p: [i32; 3], except: Option<[i32; 3]>) -> bool {
    HORIZ.iter().all(|&d| Some(d) == except || tk.get(add(p, d)) == tk.air())
}

fn chorus_flower(tk: &mut Tk, p: [i32; 3], age: i32) {
    if let Some(r) = of(tk, "chorus_flower", &[("age", V::I(age))]) {
        tk.set(p, r);
        tk.level_event(1033, p, 0);
    }
}

pub fn chorus_random(tk: &mut Tk, p: [i32; 3], rid: u32) {
    let up = add(p, [0, 1, 0]);
    let age = gi(tk, rid, "age");
    if age >= 5 || up[1] >= crate::world::terrain_gen::y_cur().1 || tk.get(up) != tk.air() {
        return;
    }
    let (mut grow, mut on_stem) = (false, false);
    let b = tk.get(add(p, [0, -1, 0]));
    if name(tk, b) == "end_stone" || b == tk.air() {
        grow = true;
    } else if name(tk, b) == "chorus_plant" {
        let mut j = 1;
        for _ in 0..4 {
            let q = tk.get(add(p, [0, -(j + 1), 0]));
            if name(tk, q) != "chorus_plant" {
                on_stem = name(tk, q) == "end_stone";
                break;
            }
            j += 1;
        }
        grow = j < 2 || j <= tk.rand(if on_stem { 5 } else { 4 }) as i32;
    }
    let Some(plant) = of(tk, "chorus_plant", &[]) else { return };
    if grow && sides_empty(tk, up, None) && tk.get(add(p, [0, 2, 0])) == tk.air() {
        tk.set(p, plant);
        chorus_flower(tk, up, age);
        return;
    }
    if age < 4 {
        let n = tk.rand(4) + on_stem as u32;
        let mut any = false;
        for _ in 0..n {
            let d = HORIZ[tk.rand(4) as usize];
            let q = add(p, d);
            if tk.get(q) == tk.air() && tk.get(add(q, [0, -1, 0])) == tk.air() && sides_empty(tk, q, Some([-d[0], 0, -d[2]])) {
                chorus_flower(tk, q, age + 1);
                any = true;
            }
        }
        if any {
            tk.set(p, plant);
            return;
        }
    }
    // もう伸びない
    if let Some(r) = of(tk, "chorus_flower", &[("age", V::I(5))]) {
        tk.set(p, r);
        tk.level_event(1034, p, 0);
    }
}

// ---- 目玉の花 ----

/// 今ひらく時刻か（月が昇って沈むまで）。ネザー・エンドでは変わらない
fn eyeblossom_want(tk: &Tk) -> Option<bool> {
    (tk.w.dim == 0).then(|| (12600..23401).contains(&tod(tk)))
}

/// 時刻に合っていなければ開く・閉じる。まわり 7×5×7 の花にも、離れた分だけ遅れて伝わる
pub fn eyeblossom(tk: &mut Tk, p: [i32; 3], rid: u32) {
    let open = name(tk, rid) == "open_eyeblossom";
    let Some(want) = eyeblossom_want(tk) else { return };
    if open == want {
        return;
    }
    let Some(to) = of(tk, if want { "open_eyeblossom" } else { "closed_eyeblossom" }, &[]) else { return };
    tk.set(p, to);
    for dx in -3..=3i32 {
        for dy in -2..=2i32 {
            for dz in -3..=3i32 {
                let q = add(p, [dx, dy, dz]);
                if tk.get(q) == rid {
                    let d = ((dx * dx + dy * dy + dz * dz) as f32).sqrt();
                    let (lo, hi) = ((d * 5.0) as u32, (d * 10.0) as u32);
                    let wait = lo + tk.rand(hi - lo + 1);
                    tk.schedule(q, rid, wait.max(1) as u64);
                }
            }
        }
    }
}

// ---- 卵・乾いたガスト ----

fn spawn_baby(tk: &mut Tk, id: &str, at: [f32; 3]) {
    let Some(def) = tables().find(id) else { return };
    let yaw = tk.f() * 360.0;
    let sh = tk.sh;
    let r = tk.ents.mobs.spawn(sh, def, at, yaw, true);
    if let Some(b) = tk.ents.mobs.list.get_mut(&r) {
        b.baby_ticks = b.def().baby.as_ref().map(|x| x.duration).unwrap_or(1200) * 20;
    }
}

/// カメの卵: 砂の上で、朝の前（21062〜21904）は必ず、ほかは 1/500 で 1 段進む。割れ目 2 段の次で子ガメ
pub fn turtle_random(tk: &mut Tk, p: [i32; 3], rid: u32) {
    if !(21062..=21904).contains(&tod(tk)) && tk.rand(500) != 0 {
        return;
    }
    let below = tk.get(add(p, [0, -1, 0]));
    if !matches!(name(tk, below), "sand" | "red_sand" | "suspicious_sand") {
        return;
    }
    let next = match state::get_s(&tk.sh.blocks, rid, "cracked_state") {
        Some("no_cracks") => Some("cracked"),
        Some("cracked") => Some("max_cracked"),
        _ => None,
    };
    if let Some(n) = next {
        tk.sound("block.turtle_egg.crack", p);
        tk.set(p, state::set(&tk.sh.blocks, rid, &[("cracked_state", V::S(n))]));
        return;
    }
    let n = match state::get_s(&tk.sh.blocks, rid, "turtle_egg_count") {
        Some("two_egg") => 2,
        Some("three_egg") => 3,
        Some("four_egg") => 4,
        _ => 1,
    };
    tk.sound("block.turtle_egg.hatch", p);
    tk.set(p, tk.air());
    for i in 0..n {
        spawn_baby(tk, "minecraft:turtle", [p[0] as f32 + 0.3 + i as f32 * 0.2, p[1] as f32, p[2] as f32 + 0.3]);
    }
}

/// 乾いたガスト: 1 段の時間（300 秒）。待ち時間は randomtickspeed で割った分になる
///（BDS 1.26.70.3 12/22: randomtickspeed 20 で 300 tick ずつ・100 で 60 tick。濡れて 4 段目でハッピーガスト、乾くと同じ速さで戻る）
const GHAST_STEP: u64 = 6000;

pub fn ghast_arm(tk: &mut Tk, p: [i32; 3], rid: u32) {
    let wet = tk.liquid(p).is_some();
    let s = speed(tk);
    if s > 0 && (wet || gi(tk, rid, "rehydration_level") > 0) {
        tk.schedule_once(p, rid, (GHAST_STEP / s).max(1));
    }
}

pub fn ghast_step(tk: &mut Tk, p: [i32; 3], rid: u32) {
    let wet = tk.liquid(p).is_some();
    let l = gi(tk, rid, "rehydration_level");
    let next = if wet { l + 1 } else { l - 1 };
    if next < 0 {
        return;
    }
    if next > 3 {
        tk.set(p, tk.air());
        spawn_baby(tk, "minecraft:happy_ghast", [p[0] as f32 + 0.5, p[1] as f32, p[2] as f32 + 0.5]);
        return;
    }
    let r = state::set(&tk.sh.blocks, rid, &[("rehydration_level", V::I(next))]);
    tk.set(p, r);
    ghast_arm(tk, p, r);
}

// ---- マングローブの芽 ----

/// 下がった芽は毎回 1 段（4 まで）。地面の芽は 1/7 で育つ（明るさは見ない。BDS 1.26.70.3: 夜の野外で樫は育たず、芽は木になった）
pub fn propagule_random(tk: &mut Tk, p: [i32; 3], rid: u32) {
    if gi(tk, rid, "hanging") == 1 {
        let s = gi(tk, rid, "propagule_stage");
        if s < 4 {
            tk.set(p, state::set(&tk.sh.blocks, rid, &[("propagule_stage", V::I(s + 1))]));
        }
    } else if tk.rand(7) == 0 {
        super::grow::propagule_tree(tk, p);
    }
}

// ---- スポンジ ----

/// 吸う広さ（歩数）と数の上限（BDS 1.26.70.3 12/22・bp/Tickph: 5×5×5 の水の真ん中で 124 → 60・海草と昆布のある池で 73 → 10）
const SPONGE_REACH: i32 = 6;
const SPONGE_MAX: usize = 64;

/// 乾いたスポンジの隣に水があれば、水のつながりを近い順にたどって吸い、濡れたスポンジになる
pub fn sponge(tk: &mut Tk, p: [i32; 3]) {
    let mut seen = std::collections::HashSet::from([p]);
    let mut queue = std::collections::VecDeque::from([(p, 0)]);
    let mut n = 0;
    while let Some((at, d)) = queue.pop_front() {
        if d >= SPONGE_REACH || n >= SPONGE_MAX {
            continue;
        }
        for f in FACES {
            let q = add(at, f);
            if n >= SPONGE_MAX || !seen.insert(q) {
                continue;
            }
            let Some((r, layer)) = tk.liquid(q) else { continue };
            if !matches!(tk.info(r).k, K::Liquid { t: Liq::Water, .. }) {
                continue;
            }
            let a = tk.get(q);
            if layer == 0 {
                tk.set(q, tk.air());
            } else if tk.always_wet(a) {
                // 昆布・海草は、水ごと無くなって物を落とす
                super::mark_dried(tk.w.dim, q);
                tk.set_l(q, 1, tk.air());
                tk.set(q, tk.air());
                if tk.info(a).k != K::Bubble {
                    tk.drop_of(q, a);
                }
            } else {
                tk.set_l(q, 1, tk.air());
            }
            n += 1;
            queue.push_back((q, d + 1));
        }
    }
    if n > 0 {
        if let Some(w) = of(tk, "wet_sponge", &[]) {
            tk.set(p, w);
            tk.sound("sponge.absorb", p);
        }
    }
}

// ---- 骨粉（grow::bone_meal から。種類ごとの結果は BDS 1.26.70.3 をディスペンサーから 16 個 × 4 回で測った。12/22・bp/Tickbm0・Tickbm1） ----

fn stack_of(tk: &Tk, n: &str) -> Option<crate::game::items::Stack> {
    let info = tk.sh.tables.by_name(&format!("minecraft:{n}"))?;
    Some(crate::game::items::Stack { id: info.id, meta: 0, count: 1, block_rid: tk.sh.tables.item_block(&format!("minecraft:{n}"), 0), nbt: None, stack_id: 0 })
}

fn double(tk: &mut Tk, p: [i32; 3], n: &str) -> bool {
    let up = add(p, [0, 1, 0]);
    if tk.get(up) != tk.air() {
        return false;
    }
    let (Some(a), Some(b)) = (of(tk, n, &[("upper_block_bit", V::B(false))]), of(tk, n, &[("upper_block_bit", V::B(true))])) else { return false };
    tk.set(p, a);
    tk.set(up, b);
    true
}

/// 茂み・枯れ草の植えられる土
fn plant_soil(n: &str, below: &str) -> bool {
    super::grow::soil(below) || (n == "short_dry_grass" && (below.ends_with("sand") || below.ends_with("terracotta") || below == "hardened_clay"))
}

/// 横のあいた所（1 つ無作為）へ r を置く。植えられる土は place.rs の支えの決まりで見る
fn spread_beside(tk: &mut Tk, p: [i32; 3], n: &str) -> bool {
    let Some(r) = of(tk, n, &[]) else { return false };
    let mut c: Vec<[i32; 3]> = vec![];
    for d in HORIZ {
        let q = add(p, d);
        let below = tk.get(add(q, [0, -1, 0]));
        if tk.get(q) == tk.air() && below != UNLOADED && plant_soil(n, name(tk, below)) {
            c.push(q);
        }
    }
    if c.is_empty() {
        return false;
    }
    let q = c[tk.rand(c.len() as u32) as usize];
    tk.set(q, r)
}

/// 小さい花に骨粉: まわりの草ブロックの上に同じ花が増える（統合版だけ。minecraft.wiki Bone Meal「One-block-high flowers make more
/// flowers of the same type grow in the surrounding area」。ウィザーローズ・トーチフラワー・ゴールデンタンポポは増えない）。
/// BDS 1.26.70.3 の実測（12/22・#1545・ディスペンサーから 1 個 × 294 回: 平らな草ブロックで平均 3.4 本・3 マス先まで）は、
/// 花の 1 つ上から 0〜3 歩を 16 回ずつ歩く形（1 歩 = 横 ±1・縦は 1/9 ずつで ±1、下が草ブロックでない・ふさがった所で止まる）と、
/// 段差のある地面（上り 6.7 本・2 段 5.1・下り 1.9〜2.1）まで合う。タンポポとポピーは 1/8 でもう片方になる（1803 本のうち 222）。
/// 草の中・土の上では増えず、1 本も増えなければ骨粉は減らない。花の下のブロックは何でもよい
fn flower_spread(tk: &mut Tk, p: [i32; 3], rid: u32, n: &str) -> bool {
    let other = match n {
        "dandelion" => of(tk, "poppy", &[]),
        "poppy" => of(tk, "dandelion", &[]),
        _ => None,
    };
    let mut any = false;
    'walk: for i in 0..64 {
        let mut q = add(p, [0, 1, 0]);
        for _ in 0..i / 16 {
            let dy = (tk.rand(3) as i32 - 1) * tk.rand(3) as i32 / 2;
            q = add(q, [tk.rand(3) as i32 - 1, dy, tk.rand(3) as i32 - 1]);
            let (here, below) = (tk.get(q), tk.get(add(q, [0, -1, 0])));
            if here == UNLOADED || below == UNLOADED || name(tk, below) != "grass_block" || (tk.info(here).full && !tk.info(here).no_box) {
                continue 'walk;
            }
        }
        let below = tk.get(add(q, [0, -1, 0]));
        if tk.get(q) == tk.air() && below != UNLOADED && name(tk, below) == "grass_block" {
            let r = other.filter(|_| tk.rand(8) == 0).unwrap_or(rid);
            any |= tk.set(q, r);
        }
    }
    any
}

/// 骨粉。None = ここでは決めない物
pub fn bone_meal(tk: &mut Tk, p: [i32; 3], rid: u32) -> Option<bool> {
    let n = name(tk, rid);
    Some(match n {
        "dandelion" | "poppy" | "blue_orchid" | "allium" | "azure_bluet" | "red_tulip" | "orange_tulip" | "white_tulip" | "pink_tulip" | "oxeye_daisy" | "cornflower" | "lily_of_the_valley"
        | "open_eyeblossom" | "closed_eyeblossom" => flower_spread(tk, p, rid, n),
        // 背の低い草・シダは 1 つで背の高い方に（背の高い方には使えない）
        "short_grass" => double(tk, p, "tall_grass"),
        "fern" => double(tk, p, "large_fern"),
        // 2 マスの花は花を 1 つ落とす
        "sunflower" | "lilac" | "rose_bush" | "peony" => {
            if let Some(s) = stack_of(tk, n) {
                tk.drop_item(p, s);
            }
            true
        }
        // 花びら・野の花は 4 つまで増え、そのあとは 1 つ落とす
        "pink_petals" | "wildflowers" => {
            let g = gi(tk, rid, "growth");
            if g < 3 {
                tk.set(p, state::set(&tk.sh.blocks, rid, &[("growth", V::I(g + 1))]));
            } else if let Some(s) = stack_of(tk, n) {
                tk.drop_item(p, s);
            }
            true
        }
        "bush" | "firefly_bush" => spread_beside(tk, p, n),
        "tall_dry_grass" => spread_beside(tk, p, "short_dry_grass"),
        "short_dry_grass" => of(tk, "tall_dry_grass", &[]).is_some_and(|r| tk.set(p, r)),
        "azalea" | "flowering_azalea" => {
            if tk.f() < 0.45 {
                super::grow::feature_at(tk, p, "minecraft:azalea_tree");
            }
            true
        }
        "netherrack" => {
            let above = tk.get(add(p, [0, 1, 0]));
            if above == UNLOADED || tk.info(above).diffuse >= 15 {
                return Some(false);
            }
            let (mut c, mut w) = (None, None);
            for dx in -1..=1 {
                for dy in -1..=1 {
                    for dz in -1..=1 {
                        let r = tk.get(add(p, [dx, dy, dz]));
                        match name(tk, r) {
                            "crimson_nylium" => c = Some(r),
                            "warped_nylium" => w = Some(r),
                            _ => {}
                        }
                    }
                }
            }
            let to = match (c, w) {
                (Some(a), Some(b)) => if tk.rand(2) == 0 { a } else { b },
                (Some(a), None) | (None, Some(a)) => a,
                _ => return Some(false),
            };
            tk.set(p, to)
        }
        "dirt_with_roots" => {
            let q = add(p, [0, -1, 0]);
            tk.get(q) == tk.air() && of(tk, "hanging_roots", &[]).is_some_and(|r| tk.set(q, r))
        }
        "mangrove_leaves" => {
            let q = add(p, [0, -1, 0]);
            tk.get(q) == tk.air() && of(tk, "mangrove_propagule", &[("hanging", V::B(true)), ("propagule_stage", V::I(0))]).is_some_and(|r| tk.set(q, r))
        }
        "mangrove_propagule" => {
            if gi(tk, rid, "hanging") == 1 {
                let s = gi(tk, rid, "propagule_stage");
                s < 4 && tk.set(p, state::set(&tk.sh.blocks, rid, &[("propagule_stage", V::I(s + 1))]))
            } else {
                if tk.f() < 0.45 {
                    super::grow::propagule_tree(tk, p);
                }
                true
            }
        }
        "pale_hanging_moss" => {
            let mut q = p;
            loop {
                q = add(q, [0, -1, 0]);
                let r = tk.get(q);
                if name(tk, r) != "pale_hanging_moss" {
                    break;
                }
            }
            if tk.get(q) != tk.air() {
                return Some(false);
            }
            let (Some(tip), Some(body)) = (of(tk, "pale_hanging_moss", &[("tip", V::B(true))]), of(tk, "pale_hanging_moss", &[("tip", V::B(false))])) else { return Some(false) };
            tk.set(add(q, [0, 1, 0]), body);
            tk.set(q, tip)
        }
        "glow_lichen" => lichen_spread(tk, p, rid),
        "seagrass" => {
            let up = add(p, [0, 1, 0]);
            if state::get_s(&tk.sh.blocks, rid, "sea_grass_type") != Some("default") || !source_water(tk, up) {
                return Some(false);
            }
            let (Some(a), Some(b)) = (of(tk, "seagrass", &[("sea_grass_type", V::S("double_bot"))]), of(tk, "seagrass", &[("sea_grass_type", V::S("double_top"))])) else { return Some(false) };
            wet_set(tk, p, a);
            wet_set(tk, up, b);
            true
        }
        "sea_pickle" => pickles(tk, p, rid),
        _ if seabed(n) && source_water(tk, add(p, [0, 1, 0])) => seabed_bloom(tk, p),
        _ => return None,
    })
}

/// 骨粉で海草が生える水底
fn seabed(n: &str) -> bool {
    matches!(n, "dirt" | "coarse_dirt" | "sand" | "red_sand" | "gravel" | "clay")
}

/// 水底に骨粉: 海草（7 割 5 分）と生きたサンゴ・うちわサンゴ（BDS 1.26.70.3 12/22・土 18 回: 1 回に平均 8.6 本。
/// 真上 0.83・隣の 1 周 6.8・2 マス目 0.94。155 本のうちサンゴ 35）。1 マスずれを 16 回・2 マスまでを 3 回でこの分布になる
fn seabed_bloom(tk: &mut Tk, p: [i32; 3]) -> bool {
    let up = add(p, [0, 1, 0]);
    for i in 0..19 {
        let mut q = up;
        for _ in 0..if i < 16 { 1 } else { 2 } {
            q = add(q, [tk.rand(3) as i32 - 1, 0, tk.rand(3) as i32 - 1]);
        }
        // もう生えた海草に当たると 1/5 で背が伸びる（BDS: 4 回で 28 か所のうち 6 か所が 2 マス）
        let here = tk.get(q);
        if name(tk, here) == "seagrass" {
            if tk.rand(5) == 0 {
                bone_meal(tk, q, here);
            }
            continue;
        }
        let b = tk.get(add(q, [0, -1, 0]));
        if !source_water(tk, q) || b == UNLOADED || tk.info(b).diffuse < 15 {
            continue;
        }
        if tk.rand(4) != 0 {
            if let Some(r) = of(tk, "seagrass", &[("sea_grass_type", V::S("default"))]) {
                wet_set(tk, q, r);
            }
        } else {
            let kind = ["tube", "brain", "bubble", "fire", "horn"][tk.rand(5) as usize];
            let fan = if tk.rand(2) == 0 { "_coral" } else { "_coral_fan" };
            if let Some(r) = of(tk, &format!("{kind}{fan}"), &[]) {
                wet_set(tk, q, r);
            }
        }
    }
    true
}

/// 水源だけのマスか
fn source_water(tk: &mut Tk, p: [i32; 3]) -> bool {
    let r = tk.get(p);
    r != UNLOADED && tk.k.liq(r).is_some_and(|(t, d, f, _)| t == Liq::Water && d == 8 && !f)
}

/// 水の中に植える（2 層目に水源を残す）
fn wet_set(tk: &mut Tk, p: [i32; 3], r: u32) {
    let water = tk.k.liquid_rid(Liq::Water, 8, false, true);
    tk.set(p, r);
    tk.set_l(p, 1, water);
}

/// シーピクル: 生きたサンゴブロックの上の、生きた物だけ。自分は 4 本になり、まわりのひし形の範囲に 1/6 で増える（Java の SeaPickleBlock）
fn pickles(tk: &mut Tk, p: [i32; 3], rid: u32) -> bool {
    let coral = |tk: &mut Tk, q: [i32; 3]| {
        let r = tk.get(q);
        let n = name(tk, r);
        n.ends_with("_coral_block") && !n.starts_with("dead_")
    };
    if gi(tk, rid, "dead_bit") == 1 || !coral(tk, add(p, [0, -1, 0])) {
        return false;
    }
    for dx in -2..=2i32 {
        let w = 2 - dx.abs();
        for dz in -w..=w {
            for dy in -1..=0 {
                let q = add(p, [dx, dy, dz]);
                if q != p && tk.rand(6) == 0 && source_water(tk, q) && coral(tk, add(q, [0, -1, 0])) {
                    let c = tk.rand(4) as i32;
                    if let Some(r) = of(tk, "sea_pickle", &[("cluster_count", V::I(c)), ("dead_bit", V::B(false))]) {
                        wet_set(tk, q, r);
                    }
                }
            }
        }
    }
    tk.set(p, state::set(&tk.sh.blocks, rid, &[("cluster_count", V::I(3))]));
    true
}

/// ヒカリゴケの面の印（multi_face_direction_bits: 下 1・上 2・南 4・西 8・北 16・東 32）。12/22 の BDS の結果の向きから
const LICHEN: [([i32; 3], i32); 6] = [([0, -1, 0], 1), ([0, 1, 0], 2), ([0, 0, 1], 4), ([-1, 0, 0], 8), ([0, 0, -1], 16), ([1, 0, 0], 32)];

/// ヒカリゴケ: 1 つの面から、同じマスの別の面・同じ平面の隣・角の向こうの順で 1 面だけ広がる（Java の MultifaceSpreader）
fn lichen_spread(tk: &mut Tk, p: [i32; 3], rid: u32) -> bool {
    let bits = gi(tk, rid, "multi_face_direction_bits");
    let mut pairs = vec![];
    for (fd, fb) in LICHEN {
        for (sd, sb) in LICHEN {
            let same_axis = (0..3).all(|i| (fd[i] != 0) == (sd[i] != 0));
            if bits & fb != 0 && bits & sb == 0 && !same_axis {
                pairs.push((fd, fb, sd, sb));
            }
        }
    }
    while !pairs.is_empty() {
        let i = tk.rand(pairs.len() as u32) as usize;
        let (fd, fb, sd, sb) = pairs.swap_remove(i);
        let opp = LICHEN.iter().find(|(d, _)| *d == [-sd[0], -sd[1], -sd[2]]).map(|(_, b)| *b).unwrap_or(0);
        let beside = add(p, sd);
        for (q, d, b) in [(p, sd, sb), (beside, fd, fb), (add(beside, fd), [-sd[0], -sd[1], -sd[2]], opp)] {
            let r = tk.get(q);
            let has = name(tk, r) == "glow_lichen";
            let wet = source_water(tk, q);
            if r == UNLOADED || !(has || wet || r == tk.air()) {
                continue;
            }
            let have = if has { gi(tk, r, "multi_face_direction_bits") } else { 0 };
            let s = tk.get(add(q, d));
            let face = FACES.iter().position(|f| *f == [-d[0], -d[1], -d[2]]).unwrap_or(0);
            let solid = s != UNLOADED && s != tk.air() && tk.sh.tables.blocks.get(&s).map(|x| x.solid[face]).unwrap_or(true);
            if have & b != 0 || !solid {
                continue;
            }
            if let Some(to) = of(tk, "glow_lichen", &[("multi_face_direction_bits", V::I(have | b))]) {
                if wet { wet_set(tk, q, to) } else { tk.set(q, to); }
                return true;
            }
        }
    }
    false
}

// ---- きしむ心臓 ----

/// 軸の向きの両側がペールオークの原木なら、昼は dormant・夜は awake、そうでなければ uprooted
/// （BDS 1.26.70.3 12/22・bp/Ticknt2day/nig。時刻は minecraft.wiki「Creaking Heart」の 12600〜23400）
pub fn heart(tk: &mut Tk, p: [i32; 3], rid: u32) {
    let axis = state::get_s(&tk.sh.blocks, rid, "pillar_axis").unwrap_or("y").to_string();
    let d = match axis.as_str() {
        "x" => [1, 0, 0],
        "z" => [0, 0, 1],
        _ => [0, 1, 0],
    };
    let ok = [d, [-d[0], -d[1], -d[2]]].iter().all(|&d| {
        let r = tk.get(add(p, d));
        matches!(name(tk, r), "pale_oak_log" | "stripped_pale_oak_log" | "pale_oak_wood" | "stripped_pale_oak_wood") && state::get_s(&tk.sh.blocks, r, "pillar_axis") == Some(axis.as_str())
    });
    let want = if !ok {
        "uprooted"
    } else if (12600..23401).contains(&tod(tk)) {
        "awake"
    } else {
        "dormant"
    };
    if state::get_s(&tk.sh.blocks, rid, "creaking_heart_state") != Some(want) {
        tk.set(p, state::set(&tk.sh.blocks, rid, &[("creaking_heart_state", V::S(want))]));
    }
}
