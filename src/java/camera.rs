//! 統合版のカメラ（CameraInstruction 300 の Set・Clear）を Java の人に見せる。
//!
//! Java にはカメラを好きな場所に置く仕組みが無いので、見えない item_display（中身なし）をその場所・向きに出し、
//! CLIENTBOUND_SET_CAMERA でその目から見せる（26.3 の client は SET_CAMERA を遊びの形に関係なく受ける。
//! カメラが自分でない間は client が自分の動きの入力を止める: LocalPlayer.isControlledCamera）。
//! - Set（位置つき: minecraft:free・独自の free の仲間）→ 出す／動かす。ease があれば その秒数で動かす（teleport_duration）。
//!   facing（見る点）があれば向きはそこを見る向き。
//! - Set（位置なし: first_person など）・Clear → 自分の目に戻し、出した物を消す。
//! - Fade・揺れ（camerashake）・HUD を隠す・霧は Java に同じ物が無く、送らない（試験の控え: java-addon-compat/NOTES.txt）。
//! 使っている所（Earth 12/20）: earthtp のボスの登場、KaroHallow のゆりかご、MakeCountry の /camera。

use super::codec::W;
use super::data::JavaData;
use super::fx::{Fx, send};
use super::play::JP;
use crate::proto::io::{Reader, Result};

macro_rules! pk {
    ($d:expr, $n:literal) => {{
        static P: std::sync::OnceLock<i32> = std::sync::OnceLock::new();
        W::packet(*P.get_or_init(|| $d.pid("play", "clientbound", $n)))
    }};
}

/// item_display（26.3 の EntityType の番号。custom.rs と同じ）
const ITEM_DISPLAY: i32 = 73;

/// 今のカメラ（出した item_display の番号）
#[derive(Default)]
pub(crate) struct Cam {
    id: Option<i32>,
    /// 出した次元（次元を移ると client がエンティティを捨てる）
    dim: i32,
}

/// 読んだ Set の中身
#[derive(Debug, PartialEq)]
pub(crate) struct Set {
    pub ease: Option<f32>,
    pub pos: Option<[f32; 3]>,
    /// [pitch, yaw]（統合版の rot の x・y）
    pub rot: Option<[f32; 2]>,
    pub facing: Option<[f32; 3]>,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Ins {
    Set(Set),
    Clear,
    Other,
}

fn v3(r: &mut Reader) -> Result<[f32; 3]> {
    Ok([r.f32()?, r.f32()?, r.f32()?])
}

/// CameraInstruction の頭の 3 つ（Set・Clear・Fade の順。書く側は src/game/cmd_more.rs camera_pk）
pub(crate) fn parse(r: &mut Reader) -> Result<Ins> {
    if r.bool()? {
        let _preset = r.u32()?;
        let ease = if r.bool()? {
            let _ty = r.u8()?;
            Some(r.f32()?)
        } else {
            None
        };
        let pos = if r.bool()? { Some(v3(r)?) } else { None };
        let rot = if r.bool()? { Some([r.f32()?, r.f32()?]) } else { None };
        let facing = if r.bool()? { Some(v3(r)?) } else { None };
        return Ok(Ins::Set(Set { ease, pos, rot, facing }));
    }
    if r.bool()? {
        return Ok(Ins::Clear);
    }
    Ok(Ins::Other)
}

/// 見る点への向き（Java の yaw・pitch。yaw 0 = +z）
pub(crate) fn look_at(from: [f32; 3], to: [f32; 3]) -> (f32, f32) {
    let (dx, dy, dz) = (to[0] - from[0], to[1] - from[1], to[2] - from[2]);
    let yaw = (-dx).atan2(dz).to_degrees();
    let pitch = -(dy.atan2((dx * dx + dz * dz).sqrt())).to_degrees();
    (yaw, pitch)
}

fn set_camera(jp: &JP, data: &JavaData, id: i32) {
    let mut w = pk!(data, "CLIENTBOUND_SET_CAMERA");
    w.varint(id);
    send(jp, w);
}

/// 自分の目に戻す
pub(crate) fn clear(fx: &mut Fx, jp: &JP, data: &JavaData) {
    if let Some(id) = fx.cam.id.take() {
        set_camera(jp, data, super::ents::eid(jp.rid));
        super::fx::remove_entities(jp, data, &[id]);
    }
}

/// CameraInstruction を受けた（fx.rs の handle から）
pub(crate) fn handle(fx: &mut Fx, jp: &JP, data: &JavaData, r: &mut Reader) -> Result<()> {
    match parse(r)? {
        Ins::Set(Set { pos: Some(pos), ease, rot, facing }) => {
            let (yaw, pitch) = match (facing, rot) {
                (Some(f), _) => look_at(pos, f),
                (None, Some([p, y])) => (y, p),
                (None, None) => (0.0, 0.0),
            };
            let ticks = ease.map(|s| (s * 20.0).round().clamp(0.0, 59.0) as i32).unwrap_or(0);
            // ease の無い Set（その場へ切り替え）と、次元を移ったあと（client が捨てた）は出し直す。
            // 死んで生き返ったとき（RESPAWN）も client は捨てるが、こちらでは分からないので ease つきでも次の ease なしで直る
            if ease.is_none() || fx.cam.dim != jp.dim {
                if let Some(old) = fx.cam.id.take() {
                    super::fx::remove_entities(jp, data, &[old]);
                }
            }
            let id = match fx.cam.id {
                Some(id) => {
                    // 動かす時間（teleport_duration = 10）を先に、それから位置（ENTITY_POSITION_SYNC は ents.rs と同じ形）
                    let mut w = pk!(data, "CLIENTBOUND_SET_ENTITY_DATA");
                    w.varint(id).u8(10).varint(1).varint(ticks).u8(0xff);
                    send(jp, w);
                    let mut w = pk!(data, "CLIENTBOUND_ENTITY_POSITION_SYNC");
                    w.varint(id).varint(0).f64(pos[0] as f64).f64(pos[1] as f64).f64(pos[2] as f64).f32(yaw).f32(pitch).bool(false);
                    send(jp, w);
                    id
                }
                None => {
                    let id = fx.disp_id();
                    let mut uuid = [0u8; 16];
                    uuid[..8].copy_from_slice(&fx.rand().to_be_bytes());
                    uuid[8..].copy_from_slice(&(id as u64).to_be_bytes());
                    let mut w = pk!(data, "CLIENTBOUND_ADD_ENTITY");
                    // 速さ（LpVec3 の 0）・pitch・yaw・頭・data
                    w.varint(id).uuid(&uuid).varint(ITEM_DISPLAY).f64(pos[0] as f64).f64(pos[1] as f64).f64(pos[2] as f64).u8(0).angle(pitch).angle(yaw).angle(yaw).varint(0);
                    send(jp, w);
                    fx.cam.id = Some(id);
                    fx.cam.dim = jp.dim;
                    id
                }
            };
            set_camera(jp, data, id);
        }
        Ins::Set(_) | Ins::Clear => clear(fx, jp, data),
        Ins::Other => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pk_set(pos: Option<[f32; 3]>, rot: Option<[f32; 2]>, facing: Option<[f32; 3]>, ease: Option<f32>) -> Vec<u8> {
        let mut w = crate::proto::io::Writer::new();
        w.bool(true).u32(3);
        match ease {
            Some(e) => {
                w.bool(true).u8(0).f32(e);
            }
            None => {
                w.bool(false);
            }
        }
        match pos {
            Some(p) => {
                w.bool(true).f32(p[0]).f32(p[1]).f32(p[2]);
            }
            None => {
                w.bool(false);
            }
        }
        match rot {
            Some(r) => {
                w.bool(true).f32(r[0]).f32(r[1]);
            }
            None => {
                w.bool(false);
            }
        }
        match facing {
            Some(p) => {
                w.bool(true).f32(p[0]).f32(p[1]).f32(p[2]);
            }
            None => {
                w.bool(false);
            }
        }
        w.bool(false).bool(false).bool(false).bool(false);
        w.bool(false).bool(false);
        w.into_inner()
    }

    #[test]
    fn reads_set_and_clear() {
        let b = pk_set(Some([1.0, 2.0, 3.0]), Some([10.0, 20.0]), None, Some(1.5));
        let got = parse(&mut Reader::new(&b)).unwrap();
        assert_eq!(got, Ins::Set(Set { ease: Some(1.5), pos: Some([1.0, 2.0, 3.0]), rot: Some([10.0, 20.0]), facing: None }));
        let mut w = crate::proto::io::Writer::new();
        w.bool(false).bool(true).bool(true).bool(false);
        assert_eq!(parse(&mut Reader::new(&w.into_inner())).unwrap(), Ins::Clear);
        let mut w = crate::proto::io::Writer::new();
        w.bool(false).bool(false).bool(true);
        assert_eq!(parse(&mut Reader::new(&w.into_inner())).unwrap(), Ins::Other);
    }

    #[test]
    fn look_directions() {
        // +z を見る = yaw 0、-x を見る = yaw 90、真下 = pitch 90
        let (y, p) = look_at([0.0; 3], [0.0, 0.0, 5.0]);
        assert!(y.abs() < 1e-3 && p.abs() < 1e-3);
        let (y, _) = look_at([0.0; 3], [-5.0, 0.0, 0.0]);
        assert!((y - 90.0).abs() < 1e-3);
        let (_, p) = look_at([0.0, 10.0, 0.0], [0.0, 0.0, 0.0]);
        assert!((p - 90.0).abs() < 1e-3);
    }
}
