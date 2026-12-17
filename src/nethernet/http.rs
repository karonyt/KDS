//! /v1/join の HTTP 窓口（TLS なし）。GET で状態、POST で SDP offer → answer。

use std::io::{BufRead, BufReader, Read, Write};
use std::collections::HashMap;
use std::net::{IpAddr, TcpListener, TcpStream};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

/// 同時に開いておける TCP（全体・1 つの IP）。それ以上はすぐ閉じる（ゆっくり送る荒らしでスレッドを使い切らせない）
/// ほかの karo への口（GET /karo/map/<番号>、合言葉は X-Karo-Token）。game/maps.rs の peer_serve を main が入れる
pub static PEER_MAP: std::sync::OnceLock<fn(i64, Option<&str>) -> Option<Vec<u8>>> = std::sync::OnceLock::new();

const MAX_OPEN: usize = 512;
const MAX_OPEN_PER_IP: usize = 32;
/// 1 行・見出し全部の長さ、見出しの数、1 つの要求にかけてよい時間
const MAX_LINE: u64 = 8 * 1024;
const MAX_HEADERS: usize = 64;
const REQUEST_DEADLINE: Duration = Duration::from_secs(10);
/// 1 つの IP からの offer（WebRTC の接続を作る重い頼み）: ためられる数と、1 秒に戻る数
const OFFER_BURST: f32 = 20.0;
const OFFER_PER_SEC: f32 = 0.5;

#[derive(Default)]
struct Guard {
    open: HashMap<IpAddr, usize>,
    total: usize,
    /// IP ごとの offer の枠（残り・最後に見た時刻）
    offers: HashMap<IpAddr, (f32, Instant)>,
}

impl Guard {
    fn enter(&mut self, ip: IpAddr) -> bool {
        let n = self.open.entry(ip).or_insert(0);
        if self.total >= MAX_OPEN || (*n >= MAX_OPEN_PER_IP && !per_ip_exempt(ip)) {
            return false;
        }
        *n += 1;
        self.total += 1;
        true
    }
    fn leave(&mut self, ip: IpAddr) {
        if let Some(n) = self.open.get_mut(&ip) {
            *n -= 1;
            if *n == 0 {
                self.open.remove(&ip);
            }
        }
        self.total -= 1;
    }
    fn take_offer(&mut self, ip: IpAddr) -> bool {
        if per_ip_exempt(ip) {
            return true;
        }
        let now = Instant::now();
        if self.offers.len() > 4096 {
            self.offers.retain(|_, (t, at)| *t + now.duration_since(*at).as_secs_f32() * OFFER_PER_SEC < OFFER_BURST);
        }
        let e = self.offers.entry(ip).or_insert((OFFER_BURST, now));
        e.0 = (e.0 + now.duration_since(e.1).as_secs_f32() * OFFER_PER_SEC).min(OFFER_BURST);
        e.1 = now;
        if e.0 < 1.0 {
            return false;
        }
        e.0 -= 1.0;
        true
    }
}

static GUARD: Mutex<Option<Guard>> = Mutex::new(None);

/// IP ごとの上限を当てない相手:
/// - 自分の機（試験・200 人の負荷試験）
/// - 前に立つ中継（/v1/join は VPS の nginx → wg0 → mc-01 で届くので、全員が中継の IP に見える）。
///   私用の番地（10/8・172.16/12・192.168/16・100.64/10＝Tailscale/CGNAT・fc00::/7）と KARO_TRUSTED_PROXY=ip,ip に書いた IP。
///   中継から来た要求は X-Real-IP / X-Forwarded-For（先頭）が本人の IP。あればそれで数える（OfferRequest.peer）
/// - KARO_NET_PER_IP=0 のとき全員
pub fn per_ip_exempt(ip: IpAddr) -> bool {
    static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    // KARO_NET_PER_IP=0: IP ごとの上限を使わない。=strict: 127.0.0.1・中継も数える（試験用）
    static STRICT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *STRICT.get_or_init(|| std::env::var("KARO_NET_PER_IP").is_ok_and(|v| v == "strict")) {
        return false;
    }
    ip.is_loopback() || is_proxy(ip) || *OFF.get_or_init(|| std::env::var("KARO_NET_PER_IP").is_ok_and(|v| v == "0"))
}

/// 中継として信じる相手（その人が書いた X-Real-IP / X-Forwarded-For を使う）
/// KARO_IPV6=1: IPv6 でも待ち受ける（TCP は [::] で IPv4 と両方、UDP は IPv6 の番地ごと）。既定は IPv4 だけ
pub fn ipv6_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("KARO_IPV6").is_ok_and(|v| v == "1"))
}

/// TCP の待ち受け（KARO_IPV6=1 なら [::] で IPv4 も一緒に受ける）
pub fn tcp_listen(port: u16) -> std::io::Result<std::net::TcpListener> {
    if ipv6_on() {
        match std::net::TcpListener::bind((std::net::Ipv6Addr::UNSPECIFIED, port)) {
            Ok(l) => return Ok(l),
            Err(e) => eprintln!("IPv6 で待ち受けられない（IPv4 だけにする）: {e}"),
        }
    }
    std::net::TcpListener::bind((std::net::Ipv4Addr::UNSPECIFIED, port))
}

pub fn is_proxy(ip: IpAddr) -> bool {
    static LIST: std::sync::OnceLock<Vec<IpAddr>> = std::sync::OnceLock::new();
    let list = LIST.get_or_init(|| {
        std::env::var("KARO_TRUSTED_PROXY").unwrap_or_default().split(',').filter_map(|x| x.trim().parse().ok()).collect()
    });
    if list.contains(&ip) || ip.is_loopback() {
        return true;
    }
    match ip {
        IpAddr::V4(v) => {
            let o = v.octets();
            v.is_private() || (o[0] == 100 && (o[1] & 0xc0) == 64)
        }
        IpAddr::V6(v) => (v.segments()[0] & 0xfe00) == 0xfc00 || v.to_ipv4_mapped().is_some_and(|m| is_proxy(IpAddr::V4(m))),
    }
}

fn guard<R>(f: impl FnOnce(&mut Guard) -> R) -> R {
    f(GUARD.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(Guard::default))
}

/// 期限つきの読み口: 1 バイトずつゆっくり送る相手でも、要求全体に REQUEST_DEADLINE より長くはかけさせない
struct DeadlineReader {
    s: TcpStream,
    start: Instant,
}

impl Read for DeadlineReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let left = REQUEST_DEADLINE.checked_sub(self.start.elapsed()).filter(|d| !d.is_zero());
        let Some(left) = left else {
            return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "request deadline"));
        };
        self.s.set_read_timeout(Some(left.min(Duration::from_secs(5))))?;
        self.s.read(buf)
    }
}

/// 限りのある 1 行読み（改行の来ない長い行でメモリを使わせない）
fn read_line_limited<R: BufRead>(r: &mut R, line: &mut String, start: Instant) -> std::io::Result<usize> {
    if start.elapsed() > REQUEST_DEADLINE {
        return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "request deadline"));
    }
    let n = r.by_ref().take(MAX_LINE).read_line(line)?;
    if n as u64 >= MAX_LINE && !line.ends_with('\n') {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "line too long"));
    }
    Ok(n)
}

pub struct OfferRequest {
    pub network_id: u64,
    /// 申し出てきた相手の IP（同じ IP からの数を数える）
    pub peer: std::net::IpAddr,
    pub sdp: String,
    pub reply: Sender<Result<String, String>>,
}

/// 同じ TCP の番号で受ける、/v1/join 以外の相手（Java 版の handshake・Java 用 RP の HTTP など）の受け手。
/// 渡したら受け手が自分のスレッドで扱う（ここの 128KB のスレッドで長く動かさない）
pub type Foreign = Box<dyn Fn(TcpStream) + Send + Sync>;
static FOREIGN: std::sync::OnceLock<Foreign> = std::sync::OnceLock::new();

/// 同じ番号で /v1/join 以外も受ける（Geyser のように統合版と Java 版を 1 つの番号で）。2 度目は false
pub fn set_foreign(f: Foreign) -> bool {
    FOREIGN.set(f).is_ok()
}

pub fn foreign_set() -> bool {
    FOREIGN.get().is_some()
}

/// 最初のバイトを覗いて /v1/join（NetherNet の合図）かを見分ける。決まるまで少し待つ（最大 5 秒）。
/// "GET /v1/join"・"POST /v1/join" で始まれば true。それ以外（Java の handshake は長さの varint で始まる・ほかの HTTP）は false
pub fn is_join_request(s: &TcpStream) -> bool {
    const P: [&[u8]; 2] = [b"GET /v1/join", b"POST /v1/join"];
    let start = Instant::now();
    let _ = s.set_read_timeout(Some(Duration::from_millis(500)));
    let mut b = [0u8; 16];
    let mut last = 0;
    loop {
        let n = match s.peek(&mut b) {
            Ok(0) => return true,
            Ok(n) => n,
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => last,
            Err(_) => return true,
        };
        let got = &b[..n];
        if P.iter().any(|p| got.len() >= p.len() && &got[..p.len()] == *p) {
            return true;
        }
        if !P.iter().any(|p| p.starts_with(&got[..got.len().min(p.len())])) {
            return false;
        }
        if start.elapsed() > Duration::from_secs(5) {
            return true;
        }
        if n == last {
            std::thread::sleep(Duration::from_millis(20));
        }
        last = n;
    }
}

pub fn spawn<F>(listener: TcpListener, status: Arc<RwLock<String>>, offers: F)
where
    F: Fn(OfferRequest) -> bool + Send + Sync + Clone + 'static,
{
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            // IPv6 の口（[::]）で受けた IPv4 の人は ::ffff:a.b.c.d に見えるので、IPv4 の形に直して数える
            let Ok(peer) = stream.peer_addr().map(|a| a.ip().to_canonical()) else { continue };
            if !guard(|g| g.enter(peer)) {
                // 開きすぎ: 何も読まずに閉じる
                continue;
            }
            let status = status.clone();
            let offers = offers.clone();
            let spawned = std::thread::Builder::new().stack_size(128 * 1024).spawn(move || {
                // 同じ番号で Java 版なども受けるとき: /v1/join でなければ受け手へ渡す
                if let Some(f) = FOREIGN.get() {
                    if !is_join_request(&stream) {
                        guard(|g| g.leave(peer));
                        f(stream);
                        return;
                    }
                }
                let _ = handle(stream, peer, &status, &offers);
                guard(|g| g.leave(peer));
            });
            if spawned.is_err() {
                guard(|g| g.leave(peer));
            }
        }
    });
}

/// 入口（karo-gate）につないだ本体が、ほかの karo へ地図の絵を渡す口だけを別のポートで持つ（KARO_PEER_BIND=IP:ポート）。
/// 入口がサーバーの TCP の番号を持つので、本体の TCP（KARO_PEER_URL）はその番号では答えられない。
/// 答えるのは GET /karo/map/<番号>（合言葉つき）だけ。入る口（/v1/join）には答えない
pub fn serve_peer_only(bind: std::net::SocketAddr) -> std::io::Result<()> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let l = std::net::TcpListener::bind(bind)?;
    static OPEN: AtomicUsize = AtomicUsize::new(0);
    std::thread::Builder::new().name("karo-peer".into()).spawn(move || {
        for s in l.incoming().flatten() {
            if OPEN.fetch_add(1, Ordering::Relaxed) >= 32 {
                OPEN.fetch_sub(1, Ordering::Relaxed);
                continue;
            }
            let ok = std::thread::Builder::new().spawn(move || {
                let peer = s.peer_addr().map(|a| a.ip()).unwrap_or(IpAddr::from([0, 0, 0, 0]));
                let st = RwLock::new(String::new());
                let _ = handle(s, peer, &st, &|_| false);
                OPEN.fetch_sub(1, Ordering::Relaxed);
            });
            if ok.is_err() {
                OPEN.fetch_sub(1, Ordering::Relaxed);
            }
        }
    })?;
    Ok(())
}

fn handle<F: Fn(OfferRequest) -> bool>(mut s: TcpStream, peer: IpAddr, status: &RwLock<String>, offers: &F) -> std::io::Result<()> {
    let start = Instant::now();
    s.set_read_timeout(Some(Duration::from_secs(5)))?;
    s.set_write_timeout(Some(Duration::from_secs(10)))?;
    let mut r = BufReader::with_capacity(16 * 1024, DeadlineReader { s: s.try_clone()?, start });
    let mut line = String::new();
    read_line_limited(&mut r, &mut line, start)?;
    let mut parts = line.split_whitespace();
    let (method, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let mut len = 0usize;
    let mut headers = 0;
    // 数えるときの本人の IP（中継から来たら、中継が書いた IP）
    let mut client = peer;
    let mut token: Option<String> = None;
    loop {
        let mut h = String::new();
        if read_line_limited(&mut r, &mut h, start)? == 0 || h == "\r\n" || h == "\n" {
            break;
        }
        headers += 1;
        if headers > MAX_HEADERS {
            return respond(&mut s, 400, "text/plain", b"too many headers");
        }
        if let Some((k, v)) = h.split_once(':') {
            if k.trim().eq_ignore_ascii_case("x-karo-token") {
                token = Some(v.trim().to_string());
            } else if k.trim().eq_ignore_ascii_case("content-length") {
                len = v.trim().parse().unwrap_or(0);
            } else if is_proxy(peer) && (k.trim().eq_ignore_ascii_case("x-real-ip") || k.trim().eq_ignore_ascii_case("x-forwarded-for")) {
                // 中継が書いた本人の IP（X-Forwarded-For は「本人, 中継1, …」なので先頭）
                if let Some(ip) = v.split(',').next().and_then(|x| x.trim().parse::<IpAddr>().ok()) {
                    client = ip;
                }
            }
        }
    }
    if len > 1 << 20 {
        return respond(&mut s, 413, "text/plain", b"SDP offer is too large");
    }
    // 中身は届いた分だけ増やす（長さだけ大きく言って送らない相手に 1MB を先に取らせない）
    let mut body = Vec::with_capacity(len.min(16 * 1024));
    while body.len() < len {
        if start.elapsed() > REQUEST_DEADLINE {
            return Ok(());
        }
        let got = r.by_ref().take((len - body.len()) as u64).read_to_end(&mut body)?;
        if got == 0 {
            return Ok(());
        }
    }

    let path = path.split('?').next().unwrap_or("");
    match (method, path) {
        ("GET", "/v1/join") => {
            let st = status.read().unwrap().clone();
            respond(&mut s, 200, "application/json", st.as_bytes())
        }
        ("POST", p) if p.starts_with("/v1/join/") => {
            let Ok(network_id) = p["/v1/join/".len()..].parse::<u64>() else {
                return respond(&mut s, 400, "text/plain", b"Network ID must be uint64");
            };
            let Ok(sdp) = String::from_utf8(body) else {
                return respond(&mut s, 400, "text/plain", b"Missing SDP offer in request body");
            };
            if sdp.is_empty() {
                return respond(&mut s, 400, "text/plain", b"Missing SDP offer in request body");
            }
            if !guard(|g| g.take_offer(client)) {
                return respond(&mut s, 429, "text/plain", b"Too many requests");
            }
            let (tx, rx) = mpsc::channel();
            if !offers(OfferRequest { network_id, peer: client, sdp, reply: tx }) {
                return respond(&mut s, 503, "text/plain", b"Service unavailable");
            }
            match rx.recv_timeout(Duration::from_secs(15)) {
                Ok(Ok(answer)) => respond(&mut s, 200, "application/sdp", answer.as_bytes()),
                Ok(Err(code)) => respond(&mut s, 500, "text/plain", code.as_bytes()),
                Err(_) => respond(&mut s, 502, "text/plain", b"Timed out waiting for answer"),
            }
        }
        ("GET", p) if p.starts_with("/karo/map/") => {
            let id = p["/karo/map/".len()..].parse::<i64>().ok();
            match (id, PEER_MAP.get()) {
                (Some(id), Some(f)) => match f(id, token.as_deref()) {
                    Some(b) => respond(&mut s, 200, "application/octet-stream", &b),
                    None => respond(&mut s, 404, "text/plain", b"not found"),
                },
                _ => respond(&mut s, 404, "text/plain", b"not found"),
            }
        }
        _ => respond(&mut s, 404, "text/plain", b"not found"),
    }
}

fn respond(s: &mut TcpStream, code: u16, ctype: &str, body: &[u8]) -> std::io::Result<()> {
    let reason = match code {
        200 => "OK",
        400 => "Bad Request",
        404 => "Not Found",
        413 => "Payload Too Large",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        _ => "Service Unavailable",
    };
    write!(
        s,
        "HTTP/1.1 {code} {reason}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    s.write_all(body)?;
    s.flush()
}

#[cfg(test)]
mod same_port_tests {
    use super::is_join_request;
    use std::io::Write;

    fn first(bytes: &[u8]) -> bool {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut c = std::net::TcpStream::connect(l.local_addr().unwrap()).unwrap();
        c.write_all(bytes).unwrap();
        let (s, _) = l.accept().unwrap();
        is_join_request(&s)
    }

    #[test]
    fn tells_join_from_java_and_rp() {
        assert!(first(b"GET /v1/join HTTP/1.1\r\n\r\n"));
        assert!(first(b"POST /v1/join/123 HTTP/1.1\r\n"));
        // Java の handshake（長さ・番号 0x00）
        assert!(!first(&[0x10, 0x00, 0x89, 0x06, 0x09]));
        // Java 用 RP の HTTP
        assert!(!first(b"GET /karo-abc.zip HTTP/1.1\r\n"));
        assert!(!first(b"HEAD /karo-abc.zip HTTP/1.1\r\n"));
    }
}
