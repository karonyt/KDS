//! トリップワイヤー（糸とフック。12/26 #1650。それまではフックの powered_bit を読むだけで、つながる・踏む処理が無かった）。
//!
//! BDS 1.26.70.3 を tick ごとに撮って決めた（par/bp/KaroTw1・KaroTw2）。計算は Java の TripWireBlock・TripWireHookBlock と同じ形:
//! - つながる: 向かい合うフックの間がぜんぶ糸で 1〜40 本。糸かフックを置いた時に計算する（人・/setblock・スクリプトとも）。
//! - 糸の変化は、南（+z）と西（−x）の端のフックからだけ計算する。だからそのフックが無いと、反対のフックは何も変わらない。
//! - 糸の変化で計算したフックは、10 tick 後にもう 1 度計算する（切れた線はここで外れる）。
//! - 踏む: 体の箱が、糸のマスの下から 0.15625 までにかかった tick に入る。離れたかは 10 tick ごとに見る。経験値オーブと雷のほかは何でも反応する。
//! - 人が糸を壊す・爆発: 踏まれたのと同じに 10 tick だけ信号が出てから外れる。ハサミでは信号が出ずに外れる。
//!   /setblock・/fill・スクリプトで消した時、フックを壊した時は、残りは何も変わらない。
//! - disarmed の糸は、踏んでも信号を出さない（踏んだ・離れた tick に 1 度外れ、10 tick 後につながり直す）。

use super::*;

/// 糸を見て行く長さ（フックは 41 マス先まで = 糸 40 本）
const REACH: i32 = 42;
/// 離れたか・線を見直すまで
const BACK: u64 = 10;
/// 糸の当たりの高さ
pub const WIRE_TOP: f32 = 0.15625;

/// フックの direction（0 南・1 西・2 北・3 東）の先
const STEP: [[i32; 2]; 4] = [[0, 1], [-1, 0], [0, -1], [1, 0]];

fn along(p: P, d: usize, k: i32) -> P {
    [p[0] + STEP[d][0] * k, p[1], p[2] + STEP[d][1] * k]
}

/// 変わった糸の見え方（フックからの距離・踏まれている・ハサミで切った印）
#[derive(Clone, Copy)]
struct Recv {
    k: i32,
    on: bool,
    cut: bool,
}

impl Engine {
    /// 置かれた・別の物になった（change から）
    pub(super) fn trip_placed(&mut self, t: &Table, w: &mut dyn World, p: P, old: u32, new: u32) {
        match (t.trip(old), t.trip(new)) {
            (o, Some(Trip::Wire { on, cut })) if !matches!(o, Some(Trip::Wire { .. })) => {
                self.trip_dirty = true;
                self.trip_source(t, w, p, on, cut);
            }
            (o, Some(Trip::Hook { .. })) if !matches!(o, Some(Trip::Hook { .. })) => self.trip_calc(t, w, p, None),
            _ => {}
        }
    }

    /// 人が壊した・爆発で消えた糸（もうワールドには無い）
    pub fn trip_cut(&mut self, t: &Table, w: &mut dyn World, p: P, shears: bool, now: u64) {
        self.advance(now);
        self.trip_source(t, w, p, !shears, false);
    }

    /// 糸 p が変わった: 南と西の端のフックから計算する
    fn trip_source(&mut self, t: &Table, w: &mut dyn World, p: P, on: bool, cut: bool) {
        for (go, face) in [(0usize, 2u8), (1, 3)] {
            for k in 1..REACH {
                let q = along(p, go, k);
                match t.trip(w.get(q)) {
                    Some(Trip::Hook { dir, .. }) => {
                        if dir == face {
                            self.trip_calc(t, w, q, Some(Recv { k, on, cut }));
                        }
                        break;
                    }
                    Some(Trip::Wire { .. }) => {}
                    None => break,
                }
            }
        }
    }

    /// フック h の線を計算して、両端のフックと糸を書く
    fn trip_calc(&mut self, t: &Table, w: &mut dyn World, h: P, recv: Option<Recv>) {
        let r = w.get(h);
        let Some(Trip::Hook { dir, tied: was_tied, on: was_on }) = t.trip(r) else { return };
        let face = (dir + 2) % 4;
        let (mut tied, mut on, mut end) = (true, false, 0);
        let mut wires: Vec<P> = vec![];
        for k in 1..REACH {
            let q = along(h, dir as usize, k);
            let b = t.trip(w.get(q));
            if let Some(Trip::Hook { dir: o, .. }) = b {
                if o == face {
                    end = k;
                }
                break;
            }
            let here = recv.filter(|x| x.k == k);
            let (pw, cut) = match (here, b) {
                (Some(x), _) => (x.on, x.cut),
                (None, Some(Trip::Wire { on, cut })) => (on, cut),
                _ => {
                    tied = false;
                    continue;
                }
            };
            on |= pw && !cut;
            wires.push(q);
            if here.is_some() {
                self.task(self.now + BACK, Task::Hook(h));
                tied &= !cut;
            }
        }
        tied &= end > 1;
        on &= tied;
        let hook = |e: &mut Self, w: &mut dyn World, q: P, dir: u8| {
            let old = w.get(q);
            let new = state::set(w.blocks(), old, &[("direction", V::I(dir as i32)), ("attached_bit", V::B(tied)), ("powered_bit", V::B(on))]);
            e.put(t, w, q, new);
            let name = if on && !was_on {
                "power.on"
            } else if !on && was_on {
                "power.off"
            } else if tied && !was_tied {
                "attach"
            } else if !tied && was_tied {
                "detach"
            } else {
                return;
            };
            w.fx(Fx::Trip(name, q, new as i32));
        };
        if end > 0 {
            hook(self, w, along(h, dir as usize, end), face);
        }
        hook(self, w, h, dir);
        if was_tied != tied && end > 0 {
            for q in wires.into_iter().filter(|q| (q[0] - h[0]).abs().max((q[2] - h[2]).abs()) < end) {
                let r = w.get(q);
                if matches!(t.trip(r), Some(Trip::Wire { .. })) {
                    let r2 = state::set(w.blocks(), r, &[("attached_bit", V::B(tied))]);
                    self.put(t, w, q, r2);
                }
            }
        }
    }

    pub(super) fn hook_check(&mut self, t: &Table, w: &mut dyn World, p: P) {
        self.trip_calc(t, w, p, None);
    }

    /// その tick に体がかかっている糸。踏まれ始めた糸を返す
    pub fn trips_tick(&mut self, t: &Table, w: &mut dyn World, cells: kind::Set<P>, now: u64) -> Vec<P> {
        self.advance(now);
        let mut begun = vec![];
        for &p in &cells {
            let r = w.get(p);
            let Some(Trip::Wire { on, cut }) = t.trip(r) else { continue };
            if !on {
                self.trip_set(t, w, p, r, true, cut);
                begun.push(p);
            }
            if self.trips.insert(p) {
                self.task(self.now + BACK, Task::Trip(p));
            }
        }
        self.trip_now = cells;
        begun
    }

    fn trip_set(&mut self, t: &Table, w: &mut dyn World, p: P, r: u32, on: bool, cut: bool) {
        let r2 = state::set(w.blocks(), r, &[("powered_bit", V::B(on))]);
        self.put(t, w, p, r2);
        self.trip_source(t, w, p, on, cut);
    }

    pub(super) fn trip_check(&mut self, t: &Table, w: &mut dyn World, p: P) {
        self.trips.remove(&p);
        let r = w.get(p);
        let Some(Trip::Wire { on: true, cut }) = t.trip(r) else { return };
        if self.trip_now.contains(&p) {
            self.trips.insert(p);
            self.task(self.now + BACK, Task::Trip(p));
        } else {
            self.trip_set(t, w, p, r, false, cut);
            w.fx(Fx::TripOff(p));
        }
    }
}
