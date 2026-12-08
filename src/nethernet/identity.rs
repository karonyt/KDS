//! SDP の a=identity（サーバーの身元）。go-nethernet の identity.go に合わせる。
//! トークンは自分の P-384 鍵で ES384 署名した JWT（cpk に JWK の公開鍵）。
//! 指紋の主張は {"fingerprint":[{"algorithm":..,"digest":..}]} への切り離し JWS。

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use p384::ecdsa::signature::Signer;
use p384::ecdsa::{Signature, SigningKey};

/// P-384 公開鍵の SubjectPublicKeyInfo の頭（この後に 0x04 から始まる 97 バイトが続く）。
const SPKI_P384_PREFIX: [u8; 23] = [
    0x30, 0x76, 0x30, 0x10, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x05, 0x2b,
    0x81, 0x04, 0x00, 0x22, 0x03, 0x62, 0x00,
];

pub struct ServerIdentity {
    key: SigningKey,
}

/// BDS と同じ場所（作業フォルダの keys/）。serveridentity save で書き、起動時にあれば使う
pub const KEY_PATH: &str = "keys/server_identity_key.pem";

/// 今この中で使っている鍵（serveridentity save が書く）。入口（karo-gate）を通すときは入口が持つので None
static RUNNING_PEM: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// SEC1 の ECPrivateKey（P-384・曲線と公開鍵つき）の頭。BDS 1.26.66 の keys/server_identity_key.pem と同じ形（167 バイト）
const SEC1_P384_HEAD: [u8; 8] = [0x30, 0x81, 0xa4, 0x02, 0x01, 0x01, 0x04, 0x30];
const SEC1_P384_MID: [u8; 15] = [0xa0, 0x07, 0x06, 0x05, 0x2b, 0x81, 0x04, 0x00, 0x22, 0xa1, 0x64, 0x03, 0x62, 0x00, 0x04];

impl ServerIdentity {
    /// keys/server_identity_key.pem があれば読み、無ければ作る（保存はしない。BDS と同じく serveridentity save で書く）。
    /// 12/8: 前は起動のたびに作り直していて、ロビーを BDS から替えたとき BDS の鍵を引き継がなかった
    pub fn load_or_generate(root: &std::path::Path) -> Self {
        let path = root.join(KEY_PATH);
        let me = match std::fs::read_to_string(&path) {
            Ok(t) => match Self::from_pem(&t) {
                Some(k) => {
                    eprintln!("karo-server: サーバーの身元の鍵を {} から読んだ", path.display());
                    k
                }
                None => {
                    eprintln!("karo-server: {} を読めない（形が違う）。その場で作った鍵を使う", path.display());
                    Self::generate()
                }
            },
            Err(_) => Self::generate(),
        };
        *RUNNING_PEM.lock().unwrap() = Some(me.to_pem());
        me
    }

    fn from_pem(t: &str) -> Option<Self> {
        let b64: String = t.lines().filter(|l| !l.starts_with("-----")).map(|l| l.trim()).collect();
        let der = STANDARD.decode(b64).ok()?;
        if der.len() != 167 || der[..8] != SEC1_P384_HEAD {
            return None;
        }
        let d: [u8; 48] = der[8..56].try_into().ok()?;
        SigningKey::from_bytes(&d.into()).ok().map(|key| Self { key })
    }

    fn to_pem(&self) -> String {
        let mut der = SEC1_P384_HEAD.to_vec();
        der.extend_from_slice(&self.key.to_bytes());
        der.extend_from_slice(&SEC1_P384_MID);
        der.extend_from_slice(&self.point()[1..]);
        let b = STANDARD.encode(der);
        let mut s = String::from("-----BEGIN EC PRIVATE KEY-----\n");
        for c in b.as_bytes().chunks(64) {
            s.push_str(std::str::from_utf8(c).unwrap());
            s.push('\n');
        }
        s.push_str("-----END EC PRIVATE KEY-----\n");
        s
    }

    pub fn generate() -> Self {
        loop {
            let mut b = [0u8; 48];
            getrandom::fill(&mut b).expect("乱数");
            if let Ok(key) = SigningKey::from_bytes(&b.into()) {
                return Self { key };
            }
        }
    }

    fn point(&self) -> Box<[u8]> {
        self.key.verifying_key().to_sec1_bytes() // 0x04 || X(48) || Y(48)
    }

    pub fn public_der_b64(&self) -> String {
        let mut der = SPKI_P384_PREFIX.to_vec();
        der.extend_from_slice(&self.point());
        STANDARD.encode(der)
    }

    fn jws(&self, header: &serde_json::Value, payload: &[u8]) -> (String, String) {
        let h = URL_SAFE_NO_PAD.encode(header.to_string());
        let p = URL_SAFE_NO_PAD.encode(payload);
        let sig: Signature = self.key.sign(format!("{h}.{p}").as_bytes());
        (format!("{h}.{p}"), URL_SAFE_NO_PAD.encode(sig.to_bytes()))
    }

    /// 1 分有効の自己署名トークン。
    pub fn token(&self) -> String {
        let pt = self.point();
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        let claims = serde_json::json!({
            "exp": now + 60,
            "iat": now,
            "cpk": {
                "kty": "EC", "crv": "P-384",
                "x": URL_SAFE_NO_PAD.encode(&pt[1..49]),
                "y": URL_SAFE_NO_PAD.encode(&pt[49..97]),
            }
        });
        let header = serde_json::json!({"alg": "ES384", "x5u": self.public_der_b64()});
        let (signing_input, sig) = self.jws(&header, claims.to_string().as_bytes());
        format!("{signing_input}.{sig}")
    }

    /// answer の SDP に a=identity を足す。
    pub fn attach(&self, sdp: &str) -> Result<String, &'static str> {
        let fps: Vec<(String, String)> = sdp
            .lines()
            .filter_map(|l| l.trim_end().strip_prefix("a=fingerprint:"))
            .filter_map(|v| v.split_once(' ').map(|(a, d)| (a.to_string(), d.to_string())))
            .collect();
        if fps.is_empty() {
            return Err("identity: SDP に fingerprint が無い");
        }
        let mut payload = String::from("{\"fingerprint\":[");
        for (i, (alg, dig)) in fps.iter().enumerate() {
            if i > 0 {
                payload.push(',');
            }
            payload.push_str(&format!(
                "{{\"algorithm\":{},\"digest\":{}}}",
                serde_json::Value::from(alg.as_str()),
                serde_json::Value::from(dig.as_str())
            ));
        }
        payload.push_str("]}");
        let (signing_input, sig) = self.jws(&serde_json::json!({"alg": "ES384"}), payload.as_bytes());
        let header_part = signing_input.split('.').next().unwrap();
        let detached = format!("{header_part}..{sig}");
        let assertion = serde_json::json!({"fingerprints": detached, "token": self.token()}).to_string();
        let identity = serde_json::json!({
            "assertion": assertion,
            "idp": {"domain": "self", "protocol": "default"}
        });
        let line = format!("a=identity:{}\r\n", STANDARD.encode(identity.to_string()));
        // セッション部（最初の m= の前）に入れる。
        match sdp.find("\r\nm=").or_else(|| sdp.find("\nm=")) {
            Some(i) => {
                let at = i + if sdp[i..].starts_with("\r\n") { 2 } else { 1 };
                Ok(format!("{}{}{}", &sdp[..at], line, &sdp[at..]))
            }
            None => Err("identity: SDP に m= が無い"),
        }
    }
}

/// SDP の a=fingerprint から、署名の対象（{"fingerprint":[...]}）を作る。
pub fn fingerprint_payload(sdp: &str) -> Option<String> {
    let fps: Vec<(String, String)> = sdp
        .lines()
        .filter_map(|l| l.trim_end().strip_prefix("a=fingerprint:"))
        .filter_map(|v| v.split_once(' ').map(|(a, d)| (a.to_string(), d.to_string())))
        .collect();
    if fps.is_empty() {
        return None;
    }
    let mut payload = String::from("{\"fingerprint\":[");
    for (i, (alg, dig)) in fps.iter().enumerate() {
        if i > 0 {
            payload.push(',');
        }
        payload.push_str(&format!(
            "{{\"algorithm\":{},\"digest\":{}}}",
            serde_json::Value::from(alg.as_str()),
            serde_json::Value::from(dig.as_str())
        ));
    }
    payload.push_str("]}");
    Some(payload)
}

/// offer の a=identity を読み、指紋の切り離し署名を本人の鍵（トークンの cpk）で確かめる。
/// a=identity が無ければ None。あれば (cpk, トークン)。
pub fn verify_offer_identity(sdp: &str) -> Result<Option<(String, String)>, String> {
    use p384::ecdsa::signature::Verifier as _;
    let Some(b64) = sdp.lines().find_map(|l| l.trim_end().strip_prefix("a=identity:")) else {
        return Ok(None);
    };
    let raw = STANDARD.decode(b64.trim()).map_err(|e| format!("identity base64: {e}"))?;
    let v: serde_json::Value = serde_json::from_slice(&raw).map_err(|e| format!("identity json: {e}"))?;
    let assertion: serde_json::Value = serde_json::from_str(v["assertion"].as_str().ok_or("assertion が無い")?)
        .map_err(|e| format!("assertion json: {e}"))?;
    let token = assertion["token"].as_str().ok_or("token が無い")?.to_string();
    let fps = assertion["fingerprints"].as_str().ok_or("fingerprints が無い")?;
    let claims = crate::game::auth::split_jwt(&token)?.claims;
    let cpk = match &claims["cpk"] {
        serde_json::Value::String(s) => s.clone(),
        _ => return Err("cpk が文字列でない".into()),
    };
    let key = crate::game::auth::p384_from_spki_b64(&cpk)?;
    let payload = fingerprint_payload(sdp).ok_or("offer に fingerprint が無い")?;
    let mut parts = fps.split('.');
    let (h, empty, sig) = (parts.next().unwrap_or(""), parts.next().unwrap_or("x"), parts.next().unwrap_or(""));
    if !empty.is_empty() {
        return Err("fingerprints が切り離し署名でない".into());
    }
    let sig = URL_SAFE_NO_PAD.decode(sig).map_err(|e| format!("sig base64: {e}"))?;
    let sig = p384::ecdsa::Signature::from_slice(&sig).map_err(|e| format!("sig: {e}"))?;
    let signing_input = format!("{h}.{}", URL_SAFE_NO_PAD.encode(payload.as_bytes()));
    key.verify(signing_input.as_bytes(), &sig).map_err(|_| "指紋の署名が合わない".to_string())?;
    Ok(Some((cpk, token)))
}

/// /serveridentity <save|delete|status>（BDS 1.26.66.1 の返事の文。12/8 写しの BDS で撮った）。返すのは (成功か, 文)
pub fn command(root: &std::path::Path, action: &str) -> (bool, String) {
    let path = root.join(KEY_PATH);
    match action {
        "status" => {
            if path.exists() {
                (true, format!("A saved server identity key exists at {KEY_PATH}."))
            } else {
                (true, format!("No saved server identity key exists at {KEY_PATH}."))
            }
        }
        "save" => {
            let Some(pem) = RUNNING_PEM.lock().unwrap().clone() else {
                return (false, "このプロセスはサーバーの身元の鍵を持っていない（入口 karo-gate が持つ。入口の作業フォルダの keys/ を使う）".into());
            };
            let r = std::fs::create_dir_all(root.join("keys")).and_then(|_| {
                let tmp = path.with_extension("pem.tmp");
                std::fs::write(&tmp, pem)?;
                std::fs::rename(&tmp, &path)
            });
            match r {
                Ok(()) => (true, format!("Saved server identity key to {KEY_PATH}.")),
                Err(e) => (false, format!("Failed to save server identity key to {KEY_PATH}: {e}")),
            }
        }
        "delete" => match std::fs::remove_file(&path) {
            Ok(()) => (
                true,
                format!("Deleted server identity key at {KEY_PATH}.\nThe currently running server identity key will not change until the next game start. Restart the server to use a new identity key."),
            ),
            Err(_) => (true, format!("No saved server identity key exists at {KEY_PATH}.")),
        },
        _ => (false, String::new()),
    }
}
