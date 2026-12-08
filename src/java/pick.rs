//! Java の「選ぶ」（真ん中クリック）: PICK_ITEM_FROM_BLOCK・PICK_ITEM_FROM_ENTITY を統合版と同じ処理（src/game/pick.rs）へ回す。
//! 持ち替えの結果は sync_inventory が送る（持ち物の差分 CONTAINER_SET_SLOT・SET_HELD_SLOT）。
//!
//! 26.3 の jar: FROM_BLOCK は位置・includeData（bool）、FROM_ENTITY は entity id（varint）・includeData（bool）。
//! 額縁は Java では見た目だけのエンティティ（frames.rs）なので、その位置のブロックを選ぶ。絵画・モブの entity id は統合版の rid。

use super::codec::R;
use super::frames::Frames;
use crate::game::session::{Event, Session};
use std::io;

/// FROM_BLOCK（entity = false）・FROM_ENTITY（entity = true）を読んで出来事にする
pub(super) fn handle(frames: &Frames, s: &mut Session, entity: bool, r: &mut R) -> io::Result<()> {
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
    s.events.push(Event::PickEntity(rid_of(eid), data));
    Ok(())
}

/// Java の entity id → 統合版の rid（頭上の文字 0x3…・物の見た目 0x2… は本体へ戻す。ents.rs の label_id・visual_id）
fn rid_of(eid: i32) -> u64 {
    match (eid as u32) >> 28 {
        2 | 3 => (eid as u32 & 0x0fff_ffff) as u64,
        _ => eid as u32 as u64,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn rid() {
        assert_eq!(super::rid_of(1234), 1234);
        assert_eq!(super::rid_of(0x2000_0000 | 77), 77);
        assert_eq!(super::rid_of(0x3000_0000 | 77), 77);
    }
}
