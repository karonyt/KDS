//! karo だけのイベント（担当 F・地図 jfx）: 地図を写す（作業台・製図台）。番号は kevents.rs の kev! の F の節（MAP_COPY…）、
//! JS は js/api/99-karo.js の F の節、一覧は docs/karo-events.md。写せるかの決まり（設定・印・持ち主）は game/maps.rs の F の節。
//!
//! - before（mapCopy）は写せると決まった後に呼び、取消せば写さない。設定や印で写せないときも、blockedBy を付けて呼ぶ
//!   （スクリプトに試みを知らせる。cancel は意味が無い）。
//! - after（mapCopy）は写せたときだけ。
//! - 購読が無ければ何も作らない（費用 0）。Java の出来上がりの見本（試しに通す）では呼ばない。

use super::events::pdesc;
use super::kevents::{self, K};
use crate::game::session::{Session, Shared};
use serde_json::json;

/// 写す人の文脈（StationCtx.map_who。持ち主と比べる Player.id・イベントの人）
#[derive(Default, Clone)]
pub struct Who {
    /// スクリプトの Player.id（持ち主と比べる）
    pub id: Option<String>,
    /// イベントの人（購読があるときだけ）
    pub player: Option<serde_json::Value>,
    /// Java の見本を作るために試しに通している（イベントを出さない）
    pub preview: bool,
}

/// セッションから（session.rs の StationCtx を作る所・Java の見本）
pub fn who(s: &Session, shared: &Shared) -> Who {
    crate::game::maps::prime(shared);
    let id = super::st(|x| x.id_of.get(&s.runtime_id).cloned()).flatten();
    let player = kevents::wants_any(&[K::MAP_COPY_B, K::MAP_COPY]).then(|| pdesc(s));
    Who { id, player, preview: false }
}

/// 写してよいか（inventory.rs の作業台・製図台の写し）。止めるなら Err（理由）。block は "crafting_table" か "cartography_table"
pub fn copy_before(w: &Who, map: i64, block: &str, count: u8) -> Result<(), String> {
    let why = crate::game::maps::copy_block_reason(map, w.id.as_deref());
    if !w.preview && kevents::wants(K::MAP_COPY_B) {
        let ev = json!({ "player": w.player, "map": map, "block": block, "count": count, "blockedBy": why });
        let r = kevents::before(K::MAP_COPY_B, ev);
        if why.is_none() && kevents::cancelled(&r) {
            return Err(super::kevents_work::CANCELLED.into());
        }
    }
    match why {
        Some("server") => Err("地図を写せない（karo-map-copy=false）".into()),
        Some(_) => Err("写せない印のある地図".into()),
        None => Ok(()),
    }
}

/// 写せた（after）
pub fn copied(w: &Who, map: i64, block: &str, count: u8) {
    if w.preview || !kevents::wants(K::MAP_COPY) {
        return;
    }
    kevents::after(K::MAP_COPY, json!({ "player": w.player, "map": map, "block": block, "count": count }));
}
