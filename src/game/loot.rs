//! 入れ物の宝の表（LootTable・LootTableSeed）を、開けた・壊した・ホッパーが吸った・チャンクを読み込んだときに中身にする。
//! 表は BDS の behavior_packs/vanilla/loot_tables（chests・barrels・dispensers・pots）。振り方は mobs/defs.rs の表と同じ。
//! 入れ方は Java の LootTable.fill と同じ（空いている場所を混ぜ、2 個以上の山を半分以下に分けて散らす）。
//! 乱数は LootTableSeed から決める（BDS の乱数の作り方は分からないので、中身は BDS と同じにはならない）。
//! 宝の地図（exploration_map）は、地形生成で行き先の構造物を探して、そこを中心にした地図にする（maps::explorer_map）。

use crate::game::blocks::entity;
use crate::game::items::{Rng, Stack};
use crate::game::session::Shared;
use crate::proto::nbt::Compound;

/// 入れ物の表（道, JSON）。mobs/defs.rs が読み込む
pub static TABLES: &[(&str, &str)] = &[
    ("loot_tables/barrels/abandoned_camp_barrel.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/barrels/abandoned_camp_barrel.json")),
    ("loot_tables/chests/abandoned_camp_common_chest.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/abandoned_camp_common_chest.json")),
    ("loot_tables/chests/abandoned_camp_secret_chest.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/abandoned_camp_secret_chest.json")),
    ("loot_tables/chests/abandoned_mineshaft.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/abandoned_mineshaft.json")),
    ("loot_tables/chests/ancient_city.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/ancient_city.json")),
    ("loot_tables/chests/ancient_city_ice_box.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/ancient_city_ice_box.json")),
    ("loot_tables/chests/bastion_bridge.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/bastion_bridge.json")),
    ("loot_tables/chests/bastion_hoglin_stable.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/bastion_hoglin_stable.json")),
    ("loot_tables/chests/bastion_other.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/bastion_other.json")),
    ("loot_tables/chests/bastion_treasure.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/bastion_treasure.json")),
    ("loot_tables/chests/buriedtreasure.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/buriedtreasure.json")),
    ("loot_tables/chests/desert_pyramid.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/desert_pyramid.json")),
    ("loot_tables/chests/dispenser_trap.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/dispenser_trap.json")),
    ("loot_tables/chests/end_city_treasure.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/end_city_treasure.json")),
    ("loot_tables/chests/igloo_chest.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/igloo_chest.json")),
    ("loot_tables/chests/jungle_temple.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/jungle_temple.json")),
    ("loot_tables/chests/monster_room.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/monster_room.json")),
    ("loot_tables/chests/nether_bridge.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/nether_bridge.json")),
    ("loot_tables/chests/pillager_outpost.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/pillager_outpost.json")),
    ("loot_tables/chests/ruined_portal.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/ruined_portal.json")),
    ("loot_tables/chests/shipwreck.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/shipwreck.json")),
    ("loot_tables/chests/shipwrecksupply.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/shipwrecksupply.json")),
    ("loot_tables/chests/shipwrecktreasure.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/shipwrecktreasure.json")),
    ("loot_tables/chests/simple_dungeon.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/simple_dungeon.json")),
    ("loot_tables/chests/spawn_bonus_chest.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/spawn_bonus_chest.json")),
    ("loot_tables/chests/stronghold_corridor.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/stronghold_corridor.json")),
    ("loot_tables/chests/stronghold_crossing.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/stronghold_crossing.json")),
    ("loot_tables/chests/stronghold_library.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/stronghold_library.json")),
    ("loot_tables/chests/trial_chambers/corridor.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/trial_chambers/corridor.json")),
    ("loot_tables/chests/trial_chambers/entrance.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/trial_chambers/entrance.json")),
    ("loot_tables/chests/trial_chambers/intersection.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/trial_chambers/intersection.json")),
    ("loot_tables/chests/trial_chambers/intersection_barrel.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/trial_chambers/intersection_barrel.json")),
    ("loot_tables/chests/trial_chambers/reward.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/trial_chambers/reward.json")),
    ("loot_tables/chests/trial_chambers/reward_common.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/trial_chambers/reward_common.json")),
    ("loot_tables/chests/trial_chambers/reward_ominous.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/trial_chambers/reward_ominous.json")),
    ("loot_tables/chests/trial_chambers/reward_ominous_common.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/trial_chambers/reward_ominous_common.json")),
    ("loot_tables/chests/trial_chambers/reward_ominous_rare.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/trial_chambers/reward_ominous_rare.json")),
    ("loot_tables/chests/trial_chambers/reward_ominous_unique.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/trial_chambers/reward_ominous_unique.json")),
    ("loot_tables/chests/trial_chambers/reward_rare.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/trial_chambers/reward_rare.json")),
    ("loot_tables/chests/trial_chambers/reward_unique.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/trial_chambers/reward_unique.json")),
    ("loot_tables/chests/trial_chambers/supply.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/trial_chambers/supply.json")),
    ("loot_tables/chests/underwater_ruin_big.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/underwater_ruin_big.json")),
    ("loot_tables/chests/underwater_ruin_small.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/underwater_ruin_small.json")),
    ("loot_tables/chests/village/village_armorer.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/village/village_armorer.json")),
    ("loot_tables/chests/village/village_bundle.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/village/village_bundle.json")),
    ("loot_tables/chests/village/village_butcher.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/village/village_butcher.json")),
    ("loot_tables/chests/village/village_cartographer.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/village/village_cartographer.json")),
    ("loot_tables/chests/village/village_desert_house.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/village/village_desert_house.json")),
    ("loot_tables/chests/village/village_fletcher.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/village/village_fletcher.json")),
    ("loot_tables/chests/village/village_mason.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/village/village_mason.json")),
    ("loot_tables/chests/village/village_plains_house.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/village/village_plains_house.json")),
    ("loot_tables/chests/village/village_savanna_house.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/village/village_savanna_house.json")),
    ("loot_tables/chests/village/village_shepherd.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/village/village_shepherd.json")),
    ("loot_tables/chests/village/village_snowy_house.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/village/village_snowy_house.json")),
    ("loot_tables/chests/village/village_taiga_house.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/village/village_taiga_house.json")),
    ("loot_tables/chests/village/village_tannery.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/village/village_tannery.json")),
    ("loot_tables/chests/village/village_temple.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/village/village_temple.json")),
    ("loot_tables/chests/village/village_toolsmith.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/village/village_toolsmith.json")),
    ("loot_tables/chests/village/village_weaponsmith.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/village/village_weaponsmith.json")),
    ("loot_tables/chests/village_blacksmith.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/village_blacksmith.json")),
    ("loot_tables/chests/village_two_room_house.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/village_two_room_house.json")),
    ("loot_tables/chests/woodland_mansion.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/chests/woodland_mansion.json")),
    ("loot_tables/dispensers/trial_chambers/chamber.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/dispensers/trial_chambers/chamber.json")),
    ("loot_tables/dispensers/trial_chambers/corridor.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/dispensers/trial_chambers/corridor.json")),
    ("loot_tables/dispensers/trial_chambers/water.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/dispensers/trial_chambers/water.json")),
    ("loot_tables/pots/trial_chambers/corridor.json", include_str!("../../data/vanilla/1.26.66/bp/loot_tables/pots/trial_chambers/corridor.json")),
];

/// 宝の地図（defs.rs が行き先の印 karo_map_dest を付けた白紙の地図）を、行き先を探した地図に替える（箱・/loot の両方）。
/// 替えられなければ印を外して白紙の地図のまま
pub fn resolve_maps(shared: &Shared, got: &mut [Stack], dim: i32, p: [f32; 3]) {
    for s in got.iter_mut() {
        let Some(dest) = s.nbt.as_ref().and_then(|n| n.str("karo_map_dest")).map(String::from) else { continue };
        match crate::game::maps::explorer_map(shared, dim, p, &dest) {
            Some(m) => *s = m,
            None => s.nbt = None,
        }
    }
}

/// 表を振って、空いている場所に散らす（LootTable.fill）
pub fn fill(shared: &Shared, path: &str, seed: i64, items: &mut [Option<Stack>], p: [i32; 3]) {
    let mut rng = Rng::seeded(seed as u64 ^ 0x9e37_79b9_7f4a_7c15);
    let path = if path.starts_with("loot_tables/") { path.to_string() } else { format!("loot_tables/{path}") };
    let path = if path.ends_with(".json") { path } else { format!("{path}.json") };
    let ctx = crate::game::mobs::defs::LootCtx { killed_by_player: false, looting: 0, on_fire: false, color: 0, difficulty: shared.body.difficulty(), luck: 0 };
    let tags = crate::game::mobs::spawn::biome_tags_at(shared, p);
    let mut got = crate::game::mobs::tables().roll_at(&path, &ctx, &shared.tables, &mut rng, tags);
    // 宝の地図（defs.rs が行き先の印を付けた白紙の地図）を、行き先を探した地図に替える。箱は地上にあるとする
    resolve_maps(shared, &mut got, 0, [p[0] as f32, p[1] as f32, p[2] as f32]);
    // 空いている場所（混ぜる）
    let mut slots: Vec<usize> = (0..items.len()).filter(|&i| items[i].as_ref().is_none_or(|s| s.is_empty())).collect();
    shuffle(&mut slots, &mut rng);
    // shuffleAndSplitItems
    got.retain(|s| !s.is_empty());
    let mut split: Vec<Stack> = vec![];
    let mut rest: Vec<Stack> = vec![];
    for s in got {
        if s.count > 1 { split.push(s) } else { rest.push(s) }
    }
    while slots.len() as i64 - rest.len() as i64 - split.len() as i64 > 0 && !split.is_empty() {
        let mut st = split.remove(rng.below(split.len() as i32) as usize);
        let n = rng.range(1, (st.count / 2).max(1) as i32) as u8;
        let mut copy = st.clone();
        copy.count = n;
        st.count -= n;
        for x in [st, copy] {
            if x.count > 1 && rng.f32() < 0.5 { split.push(x) } else if x.count > 0 { rest.push(x) }
        }
    }
    rest.extend(split);
    shuffle(&mut rest, &mut rng);
    for s in rest {
        let Some(i) = slots.pop() else { break };
        items[i] = Some(s);
    }
}

fn shuffle<T>(v: &mut [T], rng: &mut Rng) {
    for i in (1..v.len()).rev() {
        let j = rng.below(i as i32 + 1) as usize;
        v.swap(i, j);
    }
}

/// その位置の入れ物に表があれば中身にして書く（書いたら true）
pub fn unpack_at(shared: &Shared, p: [i32; 3]) -> bool {
    let Some(w) = shared.world() else { return false };
    let Some(mut be) = w.block_entity(p, &shared.blocks, shared.fallback_block) else { return false };
    if !unpack_compound(shared, &mut be, p) {
        return false;
    }
    w.set_block_entity(p, Some(be), &shared.blocks, shared.fallback_block);
    true
}

/// ブロックエンティティ・トロッコの記録の LootTable を Items にする（変えたら true）
pub fn unpack_compound(shared: &Shared, be: &mut Compound, p: [i32; 3]) -> bool {
    // 怪しげな砂・砂利の表は、ブラシではいたときに 1 つだけ引く（blocks/brush.rs）。ここでは開けない
    if be.str("id") == Some("BrushableBlock") {
        return false;
    }
    let Some(path) = be.str("LootTable").map(String::from) else { return false };
    let seed = be.int("LootTableSeed").unwrap_or(0);
    let size = match be.str("id") {
        Some(id) if entity::container_size(id) > 0 => entity::container_size(id),
        _ => match be.str("identifier") {
            Some("minecraft:chest_minecart") => 27,
            Some("minecraft:hopper_minecart") => 5,
            _ => 27,
        },
    };
    // トロッコ（エンティティ）の中身は ChestItems（BDS と同じ）
    let key = if be.get("identifier").is_some() { "ChestItems" } else { "Items" };
    let mut tmp = Compound::default();
    if let Some(v) = be.get(key) {
        tmp.insert("Items", v.clone());
    }
    let mut items = entity::items_from_nbt(&tmp, size, &shared.tables);
    fill(shared, &path, seed, &mut items, p);
    if std::env::var("KARO_LOOT_LOG").is_ok() {
        eprintln!("宝の表: {p:?} {path} → {} 山", items.iter().flatten().count());
    }
    be.0.retain(|(k, _)| k != "LootTable" && k != "LootTableSeed");
    be.insert(key, entity::items_to_nbt(&items, &shared.tables, &shared.blocks));
    true
}

/// チャンクの入れ物の表をまとめて中身にする（読み込んだとき。比べたり吸ったりする前に済ませる）
pub fn unpack_chunk(shared: &Shared, cx: i32, cz: i32) {
    let Some(w) = shared.world() else { return };
    let Some(raw) = w.block_entities_raw(cx, cz, &shared.blocks, shared.fallback_block) else { return };
    if !raw.windows(9).any(|x| x == b"LootTable") {
        return;
    }
    for c in crate::world::source::read_block_entities(&raw) {
        if let Some(path) = c.str("LootTable") {
            // 宝の地図を作る表は、開けたときに（blocks の開く所・ホッパーが unpack_at を呼ぶ）。
            // 12/11: 難破船の箱 1 つで 0.6〜0.9 秒・アドオンの野営地の箱で 2.6 秒、チャンクを読んだ tick が止まっていた
            if crate::game::mobs::tables().loot_makes_map(path) {
                continue;
            }
            if let (Some(x), Some(y), Some(z)) = (c.int("x"), c.int("y"), c.int("z")) {
                let t = std::time::Instant::now();
                unpack_at(shared, [x as i32, y as i32, z as i32]);
                if t.elapsed().as_millis() >= 20 {
                    eprintln!("宝の表: 中身にするのが重い {} ms（{} [{x}, {y}, {z}]）", t.elapsed().as_millis(), c.str("LootTable").unwrap_or("?"));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::items::Tables;

    /// 入れ物の表を全部振る: 全部読めている・空ばかりでない・エンチャントが付く
    #[test]
    fn container_tables() {
        let t = Tables::load(&crate::data::vanilla_items());
        let mt = crate::game::mobs::tables();
        let mut rng = Rng::seeded(11);
        let ctx = crate::game::mobs::defs::LootCtx { killed_by_player: false, looting: 0, on_fire: false, color: 0, difficulty: 2, luck: 0 };
        let mut ench = 0;
        for (path, _) in TABLES {
            assert!(mt.has_loot(path), "読めていない {path}");
            let mut total = 0;
            for _ in 0..20 {
                let got = mt.roll_at(path, &ctx, &t, &mut rng, None);
                total += got.len();
                ench += got.iter().filter(|s| !crate::game::enchant::list(s).is_empty()).count();
            }
            if !path.contains("empty") && !path.contains("pots/") {
                assert!(total > 0, "空ばかり {path}");
            }
        }
        assert!(ench > 0);
        eprintln!("名前の分からない物: {:?}", mt.unknown_items(&t));
    }
}
