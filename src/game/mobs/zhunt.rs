//! ゾンビの仲間が村人などのモブを狙って襲う（BDS の nearest_attackable_target。vanilla の zombie/husk/drowned/zombie_villager_v2.json どおり）。
//!
//! - 狙うモブ（人を追っていない間だけ。人は ai.rs の find_player が受け持つ）:
//!   ゾンビ・ハスク: 村人・行商人（見えなくてよい）、アイアンゴーレム・スノーゴーレム（見える）、水の外の子ガメ（見える）。
//!   ゾンビ村人: 同じもの（村人・行商人も見えるときだけ）。
//!   ドラウンド: 相手が水の中か夜のときだけ（子ガメは水の外）。
//!   探すのも狙い続けるのも 16 まで、3 体に 1 体は max_dist（ゾンビ 35・ドラウンド 20）まで（ai::zombie_sight）。
//! - 近づいて殴る（届く距離は ai.rs の chase_and_hit と同じ。間隔は melee_cd・傷は attack）。腕を振る ActorEvent 4 と attack の音。
//! - 村人がゾンビの仲間に殺されたら（villager_v2.json の damage_sensor → become_zombie）: むずかしいは必ず、ふつうは 50% で
//!   ゾンビ村人になる（職業・種類・名前・取引の段階を保つ。死んだときの落とし物・音は無し）。やさしいはならない。
//!
//! 軽さ: 10 tick に 1 回（モブごとにずらす）、狙う相手を探すのはゾンビの仲間だけ。
//! reselect_targets（4 種とも true）: 探すたびにいちばん近い相手へ乗り換える。BDS は乗り換えのたびに mob.warning を鳴らす。

use super::*;

/// ゾンビの仲間の狙い方（探す半径・狙い続ける距離・村人も見えないといけない・ドラウンド）
fn kind(id: &str) -> Option<(f32, f32, bool, bool)> {
    Some(match id {
        "minecraft:zombie" | "minecraft:husk" | "minecraft:zombie_villager" | "minecraft:frostbite" => (35.0, 35.0, false, false),
        "minecraft:zombie_villager_v2" => (35.0, 35.0, true, false),
        "minecraft:drowned" => (20.0, 20.0, false, true),
        _ => return None,
    })
}

/// モブに傷つけられたら、そのモブに仕返しする種類（自分からはモブを狙わない）。
/// ゾンビピグリン: BDS 1.26.70.3 でスノーゴーレムの雪玉（傷 0）が当たると mob.warning を鳴らしてゴーレムへ寄り、殴って倒した
/// （tools/use-cmp/wallzp/genlure2.py。zombie_pigman.json の hurt_by_target・angry 25 秒）。前の KDS はゴーレムの雪玉に持ち主が無く、
/// 当たっても怒らずに吹き飛んで離れていった（#1566 ピグリントラップでスノーゴーレム・ボタンの所まで来ない）
fn revenge_kind(id: &str) -> bool {
    id == "minecraft:zombie_pigman"
}

/// 怒っている長さ（zombie_pigman.json の minecraft:angry duration 25 秒）
const REVENGE_TICKS: u64 = 500;

/// モブ（by）の投げた物・攻撃が当たった（thrown.rs）。仕返しする種類なら、そのモブを狙う
pub fn revenge(m: &mut Mob, by: u64, out: &mut Outbox) {
    if by == m.rid || m.dead.is_some() || m.ai.target.is_some() || !revenge_kind(&m.def().id) {
        return;
    }
    if m.ai.x.prey != Some(by) {
        m.ai.attack_cd = m.ai.attack_cd.max(31); // 飛ばされて着地してから 20（BDS 1.26.70.3 12/23: 牛に傷つけられて 32 tick 後）
        send_to(out, &m.viewers, &said(m, if m.is_baby() { "mob.warning.baby" } else { "mob.warning" }, m.eye()));
    }
    m.ai.x.prey = Some(by);
    m.ai.x.until = m.age + REVENGE_TICKS;
}

fn d2(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum()
}

/// 狙えるモブか（見えないといけないか）
fn prey_kind(t: &Mob, drowned: bool) -> Option<bool> {
    let d = t.def();
    // ドラウンドはウーパールーパーも狙う（drowned.json。BDS 1.26.70.3 で確かめた 12/22）
    if drowned && d.id == "minecraft:axolotl" {
        // 死んだふりの間は狙わない（axolotl.rs）
        return (!axolotl::playing(t)).then_some(true);
    }
    let fam = |f: &str| d.families.iter().any(|x| x == f);
    if fam("villager") || fam("wandering_trader") || d.id == "minecraft:villager_v2" || d.id == "minecraft:wandering_trader" {
        return Some(false);
    }
    if fam("irongolem") || fam("snowgolem") || matches!(d.id.as_str(), "minecraft:iron_golem" | "minecraft:snow_golem") {
        return Some(true);
    }
    if d.id == "minecraft:turtle" && t.is_baby() {
        return Some(true);
    }
    None
}

pub(super) fn is_day(shared: &Shared) -> bool {
    let t = shared.time.load(std::sync::atomic::Ordering::Relaxed).rem_euclid(24000);
    !(12542..23460).contains(&t)
}

pub fn tick(m: &mut Mobs, shared: &Shared, out: &mut Outbox, rng: &mut Rng, difficulty: i32) {
    let now = m.tick;
    let hunters: Vec<u64> = m
        .list
        .values()
        .filter(|x| x.dead.is_none() && x.ai.target.is_none() && (kind(&x.def().id).is_some() || x.ai.x.prey.is_some() && revenge_kind(&x.def().id)))
        .map(|x| x.rid)
        .collect();
    if hunters.is_empty() {
        return;
    }
    let day = is_day(shared);
    for h in hunters {
        let Some(x) = m.list.get(&h) else { continue };
        let (pos, dim, eye) = (x.pos, x.dim, x.eye());
        let hunt = kind(&x.def().id);
        // 仕返しだけの種類は探さない。怒りが切れたらやめる
        let (mut radius, mut keep, see_villager, drowned) = hunt.unwrap_or((0.0, 35.0, false, false));
        // 人と同じ: ふつうは 16 まで、3 体に 1 体だけ 32〜40（ai::zombie_sight。within_radius の 25・12 は効かない: defs.rs の notice）
        if let (Some(r), true) = (super::ai::zombie_sight(x), hunt.is_some()) {
            (radius, keep) = (radius.min(r), keep.min(r));
        }
        let calm = hunt.is_none() && x.age > x.ai.x.until;
        // 1. 今の相手がまだ狙えるか（max_dist まで）
        let cur = x.ai.x.prey.filter(|_| !calm).and_then(|r| m.list.get(&r)).filter(|t| t.dead.is_none() && t.health > 0.0 && t.dim == dim && d2(t.pos, pos) <= keep * keep).map(|t| t.rid);
        let mut prey = cur;
        // 2. 探す（10 tick に 1 回。reselect_targets: 狙っていても、もっと近い相手がいれば乗り換える。乗り換えのたびに mob.warning）
        if hunt.is_some() && (now + h) % 10 == 0 {
            let mut best: Option<(f32, u64, [f32; 3], bool)> = None;
            for t in m.list.values() {
                if t.dim != dim || t.dead.is_some() || t.rid == h {
                    continue;
                }
                let Some(must_see) = prey_kind(t, drowned) else { continue };
                let dd = d2(t.pos, pos);
                if dd > radius * radius || best.is_some_and(|b| b.0 <= dd) {
                    continue;
                }
                best = Some((dd, t.rid, t.eye(), must_see || see_villager));
            }
            if let Some((_, r, teye, must_see)) = best {
                let t = m.list.get(&r).unwrap();
                let tpos = t.pos;
                let baby_turtle = t.def().id == "minecraft:turtle";
                let tr = m.terrain_in(dim);
                let in_water = tr.is_water(shared, [tpos[0].floor() as i32, tpos[1].floor() as i32, tpos[2].floor() as i32]);
                let ok_env = if baby_turtle { !in_water } else if drowned { in_water || !day } else { true };
                let seen = !must_see || super::more::clear_line(tr, shared, eye, teye);
                if ok_env && seen {
                    prey = Some(r);
                }
            }
        }
        let x = m.list.get_mut(&h).unwrap();
        let Some(r) = prey else {
            if x.ai.x.prey.take().is_some() {
                x.ai.goal = None;
                x.ai.path.clear();
            }
            continue;
        };
        if x.ai.x.prey != Some(r) {
            // 狙う相手を見つけた（mob.warning。ai.rs の人のときと同じ）
            send_to(out, &x.viewers, &said(x, if x.is_baby() { "mob.warning.baby" } else { "mob.warning" }, x.eye()));
            if dbg() {
                eprintln!("{} {h}: モブ {r} を狙う", x.def().id);
            }
        }
        x.ai.x.prey = Some(r);
        let Some(t) = m.list.get(&r) else { continue };
        let (tp, tw, teye) = (t.pos, t.def().width, t.eye());
        let x = m.list.get_mut(&h).unwrap();
        let d = x.def();
        x.ai.goal = Some((tp, d.melee_speed.max(1.0)));
        x.ai.look_at = Some(teye);
        let reach = d.width / 2.0 + 0.3 + 1.0 + tw / 2.0 - 0.3;
        let (h2, vy) = ((tp[0] - pos[0]).powi(2) + (tp[2] - pos[2]).powi(2), tp[1] - pos[1]);
        if h2 > reach * reach || vy <= -1.5 || vy >= d.height.max(1.5) || x.ai.attack_cd != 0 || d.attack <= 0.0 {
            continue;
        }
        x.ai.attack_cd = d.melee_cd;
        // モブどうしは難易度で変えない。手の武器の分は足す（BDS 1.26.70.3 12/23: 金の剣のゾンビピグリンは牛に 9。前は 5）
        let dmg = d.attack + x.equipment.as_ref().and_then(|e| shared.tables.info(e.id)).map_or(0.0, |i| i.attack.max(0) as f32);
        // 腕を振る（BDS は ActorEvent 4）・attack の音（BDS は殴るたびに LevelSoundEvent attack。12/8 gt-join griefduel）
        send_to(out, &x.viewers, &pk::actor_event(h, 4, 0));
        send_to(out, &x.viewers, &said(x, "attack", x.eye()));
        // 飛ぶのは 1 回 2 ブロックほど（BDS の 1 対 1）
        super::mobfight::strike(m, h, r, dmg, "entity_attack", difficulty, out, rng);
        let Some(t) = m.list.get(&r) else { continue };
        if dbg() {
            eprintln!("ゾンビの仲間 {h}: {} {r} を殴った {dmg:.1}（残り {:.1}）", t.def().id, t.health);
        }
        // 村人が殺された: むずかしいは必ず・ふつうは 50% でゾンビ村人に
        if (t.dead.is_some() || t.health <= 0.0) && t.def().id == "minecraft:villager_v2" && (difficulty >= 3 || difficulty == 2 && rng.below(2) == 0) {
            zombify(m, shared, r, out);
        }
    }
}

/// 村人 → ゾンビ村人（transformation keep_level: 職業・種類・名前・取引の段階を保つ）
fn zombify(m: &mut Mobs, shared: &Shared, rid: u64, out: &mut Outbox) {
    let Some(v) = m.list.get(&rid) else { return };
    let Some(def) = super::tables().find("minecraft:zombie_villager_v2") else { return };
    let (pos, yaw, variant, name, mark, persistent) = (v.pos, v.yaw, v.variant, v.name.clone(), v.mark, v.persistent || v.name.is_some());
    let (trade, baby, dim, cure) = (v.trade.clone(), v.baby_ticks, v.dim, v.cure);
    let _dim = crate::game::dim::enter(dim);
    m.remove(shared, rid, out);
    let nid = m.spawn_ex(shared, def, pos, yaw, persistent, None);
    if let Some(z) = m.list.get_mut(&nid) {
        z.variant = variant;
        z.name = name;
        z.mark = mark;
        z.dim = dim;
        z.trade = trade;
        z.baby_ticks = baby;
        z.cure = cure;
        z.meta_dirty = true;
        z.on_ground = true;
    }
    if dbg() {
        eprintln!("村人 {rid} がゾンビ村人 {nid} になった（職業 {variant}）");
    }
}
