//! モブが撃つ弾の、出る所・狙い・ばらつき。
//!
//! BDS 1.26.70.3 で撃たせて、出た所と速さを 1 発ずつ読んだ（12/24 bp/KaroAim1: 2.5〜14 先・同じ高さと 4 高い人・ふつうと難しい）。
//! どの弾も同じ決まりで出る:
//! - 狙いの元 = 足元から `up` の高さ（行動パックの projectile の anchor と offset。eye_height は体の高さの 0.9、middle は半分）
//! - 弾が出る所 = 狙いの元から、相手の向きへ横に 1.0 先（ブリーズの風だけ、狙いの元のまま）
//! - 狙う点 = 相手の体の真ん中（人なら足元 + 0.9）
//! - 向き = 空気の抵抗を数えない放物線の、低いほうの解。重さの無い弾はまっすぐ
//! - ばらつき = 向きの 3 つの軸それぞれに、標準偏差 0.0075 × uncertainty の正規分布を足す（ディスペンサーと同じ幅: blocks/dispense.rs）
//!
//! 前は Java の決まり（横の距離の 0.2 倍だけ上を狙い、三角の分布で散る）で、縦に平均 0.125 高く、左右のばらつきは BDS の半分以下だった。

use super::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Ball {
    Arrow,
    Trident,
    /// 氷の玉・雪玉
    Snow,
    Spit,
    SmallFireball,
    Fireball,
    Bullet,
    /// ウィッチの薬
    Potion,
    /// ブリーズの風のチャージ
    Wind,
}

pub(super) struct Shot {
    /// 狙いの元の、足元からの高さ
    pub up: f32,
    /// 狙いの元を、相手の向きへ横にずらす長さ
    pub side: f32,
    /// 狙いの元から、弾が出る所まで（横）
    pub ahead: f32,
    pub power: f32,
    pub gravity: f32,
    /// uncertainty_base − uncertainty_multiplier × 難易度
    pub loose: f32,
}

/// 弾と、撃つモブの体の高さ・難易度（0〜3）から
pub(super) fn of(ball: Ball, h: f32, hard: i32) -> Shot {
    let hard = hard as f32;
    let (up, power, gravity, loose) = match ball {
        // arrow.json の power は 1.1 だが、撃つと 1.6 で出る
        Ball::Arrow => (h * 0.9 - 0.1, 1.6, 0.05, 16.0 - 4.0 * hard),
        Ball::Trident => (h * 0.9 - 0.1, 4.0, 0.1, 1.0),
        Ball::Snow => (h * 0.9 - 0.1, 1.5, 0.03, 0.0),
        Ball::Spit => (h * 0.9 - 0.1, 1.5, 0.06, 10.0 - 4.0 * hard),
        Ball::SmallFireball => (h * 0.5 + 0.5, 1.3, 0.0, 10.0),
        Ball::Fireball => (h * 0.5 - 1.5, 1.6, 0.0, 0.0),
        Ball::Bullet => (0.692, 0.0, 0.0, 0.0),
        Ball::Potion => (h * 0.85 - 0.2, 0.75, 0.05, 0.0),
        Ball::Wind => (h * 0.8, 0.7, 0.0, 5.0 - 4.0 * hard),
    };
    let side = if ball == Ball::Potion { 0.15 } else { 0.0 };
    let ahead = if ball == Ball::Wind { 0.0 } else { 1.0 };
    Shot { up, side, ahead, power, gravity, loose: loose.max(0.0) }
}

/// 横 `h`・縦 `y` 先を通る放物線の、低いほうの解の (cos, sin)。届かない所へは、いちばん遠くまで飛ぶ向き
fn lob(h: f32, y: f32, v: f32, g: f32) -> (f32, f32) {
    let h = h.max(1e-3);
    let t = if g <= 0.0 {
        y / h
    } else {
        let q = v.powi(4) - g * (g * h * h + 2.0 * y * v * v);
        (v * v - q.max(0.0).sqrt()) / (g * h)
    };
    let c = 1.0 / (1.0 + t * t).sqrt();
    (c, t * c)
}

/// 足元が `pos` のモブが `to` を狙って撃つ。（出る所, 速さ）
pub(super) fn aim(pos: [f32; 3], to: [f32; 3], s: &Shot, rng: &mut Rng) -> ([f32; 3], [f32; 3]) {
    let (dx, dz) = (to[0] - pos[0], to[2] - pos[2]);
    let far = dx.hypot(dz);
    let u = if far > 1e-4 { [dx / far, dz / far] } else { [0.0; 2] };
    let left = (far - s.side).max(0.0);
    let (c, up) = lob(left, to[1] - pos[1] - s.up, s.power, s.gravity);
    let vel = [u[0] * c, up, u[1] * c].map(|v| (v + gauss(rng) * 0.0075 * s.loose) * s.power);
    // 相手が 1.0 より近いときは、相手の真ん中から出す（体の向こうへ抜けない。BDS では測っていない）
    let out = s.side + s.ahead.min(left);
    ([pos[0] + u[0] * out, pos[1] + s.up, pos[2] + u[1] * out], vel)
}

/// 平均 0・ばらつき 1 の正規分布（Box–Muller）
pub(super) fn gauss(rng: &mut Rng) -> f32 {
    let (a, b) = (rng.f32().max(1e-6), rng.f32());
    (-2.0 * a.ln()).sqrt() * (std::f32::consts::TAU * b).cos()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (弾, 体の高さ, 横の距離, 相手の足元の高さ, 速さの横, 速さの縦)。ばらつきの無い弾は BDS の値そのまま
    #[test]
    fn same_as_bds() {
        let mut rng = Rng::seeded(1);
        for (ball, h, d, y, side, up) in [
            (Ball::Snow, 1.9, 6.0, 0.0, 1.4955, -0.1167),
            (Ball::Snow, 1.9, 10.0, 0.0, 1.5000, -0.0065),
            (Ball::Snow, 1.9, 14.0, 0.0, 1.4986, 0.0641),
            (Ball::Snow, 1.9, 6.0, 4.0, 1.2847, 0.7744),
            (Ball::Snow, 1.9, 10.0, 4.0, 1.3895, 0.5650),
            (Ball::Snow, 1.9, 14.0, 4.0, 1.4206, 0.4816),
            (Ball::Potion, 1.9, 2.5, 0.0, 0.7452, -0.0845),
            (Ball::Potion, 1.9, 4.0, 0.0, 0.7495, 0.0281),
            (Ball::Potion, 1.9, 2.5, 4.0, 0.3343, 0.6714),
            (Ball::Potion, 1.9, 4.0, 4.0, 0.4313, 0.6136),
            (Ball::Wind, 1.77, 6.0, 0.0, 0.6974, -0.0600),
            (Ball::Wind, 1.77, 12.0, 0.0, 0.69935, -0.0301),
        ] {
            let mut s = of(ball, h, 2);
            s.loose = 0.0;
            let (_, v) = aim([5.5, 100.0, 2.5], [5.5 + d, 100.0 + y + 0.9, 2.5], &s, &mut rng);
            assert!((v[0] - side).abs() < 0.002 && (v[1] - up).abs() < 0.002 && v[2].abs() < 1e-4, "{ball:?} {d} {y}: {v:?} BDS {side} {up}");
        }
    }

    #[test]
    fn starts_one_ahead() {
        let mut rng = Rng::seeded(1);
        let to = [15.5, 100.9, 2.5];
        for (ball, h, x, up) in [
            (Ball::Arrow, 1.9, 1.0, 1.61),
            (Ball::Trident, 1.9, 1.0, 1.61),
            (Ball::Snow, 1.8, 1.0, 1.52),
            (Ball::Spit, 1.87, 1.0, 1.583),
            (Ball::SmallFireball, 1.8, 1.0, 1.4),
            (Ball::Fireball, 4.0, 1.0, 0.5),
            (Ball::Potion, 1.9, 1.15, 1.415),
            (Ball::Wind, 1.77, 0.0, 1.416),
            (Ball::Bullet, 1.8, 1.0, 0.692),
        ] {
            let (p, _) = aim([5.5, 100.0, 2.5], to, &of(ball, h, 2), &mut rng);
            assert!((p[0] - 5.5 - x).abs() < 1e-3 && (p[1] - 100.0 - up).abs() < 1e-3 && p[2] == 2.5, "{ball:?} {p:?}");
        }
        // くっついている相手の向こうへは出さない
        let (p, _) = aim([5.5, 100.0, 2.5], [6.1, 100.9, 2.5], &of(Ball::Arrow, 1.9, 2), &mut rng);
        assert!((p[0] - 6.1).abs() < 1e-3);
    }

    #[test]
    fn spreads_like_bds() {
        // 難しい: 標準偏差 .0273〜.0321（171 本）、ふつう: .0576〜.0603（156 本）
        let mut rng = Rng::seeded(7);
        for (hard, sd) in [(3, 0.030), (2, 0.060)] {
            let s = of(Ball::Arrow, 1.9, hard);
            let v: Vec<f32> = (0..4000).map(|_| aim([0.0; 3], [10.0, 0.9, 0.0], &s, &mut rng).1[2] / s.power).collect();
            let got = (v.iter().map(|x| x * x).sum::<f32>() / v.len() as f32).sqrt();
            assert!((got - sd).abs() < 0.003, "{hard}: {got}");
        }
        assert_eq!(of(Ball::Wind, 1.77, 2).loose, 0.0);
    }

    #[test]
    fn gauss_is_normal() {
        let mut r = Rng::new();
        let v: Vec<f32> = (0..4000).map(|_| gauss(&mut r)).collect();
        let mean = v.iter().sum::<f32>() / v.len() as f32;
        let sd = (v.iter().map(|x| (x - mean).powi(2)).sum::<f32>() / v.len() as f32).sqrt();
        assert!(mean.abs() < 0.08 && (sd - 1.0).abs() < 0.06, "{mean} {sd}");
    }
}
