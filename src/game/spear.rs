//! バニラの槍（minecraft:*_spear）の突進（kinetic_weapon）。
//!
//! BDS 1.26.70.3 で測った（12/13。tools/use-cmp の gt-join `!charge`）:
//! - 使う（ClickAir）と構える。構えている間、サーバーが毎 tick、目から見ている向きの直線上（reach 2〜4.5・クリエイティブ 2〜7.5・
//!   箱を hitbox_margin 0.25 広げる）にいる相手を探して当てる。クライアントは何も送ってこない（殴る InventoryTransaction は
//!   ふつうの突きとして別に効く）。歩き（サーバーの速さ 3.2 ブロック/秒）では当たらず、4.9 から当たる。
//! - 速さ = (自分の速度 − 相手の速度)・見ている向き（ブロック/秒）× 1.885。ダメージ = floor(速さ × damage_multiplier)。
//!   min_relative_speed（4.6）は、下向きの速度を入れない速さ × 1.885 と比べる（歩き 2.33 → 4.40 は当たらない・2.80 → 5.28 は当たる）。
//!   1.885 は測った値に合わせた数（鉄・木・ダイヤ・ネザライトを 3.4〜9.3 ブロック/秒で 10 件、全部一致）。
//!   武器の攻撃力の代わりにこれを使い、鋭さ・聖なる力・力・弱体化はふつうに殴るのと同じに足す（鉄 16 → 鋭さ V 22・力 II 29.34）。
//!   同じ速さなら木 12・鉄 16・ダイヤ 18・ネザライト 21。
//! - 当たるたびに: 相手にクリティカルの粒（Animate 4）・自分に ActorEvent 80（data = 相手の番号）・槍の耐久 1。
//!   同じ相手には、無敵の時間（10 tick）が過ぎれば同じ構えのうちにもう一度当たる。
//! - delay（tick）が過ぎるまでは当たらない。damage_conditions の max_duration を過ぎると当たらない（相対の速さ min_relative_speed も）。
//! - dismount_conditions: 当たった相手が乗り物に乗っていれば降ろす。自分の速さ（ブロック/秒）× 1.64 を min_speed と比べる
//!   （BDS でボートに乗せた牛: 9.3 では木 14・鉄 11・ネザライト 9 で降り、5.1 では鉄・ネザライトとも降りない。5 件に合う数）。
//! - knockback_conditions は別に測っていない（当たればふつうに殴ったのと同じ吹き飛び）。

use crate::game::entities::Entities;
use crate::game::session::{Session, Shared};
use crate::nethernet::server::ConnId;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

/// 槍ごとの kinetic_weapon（data/vanilla/1.26.66/bp/items/*_spear.json）
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Kinetic {
    pub delay: u64,
    pub mult: f32,
    /// damage_conditions (max_duration, min_relative_speed)
    pub damage: (u64, f32),
    /// knockback_conditions (max_duration, min_speed)
    pub knockback: (u64, f32),
    /// dismount_conditions (max_duration, min_speed)
    pub dismount: (u64, f32),
}

pub const REACH: (f32, f32) = (2.0, 4.5);
pub const CREATIVE_REACH: (f32, f32) = (2.0, 7.5);
pub const MARGIN: f32 = 0.25;
/// 相対の速さ（ブロック/秒）に掛ける数（BDS 1.26.70.3 で測った 10 件に合う）
pub const SPEED_SCALE: f32 = 1.885;
/// 降ろす条件の速さに掛ける数（BDS 1.26.70.3 の 5 件に合う 1.50〜1.77 の間）
pub const DISMOUNT_SCALE: f32 = 1.64;
/// 同じ相手にもう一度当てるまで（モブ・プレイヤーの無敵の時間）
const REHIT: u64 = 10;

pub fn kinetic(name: &str) -> Option<Kinetic> {
    let k = |delay, mult, d: (u64, f32), kb: (u64, f32), dis: (u64, f32)| Kinetic { delay, mult, damage: d, knockback: kb, dismount: dis };
    Some(match name.strip_prefix("minecraft:")? {
        "wooden_spear" => k(15, 0.7, (300, 4.6), (200, 5.1), (100, 14.0)),
        "stone_spear" => k(14, 0.82, (275, 4.6), (180, 5.1), (90, 13.0)),
        "copper_spear" => k(13, 0.82, (250, 4.6), (165, 5.1), (80, 12.0)),
        "golden_spear" => k(14, 0.7, (275, 4.6), (170, 5.1), (70, 13.0)),
        "iron_spear" => k(12, 0.95, (225, 4.6), (135, 5.1), (50, 11.0)),
        "diamond_spear" => k(10, 1.075, (200, 4.6), (130, 5.1), (60, 10.0)),
        "netherite_spear" => k(8, 1.2, (175, 4.6), (110, 5.1), (50, 9.0)),
        _ => return None,
    })
}

/// ダメージ（rel = 相対の速さ ブロック/秒。rel_flat = そのうち下向きの速度を入れない分）。
/// min_relative_speed は rel_flat で比べる（BDS 1.26.70.3: 歩き 2.33 ブロック/秒は当たらず、2.80 で 5・3.27 で 6・3.73 で 7）
pub fn damage(k: &Kinetic, rel: f32, rel_flat: f32) -> Option<f32> {
    (rel_flat * SPEED_SCALE >= k.damage.1).then(|| (rel * SPEED_SCALE * k.mult).floor()).filter(|d| *d > 0.0)
}

thread_local! {
    /// 突進で当てている最中なら、そのダメージ（combat::melee_damage が武器の攻撃力の代わりに使う）
    static OVERRIDE: Cell<Option<f32>> = const { Cell::new(None) };
    /// 人の runtime id → 前の tick の位置
    static LAST: RefCell<HashMap<u64, [f32; 3]>> = RefCell::new(HashMap::new());
    /// 人の runtime id → (構えを始めた tick, 相手 → 最後に当てた tick)
    static DONE: RefCell<HashMap<u64, (u64, HashMap<u64, u64>)>> = RefCell::new(HashMap::new());
}

/// 突進のダメージ（当てている最中だけ Some）
pub fn override_damage() -> Option<f32> {
    OVERRIDE.with(|c| c.get())
}

/// 直線上の相手（runtime id, 距離, プレイヤーか）。近い順。margin = 相手の箱を広げる幅
fn line_targets(sessions: &HashMap<ConnId, Session>, ents: &Entities, shared: &Shared, me: &Session, range: (f32, f32), margin: f32) -> Vec<(u64, bool)> {
    use crate::game::anticheat::{look_dir, ray_aabb};
    let eye = me.position;
    let d = look_dir(me.yaw, me.pitch);
    let wall = block_hit(shared, me.dim, eye, d, range.1);
    let mut v = vec![];
    let mut test = |rid: u64, min: [f32; 3], max: [f32; 3], player: bool| {
        let lo = [min[0] - margin, min[1] - margin, min[2] - margin];
        let hi = [max[0] + margin, max[1] + margin, max[2] + margin];
        if let Some(t) = ray_aabb(eye, d, lo, hi) {
            if t >= range.0 && t <= range.1 && wall.is_none_or(|w| t <= w) {
                v.push((rid, t, player));
            }
        }
    };
    for s in sessions.values() {
        if s.runtime_id == me.runtime_id || s.dead || s.dim != me.dim || s.game_mode == 6 || s.join_loading() {
            continue;
        }
        let f = [s.position[0], s.position[1] - 1.62, s.position[2]];
        test(s.runtime_id, [f[0] - 0.3, f[1], f[2] - 0.3], [f[0] + 0.3, f[1] + 1.8, f[2] + 0.3], true);
    }
    for (rid, m) in ents.mobs.list.iter() {
        if m.dim != me.dim || m.health <= 0.0 || m.dead.is_some() || m.hang.is_some() {
            continue;
        }
        let hw = m.size().0 / 2.0;
        test(*rid, [m.pos[0] - hw, m.pos[1], m.pos[2] - hw], [m.pos[0] + hw, m.pos[1] + m.size().1, m.pos[2] + hw], false);
    }
    v.sort_by(|a, b| a.1.total_cmp(&b.1));
    v.into_iter().map(|x| (x.0, x.2)).collect()
}

/// 目から向き d へ、最初に当たるブロックの箱までの距離（max まで。0.05 ずつ進めて調べる）。箱は投げた物・矢が当たる形
/// （physics::clip_with。柵・塀の上は 1.0・0.8125 まで。体が乗る 1.5 ではない）
fn block_hit(shared: &Shared, dim: i32, eye: [f32; 3], d: [f32; 3], max: f32) -> Option<f32> {
    let w = shared.world_in(dim)?;
    let mut t = 0.0f32;
    let mut last = [i32::MIN; 3];
    let mut boxes: Vec<[f32; 6]> = vec![];
    while t <= max {
        let p = [eye[0] + d[0] * t, eye[1] + d[1] * t, eye[2] + d[2] * t];
        let b = [p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32];
        if b != last {
            last = b;
            let rid = w.block_at(b, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
            let mut get = |q: [i32; 3]| w.block_at(q, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
            boxes = crate::game::mobs::physics::clip_with(shared, &mut get, b, rid);
        }
        let l = [p[0] - b[0] as f32, p[1] - b[1] as f32, p[2] - b[2] as f32];
        if boxes.iter().any(|x| l[0] >= x[0] && l[0] <= x[3] && l[1] >= x[1] && l[1] <= x[4] && l[2] >= x[2] && l[2] <= x[5]) {
            return Some(t);
        }
        t += 0.05;
    }
    None
}

/// 1 回の当たり: (攻めた人, 相手, プレイヤーか, ダメージ, 降ろすか)
struct Hit {
    who: ConnId,
    target: u64,
    player: bool,
    damage: Option<f32>,
    dismount: bool,
}

fn find_hits(sessions: &HashMap<ConnId, Session>, ents: &Entities, shared: &Shared) -> Vec<Hit> {
    let mut out = vec![];
    let mut seen = std::collections::HashSet::new();
    // 相手の速度（ブロック/tick）: プレイヤーは前の tick の位置から、モブは vel
    let vel_of = |rid: u64, player: bool| -> [f32; 3] {
        if player {
            sessions
                .values()
                .find(|x| x.runtime_id == rid)
                .and_then(|x| LAST.with(|l| l.borrow().get(&rid).map(|p| [x.position[0] - p[0], 0.0, x.position[2] - p[2]])))
                .unwrap_or([0.0; 3])
        } else {
            // モブは横の速度だけ（BDS で、止まっている牛の下向きの速度は差し引かれていなかった）
            ents.mobs.list.get(&rid).map(|m| [m.vel[0], 0.0, m.vel[2]]).unwrap_or([0.0; 3])
        }
    };
    let mut moved: Vec<(u64, [f32; 3])> = vec![];
    for (id, s) in sessions.iter() {
        seen.insert(s.runtime_id);
        let prev = LAST.with(|l| l.borrow().get(&s.runtime_id).copied()).unwrap_or(s.position);
        let mut my = [s.position[0] - prev[0], s.position[1] - prev[1], s.position[2] - prev[2]];
        let flat = [my[0], 0.0, my[2]];
        // 地面を走っている（高さが変わらない）ときは、BDS の速度の下向き 0.0784/tick を入れる（BDS はこの速度で測る。
        // 下を向いて走ると少し速くなる。測った 10 件はこれ込みで合う）
        if my[1].abs() < 1e-4 {
            my[1] = -0.0784;
        }
        moved.push((s.runtime_id, s.position));
        let Some((start, item)) = s.body.using else {
            DONE.with(|d| d.borrow_mut().remove(&s.runtime_id));
            continue;
        };
        if s.dead || s.game_mode == 6 || s.inv.held().map(|h| h.id) != Some(item) {
            continue;
        }
        let Some(k) = kinetic(shared.tables.name(item)) else { continue };
        let age = s.body.age;
        let Some(since) = age.checked_sub(start + k.delay) else { continue };
        if since > k.damage.0 && since > k.dismount.0 {
            continue;
        }
        let d = crate::game::anticheat::look_dir(s.yaw, s.pitch);
        let dot = |v: [f32; 3]| (v[0] * d[0] + v[1] * d[1] + v[2] * d[2]) * 20.0;
        let speed = dot(my);
        let speed_flat = dot(flat);
        let range = if s.game_mode == 1 { CREATIVE_REACH } else { REACH };
        let targets = line_targets(sessions, ents, shared, s, range, MARGIN);
        if targets.is_empty() {
            continue;
        }
        DONE.with(|dn| {
            let mut dn = dn.borrow_mut();
            let e = dn.entry(s.runtime_id).or_insert_with(|| (start, HashMap::new()));
            if e.0 != start {
                *e = (start, HashMap::new());
            }
            for (t, player) in targets {
                if e.1.get(&t).is_some_and(|last| age < last + REHIT) {
                    continue;
                }
                let tv = dot(vel_of(t, player));
                let rel = speed - tv;
                let damage = if since <= k.damage.0 { damage(&k, rel, speed_flat - tv) } else { None };
                let dismount = since <= k.dismount.0 && speed * DISMOUNT_SCALE >= k.dismount.1;
                if damage.is_some() || dismount {
                    e.1.insert(t, age);
                    out.push(Hit { who: *id, target: t, player, damage, dismount });
                }
            }
        });
    }
    LAST.with(|l| {
        let mut l = l.borrow_mut();
        for (rid, p) in moved {
            l.insert(rid, p);
        }
        if l.len() > seen.len() + 64 {
            l.retain(|k, _| seen.contains(k));
        }
    });
    if DONE.with(|l| l.borrow().len()) > seen.len() + 64 {
        DONE.with(|l| l.borrow_mut().retain(|k, _| seen.contains(k)));
    }
    out
}

/// Java の槍の突きの範囲と、相手の箱を広げる幅（26.3 の Item.Properties.spear が付ける attack_range: 2〜4.5・クリエイティブ 2〜6.5・0.125）
const STAB_CREATIVE: (f32, f32) = (2.0, 6.5);
const STAB_MARGIN: f32 = 0.125;

/// 槍の突き（Java 版の人。PLAYER_ACTION の STAB）。統合版は殴る取引が相手ごとに届くが、Java のクライアントは「突いた」としか言わず、
/// サーバーが見ている線の上の相手ぜんぶに当てる（26.3 の PiercingWeapon.attack）。前は STAB を読んでいなくて、槍で突いても何も起きなかった
pub fn stab(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, out: &mut crate::game::players::Outbox, rng: &mut crate::game::items::Rng) {
    let Some(me) = sessions.get(&id).filter(|s| !s.dead && s.game_mode != 6 && !s.join_loading()) else { return };
    let range = if me.game_mode == 1 { STAB_CREATIVE } else { REACH };
    for (target, player) in line_targets(sessions, ents, shared, me, range, STAB_MARGIN) {
        if crate::script::active() && crate::script::events::attack(sessions, shared, ents, id, target) {
            continue;
        }
        if player {
            crate::game::combat::attack(sessions, shared, id, target, out);
        } else {
            crate::game::mobs::player_attack(ents, sessions, shared, id, target, None, out, rng);
        }
        crate::script::events::clear_damager();
    }
}

/// 毎 tick（players::process の頭）: 構えている槍の当たりを、ふつうに殴ったのと同じ道（スクリプト・PvP の決まり・耐久）で効かせる
pub fn tick(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, ents: &mut Entities, out: &mut crate::game::players::Outbox, rng: &mut crate::game::items::Rng) {
    for h in find_hits(sessions, ents, shared) {
        if let Some(dmg) = h.damage {
            if crate::script::active() && crate::script::events::attack(sessions, shared, ents, h.who, h.target) {
                continue;
            }
            OVERRIDE.with(|c| c.set(Some(dmg)));
            if h.player {
                crate::game::combat::attack(sessions, shared, h.who, h.target, out);
            } else {
                crate::game::mobs::player_attack(ents, sessions, shared, h.who, h.target, None, out, rng);
            }
            OVERRIDE.with(|c| c.set(None));
            crate::script::events::clear_damager();
            // クリティカルの粒（相手）と、当てた知らせ（自分。data = 相手の番号）
            let crit = crate::proto::packets::animate(4, h.target, 55.0);
            let ev = crate::proto::packets::actor_event(sessions.get(&h.who).map(|s| s.runtime_id).unwrap_or(0), 80, h.target as i32);
            if let Some(a) = sessions.get_mut(&h.who) {
                a.queue(ev);
                a.events.push(crate::game::session::Event::Broadcast(crit));
            }
        }
        if h.dismount {
            if h.player {
                if let Some(t) = sessions.values_mut().find(|s| s.runtime_id == h.target) {
                    t.events.push(crate::game::session::Event::Dismount);
                }
            } else if let Some(m) = ents.mobs.list.get_mut(&h.target) {
                // 乗り物から降ろす（ボートの牛・ジョッキーなど。ride::mob_riders の外し方と同じ）
                if let Some(v) = m.mount.take() {
                    for &c in &m.mount_sent {
                        out.push(c, crate::proto::packets::set_actor_link(v as i64, h.target as i64, 0, true, false));
                    }
                    m.mount_sent.clear();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bds_measured_damage() {
        // BDS 1.26.70.3: (槍, 相対の速さ, ダメージ)。速さは サーバーの 1 tick の動き × 20 を見ている向き（下 8°）へ
        let v = |h: f32, y: f32| {
            let p = 8f32.to_radians();
            (h * p.cos() + y * p.sin()) * 20.0
        };
        let (fast, mid, slow) = (v(0.4597, 0.0784), v(0.3064, 0.0784), v(0.2451, 0.0784));
        for (n, s, want) in [
            ("wooden_spear", fast, 12.0),
            ("wooden_spear", mid, 8.0),
            ("iron_spear", fast, 16.0),
            ("iron_spear", mid, 11.0),
            ("iron_spear", slow, 9.0),
            ("diamond_spear", fast, 18.0),
            ("diamond_spear", mid, 12.0),
            ("netherite_spear", fast, 21.0),
            ("netherite_spear", mid, 14.0),
        ] {
            assert_eq!(damage(&kinetic(&format!("minecraft:{n}")).unwrap(), s, s), Some(want), "{n} {s}");
        }
        // 鉄で遅い速さ（サーバーの 1 tick の動き）: 0.1179 は当たらない・0.1414 → 5・0.159（走る）→ 6・0.165 → 6・0.1886 → 7
        let iron = kinetic("minecraft:iron_spear").unwrap();
        let f = |h: f32| v(h, 0.0);
        assert_eq!(damage(&iron, v(0.1179, 0.0784), f(0.1179)), None);
        assert_eq!(damage(&iron, v(0.1414, 0.0784), f(0.1414)), Some(5.0));
        assert_eq!(damage(&iron, v(0.1590, 0.0784), f(0.1590)), Some(6.0));
        assert_eq!(damage(&iron, v(0.1650, 0.0784), f(0.1650)), Some(6.0));
        assert_eq!(damage(&iron, v(0.1886, 0.0784), f(0.1886)), Some(7.0));
        assert!(kinetic("minecraft:trident").is_none());
    }

    #[test]
    fn jab_cooldown_matches_vanilla_items() {
        // 表の数が data/vanilla の minecraft:cooldown（秒 × 20）と同じで、どの槍もカテゴリ spear
        for n in ["wooden", "stone", "copper", "golden", "iron", "diamond", "netherite"] {
            let path = format!("{}/data/vanilla/1.26.66/bp/items/{n}_spear.json", env!("CARGO_MANIFEST_DIR"));
            let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            let c = &v["minecraft:item"]["components"]["minecraft:cooldown"];
            assert_eq!(c["category"], "spear", "{n}");
            assert_eq!(c["type"], "attack", "{n}");
            let ticks = (c["duration"].as_f64().unwrap() * 20.0).round() as u32;
            assert_eq!(jab_cooldown(&format!("minecraft:{n}_spear")), Some(ticks), "{n}");
        }
        assert_eq!(jab_cooldown("minecraft:iron_spear"), Some(19));
        assert!(jab_cooldown("minecraft:trident").is_none());
    }
}

/// 槍の突き（jab）の使用のクールダウンのカテゴリ。全部の槍で共通（持ち替えても待ちは続く）
pub const SPEAR_COOLDOWN_CATEGORY: &str = "minecraft:spear";

/// 槍の突きの使用のクールダウン（tick）。data/vanilla/1.26.66/bp/items/*_spear.json の
/// "minecraft:cooldown": {"category": "spear", "duration": 秒, "type": "attack"} × 20。
/// 出典: https://minecraft.wiki/w/Spear （Bedrock Edition の use cooldown: 木 13・石 15・銅 17・金 19・鉄 19・ダイヤ 21・
/// ネザライト 23 game ticks。"they instead have a use cooldown like that of an ender pearl"・
/// "The use cooldown triggers for all spear tiers in the inventory"）、https://minecraft.wiki/w/Lunge
/// （"The speed at which the user can lunge is dependent on the attack speed of the weapon"）。
/// BDS 1.26.70.3（12/19 #1521）: 鉄の槍＋ランジ III を 100ms おきに 60 回突くと、突進は 7 回（約 1 秒おき）。
/// 突くたびにサーバーが PlayerStartItemCooldown("minecraft:spear", 19) を送り、待ちの間の突きは捨てる
pub fn jab_cooldown(name: &str) -> Option<u32> {
    Some(match name.strip_prefix("minecraft:")? {
        "wooden_spear" => 13,
        "stone_spear" => 15,
        "copper_spear" => 17,
        "golden_spear" | "iron_spear" => 19,
        "diamond_spear" => 21,
        "netherite_spear" => 23,
        _ => return None,
    })
}

/// ランジ（lunge。エンチャント番号 41）の飛び出し: 1 段 0.458（見ている向きの水平。上下を見ても同じ）
pub const LUNGE_IMPULSE: f32 = 0.458;

/// 槍で突いた（UseItem の action 3 = UseAsAttack。1.26 のクライアントは槍で突くとこれを送る）。
/// ランジが付いていれば、BDS 1.26.70.3 と同じく サーバーが飛ばす（12/13 測った: クライアントは自分では飛ばず、
/// BDS は動きの計算で前へ出して直しを送る。I で 1.01・II で 2.02・III で 3.03 ブロック。上 60°・水平で同じ）。
/// 同時に: 音 item.enchant.lungeN（体の真ん中 +0.9）・疲れ 4×段（player.json の exhaustion_values.lunge）・耐久 1。
/// 条件（Java の lunge.json と同じ。BDS では満腹だけ確かめた）: 乗っていない・エリトラで飛んでいない・水の中でない・
/// 満腹度 7 以上（クリエイティブは見ない）
pub fn use_as_attack(s: &mut Session, shared: &Shared) {
    let slot = s.inv.held_slot as usize;
    let Some(h) = s.inv.main.get(slot).cloned().flatten() else { return };
    let Some(cd) = jab_cooldown(shared.tables.name(h.id)) else { return };
    // 突きの使用のクールダウン（#1521: 連打で突進が毎回出て、空腹があるかぎり飛び続けられた）。
    // 待ちの間の突きは何もしない（突進も出ない）。突くたびに（ランジが無くても・空腹で突進が出なくても）待ちを始め、
    // クライアントへ PlayerStartItemCooldown（176・カテゴリ minecraft:spear）を送る。BDS 1.26.70.3 と同じ（12/19 測った）
    if s.body.age < s.body.spear_ready {
        return;
    }
    s.body.spear_ready = s.body.age + cd as u64;
    s.queue(crate::proto::packets::packet(176, |w| {
        w.string(SPEAR_COOLDOWN_CATEGORY).vari32(cd as i32);
    }));
    let lvl = crate::game::enchant::level(&h, 41);
    if lvl <= 0 || s.dead {
        return;
    }
    let creative = s.game_mode == 1;
    if s.body.riding.is_some() || s.body.gliding || s.body.in_water() || (!creative && s.body.food < 7) {
        return;
    }
    let feet = [s.position[0], s.position[1] - 1.62, s.position[2]];
    let name = format!("item.enchant.lunge{}", lvl.clamp(1, 3));
    s.events.push(crate::game::session::Event::Broadcast(crate::game::blocks::sound_at(&name, [feet[0], feet[1] + 0.9, feet[2]], -1)));
    crate::game::survival::exhaust(s, shared, 4.0 * lvl as f32);
    if !creative {
        if let Some(info) = shared.tables.info(h.id).filter(|i| i.durability > 0) {
            let next = crate::game::survival::damage_stack(h, 1, info.durability);
            s.inv.set(crate::game::inventory::Inv::Main, slot, next);
            s.resend_slot(slot);
        }
    }
    let yaw = s.yaw.to_radians();
    // オーバーエンチャントでも押す力は 5 段までで頭打ち（255 段だと 1 tick に 117 ブロック飛んで不正検知・チャンク読みで固まる）
    let m = LUNGE_IMPULSE * lvl.min(5) as f32;
    // 今の横の速さに足す（Java の apply_impulse は addDeltaMovement。走りながらの分は BDS で測っていない）。
    // 今の速さは前の tick からの動き（tick の LAST）。縦は送らない（地面に押しつける分はクライアントが持つ）
    let prev = LAST.with(|l| l.borrow().get(&s.runtime_id).copied()).unwrap_or(s.position);
    let cur = [s.position[0] - prev[0], s.position[2] - prev[2]];
    let cur = if cur[0].hypot(cur[1]) < 1.0 { cur } else { [0.0, 0.0] };
    let v = [cur[0] - yaw.sin() * m, 0.0, cur[1] + yaw.cos() * m];
    let rid = s.runtime_id;
    let tick = s.tick;
    s.queue(crate::proto::packets::set_actor_motion(rid, v, tick));
}
