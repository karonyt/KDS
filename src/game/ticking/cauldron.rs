//! 大釜: バケツ（水・溶岩・粉雪）を入れる・すくう、ガラス瓶で水を汲む・水入り瓶を注ぐ、鍾乳石のしずく、
//! 染料で水を染める・革の装備を染める/洗う、ポーションを入れる/汲む、矢に効能を付ける。
//! 状態は fill_level（0〜6。瓶 1 本 = 2）と cauldron_liquid（water・lava・powder_snow）。ポーションは水の扱い。
//! ブロックエンティティ（id Cauldron・Items・PotionId・PotionType・染めた水なら CustomColor）は BDS と同じく変えるたびに送る。
//!
//! BDS 1.26.70.3 で撮ったもの（12/9。鍾乳石のしずく。ランダム tick を上げて）:
//! - 水: 1 回で 2 目盛り（3 回で満杯）。LevelEvent 3506（位置は水面: y + 0.375 + 目盛り × 0.125）・UpdateBlock・
//!   ブロックエンティティ・音 cauldron_drip.water.pointed_dripstone。満杯なら何も起きない。
//! - 溶岩: 空のときだけ満杯（6）に。LevelEvent 3512（y + 1.125）・音 cauldron_drip.lava.pointed_dripstone。
//! - どちらも data は −1087090343 だった（そのまま送る）。
//!
//! BDS 1.26.70.3 で撮ったもの（12/9 夜。gt-join-2670 の「!use」= PlayerAuthInput の中のクリックで、物を大釜に使った）:
//! - 染料（水の大釜）: 目盛りはそのまま、ブロックエンティティに CustomColor（ARGB）。染料 1 つ減る。LevelEvent 3508
//!   （data = 新しい色・位置は水面）。もう染めてあれば、色は今の色と染料の色の平均（赤 B02E26 + 青 3C44AA → 763968）。
//!   ラピスラズリは染料にならない。
//! - 革の装備・狼の鎧を染めた水に: 目盛り −1、物に customColor（前の色は上書き。混ざらない）、LevelEvent 3502（data = 色）。
//! - 染めた装備をふつうの水に: 目盛り −1、customColor が消える、LevelEvent 3503。染めていない装備は何も起きない。
//! - 染めたシュルカーボックスを水に: 目盛り −1、undyed_shulker_box に、LevelEvent 9819。
//! - ガラス瓶を水（染めた水も）に: 目盛り −2、水入り瓶、LevelEvent 3507（data = 染めた色。位置は取る前の水面）、音 bottle.fill。
//!   目盛り 1 では何も起きない。
//! - ポーション（スプラッシュ・残留も）を空の大釜に: 目盛り 2、PotionId = 番号・PotionType = 0/1/2、瓶はガラス瓶に、
//!   LevelEvent 3504（data = ポーションの色・位置は入れた後の面）、音 bottle.empty。同じ番号なら +2（満杯なら何も起きない。
//!   満杯のふつうの治癒にスプラッシュの治癒も、何も起きなかった）。
//! - ガラス瓶をポーションの大釜に: 目盛り −2、入っていた種類のポーション、LevelEvent 3505（data = 色・位置は取る前の面）、
//!   音 bottle.fill。空になると PotionId −1（PotionType は残る）。
//! - 水の大釜（染めた水も）にポーション・ポーションの大釜に別の番号のポーションや水バケツ: LevelEvent 3501
//!   （位置は底 y + 0.375・data は染めた色）で空になり、瓶はガラス瓶・バケツは空のバケツに。瓶なら音 bottle.empty。
//! - 満杯のポーションの大釜に空のバケツ: 何も起きない。
//! - 矢をポーションの大釜に: 効能付きの矢（aux = 番号 + 1）になる。出来事も音も無い。入る本数は目盛り 1〜3 で 16・4 で 32・
//!   5 で 48・6 で 64。残りの量（入る本数 − 染めた本数）が 16 未満なら空に、あとは 16 ごとに目盛り 3・4・5 に下がる
//!   （満杯に 10 本 → 5、16 本 → 5、40 本 → 3、64 本 → 0。4 に 20 本 → 0。5 に 1 本 → 4）。
//!   手の矢が入る本数より多ければ、染まった分は持ち物に入り、残りは手に残る。
//! - ポーションの 1〜4 番（ありふれた・濃厚な・奇妙な）は、空の大釜に使っても何も起きない。
//! - data は、色の無いときは −1087090343 だった（そのまま送る）。
//! - バケツ: 空の大釜に水 3506・溶岩 3512・粉雪 3514（位置は y + 1.125）で満杯。満杯からすくうと 3507・3513・3515 で空。
//!   満杯でなければすくえない。音のパケットは無い（出来事でクライアントが鳴らす）。
//!   溶岩に水・水に溶岩・粉雪に水のバケツは 3501 で空になる（バケツは空に）。溶岩にポーションも 3501。
//!   染めた水（目盛り 3）に水バケツ: 満杯になり、色は消える。
//! - 水入り瓶: +2（3506・音 bottle.empty）。満杯でも瓶は空になる（出来事と音が出て、6 のまま）。
//!   ポーションの大釜に水入り瓶は 3501 で空（このときは瓶の音が無い）。ポーションの大釜に染料は何も起きない。
//! 撮れていない（決まりから推測）: 水・溶岩の大釜に粉雪のバケツ（爆ぜるとした）、染めた水に水入り瓶（色は残るとした）、
//! 旗を洗う（まだ無い）。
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
    put(tk, p, r, liq, lvl, None);
}

/// 中身を変える。brew があればブロックエンティティのポーション・色も書き換える（blocks::cauldron_brew と同じ並び）
fn put(tk: &mut Tk, p: [i32; 3], r: u32, liq: &'static str, lvl: i32, brew: Option<(i16, i16, Option<i32>)>) {
    let nr = state::set(&tk.sh.blocks, r, &[("fill_level", V::I(lvl)), ("cauldron_liquid", V::S(liq))]);
    tk.set(p, nr);
    if let Some(pk) = crate::game::blocks::cauldron_be_with(tk.sh, p, brew) {
        tk.send_near(p, pk);
    }
}

/// 色の無いときの出来事の data（BDS が送ってきた値）
const NO_COLOR: i32 = -1087090343;

/// 大釜の出来事（LevelEvent。音と粒はクライアントが出す）: 3501 爆ぜる・3502 装備を染める・3503 装備を洗う・
/// 3504/3505 ポーションを入れる/取る・3506/3507 水を入れる/取る・3508 染料を入れる・3512/3513 溶岩・3514/3515 粉雪・
/// 9819 シュルカーボックスを洗う。位置は中身の面の高さ（目盛り lvl）、data は色
fn ev(tk: &mut Tk, p: [i32; 3], id: i32, lvl: i32, data: i32) {
    let at = [p[0] as f32 + 0.5, p[1] as f32 + 0.375 + lvl as f32 * 0.125, p[2] as f32 + 0.5];
    tk.send_near(p, crate::proto::packets::level_event(id, at, data));
}

/// 染料の色（ARGB）。BDS 1.26.70.3 で 16 色を水の大釜に入れて採った（白だけ Java 版の F9FFFE と違う）。
/// イカスミ・骨粉・カカオ豆・ラピスラズリは染料にならない
pub fn dye_color(item: &str) -> Option<i32> {
    let c: u32 = match item {
        "white_dye" => 0xF0F0F0,
        "orange_dye" => 0xF9801D,
        "magenta_dye" => 0xC74EBD,
        "light_blue_dye" => 0x3AB3DA,
        "yellow_dye" => 0xFED83D,
        "lime_dye" => 0x80C71F,
        "pink_dye" => 0xF38BAA,
        "gray_dye" => 0x474F52,
        "light_gray_dye" => 0x9D9D97,
        "cyan_dye" => 0x169C9C,
        "purple_dye" => 0x8932B8,
        "blue_dye" => 0x3C44AA,
        "brown_dye" => 0x835432,
        "green_dye" => 0x5E7C16,
        "red_dye" => 0xB02E26,
        "black_dye" => 0x1D1D21,
        _ => return None,
    };
    Some((0xFF00_0000 | c) as i32)
}

/// 2 つの色の平均（色ごと。BDS: 赤 + 青 = 763968）
fn mix(a: i32, b: i32) -> i32 {
    let (a, b) = (a as u32, b as u32);
    let ch = |s: u32| (((a >> s) & 255) + ((b >> s) & 255)) / 2;
    (0xFF00_0000 | ch(16) << 16 | ch(8) << 8 | ch(0)) as i32
}

/// 染められる物（革の装備・革の馬鎧・狼の鎧）
fn dyeable(item: &str) -> bool {
    matches!(item, "leather_helmet" | "leather_chestplate" | "leather_leggings" | "leather_boots" | "leather_horse_armor" | "wolf_armor")
}

/// 大釜に使うと何かが起きうる物（use_item.rs が大釜へ回す）
pub fn takes(item: &str) -> bool {
    matches!(item, "bucket" | "water_bucket" | "lava_bucket" | "powder_snow_bucket" | "glass_bottle" | "potion" | "splash_potion" | "lingering_potion" | "arrow")
        || dyeable(item)
        || dye_color(item).is_some()
        || (item.ends_with("_shulker_box") && item != "undyed_shulker_box")
}

/// 矢を入れたあとの目盛り: (染まる本数, 新しい目盛り)。入る本数は目盛り 1〜3 で 16・4 で 32・5 で 48・6 で 64
fn tip_arrows(count: i32, lvl: i32) -> (i32, i32) {
    let cap = 16 * (lvl - 2).max(1);
    let n = count.min(cap);
    let rest = cap - n;
    (n, if rest >= 16 { rest / 16 + 2 } else { 0 })
}

/// 大釜に物を使った結果: 手の物をどうするか（use_item.rs が持ち物に当てる）
#[derive(Debug, PartialEq)]
pub enum Used {
    /// 手の物 1 つが、この物（名前・aux）に入れ替わる（バケツ・瓶）
    Swap(&'static str, u32),
    /// 手の物を 1 つ減らす（染料）
    Consume,
    /// 手の物の色（NBT の customColor）を付ける・外す（革の装備・狼の鎧）
    Color(Option<i32>),
    /// 手の物が別の物になる。NBT はそのまま（染めたシュルカーボックスを洗う）
    Become(&'static str),
    /// 手の矢のうち n 本が効能付き（aux）になる
    Tip(u8, u32),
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

/// 大釜に物を使う。使えたら Some(手の物をどうするか)。使えなければ None（何も起きない）。
/// item は名前（minecraft: なし）、meta は aux、count は手の数、dyed は手の物に色（customColor）があるか
pub fn use_item(tk: &mut Tk, p: [i32; 3], item: &str, meta: u32, count: u8, dyed: bool) -> Option<Used> {
    let r = tk.get(p);
    let (liq, lvl) = content(tk, r);
    let (potion, kind, color) = crate::game::blocks::cauldron_brew(tk.sh, p);
    let water = liq == "water" && lvl > 0;
    // ポーションが入っている（番号）・染めた水の色
    let brew = (water && potion >= 0).then_some(potion as u32);
    let color = if water && brew.is_none() { color } else { None };
    let tint = color.unwrap_or(NO_COLOR);
    // 爆ぜて空になる（水とポーション・別のポーション・水と溶岩）
    let burst = |tk: &mut Tk| {
        ev(tk, p, 3501, 0, tint);
        set(tk, p, r, "water", 0);
    };
    match item {
        "water_bucket" | "lava_bucket" => {
            let mine = if item == "water_bucket" { "water" } else { "lava" };
            if brew.is_some() || (lvl > 0 && liq != mine) {
                burst(tk);
            } else {
                // 染めた水に水を足すと、色は消える
                put(tk, p, r, mine, 6, Some((-1, kind, None)));
                ev(tk, p, if mine == "water" { 3506 } else { 3512 }, 6, NO_COLOR);
            }
            Some(Used::Swap("bucket", 0))
        }
        "powder_snow_bucket" => {
            if lvl > 0 && liq != "powder_snow" {
                burst(tk);
            } else {
                set(tk, p, r, "powder_snow", 6);
                ev(tk, p, 3514, 6, NO_COLOR);
            }
            Some(Used::Swap("bucket", 0))
        }
        "bucket" if lvl == 6 && brew.is_none() => {
            let (ni, id) = match liq {
                "lava" => ("lava_bucket", 3513),
                "powder_snow" => ("powder_snow_bucket", 3515),
                _ => ("water_bucket", 3507),
            };
            ev(tk, p, id, 6, tint);
            set(tk, p, r, "water", 0);
            Some(Used::Swap(ni, 0))
        }
        "glass_bottle" if water && lvl >= 2 => {
            let out = match brew {
                Some(id) => {
                    ev(tk, p, 3505, lvl, potion_color(id));
                    Used::Swap(["potion", "splash_potion", "lingering_potion"][kind.clamp(0, 2) as usize], id)
                }
                None => {
                    ev(tk, p, 3507, lvl, tint);
                    Used::Swap("potion", 0)
                }
            };
            set(tk, p, r, "water", lvl - 2);
            tk.sound("bottle.fill", p);
            Some(out)
        }
        // 水入り瓶（potion の 0）
        "potion" if meta == 0 => {
            if brew.is_some() {
                // ポーションに水: 爆ぜて空に。BDS はこのときだけ瓶の音を出さない
                burst(tk);
                return Some(Used::Swap("glass_bottle", 0));
            }
            if lvl == 0 || liq == "water" {
                // 満杯でも瓶は空になる（BDS: 出来事と音が出て、目盛りは 6 のまま）
                let n = (lvl + 2).min(6);
                // 空の大釜に入れるときは、前のポーションの種類（PotionType）だけ残っていても、水になる
                put(tk, p, r, "water", n, Some((-1, kind, color)));
                ev(tk, p, 3506, n, tint);
            } else {
                return None;
            }
            tk.sound("bottle.empty", p);
            Some(Used::Swap("glass_bottle", 0))
        }
        "potion" | "splash_potion" | "lingering_potion" if brewable(meta) => {
            let k: i16 = match item {
                "potion" => 0,
                "splash_potion" => 1,
                _ => 2,
            };
            match brew {
                // 同じ番号: 足す（満杯なら何も起きない）
                Some(id) if id == meta => {
                    if lvl >= 6 {
                        return None;
                    }
                    let n = (lvl + 2).min(6);
                    set(tk, p, r, "water", n);
                    ev(tk, p, 3504, n, potion_color(meta));
                }
                None if lvl == 0 => {
                    put(tk, p, r, "water", 2, Some((meta as i16, k, None)));
                    ev(tk, p, 3504, 2, potion_color(meta));
                }
                // 水・染めた水・溶岩・別のポーション: 爆ぜて空になる
                _ => burst(tk),
            }
            tk.sound("bottle.empty", p);
            Some(Used::Swap("glass_bottle", 0))
        }
        "arrow" if meta == 0 => {
            let id = brew?;
            let (n, left) = tip_arrows(count as i32, lvl);
            set(tk, p, r, "water", left);
            Some(Used::Tip(n as u8, id + 1))
        }
        _ if water && brew.is_none() => {
            if let Some(d) = dye_color(item) {
                let c = color.map_or(d, |c| mix(c, d));
                ev(tk, p, 3508, lvl, c);
                // 目盛りは変わらないので、そのままだとクライアントは水の色を描き直さない（何か動くまで前の色のまま。12/14）。
                // BDS 1.26.70.3 も 1 目盛り下げた形 → 元の形の UpdateBlock を続けて送り、そのあとブロックエンティティを送る
                let low = state::set(&tk.sh.blocks, r, &[("fill_level", V::I(lvl - 1))]);
                tk.send_near(p, super::update_block(p, low, 0));
                tk.send_near(p, super::update_block(p, r, 0));
                put(tk, p, r, "water", lvl, Some((-1, kind, Some(c))));
                Some(Used::Consume)
            } else if dyeable(item) && (color.is_some() || dyed) {
                // 染めた水なら染まる（前の色は上書き）。ふつうの水なら色が落ちる
                ev(tk, p, if color.is_some() { 3502 } else { 3503 }, lvl - 1, tint);
                set(tk, p, r, "water", lvl - 1);
                Some(Used::Color(color))
            } else if item.ends_with("_shulker_box") && item != "undyed_shulker_box" {
                ev(tk, p, 9819, lvl - 1, NO_COLOR);
                set(tk, p, r, "water", lvl - 1);
                Some(Used::Become("undyed_shulker_box"))
            } else {
                None
            }
        }
        _ => None,
    }
}

/// ポーションの色（RGB。番号順）。BDS 1.26.70.3 で 5〜46 番を空の大釜に入れ、LevelEvent 3504 の data を採った。
/// 効果の色そのまま（亀の甲羅の 37〜39 は鈍化の色）。0 は水、1〜4（ありふれた・濃厚な・奇妙な）は大釜に入らない
const POTION_COLORS: [u32; 47] = [
    0, 0, 0, 0, 0, 0xC2FF66, 0xC2FF66, 0xF6F6F6, 0xF6F6F6, 0xFDFF84, 0xFDFF84, 0xFDFF84, 0xFF9900, 0xFF9900, 0x33EBFF, 0x33EBFF, 0x33EBFF, 0x8BAFE0, 0x8BAFE0, 0x98DAC0, 0x98DAC0, 0xF82423, 0xF82423, 0xA9656A, 0xA9656A, 0x87A363, 0x87A363, 0x87A363, 0xCD5CAB, 0xCD5CAB, 0xCD5CAB, 0xFFC700, 0xFFC700, 0xFFC700, 0x484D48, 0x484D48, 0x736156, 0x8BAFE0, 0x8BAFE0, 0x8BAFE0, 0xF3CFB9, 0xF3CFB9, 0x8BAFE0, 0xBDC9FF, 0x78695A, 0x99FFA3, 0x8C9B8C,
];

/// 大釜に入るポーションの番号か（BDS: 1〜4 は何も起きなかった）
fn brewable(id: u32) -> bool {
    (5..POTION_COLORS.len() as u32).contains(&id)
}

/// ポーションの色（ARGB。大釜に入れる・取るときの出来事の data）
fn potion_color(id: u32) -> i32 {
    match POTION_COLORS.get(id as usize) {
        Some(&c) if brewable(id) => (0xFF00_0000 | c) as i32,
        _ => NO_COLOR,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// BDS で測った矢の本数と目盛り
    #[test]
    fn arrows_per_level() {
        // (手の本数, 目盛り) → (染まる本数, 新しい目盛り)
        for ((n, l), want) in [((10, 6), (10, 5)), ((16, 6), (16, 5)), ((40, 6), (40, 3)), ((64, 6), (64, 0)), ((20, 4), (20, 0)), ((1, 5), (1, 4)), ((64, 5), (48, 0)), ((64, 3), (16, 0)), ((40, 2), (16, 0)), ((64, 1), (16, 0))] {
            assert_eq!(tip_arrows(n, l), want, "{n} 本を目盛り {l} に");
        }
    }

    /// BDS で測った染料の色と、混ぜた色
    #[test]
    fn dye_colors() {
        assert_eq!(dye_color("red_dye"), Some(-5231066));
        assert_eq!(dye_color("blue_dye"), Some(-12827478));
        assert_eq!(mix(-5231066, -5231066), -5231066);
        assert_eq!(mix(-5231066, -12827478), -9029272);
        assert_eq!(dye_color("lapis_lazuli"), None);
        assert_eq!(dye_color("white_dye"), Some(0xFFF0F0F0u32 as i32));
        assert_eq!(dye_color("ink_sac"), None);
        assert_eq!(potion_color(21), -515037);
        assert_eq!(potion_color(5), -3997850);
        assert_eq!(potion_color(46), -7562356);
        assert_eq!(potion_color(37), potion_color(17));
        assert!(!brewable(4) && !brewable(0) && !brewable(47));
    }
}
