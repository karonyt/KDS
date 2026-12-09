//! 植木鉢: 花・苗木・キノコ・サボテンなどを植える、取り出す、壊すと中身も落ちる。
//! ブロックエンティティは BDS が書くワールドと同じ形（BlockEntityVersion 0・PlantBlock {name, states, version}・id FlowerPot）。
//! 形は BDS で作られたワールド（karo-world-sample）の FlowerPot から取った。
//!
//! BDS では撮れていない（gt-join の右クリックが BDS に通らない。12/8 に鉢を狙う向き・古い InventoryTransaction・足の位置でも試して通らず）。
//! 動きは Java の FlowerPotBlock に合わせた: 空の鉢に植えられる物 → 植える（クリエイティブ以外は 1 減る）。
//! 植わっている鉢を植えられる物で触る → 何もしない。それ以外の物・空の手で触る → 取り出して手（持ち物）へ。
use super::*;

/// 植えられるブロック（統合版の名前）
fn pottable(name: &str) -> bool {
    let n = name.trim_start_matches("minecraft:");
    n.ends_with("_sapling")
        || n.ends_with("_tulip")
        || matches!(
            n,
            "dandelion"
                | "poppy"
                | "blue_orchid"
                | "allium"
                | "azure_bluet"
                | "oxeye_daisy"
                | "cornflower"
                | "lily_of_the_valley"
                | "wither_rose"
                | "torchflower"
                | "open_eyeblossom"
                | "closed_eyeblossom"
                | "red_flower"
                | "yellow_flower"
                | "sapling"
                | "mangrove_propagule"
                | "red_mushroom"
                | "brown_mushroom"
                | "fern"
                | "deadbush"
                | "cactus"
                | "bamboo"
                | "azalea"
                | "flowering_azalea"
                | "crimson_fungus"
                | "warped_fungus"
                | "crimson_roots"
                | "warped_roots"
        )
}

fn pot_be(c: &Ctx, p: [i32; 3]) -> Compound {
    let s = c.shared;
    let be = c.w.block_entity(p, &s.blocks, s.fallback_block).unwrap_or_default();
    if be.str("id") == Some("FlowerPot") {
        return be;
    }
    let mut be = Compound::new();
    be.insert("BlockEntityVersion", Value::Int(0));
    be.insert("id", Value::String("FlowerPot".into()));
    be
}

/// 植わっている物のブロック（無ければ None）
fn plant_of(s: &Shared, be: &Compound) -> Option<u32> {
    let pb = be.compound("PlantBlock")?;
    let name = pb.str("name")?;
    let st = match pb.compound("states") {
        Some(x) => s.blocks.find(name, x).or_else(|| s.blocks.default_of(name)),
        None => s.blocks.default_of(name),
    }?;
    Some(st.network_hash)
}

/// 植わっている物のアイテム
fn plant_item(s: &Shared, be: &Compound) -> Option<Stack> {
    let rid = plant_of(s, be)?;
    let mut st = crate::game::pick::block_item(s, rid, None, false)?;
    st.count = 1;
    st.stack_id = 0;
    Some(st)
}

fn write(c: &Ctx, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, p: [i32; 3], be: Compound) {
    let s = c.shared;
    c.w.set_block_entity(p, Some(be.clone()), &s.blocks, s.fallback_block);
    out.broadcast(sessions, &block_actor_data(p, &with_pos(&be, p)), None);
}

/// 右クリック。植木鉢でなければ false
#[allow(clippy::too_many_arguments)]
pub(super) fn use_on(c: &Ctx, sessions: &mut HashMap<ConnId, Session>, id: ConnId, p: [i32; 3], rid: u32, held: Option<&Stack>, slot: Option<u8>, out: &mut Outbox, ents: &mut Entities) -> bool {
    let shared = c.shared;
    if c.name(rid) != "flower_pot" {
        return false;
    }
    if !crate::game::players::may_edit(&sessions[&id], shared, p) {
        return true;
    }
    let mut be = pot_be(c, p);
    let held_block = held.filter(|h| !h.is_empty()).map(|h| h.block_rid).filter(|&b| b != 0 && b != shared.air);
    let held_plant = held_block.filter(|&b| pottable(state::name(&shared.blocks, b)));
    match (plant_item(shared, &be), held_plant) {
        (None, Some(b)) => {
            // 植える
            let Some(bs) = shared.blocks.by_hash(b) else { return true };
            let mut pb = Compound::new();
            pb.insert("name", Value::String(bs.name.clone()));
            pb.insert("states", Value::Compound(bs.states.clone()));
            pb.insert("version", Value::Int(bs.version));
            be.0.retain(|(k, _)| k != "PlantBlock");
            be.insert("PlantBlock", Value::Compound(pb));
            // 植えると update_bit が立つ（BDS 1.26.70.3）
            put(c, sessions, out, p, state::set(&shared.blocks, rid, &[("update_bit", V::B(true))]));
            write(c, sessions, out, p, be);
            let me = sessions.get_mut(&id).unwrap();
            if me.game_mode != 1 {
                if let Some(slot) = slot {
                    let next = me.inv.main[slot as usize].clone().and_then(|mut x| {
                        x.count = x.count.saturating_sub(1);
                        (x.count > 0).then_some(x)
                    });
                    me.inv.set(Inv::Main, slot as usize, next);
                    let sl = me.inv.main[slot as usize].clone();
                    out.push(id, inv::inventory_slot(0, slot as u32, &sl, &shared.tables));
                    let eq = inv::mob_equipment(me.runtime_id, &me.inv.held().cloned(), me.inv.held_slot, 0, &shared.tables);
                    out.broadcast(sessions, &eq, Some(id));
                }
            }
            true
        }
        (Some(_), Some(_)) => true,
        (Some(item), None) => {
            // 取り出す
            be.0.retain(|(k, _)| k != "PlantBlock");
            write(c, sessions, out, p, be);
            let me = sessions.get_mut(&id).unwrap();
            let (left, changed) = me.inv.add(item, &shared.tables);
            for i in changed {
                out.push(id, inv::inventory_slot(0, i as u32, &me.inv.main[i], &shared.tables));
            }
            if let Some(left) = left {
                let pos = me.position;
                ents.spawn_item(shared, sessions, out, left, [pos[0], pos[1] - 1.0, pos[2]], [0.0, 0.1, 0.0], 40);
            }
            true
        }
        // 空の鉢を植えられない物で触った: ふつうに置く（鉢の上に）
        (None, None) => false,
    }
}

/// 壊れた鉢: 中身を落とす
pub(super) fn broken(s: &Shared, sessions: &mut HashMap<ConnId, Session>, be: &Compound, p: [i32; 3], out: &mut Outbox, ents: &mut Entities, rng: &mut Rng) {
    if let Some(it) = plant_item(s, be) {
        let v = [(rng.f32() - 0.5) * 0.2, 0.2, (rng.f32() - 0.5) * 0.2];
        ents.spawn_item(s, sessions, out, it, [p[0] as f32 + 0.5, p[1] as f32 + 0.3, p[2] as f32 + 0.5], v, 10);
    }
}
