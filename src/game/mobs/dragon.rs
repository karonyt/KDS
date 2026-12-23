//! エンダードラゴン戦（エンド）。
//!
//! - 始まり: エンドに初めて人が来たとき（倒したことが無いか、戦いの途中で止めたとき）。中央の島の 0,0 に出口ゲートの台（岩盤）を作り、
//!   柱（terrain_gen::end_pillars）の上にエンドクリスタル、上空にドラゴンを出す。
//! - ドラゴンの動き（BDS 1.26.70.3 の実測に合わせた。体の当たり判定・道探しはしない。12/15）:
//!   出る所は (0, 台の面+64, 0)。回る（半径 40・30 度ごとの 12 個の節を時計回り・節の高さは台の面 +18〜+38・速さ 約 0.8/tick・
//!   節の 10 ブロック手前で次へ・1/8 で向きが変わる）。節に着くたびに 1/(3+残りの水晶) で台へ降りる（BDS は平均 16 秒で降りる）。
//!   ほかに人が輪の中にいるほど突っ込み 1/(2+d²/14.7)・火の玉 1/(2+d²/36)（d = 中心からの人の距離。BDS は d=30 で 300 秒に火の玉 7 回）。
//!   降りたら台の柱の上（面+4.1）に止まる: 20 ブロック以内に人がいなければ 102 tick（5.1 秒）、いれば 268 tick ごとに吠えて 4 回（53.6 秒）。
//!   飛び立つのは (-10, +24, 12) を通って輪の 60 度の節へ。体に触れた人へ 10（難しさで変わる）とノックバック（1 秒に 1 回）。
//! - 水晶: 32 ブロック以内のいちばん近い水晶から 10 tick に 1 回復（光線 = 水晶の BlockTarget をドラゴンへ）。
//!   壊れると爆発（6）、回復していた水晶ならドラゴンに 10。殴る・矢で壊れる（体力 1）。
//! - 死ぬ: ActorEvent 3（死ぬ）→ 0.6 秒後に音 → 8〜11 秒に経験値（初めて 12000・2 回目から 500）→ 11.2 秒（224 tick）で消える（BDS の実測。台の上で死ぬと動かない）
//!   → 出口ゲート（end_portal、入ると地上の出現地点へ。dimension.rs）・初めてならドラゴンの卵・エンドゲートウェイ 1 つ（20 まで）。
//! - ボスバー（BossEvent 74）: ドラゴンが見えている人へ。
//! - 残すもの（karo-state.json の end_fight）: 倒したか・戦いの途中か・ゲートウェイの数・残りの水晶・体力。
//!   ドラゴン・水晶はチャンクの記録へ書かない（起動し直すと記録から出し直す）。
//!
//! - 息（12/7）: 回っている間ときどき人へ近づいて火の玉（dragon_fireball。当たった所に BDS の spawn_aoe_cloud どおりの雲:
//!   半径 6・potion 23・同じ相手に 20 tick あける・ドラゴンには効かない。cloud.rs）。台に止まっている間は 2 秒と 7 秒で頭の前の地面へ
//!   息を吐く（半径 5・200 tick。Java の SittingFlaming の値）。
//! - ブロックを壊す（12/7）: 飛んでいる間 2 tick ごとに体・首・頭・両翼の箱（Java の部位の大きさ）に入ったブロックを消す（落とさない）。
//!   岩盤・エンドストーン・黒曜石・泣く黒曜石・鉄格子・ポータルの枠など（dragon_immune）とブロックエンティティは残す。mobgriefing が false なら壊さない。
//! - 部位の当たり（12/7）: 殴った所（ClickedPosition）・矢の当たった所が頭（体の前 4 ブロックより先）ならそのまま、ほかは 1/4 + min(傷, 1)（Java と同じ）。
//! - 呼び直す（12/7）: 倒したあと、出口ゲートの縁の 4 か所（中心から東西南北に 3）にエンドクリスタルを置くと、
//!   ゲートを閉じ → 水晶の光線が空へ → 柱を 1 本ずつ照らして爆発の絵 → 4 つが爆発して消え（ブロックは壊さない）、ドラゴンと柱の水晶が出る。
//!   儀式の間の 4 つは壊れない。置いたクリスタル（placed）はどこでも、殴る・矢・爆発で壊れて爆発 6。保存しない（起動し直すと消える）。
//!
//! 軽さ: エンドに人がいるときだけ動く。1 tick にするのは、ドラゴン 1 体と水晶 10 個・エンドにいる人の数だけ。
//! 未: 外の島の地形・息の雲をガラス瓶で汲む・置いたクリスタルの保存。

use super::*;
use crate::game::dim;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Circle,
    Charge(ConnId),
    Land,
    Perch,
    Takeoff,
    Dying,
    /// 人へ近づいて火の玉を撃つ
    Strafe(ConnId),
}

pub struct Fight {
    /// 記録を読み、出口ゲートの台を確かめた
    ready: bool,
    /// 出口ゲートの面の高さ
    pub portal_y: i32,
    pub dragon: Option<u64>,
    /// (水晶の rid, 柱の番号, 位置)
    crystals: Vec<(u64, usize, [f32; 3])>,
    phase: Phase,
    phase_t: u32,
    goal: [f32; 3],
    /// 回る輪の今の節（0〜11。30 度ごと）
    node: i32,
    dir: f32,
    perch_hp: f32,
    /// 人が近くにいて長く居座る（実測の 4 回の吠え）
    perch_aggr: bool,
    healer: Option<u64>,
    dying: u32,
    xp_left: i32,
    hit_at: HashMap<ConnId, u64>,
    /// ボスバーを出している人
    bar: HashSet<ConnId>,
    bar_hp: f32,
    /// 置いたエンドクリスタル（どの次元でも。placed_tick）
    pub placed: Vec<u64>,
    /// 呼び直しの儀式の tick と、使っている 4 つ
    respawn: Option<u32>,
    ritual: Vec<u64>,
}

impl Default for Fight {
    fn default() -> Self {
        Self {
            ready: false,
            portal_y: 64,
            dragon: None,
            crystals: vec![],
            phase: Phase::Circle,
            phase_t: 0,
            goal: [0.0, 100.0, 0.0],
            node: 0,
            dir: -1.0,
            perch_hp: 0.0,
            perch_aggr: false,
            healer: None,
            dying: 0,
            xp_left: 0,
            hit_at: HashMap::new(),
            bar: HashSet::new(),
            bar_hp: -1.0,
            placed: vec![],
            respawn: None,
            ritual: vec![],
        }
    }
}

const DRAGON: &str = "minecraft:ender_dragon";
const CRYSTAL: &str = "minecraft:ender_crystal";
/// 死ぬ絵の長さ（BDS の実測: /kill から 11.2 秒＝224 tick で消え、出口ゲートと卵が一度に出る）
const DYING_TICKS: u32 = 224;
/// 台に止まって人が近くにいるときの吠える間隔（tick・BDS の実測 13.4 秒）
const PERCH_CYCLE: u32 = 268;

/// BossEvent（74）。0 出す・2 消す・4 体力の割合。色 5 = 紫。
fn boss_event(uid: u64, ev: u8, title: &str, hp: f32) -> Vec<u8> {
    packet(74, |w| {
        w.vari64(uid as i64).u8(ev).string(title).string("").f32(hp).u8(5).u8(0);
    })
}

fn hdist(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt()
}

/// 向き（yaw 度）の前（水平の単位ベクトル）
fn forward(yaw: f32) -> [f32; 2] {
    let r = yaw.to_radians();
    [-r.sin(), r.cos()]
}

/// 頭の位置（体の前 6.5・上 2）
fn head_of(d: &Mob) -> [f32; 3] {
    let f = forward(d.yaw);
    [d.pos[0] + f[0] * 6.5, d.pos[1] + 2.0, d.pos[2] + f[1] * 6.5]
}

/// エンダードラゴンへの傷を部位で変える（at = 当たった所。頭ならそのまま、ほかは 1/4 + min(傷, 1)）。ほかのモブはそのまま。
pub fn part_damage(d: &Mob, dmg: f32, at: Option<[f32; 3]>) -> f32 {
    if d.def().id != DRAGON {
        return dmg;
    }
    let head = at.is_some_and(|p| {
        let f = forward(d.yaw);
        (p[0] - d.pos[0]) * f[0] + (p[2] - d.pos[2]) * f[1] > 4.0
    });
    let v = if head { dmg } else { dmg / 4.0 + dmg.min(1.0) };
    if dbg() {
        eprintln!("エンド: ドラゴンの{}に {dmg:.1} → {v:.1}", if head { "頭" } else { "体" });
    }
    v
}

/// ドラゴンが壊せないブロック（Java の dragon_immune と、壊さず通り抜けるもの）
fn dragon_immune(name: &str) -> bool {
    matches!(
        name.trim_start_matches("minecraft:"),
        "bedrock" | "end_stone" | "obsidian" | "crying_obsidian" | "iron_bars" | "end_portal_frame" | "end_portal" | "end_gateway" | "barrier" | "command_block" | "chain_command_block" | "repeating_command_block" | "structure_block" | "structure_void" | "jigsaw" | "moving_block" | "respawn_anchor" | "reinforced_deepslate" | "allow" | "deny" | "border_block" | "light_block" | "fire" | "soul_fire" | "dragon_egg"
    ) || name.starts_with("minecraft:light_block")
}

/// 飛んでいるドラゴンの部位の箱に入ったブロックを消す（落とさない）。
fn break_blocks(d: &Mob, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox) {
    let Some(w) = shared.world_in(dim::END) else { return };
    let f = forward(d.yaw);
    let r = [f[1], -f[0]];
    let p = d.pos;
    // (中心の前, 横, 下からの高さ, 幅/2, 高さ)
    let parts: [(f32, f32, f32, f32, f32); 5] = [(0.0, 0.0, 0.0, 2.5, 3.0), (5.5, 0.0, 1.0, 1.5, 3.0), (6.5, 0.0, 2.0, 0.5, 1.0), (0.0, 4.5, 2.0, 2.0, 2.0), (0.0, -4.5, 2.0, 2.0, 2.0)];
    let boxes: Vec<[f32; 6]> = parts
        .iter()
        .map(|&(fw, side, y, hw, h)| {
            let c = [p[0] + f[0] * fw + r[0] * side, p[2] + f[1] * fw + r[1] * side];
            [c[0] - hw, p[1] + y, c[1] - hw, c[0] + hw, p[1] + y + h, c[1] + hw]
        })
        .collect();
    let min = [0, 1, 2].map(|i| boxes.iter().map(|b| b[i]).fold(f32::MAX, f32::min).floor() as i32);
    let max = [3, 4, 5].map(|i| boxes.iter().map(|b| b[i]).fold(f32::MIN, f32::max).floor() as i32);
    let (lo, hi) = crate::world::terrain_gen::y_range(dim::END);
    let (min, max) = ([min[0], min[1].max(lo), min[2]], [max[0], max[1].min(hi - 1), max[2]]);
    if min[1] > max[1] {
        return;
    }
    let area = w.read_box(min, max, &shared.blocks, shared.air, shared.fallback_block);
    let (sy, sz) = ((max[1] - min[1] + 1) as usize, (max[2] - min[2] + 1) as usize);
    let mut list = vec![];
    for x in min[0]..=max[0] {
        for z in min[2]..=max[2] {
            for y in min[1]..=max[1] {
                let h = area[(((x - min[0]) as usize) * sz + (z - min[2]) as usize) * sy + (y - min[1]) as usize];
                if h == shared.air {
                    continue;
                }
                let c = [x as f32 + 0.5, y as f32 + 0.5, z as f32 + 0.5];
                if !boxes.iter().any(|b| c[0] >= b[0] && c[0] <= b[3] && c[1] >= b[1] && c[1] <= b[4] && c[2] >= b[2] && c[2] <= b[5]) {
                    continue;
                }
                let name = shared.blocks.by_hash(h).map(|b| b.name.as_str()).unwrap_or("");
                if dragon_immune(name) || w.block_entity([x, y, z], &shared.blocks, shared.fallback_block).is_some() {
                    continue;
                }
                list.push(([x, y, z], shared.air));
            }
        }
    }
    if list.is_empty() {
        return;
    }
    if dbg() {
        eprintln!("エンド: ドラゴンがブロックを {} 個壊した（{:?} など）", list.len(), list[0].0);
    }
    let at = list[list.len() / 2].0;
    crate::game::dimension::put_blocks(sessions, shared, dim::END, &list, out);
    // 壊した所の爆発の絵（1 回に 1 つ）
    let c = [at[0] as f32 + 0.5, at[1] as f32 + 0.5, at[2] as f32 + 0.5];
    for (&id, s) in sessions.iter() {
        if s.state == State::InGame && s.dim == dim::END {
            out.push(id, pk::level_event(2026, c, 0));
        }
    }
}

/// ドラゴンの火の玉を撃つ（頭から人の胴へ）
fn shoot_fireball(m: &mut Mobs, shared: &Shared, out: &mut Outbox, d: &Mob, to: [f32; 3]) {
    let from = head_of(d);
    let v = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-3);
    // BDS の projectile power 1.3（ガストの 1.6 を 0.8 にしたのと同じ割合）
    let vel = v.map(|x| x / l * 0.65);
    let rid = shared.next_entity_id();
    let ex = super::arrows::ArrowEx { fireball: 3, ..Default::default() };
    let a = Arrow { rid, pos: from, vel, owner: d.rid, owner_name: "ender_dragon".into(), age: 0, stuck: false, viewers: d.viewers.clone(), shooter: None, ex, dim: dim::END };
    send_to(out, &a.viewers, &super::arrows::arrow_add(&a));
    send_to(out, &d.viewers, &mob_sound("shoot", from, DRAGON));
    crate::script::events::other_spawned(rid, super::arrows::arrow_type(&a), a.pos, a.dim);
    m.arrows.insert(rid, a);
    if dbg() {
        eprintln!("エンド: ドラゴンが火の玉 {rid} を撃った {from:?} → {to:?}");
    }
}

/// ドラゴンの火の玉が当たった（arrows.rs から。今の次元）: ドラゴンの息の雲（BDS の dragon_fireball: 半径 6・120 秒・potion 23）
pub fn fireball_hit(m: &mut Mobs, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, p: [f32; 3], owner: u64) {
    super::cloud::spawn_with(m, shared, sessions, out, p, 23, super::cloud::dragon_breath(6.0, 2400, Some(owner)));
    if dbg() {
        eprintln!("エンド: ドラゴンの息の雲 {p:?}");
    }
}

fn hash_of(shared: &Shared, name: &str) -> Option<u32> {
    shared.blocks.default_of(name).map(|b| b.network_hash)
}

/// 出口ゲートの台（py = ゲートの面）。active なら中に end_portal。Java の EndPodiumFeature と同じ形:
/// - 距離は整数の位置どうし（高さの差も入る）。内側は距離 2.5 未満、縁は 3.5 未満
/// - 面の 1 つ下: 内側は岩盤・縁はエンドストーン。面: 縁は岩盤・内側は end_portal（active）か空気。面より上（+32 まで）: 空気
/// - 真ん中の柱（面から 4 段の岩盤）と、面の 2 つ上の柱の 4 方に外向きの松明
pub fn podium(sessions: &HashMap<ConnId, Session>, shared: &Shared, py: i32, active: bool, out: &mut Outbox) {
    let (Some(bedrock), Some(portal), Some(stone), Some(torch)) =
        (hash_of(shared, "minecraft:bedrock"), hash_of(shared, "minecraft:end_portal"), hash_of(shared, "minecraft:end_stone"), hash_of(shared, "minecraft:torch"))
    else {
        return;
    };
    let mut list = vec![];
    for y in py - 1..=py + 32 {
        for x in -4..=4 {
            for z in -4..=4 {
                let d2 = (x * x + (y - py) * (y - py) + z * z) as f64;
                let inner = d2 < 2.5 * 2.5;
                if !inner && d2 >= 3.5 * 3.5 {
                    continue;
                }
                let b = if y < py {
                    if inner { bedrock } else { stone }
                } else if y > py {
                    shared.air
                } else if !inner {
                    bedrock
                } else if active {
                    portal
                } else {
                    shared.air
                };
                list.push(([x, y, z], b));
            }
        }
    }
    for y in py..py + 4 {
        list.push(([0, y, 0], bedrock));
    }
    // 松明（統合版の torch_facing_direction は Java の WALL_TORCH の facing と同じ向き: 柱から外へ）
    for (dx, dz, f) in [(0, -1, "north"), (0, 1, "south"), (-1, 0, "west"), (1, 0, "east")] {
        let t = crate::game::blocks::state::set(&shared.blocks, torch, &[("torch_facing_direction", crate::game::blocks::state::V::S(f))]);
        list.push(([dx, py + 2, dz], t));
    }
    crate::game::dimension::put_blocks(sessions, shared, dim::END, &list, out);
}

/// i 番目のエンドゲートウェイの位置（半径 96・y 75。Java と同じ 18 度ごと、順はばらして）
pub fn gateway_pos(i: u32) -> [i32; 3] {
    let a = ((i * 7) % 20) as f32 * std::f32::consts::TAU / 20.0;
    [(96.0 * a.cos()).floor() as i32, 75, (96.0 * a.sin()).floor() as i32]
}

/// ゲートウェイ（end_gateway と上下の岩盤）を置く。
pub fn put_gateway(sessions: &HashMap<ConnId, Session>, shared: &Shared, p: [i32; 3], out: &mut Outbox) {
    let (Some(bedrock), Some(gw)) = (hash_of(shared, "minecraft:bedrock"), hash_of(shared, "minecraft:end_gateway")) else { return };
    let list = [([p[0], p[1] - 1, p[2]], bedrock), (p, gw), ([p[0], p[1] + 1, p[2]], bedrock)];
    crate::game::dimension::put_blocks(sessions, shared, dim::END, &list, out);
}

/// 出口ゲートの面の高さを決める（既にある台の岩盤の柱 → その 3 下。無ければ島の上の 1 上）。
fn find_portal_y(shared: &Shared) -> Option<i32> {
    let w = shared.world_in(dim::END)?;
    let bedrock = hash_of(shared, "minecraft:bedrock")?;
    let col = w.read_box([0, 0, 0], [0, 200, 0], &shared.blocks, shared.air, shared.fallback_block);
    // 上から見て最初のブロックが岩盤で、その 4 段下も岩盤（台の底）なら、作った台
    if let Some(top) = (0..col.len()).rev().find(|&y| col[y] != shared.air) {
        if col[top] == bedrock && top >= 4 && col[top - 4] == bedrock {
            return Some(top as i32 - 3);
        }
    }
    let top = w.top_y(5, 0, &shared.blocks, shared.air, shared.fallback_block).or_else(|| crate::world::terrain_gen::end_island(0, 0).map(|t| t.0))?;
    Some(top + 1)
}

fn setup(m: &mut Mobs, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox) -> bool {
    let Some(py) = find_portal_y(shared) else { return false };
    let f = &mut m.fight;
    f.portal_y = py;
    f.ready = true;
    let killed = shared.ws.end_fight.lock().unwrap().killed;
    podium(sessions, shared, py, killed, out);
    eprintln!("エンド: 出口ゲートの台 y={py}（倒した: {killed}）");
    true
}

/// 柱の中心の岩盤（水晶の台）の高さ。柱の高さ ph は生成と同じ式なので正しい。
/// 前は柱の列の「いちばん上のブロック」+1 に出していた: 檻（鉄格子）の柱は檻の上、檻なしの柱は火の上に浮き、
/// チャンクがまだ読まれていないと None で水晶を出さなかった（初回の戦いで柱の上に水晶が無かった）。
/// 読まれていれば実際の岩盤を探し（ph の前後）、無ければ ph。
fn pillar_bedrock_y(shared: &Shared, px: i32, pz: i32, ph: i32) -> i32 {
    if let (Some(w), Some(bedrock)) = (shared.world_in(dim::END), hash_of(shared, "minecraft:bedrock")) {
        for y in (ph - 6..=ph + 6).rev() {
            if w.block_at([px, y, pz], &shared.blocks, shared.air, shared.fallback_block) == Some(bedrock) {
                return y;
            }
        }
    }
    ph
}

/// 戦いを始める（ドラゴンと残っている水晶を出す）。
fn start(m: &mut Mobs, shared: &Shared) {
    let t = tables();
    let (Some(&dragon_def), Some(&crystal_def)) = (t.by_id.get(DRAGON), t.by_id.get(CRYSTAL)) else { return };
    let mut save = shared.ws.end_fight.lock().unwrap();
    let py = m.fight.portal_y;
    let rid = m.spawn(shared, dragon_def, [0.0, (py + 64).min(200) as f32, 0.0], 0.0, false);
    if let Some(d) = m.list.get_mut(&rid) {
        d.boss = true;
        if save.active && save.dragon_hp > 0.0 {
            d.health = save.dragon_hp.min(d.def().health);
        }
    }
    m.fight.dragon = Some(rid);
    m.fight.crystals.clear();
    for (i, &(px, pz, _, ph)) in crate::world::terrain_gen::end_pillars().iter().enumerate() {
        if save.crystals & (1 << i) == 0 {
            continue;
        }
        let top = pillar_bedrock_y(shared, px, pz, ph);
        let pos = [px as f32 + 0.5, top as f32 + 1.0, pz as f32 + 0.5];
        let c = m.spawn(shared, crystal_def, pos, 0.0, false);
        if let Some(x) = m.list.get_mut(&c) {
            x.boss = true;
            x.on_ground = true;
        }
        m.fight.crystals.push((c, i, pos));
    }
    save.active = true;
    shared.ws.mark_dirty();
    let f = &mut m.fight;
    f.phase = Phase::Circle;
    f.phase_t = 0;
    f.node = 0;
    f.goal = [RING_R, (py + 28) as f32, 0.0];
    f.healer = None;
    eprintln!("エンド: ドラゴン {rid} を出した（体力 {}・水晶 {} 個）", m.list.get(&rid).map(|d| d.health).unwrap_or(0.0), m.fight.crystals.len());
}

/// 試験用: 回る点ごとに必ず火の玉を撃ちに行く（KARO_DRAGON_STRAFE=1）・必ず台に降りる（KARO_DRAGON_PERCH=1）
fn force_strafe() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("KARO_DRAGON_STRAFE").is_ok_and(|v| v == "1"))
}
fn force_perch() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("KARO_DRAGON_PERCH").is_ok_and(|v| v == "1"))
}

/// エンドクリスタルを置く（ride::place_item から）。黒曜石か岩盤の上で、上 2 つが空気なら。置いたら true。
pub fn place_crystal(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, pos: [i32; 3], out: &mut Outbox) -> bool {
    let Some(w) = shared.world() else { return false };
    let at = |p: [i32; 3]| w.block_at(p, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
    let name = shared.blocks.by_hash(at(pos)).map(|b| b.name.as_str()).unwrap_or("");
    if !matches!(name, "minecraft:obsidian" | "minecraft:bedrock") {
        return false;
    }
    if at([pos[0], pos[1] + 1, pos[2]]) != shared.air || at([pos[0], pos[1] + 2, pos[2]]) != shared.air {
        return false;
    }
    let p = [pos[0] as f32 + 0.5, pos[1] as f32 + 1.0, pos[2] as f32 + 0.5];
    // ほかのモブ（クリスタル）と重なるなら置かない
    let d = dim::current();
    if ents.mobs.list.values().any(|x| x.dim == d && x.dead.is_none() && (x.pos[0] - p[0]).abs() < 1.0 && (x.pos[2] - p[2]).abs() < 1.0 && (x.pos[1] - p[1]).abs() < 2.0) {
        return false;
    }
    let Some(&def) = tables().by_id.get(CRYSTAL) else { return false };
    let rid = ents.mobs.spawn(shared, def, p, 0.0, false);
    if let Some(x) = ents.mobs.list.get_mut(&rid) {
        x.boss = true;
        x.no_base = true;
        x.on_ground = true;
    }
    ents.mobs.fight.placed.push(rid);
    if dbg() {
        eprintln!("置く: エンドクリスタル {rid} {p:?}（次元 {d}）");
    }
    if sessions.get(&id).is_some_and(|s| s.game_mode != 1) {
        super::life::use_held(sessions, shared, id, None, out);
    }
    true
}

/// 置いたクリスタルが壊れたら爆発（6）。儀式の 4 つは壊れない。
pub fn placed_tick(m: &mut Mobs, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, difficulty: i32) {
    let mut boom = vec![];
    let ritual = &m.fight.ritual;
    let list = &mut m.list;
    m.fight.placed.retain(|rid| match list.get_mut(rid) {
        Some(c) if c.health > 0.0 && c.dead.is_none() => true,
        Some(c) if ritual.contains(rid) => {
            c.health = 1.0;
            true
        }
        Some(c) => {
            boom.push((*rid, c.pos, c.dim));
            false
        }
        None => false,
    });
    for (rid, pos, d) in boom {
        let _d = dim::enter(d);
        m.remove(shared, rid, out);
        let grief = shared.body.gamerules.bool("mobgriefing");
        if dbg() {
            eprintln!("エンド: 置いたクリスタル {rid} が壊れた {pos:?}");
        }
        explode(m, shared, ents, sessions, out, rng, [pos[0], pos[1], pos[2]], 6.0, grief, difficulty, None);
    }
}

/// 出口ゲートの縁の 4 か所（中心から東西南北に 3、ゲートの面の上）
fn ritual_spots(py: i32) -> [[i32; 3]; 4] {
    [[3, py + 1, 0], [-3, py + 1, 0], [0, py + 1, 3], [0, py + 1, -3]]
}

/// 4 か所すべてに置いたクリスタルがあれば儀式を始める
fn check_ritual(m: &mut Mobs) {
    if !m.fight.ready {
        return;
    }
    let mut use_ = vec![];
    for sp in ritual_spots(m.fight.portal_y) {
        let found = m.fight.placed.iter().copied().find(|r| m.list.get(r).is_some_and(|c| c.dim == dim::END && c.health > 0.0 && c.pos[0].floor() as i32 == sp[0] && c.pos[2].floor() as i32 == sp[2] && (c.pos[1].floor() as i32 - sp[1]).abs() <= 1));
        match found {
            Some(r) => use_.push(r),
            None => return,
        }
    }
    eprintln!("エンド: 呼び直しの儀式を始める（クリスタル {use_:?}）");
    m.fight.ritual = use_;
    m.fight.respawn = Some(0);
}

/// 儀式の長さ（tick）: 0 ゲートを閉じて光線を空へ → 40 から 20 tick ごとに柱を 1 本ずつ → 260 で呼ぶ
const RITUAL_PILLARS_AT: u32 = 40;
const RITUAL_END: u32 = RITUAL_PILLARS_AT + 20 * 10 + 20;

fn ritual_tick(m: &mut Mobs, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, difficulty: i32) {
    let Some(t) = m.fight.respawn else { return };
    let t = t + 1;
    m.fight.respawn = Some(t);
    let py = m.fight.portal_y;
    // 儀式の水晶が消えた（/kill など）: やめる
    if m.fight.ritual.iter().any(|r| !m.list.contains_key(r)) {
        for r in std::mem::take(&mut m.fight.ritual) {
            if let Some(c) = m.list.get_mut(&r) {
                c.beam = None;
                send_to(out, &c.viewers, &c.meta_packet(m.tick));
            }
        }
        m.fight.respawn = None;
        eprintln!("エンド: 儀式の水晶が無くなったのでやめた");
        return;
    }
    let pillars = crate::world::terrain_gen::end_pillars();
    let beam = if t == 1 {
        podium(sessions, shared, py, false, out);
        Some([0, py + 40, 0])
    } else if t >= RITUAL_PILLARS_AT && (t - RITUAL_PILLARS_AT) % 20 == 0 && ((t - RITUAL_PILLARS_AT) / 20) < pillars.len() as u32 {
        let (px, pz, _, ph) = pillars[((t - RITUAL_PILLARS_AT) / 20) as usize];
        let top = pillar_bedrock_y(shared, px, pz, ph);
        // 柱の上に爆発の絵
        let c = [px as f32 + 0.5, top as f32 + 1.5, pz as f32 + 0.5];
        for (&id, s) in sessions.iter() {
            if s.state == State::InGame && s.dim == dim::END {
                out.push(id, pk::level_event(2026, c, 0));
            }
        }
        Some([px, top + 1, pz])
    } else {
        None
    };
    if let Some(b) = beam {
        for &r in &m.fight.ritual {
            if let Some(c) = m.list.get_mut(&r) {
                c.beam = Some(b);
                send_to(out, &c.viewers, &c.meta_packet(m.tick));
            }
        }
    }
    if t < RITUAL_END {
        return;
    }
    // 呼ぶ: 4 つは爆発して消え（ブロックは壊さない）、ドラゴンと柱の水晶が出る
    m.fight.respawn = None;
    for r in std::mem::take(&mut m.fight.ritual) {
        let Some(pos) = m.list.get(&r).map(|c| c.pos) else { continue };
        m.fight.placed.retain(|x| *x != r);
        m.remove(shared, r, out);
        explode(m, shared, ents, sessions, out, rng, [pos[0], pos[1], pos[2]], 6.0, false, difficulty, None);
    }
    {
        let mut s = shared.ws.end_fight.lock().unwrap();
        s.active = true;
        s.crystals = 0x3ff;
        s.dragon_hp = 0.0;
    }
    shared.ws.mark_dirty();
    start(m, shared);
    eprintln!("エンド: 儀式でドラゴンを呼び直した");
}

/// 回る輪（BDS 1.26.70.3 の実測: 半径 約 40・節は 30 度ごとの 12 個・向きは上から見て時計回り（角度が減る）・
/// 高さは出口ゲートの面の +17〜+40 ほど。1/8 で向きが変わる）
const RING_R: f32 = 40.0;

fn ring_goal(f: &Fight, rng: &mut Rng) -> [f32; 3] {
    let a = f.node as f32 * std::f32::consts::TAU / 12.0;
    [RING_R * a.cos(), f.portal_y as f32 + 18.0 + rng.f32() * 20.0, RING_R * a.sin()]
}

/// 次の回る点
fn next_waypoint(f: &mut Fight, rng: &mut Rng) {
    // Java と同じ: 1/8 で向きを変え、そのときは反対側（6 つ先）の節へ（BDS も輪の内側を横切る道を飛ぶ）
    if rng.next() % 8 == 0 {
        f.dir = -f.dir;
        f.node += 6;
    }
    f.node = (f.node + f.dir as i32).rem_euclid(12);
    f.goal = ring_goal(f, rng);
}

/// 毎 tick（mobs::tick から。エンドにいる人の写しを渡す）。
#[allow(clippy::too_many_arguments)]
pub fn tick(m: &mut Mobs, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, players: &[PlayerView], difficulty: i32) {
    if players.is_empty() {
        // エンドに誰もいない: ボスバーの記録だけ片付ける（次元を変えた人のクライアントは自分で消す）
        m.fight.bar.clear();
        return;
    }
    if shared.world_in(dim::END).is_none() {
        return;
    }
    let _dim = dim::enter(dim::END);
    let now = m.tick;
    if !m.fight.ready {
        if now % 20 != 0 || !setup(m, shared, sessions, out) {
            return;
        }
    }
    // 呼び直しの儀式（倒したあと、出口ゲートの縁に置いた 4 つ）
    if m.fight.respawn.is_some() {
        ritual_tick(m, shared, ents, sessions, out, rng, difficulty);
        return;
    }
    if now % 10 == 0 && !m.fight.placed.is_empty() && m.fight.dragon.is_none() {
        let s = shared.ws.end_fight.lock().unwrap().clone();
        if s.killed && !s.active {
            check_ritual(m);
        }
    }
    // 始める（倒していない・途中で止めた）
    if m.fight.dragon.is_some_and(|r| !m.list.contains_key(&r)) {
        m.fight.dragon = None;
    }
    if m.fight.dragon.is_none() {
        let s = shared.ws.end_fight.lock().unwrap().clone();
        if !s.killed || s.active {
            start(m, shared);
        }
        if m.fight.dragon.is_none() {
            return;
        }
    }
    let Some(drid) = m.fight.dragon else { return };

    // ---- 水晶 ----
    let mut broken = vec![];
    for (i, &(rid, pillar, pos)) in m.fight.crystals.iter().enumerate() {
        match m.list.get_mut(&rid) {
            Some(c) if c.health > 0.0 && c.dead.is_none() => {
                c.age += 1;
            }
            _ => broken.push((i, rid, pillar, pos)),
        }
    }
    for &(_, rid, pillar, pos) in broken.iter().rev() {
        m.remove(shared, rid, out);
        m.fight.crystals.retain(|c| c.0 != rid);
        {
            let mut s = shared.ws.end_fight.lock().unwrap();
            s.crystals &= !(1u16 << pillar);
        }
        shared.ws.mark_dirty();
        let grief = shared.body.gamerules.bool("mobgriefing");
        explode(m, shared, ents, sessions, out, rng, [pos[0], pos[1], pos[2]], 6.0, grief, difficulty, None);
        if m.fight.healer == Some(rid) {
            m.fight.healer = None;
            if let Some(d) = m.list.get_mut(&drid) {
                d.immune_until = 0;
                d.hurt(10.0, &Hit { player: None, fire: false, from: None, kb: 0.0, cause: "entity_explosion" }, out);
            }
        }
        if dbg() {
            eprintln!("エンド: 水晶 {rid}（柱 {pillar}）が壊れた。残り {}", m.fight.crystals.len());
        }
    }

    // ---- ドラゴン ----
    let Some(mut d) = m.list.remove(&drid) else { return };
    d.age += 1;
    let f = &mut m.fight;
    f.phase_t += 1;
    let py = f.portal_y as f32;
    let perch = [-0.5, py + 4.1, 0.0];
    if d.health <= 0.0 && f.phase != Phase::Dying {
        f.phase = Phase::Dying;
        f.phase_t = 0;
        f.dying = 0;
        let first = !shared.ws.end_fight.lock().unwrap().killed;
        f.xp_left = if first { 12000 } else { 500 };
        // 実測（BDS）: 死んだ瞬間に ActorEvent 3（死ぬ）、0.6 秒（12 tick）後に音 death。そのあと 8 秒は何も出ない
        send_to(out, &d.viewers, &pk::actor_event(drid, 3, 0));

        eprintln!("エンド: ドラゴンが倒れた（初めて: {first}）");
    }
    let alive_crystals = f.crystals.len();
    let mut speed = 0.0;
    let mut shot: Option<[f32; 3]> = None;
    let mut flame: Option<[f32; 3]> = None;
    match f.phase {
        Phase::Circle => {
            speed = 0.8;
            if dist(d.pos, f.goal) < 10.0 || f.phase_t > 400 {
                next_waypoint(f, rng);
                f.phase_t = 0;
                let targets: Vec<&PlayerView> = players.iter().filter(|p| p.targetable && hdist(p.feet, [0.0, 0.0, 0.0]) < 150.0).collect();
                // 実測（BDS）: 節に着くたびに 1/(3+残りの水晶) で着地へ。人が輪の中にいるほど火の玉・突っ込みが多い
                let near = targets.iter().min_by(|a, b| hdist(a.feet, [0.0; 3]).total_cmp(&hdist(b.feet, [0.0; 3]))).copied();
                let (fs, fp) = (force_strafe(), force_perch());
                if fp || (!fs && rng.next() % (3 + alive_crystals as u64) == 0) {
                    f.phase = Phase::Land;
                } else if let Some(p) = near {
                    let h2 = hdist(p.feet, [0.0; 3]).powi(2);
                    if !fs && rng.f32() < 1.0 / (2.0 + h2 / 14.7) {
                        f.phase = Phase::Charge(p.id);
                    } else if fs || rng.f32() < 1.0 / (2.0 + h2 / 36.0) {
                        f.phase = Phase::Strafe(p.id);
                    }
                }
            }
        }
        Phase::Charge(id) => {
            speed = 1.1;
            match players.iter().find(|p| p.id == id && p.targetable) {
                Some(p) if f.phase_t < 140 && dist(d.pos, p.feet) > 3.0 => f.goal = [p.feet[0], p.feet[1] + 1.0, p.feet[2]],
                _ => {
                    // 突っ込み終わり: 上へ抜けて回る
                    f.phase = Phase::Circle;
                    f.phase_t = 0;
                    f.goal = [d.pos[0] + d.vel[0] * 30.0, py + 30.0, d.pos[2] + d.vel[2] * 30.0];
                }
            }
        }
        Phase::Strafe(id) => {
            // 人の上の方へ近づき、40 ブロック以内で 1 発撃って回るのへ戻る
            speed = 0.9;
            match players.iter().find(|p| p.id == id && p.targetable) {
                Some(p) if f.phase_t < 300 => {
                    let body = [p.feet[0], p.feet[1] + 0.9, p.feet[2]];
                    f.goal = [p.feet[0], p.feet[1] + 12.0, p.feet[2]];
                    if f.phase_t >= 20 && dist(head_of(&d), body) < 40.0 {
                        shot = Some(body);
                        f.phase = Phase::Circle;
                        f.phase_t = 0;
                        next_waypoint(f, rng);
                    }
                }
                _ => {
                    f.phase = Phase::Circle;
                    f.phase_t = 0;
                    next_waypoint(f, rng);
                }
            }
        }
        Phase::Land => {
            // 実測（BDS）: 速さ 0.9 のまま台の上（出口ゲートの柱の上）へ入り、ほぼ止まらずに止まる
            speed = 0.9;
            f.goal = perch;
            if dist(d.pos, perch) < 2.0 || f.phase_t > 600 {
                f.phase = Phase::Perch;
                f.phase_t = 0;
                f.perch_hp = d.health;
                d.pos = perch;
                d.vel = [0.0; 3];
            }
        }
        Phase::Perch => {
            d.vel = [0.0; 3];
            d.pos = perch;
            // いちばん近い人の方を向く
            if let Some(p) = players.iter().filter(|p| p.targetable).min_by(|a, b| hdist(a.feet, perch).total_cmp(&hdist(b.feet, perch))) {
                d.yaw = (-(p.feet[0] - perch[0]).atan2(p.feet[2] - perch[2])).to_degrees();
            }
            let near = players.iter().any(|p| p.targetable && dist(p.feet, perch) < 20.0);
            // 実測（BDS）: 20 ブロック以内に人がいなければ 102 tick（5.1 秒）で飛び立つ。人がいると 268 tick ごとに吠えて（2 秒）4 回（53.6 秒）居座る
            let cycle = f.phase_t % PERCH_CYCLE;
            if near && (cycle == 40 || cycle == 140) {
                flame = Some(head_of(&d));
            }
            let stay = if f.perch_aggr { PERCH_CYCLE * 4 } else { 102 };
            if f.phase_t == 100 && near {
                f.perch_aggr = true;
            }
            if f.phase_t >= stay || f.perch_hp - d.health >= 25.0 {
                f.phase = Phase::Takeoff;
                f.phase_t = 0;
                f.perch_aggr = false;
                f.goal = [-10.0, py + 24.0, 12.0];
            }
        }
        Phase::Takeoff => {
            // 実測（BDS）: 0.3 秒かけてゆっくり浮き、(-10, +22, 12) あたりを通って輪の 30 度の節へ（時計回り）
            speed = if f.phase_t < 6 { 0.1 } else { 0.8 };
            if dist(d.pos, f.goal) < 6.0 || f.phase_t > 120 {
                f.phase = Phase::Circle;
                f.phase_t = 0;
                f.node = 2;
                f.dir = -1.0;
                next_waypoint(f, rng);
            }
        }
        Phase::Dying => {
            f.dying += 1;
            if f.dying == 12 {
                send_to(out, &d.viewers, &mob_sound("death", d.pos, DRAGON));
            }
            // 実測（BDS）: 台に止まっているときに死ぬと動かない。飛んでいるときは台へ向かう（Java と同じ）
            if hdist(d.pos, perch) > 2.0 {
                speed = 0.5;
                f.goal = perch;
            } else {
                d.vel = [0.0; 3];
            }
            // 経験値: 実測（BDS）は 8 秒〜11 秒（160〜224 tick）に 65 個ほど。160 tick から 5 tick ごとに 7%、終わりに残り。出る場所は体の少し上
            let total = if shared.ws.end_fight.lock().unwrap().killed { 500 } else { 12000 };
            let drop = if f.dying >= DYING_TICKS { f.xp_left } else if f.dying >= 160 && f.dying % 5 == 0 { (total * 7 / 100).min(f.xp_left) } else { 0 };
            if drop > 0 {
                f.xp_left -= drop;
                ents.orbs.spawn(shared, sessions, out, [d.pos[0], d.pos[1] + 0.4, d.pos[2]], drop, rng);
            }
        }
    }
    if let Some(to) = shot {
        shoot_fireball(m, shared, out, &d, to);
    }
    if let Some(h) = flame {
        // 頭の下の地面（出口ゲートの面より下へは行かない）
        let ground = shared.world_in(dim::END).and_then(|w| w.top_y(h[0].floor() as i32, h[2].floor() as i32, &shared.blocks, shared.air, shared.fallback_block)).map(|y| y as f32 + 1.0).unwrap_or(py);
        let at = [h[0], ground.clamp(py - 4.0, h[1]), h[2]];
        super::cloud::spawn_with(m, shared, sessions, out, at, 23, super::cloud::dragon_breath(5.0, 200, Some(drid)));
        if dbg() {
            eprintln!("エンド: ドラゴンが息を吐いた {at:?}");
        }
    }
    // ブロックを壊す（飛んでいる間・2 tick ごと）
    if now % 2 == 0 && !matches!(m.fight.phase, Phase::Perch | Phase::Dying) && shared.body.gamerules.bool("mobgriefing") {
        break_blocks(&d, shared, sessions, out);
    }
    let f = &mut m.fight;
    // 飛ぶ（ゆるく曲がる）
    if speed > 0.0 {
        let to = [f.goal[0] - d.pos[0], f.goal[1] - d.pos[1], f.goal[2] - d.pos[2]];
        let l = (to[0] * to[0] + to[1] * to[1] + to[2] * to[2]).sqrt().max(1e-3);
        let want = to.map(|x| x / l * speed);
        for i in 0..3 {
            d.vel[i] += (want[i] - d.vel[i]) * 0.15;
        }
        for i in 0..3 {
            d.pos[i] += d.vel[i];
        }
        let h = (d.vel[0] * d.vel[0] + d.vel[2] * d.vel[2]).sqrt();
        if h > 0.01 {
            d.yaw = (-d.vel[0].atan2(d.vel[2])).to_degrees();
        }
        d.pitch = (-d.vel[1].atan2(h.max(1e-3))).to_degrees().clamp(-30.0, 30.0);
    }
    // 体に触れた人（死ぬ絵の間は無し）
    if f.phase != Phase::Dying {
        let c = [d.pos[0], d.pos[1] + 2.0, d.pos[2]];
        let dmg = difficulty_scale(10.0, difficulty);
        for p in players.iter().filter(|p| p.targetable) {
            let mid = [p.feet[0], p.feet[1] + 0.9, p.feet[2]];
            if hdist(mid, c) > 4.5 || (mid[1] - c[1]).abs() > 3.0 {
                continue;
            }
            if f.hit_at.get(&p.id).is_some_and(|&t| now < t + 20) {
                continue;
            }
            f.hit_at.insert(p.id, now);
            let Some(s) = sessions.get_mut(&p.id) else { continue };
            let src = crate::game::survival::Source { key: "death.attack.mob", armour: true, resistance: true, fire: false, attacker: Some("%entity.ender_dragon.name".into()) };
            crate::game::survival::hurt(s, shared, dmg, src);
            let (vx, vz) = (mid[0] - c[0], mid[2] - c[2]);
            let l = (vx * vx + vz * vz).sqrt().max(0.1);
            s.queue(pk::set_actor_motion(s.runtime_id, [vx / l * 1.5, 0.6, vz / l * 1.5], 0));
            if f.phase == Phase::Charge(p.id) {
                f.phase = Phase::Circle;
                f.phase_t = 0;
                f.goal = [d.pos[0] + d.vel[0] * 30.0, py + 30.0, d.pos[2] + d.vel[2] * 30.0];
            }
        }
        f.hit_at.retain(|_, t| now < *t + 20);
    }
    // 水晶から回復（10 tick に 1 回）
    if now % 10 == 0 && f.phase != Phase::Dying {
        let near = f.crystals.iter().filter(|c| dist(c.2, d.pos) < 32.0).min_by(|a, b| dist(a.2, d.pos).total_cmp(&dist(b.2, d.pos))).map(|c| c.0);
        f.healer = near;
        if near.is_some() {
            d.health = (d.health + 1.0).min(d.def().health);
        }
        let target = [d.pos[0].floor() as i32, d.pos[1].floor() as i32, d.pos[2].floor() as i32];
        for &(rid, _, _) in &f.crystals {
            if let Some(c) = m.list.get_mut(&rid) {
                let beam = if Some(rid) == near { Some(target) } else { None };
                if c.beam != beam {
                    c.beam = beam;
                    send_to(out, &c.viewers, &c.meta_packet(now));
                }
            }
        }
    }
    // 送る（2 tick に 1 回）
    if now % 2 == 0 {
        d.head_yaw = d.yaw;
        let rot = [byte_angle(d.pitch), byte_angle(d.yaw)];
        if dist(d.pos, d.sent_pos) > 0.01 || rot != d.sent_rot {
            d.sent_pos = d.pos;
            d.sent_rot = rot;
            send_to(out, &d.viewers, &d.move_packet(false));
        }
    }
    let flags = d.flags();
    if flags != d.sent_flags || d.meta_dirty {
        d.sent_flags = flags;
        d.meta_dirty = false;
        send_to(out, &d.viewers, &d.meta_packet(now));
    }
    // ボスバー（見えている人へ）
    let hp = (d.health / d.def().health).clamp(0.0, 1.0);
    if now % 10 == 0 {
        let title = "entity.ender_dragon.name";
        for &v in &d.viewers {
            if m.fight.bar.insert(v) {
                out.push(v, boss_event(drid, 0, title, hp));
            }
        }
        let gone: Vec<ConnId> = m.fight.bar.iter().copied().filter(|v| !d.viewers.contains(v)).collect();
        for v in gone {
            m.fight.bar.remove(&v);
            out.push(v, boss_event(drid, 2, title, 0.0));
        }
        if (hp - m.fight.bar_hp).abs() > 0.001 || now % 20 == 0 {
            m.fight.bar_hp = hp;
            for &v in &m.fight.bar {
                out.push(v, boss_event(drid, 0, title, hp));
                out.push(v, boss_event(drid, 4, title, hp));
            }
        }
    }
    // 体力を残す（5 秒に 1 回）
    if now % 100 == 0 && m.fight.phase != Phase::Dying {
        shared.ws.end_fight.lock().unwrap().dragon_hp = d.health.max(1.0);
        shared.ws.mark_dirty();
    }
    let finished = m.fight.phase == Phase::Dying && m.fight.dying >= DYING_TICKS;
    m.list.insert(drid, d);
    if finished {
        finish(m, shared, sessions, out);
    }
}

/// 倒し終わり: ドラゴンを消し、出口ゲートを開け、卵とゲートウェイを置く。
fn finish(m: &mut Mobs, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox) {
    let Some(drid) = m.fight.dragon.take() else { return };
    for v in m.fight.bar.drain() {
        out.push(v, boss_event(drid, 2, "entity.ender_dragon.name", 0.0));
    }
    m.remove(shared, drid, out);
    // 残った水晶も消す（統合版も戦いが終わると柱の水晶は残るが、呼び直しが無いので片付ける）
    for (rid, _, _) in std::mem::take(&mut m.fight.crystals) {
        m.remove(shared, rid, out);
    }
    let py = m.fight.portal_y;
    let (first, gw) = {
        let mut s = shared.ws.end_fight.lock().unwrap();
        let first = !s.killed;
        s.killed = true;
        s.active = false;
        s.dragon_hp = 0.0;
        s.crystals = 0x3ff;
        let gw = if s.gateways < 20 {
            s.gateways += 1;
            Some(s.gateways - 1)
        } else {
            None
        };
        (first, gw)
    };
    shared.ws.mark_dirty();
    podium(sessions, shared, py, true, out);
    if first {
        if let Some(egg) = hash_of(shared, "minecraft:dragon_egg") {
            crate::game::dimension::put_blocks(sessions, shared, dim::END, &[([0, py + 4, 0], egg)], out);
        }
    }
    if let Some(i) = gw {
        put_gateway(sessions, shared, gateway_pos(i), out);
    }
    m.fight.phase = Phase::Circle;
    eprintln!("エンド: 戦い終わり。出口ゲート y={py}・卵 {first}・ゲートウェイ {gw:?}");
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gateways_on_ring_and_distinct() {
        let mut seen = HashSet::new();
        for i in 0..20 {
            let p = gateway_pos(i);
            let r = ((p[0] * p[0] + p[2] * p[2]) as f32).sqrt();
            assert!((94.0..=98.0).contains(&r), "{p:?} {r}");
            assert!(seen.insert((p[0], p[2])));
        }
    }
}
