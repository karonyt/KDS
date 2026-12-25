//! ファントム（12/7）: 眠らない日数（TimeSinceRest）で湧く。BDS の spawn_rules にはあるが、自然の湧きでは出さない（spawn.rs）。
//!
//! - 数える: どの次元でも、生きていて眠っていないサバイバル・アドベンチャーの人は 1 tick に 1 増える（20 tick ごとにまとめて）。
//!   ベッドで眠っている間・死んでいる間は 0。保存はプレイヤーの NBT の TimeSinceRest（survival.rs）。
//! - 湧く（Java の PhantomSpawner）: 60〜120 秒ごとに、ピースフルでなく doinsomnia・domobspawning が true で、夜（13000〜23000）か雷雨のとき、
//!   地上にいるサバイバル・アドベンチャーの人で、海面（63）より上・頭の上が空で、TimeSinceRest が 72000（3 日）以上なら
//!   乱数(TimeSinceRest) ≥ 72000 の確率で、頭の上 20〜34・横 ±10 に 1〜(難しさ+1) 体。
//!
//! 軽さ: 20 tick に 1 回、人の数だけ。

use super::*;

/// 3 日（tick）。行動パックの minecraft:player に insomnia があればその days_until_insomnia × 24000
pub const INSOMNIA: i32 = 72000;

fn insomnia() -> i32 {
    crate::game::bp::entity::player_vals().insomnia_ticks
}

/// 試験用: 湧くか見る間隔（KARO_PHANTOM_TICKS）
fn test_every() -> Option<u64> {
    static V: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("KARO_PHANTOM_TICKS").ok().and_then(|v| v.parse().ok()))
}

/// 試験用: 眠っていない tick をこれより下にしない（KARO_SINCE_REST）
fn test_start() -> i32 {
    static V: std::sync::OnceLock<i32> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("KARO_SINCE_REST").ok().and_then(|v| v.parse().ok()).unwrap_or(0))
}

pub fn tick(m: &mut Mobs, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, rng: &mut Rng, difficulty: i32) {
    let now = m.tick;
    if now % 20 != 17 {
        return;
    }
    for s in sessions.values_mut() {
        if s.state != State::InGame {
            continue;
        }
        if s.dead || s.body.sleeping.is_some() {
            s.body.since_rest = 0;
        } else if matches!(s.game_mode, 0 | 2) {
            s.body.since_rest = s.body.since_rest.saturating_add(20).max(test_start());
        }
    }
    let every = |rng: &mut Rng| test_every().unwrap_or(1200 + rng.range(0, 1199) as u64);
    if m.phantom_at == 0 {
        m.phantom_at = now + every(rng);
    }
    if now < m.phantom_at {
        return;
    }
    m.phantom_at = now + every(rng);
    if difficulty == 0 || !shared.body.gamerules.bool("doinsomnia") || !shared.body.gamerules.bool("domobspawning") {
        return;
    }
    let time = shared.time.load(std::sync::atomic::Ordering::Relaxed).rem_euclid(24000);
    let thunder = shared.ws.weather.lock().map(|w| w.thunder).unwrap_or(false);
    if !(13000..23000).contains(&time) && !thunder {
        return;
    }
    let Some(&def) = tables().by_id.get("minecraft:phantom") else { return };
    let w = shared.world_in(0);
    let mut spawns = vec![];
    for s in sessions.values() {
        if s.state != State::InGame || s.dead || s.dim != 0 || !matches!(s.game_mode, 0 | 2) {
            continue;
        }
        let feet = [s.position[0], s.position[1] - 1.62, s.position[2]];
        let tsr = s.body.since_rest;
        if feet[1] < 63.0 || tsr < insomnia() {
            continue;
        }
        // 頭の上が空（いちばん上のブロックが足より下）
        let (bx, bz) = (feet[0].floor() as i32, feet[2].floor() as i32);
        let top = w.and_then(|w| w.top_y(bx, bz, &shared.blocks, shared.air, shared.fallback_block)).unwrap_or(crate::world::terrain_gen::y_cur().0);
        if top as f32 >= feet[1] + 0.5 {
            continue;
        }
        if rng.range(0, tsr.max(1)) < insomnia() {
            continue;
        }
        let n = 1 + rng.range(0, difficulty);
        let base = [feet[0] + rng.range(-10, 10) as f32, feet[1] + 20.0 + rng.range(0, 14) as f32, feet[2] + rng.range(-10, 10) as f32];
        for _ in 0..n {
            spawns.push(base);
        }
        eprintln!("ファントム: {} が {} tick 眠っていない → {n} 体 {:?}", s.identity.display_name, tsr, base);
    }
    let _dim = crate::game::dim::enter(0);
    for p in spawns {
        // karo の entitySpawn（before。script/kevents_dmg.rs）
        if crate::script::kevents_dmg::spawn_before(def, p, 0, "Natural") {
            continue;
        }
        m.spawn(shared, def, p, rng.f32() * 360.0, false);
    }
}

// ---- 飛び方（12/18 #1557 資源4「ファントムの挙動がおかしい」） ----
// 前は「近づいて殴る」（Brain::Melee）を飛ぶモブにしただけで、人の足もとへまっすぐ来て 1 秒ごとに殴り続けた。
// 何体もいると、殴られるたびに上へ 0.4 飛ばされ、地面に着く前に次が当たって宙に浮いたままになった（動画: y95 で数秒浮き、少しずつ落ちた）。
// バニラ（BDS 1.26.70.3 の phantom.json と Minecraft Wiki）:
// - circle_around_anchor（goal_radius 1・height_offset_range -4〜5・height_above_target_range 20〜40）: 目印（人の 20〜40 上）のまわりを
//   半径 5〜15 で回る（radius_adjustment_chance 0.004 で半径 +1、15 を超えたら 5 に戻して回る向きを変える。height_adjustment_chance
//   0.002857 で高さを -4〜5 から選び直す。次の点は 15 度先: angle_change）。Microsoft Learn の behavior.circle_around_anchor の既定値。
// - swoop_attack（damage_reach 0.2・delay_range 10〜20 秒）: 人の体の真ん中へ急降下し、体の箱を 0.2 広げて人の箱に触れたら 1 回殴って
//   円に戻る。壁にぶつかる・殴られると、殴らずに円に戻る。Wiki: 統合版は 10〜20 秒ごとに急降下・殴られたら元の高さへ戻る。
// - movement.glide（start_speed 0.1・speed_when_turning 0.2・movement 1.8）: 向きは 1 tick に 4 度まで回し、向きが合っていれば
//   1.8 まで速くなり、回っている間は 0.2 へ落ちる（Java の PhantomMoveControl と同じ数）。
// BDS 1.26.70.3 で測った（12/18 gt-join phantomcap・高さ 80 の 41×41 の足場・普通・3 体 300 秒と 8 体 420 秒）:
// - 出て 4〜7 秒で急降下して 1 回殴る（15 体のうち 12 体。残りは 38・77・132 秒）。急降下は始めから当たるまで 4〜5 秒。
// - 殴るとすぐ上へ戻り、人の 20〜45 上・横 1〜17（平均 32 上・横 10）を回る。人が宙に浮くことは無い（人の高さは最高 1.15）。
// - 同じファントムの次の一撃までは 24〜209 秒（30 回・平均 104・中央 100）。10〜20 秒ごとの試しが毎回は当たらない形で、
//   「10〜20 秒ごとに 1/7 で急降下」だと 24〜28 秒が 4 回・44〜49 秒が 4 回・155 秒より上が 7 回の分かれ方までそろう。
//   行動パックで delay_range を 1〜2 秒にすると 7〜39 秒（平均 20）になった（同じ形で 1.5×7+5 = 15.5）。
//   何で試しが外れるのかは分からない（BDS の中の条件）。数だけ合わせた。

/// ファントムの状態（Ai::phantom）
#[derive(Clone, Default)]
pub struct Fly {
    /// 急降下の途中
    pub swoop: bool,
    /// 次に急降下してよい age
    pub next_swoop: u64,
    /// 回る中心（目印）
    pub anchor: [f32; 3],
    /// いま向かう点
    pub to: [f32; 3],
    /// 回る半径・高さのずれ・角度（ラジアン）・回る向き（±1）
    pub dist: f32,
    pub height: f32,
    pub angle: f32,
    pub cw: f32,
    /// glide の速さ
    pub speed: f32,
    /// 前の tick に横の壁へぶつかった（mod.rs が入れる）
    pub wall: bool,
    /// 狙い始めの 1 回目の急降下がまだ
    pub first: bool,
}

/// 急降下の間隔（delay_range 10〜20 秒）
fn swoop_delay(c: &mut super::ai::Ctx) -> u64 {
    200 + c.rng.range(0, 200) as u64
}

fn set_anchor_above(f: &mut Fly, p: &PlayerView, c: &mut super::ai::Ctx) {
    // height_above_target_range 20〜40（目印はブロックの角: Java の blockPosition().above(n)）
    f.anchor = [p.feet[0].floor(), p.feet[1].floor() + 20.0 + c.rng.range(0, 20) as f32, p.feet[2].floor()];
}

fn select_next(f: &mut Fly) {
    f.angle += f.cw * 15f32.to_radians();
    f.to = [f.anchor[0] + f.dist * f.angle.cos(), f.anchor[1] + f.height, f.anchor[2] + f.dist * f.angle.sin()];
}

/// 毎 tick（ai::think から）。動きは m.vel に入れる（重力なし・空気 0.91 は mod.rs）
pub(super) fn think(m: &mut Mob, c: &mut super::ai::Ctx, target: Option<PlayerView>) {
    let d = m.def();
    let mut f = match m.ai.phantom.take() {
        Some(f) => f,
        None => {
            let mut f = Box::new(Fly {
                dist: 5.0 + c.rng.f32() * 10.0,
                height: -4.0 + c.rng.f32() * 9.0,
                cw: if c.rng.next() % 2 == 0 { 1.0 } else { -1.0 },
                speed: 0.1,
                anchor: [m.pos[0].floor(), m.pos[1].floor() + 5.0, m.pos[2].floor()],
                ..Default::default()
            });
            select_next(&mut f);
            f
        }
    };
    // 狙う（nearest_attackable_target: 人・64 まで・scan_interval 20）
    let mut target = target;
    if let Some(p) = &target {
        if super::ai::dist2(m.pos, p.feet) > 64.0 * 64.0 {
            target = None;
            m.ai.target = None;
        }
    }
    if target.is_none() && (c.tick + m.rid) % 20 == 0 {
        if let Some(p) = super::ai::find_player(m, c, 64.0, false).cloned() {
            m.ai.target = Some(p.id);
            // 狙い始め: 目印を人の上へ・すぐ（10 tick）急降下（Java の PhantomAttackStrategyGoal.start。BDS も出て数秒で来た）
            f.swoop = false;
            set_anchor_above(&mut f, &p, c);
            f.next_swoop = m.age + 10;
            f.first = true;
            target = Some(p);
        }
    }
    let hurt = m.immune_until > m.age;
    match &target {
        Some(p) if f.swoop => {
            // 急降下: 人の体の真ん中へ（Java の getY(0.5)）
            f.to = [p.feet[0], p.feet[1] + 0.9, p.feet[2]];
            let r = d.width / 2.0 + 0.2;
            let touch = (m.pos[0] - p.feet[0]).abs() < r + 0.3
                && (m.pos[2] - p.feet[2]).abs() < r + 0.3
                && m.pos[1] - 0.2 < p.feet[1] + 1.8
                && m.pos[1] + d.height + 0.2 > p.feet[1];
            if touch {
                c.actions.push(Action::Melee { mob: m.rid, target: p.id, dmg: d.attack });
                f.swoop = false;
                f.next_swoop = m.age + swoop_delay(c);
            } else if f.wall || hurt {
                f.swoop = false;
                f.next_swoop = m.age + swoop_delay(c);
            }
        }
        Some(p) if m.age >= f.next_swoop => {
            // 狙い始めの 1 回目はすぐ。2 回目からは 10〜20 秒ごとに試し、7 回に 1 回だけ急降下する（下の BDS の測り）
            if std::mem::take(&mut f.first) || c.rng.next() % 7 == 0 {
                f.swoop = true;
                // 急降下の始めに鳴く（BDS 1.26.70.3 12/24 bp/KaroFl1: 3 体とも、狙い始めの mob.warning と同じ tick に swoop。体の真ん中）
                c.actions.push(Action::Noise { mob: m.rid, name: "swoop", at: m.center(), named: true });
                set_anchor_above(&mut f, p, c);
                f.to = [p.feet[0], p.feet[1] + 0.9, p.feet[2]];
            } else {
                f.next_swoop = m.age + swoop_delay(c);
            }
        }
        _ => {}
    }
    if !f.swoop {
        circle(m, c, &mut f);
    }
    glide(m, &mut f);
    m.ai.look_at = None;
    m.ai.goal = None;
    m.ai.path.clear();
    m.ai.phantom = Some(f);
}

/// 目印のまわりを回る（circle_around_anchor・Java の PhantomCircleAroundAnchorGoal）
fn circle(m: &Mob, c: &mut super::ai::Ctx, f: &mut Fly) {
    // height_adjustment_chance 0.002857（1/350）・radius_adjustment_chance 0.004（1/250）
    if c.rng.next() % 350 == 0 {
        f.height = -4.0 + c.rng.f32() * 9.0;
    }
    if c.rng.next() % 250 == 0 {
        f.dist += 1.0;
        if f.dist > 15.0 {
            f.dist = 5.0;
            f.cw = -f.cw;
        }
    }
    // 着いた（goal_radius 1 ではなく Java と同じ 2: 速いので 1 だと回り込みが大きい。BDS と横の半径を比べて合わせた）
    if super::ai::dist2(f.to, m.pos) < 4.0 {
        select_next(f);
    }
    // 下・上がふさがっていたら高さを変える
    let b = [m.pos[0].floor() as i32, m.pos[1].floor() as i32, m.pos[2].floor() as i32];
    if f.to[1] < m.pos[1] && !c.t.boxes(c.sh, [b[0], b[1] - 1, b[2]]).is_empty() {
        f.height = f.height.max(1.0);
        select_next(f);
    }
    if f.to[1] > m.pos[1] && !c.t.boxes(c.sh, [b[0], b[1] + 1, b[2]]).is_empty() {
        f.height = f.height.min(-1.0);
        select_next(f);
    }
}

/// movement.glide（Java の PhantomMoveControl）: 向きは 1 tick に 4 度まで、速さは向きが合えば 1.8 へ、回っている間は 0.2 へ
fn glide(m: &mut Mob, f: &mut Fly) {
    // Java の向き: yaw 0 = +z。(yaw + 90) の cos/sin が x/z
    if std::mem::take(&mut f.wall) {
        m.yaw += 180.0;
        f.speed = 0.1;
    }
    let (mut dx, dy, mut dz) = (f.to[0] - m.pos[0], f.to[1] - m.pos[1], f.to[2] - m.pos[2]);
    let mut g = (dx * dx + dz * dz).sqrt();
    if g.abs() <= 1e-5 {
        return;
    }
    let h = 1.0 - (dy * 0.7).abs() / g;
    dx *= h;
    dz *= h;
    g = (dx * dx + dz * dz).sqrt();
    let i = (dx * dx + dz * dz + dy * dy).sqrt().max(1e-5);
    let old = m.yaw;
    let want = dz.atan2(dx).to_degrees();
    let cur = wrap_deg(m.yaw + 90.0);
    m.yaw = approach_deg(cur, want, 4.0) - 90.0;
    m.yaw = wrap_deg(m.yaw);
    m.head_yaw = m.yaw;
    if wrap_deg(old - m.yaw).abs() < 3.0 {
        f.speed = approach(f.speed, 1.8, 0.005 * (1.8 / f.speed));
    } else {
        f.speed = approach(f.speed, 0.2, 0.025);
    }
    let pitch = -(-dy).atan2(g).to_degrees();
    // 送る向き: 下へ向かうときは下向き（統合版の pitch は下が正）
    m.pitch = -pitch;
    let o = (m.yaw + 90.0).to_radians();
    let v = [f.speed * o.cos() * (dx / i).abs(), f.speed * pitch.to_radians().sin() * (dy / i).abs(), f.speed * o.sin() * (dz / i).abs()];
    for k in 0..3 {
        m.vel[k] += (v[k] - m.vel[k]) * 0.2;
    }
}

fn wrap_deg(a: f32) -> f32 {
    let mut a = a % 360.0;
    if a >= 180.0 {
        a -= 360.0;
    }
    if a < -180.0 {
        a += 360.0;
    }
    a
}

fn approach_deg(cur: f32, to: f32, step: f32) -> f32 {
    let diff = wrap_deg(to - cur);
    approach(cur, cur + diff, step)
}

fn approach(cur: f32, to: f32, step: f32) -> f32 {
    let step = step.abs();
    if cur < to { (cur + step).min(to) } else { (cur - step).max(to) }
}
