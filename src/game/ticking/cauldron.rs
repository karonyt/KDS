//! 大釜: バケツ（水・溶岩・粉雪）を入れる・すくう、ガラス瓶で水を汲む・水入り瓶を注ぐ、鍾乳石のしずく。
//! 状態は fill_level（0〜6。瓶 1 本 = 2）と cauldron_liquid（water・lava・powder_snow）。
//! ブロックエンティティ（id Cauldron・Items・PotionId −1・PotionType −1）は BDS と同じく変えるたびに送る。
//!
//! BDS 1.26.70.3 で撮ったもの（12/9。鍾乳石のしずく。ランダム tick を上げて）:
//! - 水: 1 回で 2 目盛り（3 回で満杯）。LevelEvent 3506（位置は水面: y + 0.375 + 目盛り × 0.125）・UpdateBlock・
//!   ブロックエンティティ・音 cauldron_drip.water.pointed_dripstone。満杯なら何も起きない。
//! - 溶岩: 空のときだけ満杯（6）に。LevelEvent 3512（y + 1.125）・音 cauldron_drip.lava.pointed_dripstone。
//! - どちらも data は −1087090343 だった（そのまま送る）。
//! バケツ・瓶は BDS で撮れていない（gt-join の右クリックが BDS に通らない）。量と入れ替わる物は Bedrock の決まり
//! （水に溶岩・溶岩に水を入れると 3501 で空になる）。染める・ポーションを入れる・中の人が消火されるのは、まだ無い。
use super::Tk;
use crate::game::blocks::state::{self, V};

pub fn is(tk: &Tk, r: u32) -> bool {
    state::short(&tk.sh.blocks, r) == "cauldron"
}

/// (中身, 量)
fn content(tk: &Tk, r: u32) -> (&'static str, i32) {
    let b = &tk.sh.blocks;
    let liq = match state::get_s(b, r, "cauldron_liquid") {
        Some("lava") => "lava",
        Some("powder_snow") => "powder_snow",
        _ => "water",
    };
    (liq, state::get_i(b, r, "fill_level").unwrap_or(0))
}

fn set(tk: &mut Tk, p: [i32; 3], r: u32, liq: &'static str, lvl: i32) {
    let nr = state::set(&tk.sh.blocks, r, &[("fill_level", V::I(lvl)), ("cauldron_liquid", V::S(liq))]);
    tk.set(p, nr);
    if let Some(pk) = crate::game::blocks::cauldron_be(tk.sh, p) {
        tk.send_near(p, pk);
    }
}

/// 大釜の出来事（LevelEvent。音と粒はクライアントが出す）: 3501 爆ぜる・3506/3507 水を入れる/取る・
/// 3512/3513 溶岩・3514/3515 粉雪。位置は中身の面の高さ
fn ev(tk: &mut Tk, p: [i32; 3], id: i32, lvl: i32) {
    let at = [p[0] as f32 + 0.5, p[1] as f32 + 0.375 + lvl as f32 * 0.125, p[2] as f32 + 0.5];
    tk.send_near(p, crate::proto::packets::level_event(id, at, -1087090343));
}

/// 雨・雪に当たっているか: Some(中身)。地上の世界で降っていて、真上に空が見え、空か同じ中身で満杯でないとき。
/// 凍ったバイオーム（タグ frozen）では粉雪がたまる。
fn rained(tk: &mut Tk, p: [i32; 3], r: u32) -> Option<&'static str> {
    if crate::game::dim::current() != 0 || !tk.sh.ws.weather.lock().unwrap().rain {
        return None;
    }
    let (liq, lvl) = content(tk, r);
    if lvl >= 6 || !super::light::sees_sky(tk, [p[0], p[1] + 1, p[2]]) {
        return None;
    }
    let snow = crate::game::mobs::spawn::biome_tags_at(tk.sh, p).is_some_and(|t| t.iter().any(|x| x == "frozen"));
    let mine = if snow { "powder_snow" } else { "water" };
    (lvl == 0 || liq == mine).then_some(mine)
}

/// 雨がたまるのを待たせる。BDS 1.26.70.3 で測った速さ: 雨の中の 5 つが 50 秒で計 19 目盛り（1 つあたり平均 13 秒 ≈ 毎 tick 1/256。
/// チャンクごとに毎 tick 1 列を選んでいるらしい）。ランダム tick の速さ（1 なら 205 秒に 1 回）では遅すぎるので、
/// 平均 256 tick の待ちを予約 tick で入れる。待たせ始めるのは、置かれた・中身が変わった・ランダム tick が来た、のどれか
/// （なので降り始めてから最初の 1 目盛りまでは、最大で数分遅れる）。屋根のある大釜はたまらない（BDS でも同じ）。
pub fn arm(tk: &mut Tk, p: [i32; 3], r: u32) {
    if tk.q.furthest.get(&(p, r)).is_some_and(|&t| t > tk.now) || rained(tk, p, r).is_none() {
        return;
    }
    let u = tk.rng.f32().max(1e-6);
    tk.schedule(p, r, 1 + (-u.ln() * 256.0) as u64);
}

/// 待ちが明けた: 1 目盛りたまる（UpdateBlock だけ。BDS は音も粒も出さない）。次の待ちは、変わったことで arm が入れる
pub fn rain_tick(tk: &mut Tk, p: [i32; 3], r: u32) {
    let Some(liq) = rained(tk, p, r) else { return };
    let (_, lvl) = content(tk, r);
    let nr = state::set(&tk.sh.blocks, r, &[("fill_level", V::I(lvl + 1)), ("cauldron_liquid", V::S(liq))]);
    tk.set(p, nr);
}

/// 鍾乳石のしずくが大釜に入る。入ったら true
pub fn drip(tk: &mut Tk, p: [i32; 3], lava: bool) -> bool {
    let r = tk.get(p);
    let (liq, lvl) = content(tk, r);
    let at = |h: f32| [p[0] as f32 + 0.5, p[1] as f32 + h, p[2] as f32 + 0.5];
    if lava {
        if lvl != 0 {
            return false;
        }
        tk.send_near(p, crate::proto::packets::level_event(3512, at(1.125), -1087090343));
        set(tk, p, r, "lava", 6);
        tk.sound("cauldron_drip.lava.pointed_dripstone", p);
    } else {
        if lvl >= 6 || (lvl > 0 && liq != "water") {
            return false;
        }
        let n = (lvl + 2).min(6);
        tk.send_near(p, crate::proto::packets::level_event(3506, at(0.375 + n as f32 * 0.125), -1087090343));
        set(tk, p, r, "water", n);
        tk.sound("cauldron_drip.water.pointed_dripstone", p);
    }
    true
}

/// 大釜に物を使う。使えたら Some(手の物が入れ替わる先)。使えなければ None（何も起きない）
pub fn use_item(tk: &mut Tk, p: [i32; 3], item: &str, meta: u32) -> Option<Option<&'static str>> {
    let r = tk.get(p);
    let (liq, lvl) = content(tk, r);
    match item {
        "water_bucket" | "lava_bucket" => {
            let mine = if item == "water_bucket" { "water" } else { "lava" };
            if lvl > 0 && liq != mine && liq != "powder_snow" {
                // 水と溶岩が混ざると、音がして空になる
                set(tk, p, r, "water", 0);
                ev(tk, p, 3501, lvl);
            } else {
                set(tk, p, r, mine, 6);
                ev(tk, p, if mine == "water" { 3506 } else { 3512 }, 6);
            }
            Some(Some("bucket"))
        }
        "powder_snow_bucket" => {
            set(tk, p, r, "powder_snow", 6);
            ev(tk, p, 3514, 6);
            Some(Some("bucket"))
        }
        "bucket" if lvl == 6 => {
            let (ni, id) = match liq {
                "lava" => ("lava_bucket", 3513),
                "powder_snow" => ("powder_snow_bucket", 3515),
                _ => ("water_bucket", 3507),
            };
            set(tk, p, r, "water", 0);
            ev(tk, p, id, 6);
            Some(Some(ni))
        }
        "glass_bottle" if liq == "water" && lvl >= 2 => {
            set(tk, p, r, "water", lvl - 2);
            ev(tk, p, 3507, lvl);
            Some(Some("potion"))
        }
        // 水入り瓶（potion の 0）
        "potion" if meta == 0 && (lvl == 0 || liq == "water") && lvl < 6 => {
            set(tk, p, r, "water", (lvl + 2).min(6));
            ev(tk, p, 3506, (lvl + 2).min(6));
            Some(Some("glass_bottle"))
        }
        _ => None,
    }
}
