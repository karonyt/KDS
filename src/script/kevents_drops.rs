//! karo だけのイベント: プレイヤーが壊したブロックのドロップ（karo.beforeEvents.blockDrops・karo.afterEvents.blockDrops）。
//! 番号は kevents.rs の kev!（DROPS_B・DROPS）、JS は js/api/99-karo.js、一覧は docs/karo-events.md。
//!
//! - 出すのはサバイバルでプレイヤーが壊したとき（game/players.rs の Event::Break）だけ。そのブロック自身のドロップ
//!   （道具・幸運・シルクタッチを当てた後）と経験値だけを渡す。チェストなどの中身・上に乗っていた物（blocks::broken）は入れない。
//! - before: `drops`（ItemStack の配列）と `experience` を書き換えられる。cancel で物も経験値も出さない。
//! - 爆発・ピストン・コマンド（setblock destroy・loot）・ドリルの範囲掘りでは出ない（`entitySpawn` と違い、壊した物だけ）。
//! - 購読が無ければ何も作らない（費用 0）。

use super::events::{bdesc, idesc, pdesc};
use super::kevents::{self, K};
use crate::game::items::Stack;
use crate::game::session::{Session, Shared};
use serde_json::{json, Value as J};

/// 1 回で返せる物の数の上限（書き換えの誤りで物を大量に出さない）
const MAX_STACKS: usize = 64;

pub fn wanted() -> bool {
    kevents::wants_any(&[K::DROPS_B, K::DROPS])
}

/// 壊したブロックのドロップ。取り消されたら false（物も経験値も出さない）
pub fn block_drops(s: &Session, shared: &Shared, pos: [i32; 3], old: u32, held: Option<&Stack>, drops: &mut Vec<Stack>, xp: &mut i32) -> bool {
    if !wanted() {
        return true;
    }
    let mut j = json!({
        "player": pdesc(s),
        "block": bdesc(shared, s.dim, pos, old),
        "item": idesc(shared, held),
        "drops": drops.iter().map(|d| idesc(shared, Some(d))).collect::<Vec<J>>(),
        "xp": *xp,
    });
    if kevents::wants(K::DROPS_B) {
        let r = kevents::before(K::DROPS_B, j.clone());
        if kevents::cancelled(&r) {
            drops.clear();
            *xp = 0;
            return false;
        }
        if let Some(r) = r {
            if let Some(v) = r.get("drops").and_then(|v| v.as_array()) {
                if *v != *j["drops"].as_array().unwrap_or(&vec![]) {
                    let mut out = vec![];
                    for d in v.iter().take(MAX_STACKS) {
                        if d.is_null() {
                            continue;
                        }
                        if let Some(st) = crate::script::host::events::item_from(&shared.tables, d) {
                            if !st.is_empty() {
                                out.push(st);
                            }
                        }
                    }
                    *drops = out;
                    j["drops"] = json!(drops.iter().map(|d| idesc(shared, Some(d))).collect::<Vec<J>>());
                }
            }
            if let Some(x) = r.get("xp").and_then(|x| x.as_i64()) {
                *xp = x.clamp(0, 1 << 20) as i32;
                j["xp"] = json!(*xp);
            }
        }
    }
    if kevents::wants(K::DROPS) {
        kevents::after(K::DROPS, j);
    }
    true
}
