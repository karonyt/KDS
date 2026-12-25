//! アイアンゴーレム（12/7）: 村人を守る・花をあげる。
//!
//! - 守る: 10 tick に 1 回、ゴーレムごとに 16 ブロック以内の敵（category monster。クリーパーは除く・Java の IronGolem と同じ）を
//!   狙って歩き、届いたら殴る（7.5〜21.5 の傷・上へ放る。Java の値）。村人を殴った人（player_hit_villager）は
//!   16 ブロック以内のゴーレムが 30 秒狙う（サバイバル・アドベンチャーだけ。噂の悪評とは別の簡単なもの）。
//!   ゴーレム自身を傷つけた人は、64 より離れるまで狙い続ける（mod.rs の anger）。
//! - 花: 8 ブロック以内に村人がいれば、まれに（10 tick ごとに 1/400 ≒ 3 分に 1 回）花を差し出す（ActorEvent 19、20 秒で 20 で下ろす）。
//! - 状態は Ai の X を借りる（prey = 狙うモブ・owner = 狙う人・until = 怒りの終わり・cd = 花の終わり）。
//!
//! 軽さ: ゴーレムのいる次元・チャンクだけ。10 tick に 1 回、モブの一覧を 1 回なめる。

use super::*;
use std::sync::Mutex;

const RANGE: f32 = 16.0;
/// 怒っている人を追う距離（iron_golem.json の follow_range。12/24 bp/KaroTg1: 64.5 で忘れた。前は 32）
const CHASE: f32 = 64.0;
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
        let angry = x.ai.x.owner.filter(|_| x.ai.x.until > age).and_then(|id| players.iter().find(|p| p.id == id && p.targetable && p.dim == dim && d2(p.feet, pos) <= CHASE * CHASE));
        if let Some(p) = angry {
            let (pid, feet) = (p.id, p.feet);
            let x = m.list.get_mut(&g).unwrap();
            x.ai.goal = Some((feet, 1.0));
            x.ai.look_at = Some([feet[0], feet[1] + 1.6, feet[2]]);
            // 届く範囲は melee_box_attack（ai.rs の chase_and_hit と同じ四角）: 幅 1.4 の半分 + 0.8 + 人の半分 0.3 = 1.8。
            // BDS 1.26.70.3 で鈍化 255 のゴーレムを置いて測った（12/13）: 正面 1.80 で当たり 1.82・1.85・2.0 で当たらない・斜め 1.7/1.7 で当たる。
            // 12/13 までは丸く 2.5 で、2 ブロック先から殴っていた
            let vy = feet[1] - pos[1];
            if (feet[0] - pos[0]).abs() <= 1.8 && (feet[2] - pos[2]).abs() <= 1.8 && vy > -1.5 && vy < 2.9 && x.ai.attack_cd == 0 && !super::physics::border_between(shared, pos, feet) {
                x.ai.attack_cd = 20;
                send_to(out, &x.viewers, &pk::actor_event(g, 4, 0));
                // 殴る音（BDS 1.26.70.3: 体の真ん中 +1.45 で attack。12/13 測った。前は送っていなかった）
                send_to(out, &x.viewers, &said(x, "attack", [pos[0], pos[1] + 1.45, pos[2]]));
                let dmg = difficulty_scale(rng.range(7, 21) as f32, difficulty);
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
        // 2. 敵のモブ（BDS の iron_golem.json: nearest_attackable_target は must_see・must_reach。12/19 #1545 資源1:
        //    床下に閉じ込めたゾンビ（見えない・行けない）をいちばん近い敵として選び続け、そばのスライムを殴りに行かなかった。
        //    BDS 1.26.70.3 は同じ形（床下 7 段の石の中のゾンビ・10 ブロック先の大きいスライム）でスライムを 15 秒で倒した）
        let gid = x.rid;
        let eye = [pos[0], pos[1] + GOLEM_EYE, pos[2]];
        // 今の相手: 生きていて 24 以内なら続ける。ただし見えない間が 3 秒（must_see_forget_duration の既定）続いたら・
        // 道が尽きて止まったまま届かない所にいるなら捨てる
        let cur = x.ai.x.prey.and_then(|r| m.list.get(&r)).filter(|t| t.dead.is_none() && t.health > 0.0 && t.dim == dim && d2(t.pos, pos) <= (RANGE * 1.5).powi(2)).map(|t| (t.rid, t.pos, t.def().width, t.def().height));
        let mut keep = None;
        if let Some((r, tp, tw, th)) = cur {
            let seen = more::clear_line(m.terrain_in(dim), shared, eye, [tp[0], tp[1] + th * 0.5, tp[2]]);
            let x = m.list.get_mut(&g).unwrap();
            if seen {
                x.ai.x.cd2 = 0;
            } else if x.ai.x.cd2 == 0 {
                x.ai.x.cd2 = age + 60;
            }
            let lost = x.ai.x.cd2 != 0 && age >= x.ai.x.cd2;
            let stalled = x.ai.goal.is_none() && x.ai.path.is_empty() && d2(tp, pos) > (1.4 / 2.0 + tw / 2.0 + 1.5).powi(2);
            if !lost && !(stalled && !reachable(m, shared, dim, pos, tp, tw)) {
                keep = Some((r, tp, tw));
            } else if dbg() {
                eprintln!("ゴーレム {gid}: 相手 {r} を捨てた（見えない {lost}・止まって届かない {stalled}）");
            }
        }
        let prey = keep.or_else(|| {
            // 近い順に、見えて（目から相手の体の真ん中へ）・歩いて届く最初の敵。道を探すのは近い 4 体まで
            let mut c: Vec<(u64, [f32; 3], f32, f32, bool)> = m
                .list
                .values()
                .filter(|t| t.dim == dim && t.dead.is_none() && t.health > 0.0 && !t.boss && t.raid_id == 0 && t.def().category == "monster" && t.def().id != "minecraft:creeper" && d2(t.pos, pos) <= RANGE * RANGE)
                .map(|t| (t.rid, t.pos, t.def().width, t.def().height, false))
                .collect();
            if c.is_empty() {
                // 襲撃者も狙う（村を守る）
                c = m.list.values().filter(|t| t.dim == dim && t.dead.is_none() && t.raid_id != 0 && d2(t.pos, pos) <= RANGE * RANGE).map(|t| (t.rid, t.pos, t.def().width, t.def().height, true)).collect();
            }
            c.sort_by(|a, b| d2(a.1, pos).total_cmp(&d2(b.1, pos)));
            let mut tried = 0;
            for (r, tp, tw, th, _) in c {
                if !more::clear_line(m.terrain_in(dim), shared, eye, [tp[0], tp[1] + th * 0.5, tp[2]]) {
                    continue;
                }
                if tried >= 4 {
                    break;
                }
                tried += 1;
                if reachable(m, shared, dim, pos, tp, tw) {
                    if let Some(x) = m.list.get_mut(&g) {
                        x.ai.x.cd2 = 0;
                    }
                    return Some((r, tp, tw));
                }
            }
            None
        });
        let x = m.list.get_mut(&g).unwrap();
        match prey {
            Some((r, tp, tw)) => {
                if x.ai.x.prey != Some(r) {
                    send_to(out, &x.viewers, &said(x, "mob.warning", x.eye()));
                }
                x.ai.x.prey = Some(r);
                x.ai.goal = Some((tp, 1.0));
                x.ai.look_at = Some([tp[0], tp[1] + 1.0, tp[2]]);
                let reach = 1.4 / 2.0 + tw / 2.0 + 1.0;
                if d2(tp, pos) <= reach * reach && x.ai.attack_cd == 0 {
                    x.ai.attack_cd = 20;
                    send_to(out, &x.viewers, &pk::actor_event(g, 4, 0));
                    // 7〜21 の整数（bp の attack damage 7〜21。BDS 1.26.70.3: 7・8・9…21 だけ 12/22）
                    let dmg = rng.range(7, 21) as f32;
                    let dealt = mobfight::strike(m, g, r, dmg, "entity_attack", difficulty, out, rng);
                    if let Some(t) = m.list.get_mut(&r) {
                        if dealt > 0.0 {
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

/// 目の高さ（体の高さ 2.9 × 0.85。iron_golem.json の collision_box）
const GOLEM_EYE: f32 = 2.465;

/// 歩いて殴れる所まで行けるか（must_reach）: 道の終わりが、殴れる広さ（幅の半分 + 相手の幅の半分 + 1）+ 0.5 の中で、
/// 高さの差が 3 より小さい（統合版のゴーレムは 3 ブロック以上上の相手を殴れない: minecraft.wiki「Iron Golem」）。
/// 道は体の高さ 3 マス（2.9）で探す（ai.rs の go_to と同じ）
fn reachable(m: &mut Mobs, shared: &Shared, dim: i32, from: [f32; 3], to: [f32; 3], tw: f32) -> bool {
    // 体の幅 1.4 は 2 マス（ai.rs の go_to と同じ道の点・path::wide_of）
    let wide = path::wide_of(1.4);
    let start = path::node_of(from, wide);
    let goal = path::node_of(to, wide);
    let route = path::with_wide(wide, || path::find(m.terrain_in(dim), shared, start, goal, 3, true, 400));
    let end = route.last().map(|&e| path::center_of(e, wide)).unwrap_or(from);
    let r = 1.4 / 2.0 + tw / 2.0 + 1.0 + 0.5;
    let (dx, dz, dy) = (end[0] - to[0], end[2] - to[2], to[1] - end[1]);
    dx * dx + dz * dz <= r * r && dy < 3.0 && dy > -3.0
}

/// 花の確率の分母（試験用に KARO_GOLEM_FLOWER=1 で毎回）
fn flower_chance() -> u64 {
    static V: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("KARO_GOLEM_FLOWER").ok().and_then(|v| v.parse().ok()).unwrap_or(400).max(1))
}
