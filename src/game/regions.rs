//! 地域ごとの tick（12/12、PLAN.md「200 人・地域ごとの tick の設計」）。
//!
//! 散らばった 200 人（Earth の国々のように）では、1 本のスレッドが全員のまわりを順に進めると足りなくなる。
//! ワールドをリージョン（32×32 チャンク。KWF のリージョンファイルと同じ区切り）ごとの組に分け、組ごとに別のスレッドで進める。
//!
//! - `KARO_REGIONS=0`: 今までどおり 1 スレッド。`KARO_REGIONS=<n>`: n スレッドまで。無ければ CPU の数（2〜4）。
//! - スクリプト（ScriptAPI）を呼ぶ段は、スクリプトが動いているとき 1 スレッドのまま（before イベントをその場で呼ぶため）。
//!   今並べているのは、スクリプトを呼ばない読むだけの段（ランダム tick の抽選）だけ。

use std::sync::OnceLock;

/// 地域ごとに並べるスレッドの数（0・1 なら並べない）
pub fn threads() -> usize {
    static N: OnceLock<usize> = OnceLock::new();
    *N.get_or_init(|| match std::env::var("KARO_REGIONS") {
        Ok(v) => v.trim().parse().unwrap_or(0),
        Err(_) => std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).clamp(1, 4),
    })
}

/// スクリプトを呼ぶかもしれない段で使うスレッドの数（スクリプトが動いていれば 1）
pub fn threads_scripted() -> usize {
    if crate::script::active() { 1 } else { threads() }
}

/// リージョン（32×32 チャンク）の番号
pub fn region_of(c: (i32, i32)) -> (i32, i32) {
    (c.0 >> 5, c.1 >> 5)
}

/// チャンクをリージョンごとの組に分ける（組はリージョンの番号の順・組の中は元の順）。
/// 1 万チャンクを並べ直すと重いので、リージョンごとに振り分けてから組（数百）だけ並べる
pub fn group_chunks(chunks: &[(i32, i32)]) -> Vec<Vec<(i32, i32)>> {
    let mut by: crate::game::redstone::kind::Map<(i32, i32), Vec<(i32, i32)>> = Default::default();
    for &c in chunks {
        by.entry(region_of(c)).or_default().push(c);
    }
    let mut v: Vec<((i32, i32), Vec<(i32, i32)>)> = by.into_iter().collect();
    v.sort_unstable_by_key(|e| e.0);
    v.into_iter().map(|e| e.1).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_by_region_keep_order() {
        let cs = vec![(0, 0), (40, 0), (1, 0), (-1, 0), (33, 5)];
        let g = group_chunks(&cs);
        assert_eq!(g, vec![vec![(-1, 0)], vec![(0, 0), (1, 0)], vec![(40, 0), (33, 5)]]);
    }
}

/// 人のまわりのチャンク（半径 r の円）の集まりを、人がチャンクをまたいだ分だけ足し引きして持つ（12/12）。
/// 前は毎 tick、全員のまわりを集め直して並べ直していた（散らばった 200 人で 1 万チャンク・本体の約 5%。
/// 人は円を歩くだけでもしょっちゅうチャンクをまたぐので、「前と同じなら使い回す」では足りなかった）。
/// 円は dx² + dz² <= r² + extra（ticking は extra 0、レッドストーン・ホッパーは 1）。
#[derive(Default)]
pub struct NearIndex {
    r: i32,
    extra: i32,
    /// 人 → 今数えているチャンク
    at: crate::game::redstone::kind::Map<crate::nethernet::server::ConnId, (i32, i32)>,
    /// チャンク → 何人の円に入っているか（並んだまま）
    counts: std::collections::BTreeMap<(i32, i32), u32>,
    /// 前に並べた結果（変わったときだけ作り直す）
    list: Vec<(i32, i32)>,
    set: crate::game::redstone::kind::Set<(i32, i32)>,
    dirty: bool,
}

impl NearIndex {
    fn area(&mut self, c: (i32, i32), add: bool) {
        let r = self.r;
        for dx in -r..=r {
            for dz in -r..=r {
                if dx * dx + dz * dz > r * r + self.extra {
                    continue;
                }
                let k = (c.0 + dx, c.1 + dz);
                if add {
                    let n = self.counts.entry(k).or_insert(0);
                    *n += 1;
                    if *n == 1 {
                        self.set.insert(k);
                    }
                } else if let Some(n) = self.counts.get_mut(&k) {
                    *n -= 1;
                    if *n == 0 {
                        self.counts.remove(&k);
                        self.set.remove(&k);
                    }
                }
            }
        }
        self.dirty = true;
    }

    /// 今いる人（dim の InGame）に合わせる
    pub fn update(&mut self, sessions: &std::collections::HashMap<crate::nethernet::server::ConnId, crate::game::session::Session>, dim: i32, r: i32, extra: i32) {
        if r != self.r || extra != self.extra {
            *self = NearIndex { r, extra, dirty: true, ..Default::default() };
        }
        let mut now: crate::game::redstone::kind::Map<crate::nethernet::server::ConnId, (i32, i32)> = Default::default();
        now.reserve(sessions.len());
        for (&id, s) in sessions {
            if s.state != crate::game::session::State::InGame || s.dim != dim {
                continue;
            }
            now.insert(id, ((s.position[0].floor() as i32) >> 4, (s.position[2].floor() as i32) >> 4));
        }
        let gone: Vec<(crate::nethernet::server::ConnId, (i32, i32))> = self.at.iter().filter(|&(id, c)| now.get(id) != Some(c)).map(|(&id, &c)| (id, c)).collect();
        for (id, c) in gone {
            self.at.remove(&id);
            self.area(c, false);
        }
        for (id, c) in now {
            if let std::collections::hash_map::Entry::Vacant(e) = self.at.entry(id) {
                e.insert(c);
                self.area(c, true);
            }
        }
    }

    /// 並んだチャンクの一覧（update のあとに）
    pub fn sorted(&mut self) -> &Vec<(i32, i32)> {
        if self.dirty {
            self.list.clear();
            self.list.extend(self.counts.keys().copied());
            self.dirty = false;
        }
        &self.list
    }

    /// チャンクの集まり（update のあとに）
    pub fn set(&self) -> &crate::game::redstone::kind::Set<(i32, i32)> {
        &self.set
    }
}
