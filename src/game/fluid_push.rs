//! 流れる水がエンティティを押す（落ちている物・経験値のオーブ。12/14 Earth「落ちた物が水流で流れない」）。
//! 前の KDS は水を見ておらず、仕分け機・水流の回収路で物が止まっていた。
//!
//! 流れの向きはバニラ（Java の FlowingFluid.getFlow と同じ形。統合版も同じ向きになる）:
//! 横の 4 マスの水の高さとの差を向きごとに足す。隣が水でなく通れるなら、その下の水の高さ − 8/9 と比べる（落ち口へ向かう）。
//! 落ちる水（liquid_depth の 8 の位）は、横が固い面なら真下へ強く押す。最後に長さ 1 にする。
//! 高さは 水源 8/9・流れ (8 − 段)/9（段 = liquid_depth の下 3 ビット）・落ちる水 8/9。
//! 押す強さ・水の中の動き（浮き・抵抗）は BDS 1.26.70.3 で測った値（tools/use-cmp/waterflow.py）。

use super::session::Shared;
use super::survival::Kind;

/// 1 マスの水の高さ（水でなければ None）。上も水なら 1（Java の getHeight と同じ）
fn height(sh: &Shared, get: &mut impl FnMut([i32; 3]) -> u32, p: [i32; 3]) -> Option<f32> {
    let d = match sh.body.kinds.get(&get(p)) {
        Some(Kind::Water(d)) => *d,
        _ => return None,
    };
    Some(own_height(d))
}

fn own_height(d: u8) -> f32 {
    if d >= 8 {
        8.0 / 9.0
    } else {
        (8 - (d & 7)) as f32 / 9.0
    }
}

/// 上も水なら 1（水面の高さを見るとき）
fn surface(sh: &Shared, get: &mut impl FnMut([i32; 3]) -> u32, p: [i32; 3]) -> Option<f32> {
    let h = height(sh, get, p)?;
    Some(if height(sh, get, [p[0], p[1] + 1, p[2]]).is_some() { 1.0 } else { h })
}

/// 2 層のマスの水の見方: 1 層目が水でなく、通れる物（ボタン・看板など、当たりの箱が無い）で、2 層目が水なら 2 層目（水を含んだブロック）。
/// 前は 1 層目しか見ておらず、ボタンに水を含ませた水源・水路の始まりが「水でない」ことになり、そこで物が流れず、
/// 隣の水も流れの向きを誤っていた（12/16 運営「水流の始まりの水で流れない」。BDS では動く）
pub fn merge(sh: &Shared, l: (u32, u32)) -> u32 {
    if matches!(sh.body.kinds.get(&l.0), Some(Kind::Water(_))) {
        return l.0;
    }
    // 当たりの箱がある物（閉じたフェンスゲート・ハーフ・階段・柵など）も、丸ごとのブロックでなければ 2 層目の水を見る。
    // 箱の外の水の部分は流れる（物の体は箱で止まるので、箱の中へは入らない）。前は当たりの箱があると水なしにしていて、
    // 水を入れたフェンスゲートのマスだけ物が流れなかった（12/17 運営「フェンスゲートの当たり判定以外の水のある部分全てに水流の判定があるはず」）
    if matches!(sh.body.kinds.get(&l.1), Some(Kind::Water(_))) && !full_cube(sh, l.0) {
        l.1
    } else {
        l.0
    }
}

/// 当たりの箱が 1 マス丸ごとか
fn full_cube(sh: &Shared, r: u32) -> bool {
    sh.tables.blocks.get(&r).is_some_and(|b| b.boxes.len() == 1 && b.boxes[0] == [0.0, 0.0, 0.0, 1.0, 1.0, 1.0])
}

fn blocks_motion(sh: &Shared, r: u32) -> bool {
    r != sh.air && sh.tables.blocks.get(&r).is_none_or(|b| !b.boxes.is_empty())
}

/// そのマスの水の流れの向き（長さ 1・水が無い/平らなら 0）
pub fn flow(sh: &Shared, get: &mut impl FnMut([i32; 3]) -> u32, p: [i32; 3]) -> [f32; 3] {
    let own_rid = get(p);
    let d = match sh.body.kinds.get(&own_rid) {
        Some(Kind::Water(d)) => *d,
        _ => return [0.0; 3],
    };
    let own = own_height(d);
    let mut v = [0.0f32; 3];
    const DIRS: [[i32; 2]; 4] = [[0, -1], [0, 1], [-1, 0], [1, 0]];
    // まわりが全部同じ水（池・海・溶岩の海の中）なら平ら。下の計算でも 0 になる（1 マスずつ種類を引かずに済ませる）
    if d < 8 && DIRS.iter().all(|[dx, dz]| get([p[0] + dx, p[1], p[2] + dz]) == own_rid) {
        return v;
    }
    for [dx, dz] in DIRS {
        let q = [p[0] + dx, p[1], p[2] + dz];
        let g = match height(sh, get, q) {
            Some(h) => own - h,
            None => {
                let r = get(q);
                // 隣が水でない固い物なら押さない。通れるなら、その下の水へ落ちていく
                if blocks_motion(sh, r) || sh.body.kinds.get(&r).is_some_and(|k| matches!(k, Kind::Lava)) {
                    0.0
                } else {
                    match height(sh, get, [q[0], q[1] - 1, q[2]]) {
                        Some(h) => own - (h - 8.0 / 9.0),
                        None => 0.0,
                    }
                }
            }
        };
        v[0] += dx as f32 * g;
        v[2] += dz as f32 * g;
    }
    if d >= 8 {
        for [dx, dz] in DIRS {
            let q = [p[0] + dx, p[1], p[2] + dz];
            if blocks_motion(sh, get(q)) || blocks_motion(sh, get([q[0], q[1] + 1, q[2]])) {
                v = norm(v);
                v[1] -= 6.0;
                break;
            }
        }
    }
    norm(v)
}

fn norm(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l < 1e-4 {
        [0.0; 3]
    } else {
        [v[0] / l, v[1] / l, v[2] / l]
    }
}

/// 体（下の端 min・幅の半分 half・高さ h）が水に入っている深さ（水面 − 体の下端。入っていなければ 0）と、押す向き（長さ 1）。
/// Java の updateFluidHeightAndDoFluidPushing と同じく、体に触れる水のマスの流れを足して数で割る（浅い所は深さを掛ける）。
pub fn push(sh: &Shared, get: &mut impl FnMut([i32; 3]) -> u32, center: [f32; 3], half: f32, bottom: f32, h: f32) -> (f32, [f32; 3]) {
    let e = 0.001;
    let (x0, x1) = ((center[0] - half + e).floor() as i32, (center[0] + half - e).floor() as i32);
    let (z0, z1) = ((center[2] - half + e).floor() as i32, (center[2] + half - e).floor() as i32);
    let (y0, y1) = ((bottom + e).floor() as i32, (bottom + h - e).floor() as i32);
    let mut depth = 0.0f32;
    let mut sum = [0.0f32; 3];
    let mut n = 0;
    for x in x0..=x1 {
        for z in z0..=z1 {
            for y in y0..=y1 {
                let Some(top) = surface(sh, get, [x, y, z]) else { continue };
                let top = y as f32 + top;
                if top < bottom {
                    continue;
                }
                let dd = top - bottom;
                depth = depth.max(dd);
                let mut f = flow(sh, get, [x, y, z]);
                if dd < 0.4 {
                    f = [f[0] * dd, f[1] * dd, f[2] * dd];
                }
                sum = [sum[0] + f[0], sum[1] + f[1], sum[2] + f[2]];
                n += 1;
            }
        }
    }
    if n > 0 {
        sum = [sum[0] / n as f32, sum[1] / n as f32, sum[2] / n as f32];
    }
    (depth, norm(sum))
}

/// 体の箱（push と同じ 0.001 内側）が掛かるマスのどれかが水か（安い下見。水が無ければ push を呼ばない）。
/// 前は真ん中の列（下の端と真ん中の高さ）しか見ておらず、真ん中が水の外へ出た物は、箱の端がまだ水に掛かっていても押されなかった。
/// 12/19 #1593 資源1 46746,67,-17987: 水路（段 7）の終わりに上付きハーフがあり、その下を抜けて 1 段下の水へ落ちる回収路で、
/// 物の真ん中がハーフの下（水なし）に入った所で押しが止まり、箱の端 0.06 が水路の床の草に乗ったまま止まって詰まっていた。
/// BDS 1.26.70.3 は同じ形（本番の区域から写した）で、物がハーフの下を抜けて下の水へ落ちる（ticket-ops/incident-1593-1594）。
/// Java の Entity.updateFluidHeightAndDoFluidPushing も体の箱（0.001 内側）に掛かる全部のマスの水を見る
pub fn touching(sh: &Shared, get: &mut impl FnMut([i32; 3]) -> u32, center: [f32; 3], half: f32, bottom: f32, h: f32) -> bool {
    let e = 0.001;
    let (x0, x1) = ((center[0] - half + e).floor() as i32, (center[0] + half - e).floor() as i32);
    let (z0, z1) = ((center[2] - half + e).floor() as i32, (center[2] + half - e).floor() as i32);
    let (y0, y1) = ((bottom + e).floor() as i32, (bottom + h - e).floor() as i32);
    for x in x0..=x1 {
        for z in z0..=z1 {
            for y in y0..=y1 {
                if matches!(sh.body.kinds.get(&get([x, y, z])), Some(Kind::Water(_))) {
                    return true;
                }
            }
        }
    }
    false
}

/// これより深く沈んでいれば浮く（BDS の水路の底で、段 5（水の高さ 3/9）までは浮き、段 6（2/9）・段 7 では底を流れた）。
/// 12/24 BDS（bp/KaroAs3）: 水源の水面では、体の下端がブロックの上の端より 0.375 低くなるまで（8/9 の面から 0.264）は、ふつうに落ちる。前は 0.25
pub const FLOAT_DEPTH: f32 = 0.2639;
/// 溶岩はこれより深ければ浮く（同じ測り: 体の下端がブロックの上の端より 0.125 低い所から＝8/9 の面から 0.014）
pub const LAVA_FLOAT: f32 = 0.0139;
/// 浮く強さ（1 tick に足す上向きの速さ。BDS 1.26.70.3 12/24 bp/KaroAs3: 1 tick の動き d は d' = 0.98 × 0.99 × d + 0.001095。水も溶岩も同じ）
pub const ITEM_BUOY: f32 = 0.001095;
/// 流れが押す強さ（1 tick に足す速さ。BDS の水路で 0.0140〜0.0142 と測れた）
pub const ITEM_PUSH: f32 = 0.014;

/// 流れる溶岩がモブを運ぶ速さ（1 tick。BDS 1.26.70.3・12/22 #1545 ブレイズトラップ: ネザーの流れる溶岩の上のブレイズ・ゾンビピグリンは
/// 流れの向きへ 1 tick に 0.0070）。前は溶岩が押さず、溶岩で穴へ集めるトラップでは湧いたモブが溶岩の上に止まったままだった
pub const LAVA_SPEED: f32 = 0.007;

/// 溶岩のブロック → 同じ深さの水（流れの向きの式 flow・push を溶岩にも使うための読み替え）
fn lava_as_water(sh: &Shared) -> &'static crate::game::redstone::kind::Map<u32, u32> {
    static T: std::sync::OnceLock<crate::game::redstone::kind::Map<u32, u32>> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let depth = |r: u32| super::blocks::state::get_i(&sh.blocks, r, "liquid_depth").unwrap_or(0);
        let water: std::collections::HashMap<i32, u32> = sh.blocks.states.iter().filter(|b| b.name == "minecraft:water").map(|b| (depth(b.network_hash), b.network_hash)).collect();
        sh.blocks.states.iter().filter(|b| matches!(b.name.as_str(), "minecraft:lava" | "minecraft:flowing_lava")).filter_map(|b| Some((b.network_hash, *water.get(&depth(b.network_hash))?))).collect()
    })
}

/// 落ちている物の push。深さは、体の上の端のマスの上にも水が続いていれば、その水面まで数える。
/// push は体の箱が掛かるマスしか見ないので、体（高さ 0.25）がマスの上の端のすぐ下にちょうど収まると深さが 0.25〜0.264 になり、
/// 浅い所（FLOAT_DEPTH）と見て重力で落としていた ＝ 深い水で、マスの境目ごとに押し戻されて浮き上がれなかった
/// （BDS 1.26.70.3 12/26 KaroIt5: 深さ 4 の水の底に出した物は、水面まで浮いて隣の水へ出る）
pub fn push_item(sh: &Shared, get: &mut impl FnMut([i32; 3]) -> u32, center: [f32; 3], half: f32, bottom: f32, h: f32) -> (f32, [f32; 3]) {
    let (depth, f) = push(sh, get, center, half, bottom, h);
    if depth <= 0.0 || depth > FLOAT_DEPTH {
        return (depth, f);
    }
    // 上の端のマスが水面でない（面が 1.0 ＝ 上も水）ときだけ、1 つ上の水面までにする
    let e = 0.001;
    let y = (bottom + h - e).floor() as i32;
    let mut deep = depth;
    for x in (center[0] - half + e).floor() as i32..=(center[0] + half - e).floor() as i32 {
        for z in (center[2] - half + e).floor() as i32..=(center[2] + half - e).floor() as i32 {
            if surface(sh, get, [x, y, z]) == Some(1.0) {
                if let Some(t) = surface(sh, get, [x, y + 1, z]) {
                    deep = deep.max((y + 1) as f32 + t - bottom);
                }
            }
        }
    }
    (deep, f)
}

/// 溶岩に入っている深さ（溶岩の面 − 体の下端。入っていなければ 0）。引数は push と同じ
pub fn lava_depth(sh: &Shared, get: &mut impl FnMut([i32; 3]) -> u32, center: [f32; 3], half: f32, bottom: f32, h: f32) -> f32 {
    let e = 0.001;
    let (x0, x1) = ((center[0] - half + e).floor() as i32, (center[0] + half - e).floor() as i32);
    let (z0, z1) = ((center[2] - half + e).floor() as i32, (center[2] + half - e).floor() as i32);
    let (y0, y1) = ((bottom + e).floor() as i32, (bottom + h - e).floor() as i32);
    let mut depth = 0.0f32;
    for x in x0..=x1 {
        for z in z0..=z1 {
            for y in y0..=y1 {
                if let Some(top) = lava_surface(sh, get, [x, y, z]) {
                    depth = depth.max(y as f32 + top - bottom);
                    // 上にも溶岩が続いていれば、その面まで（push_item と同じ）
                    if y == y1 && top == 1.0 {
                        if let Some(t) = lava_surface(sh, get, [x, y + 1, z]) {
                            depth = depth.max((y + 1) as f32 + t - bottom);
                        }
                    }
                }
            }
        }
    }
    depth
}

/// 溶岩のマスの面の高さ（水の surface と同じ。上も溶岩なら 1）
fn lava_surface(sh: &Shared, get: &mut impl FnMut([i32; 3]) -> u32, p: [i32; 3]) -> Option<f32> {
    let r = get(p);
    if !matches!(sh.body.kinds.get(&r), Some(Kind::Lava)) {
        return None;
    }
    if matches!(sh.body.kinds.get(&get([p[0], p[1] + 1, p[2]])), Some(Kind::Lava)) {
        return Some(1.0);
    }
    Some(own_height(super::blocks::state::get_i(&sh.blocks, r, "liquid_depth").unwrap_or(0).clamp(0, 15) as u8))
}

/// 落ちている物と経験値の玉を燃やすマスに、体の箱（下の端 lo・上の端 hi）が掛かっているか。戻り値は 1 tick の傷（落ちている物の体力は 5・玉はどれでも 1 tick）。
/// BDS 1.26.70.3（12/24 bp/KaroAs2・KaroAs3）: 火は 3 tick・魂の火は 2 tick・溶岩は 3 tick で消え、火の真ん中から横へ 0.6 の物も燃える。焚き火とマグマブロックでは
/// 燃えない。前は真ん中の列だけを見ていて、火の端の物が残り、火は 5 tick・溶岩は 1 tick だった
pub fn burns(sh: &Shared, get: &mut impl FnMut([i32; 3]) -> u32, lo: [f32; 3], hi: [f32; 3]) -> f32 {
    let e = 0.001;
    let (a, b) = (lo.map(|v| (v + e).floor() as i32), hi.map(|v| (v - e).floor() as i32));
    let mid = [((lo[0] + hi[0]) * 0.5).floor() as i32, ((lo[2] + hi[2]) * 0.5).floor() as i32];
    let mut dmg = 0.0f32;
    for x in a[0]..=b[0] {
        for z in a[2]..=b[2] {
            for y in a[1]..=b[1] {
                match sh.body.kinds.get(&get([x, y, z])) {
                    Some(Kind::Fire(k)) => dmg = dmg.max(if *k > 1.0 { 3.0 } else { 2.0 }),
                    Some(Kind::Lava) if lava_surface(sh, get, [x, y, z]).is_some_and(|top| y as f32 + top - lo[1] > LAVA_FLOAT) => dmg = dmg.max(2.0),
                    // 溶岩の入った大釜も溶岩と同じ（wiki Cauldron「Entities in a lava cauldron take damage as if in lava」・
                    // Java LavaCauldronBlock.entityInside。12/20 まで見ておらず、大釜に投げ入れた物が消えなかった）
                    Some(Kind::CauldronLava) if mid == [x, z] => dmg = dmg.max(2.0),
                    _ => {}
                }
            }
        }
    }
    dmg
}

/// 溶岩の流れの向き（長さ 1。溶岩に触れていない・平らなら None）。引数は push と同じ
pub fn lava_flow(sh: &Shared, get: &mut impl FnMut([i32; 3]) -> u32, center: [f32; 3], half: f32, h: f32) -> Option<[f32; 3]> {
    let t = lava_as_water(sh);
    let mut g = |p: [i32; 3]| {
        let r = get(p);
        t.get(&r).copied().unwrap_or(r)
    };
    let (depth, f) = push(sh, &mut g, center, half, center[1], h);
    (depth > 0.0 && f != [0.0; 3]).then_some(f)
}

/// 落ちている物の、水の中の 1 tick（動かす前・前の tick の摩擦のあと）。深さ depth・流れの向き f（長さ 1）。
/// 沈んでいれば水の抵抗 0.99 と浮き、浅ければふつうの重力。どちらでも流れに押される。
/// BDS の水路（tools/use-cmp/waterflow.py）: 浮いている物の 1 tick の動き d は d' = 0.98 × 0.99 × d + 0.014、
/// 底を流れる物は d' = 0.6 × 0.98 × d + 0.014（落ち着くと 0.034）
pub fn item_in_water(vel: &mut [f32; 3], depth: f32, f: [f32; 3]) {
    if depth > FLOAT_DEPTH {
        // 縦も 0.99 倍（12/24 bp/KaroAs3。前は横だけで、上がるのも沈むのも BDS より速かった）
        *vel = vel.map(|v| v * 0.99);
        if vel[1] < 0.06 {
            vel[1] += ITEM_BUOY;
        }
    } else {
        vel[1] -= 0.04;
    }
    add_push(vel, f, ITEM_PUSH);
}

/// 落ちている物の、溶岩の中の 1 tick（item_in_water と同じ所で使う。燃えないネザライトの物は溶岩に浮く）。
/// BDS 1.26.70.3（12/24 bp/KaroAs3）: 縦は水と同じ、横は 0.98 のほかに 0.95 倍。前は溶岩に浮かず、底まで沈んだ。流れに押されるかは測っていない
pub fn item_in_lava(vel: &mut [f32; 3], depth: f32) {
    if depth > LAVA_FLOAT {
        *vel = [vel[0] * 0.95, vel[1] * 0.99, vel[2] * 0.95];
        if vel[1] < 0.06 {
            vel[1] += ITEM_BUOY;
        }
    } else {
        vel[1] -= 0.04;
    }
}

/// 経験値オーブの水の中（動く前。動いたあとに ×0.98 が掛かる前提）。落ちている物より速く浮く。
/// BDS 1.26.70.3 で深さ 1・2・4 の水に沈めて・落として tick ごとに測った（12/22 KaroMbH）: 縦は 1 tick に 0.686 倍 + 0.01（深い所で 0.032 ずつ上がる）、
/// 水面から足元まで 0.39 より浅い所では押し上げが弱くなり、0.21 で止まる。
/// 落ちてきた物は水面より少し上（水のマスの中）から止まり始める（深さ 1 の水へ 3 マスの高さから: 底へ着かず 0.34 で浮き始めた）
pub fn orb_in_water(vel: &mut [f32; 3], depth: f32, f: [f32; 3]) {
    let up = if depth > 0.39 || vel[1] < -0.02 { 0.01 } else { 0.018 * (depth - 0.208) };
    vel[1] = vel[1] * 0.7 + up;
    add_push(vel, f, ITEM_PUSH);
}

/// 地面の滑りやすさ（落ちている物の摩擦 = これ × 0.98。BDS の氷の水路で 1 tick に 0.96 倍ずつ遅くなった）
pub fn slipperiness(name: &str) -> f32 {
    match name {
        "ice" | "packed_ice" | "frosted_ice" => 0.98,
        "blue_ice" => 0.989,
        "slime" => 0.8,
        _ => 0.6,
    }
}

/// 押す（向き f は長さ 1。BDS では浅い所でも強さは同じだった＝段 7 の水でも 0.014）
pub fn add_push(vel: &mut [f32; 3], f: [f32; 3], k: f32) {
    for i in 0..3 {
        vel[i] += f[i] * k;
    }
}

/// 体の箱がブロックの当たりの箱に重なるか（横に動くときの壁）
pub fn box_hits(sh: &Shared, get: &mut impl FnMut([i32; 3]) -> u32, center: [f32; 3], half: f32, bottom: f32, h: f32) -> bool {
    let e = 0.001;
    let (lo, hi) = ([center[0] - half + e, bottom + e, center[2] - half + e], [center[0] + half - e, bottom + h - e, center[2] + half - e]);
    for x in lo[0].floor() as i32..=hi[0].floor() as i32 {
        for y in lo[1].floor() as i32..=hi[1].floor() as i32 {
            for z in lo[2].floor() as i32..=hi[2].floor() as i32 {
                let r = get([x, y, z]);
                if r == sh.air {
                    continue;
                }
                for b in super::mobs::physics::shape_with(sh, get, [x, y, z], r) {
                    let (bl, bh) = ([x as f32 + b[0], y as f32 + b[1], z as f32 + b[2]], [x as f32 + b[3], y as f32 + b[4], z as f32 + b[5]]);
                    if (0..3).all(|i| lo[i] < bh[i] && hi[i] > bl[i]) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// 横へ d だけ動く体の箱が壁に当たるとき、壁に付いた体の真ん中（axis は 0 か 2）。当たらなければ None。もう重なっている箱は見ない。
/// 位置は壁の面から出す（動く前の位置に足すと、遠い座標では 0.0002 ほどずれる。石臼に付いた物の真ん中はちょうどマスの境目で、
/// ずれると足元の摩擦が隣のブロックになる。#1651）
#[allow(clippy::too_many_arguments)]
pub fn clip_side(sh: &Shared, get: &mut impl FnMut([i32; 3]) -> u32, center: [f32; 3], half: f32, bottom: f32, h: f32, axis: usize, d: f32) -> Option<f32> {
    if d == 0.0 {
        return None;
    }
    let e = 0.001;
    let (lo, hi) = ([center[0] - half, bottom, center[2] - half], [center[0] + half, bottom + h, center[2] + half]);
    // 動く道すじ全部のマス
    let (mut from, mut to) = (lo.map(|v| v + e), hi.map(|v| v - e));
    from[axis] = from[axis].min(from[axis] + d);
    to[axis] = to[axis].max(to[axis] + d);
    let mut hit: Option<f32> = None;
    for x in from[0].floor() as i32..=to[0].floor() as i32 {
        for y in from[1].floor() as i32..=to[1].floor() as i32 {
            for z in from[2].floor() as i32..=to[2].floor() as i32 {
                let r = get([x, y, z]);
                if r == sh.air {
                    continue;
                }
                for b in super::mobs::physics::shape_with(sh, get, [x, y, z], r) {
                    let (bl, bh) = ([x as f32 + b[0], y as f32 + b[1], z as f32 + b[2]], [x as f32 + b[3], y as f32 + b[4], z as f32 + b[5]]);
                    if (0..3).any(|i| i != axis && !(lo[i] + e < bh[i] && hi[i] - e > bl[i])) {
                        continue;
                    }
                    if let Some(c) = clip_1d(center[axis], half, bl[axis], bh[axis], d) {
                        hit = Some(match hit {
                            Some(o) if d > 0.0 => o.min(c),
                            Some(o) => o.max(c),
                            None => c,
                        });
                    }
                }
            }
        }
    }
    hit
}

/// 1 つの軸で、真ん中 c・半分の幅 half の体が d 動くと箱 bl〜bh に当たるなら、付いたときの真ん中（0.001 までの重なりは触れているだけと見る）
fn clip_1d(c: f32, half: f32, bl: f32, bh: f32, d: f32) -> Option<f32> {
    if d > 0.0 && bl >= c + half - 0.001 && c + half + d > bl {
        Some(bl - half)
    } else if d < 0.0 && bh <= c - half + 0.001 && c - half + d < bh {
        Some(bh + half)
    } else {
        None
    }
}

/// 落ちている物・経験値の玉・TNT がクモの巣・粉雪に入っているときの、動く量の倍（横, 縦）。動いたあと速さは 0 に戻す。
/// 触れているかは動く前の体の箱（lo〜hi）で見る。ベリーの茂みでは遅くならない（BDS 1.26.70.3 12/24 bp/KaroSt1 で毎 tick の位置を測った:
/// 石・玉・TNT とも、巣の中は 1 tick に 0.002、粉雪の中は 0.06 で沈む。前はどちらも素通りだった）
pub fn slowed(sh: &Shared, get: &mut impl FnMut([i32; 3]) -> u32, lo: [f32; 3], hi: [f32; 3]) -> Option<[f32; 2]> {
    let e = 0.001;
    let mut k = None;
    for x in (lo[0] + e).floor() as i32..=(hi[0] - e).floor() as i32 {
        for y in (lo[1] + e).floor() as i32..=(hi[1] - e).floor() as i32 {
            for z in (lo[2] + e).floor() as i32..=(hi[2] - e).floor() as i32 {
                let r = get([x, y, z]);
                if r == sh.air {
                    continue;
                }
                match super::blocks::state::short(&sh.blocks, r) {
                    "web" => return Some([0.25, 0.05]),
                    "powder_snow" => k = Some([0.9, 1.5]),
                    _ => {}
                }
            }
        }
    }
    k
}

/// 落ちて着く床の高さ: 体の四角（at ± half）に掛かる箱のうち、前の底 `old` と今の底 `bot` の間にある、いちばん高い上面。
/// 体の真ん中が乗っている箱は、0.6 までめり込んでいても上に出す（埋まった物）。端だけが掛かる箱は、前の底が上面より上にあったときだけ
/// （壁の角に掛かった物を、壁の上へ持ち上げない）
pub fn floor_top(sh: &Shared, get: &mut impl FnMut([i32; 3]) -> u32, at: [f32; 2], half: f32, old: f32, bot: f32) -> Option<f32> {
    let e = 0.001;
    let (lo, hi) = ([at[0] - half + e, at[1] - half + e], [at[0] + half - e, at[1] + half - e]);
    let mut land: Option<f32> = None;
    for y in (bot.floor() as i32 - 1)..=(old.floor() as i32).max(bot.floor() as i32) {
        for x in lo[0].floor() as i32..=hi[0].floor() as i32 {
            for z in lo[1].floor() as i32..=hi[1].floor() as i32 {
                let r = get([x, y, z]);
                if r == sh.air {
                    continue;
                }
                for b in super::mobs::physics::shape_with(sh, get, [x, y, z], r) {
                    let (x0, x1, z0, z1, top) = (x as f32 + b[0], x as f32 + b[3], z as f32 + b[2], z as f32 + b[5], y as f32 + b[4]);
                    if lo[0] >= x1 || hi[0] <= x0 || lo[1] >= z1 || hi[1] <= z0 {
                        continue;
                    }
                    let mid = (x0..x1).contains(&at[0]) && (z0..z1).contains(&at[1]) && y <= bot.floor() as i32;
                    if bot < top && old >= top - if mid { 0.6 } else { e } && land.is_none_or(|l| top > l) {
                        land = Some(top);
                    }
                }
            }
        }
    }
    land
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 1 tick: 水の中の速さの変わり方 → 動く → 摩擦（entities.rs と同じ順）。戻り値は動いた量
    fn step(v: &mut [f32; 3], depth: f32, f: [f32; 3], fr: f32) -> f32 {
        item_in_water(v, depth, f);
        let d = v[0];
        v[0] *= fr;
        d
    }

    #[test]
    fn floating_item_matches_bds() {
        // BDS 1.26.70.3 の水路（浮いている物）: 1 tick の動き 0.0635 → 0.0755 → 0.0869 → 0.0984 → 0.1091
        // 0.0635 動いた直後（そのあとの摩擦 0.98 から）
        let mut v = [0.0635 * 0.98, 0.0, 0.0];
        let mut got = vec![];
        let f = [1.0, 0.0, 0.0];
        for _ in 0..4 {
            got.push(step(&mut v, 0.5, f, 0.98));
        }
        for (g, b) in got.iter().zip([0.0755f32, 0.0869, 0.0984, 0.1091]) {
            assert!((g - b).abs() < 0.0015, "{got:?}");
        }
    }

    /// まわりが同じ水なら 0（近道）。1 か所でも違えば、低い方・壁の無い方の式のまま
    #[test]
    fn flat_water_does_not_push() {
        let _ = crate::data::vanilla();
        let sh = Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap());
        let water = |d: u8| *sh.body.kinds.iter().find(|(_, k)| matches!(k, Kind::Water(x) if *x == d)).unwrap().0;
        for d in 0..8u8 {
            for (q, h, want) in [([9, 9, 9], sh.air, [0.0, 0.0]), ([1, 0, 0], water((d + 1).min(7)), [if d < 7 { 1.0 } else { 0.0 }, 0.0]), ([0, 0, -1], water(d.max(1) - 1), [0.0, if d > 0 { 1.0 } else { 0.0 }])] {
                let mut get = |p: [i32; 3]| if p == q { h } else { water(d) };
                let f = flow(&sh, &mut get, [0, 0, 0]);
                assert!((f[0] - want[0]).abs() < 1e-5 && f[1] == 0.0 && (f[2] - want[1]).abs() < 1e-5, "段 {d} {q:?}: {f:?}");
            }
        }
    }

    #[test]
    fn what_burns_an_orb() {
        // BDS 1.26.70.3（12/24 bp/KaroAs2）
        let _ = crate::data::vanilla();
        let sh = Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap());
        // マス (0, 0, 0) だけがそのブロックの所に、足もと y の玉を置く
        let burnt = |name: &str, y: f32| {
            let r = sh.blocks.default_of(name).unwrap().network_hash;
            let mut get = |p: [i32; 3]| if p == [0, 0, 0] { r } else { sh.air };
            burns(&sh, &mut get, [0.4, y, 0.4], [0.65, y + 0.25, 0.65]) > 0.0
        };
        for name in ["minecraft:fire", "minecraft:soul_fire", "minecraft:lava", "minecraft:flowing_lava"] {
            assert!(burnt(name, 0.3), "{name}");
        }
        for name in ["minecraft:cactus", "minecraft:campfire", "minecraft:magma", "minecraft:water", "minecraft:air"] {
            assert!(!burnt(name, 0.3), "{name}");
        }
        // 溶岩の面（8/9）より上
        assert!(!burnt("minecraft:lava", 0.95));
    }

    #[test]
    fn item_on_floor_settles_like_bds() {
        // 浅い水の底を流れる物は 1 tick 0.034 で落ち着く（BDS）
        let mut v = [0.28, 0.0, 0.0];
        let mut d = 0.0;
        for _ in 0..60 {
            d = step(&mut v, 0.2, [1.0, 0.0, 0.0], slipperiness("stone") * 0.98);
            v[1] = 0.0;
        }
        assert!((d - 0.034).abs() < 0.001, "{d}");
    }

    #[test]
    fn sinks_until_submerged() {
        let mut v = [0.0; 3];
        item_in_water(&mut v, 0.2, [0.0; 3]);
        assert!(v[1] < -0.03);
        let mut v = [0.0; 3];
        item_in_water(&mut v, 0.3, [0.0; 3]);
        assert!((v[1] - ITEM_BUOY).abs() < 1e-6);
    }
}

#[cfg(test)]
mod clip_tests {
    use super::clip_1d;

    /// ホッパーのくぼみの壁（4.875）に、幅 0.25 の物は 4.750 で付く（BDS 1.26.70.3 12/26 KaroIt3）
    #[test]
    fn stops_flush() {
        let at = |c: f32, d: f32| clip_1d(c, 0.125, 4.875, 5.0, d);
        assert_eq!(at(4.708, 0.2), Some(4.75));
        assert_eq!(at(4.75, 0.2), Some(4.75));
        assert_eq!(at(4.3, 0.2), None);
        assert_eq!(at(5.2, -0.2), Some(5.125));
        assert_eq!(at(4.75, -0.1), None);
        // #1651: 遠い座標の石臼（-3217 + 0.125）に付くと、真ん中はちょうど青氷のマスの端
        assert_eq!(clip_1d(-3217.1003, 0.125, -3216.875, -3216.125, 0.2), Some(-3217.0));
    }
}
