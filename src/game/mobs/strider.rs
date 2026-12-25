//! ストライダーの湧き方と、溶岩へ戻る動き（strider.json）。震えは look.rs、溶岩に浮くのは mod.rs。
//!
//! - entity_spawned: 大人 40・鞍つきの大人 2・子を乗せた大人 8・子 50。鞍つきは JSON ではゾンビピグリンが乗るが、本家では
//!   誰も乗らない（BDS 1.26.70.3 12/25 bp/KaroJk1: 400 体で鞍つき 5・どれも乗り手なし。MCPE-236161）ので、鞍だけにした。
//! - behavior.move_to_liquid: 陸にいる時、ときどき、横 16・高さ 10 の中のいちばん近い溶岩へまっすぐ歩いて行く。
//!   BDS 1.26.70.3 12/25 bp/KaroJk3（溶岩まで 2.5〜14）: 9 体のうち 6 体が、60〜650 tick 待ってから、岸のいちばん近い溶岩へ入った。
//!   待つ長さは決まっていないので、1 秒に 1 回・30 分の 1 のくじにした（推測）。
//!   親に乗っている子は探さない（降りたら探す）。

use super::ai::Ctx;
use super::*;

pub const ID: &str = "minecraft:strider";
/// 溶岩へ向かう速さの倍率（本家は陸で 1 tick 0.035。歩き回りの 0.8 と同じ速さだった）
const SPEED: f32 = 0.8;

#[derive(Clone, Copy, PartialEq, Debug)]
enum With {
    None,
    Saddle,
    Child,
}

/// 大人（entity_spawned の子 50 を除いた残り 50）が乗せて出る者。roll は 0〜49
fn with(event: &str, roll: i32) -> With {
    match event.trim_start_matches("minecraft:") {
        "spawn_adult_piglin_jockey" => With::Saddle,
        "spawn_adult_parent_jockey" => With::Child,
        "entity_spawned" => match roll {
            0..=1 => With::Saddle,
            2..=9 => With::Child,
            _ => With::None,
        },
        _ => With::None,
    }
}

/// 出たとき（jockey::riders から）
pub(super) fn on_spawn(m: &mut Mobs, shared: &Shared, rid: u64, event: &str) {
    let roll = m.rng.below(50);
    let x = m.list.get_mut(&rid).unwrap();
    if matches!(event.trim_start_matches("minecraft:"), "spawn_baby" | "spawn_baby_strider_jockey") {
        x.baby_ticks = 24000;
        x.meta_dirty = true;
        return;
    }
    if x.is_baby() {
        return;
    }
    match with(event, roll) {
        With::None => {}
        With::Child => {
            if let Some(def) = tables().find(ID) {
                jockey::seat_new(m, shared, rid, def, "minecraft:spawn_baby_strider_jockey");
            }
        }
        With::Saddle => {
            x.saddled = true;
            x.meta_dirty = true;
        }
    }
}

/// 溶岩へ向かっていれば true（ai::think の、逃げる・誘い・恋の下）
pub(super) fn to_lava(m: &mut Mob, c: &mut Ctx) -> bool {
    if m.def().id != ID || m.mount.is_some() {
        return false;
    }
    if (0..=1).any(|k| physics::in_lava(c.t, c.sh, [m.pos[0], m.pos[1] - 0.5 * k as f32, m.pos[2]])) {
        m.ai.x.spot = None;
        return false;
    }
    if let Some(to) = m.ai.x.spot {
        if m.age < m.ai.x.until && m.ai.goal.is_some() {
            ai::go_to(m, c, to, SPEED);
            return true;
        }
        m.ai.x.spot = None;
        m.ai.goal = None;
        m.ai.path.clear();
    }
    if (c.tick + m.rid) % 20 != 0 || c.rng.next() % 30 != 0 {
        return false;
    }
    let b = [m.pos[0].floor() as i32, m.pos[1].floor() as i32, m.pos[2].floor() as i32];
    let Some(q) = ring(|q| matches!(c.t.kind(c.sh, [b[0] + q[0], b[1] + q[1], b[2] + q[2]]), Some(crate::game::survival::Kind::Lava)) && c.t.block(c.sh, [b[0] + q[0], b[1] + q[1] + 1, b[2] + q[2]]) == c.sh.air) else {
        return false;
    };
    let to = [(b[0] + q[0]) as f32 + 0.5, (b[1] + q[1]) as f32 + 1.0, (b[2] + q[2]) as f32 + 0.5];
    m.ai.goal = None;
    ai::stroll_to(m, c, to, SPEED);
    if m.ai.goal.is_none() {
        return false;
    }
    m.ai.x.spot = Some(to);
    m.ai.x.until = m.age + 1200;
    true
}

/// 近い輪から順に見て、最初に合った所（横 16・高さ 10 まで。同じ輪の中では近い所）
fn ring(mut ok: impl FnMut([i32; 3]) -> bool) -> Option<[i32; 3]> {
    for r in 0i32..=16 {
        let mut best: Option<(i32, [i32; 3])> = None;
        for x in -r..=r {
            let step = if x.abs() == r { 1 } else { (2 * r).max(1) };
            for z in (-r..=r).step_by(step as usize) {
                for y in -10i32..=10 {
                    let d = x * x + z * z + y * y;
                    if best.is_none_or(|b| d < b.0) && ok([x, y, z]) {
                        best = Some((d, [x, y, z]));
                    }
                }
            }
        }
        if best.is_some() {
            return best.map(|b| b.1);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_lava() {
        assert_eq!(ring(|q| q[1] == -1 && q[0] >= 5), Some([5, -1, 0]));
        assert_eq!(ring(|q| q == [-16, 10, 16]), Some([-16, 10, 16]));
        assert_eq!(ring(|q| q[0] > 16), None);
    }

    #[test]
    fn riders_like_json() {
        let n = |w| (0..50).filter(|&r| with("minecraft:entity_spawned", r) == w).count();
        assert_eq!((n(With::Saddle), n(With::Child), n(With::None)), (2, 8, 40));
        assert_eq!(with("spawn_adult", 0), With::None);
    }

    #[test]
    fn parent_carries_child() {
        let _ = crate::data::vanilla();
        let sh = Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap());
        let mut m = Mobs::default();
        let def = tables().find(ID).unwrap();
        let a = m.spawn_ex(&sh, def, [0.5, 40.0, 0.5], 0.0, false, Some("spawn_adult_parent_jockey"));
        let c: Vec<&Mob> = m.list.values().filter(|x| x.mount == Some(a)).collect();
        assert!(c.len() == 1 && c[0].is_baby() && c[0].def().id == ID && !m.list[&a].is_baby());
        let b = m.spawn_ex(&sh, def, [0.5, 40.0, 0.5], 0.0, false, Some("spawn_adult_piglin_jockey"));
        assert!(m.list[&b].saddled && !m.list.values().any(|x| x.mount == Some(b)));
    }
}
