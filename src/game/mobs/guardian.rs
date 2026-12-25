//! ガーディアン・エルダーガーディアン（BDS 1.26.66 の entities/guardian.json・elder_guardian.json・loot_tables と、
//! 表に無い動きは BDS で撮ったパケットと Java 26.3 の Guardian/ElderGuardian に合わせる）。
//!
//! - 狙う: 16（follow_range）以内の見えるプレイヤー・イカ・ウーパールーパー。3 より近いと離れる（target_nearby_sensor: 3 で
//!   guardian_passive = 8 以内のプレイヤーから逃げる・1〜3 秒で戻る。エルダーは離れない）。
//! - レーザー（guardian_attack）: 相手を actor data 6（Target = 相手の unique id）で送り、溜め（ガーディアン 80 tick・エルダー 60 tick）の
//!   終わりに当てる。溜める間に相手が見えなくなる・16 より離れると外れる（Target を 0 に戻す）。
//!   傷 = 魔法 1（ハード +2・エルダー +2）+ attack（5。難しさで変わる）。当てたら相手を忘れて次を探す（Java と同じ）。
//! - トゲ: 動いていない間（Java の moving = false）に殴った相手へ 2（death.attack.thorns）。
//! - 泳ぐ: random_swim（1/80 で 10×7 の中の水の所へ）。着くと底へ沈む。速さ・揺れ・沈み方は swim.rs。
//!   陸（水の外）で地面にいると、はねる（上へ 0.5・横へ ±0.4 を、残っている速さに足す・向きはばらばら・flop の音は跳んだあとの足元。12 tick ごと）。
//!   陸でも同じように狙う（溜めている間は跳ねない。溜めが終わると跳ね、2 tick ほどでまた狙う。BDS 1.26.70.3 12/24 bp/KaroSn1）。
//! - エルダー: (age + id) % 1200 == 0（KARO_NEWMOB_FAST=1 で 100）に、50 以内のサバイバル/アドベンチャーの人へ採掘速度低下 III（6000 tick）。
//!   すでに III 以上で 1200 tick 以上残っている人には付けない。幽霊の絵と音は、付けた人の ActorEvent 35（BDS 1.26.70.3 12/24。前は LevelEvent 2006）。
//!   Java の人には game event 10（src/java/fx.rs が ActorEvent 35 から作る）。
//! - ドロップは loot_tables（プリズマリンの欠片・結晶・魚・エルダーはぬれたスポンジ・潮の鍛冶型）。

use super::wither::Tgt;
use super::*;
use crate::game::effects as fx;

pub const GUARDIAN: &str = "minecraft:guardian";
pub const ELDER: &str = "minecraft:elder_guardian";

/// レーザーの溜め（tick）
fn charge_ticks(elder: bool) -> u64 {
    // BDS 1.26.70.3 の当たる間隔: エルダー 73〜74・ガーディアン 93〜（前は 65・85 だった）
    if elder { 68 } else { 88 }
}

/// 状態（Ai.x の中: st 0 泳ぐ・1 溜め・2 離れる / until 溜めの終わり・離れる終わり / beam 相手）
const ST_SWIM: u8 = 0;
const ST_BEAM: u8 = 1;
const ST_FLEE: u8 = 2;

/// 動いているか（トゲを引っ込める。Java の moving。BDS は Moving フラグ）
fn moving(m: &Mob) -> bool {
    // Java: 泳ぐ先へ向かっている間（navigation が動いている）。溜めの間は止まる
    (m.ai.x.spot.is_some() && m.ai.x.st != ST_BEAM) || m.vel[0].abs() + m.vel[2].abs() > 0.05
}

/// 殴った人へのトゲの傷（mod.rs の player_attack から）。0 なら無し
pub fn thorns(m: &Mob) -> f32 {
    if !matches!(m.def().id.as_str(), GUARDIAN | ELDER) || moving(m) || m.ai.x.st == ST_BEAM && false {
        return 0.0;
    }
    2.0
}

/// 狙っている相手の unique id（actor data 6・Java の attack_target）
pub fn beam_target(m: &Mob) -> i64 {
    m.ai.x.beam_uid
}

/// 毎 tick の考え（newmob::think から）。動きは tick_one が決めた vel を使う
pub fn think(m: &mut Mob, c: &mut super::ai::Ctx) -> bool {
    m.ai.goal = None;
    m.ai.path.clear();
    // 動いている間、とげが引っ込んで尾を振る（絵が query.is_moving を見る）。前は送っていなくて、泳いでいてもとげが出たままだった
    let on = moving(m);
    super::newmob::set_flag(m, super::more2::F_MOVING, on);
    let water = physics::in_water(c.t, c.sh, m.pos, m.size().1);
    if !water {
        // 陸: はねる。溜めている間は跳ねずに、相手を見る
        if m.ai.x.st == ST_BEAM {
            m.ai.look_at = m.ai.x.spot;
        } else if m.on_ground {
            super::ai::flop(m, c, 0.5, 0.4);
            let at = [m.pos[0] + m.vel[0], m.pos[1] + m.vel[1], m.pos[2] + m.vel[2]];
            c.actions.push(Action::Noise { mob: m.rid, name: "flop", at, named: true });
        }
        return true;
    }
    m.fall = 0.0;
    match m.ai.x.st {
        ST_BEAM => {
            // 溜めている間は止まる（ゆっくり）
            m.vel = m.vel.map(|v| v * 0.5);
            if let Some(s) = m.ai.x.spot {
                m.ai.look_at = Some(s);
            }
            return true;
        }
        _ => {}
    }
    let Some(s) = m.def().swim else { return true };
    // 着いたら止まる（moving = false。トゲが出る）。壁の角などで進めない時もやめる。次の行き先は 1/80
    if m.ai.x.spot.is_some_and(|to| swim::arrived(m, s, to) || swim::stuck(m, to)) {
        m.ai.x.spot = None;
    }
    if m.ai.x.spot.is_none() && (c.rng.next() % s.every == 0 || m.ai.x.st == ST_FLEE || m.age == m.ai.x.t1) {
        m.ai.x.spot = (0..10).find_map(|_| swim::spot(m, c, 10, 7, true));
        m.ai.stuck_at = m.age;
        m.ai.stuck_pos = m.pos;
    }
    if let Some(to) = m.ai.x.spot {
        swim::push(m, s, to, s.mult * if m.ai.x.st == ST_FLEE { 1.5 } else { 1.0 });
    }
    true
}

/// 見える相手の目と unique id
fn tgt_eye(m: &Mobs, sessions: &HashMap<ConnId, Session>, t: Tgt, dim: i32) -> Option<([f32; 3], i64)> {
    match t {
        Tgt::P(id) => sessions.get(&id).filter(|s| s.state == State::InGame && !s.dead && s.dim == dim && matches!(s.game_mode, 0 | 2)).map(|s| (s.position, s.runtime_id as i64)),
        Tgt::M(r) => m.list.get(&r).filter(|x| x.dead.is_none() && x.dim == dim).map(|x| (x.eye(), x.rid as i64)),
    }
}

fn prey(x: &Mob) -> bool {
    x.dead.is_none() && !axolotl::playing(x) && x.def().families.iter().any(|f| f == "squid" || f == "axolotl")
}

/// 1 体の毎 tick（newmob::mobs_tick から）
#[allow(clippy::too_many_arguments)]
pub fn tick_one(m: &mut Mobs, rid: u64, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, difficulty: i32) {
    let Some(mb) = m.list.get(&rid) else { return };
    let (dim, age, pos, elder) = (mb.dim, mb.age, mb.pos, mb.def().id == ELDER);
    let eye = mb.eye();
    let water = physics::in_water(m.terrain_in(dim), shared, pos, 0.5);
    // ---- エルダーの呪い ----
    let period = if super::newmob::fast() { 100 } else { 1200 };
    if elder && (age + rid) % period == 0 && difficulty > 0 {
        let mut cursed = vec![];
        for (&id, s) in sessions.iter_mut() {
            if s.state != State::InGame || s.dead || s.dim != dim || !matches!(s.game_mode, 0 | 2) || super::ai::dist2(s.position, pos) > 50.0 * 50.0 {
                continue;
            }
            if s.body.effects.list.iter().any(|e| e.id == fx::MINING_FATIGUE && e.amplifier >= 2 && e.ticks >= 1200) {
                continue;
            }
            s.add_effect(fx::MINING_FATIGUE, 2, 6000, true);
            cursed.push((id, s.runtime_id));
        }
        // 絵と音は、本人のクライアントが自分の番号の 35 を見た時に出す
        for (id, me) in cursed {
            out.push(id, pk::actor_event(me, 35, 0));
        }
    }
    // ---- 相手 ----
    let mb = m.list.get(&rid).unwrap();
    let mut t = mb.ai.x.beam;
    let mut st = mb.ai.x.st;
    let mut start = mb.ai.x.until;
    let follow = mb.def().follow.max(16.0);
    if st == ST_FLEE && age >= start {
        st = ST_SWIM;
    }
    // 相手がいない・遠い・見えない → 外れる
    if let Some(tt) = t {
        let ok = tgt_eye(m, sessions, tt, dim).is_some_and(|(p, _)| super::ai::dist2(p, eye) < follow * follow);
        let seen = ok && {
            let p = tgt_eye(m, sessions, tt, dim).unwrap().0;
            super::wither::line_clear(m.terrain_in(dim), shared, eye, p)
        };
        if !seen {
            if dbg() && st == ST_BEAM {
                eprintln!("ガーディアン: {rid} のレーザーが外れた（見えない）");
            }
            t = None;
            st = ST_SWIM;
        }
    }
    if t.is_none() && st == ST_SWIM && (age + rid) % 5 == 0 {
        // いちばん近い見える相手
        let mut best: Option<(Tgt, f32)> = None;
        for (&id, s) in sessions.iter() {
            if s.state != State::InGame || s.dead || s.dim != dim || !matches!(s.game_mode, 0 | 2) {
                continue;
            }
            let d2 = super::ai::dist2(s.position, eye);
            if d2 < follow * follow && best.is_none_or(|b| d2 < b.1) {
                best = Some((Tgt::P(id), d2));
            }
        }
        for x in m.list.values().filter(|x| x.dim == dim && prey(x)) {
            let d2 = super::ai::dist2(x.eye(), eye);
            if d2 < follow * follow && best.is_none_or(|b| d2 < b.1) {
                best = Some((Tgt::M(x.rid), d2));
            }
        }
        if let Some((tt, d2)) = best {
            let p = tgt_eye(m, sessions, tt, dim).unwrap().0;
            if super::wither::line_clear(m.terrain_in(dim), shared, eye, p) {
                if d2 < 3.0 * 3.0 && !elder {
                    // 近すぎる: 離れる（1〜3 秒）
                    st = ST_FLEE;
                    start = age + rng.range(20, 60) as u64;
                    let d = [pos[0] - p[0], 0.0, pos[2] - p[2]];
                    let l = (d[0] * d[0] + d[2] * d[2]).sqrt().max(1e-3);
                    let mb = m.list.get_mut(&rid).unwrap();
                    mb.ai.x.spot = Some([pos[0] + d[0] / l * 8.0, pos[1], pos[2] + d[2] / l * 8.0]);
                } else if d2 > 4.0 * 4.0 || elder {
                    t = Some(tt);
                    st = ST_BEAM;
                    start = age;
                    if dbg() {
                        eprintln!("ガーディアン: {rid} が {:?} を狙う", tt);
                    }
                }
            }
        }
    }
    // ---- レーザー ----
    let mut hit: Option<Tgt> = None;
    if st == ST_BEAM {
        if let Some(tt) = t {
            if age >= start + charge_ticks(elder) {
                hit = Some(tt);
                t = None;
                st = ST_SWIM;
            }
        }
    }
    let uid = t.and_then(|tt| tgt_eye(m, sessions, tt, dim)).map(|x| x.1).unwrap_or(0);
    let look = t.and_then(|tt| tgt_eye(m, sessions, tt, dim)).map(|x| x.0);
    let mb = m.list.get_mut(&rid).unwrap();
    // 狙い始めに声（目の高さ）、10 tick 後に溜める音（ActorEvent 28。前はどちらも送っていなかった。BDS 1.26.70.3 12/24）
    if st == ST_BEAM && mb.ai.x.st != ST_BEAM {
        send_to(out, &mb.viewers, &voice(mb, "mob.warning"));
    }
    if st == ST_BEAM && age == start + 10 {
        send_to(out, &mb.viewers, &pk::actor_event(rid, 28, 0));
    }
    if st == ST_BEAM {
        mb.ai.x.spot = look;
        mb.ai.look_at = look;
    } else if mb.ai.x.st == ST_BEAM {
        // 撃ち終わった・見失った: すぐ次の所へ泳ぐ（Java の GuardianAttackGoal.stop が randomStrollGoal.trigger を呼ぶ。
        // 前は、相手の目があった所へ泳いで行った）
        mb.ai.x.spot = None;
        mb.ai.x.t1 = age + 1;
        mb.ai.look_at = None;
    }
    mb.ai.x.beam = t;
    mb.ai.x.st = st;
    mb.ai.x.until = start;
    if uid != mb.ai.x.beam_uid {
        mb.ai.x.beam_uid = uid;
        mb.meta_dirty = true;
    }
    // 動いている（トゲを引っ込める）
    let mv = moving(mb) && water;
    if mv != (mb.ai.x.lo & (1 << MOVING_FLAG) != 0) {
        if mv {
            mb.ai.x.lo |= 1 << MOVING_FLAG;
        } else {
            mb.ai.x.lo &= !(1 << MOVING_FLAG);
        }
        mb.meta_dirty = true;
    }
    let atk = mb.def().attack;
    if let Some(tt) = hit {
        let magic = 1.0 + if difficulty >= 3 { 2.0 } else { 0.0 } + if elder { 2.0 } else { 0.0 };
        let melee = difficulty_scale(atk, difficulty);
        if dbg() {
            eprintln!("ガーディアン: {rid} のレーザーが当たった {:?} 魔法 {magic} + {melee}", tt);
        }
        match tt {
            Tgt::P(id) => {
                if let Some(s) = sessions.get_mut(&id) {
                    let name = if elder { "%entity.elder_guardian.name" } else { "%entity.guardian.name" };
                    // 体当たりの傷が先。魔法は直後の無敵で差だけ入る（BDS 1.26.70.3: 6 と 0）
                    let src = crate::game::survival::Source { key: "death.attack.mob", armour: true, resistance: true, fire: false, attacker: Some(name.into()) };
                    crate::game::survival::hurt(s, shared, melee, src);
                    let src = crate::game::survival::Source { key: "death.attack.indirectMagic", armour: false, resistance: true, fire: false, attacker: Some(name.into()) };
                    crate::game::survival::hurt(s, shared, magic, src);
                }
            }
            Tgt::M(r) => {
                if let Some(x) = m.list.get_mut(&r) {
                    x.hurt(magic + melee, &Hit { player: None, fire: false, from: Some(pos), kb: 0.0, cause: "magic" }, out);
                }
            }
        }
    }
}

/// Moving のフラグの番号（EntityDataFlag 34。BDS のガーディアンで撮った値: 泳いでいる間 34 が付いたり消えたりする）
pub const MOVING_FLAG: u32 = 34;

/// 出したとき（newmob::init から）: エルダーの印（フラグ 33 = Elder）・泳ぐ（20）。BDS で撮った値
pub fn init(m: &mut Mob) {
    m.ai.x.lo |= 1 << 20;
    if m.def().id == ELDER {
        m.ai.x.lo |= 1 << 33;
    }
}

/// Java の見え方（src/java/meta.rs から）: moving・attack_target（エンティティ番号）
pub fn java(m: &Mob) -> (bool, i32) {
    (moving(m), m.ai.x.beam_uid as i32)
}
