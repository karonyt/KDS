//! 育つもの（dragonfly の crop.go・wheat_seeds.go・melon_seeds.go・sugar_cane.go・cactus.go・bamboo.go・kelp.go・
//! nether_wart.go・cocoa_bean.go・sapling.go が手本）と骨粉。
//! 明るさは light.rs の近似。暗くても作物は壊さない（近似のずれで畑を壊さないため。育たないだけ）。

use super::kind::{Liq, Tree, K};
use super::light;
use super::{add, Tk, HORIZ, UNLOADED};
use crate::game::blocks::state::{self, V};
use crate::game::items::Stack;

fn gi(tk: &Tk, rid: u32, k: &str) -> i32 {
    state::get_i(&tk.sh.blocks, rid, k).unwrap_or(0)
}
fn set_i(tk: &Tk, rid: u32, k: &str, v: i32) -> u32 {
    state::set(&tk.sh.blocks, rid, &[(k, V::I(v))])
}
fn name<'a>(tk: &Tk<'a>, rid: u32) -> &'a str {
    state::short(&tk.sh.blocks, rid)
}
fn of(tk: &Tk, n: &str, ch: &[(&str, V)]) -> Option<u32> {
    state::of(&tk.sh.blocks, &format!("minecraft:{n}"), ch)
}

/// 草や苗木が根づく土（dragonfly の Soil）
pub fn soil(n: &str) -> bool {
    matches!(
        n,
        "grass_block" | "dirt" | "coarse_dirt" | "podzol" | "mycelium" | "rooted_dirt" | "dirt_with_roots" | "moss_block" | "pale_moss_block" | "farmland" | "mud" | "muddy_mangrove_roots"
    )
}

// ---- 作物 ----

/// 育つ確率（dragonfly の CalculateGrowthChance）
fn growth_chance(tk: &mut Tk, p: [i32; 3], rid: u32) -> f32 {
    let me = name(tk, rid);
    let under = add(p, [0, -1, 0]);
    let mut points = 0.0f32;
    for x in -1..=1 {
        for z in -1..=1 {
            let b = tk.get(add(under, [x, 0, z]));
            if name(tk, b) == "farmland" {
                let mut fp = if gi(tk, b, "moisturized_amount") > 0 { 4.0 } else { 2.0 };
                if x != 0 || z != 0 {
                    fp = (fp - 1.0) / 4.0;
                }
                points += fp;
            }
        }
    }
    let same = |tk: &mut Tk, d: [i32; 3]| {
        let r = tk.get(add(p, d));
        name(tk, r) == me
    };
    let ns = same(tk, [0, 0, -1]) || same(tk, [0, 0, 1]);
    let we = same(tk, [-1, 0, 0]) || same(tk, [1, 0, 0]);
    if ns && we {
        points /= 2.0;
    } else if same(tk, [-1, 0, -1]) || same(tk, [1, 0, -1]) || same(tk, [-1, 0, 1]) || same(tk, [1, 0, 1]) {
        points /= 2.0;
    }
    if points <= 0.0 {
        return 0.0;
    }
    // 25/点 は切り捨てる（minecraft.wiki「Tutorial:Crop farming」Growth rate: 1/(floor(25/speedLevel)+1)。
    // BDS 1.26.70.3 で実測（12/20・/srv/bulk/work/crop-alt）: 1 回のランダム tick で育つ割合は、湿った畑の真ん中で
    // 小麦だけ 0.169（=1/6）・小麦とニンジンを 1 列ずつ交互 0.345（=1/3。切り捨てないと 1/3.5=0.286）。違う作物は「同じ」に数えない）
    1.0 / ((25.0 / points).floor() + 1.0)
}

/// 育つのは明るさ 9 から（minecraft.wiki「Wheat Seeds」「Carrot」「Potato」「Beetroot Seeds」: 統合版は内部の明るさ 9 で育つ。
/// BDS 1.26.70.3 で実測 12/20・/srv/bulk/work/rtick gen-light.py: 閉じた筒の小麦は明るさ 9 で育ち、8 では 30 秒（速さ 50）で 1 段も育たない）
const CROP_LIGHT: u8 = 9;

/// ビートルートも小麦などと同じ速さ（BDS 1.26.70.3 12/22・bp/Ticka1: randomtickspeed 100・200 tick の平均の段が
/// ビートルート 1.69・ニンジン 1.73。Java の「1/3 で休む」は統合版に無い）
pub fn crop_random(tk: &mut Tk, p: [i32; 3], rid: u32) {
    let g = gi(tk, rid, "growth");
    if g >= 7 {
        return;
    }
    // 明るさは、育つ番に当たったときだけ見る（夜の野外では周りの明かりを探すので重い。結果は同じ）
    let c = growth_chance(tk, p, rid);
    if tk.f() <= c && light::now(tk, p) >= CROP_LIGHT {
        crop_set(tk, p, rid, g + 1);
    }
}

/// 作物を段 g にする。トーチフラワーは段 7 にはならず、花（torchflower）になる
/// （BDS 1.26.70.3 12/22: 育ちきった物は全部 torchflower で、torchflower_crop の 7 は 1 つも無かった。前は 7 のままで花が咲かなかった）
fn crop_set(tk: &mut Tk, p: [i32; 3], rid: u32, g: i32) -> bool {
    if g >= 7 && name(tk, rid) == "torchflower_crop" {
        if let Some(f) = of(tk, "torchflower", &[]) {
            return tk.set(p, f);
        }
    }
    tk.set(p, set_i(tk, rid, "growth", g))
}

pub fn stem_random(tk: &mut Tk, p: [i32; 3], rid: u32, melon: bool) {
    let c = growth_chance(tk, p, rid);
    // 茎も明るさ 9 から（minecraft.wiki「Melon Seeds」「Pumpkin Seeds」: 統合版は内部の明るさ 9）
    if tk.f() > c || light::now(tk, p) < CROP_LIGHT {
        return;
    }
    let g = gi(tk, rid, "growth");
    if g < 7 {
        tk.set(p, set_i(tk, rid, "growth", g + 1));
        return;
    }
    let fruit = if melon { "melon_block" } else { "pumpkin" };
    for d in HORIZ {
        let r = tk.get(add(p, d));
        if name(tk, r) == fruit {
            return;
        }
    }
    // 北・南・西・東（面の番号 2〜5）から 1 つ
    let k = tk.rand(4) as usize;
    let to = add(p, HORIZ[k]);
    if tk.get(to) != tk.air() {
        return;
    }
    let below = tk.get(add(to, [0, -1, 0]));
    if !matches!(name(tk, below), "farmland" | "dirt" | "grass_block") {
        return;
    }
    let Some(f) = of(tk, fruit, &[]) else { return };
    tk.set(p, set_i(tk, rid, "facing_direction", 2 + k as i32));
    tk.set(to, f);
}

/// 茎の向いている実が無くなったら下向きに戻す
pub fn stem_neighbour(tk: &mut Tk, p: [i32; 3], rid: u32, melon: bool) {
    let f = gi(tk, rid, "facing_direction");
    if !(2..=5).contains(&f) {
        return;
    }
    let fruit = if melon { "melon_block" } else { "pumpkin" };
    let r = tk.get(add(p, HORIZ[(f - 2) as usize]));
    if name(tk, r) != fruit {
        tk.set(p, set_i(tk, rid, "facing_direction", 0));
    }
}

/// ピッチャーの作物: 段は 0〜4、3 から 2 マスになる（上がふさがっていれば 3 へ進まない）
fn pitcher_grow(tk: &mut Tk, p: [i32; 3], rid: u32, n: i32) -> bool {
    let g = gi(tk, rid, "growth");
    if g >= 4 || gi(tk, rid, "upper_block_bit") == 1 {
        return false;
    }
    let n = (g + n).min(4);
    let up = add(p, [0, 1, 0]);
    let ur = tk.get(up);
    if n >= 3 && ur != tk.air() && name(tk, ur) != "pitcher_crop" {
        return false;
    }
    tk.set(p, set_i(tk, rid, "growth", n));
    if n >= 3 {
        if let Some(u) = of(tk, "pitcher_crop", &[("growth", V::I(n)), ("upper_block_bit", V::B(true))]) {
            tk.set(up, u);
        }
    }
    true
}

pub fn pitcher_random(tk: &mut Tk, p: [i32; 3], rid: u32) {
    let c = growth_chance(tk, p, rid);
    if tk.f() <= c && light::now(tk, p) >= CROP_LIGHT {
        pitcher_grow(tk, p, rid, 1);
    }
}

// ---- サトウキビ・サボテン ----

fn cane_ok(tk: &mut Tk, p: [i32; 3]) -> bool {
    let mut q = p;
    loop {
        let below = add(q, [0, -1, 0]);
        let b = tk.get(below);
        if name(tk, b) == "reeds" {
            q = below;
            continue;
        }
        if !(soil(name(tk, b)) || matches!(name(tk, b), "sand" | "red_sand" | "suspicious_sand")) {
            return false;
        }
        // 横に水（第 2 層の水も）・海草・昆布・薄氷（src/game/blocks/place.rs の can_stay と同じ。BDS 1.26.70.3 で置ける物）
        return HORIZ.iter().any(|&d| {
            let q = add(below, d);
            let r = tk.get(q);
            matches!(name(tk, r), "seagrass" | "kelp" | "bubble_column" | "frosted_ice")
                || tk.liquid(q).is_some_and(|(r, _)| matches!(tk.info(r).k, K::Liquid { t: Liq::Water, .. }))
        });
    }
}

/// 下に同じものが何段あるか（自分を含む）
fn height_below(tk: &mut Tk, p: [i32; 3], n: &str) -> i32 {
    let mut h = 1;
    while h < 32 {
        let r = tk.get(add(p, [0, -h, 0]));
        if name(tk, r) != n {
            break;
        }
        h += 1;
    }
    h
}

/// サトウキビ・サボテン: 年齢 15 で上に 1 段（高さ 3 まで。バニラと同じ）
fn tall_random(tk: &mut Tk, p: [i32; 3], rid: u32, n: &str) {
    let up = add(p, [0, 1, 0]);
    if tk.get(up) != tk.air() {
        return;
    }
    let h = height_below(tk, p, n);
    if h >= 3 && n != "cactus" {
        return;
    }
    let age = gi(tk, rid, "age");
    if age == 8 && n == "cactus" {
        // サボテンの花: 段の途中で 1 度だけ、3 段なら 25%・低ければ 10%（minecraft.wiki「Cactus Flower」。
        // BDS 1.26.70.3 12/22: 3 段の 16 本のうち 5 本に咲き、そのあとは増えなかった）
        if HORIZ.iter().all(|&d| tk.get(add(up, d)) == tk.air()) && tk.f() <= if h >= 3 { 0.25 } else { 0.1 } {
            if let Some(f) = of(tk, "cactus_flower", &[]) {
                tk.set(up, f);
            }
        }
    }
    if age < 15 {
        tk.set(p, set_i(tk, rid, "age", age + 1));
        return;
    }
    if h >= 3 {
        return;
    }
    tk.set(p, set_i(tk, rid, "age", 0));
    if let Some(r) = of(tk, n, &[]) {
        tk.set(up, r);
    }
}

pub fn cane_random(tk: &mut Tk, p: [i32; 3], rid: u32) {
    if !cane_ok(tk, p) {
        tk.break_block(p, true);
        return;
    }
    tall_random(tk, p, rid, "reeds");
}

/// サボテンの横にあってもよい物（BDS 1.26.70.3 で全ブロックを横に置いて、サボテンが残った物。12/22・bp/Tickfa・板ガラスは Tickph。
/// 前は空気だけで、たいまつ・レール・レッドストーンの線・草などを横に置いても壊れていた）。
/// 12/23 に水の混ざらない床で測り直した（bp/KaroSmB）: ボタン（支えのある物 32 個とも）・板ガラス・サンゴの草と扇は壊す。
/// 前の記録は支えの無いボタンが先に消えた場面と、板ガラスを置く前に終わった場面だった。カーペット・苔のカーペット・きのこ・色つきのたいまつは壊さない
pub fn cactus_beside(n: &str) -> bool {
    n.ends_with("_carpet")
        || n.ends_with("_sapling")
        || n.ends_with("_tulip")
        || n.ends_with("_head")
        || n.ends_with("_skull")
        || n.ends_with("rail")
        || n.ends_with("torch")
        || n.ends_with("_repeater")
        || n.ends_with("_comparator")
        || n.starts_with("colored_torch_")
        || (n.ends_with("candle") && !n.contains("cake"))
        || n.starts_with("cave_vines")
        || matches!(
            n,
            "allium" | "azure_bluet" | "beetroot" | "big_dripleaf" | "blue_orchid" | "brown_mushroom" | "bubble_column" | "bush" | "cactus_flower" | "carrots" | "closed_eyeblossom" | "cocoa" | "cornflower" | "crimson_fungus"
                | "crimson_roots" | "dandelion" | "deadbush" | "end_rod" | "fern" | "fire" | "firefly_bush" | "flower_pot" | "flowing_water" | "frame" | "frog_spawn" | "glow_frame" | "glow_lichen"
                | "golden_dandelion" | "hanging_roots" | "kelp" | "ladder" | "large_fern" | "leaf_litter" | "lever" | "lilac" | "lily_of_the_valley" | "mangrove_propagule" | "melon_stem"
                | "nether_sprouts" | "nether_wart" | "open_eyeblossom" | "oxeye_daisy" | "pale_hanging_moss" | "peony" | "pink_petals" | "pitcher_crop" | "pitcher_plant" | "poppy" | "potatoes" | "powder_snow"
                | "pumpkin_stem" | "red_mushroom" | "red_shrub" | "redstone_wire" | "reeds" | "resin_clump" | "rose_bush" | "scaffolding" | "sculk_vein" | "sea_pickle" | "seagrass" | "short_dry_grass" | "short_grass"
                | "small_dripleaf_block" | "snow_layer" | "soul_fire" | "spore_blossom" | "sunflower" | "sweet_berry_bush" | "tall_dry_grass" | "tall_grass" | "torchflower" | "torchflower_crop"
                | "trip_wire" | "tripwire_hook" | "twisting_vines" | "vine" | "wall_banner" | "warped_fungus" | "warped_roots" | "water" | "web" | "weeping_vines" | "wheat" | "wildflowers" | "wither_rose"
        )
}

fn cactus_ok(tk: &mut Tk, p: [i32; 3]) -> bool {
    for d in HORIZ {
        let r = tk.get(add(p, d));
        if r != tk.air() && r != UNLOADED && !cactus_beside(name(tk, r)) {
            // 支えの無いボタン・壁のサンゴは、サボテンを壊さずに自分だけ落ちる（BDS 1.26.70.3 12/23・bp/KaroSmA・KaroSmB で 8 割。残りは順番しだい）
            let n = name(tk, r);
            let falls = (n.ends_with("_button") || n.ends_with("coral_wall_fan") && !n.starts_with("dead_"))
                && crate::game::blocks::place::Ctx::new(tk.sh).is_some_and(|c| !crate::game::blocks::place::can_stay(&c, add(p, d), r));
            if !falls {
                return false;
            }
        }
    }
    let b = tk.get(add(p, [0, -1, 0]));
    matches!(name(tk, b), "cactus" | "sand" | "red_sand" | "suspicious_sand")
}

pub fn cactus_random(tk: &mut Tk, p: [i32; 3], rid: u32) {
    tall_random(tk, p, rid, "cactus");
}

pub fn cactus_neighbour(tk: &mut Tk, p: [i32; 3]) {
    if !cactus_ok(tk, p) {
        tk.break_block(p, true);
    }
}

// ---- 竹 ----

fn bamboo_max_height(p: [i32; 3]) -> i32 {
    let mut seed = 3129871u32.wrapping_mul(p[0] as u32) ^ 116129781u32.wrapping_mul(p[2] as u32);
    seed = seed.wrapping_mul(42317861u32.wrapping_mul(seed).wrapping_add(11));
    12 + ((seed >> 24) % 5) as i32
}

fn bamboo(tk: &Tk, thick: bool, leaves: &str) -> Option<u32> {
    of(tk, "bamboo", &[("bamboo_stalk_thickness", V::S(if thick { "thick" } else { "thin" })), ("bamboo_leaf_size", V::S(leaves)), ("age_bit", V::B(false))])
}

/// 竹を上へ伸ばす（dragonfly の Bamboo.grow と growthLayout）
fn bamboo_grow(tk: &mut Tk, top: [i32; 3], amount: i32, max: i32) -> bool {
    let up = add(top, [0, 1, 0]);
    let ur = tk.get(up);
    if !(ur == tk.air() || tk.info(ur).replaceable) {
        return false;
    }
    let mut height = 1;
    loop {
        let r = tk.get(add(top, [0, -height, 0]));
        if name(tk, r) != "bamboo" {
            break;
        }
        height += 1;
        if height >= max {
            return false;
        }
    }
    let cur = tk.get(top);
    let thick_now = state::get_s(&tk.sh.blocks, cur, "bamboo_stalk_thickness") == Some("thick");
    let nh = height + amount;
    let thick = thick_now || nh >= 4;
    let layout: Vec<&str> = match nh {
        2 => vec!["small_leaves"],
        3 => vec!["small_leaves", "small_leaves"],
        4 => vec!["large_leaves", "small_leaves", "no_leaves", "no_leaves"],
        n if n > 4 => {
            let mut v = vec!["large_leaves", "large_leaves", "small_leaves"];
            for _ in 0..amount.min(n - 3) {
                v.push("no_leaves");
            }
            v
        }
        _ => vec![],
    };
    for (i, leaves) in layout.iter().enumerate() {
        if let Some(r) = bamboo(tk, thick, leaves) {
            tk.set(add(top, [0, amount - i as i32, 0]), r);
        }
    }
    true
}

pub fn bamboo_random(tk: &mut Tk, p: [i32; 3], _rid: u32) {
    // 1/4（BDS 1.26.70.3 12/22: 1 回のランダム tick で 0.24・0.24。Java の 1/3 より遅い）
    if tk.rand(4) != 0 || light::now(tk, p) < 9 {
        return;
    }
    let up = tk.get(add(p, [0, 1, 0]));
    if name(tk, up) == "bamboo" {
        return; // てっぺんだけ伸びる
    }
    bamboo_grow(tk, p, 1, bamboo_max_height(p));
}

fn bamboo_sapling_grow(tk: &mut Tk, p: [i32; 3]) -> bool {
    let up = add(p, [0, 1, 0]);
    let ur = tk.get(up);
    if !(ur == tk.air() || tk.info(ur).replaceable) {
        return false;
    }
    let (Some(a), Some(b)) = (bamboo(tk, false, "no_leaves"), bamboo(tk, false, "small_leaves")) else { return false };
    tk.set(p, a);
    tk.set(up, b);
    true
}

pub fn bamboo_sapling_random(tk: &mut Tk, p: [i32; 3], _rid: u32) {
    // 1/6（BDS 1.26.70.3 12/22: 芽 25 本のうち育った数が 1.8 回で 1/9・6.1 回で 6/9・12.2 回で 14/16）
    if tk.rand(6) == 0 && light::now(tk, p) >= 9 {
        bamboo_sapling_grow(tk, p);
    }
}

pub fn bamboo_neighbour(tk: &mut Tk, p: [i32; 3]) {
    let b = tk.get(add(p, [0, -1, 0]));
    let n = name(tk, b);
    let mr = tk.get(p);
    let me = name(tk, mr);
    if me == "bamboo" && matches!(n, "bamboo" | "bamboo_sapling") {
        return;
    }
    if soil(n) || matches!(n, "sand" | "red_sand" | "gravel" | "suspicious_sand" | "suspicious_gravel") {
        return;
    }
    tk.break_block(p, true);
}

// ---- 昆布 ----

/// 芽生えたアメジストの芽の次の段（小→中→大→結晶。結晶は育たない）
fn bud_next(n: &str) -> Option<&'static str> {
    Some(match n {
        "small_amethyst_bud" => "medium_amethyst_bud",
        "medium_amethyst_bud" => "large_amethyst_bud",
        "large_amethyst_bud" => "amethyst_cluster",
        _ => return None,
    })
}

/// 芽の向き（block_face）と、芽生えたアメジストから見たその面の向き。並びは FACE_NAMES と同じ
const BUD_DIRS: [[i32; 3]; 6] = [[0, -1, 0], [0, 1, 0], [0, 0, -1], [0, 0, 1], [-1, 0, 0], [1, 0, 0]];

/// 芽生えたアメジストのランダム tick（minecraft.wiki「Budding Amethyst」: ランダム tick ごとに 1/5 で 6 面から 1 つ選ぶ。
/// そこが空気か水源なら小さな芽（水源なら水を含む）、その面に付いた同じ向きの芽なら次の段へ。
/// 芽の block_face は、芽生えたアメジストから芽へ向かう向き（上に付けば up）。
/// 前は芽生えたアメジストがランダム tick を受けておらず、芽が生えも育ちもしなかった（12/21 かろん報告）
pub fn budding_random(tk: &mut Tk, p: [i32; 3], _rid: u32) {
    if tk.rand(5) != 0 {
        return;
    }
    let d = tk.rand(6) as usize;
    let face = crate::game::blocks::place::FACE_NAMES[d];
    let q = add(p, BUD_DIRS[d]);
    let (a, _) = tk.layers(q);
    if a == UNLOADED {
        return;
    }
    let water = matches!(tk.k.liq(a), Some((Liq::Water, 8, false, _)));
    if a == tk.air() || water {
        let Some(b) = of(tk, "small_amethyst_bud", &[("minecraft:block_face", V::S(face))]) else { return };
        if tk.set(q, b) && water {
            let w = tk.k.liquid_rid(Liq::Water, 8, false, true);
            tk.set_l(q, 1, w);
        }
        return;
    }
    let Some(n) = bud_next(name(tk, a)) else { return };
    if state::get_s(&tk.sh.blocks, a, "minecraft:block_face") != Some(face) {
        return;
    }
    if let Some(b) = of(tk, n, &[("minecraft:block_face", V::S(face))]) {
        // 水を含んだ芽は 2 層目の水がそのまま残る
        tk.set(q, b);
    }
}

pub fn kelp_random(tk: &mut Tk, p: [i32; 3], rid: u32) {
    let age = gi(tk, rid, "kelp_age");
    if tk.rand(100) >= 15 || age >= 25 {
        return;
    }
    let up = add(p, [0, 1, 0]);
    let Some((wr, _)) = tk.liquid(up) else { return };
    if !matches!(tk.info(wr).k, K::Liquid { t: Liq::Water, .. }) {
        return;
    }
    let a = tk.get(up);
    if a != tk.air() && tk.k.liq(a).is_none() {
        return;
    }
    let Some(k) = of(tk, "kelp", &[("kelp_age", V::I(age + 1))]) else { return };
    // 2 層目の水源は、置いたときの処理（mod.rs の changed: 昆布・海草）が入れる（無いとクライアントが水の外として描く。12/21）
    tk.set(up, k);
}

pub fn kelp_neighbour(tk: &mut Tk, p: [i32; 3], changed: [i32; 3], _rid: u32) {
    if tk.liquid(p).is_none() {
        tk.break_block(p, true);
        return;
    }
    // 自分が変わっただけ（置いた・2 層目の水が入った）では土台を見ない。ソウルサンド・マグマの上にスクリプトや setblock で置いた昆布は、
    // 隣のどれかが変わるまで残る（BDS 1.26.70.3 12/23・bp/KaroSmA。人の手では place.rs が置かせない）
    if changed == p {
        return;
    }
    let below = add(p, [0, -1, 0]);
    let b = tk.get(below);
    // ソウルサンド・マグマの上では生えていられない（BDS 1.26.70.3 12/22・bp/Tickbb: 昆布の下をどちらかに変えると下から順に折れた）
    if matches!(name(tk, b), "soul_sand" | "magma") || name(tk, b) != "kelp" && !(b != tk.air() && b != UNLOADED && tk.sh.tables.blocks.get(&b).map(|x| x.solid[1]).unwrap_or(true)) {
        tk.break_block(p, true);
    }
}

// ---- ネザーウォート・ココア・スイートベリー ----

pub fn wart_random(tk: &mut Tk, p: [i32; 3], rid: u32) {
    let age = gi(tk, rid, "age");
    if age < 3 && tk.f() < 0.1 {
        tk.set(p, set_i(tk, rid, "age", age + 1));
    }
}

/// ココアの向き（"direction" 0 南・1 西・2 北・3 東。dragonfly の horizontalDirection の逆）にある原木
fn cocoa_log(tk: &Tk, rid: u32, p: [i32; 3]) -> [i32; 3] {
    let d = match gi(tk, rid, "direction") {
        0 => [0, 0, 1],
        1 => [-1, 0, 0],
        2 => [0, 0, -1],
        _ => [1, 0, 0],
    };
    add(p, d)
}

pub fn cocoa_random(tk: &mut Tk, p: [i32; 3], rid: u32) {
    let age = gi(tk, rid, "age");
    if age < 2 && tk.rand(5) == 0 {
        tk.set(p, set_i(tk, rid, "age", age + 1));
    }
}

pub fn cocoa_neighbour(tk: &mut Tk, p: [i32; 3], rid: u32) {
    let l = cocoa_log(tk, rid, p);
    let r = tk.get(l);
    if !matches!(name(tk, r), "jungle_log" | "jungle_wood" | "stripped_jungle_log" | "stripped_jungle_wood") {
        tk.break_block(p, true);
    }
}

/// スイートベリー: 0 苗・1 茂み・2 実が少し・3 実がいっぱい（4 以降は使わない）。明るさ 9 以上で 1/5。
pub fn berry_random(tk: &mut Tk, p: [i32; 3], rid: u32) {
    let g = gi(tk, rid, "growth");
    if g < 3 && tk.rand(5) == 0 && light::light_side(tk, p) >= 9 {
        tk.set(p, set_i(tk, rid, "growth", g + 1));
    }
}

pub fn berry_neighbour(tk: &mut Tk, p: [i32; 3]) {
    let b = tk.get(add(p, [0, -1, 0]));
    if !soil(name(tk, b)) {
        tk.break_block(p, true);
    }
}

// ---- 洞窟のツタ・垂れるツタ・ねじれツタ ----
//
// BDS 1.26.70.3（12/9 夜。tools/use-cmp の cases4・cases5）:
// - 置いたとき（setblock でも）age は 0〜25 の乱数になる。先のブロックだけが伸びる（先が空気のとき）。
// - 骨粉: 先へ 1 つ伸びる（age + 1）。洞窟のツタは、当てたブロックに実が付く（cave_vines_head_with_berries。
//   実の付いている所に骨粉を当てると、摘むほうになる＝blocks/touch.rs）。LevelEvent 2005（位置は当てたブロックの角）。
// - 伸びる確率（1 回の random tick で 10%）・実の付く確率（11%）・実の付いた先が伸びると胴になるのは Java 26.4 と同じにした（BDS では未確認）。

pub fn tendril_key(n: &str) -> &'static str {
    match n {
        "weeping_vines" => "weeping_vines_age",
        "twisting_vines" => "twisting_vines_age",
        _ => "growing_plant_age",
    }
}

fn same_tendril(a: &str, b: &str) -> bool {
    a == b || (a.starts_with("cave_vines") && b.starts_with("cave_vines"))
}

/// 先（その列のいちばん端）を探す
fn tendril_tip(tk: &mut Tk, mut p: [i32; 3], n: &str, up: bool) -> [i32; 3] {
    let d = [0, if up { 1 } else { -1 }, 0];
    for _ in 0..64 {
        let q = add(p, d);
        let r = tk.get(q);
        if !same_tendril(name(tk, r), n) {
            break;
        }
        p = q;
    }
    p
}

/// 先へ 1 つ伸ばす（先が空気のとき）。伸びたら true
fn tendril_extend(tk: &mut Tk, p: [i32; 3], rid: u32, up: bool, berries: bool) -> bool {
    let n = name(tk, rid).to_string();
    let next = add(p, [0, if up { 1 } else { -1 }, 0]);
    if tk.get(next) != tk.air() {
        return false;
    }
    let key = tendril_key(&n);
    let age = gi(tk, rid, key);
    let cave = n.starts_with("cave_vines");
    let nn = if !cave {
        n.as_str()
    } else if berries && tk.f() < 0.11 {
        "cave_vines_head_with_berries"
    } else {
        "cave_vines"
    };
    let Some(r) = of(tk, nn, &[(key, V::I((age + 1).min(25)))]) else { return false };
    if !tk.set(next, r) {
        return false;
    }
    if berries && n == "cave_vines_head_with_berries" {
        if let Some(b) = of(tk, "cave_vines_body_with_berries", &[(key, V::I(age))]) {
            tk.set(p, b);
        }
    }
    true
}

/// 1 回のランダム tick で伸びる割合。ネザーのツタは 1/6（BDS 1.26.70.3 12/22: ねじれツタ 0.174・垂れるツタ 0.167。前は 0.1）、洞窟のツタは 0.1
fn tendril_rate(n: &str) -> f32 {
    if n.starts_with("cave_vines") { 0.1 } else { 1.0 / 6.0 }
}

pub fn tendril_random(tk: &mut Tk, p: [i32; 3], rid: u32, up: bool) {
    if gi(tk, rid, tendril_key(name(tk, rid))) >= 25 || tk.f() >= tendril_rate(name(tk, rid)) {
        return;
    }
    tendril_extend(tk, p, rid, up, true);
}

/// 支え（下がるツタは上・ねじれツタは下）が、同じツタか固い面でなければ壊れる
pub fn tendril_neighbour(tk: &mut Tk, p: [i32; 3], rid: u32, up: bool) {
    let n = name(tk, rid).to_string();
    let s = tk.get(add(p, [0, if up { -1 } else { 1 }, 0]));
    if s == UNLOADED {
        return;
    }
    let solid = s != tk.air() && tk.sh.tables.blocks.get(&s).map(|x| x.solid[if up { 1 } else { 0 }]).unwrap_or(true);
    if same_tendril(name(tk, s), &n) || solid {
        return;
    }
    tk.break_block(p, false);
    // 落とし物: 洞窟のツタは実だけ・ネザーのツタは 33%（Java の loot table）
    let drop = if n.starts_with("cave_vines") {
        n.ends_with("with_berries").then_some("minecraft:glow_berries")
    } else if tk.f() < 0.33 {
        Some(if up { "minecraft:twisting_vines" } else { "minecraft:weeping_vines" })
    } else {
        None
    };
    if let Some(info) = drop.and_then(|d| tk.sh.tables.by_name(d)) {
        let st = Stack { id: info.id, meta: 0, count: 1, block_rid: tk.sh.tables.item_block(drop.unwrap(), 0), nbt: None, stack_id: 0 };
        tk.drop_item(p, st);
    }
}

// ---- 苗木と木 ----

pub fn sapling_random(tk: &mut Tk, p: [i32; 3], rid: u32, t: Tree) {
    // 今の明るさ 9 から（BDS 1.26.70.3 12/22: 夜の野外と、真上を石でふさいだ苗木は育たなかった。前は上の石のマスを空の光 15 と読んで育っていた）
    if light::now(tk, p) >= 9 && tk.rand(7) == 0 {
        sapling_grow(tk, p, rid, t);
    }
}

/// 苗木を 1 段進める（age_bit が立っていなければ立て、立っていれば木にする）
fn sapling_grow(tk: &mut Tk, p: [i32; 3], rid: u32, t: Tree) -> bool {
    if gi(tk, rid, "age_bit") == 0 {
        tk.set(p, state::set(&tk.sh.blocks, rid, &[("age_bit", V::B(true))]));
        return true;
    }
    grow_tree(tk, p, t)
}

/// 地面のマングローブの芽を木に（Java の TreeGrower.MANGROVE: 85% は高い木）
pub fn propagule_tree(tk: &mut Tk, p: [i32; 3]) -> bool {
    let kind = if tk.f() < 0.85 { "minecraft:tall_mangrove" } else { "minecraft:mangrove" };
    feature_at(tk, p, kind)
}

/// p を空気として読ませて地物を置く（苗木を木にする）。置けなければ何もしない
pub fn feature_at(tk: &mut Tk, p: [i32; 3], kind: &str) -> bool {
    let seed = tk.rng.next() as i64;
    let air = tk.air();
    let dim = tk.w.dim;
    let out = {
        let mut read = |q: [i32; 3]| {
            if q == p {
                return Some(air);
            }
            let r = tk.get(q);
            (r != UNLOADED).then_some(r)
        };
        crate::worldgen::server::place_live(dim, kind, p, seed, (12, 10, 40), false, &mut read)
    };
    let Some(out) = out.filter(|o| !o.set.is_empty()) else { return false };
    let water = tk.k.liquid_rid(Liq::Water, 8, false, true);
    if !out.set.iter().any(|(q, _, _)| *q == p) {
        tk.set(p, air);
    }
    for (q, h, wet) in out.set {
        tk.set(q, h);
        if wet {
            tk.set_l(q, 1, water);
        }
    }
    true
}

/// 木を置けるか（空気・置き換えられるもの・葉・苗木）
fn free(tk: &mut Tk, p: [i32; 3]) -> bool {
    if !crate::world::terrain_gen::y_in(p[1]) {
        return false;
    }
    let r = tk.get(p);
    if r == tk.air() {
        return true;
    }
    if r == UNLOADED {
        return false;
    }
    let i = tk.info(r);
    i.replaceable || matches!(i.k, K::Leaves | K::Sapling(_))
}

/// 木を生やす（形は簡単なもの: 樫・白樺型の丸い葉、トウヒ型の円錐、ダークオーク型は 2×2 の苗木が要る）。生えたら true。
pub fn grow_tree(tk: &mut Tk, p: [i32; 3], t: Tree) -> bool {
    // バニラの地形生成のワールドでは、1 本の苗木は地形生成と同じ木の地物で生やす（Java 26.3 の TreeGrower）。
    // 地物は幹とまわりの空きを確かめ、ふさがっていれば生えない（苗木のまま）。樫は 1 割で大きな樫（fancy_oak）。
    // 12/14 Earth: 苗木の横に 2 段の固いブロックを置くと、BDS 1.26.70.3 ではふつうの樫が生えられず、大きな樫だけが育つ
    // （大きな木を作るやり方）。KDS は空きを見ずにいつも小さな樫を生やしていた
    if !matches!(t, Tree::DarkOak | Tree::PaleOak) {
        if let Some(r) = grow_tree_feature(tk, p, t) {
            return r;
        }
    }
    let (log_n, leaf_n) = t.blocks();
    let Some(log) = of(tk, log_n, &[("pillar_axis", V::S("y"))]) else { return false };
    let Some(leaf) = of(tk, leaf_n, &[("persistent_bit", V::B(false)), ("update_bit", V::B(false))]) else { return false };
    let sap = tk.get(p);
    // 2×2 の木（ダークオーク・薄いオーク）: 苗木 4 本の北西の角を探す
    let mut base = p;
    let wide = matches!(t, Tree::DarkOak | Tree::PaleOak);
    if wide {
        let mut found = None;
        'o: for dx in [-1, 0] {
            for dz in [-1, 0] {
                let c = add(p, [dx, 0, dz]);
                let all = [[0, 0, 0], [1, 0, 0], [0, 0, 1], [1, 0, 1]].iter().all(|d| {
                    let r = tk.get(add(c, *d));
                    name(tk, r) == name(tk, sap)
                });
                if all {
                    found = Some(c);
                    break 'o;
                }
            }
        }
        let Some(c) = found else { return false };
        base = c;
    }
    let h = match t {
        Tree::Oak | Tree::Acacia | Tree::Cherry | Tree::Poplar => 4 + tk.rand(3) as i32,
        Tree::Birch => 5 + tk.rand(3) as i32,
        Tree::Spruce => 6 + tk.rand(4) as i32,
        Tree::Jungle => 4 + tk.rand(7) as i32,
        Tree::DarkOak | Tree::PaleOak => 6 + tk.rand(3) as i32,
    };
    let trunk: Vec<[i32; 3]> = if wide { vec![[0, 0, 0], [1, 0, 0], [0, 0, 1], [1, 0, 1]] } else { vec![[0, 0, 0]] };
    // 幹の場所が空いているか
    for y in 0..h {
        for d in &trunk {
            let q = add(base, [d[0], y, d[2]]);
            if !free(tk, q) {
                return false;
            }
        }
    }
    if base[1] + h + 2 >= crate::world::terrain_gen::y_cur().1 {
        return false;
    }
    let top = base[1] + h;
    let mut leaves: Vec<[i32; 3]> = vec![];
    match t {
        Tree::Spruce => {
            let start = base[1] + 1 + tk.rand(2) as i32;
            let mut r: i32 = 0;
            let mut y = top + 1;
            while y >= start {
                for dx in -r..=r {
                    for dz in -r..=r {
                        if r > 0 && dx.abs() == r && dz.abs() == r {
                            continue;
                        }
                        leaves.push([base[0] + dx, y, base[2] + dz]);
                    }
                }
                r = if r >= 2 { 1 } else { r + 1 };
                y -= 1;
            }
        }
        Tree::DarkOak | Tree::PaleOak => {
            for yy in (top - 3)..=top {
                let dy = yy - top;
                let r = if dy >= 0 { 2 } else { 3 };
                for dx in -r..=r + 1 {
                    for dz in -r..=r + 1 {
                        let (ex, ez) = (if dx <= 0 { -dx } else { dx - 1 }, if dz <= 0 { -dz } else { dz - 1 });
                        if ex == r && ez == r {
                            continue;
                        }
                        leaves.push([base[0] + dx, yy, base[2] + dz]);
                    }
                }
            }
        }
        _ => {
            // 樫型（Java の小さな木と同じ形）
            for yy in (top - 3)..=top {
                let dy = yy - top;
                let r = 1 - dy / 2;
                for dx in -r..=r {
                    for dz in -r..=r {
                        if dx.abs() == r && dz.abs() == r && (dy == 0 || tk.rand(2) == 0) {
                            continue;
                        }
                        leaves.push([base[0] + dx, yy, base[2] + dz]);
                    }
                }
            }
        }
    }
    // 下の草を土に
    for d in &trunk {
        let below = add(base, [d[0], -1, d[2]]);
        let b = tk.get(below);
        if matches!(name(tk, b), "grass_block" | "mycelium" | "farmland") {
            tk.set(below, tk.k.dirt);
        }
    }
    for y in 0..h {
        for d in &trunk {
            tk.set(add(base, [d[0], y, d[2]]), log);
        }
    }
    for q in leaves {
        let r = tk.get(q);
        if r == tk.air() || (r != UNLOADED && tk.info(r).replaceable && tk.k.liq(r).is_none()) {
            tk.set(q, leaf);
        }
    }
    true
}

// ---- 骨粉 ----

/// 骨粉を使う（dragonfly の各ブロックの BoneMeal）。使えたら true。
pub fn bone_meal(tk: &mut Tk, p: [i32; 3]) -> bool {
    let rid = tk.get(p);
    let used = match tk.info(rid).k {
        _ if name(tk, rid) == "big_dripleaf" => dripleaf_bone_meal(tk, p, rid),
        _ if name(tk, rid) == "small_dripleaf_block" => small_dripleaf_bone_meal(tk, p, rid),
        // トーチフラワー: 1 つ目で段 1、2 つ目で花（BDS 1.26.70.3 12/22: 8 回とも 2 つで花）
        K::Crop { .. } if name(tk, rid) == "torchflower_crop" => {
            let to = if gi(tk, rid, "growth") == 0 { 1 } else { 7 };
            crop_set(tk, p, rid, to)
        }
        // ビートルートも 2〜5 段（BDS 1.26.70.3 12/22: 1 つで 3・3・2・2、2〜3 個で育ちきる。Java の「75% で 1 段」ではない）
        K::Crop { .. } | K::Stem { .. } => {
            let g = gi(tk, rid, "growth");
            if g >= 7 {
                false
            } else {
                let n = (g + tk.rand(4) as i32 + 2).min(7);
                tk.set(p, set_i(tk, rid, "growth", n))
            }
        }
        // ピッチャー: 1 つで 1 段（BDS: 4 つで育ちきる）。上の半分に当てても同じ
        K::Pitcher => {
            let base = if gi(tk, rid, "upper_block_bit") == 1 { add(p, [0, -1, 0]) } else { p };
            let br = tk.get(base);
            name(tk, br) == "pitcher_crop" && pitcher_grow(tk, base, br, 1)
        }
        K::Sapling(t) => {
            if matches!(t, Tree::DarkOak | Tree::PaleOak) && !grow_tree_possible_wide(tk, p, rid) {
                false
            } else {
                if tk.f() < 0.45 {
                    sapling_grow(tk, p, rid, t);
                }
                true
            }
        }
        K::Cane => {
            let mut bottom = p;
            loop {
                let b = add(bottom, [0, -1, 0]);
                let r = tk.get(b);
                if name(tk, r) != "reeds" {
                    break;
                }
                bottom = b;
            }
            let mut grew = false;
            if let Some(c) = of(tk, "reeds", &[]) {
                for y in 1..3 {
                    let q = add(bottom, [0, y, 0]);
                    let r = tk.get(q);
                    if r == tk.air() {
                        tk.set(q, c);
                        grew = true;
                    } else if name(tk, r) != "reeds" {
                        break;
                    }
                }
            }
            grew
        }
        K::Bamboo => {
            let mut top = p;
            while {
                let r = tk.get(add(top, [0, 1, 0]));
                name(tk, r) == "bamboo"
            } {
                top = add(top, [0, 1, 0]);
            }
            // 1 つで 1 マス（BDS 1.26.70.3 12/22: 8 回とも 1 つ目で 2 マス・14 個で 15 マス）
            bamboo_grow(tk, top, 1, bamboo_max_height(top))
        }
        K::BambooSapling => bamboo_sapling_grow(tk, p),
        K::Kelp => {
            let age = gi(tk, rid, "kelp_age");
            let mut y = p[1];
            let mut used = false;
            while y < crate::world::terrain_gen::y_cur().1 {
                let q = [p[0], y, p[2]];
                let r = tk.get(q);
                if name(tk, r) == "kelp" {
                    if gi(tk, r, "kelp_age") == 25 {
                        break;
                    }
                    y += 1;
                    continue;
                }
                if tk.k.liq(r).is_some_and(|(t, d, f, _)| t == Liq::Water && d == 8 && !f) {
                    if let Some(k) = of(tk, "kelp", &[("kelp_age", V::I((age + 1).min(25)))]) {
                        tk.set(q, k);
                        used = true;
                    }
                }
                break;
            }
            used
        }
        K::Cocoa => {
            let age = gi(tk, rid, "age");
            age < 2 && tk.set(p, set_i(tk, rid, "age", age + 1))
        }
        K::Berry => {
            let g = gi(tk, rid, "growth");
            g < 3 && tk.set(p, set_i(tk, rid, "growth", g + 1))
        }
        K::Tendril { up } => {
            let n = name(tk, rid).to_string();
            if n.starts_with("cave_vines") {
                // 洞窟のツタ: 当てたブロックに実が付くだけで、伸びない。実の付いた所には使えない
                // （BDS 1.26.70.3 12/22・ディスペンサーから 16 個 × 4 回: 使われたのは 1 個だけで長さは 1 のまま）
                n == "cave_vines" && {
                    let age = gi(tk, rid, "growing_plant_age");
                    of(tk, "cave_vines_head_with_berries", &[("growing_plant_age", V::I(age))]).is_some_and(|r| tk.set(p, r))
                }
            } else {
                // ネザーのツタ: 1 つ、あとは 0.826 倍ずつ減る割合で続けて伸びる（Java の NetherVines。
                // BDS 12/22: 1 つで 3・3・4・2 と 3・5・3・1 マス）。先がふさがっていても骨粉は減る（BDS: 床に着いたあとも 16 個使った）
                let mut tip = tendril_tip(tk, p, &n, up);
                let mut c = 1.0f32;
                while tk.f() < c {
                    c *= 0.826;
                    let tr = tk.get(tip);
                    if !tendril_extend(tk, tip, tr, up, false) {
                        break;
                    }
                    tip = add(tip, [0, if up { 1 } else { -1 }, 0]);
                }
                true
            }
        }
        K::Grass if crate::worldgen::server::get_dim(tk.w.dim).is_some_and(|s| matches!(s, crate::worldgen::server::Server::Vanilla { .. })) => bone_meal_feature(tk, p, rid).unwrap_or(false),
        K::Grass => {
            // （バニラの地形生成でないとき）周りの草ブロックの上に草花（dragonfly の plantSelection: 花 8・シダ 8・草 12 の中から）
            const PLANTS: [&str; 8] = ["oxeye_daisy", "pink_tulip", "cornflower", "white_tulip", "red_tulip", "orange_tulip", "dandelion", "poppy"];
            let mut any = false;
            // 1 回目は当てたブロックの真上（BDS 1.26.70.3: 草ブロック 1 つだけでも、必ずその上に草が生えた。
            // 12/10 まではまわりだけを選んでいて、1 つだけの草ブロックでは何も起きないことが多かった）
            for i in 0..15 {
                let c = if i == 0 { p } else { add(p, [tk.rand(6) as i32 - 3, 0, tk.rand(6) as i32 - 3]) };
                let above = add(c, [0, 1, 0]);
                let cr = tk.get(c);
                if tk.get(above) != tk.air() || tk.info(cr).k != K::Grass {
                    continue;
                }
                let k = tk.rand(28) as usize;
                let n = if k < 8 { PLANTS[k] } else if k < 16 { "fern" } else { "short_grass" };
                if let Some(r) = of(tk, n, &[]) {
                    tk.set(above, r);
                    any = true;
                }
            }
            any
        }
        _ => match super::plants::bone_meal(tk, p, rid) {
            Some(u) => u,
            None => bone_meal_feature(tk, p, rid).unwrap_or(false),
        },
    };
    if used {
        // 位置は当てたブロックの角（BDS 1.26.70.3: 洞窟のツタ・ネザーのツタで確かめた）
        tk.send_near(p, crate::proto::packets::level_event(2005, [p[0] as f32, p[1] as f32, p[2] as f32], 0));
    }
    used
}

/// 大きなドリップリーフ（葉・茎）に骨粉: いちばん上の葉の上が空気か水なら、1 つ伸びる（葉が茎になり、その上に同じ向きの葉）。
/// minecraft.wiki「Big Dripleaf」: Using bone meal on a big dripleaf makes it grow 1 block taller（上が空気・水以外なら伸びない）
fn dripleaf_bone_meal(tk: &mut Tk, p: [i32; 3], rid: u32) -> bool {
    let mut top = p;
    let mut tr = rid;
    loop {
        let up = add(top, [0, 1, 0]);
        let r = tk.get(up);
        if name(tk, r) != "big_dripleaf" {
            break;
        }
        top = up;
        tr = r;
        if top[1] - p[1] > 64 {
            return false;
        }
    }
    let above = add(top, [0, 1, 0]);
    let ar = tk.get(above);
    if above[1] >= crate::world::terrain_gen::y_cur().1 || !dripleaf_open(tk, ar) {
        return false;
    }
    let facing = state::get_s(&tk.sh.blocks, tr, "minecraft:cardinal_direction").unwrap_or("south").to_string();
    let (Some(leaf), Some(stem)) = (
        of(tk, "big_dripleaf", &[("big_dripleaf_head", V::B(true)), ("big_dripleaf_tilt", V::S("none")), ("minecraft:cardinal_direction", V::S(&facing))]),
        of(tk, "big_dripleaf", &[("big_dripleaf_head", V::B(false)), ("big_dripleaf_tilt", V::S("none")), ("minecraft:cardinal_direction", V::S(&facing))]),
    ) else {
        return false;
    };
    // 先に新しい葉（茎は上に葉が無いと壊れる）、そのあと今の葉を茎に
    tk.set(above, leaf);
    tk.set(top, stem);
    true
}

/// 骨粉で葉を伸ばせるマス（空気か水。BDS・Java とも「空気・水以外が上にあると伸びない」）
fn dripleaf_open(tk: &Tk, r: u32) -> bool {
    r == tk.air() || (r != UNLOADED && matches!(tk.k.liq(r), Some((Liq::Water, ..))))
}

/// 小さなドリップリーフ（上下どちらの半分でも）に骨粉: 高さ 2〜5 の大きなドリップリーフになる（小さいのは無くなる）。
/// minecraft.wiki「Small Dripleaf」: causes it to grow into a big dripleaf, from two to five blocks tall。上がふさがっていれば、通れる所までの高さ。
/// 地面が大きなドリップリーフを植えられない物（ペールの苔など）なら育たない（育てても支えが無く壊れるので）
fn small_dripleaf_bone_meal(tk: &mut Tk, p: [i32; 3], rid: u32) -> bool {
    let base = if gi(tk, rid, "upper_block_bit") == 1 { add(p, [0, -1, 0]) } else { p };
    let br = tk.get(base);
    if name(tk, br) != "small_dripleaf_block" {
        return false;
    }
    let below = tk.get(add(base, [0, -1, 0]));
    if !crate::game::blocks::place::big_dripleaf_base(name(tk, below)) {
        return false;
    }
    let want = 2 + tk.rand(4) as i32;
    let mut h = 1;
    while h < want {
        let q = add(base, [0, h, 0]);
        // 1 つ上は自分の上の半分
        let r = tk.get(q);
        let mine = h == 1 && name(tk, r) == "small_dripleaf_block";
        if q[1] >= crate::world::terrain_gen::y_cur().1 || !(mine || dripleaf_open(tk, r)) {
            break;
        }
        h += 1;
    }
    if h < 2 {
        return false;
    }
    let facing = state::get_s(&tk.sh.blocks, br, "minecraft:cardinal_direction").unwrap_or("south").to_string();
    let mk = |tk: &Tk, head: bool| of(tk, "big_dripleaf", &[("big_dripleaf_head", V::B(head)), ("big_dripleaf_tilt", V::S("none")), ("minecraft:cardinal_direction", V::S(&facing))]);
    let (Some(leaf), Some(stem)) = (mk(tk, true), mk(tk, false)) else { return false };
    // 上から書く（茎は上に葉が無いと壊れる）
    for i in (0..h).rev() {
        tk.set(add(base, [0, i, 0]), if i == h - 1 { leaf } else { stem });
    }
    true
}

/// 地形生成の地物を呼ぶ骨粉（26.3: GrassBlock・NyliumBlock・BonemealableFeaturePlacerBlock（苔）・MushroomBlock・NetherFungusBlock）。
/// 地物は src/worldgen/feature_live.rs（バニラの地形生成のときだけ。フラット・地形なしでは何もしない）
fn bone_meal_feature(tk: &mut Tk, p: [i32; 3], rid: u32) -> Option<bool> {
    let up = add(p, [0, 1, 0]);
    let n = name(tk, rid);
    let above_air = |tk: &mut Tk| tk.get(up) == tk.air();
    // (地物, 置く位置, 成功の割合, その位置のブロックを先に消す)
    let (kind, at, chance, clear) = match n {
        "grass_block" if above_air(tk) => ("grass", p, 1.0, false),
        "crimson_nylium" | "warped_nylium" if above_air(tk) => ("minecraft:nylium_bonemeal", up, 1.0, false),
        "moss_block" if above_air(tk) => ("minecraft:moss_patch_bonemeal", up, 1.0, false),
        "pale_moss_block" if above_air(tk) => ("minecraft:pale_moss_patch_bonemeal", up, 1.0, false),
        "red_mushroom" => ("minecraft:huge_red_mushroom", p, 0.4, true),
        "brown_mushroom" => ("minecraft:huge_brown_mushroom", p, 0.4, true),
        "crimson_fungus" | "warped_fungus" => {
            // 下が同じ色の菌糸ブロックのときだけ
            let below = tk.get(add(p, [0, -1, 0]));
            let want = if n == "crimson_fungus" { "crimson_nylium" } else { "warped_nylium" };
            // 違う菌糸ブロックの上では、骨粉は減るが育たない（BDS 1.26.70.3 12/22: 16 個使って変わらず）
            if name(tk, below) != want {
                return Some(true);
            }
            (if n == "crimson_fungus" { "minecraft:crimson_fungus_planted" } else { "minecraft:warped_fungus_planted" }, p, 0.4, false)
        }
        _ => return None,
    };
    // バニラの地形生成のときだけ（フラット・地形なしは今までどおり）
    if !crate::worldgen::server::get_dim(tk.w.dim).is_some_and(|s| matches!(s, crate::worldgen::server::Server::Vanilla { .. })) {
        return None;
    }
    if chance < 1.0 && tk.f() >= chance {
        // キノコは、育たなかったら骨粉が減らない（BDS 1.26.70.3 12/22・bp/Tickbm0・Tickbm1: 16 個でも、減ったのは育った 1 個だけ × 8 回。
        // 菌・ツツジは育たなくても減る）
        return Some(!n.ends_with("_mushroom"));
    }
    let seed = tk.rng.next() as i64;
    let air = tk.air();
    let dim = tk.w.dim;
    let out = {
        let mut read = |q: [i32; 3]| {
            if clear && q == p {
                return Some(air);
            }
            let r = tk.get(q);
            (r != UNLOADED).then_some(r)
        };
        crate::worldgen::server::place_live(dim, kind, at, seed, (8, 10, 40), false, &mut read)
    };
    let out = out?;
    if out.set.is_empty() {
        return Some(true);
    }
    let water = tk.k.liquid_rid(Liq::Water, 8, false, true);
    if clear && !out.set.iter().any(|(q, _, _)| *q == p) {
        tk.set(p, air);
    }
    // ペールモスは 2 マス先まで（BDS 1.26.70.3 12/22・bp/Ticksp: 18 回 191 本のうち 3 マス目は 0・1 回に平均 10.6 本。
    // 前は 3 マス先まで 16.8 本。モスは BDS も 3 マス先まで）
    let reach = if n == "pale_moss_block" { 2 } else { i32::MAX };
    for (q, h, wet) in out.set {
        if (q[0] - p[0]).abs() > reach || (q[2] - p[2]).abs() > reach {
            continue;
        }
        tk.set(q, h);
        if wet {
            tk.set_l(q, 1, water);
        }
    }
    Some(true)
}

/// 木の地物で生やす。地物が使えない（バニラの地形生成でない・名前が無い）なら None、ふさがっていて生えなければ Some(false)
fn grow_tree_feature(tk: &mut Tk, p: [i32; 3], t: Tree) -> Option<bool> {
    if !crate::worldgen::server::get_dim(tk.w.dim).is_some_and(|s| matches!(s, crate::worldgen::server::Server::Vanilla { .. })) {
        return None;
    }
    // 2×2 の苗木（トウヒ・ジャングル）: 大きな木（Java 26.3 の TreeGrower。トウヒは mega_spruce と mega_pine が半々・ジャングルは mega_jungle_tree）。
    // 苗木から見て北西・北・西・自分の角の順に 2×2 を探し、見つかれば北西の角に置く（4 本の苗木は空気として読ませる）。
    // 置けなければ苗木のまま（1 本の木にはしない）。前は 2×2 を見ずに、いつも 1 本ずつの木にしていた（#1621 資源3）
    if matches!(t, Tree::Spruce | Tree::Jungle) {
        if let Some(c) = two_by_two(tk, p) {
            let kind = match t {
                Tree::Spruce if tk.f() < 0.5 => "minecraft:mega_spruce",
                Tree::Spruce => "minecraft:mega_pine",
                _ => "minecraft:mega_jungle_tree",
            };
            let saps = [c, add(c, [1, 0, 0]), add(c, [0, 0, 1]), add(c, [1, 0, 1])];
            let seed = tk.rng.next() as i64;
            let air = tk.air();
            let dim = tk.w.dim;
            let out = {
                let mut read = |q: [i32; 3]| {
                    if saps.contains(&q) {
                        return Some(air);
                    }
                    let r = tk.get(q);
                    (r != UNLOADED).then_some(r)
                };
                crate::worldgen::server::place_live(dim, kind, c, seed, (8, 4, 40), false, &mut read)
            }?;
            if out.set.is_empty() {
                return Some(false);
            }
            for (q, h, _) in out.set {
                tk.set(q, h);
            }
            return Some(true);
        }
    }
    let kind = match t {
        Tree::Oak if tk.f() < 0.1 => "minecraft:fancy_oak",
        Tree::Oak => "minecraft:oak",
        Tree::Birch => "minecraft:birch",
        Tree::Spruce => "minecraft:spruce",
        Tree::Jungle => "minecraft:jungle_tree_no_vine",
        Tree::Acacia => "minecraft:acacia",
        Tree::Cherry => "minecraft:cherry",
        _ => return None,
    };
    // BDS 1.26.70.3 は、苗木の 1 つ上の高さのまわり 8 マスがふさがっていると、白樺・トウヒ・ジャングルは生えなかった
    // （横に石 1 本でも 0/13。Java のトウヒは幹の下 2 段の横を見ないので生えてしまう）。
    // 樫は Java の地物の確かめのまま（BDS でも横に 2 段の石で小さな樫が 4/13 生え、残りは大きな樫になった）
    if t != Tree::Oak {
        for dx in -1..=1 {
            for dz in -1..=1 {
                if (dx, dz) != (0, 0) && !free(tk, add(p, [dx, 1, dz])) {
                    return Some(false);
                }
            }
        }
    }
    let seed = tk.rng.next() as i64;
    let air = tk.air();
    let dim = tk.w.dim;
    let out = {
        // 苗木は空気として読ませる（Java も苗木を消してから置き、置けなければ戻す）
        let mut read = |q: [i32; 3]| {
            if q == p {
                return Some(air);
            }
            let r = tk.get(q);
            (r != UNLOADED).then_some(r)
        };
        crate::worldgen::server::place_live(dim, kind, p, seed, (8, 4, 32), false, &mut read)
    }?;
    if out.set.is_empty() {
        return Some(false);
    }
    for (q, h, _) in out.set {
        tk.set(q, h);
    }
    Some(true)
}

/// p の苗木を含む同じ苗木の 2×2 の北西の角（Java の TreeGrower と同じく、(0,0)・(0,-1)・(-1,0)・(-1,-1) の順に見る）
fn two_by_two(tk: &mut Tk, p: [i32; 3]) -> Option<[i32; 3]> {
    let sap = tk.get(p);
    let me = name(tk, sap).to_string();
    for dx in [0, -1] {
        for dz in [0, -1] {
            let c = add(p, [dx, 0, dz]);
            if [[0, 0, 0], [1, 0, 0], [0, 0, 1], [1, 0, 1]].iter().all(|d| {
                let r = tk.get(add(c, *d));
                r != UNLOADED && name(tk, r) == me
            }) {
                return Some(c);
            }
        }
    }
    None
}

fn grow_tree_possible_wide(tk: &mut Tk, p: [i32; 3], sap: u32) -> bool {
    for dx in [-1, 0] {
        for dz in [-1, 0] {
            let c = add(p, [dx, 0, dz]);
            if [[0, 0, 0], [1, 0, 0], [0, 0, 1], [1, 0, 1]].iter().all(|d| {
                let r = tk.get(add(c, *d));
                r == sap || name(tk, r) == name(tk, sap)
            }) {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod amethyst_tests {
    use super::*;

    /// 芽は小→中→大→結晶。どの段も block_face を 6 向きとも持つ（向きを合わせて置ける）
    #[test]
    fn bud_stages_and_faces() {
        assert_eq!(bud_next("small_amethyst_bud"), Some("medium_amethyst_bud"));
        assert_eq!(bud_next("medium_amethyst_bud"), Some("large_amethyst_bud"));
        assert_eq!(bud_next("large_amethyst_bud"), Some("amethyst_cluster"));
        assert_eq!(bud_next("amethyst_cluster"), None);
        let b = crate::data::Blocks::load();
        for n in ["small_amethyst_bud", "medium_amethyst_bud", "large_amethyst_bud", "amethyst_cluster"] {
            for f in crate::game::blocks::place::FACE_NAMES {
                let r = state::of(&b, &format!("minecraft:{n}"), &[("minecraft:block_face", V::S(f))]).unwrap_or_else(|| panic!("{n} {f}"));
                assert_eq!(state::get_s(&b, r, "minecraft:block_face"), Some(f), "{n} {f}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn cactus_neighbours() {
        // BDS 1.26.70.3 12/23・bp/KaroSmB
        for n in ["white_carpet", "moss_carpet", "brown_mushroom", "colored_torch_red", "rail", "torch", "poppy"] {
            assert!(super::cactus_beside(n), "{n}");
        }
        for n in ["stone_button", "glass_pane", "red_stained_glass_pane", "tube_coral", "fire_coral_fan", "tube_coral_block", "stone", "wall_sign"] {
            assert!(!super::cactus_beside(n), "{n}");
        }
    }
}
