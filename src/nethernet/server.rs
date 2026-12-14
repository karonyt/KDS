//! NetherNet のサーバー側。UDP は IP ごとに 1 本ずつ（ICE の候補に正しい宛先を書くため）。
//! WebRTC（ICE-lite / DTLS / SCTP）は str0m に任せる。

use super::http::{self, OfferRequest};
use super::identity::ServerIdentity;
use super::segment::{self, Reassembler, MAX_SEGMENT_PAYLOAD};
use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use str0m::change::SdpOffer;
use str0m::channel::ChannelId;
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, IceConnectionState, Input, Output, Rtc};

pub type ConnId = u64;

pub enum NetEvent {
    Connected(ConnId, SocketAddr),
    Packet(ConnId, Vec<u8>),
    Disconnected(ConnId, String),
    /// WebRTC 以外の UDP（RakNet など）。
    OtherUdp { local: SocketAddr, from: SocketAddr, data: Vec<u8> },
}

enum Msg {
    Udp { local: SocketAddr, from: SocketAddr, data: Vec<u8> },
    Offer(OfferRequest),
}

/// UDP の受け口から本線へ渡す列の長さ。詰まったら捨てる（UDP の洪水でメモリを使わせない）
const UDP_QUEUE: usize = 32 * 1024;
/// まだつながっていない（offer を受けて ICE/DTLS の途中）接続: 全体・1 つの IP の数と、待つ時間
const MAX_PENDING: usize = 256;
const MAX_PENDING_PER_IP: usize = 16;
const PENDING_TIMEOUT: Duration = Duration::from_secs(20);

struct Conn {
    rtc: Rtc,
    /// offer を受けた時刻と相手（つながるまでの数と時間を見る）
    born: Instant,
    peer: IpAddr,
    reliable: Option<ChannelId>,
    reasm: Reassembler,
    remote: Option<SocketAddr>,
    announced: bool,
    /// offer の a=identity にあった本人の鍵（cpk, base64 SPKI）。
    client_key: Option<String>,
    /// a=identity のトークン（OIDC）。ゲーム側で認証サービスの署名を確かめる。
    client_token: Option<String>,
    /// 送信待ちの片（先頭 1 バイトつき）。
    pending_out: VecDeque<Vec<u8>>,
    /// pending_out の合計バイト（毎 tick 数え直さない）
    pending_bytes: usize,
    /// 送り待ちがあるのに 1 片も SCTP へ渡せなくなった時刻（読まない相手）
    stalled_since: Option<Instant>,
    /// KARO_NET_TRACE: 1 秒ごとの送った UDP のバイト・受けた数
    tr_sent: usize,
    tr_recv: usize,
    tr_at: Option<Instant>,
}

/// 1 人の送り待ちの上限。読まない（SCTP の窓を開けない）相手にメモリを積み続けない。
/// チャンクは 1MB を超えると止めて待つ（main.rs）ので、ふつうの人はここまで溜まらない
const MAX_PENDING_OUT: usize = 64 << 20;
/// 送り待ちが 1 片も減らない（相手が受け取らない）のがこれだけ続いたら切る。チャンクは送り待ちが 1MB を超えると
/// 止まるので MAX_PENDING_OUT には届かず、読まない相手が ICE の生存確認だけで席を持ち続けるのを防ぐ。
/// BDS（RakNet）も ACK が来なければ 10 秒ほどで切る。スマホのアプリの切り替え・遅い回線にも余裕をみて 30 秒
const STALL_LIMIT: Duration = Duration::from_secs(30);

/// KARO_NET_TRACE=<ファイル> に 1 行足す（診断用。標準エラーは間引かれるのでファイルへ）
fn trace_line(l: &str) {
    use std::io::Write;
    if let Some(p) = std::env::var_os("KARO_NET_TRACE") {
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
            let _ = writeln!(f, "{l}");
        }
    }
}

fn trace_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("KARO_NET_TRACE").is_some())
}

impl Conn {
    fn flush(&mut self) {
        let Some(ch) = self.reliable else { return };
        let Some(mut chan) = self.rtc.channel(ch) else { return };
        let mut moved = false;
        while let Some(seg) = self.pending_out.front() {
            match chan.write(true, seg) {
                Ok(true) => {
                    moved = true;
                    if let Some(seg) = self.pending_out.pop_front() {
                        self.pending_bytes -= seg.len();
                    }
                }
                Ok(false) => break,
                Err(e) => {
                    eprintln!("nethernet: 送信失敗: {e}");
                    break;
                }
            }
        }
        if moved || self.pending_out.is_empty() {
            self.stalled_since = None;
        } else if self.stalled_since.is_none() {
            self.stalled_since = Some(Instant::now());
        }
    }
}

pub struct Config {
    /// 待ち受けるポート（TCP の /v1/join と UDP を同じ番号で）。
    pub port: u16,
    /// UDP を開く IP。空なら全部の IPv4 を自動で選ぶ。
    pub ips: Vec<IpAddr>,
    /// SDP の a=identity が無い接続も受け付けるか（試験用）。
    pub allow_anonymous: bool,
    /// UDP の番号（None なら port と同じ）。BDS の server-udp-ports と同じ働き。
    pub udp_port: Option<u16>,
    /// 外から見える IP（VPS など）。あれば UDP は 0.0.0.0 の 1 つだけ開き、候補にはこの IP を書く。
    pub public_ip: Option<IpAddr>,
    /// 外に知らせる UDP の番号（VPS で番号を変えて中へ送るとき。例 Earth は外 30200 → 中 19134）。None なら中の番号をそのまま知らせる。
    pub public_udp_port: Option<u16>,
}

pub struct NetherNetServer {
    sockets: HashMap<SocketAddr, UdpSocket>,
    rx: Receiver<Msg>,
    advertise: HashMap<SocketAddr, SocketAddr>,
    conns: HashMap<ConnId, Conn>,
    next_id: ConnId,
    events: VecDeque<NetEvent>,
    pub status: Arc<RwLock<String>>,
    allow_anonymous: bool,
    identity: ServerIdentity,
}

/// UDP で受ける IPv6 の番地（リンクローカル fe80::/10 は範囲の指定が要るので使わない）
fn is_global_v6(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V6(v) => (v.segments()[0] & 0xffc0) != 0xfe80 && !v.is_loopback() && !v.is_unspecified(),
        _ => false,
    }
}

impl NetherNetServer {
    pub fn bind(cfg: Config) -> std::io::Result<Self> {
        let (tx, rx) = mpsc::sync_channel::<Msg>(UDP_QUEUE);
        let udp_port = cfg.udp_port.unwrap_or(cfg.port);
        let ips: Vec<IpAddr> = if cfg.public_ip.is_some() {
            vec![IpAddr::from([0, 0, 0, 0])]
        } else if cfg.ips.is_empty() {
            if_addrs::get_if_addrs()?
                .into_iter()
                .filter(|i| !i.is_loopback() && (i.ip().is_ipv4() || (http::ipv6_on() && is_global_v6(i.ip()))))
                .map(|i| i.ip())
                .chain(std::iter::once(IpAddr::from([127, 0, 0, 1])))
                .chain(http::ipv6_on().then(|| IpAddr::from(std::net::Ipv6Addr::LOCALHOST)))
                .collect()
        } else {
            cfg.ips.clone()
        };
        // 同じアドレスを 2 回 bind しない（Windows では 127.0.0.1 が一覧にも入っていて AddrInUse になる）
        let mut seen = std::collections::HashSet::new();
        let ips: Vec<IpAddr> = ips.into_iter().filter(|ip| seen.insert(*ip)).collect();
        let mut sockets = HashMap::new();
        for ip in ips {
            let sock = UdpSocket::bind(SocketAddr::new(ip, udp_port)).map_err(|e| std::io::Error::new(e.kind(), format!("UDP {ip}:{udp_port} を待ち受けられない: {e}")))?;
            let local = sock.local_addr()?;
            let reader = sock.try_clone()?;
            let tx: SyncSender<Msg> = tx.clone();
            std::thread::spawn(move || {
                let mut buf = vec![0u8; 65_536];
                let mut dropped = 0u64;
                loop {
                    let (n, from) = match reader.recv_from(&mut buf) {
                        Ok(x) => x,
                        // ICMP の到達不能などで 1 回失敗しても、受け口は止めない
                        Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused || e.kind() == std::io::ErrorKind::ConnectionReset => continue,
                        Err(e) => { eprintln!("udp 受信が終わった: {e}"); break }
                    };
                    match tx.try_send(Msg::Udp { local, from, data: buf[..n].to_vec() }) {
                        Ok(()) => {}
                        Err(TrySendError::Full(_)) => {
                            dropped += 1;
                            if dropped.is_power_of_two() {
                                eprintln!("nethernet: UDP の列が詰まったので捨てた（累計 {dropped}）");
                            }
                        }
                        Err(TrySendError::Disconnected(_)) => break,
                    }
                }
            });
            sockets.insert(local, sock);
        }
        // ソケット → 候補に書くアドレス
        let advertise: HashMap<SocketAddr, SocketAddr> = sockets
            .keys()
            .map(|&l| (l, cfg.public_ip.map(|ip| SocketAddr::new(ip, cfg.public_udp_port.unwrap_or(l.port()))).unwrap_or(l)))
            .collect();
        let status = Arc::new(RwLock::new(String::new()));
        let tcp = http::tcp_listen(cfg.port).map_err(|e| std::io::Error::new(e.kind(), format!("TCP {} を待ち受けられない: {e}", cfg.port)))?;
        let otx = tx.clone();
        http::spawn(tcp, status.clone(), move |o| otx.try_send(Msg::Offer(o)).is_ok());
        Ok(Self {
            advertise,
            sockets,
            rx,
            conns: HashMap::new(),
            next_id: 1,
            events: VecDeque::new(),
            status,
            allow_anonymous: cfg.allow_anonymous,
            identity: ServerIdentity::load_or_generate(&std::path::PathBuf::from(std::env::var("KARO_ROOT").unwrap_or_else(|_| ".".into()))),
        })
    }

    pub fn local_addrs(&self) -> Vec<SocketAddr> {
        self.sockets.keys().copied().collect()
    }

    pub fn send_udp(&self, local: SocketAddr, to: SocketAddr, data: &[u8]) {
        if let Some(s) = self.sockets.get(&local) {
            let _ = s.send_to(data, to);
        }
    }

    /// 1 つのゲームパケットのまとまりを送る（ReliableDataChannel）。
    /// 片に分けて送信待ちに積み、SCTP の送信枠が空いた分から流す。
    pub fn send(&mut self, id: ConnId, data: &[u8]) {
        let Some(c) = self.conns.get_mut(&id) else { return };
        match segment::split(data, MAX_SEGMENT_PAYLOAD) {
            Ok(segs) => {
                c.pending_bytes += segs.iter().map(|s| s.len()).sum::<usize>();
                c.pending_out.extend(segs);
            }
            Err(e) => eprintln!("nethernet: conn={id} {e}"),
        }
        c.flush();
        if c.pending_bytes > MAX_PENDING_OUT {
            eprintln!("nethernet: conn={id} が受け取らないので切る（送り待ち {}MB）", c.pending_bytes >> 20);
            c.pending_out.clear();
            c.pending_bytes = 0;
            c.rtc.disconnect();
        }
    }

    /// 接続の申し出にあった本人の鍵とトークン。
    pub fn client_identity(&self, id: ConnId) -> (Option<String>, Option<String>) {
        self.conns.get(&id).map(|c| (c.client_key.clone(), c.client_token.clone())).unwrap_or((None, None))
    }

    /// 送信待ちの量（バイト）。詰まり具合を見るのに使う。
    pub fn queued(&self, id: ConnId) -> usize {
        self.conns.get(&id).map(|c| c.pending_bytes).unwrap_or(0)
    }

    pub fn disconnect(&mut self, id: ConnId) {
        if let Some(c) = self.conns.get_mut(&id) {
            // 閉じることを相手に知らせる（SCTP の終わりと DTLS の close_notify）。disconnect だけだと
            // 相手は ICE が切れるまで（約 30 秒）つながったままだと思い、つなぎ直しも遅れる
            c.flush();
            if c.rtc.close().is_err() {
                c.rtc.disconnect();
            }
        }
    }

    /// 最大 `max_wait` 待って、起きたことを返す。
    pub fn poll(&mut self, max_wait: Duration) -> Vec<NetEvent> {
        let deadline = Instant::now() + max_wait;
        loop {
            let next_timeout = self.drive();
            if !self.events.is_empty() {
                break;
            }
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let wait = next_timeout.min(deadline).saturating_duration_since(now).max(Duration::from_millis(1));
            match self.rx.recv_timeout(wait) {
                Ok(m) => self.handle_msg(m),
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    let now = Instant::now();
                    for c in self.conns.values_mut() {
                        let _ = c.rtc.handle_input(Input::Timeout(now));
                    }
                }
                Err(_) => break,
            }
            // 溜まっている分はまとめて処理する。
            while let Ok(m) = self.rx.try_recv() {
                self.handle_msg(m);
            }
        }
        self.events.drain(..).collect()
    }

    fn handle_msg(&mut self, m: Msg) {
        match m {
            Msg::Offer(o) => self.accept_offer(o),
            Msg::Udp { local, from, data } => {
                let Ok(contents) = data.as_slice().try_into() else {
                    self.events.push_back(NetEvent::OtherUdp { local, from, data });
                    return;
                };
                let dest = self.advertise.get(&local).copied().unwrap_or(local);
                let input = Input::Receive(
                    Instant::now(),
                    Receive { proto: Protocol::Udp, source: from, destination: dest, contents },
                );
                if let Some(c) = self.conns.values_mut().find(|c| c.rtc.accepts(&input)) {
                    c.tr_recv += 1;
                    c.remote.get_or_insert(from);
                    let _ = c.rtc.handle_input(input);
                }
            }
        }
    }

    fn accept_offer(&mut self, o: OfferRequest) {
        // つながりかけの接続（ICE・DTLS の途中）は重いので数を抑える
        let pending: Vec<IpAddr> = self.conns.values().filter(|c| !c.announced).map(|c| c.peer).collect();
        let same_ip = pending.iter().filter(|&&p| p == o.peer).count();
        if pending.len() >= MAX_PENDING || (same_ip >= MAX_PENDING_PER_IP && !http::per_ip_exempt(o.peer)) {
            eprintln!("nethernet: つながりかけが多いので offer を断った from={} （全体 {}・同じ IP {same_ip}）", o.peer, pending.len());
            let _ = o.reply.send(Err("503".into()));
            return;
        }
        if !self.allow_anonymous && !o.sdp.contains("a=identity:") {
            // 37 = IdentityNotAllowed（BDS のオンラインモードと同じ答え）
            eprintln!("nethernet: a=identity の無い offer を断った networkID={}", o.network_id);
            let _ = o.reply.send(Err("37".into()));
            return;
        }
        let (client_key, client_token) = match super::identity::verify_offer_identity(&o.sdp) {
            Ok(Some((k, t))) => (Some(k), Some(t)),
            Ok(None) => (None, None),
            Err(e) => {
                eprintln!("nethernet: offer の a=identity が正しくない: {e}");
                let _ = o.reply.send(Err("37".into()));
                return;
            }
        };
        let offer = match SdpOffer::from_sdp_string(&o.sdp) {
            Ok(x) => x,
            Err(e) => {
                eprintln!("nethernet: SDP offer を読めない: {e}");
                let _ = o.reply.send(Err("13".into())); // FailedToSetRemoteDescription
                return;
            }
        };
        let mut rtc = Rtc::builder()
            .set_ice_lite(true)
            .set_sctp_max_buffered_amount(1 << 20)
            .build(Instant::now());
        for (l, addr) in &self.advertise {
            if l.ip().is_loopback() && self.sockets.len() > 1 {
                continue;
            }
            if let Ok(c) = Candidate::host(*addr, "udp") {
                let _ = rtc.add_local_candidate(c);
            }
        }
        let answer = match rtc.sdp_api().accept_offer(offer) {
            Ok(a) => a,
            Err(e) => {
                eprintln!("nethernet: offer を受けられない: {e}");
                let _ = o.reply.send(Err("11".into())); // FailedToCreateAnswer
                return;
            }
        };
        let mut sdp = answer.to_sdp_string();
        if !sdp.contains("a=max-message-size:") {
            sdp = sdp.replacen("a=sctp-port:", "a=max-message-size:262144\r\na=sctp-port:", 1);
        }
        let sdp = match self.identity.attach(&sdp) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("nethernet: {e}");
                let _ = o.reply.send(Err("35".into())); // FailedToCreateIdentityAssertion
                return;
            }
        };
        let id = self.next_id;
        self.next_id += 1;
        eprintln!("nethernet: offer を受けた conn={id} networkID={}", o.network_id);
        self.conns.insert(
            id,
            Conn { rtc, born: Instant::now(), peer: o.peer, reliable: None, reasm: Reassembler::default(), remote: None, announced: false, client_key, client_token, pending_out: VecDeque::new(), pending_bytes: 0, stalled_since: None, tr_sent: 0, tr_recv: 0, tr_at: None },
        );
        let _ = o.reply.send(Ok(sdp));
    }

    /// 全部の接続から出力を吸い出す。次に起こすべき時刻を返す。
    fn drive(&mut self) -> Instant {
        let mut next = Instant::now() + Duration::from_millis(100);
        let mut dead = vec![];
        let now = Instant::now();
        for (&id, c) in self.conns.iter_mut() {
            // offer のあと、決まった時間のうちにデータチャンネルが開かなければ捨てる（放置・ICE を始めない相手）
            if !c.announced && now.duration_since(c.born) > PENDING_TIMEOUT {
                c.rtc.disconnect();
                dead.push((id, "つながらないまま時間切れ".to_string()));
                continue;
            }
            c.flush();
            if trace_on() && c.tr_at.is_none_or(|t| now.duration_since(t) >= Duration::from_secs(1)) {
                if c.tr_at.is_some() {
                    trace_line(&format!("{:?} conn={id} 送った {}KB 受けた {} 個 送り待ち {}KB", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis(), c.tr_sent >> 10, c.tr_recv, c.pending_bytes >> 10));
                }
                c.tr_at = Some(now);
                c.tr_sent = 0;
                c.tr_recv = 0;
            }
            if c.stalled_since.is_some_and(|t| now.duration_since(t) > STALL_LIMIT) {
                eprintln!("nethernet: conn={id} が {} 秒受け取らないので切る（送り待ち {}KB）", STALL_LIMIT.as_secs(), c.pending_bytes >> 10);
                c.pending_out.clear();
                c.pending_bytes = 0;
                c.stalled_since = None;
                if c.rtc.close().is_err() {
                    c.rtc.disconnect();
                }
            }
            loop {
                if !c.rtc.is_alive() {
                    dead.push((id, "closed".to_string()));
                    break;
                }
                match c.rtc.poll_output() {
                    Ok(Output::Timeout(t)) => {
                        next = next.min(t);
                        break;
                    }
                    Ok(Output::Transmit(t)) => {
                        let src = self.advertise.iter().find(|(_, a)| **a == t.source).map(|(l, _)| *l).unwrap_or(t.source);
                        if let Some(s) = self.sockets.get(&src) {
                            c.tr_sent += t.contents.len();
                            let _ = s.send_to(&t.contents, t.destination);
                        }
                    }
                    Ok(Output::Event(e)) => match e {
                        Event::ChannelOpen(ch, label) => {
                            if label == "ReliableDataChannel" {
                                c.reliable = Some(ch);
                                if !c.announced {
                                    c.announced = true;
                                    let remote = c.remote.unwrap_or_else(|| SocketAddr::from(([0, 0, 0, 0], 0)));
                                    self.events.push_back(NetEvent::Connected(id, remote));
                                }
                            }
                        }
                        Event::ChannelData(d) => {
                            if Some(d.id) == c.reliable {
                                match c.reasm.push(&d.data) {
                                    Ok(Some(full)) => self.events.push_back(NetEvent::Packet(id, full)),
                                    Ok(None) => {}
                                    Err(e) => {
                                        c.rtc.disconnect();
                                        dead.push((id, e.to_string()));
                                        break;
                                    }
                                }
                            }
                        }
                        Event::ChannelClose(ch) if Some(ch) == c.reliable => {
                            c.rtc.disconnect();
                        }
                        Event::IceConnectionStateChange(IceConnectionState::Disconnected) => {
                            c.rtc.disconnect();
                        }
                        _ => {}
                    },
                    Err(e) => {
                        dead.push((id, e.to_string()));
                        break;
                    }
                }
            }
        }
        for (id, why) in dead {
            if let Some(c) = self.conns.remove(&id) {
                if c.announced {
                    self.events.push_back(NetEvent::Disconnected(id, why));
                } else {
                    eprintln!("nethernet: つながらなかった conn={id} を捨てた（{why}）");
                }
            }
        }
        next
    }
}
