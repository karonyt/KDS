//! 肌の橋渡し（統合版の人 ⇔ Java 版の人）。通信は別スレッドで、tick は待たない。失敗しても今のまま（初期の肌）。
//!
//! ① 統合版の人の肌を Java 版で見せる（GeyserMC Global API。Geyser の FloodgateSkinUploader と同じ形）
//!   - 入って少ししたら、ログインのときの認証（Token、無ければ chain）と client data の JWT を
//!     wss://api.geysermc.org/ws（だめなら wss://ws.geysermc.org/ws）へ送る。返ってくる SKIN_UPLOADED の
//!     value・signature（Mojang の署名つき textures）を、Java の人へ送る player_info_update の properties に入れる。
//!   - 上げられなかったら GET /v2/skin/{xuid}（前にどこかの Geyser が上げた肌）を使う。
//!   - 同じ肌（client data の肌の画像・形の hash）は上げ直さない（xuid と hash で覚え、ファイル KARO_SKIN_CACHE に残す）。
//!   - ゲーム中の着せ替え（PlayerSkin）は Java 側には出ない。上げるには本人が署名した client data が要り、
//!     着せ替えでは新しいものが届かないため（Geyser も同じ。入り直すと新しい肌で上がる）。
//!   - 運営のトークンなどは送らない。User-Agent は karo-server/0.1。
//! ② Java 版の人の肌を統合版で見せる
//!   - hasJoined の textures から肌（とマント）の URL を取り、textures.minecraft.net の PNG を読み、
//!     統合版の肌（64x64 RGBA。古い 64x32 は 64x64 に直す。slim は geometry.humanoid.customSlim）にして、
//!     統合版の人へ PlayerList（追加）で送り直す（PlayerSkin は一覧に載っている人には効かない。src/game/skins_bridge.rs）。
//!
//! 環境変数: KARO_SKINS=0 で全部止める・KARO_SKIN_UPLOAD=0 でアップロードだけ止める・KARO_SKIN_CACHE（覚えておくファイル、既定 skin-cache.json）。
//! 試験用: KARO_GEYSER_API（既定 https://api.geysermc.org）・KARO_GEYSER_WS（「,」区切り）・
//! KARO_SKIN_TEXTURE_HOSTS（textures.minecraft.net のほかに読んでよい host[:port]、「,」区切り）・
//! KARO_SKIN_UPLOAD_UNVERIFIED=1（Xbox の認証を確かめていない人も上げる）・KARO_SKIN_TEST_XUIDS（XUID の無い試験の人に、名前=xuid,…）。

use super::data::JavaData;
use super::play::{self, JP};
use crate::game::session::{Session, State};
use crate::nethernet::server::ConnId;
use crate::proto::packets::Skin;
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use serde_json::Value;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const UA: &str = "karo-server/0.1";
/// 入ってから上げるまで待つ（すぐ抜ける人・入り直しの続く人を上げない）
const UPLOAD_DELAY: Duration = Duration::from_secs(3);
/// 上げてから返事（SKIN_UPLOADED）を待つ長さ。過ぎたら GET に切り替える
const UPLOAD_WAIT: Duration = Duration::from_secs(180);
const CACHE_MAX: usize = 5000;
const JAVA_CACHE_MAX: usize = 256;

type Tex = (String, String);

enum Job {
    /// GET /v2/skin/{xuid}
    Get(String),
    /// Java の人の肌（uuid・肌の URL・マントの URL・slim）
    JavaTex([u8; 16], String, Option<String>, bool),
    /// 覚えた肌をファイルへ（パス・中身）
    Save(String, String),
}

/// アップロード（xuid・送る JSON）
struct Upload(String, String);

enum Res {
    /// 統合版の人の textures。from_upload は上げた結果（hash で覚える）
    Bedrock { xuid: String, tex: Option<Tex>, from_upload: bool, why: String },
    /// Java の人の統合版の肌（uuid・URL の鍵）
    Java([u8; 16], String, Option<Skin>, String),
}

struct BState {
    xuid: String,
    key: String,
    due: Instant,
    /// 0 待ち・1 頼んだ・2 済み
    step: u8,
}

struct St {
    job: Sender<Job>,
    up: Sender<Upload>,
    res: Receiver<Res>,
    bedrock: HashMap<[u8; 16], BState>,
    /// Java の人（uuid → 肌の鍵。肌が無い人は空）
    java: HashMap<[u8; 16], String>,
    /// 上げた肌（"xuid:hash" → textures）
    cache: HashMap<String, Tex>,
    cache_path: String,
    /// Java の人の統合版の肌（URL の鍵 → 肌）
    jcache: HashMap<String, Skin>,
    upload: bool,
    unverified: bool,
}

fn enabled() -> bool {
    static E: OnceLock<bool> = OnceLock::new();
    *E.get_or_init(|| std::env::var("KARO_SKINS").map(|v| v != "0").unwrap_or(true))
}

fn state() -> &'static Mutex<St> {
    static S: OnceLock<Mutex<St>> = OnceLock::new();
    S.get_or_init(|| {
        let (job, jrx) = channel::<Job>();
        let (up, urx) = channel::<Upload>();
        let (tx, res) = channel::<Res>();
        let tx2 = tx.clone();
        let _ = std::thread::Builder::new().name("skins-http".into()).spawn(move || http_worker(jrx, tx));
        let _ = std::thread::Builder::new().name("skins-ws".into()).spawn(move || ws_worker(urx, tx2));
        let cache_path = std::env::var("KARO_SKIN_CACHE").unwrap_or_else(|_| "skin-cache.json".into());
        let cache: HashMap<String, Tex> = std::fs::read(&cache_path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .and_then(|v| v.as_object().cloned())
            .map(|o| o.into_iter().filter_map(|(k, v)| Some((k, (v["value"].as_str()?.to_string(), v["signature"].as_str()?.to_string())))).collect())
            .unwrap_or_default();
        if !cache.is_empty() {
            eprintln!("skins: 覚えている肌 {} 件（{cache_path}）", cache.len());
        }
        Mutex::new(St {
            job,
            up,
            res,
            bedrock: HashMap::new(),
            java: HashMap::new(),
            cache,
            cache_path,
            jcache: HashMap::new(),
            upload: std::env::var("KARO_SKIN_UPLOAD").map(|v| v != "0").unwrap_or(true),
            unverified: std::env::var("KARO_SKIN_UPLOAD_UNVERIFIED").is_ok_and(|v| v == "1"),
        })
    })
}

/// 毎 tick（JavaServer::tick から）。新しく入った人を見つけて頼み、届いた結果を配る。
pub(super) fn tick(players: &mut HashMap<ConnId, JP>, sessions: &mut HashMap<ConnId, Session>, data: &JavaData) {
    if !enabled() {
        return;
    }
    let mut st = state().lock().unwrap();
    let st = &mut *st;
    let now = Instant::now();
    // いなくなった人を忘れる
    if st.bedrock.len() + st.java.len() > 0 {
        let present: std::collections::HashSet<[u8; 16]> = sessions.values().filter(|s| s.state == State::InGame).map(|s| s.uuid).collect();
        st.bedrock.retain(|u, _| present.contains(u));
        st.java.retain(|u, _| present.contains(u));
    }
    let mut java_ready: Vec<([u8; 16], Skin)> = vec![];
    for (&id, s) in sessions.iter() {
        if s.state != State::InGame {
            continue;
        }
        if super::is_java(id) {
            if !st.java.contains_key(&s.uuid) {
                if let Some(sk) = java_new(st, s) {
                    java_ready.push((s.uuid, sk));
                }
            }
        } else if !st.bedrock.contains_key(&s.uuid) {
            let key = login_skin_key(&s.login_raw).unwrap_or_default();
            let mut xuid = s.identity.xuid.clone();
            if xuid.is_empty() && st.unverified {
                // 試験: 自分で署名したログイン（gophertunnel）は XUID を入れられないので、名前から決める（KARO_SKIN_TEST_XUIDS=名前=xuid,…）
                let t = std::env::var("KARO_SKIN_TEST_XUIDS").unwrap_or_default();
                xuid = t.split(',').find_map(|kv| kv.split_once('=').filter(|(k, _)| *k == s.identity.display_name).map(|(_, v)| v.to_string())).unwrap_or_default();
            }
            st.bedrock.insert(s.uuid, BState { xuid, key, due: now + UPLOAD_DELAY, step: 0 });
        }
    }
    // 統合版の人: 待ち時間が過ぎたら、覚えている肌か、上げる
    let mut apply: Vec<([u8; 16], Tex)> = vec![];
    for (&uuid, b) in st.bedrock.iter_mut() {
        if b.step != 0 || now < b.due {
            continue;
        }
        b.step = 1;
        if !b.xuid.bytes().all(|c| c.is_ascii_digit()) || b.xuid.is_empty() {
            b.step = 2; // XUID の無い人（試験の匿名など）
            continue;
        }
        let ck = format!("{}:{}", b.xuid, b.key);
        if let Some(t) = st.cache.get(&ck).filter(|_| !b.key.is_empty()) {
            b.step = 2;
            apply.push((uuid, t.clone()));
            continue;
        }
        let Some(s) = sessions.values().find(|s| s.uuid == uuid) else { continue };
        let body = if st.upload && !b.key.is_empty() && (s.identity.authenticated || st.unverified) { upload_body(&s.login_raw) } else { None };
        match body {
            Some(j) => {
                eprintln!("skins: {} の肌を GeyserMC へ上げる", s.identity.display_name);
                let _ = st.up.send(Upload(b.xuid.clone(), j));
            }
            None => {
                let _ = st.job.send(Job::Get(b.xuid.clone()));
            }
        }
    }
    for (uuid, t) in apply {
        give_textures(players, sessions, data, uuid, t);
    }
    for (uuid, sk) in java_ready {
        give_bedrock_skin(sessions, uuid, sk);
    }
    // 届いた結果
    while let Ok(r) = st.res.try_recv() {
        match r {
            Res::Bedrock { xuid, tex, from_upload, why } => {
                let who: Vec<([u8; 16], String)> = st.bedrock.iter().filter(|(_, b)| b.xuid == xuid).map(|(u, b)| (*u, b.key.clone())).collect();
                match tex {
                    Some(t) => {
                        for (uuid, key) in &who {
                            if from_upload && !key.is_empty() {
                                remember(st, format!("{xuid}:{key}"), t.clone());
                            }
                            if let Some(b) = st.bedrock.get_mut(uuid) {
                                b.step = 2;
                            }
                            eprintln!("skins: xuid {xuid} の textures が届いた（{}）", if from_upload { "アップロード" } else { "GET" });
                            give_textures(players, sessions, data, *uuid, t.clone());
                        }
                    }
                    None if from_upload => {
                        eprintln!("skins: xuid {xuid} の肌を上げられない（{why}）。前に上がった肌を探す");
                        let _ = st.job.send(Job::Get(xuid));
                    }
                    None => {
                        eprintln!("skins: xuid {xuid} の肌は取れない（{why}）。Java 側は初期の肌のまま");
                        for (uuid, _) in &who {
                            if let Some(b) = st.bedrock.get_mut(uuid) {
                                b.step = 2;
                            }
                        }
                    }
                }
            }
            Res::Java(uuid, key, skin, why) => match skin {
                Some(sk) => {
                    if st.jcache.len() >= JAVA_CACHE_MAX {
                        st.jcache.clear();
                    }
                    let copy = crate::game::skins_bridge::clone_skin(&sk);
                    st.jcache.insert(key.clone(), sk);
                    if st.java.get(&uuid) == Some(&key) {
                        give_bedrock_skin(sessions, uuid, copy);
                    }
                }
                None => eprintln!("skins: Java の人の肌を作れない（{why}）。統合版側は仮の肌のまま"),
            },
        }
    }
}

fn remember(st: &mut St, k: String, t: Tex) {
    if st.cache.get(&k) == Some(&t) {
        return;
    }
    if st.cache.len() >= CACHE_MAX {
        st.cache.clear();
    }
    st.cache.insert(k, t);
    let mut o = serde_json::Map::new();
    for (k, (v, s)) in &st.cache {
        o.insert(k.clone(), serde_json::json!({ "value": v, "signature": s }));
    }
    let _ = st.job.send(Job::Save(st.cache_path.clone(), Value::Object(o).to_string()));
}

/// 統合版の人（uuid）の textures を Java の人へ（一覧と体を出し直す）
fn give_textures(players: &mut HashMap<ConnId, JP>, sessions: &HashMap<ConnId, Session>, data: &JavaData, uuid: [u8; 16], t: Tex) {
    let props = vec![("textures".to_string(), t.0, Some(t.1))];
    {
        let mut p = play::profile_props().lock().unwrap();
        if p.get(&uuid) == Some(&props) {
            return;
        }
        p.insert(uuid, props);
    }
    let Some(o) = sessions.values().find(|s| s.uuid == uuid) else { return };
    for jp in players.values_mut() {
        play::relist(jp, data, uuid, o.runtime_id);
    }
}

/// Java の人の統合版の肌を変えて、統合版の人へ送るよう予約する（PlayerList（追加）。src/game/skins_bridge.rs）
fn give_bedrock_skin(sessions: &mut HashMap<ConnId, Session>, uuid: [u8; 16], skin: Skin) {
    let Some(me) = sessions.iter_mut().find(|(id, s)| super::is_java(**id) && s.uuid == uuid).map(|(_, s)| s) else { return };
    eprintln!("skins: {} の肌を統合版へ（{}）", me.identity.display_name, if skin.arm_size == 0 { "slim" } else { "wide" });
    me.skin = skin;
    me.list_pk = OnceLock::new();
    // 統合版の人へは PlayerList（追加）を送り直す（PlayerSkin は一覧に載っている人には効かない。src/game/skins_bridge.rs）。
    // 入ったばかりの人（AddPlayer の直後）にはすぐ送ると出ないことがあるので少し待つ（Geyser も 100ms 待つ）
    crate::game::skins_bridge::schedule(uuid, Duration::from_millis(300));
}

/// Java の人が入った: textures の肌の URL を読み、覚えていれば返し、無ければ取りに行く
fn java_new(st: &mut St, s: &Session) -> Option<Skin> {
    let props = play::profile_props().lock().unwrap().get(&s.uuid).cloned().unwrap_or_default();
    let Some((skin, cape, slim)) = props.iter().find(|p| p.0 == "textures").and_then(|p| parse_textures(&p.1)) else {
        st.java.insert(s.uuid, String::new());
        return None;
    };
    let key = format!("{skin}|{}|{slim}", cape.clone().unwrap_or_default());
    st.java.insert(s.uuid, key.clone());
    if let Some(sk) = st.jcache.get(&key) {
        return Some(crate::game::skins_bridge::clone_skin(sk));
    }
    let _ = st.job.send(Job::JavaTex(s.uuid, skin, cape, slim));
    None
}

/// textures の value（base64 の JSON）から（肌の URL・マントの URL・slim）
fn parse_textures(value: &str) -> Option<(String, Option<String>, bool)> {
    let b = STANDARD.decode(value.trim()).ok()?;
    let j: Value = serde_json::from_slice(&b).ok()?;
    let t = &j["textures"];
    let skin = texture_url(t["SKIN"]["url"].as_str()?)?;
    let slim = t["SKIN"]["metadata"]["model"].as_str() == Some("slim");
    let cape = t["CAPE"]["url"].as_str().and_then(texture_url);
    Some((skin, cape, slim))
}

/// 読んでよい URL だけ（textures.minecraft.net は https へ）
fn texture_url(u: &str) -> Option<String> {
    let rest = u.strip_prefix("https://").or_else(|| u.strip_prefix("http://"))?;
    let host = rest.split('/').next()?;
    if !rest[host.len()..].starts_with('/') || rest.contains("..") {
        return None;
    }
    if host == "textures.minecraft.net" {
        return Some(format!("https://{rest}"));
    }
    let extra = std::env::var("KARO_SKIN_TEXTURE_HOSTS").unwrap_or_default();
    extra.split(',').any(|h| !h.is_empty() && h == host).then(|| u.to_string())
}

// ---------------- ログインの中身 ----------------

/// connection request（le i32 の長さ + chain の JSON・le i32 の長さ + client data の JWT）
fn login_parts(raw: &[u8]) -> Option<(Value, String)> {
    let n = i32::from_le_bytes(raw.get(0..4)?.try_into().ok()?) as usize;
    let chain: Value = serde_json::from_slice(raw.get(4..4 + n)?).ok()?;
    let off = 4 + n;
    let m = i32::from_le_bytes(raw.get(off..off + 4)?.try_into().ok()?) as usize;
    let cd = std::str::from_utf8(raw.get(off + 4..off + 4 + m)?).ok()?.to_string();
    Some((chain, cd))
}

fn jwt_payload(t: &str) -> Option<Value> {
    let p = t.split('.').nth(1)?;
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(p.trim_end_matches('=')).ok()?).ok()
}

/// 肌の鍵（client data の肌の画像・形・腕の hash）。同じなら上げ直さない
fn login_skin_key(raw: &[u8]) -> Option<String> {
    use sha2::Digest;
    let (_, cd) = login_parts(raw)?;
    let c = jwt_payload(&cd)?;
    let mut h = sha2::Sha256::new();
    for k in ["SkinData", "SkinImageWidth", "SkinImageHeight", "SkinResourcePatch", "SkinGeometryData", "ArmSize", "CapeData"] {
        h.update(c[k].to_string().as_bytes());
        h.update(b"\0");
    }
    let d: [u8; 32] = h.finalize().into();
    Some(d[..12].iter().map(|b| format!("{b:02x}")).collect())
}

/// Geyser の uploadSkin と同じ JSON（Token があれば token、無ければ chain_data。client_data は JWT のまま）
fn upload_body(raw: &[u8]) -> Option<String> {
    let (chain, cd) = login_parts(raw)?;
    let mut o = serde_json::Map::new();
    match chain.get("Token").and_then(Value::as_str).filter(|t| !t.is_empty()) {
        Some(t) => {
            o.insert("token".into(), Value::String(t.into()));
        }
        None => {
            let list: Vec<String> = match chain.get("Certificate").and_then(Value::as_str) {
                Some(c) => serde_json::from_str::<Value>(c).ok().and_then(|v| serde_json::from_value(v["chain"].clone()).ok()).unwrap_or_default(),
                None => serde_json::from_value(chain["chain"].clone()).unwrap_or_default(),
            };
            if list.is_empty() {
                return None;
            }
            o.insert("chain_data".into(), serde_json::json!(list));
        }
    }
    o.insert("client_data".into(), Value::String(cd));
    Some(Value::Object(o).to_string())
}

// ---------------- HTTP（GET と PNG） ----------------

fn agent() -> &'static ureq::Agent {
    static A: OnceLock<ureq::Agent> = OnceLock::new();
    A.get_or_init(|| ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(15))).user_agent(UA).build().into())
}

fn get_bytes(url: &str, limit: u64) -> Result<Vec<u8>, String> {
    let mut r = agent().get(url).call().map_err(|e| e.to_string())?;
    r.body_mut().with_config().limit(limit).read_to_vec().map_err(|e| e.to_string())
}

fn api_base() -> String {
    std::env::var("KARO_GEYSER_API").unwrap_or_else(|_| "https://api.geysermc.org".into())
}

fn http_worker(rx: Receiver<Job>, tx: Sender<Res>) {
    while let Ok(j) = rx.recv() {
        let r = match j {
            Job::Get(xuid) => {
                let url = format!("{}/v2/skin/{xuid}", api_base());
                let (tex, why) = match get_bytes(&url, 64 * 1024).and_then(|b| serde_json::from_slice::<Value>(&b).map_err(|e| e.to_string())) {
                    Ok(v) => match (v["value"].as_str(), v["signature"].as_str()) {
                        (Some(a), Some(b)) if !a.is_empty() && !b.is_empty() => (Some((a.to_string(), b.to_string())), String::new()),
                        _ => (None, "GeyserMC に無い".into()),
                    },
                    Err(e) => (None, e),
                };
                Res::Bedrock { xuid, tex, from_upload: false, why }
            }
            Job::JavaTex(uuid, skin, cape, slim) => {
                let key = format!("{skin}|{}|{slim}", cape.clone().unwrap_or_default());
                match build_java_skin(&skin, cape.as_deref(), slim) {
                    Ok(s) => Res::Java(uuid, key, Some(s), String::new()),
                    Err(e) => Res::Java(uuid, key, None, e),
                }
            }
            Job::Save(path, body) => {
                let tmp = format!("{path}.tmp");
                if std::fs::write(&tmp, body).and_then(|_| std::fs::rename(&tmp, &path)).is_err() {
                    eprintln!("skins: {path} に書けない");
                }
                continue;
            }
        };
        if tx.send(r).is_err() {
            return;
        }
    }
}

fn build_java_skin(skin_url: &str, cape_url: Option<&str>, slim: bool) -> Result<Skin, String> {
    let png = get_bytes(skin_url, 256 * 1024)?;
    let (w, h, px) = decode_png(&png).ok_or("肌の PNG を読めない")?;
    let data = to_bedrock_skin(w, h, px).ok_or_else(|| format!("肌の大きさ {w}x{h} に対応していない"))?;
    let mut s = Skin::classic(slim, data);
    let id = {
        use sha2::Digest;
        let d: [u8; 32] = sha2::Sha256::digest(format!("{skin_url}|{}|{slim}", cape_url.unwrap_or("")).as_bytes()).into();
        d[..8].iter().map(|b| format!("{b:02x}")).collect::<String>()
    };
    s.skin_id = format!("karo-java-{id}");
    s.full_id = s.skin_id.clone();
    s.premium = true; // Geyser と同じ
    if let Some(cu) = cape_url {
        // マントは無くても肌は出す
        match get_bytes(cu, 256 * 1024).ok().and_then(|b| decode_png(&b)).and_then(|(w, h, px)| to_bedrock_cape(w, h, &px)) {
            Some(c) => {
                s.cape_width = 64;
                s.cape_height = 32;
                s.cape_data = c;
                s.cape_id = format!("karo-java-cape-{id}");
            }
            None => eprintln!("skins: マントを読めない（肌だけ出す）"),
        }
    }
    if !s.valid() {
        return Err("肌の大きさが合わない".into());
    }
    Ok(s)
}

/// Java の肌を統合版の 64x64 RGBA に（Minecraft の SkinTextureDownloader.processLegacySkin と同じ直し）
fn to_bedrock_skin(w: u32, h: u32, px: Vec<u8>) -> Option<Vec<u8>> {
    let legacy = match (w, h) {
        (64, 64) => false,
        (64, 32) => true,
        _ => return None,
    };
    let mut img = vec![0u8; 64 * 64 * 4];
    img[..px.len()].copy_from_slice(&px);
    let get = |img: &[u8], x: i32, y: i32| -> [u8; 4] {
        let i = ((y * 64 + x) * 4) as usize;
        img[i..i + 4].try_into().unwrap()
    };
    let set = |img: &mut [u8], x: i32, y: i32, c: [u8; 4]| {
        let i = ((y * 64 + x) * 4) as usize;
        img[i..i + 4].copy_from_slice(&c);
    };
    if legacy {
        // (元 x, 元 y, ずらす x, ずらす y, 幅, 高さ)。左右を反転して写す
        let rects: [(i32, i32, i32, i32, i32, i32); 12] = [
            (4, 16, 16, 32, 4, 4),
            (8, 16, 16, 32, 4, 4),
            (0, 20, 24, 32, 4, 12),
            (4, 20, 16, 32, 4, 12),
            (8, 20, 8, 32, 4, 12),
            (12, 20, 16, 32, 4, 12),
            (44, 16, -8, 32, 4, 4),
            (48, 16, -8, 32, 4, 4),
            (40, 20, 0, 32, 4, 12),
            (44, 20, -8, 32, 4, 12),
            (48, 20, -16, 32, 4, 12),
            (52, 20, -8, 32, 4, 12),
        ];
        for (sx, sy, dx, dy, rw, rh) in rects {
            for y in 0..rh {
                for x in 0..rw {
                    let c = get(&img, sx + x, sy + y);
                    set(&mut img, sx + dx + (rw - 1 - x), sy + dy + y, c);
                }
            }
        }
    }
    let no_alpha = |img: &mut [u8], x0: i32, y0: i32, x1: i32, y1: i32| {
        for y in y0..y1 {
            for x in x0..x1 {
                img[((y * 64 + x) * 4 + 3) as usize] = 255;
            }
        }
    };
    no_alpha(&mut img, 0, 0, 32, 16);
    if legacy {
        // 帽子の層が全部不透明なら（古い肌の作り）、透明にする
        let mut opaque = true;
        'o: for y in 0..32 {
            for x in 32..64 {
                if get(&img, x, y)[3] < 128 {
                    opaque = false;
                    break 'o;
                }
            }
        }
        if opaque {
            for y in 0..32 {
                for x in 32..64 {
                    set(&mut img, x, y, [0; 4]);
                }
            }
        }
    }
    no_alpha(&mut img, 0, 16, 64, 32);
    no_alpha(&mut img, 16, 48, 48, 64);
    Some(img)
}

/// Java のマント（64x32、古いものは 22x17）を統合版の 64x32 に（左上に置く）
fn to_bedrock_cape(w: u32, h: u32, px: &[u8]) -> Option<Vec<u8>> {
    if w > 64 || h > 32 {
        return None;
    }
    let mut out = vec![0u8; 64 * 32 * 4];
    for y in 0..h as usize {
        let src = &px[y * w as usize * 4..(y + 1) * w as usize * 4];
        out[y * 256..y * 256 + src.len()].copy_from_slice(src);
    }
    Some(out)
}

/// PNG を RGBA にする（インターレース無し。8 bit の灰・RGB・パレット・灰+α・RGBA と、1/2/4 bit のパレット・灰）
pub(crate) fn decode_png(b: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    if b.get(0..8)? != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let (mut w, mut h, mut depth, mut ctype) = (0u32, 0u32, 0u8, 0u8);
    let mut plte: Vec<[u8; 3]> = vec![];
    let mut trns: Vec<u8> = vec![];
    let mut idat: Vec<u8> = vec![];
    let mut off = 8;
    while off + 8 <= b.len() {
        let n = u32::from_be_bytes(b[off..off + 4].try_into().ok()?) as usize;
        let kind = &b[off + 4..off + 8];
        let d = b.get(off + 8..off + 8 + n)?;
        match kind {
            b"IHDR" => {
                w = u32::from_be_bytes(d.get(0..4)?.try_into().ok()?);
                h = u32::from_be_bytes(d.get(4..8)?.try_into().ok()?);
                depth = *d.get(8)?;
                ctype = *d.get(9)?;
                if *d.get(12)? != 0 || w == 0 || h == 0 || w > 1024 || h > 1024 {
                    return None;
                }
            }
            b"PLTE" => plte = d.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect(),
            b"tRNS" => trns = d.to_vec(),
            b"IDAT" => idat.extend_from_slice(d),
            b"IEND" => break,
            _ => {}
        }
        off += 12 + n;
    }
    let channels: usize = match ctype {
        0 | 3 => 1,
        2 => 3,
        4 => 2,
        6 => 4,
        _ => return None,
    };
    let ok_depth = match ctype {
        0 | 3 => matches!(depth, 1 | 2 | 4 | 8),
        _ => depth == 8,
    };
    if !ok_depth {
        return None;
    }
    let bits = channels * depth as usize;
    let stride = (w as usize * bits).div_ceil(8);
    let bpp = bits.div_ceil(8).max(1);
    let want = (stride + 1) * h as usize;
    let mut raw = Vec::with_capacity(want);
    flate2::read::ZlibDecoder::new(&idat[..]).take(want as u64 + 1).read_to_end(&mut raw).ok()?;
    if raw.len() < want {
        return None;
    }
    // フィルターを戻す
    let mut img = vec![0u8; stride * h as usize];
    for y in 0..h as usize {
        let f = raw[y * (stride + 1)];
        let src = &raw[y * (stride + 1) + 1..(y + 1) * (stride + 1)];
        let (done, cur) = img.split_at_mut(y * stride);
        let prev = if y > 0 { &done[(y - 1) * stride..] } else { &[][..] };
        let cur = &mut cur[..stride];
        for x in 0..stride {
            let a = if x >= bpp { cur[x - bpp] as i32 } else { 0 };
            let up = if y > 0 { prev[x] as i32 } else { 0 };
            let c = if x >= bpp && y > 0 { prev[x - bpp] as i32 } else { 0 };
            let v = src[x] as i32
                + match f {
                    0 => 0,
                    1 => a,
                    2 => up,
                    3 => (a + up) / 2,
                    4 => {
                        let p = a + up - c;
                        let (pa, pb, pc) = ((p - a).abs(), (p - up).abs(), (p - c).abs());
                        if pa <= pb && pa <= pc {
                            a
                        } else if pb <= pc {
                            up
                        } else {
                            c
                        }
                    }
                    _ => return None,
                };
            cur[x] = v as u8;
        }
    }
    // RGBA へ
    let mut out = Vec::with_capacity(w as usize * h as usize * 4);
    for y in 0..h as usize {
        let row = &img[y * stride..(y + 1) * stride];
        for x in 0..w as usize {
            let px: [u8; 4] = match ctype {
                6 => row[x * 4..x * 4 + 4].try_into().unwrap(),
                2 => {
                    let p = &row[x * 3..x * 3 + 3];
                    let a = if trns.len() >= 6 && trns[1] == p[0] && trns[3] == p[1] && trns[5] == p[2] { 0 } else { 255 };
                    [p[0], p[1], p[2], a]
                }
                4 => [row[x * 2], row[x * 2], row[x * 2], row[x * 2 + 1]],
                _ => {
                    let d = depth as usize;
                    let bit = x * d;
                    let v = (row[bit / 8] >> (8 - d - bit % 8)) & ((1u16 << d) - 1) as u8;
                    if ctype == 3 {
                        let c = *plte.get(v as usize)?;
                        [c[0], c[1], c[2], trns.get(v as usize).copied().unwrap_or(255)]
                    } else {
                        let g = (v as u32 * 255 / ((1u32 << d) - 1)) as u8;
                        let a = if trns.len() >= 2 && trns[1] == v { 0 } else { 255 };
                        [g, g, g, a]
                    }
                }
            };
            out.extend_from_slice(&px);
        }
    }
    Some((w, h, out))
}

// ---------------- WebSocket（GeyserMC Global API のアップロード） ----------------

enum Conn {
    Plain(std::net::TcpStream),
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, std::net::TcpStream>>),
}

impl Conn {
    fn tcp(&self) -> &std::net::TcpStream {
        match self {
            Conn::Plain(s) => s,
            Conn::Tls(s) => &s.sock,
        }
    }
}

impl Read for Conn {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Conn::Plain(s) => s.read(b),
            Conn::Tls(s) => s.read(b),
        }
    }
}

impl Write for Conn {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        match self {
            Conn::Plain(s) => s.write(b),
            Conn::Tls(s) => s.write(b),
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Conn::Plain(s) => s.flush(),
            Conn::Tls(s) => s.flush(),
        }
    }
}

fn ws_urls() -> Vec<String> {
    match std::env::var("KARO_GEYSER_WS") {
        Ok(v) if !v.is_empty() => v.split(',').map(String::from).collect(),
        _ => vec!["wss://api.geysermc.org/ws".into(), "wss://ws.geysermc.org/ws".into()],
    }
}

fn tls_config() -> Arc<rustls::ClientConfig> {
    static C: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    C.get_or_init(|| {
        let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
        let c = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()
            .expect("TLS の版")
            .with_root_certificates(roots)
            .with_no_client_auth();
        Arc::new(c)
    })
    .clone()
}

/// つないで、HTTP の Upgrade まで済ませる（残りのバイトも返す）
fn ws_connect(url: &str) -> Result<(Conn, Vec<u8>), String> {
    let (tls, rest) = if let Some(r) = url.strip_prefix("wss://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("ws://") {
        (false, r)
    } else {
        return Err("ws の URL でない".into());
    };
    let (hostport, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let host = hostport.split(':').next().unwrap_or(hostport).to_string();
    let addr = if hostport.contains(':') { hostport.to_string() } else { format!("{hostport}:{}", if tls { 443 } else { 80 }) };
    use std::net::ToSocketAddrs;
    let sa = addr.to_socket_addrs().map_err(|e| e.to_string())?.next().ok_or("名前を引けない")?;
    let tcp = std::net::TcpStream::connect_timeout(&sa, Duration::from_secs(10)).map_err(|e| e.to_string())?;
    tcp.set_read_timeout(Some(Duration::from_secs(10))).ok();
    tcp.set_write_timeout(Some(Duration::from_secs(10))).ok();
    tcp.set_nodelay(true).ok();
    let mut conn = if tls {
        let name = rustls::pki_types::ServerName::try_from(host.clone()).map_err(|e| e.to_string())?;
        let c = rustls::ClientConnection::new(tls_config(), name).map_err(|e| e.to_string())?;
        Conn::Tls(Box::new(rustls::StreamOwned::new(c, tcp)))
    } else {
        Conn::Plain(tcp)
    };
    let mut key = [0u8; 16];
    getrandom::fill(&mut key).map_err(|e| e.to_string())?;
    let key = STANDARD.encode(key);
    let req = format!("GET {path} HTTP/1.1\r\nHost: {hostport}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\nUser-Agent: {UA}\r\n\r\n");
    conn.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
    conn.flush().map_err(|e| e.to_string())?;
    let mut buf = vec![];
    let mut tmp = [0u8; 4096];
    let end = loop {
        let n = conn.read(&mut tmp).map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("返事の途中で切れた".into());
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        if buf.len() > 16384 {
            return Err("返事の頭が長すぎる".into());
        }
    };
    let head = String::from_utf8_lossy(&buf[..end]).to_string();
    let status = head.lines().next().unwrap_or("");
    if !status.contains(" 101") {
        return Err(format!("Upgrade されない: {status}"));
    }
    let accept = {
        use sha1::Digest;
        let mut h = sha1::Sha1::new();
        h.update(key.as_bytes());
        h.update(b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
        let d: [u8; 20] = h.finalize().into();
        STANDARD.encode(d)
    };
    if !head.lines().any(|l| l.to_ascii_lowercase().starts_with("sec-websocket-accept:") && l.split(':').nth(1).map(str::trim) == Some(accept.as_str())) {
        return Err("Sec-WebSocket-Accept が合わない".into());
    }
    conn.tcp().set_read_timeout(Some(Duration::from_millis(500))).ok();
    Ok((conn, buf[end..].to_vec()))
}

/// クライアントから送るフレーム（マスクあり）
fn ws_frame(op: u8, payload: &[u8]) -> Vec<u8> {
    let mut f = vec![0x80 | op];
    let n = payload.len();
    if n < 126 {
        f.push(0x80 | n as u8);
    } else if n < 65536 {
        f.push(0x80 | 126);
        f.extend_from_slice(&(n as u16).to_be_bytes());
    } else {
        f.push(0x80 | 127);
        f.extend_from_slice(&(n as u64).to_be_bytes());
    }
    let mut mask = [0u8; 4];
    let _ = getrandom::fill(&mut mask);
    f.extend_from_slice(&mask);
    f.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
    f
}

/// buf の頭から 1 フレーム（fin・op・中身）。足りなければ None
fn ws_parse(buf: &mut Vec<u8>) -> Result<Option<(bool, u8, Vec<u8>)>, String> {
    if buf.len() < 2 {
        return Ok(None);
    }
    let fin = buf[0] & 0x80 != 0;
    let op = buf[0] & 0x0f;
    let masked = buf[1] & 0x80 != 0;
    let mut n = (buf[1] & 0x7f) as u64;
    let mut off = 2;
    if n == 126 {
        if buf.len() < 4 {
            return Ok(None);
        }
        n = u16::from_be_bytes([buf[2], buf[3]]) as u64;
        off = 4;
    } else if n == 127 {
        if buf.len() < 10 {
            return Ok(None);
        }
        n = u64::from_be_bytes(buf[2..10].try_into().unwrap());
        off = 10;
    }
    if n > 1 << 20 {
        return Err("フレームが大きすぎる".into());
    }
    let mk = if masked {
        if buf.len() < off + 4 {
            return Ok(None);
        }
        let m: [u8; 4] = buf[off..off + 4].try_into().unwrap();
        off += 4;
        Some(m)
    } else {
        None
    };
    let n = n as usize;
    if buf.len() < off + n {
        return Ok(None);
    }
    let mut p: Vec<u8> = buf[off..off + n].to_vec();
    if let Some(m) = mk {
        for (i, b) in p.iter_mut().enumerate() {
            *b ^= m[i % 4];
        }
    }
    buf.drain(..off + n);
    Ok(Some((fin, op, p)))
}

fn ws_worker(rx: Receiver<Upload>, tx: Sender<Res>) {
    let urls = ws_urls();
    let mut which = 0usize;
    let mut queue: Vec<Upload> = vec![];
    loop {
        if queue.is_empty() {
            match rx.recv() {
                Ok(u) => queue.push(u),
                Err(_) => return,
            }
        }
        while let Ok(u) = rx.try_recv() {
            queue.push(u);
        }
        let fail_all = |queue: &mut Vec<Upload>, why: &str| {
            for Upload(xuid, _) in queue.drain(..) {
                let _ = tx.send(Res::Bedrock { xuid, tex: None, from_upload: true, why: why.into() });
            }
        };
        let url = &urls[which % urls.len()];
        let (mut conn, mut buf) = match ws_connect(url) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("skins: GeyserMC（{url}）につなげない: {e}");
                which += 1;
                fail_all(&mut queue, &e);
                std::thread::sleep(Duration::from_secs(10));
                continue;
            }
        };
        eprintln!("skins: GeyserMC（{url}）につないだ");
        // 送った人（xuid → 送った時刻）
        let mut waiting: HashMap<String, Instant> = HashMap::new();
        let mut last_ping = Instant::now();
        let mut idle_since = Instant::now();
        let mut msg: Vec<u8> = vec![];
        let why = 'conn: loop {
            let mut write_err = None;
            for Upload(xuid, body) in std::mem::take(&mut queue) {
                // 書けなかった人も待ちに入れる（切れたら GET へ回す）
                if write_err.is_none() {
                    if let Err(e) = conn.write_all(&ws_frame(1, body.as_bytes())) {
                        write_err = Some(e.to_string());
                    }
                }
                waiting.insert(xuid, Instant::now());
            }
            if let Some(e) = write_err {
                break 'conn e;
            }
            let _ = conn.flush();
            // 読む
            let mut tmp = [0u8; 8192];
            match conn.read(&mut tmp) {
                Ok(0) => break 'conn "相手が閉じた".into(),
                Ok(n) => buf.extend_from_slice(&tmp[..n]),
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                Err(e) => break 'conn e.to_string(),
            }
            loop {
                match ws_parse(&mut buf) {
                    Ok(Some((fin, op, p))) => match op {
                        0 | 1 | 2 => {
                            msg.extend_from_slice(&p);
                            if fin {
                                let m = std::mem::take(&mut msg);
                                ws_message(&m, &mut waiting, &tx);
                            }
                        }
                        8 => {
                            let reason = String::from_utf8_lossy(p.get(2..).unwrap_or(&[])).to_string();
                            let _ = conn.write_all(&ws_frame(8, p.get(..2).unwrap_or(&[])));
                            break 'conn format!("閉じられた {reason}");
                        }
                        9 => {
                            let _ = conn.write_all(&ws_frame(10, &p));
                        }
                        _ => {}
                    },
                    Ok(None) => break,
                    Err(e) => break 'conn e,
                }
            }
            // 返事の来ない人
            let late: Vec<String> = waiting.iter().filter(|(_, t)| t.elapsed() > UPLOAD_WAIT).map(|(x, _)| x.clone()).collect();
            for x in late {
                waiting.remove(&x);
                let _ = tx.send(Res::Bedrock { xuid: x, tex: None, from_upload: true, why: "返事が来ない".into() });
            }
            if last_ping.elapsed() > Duration::from_secs(10) {
                last_ping = Instant::now();
                if let Err(e) = conn.write_all(&ws_frame(9, b"")) {
                    break 'conn e.to_string();
                }
            }
            // 新しく上げる人
            while let Ok(u) = rx.try_recv() {
                queue.push(u);
            }
            if !waiting.is_empty() || !queue.is_empty() {
                idle_since = Instant::now();
            } else if idle_since.elapsed() > Duration::from_secs(120) {
                let _ = conn.write_all(&ws_frame(8, &1000u16.to_be_bytes()));
                break 'conn String::new();
            }
        };
        if !why.is_empty() {
            eprintln!("skins: GeyserMC との接続が切れた: {why}");
            if why.contains("protocol") || why.contains("Upgrade") {
                which += 1;
            }
        }
        for (xuid, _) in waiting {
            let _ = tx.send(Res::Bedrock { xuid, tex: None, from_upload: true, why: format!("接続が切れた {why}") });
        }
        if !why.is_empty() {
            std::thread::sleep(Duration::from_secs(8));
        }
    }
}

/// GeyserMC からの文（event_id 0 接続・1 数・2 待ち行列・3 上がった・5 知らせ）
fn ws_message(m: &[u8], waiting: &mut HashMap<String, Instant>, tx: &Sender<Res>) {
    let Ok(j) = serde_json::from_slice::<Value>(m) else { return };
    if let Some(e) = j.get("error") {
        eprintln!("skins: GeyserMC のエラー: {e}");
        return;
    }
    match j["event_id"].as_i64() {
        Some(3) => {
            let xuid = match &j["xuid"] {
                Value::String(s) => s.clone(),
                v => v.to_string(),
            };
            if waiting.remove(&xuid).is_none() {
                return;
            }
            let tex = if j["success"].as_bool() == Some(true) {
                match (j["data"]["value"].as_str(), j["data"]["signature"].as_str()) {
                    (Some(v), Some(s)) => Some((v.to_string(), s.to_string())),
                    _ => None,
                }
            } else {
                None
            };
            let _ = tx.send(Res::Bedrock { xuid, why: if tex.is_none() { "上げられなかった".into() } else { String::new() }, tex, from_upload: true });
        }
        Some(5) => eprintln!("skins: GeyserMC から: {}", j["message"].as_str().unwrap_or("")),
        Some(2) => {}
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 色ごとに塗った 64x32 の肌を作り、64x64 に直して、左脚・左腕が右の写しになっているか
    #[test]
    fn legacy_skin() {
        let mut px = vec![0u8; 64 * 32 * 4];
        for y in 0..32 {
            for x in 0..64 {
                let i = (y * 64 + x) * 4;
                px[i..i + 4].copy_from_slice(&[x as u8, y as u8, 7, 255]);
            }
        }
        let out = to_bedrock_skin(64, 32, px).unwrap();
        assert_eq!(out.len(), 64 * 64 * 4);
        // 左脚の上面（20..24, 48..52）は右脚の上面（4..8, 16..20）を左右反転
        let at = |x: usize, y: usize| out[(y * 64 + x) * 4..(y * 64 + x) * 4 + 4].to_vec();
        assert_eq!(at(20, 48), vec![7, 16, 7, 255]);
        assert_eq!(at(23, 48), vec![4, 16, 7, 255]);
        // 左腕の前（36..40, 52..64）は右腕の前（44..48, 20..32）を反転
        assert_eq!(at(36, 52), vec![47, 20, 7, 255]);
    }

    #[test]
    fn textures_url() {
        assert_eq!(texture_url("http://textures.minecraft.net/texture/abc"), Some("https://textures.minecraft.net/texture/abc".into()));
        assert_eq!(texture_url("http://evil.example/texture/abc"), None);
        assert_eq!(texture_url("http://textures.minecraft.net@evil/x"), None);
        let v = STANDARD.encode(r#"{"textures":{"SKIN":{"url":"http://textures.minecraft.net/texture/aa","metadata":{"model":"slim"}},"CAPE":{"url":"http://textures.minecraft.net/texture/bb"}}}"#);
        let (s, c, slim) = parse_textures(&v).unwrap();
        assert!(slim && s.ends_with("/aa") && c.unwrap().ends_with("/bb"));
    }

    #[test]
    fn ws_frames() {
        let mut f = ws_frame(1, b"hello");
        // マスクを外したものを読めるか（サーバーからのフレームはマスク無しだが、両方読める）
        let got = ws_parse(&mut f).unwrap().unwrap();
        assert_eq!((got.0, got.1, got.2.as_slice()), (true, 1, &b"hello"[..]));
        assert!(f.is_empty());
    }
}
