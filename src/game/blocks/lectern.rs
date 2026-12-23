//! 書見台: 本と羽ペン・記入済みの本を置く、開く（ContainerOpen 25）、LecternUpdate でめくる、
//! 叩いて本を落とす、めくると赤石の信号（2 tick）、比較器はページの位置、壊すと本も落ちる。
//! ブロックエンティティは BDS と同じ形（id Lectern・hasBook・page・totalPages・book）でワールドに書く。
//!
//! BDS では撮れていない（gt-join の右クリックが BDS に通らない。12/7）。置く・叩く・めくるは dragonfly の lectern.go、
//! 信号の長さ（2 tick）と比較器の強さは Java の LecternBlock に合わせた。
use super::*;

/// ContainerOpen の種類（ContainerTypeLectern）
pub const CONTAINER_TYPE: u8 = 25;
/// めくったときの信号の長さ（ゲーム tick）
const PULSE: u64 = 2;

pub fn is_book(name: &str) -> bool {
    matches!(name, "minecraft:writable_book" | "minecraft:written_book")
}

/// その位置の書見台のブロックエンティティ（無ければ空の書見台）
fn lectern_be(c: &Ctx, p: [i32; 3]) -> Compound {
    let s = c.shared;
    let mut be = c.w.block_entity(p, &s.blocks, s.fallback_block).unwrap_or_default();
    if be.str("id") != Some("Lectern") {
        be = Compound::new();
        be.insert("id", Value::String("Lectern".into()));
        be.insert("hasBook", Value::Byte(0));
        be.insert("page", Value::Int(0));
    }
    be
}

fn book_of(be: &Compound, shared: &Shared) -> Option<Stack> {
    if be.get("hasBook").is_some_and(|v| matches!(v, Value::Byte(0))) {
        return None;
    }
    be.compound("book").and_then(|i| inv::stack_from_nbt(i, &shared.tables)).map(|(_, s)| s).filter(|s| !s.is_empty())
}

/// 本のページ数（tag の pages）
pub fn pages_of(st: &Stack) -> i32 {
    match st.nbt.as_ref().and_then(|t| t.get("pages")) {
        Some(Value::List(_, l)) => l.len() as i32,
        _ => 0,
    }
}

fn write(c: &Ctx, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, p: [i32; 3], be: Compound) {
    let s = c.shared;
    c.w.set_block_entity(p, Some(be.clone()), &s.blocks, s.fallback_block);
    out.broadcast(sessions, &block_actor_data(p, &with_pos(&be, p)), None);
}

/// 本を外した書見台
fn emptied(mut be: Compound) -> Compound {
    be.0.retain(|(k, _)| k != "book" && k != "totalPages");
    be.insert("hasBook", Value::Byte(0));
    be.insert("page", Value::Int(0));
    be
}

/// 右クリック。本が無ければ持っている本を置き、本があれば開く。書見台でない・本でない物なら false（ふつうに置く）
#[allow(clippy::too_many_arguments)]
pub(super) fn use_on(c: &Ctx, bw: &mut BlockWorld, sessions: &mut HashMap<ConnId, Session>, id: ConnId, p: [i32; 3], rid: u32, held: Option<&Stack>, slot: Option<u8>, out: &mut Outbox) -> bool {
    let shared = c.shared;
    if c.name(rid) != "lectern" {
        return false;
    }
    let mut be = lectern_be(c, p);
    if book_of(&be, shared).is_some() {
        if !ready_screen(c, bw, sessions, id, out) {
            return true;
        }
        let w = bw.window();
        let me = sessions.get_mut(&id).unwrap();
        me.container = Some(OpenRef { pos: p, window: w, ty: CONTAINER_TYPE });
        out.push(id, pk::container_open(w, CONTAINER_TYPE, p, -1));
        return true;
    }
    let Some(h) = held.filter(|h| !h.is_empty() && is_book(shared.tables.name(h.id))) else { return false };
    if !crate::game::players::may_edit(&sessions[&id], shared, p) {
        return true;
    }
    let mut one = h.clone();
    one.count = 1;
    let mut nbt = inv::stack_to_nbt(&one, 0, &shared.tables, &shared.blocks);
    nbt.0.retain(|(k, _)| k != "Slot");
    be.insert("hasBook", Value::Byte(1));
    be.insert("book", Value::Compound(nbt));
    be.insert("page", Value::Int(0));
    be.insert("totalPages", Value::Int(pages_of(&one)));
    write(c, sessions, out, p, be);
    // 位置はブロックの角（BDS 1.26.70.3）
    out.broadcast(sessions, &sound_at("item.book.put", [p[0] as f32, p[1] as f32, p[2] as f32], 0), None);
    if let Some(slot) = slot {
        let me = sessions.get_mut(&id).unwrap();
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
    if debug() {
        eprintln!("書見台: {:?} に {} を置いた", p, shared.tables.name(h.id));
    }
    true
}

/// 本の載った書見台か（叩いたときに落とす相手か）
pub fn has_book_at(shared: &Shared, p: [i32; 3]) -> bool {
    let Some(c) = Ctx::new(shared) else { return false };
    c.name(c.get(p)) == "lectern" && book_of(&lectern_be(&c, p), shared).is_some()
}

/// LecternUpdate: ページをめくる。変わったら赤石の信号を出す
pub(super) fn turn(c: &Ctx, bw: &mut BlockWorld, sessions: &HashMap<ConnId, Session>, id: ConnId, p: [i32; 3], page: u8, out: &mut Outbox) {
    let shared = c.shared;
    let rid = c.get(p);
    let Some(me) = sessions.get(&id) else { return };
    if c.name(rid) != "lectern" || !may_interact(me, p) {
        return;
    }
    let mut be = lectern_be(c, p);
    let Some(book) = book_of(&be, shared) else { return };
    let total = pages_of(&book);
    let page = page as i32;
    if page < 0 || (total > 0 && page >= total) || be.int("page").unwrap_or(0) == page as i64 {
        return;
    }
    be.insert("page", Value::Int(page));
    write(c, sessions, out, p, be);
    pulse(c, bw, sessions, out, p, rid, me.tick);
}

fn pulse(c: &Ctx, bw: &mut BlockWorld, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, p: [i32; 3], rid: u32, now: u64) {
    let r = state::set(&c.shared.blocks, rid, &[("powered_bit", V::B(true))]);
    if r != rid {
        put(c, sessions, out, p, r);
    }
    bw.buttons.entry(now + PULSE).or_default().push(p);
}

/// 予約した時刻に信号を切る（ボタンを戻す予約と同じ並び。mod.rs の tick）
pub(super) fn unpower(c: &Ctx, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, p: [i32; 3], rid: u32) {
    if state::get_b(&c.shared.blocks, rid, "powered_bit") {
        put(c, sessions, out, p, state::set(&c.shared.blocks, rid, &[("powered_bit", V::B(false))]));
    }
}

/// 開いている人の窓を閉じる（本が無くなった・壊れた）
fn close_viewers(c: &Ctx, bw: &mut BlockWorld, sessions: &mut HashMap<ConnId, Session>, p: [i32; 3], out: &mut Outbox) {
    let ids: Vec<ConnId> = sessions.iter().filter(|(_, s)| s.container.is_some_and(|o| o.pos == p && o.ty == CONTAINER_TYPE)).map(|(k, _)| *k).collect();
    for v in ids {
        close_container(c, bw, sessions, v, out, true);
    }
}

/// 載っている本と、開いているページ・ページ数（Java の書見台の窓。src/java/lectern.rs）
pub fn book_at(shared: &Shared, p: [i32; 3]) -> Option<(Stack, i32, i32)> {
    let c = Ctx::new(shared)?;
    if c.name(c.get(p)) != "lectern" {
        return None;
    }
    let be = lectern_be(&c, p);
    let b = book_of(&be, shared)?;
    let total = pages_of(&b);
    Some((b, be.int("page").unwrap_or(0) as i32, total))
}

/// 本を取る（Java の書見台の「本を取る」）: 持ち物へ入れ、入らなければ足元へ落とす
pub(super) fn take(c: &Ctx, bw: &mut BlockWorld, sessions: &mut HashMap<ConnId, Session>, id: ConnId, p: [i32; 3], out: &mut Outbox, ents: &mut Entities) {
    let shared = c.shared;
    let Some(me) = sessions.get(&id) else { return };
    if c.name(c.get(p)) != "lectern" || !may_interact(me, p) || !crate::game::players::may_edit(me, shared, p) {
        return;
    }
    let be = lectern_be(c, p);
    let Some(book) = book_of(&be, shared) else { return };
    write(c, sessions, out, p, emptied(be));
    close_viewers(c, bw, sessions, p, out);
    let me = sessions.get_mut(&id).unwrap();
    let (left, changed) = me.inv.add(book, &shared.tables);
    for i in changed {
        out.push(id, inv::inventory_slot(0, i as u32, &me.inv.main[i], &shared.tables));
    }
    if let Some(left) = left {
        let pos = me.position;
        ents.spawn_item(shared, sessions, out, left, [pos[0], pos[1] - 1.0, pos[2]], [0.0, 0.1, 0.0], 40);
    }
}

/// 叩いた: 本を上に落とす。落としたら true
pub fn punch(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, p: [i32; 3], out: &mut Outbox, ents: &mut Entities) -> bool {
    let Some(c) = Ctx::new(shared) else { return false };
    if c.name(c.get(p)) != "lectern" {
        return false;
    }
    let Some(me) = sessions.get(&id) else { return false };
    if !may_interact(me, p) || !crate::game::players::may_edit(me, shared, p) {
        return false;
    }
    let be = lectern_be(&c, p);
    let Some(book) = book_of(&be, shared) else { return false };
    ents.spawn_item(shared, sessions, out, book, [p[0] as f32 + 0.5, p[1] as f32 + 1.0, p[2] as f32 + 0.5], [0.0, 0.1, 0.0], 10);
    write(&c, sessions, out, p, emptied(be));
    if let Ok(mut bw) = shared.bw().lock() {
        close_viewers(&c, &mut bw, sessions, p, out);
    }
    out.broadcast(sessions, &sound("attack", p, 0), None);
    if debug() {
        eprintln!("書見台: {:?} の本を落とした", p);
    }
    true
}

/// 壊れた書見台の本（after_remove から）
#[allow(clippy::too_many_arguments)]
pub(super) fn broken(c: &Ctx, bw: &mut BlockWorld, sessions: &mut HashMap<ConnId, Session>, be: &Compound, p: [i32; 3], out: &mut Outbox, ents: &mut Entities, rng: &mut Rng) {
    let s = c.shared;
    close_viewers(c, bw, sessions, p, out);
    if let Some(book) = book_of(be, s) {
        let v = [(rng.f32() - 0.5) * 0.2, 0.2, (rng.f32() - 0.5) * 0.2];
        ents.spawn_item(s, sessions, out, book, [p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5], v, 10);
    }
}

/// 比較器の強さ（Java の LecternBlock.getAnalogOutputSignal: 本が無ければ 0、ページ 1 枚以下は 15）
pub fn signal(be: &Compound) -> u8 {
    if !matches!(be.get("hasBook"), Some(Value::Byte(b)) if *b != 0) {
        return 0;
    }
    let total = be.int("totalPages").unwrap_or(0) as i32;
    let page = be.int("page").unwrap_or(0) as i32;
    let f = if total > 1 { page as f32 / (total - 1) as f32 } else { 1.0 };
    ((f * 14.0).floor() as i32 + 1).clamp(1, 15) as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    fn be(has: bool, page: i32, total: i32) -> Compound {
        let mut c = Compound::new();
        c.insert("hasBook", Value::Byte(has as i8));
        c.insert("page", Value::Int(page));
        c.insert("totalPages", Value::Int(total));
        c
    }
    #[test]
    fn comparator_strength() {
        assert_eq!(signal(&be(false, 0, 3)), 0);
        assert_eq!(signal(&be(true, 0, 1)), 15);
        assert_eq!(signal(&be(true, 0, 3)), 1);
        assert_eq!(signal(&be(true, 1, 3)), 8);
        assert_eq!(signal(&be(true, 2, 3)), 15);
        assert_eq!(signal(&be(true, 0, 0)), 15);
    }
}
