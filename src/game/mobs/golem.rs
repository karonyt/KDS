//! アイアンゴーレム（12/7）: 村人を守る・花をあげる。
//!
//! - 守る: 10 tick に 1 回、ゴーレムごとに 16 ブロック以内の敵（category monster。クリーパーは除く・Java の IronGolem と同じ）を
//!   狙って歩き、届いたら殴る（7.5〜21.5 の傷・上へ放る。Java の値）。村人を殴った人（player_hit_villager）は
//!   16 ブロック以内のゴーレムが 30 秒狙う（サバイバル・アドベンチャーだけ。噂の悪評とは別の簡単なもの）。
//! - 花: 8 ブロック以内に村人がいれば、まれに（10 tick ごとに 1/400 ≒ 3 分に 1 回）花を差し出す（ActorEvent 19、20 秒で 20 で下ろす）。
//! - 状態は Ai の X を借りる（prey = 狙うモブ・owner = 狙う人・until = 怒りの終わり・cd = 花の終わり）。
//!
//! 軽さ: ゴーレムのいる次元・チャンクだけ。10 tick に 1 回、モブの一覧を 1 回なめる。

use super::*;
use std::sync::Mutex;

const RANGE: f32 = 16.0;
const FLOWER_TICKS: u64 = 400;
const ANGRY_TICKS: u64 = 600;

/// 村人を殴った人（人, 位置, 次元）。golem::tick で近くのゴーレムに伝える
static HIT_VILLAGER: Mutex<Vec<(ConnId, [f32; 3], i32)>> = Mutex::new(Vec::new());

/// 村人が人に殴られた（player_attack から）
pub fn player_hit_villager(who: ConnId, pos: [f32; 3], dim: i32) {
    if let Ok(mut v) = HIT_VILLAGER.lock() {
        if v.len() < 64 {
            v.push((who, pos, dim));
        }
    }
}

fn is_golem(m: &Mob) -> bool {
    m.def().id == "minecraft:iron_golem"
}

fn d2(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum()
}

pub fn tick(m: &mut Mobs, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, players: &[PlayerView], difficulty: i32) {
    let now = m.tick;
    let hits = HIT_VILLAGER.lock().map(|mut v| std::mem::take(&mut *v)).unwrap_or_default();
    if now % 10 != 4 && hits.is_empty() {
        return;
    }
    let golems: Vec<u64> = m.list.values().filter(|x| x.dead.is_none() && is_golem(x)).map(|x| x.rid).collect();
    if golems.is_empty() {
        return;
    }
    // 村人を殴った人を怒る
    for (who, pos, dim) in hits {
        for &g in &golems {
            let Some(x) = m.list.get_mut(&g) else { continue };
            if x.dim == dim && d2(x.pos, pos) <= RANGE * RANGE {
                x.ai.x.owner = Some(who);
                x.ai.x.until = x.age + ANGRY_TICKS;
                x.ai.x.prey = None;
                if dbg() {
                    eprintln!("ゴーレム {g}: 村人を殴った人を狙う");
                }
            }
        }
    }
    if now % 10 != 4 {
        return;
    }
    for g in golems {
        let Some(x) = m.list.get(&g) else { continue };
        let (pos, dim, age) = (x.pos, x.dim, x.age);
        // 1. 怒っている人
        let angry = x.ai.x.owner.filter(|_| x.ai.x.until > age).and_then(|id| players.iter().find(|p| p.id == id && p.targetable && p.dim == dim && d2(p.feet, pos) <= (RANGE * 2.0).powi(2)));
        if let Some(p) = angry {
            let (pid, feet) = (p.id, p.feet);
            let x = m.list.get_mut(&g).unwrap();
            x.ai.goal = Some((feet, 1.0));
            x.ai.look_at = Some([feet[0], feet[1] + 1.6, feet[2]]);
            // 届く範囲は melee_box_attack（ai.rs の chase_and_hit と同じ四角）: 幅 1.4 の半分 + 0.8 + 人の半分 0.3 = 1.8。
            // BDS 1.26.70.3 で鈍化 255 のゴーレムを置いて測った（12/13）: 正面 1.80 で当たり 1.82・1.85・2.0 で当たらない・斜め 1.7/1.7 で当たる。
            // 12/13 までは丸く 2.5 で、2 ブロック先から殴っていた
            let vy = feet[1] - pos[1];
            if (feet[0] - pos[0]).abs() <= 1.8 && (feet[2] - pos[2]).abs() <= 1.8 && vy > -1.5 && vy < 2.9 && x.ai.attack_cd == 0 {
                x.ai.attack_cd = 20;
                send_to(out, &x.viewers, &pk::actor_event(g, 4, 0));
                // 殴る音（BDS 1.26.70.3: 体の真ん中 +1.45 で attack。12/13 測った。前は送っていなかった）
                send_to(out, &x.viewers, &mob_sound("attack", [pos[0], pos[1] + 1.45, pos[2]], "minecraft:iron_golem"));
                let dmg = difficulty_scale(7.5 + rng.f32() * 14.0, difficulty);
                if let Some(s) = sessions.get_mut(&pid) {
                    let src = crate::game::survival::Source { key: "death.attack.mob", armour: true, resistance: true, fire: false, attacker: Some("%entity.iron_golem.name".into()) };
                    if crate::game::survival::hurt(s, shared, dmg, src) > 0.0 {
                        s.queue(pk::set_actor_motion(s.runtime_id, [0.0, 0.4, 0.0], 0));
                    }
                }
            }
            continue;
        }
        // 怒りが終わった（時間切れ・相手が離れた）: 狙いを捨てる。前は goal が残ったまま、歩き回りもせずその場に居続けた（12/16 運営）
        {
            let x = m.list.get_mut(&g).unwrap();
            if x.ai.x.owner.is_some() {
                x.ai.x.owner = None;
                x.ai.goal = None;
                x.ai.path.clear();
            }
        }
        let x = m.list.get(&g).unwrap();
        // 2. 敵のモブ
        let prey = x.ai.x.prey.and_then(|r| m.list.get(&r)).filter(|t| t.dead.is_none() && t.health > 0.0 && t.dim == dim && d2(t.pos, pos) <= (RANGE * 1.5).powi(2)).map(|t| (t.rid, t.pos, t.def().width));
        let prey = prey.or_else(|| {
            m.list
                .values()
                .filter(|t| t.dim == dim && t.dead.is_none() && !t.boss && t.raid_id == 0 && t.def().category == "monster" && t.def().id != "minecraft:creeper" && d2(t.pos, pos) <= RANGE * RANGE)
                .min_by(|a, b| d2(a.pos, pos).total_cmp(&d2(b.pos, pos)))
                .map(|t| (t.rid, t.pos, t.def().width))
                .or_else(|| {
                    // 襲撃者も狙う（村を守る）
                    m.list.values().filter(|t| t.dim == dim && t.dead.is_none() && t.raid_id != 0 && d2(t.pos, pos) <= RANGE * RANGE).min_by(|a, b| d2(a.pos, pos).total_cmp(&d2(b.pos, pos))).map(|t| (t.rid, t.pos, t.def().width))
                })
        });
        let x = m.list.get_mut(&g).unwrap();
        match prey {
            Some((r, tp, tw)) => {
                if x.ai.x.prey != Some(r) {
                    send_to(out, &x.viewers, &mob_sound("mob.warning", x.eye(), "minecraft:iron_golem"));
                }
                x.ai.x.prey = Some(r);
                x.ai.goal = Some((tp, 1.0));
                x.ai.look_at = Some([tp[0], tp[1] + 1.0, tp[2]]);
                let reach = 1.4 / 2.0 + tw / 2.0 + 1.0;
                if d2(tp, pos) <= reach * reach && x.ai.attack_cd == 0 {
                    x.ai.attack_cd = 20;
                    send_to(out, &x.viewers, &pk::actor_event(g, 4, 0));
                    let dmg = 7.5 + rng.f32() * 14.0;
                    if let Some(t) = m.list.get_mut(&r) {
                        let h = Hit { player: None, fire: false, from: Some(pos), kb: 0.0, cause: "entity_attack" };
                        if t.hurt(dmg, &h, out) > 0.0 {
                            t.vel[1] = 0.4;
                        }
                        if dbg() {
                            eprintln!("ゴーレム {g}: {} {r} を殴った {dmg:.1}（残り {:.1}）", t.def().id, t.health);
                        }
                    }
                }
            }
            None => {
                if x.ai.x.prey.take().is_some() {
                    x.ai.goal = None;
                }
                // 3. 花をあげる（近くに村人）
                if x.ai.x.cd != 0 && x.ai.x.cd <= age {
                    x.ai.x.cd = 0;
                    send_to(out, &x.viewers, &pk::actor_event(g, 20, 0));
                } else if x.ai.x.cd == 0 && (rng.next() % flower_chance() == 0) {
                    let near_villager = m.list.values().any(|v| v.dim == dim && v.vl.is_some() && v.dead.is_none() && d2(v.pos, pos) <= 8.0 * 8.0);
                    if near_villager {
                        let x = m.list.get_mut(&g).unwrap();
                        x.ai.x.cd = age + FLOWER_TICKS;
                        send_to(out, &x.viewers, &pk::actor_event(g, 19, 0));
                        if dbg() {
                            eprintln!("ゴーレム {g}: 村人に花を差し出す");
                        }
                    }
                }
            }
        }
    }
}

/// 花の確率の分母（試験用に KARO_GOLEM_FLOWER=1 で毎回）
fn flower_chance() -> u64 {
    static V: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("KARO_GOLEM_FLOWER").ok().and_then(|v| v.parse().ok()).unwrap_or(400).max(1))
}
