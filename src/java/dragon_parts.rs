//! C6: エンダードラゴンの部位。Java のクライアントはドラゴンを出すと、部位（頭・首・胴・尾 3・翼 2）を
//! ドラゴンの番号 + 1〜8 として自分で作り、殴る・触るはその番号で来る（サーバーは部位を知らない）。
//! 見えていない番号で、1〜8 前の番号がドラゴンなら、ドラゴンの番号に直す。
//! 統合版はドラゴンを 1 つのモブとして当たりを見る（部位ごとの倍率は付けない）。

use super::data::JavaData;
use super::ents::Tracked;
use super::fast::FastMap;
use std::sync::OnceLock;

fn dragon_type(data: &JavaData) -> Option<u32> {
    static T: OnceLock<Option<u32>> = OnceLock::new();
    *T.get_or_init(|| data.entities.iter().position(|e| e.name.trim_start_matches("minecraft:") == "ender_dragon").map(|i| i as u32))
}

pub(crate) fn owner(ents: &FastMap<u64, Tracked>, data: &JavaData, target: u64) -> u64 {
    if ents.contains_key(&target) {
        return target;
    }
    let Some(dt) = dragon_type(data) else { return target };
    for k in 1..=8u64 {
        if let Some(d) = target.checked_sub(k) {
            if ents.get(&d).is_some_and(|t| t.ty == dt) {
                return d;
            }
        }
    }
    target
}
