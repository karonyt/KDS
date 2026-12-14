//! Login パケットの connection request を読み、Xbox の認証を確かめる。
//! verifier を渡すと Token（OIDC）を認証サービスの鍵で確かめる。渡さないと試験用に中身だけ読む。

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::Value;
use super::auth::{self, Verifier};

#[derive(Debug, Clone, Default)]
pub struct Identity {
    pub display_name: String,
    pub xuid: String,
    pub uuid: String,
    pub public_key: String,
    /// Xbox の認証サービスの署名を確かめた。
    pub authenticated: bool,
}

#[derive(Debug, Clone, Default)]
pub struct ClientData {
    pub device_os: i64,
    pub game_version: String,
    pub language_code: String,
    pub raw: Value,
}

fn jwt_claims(tok: &str) -> Result<Value, String> {
    let mut it = tok.split('.');
    let (_h, p) = (it.next().ok_or("jwt: 空")?, it.next().ok_or("jwt: 本体が無い")?);
    let b = URL_SAFE_NO_PAD
        .decode(p.trim_end_matches('='))
        .map_err(|e| format!("jwt: base64: {e}"))?;
    serde_json::from_slice(&b).map_err(|e| format!("jwt: json: {e}"))
}

fn le_i32_slice(b: &[u8], off: usize) -> Result<(&[u8], usize), String> {
    let n = i32::from_le_bytes(b.get(off..off + 4).ok_or("login: 長さが無い")?.try_into().unwrap());
    if n < 0 {
        return Err("login: 長さが負".into());
    }
    let end = off + 4 + n as usize;
    Ok((b.get(off + 4..end).ok_or("login: 途中で切れている")?, end))
}

pub fn parse(req: &[u8], verifier: Option<&Verifier>) -> Result<(Identity, ClientData), String> {
    let (chain_json, off) = le_i32_slice(req, 0)?;
    let (raw_token, _) = le_i32_slice(req, off)?;
    let v: Value = serde_json::from_slice(chain_json).map_err(|e| format!("login: chain json: {e}"))?;

    let mut id = Identity::default();
    let mut mid = String::new();
    if v.get("AuthenticationType").and_then(Value::as_u64) == Some(1) {
        return Err("ゲスト認証には対応していない".into());
    }
    if let Some(tok) = v.get("Token").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        let c = match verifier {
            Some(ver) => ver.verify_oidc(tok)?,
            None => jwt_claims(tok)?,
        };
        id.display_name = c["xname"].as_str().unwrap_or("").into();
        id.xuid = c["xid"].as_str().unwrap_or("").into();
        id.uuid = c["leguuid"].as_str().unwrap_or("").into();
        id.public_key = c["cpk"].as_str().unwrap_or("").into();
        // 新しい形では PlayFab の id はトークンの mid にある（client data の PlayFabId は空のことがある。12/12 実機で pfid が空だった）
        mid = c["mid"].as_str().unwrap_or("").to_string();
        id.authenticated = verifier.is_some() && !id.xuid.is_empty();
        if id.uuid.is_empty() && !id.xuid.is_empty() {
            id.uuid = auth::uuid_from_xuid(&id.xuid);
        }
    } else {
        // 古い形: chain の最後の JWT の extraData
        let chain: Vec<String> = match v.get("Certificate").and_then(Value::as_str) {
            Some(cert) => {
                let c: Value = serde_json::from_str(cert).map_err(|e| format!("login: certificate: {e}"))?;
                serde_json::from_value(c["chain"].clone()).unwrap_or_default()
            }
            None => serde_json::from_value(v["chain"].clone()).unwrap_or_default(),
        };
        let last = chain.last().ok_or("login: chain が空")?;
        let c = jwt_claims(last)?;
        let ex = &c["extraData"];
        id.display_name = ex["displayName"].as_str().unwrap_or("").into();
        id.xuid = ex["XUID"].as_str().unwrap_or("").into();
        id.uuid = ex["identity"].as_str().unwrap_or("").into();
        id.public_key = c["identityPublicKey"].as_str().unwrap_or("").into();
    }
    if id.display_name.is_empty() {
        return Err("login: 名前が無い".into());
    }
    let raw = std::str::from_utf8(raw_token).map_err(|_| "login: client data が文字列でない")?;
    let cd = if id.public_key.is_empty() {
        return Err("login: 本人の鍵（cpk）が無い".into());
    } else {
        let key = auth::p384_from_spki_b64(&id.public_key)?;
        auth::verify_es384(raw, &key).map_err(|e| format!("client data: {e}"))?
    };
    let client = ClientData {
        device_os: cd["DeviceOS"].as_i64().unwrap_or(0),
        game_version: cd["GameVersion"].as_str().unwrap_or("").into(),
        language_code: cd["LanguageCode"].as_str().unwrap_or("").into(),
        raw: cd,
    };
    let mut client = client;
    if !mid.is_empty() && client.raw["PlayFabId"].as_str().unwrap_or("").is_empty() {
        if let Some(o) = client.raw.as_object_mut() {
            o.insert("PlayFabId".into(), Value::String(mid));
        }
    }
    Ok((id, client))
}

/// client data からスキンを組み立てる（dragonfly server.go parseSkin / session skinToProtocol と同じ考え）。
pub fn skin_from_client_data(cd: &Value) -> crate::proto::packets::Skin {
    use base64::engine::general_purpose::STANDARD;
    use crate::proto::packets::{Skin, SkinAnim};
    let b64 = |k: &str| STANDARD.decode(cd[k].as_str().unwrap_or("")).unwrap_or_default();
    let u = |k: &str| cd[k].as_u64().unwrap_or(0) as u32;
    let mut s = Skin {
        skin_id: cd["SkinId"].as_str().unwrap_or("").into(),
        resource_patch: b64("SkinResourcePatch"),
        width: u("SkinImageWidth"),
        height: u("SkinImageHeight"),
        data: b64("SkinData"),
        animations: vec![],
        cape_width: u("CapeImageWidth"),
        cape_height: u("CapeImageHeight"),
        cape_data: b64("CapeData"),
        geometry: b64("SkinGeometryData"),
        // BDS 1.26.70.3 はクライアントの版をそのまま・空なら "0.0.0"（12/14 bot で比べた）
        geometry_engine_version: match b64("SkinGeometryDataEngineVersion") {
            v if v.is_empty() => b"0.0.0".to_vec(),
            v => v,
        },
        animation_data: b64("SkinAnimationData"),
        cape_id: cd["CapeId"].as_str().unwrap_or("").into(),
        full_id: cd["SkinId"].as_str().unwrap_or("").into(),
        arm_size: if cd["ArmSize"].as_str() == Some("slim") { 0 } else { 1 },
        persona: cd["PersonaSkin"].as_bool().unwrap_or(false),
        premium: cd["PremiumSkin"].as_bool().unwrap_or(false),
        ..Default::default()
    };
    // persona（キャラクタークリエイター）の部品・色・肌の色。前は読み捨てていて、persona=true なのに部品なしで配っていた（BDS は全部配る）
    for p in cd["PersonaPieces"].as_array().into_iter().flatten().take(1024) {
        s.persona_pieces.push(crate::proto::packets::PersonaPiece {
            id: p["PieceId"].as_str().unwrap_or("").into(),
            kind: crate::proto::packets::piece_kind(p["PieceType"].as_str().unwrap_or("")),
            pack: parse_uuid(p["PackId"].as_str().unwrap_or("")),
            default: p["IsDefault"].as_bool().unwrap_or(false),
            product: p["ProductId"].as_str().unwrap_or("").into(),
        });
    }
    for t in cd["PieceTintColors"].as_array().into_iter().flatten().take(1024) {
        let mut colours = [0u32; 4];
        for (i, c) in t["Colors"].as_array().into_iter().flatten().take(4).enumerate() {
            colours[i] = hex_argb(c.as_str().unwrap_or(""));
        }
        s.piece_tints.push(crate::proto::packets::PieceTint { kind: crate::proto::packets::piece_wire_name(t["PieceType"].as_str().unwrap_or("")), colours });
    }
    if let Some(c) = cd["SkinColor"].as_str() {
        s.skin_colour = hex_argb(c);
    }
    if let Some(anims) = cd["AnimatedImageData"].as_array() {
        for a in anims {
            s.animations.push(SkinAnim {
                width: a["ImageWidth"].as_u64().unwrap_or(0) as u32,
                height: a["ImageHeight"].as_u64().unwrap_or(0) as u32,
                data: STANDARD.decode(a["Image"].as_str().unwrap_or("")).unwrap_or_default(),
                kind: a["Type"].as_u64().unwrap_or(0) as u32,
                frames: a["Frames"].as_f64().unwrap_or(0.0) as f32,
                expression: a["AnimationExpression"].as_u64().unwrap_or(0) as u32,
            });
        }
    }
    if s.geometry.is_empty() {
        s.geometry = b"{}".to_vec();
    }
    if s.skin_id.is_empty() || !s.valid() {
        return Skin::blank();
    }
    s
}

/// "#ffb37b62"（ARGB）・"#b37b62"（RGB。不透明にする）・"#0" を、送るときの並び（protocol の BEARGB: 上から B・G・R・A）の数に
fn hex_argb(s: &str) -> u32 {
    let h = s.trim_start_matches('#');
    let v = u32::from_str_radix(h, 16).unwrap_or(0);
    let argb = if h.len() == 6 { 0xFF00_0000 | v } else { v };
    let [a, r, g, b] = argb.to_be_bytes();
    u32::from_be_bytes([b, g, r, a])
}

#[cfg(test)]
mod colour_tests {
    #[test]
    fn hex_to_wire() {
        // BDS 1.26.70.3 は "#ffb37b62" を R=179 G=123 B=98 A=255 として配る（gophertunnel の BEARGB で読んで）
        assert_eq!(super::hex_argb("#ffb37b62"), 0x627bb3ff);
        assert_eq!(super::hex_argb("#b37b62"), 0x627bb3ff);
        assert_eq!(super::hex_argb("#0"), 0);
    }
}

/// "xxxxxxxx-xxxx-..." を 16 バイトに。
pub fn parse_uuid(s: &str) -> [u8; 16] {
    let hex: String = s.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    let mut out = [0u8; 16];
    if hex.len() == 32 {
        for i in 0..16 {
            out[i] = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap_or(0);
        }
    }
    out
}
