//! ウィザー（BDS 1.26.66 の entities/wither.json・wither_skull*.json・loot_tables/entities/wither_boss.json と、
//! 表に無い動きは BDS で撮ったパケットと Java 26.3 の WitherBoss/WitherSkull に合わせる）。
//!
//! - 呼び出し: ソウルサンド/ソウルソイルの T 字（足 1・胴 3）の上にウィザースケルトンの頭 3 つ。頭を置いたとき（blocks/mod.rs）に、
//!   置いた頭がその 3 つのどれかになる形を東西・南北の 2 通りで探す。下の両隅は空気（Java の "~#~"）。ピースフルでは出ない。
//!   形のブロックを消して（壊れる絵なし）、足の 1 つ隣にウィザーを出す（音 3 つと白い粒 120 個。BDS 1.26.70.3）。
//! - 体力の最大は難しさで変わる（BDS で撮った値: ノーマル 450。イージー 300・ハード 600 = JSON の 600 × 0.5/0.75/1）。
//!   体力は UpdateAttributes で見ている人へ送る（統合版の client は体力が半分以下で鎧を描く）。
//! - 出てくる間（SPAWN_TICKS = 200）: 無敵・動かない・体力が 1 から毎 tick 最大/150 ずつ増える（撮った値: ノーマルで +3）・
//!   膨らむ（InvulnerableTicks = actor data 48 を毎 tick 1 ずつ減らす）。終わりに強さ 7 の爆発（mobgriefing に従う）と spawn の音。
//! - 半分以下になった最初の時（統合版だけ）: AerialAttack（actor data 52）を 0 に・強さ 7 の爆発・ウィザースケルトン 3 体。
//! - 死ぬとき（統合版）: すぐには消えず 200 tick（48 をもう一度 200 から数える）。death.min.volume → 80 tick 後 death →
//!   140 tick 後 death.mid.volume → 終わりに強さ 7 の爆発のあと、ネザースター（loot）・経験値 50。ボスバーは 0 のまま最後まで。
//! - 頭（actor data 49・50・51 = 狙う相手の unique id）: 真ん中は狙う相手（プレイヤー・アンデッドでないモブ。70 以内・見える）へ
//!   40 tick ごとに黒い頭蓋骨（20 以内）。左右の頭は 10〜20 tick ごとに、自分の相手（20×8 の箱の中のアンデッドでない生き物）へ撃つ
//!   （撃ったら 40〜60 tick 休む）。相手が無い頭はノーマル以上で 15 回に 1 回、まわりへ青い頭蓋骨。真ん中の頭も 0.1% で青。
//! - いちばん傷を与えた人を狙う（wither_target_highest_damage）。アンデッドは狙わない・アンデッドからの傷は受けない（damage_sensor）。
//! - 動き: 相手の 5 上（鎧の間は同じ高さ）へ浮き、水平に 3 より離れていれば近づく（Java の aiStep）。相手が無ければゆっくり見回る。
//! - 体力が半分以下: 鎧（統合版は client が体力から描く・Java は health）・矢（投げ物）が効かない・ときどき相手へ体当たり（DASH_TICKS。当たったブロックを壊す）。
//! - 傷を受けると 20 tick 後にまわり（3×4×3）のブロックを壊す（Java の destroyBlocksTick）。黒曜石・岩盤などは壊さない（wither_immune）。
//! - 1 秒に 1 回復する。ウィザーの効果は効かない。
//! - ボスバー（BossEvent。hud_range 55 以内の人。BDS と同じく 1 秒ごとに 0 = 出す を割合つきで送り直す。色 6）。
//! - ウィザーで死んだモブ（ウィザーか頭蓋骨の傷から 100 tick 以内）の所にウィザーローズ（mobgriefing が false なら落とす）。
//! 頭蓋骨は arrows.rs（fireball 6 = wither_skull・7 = wither_skull_dangerous）。

use super::ai::{self, Ctx};
use super::*;
use crate::game::effects as fx;

pub const ID: &str = "minecraft:wither";
/// 出てくる間の長さ（tick）
pub const SPAWN_TICKS: i32 = 200;
/// 体当たりの長さ・間（tick）
const DASH_TICKS: u64 = 20;

/// 狙う相手
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tgt {
    P(ConnId),
    M(u64),
}

/// ウィザーの状態（Ai.x.wb）
#[derive(Default, Clone)]
pub struct Heads {
    /// 頭ごとの相手（0 = 真ん中）
    pub tgt: [Option<Tgt>; 3],
    /// 相手の unique id（送った値）
    pub uid: [i64; 3],
    /// 左右の頭の次に考える時（age）・相手が無いまま考えた回数
    next: [u64; 2],
    idle: [u32; 2],
    /// 真ん中の頭の次に撃てる時
    shoot_at: u64,
    /// まわりを壊すまでの tick（傷を受けると 20）
    destroy: u32,
    /// 体当たり: 終わる時・向き / 次にしてよい時
    dash: Option<(u64, [f32; 3])>,
    dash_cd: u64,
    /// 人ごとの与えた傷の合計（wither_target_highest_damage）・前の体力
    dmg: Vec<(ConnId, f32)>,
    last_hp: f32,
    /// ボスバーを出している人・送った割合
    pub bar: HashSet<ConnId>,
    bar_hp: f32,
    /// 出てくる間の残り（0 = 出終わった）
    pub inv: i32,
    /// 狙う所（think が向かう。毎 tick wither::tick_one が決める）
    goal: Option<[f32; 3]>,
    /// 体力の最大（難しさで決まる）・送った体力
    pub max: f32,
    sent_hp: f32,
    /// 半分以下の爆発とウィザースケルトンを済ませた（AerialAttack = !half）
    half: bool,
    /// 死ぬまでの残り（0 = 生きている・-1 = 終わった）
    pub dying: i32,
    /// 鎧（半分以下）を送った
    armored: bool,
}

pub fn heads(m: &Mob) -> Option<&Heads> {
    m.ai.x.wb.as_deref()
}

/// 出したとき（newmob::init から）。出てくる間から始める（BDS の /summon も膨らむ所から）
pub fn init(m: &mut Mob, difficulty: i32) {
    let d = m.def();
    let max = d.health * match difficulty {
        0 | 1 => 0.5,
        2 => 0.75,
        _ => 1.0,
    };
    m.ai.x.wb = Some(Box::new(Heads { inv: SPAWN_TICKS, last_hp: 1.0, bar_hp: -1.0, max, sent_hp: -1.0, ..Default::default() }));
    m.health = 1.0;
    // 飛ぶ・火が効かない（BDS のウィザーのフラグ 21・50）
    m.ai.x.lo |= (1 << 21) | (1 << 50);
    m.persistent = true;
    m.meta_dirty = true;
}

/// 鎧（体力半分以下）
pub fn armored(m: &Mob) -> bool {
    m.health <= max_hp(m) / 2.0
}

/// 体力の最大（ウィザーは難しさで変わる。ほかは def）。mod.rs の AddActor からも
pub fn max_hp(m: &Mob) -> f32 {
    if m.max_health > 0.0 {
        return m.max_health;
    }
    // 小さい硫黄キューブは 4（BDS は出たときから最大 4）
    if let Some(x) = super::more::max_health(m) {
        return x;
    }
    heads(m).map(|h| h.max).filter(|x| *x > 0.0).unwrap_or(m.def().health)
}

/// 死ぬのを待たせる（mod.rs の死ぬ所から）。true なら今は死なせない。始めた tick に倒れる出来事と音
pub fn hold(m: &mut Mob, out: &mut Outbox) -> bool {
    if m.def().id != ID {
        return false;
    }
    let (rid, pos, viewers) = (m.rid, m.pos, m.viewers.clone());
    let Some(h) = m.ai.x.wb.as_deref_mut() else { return false };
    match h.dying {
        -1 => false,
        0 => {
            h.dying = SPAWN_TICKS;
            h.dash = None;
            m.health = 0.0;
            m.vel = [0.0; 3];
            m.meta_dirty = true;
            send_to(out, &viewers, &pk::actor_event(rid, 3, 0));
            send_to(out, &viewers, &mob_sound("death.min.volume", pos, ID));
            if dbg() {
                eprintln!("ウィザー: {rid} が倒れ始めた");
            }
            true
        }
        _ => true,
    }
}

/// 受けるダメージ（newmob::damage から）。None なら受けない
pub fn damage(m: &Mob, dmg: f32, cause: &str) -> Option<f32> {
    let h = heads(m)?;
    if h.inv > 0 || h.dying != 0 {
        return None;
    }
    match cause {
        // 鎧の間は矢・投げ物が効かない
        "projectile" if armored(m) => None,
        "drowning" | "suffocation" | "fall" | "wither" => None,
        _ => Some(dmg),
    }
}

/// 殴られた（newmob::on_hurt から）。まわりを壊す時計を進める
pub fn on_hurt(m: &mut Mob) {
    if let Some(h) = m.ai.x.wb.as_deref_mut() {
        if h.destroy == 0 {
            h.destroy = 20;
        }
    }
}

/// 毎 tick の動き（newmob::think から。狙う所は tick_one が決める）
pub fn think(m: &mut Mob, c: &mut Ctx) -> bool {
    m.fall = 0.0;
    m.ai.goal = None;
    m.ai.path.clear();
    let Some(h) = m.ai.x.wb.as_deref() else { return true };
    if h.inv > 0 || h.dying != 0 {
        m.vel = [0.0; 3];
        return true;
    }
    let armored = armored(m);
    // 体当たり
    if let Some((until, dir)) = h.dash {
        if m.age < until {
            m.vel = dir;
            m.yaw = (-dir[0].atan2(dir[2])).to_degrees();
            m.head_yaw = m.yaw;
            return true;
        }
    }
    let mut v = [m.vel[0], m.vel[1] * 0.6, m.vel[2]];
    match h.goal {
        Some(g) => {
            if m.pos[1] < g[1] || (!armored && m.pos[1] < g[1] + 5.0) {
                let y = v[1].max(0.0);
                v[1] = y + (0.3 - y * 0.6);
            }
            let (dx, dz) = (g[0] - m.pos[0], g[2] - m.pos[2]);
            let l2 = dx * dx + dz * dz;
            if l2 > 9.0 {
                let l = l2.sqrt();
                v[0] += dx / l * 0.3 - v[0] * 0.6;
                v[2] += dz / l * 0.3 - v[2] * 0.6;
            }
            m.ai.look_at = Some(g);
        }
        None => {
            // 見回る（random_stroll。飛ぶので高さもゆっくり）
            if m.ai.x.spot.is_none_or(|s| ai::dist2(s, m.pos) < 4.0) && c.rng.next() % 120 == 0 {
                m.ai.x.spot = ai::random_spot(m, c, 10, 7);
            }
            if let Some(s) = m.ai.x.spot {
                let d = [s[0] - m.pos[0], s[1] - m.pos[1], s[2] - m.pos[2]];
                let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-3);
                let sp = 0.1;
                v = [0, 1, 2].map(|i| v[i] + (d[i] / l * sp - v[i]) * 0.2);
            }
        }
    }
    m.vel = v;
    let h2 = v[0] * v[0] + v[2] * v[2];
    if h2 > 0.0025 {
        m.yaw = (-v[0].atan2(v[2])).to_degrees();
    }
    true
}

/// 見えるか（ai::sees と同じ: 0.5 刻みで箱のあるブロックが無いか）
pub(super) fn line_clear(t: &mut Terrain, sh: &Shared, from: [f32; 3], to: [f32; 3]) -> bool {
    let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
    let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    let n = ((l / 0.5).ceil() as i32).min(128);
    for i in 1..n {
        let k = i as f32 / n as f32;
        let p = [(from[0] + d[0] * k).floor() as i32, (from[1] + d[1] * k).floor() as i32, (from[2] + d[2] * k).floor() as i32];
        if t.boxes(sh, p).iter().any(|x| x[4] - x[1] > 0.5 && x[3] - x[0] > 0.5) {
            return false;
        }
    }
    true
}

/// 頭の位置。head = 0 真ん中・1 右・2 左
fn head_pos(m: &Mob, head: usize) -> [f32; 3] {
    if head == 0 {
        return [m.pos[0], m.pos[1] + 3.0, m.pos[2]];
    }
    let a = (m.yaw + 180.0 * (head as f32 - 1.0)).to_radians();
    let (c, s) = (a.cos(), a.sin());
    [m.pos[0] + c * 1.3, m.pos[1] + 2.2, m.pos[2] + s * 1.3]
}

fn shoot(m: &mut Mobs, shared: &Shared, sessions: &HashMap<ConnId, Session>, rid: u64, head: usize, to: [f32; 3], dangerous: bool, out: &mut Outbox, rng: &mut Rng) {
    let Some(mb) = m.list.get(&rid) else { return };
    let from = head_pos(mb, head);
    let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
    let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-3);
    // BDS の projectile: power 1.2（青は 0.6）・uncertainty 7.5 − 難しさ×1（小さいずれ）
    let power = if dangerous { 0.6 } else { 1.2 };
    let spread = (7.5 - shared.body.difficulty() as f32) * 0.0075 * 0.5;
    let v = [0, 1, 2].map(|i| (d[i] / l + (rng.f32() - 0.5) * spread) * power);
    let ex = arrows::ArrowEx { fireball: if dangerous { 7 } else { 6 }, ..Default::default() };
    let a = Arrow { rid: shared.next_entity_id(), pos: from, vel: v, owner: rid, owner_name: "wither".into(), age: 0, stuck: false, viewers: mb.viewers.clone(), shooter: None, ex, dim: mb.dim };
    send_to(out, &a.viewers, &arrow_add(&a));
    // BDS: ウィザーの shoot と、頭蓋骨の shoot_sound（bow）
    send_to(out, &mb.viewers, &mob_sound("shoot", mb.pos, ID));
    send_to(out, &mb.viewers, &mob_sound("bow", from, ""));
    if dbg() {
        eprintln!("ウィザー: {rid} の頭 {head} が{}頭蓋骨 → {:?}", if dangerous { "青い" } else { "" }, to);
    }
    let _ = sessions;
    crate::script::events::other_spawned(a.rid, arrows::arrow_type(&a), a.pos, a.dim);
    m.arrows.insert(a.rid, a);
}

/// 壊せないブロック（Java の WITHER_IMMUNE と、BDS で壊れないもの）
pub fn immune(name: &str) -> bool {
    matches!(
        name.trim_start_matches("minecraft:"),
        "bedrock" | "end_portal_frame" | "end_portal" | "end_gateway" | "barrier" | "command_block" | "chain_command_block" | "repeating_command_block" | "structure_block" | "structure_void" | "jigsaw" | "moving_block" | "reinforced_deepslate" | "allow" | "deny" | "border_block" | "light_block" | "test_block" | "portal"
    ) || name.starts_with("minecraft:light_block")
}

/// 体当たり・まわりを壊すときに残すブロック（immune に黒曜石を足す: BDS のウィザーは体で黒曜石を壊さない）
fn keep_on_ram(name: &str) -> bool {
    immune(name) || matches!(name.trim_start_matches("minecraft:"), "obsidian" | "crying_obsidian" | "respawn_anchor" | "ender_chest" | "enchanting_table" | "anvil" | "netherite_block" | "ancient_debris")
}

/// 箱の中のブロックを壊して落とす（壊せる物だけ・ブロックエンティティは残す）。壊した数
#[allow(clippy::too_many_arguments)]
fn break_box(shared: &Shared, sessions: &HashMap<ConnId, Session>, ents: &mut Entities, min: [i32; 3], max: [i32; 3], out: &mut Outbox, rng: &mut Rng, src: &serde_json::Value) -> usize {
    let Some(w) = shared.world() else { return 0 };
    let (lo, hi) = crate::world::terrain_gen::y_range(crate::game::dim::current());
    let (min, max) = ([min[0], min[1].max(lo), min[2]], [max[0], max[1].min(hi - 1), max[2]]);
    if min[1] > max[1] {
        return 0;
    }
    let mut list = vec![];
    for x in min[0]..=max[0] {
        for y in min[1]..=max[1] {
            for z in min[2]..=max[2] {
                let Some(h) = w.block_at([x, y, z], &shared.blocks, shared.air, shared.fallback_block) else { continue };
                if h == shared.air {
                    continue;
                }
                let name = shared.blocks.by_hash(h).map(|b| b.name.as_str()).unwrap_or("");
                if keep_on_ram(name) || shared.body.kinds.get(&h).is_some_and(|k| matches!(k, crate::game::survival::Kind::Water(_) | crate::game::survival::Kind::Lava)) {
                    continue;
                }
                if shared.tables.blocks.get(&h).is_some_and(|p| p.hardness < 0.0) {
                    continue;
                }
                if w.block_entity([x, y, z], &shared.blocks, shared.fallback_block).is_some() {
                    continue;
                }
                list.push(([x, y, z], h));
            }
        }
    }
    // karo.blockChange（Mob。source はウィザー）: 止められた所は壊さない
    let mut kb_after = vec![];
    if crate::script::kevents_blocks::on(crate::script::kevents_blocks::MOB) {
        let mut l: Vec<([i32; 3], u32, u32)> = list.iter().map(|&(p, r)| (p, r, shared.air)).collect();
        kb_after = crate::script::kevents_blocks::filter_list(shared, crate::game::dim::current(), &mut l, crate::script::kevents_blocks::MOB, &|| src.clone());
        list = l.into_iter().map(|(p, r, _)| (p, r)).collect();
    }
    if list.is_empty() {
        return 0;
    }
    let changes: Vec<([i32; 3], u32)> = list.iter().map(|(p, _)| (*p, shared.air)).collect();
    w.set_blocks(&changes, &shared.blocks, shared.air, shared.fallback_block);
    crate::script::kevents_blocks::post_all(kb_after);
    for p in pk::update_sub_chunk_blocks(&changes) {
        out.broadcast(sessions, &p, None);
    }
    let drops_on = shared.body.gamerules.bool("dotiledrops");
    for (p, h) in &list {
        let c = [p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5];
        out.broadcast(sessions, &pk::level_event(2001, c, *h as i32), None);
        if drops_on {
            for st in shared.tables.drops_explosion(*h, shared.blocks.by_hash(*h).map(|x| x.name.as_str()).unwrap_or(""), None, rng) {
                ents.spawn_item(shared, sessions, out, st, c, [0.0, 0.1, 0.0], 10);
            }
        }
    }
    list.len()
}

/// 見える相手の位置（目）。いなければ None
fn tgt_eye(m: &Mobs, sessions: &HashMap<ConnId, Session>, t: Tgt, dim: i32) -> Option<([f32; 3], i64)> {
    match t {
        Tgt::P(id) => sessions.get(&id).filter(|s| s.state == State::InGame && !s.dead && s.dim == dim && matches!(s.game_mode, 0 | 2)).map(|s| (s.position, s.runtime_id as i64)),
        Tgt::M(r) => m.list.get(&r).filter(|x| x.dead.is_none() && x.dim == dim).map(|x| (x.eye(), x.rid as i64)),
    }
}

/// 狙ってよいモブ（アンデッドでない生き物。乗り物・防具立て・絵などは除く）
fn mob_ok(x: &Mob) -> bool {
    let d = x.def();
    x.dead.is_none() && !d.undead && !x.boss && matches!(d.brain, Brain::Melee | Brain::Ranged | Brain::Exploder | Brain::Spider | Brain::Enderman | Brain::Animal | Brain::Idle) && d.id != ID && d.category != "ambient" && !d.families.iter().any(|f| f == "inanimate")
}

/// ウィザー 1 体の毎 tick（newmob::mobs_tick から）
#[allow(clippy::too_many_arguments)]
pub fn tick_one(m: &mut Mobs, rid: u64, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, difficulty: i32) {
    let Some(mb) = m.list.get_mut(&rid) else { return };
    let Some(mut h) = mb.ai.x.wb.take() else { return };
    let dim = mb.dim;
    let age = mb.age;
    let maxhp = h.max;
    // ---- 倒れている間（hold が始める）----
    if h.dying > 0 {
        h.dying -= 1;
        mb.meta_dirty = true;
        let pos = mb.pos;
        let snd = match SPAWN_TICKS - h.dying {
            80 => Some("death"),
            140 => Some("death.mid.volume"),
            _ => None,
        };
        if let Some(n) = snd {
            // 音の高さは足元 +2.5（BDS 1.26.70.3: 120.05 にいるウィザーの death が 122.55。12/10 までは足元）
            send_to(out, &mb.viewers, &mob_sound(n, [pos[0], pos[1] + 2.5, pos[2]], ID));
        }
        bar(mb, &mut h, sessions, out, 0.0);
        let done = h.dying == 0;
        if done {
            h.dying = -1;
        }
        mb.ai.x.wb = Some(h);
        if done {
            let grief = shared.body.gamerules.bool("mobgriefing");
            m.boom_skip = Some(rid);
            explode(m, shared, ents, sessions, out, rng, [pos[0], pos[1] + 0.15, pos[2]], 7.0, grief, difficulty, Some(rid));
            m.boom_skip = None;
        }
        return;
    }
    // ---- 出てくる間 ----
    if h.inv > 0 {
        h.inv -= 1;
        mb.health = (mb.health + maxhp / 150.0).min(maxhp);
        mb.meta_dirty = true;
        let done = h.inv == 0;
        let pos = mb.pos;
        let eye = [pos[0], pos[1] + 2.7, pos[2]];
        send_hp(mb, &mut h, out);
        bar(mb, &mut h, sessions, out, mb.health / maxhp);
        mb.ai.x.wb = Some(h);
        if done {
            // 強さ 7 の爆発（ブロックを壊す）と出てきた音（まわりの人全員）
            let grief = shared.body.gamerules.bool("mobgriefing");
            m.boom_skip = Some(rid);
            explode(m, shared, ents, sessions, out, rng, eye, 7.0, grief, difficulty, Some(rid));
            m.boom_skip = None;
            let snd = mob_sound_far("spawn", pos, ID);
            for (&id, s) in sessions.iter() {
                if s.state == State::InGame && s.dim == dim {
                    out.push(id, snd.clone());
                }
            }
            if let Some(mb) = m.list.get_mut(&rid) {
                mb.meta_dirty = true;
            }
        }
        return;
    }
    // ---- 傷の記録（いちばん傷を与えた人を狙う） ----
    if mb.health < h.last_hp {
        if let Some((p, at, _)) = mb.last_player_hit {
            if at + 2 >= age {
                let d = h.last_hp - mb.health;
                match h.dmg.iter_mut().find(|x| x.0 == p) {
                    Some(x) => x.1 += d,
                    None => h.dmg.push((p, d)),
                }
            }
        }
    }
    // 1 秒に 1 回復
    if age % 20 == 0 && mb.health > 0.0 {
        mb.health = (mb.health + 1.0).min(maxhp);
    }
    h.last_hp = mb.health;
    send_hp(mb, &mut h, out);
    let armored = armored(mb);
    if armored != h.armored {
        h.armored = armored;
        mb.meta_dirty = true;
    }
    // ---- 半分以下になった最初の時（統合版）: 強さ 7 の爆発とウィザースケルトン 3 体 ----
    if armored && !h.half {
        h.half = true;
        let pos = mb.pos;
        mb.ai.x.wb = Some(h);
        let grief = shared.body.gamerules.bool("mobgriefing");
        m.boom_skip = Some(rid);
        explode(m, shared, ents, sessions, out, rng, [pos[0], pos[1] + 3.0, pos[2]], 7.0, grief, difficulty, Some(rid));
        m.boom_skip = None;
        if let Some(def) = tables().find("minecraft:wither_skeleton") {
            for _ in 0..3 {
                m.spawn(shared, def, pos, rng.f32() * 360.0, false);
            }
        }
        out.broadcast(sessions, &mob_sound("break.block", pos, ID), None);
        if dbg() {
            eprintln!("ウィザー: {rid} が半分以下（爆発とウィザースケルトン 3 体）");
        }
        return;
    }
    let me = mb.center();
    let eye = [mb.pos[0], mb.pos[1] + 3.0, mb.pos[2]];
    let mbpos = mb.pos;
    // ---- 真ん中の頭の相手（いちばん傷を与えた人 → 70 以内の見える人 → アンデッドでないモブ） ----
    let alive_p = |id: ConnId| sessions.get(&id).is_some_and(|s| s.state == State::InGame && !s.dead && s.dim == dim && matches!(s.game_mode, 0 | 2) && ai::dist2(s.position, eye) < 70.0 * 70.0);
    h.dmg.retain(|x| alive_p(x.0));
    let top = h.dmg.iter().max_by(|a, b| a.1.total_cmp(&b.1)).map(|x| x.0);
    let mut main = h.tgt[0].filter(|t| tgt_eye(m, sessions, *t, dim).is_some_and(|(p, _)| ai::dist2(p, eye) < 70.0 * 70.0));
    if let Some(p) = top {
        main = Some(Tgt::P(p));
    }
    if main.is_none() && (age + rid) % 10 == 0 {
        let terrain = m.terrain_in(dim);
        // 70 以内のいちばん近い見える人
        let mut best: Option<(ConnId, f32)> = None;
        for (&id, s) in sessions.iter() {
            if s.state != State::InGame || s.dead || s.dim != dim || !matches!(s.game_mode, 0 | 2) {
                continue;
            }
            let d2 = ai::dist2(s.position, eye);
            if d2 < 70.0 * 70.0 && best.is_none_or(|b| d2 < b.1) && line_clear(terrain, shared, eye, s.position) {
                best = Some((id, d2));
            }
        }
        main = best.map(|b| Tgt::P(b.0));
        if main.is_none() {
            let near = m.list.values().filter(|x| x.dim == dim && mob_ok(x) && ai::dist2(x.center(), me) < 32.0 * 32.0).min_by(|a, b| ai::dist2(a.center(), me).total_cmp(&ai::dist2(b.center(), me))).map(|x| x.rid);
            main = near.map(Tgt::M);
        }
    }
    h.tgt[0] = main;
    let main_at = main.and_then(|t| tgt_eye(m, sessions, t, dim));
    // ---- 左右の頭 ----
    let mut shots: Vec<(usize, [f32; 3], bool)> = vec![];
    for i in 1..3 {
        if age < h.next[i - 1] {
            continue;
        }
        h.next[i - 1] = age + 10 + rng.range(0, 10) as u64;
        if difficulty >= 2 {
            h.idle[i - 1] += 1;
            if h.idle[i - 1] > 15 {
                let p = [mbpos[0] + rng.f32() * 20.0 - 10.0, mbpos[1] + rng.f32() * 5.0 - 2.0, mbpos[2] + rng.f32() * 20.0 - 10.0];
                shots.push((i, p, true));
                h.idle[i - 1] = 0;
            }
        }
        let cur = h.tgt[i].and_then(|t| tgt_eye(m, sessions, t, dim).map(|x| (t, x.0)));
        match cur {
            Some((_, p)) if ai::dist2(p, eye) < 30.0 * 30.0 => {
                let hp = head_pos(m.list.get(&rid).unwrap(), i);
                if line_clear(m.terrain_in(dim), shared, hp, p) {
                    shots.push((i, [p[0], p[1] - 0.5, p[2]], false));
                    h.next[i - 1] = age + 40 + rng.range(0, 20) as u64;
                    h.idle[i - 1] = 0;
                } else {
                    h.tgt[i] = None;
                }
            }
            _ => {
                h.tgt[i] = None;
                // 20×8 の箱の中のアンデッドでない生き物（人かモブ）を 1 つ
                let inbox = |p: [f32; 3]| (p[0] - mbpos[0]).abs() <= 20.0 && (p[1] - mbpos[1]).abs() <= 8.0 && (p[2] - mbpos[2]).abs() <= 20.0;
                let mut cands: Vec<Tgt> = sessions.iter().filter(|(_, s)| s.state == State::InGame && !s.dead && s.dim == dim && matches!(s.game_mode, 0 | 2) && inbox(s.position)).map(|(&id, _)| Tgt::P(id)).collect();
                cands.extend(m.list.values().filter(|x| x.dim == dim && mob_ok(x) && inbox(x.center())).map(|x| Tgt::M(x.rid)).take(16));
                if !cands.is_empty() {
                    h.tgt[i] = Some(cands[rng.range(0, cands.len() as i32 - 1) as usize]);
                }
            }
        }
    }
    // ---- 真ん中の頭: 40 tick ごとに 20 以内の見える相手へ（0.1% で青） ----
    if let Some((p, _)) = main_at {
        if age >= h.shoot_at && ai::dist2(p, eye) < 20.0 * 20.0 && line_clear(m.terrain_in(dim), shared, eye, p) {
            h.shoot_at = age + 40;
            shots.push((0, [p[0], p[1] - 0.5, p[2]], rng.f32() < 0.001));
        }
    }
    // ---- 体当たり（鎧の間・ときどき） ----
    let mb = m.list.get_mut(&rid).unwrap();
    if let Some((until, _)) = h.dash {
        if age >= until {
            h.dash = None;
            h.dash_cd = age + 100 + rng.range(0, 100) as u64;
        }
    } else if armored && age >= h.dash_cd {
        if let Some((p, _)) = main_at {
            let d = [p[0] - mb.pos[0], p[1] - 1.5 - mb.pos[1], p[2] - mb.pos[2]];
            let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            if l > 4.0 && l < 30.0 {
                let v = d.map(|x| x / l * 1.0);
                h.dash = Some((age + DASH_TICKS, v));
                send_to(out, &mb.viewers, &mob_sound("ambient", mb.pos, ID));
            }
        }
    }
    let dashing = h.dash.is_some();
    // 狙う所（think が向かう）
    h.goal = main_at.map(|(p, _)| [p[0], p[1] - 1.62, p[2]]);
    // 頭の向き（送る unique id）
    let mut uids = [0i64; 3];
    for i in 0..3 {
        uids[i] = h.tgt[i].and_then(|t| tgt_eye(m, sessions, t, dim)).map(|x| x.1).unwrap_or(0);
    }
    let mb = m.list.get_mut(&rid).unwrap();
    if uids != h.uid {
        h.uid = uids;
        mb.meta_dirty = true;
    }
    if let Some((p, _)) = main_at {
        mb.ai.look_at = Some(p);
    }
    let hp = (mb.health / maxhp).clamp(0.0, 1.0);
    bar(mb, &mut h, sessions, out, hp);
    // ---- まわりを壊す（傷のあと 20 tick・体当たりの間は毎 tick 体の箱） ----
    let grief = shared.body.gamerules.bool("mobgriefing");
    let mut boxes: Vec<([i32; 3], [i32; 3])> = vec![];
    if h.destroy > 0 {
        h.destroy -= 1;
        if h.destroy == 0 {
            let b = [mbpos[0].floor() as i32, mbpos[1].floor() as i32, mbpos[2].floor() as i32];
            boxes.push(([b[0] - 1, b[1], b[2] - 1], [b[0] + 1, b[1] + 3, b[2] + 1]));
        }
    }
    if dashing && age % 2 == 0 {
        let b = [mbpos[0].floor() as i32, mbpos[1].floor() as i32, mbpos[2].floor() as i32];
        boxes.push(([b[0] - 1, b[1], b[2] - 1], [b[0] + 1, b[1] + 3, b[2] + 1]));
    }
    mb.ai.x.wb = Some(h);
    if grief {
        let mut n = 0;
        let src = if !boxes.is_empty() && crate::script::kevents_blocks::on(crate::script::kevents_blocks::MOB) { m.list.get(&rid).map(crate::script::kevents_blocks::mob_src).unwrap_or_default() } else { serde_json::Value::Null };
        for (lo, hi) in boxes {
            n += break_box(shared, sessions, ents, lo, hi, out, rng, &src);
        }
        if n > 0 {
            out.broadcast(sessions, &mob_sound("break.block", mbpos, ID), None);
        }
    }
    for (head, to, blue) in shots {
        shoot(m, shared, sessions, rid, head, to, blue, out, rng);
    }
}

/// BossEvent（74）。0 出す・2 消す。色 6（BDS のウィザーで撮った値）
fn boss_event(uid: u64, ev: u8, title: &str, hp: f32) -> Vec<u8> {
    packet(74, |w| {
        w.vari64(uid as i64).u8(ev).string(title).string("").f32(hp).u8(6).u8(0);
    })
}

const TITLE: &str = "entity.wither.name";

/// ボスバー（55 以内の見えている人）
fn bar(mb: &Mob, h: &mut Heads, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, hp: f32) {
    if mb.age % 10 != 0 && (hp - h.bar_hp).abs() < 0.05 {
        return;
    }
    let title = mb.name.as_deref().unwrap_or(TITLE);
    let near = |id: &ConnId| sessions.get(id).is_some_and(|s| s.dim == mb.dim && ai::dist2(s.position, mb.pos) < 55.0 * 55.0);
    for &v in mb.viewers.iter().filter(|v| near(v)) {
        if h.bar.insert(v) {
            out.push(v, boss_event(mb.rid, 0, title, hp));
        }
    }
    let gone: Vec<ConnId> = h.bar.iter().copied().filter(|v| !mb.viewers.contains(v) || !near(v)).collect();
    for v in gone {
        h.bar.remove(&v);
        out.push(v, boss_event(mb.rid, 2, title, 0.0));
    }
    // 0（出す）の送り直しだけではバーの割合が変わらないので、4 も全部の項目を書いた形で送る
    if mb.age % 20 == 0 || (hp - h.bar_hp).abs() > 0.05 {
        h.bar_hp = hp;
        for &v in &h.bar {
            out.push(v, boss_event(mb.rid, 0, title, hp));
            out.push(v, boss_event(mb.rid, 4, title, hp));
        }
    }
}

/// 消える・死ぬとき: ボスバーを下ろす（mod.rs の remove・on_death から）
pub fn gone(mb: &mut Mob, out: &mut Outbox) {
    let Some(h) = mb.ai.x.wb.as_deref_mut() else { return };
    for v in h.bar.drain() {
        out.push(v, boss_event(mb.rid, 2, TITLE, 0.0));
    }
}

/// 死んだ（mod.rs の on_death から）: 倒した音をその次元の全員へ
pub fn died(mb: &mut Mob, sessions: &HashMap<ConnId, Session>, out: &mut Outbox) {
    let _ = sessions;
    gone(mb, out);
}

/// 遠くでも同じ大きさで聞こえる音（DisableRelativeVolume。BDS の出てきた音）
fn mob_sound_far(name: &str, pos: [f32; 3], entity: &str) -> Vec<u8> {
    packet(123, |w| {
        w.string(name).vec3(pos).vari32(-1).string(entity).bool(false).bool(true).i64(-1).bool(false);
    })
}

/// 体力を見ている人へ（UpdateAttributes。整数が変わったときだけ）
fn send_hp(mb: &Mob, h: &mut Heads, out: &mut Outbox) {
    let v = mb.health.max(0.0).ceil();
    if v == h.sent_hp {
        return;
    }
    h.sent_hp = v;
    let a = [pk::Attr { name: "minecraft:health", min: 0.0, max: h.max, value: v, default: h.max }];
    send_to(out, &mb.viewers, &pk::update_attributes(mb.rid, &a, 0));
}

/// actor data（mod.rs の write_meta から）: 48 InvulnerableTicks（int）・49〜51 TargetA/B/C（long）
pub fn meta(m: &Mob) -> Option<(i32, [i64; 3], bool)> {
    let h = heads(m)?;
    Some((h.inv.max(h.dying), h.uid.map(|u| if u == 0 { -1 } else { u }), !h.armored))
}

/// Java の見え方（src/java/meta.rs から）: target_a/b/c（エンティティ番号 = runtime id）と inv
pub fn java(m: &Mob) -> ([i32; 3], i32) {
    match heads(m) {
        Some(h) => (h.uid.map(|u| u as i32), h.inv.max(h.dying).max(0)),
        None => ([0; 3], 0),
    }
}

// ---- 呼び出し ----

/// 頭を置いた（blocks/mod.rs の use_on から）。ウィザーの形なら消して出して true
pub fn on_skull_placed(ents: &mut Entities, sessions: &HashMap<ConnId, Session>, shared: &Shared, p: [i32; 3], out: &mut Outbox) -> bool {
    if shared.body.difficulty() == 0 {
        return false;
    }
    let Some(w) = shared.world() else { return false };
    let name = |q: [i32; 3]| -> String { w.block_at(q, &shared.blocks, shared.air, shared.fallback_block).and_then(|h| shared.blocks.by_hash(h)).map(|b| b.name.clone()).unwrap_or_default() };
    if name(p) != "minecraft:wither_skeleton_skull" {
        return false;
    }
    let soul = |q: [i32; 3]| matches!(name(q).as_str(), "minecraft:soul_sand" | "minecraft:soul_soil");
    let skull = |q: [i32; 3]| name(q) == "minecraft:wither_skeleton_skull";
    let air = |q: [i32; 3]| w.block_at(q, &shared.blocks, shared.air, shared.fallback_block).is_none_or(|h| h == shared.air);
    for axis in [[1, 0], [0, 1]] {
        for o in -1..=1 {
            let c = [p[0] - axis[0] * o, p[1], p[2] - axis[1] * o];
            let at = |k: i32, dy: i32| [c[0] + axis[0] * k, c[1] + dy, c[2] + axis[1] * k];
            let ok = (-1..=1).all(|k| skull(at(k, 0)) && soul(at(k, -1))) && soul(at(0, -2)) && air(at(-1, -2)) && air(at(1, -2));
            if !ok {
                continue;
            }
            let mut cells: Vec<[i32; 3]> = (-1..=1).flat_map(|k| [at(k, 0), at(k, -1)]).collect();
            cells.push(at(0, -2));
            // 形のブロックは、壊れる絵なしで消える（BDS 1.26.70.3。12/10 までは 2001 を 7 つ送っていた）
            for &q in &cells {
                w.set_block(q, shared.air, &shared.blocks, shared.air, shared.fallback_block);
                w.set_block_entity(q, None, &shared.blocks, shared.fallback_block);
                out.broadcast(sessions, &pk::update_block(q, shared.air), None);
            }
            let Some(def) = tables().find(ID) else { return true };
            // 出る所は、足のブロックの 1 つ隣（頭が東西に並ぶなら南・南北なら東）の真ん中の 0.05 上
            // （BDS 1.26.70.3: 足が (6300,120,0) で (6300.5, 120.05, 1.5)／(6301.5, 120.05, 0.5)。12/10 までは足の真上）
            let stem = at(0, -2);
            let side = [stem[0] + axis[1], stem[1], stem[2] + axis[0]];
            let pos = [side[0] as f32 + 0.5, side[1] as f32 + 0.05, side[2] as f32 + 0.5];
            let yaw = if axis[0] == 1 { 0.0 } else { 90.0 };
            let rid = ents.mobs.spawn(shared, def, pos, yaw, true);
            // 音 3 つ（目の高さで spawn・mob.warning・足元で spawn）と、白い粒 120 個（出た所から 横 0〜1・縦 ±2）
            out.broadcast(sessions, &mob_sound("spawn", [pos[0], pos[1] + 2.975, pos[2]], ID), None);
            out.broadcast(sessions, &mob_sound("mob.warning", [pos[0], pos[1] + 2.5, pos[2]], ID), None);
            out.broadcast(sessions, &mob_sound("spawn", [pos[0], side[1] as f32, pos[2]], ID), None);
            for i in 0..120u32 {
                let r = |k: u32| super::arrows::terrain_rand(rid, i * 3 + k);
                out.broadcast(sessions, &pk::level_event(2009, [pos[0] + r(0), side[1] as f32 + r(1) * 4.0 - 2.0, pos[2] + r(2)], 15), None);
            }
            if dbg() {
                eprintln!("ウィザー: 呼び出した {rid} {:?}", pos);
            }
            return true;
        }
    }
    false
}

/// ウィザーで死んだモブの所にウィザーローズ（mod.rs の on_death から）。mobgriefing が false なら物で落とす
pub fn rose(mb: &Mob, shared: &Shared, ents: &mut Entities, sessions: &HashMap<ConnId, Session>, out: &mut Outbox) {
    if mb.ai.x.withered == 0 || mb.age > mb.ai.x.withered + 100 || mb.def().id == ID {
        return;
    }
    let Some(w) = shared.world() else { return };
    let b = [mb.pos[0].floor() as i32, (mb.pos[1] + 0.01).floor() as i32, mb.pos[2].floor() as i32];
    let Some(rose) = shared.blocks.default_of("minecraft:wither_rose").map(|x| x.network_hash) else { return };
    let here = w.block_at(b, &shared.blocks, shared.air, shared.fallback_block);
    let below = w.block_at([b[0], b[1] - 1, b[2]], &shared.blocks, shared.air, shared.fallback_block).and_then(|h| shared.blocks.by_hash(h)).map(|x| x.name.clone()).unwrap_or_default();
    let soil = matches!(below.trim_start_matches("minecraft:"), "grass_block" | "dirt" | "coarse_dirt" | "podzol" | "farmland" | "mycelium" | "rooted_dirt" | "moss_block" | "mud" | "muddy_mangrove_roots" | "netherrack" | "soul_sand" | "soul_soil" | "pale_moss_block");
    if shared.body.gamerules.bool("mobgriefing") && here == Some(shared.air) && soil {
        // karo.blockChange（Mob。source は死んだモブ）。止められたら物で落とす
        if let Some(ok) = crate::script::kevents_blocks::guard(shared, mb.dim, b, rose, crate::script::kevents_blocks::MOB, &|| crate::script::kevents_blocks::mob_src(mb), || w.set_block(b, rose, &shared.blocks, shared.air, shared.fallback_block)) {
            let _ = ok;
            out.broadcast(sessions, &pk::update_block(b, rose), None);
            return;
        }
    }
    if let Some(info) = shared.tables.by_name("minecraft:wither_rose") {
        let st = Stack { id: info.id, meta: 0, count: 1, block_rid: rose, nbt: None, stack_id: 0 };
        ents.spawn_item(shared, sessions, out, st, mb.center(), [0.0, 0.2, 0.0], 10);
    }
}

/// 頭蓋骨が当たった（arrows.rs から）。プレイヤー: 8（難しさで変わる）とウィザーの効果（ノーマル 10 秒・ハード 40 秒の II）
pub fn skull_hit_player(s: &mut Session, shared: &Shared, difficulty: i32) {
    let dmg = difficulty_scale(8.0, difficulty);
    let src = crate::game::survival::Source { key: "death.attack.witherSkull", armour: true, resistance: true, fire: false, attacker: Some("%entity.wither.name".into()) };
    if crate::game::survival::hurt(s, shared, dmg, src) > 0.0 || dmg > 0.0 {
        let secs = match difficulty {
            2 => 10,
            3 => 40,
            _ => 0,
        };
        if secs > 0 {
            s.add_effect(fx::WITHER, 1, secs * 20, true);
        }
    }
}

/// 頭蓋骨がモブに当たった（arrows.rs から）
pub fn skull_hit_mob(mb: &mut Mob, difficulty: i32, out: &mut Outbox) {
    let dmg = difficulty_scale(8.0, difficulty);
    mb.ai.x.withered = mb.age.max(1);
    mb.hurt(dmg, &Hit { player: None, fire: false, from: None, kb: 0.0, cause: "entity_attack" }, out);
    let secs = match difficulty {
        2 => 10,
        3 => 40,
        _ => 0,
    };
    if secs > 0 && mb.dead.is_none() {
        mb.add_effect(fx::WITHER, 1, secs * 20, true, out);
    }
}
