//! Java の「選ぶ」（真ん中クリック）: PICK_ITEM_FROM_BLOCK・PICK_ITEM_FROM_ENTITY を統合版と同じ処理（src/game/pick.rs）へ回す。
//! 持ち替えの結果は sync_inventory が送る（持ち物の差分 CONTAINER_SET_SLOT・SET_HELD_SLOT）。
//!
//! 26.3 の jar: FROM_BLOCK は位置・includeData（bool）、FROM_ENTITY は entity id（varint）・includeData（bool）。
//! 額縁は Java では見た目だけのエンティティ（frames.rs）なので、その位置のブロックを選ぶ。絵画・モブ・人は ents.rs の rid_of で本体の番号へ。

use super::codec::R;
use super::ents::Tracked;
use super::fast::FastMap;
use super::frames::Frames;
use crate::game::session::{Event, Session};
use std::io;

/// FROM_BLOCK（entity = false）・FROM_ENTITY（entity = true）を読んで出来事にする
pub(super) fn handle(frames: &Frames, ents: &FastMap<u64, Tracked>, s: &mut Session, entity: bool, r: &mut R) -> io::Result<()> {
    if s.dead {
        return Ok(());
    }
    if !entity {
        let pos = r.position()?;
        let data = r.bool().unwrap_or(false);
        s.events.push(Event::PickBlock(pos, data));
        return Ok(());
    }
    let eid = r.varint()?;
    let data = r.bool().unwrap_or(false);
    if let Some((pos, _)) = super::frames::hit(frames, eid) {
        s.events.push(Event::PickBlock(pos, data));
        return Ok(());
    }
    // 頭上の文字・物の見た目（display）はクライアントが選べない（当たり判定が無い）ので、本物の番号だけが来る
    s.events.push(Event::PickEntity(super::ents::rid_of(ents, eid), data));
    Ok(())
}
