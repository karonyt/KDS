//! Java 版の接続（TCP）。待ち受け・1 接続に読むスレッドと書くスレッド。
//! 読む側のスレッドが、入るまでの手順（handshake・status・login（圧縮・暗号・Mojang の認証）・configuration）を自分で済ませ、
//! 済んだら本体（main のループ）へ Ready を渡す。そのあとは届いたパケットを本体へ流すだけ。
//! 書く側のスレッドは、本体から来たパケットを圧縮・暗号化して書く（本体の手を止めない）。

use super::codec::{self, R, W};
use super::data::JavaData;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// 圧縮を始める大きさ（バニラの既定と同じ）
pub const THRESHOLD: i32 = 256;

pub enum WCmd {
    /// パケット（番号 + 中身、圧縮前）
    Pkt(Vec<u8>),
    /// 圧縮済みのパケット（「元の長さ + zlib」か「0 + そのまま」。チャンクの使い回し）
    Pre(Arc<Vec<u8>>),
    Compression(i32),
    Encrypt([u8; 16]),
    /// 書き終えてから閉じる
    Close,
    /// 段階が変わった（KARO_JAVA_DUMP の記録用: 0 ログイン・1 設定・2 プレイ・3 状態）
    Phase(u8),
}

/// 入ってきた人（configuration まで済んだ）
pub struct Joined {
    pub id: u64,
    pub name: String,
    pub uuid: [u8; 16],
    /// Mojang の認証を通った（オンライン）
    pub online: bool,
    /// プロフィールの性質（textures など）
    pub props: Vec<(String, String, Option<String>)>,
    pub tx: Sender<WCmd>,
    pub addr: SocketAddr,
    pub view: i32,
    pub locale: String,
    pub skin_parts: u8,
    pub main_hand: i32,
    /// 中継元が決めた XUID（中継されて来た人。proxy.rs）
    pub xuid: Option<String>,
    /// 中継（ロビーの KDS）を通って来た人。ほかの鯖への移動は中継元へ頼む
    pub forwarded: bool,
}

pub enum ToMain {
    Ready(Box<Joined>),
    Packet(u64, Vec<u8>),
    Closed(u64, String),
    /// 中継の行き先へつながった（本体はこの人を抜けさせてから proxy::start_pending を呼ぶ）
    Switch(u64),
    /// 中継の行き先へつなげなかった（理由）
    SwitchFailed(u64, String),
}

/// 状態の一覧（ping）に出すもの（本体が書き換える）
pub struct Status {
    pub online: std::sync::atomic::AtomicUsize,
    pub max: usize,
    pub motd: String,
    pub online_mode: bool,
}

struct Cfb8 {
    aes: aes::Aes128,
    iv: [u8; 16],
}

impl Cfb8 {
    fn new(key: [u8; 16]) -> Self {
        use aes::cipher::KeyInit;
        Cfb8 { aes: aes::Aes128::new_from_slice(&key).unwrap(), iv: key }
    }
    fn step(&mut self) -> u8 {
        use aes::cipher::BlockCipherEncrypt;
        let mut b = aes::Block::from(self.iv);
        self.aes.encrypt_block(&mut b);
        b[0]
    }
    fn push(&mut self, c: u8) {
        self.iv.copy_within(1.., 0);
        self.iv[15] = c;
    }
    fn encrypt(&mut self, d: &mut [u8]) {
        for x in d {
            let c = *x ^ self.step();
            self.push(c);
            *x = c;
        }
    }
    fn decrypt(&mut self, d: &mut [u8]) {
        for x in d {
            let c = *x;
            *x = c ^ self.step();
            self.push(c);
        }
    }
}

/// 同時に開いている Java の接続の数（全体・IP ごと）。1 つの IP から大量につないでスレッドを使い切らせない。
/// 同じ家・学校の NAT でも入れる幅にする。127.0.0.1・中継（私用の番地・KARO_TRUSTED_PROXY）は IP ごとの上限の外
const MAX_OPEN: usize = 512;
const MAX_OPEN_PER_IP: usize = 16;
/// 入る（プレイの段階に着く）までの持ち時間。1 バイトずつ送って居座る（slowloris）のを切る。
/// Mojang の確かめ・リソースパックの読み込み（最大 60 秒待つ）を含めて余裕をみる
const JOIN_DEADLINE: Duration = Duration::from_secs(120);
/// つないでから handshake と名前（login の始め）が届くまで
const HELLO_DEADLINE: Duration = Duration::from_secs(10);
/// handshake・login の間のパケットの大きさの上限（名前・鍵の返事は数百バイト）
const PRE_LOGIN_MAX: usize = 32 * 1024;
/// 1MB 書くのにかかってよい時間。読まない相手に溜まり続けない（約 17KB/s より遅いと切る）
const WRITE_BATCH_DEADLINE: Duration = Duration::from_secs(60);

static OPEN: std::sync::Mutex<Option<(usize, std::collections::HashMap<std::net::IpAddr, usize>)>> = std::sync::Mutex::new(None);

/// 開いている間持つ札（落とすと数が戻る）
struct OpenTicket(std::net::IpAddr);

impl OpenTicket {
    fn take(ip: std::net::IpAddr) -> Option<OpenTicket> {
        let mut g = OPEN.lock().unwrap();
        let (total, per) = g.get_or_insert_with(Default::default);
        if *total >= MAX_OPEN {
            return None;
        }
        let n = per.entry(ip).or_insert(0);
        if *n >= MAX_OPEN_PER_IP && !crate::nethernet::http::per_ip_exempt(ip) {
            return None;
        }
        *n += 1;
        *total += 1;
        Some(OpenTicket(ip))
    }
}

impl Drop for OpenTicket {
    fn drop(&mut self) {
        let mut g = OPEN.lock().unwrap();
        if let Some((total, per)) = g.as_mut() {
            *total = total.saturating_sub(1);
            if let Some(n) = per.get_mut(&self.0) {
                *n -= 1;
                if *n == 0 {
                    per.remove(&self.0);
                }
            }
        }
    }
}

/// 読む側（フレームを切り出す・復号・展開）
pub(super) struct Reader {
    pub(super) s: TcpStream,
    pub(super) buf: Vec<u8>,
    pub(super) pos: usize,
    cipher: Option<Cfb8>,
    pub(super) compressed: bool,
    /// これを過ぎたら読まずに切る（入るまでの持ち時間）
    pub(super) deadline: Option<std::time::Instant>,
    /// 1 パケットの大きさの上限
    pub(super) max: usize,
}

impl Reader {
    /// 暗号なしで読む（中継の行き先へつないだ口）
    pub(super) fn plain(s: TcpStream, deadline: Option<std::time::Instant>) -> Reader {
        Reader { s, buf: vec![], pos: 0, cipher: None, compressed: false, deadline, max: 2 * 1024 * 1024 }
    }
    fn fill(&mut self) -> io::Result<()> {
        if self.pos > 0 && self.pos == self.buf.len() {
            self.buf.clear();
            self.pos = 0;
        }
        if let Some(d) = self.deadline {
            let left = d.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "入るまでの持ち時間を過ぎた"));
            }
            self.s.set_read_timeout(Some(left.min(Duration::from_secs(30))))?;
        }
        let mut tmp = [0u8; 16384];
        let n = self.s.read(&mut tmp)?;
        if n == 0 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "相手が閉じた"));
        }
        let d = &mut tmp[..n];
        if let Some(c) = self.cipher.as_mut() {
            c.decrypt(d);
        }
        self.buf.extend_from_slice(d);
        Ok(())
    }
    fn byte(&mut self) -> io::Result<u8> {
        while self.pos >= self.buf.len() {
            self.fill()?;
        }
        self.pos += 1;
        Ok(self.buf[self.pos - 1])
    }
    fn varint(&mut self) -> io::Result<i32> {
        let mut v: u32 = 0;
        for i in 0..3 {
            let b = self.byte()?;
            v |= ((b & 0x7f) as u32) << (7 * i);
            if b & 0x80 == 0 {
                return Ok(v as i32);
            }
        }
        Err(io::Error::new(io::ErrorKind::InvalidData, "長さが長すぎる"))
    }
    /// 1 パケット（番号 + 中身）
    pub(super) fn packet(&mut self) -> io::Result<Vec<u8>> {
        let len = self.varint()? as usize;
        if len == 0 || len > self.max {
            return Err(io::Error::new(io::ErrorKind::InvalidData, format!("パケットの長さ {len}")));
        }
        while self.buf.len() - self.pos < len {
            self.fill()?;
        }
        let frame = self.buf[self.pos..self.pos + len].to_vec();
        self.pos += len;
        if self.buf.len() > 1 << 20 && self.pos > self.buf.len() / 2 {
            self.buf.drain(..self.pos);
            self.pos = 0;
        }
        if !self.compressed {
            return Ok(frame);
        }
        let mut r = R::new(&frame);
        let dlen = r.varint()? as usize;
        if dlen == 0 {
            return Ok(frame[r.off..].to_vec());
        }
        if dlen > 8 * 1024 * 1024 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "展開後が大きすぎる"));
        }
        let mut out = Vec::with_capacity(dlen);
        flate2::read::ZlibDecoder::new(&frame[r.off..]).take(dlen as u64).read_to_end(&mut out)?;
        Ok(out)
    }
}

/// 圧縮した形（「元の長さ + zlib」か「0 + そのまま」）
pub fn compress(body: &[u8], threshold: i32) -> Vec<u8> {
    let mut w = W::new();
    if threshold >= 0 && body.len() as i32 >= threshold {
        w.varint(body.len() as i32);
        let mut e = flate2::write::ZlibEncoder::new(w.0, flate2::Compression::new(4));
        e.write_all(body).unwrap();
        e.finish().unwrap()
    } else {
        w.varint(0);
        w.bytes(body);
        w.0
    }
}

/// KARO_JAVA_DUMP=<ファイル> のとき、送った clientbound のパケット（番号 + 中身、圧縮前）を
/// [段階 u8][長さ u32 BE][中身] で書き足す（tools/java-check で本物のデコーダに通して確かめる）。
fn dump_file() -> Option<&'static std::sync::Mutex<std::fs::File>> {
    static F: std::sync::OnceLock<Option<std::sync::Mutex<std::fs::File>>> = std::sync::OnceLock::new();
    F.get_or_init(|| {
        let p = std::env::var("KARO_JAVA_DUMP").ok()?;
        std::fs::OpenOptions::new().create(true).append(true).open(p).ok().map(std::sync::Mutex::new)
    })
    .as_ref()
}

fn dump_on() -> bool {
    dump_file().is_some()
}

fn dump(phase: u8, b: &[u8]) {
    if let Some(f) = dump_file() {
        let mut rec = Vec::with_capacity(b.len() + 5);
        rec.push(phase);
        rec.extend_from_slice(&(b.len() as u32).to_be_bytes());
        rec.extend_from_slice(b);
        let _ = f.lock().unwrap().write_all(&rec);
    }
}

/// compress() の逆（記録用）
fn uncompress(b: &[u8]) -> Vec<u8> {
    let mut r = R::new(b);
    let n = r.varint().unwrap_or(0);
    let rest = &b[b.len() - r.remaining()..];
    if n == 0 {
        return rest.to_vec();
    }
    let mut out = Vec::with_capacity(n as usize);
    let _ = std::io::Read::read_to_end(&mut flate2::read::ZlibDecoder::new(rest), &mut out);
    out
}

/// 期限までに全部書く（読まない相手で書く側のスレッドが止まったまま、送るものが溜まり続けないように）
fn write_by(s: &mut TcpStream, mut b: &[u8], limit: Duration) -> io::Result<()> {
    let end = std::time::Instant::now() + limit;
    while !b.is_empty() {
        let left = end.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "相手が読まない"));
        }
        s.set_write_timeout(Some(left))?;
        match s.write(b) {
            Ok(0) => return Err(io::Error::from(io::ErrorKind::WriteZero)),
            Ok(n) => b = &b[n..],
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

pub(super) fn writer(mut s: TcpStream, rx: Receiver<WCmd>) {
    let mut phase = 0u8;
    let mut threshold = -1;
    let mut cipher: Option<Cfb8> = None;
    let mut out: Vec<u8> = Vec::with_capacity(65536);
    let frame = |out: &mut Vec<u8>, inner: &[u8]| {
        let mut w = W::new();
        w.varint(inner.len() as i32);
        out.extend_from_slice(&w.0);
        out.extend_from_slice(inner);
    };
    loop {
        let Ok(first) = rx.recv() else { break };
        let mut close = false;
        let mut cmds = vec![first];
        while out.len() < 1 << 20 {
            match rx.try_recv() {
                Ok(c) => cmds.push(c),
                Err(_) => break,
            }
            if cmds.len() > 4096 {
                break;
            }
        }
        for c in cmds {
            let start = out.len();
            match c {
                WCmd::Pkt(b) => {
                    dump(phase, &b);
                    if threshold >= 0 {
                        frame(&mut out, &compress(&b, threshold));
                    } else {
                        frame(&mut out, &b);
                    }
                }
                WCmd::Pre(b) => {
                    if dump_on() {
                        dump(phase, &uncompress(&b));
                    }
                    frame(&mut out, &b)
                }
                WCmd::Phase(p) => {
                    phase = p;
                    continue;
                }
                WCmd::Compression(t) => threshold = t,
                WCmd::Encrypt(k) => {
                    // ここまでを暗号なしで書いてから
                    if s.write_all(&out).is_err() {
                        return;
                    }
                    out.clear();
                    cipher = Some(Cfb8::new(k));
                    continue;
                }
                WCmd::Close => close = true,
            }
            if let Some(c) = cipher.as_mut() {
                c.encrypt(&mut out[start..]);
            }
        }
        if !out.is_empty() {
            if write_by(&mut s, &out, WRITE_BATCH_DEADLINE).is_err() {
                break;
            }
            out.clear();
        }
        if close {
            let _ = s.flush();
            std::thread::sleep(Duration::from_millis(200));
            let _ = s.shutdown(std::net::Shutdown::Both);
            break;
        }
    }
}

pub struct Ctx {
    pub data: &'static JavaData,
    pub status: Arc<Status>,
    pub to_main: Sender<ToMain>,
    pub next_id: std::sync::atomic::AtomicU64,
    /// Java の人が入って来るとき、使う大きい表を先に読む（mod.rs の warmer。1 回だけ・別のスレッド）
    pub warm: Box<dyn Fn() + Send + Sync>,
}

/// 待ち受けを始める（スレッド 1 本）。
pub fn listen(port: u16, ctx: Arc<Ctx>) -> io::Result<SocketAddr> {
    let l = crate::nethernet::http::tcp_listen(port)?;
    let addr = l.local_addr()?;
    std::thread::Builder::new().name("java-accept".into()).spawn(move || {
        for s in l.incoming() {
            let Ok(s) = s else { continue };
            accept(s, &ctx);
        }
    })?;
    Ok(addr)
}

/// 入口（karo-gate）から回ってきた接続の頭の「PROXY TCP4 本人の IP 入口の IP 本人の口 入口の口\r\n」（PROXY protocol v1）を読む。
/// 中継として信じる相手（同じ機・私用の番地）から来て、頭が "PROXY " のときだけ。本人の番地を返す
fn read_proxy_line(s: &TcpStream) -> Option<SocketAddr> {
    let peer = s.peer_addr().ok()?;
    if !crate::nethernet::http::is_proxy(peer.ip().to_canonical()) {
        return None;
    }
    let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
    let mut b = [0u8; 6];
    if !matches!(s.peek(&mut b), Ok(6)) || &b != b"PROXY " {
        return None;
    }
    let mut line = Vec::new();
    let mut one = [0u8; 1];
    let mut r = s;
    while line.len() < 108 {
        if r.read(&mut one).ok()? != 1 {
            return None;
        }
        line.push(one[0]);
        if line.ends_with(b"\r\n") {
            break;
        }
    }
    let t = String::from_utf8_lossy(&line);
    let f: Vec<&str> = t.split_whitespace().collect();
    if f.len() >= 6 {
        let ip: std::net::IpAddr = f[2].parse().ok()?;
        let port: u16 = f[4].parse().ok()?;
        return Some(SocketAddr::new(ip, port));
    }
    None
}

/// 1 本の接続を受ける（自分の口・統合版と同じ番号の口（nethernet::http の受け手）・入口から回ってきたもの）。スレッドを起こして返る
pub fn accept(s: TcpStream, ctx: &Arc<Ctx>) {
    let ctx = ctx.clone();
    let _ = std::thread::Builder::new().name("java-conn".into()).spawn(move || {
        let real = read_proxy_line(&s);
        let addr = real.or_else(|| s.peer_addr().ok()).unwrap_or_else(|| "0.0.0.0:0".parse().unwrap());
        let ip = addr.ip().to_canonical();
        let Some(ticket) = OpenTicket::take(ip) else {
            // 多すぎる: 何も返さずに閉じる
            static DROPPED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let n = DROPPED.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            if n.is_power_of_two() {
                eprintln!("java: つなぎすぎで閉じた {ip}（これまで {n} 本）");
            }
            return;
        };
        let _ticket = ticket;
        let id = ctx.next_id.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        // 何も送らない相手で peek が止まったままにならないように
        let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
        // 同じ口で Java 用のリソースパックも配る（HTTP。rpack.rs）
        if super::rpack::is_http(&s) {
            let _ = super::rpack::serve_http(s);
            return;
        }
        let why = match conn(s, id, addr, &ctx) {
            Ok(()) => "閉じた".to_string(),
            Err(e) => e.to_string(),
        };
        let _ = ctx.to_main.send(ToMain::Closed(id, why));
    });
}

fn pk(data: &JavaData, st: &str, name: &str) -> W {
    W::packet(data.pid(st, "clientbound", name))
}

fn json_text(s: &str) -> String {
    serde_json::json!({ "text": s }).to_string()
}

/// 鍵の返事（共有の鍵・確かめの値）を秘密鍵で解く。
/// RUSTSEC-2023-0071（Marvin 攻撃）は rsa 0.10 で直った（一定時間の計算・目くらまし・暗黙の拒否）。
/// 0.10 の PKCS#1 v1.5 は詰め物が壊れていてもエラーにせず決まった偽の値を返す（暗黙の拒否）ので、
/// 呼び出し側で「確かめの値が送った物と同じか・鍵が 16 バイトか」を必ず見る。
fn rsa_decrypt_pair(key: &rsa::PrivateKey, secret_enc: &[u8], token_enc: &[u8]) -> io::Result<(Vec<u8>, Vec<u8>)> {
    let secret = key.pkcs1v15_decrypt(secret_enc).map_err(|e| io::Error::other(format!("鍵を解けない: {e}")))?;
    let tok = key.pkcs1v15_decrypt(token_enc).map_err(|e| io::Error::other(format!("確かめの値を解けない: {e}")))?;
    Ok((secret, tok))
}

/// オンラインのときの鍵（初めて使うときに作る）
fn rsa_key() -> &'static (rsa::PrivateKey, Vec<u8>) {
    static K: OnceLock<(rsa::PrivateKey, Vec<u8>)> = OnceLock::new();
    K.get_or_init(|| {
        use rsa::pkcs8::EncodePublicKey;
        // 1024 ビットは本家の Java 版サーバーと同じ（rsa 0.10 の下限も 1024）
        let k = rsa::PrivateKey::new(&mut getrandom::SysRng, 1024).expect("RSA の鍵を作れない");
        let der = k.as_public_key().to_public_key_der().expect("公開鍵").as_bytes().to_vec();
        (k, der)
    })
}

/// Mojang のセッションサーバーに、入ってよいかを聞く（hasJoined）。
fn has_joined(name: &str, hash: &str) -> io::Result<([u8; 16], String, Vec<(String, String, Option<String>)>)> {
    let base = std::env::var("KARO_JAVA_SESSION_URL").unwrap_or_else(|_| "https://sessionserver.mojang.com/session/minecraft/hasJoined".into());
    let url = format!("{base}?username={name}&serverId={hash}");
    // Mojang が答えないときに入る途中のスレッドを止めたままにしない（バニラも数秒で諦める）
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    let agent = AGENT.get_or_init(|| ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(10))).http_status_as_error(false).build().into());
    let mut resp = agent.get(&url).call().map_err(|e| io::Error::new(io::ErrorKind::TimedOut, format!("認証サーバーにつながらない: {e}")))?;
    match resp.status().as_u16() {
        200 => {}
        // 204: そのアカウントはこのサーバーへの参加を Mojang に届けていない（海賊版・なりすまし）
        204 => return Err(io::Error::new(io::ErrorKind::PermissionDenied, "認証されていない（204）")),
        st => return Err(io::Error::new(io::ErrorKind::TimedOut, format!("認証サーバーの不調（{st}）"))),
    }
    let body = resp.body_mut().read_to_string().map_err(|e| io::Error::other(e.to_string()))?;
    let j: serde_json::Value = serde_json::from_str(&body).map_err(|e| io::Error::other(e.to_string()))?;
    let uuid = codec::parse_uuid(j["id"].as_str().unwrap_or("")).ok_or_else(|| io::Error::other("認証の返事に id が無い"))?;
    let nm = j["name"].as_str().unwrap_or(name).to_string();
    let props = j["properties"]
        .as_array()
        .map(|a| a.iter().map(|p| (p["name"].as_str().unwrap_or("").to_string(), p["value"].as_str().unwrap_or("").to_string(), p["signature"].as_str().map(String::from))).collect())
        .unwrap_or_default();
    Ok((uuid, nm, props))
}

fn conn(s: TcpStream, id: u64, addr: SocketAddr, ctx: &Ctx) -> io::Result<()> {
    let data = ctx.data;
    s.set_nodelay(true)?;
    s.set_read_timeout(Some(Duration::from_secs(30)))?;
    let (tx, rx) = channel::<WCmd>();
    let ws = s.try_clone()?;
    std::thread::Builder::new().name("java-write".into()).spawn(move || writer(ws, rx))?;
    let mut r = Reader { s, buf: vec![], pos: 0, cipher: None, compressed: false, deadline: Some(std::time::Instant::now() + HELLO_DEADLINE), max: PRE_LOGIN_MAX };
    let send = |w: W| {
        let _ = tx.send(WCmd::Pkt(w.finish()));
    };
    // handshake
    let p = r.packet()?;
    let mut rd = R::new(&p);
    if rd.varint()? != 0 {
        return Err(io::Error::other("handshake でない"));
    }
    let proto = rd.varint()?;
    let host = rd.string()?;
    let port = rd.u16()?;
    let next = rd.varint()?;
    if next == 1 {
        // 状態の一覧（ping）
        loop {
            let p = r.packet()?;
            let mut rd = R::new(&p);
            match rd.varint()? {
                0 => {
                    let st = &ctx.status;
                    let j = serde_json::json!({
                        "version": { "name": data.version, "protocol": data.protocol },
                        "players": { "max": st.max, "online": st.online.load(std::sync::atomic::Ordering::Relaxed) },
                        "description": { "text": st.motd },
                        "enforcesSecureChat": false
                    });
                    let _ = tx.send(WCmd::Phase(3));
                    let mut w = pk(data, "status", "CLIENTBOUND_STATUS_RESPONSE");
                    w.string(&j.to_string());
                    send(w);
                }
                1 => {
                    let t = rd.i64()?;
                    let mut w = pk(data, "status", "CLIENTBOUND_PONG_RESPONSE");
                    w.i64(t);
                    send(w);
                    let _ = tx.send(WCmd::Close);
                    return Ok(());
                }
                _ => return Err(io::Error::other("status の知らないパケット")),
            }
        }
    }
    if next != 2 && next != 3 {
        return Err(io::Error::other(format!("知らない次の段階 {next}")));
    }
    // login
    let login_disc = |msg: &str| {
        let mut w = pk(data, "login", "CLIENTBOUND_LOGIN_DISCONNECT");
        w.string(&json_text(msg));
        let _ = tx.send(WCmd::Pkt(w.finish()));
        let _ = tx.send(WCmd::Close);
    };
    let p = r.packet()?;
    let mut rd = R::new(&p);
    if rd.varint()? != data.pid("login", "serverbound", "SERVERBOUND_HELLO") {
        return Err(io::Error::other("login の始めでない"));
    }
    let name = rd.string()?;
    let _claimed = rd.uuid()?;
    // handshake と名前までは 10 秒。ここから先（Mojang の確かめ・設定・パック）は JOIN_DEADLINE
    r.deadline = Some(std::time::Instant::now() + JOIN_DEADLINE);
    if proto != data.protocol {
        login_disc(&format!("このサーバーは Java 版 {}（protocol {}）です。あなたの版は protocol {proto} です", data.version, data.protocol));
        return Err(io::Error::other(format!("protocol {proto} には対応していない")));
    }
    if name.is_empty() || name.len() > 16 || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        login_disc("名前が正しくありません");
        return Err(io::Error::other("名前が正しくない"));
    }
    (ctx.warm)();
    // 中継の行き先（KARO_JAVA_BACKEND=1）: 中継元（ロビーの KDS）が確かめた人だけを入れる。Mojang の認証・暗号はしない
    // （中継元が済ませている。中継元と行き先の間は内部の線）。名乗りは共有の秘密の HMAC で確かめる（proxy.rs）
    let mut fwd_xuid: Option<String> = None;
    let mut forwarded = false;
    let mut addr = addr;
    let (uuid, name, props, online) = if super::proxy::backend_mode() {
        match super::proxy::accept_forward(&mut r, &tx, data, &name) {
            Ok(f) => {
                fwd_xuid = Some(f.xuid);
                forwarded = true;
                if let Some(a) = f.addr {
                    addr = a;
                }
                (f.uuid, f.name, f.props, f.online)
            }
            Err(e) => {
                login_disc("このサーバーへは直接入れません。ロビーから移動してください");
                return Err(e);
            }
        }
    } else if ctx.status.online_mode {
        let (key, der) = rsa_key();
        let mut token = [0u8; 4];
        getrandom::fill(&mut token).ok();
        let mut w = pk(data, "login", "CLIENTBOUND_HELLO");
        w.string("").byte_array(der).byte_array(&token).bool(true);
        send(w);
        let p = r.packet()?;
        let mut rd = R::new(&p);
        if rd.varint()? != data.pid("login", "serverbound", "SERVERBOUND_KEY") {
            return Err(io::Error::other("鍵の返事でない"));
        }
        let secret_enc = rd.byte_array()?.to_vec();
        let token_enc = rd.byte_array()?.to_vec();
        let (secret, tok) = rsa_decrypt_pair(key, &secret_enc, &token_enc)?;
        if tok != token || secret.len() != 16 {
            return Err(io::Error::other("確かめの値が違う"));
        }
        let k: [u8; 16] = secret[..16].try_into().unwrap();
        let _ = tx.send(WCmd::Encrypt(k));
        r.cipher = Some(Cfb8::new(k));
        let hash = codec::server_hash(&[b"", &k, der]);
        match has_joined(&name, &hash) {
            Ok((u, n, p)) => (u, n, p, true),
            Err(e) => {
                if e.kind() == io::ErrorKind::PermissionDenied {
                    login_disc("Mojang の認証に失敗しました（Java 版のアカウントでログインしてください）");
                } else {
                    // バニラの「Authentication servers are down」にあたる
                    login_disc("Mojang の認証サーバーにつながりません。しばらくしてからもう一度入ってください");
                }
                return Err(e);
            }
        }
    } else {
        (codec::offline_uuid(&name), name, vec![], false)
    };
    // 圧縮の知らせ（これ自体は圧縮しない）→ それ以降を圧縮（書く側は届いた順に扱う）
    let mut wc = pk(data, "login", "CLIENTBOUND_LOGIN_COMPRESSION");
    wc.varint(THRESHOLD);
    let _ = tx.send(WCmd::Pkt(wc.finish()));
    let _ = tx.send(WCmd::Compression(THRESHOLD));
    r.compressed = true;
    // login を過ぎたらふつうの大きさまで（バニラと同じ 2MB）
    r.max = 2 * 1024 * 1024;
    let mut w = pk(data, "login", "CLIENTBOUND_LOGIN_FINISHED");
    w.uuid(&uuid).string(&name).varint(props.len() as i32);
    for (k, v, sig) in &props {
        w.string(k).string(v).bool(sig.is_some());
        if let Some(sg) = sig {
            w.string(sg);
        }
    }
    // 26.3 から sessionId（UUID）が続く（ClientboundLoginFinishedPacket の 2 つ目）
    let mut sid = [0u8; 16];
    let _ = getrandom::fill(&mut sid);
    sid[6] = (sid[6] & 0x0f) | 0x40;
    sid[8] = (sid[8] & 0x3f) | 0x80;
    w.uuid(&sid);
    send(w);
    let _ = tx.send(WCmd::Phase(1));
    // login_acknowledged を待つ
    loop {
        let p = r.packet()?;
        let mut rd = R::new(&p);
        let pid = rd.varint()?;
        if pid == data.pid("login", "serverbound", "SERVERBOUND_LOGIN_ACKNOWLEDGED") {
            break;
        }
    }
    let cfg = configure(&mut r, &tx, data, &uuid, &name, &host, port, Cfg::default())?;
    let link = super::proxy::register(super::proxy::Info {
        id,
        tx: tx.clone(),
        name: name.clone(),
        uuid,
        props: props.clone(),
        online,
        addr,
        hs_host: host.clone(),
        hs_port: port,
        proto,
        xuid: fwd_xuid.clone().unwrap_or_default(),
        cfg: cfg.clone(),
    });
    // 抜けたら中継の行き先も閉じる
    struct Unlink(u64);
    impl Drop for Unlink {
        fn drop(&mut self) {
            super::proxy::client_closed(self.0);
        }
    }
    let _unlink = Unlink(id);
    if forwarded {
        super::proxy::mark_forwarded(id, true);
    }
    r.deadline = None;
    r.s.set_read_timeout(Some(Duration::from_secs(40)))?;
    let joined = |cfg: &Cfg, xuid: Option<String>| {
        Box::new(Joined {
            id,
            name: name.clone(),
            uuid,
            online,
            props: props.clone(),
            tx: tx.clone(),
            addr,
            view: cfg.view.clamp(2, 32),
            locale: cfg.locale.clone(),
            skin_parts: cfg.skin_parts,
            main_hand: cfg.main_hand,
            xuid,
            forwarded,
        })
    };
    ctx.to_main.send(ToMain::Ready(joined(&cfg, fwd_xuid.clone()))).map_err(|_| io::Error::other("本体が止まった"))?;
    loop {
        let p = r.packet()?;
        match super::proxy::from_client(&link, p) {
            super::proxy::Fwd::Main(p) => {
                if ctx.to_main.send(ToMain::Packet(id, p)).is_err() {
                    return Ok(());
                }
            }
            super::proxy::Fwd::Done => {}
            super::proxy::Fwd::Rejoin => {
                // 行き先からこのサーバーへ戻ってきた: configuration をもう一度ここで済ませて、本体へ入れ直す
                r.deadline = Some(std::time::Instant::now() + JOIN_DEADLINE);
                let prev = super::proxy::cfg_of(&link);
                let cfg = configure(&mut r, &tx, data, &uuid, &name, &host, port, prev)?;
                r.deadline = None;
                r.s.set_read_timeout(Some(Duration::from_secs(40)))?;
                super::proxy::set_local(&link, cfg.clone());
                let x = super::proxy::xuid_of(&link);
                ctx.to_main.send(ToMain::Ready(joined(&cfg, (!x.is_empty()).then_some(x)))).map_err(|_| io::Error::other("本体が止まった"))?;
            }
        }
    }
}

/// configuration で決まったこと（クライアントの設定）
#[derive(Clone)]
pub(super) struct Cfg {
    pub view: i32,
    pub locale: String,
    pub skin_parts: u8,
    pub main_hand: i32,
    /// 最後に来た CLIENT_INFORMATION の中身（番号の後ろ。中継の行き先へそのまま渡す）
    pub client_info: Option<Vec<u8>>,
}

impl Default for Cfg {
    fn default() -> Self {
        Cfg { view: 8, locale: "en_us".into(), skin_parts: 0x7f, main_hand: 1, client_info: None }
    }
}

/// CLIENT_INFORMATION の中身を読む（configuration・play で同じ形）
pub(super) fn read_client_info(cfg: &mut Cfg, body: &[u8]) {
    let mut rd = R::new(body);
    if let Ok(l) = rd.string() {
        cfg.locale = l;
    }
    cfg.view = rd.i8_or(cfg.view);
    let _chat = rd.varint();
    let _colors = rd.bool();
    cfg.skin_parts = rd.u8().unwrap_or(cfg.skin_parts);
    cfg.main_hand = rd.varint().unwrap_or(cfg.main_hand);
    cfg.client_info = Some(body.to_vec());
}

/// configuration（入ったとき・中継の行き先から戻ってきたとき）。FINISH_CONFIGURATION の返事まで
#[allow(clippy::too_many_arguments)]
fn configure(r: &mut Reader, tx: &Sender<WCmd>, data: &'static JavaData, uuid: &[u8; 16], name: &str, host: &str, port: u16, init: Cfg) -> io::Result<Cfg> {
    let send = |w: W| {
        let _ = tx.send(WCmd::Pkt(w.finish()));
    };
    let uuid = *uuid;
    let mut cfgv = init;
    // configuration
    {
        let mut w = pk(data, "configuration", "CLIENTBOUND_CUSTOM_PAYLOAD");
        w.string("minecraft:brand");
        w.string("karo-server");
        send(w);
        let mut w = pk(data, "configuration", "CLIENTBOUND_UPDATE_ENABLED_FEATURES");
        w.varint(1).string("minecraft:vanilla");
        send(w);
        let mut w = pk(data, "configuration", "CLIENTBOUND_SELECT_KNOWN_PACKS");
        w.varint(1).string("minecraft").string("core").string(&data.version);
        send(w);
    }
    let cfg = |n: &str| data.pid("configuration", "serverbound", n);
    let mut sent_registries = false;
    let mut pack_wait: Option<std::time::Instant> = None;
    let pack_stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    super::rpack::set_loaded(uuid, false);
    loop {
        let p = r.packet()?;
        let mut rd = R::new(&p);
        let pid = rd.varint()?;
        if pack_wait.is_some_and(|t| t.elapsed() > Duration::from_secs(60)) {
            // パックの返事が来ない: 入れずに進む
            eprintln!("java: {name} のリソースパック: 返事が来ない（入れずに進む）");
            pack_wait = None;
            pack_stop.store(true, std::sync::atomic::Ordering::Relaxed);
            send(pk(data, "configuration", "CLIENTBOUND_FINISH_CONFIGURATION"));
            let _ = tx.send(WCmd::Phase(2));
        }
        if pid == cfg("SERVERBOUND_CLIENT_INFORMATION") {
            read_client_info(&mut cfgv, &p[rd.off..]);
        } else if pid == cfg("SERVERBOUND_SELECT_KNOWN_PACKS") {
            // クライアントが minecraft:core の同じ版を持っていなければ、中身なしの RegistryData は読めない
            let n = rd.varint()?;
            let mut ok = false;
            for _ in 0..n.max(0) {
                let (ns, pid_, ver) = (rd.string()?, rd.string()?, rd.string()?);
                if ns == "minecraft" && pid_ == "core" && ver == data.version {
                    ok = true;
                }
            }
            if !ok {
                let mut w = pk(data, "configuration", "CLIENTBOUND_DISCONNECT");
                w.text(&format!("Java 版 {} のクライアントで入ってください", data.version));
                send(w);
                let _ = tx.send(WCmd::Close);
                return Err(io::Error::other("クライアントが minecraft:core を持っていない"));
            }
            for p in super::registry_packets() {
                let _ = tx.send(WCmd::Pkt(p.clone()));
            }
            let _ = tx.send(WCmd::Pkt(super::config_tags_packet().clone()));
            // Java 用のリソースパック（あれば）。読み込みの返事が来るまで FINISH_CONFIGURATION を待つ（バニラと同じ）
            if let Some(p) = super::rpack::get() {
                let url = super::rpack::url(p, host, port);
                let _ = tx.send(WCmd::Pkt(super::rpack::push_packet(data, p, &url)));
                pack_wait = Some(std::time::Instant::now());
                // 待つ間も切られないように keep_alive を送る（読む側は止まっているので別のスレッドで）
                let (tx2, stop2) = (tx.clone(), pack_stop.clone());
                let ka = data.pid("configuration", "clientbound", "CLIENTBOUND_KEEP_ALIVE");
                let _ = std::thread::Builder::new().name("java-rp-ka".into()).spawn(move || {
                    let mut n = 0i64;
                    while !stop2.load(std::sync::atomic::Ordering::Relaxed) && n < 60 {
                        std::thread::sleep(Duration::from_secs(1));
                        n += 1;
                        if n % 10 == 0 && !stop2.load(std::sync::atomic::Ordering::Relaxed) {
                            let mut w = W::packet(ka);
                            w.i64(n);
                            let _ = tx2.send(WCmd::Pkt(w.finish()));
                        }
                    }
                });
            } else {
                let w = pk(data, "configuration", "CLIENTBOUND_FINISH_CONFIGURATION");
                send(w);
                let _ = tx.send(WCmd::Phase(2));
            }
            sent_registries = true;
        } else if pid == cfg("SERVERBOUND_RESOURCE_PACK") && pack_wait.is_some() {
            let _pack = rd.uuid()?;
            let action = rd.varint()?;
            if let Some(ok) = super::rpack::action_end(action) {
                eprintln!("java: {name} のリソースパック: {}（action {action}）", if ok { "読み込めた" } else { "入らなかった" });
                super::rpack::set_loaded(uuid, ok);
                pack_wait = None;
                pack_stop.store(true, std::sync::atomic::Ordering::Relaxed);
                let w = pk(data, "configuration", "CLIENTBOUND_FINISH_CONFIGURATION");
                send(w);
                let _ = tx.send(WCmd::Phase(2));
            }
        } else if pid == cfg("SERVERBOUND_FINISH_CONFIGURATION") && sent_registries && pack_wait.is_none() {
            break;
        } else if pid == cfg("SERVERBOUND_KEEP_ALIVE") || pid == cfg("SERVERBOUND_CUSTOM_PAYLOAD") || pid == cfg("SERVERBOUND_PONG") || pid == cfg("SERVERBOUND_RESOURCE_PACK") {
        }
    }
    Ok(cfgv)
}

trait ReadI8 {
    fn i8_or(&mut self, d: i32) -> i32;
}
impl ReadI8 for R<'_> {
    fn i8_or(&mut self, d: i32) -> i32 {
        self.u8().map(|b| b as i8 as i32).unwrap_or(d)
    }
}

#[cfg(test)]
mod rsa_tests {
    /// rsa 0.10 へ上げたときの試験: クライアントと同じく公開鍵（DER）で包んだ物が解ける。
    /// 壊れた物はエラーでなく偽の値（暗黙の拒否）になり、確かめの値と一致しない
    #[test]
    fn key_response_roundtrip() {
        use rsa::pkcs8::DecodePublicKey;
        let (key, der) = super::rsa_key();
        let pubk = rsa::PublicKey::from_public_key_der(der).unwrap();
        let secret = [7u8; 16];
        let token = [1u8, 2, 3, 4];
        let se = pubk.pkcs1v15_encrypt(&secret).unwrap();
        let te = pubk.pkcs1v15_encrypt(&token).unwrap();
        let (s, t) = super::rsa_decrypt_pair(key, &se, &te).unwrap();
        assert_eq!(s, secret);
        assert_eq!(t, token);
        let mut bad = te.clone();
        bad[5] ^= 0x55;
        if let Ok((_, t2)) = super::rsa_decrypt_pair(key, &se, &bad) {
            assert_ne!(t2, token);
        }
    }
}
