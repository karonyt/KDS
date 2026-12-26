//! エンティティの押し合い（人がモブを押す・モブどうし・トロッコ・ボート）。12/12 資源4「エンティティを押せない」。
//!
//! BDS 1.26.70.3 で測った（tools/gt-join の pushcap。平らな石の上・牛 0.9 幅・人 0.6 幅）:
//! - モブどうし: 体の箱（幅の半分の和の正方形・高さが重なる。余白 0.2 は下の「余白」）に入ると、
//!   d = max(|dx|,|dz|)・d' = √d・f = min(1, 1/d') として、双方の速さに ±(dx,dz)/d' × f × 0.1 を足す
//!   （Java の pushEntities の 0.05 を両方の tick で 2 回ぶん）。動く前に足し、そのあと地面の摩擦 0.546。
//!   0.3 ずらした牛 2 頭: 2 tick ごとの位置 −0.0548・−0.2772・−0.5287・−0.6036・−0.626 が BDS と同じ。
//!   0.92・0.95・1.0 ずらすと 1 回だけ・1.1 では押さない。斜め (0.3, 0.2) は x が 1 次元の 0.3 と同じ・z は 2/3。
//!   ほぼ同じ所（0.05 以下）・同じ所の 2 頭は押し合わない（√(dx²+dz²) < 0.1 は飛ばす）。
//! - 余白（12/26・pack-tests の KaroPs2・Ps3・Ps4）: 1 体ずつが自分の届く範囲の相手と 0.05 で押し合う（両方が届けば合わせて 0.1）。
//!   届く範囲は、定義の format_version が 1.26.40 より前の種類だけ + 0.2（牛・村人・ゴーレム・クリーパー・ロバ）。
//!   新しい種類（スケルトン・ゾンビ・豚・馬・カメ・クモ）は体の幅だけ。牛とスケルトンのすき間 0.02〜0.17 は牛の分だけ＝半分の強さ。
//!   12/26 まで全部の種類に + 0.2 を付けていて、溝のスケルトンが押されて外へ出ていた。
//! - 人がモブを押す: 人の箱（幅 0.6・高さ 1.8）とモブの箱が重なっていれば、モブだけに上と同じ式で 0.1。
//!   重なりはモブの 1 tick 前の位置で見る（BDS: 動き出したあとは 0.92 離れても押した。止まっている牛は 0.76 で押さない）。
//!   人は押されない（統合版は人の動きをクライアントが決める。重なった牛から人へは何も送られなかった: MovePlayer・
//!   SetActorMotion・CorrectPlayerMovePrediction のどれも無し）。
//! - トロッコ（legacy_minecart・strength 0.1・self 0.5）: 押されると 0.1 × 向き（距離で割った単位の向き × min(1, 1/距離)）。モブが押すと半分。
//!   BDS: 1 tick に 0.096（= 0.1 のあとレールの摩擦 0.96）。相手（モブ）には 0.025（other 0.25）。トロッコどうしは押さない（cart.rs に任せる）。
//! - ボート（legacy_boat）: 陸で人に押されると 1 tick に 0.05 ほどで進む（BOAT_PUSH で合わせた）。
//! - 詰め込み（maxEntityCramming）: 統合版には無い（BDS 1.26.70.3 の gamerule maxentitycramming は構文エラー。1×1 の囲いに牛 30 頭で
//!   8 秒たっても傷つかなかった）。重さのため、1 体が押し合う相手は MAX_PAIRS まで。
//! - 押せない物: バニラの定義に minecraft:pushable・pushable_by_entity が無いもの（NOT_PUSHABLE）。行動パックは pushable.is_pushable
//!   か pushable_by_entity（addon_entities.rs）。
//!
//! 重さ: 近くだけ見る（2 ブロックの升目に分けて、ふつうは 3×3 の升目だけ）。人の近く（tick-distance）のモブだけ。
use super::*;

/// 押し合いを見る升目の大きさ。見る升目の数は体の大きさから決める（ふつうは 3×3）
const CELL: f32 = 2.0;
/// 1 体が押し合う相手の数の上限（大勢が 1 か所に詰まったときの重さよけ）
const MAX_PAIRS: usize = 24;
/// モブどうし・人→モブの強さ（Java の 0.05 を 2 回）
const K: f32 = 0.1;
/// 人とモブの重なりの余り（BDS: 動いている牛は 0.75 より少し離れても押された）
const PLAYER_SLACK: f32 = 0.04;
/// トロッコが押される強さ。レールの上では、このあと動く前に摩擦が掛かる（cart.rs の drag。空なら 0.096 進む）。レールの外は BDS 1.26.70.3 12/23 #1560: 1 tick に 0.05・0.075・0.0875 と進む ＝（速さ + 0.1）× 0.5（半分にするのは mod.rs）
const CART_K: f32 = 0.1;
/// モブがトロッコを押す強さは人の半分（同 gt-ops/src/CpS.js: 牛・ゾンビ・ゴーレムがチェスト付きを押すと、レールの外で 0.025・0.0375・0.044、
/// レールの上で 0.05・0.10・0.15 と進む。前は人と同じ強さ）
const CART_BY_MOB: f32 = 0.5;
/// トロッコが人・モブに押される、箱どうしのすき間（BDS: 人の真ん中から横 0.93 で押され、1.00 では押されない ＝ 0.49 + 0.3 + 0.2）
const CART_REACH: f32 = 0.2;
/// 陸のボートが押される強さ（BDS で 1 tick 0.05 ほど進んだのに合わせる）
const BOAT_PUSH: f32 = 0.025;

/// バニラで押されないもの（data/vanilla/1.26.66/bp/entities に pushable も pushable_by_entity も無い）
pub const NOT_PUSHABLE: &[&str] = &[
    "minecraft:agent", "minecraft:area_effect_cloud", "minecraft:armor_stand", "minecraft:arrow", "minecraft:bat", "minecraft:breeze_wind_charge_projectile",
    "minecraft:cushion", "minecraft:ender_dragon", "minecraft:ender_crystal", "minecraft:fishing_hook", "minecraft:lightning_bolt", "minecraft:npc",
    "minecraft:ominous_item_spawner", "minecraft:shulker", "minecraft:shulker_bullet", "minecraft:tnt", "minecraft:tripod_camera", "minecraft:vex",
    "minecraft:wind_charge_projectile", "minecraft:xp_orb", "minecraft:leash_knot", "minecraft:painting", "minecraft:falling_block", "minecraft:item",
];

/// 押す範囲に余白 0.2 の無いバニラの種類（data/vanilla/1.26.66/bp/entities の format_version が 1.26.40 以上）
pub const NO_SLACK: &[&str] = &[
    "minecraft:armor_stand", "minecraft:arrow", "minecraft:axolotl", "minecraft:blaze", "minecraft:bogged", "minecraft:breeze",
    "minecraft:breeze_wind_charge_projectile", "minecraft:camel_husk", "minecraft:cat", "minecraft:cave_spider", "minecraft:chicken",
    "minecraft:creaking", "minecraft:cushion", "minecraft:dolphin", "minecraft:dragon_fireball", "minecraft:drowned", "minecraft:egg",
    "minecraft:elder_guardian", "minecraft:ender_dragon", "minecraft:ender_pearl", "minecraft:enderman", "minecraft:endermite",
    "minecraft:evocation_illager", "minecraft:fireball", "minecraft:fireworks_rocket", "minecraft:fishing_hook", "minecraft:fox", "minecraft:frog",
    "minecraft:frostbite", "minecraft:guardian", "minecraft:horse", "minecraft:husk", "minecraft:ice_ball", "minecraft:lingering_potion",
    "minecraft:llama", "minecraft:llama_spit", "minecraft:magma_cube", "minecraft:nautilus", "minecraft:ocelot", "minecraft:panda",
    "minecraft:parched", "minecraft:phantom", "minecraft:pig", "minecraft:piglin", "minecraft:pillager", "minecraft:player", "minecraft:polar_bear",
    "minecraft:rabbit", "minecraft:sheep", "minecraft:shulker", "minecraft:shulker_bullet", "minecraft:silverfish", "minecraft:skeleton",
    "minecraft:skeleton_horse", "minecraft:small_fireball", "minecraft:snow_golem", "minecraft:snowball", "minecraft:spider",
    "minecraft:splash_potion", "minecraft:stray", "minecraft:strider", "minecraft:sulfur_cube", "minecraft:thrown_trident", "minecraft:trader_llama",
    "minecraft:turtle", "minecraft:vindicator", "minecraft:wind_charge_projectile", "minecraft:wither", "minecraft:wither_skeleton",
    "minecraft:wither_skull", "minecraft:wither_skull_dangerous", "minecraft:wolf", "minecraft:xp_bottle", "minecraft:zoglin", "minecraft:zombie",
    "minecraft:zombie_horse", "minecraft:zombie_nautilus", "minecraft:zombie_pigman", "minecraft:zombie_villager_v2",
];
/// 余白のある種類の、押す範囲の余り
const SLACK: f32 = 0.2;

/// a と b のうち、相手に届いているのは何体か（0〜2）。gap = 真ん中どうしの離れ（軸ごとの大きいほう）・sum = 幅の半分の和
fn reaching(gap: f32, sum: f32, a_slack: f32, b_slack: f32) -> u8 {
    (gap < sum + a_slack) as u8 + (gap < sum + b_slack) as u8
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Mob,
    Cart,
    Boat,
}

struct Body {
    rid: u64,
    dim: i32,
    pos: [f32; 3],
    prev: [f32; 3],
    hw: f32,
    h: f32,
    kind: Kind,
    pushable: bool,
    /// 押す範囲の余り（SLACK か 0）
    slack: f32,
    /// 乗り物: 触れたモブを乗せる席が空いている・モブ: 乗せられる
    takes: bool,
    can_ride: bool,
}

#[derive(Default)]
pub struct Push {
    /// 前の tick の位置（人の重なりを見る）
    prev: HashMap<u64, [f32; 3]>,
    /// 測る（KARO_PUSH_STATS）: 調べた組・押した組・使った時間
    pub pairs: u64,
    pub pushed: u64,
    pub us: u128,
    ticks: u64,
}

fn kind_of(d: &defs::MobDef) -> Kind {
    match d.vehicle {
        Some(defs::VehicleKind::Minecart) => Kind::Cart,
        Some(defs::VehicleKind::Boat) => Kind::Boat,
        None => Kind::Mob,
    }
}

/// Java の push の向きと強さ: (dx,dz)/√max(|dx|,|dz|) × min(1, 1/√…)
fn legacy(dx: f32, dz: f32) -> Option<[f32; 2]> {
    if dx * dx + dz * dz < 0.01 {
        return None;
    }
    let d = dx.abs().max(dz.abs()).sqrt();
    let f = (1.0 / d).min(1.0);
    Some([dx / d * f, dz / d * f])
}

/// トロッコの向き: 単位の向き × min(1, 1/距離)
fn cart_dir(dx: f32, dz: f32) -> Option<[f32; 2]> {
    let d2 = dx * dx + dz * dz;
    if d2 < 1e-4 {
        return None;
    }
    let d = d2.sqrt();
    let f = (1.0 / d).min(1.0);
    Some([dx / d * f, dz / d * f])
}

/// 押し合いを速さに足す（mobs::tick が動かす前に呼ぶ）
pub(super) fn tick(m: &mut Mobs, sessions: &HashMap<ConnId, Session>, st: &mut Push) {
    let t0 = std::time::Instant::now();
    let Mobs { list, near_set, .. } = m;
    let mut bodies: Vec<Body> = Vec::new();
    for mb in list.values() {
        if mb.dead.is_some() || mb.health <= 0.0 || mb.boss || mb.hang.is_some() || mb.mount.is_some() {
            continue;
        }
        let c = mb.chunk();
        if !near_set.contains(&(mb.dim, c.0, c.1)) {
            continue;
        }
        let d = mb.def();
        if !d.collide || d.brain == Brain::Stand || d.brain == Brain::Hang {
            continue;
        }
        let kind = kind_of(d);
        // 人が操っている乗り物はクライアントが動かす（ride.rs）
        let driven = mb.rider.is_some() && mb.driven_at > 0 && mb.age < mb.driven_at + 10;
        // 箱は体の底から（ボート・トロッコの位置は底より 0.375・0.35 高い: hull.rs の base_offset）。
        // 12/21 まで位置をそのまま底にしていて、ボートの上に立った人の足が箱の中にあると見て、ボートを押し続けて人が落ちた
        let off = super::hull::base_offset(d);
        let bpos = [mb.pos[0], mb.pos[1] - off, mb.pos[2]];
        bodies.push(Body {
            rid: mb.rid,
            dim: mb.dim,
            pos: bpos,
            prev: st.prev.get(&mb.rid).copied().unwrap_or(bpos),
            hw: (mb.size().0 * 0.5).min(4.0),
            h: mb.size().1,
            kind,
            // 動けないクリーキングは押されない（pushable_by_entity は mobile の組だけ）
            pushable: d.pushable && !driven && !super::heart::still(mb),
            slack: if d.push_slack { SLACK } else { 0.0 },
            takes: kind == Kind::Cart && super::ride::takes(mb),
            can_ride: kind == Kind::Mob && super::ride::can_be_taken(mb),
        });
    }
    st.prev.clear();
    st.prev.extend(bodies.iter().map(|b| (b.rid, b.pos)));
    if bodies.is_empty() {
        return;
    }
    // 升目に分ける
    let cell = |dim: i32, x: f32, z: f32| (dim, (x / CELL).floor() as i32, (z / CELL).floor() as i32);
    let mut grid: HashMap<(i32, i32, i32), Vec<u32>> = HashMap::new();
    for (i, b) in bodies.iter().enumerate() {
        grid.entry(cell(b.dim, b.pos[0], b.pos[2])).or_default().push(i as u32);
    }
    let max_hw = bodies.iter().map(|b| b.hw).fold(0.3f32, f32::max);
    let mut add: Vec<[f32; 2]> = vec![[0.0; 2]; bodies.len()];
    let mut count: Vec<u8> = vec![0; bodies.len()];
    // モブどうし
    'outer: for (i, a) in bodies.iter().enumerate() {
        let (_, cx, cz) = cell(a.dim, a.pos[0], a.pos[2]);
        let r = ((a.hw + max_hw + 0.2) / CELL).ceil() as i32;
        for gx in cx - r..=cx + r {
            for gz in cz - r..=cz + r {
                let Some(list) = grid.get(&(a.dim, gx, gz)) else { continue };
                for &j in list {
                    let j = j as usize;
                    if (count[i] as usize) >= MAX_PAIRS {
                        continue 'outer;
                    }
                    if j <= i || (count[j] as usize) >= MAX_PAIRS {
                        continue;
                    }
                    let b = &bodies[j];
                    st.pairs += 1;
                    if !a.pushable && !b.pushable {
                        continue;
                    }
                    // トロッコどうし・ボートどうしは cart.rs・体の当たりに任せる
                    if a.kind != Kind::Mob && a.kind == b.kind {
                        continue;
                    }
                    let (dx, dz) = (b.pos[0] - a.pos[0], b.pos[2] - a.pos[2]);
                    let reach = a.hw + b.hw + 0.2;
                    if dx.abs() >= reach || dz.abs() >= reach || a.pos[1] >= b.pos[1] + b.h || b.pos[1] >= a.pos[1] + a.h {
                        continue;
                    }
                    let (sa, sb, dir) = match (a.kind, b.kind) {
                        (Kind::Cart, _) | (_, Kind::Cart) => {
                            // 空のトロッコは触れたモブを乗せるだけで、押されない（BDS 1.26.70.3 12/23・gt-ops/src/CpR2.js: 牛・ゾンビ・村人・ゴーレムのどれも
                            // その場で乗り、トロッコは動かない。乗せるのは ride::pull_in）
                            if (a.takes && b.can_ride) || (b.takes && a.can_ride) {
                                continue;
                            }
                            let Some(v) = cart_dir(dx, dz) else { continue };
                            // 相手（モブ）は 0.025
                            let (sa, sb) = if a.kind == Kind::Cart { (CART_K * CART_BY_MOB, K * 0.25) } else { (K * 0.25, CART_K * CART_BY_MOB) };
                            (sa, sb, v)
                        }
                        (Kind::Boat, _) | (_, Kind::Boat) => {
                            let Some(v) = cart_dir(dx, dz) else { continue };
                            let (sa, sb) = if a.kind == Kind::Boat { (BOAT_PUSH, BOAT_PUSH * 0.5) } else { (BOAT_PUSH * 0.5, BOAT_PUSH) };
                            (sa, sb, v)
                        }
                        _ => {
                            let Some(v) = legacy(dx, dz) else { continue };
                            let k = K * 0.5 * reaching(dx.abs().max(dz.abs()), a.hw + b.hw, a.slack, b.slack) as f32;
                            if k == 0.0 {
                                continue;
                            }
                            (k, k, v)
                        }
                    };
                    count[i] += 1;
                    count[j] += 1;
                    st.pushed += 1;
                    if a.pushable {
                        add[i][0] -= dir[0] * sa;
                        add[i][1] -= dir[1] * sa;
                    }
                    if b.pushable {
                        add[j][0] += dir[0] * sb;
                        add[j][1] += dir[1] * sb;
                    }
                }
            }
        }
    }
    // 人がモブを押す（人は押さない: クライアントが自分で避ける）
    for s in sessions.values() {
        if s.state != State::InGame || s.dead || matches!(s.game_mode, 3 | 4 | 6) || s.body.riding.is_some() {
            continue;
        }
        let feet = [s.position[0], s.position[1] - 1.62, s.position[2]];
        let (_, cx, cz) = cell(s.dim, feet[0], feet[2]);
        let r = ((0.3 + CART_REACH + max_hw) / CELL).ceil() as i32;
        for gx in cx - r..=cx + r {
            for gz in cz - r..=cz + r {
                let Some(list) = grid.get(&(s.dim, gx, gz)) else { continue };
                for &j in list {
                    let j = j as usize;
                    let b = &bodies[j];
                    if !b.pushable {
                        continue;
                    }
                    st.pairs += 1;
                    let cart = b.kind == Kind::Cart;
                    let reach = b.hw + 0.3 + if cart { CART_REACH } else { PLAYER_SLACK };
                    let from = if cart { b.pos } else { b.prev };
                    let (px, pz) = (from[0] - feet[0], from[2] - feet[2]);
                    if px.abs() >= reach || pz.abs() >= reach || feet[1] >= b.pos[1] + b.h - 0.05 || b.pos[1] >= feet[1] + 1.8 {
                        continue;
                    }
                    let (dx, dz) = (b.pos[0] - feet[0], b.pos[2] - feet[2]);
                    let (dir, k) = match b.kind {
                        Kind::Cart => (cart_dir(dx, dz), CART_K),
                        Kind::Boat => (cart_dir(dx, dz), BOAT_PUSH),
                        Kind::Mob => (legacy(dx, dz), K),
                    };
                    let Some(dir) = dir else { continue };
                    st.pushed += 1;
                    add[j][0] += dir[0] * k;
                    add[j][1] += dir[1] * k;
                }
            }
        }
    }
    for (i, b) in bodies.iter().enumerate() {
        if add[i] == [0.0; 2] {
            continue;
        }
        if let Some(mb) = list.get_mut(&b.rid) {
            // push_through: 押される強さを 1 − 値 に（bp_parts.rs）
            let keep = super::bp_parts::push_keep(mb.def());
            mb.vel[0] += add[i][0] * keep;
            mb.vel[2] += add[i][1] * keep;
        }
    }
    st.us += t0.elapsed().as_micros();
    st.ticks += 1;
    if st.ticks % 200 == 0 && stats_on() {
        eprintln!("押し合い: 200 tick で {} 体ほど・調べた組 {}・押した組 {}・平均 {} µs/tick", bodies.len(), st.pairs, st.pushed, st.us / 200);
        st.pairs = 0;
        st.pushed = 0;
        st.us = 0;
    }
}

fn stats_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("KARO_PUSH_STATS").is_ok_and(|v| v != "0"))
}


#[cfg(test)]
mod tests {
    use super::*;

    /// BDS 1.26.70.3 で押した・押さなかったすき間（12/26 KaroPs4）
    #[test]
    fn reach_by_kind() {
        let slack = |id: &str| if NO_SLACK.contains(&id) { 0.0 } else { SLACK };
        let n = |a: &str, b: &str, sum: f32, over: f32| reaching(sum + over, sum, slack(a), slack(b));
        assert_eq!(n("minecraft:cow", "minecraft:cow", 0.9, 0.17), 2);
        assert_eq!(n("minecraft:cow", "minecraft:cow", 0.9, 0.21), 0);
        assert_eq!(n("minecraft:skeleton", "minecraft:skeleton", 0.6, 0.02), 0);
        assert_eq!(n("minecraft:skeleton", "minecraft:skeleton", 0.6, -0.04), 2);
        assert_eq!(n("minecraft:cow", "minecraft:skeleton", 0.75, 0.17), 1);
        assert_eq!(n("minecraft:turtle", "minecraft:turtle", 1.2, 0.02), 0);
        assert_eq!(n("minecraft:donkey", "minecraft:donkey", 1.4, 0.17), 2);
        assert_eq!(n("minecraft:horse", "minecraft:horse", 1.4, 0.02), 0);
    }
}
