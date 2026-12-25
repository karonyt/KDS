//! モブの見た目の印（actor data の 0・92）と、怒りの声。いつ立って、いつ下りるかを、毎 tick の様子から決める。
//!
//! BDS 1.26.70.3 で、45 種類を 1 体ずつ「呼ぶ → 人が来る → 傷つける → 倒す」で撮り、印ごとに時刻を並べた（12/24 bp/KaroSn1・KaroAim1）。
//! 統合版のクライアントが絵に使うのは、公式のリソースパックの animation_controllers・render_controllers に出てくる物だけ:
//! - 25（怒り）: ヴィンディケーターが斧を構える（無いと、腕を組んだまま襲ってくる）・ハチの怒った顔・オオカミ・エンダーマン
//! - 88（FacingTargetToRangeAttack）: スケルトンの仲間が弓を構える（無いと、狙っている間は殴る格好になる）・ブリーズが撃つ（newmob.rs）
//! - 85（DelayedAttack）: ラヴェジャーが噛む・23: コウモリがぶら下がる（critters.rs）・101: カエルが鳴く（newmob.rs）・40: ストライダーが震える
//! ほかの印（86 など）は絵には出ないが、立つ時がはっきり分かった物は合わせた。
//!
//! 前は、印の後ろ半分（92）を、決まった振る舞いのあるモブと行動パックのモブにしか送っていなかった。

use super::newmob::set_flag;
use super::*;

pub(super) const F_RESTING: u32 = 23;
pub(super) const F_ANGRY: u32 = 25;
const F_SHAKING: u32 = 40;
const F_BITING: u32 = 85;
const F_AVOIDING: u32 = 86;
pub(super) const F_AIMING: u32 = 88;
pub(super) const F_CROAKING: u32 = 101;

/// 撃つ構え（88）を立てる時
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Aim {
    #[default]
    Never,
    /// 狙う人がいる間（見つけた tick に立ち、いなくなった tick に下りる）
    Target,
    /// ラマ: 人か、唾を吐くモブを狙っている間
    Spit,
    /// 雪だるま: 雪玉を投げる敵がいる間
    Snow,
    /// 氷を投げるフロストバイト・トライデントを投げるドラウンド: 投げる方の間
    Throw,
    /// ウィッチ: 狙っていて、薬を飲んでいない間
    Witch,
    /// クロスボウ: 込め終わった次の tick から、撃つまで
    Crossbow,
    /// ブレイズ: 狙っていて、殴る方でない間
    Blaze,
}

/// 陸に上がった時の跳ね方（水の外で着くたびに ai::flop）。BDS 1.26.70.3 で毎 tick の位置を読んだ（12/24 bp/KaroSn1）。
/// どの種類も、残っている速さに足す（横は ±side のくじ。足す前の横の速さは、いつも 1 tick に ×0.91 で減る）。
/// 魚は重力の印が無く、宙にいる間だけ 1 tick に 0.1 ずつ落ちる（上へ 0.5 → 高さ 1.5・12 tick ごと）。イルカとオタマジャクシはふつうの重力と
/// 両方（6 tick・9 tick ごと）。着いて止まっている間の上下の速さは −0.0784 なので、2 回目からは 0.4216・0.7216 で跳ぶ
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Flop {
    pub up: f32,
    pub side: f32,
    /// ふつうの重力も効くか
    heavy: bool,
}

impl Flop {
    const FISH: Flop = Flop { up: 0.5, side: 0.2, heavy: false };
    const DOLPHIN: Flop = Flop { up: 0.5, side: 0.2, heavy: true };
    const TADPOLE: Flop = Flop { up: 0.8, side: 0.1, heavy: true };

    /// 水の外で、動いたあとの上下の速さ（grounded は、いま着いているか）
    pub(super) fn fall(&self, v: f32, grounded: bool) -> f32 {
        let v = if self.heavy { (v - 0.08) * 0.98 } else { v };
        (if grounded { v } else { v - 0.1 }).max(-3.92)
    }
}

/// 種類ごとの決まり（MobDef の signs。毎 tick 名前を比べないように、表を作る時に決める）
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Signs {
    aim: Aim,
    /// 怒り（25）を立てる種類: 相手がいなくなってからも残る秒の幅。(0, 0) は、いなくなったら下りる
    mad: Option<(u16, u16)>,
    /// 子は怒らない
    adult: bool,
    /// 怒っている間、2〜5 秒ごとに声（angry）を出す（minecraft:angry の angry_sound・sound_interval）
    growl: bool,
    /// 溶岩の外で震える
    cold: bool,
    /// 噛みつきの溜め（ravager.rs）
    pub(super) bite: bool,
    /// 陸で跳ねる（ガーディアンは guardian.rs）
    pub(super) flop: Option<Flop>,
    /// いつも立っている印（0〜63・64〜127）
    always: [i64; 2],
    /// 立てない重力の印（魚は 49 が無い）
    light: bool,
    /// いつもの鳴き声が様子で変わる（ambient::mood。キツネとミツバチは自分の tick が決める）
    voiced: bool,
}

/// 番号 → [0〜63, 64〜127]
const fn bits<const N: usize>(l: [u32; N]) -> [i64; 2] {
    let mut v = [0i64; 2];
    let mut i = 0;
    while i < N {
        v[(l[i] / 64) as usize] |= 1i64 << (l[i] % 64);
        i += 1;
    }
    v
}

/// 種類の決まり。いつも立っている印は、AddActor と SetActorData の全部に入っていた物（12/24 bp/KaroSn1）
pub(super) fn of(id: &str) -> Signs {
    let z = Signs::default();
    let mad = |lo, hi| Signs { mad: Some((lo, hi)), ..z };
    match id.strip_prefix("minecraft:").unwrap_or("") {
        "skeleton" | "stray" | "bogged" | "parched" => Signs { aim: Aim::Target, ..z },
        // 浮いているのに重力の印がある（コウモリ・ガスト・シュルカー）。21 は飛ぶ・121 は体に乗れる
        "ghast" => Signs { aim: Aim::Target, always: bits([21, 49]), ..z },
        "shulker" => Signs { aim: Aim::Target, always: bits([49, 121]), ..z },
        "bat" => Signs { always: bits([21, 49]), ..z },
        "allay" => Signs { always: bits([21]), voiced: true, ..z },
        "armadillo" | "breeze" | "creaking" | "evocation_illager" | "happy_ghast" | "warden" => Signs { voiced: true, ..z },
        "llama" | "trader_llama" => Signs { aim: Aim::Spit, ..mad(0, 0) },
        "snow_golem" => Signs { aim: Aim::Snow, ..z },
        "frostbite" | "drowned" => Signs { aim: Aim::Throw, ..z },
        "witch" => Signs { aim: Aim::Witch, voiced: true, ..z },
        "blaze" => Signs { aim: Aim::Blaze, ..z },
        "pillager" => Signs { aim: Aim::Crossbow, voiced: true, ..z },
        // 81 は扉を開ける。怒りの長さは entities/*.json の minecraft:angry
        "piglin" => Signs { aim: Aim::Crossbow, growl: true, adult: true, always: bits([81]), ..mad(0, 0) },
        "piglin_brute" => Signs { growl: true, always: bits([81]), ..mad(0, 0) },
        "hoglin" => Signs { growl: true, adult: true, ..mad(10, 10) },
        "zoglin" => Signs { growl: true, ..mad(10, 10) },
        "vindicator" => Signs { voiced: true, ..mad(0, 0) },
        "bee" => Signs { always: bits([21]), ..mad(25, 25) },
        // 重力の印は、飛んでいない間だけ（fly::heavy）
        "parrot" => Signs { always: bits([21]), ..z },
        "spider" | "cave_spider" => mad(7, 13),
        "dolphin" => Signs { flop: Some(Flop::DOLPHIN), ..mad(25, 25) },
        "zombie_pigman" => mad(25, 25),
        "nautilus" | "zombie_nautilus" => mad(20, 20),
        "silverfish" => mad(0, 0),
        // 54 は、入れ物をほかの人に見せない（ContainerPrivate）
        "panda" => Signs { adult: true, always: bits([54]), ..mad(0, 0) },
        "villager_v2" => Signs { always: bits([54, 81]), ..z },
        "copper_golem" => Signs { always: bits([81]), ..z },
        // 生まれつき懐いている（28）。鞍なしで操れて、溜めて跳べる（44・45）。ride::born_tame
        "camel_husk" => Signs { always: bits([28]), ..z },
        "skeleton_horse" => Signs { always: bits([28, 44, 45]), ..z },
        "strider" => Signs { cold: true, ..z },
        "ravager" => Signs { bite: true, voiced: true, ..z },
        "cod" | "salmon" | "tropicalfish" | "pufferfish" => Signs { light: true, flop: Some(Flop::FISH), ..z },
        "tadpole" => Signs { flop: Some(Flop::TADPOLE), ..z },
        _ => z,
    }
}

/// いつも立っている印（FlagsOne に足す分）。gravity は体の動きの表の値（魚は、落ちるが印は無い）
pub(super) fn fixed(d: &MobDef) -> i64 {
    let s = &d.signs;
    s.always[0] | (((d.gravity && !s.light) as i64) << 49)
}

/// 同じく FlagsTwo に足す分
pub(super) fn fixed2(d: &MobDef) -> i64 {
    d.signs.always[1]
}

fn has(m: &Mob, bit: u32) -> bool {
    if bit < 64 { m.ai.x.lo >> bit & 1 != 0 } else { m.ai.x.hi >> (bit - 64) & 1 != 0 }
}

/// 毎 tick（mobs::tick から、考えたあと）
pub(super) fn tick(m: &mut Mob, t: &mut Terrain, sh: &Shared, rng: &mut Rng, out: &mut Outbox) {
    // 嫌いなモブ・人から離れて走っている間（avoid.rs。12/24: ネコは走り始めに立ち、着いて下りた）
    let away = m.ai.x.scared == 2;
    if away != has(m, F_AVOIDING) {
        set_flag(m, F_AVOIDING, away);
    }
    let s = m.def().signs;
    if s.voiced {
        let v = ambient::mood(m);
        ambient::shift(m, v);
    }
    if s.aim == Aim::Never && s.mad.is_none() && !s.cold && !s.bite {
        return;
    }
    let on = m.ai.target.is_some();
    if s.aim != Aim::Never {
        let aim = match s.aim {
            Aim::Never => false,
            Aim::Target => on,
            Aim::Spit => on || m.ai.x.prey.is_some(),
            Aim::Snow => m.ai.x.spot.is_some(),
            Aim::Throw => on && ai::throws(m, sh),
            Aim::Witch => on && !witch::drinking(m),
            Aim::Crossbow => on && m.ai.xb_loaded && m.ai.xb == 0,
            Aim::Blaze => on && !m.ai.x.flag,
        };
        set_flag(m, F_AIMING, aim);
    }
    if let Some((lo, hi)) = s.mad.filter(|_| !(s.adult && m.is_baby())) {
        anger(m, on || m.ai.x.prey.is_some(), lo, hi, rng);
        let mad = m.ai.x.mad > m.age;
        set_flag(m, F_ANGRY, mad);
        if s.growl && mad && m.age >= m.ai.x.growl {
            m.ai.x.growl = m.age + rng.range(40, 100) as u64;
            send_to(out, &m.viewers, &voice(m, "angry"));
        }
    }
    if s.cold {
        // strider.json の detect_suffocating: 自分が溶岩に居らず、乗っている相手も溶岩に居なければ震える。KDS のストライダーは溶岩の面で上下するので、
        // 足元の少し下も見る（ride.rs と同じ）。親に乗っている子は、親の足元まで見る
        let low = if m.mount.is_some() { 4 } else { 1 };
        let warm = (0..=low).any(|k| physics::in_lava(t, sh, [m.pos[0], m.pos[1] - 0.5 * k as f32, m.pos[2]]));
        set_flag(m, F_SHAKING, !warm);
    }
    if s.bite {
        let bite = ravager::biting(m);
        set_flag(m, F_BITING, bite);
    }
}

/// 傷つくたびの、種類ごとの印と音（Mob::hurt から。倒れる傷でも出る）。lost は減った量。BDS 1.26.70.3 12/24 bp/KaroSn1:
/// - イカ・発光イカ: 墨（ActorEvent 15）
/// - アイアンゴーレム: ひびの見た目が変わる傷で irongolem.crack（体の真ん中）。/kill で倒れた時も 1 回。ひびの境は残りの 3/4・1/2・1/4
///   （Java の IronGolem.Crackiness と同じとみる）
pub(super) fn hurt(m: &Mob, lost: f32, out: &mut Outbox) {
    match m.def().id.as_str() {
        "minecraft:squid" | "minecraft:glow_squid" => send_to(out, &m.viewers, &pk::actor_event(m.rid, 15, 0)),
        "minecraft:iron_golem" => {
            let max = m.max_hp();
            if cracks(m.health / max) != cracks((m.health + lost) / max) {
                send_to(out, &m.viewers, &said(m, "irongolem.crack", m.center()));
            }
        }
        _ => {}
    }
}

/// ひびの段（残りの体力の割合から）
fn cracks(left: f32) -> u8 {
    [0.75, 0.5, 0.25].iter().filter(|&&k| left < k).count() as u8
}

/// 怒りの終わり（x.mad。age）を進める: 相手がいる間は続き、いなくなってから lo〜hi 秒で切れる
fn anger(m: &mut Mob, on: bool, lo: u16, hi: u16, rng: &mut Rng) {
    let (age, x) = (m.age, &mut m.ai.x);
    if on {
        if x.mad <= age {
            // 最初の声は、狙い始めの声（mob.warning）と同じ tick から 3 tick 後まで
            x.growl = age + rng.range(0, 3) as u64;
        }
        x.mad = u64::MAX;
    } else if x.mad == u64::MAX {
        x.mad = age + rng.range(lo as i32 * 20, hi as i32 * 20) as u64;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn golem_cracks() {
        assert_eq!([1.0, 0.75, 0.74, 0.5, 0.49, 0.25, 0.2, 0.0, -1.0].map(cracks), [0, 0, 1, 1, 2, 2, 3, 3, 3]);
    }

    /// 跳んでから次に着くまでの tick（先に動いて、そのあと速さを変える）と、いちばん高い所
    fn hop(f: Flop, first: bool) -> (u32, f32) {
        let rest = if first { 0.0 } else { f.fall(0.0, true) };
        let (mut v, mut y, mut top, mut n) = (rest + f.up, 0.0f32, 0.0f32, 0);
        loop {
            y += v;
            n += 1;
            if y <= 1e-3 {
                return (n, top);
            }
            top = top.max(y);
            v = f.fall(v, false);
        }
    }

    #[test]
    fn hops_like_bds() {
        // BDS で読んだ周期は、魚 12・イルカ 6・オタマジャクシ 9 tick（着いた次の tick に跳ぶので、宙にいるのは 1 少ないか同じ）
        let (n, top) = hop(Flop::FISH, false);
        assert!((11..=12).contains(&n) && (top - 1.5).abs() < 0.01, "魚 {n} {top}");
        let (n, top) = hop(Flop::DOLPHIN, false);
        assert!((5..=6).contains(&n) && (top - 0.708).abs() < 0.01, "イルカ {n} {top}");
        let (n, top) = hop(Flop::TADPOLE, false);
        assert!((8..=9).contains(&n) && (top - 1.745).abs() < 0.01, "オタマジャクシ {n} {top}");
        // 出て最初の 1 回だけ高い
        assert!(hop(Flop::DOLPHIN, true).1 > hop(Flop::DOLPHIN, false).1);
    }

    #[test]
    fn flag_words() {
        assert_eq!(bits([0, 63, 64, 121]), [1 | i64::MIN, 1 | 1 << 57]);
        assert_eq!(of("minecraft:shulker").always, [1 << 49, 1 << 57]);
        assert_eq!(of("karo:skeleton"), Signs::default());
        assert_eq!(of("minecraft:cow"), Signs::default());
        // 公式のリソースパックが絵に使う物
        assert!(of("minecraft:vindicator").mad.is_some() && of("minecraft:bee").mad.is_some());
        for n in ["skeleton", "stray", "bogged", "parched"] {
            assert!(of(&format!("minecraft:{n}")).aim == Aim::Target);
        }
    }
}
