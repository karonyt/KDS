//! 持ち物の検査: 不正な数（64 を超える・0 以下）・エンチャントの上限を超える物を直す。
//! 入ったとき・10 秒ごとに見る（物はサーバーが作るので、ふつうは入らない。BDS からの写しや古い保存のため）。
//! 持っていない物を使う・クリエイティブの物を生存で取り出す・クラフトの材料の偽装は session.rs / inventory.rs で断り、
//! ここの report_* で記録する。

use super::{cfg, flag};
use crate::game::inventory::Inv;
use crate::game::session::{Session, Shared};

/// 持ち物を見て、おかしな物を直す。直したら true（持ち物を送り直す）。
pub fn sanitize(s: &mut Session, shared: &Shared) -> bool {
    let c = cfg();
    if !c.inventory.on() {
        return false;
    }
    s.ac.inv_checked = s.tick;
    let mut fixes: Vec<String> = vec![];
    let t = &shared.tables;
    let mut fix = |st: &mut Option<crate::game::items::Stack>| -> bool {
        let Some(x) = st.as_mut() else { return false };
        let name = t.name(x.id).to_string();
        if x.count == 0 {
            fixes.push(format!("{name} 0 個"));
            *st = None;
            return true;
        }
        let mut changed = false;
        if x.count > 64 {
            fixes.push(format!("{name} {} 個 → 64", x.count));
            x.count = 64;
            changed = true;
        }
        let list = crate::game::enchant::list(x);
        if !list.is_empty() {
            let mut seen = std::collections::HashSet::new();
            let mut fixed: Vec<(i32, i32)> = vec![];
            let mut bad = false;
            for (id, lvl) in list {
                // /enchant のオーバーエンチャントを許すので、上限は NBT の i16 の範囲（定義の最大レベルは見ない）
                let max = if crate::game::enchant::def(id).is_some() { i16::MAX as i32 } else { 5 };
                if !seen.insert(id) {
                    bad = true;
                    continue;
                }
                if lvl < 1 || lvl > max {
                    fixes.push(format!("{name} エンチャント {id} Lv{lvl}（上限 {max}）"));
                    bad = true;
                    fixed.push((id, lvl.clamp(1, max)));
                } else {
                    fixed.push((id, lvl));
                }
            }
            if bad {
                crate::game::enchant::set_list(x, &fixed);
                changed = true;
            }
        }
        changed
    };
    let mut any = false;
    for slot in s.inv.main.iter_mut().chain(s.inv.armor.iter_mut()).chain(s.inv.offhand.iter_mut()) {
        any |= fix(slot);
    }
    if any {
        let list = fixes.join("・");
        flag(s, "不正な持ち物", format_args!("{list}"));
        if !c.inventory.enforce() {
            return false;
        }
        // 直した物で数を合わせ直す
        let main: Vec<_> = s.inv.main.clone();
        for (i, st) in main.into_iter().enumerate() {
            s.inv.set(Inv::Main, i, st);
        }
        return true;
    }
    false
}

/// クリエイティブの物を生存で取り出そうとした・生存で消そうとした
pub fn report_creative(s: &mut Session, what: &str) {
    let gm = s.game_mode;
    flag(s, "クリエイティブの物", format_args!("ゲームモード {gm} で {what}"));
}

/// 持っていない物を使う・置く
pub fn report_not_held(s: &mut Session, client: i16, server: Option<i16>) {
    flag(s, "持っていない物", format_args!("クライアント {client} / サーバー {server:?}"));
}

/// クラフト・取引の材料が合わない
pub fn report_craft(s: &mut Session, why: &str) {
    flag(s, "クラフトの偽装", format_args!("{why}"));
}

/// クラフトの材料の確かめを厳しくするか（inventory.rs）
pub fn strict_craft() -> bool {
    cfg().inventory.enforce()
}
