//! エンドクリスタル。柱の水晶（ドラゴンの回復・光線・本数の記録）と呼び直しの儀式は dragon.rs、ピストンは redstone/mod.rs。
//!
//! BDS 1.26.70.3 で測った（12/24 bp/KaroCry1。minecraft.wiki「End Crystal」の統合版の記述とも合う）:
//! - どんな傷でも、量によらず次の tick に強さ 6 で爆発して消える（entities/ender_crystal.json の on_hurt → crystal_explode）。
//!   雪玉・卵のような傷 0 の当たりも同じ。横 11 先の別のクリスタルの爆発でも傷つき、1 tick ずつ続けて爆発する。
//!   スクリプトの explosion の source は minecraft:ender_crystal
//! - 爆発しない: 火・溶岩（燃えない）・ウィンドチャージ・花火・ポーション・経験値の瓶・落ちてくる砂と金床・ウィザーローズ・傷 0 の applyDamage。
//!   /kill・kill()・remove() は、爆発しないで消える
//! - 体の箱（2×2×2）がサボテンに掛かると爆発する
//! - 真下が黒曜石・水など爆発に強いブロックなら、足元より下は（まわりの土も）1 つも壊れない。足元がちょうどブロックの上の面なので、下へ向かう線が
//!   どれもそのブロックで止まるため（bp/KaroCs3 の 14 通りで、層ごとの数が explode の計算どおり）。別の決まりは要らない
//! - エンドでは、足元のマスが空気で火の立つ所なら毎 tick 火を置く（消しても次の tick に戻る）。地上・ネザーでは置かない
//! - 自分からは動かない（足元を消しても落ちない）。ピストンでは動く
//!
//! 前は、人が置いた物とドラゴンの柱の物だけが爆発した。コマンド・スクリプトで出した物は爆発せずに消え、人が置いた物は記録に
//! 書かれず、止めると消えていた。

use super::*;

pub const ID: &str = "minecraft:ender_crystal";

pub(super) fn is(m: &Mob) -> bool {
    m.def().id == ID
}

/// 傷つく・当たる（mod.rs の hurt_inner と flinch から）。次の tick に爆発する。当たりになったら true
pub(super) fn struck(m: &mut Mob, cause: &str) -> bool {
    if m.health <= 0.0 || cause == "wind_charge" {
        return false;
    }
    m.health = 0.0;
    m.ai.x.flag = true;
    true
}

/// 爆発（強さ 6）。水晶はもう消してある。src = スクリプトの explosion に渡す source、pos = 足元
#[allow(clippy::too_many_arguments)]
pub(super) fn blow(m: &mut Mobs, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, difficulty: i32, src: Option<serde_json::Value>, pos: [f32; 3], grief: bool) {
    m.boom_src = src;
    explode(m, shared, ents, sessions, out, rng, pos, 6.0, grief, difficulty, None);
}

/// 毎 tick（ほかのモブを動かす前）: 前の tick に傷ついた物の爆発・/kill された物を消す・サボテン・エンドの火。
/// ドラゴン戦の柱の水晶（boss）は、火だけここで置く
#[allow(clippy::too_many_arguments)]
pub(super) fn tick(m: &mut Mobs, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, difficulty: i32) {
    let Some(&def) = tables().by_id.get(ID) else { return };
    let mut blown = vec![];
    let mut gone = vec![];
    let mut fires = vec![];
    {
        let Mobs { list, fight, terrain, terrain_x, near_set, .. } = &mut *m;
        for c in list.values_mut().filter(|c| c.def == def && c.dead.is_none()) {
            if !c.boss {
                c.age += 1;
                if c.health <= 0.0 && c.ai.x.flag && fight.in_ritual(c.rid) {
                    // 儀式の 4 つは壊れない（dragon.rs）
                    c.health = 1.0;
                    c.ai.x.flag = false;
                }
                if c.health <= 0.0 {
                    if c.ai.x.flag { &mut blown } else { &mut gone }.push(c.rid);
                    continue;
                }
            }
            let ch = c.chunk();
            if !near_set.contains(&(c.dim, ch.0, ch.1)) && !shared.ws.in_ticking_area_in(c.dim, ch) {
                continue;
            }
            let _dim = crate::game::dim::enter(c.dim);
            let t = if c.dim == 0 { &mut *terrain } else { &mut terrain_x[crate::game::dim::idx(c.dim).max(1) - 1] };
            if !c.boss {
                let (w, h) = c.size();
                if cactus_cells(c.pos, w, h).into_iter().any(|q| matches!(shared.body.kinds.get(&t.block(shared, q)), Some(crate::game::survival::Kind::Cactus))) {
                    c.hurt(1.0, &Hit { player: None, fire: false, from: None, kb: 0.0, cause: "contact" }, out);
                }
            }
            if c.dim == crate::game::dim::END {
                let q = [c.pos[0].floor() as i32, c.pos[1].floor() as i32, c.pos[2].floor() as i32];
                if t.block(shared, q) == shared.air && t.block(shared, [q[0], q[1] - 1, q[2]]) != shared.air {
                    fires.push((c.dim, q));
                }
            }
        }
    }
    if !fires.is_empty() {
        // 立つ所かどうか・火の種類は、雷の火と同じ所で決める（ticking/storm.rs の fires）
        lightning::FIRES.lock().unwrap().extend(fires);
    }
    for rid in gone {
        let _dim = crate::game::dim::enter(m.list.get(&rid).map(|c| c.dim).unwrap_or(0));
        m.remove(shared, rid, out);
    }
    if blown.is_empty() {
        return;
    }
    let mut rng = std::mem::replace(&mut m.rng, Rng::new());
    for rid in blown {
        let Some(c) = m.list.get(&rid) else { continue };
        let (src, pos, dim) = (crate::script::events::mdesc(c), c.pos, c.dim);
        let _dim = crate::game::dim::enter(dim);
        m.remove(shared, rid, out);
        let grief = shared.body.gamerules.bool("mobgriefing");
        blow(m, shared, ents, sessions, out, &mut rng, difficulty, Some(src), pos, grief);
    }
    m.rng = rng;
}

/// 人が置いた物か（儀式に使う。エンドの、ドラゴン戦の柱の物でない水晶なら、出し方は問わない）
pub(super) fn free_at(m: &Mobs, spot: [i32; 3]) -> Option<u64> {
    let near = |c: &Mob| c.pos[0].floor() as i32 == spot[0] && c.pos[2].floor() as i32 == spot[2] && (c.pos[1].floor() as i32 - spot[1]).abs() <= 1;
    m.list.values().find(|c| !c.boss && c.dim == crate::game::dim::END && c.dead.is_none() && c.health > 0.0 && is(c) && near(c)).map(|c| c.rid)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// どんな傷でも爆発待ちになる。火・溶岩・ウィンドチャージでは残る
    #[test]
    fn any_hurt_blows() {
        let _ = crate::data::vanilla();
        let sh = Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap());
        let def = tables().find(ID).unwrap();
        let hit = |fire: bool, cause: &'static str| Hit { player: None, fire, from: None, kb: 0.0, cause };
        for (h, blows) in [(hit(false, "entity_attack"), true), (hit(false, "suffocation"), true), (hit(true, "fire"), false), (hit(true, "lava"), false), (hit(false, "wind_charge"), false)] {
            let (mut ents, mut out) = (Entities::default(), Outbox::new());
            let rid = ents.mobs.spawn(&sh, def, [0.5, 80.0, 0.5], 0.0, true);
            let c = ents.mobs.list.get_mut(&rid).unwrap();
            c.hurt(0.5, &h, &mut out);
            assert_eq!(c.ai.x.flag && c.health <= 0.0, blows, "{}", h.cause);
        }
        // 傷 0 の当たり（雪玉・卵）でも
        let (mut ents, mut out) = (Entities::default(), Outbox::new());
        let rid = ents.mobs.spawn(&sh, def, [0.5, 80.0, 0.5], 0.0, true);
        let c = ents.mobs.list.get_mut(&rid).unwrap();
        assert!(c.flinch(&hit(false, "projectile"), &mut out) && c.ai.x.flag);
    }
}
