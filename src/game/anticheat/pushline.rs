//! ピストンに押された人へ送る、横の位置（#1628）。
//!
//! 押した通知（MoveActorDelta）と直し（CorrectPlayerMovePrediction）の中身は絶対の位置なので、縦に押したときも横の位置が要る。
//! 前はサーバーの持つ位置（客の最後の申告）をそのまま送っていた。往復の遅れが押しの間隔より長いと、前の押しを受け取る前の申告と
//! 受け取ったあとの申告が交互に効いて、送る位置が 2 つの場所を行き来しながら広がり、歩いている人が昇降機の端から落ちた
//! （12/23・遅れ 0.3 秒: 引き戻し 1.7〜3.1 マス。BDS 1.26.70.3 は同じ昇降機で 1.15 マスまで・24 回で落下 0）。
//!
//! ここでは「送った位置 + そのあと歩いた分」を線として持ち、客がその線に戻るまで、次の通知と直しには線の位置を使う。
//! 歩いた分は、押した床の上に立っている体が、届いた入力で歩く分（BDS も入力をサーバーの体に当てる）。客の画面では、通知で上がってから
//! 床が届くまで体が宙に浮き、足が効かずに流れる。その動きを足すと、押すたびに線が同じ向きへ流れる（12/24・遅れ 0.3 秒 + 揺れ 0.1 秒:
//! 18 回で落下 8。BDS は 36 回で 0）。
//! 押した高さに着いたあとも、客が線から 0.5 より離れていれば、線の上へ直しを送る（movement::stray_fix。BDS と同じ境目と間合い）。
//! 線は送る値を決めるだけに使う。サーバーの持つ位置と、位置の検査（movement.rs）は、今までどおり客の申告で決まる。

/// 1 tick に残る速さの割合。地面は床で変わる: ふつう（滑りやすさ 0.6 × 0.91）・スライム（0.8 × 0.91 × 0.4）・ソウルサンドとハチミツ（0.6 × 0.91 × 0.4）・氷（0.98 × 0.91）。
/// 歩く速さ 4.317・1.359・2.508 m/s に合う（https://minecraft.wiki/w/Slime_Block ・ https://minecraft.wiki/w/Soul_Sand ）
const KEEP: [f32; 4] = [0.546, 0.29, 0.22, 0.89];
const AIR: f32 = 0.91;
/// 歩き出す力（1 tick。走ると 1.3 倍）。申告から覚え直すまでの値。空中では、床にも効果にもよらずこの 2 割
const WALK: f32 = 0.098;
/// 1 tick に自分の足で動ける距離（走って 0.281・走って跳ぶと 0.612 まで）
const CAP: f32 = 0.3;
const CAP_AIR: f32 = 0.62;
/// 見積もりからこれより外れた動きは、歩きではなく、通知・直しで飛ばされた分。床の歩き方を覚えたあとは細かく見分ける
/// （氷は速さの 9 割が残るので、歩いた分に数えた小さな飛びが 9 倍に育つ）
const JUMP: f32 = 0.03;
const JUMP_KNOWN: f32 = 0.006;
/// 通知も直しも着くはずのないときは、これより外れた動きを本当の動き（人や生き物に押されたなど）と見る。小さい外れは、前に飛ばされた tick の
/// 見積もりの誤差が残っているだけ
const QUIET: f32 = 0.02;
/// 歩いている間、全部届いてからも線を持ち続ける長さ（入力の数）。申告の遅れの分だけ、線は申告より先にいる。
/// ここで申告へ戻すと、押すたびに遅れの分だけ足を取られて流される（BDS も、入力で動かした自分の位置を送り続ける）
const HOLD: u32 = 40;
/// 客の申告が線からこれより離れたら直す（BDS の player-position-acceptance-threshold の既定の 0.5。境目は movement::shove_step と同じ）
const STRAY: f32 = 0.51;
/// 線がこれより離れたら使わない
const FAR: f32 = 3.0;
/// 届いた印が来ないまま待つ長さ（tick）。過ぎたら線を捨てて、客の申告を使う（客へは何も送らない）
const LIMIT: u64 = 40;

/// 送った通知（目の位置・押した軸・tick）
struct Sent {
    pos: [f32; 3],
    ax: usize,
    tick: u64,
}

/// 入力 1 つの、横の動きに関わる分
#[derive(Clone, Copy, Default)]
pub struct Step {
    /// 歩く向き（世界の x, z。長さ 1 まで）
    pub wish: [f32; 2],
    /// 走って跳んだ tick の勢い（ほかは 0）
    pub leap: [f32; 2],
    /// 走っている
    pub run: bool,
    /// 足が床から離れている（この tick に自分で跳んだ・水の中・はしご・飛んでいる）
    pub off: bool,
    /// この tick の終わりに地面にいる（客の申告）
    pub ground: bool,
    /// 速さの倍率（効果など。ふつう 1）
    pub mult: f32,
}

#[derive(Default)]
pub struct PushLine {
    /// まだ届いた印の来ていない通知（古い順）
    sent: Vec<Sent>,
    /// 本人がいるはずの横の位置（x, z）。押していない間は None
    at: Option<[f32; 2]>,
    /// 線の上の体の速さ（1 tick に動く分）
    vel: [f32; 2],
    /// 上へ押した床に立っている（足が床から離れるまで）。客の画面では、床が届くまで体が宙に浮いて足が効かないが、サーバーの体は床の上にいる
    stand: bool,
    /// その床に立ったときの目の高さと、押した tick
    top: f32,
    last: u64,
    /// 全部届いてからの入力の数と、続けて線に重なっている入力の数
    since: u32,
    near: u32,
    /// 最後に直しを送った tick（着くと、客は線の上へ戻る）と、通知の往復の長さ
    fixed: Option<u64>,
    trip: u64,
    /// ひとつ前の申告・1 tick に歩いた分・空中にいた
    prev: Option<[f32; 3]>,
    step: [f32; 2],
    air: bool,
    /// 覚えた歩き方: 1 tick に残る割合と、歩き出す力（0 はまだ覚えていない）
    keep: f32,
    power: f32,
    /// 申告のままの動きと、同じ動きの続いた数と、地面にいた続きの 4 入力（前の動き・動き・歩く向き）
    raw: [f32; 2],
    same: u8,
    past: [[[f32; 2]; 3]; 4],
    got: u8,
    /// 最後に見たサーバーの位置
    seen: [f32; 3],
}

fn len(v: [f32; 2]) -> f32 {
    v[0].hypot(v[1])
}

impl PushLine {
    /// 線を捨てる（テレポート・乗り物・ノックバックなど、歩き以外で動くとき）。次の通知は客の申告の位置になる
    pub fn clear(&mut self) {
        self.sent.clear();
        self.at = None;
    }

    /// 処理のあとのサーバーの位置を覚える
    pub fn mark(&mut self, pos: [f32; 3]) {
        self.seen = pos;
    }

    /// ほかの物がサーバーの位置を動かしていたら、線を捨てる
    pub fn check(&mut self, pos: [f32; 3]) {
        if self.at.is_some() && super::dist3(self.seen, pos) > 0.01 {
            self.clear();
        }
    }

    pub fn at(&self) -> Option<[f32; 2]> {
        self.at
    }

    /// 上へ押した床に立っている体の、目の位置（横は線の上）。床から離れた人・横へ押された人は None
    pub fn stands_at(&self) -> Option<[f32; 3]> {
        self.at.filter(|_| self.stand).map(|v| [v[0], self.top, v[1]])
    }

    /// 線の下に床が無い（端から歩いて出た）。次に押されるまで、客の動きに合わせる。床が動いている間（2 tick と、置き直し）は数えない
    pub fn no_floor(&mut self, tick: u64) {
        self.stand &= tick < self.last + 4;
    }

    /// 押した床に立っているはずの客が、離れすぎている（c = 客の申告）。横へずれた人と、通知で上がったあと、自分の画面にまだ床が無くて落ちた人
    pub fn strayed(&self, c: [f32; 3]) -> bool {
        self.stands_at().is_some_and(|v| super::dist3(v, c) > STRAY)
    }

    /// 通知を送った（pos = 送った目の位置・ax = 押した軸・up = 上へ押した）。入力がまだ来ていない人（Java 版は input を呼ばない）では何もしない
    pub fn pushed(&mut self, pos: [f32; 3], ax: usize, up: bool, tick: u64) {
        if self.prev.is_none() {
            return;
        }
        if self.sent.len() >= 32 {
            self.sent.remove(0);
        }
        self.sent.push(Sent { pos, ax, tick });
        if self.at.is_none() {
            (self.vel, self.fixed) = (self.step, None);
        }
        self.at = Some([pos[0], pos[2]]);
        (self.stand, self.top, self.last) = (up, pos[1], tick);
    }

    /// 直しを送った
    pub fn corrected(&mut self, tick: u64) {
        self.fixed = Some(tick);
    }

    /// 直しに付ける横の速さ（BDS 1.26.70.3: 歩いた分 × 0.546。0 で送ると、客は直しのたびに歩き出しからやり直す）
    pub fn speed(&self) -> [f32; 2] {
        match self.at {
            Some(_) if self.stand => self.vel.map(|v| v * self.floor()),
            _ => self.step.map(|v| v * if self.air { AIR } else { self.floor() }),
        }
    }

    /// いまの床で 1 tick に残る割合
    fn floor(&self) -> f32 {
        if self.power > 0.0 { self.keep } else { KEEP[0] }
    }

    /// 歩き方を覚える。続けて 4 入力が同じ割合と力に合ったときだけ（飛ばされた tick は合わないので入らない）
    fn learn(&mut self, d: [f32; 2], wish: [f32; 2], ground: bool) {
        let last = std::mem::replace(&mut self.raw, d);
        self.got = if ground { (self.got + 1).min(4) } else { 0 };
        self.past.rotate_left(1);
        self.past[3] = [last, d, wish];
        if self.got < 4 {
            return;
        }
        // その割合のときの、力のばらつき + 向きのずれ（小さいほど合う）と、力
        let fit = |k: f32| {
            let (mut lo, mut hi, mut err) = (f32::MAX, 0.0f32, 0.0f32);
            for [p, d, w] in &self.past {
                let r = [d[0] - p[0] * k, d[1] - p[1] * k];
                let ww = w[0] * w[0] + w[1] * w[1];
                let f = if ww > 0.09 { (r[0] * w[0] + r[1] * w[1]) / ww } else { 0.0 };
                err = err.max(len([r[0] - f * w[0], r[1] - f * w[1]]));
                if ww > 0.09 {
                    (lo, hi) = (lo.min(f), hi.max(f));
                }
            }
            if lo > 0.0 && hi > 0.0 { (err + hi - lo, (lo + hi) / 2.0) } else { (f32::MAX, 0.0) }
        };
        // まっすぐ歩いている間はどの割合でも合うので、いまの割合に合うなら替えない
        let good = |k: &f32| fit(*k).0 < 0.005;
        if let Some(k) = Some(self.floor()).filter(good).or_else(|| KEEP.into_iter().find(good)) {
            (self.keep, self.power) = (k, fit(k).1);
        }
    }

    /// 入力が 1 つ届いた。c = 客の申告（目の位置）・free = その横の位置に体が入るか
    pub fn input(&mut self, c: [f32; 3], m: Step, tick: u64, free: impl Fn([f32; 2]) -> bool) {
        let Some(prev) = self.prev.replace(c) else { return };
        // 歩いた分。飛ばされた tick は、覚えた歩き方と入力の向きから見積もる。壁などで決まった動きになっている人もいるので、
        // 3 入力続けて同じ動きなら飛ばされたのではない（2 入力だと、続けて同じくらい飛ばされたのを歩きと数えることがある）
        let d = [c[0] - prev[0], c[2] - prev[2]];
        let walk = if m.run { WALK * 1.3 } else { WALK };
        let power = if self.power > 0.0 { self.power } else { walk * m.mult };
        let (keep, force) = if self.air { (AIR, walk * 0.2) } else { (self.floor(), power) };
        let est = [0, 1].map(|i| self.step[i] * keep + force * m.wish[i] + m.leap[i]);
        let cap = m.mult * if self.air || m.leap != [0.0; 2] { CAP_AIR } else { CAP };
        let gap = |a: [f32; 2], b: [f32; 2]| len([a[0] - b[0], a[1] - b[1]]);
        let slack = if self.air || self.power == 0.0 { JUMP * m.mult.max(1.0) } else { JUMP_KNOWN };
        self.same = if gap(d, self.raw) <= 0.005 { (self.same + 1).min(9) } else { 0 };
        // 通知か直しの着く見込みがある
        let due = !self.sent.is_empty() || self.fixed.is_some_and(|t| tick <= t + self.trip * 2 + 4);
        let miss = gap(d, est);
        let thrown = self.at.is_some() && miss > slack && self.same < 2 && (due || miss <= QUIET);
        let mut walk = if thrown { est } else { d };
        self.learn(d, m.wish, !self.air && m.leap == [0.0; 2]);
        // 1 tick に歩ける距離まで（申告をそのまま足すと、横へ速く動く穴になる）
        let limit = |v: [f32; 2]| if len(v) > cap { v.map(|x| x * cap / len(v)) } else { v };
        walk = limit(walk);
        // 線の上の体が動く分。床に立っている体は、客が宙に浮いている間も床の歩き方で進む（BDS は入力をサーバーの体に当てる。
        // 客の動きを足すと、押すたびに浮いて流された分だけ線も流れ、揺れのある人が昇降機の端から落ちた）。
        // 客も床にいるなら、同じ入力で動くので、違うのは前の速さの残りだけ
        // 押した先より上にいる人は、もうその床にいない（段を上がった・スライムで跳ねた）。下にいる人は、まだ届いていないか、床の届く前に落ちた人
        self.stand &= !(m.off || c[1] > self.top + 0.1);
        let go = if self.stand && (self.air || thrown) {
            [0, 1].map(|i| self.vel[i] * self.floor() + power * m.wish[i])
        } else {
            [0, 1].map(|i| walk[i] + (self.vel[i] - self.step[i]) * keep)
        };
        let go = limit(go);
        (self.step, self.vel, self.air) = (walk, go, !m.ground);
        let Some(mut at) = self.at else { return };
        // 壁・天井・ほかのブロックの中へは足さない（軸ごとに止める）。速いときに薄い板をまたがないよう、体の幅の半分ずつ見る
        let n = (len(go) / 0.3).ceil().max(1.0);
        self.vel = [0.0; 2];
        for w in [go, [go[0], 0.0], [0.0, go[1]]] {
            let to = |t: f32| [at[0] + w[0] * t, at[1] + w[1] * t];
            if (1..=n as u32).all(|k| free(to(k as f32 / n))) {
                (at, self.vel) = (to(1.0), w);
                break;
            }
        }
        self.at = Some(at);
        // 届いた印: 送った位置から 1 tick に動ける範囲に来た（続けて押していたら、いちばん新しい物まで）
        let hit = self.sent.iter().rposition(|p| [0, 2].iter().all(|&i| (c[i] - p.pos[i]).abs() <= if i == p.ax { 0.35 } else { cap + 0.3 }) && (-0.1..=0.5).contains(&(c[1] - p.pos[1])));
        if let Some(k) = hit {
            self.trip = tick - self.sent.drain(..=k).last().map_or(tick, |p| p.tick);
            (self.since, self.near) = (0, 0);
        }
        let off = len([at[0] - c[0], at[1] - c[2]]);
        if off > FAR || self.sent.first().is_some_and(|p| tick > p.tick + LIMIT) {
            self.clear();
        } else if self.sent.is_empty() {
            // 全部届いた。客が線に重なるか、立ち止まったら、申告に戻す。直しがまだ着いていなければ、着いて客が動くまで待つ
            let same = m.ground && off <= 0.02 && gap(self.vel, self.step) <= 0.01;
            self.near = if same { self.near + 1 } else { 0 };
            let still = len(m.wish) < 0.01 && len(d) < 0.005;
            let landed = self.fixed.is_none_or(|t| tick > t + self.trip + 3);
            if landed && (still || self.near >= 2) || self.since >= HOLD {
                self.at = None;
            }
            self.since += 1;
        }
    }

    /// 送る横の位置。線の上。そこがだめ（ok が false）なら、客の申告 c へ少しずつ寄せる
    pub fn aim(&self, c: [f32; 2], ok: impl Fn([f32; 2]) -> bool) -> [f32; 2] {
        let Some(v) = self.at else { return c };
        [1.0f32, 0.75, 0.5, 0.25].iter().map(|t| [0, 1].map(|i| c[i] + (v[i] - c[i]) * t)).find(|p| ok(*p)).unwrap_or(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    fn walk(z: f32) -> Step {
        Step { wish: [0.0, z], ground: true, mult: 1.0, ..Default::default() }
    }

    /// 往復 rtt tick の遅れのある客が、every tick ごとに上がる床（1 tick に残る割合と、歩き出す力）の上を、5 tick ごとに向きを変えて歩く。
    /// air = 通知で上がったあと、床が届くまで宙に浮いている tick・shake = 片道ごとに 0〜1 tick 遅れが揺れる。
    /// 返すのは、通知で横へ動かされた最大と、歩き始めた所からいちばん離れた距離（客・送った位置）
    fn ride(line: bool, rtt: u64, every: u64, floor: (f32, f32), air: u64, shake: bool) -> (f32, f32, f32) {
        ride_n(line, rtt, every, floor, air, shake, 5, None)
    }

    /// turn = 向きを変えるまでの tick・after = 押し終わったあとも見る tick と、離れた客を直すか
    #[allow(clippy::too_many_arguments)]
    fn ride_n(line: bool, rtt: u64, every: u64, floor: (f32, f32), air: u64, shake: bool, turn: u64, after: Option<(u64, bool)>) -> (f32, f32, f32) {
        let (keep, force) = floor;
        let (mut seed, mut last, mut fly) = (7u64, [0u64; 2], 0u64);
        // 着く tick（届く順は変えない）
        let mut wire = |t: u64, way: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            last[way] = last[way].max(t + if shake { seed >> 63 } else { 0 });
            last[way]
        };
        let (mut l, mut at, mut floor) = (PushLine::default(), [0.0f32; 3], 0.0f32);
        let (mut y, mut z, mut v) = (0.0f32, 0.0f32, 0.0f32);
        let (mut claims, mut notes) = (VecDeque::<(u64, [f32; 3], f32, bool)>::new(), VecDeque::<(u64, [f32; 3])>::new());
        let (mut pull, mut far, mut sent) = (0.0f32, 0.0f32, 0.0f32);
        let (mut fixed, end) = (0, every * 24);
        for t in 0..end + after.map_or(0, |a| a.0) {
            while notes.front().is_some_and(|n| n.0 <= t) {
                let p = notes.pop_front().unwrap().1;
                pull = pull.max((p[2] - z).abs());
                fly = if p[1] > y { air + 1 } else { fly };
                (y, z) = (p[1], p[2]);
            }
            let dir = if t / turn % 2 == 0 { 1.0 } else { -1.0 };
            // 前の tick の終わりに宙にいたら、宙の歩き方
            v = if fly > 0 && fly <= air { v * 0.91 + 0.0196 * dir } else { v * keep + force * dir };
            fly = fly.saturating_sub(1);
            z += v;
            far = far.max(z.abs());
            claims.push_back((wire(t + rtt / 2, 0), [0.0, y, z], dir, fly == 0));
            while claims.front().is_some_and(|c| c.0 <= t) {
                let (_, c, dir, ground) = claims.pop_front().unwrap();
                if line {
                    l.check(at);
                    l.input(c, Step { ground, run: turn > 5, ..walk(dir) }, t, |_| true);
                    if after.is_some_and(|a| a.1) && l.strayed(c) && c[1] >= floor && t >= fixed + 6 {
                        let q = l.stands_at().unwrap();
                        notes.push_back((wire(t + rtt - rtt / 2, 1), q));
                        l.corrected(t);
                        fixed = t;
                    }
                }
                at = [c[0], floor, c[2]];
                l.mark(at);
            }
            if t > 10 && t % every == 0 && t < end {
                floor += 1.0;
                let q = l.aim([at[0], at[2]], |_| true);
                at[1] = floor;
                sent = sent.max(q[1].abs());
                l.mark(at);
                l.pushed([q[0], floor, q[1]], 1, true, t);
                notes.push_back((wire(t + rtt - rtt / 2, 1), [q[0], floor, q[1]]));
            }
        }
        (pull, far, sent)
    }

    /// 遅れのある客が昇降機の上を歩いても、送る位置は広がらない（BDS 1.26.70.3 12/23: 遅れ 0.3 秒で引き戻しは 1.15 マスまで・落下 0）
    #[test]
    fn late_walker_is_not_thrown_about() {
        // ふつうの床・スライム・氷。歩ける幅は、どの床でも 1 tick に 0.216 まで
        for floor in [(0.546, 0.098), (0.29, 0.041), (0.89, 0.0225)] {
            for rtt in [0, 2, 4, 6, 8] {
                for every in [3, 5, 8, 20] {
                    let (pull, far, _) = ride(true, rtt, every, floor, 0, false);
                    assert!(pull <= 0.22 * rtt as f32 + 0.05 && far < 1.8, "床 {floor:?} 往復 {rtt} 間隔 {every}: 引き戻し {pull} 離れ {far}");
                    // 床が届くまで 2〜4 tick 浮いて流される客・揺れのある客でも、線は流れない
                    for (air, shake) in [(2, false), (4, false), (0, true), (2, true), (4, true)] {
                        let (pull, far, sent) = ride(true, rtt, every, floor, air, shake);
                        let cap = 0.22 * (rtt + 2 + air) as f32 + 0.1;
                        assert!(pull <= cap && sent < 0.95, "床 {floor:?} 往復 {rtt} 間隔 {every} 宙 {air} 揺れ {shake}: 引き戻し {pull} 離れ {far} 送った位置 {sent}");
                    }
                }
            }
        }
        // 客の申告をそのまま送ると、往復が押しの間隔より長いときに広がる（この試験が見ている不具合）
        let (pull, ..) = ride(false, 6, 5, (0.546, 0.098), 0, false);
        assert!(pull > 1.4, "{pull}");
    }

    /// 押した高さに着いたあとも離れたままの客を直すと、走っていても、押し終わったあとも、線から離れて行かない
    /// （BDS 1.26.70.3 12/24: 幅 3 の昇降機を走って往復する客が 18 回で落下 3。直さないと 18 回で 12）
    #[test]
    fn late_runner_is_brought_back() {
        let mut loose = 0;
        for rtt in [2, 4, 6] {
            for every in [5, 8, 12, 20] {
                for air in [2, 4] {
                    // 自分の足で行く範囲は、始めの所から 2.21 まで
                    let far = |fix| ride_n(true, rtt, every, (0.546, 0.1274), air, true, 10, Some((40, fix))).1;
                    let cap = 2.21 + STRAY + 0.281 * (rtt + 2) as f32;
                    assert!(far(true) <= cap, "往復 {rtt} 間隔 {every} 宙 {air}: {} / {cap}", far(true));
                    loose += (far(false) > far(true) + 0.1) as u32;
                }
            }
        }
        assert!(loose > 4, "{loose}");
    }

    /// 歩き方は床ごとに覚える。通知で飛ばされた tick の動きは覚えない
    #[test]
    fn learns_the_floor_but_not_the_jumps() {
        for (keep, force) in [(0.546, 0.098), (0.546, 0.1274), (0.29, 0.041), (0.22, 0.098), (0.89, 0.0225)] {
            let (mut l, mut z, mut v) = (PushLine::default(), 0.0f32, 0.0f32);
            for t in 0..60u64 {
                let dir = if t / 5 % 2 == 0 { 1.0 } else { -1.0 };
                v = v * keep + force * dir;
                // 7 入力ごとに、歩きと紛らわしい大きさだけ飛ばされる
                z += v + if t > 20 && t % 7 == 0 { -0.08 } else { 0.0 };
                l.input([0.0, 0.0, z], walk(dir), t, |_| true);
                if t > 20 {
                    assert!((l.keep - keep).abs() < 0.01 && (l.power - force).abs() < 0.01, "床 {keep} {force} の {t}: {} {}", l.keep, l.power);
                }
            }
        }
    }

    /// 通知を 1 つ送って、届くのを待っているところ
    fn waiting() -> PushLine {
        let mut l = PushLine::default();
        l.input([0.0, 1.0, 0.0], walk(0.0), 1, |_| true);
        l.mark([0.0, 1.0, 0.0]);
        l.pushed([0.0, 2.0, 0.0], 1, true, 1);
        l
    }

    /// 通知が 2 回続けて同じくらいの幅で客を飛ばしても、歩いた分に数えない。壁などで止まっている人（3 回続けて同じ動き）には合わせる
    #[test]
    fn two_equal_jumps_are_not_a_walk() {
        let mut l = waiting();
        for k in 1..=2 {
            l.input([0.0, 1.0, -0.24 * k as f32], walk(0.0), 1 + k, |_| true);
            assert!(l.at().unwrap()[1].abs() < 0.01, "{k}: {:?}", l.at());
        }
        let mut l = waiting();
        for k in 1..=10 {
            l.input([0.0, 1.0, 0.0], walk(1.0), 1 + k, |_| true);
        }
        assert!(l.at().unwrap()[1] < 0.5, "{:?}", l.at());
    }

    /// 通知が届いたあとに人や生き物に押された分は、本当の動き。線もいっしょに動き、引き戻さない。
    /// 段を上がった人・跳ね上げられた人・線の下に床が無くなった人も、もう押した床に合わせて直さない
    #[test]
    fn real_moves_are_not_pulled_back() {
        let landed = |off: f32| {
            let (mut l, mut z, mut v) = (PushLine::default(), 0.0f32, 0.0f32);
            for t in 0..30u64 {
                (v, z) = (v * 0.546 + 0.098, z + v * 0.546 + 0.098);
                if t == 10 {
                    l.pushed([0.0, 2.0, z + off], 1, true, t);
                }
                l.input([0.0, if t < 10 { 1.0 } else { 2.0 }, z], walk(1.0), t, |_| true);
            }
            (l, z, v)
        };
        // 強さを変えながら 10 tick 押される。届いて線に重なると線は消えるので、少し離れて届いた人で見る
        let (mut l, mut z, mut v) = landed(0.2);
        assert!(l.stands_at().is_some());
        for t in 30..40 {
            (v, z) = (v * 0.546 + 0.098, z + v * 0.546 + 0.098 - if t % 2 == 0 { 0.06 } else { 0.14 });
            l.input([0.0, 2.0, z], walk(1.0), t, |_| true);
            assert!(!l.strayed([0.0, 2.0, z]), "{t}: {:?} {z}", l.at());
        }
        // 横へ離れた人と、床が届く前に落ちた人は直す
        let far = [0.0, 2.0, 2.0];
        assert!(waiting().strayed(far) && waiting().strayed([0.0, 1.23, 0.0]) && !waiting().strayed([0.0, 1.77, 0.3]));
        let mut l = waiting();
        for (tick, held) in [(3, true), (5, false)] {
            l.no_floor(tick);
            assert_eq!(l.strayed(far), held, "{tick}");
        }
        assert!(l.at().is_some());
        let mut l = waiting();
        for (y, held) in [(1.0, true), (2.0, true), (2.5, false)] {
            l.input([0.0, y, 0.3], walk(1.0), 3, |_| true);
            assert_eq!(l.stands_at().is_some(), held, "{y}");
        }
    }

    /// 自分で跳んだ人の線は、次に押されるまで客の動きに合わせる
    #[test]
    fn a_jump_follows_the_client() {
        let mut l = waiting();
        let mut z = 0.0;
        for k in 1..=8u64 {
            z += 0.05;
            l.input([0.0, 1.0, z], Step { off: k == 1, ground: false, ..walk(1.0) }, 1 + k, |_| true);
        }
        assert!((l.at().unwrap()[1] - z).abs() < 0.12, "{:?} {z}", l.at());
    }

    /// 足すのは 1 tick に歩ける距離まで。大きく動く申告は、歩いた分に数えない
    #[test]
    fn steps_are_capped() {
        let mut l = waiting();
        for k in 1..=8 {
            l.input([0.0, 1.0, 2.0 * k as f32], walk(1.0), 1 + k, |_| true);
            let Some(p) = l.at() else { break };
            assert!(p[1] <= CAP * k as f32 + 1e-4, "{k}: {p:?}");
        }
        let mut l = waiting();
        l.input([0.0, 1.0, 0.5], Step { mult: 3.0, ..walk(1.0) }, 2, |_| true);
        assert!(l.at().unwrap()[1] <= CAP * 3.0);
    }

    /// 足した先が壁なら止まる。壁に沿った分は進む
    #[test]
    fn stops_at_walls() {
        let mut l = waiting();
        let mut c = [0.0f32, 1.0, 0.0];
        for k in 0..12 {
            (c[0], c[2]) = (c[0] + 0.05, c[2] + 0.15);
            l.input(c, Step { wish: [0.3, 0.9], ..walk(0.0) }, 2 + k, |q| q[1] < 0.35);
        }
        let p = l.at().unwrap();
        assert!(p[1] < 0.35 && p[0] > 0.4, "{p:?}");
        // 速く動いていても、薄い板（0.9〜1.0。体の幅は 0.6）をまたいで向こうへ出ない
        let mut l = waiting();
        for k in 1..=2 {
            l.input([0.0, 1.0, 1.4 * k as f32], Step { ground: false, mult: 3.0, ..walk(1.0) }, 1 + k, |q| q[1] + 0.3 <= 0.9 || q[1] - 0.3 >= 1.0);
        }
        assert!(l.at().unwrap()[1] <= 0.6, "{:?}", l.at());
    }

    /// 届いた印が来ないまま期限が切れたら、線を捨てて客の申告を使う
    #[test]
    fn gives_up_without_moving_the_client() {
        let mut l = waiting();
        for k in 0..=LIMIT {
            l.input([0.0, 1.0, 1.5], walk(0.0), 2 + k, |_| true);
        }
        assert!(l.at().is_none());
        assert_eq!(l.aim([0.0, 1.5], |_| true), [0.0, 1.5]);
    }

    /// 届いて線に重なるか、立ち止まったら、客の申告に戻る。ほかの物がサーバーの位置を動かしたら（テレポートなど）、すぐ捨てる
    #[test]
    fn released_on_arrival_or_teleport() {
        let mut l = waiting();
        for (z, held) in [(0.098, true), (0.098 * 2.546, false)] {
            l.input([0.0, 2.0, z], walk(1.0), 4, |_| true);
            assert_eq!(l.at().is_some(), held, "{z}");
        }
        // 線から 0.3 ずれたまま立っている人を、次の押しで横へ引かない
        let mut l = waiting();
        for held in [true, false] {
            l.input([0.0, 2.0, 0.3], walk(0.0), 4, |_| true);
            assert_eq!(l.at().is_some(), held);
        }
        // 歩き続けている人の線は、ずれたままでも持ち続ける。それでも HOLD まで
        let mut l = waiting();
        let mut k = 0;
        while l.at().is_some() {
            l.input([0.0, 2.0, if k % 2 == 0 { 0.3 } else { 0.4 }], walk(1.0), 4 + k, |_| true);
            k += 1;
            assert!(k < 200);
        }
        assert!(k > 5, "{k}");
        let mut l = waiting();
        l.check([0.0, 1.0, 0.0]);
        assert!(l.at().is_some());
        l.check([30.0, 1.0, 0.0]);
        assert!(l.at().is_none());
        // 入力の来ていない人には使わない
        let mut l = PushLine::default();
        l.pushed([0.0, 2.0, 0.0], 1, true, 1);
        assert!(l.at().is_none());
    }

    /// 線の上がだめなら、客の申告へ寄せる
    #[test]
    fn aim_falls_back_to_the_claim() {
        let l = waiting();
        assert_eq!(l.aim([0.0, 1.0], |_| true), [0.0, 0.0]);
        assert_eq!(l.aim([0.0, 1.0], |q| q[1] > 0.4), [0.0, 0.5]);
        assert_eq!(l.aim([0.0, 1.0], |_| false), [0.0, 1.0]);
    }
}
