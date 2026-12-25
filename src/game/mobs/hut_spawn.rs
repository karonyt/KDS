//! 沼の小屋のウィッチの湧き（統合版の「構造物の湧き」。12/25）。
//!
//! KDS は小屋を作るときにウィッチと黒猫を 1 体ずつ置いていた（worldgen/structure/scattered.rs）だけで、倒すとその小屋には
//! 二度と湧かなかった。BDS の spawn_rules/witch.json はどこでもの湧きだけで、小屋の湧きはエンジンの決まり。
//!
//! 仕様（minecraft.wiki、どれも Bedrock。BDS では数えていない）:
//! - Swamp_Hut "witches respawn on only one block within the swamp hut if the witch is killed. The spawn point is on the hut floor,
//!   two blocks in front of the crafting table"。モブはマスの北西の角に立つ（要塞・前哨基地と同じ）
//! - Mob_spawning "Whenever a successful cluster spawn attempt occurs within a chunk that contains a hard-coded spawn spot, the
//!   environmental spawning algorithm also attempts a structure spawn" → チャンクの湧き（1 tick 11/2000）が回るたびに 1 回
//!   （要塞で BDS を数えた形と同じ。nether_spawn.rs の fortress_spawn）
//! - "follows the same rules and steps described above for cluster spawning": 明るさは地上のウィッチと同じ（ブロックの光 0・空の光は
//!   時刻と雨を引いて 7 以下 = spawn_rules/witch.json の brightness_filter）。平和では湧かない
//! - "The population control caps are effectively 1 higher": まわり 9×9 チャンクの敵 17 未満。Witch "Witches always spawn individually"
//!
//! 湧き場所: KDS が作った小屋は、地形生成の小屋の部品から（worldgen::server::HUT_SPOTS）。BDS から移ったワールドの昔の小屋は、
//! 表 <ワールド>/hut-spots.txt（前哨基地の outpost-spots.txt と同じ形。「S x z 下y 上y」）があればそこから。表に無い昔の小屋は湧かせない。

use super::outpost_spawn::{find_y, new_world, parse, Spots};
use super::*;

static SPOTS: std::sync::OnceLock<Option<Spots>> = std::sync::OnceLock::new();

fn spots(shared: &Shared) -> Option<&'static Spots> {
    SPOTS
        .get_or_init(|| {
            let path = shared.players_dir.parent()?.join("hut-spots.txt");
            let text = std::fs::read_to_string(&path).ok()?;
            let o = parse(&text);
            crate::console::log(crate::console::Level::Info, &format!("[karo] 沼の小屋: 湧き場所 {} 列（{}）", o.by_chunk.values().map(Vec::len).sum::<usize>(), path.display()));
            Some(o)
        })
        .as_ref()
}

/// 探す高さ。表が小屋の箱（高さ 7。床は箱の下から 1 段目）をそのまま書いていれば、床の上の 1 段と、その上下 1 だけにする
/// （屋根の上に湧かせない）
fn floor_range(y0: i32, y1: i32) -> (i32, i32) {
    if y1 - y0 >= 5 { (y0 + 1, y0 + 3) } else { (y0, y1) }
}

/// 沼の小屋の湧き（地上。mod.rs から 1 人ずつ 10 tick に 1 回）
#[allow(clippy::too_many_arguments)]
pub fn spawn(m: &mut Mobs, shared: &Shared, players: &[PlayerView], all: &[PlayerView], rng: &mut Rng, difficulty: i32, sky: i32, tick_dist: i32) {
    if difficulty == 0 || m.spawn_full() {
        return;
    }
    let Some(&def) = tables().by_id.get("minecraft:witch") else { return };
    let old = spots(shared);
    let reach = if tick_dist <= 4 { 44.0f32 } else { 128.0 };
    let r = ((reach as i32 + 15) >> 4).min(tick_dist);
    let chance = 1.0 - (1.0f32 - 11.0 / 2000.0).powi(10);
    let d2 = |q: &PlayerView, c: [f32; 3]| (0..3).map(|i| (q.feet[i] - c[i]).powi(2)).sum::<f32>();
    for p in players {
        let (pcx, pcz) = ((p.feet[0].floor() as i32) >> 4, (p.feet[2].floor() as i32) >> 4);
        for cx in pcx - r..=pcx + r {
            for cz in pcz - r..=pcz + r {
                if rng.f32() >= chance {
                    continue;
                }
                // 地形生成の場所は別のスレッドで調べる（まだなら次に当たったときに答えがある）
                let (list, table) = match old.and_then(|s| s.by_chunk.get(&(cx, cz))) {
                    Some(l) => (l.clone(), true),
                    None => (crate::worldgen::server::HUT_SPOTS.get(cx, cz).unwrap_or_default(), false),
                };
                if list.is_empty() {
                    continue;
                }
                // 移る前の BDS のチャンクは、KDS の地形生成の小屋の場所と合うとは限らない
                if !table && !new_world(shared) && !shared.world().and_then(|w| w.made_by_kds(cx, cz, &shared.blocks, shared.fallback_block)).unwrap_or(false) {
                    continue;
                }
                // いちばん近い人の番だけ
                let mid = [cx as f32 * 16.0 + 8.0, p.feet[1], cz as f32 * 16.0 + 8.0];
                let mine = d2(p, mid);
                if all.iter().any(|q| q.id != p.id && { let o = d2(q, mid); o < mine || (o == mine && q.id < p.id) }) {
                    continue;
                }
                let [x, z, y0, y1] = list[(rng.next() % list.len() as u64) as usize];
                let (y0, y1) = floor_range(y0, y1);
                let Some(y) = find_y(&mut m.terrain, shared, x, z, y0.max(-63), y1.min(318)) else { continue };
                let at = [x as f32, y as f32, z as f32];
                let near = all.iter().map(|q| d2(q, at)).fold(f32::MAX, f32::min);
                if near < 24.0 * 24.0 || near > reach * reach {
                    continue;
                }
                let (sky_raw, block) = shared.world().map(|w| m.light[0].at(shared, w, [x, y, z])).unwrap_or((0, 0));
                if block > 0 || super::spawn::sky_now(sky_raw, sky) > 7 {
                    continue;
                }
                let monsters = m
                    .list
                    .values()
                    .filter(|mb| mb.dim == 0 && mb.dead.is_none() && mb.def().category == "monster" && {
                        let (mx, mz) = mb.chunk();
                        (mx - cx).abs() <= 4 && (mz - cz).abs() <= 4
                    })
                    .count();
                if monsters >= 17 || crate::script::kevents_dmg::spawn_before(def, at, crate::game::dim::current(), "Natural") {
                    continue;
                }
                let rid = m.spawn(shared, def, at, rng.f32() * 360.0, false);
                if let Some(mb) = m.list.get_mut(&rid) {
                    mb.cave = true; // 屋根の下（natural_spawn の数え方）
                    mb.on_ground = true;
                }
                m.spawn_why[5] += 1;
                if dbg() {
                    eprintln!("モブ: 沼の小屋の湧き場所 {:?} にウィッチ", [x, y, z]);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 小屋（床 y=65・屋根 y=68）の中: 床の上（66）に湧く。見積もりの高さが 1 ずれても同じで、屋根の上（69）には湧かない
    #[test]
    fn on_the_hut_floor() {
        let _ = crate::data::vanilla();
        let sh = Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap());
        let plank = crate::game::blocks::state::of(&sh.blocks, "minecraft:spruce_planks", &[]).unwrap();
        let mut t = Terrain::default();
        for x in -3..=3 {
            for z in -3..=3 {
                for y in 60..=80 {
                    t.memo.insert([x, y, z], if y == 65 || y == 68 { plank } else { sh.air });
                }
            }
        }
        // 箱の下 y0 = 64（本当の高さ）・見積もりが 1 ずれた 63 と 65
        for y0 in [63, 64, 65] {
            let (a, b) = floor_range(y0, y0 + 6);
            assert_eq!(find_y(&mut t, &sh, 0, 0, a, b), Some(66), "{y0}");
        }
        assert_eq!(floor_range(65, 67), (65, 67));
    }
}
