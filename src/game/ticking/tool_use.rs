//! 道具などをブロックに使う: 斧で原木の皮をはぐ・シャベルで道にする/焚き火を消す・クワで耕す・ハサミでカボチャを彫る・
//! 水入り瓶で土を泥にする・バケツで粉雪をすくう。src/game/blocks の use_on から、置くブロックを探す前に呼ぶ。
//!
//! BDS 1.26.70.3 で撮った（12/9 夜。gt-join-2670 の「!use」で 78 件）:
//! - 斧: 原木・木・幹・菌糸・竹のブロックが stripped_〜 に（pillar_axis はそのまま）。どの面でもよい。音のパケットは無い。
//!   皮をはいだ物・板には何も起きない。
//! - シャベル: 草ブロック・土・粗い土・ポドゾル・菌糸・根付いた土が grass_path に。上が空気で、下の面でないとき。
//!   音 item.use.on（位置はブロックの中心・data = 道のブロック番号）。耕地・上にガラスがある草には何も起きない。
//! - シャベル: 火のついた焚き火・魂の焚き火が extinguished に。音 extinguish.fire（位置はブロックの角）。
//! - クワ: 土・草ブロック・道が farmland（moisturized_amount 0）に、粗い土が土に、根付いた土が土 + 垂れ根 1 つに。
//!   上が空気で、下の面でないとき。音のパケットは無い。ポドゾル・菌糸・泥には何も起きない。
//! - ハサミ: カボチャが carved_pumpkin に（向きはクリックした横の面。上の面なら使った人のいる側）。カボチャの種 1 つ・
//!   音 pumpkin.carve（中心）。スイカ・もう彫ってある物には何も起きない。
//! - 水入り瓶（スプラッシュの水も）: 土・粗い土・根付いた土が mud に。瓶はガラス瓶に。音 bottle.empty（ブロックの角）。
//!   草ブロックや、水でないポーションでは何も起きない。
//! - バケツ: 粉雪のブロックが消えて powder_snow_bucket に。音 bucket.fill.powder_snow（位置は使った人の足元）。
//! - 道具はどれも耐久が 1 減る。

use super::{Queue, Tk};
use crate::game::blocks::place::side;
use crate::game::blocks::state::{self, V};
use crate::game::entities::Entities;
use crate::game::inventory as inv;
use crate::game::items::{Rng, Stack};
use crate::game::players::Outbox;
use crate::game::session::{Session, Shared};
use crate::nethernet::server::ConnId;
use std::collections::HashMap;

/// 皮をはいだあとの名前（原木・木・幹・菌糸・竹のブロック）
fn stripped(n: &str) -> Option<String> {
    let strippable = n.ends_with("_log") || n.ends_with("_wood") || n.ends_with("_stem") || n.ends_with("_hyphae") || n == "bamboo_block";
    (strippable && !n.starts_with("stripped_")).then(|| format!("minecraft:stripped_{n}"))
}

/// 使えたら true（置く・触るへは進まない）
#[allow(clippy::too_many_arguments)]
pub fn use_on(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, pos: [i32; 3], face: u8, held: &Stack, slot: Option<u8>, out: &mut Outbox, ents: &mut Entities, rng: &mut Rng) -> bool {
    let item = shared.tables.name(held.id).to_string();
    let item = item.strip_prefix("minecraft:").unwrap_or(&item);
    let (axe, shovel, hoe) = (item.ends_with("_axe"), item.ends_with("_shovel"), item.ends_with("_hoe"));
    let water = matches!(item, "potion" | "splash_potion" | "lingering_potion") && held.meta == 0;
    if !(axe || shovel || hoe || water || item == "shears" || item == "bucket") {
        return false;
    }
    let Some(w) = shared.world() else { return false };
    let b = &shared.blocks;
    let at = |p: [i32; 3]| w.block_at(p, b, shared.air, shared.fallback_block).unwrap_or(shared.air);
    let rid = at(pos);
    let n = state::short(b, rid);
    // 上が空気で、下の面でない（道・耕す）
    let open_top = face != 0 && at(side(pos, 1)) == shared.air;
    let me = &sessions[&id];
    // 何になるか・落とす物・音（名前, 位置, data）・手の物の入れ替え
    let corner = [pos[0] as f32, pos[1] as f32, pos[2] as f32];
    let centre = [corner[0] + 0.5, corner[1] + 0.5, corner[2] + 0.5];
    let mut drop: Option<(&str, [i32; 3])> = None;
    let mut sound: Option<(&str, [f32; 3], i32)> = None;
    let mut swap: Option<&'static str> = None;
    let new = if axe {
        stripped(n).and_then(|nn| state::rename(b, rid, &nn))
    } else if shovel && matches!(n, "campfire" | "soul_campfire") && !state::get_b(b, rid, "extinguished") {
        sound = Some(("extinguish.fire", corner, -1));
        Some(state::set(b, rid, &[("extinguished", V::B(true))]))
    } else if shovel && open_top && matches!(n, "grass_block" | "dirt" | "coarse_dirt" | "podzol" | "mycelium" | "dirt_with_roots") {
        let nr = state::of(b, "minecraft:grass_path", &[]);
        sound = nr.map(|r| ("item.use.on", centre, r as i32));
        nr
    } else if hoe && open_top {
        match n {
            "dirt" | "grass_block" | "grass_path" => state::of(b, "minecraft:farmland", &[]),
            "coarse_dirt" => state::of(b, "minecraft:dirt", &[]),
            "dirt_with_roots" => {
                drop = Some(("hanging_roots", side(pos, 1)));
                state::of(b, "minecraft:dirt", &[])
            }
            _ => None,
        }
    } else if item == "shears" && n == "pumpkin" {
        // 向き: クリックした横の面。上下の面なら、使った人のいる側
        let dir = match face {
            2 => "north",
            3 => "south",
            4 => "west",
            5 => "east",
            _ => {
                let (dx, dz) = (me.position[0] - centre[0], me.position[2] - centre[2]);
                if dx.abs() > dz.abs() {
                    if dx > 0.0 { "east" } else { "west" }
                } else if dz > 0.0 {
                    "south"
                } else {
                    "north"
                }
            }
        };
        let f = match dir {
            "north" => 2,
            "south" => 3,
            "west" => 4,
            _ => 5,
        };
        drop = Some(("pumpkin_seeds", side(pos, f)));
        sound = Some(("pumpkin.carve", centre, -1));
        state::of(b, "minecraft:carved_pumpkin", &[("minecraft:cardinal_direction", V::S(dir))])
    } else if water && matches!(n, "dirt" | "coarse_dirt" | "dirt_with_roots") {
        sound = Some(("bottle.empty", corner, -1));
        swap = Some("glass_bottle");
        state::of(b, "minecraft:mud", &[])
    } else if item == "bucket" && n == "powder_snow" {
        sound = Some(("bucket.fill.powder_snow", [me.position[0], me.position[1] - 1.62, me.position[2]], -1));
        swap = Some("powder_snow_bucket");
        Some(shared.air)
    } else {
        None
    };
    let Some(new) = new.filter(|&r| r != rid) else { return false };
    if !crate::game::players::may_edit(me, shared, pos) {
        return false;
    }
    let mut q = Queue::default();
    let tick = me.tick;
    let mut tk = Tk::new(shared, w, sessions, out, ents, rng, &mut q, tick);
    let done = tk.set(pos, new);
    if done {
        if let Some((name, at, data)) = sound {
            tk.send_near(pos, crate::game::blocks::sound_at(name, at, data));
        }
        // 焚き火は、点けた・消したときにブロックエンティティが送り直される（BDS 1.26.70.3 で撮ったのは点けたとき）
        if shovel && matches!(n, "campfire" | "soul_campfire") {
            let be = super::use_item::campfire_be(&tk, pos);
            tk.send_near(pos, crate::game::blocks::block_actor_data(pos, &be));
        }
        if let Some((name, p)) = drop {
            let name = format!("minecraft:{name}");
            if let Some(info) = shared.tables.by_name(&name) {
                tk.drop_item(p, Stack { id: info.id, meta: 0, count: 1, block_rid: shared.tables.item_block(&name, 0), nbt: None, stack_id: 0 });
            }
        }
    }
    tk.flush();
    drop_tk(tk);
    if !done {
        return false;
    }
    match swap {
        Some(ni) => super::use_item::cauldron_result(sessions, shared, id, slot, super::cauldron::Used::Swap(ni, 0), out, ents),
        None => wear(sessions, shared, id, slot, held, out),
    }
    true
}

fn drop_tk(tk: Tk) {
    drop(tk);
}

/// 手の道具の耐久を 1 減らす（耐久力のエンチャントも見る）。壊れたら音と、まわりへ手の物の更新。クリエイティブ（slot なし）は減らない
pub fn wear(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, slot: Option<u8>, held: &Stack, out: &mut Outbox) {
    let Some(slot) = slot else { return };
    let s = sessions.get_mut(&id).unwrap();
    let Some(cur) = s.inv.main[slot as usize].clone().filter(|c| c.id == held.id) else { return };
    let dur = shared.tables.info(held.id).map(|i| i.durability).unwrap_or(0);
    let next = if dur > 0 { crate::game::survival::damage_stack(cur, 1, dur) } else { Some(cur) };
    let broke = next.is_none();
    s.inv.set(inv::Inv::Main, slot as usize, next);
    let sl = s.inv.main[slot as usize].clone();
    out.push(id, inv::inventory_slot(0, slot as u32, &sl, &shared.tables));
    if broke {
        let (p, rid, held2, hs) = (s.position, s.runtime_id, s.inv.held().cloned(), s.inv.held_slot);
        out.broadcast(sessions, &crate::game::mobs::mob_sound("break", p, "minecraft:player"), None);
        out.broadcast(sessions, &inv::mob_equipment(rid, &held2, hs, 0, &shared.tables), Some(id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_names() {
        assert_eq!(stripped("oak_log").as_deref(), Some("minecraft:stripped_oak_log"));
        assert_eq!(stripped("warped_hyphae").as_deref(), Some("minecraft:stripped_warped_hyphae"));
        assert_eq!(stripped("crimson_stem").as_deref(), Some("minecraft:stripped_crimson_stem"));
        assert_eq!(stripped("bamboo_block").as_deref(), Some("minecraft:stripped_bamboo_block"));
        assert_eq!(stripped("stripped_oak_log"), None);
        assert_eq!(stripped("oak_planks"), None);
        assert_eq!(stripped("mushroom_stem").as_deref(), Some("minecraft:stripped_mushroom_stem"));
    }
}
