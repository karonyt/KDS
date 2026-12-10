//! 人が組み立てるモブ（アイアンゴーレム・スノーゴーレム・銅のゴーレム）。くり抜いたかぼちゃ・ジャック・オ・ランタンを最後に置いたとき（blocks/mod.rs）に形を探す。
//! ウィザーは wither.rs。
//!
//! BDS 1.26.70.3（tools/use-cmp の golem.py）:
//! - かぼちゃは carved_pumpkin か lit_pumpkin。くり抜いていない pumpkin では何も起きない。かぼちゃを先に置いて鉄ブロックを最後に置いても起きない。
//! - **アイアンゴーレム**: 鉄ブロックの T 字（足 1・胴 1・腕 2）の胴の上。足の両隣は空気（石でも草でも駄目）。腕は東西でも南北でもよい。
//!   消える絵は LevelEvent 2021（音なし。場所はブロックの座標そのまま・data はブロックの番号）を [腕の小さい側・かぼちゃ・胴・足・腕の大きい側] の順。
//!   出る所は、腕が東西なら (x, y, z+1)・南北なら (x+1, y, z)（足のブロックの座標。0.5 を足さない＝ブロックの角）。出たときの音は無い。
//! - **スノーゴーレム**: 雪ブロック 2 つの上。2021 を [かぼちゃ・上の雪・下の雪]。出る所は下の雪の真ん中の 0.05 上。
//! - **銅のゴーレム**: 銅ブロック（さびた物・ろうを塗った物も。切り込みは駄目）の上。2021 を [銅ブロック・かぼちゃ]。
//!   銅ブロックは同じさび方の銅のチェストになる（ろうは落ちる。向きはかぼちゃと同じ）。ゴーレムはチェストの上（y+1）に出る。
//! - 人が作ったアイアンゴーレムは、人にやり返さない（Mob::player_made。mod.rs の anger）。

use super::*;

fn clear(sessions: &HashMap<ConnId, Session>, shared: &Shared, cells: &[[i32; 3]], out: &mut Outbox) {
    let Some(w) = shared.world() else { return };
    for &q in cells {
        if let Some(h) = w.block_at(q, &shared.blocks, shared.air, shared.fallback_block) {
            out.broadcast(sessions, &pk::level_event(2021, [q[0] as f32, q[1] as f32, q[2] as f32], h as i32), None);
        }
    }
    for &q in cells {
        w.set_block(q, shared.air, &shared.blocks, shared.air, shared.fallback_block);
        out.broadcast(sessions, &pk::update_block(q, shared.air), None);
    }
}

/// ディスペンサーが前（空気）へ出す。置くと形ができるなら、置いて組み立てて true（できないなら何も変えない）。
/// BDS 1.26.70.3: 消える絵・出る所・音は人が置いたときと同じ（かぼちゃを置く音は無い。頭は place が鳴る）。
pub fn from_dispenser(ents: &mut Entities, sessions: &HashMap<ConnId, Session>, shared: &Shared, front: [i32; 3], item: &str, out: &mut Outbox) -> bool {
    let Some(w) = shared.world() else { return false };
    let Some(h) = shared.blocks.default_of(&format!("minecraft:{item}")).map(|b| b.network_hash) else { return false };
    w.set_block(front, h, &shared.blocks, shared.air, shared.fallback_block);
    let ok = if item == "wither_skeleton_skull" {
        let ok = super::wither::on_skull_placed(ents, sessions, shared, front, out);
        if ok {
            out.broadcast(sessions, &crate::game::blocks::sound("place", front, h as i32), None);
        }
        ok
    } else {
        on_pumpkin_placed(ents, sessions, shared, front, out)
    };
    if !ok {
        w.set_block(front, shared.air, &shared.blocks, shared.air, shared.fallback_block);
    }
    ok
}

/// かぼちゃを置いた。形ができていれば、ブロックを消してモブを出して true
pub fn on_pumpkin_placed(ents: &mut Entities, sessions: &HashMap<ConnId, Session>, shared: &Shared, p: [i32; 3], out: &mut Outbox) -> bool {
    let Some(w) = shared.world() else { return false };
    let hash = |q: [i32; 3]| w.block_at(q, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
    let name = |q: [i32; 3]| -> String { shared.blocks.by_hash(hash(q)).map(|b| b.name.trim_start_matches("minecraft:").to_string()).unwrap_or_default() };
    let air = |q: [i32; 3]| hash(q) == shared.air;
    if !matches!(name(p).as_str(), "carved_pumpkin" | "lit_pumpkin") {
        return false;
    }
    let (body, legs) = ([p[0], p[1] - 1, p[2]], [p[0], p[1] - 2, p[2]]);
    let below = name(body);
    // 銅のゴーレム
    if let Some(level) = match below.trim_start_matches("waxed_") {
        "copper_block" | "copper" => Some(0),
        "exposed_copper" => Some(1),
        "weathered_copper" => Some(2),
        "oxidized_copper" => Some(3),
        _ => None,
    } {
        let Some(def) = tables().find("minecraft:copper_golem") else { return false };
        let chest_name = ["minecraft:copper_chest", "minecraft:exposed_copper_chest", "minecraft:weathered_copper_chest", "minecraft:oxidized_copper_chest"][level];
        let dir = crate::game::blocks::state::get_s(&shared.blocks, hash(p), "minecraft:cardinal_direction").unwrap_or("north").to_string();
        let Some(chest) = crate::game::blocks::state::of(&shared.blocks, chest_name, &[("minecraft:cardinal_direction", crate::game::blocks::state::V::S(&dir))]) else { return false };
        for q in [body, p] {
            out.broadcast(sessions, &pk::level_event(2021, [q[0] as f32, q[1] as f32, q[2] as f32], hash(q) as i32), None);
        }
        w.set_block(body, chest, &shared.blocks, shared.air, shared.fallback_block);
        out.broadcast(sessions, &pk::update_block(body, chest), None);
        w.set_block(p, shared.air, &shared.blocks, shared.air, shared.fallback_block);
        out.broadcast(sessions, &pk::update_block(p, shared.air), None);
        let mut be = Compound::new();
        be.insert("id", Value::String("Chest".into()));
        be.insert("Items", Value::List(10, vec![]));
        be.insert("Findable", Value::Byte(0));
        w.set_block_entity(body, Some(be), &shared.blocks, shared.fallback_block);
        let mut shown = Compound::new();
        shown.insert("BlockEntityVersion", Value::Int(0));
        shown.insert("id", Value::String("Chest".into()));
        shown.insert("x", Value::Int(body[0])).insert("y", Value::Int(body[1])).insert("z", Value::Int(body[2]));
        out.broadcast(sessions, &crate::game::blocks::block_actor_data(body, &shown), None);
        let ev = ["from_player", "from_player_exposed", "from_player_weathered", "from_player_oxidized"][level];
        let at = [p[0] as f32 + 0.5, p[1] as f32, p[2] as f32 + 0.5];
        let rid = ents.mobs.spawn_ex(shared, def, at, 0.0, true, Some(ev));
        if let Some(mb) = ents.mobs.list.get_mut(&rid) {
            mb.player_made = true;
            // 出てすぐにはチェストを開けない（BDS: 出てから 65 tick で足元のチェストを開け、64 tick で閉めた）
            mb.ai.x.until = mb.age + 60;
        }
        // 出た音は足元（スノーゴーレムは目の高さ・アイアンゴーレムは鳴らない）
        out.broadcast(sessions, &mob_sound("spawn", at, "minecraft:copper_golem"), None);
        return true;
    }
    // スノーゴーレム
    if below == "snow" && name(legs) == "snow" {
        let Some(def) = tables().find("minecraft:snow_golem") else { return false };
        clear(sessions, shared, &[p, body, legs], out);
        let at = [legs[0] as f32 + 0.5, legs[1] as f32 + 0.05, legs[2] as f32 + 0.5];
        let rid = ents.mobs.spawn(shared, def, at, 0.0, true);
        if let Some(mb) = ents.mobs.list.get_mut(&rid) {
            mb.player_made = true;
        }
        out.broadcast(sessions, &mob_sound("spawn", [at[0], at[1] + 1.53, at[2]], "minecraft:snow_golem"), None);
        return true;
    }
    // アイアンゴーレム
    if below == "iron_block" && name(legs) == "iron_block" {
        let Some(def) = tables().find("minecraft:iron_golem") else { return false };
        for axis in [[1, 0], [0, 1]] {
            let side = |q: [i32; 3], k: i32| [q[0] + axis[0] * k, q[1], q[2] + axis[1] * k];
            if name(side(body, -1)) != "iron_block" || name(side(body, 1)) != "iron_block" || !air(side(legs, -1)) || !air(side(legs, 1)) || !air(side(p, -1)) || !air(side(p, 1)) {
                continue;
            }
            clear(sessions, shared, &[side(body, -1), p, body, legs, side(body, 1)], out);
            // 出る所はブロックの角（BDS の値のまま）
            let pos = if axis[0] == 1 { [legs[0] as f32, legs[1] as f32, legs[2] as f32 + 1.0] } else { [legs[0] as f32 + 1.0, legs[1] as f32, legs[2] as f32] };
            let rid = ents.mobs.spawn_ex(shared, def, pos, 0.0, true, Some("minecraft:from_player"));
            if let Some(mb) = ents.mobs.list.get_mut(&rid) {
                mb.player_made = true;
            }
            return true;
        }
    }
    false
}
