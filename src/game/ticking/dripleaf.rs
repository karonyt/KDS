//! 大きなドリップリーフの傾き（葉 = big_dripleaf_head 1 の big_dripleaf。big_dripleaf_tilt: none → unstable → partial_tilt → full_tilt → none）。
//! minecraft.wiki「Big Dripleaf」・Java の BigDripleafBlock から:
//! - 何かが葉の上に立つ（none のとき）と unstable になり、10 tick あとに partial_tilt、さらに 10 tick あとに full_tilt、
//!   100 tick あとに none へ戻る。信号を受けている葉は傾き始めない（傾いていれば信号で戻る。redstone/engine.rs の K::Dripleaf）。
//! - full_tilt は当たり判定が無い（人は落ちる）。partial_tilt は上面が 0.8125 に下がる。判定の表は dragonfly.json（BDS から）で、
//!   クライアントも状態から同じ形を描くので、ここは状態を変えて全員へ送るだけ。
//! - 飛び道具が葉に直接当たると、すぐ full_tilt（100 tick で戻る）。信号を受けていても効く。
//! - 音: partial_tilt・full_tilt になるとき tilt_down.big_dripleaf、none へ戻るとき tilt_up.big_dripleaf（Java: playTiltSound。unstable は鳴らさない）。
//!
//! ※ BDS とは比べていない（unstable で鳴るか・飛び道具の音・モブの立ち判定の幅は推測）。

use super::kind::K;
use super::Tk;
use crate::game::blocks::state::{self, V};
use crate::game::session::State;
use std::sync::Mutex;

/// 飛び道具が当たった葉（次元, 位置）。次の tick で傾ける
static HITS: Mutex<Vec<(i32, [i32; 3])>> = Mutex::new(Vec::new());

/// 飛び道具が葉に当たった（mobs/arrows.rs・thrown.rs から）
pub fn projectile_hit(dim: i32, p: [i32; 3]) {
    if let Ok(mut v) = HITS.lock() {
        if v.len() < 1000 {
            v.push((dim, p));
        }
    }
}

/// この傾きになってから、次へ進むまでの tick（none は進まない）
pub fn delay_of(tilt: &str) -> Option<u64> {
    match tilt {
        "unstable" => Some(10),
        "partial_tilt" => Some(10),
        "full_tilt" => Some(100),
        _ => None,
    }
}

/// 予約 tick が来たときの次の傾きと、そのとき鳴らす音
pub fn advance(tilt: &str) -> Option<(&'static str, Option<&'static str>)> {
    match tilt {
        "unstable" => Some(("partial_tilt", Some("tilt_down.big_dripleaf"))),
        "partial_tilt" => Some(("full_tilt", Some("tilt_down.big_dripleaf"))),
        "full_tilt" => Some(("none", Some("tilt_up.big_dripleaf"))),
        _ => None,
    }
}

fn tilt_of(tk: &Tk, rid: u32) -> Option<&'static str> {
    state::get_s(&tk.sh.blocks, rid, "big_dripleaf_tilt").and_then(|t| ["none", "unstable", "partial_tilt", "full_tilt"].into_iter().find(|x| *x == t))
}

fn set_tilt(tk: &mut Tk, p: [i32; 3], rid: u32, to: &'static str, sound: Option<&str>) {
    let next = state::set(&tk.sh.blocks, rid, &[("big_dripleaf_tilt", V::S(to))]);
    if next == rid || !tk.set(p, next) {
        return;
    }
    if let Some(d) = delay_of(to) {
        tk.schedule(p, next, d);
    }
    if let Some(s) = sound {
        tk.sound(s, p);
    }
}

/// 傾けてよい葉（none）なら unstable にして 10 tick 後に予約する
fn step_on(tk: &mut Tk, p: [i32; 3]) {
    let rid = tk.get(p);
    if !matches!(tk.info(rid).k, K::Dripleaf) || tilt_of(tk, rid) != Some("none") {
        return;
    }
    if crate::game::redstone::consumer_powered(tk.w.dim, p) {
        return;
    }
    set_tilt(tk, p, rid, "unstable", None);
}

/// 毎 tick: 立っている人・モブを見る。飛び道具が当たった葉を傾ける
pub fn walkers(tk: &mut Tk) {
    let d = crate::game::dim::current();
    let hits: Vec<[i32; 3]> = HITS
        .lock()
        .map(|mut v| {
            let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut *v).into_iter().partition(|x| x.0 == d);
            *v = rest;
            mine.into_iter().map(|x| x.1).collect()
        })
        .unwrap_or_default();
    for p in hits {
        let rid = tk.get(p);
        if matches!(tk.info(rid).k, K::Dripleaf) && tilt_of(tk, rid).is_some_and(|t| t != "full_tilt") {
            set_tilt(tk, p, rid, "full_tilt", Some("tilt_down.big_dripleaf"));
        }
    }
    // (足もとの座標, 幅の半分)。地面に立っている物
    let mut feet: Vec<([f32; 3], f32)> = vec![];
    for s in tk.sessions.values() {
        if s.state != State::InGame || s.dim != d || s.dead || s.game_mode == 6 || s.body.riding.is_some() {
            continue;
        }
        if crate::game::anticheat::movement::on_ground(s) {
            feet.push(([s.position[0], s.position[1] - 1.62, s.position[2]], 0.3));
        }
    }
    for m in tk.ents.mobs.list.values() {
        if m.dim == d && m.on_ground {
            feet.push((m.pos, 0.0));
        }
    }
    let mut seen: Vec<[i32; 3]> = vec![];
    for (f, r) in feet {
        let y = (f[1] - 0.0001).floor() as i32;
        // 葉の上面（0.6875）より低い足は、葉の横を通っているだけ
        if f[1] - (y as f32) < 0.6875 - 1.0e-5 {
            continue;
        }
        for x in [(f[0] - r).floor() as i32, (f[0] + r).floor() as i32] {
            for z in [(f[2] - r).floor() as i32, (f[2] + r).floor() as i32] {
                let p = [x, y, z];
                if !seen.contains(&p) {
                    seen.push(p);
                    step_on(tk, p);
                }
            }
        }
    }
}

/// 予約 tick: 傾きを 1 つ進める（信号を受けていれば戻す）
pub fn scheduled(tk: &mut Tk, p: [i32; 3], rid: u32) {
    let Some(t) = tilt_of(tk, rid) else { return };
    if crate::game::redstone::consumer_powered(tk.w.dim, p) && t != "full_tilt" {
        set_tilt(tk, p, rid, "none", Some("tilt_up.big_dripleaf"));
        return;
    }
    if let Some((to, sound)) = advance(t) {
        set_tilt(tk, p, rid, to, sound);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// none → unstable（踏む）→ partial_tilt（10 tick）→ full_tilt（10 tick）→ none（100 tick）
    #[test]
    fn tilt_cycle() {
        assert_eq!(delay_of("none"), None);
        assert_eq!(delay_of("unstable"), Some(10));
        assert_eq!(delay_of("partial_tilt"), Some(10));
        assert_eq!(delay_of("full_tilt"), Some(100));
        assert_eq!(advance("unstable"), Some(("partial_tilt", Some("tilt_down.big_dripleaf"))));
        assert_eq!(advance("partial_tilt"), Some(("full_tilt", Some("tilt_down.big_dripleaf"))));
        assert_eq!(advance("full_tilt"), Some(("none", Some("tilt_up.big_dripleaf"))));
        assert_eq!(advance("none"), None);
        // 全部たどると 10 + 10 + 100 tick で元に戻る
        let (mut t, mut total) = ("unstable", 0);
        while let Some((n, _)) = advance(t) {
            total += delay_of(t).unwrap();
            t = n;
        }
        assert_eq!((t, total), ("none", 120));
    }

    fn big(head: bool, tilt: &str) -> u32 {
        let b = crate::data::Blocks::load();
        state::of(&b, "minecraft:big_dripleaf", &[("big_dripleaf_head", V::B(head)), ("big_dripleaf_tilt", V::S(tilt)), ("minecraft:cardinal_direction", V::S("north"))]).unwrap()
    }

    /// 傾きごとの当たり判定（BDS の表 dragonfly.json）: none・unstable は上面 0.9375、partial_tilt は 0.8125、full_tilt は無し（落ちる）。茎は無し
    #[test]
    fn collision_per_tilt() {
        let t = crate::game::items::Tables::load(&crate::data::vanilla_items());
        let top = |h: u32| t.boxes(h, 0).iter().map(|b| b[4]).fold(0.0f32, f32::max);
        assert_eq!(top(big(true, "none")), 0.9375);
        assert_eq!(top(big(true, "unstable")), 0.9375);
        assert_eq!(top(big(true, "partial_tilt")), 0.8125);
        assert!(t.boxes(big(true, "full_tilt"), 0).is_empty());
        assert!(t.boxes(big(false, "none"), 0).is_empty());
    }

    /// 大きなドリップリーフは茎・葉のどちらも自分を落とす。小さなドリップリーフはハサミだけ（素手・つるはしは何も落とさない）
    #[test]
    fn drops() {
        let t = crate::game::items::Tables::load(&crate::data::vanilla_items());
        let mut rng = crate::game::items::Rng::seeded(3);
        for head in [true, false] {
            let d = t.drops_for(big(head, "none"), None, &mut rng).0;
            assert_eq!(d.len(), 1, "head={head}");
            assert_eq!(t.name(d[0].id), "minecraft:big_dripleaf");
        }
        let b = crate::data::Blocks::load();
        let small = |upper: bool| state::of(&b, "minecraft:small_dripleaf_block", &[("upper_block_bit", V::B(upper)), ("minecraft:cardinal_direction", V::S("south"))]).unwrap();
        let shears = t.by_name("minecraft:shears").map(|i| crate::game::items::Stack { id: i.id, meta: 0, count: 1, block_rid: 0, nbt: None, stack_id: 0 });
        let lower = t.drops_for(small(false), shears.as_ref(), &mut rng).0;
        assert_eq!(lower.len(), 1);
        assert_eq!(t.name(lower[0].id), "minecraft:small_dripleaf_block");
        // 上半分をハサミで壊しても 1 つ（下半分は落とさずに消えるので、合わせて 1 つ。12/22）
        assert_eq!(t.drops_for(small(true), shears.as_ref(), &mut rng).0.len(), 1);
        assert!(t.drops_for(small(false), None, &mut rng).0.is_empty());
    }

    /// 大きなドリップリーフの地面（ペールの苔は不可）
    #[test]
    fn base_blocks() {
        use crate::game::blocks::place::big_dripleaf_base;
        for n in ["clay", "dirt", "moss_block", "grass_block", "podzol", "farmland"] {
            assert!(big_dripleaf_base(n), "{n}");
        }
        for n in ["stone", "pale_moss_block", "sand", "big_dripleaf"] {
            assert!(!big_dripleaf_base(n), "{n}");
        }
    }
}
