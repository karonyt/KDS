//! ブロックの minecraft:dynamic_properties（BlockDynamicPropertiesComponent）の見張り。
//!
//! 値そのものは store.rs に持ち主 `block:<次元>:<x>:<y>:<z>` で入れる（パックごと。JS は N.dp_get・dp_set を使う）。
//! BDS 1.26.70.3 で測った決まり（tools/use-cmp/blockdyp）: ブロックエンティティの中身なので、**違う種類のブロックになると消え**、
//! 同じ種類で置き直す（setType・setPermutation・/setblock）なら残る。いったん石にして戻すと消える。
//! そこで値を置いた位置と種類を覚えておき、世界の層（world/source.rs の note_recent）からその位置の変化を受け取って、
//! 次に読むときに「途中で違う種類になったか」を確かめる。
//! 起き直したときは store の持ち主 `block:…` と、その中の種類のキー（TYPE_KEY）から作り直す。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// 値を置いたときの種類を入れるキー（JS からは見えない・大きさにも数えない）
pub const TYPE_KEY: &str = "\u{0}karo:type";

type Pos = (i32, [i32; 3]);

/// 見張っている位置 → その後に置かれたブロックの番号（順に）
static WATCH: Mutex<Option<HashMap<Pos, Vec<u32>>>> = Mutex::new(None);
static ACTIVE: AtomicBool = AtomicBool::new(false);

/// 世界の層から: その位置のブロックが変わった（見張っていなければ何もしない）
pub fn note(dim: i32, p: [i32; 3], new_rid: u32) {
    if !ACTIVE.load(Ordering::Relaxed) {
        return;
    }
    if let Some(m) = WATCH.lock().unwrap().as_mut() {
        if let Some(v) = m.get_mut(&(dim, p)) {
            if v.len() < 64 {
                v.push(new_rid);
            }
        }
    }
}

/// 見張りを始める（値を置いたとき）。前の変化は忘れる
pub fn watch(dim: i32, p: [i32; 3]) {
    let mut g = WATCH.lock().unwrap();
    g.get_or_insert_with(HashMap::new).insert((dim, p), vec![]);
    ACTIVE.store(true, Ordering::Relaxed);
}

/// 見張りをやめる（値が空になった・消えた）
pub fn unwatch(dim: i32, p: [i32; 3]) {
    let mut g = WATCH.lock().unwrap();
    if let Some(m) = g.as_mut() {
        m.remove(&(dim, p));
        if m.is_empty() {
            ACTIVE.store(false, Ordering::Relaxed);
        }
    }
}

/// 値を置いてから、その位置が一度でも `ty` 以外の種類になったか。name は番号 → 名前
pub fn changed_away(dim: i32, p: [i32; 3], ty: &str, name: impl Fn(u32) -> Option<String>) -> bool {
    let mut g = WATCH.lock().unwrap();
    let Some(v) = g.as_mut().and_then(|m| m.get_mut(&(dim, p))) else { return false };
    let away = v.iter().any(|&r| name(r).as_deref() != Some(ty));
    v.clear();
    away
}

/// 持ち主の名前 `block:<次元>:<x>:<y>:<z>` → 位置
pub fn parse_owner(owner: &str) -> Option<Pos> {
    let mut it = owner.strip_prefix("block:")?.split(':').map(|s| s.parse::<i32>().ok());
    Some((it.next()??, [it.next()??, it.next()??, it.next()??]))
}

/// 起きたとき: store にある持ち主 `block:…` を全部見張る
pub fn rebuild(owners: impl Iterator<Item = String>) {
    let mut n = 0;
    for o in owners {
        if let Some((d, p)) = parse_owner(&o) {
            watch(d, p);
            n += 1;
        }
    }
    if n > 0 {
        eprintln!("script: ブロックの動的プロパティ {n} か所を見張る");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn away_and_back() {
        watch(0, [1, 2, 3]);
        note(0, [1, 2, 3], 10);
        note(0, [1, 2, 3], 20);
        let name = |r: u32| Some(if r == 10 { "minecraft:stone".to_string() } else { "mc:box".to_string() });
        assert!(changed_away(0, [1, 2, 3], "mc:box", name));
        note(0, [1, 2, 3], 20);
        assert!(!changed_away(0, [1, 2, 3], "mc:box", name));
        assert_eq!(parse_owner("block:-1:5:-64:7"), Some((-1, [5, -64, 7])));
        unwatch(0, [1, 2, 3]);
    }
}
