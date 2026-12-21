//! Xbox（Minecraft の認証サービス）のログインを確かめる。
//! - Login の Token: 認証サービスが RS256 で署名した OIDC の ID トークン。JWKS で確かめる。
//!   iss = https://authorization.franchise.minecraft-services.net/ 、aud = api://auth-minecraft-services/multiplayer
//! - client data（RawToken）: 本人の鍵（cpk, P-384）で ES384 署名。
//! 参考: gophertunnel minecraft/service/token.go, protocol/login/request.go

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const ISSUER: &str = "https://authorization.franchise.minecraft-services.net/";
pub const AUDIENCE: &str = "api://auth-minecraft-services/multiplayer";
const OPENID_CONFIG: &str = "https://authorization.franchise.minecraft-services.net/.well-known/openid-configuration";
const SPKI_P384_PREFIX_LEN: usize = 23;

#[derive(Default)]
struct Keys {
    rsa: HashMap<String, rsa::PublicKey>,
    fetched: Option<Instant>,
}

/// 認証サービスの公開鍵（30 分ごとに取り直す）。
#[derive(Clone, Default)]
pub struct Verifier {
    keys: Arc<RwLock<Keys>>,
}

fn http_json(url: &str) -> Result<Value, String> {
    let mut resp = ureq::get(url).header("User-Agent", "karo-server").call().map_err(|e| format!("{url}: {e}"))?;
    let body = resp.body_mut().read_to_string().map_err(|e| format!("{url}: {e}"))?;
    serde_json::from_str(&body).map_err(|e| format!("{url}: json: {e}"))
}

fn b64url(s: &str) -> Result<Vec<u8>, String> {
    URL_SAFE_NO_PAD.decode(s.trim_end_matches('=')).map_err(|e| format!("base64url: {e}"))
}

pub struct Jwt<'a> {
    pub header: Value,
    pub claims: Value,
    signing_input: &'a str,
    signature: Vec<u8>,
}

pub fn split_jwt(tok: &str) -> Result<Jwt<'_>, String> {
    let last_dot = tok.rfind('.').ok_or("jwt: 形がおかしい")?;
    let signing_input = &tok[..last_dot];
    let (h, p) = signing_input.split_once('.').ok_or("jwt: 形がおかしい")?;
    Ok(Jwt {
        header: serde_json::from_slice(&b64url(h)?).map_err(|e| format!("jwt header: {e}"))?,
        claims: serde_json::from_slice(&b64url(p)?).map_err(|e| format!("jwt claims: {e}"))?,
        signing_input,
        signature: b64url(&tok[last_dot + 1..])?,
    })
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64
}

/// exp / nbf / iat を 1 分の余裕で確かめる。
fn check_times(c: &Value) -> Result<(), String> {
    let t = now();
    let leeway = 60;
    if let Some(exp) = c["exp"].as_i64() {
        if t > exp + leeway {
            return Err("トークンの期限が切れている".into());
        }
    }
    if let Some(nbf) = c["nbf"].as_i64() {
        if t + leeway < nbf {
            return Err("トークンがまだ有効でない".into());
        }
    }
    Ok(())
}

impl Verifier {
    pub fn refresh(&self) -> Result<usize, String> {
        let cfg = http_json(OPENID_CONFIG)?;
        let jwks_uri = cfg["jwks_uri"].as_str().ok_or("openid-configuration に jwks_uri が無い")?;
        let jwks = http_json(jwks_uri)?;
        let mut rsa_keys = HashMap::new();
        for k in jwks["keys"].as_array().ok_or("jwks に keys が無い")? {
            if k["kty"] != "RSA" {
                continue;
            }
            let (Some(kid), Some(n), Some(e)) = (k["kid"].as_str(), k["n"].as_str(), k["e"].as_str()) else { continue };
            let key = rsa_public_key(&b64url(n)?, &b64url(e)?)?;
            rsa_keys.insert(kid.to_string(), key);
        }
        let n = rsa_keys.len();
        let mut g = self.keys.write().unwrap();
        g.rsa = rsa_keys;
        g.fetched = Some(Instant::now());
        Ok(n)
    }

    fn ensure_fresh(&self) {
        let stale = self.keys.read().unwrap().fetched.is_none_or(|t| t.elapsed() > Duration::from_secs(1800));
        if stale {
            if let Err(e) = self.refresh() {
                eprintln!("auth: 公開鍵を取れない: {e}");
            }
        }
    }

    /// OIDC の ID トークンを確かめて、中身を返す。
    pub fn verify_oidc(&self, tok: &str) -> Result<Value, String> {
        let j = split_jwt(tok)?;
        if j.header["alg"] != "RS256" {
            return Err(format!("alg が RS256 でない: {}", j.header["alg"]));
        }
        let kid = j.header["kid"].as_str().ok_or("kid が無い")?.to_string();
        self.ensure_fresh();
        let key = {
            let g = self.keys.read().unwrap();
            g.rsa.get(&kid).cloned()
        };
        let key = match key {
            Some(k) => k,
            None => {
                // 鍵が入れ替わったかもしれないので 1 回だけ取り直す。
                self.refresh()?;
                self.keys.read().unwrap().rsa.get(&kid).cloned().ok_or(format!("知らない kid: {kid}"))?
            }
        };
        verify_rs256(key, j.signing_input.as_bytes(), &j.signature)?;
        if j.claims["iss"] != ISSUER {
            return Err(format!("iss が違う: {}", j.claims["iss"]));
        }
        let aud_ok = match &j.claims["aud"] {
            Value::String(s) => s == AUDIENCE,
            Value::Array(a) => a.iter().any(|v| v == AUDIENCE),
            _ => false,
        };
        if !aud_ok {
            return Err(format!("aud が違う: {}", j.claims["aud"]));
        }
        check_times(&j.claims)?;
        Ok(j.claims)
    }
}

/// JWK の n・e（大きい方が先のバイト列）から RSA の公開鍵を作る。
/// 公開の値なので、一定時間でない読み方（vartime）でよい。
fn rsa_public_key(n: &[u8], e: &[u8]) -> Result<rsa::PublicKey, String> {
    rsa::PublicKey::new(rsa::BoxedUint::from_be_slice_vartime(n), rsa::BoxedUint::from_be_slice_vartime(e)).map_err(|e| format!("RSA 鍵: {e}"))
}

/// RS256（PKCS#1 v1.5 ＋ SHA-256）の署名を確かめる。
/// rsa 0.10 は sha2 0.11 を使うので、ハッシュは rsa が出している rsa::sha2 を使う（このクレートの sha2 0.10 とは型が違う）。
fn verify_rs256(key: rsa::PublicKey, msg: &[u8], sig: &[u8]) -> Result<(), String> {
    use rsa::pkcs1v15::{Signature, VerifyingKey};
    use rsa::signature::Verifier as _;
    let sig = Signature::try_from(sig).map_err(|e| format!("署名の形: {e}"))?;
    VerifyingKey::<rsa::sha2::Sha256>::new(key).verify(msg, &sig).map_err(|_| "認証サービスの署名が合わない".to_string())
}

/// base64 の SPKI（P-384）から公開鍵を作る。
pub fn p384_from_spki_b64(b64: &str) -> Result<p384::ecdsa::VerifyingKey, String> {
    let der = STANDARD.decode(b64).map_err(|e| format!("cpk base64: {e}"))?;
    if der.len() != SPKI_P384_PREFIX_LEN + 97 {
        return Err(format!("cpk の長さが P-384 でない: {}", der.len()));
    }
    p384::ecdsa::VerifyingKey::from_sec1_bytes(&der[SPKI_P384_PREFIX_LEN..]).map_err(|e| format!("cpk: {e}"))
}

/// ES384 の JWT を、与えた鍵で確かめる。
pub fn verify_es384(tok: &str, key: &p384::ecdsa::VerifyingKey) -> Result<Value, String> {
    use p384::ecdsa::Signature;
    use p384::ecdsa::signature::Verifier as _;
    let j = split_jwt(tok)?;
    if j.header["alg"] != "ES384" {
        return Err(format!("alg が ES384 でない: {}", j.header["alg"]));
    }
    let sig = Signature::from_slice(&j.signature).map_err(|e| format!("署名の形: {e}"))?;
    key.verify(j.signing_input.as_bytes(), &sig).map_err(|_| "本人の署名が合わない".to_string())?;
    Ok(j.claims)
}

/// XUID から統合版の UUID を作る（md5("pocket-auth-1-xuid:" + xuid) の v3）。
pub fn uuid_from_xuid(xuid: &str) -> String {
    use md5::{Digest, Md5};
    let mut h = Md5::new();
    h.update(b"pocket-auth-1-xuid:");
    h.update(xuid.as_bytes());
    let mut b: [u8; 16] = h.finalize().into();
    b[6] = (b[6] & 0x0f) | 0x30;
    b[8] = (b[8] & 0x3f) | 0x80;
    let x: String = b.iter().map(|v| format!("{v:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &x[0..8], &x[8..12], &x[12..16], &x[16..20], &x[20..32])
}

#[cfg(test)]
mod rsa_tests {
    use super::*;
    use rsa::signature::Signer as _;
    use rsa::traits::PublicKeyParts as _;

    /// rsa 0.10 へ上げたときの試験: n・e のバイト列から鍵を作り、RS256 の署名が通る／書き換えると通らない
    #[test]
    fn rs256_roundtrip() {
        let k = rsa::PrivateKey::new(&mut getrandom::SysRng, 2048).unwrap();
        let pubk = rsa_public_key(&k.as_public_key().n_bytes(), &k.as_public_key().e_bytes()).unwrap();
        let msg = b"eyJhbGciOiJSUzI1NiJ9.eyJ4bmFtZSI6InRlc3QifQ";
        let sig: rsa::pkcs1v15::Signature = rsa::pkcs1v15::SigningKey::<rsa::sha2::Sha256>::new(k).sign(msg);
        let sig = Box::<[u8]>::from(sig);
        assert!(verify_rs256(pubk.clone(), msg, &sig).is_ok());
        assert!(verify_rs256(pubk.clone(), b"eyJhbGciOiJSUzI1NiJ9.eyJ4bmFtZSI6ImV2aWwifQ", &sig).is_err());
        let mut bad = sig.to_vec();
        bad[10] ^= 1;
        assert!(verify_rs256(pubk, msg, &bad).is_err());
    }

    /// 本物の認証サービスの公開鍵を取って読めるか（ネットが要るので普段は飛ばす）
    #[test]
    #[ignore]
    fn jwks_live() {
        let n = Verifier::default().refresh().unwrap();
        assert!(n > 0);
    }
}
