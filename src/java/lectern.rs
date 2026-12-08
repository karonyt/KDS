//! Java の人の書見台の窓（26.3 の MenuType lectern = 17・LecternMenu）。
//!
//! ゲーム側（src/game/blocks/lectern.rs）が開いた書見台（Session.container の種類 25）を Java の窓にする:
//! - 場所 0 = 載っている本（書いた中身は comp.rs が writable_book_content・written_book_content にする）
//! - property 0 = 開いているページ（変わったら送り直す）
//! - ボタン（CONTAINER_BUTTON_CLICK）: 1 前・2 次・3 本を取る・100 + n で n ページへ。
//!   めくるのは統合版の LecternUpdate と同じ出来事（BlockEv::LecternPage）にして、赤石・比較器・ほかの人への表示もそちらで行う。
use crate::game::blocks::BlockEv;
use crate::game::items::Stack;
use crate::game::session::{Event, Session, Shared};

/// 統合版の入れ物の種類（ContainerTypeLectern）
pub(crate) const KIND: u8 = crate::game::blocks::lectern::CONTAINER_TYPE;
/// Java の MenuType の番号
pub(crate) const MENU: i32 = 17;

fn open_at(s: &Session) -> Option<[i32; 3]> {
    s.container.filter(|c| c.ty == KIND).map(|c| c.pos)
}

/// 開いている書見台の本・ページ・ページ数
pub(crate) fn book(s: &Session, shared: &Shared) -> Option<(Stack, i32, i32)> {
    crate::game::blocks::lectern::book_at(shared, open_at(s)?)
}

/// 窓のボタン
pub(crate) fn button(s: &mut Session, shared: &Shared, button: i32) {
    let Some(p) = open_at(s) else { return };
    let Some((_, page, total)) = book(s, shared) else { return };
    let last = (total - 1).max(0);
    let to = match button {
        1 => page - 1,
        2 => page + 1,
        3 => {
            s.events.push(Event::Block(BlockEv::LecternTake(p)));
            return;
        }
        b if b >= 100 => b - 100,
        _ => return,
    };
    if to < 0 || to > last || to == page || to > u8::MAX as i32 {
        return;
    }
    s.events.push(Event::Block(BlockEv::LecternPage(p, to as u8)));
}
