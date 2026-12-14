//! 統合版の人のゲーム中の着せ替え（PlayerSkin）を、ほかの統合版の人へ配る。
//!
//! - クライアントが PlayerSkin を送ってきたら、その人の肌（Session.skin）を変え、PlayerList の作り置き（list_pk）を捨てる。
//! - 本人へはすぐ PlayerSkin を送り返す（BDS と同じ。送らないと本人の画面で変わらない）。
//! - ほかの人へ配るのは少し待ってから（短い間に何度も変えたら最後の 1 回だけ）。PlayerSkin と PlayerList（追加）の両方を送る
//!   （1.21.130 から、一覧に載っている人の肌は PlayerList から取られ、PlayerSkin だけでは変わらない）。
//! - Java 版の人へ見せる肌（GeyserMC Global API の textures）は、ログインのときの client data から作るので、
//!   ゲーム中の着せ替えは入り直すまで Java 側には出ない（Geyser と同じ。src/java/skins.rs）。

use super::session::{Session, State};
use crate::nethernet::server::ConnId;
use crate::proto::io::{Reader, Result};
use crate::proto::packets::{Skin, SkinAnim};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// 着替えてから配るまで待つ時間
const SETTLE: Duration = Duration::from_millis(1500);
/// 受け取る肌の大きさの上限（画像 1 枚 512x512・アニメ 16 枚）
const MAX_PIXELS: usize = 512 * 512;

/// 着替えた人（uuid → 最後に着替えた時刻）
fn pending() -> &'static Mutex<HashMap<[u8; 16], Instant>> {
    static P: std::sync::OnceLock<Mutex<HashMap<[u8; 16], Instant>>> = std::sync::OnceLock::new();
    P.get_or_init(Default::default)
}

/// protocol/skin.go Skin.Marshal の順で読む（persona の部品・色も持って、BDS と同じくそのまま配る）
pub fn read_skin(r: &mut Reader) -> Result<Skin> {
    use crate::proto::io::DecodeError;
    let too_big = || DecodeError("肌が大きすぎる".into());
    let mut s = Skin { skin_id: r.string()?, resource_patch: r.byte_slice()?.to_vec(), ..Default::default() };
    s.width = r.u32()?;
    s.height = r.u32()?;
    if s.width as usize * s.height as usize > MAX_PIXELS {
        return Err(too_big());
    }
    s.data = r.byte_slice()?.to_vec();
    let n = r.varu32()?;
    if n > 16 {
        return Err(too_big());
    }
    for _ in 0..n {
        let width = r.u32()?;
        let height = r.u32()?;
        if width as usize * height as usize > MAX_PIXELS {
            return Err(too_big());
        }
        let data = r.byte_slice()?.to_vec();
        s.animations.push(SkinAnim { width, height, data, kind: r.varu32()?, frames: r.f32()?, expression: r.varu32()? });
    }
    s.cape_width = r.u32()?;
    s.cape_height = r.u32()?;
    s.cape_data = r.byte_slice()?.to_vec();
    s.geometry = r.byte_slice()?.to_vec();
    s.geometry_engine_version = r.byte_slice()?.to_vec();
    s.animation_data = r.byte_slice()?.to_vec();
    s.cape_id = r.string()?;
    s.full_id = r.string()?;
    s.arm_size = r.u8()?;
    s.skin_colour = r.be_i32()? as u32;
    let pieces = r.varu32()?;
    if pieces > 1024 {
        return Err(too_big());
    }
    for _ in 0..pieces {
        let id = r.string()?;
        let kind = r.u32()?;
        let pack = r.uuid()?;
        let default = r.bool()?;
        let product = r.string()?;
        s.persona_pieces.push(crate::proto::packets::PersonaPiece { id, kind, pack, default, product });
    }
    let tints = r.varu32()?;
    if tints > 1024 {
        return Err(too_big());
    }
    for _ in 0..tints {
        let kind = r.string()?;
        let mut colours = [0u32; 4];
        for c in &mut colours {
            *c = r.be_i32()? as u32;
        }
        s.piece_tints.push(crate::proto::packets::PieceTint { kind, colours });
    }
    s.premium = r.bool()?;
    s.persona = r.bool()?;
    let _cape_on_classic = r.bool()?;
    let _primary = r.bool()?;
    s.override_off = !r.bool()?;
    // trusted（文字列）・profile hash。前は読まずに、続く新しい名前・前の名前の位置がずれていた
    let _trusted = r.string()?;
    let _profile = r.string()?;
    Ok(s)
}

/// 肌の写し（Skin は Clone を持たない）
pub fn clone_skin(s: &Skin) -> Skin {
    Skin {
        skin_id: s.skin_id.clone(),
        resource_patch: s.resource_patch.clone(),
        width: s.width,
        height: s.height,
        data: s.data.clone(),
        animations: s.animations.iter().map(|a| SkinAnim { width: a.width, height: a.height, data: a.data.clone(), kind: a.kind, frames: a.frames, expression: a.expression }).collect(),
        cape_width: s.cape_width,
        cape_height: s.cape_height,
        cape_data: s.cape_data.clone(),
        geometry: s.geometry.clone(),
        geometry_engine_version: s.geometry_engine_version.clone(),
        animation_data: s.animation_data.clone(),
        cape_id: s.cape_id.clone(),
        full_id: s.full_id.clone(),
        arm_size: s.arm_size,
        persona: s.persona,
        premium: s.premium,
        skin_colour: s.skin_colour,
        persona_pieces: s.persona_pieces.clone(),
        piece_tints: s.piece_tints.clone(),
        override_off: s.override_off,
    }
}

/// 統合版の人から PlayerSkin（93）が届いた（session.rs の handle_packet）
pub fn on_player_skin(s: &mut Session, r: &mut Reader) -> Result<()> {
    let _uuid = r.uuid()?;
    let mut skin = read_skin(r)?;
    let new_name = r.string().unwrap_or_default();
    let old_name = r.string().unwrap_or_default();
    if skin.geometry.is_empty() {
        skin.geometry = b"{}".to_vec();
    }
    if skin.skin_id.is_empty() || !skin.valid() {
        eprintln!("skins: {} の着せ替えを読めない（大きさが合わない）", s.identity.display_name);
        return Ok(());
    }
    // 本人へもすぐ送り返す（BDS 1.26.70.3 は着替えのたびに本人へ PlayerSkin を返す。返さないと本人の画面では
    // 自分の見た目・腕の太さが変わらなかった。12/14 実機・bot で BDS と比べた。ほかの人へは今までどおり tick で）
    s.queue(crate::proto::packets::player_skin_named(s.uuid, &skin, &new_name, &old_name));
    s.skin = skin;
    s.list_pk = std::sync::OnceLock::new();
    crate::plugins::on_skin_change(s);
    pending().lock().unwrap().insert(s.uuid, Instant::now());
    Ok(())
}

/// 肌を変えた人（uuid）を、少し待ってから統合版の人へ配るよう予約する（Java の人の肌が届いたとき。src/java/skins.rs）
pub fn schedule(uuid: [u8; 16], after: Duration) {
    let now = Instant::now();
    pending().lock().unwrap().insert(uuid, (now + after).checked_sub(SETTLE).unwrap_or(now));
}

/// その人の PlayerList（追加）。肌はここから読まれる
fn list_add(s: &Session) -> Vec<u8> {
    crate::proto::packets::player_list_add(&[crate::proto::packets::ListEntry {
        uuid: s.uuid,
        entity_unique_id: s.runtime_id as i64,
        username: &s.identity.display_name,
        xuid: &s.identity.xuid,
        build_platform: s.client.device_os as i32,
        skin: &s.skin,
    }])
}

/// 着替えが落ち着いた人の肌を、ほかの統合版の人へ配る（main のループで毎 tick）。
/// 1.21.130 からクライアントは一覧に載っている人の肌を PlayerList の項目から取り、PlayerSkin は効かない
/// （Geyser の SkinManager.sendSkinPacket の注記。26.51 でも同じ）。なので PlayerList（追加）を送り直す。
/// 統合版の人の着せ替えは BDS と同じ PlayerSkin も先に送る。
pub fn tick(sessions: &mut HashMap<ConnId, Session>) {
    let ready: Vec<[u8; 16]> = {
        let mut p = pending().lock().unwrap();
        if p.is_empty() {
            return;
        }
        let r: Vec<[u8; 16]> = p.iter().filter(|(_, t)| t.elapsed() >= SETTLE).map(|(u, _)| *u).collect();
        for u in &r {
            p.remove(u);
        }
        r
    };
    for u in ready {
        let Some((&from, me)) = sessions.iter().find(|(_, s)| s.uuid == u && s.state == State::InGame) else { continue };
        let java = crate::java::is_java(from);
        // Java の人（肌が後から届く）: 一覧の項目を作り直させる（Remove → Add）うえで PlayerSkin も送る（Geyser の SkinManager と同じく両方）。
        // 一覧に載っている人への Add だけでは、統合版の画面は前の（仮の）肌のままだった（12/8 実験サーバーで運営が確認）
        let skin_pk = Some(crate::proto::packets::player_skin(u, &me.skin));
        let remove_pk = java.then(|| crate::proto::packets::player_list_remove(&[u]));
        let list_pk = list_add(me);
        eprintln!("skins: {} の肌を配る（{}x{}・{}）", me.identity.display_name, me.skin.width, me.skin.height, if java { "Java の人" } else { "着せ替え" });
        for (&id, o) in sessions.iter_mut() {
            if id != from && o.state == State::InGame && !crate::java::is_java(id) {
                if let Some(p) = &remove_pk {
                    o.queue(p.clone());
                    o.queue(list_pk.clone());
                    if let Some(p) = &skin_pk {
                        o.queue(p.clone());
                    }
                    continue;
                }
                if let Some(p) = &skin_pk {
                    o.queue(p.clone());
                }
                o.queue(list_pk.clone());
            }
        }
    }
}
