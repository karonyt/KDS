//! karo-gate: プレイヤーとの接続だけを持つ入口。本体（karo-server）を入れ替えても、つながっている人を切らない。
//!
//!   KARO_PORT=19147 KARO_GATE=/run/karo/gate.sock karo-gate
//!   （NetherNet の設定は karo-server と同じ環境変数: KARO_UDP_PORT・KARO_PUBLIC_IP・KARO_ALLOW_ANON）
//!
//! 本体がいない間に届いたものは溜めておき（1 人 2000 個まで）、次の本体へ渡す。
//! 本体が 120 秒戻らなければ、つながっている人を切る。

#[cfg(unix)]
mod unix_gate {
use karo_server::gate::{self, read_frame, write_frame};
use karo_server::nethernet::server::{Config, ConnId, NetEvent, NetherNetServer};
use karo_server::raknet::offline::{Offline, OfflineHandler};
use std::collections::HashMap;
use std::io::{BufWriter, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::mpsc;
use std::time::{Duration, Instant};

struct Conn {
    addr: String,
    key: Option<String>,
    stash: Option<Vec<u8>>,
    /// 本体がいない間に届いたもの
    pending: Vec<Vec<u8>>,
    pending_bytes: usize,
    /// 最後に本体へ知らせた送り待ちの量（1MB 単位に丸めたもの）
    told_queued: usize,
}

struct Core {
    w: BufWriter<UnixStream>,
    generation: u64,
}

pub fn main() -> std::io::Result<()> {
    let port: u16 = std::env::var("KARO_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(39140);
    let sock = std::env::var("KARO_GATE").unwrap_or_else(|_| "gate.sock".into());
    let mut net = NetherNetServer::bind(Config {
        port,
        ips: vec![],
        allow_anonymous: std::env::var("KARO_ALLOW_ANON").is_ok(),
        udp_port: std::env::var("KARO_UDP_PORT").ok().and_then(|p| p.parse().ok()),
        public_ip: std::env::var("KARO_PUBLIC_IP").ok().and_then(|p| p.parse().ok()),
    })?;
    let _ = std::fs::remove_file(&sock);
    let listener = UnixListener::bind(&sock)?;
    listener.set_nonblocking(true)?;
    eprintln!("karo-gate: TCP/UDP {port} で待ち受け、本体は {sock} へ {:?}", net.local_addrs());

    let guid: i64 = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos() as i64;
    let raknet = OfflineHandler { server_guid: guid, max_mtu: 1400 };
    let mut motd = format!("MCPE;KaroServer;0;0;0;100;{guid};karo-server;Survival;1;{port};{port};0;0;");

    let mut conns: HashMap<ConnId, Conn> = HashMap::new();
    let mut core: Option<Core> = None;
    let mut generation = 0u64;
    let (tx, rx) = mpsc::channel::<(u64, std::io::Result<(u8, u64, Vec<u8>)>)>();
    let mut core_gone_at: Option<Instant> = Some(Instant::now());
    let mut last_queued = Instant::now();

    loop {
        // 本体がつないできた
        match listener.accept() {
            Ok((s, _)) => {
                generation += 1;
                let mut r = s.try_clone()?;
                let t = tx.clone();
                let g = generation;
                std::thread::spawn(move || loop {
                    let f = read_frame(&mut r);
                    let end = f.is_err();
                    if t.send((g, f)).is_err() || end {
                        return;
                    }
                });
                let mut c = Core { w: BufWriter::with_capacity(1 << 16, s), generation };
                // つながっている人を新しい本体へ: 引き継ぎがあれば続きから、無ければ（ログインの途中）切る
                let mut cut = vec![];
                for (&id, cn) in conns.iter_mut() {
                    match &cn.stash {
                        Some(st) => {
                            let _ = write_frame(&mut c.w, gate::RESUME, id, st);
                            cn.pending_bytes = 0;
                            for p in cn.pending.drain(..) {
                                let _ = write_frame(&mut c.w, gate::PACKET, id, &p);
                            }
                        }
                        None => cut.push(id),
                    }
                }
                for id in cut {
                    conns.remove(&id);
                    net.disconnect(id);
                }
                let _ = c.w.flush();
                eprintln!("karo-gate: 本体がつないだ（{} 人を引き継ぐ）", conns.len());
                core = Some(c);
                core_gone_at = None;
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) => eprintln!("karo-gate: accept: {e}"),
        }
        // 本体から
        while let Ok((g, f)) = rx.try_recv() {
            if core.as_ref().map(|c| c.generation) != Some(g) {
                continue;
            }
            match f {
                Ok((gate::SEND, id, b)) => net.send(id, &b),
                Ok((gate::DISCONNECT, id, _)) => {
                    // 本体が切った人: 切れたことをすぐ本体へ返す（返さないと、本体の側でその人が「閉じた」まま
                    // 残り続ける。キック・不正なパケット・二重ログインのたびに 1 人ぶん溜まり、0.5 秒ごとにログも出る）
                    if conns.remove(&id).is_some() {
                        if let Some(c) = core.as_mut() {
                            let _ = write_frame(&mut c.w, gate::CLOSED, id, "本体が切った".as_bytes());
                        }
                    }
                    net.disconnect(id);
                }
                Ok((gate::STASH, id, b)) => {
                    if let Some(c) = conns.get_mut(&id) {
                        c.stash = Some(b);
                    }
                }
                Ok((gate::STATUS, _, b)) => {
                    let s = String::from_utf8_lossy(&b);
                    let mut it = s.splitn(2, '\0');
                    if let Some(j) = it.next() {
                        *net.status.write().unwrap() = j.to_string();
                    }
                    if let Some(m) = it.next() {
                        motd = m.to_string();
                    }
                }
                Ok((gate::DETACH, _, _)) => {
                    eprintln!("karo-gate: 本体が入れ替わる。接続はそのまま待つ");
                    core = None;
                    core_gone_at = Some(Instant::now());
                }
                Ok((k, _, _)) => eprintln!("karo-gate: 知らない種類 {k}"),
                Err(e) => {
                    eprintln!("karo-gate: 本体との接続が切れた: {e}");
                    core = None;
                    core_gone_at = Some(Instant::now());
                }
            }
        }
        // 本体が長く戻らなければ切る
        if let Some(t) = core_gone_at {
            if t.elapsed() > Duration::from_secs(120) && !conns.is_empty() {
                eprintln!("karo-gate: 本体が 120 秒戻らないので {} 人を切る", conns.len());
                for id in conns.keys().copied().collect::<Vec<_>>() {
                    net.disconnect(id);
                }
                conns.clear();
            }
        }
        // プレイヤーから
        for ev in net.poll(Duration::from_millis(5)) {
            match ev {
                NetEvent::Connected(id, addr) => {
                    let key = net.client_identity(id).0;
                    let cn = Conn { addr: addr.to_string(), key, stash: None, pending: vec![], pending_bytes: 0, told_queued: 0 };
                    match core.as_mut() {
                        Some(c) => {
                            let body = format!("{}\0{}", cn.addr, cn.key.clone().unwrap_or_default());
                            let _ = write_frame(&mut c.w, gate::CONNECTED, id, body.as_bytes());
                            conns.insert(id, cn);
                        }
                        // 本体がいない間に来た人は入れない
                        None => net.disconnect(id),
                    }
                }
                NetEvent::Packet(id, data) => {
                    let Some(cn) = conns.get_mut(&id) else { continue };
                    match core.as_mut() {
                        Some(c) => {
                            let _ = write_frame(&mut c.w, gate::PACKET, id, &data);
                        }
                        // 本体がいない間に溜める量は 1 人 2000 個・4MB まで（ふつうは 1 秒に数十個・数 KB。
                        // 個数だけだと 1 つ 8MB のまとめで 1 人が 16GB 取れてしまう）
                        None if cn.pending.len() < 2000 && cn.pending_bytes + data.len() <= 4 << 20 => {
                            cn.pending_bytes += data.len();
                            cn.pending.push(data);
                        }
                        None => {}
                    }
                }
                NetEvent::Disconnected(id, why) => {
                    if conns.remove(&id).is_some() {
                        if let Some(c) = core.as_mut() {
                            let _ = write_frame(&mut c.w, gate::CLOSED, id, why.as_bytes());
                        }
                    }
                }
                NetEvent::OtherUdp { local, from, data } => {
                    if let Offline::Reply(r) | Offline::Opened { reply: r, .. } = raknet.handle(&data, from, &motd) {
                        net.send_udp(local, from, &r);
                    }
                }
            }
        }
        // 送り待ちの量を本体へ（本体はこれを見てチャンクを送る速さを決める）。256KB 単位で変わったときだけ。
        if last_queued.elapsed() > Duration::from_millis(250) {
            last_queued = Instant::now();
            if let Some(c) = core.as_mut() {
                for (&id, cn) in conns.iter_mut() {
                    let q = net.queued(id);
                    let r = q >> 18;
                    if r != cn.told_queued {
                        cn.told_queued = r;
                        let _ = write_frame(&mut c.w, gate::QUEUED, id, &(q as u64).to_le_bytes());
                    }
                }
            }
        }
        if let Some(c) = core.as_mut() {
            if c.w.flush().is_err() {
                core = None;
                core_gone_at = Some(Instant::now());
            }
        }
    }
}
}

#[cfg(unix)]
fn main() -> std::io::Result<()> {
    unix_gate::main()
}

/// Windows 版は入口を持たない（本体が NetherNet を直接持つ）
#[cfg(not(unix))]
fn main() {
    eprintln!("karo-gate は Windows では使えない。karo-server を KARO_GATE なしで起動する");
    std::process::exit(1);
}
