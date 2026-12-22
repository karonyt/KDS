//! ラマ・行商人のラマがモブへ唾を吐く（12/7）。人へ吐くのは ai.rs（殴られたら怒る）。
//!
//! BDS 1.26.66 の llama.json:
//! - nearest_attackable_target: 飼われていないオオカミ（family wolf・is_tamed なし）を 10 ブロック以内で狙う（must_see false）。
//!   on_target_acquired → mad_at_wolf（llama_angry_wolf の ranged_attack・attack_range 64）。on_target_escape → 落ち着く。
//! - hurt_by_target: 殴った相手を狙う（llama_angry、angry duration 4 秒）。モブに殴られたときは hurt_by_mob から。
//! 唾を吐く間隔は 80 tick（BDS で撮った）。唾は arrows.rs（fireball 5）がモブにも当てる。
//! 状態は Ai の X を借りる（prey = 狙うモブ・until = 怒りの終わり。0 ならオオカミを狙っている間ずっと）。
//!
//! 軽さ: 10 tick に 1 回、ラマがいるときだけモブの一覧をなめる。

use super::*;

const WOLF_R: f32 = 10.0;
const RANGE: f32 = 64.0;
const ANGRY_TICKS: u64 = 80;
/// 唾の間隔（BDS 1.26.66 でオオカミへ吐くのを撮った: 26.3・30.4・34.4・38.5・42.6・46.6 秒 → 約 80 tick）
const SPIT_TICKS: u32 = 80;

fn is_wolf(m: &Mob) -> bool {
    m.def().id == "minecraft:wolf" && !m.tamed
}

/// モブに傷つけられた（唾・ほかのモブの攻撃）。ラマなら相手を狙う（hurt_by_target）
pub fn hurt_by_mob(m: &mut Mob, by: u64) {
    if by == 0 || by == m.rid || !ai::is_llama(&m.def().id) {
        return;
    }
    m.ai.x.prey = Some(by);
    // 傷つくたびに溜め（2 秒）からやり直す（BDS 1.26.70.3 12/23: オオカミに 20 tick ごとに噛まれている間は 1 回も吐かなかった）
    m.ai.attack_cd = m.ai.attack_cd.max(40);
    m.ai.x.until = m.age + ANGRY_TICKS;
    m.ai.panic_until = 0;
}

/// 毎 tick（mobs::tick から）。唾を吐く Shoot を返す
pub fn tick(m: &mut Mobs, rng: &mut Rng) -> Vec<Action> {
    let mut acts = vec![];
    let scan = m.tick % 10 == 7;
    let llamas: Vec<u64> = m.list.values().filter(|x| x.dead.is_none() && ai::is_llama(&x.def().id) && (scan || x.ai.x.prey.is_some())).map(|x| x.rid).collect();
    for r in llamas {
        let Some(x) = m.list.get(&r) else { continue };
        // 人に怒っている間は ai.rs に任せる
        if x.ai.angry_until > x.age && x.ai.target.is_some() {
            continue;
        }
        let (pos, dim, age, eye) = (x.pos, x.dim, x.age, x.eye());
        let mut prey = x.ai.x.prey.and_then(|p| m.list.get(&p)).filter(|t| t.dead.is_none() && t.dim == dim && ai::dist2(t.pos, pos) <= RANGE * RANGE).map(|t| (t.rid, t.pos, t.def().height, is_wolf(t)));
        // 怒りが切れた（オオカミ以外）・オオカミが遠くへ逃げた（on_target_escape）
        if let Some((_, tp, _, wolf)) = prey {
            let until = x.ai.x.until;
            if (!wolf && until <= age) || (wolf && until == 0 && ai::dist2(tp, pos) > (WOLF_R * 2.0).powi(2)) {
                prey = None;
            }
        }
        // オオカミは見つけてもすぐには狙わない（llama.json の attack_interval 0〜16 秒・must_reach）。BDS 1.26.70.3 12/23: 同じ部屋の 20 組で、
        // 1 本目は 71〜873 tick に 9 組・残りは 800〜1300 tick 吐かず = ならすと約 1500 tick に 1 回。前は出て 5 tick で必ず吐いた
        if prey.is_none() && scan && rng.range(0, 149) == 0 {
            prey = m.list.values().filter(|t| t.dim == dim && t.dead.is_none() && is_wolf(t) && ai::dist2(t.pos, pos) <= WOLF_R * WOLF_R).min_by(|a, b| ai::dist2(a.pos, pos).total_cmp(&ai::dist2(b.pos, pos))).map(|t| (t.rid, t.pos, t.def().height, true));
            if let (Some(p), Some(x)) = (prey, m.list.get_mut(&r)) {
                x.ai.x.until = 0;
                x.ai.attack_cd = x.ai.attack_cd.max(40); // 溜め（charge_shoot_trigger 2 秒）
                if dbg() {
                    eprintln!("ラマ {r}: オオカミ {} を狙う", p.0);
                }
            }
        }
        let x = m.list.get_mut(&r).unwrap();
        let Some((pr, tp, th, _)) = prey else {
            if x.ai.x.prey.take().is_some() {
                x.ai.goal = None;
            }
            continue;
        };
        x.ai.x.prey = Some(pr);
        // 狙うのは相手の真ん中の高さ（唾の山なりは mod.rs の do_action）
        let to = [tp[0], tp[1] + th * 0.5, tp[2]];
        x.ai.look_at = Some(to);
        let dist = ai::dist2(eye, to).sqrt();
        if dist > 12.0 {
            x.ai.goal = Some((tp, 1.0));
        } else {
            x.ai.goal = None;
        }
        if x.ai.attack_cd == 0 {
            x.ai.attack_cd = SPIT_TICKS;
            acts.push(Action::Shoot { mob: r, to });
        }
    }
    acts
}
