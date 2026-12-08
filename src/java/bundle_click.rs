//! I8: Java のバンドルの出し入れ（右クリック）。中身・重さは統合版と同じ bundle.rs の形（tag の storage_item_component_content）で持つ。
//! - 手にバンドル・場所に物 → 物をバンドルへ（入るだけ）。手にバンドル・場所が空 → 選んだ物（無ければ先頭）を場所へ。
//! - 手に物・場所にバンドル → 手の物をバンドルへ。手が空・場所にバンドル → 選んだ物を手へ。
//! - BUNDLE_ITEM_SELECTED（Java の中身の一覧の何番目か）を覚えておく。見せる中身の並びは comp_more.rs（場所の順）。

use crate::game::bundle;
use crate::game::items::{Stack, Tables};
use std::collections::HashMap;
use std::sync::Mutex;

static SEL: Mutex<Option<HashMap<[u8; 16], i32>>> = Mutex::new(None);

pub(crate) fn select(uuid: &[u8; 16], idx: i32) {
    let mut g = SEL.lock().unwrap_or_else(|e| e.into_inner());
    g.get_or_insert_with(HashMap::new).insert(*uuid, idx);
}

fn take_sel(uuid: &[u8; 16]) -> i32 {
    let mut g = SEL.lock().unwrap_or_else(|e| e.into_inner());
    g.get_or_insert_with(HashMap::new).remove(uuid).unwrap_or(-1)
}

/// 物をバンドルへ入れる。入った数
fn insert(t: &Tables, bag: &mut Stack, it: &mut Stack) -> u8 {
    if bundle::banned(it, t) || bag.count != 1 {
        return 0;
    }
    let mut v = bundle::contents(bag, t);
    let used = bundle::content_weight(&v, t);
    let mut one = it.clone();
    one.count = 1;
    let w1 = bundle::weight(&one, t).max(1);
    let room = bundle::MAX_WEIGHT.saturating_sub(used) / w1;
    let n = (it.count as u32).min(room) as u8;
    if n == 0 {
        return 0;
    }
    let max = t.max_count(it.id).max(1) as u8;
    let mut left = n;
    // 同じ物の所に重ね、残りは空きへ
    for x in v.iter_mut().flatten() {
        if left > 0 && x.same_kind(it) && x.count < max {
            let k = left.min(max - x.count);
            x.count += k;
            left -= k;
        }
    }
    while left > 0 {
        let Some(i) = v.iter().position(|x| x.is_none()) else { break };
        let k = left.min(max);
        let mut s = it.clone();
        s.count = k;
        s.stack_id = 0;
        v[i] = Some(s);
        left -= k;
    }
    let put = n - left;
    if put == 0 || bundle::check(&v, t).is_err() {
        return 0;
    }
    bundle::ensure_id(bag);
    bundle::set_contents(bag, &v, t);
    it.count -= put;
    put
}

/// 選んだ物（Java の一覧の番号。-1 なら先頭）を出す
fn remove(t: &Tables, bag: &mut Stack, sel: i32) -> Option<Stack> {
    if bag.count != 1 {
        return None;
    }
    let mut v = bundle::contents(bag, t);
    let filled: Vec<usize> = (0..v.len()).filter(|&i| v[i].is_some()).collect();
    let i = *filled.get(sel.max(0) as usize).or(filled.first())?;
    let out = v[i].take();
    bundle::set_contents(bag, &v, t);
    out
}

/// 右クリック（mode 0・button 1）をバンドルとして扱う。扱ったら (新しい手, 新しい場所)
pub(crate) fn right_click(t: &Tables, uuid: &[u8; 16], cursor: Option<&Stack>, here: Option<&Stack>) -> Option<(Option<Stack>, Option<Stack>)> {
    let isb = |s: Option<&Stack>| s.is_some_and(|s| bundle::is_bundle(t, s.id));
    if isb(cursor) {
        let mut bag = cursor?.clone();
        match here {
            Some(h) => {
                let mut h = h.clone();
                if insert(t, &mut bag, &mut h) == 0 {
                    return None;
                }
                Some((Some(bag), (h.count > 0).then_some(h)))
            }
            None => {
                let out = remove(t, &mut bag, take_sel(uuid))?;
                Some((Some(bag), Some(out)))
            }
        }
    } else if isb(here) {
        let mut bag = here?.clone();
        match cursor {
            Some(c) => {
                let mut c = c.clone();
                if insert(t, &mut bag, &mut c) == 0 {
                    return None;
                }
                Some(((c.count > 0).then_some(c), Some(bag)))
            }
            None => {
                let out = remove(t, &mut bag, take_sel(uuid))?;
                Some((Some(out), Some(bag)))
            }
        }
    } else {
        None
    }
}
