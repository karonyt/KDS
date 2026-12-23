//! 自然の変化: 草・菌糸が広がる/土に戻る、葉が消える、氷・雪が溶ける、火が広がる/燃え尽きる、耕地が乾く/湿る、つたが伸びる。
//! 手本は dragonfly の grass.go・dirt.go（spreadDirt）・leaves.go・ice.go・fire.go・lava.go・farmland.go・vine.go。

use super::kind::{Liq, K};
use super::light;
use super::{add, Tk, FACES, HORIZ, UNLOADED};
use crate::game::blocks::state::{self, V};

fn name<'a>(tk: &Tk<'a>, rid: u32) -> &'a str {
    state::short(&tk.sh.blocks, rid)
}

// ---- 草・菌糸 ----

/// 上にあると草・菌糸・ナイリウムが枯れる物か（BDS 1.26.70.3 で全ブロックを草とナイリウムの上に置いて測った。12/22・bp/Tickgr）
fn smothers(tk: &mut Tk, up: [i32; 3]) -> bool {
    let r = tk.get(up);
    if r == UNLOADED || r == tk.air() {
        return false;
    }
    tk.info(r).smother
}

/// ナイリウム: ふさがれるとネザーラックに戻る（広がらない）
pub fn nylium_random(tk: &mut Tk, p: [i32; 3]) {
    if smothers(tk, add(p, [0, 1, 0])) {
        if let Some(r) = state::of(&tk.sh.blocks, "minecraft:netherrack", &[]) {
            tk.set(p, r);
        }
    }
}

/// 草・菌糸: 上がふさがれば土に戻り（明るさだけでは戻らない。BDS: 真っ暗な部屋の草は残った）、明るければ周りの土へ広がる。
/// 草は今の明るさ 9 から（夜の野外では広がらない）。菌糸は夜も広がる（BDS 1.26.70.3 12/22）
pub fn grass_random(tk: &mut Tk, p: [i32; 3], rid: u32) {
    let up = add(p, [0, 1, 0]);
    if smothers(tk, up) {
        if std::env::var_os("KARO_TICK_TRACE").is_some() {
            let ur = tk.get(up);
            eprintln!("ブロックの更新: 草の上 {:?} = {}", up, name(tk, ur));
        }
        tk.set(p, tk.k.dirt);
        return;
    }
    // 広がる先の土が無ければ明るさは要らない。先に土を探す（草原の草はほとんどがここで終わる。12/23: 明るさを先に見ていて、
    // 夜は動いている草の全部で周りの明かりを探し、ブロックの更新が 0.6 → 2.6 ms/tick になっていた。結果は同じ）
    let mut n = tk.rng.next() as u32;
    let mut to: [Option<[i32; 3]>; 4] = [None; 4];
    for t in &mut to {
        let (x, y, z) = ((n % 3) as i32, ((n >> 2) % 5) as i32, ((n >> 5) % 3) as i32);
        n >>= 7;
        let sp = add(p, [x - 1, y - 3, z - 1]);
        // 草のすぐ下の土はいつも候補に当たるので、上がふさがった土はここで外す
        if tk.get(sp) == tk.k.dirt {
            let spu = add(sp, [0, 1, 0]);
            if tk.get(spu) != UNLOADED && tk.liquid(spu).is_none() && !smothers(tk, spu) {
                *t = Some(sp);
            }
        }
    }
    if to.iter().all(|t| t.is_none()) {
        return;
    }
    let grass = tk.info(rid).k == K::Grass;
    let above_light = if grass { light::now(tk, up) } else { light_at(tk, up) };
    if above_light < 9 {
        return;
    }
    for sp in to.into_iter().flatten() {
        if tk.get(sp) != tk.k.dirt {
            continue;
        }
        let spu = add(sp, [0, 1, 0]);
        // 上に水・溶岩がある土には広がらない（Java の canPropagate）
        let su = tk.get(spu);
        if su == UNLOADED || tk.liquid(spu).is_some() || smothers(tk, spu) {
            continue;
        }
        if light_at(tk, spu) < 4 {
            continue;
        }
        tk.set(sp, rid);
    }
}

/// その位置の明るさ（光を通さないブロックの中は 0）
fn light_at(tk: &mut Tk, p: [i32; 3]) -> u8 {
    let r = tk.get(p);
    if r != tk.air() && (r == UNLOADED || tk.info(r).diffuse >= 15) {
        return 0;
    }
    light::light_side(tk, p)
}

// ---- 葉 ----

fn is_log(n: &str) -> bool {
    n.ends_with("_log") || n.ends_with("_wood") || n.ends_with("_stem") && (n.contains("crimson") || n.contains("warped")) || n.ends_with("_hyphae")
}

/// 原木か葉が無くなった: つながった葉（距離 5 まで）に update_bit を立てる（ランダム tick で消えるか確かめる）。
pub fn on_removed(tk: &mut Tk, p: [i32; 3], old: u32) {
    let on = name(tk, old);
    if !(is_log(on) || tk.info(old).k == K::Leaves) {
        return;
    }
    let now = tk.get(p);
    if now == old || tk.info(now).k == K::Leaves || is_log(name(tk, now)) {
        return;
    }
    let mut seen = std::collections::HashSet::new();
    let mut step = vec![p];
    seen.insert(p);
    let mut marked = 0;
    for _dist in 0..5 {
        let mut next = vec![];
        for at in step {
            for f in FACES {
                let q = add(at, f);
                if !seen.insert(q) {
                    continue;
                }
                let r = tk.get(q);
                if tk.info(r).k != K::Leaves {
                    continue;
                }
                let b = &tk.sh.blocks;
                if state::get_i(b, r, "persistent_bit") != Some(1) && state::get_i(b, r, "update_bit") != Some(1) {
                    let r2 = state::set(b, r, &[("update_bit", V::B(true))]);
                    tk.set(q, r2);
                    marked += 1;
                }
                next.push(q);
            }
        }
        step = next;
        if seen.len() > 2000 {
            break;
        }
    }
    let _ = marked;
}

/// 原木から距離 4 以内か（dragonfly の findLog）
fn find_log(tk: &mut Tk, p: [i32; 3]) -> bool {
    let mut seen = std::collections::HashSet::new();
    seen.insert(p);
    let mut step = vec![p];
    let mut distance = 0;
    while !step.is_empty() {
        let mut next = vec![];
        for at in step {
            let r = tk.get(at);
            if is_log(name(tk, r)) {
                return true;
            }
            if tk.info(r).k != K::Leaves || distance >= 4 {
                continue;
            }
            for f in FACES {
                let q = add(at, f);
                if seen.insert(q) {
                    next.push(q);
                }
            }
        }
        step = next;
        distance += 1;
    }
    false
}

pub fn leaves_random(tk: &mut Tk, p: [i32; 3], rid: u32) {
    let b = &tk.sh.blocks;
    if state::get_i(b, rid, "persistent_bit") == Some(1) || state::get_i(b, rid, "update_bit") != Some(1) {
        return;
    }
    if find_log(tk, p) {
        let r2 = state::set(&tk.sh.blocks, rid, &[("update_bit", V::B(false))]);
        tk.set(p, r2);
        return;
    }
    // 葉が枯れて消えるときは粒（LevelEvent 2001）を出さない（BDS 1.26.66 で見た: 落とし物と UpdateBlock だけ）
    tk.remove_block(p, true);
}

// ---- 氷・雪 ----

/// 氷: 上下左右前後どれかのマスのブロックの光が 11 より明るいと溶ける（空の光は数えない＝日光では溶けない）。
/// 溶けると真下が何であっても水源になる。ネザーでは水にならず消えるだけ（minecraft.wiki Ice「Creating water」2026-12-20）。
/// 前は氷のマス自身の光が 12 より上（たいまつが隣にあるときだけ）にしていて、たいまつから 2 マスの氷が溶けなかった。
pub fn ice_random(tk: &mut Tk, p: [i32; 3]) {
    // light::block は光るブロックからの距離で減らす近似なので、隣のマスの光は氷のマスの光 +1 まで。先にそれで切る
    if light::block(tk, p) < 11 || !ice_melts(tk, p) {
        return;
    }
    let to = if crate::game::dim::current() == 1 { tk.air() } else { tk.k.liquid_rid(Liq::Water, 8, false, true) };
    tk.set(p, to);
}

/// 隣のどれかのマス（光を通さないブロックの中は 0）のブロックの光が 11 より上か
fn ice_melts(tk: &mut Tk, p: [i32; 3]) -> bool {
    for f in FACES {
        let q = add(p, f);
        let r = tk.get(q);
        if r == UNLOADED {
            continue;
        }
        if r != tk.air() && tk.info(r).diffuse >= 15 {
            // 光を通さないブロックでも、自分が光る物（グロウストーンなど）に付いた氷はとける（BDS 1.26.70.3 12/23・bp/KaroB2ic: 石に
            // 囲まれて上がグロウストーンだけの氷もとけた。前はそのマスを暗いと見て残っていた）
            if tk.info(r).light > 11 {
                return true;
            }
            continue;
        }
        if light::block(tk, q) > 11 {
            return true;
        }
    }
    false
}

/// つらら（根元でないもの）: ネザー・ブロックの光が 4 より明るい・1〜2 つ下がマグマブロック、でとける。
/// 上向きの物と、先が床に付いている物は壊れ、下がっている物は落ちる（Java 26.4 の IcicleBlock.randomTick）
pub fn icicle_random(tk: &mut Tk, p: [i32; 3], rid: u32) {
    let b = &tk.sh.blocks;
    // 根元か（下がっていれば上・上向きなら下が、つららでない）。attached_bit は手で置いたときしか付かないので、場所で見る
    let root = {
        let hang = state::get_i(b, rid, "hanging") == Some(1);
        let r = tk.get([p[0], p[1] + if hang { 1 } else { -1 }, p[2]]);
        r == UNLOADED || state::short(&tk.sh.blocks, r) != "icicle"
    };
    let b = &tk.sh.blocks;
    if root {
        // 根元はとけない。下がっていれば育つ
        speleothem_grow(tk, p, rid, "icicle");
        return;
    }
    let magma = |tk: &mut Tk, q: [i32; 3]| {
        let r = tk.get(q);
        r != UNLOADED && crate::game::blocks::state::short(&tk.sh.blocks, r) == "magma"
    };
    let melts = crate::game::dim::current() == 1 || light::block(tk, p) > 4 || magma(tk, [p[0], p[1] - 1, p[2]]) || magma(tk, [p[0], p[1] - 2, p[2]]);
    if !melts {
        return;
    }
    let hanging = crate::game::blocks::state::get_i(b, rid, "hanging") == Some(1);
    let tip = matches!(crate::game::blocks::state::get_s(b, rid, "dripstone_thickness"), Some("tip") | Some("merge"));
    let below = tk.get([p[0], p[1] - 1, p[2]]);
    if !hanging || (tip && below != tk.air()) {
        tk.break_block(p, true);
    } else {
        tk.icicle_fall(p);
    }
}

/// 下がっている鍾乳石・つららの根元が育つ（Java 26.4 の SpeleothemBlock.growStalactiteOrStalagmiteIfPossible）。
/// 1 回のランダム tick で 1.1378%。鍾乳石: 真上が鍾乳石ブロックで、その上が水源。長さ 7 まで。半々で、先が下へ 1 つ伸びるか、
/// 先から 10 ブロック下までの床に上向きの物が生える（すでにあれば伸びる。向かい合えばつながる）。
/// つらら: 真上が氷塊で、とける条件に当たらないとき。長さ 4 まで・下へ伸びるだけ・つながらない。
/// BDS 1.26.70.3 では、鍾乳石の下の床に上向きの物が生えるのを見た（3 回。頻度も同じくらい）。下へ伸びるのとつららは、まだ見ていない。
/// 太さは、置いたあとの隣の確かめ（blocks/speleothem.rs derive）が付け直す。
fn speleothem_grow(tk: &mut Tk, p: [i32; 3], rid: u32, name: &str) {
    if tk.rng.f32() >= 0.011377778 {
        return;
    }
    let icicle = name == "icicle";
    let get = |tk: &mut Tk, q: [i32; 3]| -> (bool, bool, String) {
        // (同じ種類か, 下がっているか, 太さ)
        let x = tk.get(q);
        if x == UNLOADED || state::short(&tk.sh.blocks, x) != name {
            return (false, false, String::new());
        }
        (true, state::get_i(&tk.sh.blocks, x, "hanging") == Some(1), state::get_s(&tk.sh.blocks, x, "dripstone_thickness").unwrap_or("").to_string())
    };
    let named = |tk: &mut Tk, q: [i32; 3], n: &str| {
        let x = tk.get(q);
        x != UNLOADED && state::short(&tk.sh.blocks, x) == n
    };
    let up = |q: [i32; 3], d: i32| [q[0], q[1] + d, q[2]];
    if state::get_i(&tk.sh.blocks, rid, "hanging") != Some(1) || get(tk, up(p, 1)).0 {
        return;
    }
    if icicle {
        let melts = crate::game::dim::current() == 1 || light::block(tk, p) > 4 || named(tk, up(p, -1), "magma") || named(tk, up(p, -2), "magma");
        if !named(tk, up(p, 1), "packed_ice") || melts {
            return;
        }
    } else {
        if !named(tk, up(p, 1), "dripstone_block") {
            return;
        }
        let Some((lr, _)) = tk.liquid(up(p, 2)) else { return };
        if !matches!(tk.info(lr).k, K::Liquid { t: Liq::Water, depth: 8, .. }) {
            return;
        }
    }
    // 先を探す
    let max = if icicle { 4 } else { 7 };
    let mut tip = p;
    let mut found = false;
    for _ in 0..max {
        let (same, hang, th) = get(tk, tip);
        if !same || !hang {
            return;
        }
        if th == "tip" {
            found = true;
            break;
        }
        if th == "merge" {
            return;
        }
        tip[1] -= 1;
    }
    if !found || tk.liquid(tip).is_some() {
        return;
    }
    // 伸びる先が空気か、向かい合う先（つながっていない）か
    let free = |tk: &mut Tk, q: [i32; 3], from_hang: bool| -> bool {
        if tk.liquid(q).is_some() {
            return false;
        }
        if tk.get(q) == tk.air() {
            return true;
        }
        let (same, hang, th) = get(tk, q);
        same && hang != from_hang && th == "tip"
    };
    if !free(tk, up(tip, -1), true) {
        return;
    }
    let tip_rid = tk.get(tip);
    let make = |tk: &mut Tk, hang: bool, th: &str| {
        let mut v = vec![("hanging", V::B(hang)), ("dripstone_thickness", V::S(match th { "merge" => "merge", _ => "tip" }))];
        if icicle {
            v.push(("attached_bit", V::B(false)));
        }
        state::set(&tk.sh.blocks, tip_rid, &v)
    };
    // from から dir（−1 下・1 上）へ 1 つ伸ばす
    let grow = |tk: &mut Tk, from: [i32; 3], dir: i32| {
        let to = up(from, dir);
        let (same, hang, th) = get(tk, to);
        if same && hang != (dir < 0) && th == "tip" && !icicle {
            let (lo, hi) = if dir < 0 { (to, from) } else { (from, to) };
            let (a, b) = (make(tk, true, "merge"), make(tk, false, "merge"));
            tk.set(hi, a);
            tk.set(lo, b);
        } else if tk.get(to) == tk.air() {
            let r = make(tk, dir < 0, "tip");
            tk.set(to, r);
        }
    };
    if icicle || tk.rng.below(2) == 0 {
        grow(tk, tip, -1);
        return;
    }
    // 下の床に生やす
    let mut q = tip;
    for _ in 0..10 {
        q[1] -= 1;
        if tk.liquid(q).is_some() {
            return;
        }
        let (same, hang, th) = get(tk, q);
        if same && !hang && th == "tip" && free(tk, up(q, 1), false) {
            grow(tk, q, 1);
            return;
        }
        let x = tk.get(q);
        if x == UNLOADED {
            return;
        }
        let below = tk.get(up(q, -1));
        let (bs, bh, _) = get(tk, up(q, -1));
        if below != UNLOADED && ((tk.info(below).full && below != tk.air() && tk.liquid(up(q, -1)).is_none()) || (bs && !bh)) {
            grow(tk, up(q, -1), 1);
            return;
        }
        // 途中にしずくを通さない物があれば、そこまで
        if x != tk.air() {
            return;
        }
    }
}

/// 下がっている鍾乳石の根元: 2 つ上（支えのブロックの上）が水か溶岩の源なら、先から 11 ブロック下までの大釜にたまる。
/// 確率は 1 回のランダム tick で 水 45/256・溶岩 15/256（Java の PointedDripstoneBlock.maybeTransferFluid）。
/// しずくの粒（LevelEvent 2028。data は水 28・溶岩 29。BDS で見た）は、下に大釜があるときだけ出る。育つのはまだ無い。
pub fn dripstone_random(tk: &mut Tk, p: [i32; 3], rid: u32) {
    speleothem_grow(tk, p, rid, "pointed_dripstone");
    let r = tk.rng.f32();
    // 泥の乾きは水より速い（BDS 1.26.70.3 12/22・bp/Tickmd: 162 本・randomtickspeed 20 で 100/200/450 tick に 69/110/149 本が粘土。
    // 水と同じ 0.176 の KDS は 38/58/91 本で、割合にして 2.6 倍）
    if r > 0.46 {
        return;
    }
    let hang = |tk: &mut Tk, q: [i32; 3]| {
        let x = tk.get(q);
        x != UNLOADED && state::short(&tk.sh.blocks, x) == "pointed_dripstone" && state::get_i(&tk.sh.blocks, x, "hanging") == Some(1)
    };
    // 根元だけ（上が同じ鍾乳石でない）
    if hang(tk, [p[0], p[1] + 1, p[2]]) {
        return;
    }
    let top = [p[0], p[1] + 2, p[2]];
    let tr = tk.get(top);
    if tr != UNLOADED && state::short(&tk.sh.blocks, tr) == "mud" {
        // 泥の下に下げると、泥が粘土になる
        if let Some(clay) = tk.sh.blocks.default_of("minecraft:clay").map(|s| s.network_hash) {
            tk.set(top, clay);
        }
        return;
    }
    if r > 0.17578125 {
        return;
    }
    let Some((lr, _)) = tk.liquid(top) else { return };
    let K::Liquid { t, depth, .. } = tk.info(lr).k else { return };
    if depth != 8 {
        return;
    }
    let lava = t == Liq::Lava;
    if lava && r > 0.05859375 {
        return;
    }
    let mut tip = p;
    for _ in 0..11 {
        let below = [tip[0], tip[1] - 1, tip[2]];
        if !hang(tk, below) {
            break;
        }
        tip = below;
    }
    let tr = tk.get(tip);
    if state::get_s(&tk.sh.blocks, tr, "dripstone_thickness") != Some("tip") {
        return;
    }
    let mut q = tip;
    for _ in 0..11 {
        q[1] -= 1;
        let x = tk.get(q);
        if x == tk.air() {
            continue;
        }
        if x != UNLOADED && super::cauldron::is(tk, x) {
            tk.send_near(tip, crate::proto::packets::level_event(2028, [tip[0] as f32, tip[1] as f32, tip[2] as f32], if lava { 29 } else { 28 }));
            super::cauldron::drip(tk, q, lava);
        }
        return;
    }
}

/// 積もった雪: ブロックの光が 11 より明るいと 1 段ずつ溶ける（BDS 1.26.70.3 12/22: 4 段の雪の途中の 3・2・1 段を見た）
pub fn snow_random(tk: &mut Tk, p: [i32; 3]) {
    if light::block(tk, p) > 11 {
        let rid = tk.get(p);
        let h = state::get_i(&tk.sh.blocks, rid, "height").unwrap_or(0);
        let to = if h > 0 { state::set(&tk.sh.blocks, rid, &[("height", V::I(h - 1))]) } else { tk.air() };
        tk.set(p, to);
    }
}

// ---- 耕地 ----

/// 水があるか（BDS: 横 4 マス・同じ高さと 1 つ上の 9×2×9）。水源・流れる水（minecraft:flowing_water）・
/// 水を含んだブロック（2 層目の水）・泡の柱を数える。まわりに読めないチャンクがあれば None（乾かさない）
fn near_water(tk: &mut Tk, p: [i32; 3]) -> Option<bool> {
    let s = tk.sh;
    let mut ps = Vec::with_capacity(162);
    for dx in -4..=4 {
        for dz in -4..=4 {
            for dy in 0..=1 {
                let q = [p[0] + dx, p[1] + dy, p[2] + dz];
                if tk.w.y_ok(q[1]) {
                    ps.push(q);
                }
            }
        }
    }
    let mut out = vec![(s.air, s.air); ps.len()];
    let n = tk.w.layers_many(&ps, &mut out, &s.blocks, s.air, s.fallback_block);
    let water = |tk: &Tk, r: u32| matches!(tk.info(r).k, K::Liquid { t: Liq::Water, .. }) || (r != s.air && name(tk, r) == "bubble_column");
    if out.iter().any(|&(a, b)| water(tk, a) || water(tk, b)) {
        return Some(true);
    }
    (n == ps.len()).then_some(false)
}

/// 真上に雨が降っているか（地上の世界・降っている・空が見える・雨の降るバイオーム）
pub(super) fn rained_on(tk: &mut Tk, p: [i32; 3]) -> bool {
    if crate::game::dim::current() != 0 || !tk.sh.ws.weather.lock().unwrap().rain {
        return false;
    }
    let up = add(p, [0, 1, 0]);
    if !light::sees_sky(tk, up) {
        return false;
    }
    !crate::game::mobs::spawn::biome_tags_at(tk.sh, up).is_some_and(|t| t.iter().any(|x| matches!(x.as_str(), "frozen" | "desert" | "mesa" | "savanna" | "nether" | "the_end")))
}

/// 耕地を乾かさない作物（上にあれば水が無くても土に戻らない）
fn keeps_farmland(tk: &Tk, r: u32) -> bool {
    matches!(tk.info(r).k, K::Crop { .. } | K::Stem { .. }) || matches!(name(tk, r), "pitcher_crop" | "torchflower_crop")
}

pub fn farmland_random(tk: &mut Tk, p: [i32; 3], rid: u32) {
    let b = &tk.sh.blocks;
    let m = state::get_i(b, rid, "moisturized_amount").unwrap_or(0);
    let wet = match near_water(tk, p) {
        Some(true) => true,
        Some(false) => rained_on(tk, p),
        // まわりのチャンクが読めない: 水があるか分からないので変えない
        None => {
            if rained_on(tk, p) && m != 7 {
                let r = state::set(&tk.sh.blocks, rid, &[("moisturized_amount", V::I(7))]);
                tk.set(p, r);
            }
            return;
        }
    };
    if wet {
        if m != 7 {
            let r = state::set(&tk.sh.blocks, rid, &[("moisturized_amount", V::I(7))]);
            tk.set(p, r);
        }
        return;
    }
    if m > 0 {
        let r = state::set(&tk.sh.blocks, rid, &[("moisturized_amount", V::I(m - 1))]);
        tk.set(p, r);
        return;
    }
    let above = tk.get(add(p, [0, 1, 0]));
    if above != UNLOADED && !keeps_farmland(tk, above) {
        tk.set(p, tk.k.dirt);
    }
}

/// 上に固いブロック（下の面が固い）が置かれたら土に
pub fn farmland_neighbour(tk: &mut Tk, p: [i32; 3]) {
    let above = tk.get(add(p, [0, 1, 0]));
    if above != tk.air() && above != UNLOADED && tk.sh.tables.blocks.get(&above).is_some_and(|b| b.solid[0]) {
        tk.set(p, tk.k.dirt);
    }
}

// ---- サンゴ ----

/// 自分か 6 つの隣に水があるか（読めないマスは「ある」にして、チャンクの端で勝手に死なせない）
fn coral_wet(tk: &mut Tk, p: [i32; 3]) -> bool {
    let wet = |tk: &mut Tk, q: [i32; 3]| {
        let (a, b) = tk.layers(q);
        a == UNLOADED || [a, b].iter().any(|&r| matches!(tk.info(r).k, K::Liquid { t: super::kind::Liq::Water, .. }))
    };
    wet(tk, p) || super::FACES.iter().any(|f| wet(tk, add(p, *f)))
}

/// サンゴブロック: 水が無ければ死ぬ予約をする。BDS 1.26.70.3（12/23・bp/KaroB2fs・1 tick ごとに見た）: 隣の水を石に替えて 40 tick
/// （40 個のうち 37 個）・乾いた所に置いて 45 tick（40 個とも）で、ばらつかない。前は 40〜60 tick でばらばらに死んでいた
/// randomtickspeed 0 の台では死なせない（KDS はわざと。BDS はこのルールを見ない。ダンジョン・レッドゲートは 0 で、
/// 珊瑚洞の飾りの青いサンゴが 2 秒で灰色になっていた 12/23）
pub fn coral_dry(tk: &mut Tk, p: [i32; 3], rid: u32) {
    if crate::game::world_state::rule_int(&tk.sh.body.gamerules, "randomtickspeed", 1) > 0 && !coral_wet(tk, p) {
        tk.schedule(p, rid, 40);
    }
}

/// サンゴの草の隣が変わった: 4 tick あとに支えと水を見る（BDS 1.26.70.3 12/23・bp/KaroSmB・KaroLaC: 横や上に石を置くと 4 tick 後に死に、
/// 足元を抜くと 4 tick 後に消えた。置いただけでは死なない）。扇・壁の扇は水が無くなっても死なない（同じ場面で 160 tick そのまま・
/// 隣の水を石や空気に替えても同じ）。前はどちらも、隣が変わった tick に死んでいた
pub fn coral_plant(tk: &mut Tk, p: [i32; 3], rid: u32) {
    tk.schedule_once(p, rid, 4);
}

/// 水が無ければ、同じ形の死んだサンゴに（randomtickspeed 0 の台では死なせない。上の coral_dry と同じ KDS の決まり）
pub fn coral_dies(tk: &mut Tk, p: [i32; 3], rid: u32) {
    if !state::short(&tk.sh.blocks, rid).ends_with("_block") {
        tk.support(p, p);
        if tk.get(p) != rid {
            return;
        }
    }
    if crate::game::world_state::rule_int(&tk.sh.body.gamerules, "randomtickspeed", 1) <= 0 || coral_wet(tk, p) {
        return;
    }
    let b = &tk.sh.blocks;
    let Some(s) = b.by_hash(rid) else { return };
    let dead = format!("minecraft:dead_{}", s.name.trim_start_matches("minecraft:"));
    let st = s.states.clone();
    if let Some(r) = b.states.iter().find(|x| x.name == dead && x.states == st).map(|x| x.network_hash) {
        tk.set(p, r);
    }
}

// ---- つた ----

/// つたの向き（vine_direction_bits: 1 南・2 西・4 北・8 東）
const VINE: [([i32; 3], i32); 4] = [([0, 0, 1], 1), ([-1, 0, 0], 2), ([0, 0, -1], 4), ([1, 0, 0], 8)];

/// その面につたが付けるか（下の面・横の面が固い）
fn vine_hold(tk: &mut Tk, q: [i32; 3], from: [i32; 3]) -> bool {
    let r = tk.get(q);
    if r == tk.air() || r == UNLOADED {
        return false;
    }
    let face = FACES.iter().position(|f| *f == [-from[0], -from[1], -from[2]]).unwrap_or(0);
    tk.sh.tables.blocks.get(&r).map(|b| b.solid[face]).unwrap_or(true)
}

fn vine_bits(tk: &Tk, r: u32) -> i32 {
    state::get_i(&tk.sh.blocks, r, "vine_direction_bits").unwrap_or(0)
}

fn put_vine(tk: &mut Tk, p: [i32; 3], bits: i32) {
    if let Some(r) = state::of(&tk.sh.blocks, "minecraft:vine", &[("vine_direction_bits", V::I(bits))]) {
        tk.set(p, r);
    }
}

/// つた: 1/4 で 6 方向から 1 つ選び、横・上・下へ広がる（Java 26.4 の VineBlock.randomTick。横と上は 9×3×9 につたが 5 つ未満のとき）。
/// BDS 1.26.70.3（12/22・bp/Ticknt2day）: 壁に付いた 1 つが横にも伸びた（randomtickspeed 100・700 tick で 1 → 7、壁なし 2 → 18）。
/// 前の KDS は下へ伸びるだけで、壁いっぱいに広がらなかった
pub fn vine_random(tk: &mut Tk, p: [i32; 3], rid: u32) {
    if tk.rand(4) != 0 {
        return;
    }
    let bits = vine_bits(tk, rid);
    let d = tk.rand(6) as usize;
    let room = |tk: &mut Tk| {
        let mut n = 0;
        for dx in -4..=4 {
            for dy in -1..=1 {
                for dz in -4..=4 {
                    let r = tk.get(add(p, [dx, dy, dz]));
                    if r != tk.air() && tk.info(r).k == K::Vine {
                        n += 1;
                    }
                }
            }
        }
        n < 5
    };
    if d < 4 && bits & VINE[d].1 == 0 {
        if !room(tk) {
            return;
        }
        let (dir, bit) = VINE[d];
        let q = add(p, dir);
        let qr = tk.get(q);
        if qr != tk.air() {
            if vine_hold(tk, q, dir) {
                put_vine(tk, p, bits | bit);
            }
            return;
        }
        // 横隣（右回り・左回り）
        let side = [VINE[(d + 1) % 4], VINE[(d + 3) % 4]];
        for (sd, sb) in side {
            if bits & sb != 0 && vine_hold(tk, add(q, sd), sd) {
                return put_vine(tk, q, sb);
            }
        }
        let (od, ob) = VINE[(d + 2) % 4];
        for (sd, sb) in side {
            let c = add(q, sd);
            if bits & sb != 0 && tk.get(c) == tk.air() && vine_hold(tk, add(p, sd), od) {
                return put_vine(tk, c, ob);
            }
        }
        return;
    }
    if d == 4 && p[1] + 1 < crate::world::terrain_gen::y_cur().1 {
        let up = add(p, [0, 1, 0]);
        if tk.get(up) == tk.air() {
            if !room(tk) {
                return;
            }
            let mut nb = 0;
            for (hd, hb) in VINE {
                if bits & hb != 0 && tk.rand(2) == 0 && vine_hold(tk, add(up, hd), hd) {
                    nb |= hb;
                }
            }
            if nb != 0 {
                put_vine(tk, up, nb);
            }
            return;
        }
    }
    let below = add(p, [0, -1, 0]);
    let br = tk.get(below);
    let cur = if br == tk.air() {
        0
    } else if br != UNLOADED && tk.info(br).k == K::Vine {
        vine_bits(tk, br)
    } else {
        return;
    };
    let mut nb = cur;
    for (_, hb) in VINE {
        if tk.rand(2) == 0 && bits & hb != 0 {
            nb |= hb;
        }
    }
    if nb != cur {
        put_vine(tk, below, nb);
    }
}

// ---- 火 ----

fn fire_tick_on(tk: &Tk) -> bool {
    match tk.sh.body.gamerules.get("dofiretick") {
        Some(crate::game::survival::RuleValue::Bool(b)) => b,
        Some(crate::game::survival::RuleValue::Int(i)) => i != 0,
        None => true,
    }
}

fn flame(tk: &mut Tk, p: [i32; 3]) -> Option<[i32; 3]> {
    let r = tk.get(p);
    tk.info(r).flame
}

/// 燃えやすい（燃え広がりが 0 より大きい）
fn flammable(tk: &mut Tk, p: [i32; 3]) -> bool {
    flame(tk, p).is_some_and(|f| f[0] > 0)
}

fn neighbours_flammable(tk: &mut Tk, p: [i32; 3]) -> bool {
    FACES.iter().any(|&f| flammable(tk, add(p, f)))
}

fn raining_around(tk: &mut Tk, p: [i32; 3]) -> bool {
    if !tk.sh.ws.weather.lock().unwrap().rain {
        return false;
    }
    if light::sees_sky(tk, p) {
        return true;
    }
    HORIZ.iter().any(|&d| light::sees_sky(tk, add(p, d)))
}

fn top_solid(tk: &mut Tk, p: [i32; 3]) -> bool {
    let r = tk.get(p);
    r != tk.air() && r != UNLOADED && tk.sh.tables.blocks.get(&r).map(|b| b.solid[1]).unwrap_or(true)
}

/// 火のつながり（minecraft:connection_*。下が燃えるか固ければ全部 0）
fn with_connections(tk: &mut Tk, p: [i32; 3], fire: u32) -> u32 {
    if name(tk, fire) != "fire" {
        return fire;
    }
    let below = add(p, [0, -1, 0]);
    let grounded = flammable(tk, below) || top_solid(tk, below);
    let c = |tk: &mut Tk, d: [i32; 3]| !grounded && flammable(tk, add(p, d));
    let (n, e, s, w, u) = (c(tk, [0, 0, -1]), c(tk, [1, 0, 0]), c(tk, [0, 0, 1]), c(tk, [-1, 0, 0]), c(tk, [0, 1, 0]));
    state::set(
        &tk.sh.blocks,
        fire,
        &[
            ("minecraft:connection_north", V::B(n)),
            ("minecraft:connection_east", V::B(e)),
            ("minecraft:connection_south", V::B(s)),
            ("minecraft:connection_west", V::B(w)),
            ("minecraft:connection_up", V::B(u)),
        ],
    )
}

fn fire_age(tk: &Tk, r: u32) -> i32 {
    state::get_i(&tk.sh.blocks, r, "age").unwrap_or(0)
}

fn fire_delay(tk: &mut Tk) -> u64 {
    30 + tk.rand(10) as u64
}

/// 火の tick（予約・ランダムどちらも。dragonfly の Fire.tick）
pub fn fire_tick(tk: &mut Tk, p: [i32; 3], rid: u32) {
    if tk.info(rid).k == K::SoulFire || !fire_tick_on(tk) {
        return;
    }
    let below = add(p, [0, -1, 0]);
    let br = tk.get(below);
    let infinite = matches!(name(tk, br), "netherrack" | "magma");
    let age = fire_age(tk, rid);
    if !infinite && (20 + age * 3) > tk.rand(100) as i32 && raining_around(tk, p) {
        tk.set(p, tk.air());
        return;
    }
    let mut me = rid;
    let mut age = age;
    if age < 15 && tk.rand(3) == 0 {
        age += 1;
        me = state::set(&tk.sh.blocks, rid, &[("age", V::I(age))]);
        tk.set(p, me);
    }
    let d = fire_delay(tk);
    tk.schedule(p, me, d);
    if !infinite {
        let br = tk.get(below);
        if matches!(tk.info(br).k, K::Liquid { t: Liq::Water, .. }) {
            tk.set(p, tk.air());
            return;
        }
        if !neighbours_flammable(tk, p) {
            if !top_solid(tk, below) || age > 3 {
                tk.set(p, tk.air());
            }
            return;
        }
        if !flammable(tk, below) && age == 15 && tk.rand(4) == 0 {
            tk.set(p, tk.air());
            return;
        }
    }
    // 隣を燃やす
    for f in FACES {
        let bound = if f[1] != 0 { 300 } else { 250 };
        burn(tk, p, add(p, f), age, bound);
    }
    // 周りへ広がる
    let inc = match tk.sh.body.difficulty() {
        0 => 0,
        1 => 7,
        2 => 14,
        _ => 21,
    };
    for y in -1..=4 {
        let bound = 100 + if y > 1 { (y - 1) * 100 } else { 0 };
        for x in -1..=1 {
            for z in -1..=1 {
                if x == 0 && y == 0 && z == 0 {
                    continue;
                }
                let bp = add(p, [x, y, z]);
                if tk.get(bp) != tk.air() {
                    continue;
                }
                let mut enc = 0;
                for f in FACES {
                    if let Some(fl) = flame(tk, add(bp, f)) {
                        enc = enc.max(fl[0]);
                    }
                }
                if enc <= 0 {
                    continue;
                }
                let max_chance = (enc + 40 + inc) / (age + 30);
                if max_chance > 0 && tk.rand(bound as u32) as i32 <= max_chance && !raining_around(tk, bp) {
                    spread(tk, bp, age);
                }
            }
        }
    }
}

fn burn(tk: &mut Tk, _from: [i32; 3], to: [i32; 3], age: i32, bound: u32) {
    let Some(fl) = flame(tk, to) else { return };
    if (tk.rand(bound) as i32) < fl[1] {
        // TNT は燃え尽きずに火がつく（Java の FireBlock.checkBurnOut）
        let r = tk.get(to);
        if crate::game::mobs::tnt::is_tnt(tk.sh, r) {
            // tntexplodes が false なら燃えも火がつきもしない（BDS で 20 秒置いても TNT のまま）
            if !crate::game::mobs::tnt::ignites(tk.sh) {
                return;
            }
            tk.set(to, tk.air());
            let sh = tk.sh;
            crate::game::mobs::tnt::spawn_at_block(&mut tk.ents.mobs, sh, tk.sessions, tk.out, tk.rng, to, crate::game::mobs::tnt::FUSE);
            return;
        }
        if (tk.rand((age + 10) as u32) as i32) < 5 && !raining_around(tk, to) {
            spread(tk, to, age);
            return;
        }
        tk.set(to, tk.air());
    }
}

fn spread(tk: &mut Tk, to: [i32; 3], age: i32) {
    let a = (age + tk.rand(5) as i32 / 4).min(15);
    let Some(f) = state::of(&tk.sh.blocks, "minecraft:fire", &[("age", V::I(a))]) else { return };
    // 燃えるブロックの所に置くときは、先に消してから（つながりを周りで決める）
    let r = tk.get(to);
    if r != tk.air() {
        tk.set(to, tk.air());
    }
    let f = with_connections(tk, to, f);
    tk.set(to, f);
    // 黒曜石の枠の中ならネザーゲートを開く（BDS 1.26.70.3: 延焼の火でも開いた）
    if super::use_item::light_portal(tk, to) {
        return;
    }
    let d = fire_delay(tk);
    tk.schedule(to, f, d);
}

/// 火をつける（溶岩から。dragonfly の Fire.Start）
pub fn start_fire(tk: &mut Tk, p: [i32; 3]) {
    let r = tk.get(p);
    if !(r == tk.air() || matches!(name(tk, r), "short_grass" | "fern")) {
        return;
    }
    // 耕地・土の道・銅のゴーレムの像の上には火が残らない（BDS 1.26.70.3 の火打石 12/22）
    let under = tk.get(add(p, [0, -1, 0]));
    let bare = matches!(name(tk, under), n if matches!(n, "farmland" | "grass_path") || n.ends_with("copper_golem_statue"));
    if !(!bare && top_solid(tk, add(p, [0, -1, 0])) || neighbours_flammable(tk, p)) {
        // 支えの無い空中でも、黒曜石の枠の中ならネザーゲートは開く（運営の BDS 試験 12/15: 空中でも火がつくとゲートが開通した）
        super::use_item::light_portal(tk, p);
        return;
    }
    place_lava_fire(tk, p);
}

/// 溶岩の火を置く（支えの確かめなし）
fn place_lava_fire(tk: &mut Tk, p: [i32; 3]) {
    // ソウルサンド・ソウルソイルの上は青い火（BDS 1.26.70.3: ソウルソイルに火打石で soul_fire）
    let below = tk.get(add(p, [0, -1, 0]));
    let soul = matches!(name(tk, below), "soul_sand" | "soul_soil").then(|| state::of(&tk.sh.blocks, "minecraft:soul_fire", &[("age", V::I(0))])).flatten();
    let f = soul.unwrap_or_else(|| with_connections(tk, p, tk.k.fire));
    tk.set(p, f);
    if soul.is_some() {
        return;
    }
    // 黒曜石の枠の中ならネザーゲートを開く（溶岩からの着火・ディスペンサーの火打石など。火打石を手で使ったときは use_item.rs が先に開く）
    if super::use_item::light_portal(tk, p) {
        return;
    }
    let d = fire_delay(tk);
    tk.schedule(p, f, d);
}

/// 火の隣が変わった（dragonfly の Fire.NeighbourUpdateTick）。置かれたばかりなら予約する。
pub fn fire_neighbour(tk: &mut Tk, p: [i32; 3], changed: [i32; 3], rid: u32) {
    // 黒曜石の枠の中に火が置かれたらネザーゲートを開く（BDS 1.26.70.3: setblock fire でも開いた。ディスペンサー・火の玉・コマンド）
    if tk.info(rid).k == K::Fire && tk.get(p) == rid && super::use_item::light_portal(tk, p) {
        return;
    }
    let below_p = add(p, [0, -1, 0]);
    let below = tk.get(below_p);
    let soul = tk.info(rid).k == K::SoulFire;
    let bi = tk.info(below);
    if !fire_floor(tk, below) && (!neighbours_flammable(tk, p) || soul) {
        tk.set(p, tk.air());
        return;
    }
    let bn = name(tk, below);
    if matches!(bn, "soul_sand" | "soul_soil") {
        if !soul {
            if let Some(sf) = state::of(&tk.sh.blocks, "minecraft:soul_fire", &[("age", V::I(fire_age(tk, rid)))]) {
                tk.set(p, sf);
            }
        }
        return;
    }
    if matches!(bi.k, K::Liquid { t: Liq::Water, .. }) && changed == p {
        tk.set(p, tk.air());
        return;
    }
    if soul {
        tk.set(p, tk.air());
        return;
    }
    let upd = with_connections(tk, p, rid);
    if upd != rid {
        tk.set(p, upd);
    }
    if changed == p || upd != rid {
        let d = fire_delay(tk);
        tk.schedule(p, upd, d);
    }
}

/// 火が乗っていられる床か: 上の面が固い（BDS 1.26.70.3 12/22・bp/Tickmx: ガラスの上は残り、下付きハーフの上は残らない。
/// 前は光を通さないブロックだけで、ガラスの上の火は隣が変わると消えた）
fn fire_floor(tk: &Tk, below: u32) -> bool {
    below != tk.air() && (below == UNLOADED || tk.sh.tables.blocks.get(&below).map(|b| b.solid[1]).unwrap_or(true))
}

/// コマンド・スクリプトが置いた火: 魂の砂・土の上なら魂の火に、ほかは燃え方の予約を入れる
pub fn fire_placed(tk: &mut Tk, p: [i32; 3], rid: u32) {
    let below = tk.get(add(p, [0, -1, 0]));
    if matches!(name(tk, below), "soul_sand" | "soul_soil") {
        if let Some(sf) = state::of(&tk.sh.blocks, "minecraft:soul_fire", &[("age", V::I(fire_age(tk, rid)))]) {
            tk.set(p, sf);
        }
        return;
    }
    // 燃える物も固い上面も無い所・魂の土でない所の魂の火は、置いた tick に消える（BDS 1.26.70.3 12/22・bp/Tickmx）
    if !fire_floor(tk, below) && !neighbours_flammable(tk, p) {
        tk.set(p, tk.air());
        return;
    }
    let d = fire_delay(tk);
    tk.schedule(p, rid, d);
}

/// 溶岩の隣が変わった: 真上の空気に半分の確率で火をつける（BDS 1.26.70.3: 溶岩の上の空気に燃える隣があると、
/// 隣の更新のたびに約 50% で火が出た。オブザーバーに接した溶岩が「tick ごとに引火しやすい」ピグリントラップの着火装置の正体。
/// randomtickspeed 0 では更新の無い溶岩は 20 秒で 1 度も火を出さなかった）
pub fn lava_neighbour(tk: &mut Tk, p: [i32; 3]) {
    if !fire_tick_on(tk) {
        return;
    }
    // 運営の指定（12/15）: 『溶岩、木のボタン、空気』が水平に並ぶとき、溶岩の隣の更新のたびに、ボタンの溶岩と反対側と両脇の空気に火が着く。
    // 黒曜石の枠の中の空気に火が着けば、ネザーゲートが開く（支えの無い空中でも開く。place_lava_fire が light_portal を呼ぶ）。
    for &d in &HORIZ {
        let b = add(p, d);
        if !flame(tk, b).is_some_and(|fl| fl[2] != 0) {
            continue;
        }
        let side = if d[0] != 0 { [0, 0, 1] } else { [1, 0, 0] };
        for t in [add(b, d), add(b, side), add(b, [-side[0], 0, -side[2]])] {
            if tk.get(t) == tk.air() && tk.rand(2) == 0 {
                place_lava_fire(tk, t);
            }
        }
    }
    // 溶岩の斜め上の 1 段上のセル（y+1・±1）で、燃える物（木のボタンなど）に接する空気にも火が出る
    // （BDS 1.26.70.3 の実測 12/15・運営の装置: 溶岩の 1 段上の斜めにある床の木のボタンの両脇に火が着いた。真上には出ない）。
    // ボタンの真上の火は支えが無く一瞬で消える（300 回の更新で 180 回・ログには空気だけ）→ 枠の中なら着火だけ。
    // 床の上のセル（ボタンの脇）は約 1/14 の更新で着き、残る。枠の中の空気も同じ（黒曜石の床が支え）。
    for dx in -1..=1 {
        for dz in -1..=1 {
            if dx == 0 && dz == 0 {
                continue;
            }
            let q = add(p, [dx, 1, dz]);
            if tk.get(q) != tk.air() || !FACES.iter().any(|&f| flame(tk, add(q, f)).is_some_and(|fl| fl[2] != 0)) {
                continue;
            }
            let below_flam = flame(tk, add(q, [0, -1, 0])).is_some_and(|fl| fl[2] != 0);
            if below_flam {
                if tk.rand(10) < 3 {
                    super::use_item::light_portal(tk, q);
                }
            } else if tk.rand(14) == 0 {
                if top_solid(tk, add(q, [0, -1, 0])) {
                    place_lava_fire(tk, q);
                } else {
                    super::use_item::light_portal(tk, q);
                }
            }
        }
    }
    if tk.rand(2) != 0 {
        return;
    }
    let pos = add(p, [0, 1, 0]);
    if tk.get(pos) == tk.air() && FACES.iter().any(|&f| flame(tk, add(pos, f)).is_some_and(|f| f[2] != 0)) {
        start_fire(tk, pos);
    }
}

/// 溶岩のランダム tick: 周りに火をつける（dragonfly の Lava.RandomTick）
pub fn lava_random(tk: &mut Tk, p: [i32; 3]) {
    if !fire_tick_on(tk) {
        return;
    }
    let lava_flammable = |tk: &mut Tk, q: [i32; 3]| flame(tk, q).is_some_and(|f| f[2] != 0);
    let i = tk.rand(3);
    let mut pos = p;
    if i > 0 {
        for _ in 0..i {
            pos = add(pos, [tk.rand(3) as i32 - 1, 1, tk.rand(3) as i32 - 1]);
            if tk.get(pos) == tk.air() && FACES.iter().any(|&f| lava_flammable(tk, add(pos, f))) {
                start_fire(tk, pos);
            }
        }
    } else {
        for _ in 0..3 {
            pos = add(pos, [tk.rand(3) as i32 - 1, 0, tk.rand(3) as i32 - 1]);
            if tk.get(add(pos, [0, 1, 0])) == tk.air() && lava_flammable(tk, pos) && flame(tk, pos).is_some_and(|f| f[0] > 0) {
                start_fire(tk, add(pos, [0, 1, 0]));
            }
        }
    }
}
