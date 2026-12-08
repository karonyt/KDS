//! 独自モデル（item_display の形）のモブを「石像」にしない: 形 1 つのまま、transformation の補間で体の動きを付ける（ents.rs から毎 tick）。
//!
//! 統合版の骨ごとのアニメーションは Java の item_display 1 つでは描けないので、どのモブにも効く動きだけを付ける:
//! - 歩く: 歩いた距離で左右に揺れ（z 回り ±7°）・弾む（大きさの 4%）。止まると戻る。
//! - 殴られた: 後ろへのけぞる（x 回り −14°）＋ 赤い縁取り（glowing・glow_color_override）を 6 tick。
//! - 攻撃（統合版の ActorEvent 4）: 前へ倒れ込む（x 回り +16°）を 6 tick。
//! - 死んだ（Mob.dead の倒れる絵の 20 tick）: 横へ倒れる（z 回り 90°）。統合版・Java のモブの倒れ方と同じ。
//!
//! 形の原点は足元（ents.rs の models の約束）、向き 0 で南（+z）が正面。回転は足元を中心にする。
//! 送るのは形が変わったときだけ（角度は 1° ごと・弾みは 1% ごとに丸める）、補間は 2 tick。

use super::codec::W;
use super::data::JavaData;
use super::meta::Meta;

/// 1 体ぶんの動きの控え（ents.rs の Tracked に持たせる）
#[derive(Default, Clone)]
pub(crate) struct Anim {
    /// 歩きの位相（歩いた距離）
    walk: f32,
    /// 歩きの強さ（0〜1。止まると減る）
    amp: f32,
    hurt: u8,
    attack: u8,
    dying: u8,
    /// 最後に送った形（丸めた値）
    sent: (i32, i32, i32, u8),
}

impl Anim {
    /// 攻撃した（ents.rs の observe から）
    pub(crate) fn attack(&mut self) {
        self.attack = 6;
    }
}

const HURT_TICKS: u8 = 6;

fn quat_x(a: f32) -> [f32; 4] {
    let h = a.to_radians() / 2.0;
    [h.sin(), 0.0, 0.0, h.cos()]
}
fn quat_z(a: f32) -> [f32; 4] {
    let h = a.to_radians() / 2.0;
    [0.0, 0.0, h.sin(), h.cos()]
}
/// q = a * b（b を先に回す）
fn mul(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}

/// 1 tick 進める。moved = この tick に横へ動いた距離・hurt = 体力が減った・dead = 倒れる絵の間。
/// 形が変わったら item_display へ送る SET_ENTITY_DATA の中身（Meta）を返す。
pub(crate) fn step<'d>(a: &mut Anim, data: &'d JavaData, vt: u32, size: f32, moved: f32, hurt: bool, dead: bool) -> Option<Meta<'d>> {
    if hurt {
        a.hurt = HURT_TICKS;
    }
    if dead {
        a.dying = a.dying.saturating_add(1).min(10);
    } else {
        a.dying = 0;
    }
    let m = moved.min(0.6);
    if m > 0.015 {
        a.walk += m * 6.0 / size.max(0.5);
        a.amp = (a.amp + 0.25).min(1.0);
    } else {
        a.amp = (a.amp - 0.2).max(0.0);
    }
    // 角度（度）
    let roll = if a.dying > 0 { 90.0 * (a.dying as f32 / 10.0).min(1.0) } else { 7.0 * a.amp * a.walk.sin() };
    let pitch = if a.hurt > 0 {
        -14.0 * a.hurt as f32 / HURT_TICKS as f32
    } else if a.attack > 0 {
        16.0 * (a.attack as f32 / 6.0)
    } else {
        0.0
    };
    let bob = if a.dying > 0 { 0.0 } else { 0.04 * a.amp * (a.walk * 2.0).sin().abs() };
    let red = a.hurt > 0 && !dead;
    a.hurt = a.hurt.saturating_sub(1);
    a.attack = a.attack.saturating_sub(1);
    let key = (roll.round() as i32, pitch.round() as i32, (bob * 100.0).round() as i32, red as u8);
    if key == a.sent {
        return None;
    }
    let was_red = a.sent.3 != 0;
    a.sent = key;
    let info = &data.entities[vt as usize];
    let mut md = Meta::new(info);
    let q = mul(quat_z(roll), quat_x(pitch));
    md.int("transformation_interpolation_start_delta_ticks", 0);
    md.int("transformation_interpolation_duration", 2);
    md.vec3("translation", [0.0, bob * size, 0.0]);
    md.quat("left_rotation", q);
    if red != was_red {
        md.byte("shared_flags", if red { 0x40 } else { 0 });
        md.int("glow_color_override", if red { 0xff_2020 } else { -1 });
    }
    Some(md)
}

/// item_display へ送る
pub(crate) fn packet(data: &JavaData, id: i32, md: &Meta<'_>) -> W {
    let mut w = W::packet(data.pid("play", "clientbound", "CLIENTBOUND_SET_ENTITY_DATA"));
    w.varint(id).bytes(md.bytes());
    w.u8(0xff);
    w
}
