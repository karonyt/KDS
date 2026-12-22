//! 保管庫（vault）の中に浮かぶ物（display_item）と、つながっている人（connected_players）。
//! BDS 1.26.30 の撮影（12/8）: active の間、1 秒ごとに BlockActorData で
//! {connected_particle_range 4.5, connected_players [まだ開けていない人の unique id], display_item {Name Count Damage WasPickedUp}} を送り、
//! display_item は報酬の表（reward.json）から 1 つずつ入れ替わる。人がいなくなると display_item は空（Count 0・Name ""）。
use super::spots::P;
use super::*;
use crate::game::blocks::state;

/// 1 秒に 1 回（trial::tick から。保管庫ごと）
#[allow(clippy::too_many_arguments)]
pub fn show(shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, p: P, rid: u32, near: &[ConnId], rng: &mut Rng, shown: &mut std::collections::HashSet<(i32, P)>, d: i32) {
    let st = state::get_s(&shared.blocks, rid, "vault_state").unwrap_or("inactive");
    // 開けている間（物を出している間）は trial::vault_tick が送る
    if matches!(st, "unlocking" | "ejecting") {
        return;
    }
    let on = st == "active" && !near.is_empty();
    // 消すのは 1 回だけ
    if !on && !shown.remove(&(d, p)) {
        return;
    }
    let mut item = None;
    if on {
        shown.insert((d, p));
        let ominous = state::get_i(&shared.blocks, rid, "ominous") == Some(1);
        let table = if ominous { "loot_tables/chests/trial_chambers/reward_ominous.json" } else { "loot_tables/chests/trial_chambers/reward.json" };
        let ctx = defs::LootCtx { killed_by_player: true, looting: 0, on_fire: false, color: 0, difficulty: 2, luck: 0 };
        item = tables().roll(table, &ctx, &shared.tables, rng).into_iter().next();
    }
    send(shared, sessions, out, p, if on { near } else { &[] }, item.as_ref());
}

/// 中に浮かぶ物とつながっている人を送る（item が無ければ空）
pub fn send(shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, p: P, near: &[ConnId], stack: Option<&Stack>) {
    let mut item = Compound::new();
    if let Some(s) = stack {
        item = crate::game::inventory::stack_to_nbt(s, 0, &shared.tables, &shared.blocks);
        item.0.retain(|(k, _)| k != "Slot");
    }
    if item.get("Name").is_none() {
        item.insert("Count", Value::Byte(0));
        item.insert("Damage", Value::Short(0));
        item.insert("Name", Value::String(String::new()));
        item.insert("WasPickedUp", Value::Byte(0));
    }
    let mut be = shared.world().and_then(|w| w.block_entity(p, &shared.blocks, shared.fallback_block)).unwrap_or_default();
    be.insert("id", Value::String("Vault".into()));
    be.insert("connected_particle_range", Value::Float(4.5));
    let ids: Vec<Value> = near.iter().filter_map(|i| sessions.get(i)).map(|s| Value::Long(s.runtime_id as i64)).collect();
    be.insert("connected_players", Value::List(4, ids));
    be.insert("display_item", Value::Compound(item));
    be.insert("x", Value::Int(p[0]));
    be.insert("y", Value::Int(p[1]));
    be.insert("z", Value::Int(p[2]));
    // 見た目だけ（ワールドには書かない）
    out.broadcast(sessions, &crate::game::blocks::block_actor_data(p, &be), None);
}
