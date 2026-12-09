//! ジュークボックス: レコードを入れると鳴り（LevelSoundEvent record.<名前>）、もう一度使うとレコードが上に飛び出して止まる。
//! 壊すとレコードも落ちる。ブロックエンティティは BDS と同じ形（id Jukebox・RecordItem）。比較器の強さは redstone/engine.rs の disc_signal。
//!
//! BDS では撮れていない（gt-join の右クリックが BDS に通らない）。入れる・出す・音は dragonfly の jukebox.go
//! （入れる前と出すときに record.null、入れたら record.<名前>）、「再生中」の表示は Text の jukebox_popup（record.nowPlaying）。
//! ホッパーからの出し入れはまだ無い。
use super::*;

/// レコードか（minecraft:music_disc_13 → "13"）
fn disc_of(name: &str) -> Option<&str> {
    name.strip_prefix("minecraft:music_disc_")
}

fn jukebox_be(c: &Ctx, p: [i32; 3]) -> Compound {
    let s = c.shared;
    let mut be = c.w.block_entity(p, &s.blocks, s.fallback_block).unwrap_or_default();
    if be.str("id") != Some("Jukebox") {
        be = Compound::new();
        be.insert("id", Value::String("Jukebox".into()));
    }
    be
}

fn record_of(be: &Compound, shared: &Shared) -> Option<Stack> {
    be.compound("RecordItem").and_then(|i| inv::stack_from_nbt(i, &shared.tables)).map(|(_, s)| s).filter(|s| !s.is_empty())
}

fn write(c: &Ctx, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, p: [i32; 3], be: Compound) {
    let s = c.shared;
    c.w.set_block_entity(p, Some(be.clone()), &s.blocks, s.fallback_block);
    out.broadcast(sessions, &block_actor_data(p, &with_pos(&be, p)), None);
}

/// 「再生中: 〜」（Text の jukebox_popup = 4。中身は翻訳キーと引数）
fn now_playing(disc: &str) -> Vec<u8> {
    crate::proto::packets::packet(crate::proto::packets::id::TEXT, |w| {
        w.bool(true).u8(2).u8(4).string("record.nowPlaying");
        w.varu32(1).string(&format!("%item.record_{disc}.desc"));
        w.string("").string("").bool(false);
    })
}

/// 右クリック。レコードが入っていれば出して止め、無ければ持っているレコードを入れて鳴らす。
/// ジュークボックスでない・空でレコードを持っていないなら false（ふつうに置く）
#[allow(clippy::too_many_arguments)]
pub(super) fn use_on(c: &Ctx, sessions: &mut HashMap<ConnId, Session>, id: ConnId, p: [i32; 3], rid: u32, held: Option<&Stack>, slot: Option<u8>, out: &mut Outbox, ents: &mut Entities) -> bool {
    let shared = c.shared;
    if debug() {
        eprintln!("ジュークボックス?: {:?} {} 手 {:?}", p, c.name(rid), held.map(|h| shared.tables.name(h.id).to_string()));
    }
    if c.name(rid) != "jukebox" {
        return false;
    }
    let mut be = jukebox_be(c, p);
    if let Some(rec) = record_of(&be, shared) {
        if !crate::game::players::may_edit(&sessions[&id], shared, p) {
            return true;
        }
        be.0.retain(|(k, _)| k != "RecordItem");
        write(c, sessions, out, p, be);
        ents.spawn_item(shared, sessions, out, rec, [p[0] as f32 + 0.5, p[1] as f32 + 1.2, p[2] as f32 + 0.5], [0.0, 0.2, 0.0], 10);
        out.broadcast(sessions, &sound("record.null", p, -1), None);
        return true;
    }
    let Some(h) = held.filter(|h| !h.is_empty() && disc_of(shared.tables.name(h.id)).is_some()) else { return false };
    if !crate::game::players::may_edit(&sessions[&id], shared, p) {
        return true;
    }
    let disc = disc_of(shared.tables.name(h.id)).unwrap_or("13").to_string();
    let mut one = h.clone();
    one.count = 1;
    let mut nbt = inv::stack_to_nbt(&one, 0, &shared.tables, &shared.blocks);
    nbt.0.retain(|(k, _)| k != "Slot");
    be.insert("RecordItem", Value::Compound(nbt));
    write(c, sessions, out, p, be);
    out.broadcast(sessions, &sound("record.null", p, -1), None);
    out.broadcast(sessions, &sound(&format!("record.{disc}"), p, -1), None);
    out.push(id, now_playing(&disc));
    if let Some(slot) = slot {
        let me = sessions.get_mut(&id).unwrap();
        if me.game_mode != 1 {
            let next = me.inv.main[slot as usize].clone().and_then(|mut x| {
                x.count = x.count.saturating_sub(1);
                (x.count > 0).then_some(x)
            });
            me.inv.set(Inv::Main, slot as usize, next);
        }
        let sl = me.inv.main[slot as usize].clone();
        out.push(id, inv::inventory_slot(0, slot as u32, &sl, &shared.tables));
        let eq = inv::mob_equipment(me.runtime_id, &me.inv.held().cloned(), me.inv.held_slot, 0, &shared.tables);
        out.broadcast(sessions, &eq, Some(id));
    }
    true
}

/// 壊れた: レコードを落として止める
pub(super) fn broken(s: &Shared, sessions: &mut HashMap<ConnId, Session>, be: &Compound, p: [i32; 3], out: &mut Outbox, ents: &mut Entities, rng: &mut Rng) {
    if let Some(rec) = record_of(be, s) {
        let v = [(rng.f32() - 0.5) * 0.2, 0.2, (rng.f32() - 0.5) * 0.2];
        ents.spawn_item(s, sessions, out, rec, [p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5], v, 10);
        out.broadcast(sessions, &sound("record.null", p, -1), None);
    }
}
