//! ラヴェジャーが葉・作物・草花を壊す（BDS の minecraft:break_blocks。12/8 に BDS 1.26.66 で撮って合わせた・gt-join griefrav）。
//!
//! BDS: 動いている間、体の箱（幅 1.95・高さ 2.2）に入った表のブロックを毎 tick 壊す。ぶつからない小麦も、頭の高さの葉も壊れる。
//! 壊れるたびに LevelEvent 2001（破片と音。data は壊れたブロック）と、道具なしで壊したときの落とし物（葉なら棒・リンゴ・苗木）。
//! mobGriefing が false なら壊さない。
//!
//! 表は ravager.json の breakable_blocks（古い名前）を今の名前へ広げたもの（leaves → *_leaves、red_flower → 花、double_plant → 背の高い草花 など）。

use super::*;

/// 壊せるブロック（短い名前）
pub fn breakable(n: &str) -> bool {
    n.ends_with("_leaves")
        || n == "azalea_leaves_flowered"
        || n.ends_with("_sapling")
        || matches!(
            n,
            "bamboo" | "beetroot" | "brown_mushroom" | "red_mushroom" | "carrots" | "carved_pumpkin" | "lit_pumpkin" | "pumpkin" | "pumpkin_stem" | "melon_block" | "melon_stem"
                | "chorus_flower" | "chorus_plant" | "deadbush" | "potatoes" | "crimson_fungus" | "warped_fungus" | "reeds" | "sugar_cane" | "snow_layer" | "sweet_berry_bush"
                | "turtle_egg" | "vine" | "waterlily" | "wheat" | "dandelion" | "azalea" | "flowering_azalea" | "cave_vines" | "cave_vines_body_with_berries"
                | "cave_vines_head_with_berries" | "small_dripleaf_block" | "big_dripleaf" | "spore_blossom" | "hanging_roots" | "pale_hanging_moss" | "firefly_bush" | "bush"
                // red_flower
                | "poppy" | "blue_orchid" | "allium" | "azure_bluet" | "red_tulip" | "orange_tulip" | "white_tulip" | "pink_tulip" | "oxeye_daisy" | "cornflower" | "lily_of_the_valley"
                // double_plant
                | "sunflower" | "lilac" | "tall_grass" | "large_fern" | "rose_bush" | "peony"
                // tallgrass
                | "short_grass" | "fern"
        )
}

pub fn tick(m: &mut Mobs, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng) {
    let ravs: Vec<(i32, [f32; 3], f32, f32, u64)> = m
        .list
        .values()
        .filter(|x| x.dead.is_none() && x.def().id == "minecraft:ravager")
        .map(|x| (x.dim, x.pos, x.def().width, x.def().height, x.rid))
        .collect();
    if ravs.is_empty() || !shared.body.gamerules.bool("mobgriefing") {
        return;
    }
    for (dim, pos, w, h, rav) in ravs {
        let _d = crate::game::dim::enter(dim);
        let Some(world) = shared.world() else { continue };
        let r = w / 2.0;
        let (x0, x1) = ((pos[0] - r).floor() as i32, (pos[0] + r).floor() as i32);
        let (z0, z1) = ((pos[2] - r).floor() as i32, (pos[2] + r).floor() as i32);
        let (y0, y1) = (pos[1].floor() as i32, (pos[1] + h).floor() as i32);
        let mut broke = vec![];
        for x in x0..=x1 {
            for z in z0..=z1 {
                for y in y0..=y1 {
                    let p = [x, y, z];
                    let Some(rid) = world.block_at(p, &shared.blocks, shared.air, shared.fallback_block) else { continue };
                    if rid != shared.air && breakable(crate::game::blocks::state::short(&shared.blocks, rid)) {
                        broke.push((p, rid));
                    }
                }
            }
        }
        // karo.blockChange（Mob）: 止められた所は壊さない
        let mut kb_after = vec![];
        if crate::script::kevents_blocks::on(crate::script::kevents_blocks::MOB) {
            let src = m.list.get(&rav).map(crate::script::kevents_blocks::mob_src).unwrap_or_default();
            let mut l: Vec<([i32; 3], u32, u32)> = broke.iter().map(|&(p, r)| (p, r, shared.air)).collect();
            kb_after = crate::script::kevents_blocks::filter_list(shared, dim, &mut l, crate::script::kevents_blocks::MOB, &|| src.clone());
            broke = l.into_iter().map(|(p, r, _)| (p, r)).collect();
        }
        if broke.is_empty() {
            continue;
        }
        let list: Vec<([i32; 3], u32)> = broke.iter().map(|&(p, _)| (p, shared.air)).collect();
        crate::game::dimension::put_blocks(sessions, shared, dim, &list, out);
        crate::script::kevents_blocks::post_all(kb_after);
        for (p, rid) in broke {
            let c = [p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5];
            out.broadcast(sessions, &pk::level_event(2001, c, rid as i32), None);
            // BDS は 1 個ずつ別の物として落とす（種 3 個なら x1 が 3 つ。12/8 gt-join griefrav）
            for st in crate::game::blocks::natural_drops(shared, rid, rng) {
                for _ in 0..st.count.max(1) {
                    ents.spawn_item(shared, sessions, out, crate::game::items::Stack { count: 1, ..st.clone() }, c, [0.0, 0.1, 0.0], 10);
                }
            }
            if dbg() {
                eprintln!("ラヴェジャーが壊した {p:?}");
            }
        }
    }
}
