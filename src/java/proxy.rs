//! Java 版のサーバー移動（中継・BungeeCord / Velocity 型）。
//!
//! 外に開いている Java の口はロビーの 1 つ（25565）だけ。Java の人はロビーの KDS につないだまま、サーバー移動のときに
//! ロビーの KDS（中継元）が行き先の KDS（中継の行き先）へ Java の接続を張り、クライアントとの間でパケットを取り次ぐ。
//!
//! - 切らずに移す: クライアントへ START_CONFIGURATION（play → configuration。1.20.2 から）を送り、返事
//!   （CONFIGURATION_ACKNOWLEDGED）が来たら、行き先の configuration（登録表・タグ・パック・FINISH）をそのまま流す。
//!   行き先の login は中継元が先に済ませておく（つながらなければ移さずに知らせる）。
//! - 中継元（KARO_JAVA_PROXY を書いた KDS）: 行き先の表 `名前=ホスト:口,…`（`名前=self` はこのサーバー自身）。
//!   移動の行き先（transferPlayer の hostname:port・/transfer・/server の名前）は、名前そのもの（口は何でも）か、
//!   KARO_JAVA_PROXY_MAP=`ホスト:口=名前,…`（統合版のアドレス → 名前）で引く。
//! - 中継の行き先（KARO_JAVA_BACKEND=1 の KDS）: login の始めに LOGIN の CUSTOM_QUERY（karo:forward・使い捨ての値）を送り、
//!   中継元の返事（名前・UUID・XUID・肌の性質・本人の IP・時刻）を共有の秘密の HMAC-SHA256 で確かめる。合わなければ入れない
//!   （外から直接つないで名乗っても通らない）。秘密は KARO_JAVA_FORWARD_SECRET（無ければ KARO_PEER_TOKEN）。両方に同じ値。
//! - 行き先にいる人の移動（transferPlayer など）: 行き先の KDS は Transfer を送らず、play の CUSTOM_PAYLOAD `karo:transfer`
//!   （ホスト・口）を中継元へ送る。中継元が受け取って、自分（self）なら configuration からロビーへ入れ直し、ほかなら次の行き先へつなぎ替える。
//! - 行き先が落ちた（DISCONNECT なしで切れた）: プレイ中ならロビーへ戻す。DISCONNECT（キック・BAN・入れ替え）はそのまま本人へ。
//! - リソースパック: 行き先の RESOURCE_PACK_PUSH の URL は、本人が最初に使ったホスト名と口（= ロビーの口）を指す。
//!   ロビーの HTTP は自分のパックでない karo-<sha1>.zip を、そのパックを出した行き先から取って返す（rpack.rs）。

use super::codec::{R, W};
use super::data::JavaData;
use super::net::{Cfg, Reader, ToMain, WCmd};
use std::collections::HashMap;
use std::io;
use std::net::{SocketAddr, TcpStream};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

// ───────── 設定 ─────────

/// 中継の行き先として動く（KARO_JAVA_BACKEND=1）。中継元の名乗りの無い接続は入れない
pub fn backend_mode() -> bool {
    static B: OnceLock<bool> = OnceLock::new();
    *B.get_or_init(|| std::env::var("KARO_JAVA_BACKEND").is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true")))
}

fn secret() -> Option<&'static [u8]> {
    static S: OnceLock<Option<Vec<u8>>> = OnceLock::new();
    S.get_or_init(|| {
        let v = std::env::var("KARO_JAVA_FORWARD_SECRET").ok().filter(|v| !v.trim().is_empty()).or_else(|| std::env::var("KARO_PEER_TOKEN").ok().filter(|v| !v.trim().is_empty()))?;
        let v = v.trim().as_bytes().to_vec();
        if v.len() < 16 {
            eprintln!("java: 中継の秘密（KARO_JAVA_FORWARD_SECRET）が短すぎる（16 バイト以上）。中継を使わない");
            return None;
        }
        Some(v)
    })
    .as_deref()
}

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// このサーバー自身
    Local,
    /// 行き先の名前と Java の口
    Backend(String, String),
}

fn servers() -> &'static Vec<(String, Option<String>)> {
    static S: OnceLock<Vec<(String, Option<String>)>> = OnceLock::new();
    S.get_or_init(|| parse_servers(&std::env::var("KARO_JAVA_PROXY").unwrap_or_default()))
}

fn parse_servers(v: &str) -> Vec<(String, Option<String>)> {
    v.split(',')
        .filter_map(|e| {
            let (n, a) = e.trim().split_once('=')?;
            let (n, a) = (n.trim(), a.trim());
            (!n.is_empty() && !a.is_empty()).then(|| (n.to_string(), (!a.eq_ignore_ascii_case("self")).then(|| a.to_string())))
        })
        .collect()
}

/// 中継元として動く（行き先の表がある）
pub fn proxy_mode() -> bool {
    !servers().is_empty()
}

/// 移動の行き先 → 中継の行き先。表に無ければ None（今までの Transfer）
pub fn resolve(host: &str, port: u16) -> Option<Target> {
    resolve_in(servers(), &std::env::var("KARO_JAVA_PROXY_MAP").unwrap_or_default(), host, port)
}

fn resolve_in(servers: &[(String, Option<String>)], map: &str, host: &str, port: u16) -> Option<Target> {
    if servers.is_empty() {
        return None;
    }
    let host = host.trim().trim_end_matches('.');
    let by_name = |n: &str| servers.iter().find(|(k, _)| k.eq_ignore_ascii_case(n)).map(|(k, a)| a.clone().map(|a| Target::Backend(k.clone(), a)).unwrap_or(Target::Local));
    let mapped = map.split(',').find_map(|e| {
        let (addr, name) = e.trim().rsplit_once('=')?;
        let hit = match addr.rsplit_once(':') {
            Some((h, p)) => h.eq_ignore_ascii_case(host) && p.parse() == Ok(port),
            None => addr.eq_ignore_ascii_case(host),
        };
        hit.then(|| name.trim().to_string())
    });
    match mapped {
        Some(n) => by_name(&n),
        None => by_name(host),
    }
}

// ───────── 名乗り（HMAC-SHA256） ─────────

fn sha256(parts: &[&[u8]]) -> [u8; 32] {
    use sha2::Digest;
    let mut h = sha2::Sha256::new();
    for p in parts {
        h.update(p);
    }
    h.finalize().into()
}

fn hmac(key: &[u8], msg: &[&[u8]]) -> [u8; 32] {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        k[..32].copy_from_slice(&sha256(&[key]));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let ipad: Vec<u8> = k.iter().map(|b| b ^ 0x36).collect();
    let opad: Vec<u8> = k.iter().map(|b| b ^ 0x5c).collect();
    let mut inner_parts: Vec<&[u8]> = vec![&ipad];
    inner_parts.extend_from_slice(msg);
    let inner = sha256(&inner_parts);
    sha256(&[&opad, &inner])
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

const FORWARD_CHANNEL: &str = "karo:forward";
const TRANSFER_CHANNEL: &str = "karo:transfer";
/// 名乗りの時刻のずれの許し（秒）
const FORWARD_SKEW: i64 = 60;

fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// 中継元が名乗る中身（JSON）と署名
fn sign_forward(key: &[u8], nonce: &[u8], info: &serde_json::Value) -> Vec<u8> {
    let json = info.to_string().into_bytes();
    let mac = hmac(key, &[nonce, &json]);
    let mut w = W::new();
    w.byte_array(&json);
    w.bytes(&mac);
    w.0
}

/// 中継の行き先が確かめる。合えば JSON
fn verify_forward(key: &[u8], nonce: &[u8], payload: &[u8]) -> io::Result<serde_json::Value> {
    let mut rd = R::new(payload);
    let json = rd.byte_array()?;
    let mac = rd.take(32)?;
    if !ct_eq(mac, &hmac(key, &[nonce, json])) {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "中継元の名乗りの署名が合わない"));
    }
    let v: serde_json::Value = serde_json::from_slice(json).map_err(|e| io::Error::other(format!("名乗りの JSON: {e}")))?;
    let t = v["t"].as_i64().unwrap_or(0);
    if (now_secs() - t).abs() > FORWARD_SKEW {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "中継元の名乗りの時刻が古い"));
    }
    Ok(v)
}

/// 中継の行き先で確かめた人
pub struct Forwarded {
    pub name: String,
    pub uuid: [u8; 16],
    pub xuid: String,
    pub props: Vec<(String, String, Option<String>)>,
    pub online: bool,
    pub addr: Option<SocketAddr>,
}

/// 中継の行き先: login の始め（HELLO の後）に名乗りを求めて確かめる（net.rs の conn から）
pub(super) fn accept_forward(r: &mut Reader, tx: &Sender<WCmd>, data: &JavaData, hello_name: &str) -> io::Result<Forwarded> {
    let Some(key) = secret() else {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "中継の秘密（KARO_JAVA_FORWARD_SECRET）が無いので中継を受けられない"));
    };
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).map_err(|e| io::Error::other(e.to_string()))?;
    let qid: i32 = 0x4b52;
    let mut w = W::packet(data.pid("login", "clientbound", "CLIENTBOUND_CUSTOM_QUERY"));
    w.varint(qid).string(FORWARD_CHANNEL).bytes(&nonce);
    let _ = tx.send(WCmd::Pkt(w.finish()));
    let p = r.packet()?;
    let mut rd = R::new(&p);
    if rd.varint()? != data.pid("login", "serverbound", "SERVERBOUND_CUSTOM_QUERY_ANSWER") {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "中継元の名乗りでない（直接つないだ）"));
    }
    if rd.varint()? != qid || !rd.bool()? {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "中継元の名乗りが無い（直接つないだ）"));
    }
    let v = verify_forward(key, &nonce, &p[rd.off..])?;
    let name = v["name"].as_str().unwrap_or("").to_string();
    let uuid = super::codec::parse_uuid(v["uuid"].as_str().unwrap_or("")).ok_or_else(|| io::Error::other("名乗りに UUID が無い"))?;
    if name != hello_name {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "名乗りの名前が login と違う"));
    }
    let props = v["props"]
        .as_array()
        .map(|a| a.iter().filter_map(|p| Some((p[0].as_str()?.to_string(), p[1].as_str()?.to_string(), p[2].as_str().map(String::from)))).collect())
        .unwrap_or_default();
    Ok(Forwarded {
        name,
        uuid,
        xuid: v["xuid"].as_str().unwrap_or("").to_string(),
        props,
        online: v["online"].as_bool().unwrap_or(false),
        addr: v["addr"].as_str().and_then(|a| a.parse().ok()),
    })
}

// ───────── 接続ごとの状態 ─────────

pub(super) struct Info {
    pub id: u64,
    pub tx: Sender<WCmd>,
    pub name: String,
    pub uuid: [u8; 16],
    pub props: Vec<(String, String, Option<String>)>,
    pub online: bool,
    pub addr: SocketAddr,
    pub hs_host: String,
    pub hs_port: u16,
    pub proto: i32,
    pub xuid: String,
    pub cfg: Cfg,
}

struct Backend {
    name: String,
    addr: String,
    tx: Sender<WCmd>,
    serial: u64,
    /// 読む側のスレッドが動いている（切れたら false）
    alive: std::sync::atomic::AtomicBool,
}

impl Backend {
    fn close(&self) {
        let _ = self.tx.send(WCmd::Close);
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Phase {
    Config,
    Play,
}

enum Route {
    /// このサーバーで遊んでいる（パケットは本体へ）
    Local,
    /// START_CONFIGURATION を送った。返事が来たら行き先へ
    Pending(Arc<Backend>),
    /// 行き先へ取り次いでいる
    Remote(Arc<Backend>),
    /// START_CONFIGURATION を送った。返事が来たらこのサーバーで configuration からやり直す
    Rejoin,
    Closed,
}

struct State {
    info: Info,
    route: Route,
    /// クライアントの段階（取り次いでいる間）
    cphase: Phase,
    /// つないだばかりの行き先（buf_serial）から来たもの。Pending で返事が来たら流す
    buf: Vec<Vec<u8>>,
    buf_serial: u64,
    /// つながった次の行き先（本体が抜けさせるのを待つ）
    next: Option<Arc<Backend>>,
    /// つなぎ替えの途中（重ねて頼まれたら断る）
    busy: bool,
}

pub struct Link {
    id: u64,
    data: &'static JavaData,
    st: Mutex<State>,
}

static LINKS: Mutex<Option<HashMap<u64, Arc<Link>>>> = Mutex::new(None);
static GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
/// 本体への出口（Switch・SwitchFailed）
static TO_MAIN: Mutex<Option<Sender<ToMain>>> = Mutex::new(None);
/// 行き先のパックのファイル名（karo-<sha1>.zip）→ 出した行き先の Java の口
static PACKS: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

pub(super) fn set_to_main(tx: Sender<ToMain>) {
    *TO_MAIN.lock().unwrap() = Some(tx);
}

fn to_main(m: ToMain) {
    if let Some(t) = TO_MAIN.lock().unwrap().as_ref() {
        let _ = t.send(m);
    }
}

fn link(id: u64) -> Option<Arc<Link>> {
    LINKS.lock().unwrap().as_ref().and_then(|m| m.get(&id).cloned())
}

pub(super) fn register(info: Info) -> Arc<Link> {
    let id = info.id;
    // 同じ Java のアカウントが行き先にいる（ロビーの本体には居ない）まま入り直した: 前の接続を「別の場所でログイン」で切る。
    // ロビーの本体にいる前の接続は本体が切る（mod.rs の二重ログイン）
    let olds: Vec<Arc<Link>> = LINKS.lock().unwrap().as_ref().map(|m| m.values().filter(|l| l.id != id).cloned().collect()).unwrap_or_default();
    for o in olds {
        let mut st = o.st.lock().unwrap();
        if st.info.uuid != info.uuid || matches!(st.route, Route::Local | Route::Closed) {
            continue;
        }
        eprintln!("java: 中継: 二重ログイン: {} の前の接続（行き先にいる）を切る", st.info.name);
        let ph = if matches!(st.route, Route::Remote(_)) { st.cphase } else { Phase::Play };
        let mut w = W::packet(o.data.pid(if ph == Phase::Play { "play" } else { "configuration" }, "clientbound", "CLIENTBOUND_DISCONNECT"));
        w.text("別の場所からログインしました");
        // Pending・Rejoin（START_CONFIGURATION を送った後）は、クライアントが configuration に入ったか分からないので何も送らず閉じる
        if matches!(st.route, Route::Remote(_)) {
            let _ = st.info.tx.send(WCmd::Pkt(w.finish()));
        }
        let _ = st.info.tx.send(WCmd::Close);
        match std::mem::replace(&mut st.route, Route::Closed) {
            Route::Pending(b) | Route::Remote(b) => b.close(),
            _ => {}
        }
        if let Some(b) = st.next.take() {
            b.close();
        }
    }
    let l = Arc::new(Link { id, data: super::data::get(), st: Mutex::new(State { info, route: Route::Local, cphase: Phase::Play, buf: vec![], buf_serial: 0, next: None, busy: false }) });
    LINKS.lock().unwrap().get_or_insert_with(HashMap::new).insert(id, l.clone());
    l
}

/// クライアントが切れた: 行き先も閉じる
pub(super) fn client_closed(id: u64) {
    mark_forwarded(id, false);
    let Some(l) = LINKS.lock().unwrap().as_mut().and_then(|m| m.remove(&id)) else { return };
    let mut st = l.st.lock().unwrap();
    match std::mem::replace(&mut st.route, Route::Closed) {
        Route::Pending(b) | Route::Remote(b) => b.close(),
        _ => {}
    }
    if let Some(b) = st.next.take() {
        b.close();
    }
}

pub(super) fn cfg_of(l: &Link) -> Cfg {
    l.st.lock().unwrap().info.cfg.clone()
}

pub(super) fn xuid_of(l: &Link) -> String {
    l.st.lock().unwrap().info.xuid.clone()
}

/// このサーバーで configuration をやり直した（本体へ Ready を送る前）
pub(super) fn set_local(l: &Link, cfg: Cfg) {
    let mut st = l.st.lock().unwrap();
    st.info.cfg = cfg;
    st.route = Route::Local;
    st.busy = false;
}

static FORWARDED: Mutex<Option<std::collections::HashSet<u64>>> = Mutex::new(None);

/// 中継されて来た接続か（中継の行き先で）
pub(crate) fn is_forwarded(id: u64) -> bool {
    FORWARDED.lock().unwrap().as_ref().is_some_and(|s| s.contains(&id))
}

pub(super) fn mark_forwarded(id: u64, on: bool) {
    let mut g = FORWARDED.lock().unwrap();
    let s = g.get_or_insert_with(Default::default);
    if on {
        s.insert(id);
    } else {
        s.remove(&id);
    }
}

/// 本体が決めた XUID を覚える（行き先へ名乗るときに使う）
pub(crate) fn set_xuid(id: u64, xuid: &str) {
    if let Some(l) = link(id) {
        l.st.lock().unwrap().info.xuid = xuid.to_string();
    }
}

pub(super) enum Fwd {
    Main(Vec<u8>),
    Done,
    Rejoin,
}

/// クライアントから届いた 1 パケット（net.rs の読む側のスレッド）
pub(super) fn from_client(l: &Link, p: Vec<u8>) -> Fwd {
    let data = l.data;
    let mut st = l.st.lock().unwrap();
    if matches!(st.route, Route::Local) {
        // 遊んでいる間の設定の変化も覚えておく（行き先へ渡す）
        let mut rd = R::new(&p);
        if rd.varint().ok() == Some(data.pid("play", "serverbound", "SERVERBOUND_CLIENT_INFORMATION")) {
            super::net::read_client_info(&mut st.info.cfg, &p[rd.off..]);
        }
        return Fwd::Main(p);
    }
    let mut rd = R::new(&p);
    let pid = rd.varint().unwrap_or(-1);
    if debug() && !matches!(st.route, Route::Remote(_)) {
        eprintln!("java-debug: 中継: クライアントから {pid}（{} バイト）", p.len());
    }
    let ack = pid == data.pid("play", "serverbound", "SERVERBOUND_CONFIGURATION_ACKNOWLEDGED");
    match &st.route {
        Route::Local | Route::Closed => Fwd::Done,
        Route::Pending(b) => {
            if ack && st.cphase == Phase::Play {
                let b = b.clone();
                if debug() {
                    eprintln!("java-debug: 中継: {} の返事（CONFIGURATION_ACKNOWLEDGED）・溜めた {} 個を流す", st.info.name, st.buf.len());
                }
                for pk in std::mem::take(&mut st.buf) {
                    let _ = st.info.tx.send(WCmd::Pkt(pk));
                }
                st.route = Route::Remote(b);
                st.cphase = Phase::Config;
                st.busy = false;
                let _ = st.info.tx.send(WCmd::Phase(1));
            }
            Fwd::Done
        }
        Route::Rejoin => {
            if ack {
                st.cphase = Phase::Config;
                let _ = st.info.tx.send(WCmd::Phase(1));
                return Fwd::Rejoin;
            }
            Fwd::Done
        }
        Route::Remote(b) => {
            let b = b.clone();
            match st.cphase {
                Phase::Config => {
                    if pid == data.pid("configuration", "serverbound", "SERVERBOUND_CLIENT_INFORMATION") {
                        super::net::read_client_info(&mut st.info.cfg, &p[rd.off..]);
                    } else if pid == data.pid("configuration", "serverbound", "SERVERBOUND_FINISH_CONFIGURATION") {
                        st.cphase = Phase::Play;
                        let _ = st.info.tx.send(WCmd::Phase(2));
                    }
                }
                Phase::Play => {
                    if pid == data.pid("play", "serverbound", "SERVERBOUND_CLIENT_INFORMATION") {
                        super::net::read_client_info(&mut st.info.cfg, &p[rd.off..]);
                    } else if ack {
                        st.cphase = Phase::Config;
                    }
                }
            }
            let _ = b.tx.send(WCmd::Pkt(p));
            Fwd::Done
        }
    }
}

fn debug() -> bool {
    static D: OnceLock<bool> = OnceLock::new();
    *D.get_or_init(|| std::env::var("KARO_JAVA_DEBUG").is_ok_and(|v| v == "1"))
}

fn chat(data: &JavaData, tx: &Sender<WCmd>, msg: &str) {
    let mut w = W::packet(data.pid("play", "clientbound", "CLIENTBOUND_SYSTEM_CHAT"));
    w.text(msg).bool(false);
    let _ = tx.send(WCmd::Pkt(w.finish()));
}

fn start_config(data: &JavaData, tx: &Sender<WCmd>) {
    let _ = tx.send(WCmd::Pkt(W::packet(data.pid("play", "clientbound", "CLIENTBOUND_START_CONFIGURATION")).finish()));
}

// ───────── 中継元: 移す ─────────

/// 本体から（このサーバーで遊んでいる人を行き先へ）。つながったら ToMain::Switch、だめなら SwitchFailed
pub(crate) fn begin(id: u64, name: String, addr: String) -> Result<(), String> {
    let Some(l) = link(id) else { return Err("接続が見つからない".into()) };
    {
        let mut st = l.st.lock().unwrap();
        if st.busy || !matches!(st.route, Route::Local) {
            return Err("移動の途中です".into());
        }
        st.busy = true;
    }
    let _ = std::thread::Builder::new().name("java-proxy-conn".into()).spawn(move || match connect(&l, &name, &addr) {
        Ok(b) => {
            l.st.lock().unwrap().next = Some(b);
            to_main(ToMain::Switch(id));
        }
        Err(e) => {
            eprintln!("java: 中継: {} を {name}（{addr}）へつなげない: {e}", l.st.lock().unwrap().info.name);
            l.st.lock().unwrap().busy = false;
            to_main(ToMain::SwitchFailed(id, format!("{name} へつながりません（{e}）")));
        }
    });
    Ok(())
}

/// 本体がこの人を抜けさせた（保存・playerLeave 済み）: START_CONFIGURATION を送って行き先へ切り替える。行き先が無ければ false
pub(crate) fn start_pending(id: u64) -> bool {
    let Some(l) = link(id) else { return false };
    let mut st = l.st.lock().unwrap();
    if !matches!(st.route, Route::Local) {
        if let Some(b) = st.next.take() {
            b.close();
        }
        return false;
    }
    let Some(b) = st.next.take().filter(|b| b.alive.load(std::sync::atomic::Ordering::SeqCst)) else {
        // 本体が抜けさせている間に行き先が切れた: このサーバーへ入れ直す（本体からはもう抜けている）
        eprintln!("java: 中継: {} の行き先が移る前に切れた。このサーバーへ入れ直す", st.info.name);
        chat(l.data, &st.info.tx, "§c行き先との接続が切れました");
        st.route = Route::Rejoin;
        st.busy = true;
        start_config(l.data, &st.info.tx);
        return false;
    };
    eprintln!("java: 中継: {} を {}（{}）へ移す", st.info.name, b.name, b.addr);
    if st.buf_serial != b.serial {
        st.buf.clear();
    }
    st.route = Route::Pending(b);
    st.cphase = Phase::Play;
    start_config(l.data, &st.info.tx);
    true
}

/// 本体が抜けさせられなかった（もういない）: つないだ行き先を閉じる
pub(crate) fn cancel_pending(id: u64) {
    if let Some(l) = link(id) {
        let mut st = l.st.lock().unwrap();
        if let Some(b) = st.next.take() {
            b.close();
        }
        st.busy = false;
    }
}

/// 行き先から karo:transfer が来た（行き先にいる人を、ほかの行き先かこのサーバーへ）
fn transfer_from_backend(l: Arc<Link>, from_gen: u64, host: String, port: u16) {
    let data = l.data;
    // 名前が空 = 中継元へ戻す（行き先が止まる・入れ替えるとき。mod.rs の shutdown）
    let target = if host.is_empty() { Some(Target::Local) } else { resolve(&host, port) };
    let mut st = l.st.lock().unwrap();
    let cur = match &st.route {
        Route::Remote(b) if b.serial == from_gen => b.clone(),
        _ => return,
    };
    if st.cphase != Phase::Play || st.busy {
        chat(data, &st.info.tx, "§c移動の途中です");
        return;
    }
    match target {
        None => {
            eprintln!("java: 中継: {} の行き先 {host}:{port} が表（KARO_JAVA_PROXY）に無い", st.info.name);
            chat(data, &st.info.tx, &format!("§cこの行き先（{host}:{port}）は Java 版ではまだ移れません"));
        }
        Some(Target::Local) => {
            eprintln!("java: 中継: {} を {} からこのサーバーへ戻す", st.info.name, cur.name);
            st.route = Route::Rejoin;
            st.busy = true;
            start_config(data, &st.info.tx);
            cur.close();
        }
        Some(Target::Backend(name, _)) if name == cur.name => {
            chat(data, &st.info.tx, "§eもうそのサーバーにいます");
        }
        Some(Target::Backend(name, addr)) => {
            st.busy = true;
            drop(st);
            let l2 = l.clone();
            let _ = std::thread::Builder::new().name("java-proxy-conn".into()).spawn(move || {
                let r = connect(&l2, &name, &addr);
                let mut st = l2.st.lock().unwrap();
                st.busy = false;
                let still = matches!(&st.route, Route::Remote(b) if b.serial == from_gen) && st.cphase == Phase::Play;
                match r {
                    Ok(nb) if still && nb.alive.load(std::sync::atomic::Ordering::SeqCst) => {
                        eprintln!("java: 中継: {} を {} から {name}（{addr}）へ移す", st.info.name, cur.name);
                        if st.buf_serial != nb.serial {
                            st.buf.clear();
                        }
                        st.route = Route::Pending(nb);
                        st.busy = true;
                        start_config(data, &st.info.tx);
                        cur.close();
                    }
                    Ok(nb) => nb.close(),
                    Err(e) => {
                        eprintln!("java: 中継: {} を {name}（{addr}）へつなげない: {e}", st.info.name);
                        if still {
                            chat(data, &st.info.tx, &format!("§c{name} へつながりません"));
                        }
                    }
                }
            });
        }
    }
}

/// 行き先が DISCONNECT なしで切れた: プレイ中ならこのサーバーへ戻す。configuration の途中なら切る
fn backend_lost(l: &Arc<Link>, serial: u64, why: &str) {
    let data = l.data;
    let mut st = l.st.lock().unwrap();
    let b = match &st.route {
        Route::Remote(b) | Route::Pending(b) if b.serial == serial => b.clone(),
        _ => return,
    };
    let pending = matches!(st.route, Route::Pending(_));
    eprintln!("java: 中継: {} の行き先 {} が切れた（{why}）", st.info.name, b.name);
    if pending || st.cphase == Phase::Play {
        // まだ返事が来ていない（クライアントは play）か、行き先でプレイ中: このサーバーへ戻す
        // START_CONFIGURATION の後に play のパケットを送ってはいけない（クライアントは configuration）。知らせはその前に
        if !pending {
            chat(data, &st.info.tx, &format!("§c{} との接続が切れたので戻ります", b.name));
            start_config(data, &st.info.tx);
        }
        st.route = Route::Rejoin;
        st.busy = true;
        st.buf.clear();
    } else {
        let mut w = W::packet(data.pid("configuration", "clientbound", "CLIENTBOUND_DISCONNECT"));
        w.text(&format!("{} との接続が切れました", b.name));
        let _ = st.info.tx.send(WCmd::Pkt(w.finish()));
        let _ = st.info.tx.send(WCmd::Close);
        st.route = Route::Closed;
    }
}

/// 行き先へつないで login を済ませる（行き先は configuration に入った所）。読む側のスレッドを起こして返す
fn connect(l: &Arc<Link>, name: &str, addr: &str) -> io::Result<Arc<Backend>> {
    let data = l.data;
    let key = secret().ok_or_else(|| io::Error::other("中継の秘密（KARO_JAVA_FORWARD_SECRET）が無い"))?;
    let (who, uuid, props, online, client_addr, hs_host, hs_port, proto, xuid, cfg) = {
        let st = l.st.lock().unwrap();
        let i = &st.info;
        (i.name.clone(), i.uuid, i.props.clone(), i.online, i.addr, i.hs_host.clone(), i.hs_port, i.proto, i.xuid.clone(), i.cfg.clone())
    };
    let sa: SocketAddr = std::net::ToSocketAddrs::to_socket_addrs(addr)?.next().ok_or_else(|| io::Error::other("行き先のアドレスを引けない"))?;
    let s = TcpStream::connect_timeout(&sa, Duration::from_secs(5))?;
    s.set_nodelay(true)?;
    let (btx, brx) = channel::<WCmd>();
    let ws = s.try_clone()?;
    std::thread::Builder::new().name("java-proxy-write".into()).spawn(move || super::net::writer(ws, brx))?;
    let mut r = Reader::plain(s, Some(std::time::Instant::now() + Duration::from_secs(15)));
    let send = |w: W| {
        let _ = btx.send(WCmd::Pkt(w.finish()));
    };
    // handshake（本人が使ったホスト名と口のまま。行き先のパックの URL がロビーの口を指すように）
    let mut w = W::packet(0);
    w.varint(proto).string(&hs_host).u16(hs_port).varint(2);
    send(w);
    let mut w = W::packet(data.pid("login", "serverbound", "SERVERBOUND_HELLO"));
    w.string(&who).uuid(&uuid);
    send(w);
    let fail = |e: io::Error| {
        let _ = btx.send(WCmd::Close);
        e
    };
    loop {
        let p = r.packet().map_err(fail)?;
        let mut rd = R::new(&p);
        let pid = rd.varint()?;
        if pid == data.pid("login", "clientbound", "CLIENTBOUND_CUSTOM_QUERY") {
            let qid = rd.varint()?;
            let ch = rd.string()?;
            let mut a = W::packet(data.pid("login", "serverbound", "SERVERBOUND_CUSTOM_QUERY_ANSWER"));
            a.varint(qid);
            if ch == FORWARD_CHANNEL {
                let nonce = &p[rd.off..];
                let info = serde_json::json!({
                    "v": 1,
                    "name": who,
                    "uuid": super::codec::uuid_hex(&uuid),
                    "xuid": xuid,
                    "online": online,
                    "addr": client_addr.to_string(),
                    "props": props.iter().map(|(k, v, s)| serde_json::json!([k, v, s])).collect::<Vec<_>>(),
                    "t": now_secs(),
                });
                a.bool(true).bytes(&sign_forward(key, nonce, &info));
            } else {
                a.bool(false);
            }
            send(a);
        } else if pid == data.pid("login", "clientbound", "CLIENTBOUND_LOGIN_COMPRESSION") {
            let t = rd.varint()?;
            r.compressed = t >= 0;
            let _ = btx.send(WCmd::Compression(t));
        } else if pid == data.pid("login", "clientbound", "CLIENTBOUND_LOGIN_FINISHED") {
            send(W::packet(data.pid("login", "serverbound", "SERVERBOUND_LOGIN_ACKNOWLEDGED")));
            break;
        } else if pid == data.pid("login", "clientbound", "CLIENTBOUND_LOGIN_DISCONNECT") {
            let why = rd.string().unwrap_or_default();
            let _ = btx.send(WCmd::Close);
            return Err(io::Error::other(format!("行き先が断った: {}", super::textc::form_text(&serde_json::from_str(&why).unwrap_or(serde_json::Value::String(why.clone()))))));
        } else if pid == data.pid("login", "clientbound", "CLIENTBOUND_HELLO") {
            let _ = btx.send(WCmd::Close);
            return Err(io::Error::other("行き先が中継を受けない設定（行き先に KARO_JAVA_BACKEND=1 が要る）"));
        } else {
            let _ = btx.send(WCmd::Close);
            return Err(io::Error::other(format!("login で知らないパケット {pid}")));
        }
    }
    // 行き先は configuration。クライアントの設定を渡す（バニラのクライアントは configuration をやり直しても送り直さない）
    let mut ci = W::packet(data.pid("configuration", "serverbound", "SERVERBOUND_CLIENT_INFORMATION"));
    match &cfg.client_info {
        Some(b) => {
            ci.bytes(b);
        }
        None => {
            ci.string(&cfg.locale).u8(cfg.view.clamp(2, 32) as u8).varint(0).bool(true).u8(cfg.skin_parts).varint(cfg.main_hand).bool(false).bool(true).varint(0);
        }
    }
    send(ci);
    r.deadline = None;
    r.s.set_read_timeout(Some(Duration::from_secs(60)))?;
    let b = Arc::new(Backend { name: name.to_string(), addr: addr.to_string(), tx: btx, serial: GEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed), alive: std::sync::atomic::AtomicBool::new(true) });
    {
        // 切り替えるまで（Pending で返事が来るまで）行き先から来るものは溜める
        let mut st = l.st.lock().unwrap();
        st.buf.clear();
        st.buf_serial = b.serial;
    }
    let (l2, b2) = (l.clone(), b.clone());
    std::thread::Builder::new().name("java-proxy-read".into()).spawn(move || backend_reader(l2, b2, r))?;
    Ok(b)
}

/// 行き先から届くものをクライアントへ取り次ぐ（karo:transfer・パックの URL は覗く）
fn backend_reader(l: Arc<Link>, b: Arc<Backend>, mut r: Reader) {
    struct Dead(Arc<Backend>);
    impl Drop for Dead {
        fn drop(&mut self) {
            self.0.alive.store(false, std::sync::atomic::Ordering::SeqCst);
        }
    }
    let _dead = Dead(b.clone());
    let data = l.data;
    let mut phase = Phase::Config;
    let pid = |st: &str, n: &str| data.pid(st, "clientbound", n);
    let why = loop {
        let p = match r.packet() {
            Ok(p) => p,
            Err(e) => break e.to_string(),
        };
        let mut rd = R::new(&p);
        let id = rd.varint().unwrap_or(-1);
        if debug() {
            eprintln!("java-debug: 中継: {} から {:?} {id}（{} バイト）", b.name, phase, p.len());
        }
        let mut kicked = false;
        match phase {
            Phase::Play => {
                if id == pid("play", "CLIENTBOUND_CUSTOM_PAYLOAD") {
                    if let Ok(ch) = rd.string() {
                        if ch == TRANSFER_CHANNEL {
                            let host = rd.string().unwrap_or_default();
                            let port = rd.varint().unwrap_or(0).clamp(0, 65535) as u16;
                            transfer_from_backend(l.clone(), b.serial, host, port);
                            continue;
                        }
                    }
                } else if id == pid("play", "CLIENTBOUND_START_CONFIGURATION") {
                    phase = Phase::Config;
                } else if id == pid("play", "CLIENTBOUND_DISCONNECT") {
                    kicked = true;
                }
            }
            Phase::Config => {
                if id == pid("configuration", "CLIENTBOUND_FINISH_CONFIGURATION") {
                    phase = Phase::Play;
                } else if id == pid("configuration", "CLIENTBOUND_DISCONNECT") {
                    kicked = true;
                } else if id == pid("configuration", "CLIENTBOUND_RESOURCE_PACK_PUSH") {
                    if let (Ok(_), Ok(url)) = (rd.uuid(), rd.string()) {
                        if let Some(f) = url.rsplit('/').next().filter(|f| f.starts_with("karo-") && f.ends_with(".zip")) {
                            PACKS.lock().unwrap().get_or_insert_with(HashMap::new).insert(f.to_string(), b.addr.clone());
                        }
                    }
                }
            }
        }
        let mut st = l.st.lock().unwrap();
        match &st.route {
            Route::Remote(c) if c.serial == b.serial => {
                let _ = st.info.tx.send(WCmd::Pkt(p));
                if kicked {
                    let _ = st.info.tx.send(WCmd::Close);
                    st.route = Route::Closed;
                    b.close();
                    return;
                }
            }
            Route::Pending(c) if c.serial == b.serial => {
                if kicked {
                    // 返事が来る前に行き先が断った: 本人は play のまま。ここへ戻す
                    drop(st);
                    backend_lost(&l, b.serial, "行き先が入るのを断った");
                    b.close();
                    return;
                }
                st.buf.push(p);
            }
            // まだ切り替えていない（つないだばかり・本体が抜けさせるのを待っている）: 溜める
            _ if st.buf_serial == b.serial && !matches!(st.route, Route::Closed) => {
                if kicked {
                    drop(st);
                    backend_gone_early(&l, b.serial);
                    b.close();
                    return;
                }
                if st.buf.len() > 4096 {
                    drop(st);
                    backend_gone_early(&l, b.serial);
                    b.close();
                    return;
                }
                st.buf.push(p);
            }
            _ => {
                // もう今の行き先でない
                b.close();
                return;
            }
        }
    };
    backend_gone_early(&l, b.serial);
    backend_lost(&l, b.serial, &why);
}

/// 切り替える前の行き先が切れた・断った: 次の行き先から外す（start_pending がこのサーバーへ入れ直す）
fn backend_gone_early(l: &Arc<Link>, serial: u64) {
    let mut st = l.st.lock().unwrap();
    if st.next.as_ref().is_some_and(|n| n.serial == serial) {
        st.next = None;
    }
    if st.buf_serial == serial && !matches!(&st.route, Route::Pending(b) | Route::Remote(b) if b.serial == serial) {
        st.buf.clear();
        st.buf_serial = 0;
    }
}

/// ロビーの HTTP: 自分のでないパックのファイル名 → それを出した行き先の Java の口
pub(super) fn pack_backend(file: &str) -> Option<String> {
    PACKS.lock().unwrap().as_ref().and_then(|m| m.get(file).cloned())
}

// ───────── 行き先: 中継元へ移動を頼む ─────────

/// 行き先の KDS（中継されて来た人）: Transfer の代わりに karo:transfer を中継元へ
pub(crate) fn transfer_packet(data: &JavaData, host: &str, port: u16) -> Vec<u8> {
    let mut w = W::packet(data.pid("play", "clientbound", "CLIENTBOUND_CUSTOM_PAYLOAD"));
    w.string(TRANSFER_CHANNEL).string(host).varint(port as i32);
    w.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_known_vector() {
        // RFC 4231 test case 2
        let m = hmac(b"Jefe", &[b"what do ya want ", b"for nothing?"]);
        let hex: String = m.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");
    }

    #[test]
    fn forward_sign_verify() {
        let key = b"0123456789abcdef0123";
        let nonce = [9u8; 16];
        let v = serde_json::json!({"name": "a", "t": now_secs()});
        let p = sign_forward(key, &nonce, &v);
        assert_eq!(verify_forward(key, &nonce, &p).unwrap()["name"], "a");
        assert!(verify_forward(b"another-key-0123456", &nonce, &p).is_err());
        assert!(verify_forward(key, &[8u8; 16], &p).is_err());
        let old = sign_forward(key, &nonce, &serde_json::json!({"name": "a", "t": now_secs() - 600}));
        assert!(verify_forward(key, &nonce, &old).is_err());
    }

    #[test]
    fn resolve_names_and_map() {
        let s = parse_servers("earth=100.1.2.3:25601, lobby=self ,bad");
        assert_eq!(resolve_in(&s, "", "earth", 0), Some(Target::Backend("earth".into(), "100.1.2.3:25601".into())));
        assert_eq!(resolve_in(&s, "", "EARTH", 19132), Some(Target::Backend("earth".into(), "100.1.2.3:25601".into())));
        assert_eq!(resolve_in(&s, "play.karon.jp:19133=earth,play.karon.jp:19132=lobby", "play.karon.jp", 19133), Some(Target::Backend("earth".into(), "100.1.2.3:25601".into())));
        assert_eq!(resolve_in(&s, "play.karon.jp:19133=earth,play.karon.jp:19132=lobby", "play.karon.jp", 19132), Some(Target::Local));
        assert_eq!(resolve_in(&s, "play.karon.jp:19133=earth", "play.karon.jp", 19140), None);
        assert_eq!(resolve_in(&[], "", "earth", 0), None);
    }
}
