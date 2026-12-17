//! karo-gate: プレイヤーとの接続だけを持つ入口。本体（karo-server）を入れ替えても、つながっている人を切らない。
//!
//!   KARO_PORT=19147 KARO_GATE=/run/karo/gate.sock karo-gate
//!   （NetherNet の設定は karo-server と同じ環境変数: KARO_UDP_PORT・KARO_PUBLIC_IP・KARO_ALLOW_ANON）
//!
//!   本体を 2 つ以上: KARO_GATE_SERVERS="lobby=/run/karo/lobby.sock,earth=/run/karo/earth.sock"（最初が入口の行き先）。
//!   本体が Move を送ると、その人を切らずに別の本体へ渡す（ロード画面なしのサーバー移動。src/game/moving.rs）
//!
//!   Java 版も同じ番号で: KARO_GATE_JAVA=127.0.0.1:<本体の KARO_JAVA_PORT>。TCP の最初のバイトが /v1/join でなければ（Java の handshake・
//!   Java 用 RP の HTTP）、本体のその口へ中継する（頭に PROXY protocol v1 の 1 行を付けて本人の IP を渡す）。
//!   Java の人は入口が中身を持たないので、本体の入れ替え（SIGUSR1）では切れる（入り直し）。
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
use karo_server::gate::{Listener, Stream};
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
    /// この人を持っている本体（slots の番号）
    slot: usize,
}

struct Core {
    w: BufWriter<Stream>,
    generation: u64,
}

/// 本体 1 つぶんの受け口（名前・ソケット・つながっている本体）
struct Slot {
    name: String,
    listener: Listener,
    core: Option<Core>,
    gone_at: Option<Instant>,
    /// 本体が知らせてきたアイテム・ブロックの一覧のハッシュ（同じものどうしだけ移れる）
    catalog: u64,
}

/// 待ち受け口の ConnId の枠（口の番号 << SHIFT | 口ごとの番号）。本体へは全体で一意の番号を渡す
const SHIFT: u32 = 28;

/// プレイヤーを受ける口（TCP+UDP の組）の集まり。口ごとに「入ってきた人の最初の行き先の本体」が決まる（entry）。
/// 口を増やしても、移動は口の上の層（入口と本体のやり取り）なので、クライアントから見た接続は 1 本のまま
struct Nets {
    list: Vec<(NetherNetServer, usize)>,
}

impl Nets {
    fn split(id: ConnId) -> (usize, ConnId) {
        ((id >> SHIFT) as usize, id & ((1u64 << SHIFT) - 1))
    }
    fn send(&mut self, id: ConnId, data: &[u8]) {
        let (n, l) = Self::split(id);
        if let Some((s, _)) = self.list.get_mut(n) {
            s.send(l, data);
        }
    }
    fn disconnect(&mut self, id: ConnId) {
        let (n, l) = Self::split(id);
        if let Some((s, _)) = self.list.get_mut(n) {
            s.disconnect(l);
        }
    }
    fn client_identity(&self, id: ConnId) -> (Option<String>, Option<String>) {
        let (n, l) = Self::split(id);
        self.list.get(n).map(|(s, _)| s.client_identity(l)).unwrap_or((None, None))
    }
    fn queued(&self, id: ConnId) -> usize {
        let (n, l) = Self::split(id);
        self.list.get(n).map(|(s, _)| s.queued(l)).unwrap_or(0)
    }
    /// 全部の口から集める（口の番号つき・ConnId は全体の番号に直す）
    fn poll(&mut self, total_wait: Duration) -> Vec<(usize, NetEvent)> {
        let each = (total_wait / self.list.len().max(1) as u32).max(Duration::from_micros(500));
        let mut out = vec![];
        for (n, (s, _)) in self.list.iter_mut().enumerate() {
            let g = |l: ConnId| ((n as u64) << SHIFT) | l;
            for ev in s.poll(each) {
                out.push((
                    n,
                    match ev {
                        NetEvent::Connected(id, a) => NetEvent::Connected(g(id), a),
                        NetEvent::Packet(id, d) => NetEvent::Packet(g(id), d),
                        NetEvent::Disconnected(id, w) => NetEvent::Disconnected(g(id), w),
                        o => o,
                    },
                ));
            }
        }
        out
    }
}

/// 本体の一覧を、動いている本体みんなへ知らせる
fn tell_cores(slots: &mut [Slot]) {
    let list: Vec<gate::CoreInfo> = slots.iter().map(|s| gate::CoreInfo { name: s.name.clone(), catalog: s.catalog, up: s.core.is_some(), me: false }).collect();
    for (i, s) in slots.iter_mut().enumerate() {
        if let Some(c) = s.core.as_mut() {
            let mut l = list.clone();
            l[i].me = true;
            let _ = write_frame(&mut c.w, gate::CORES, 0, &gate::cores_body(&l));
        }
    }
}

/// この人を本体へ渡す（引き継ぎ → 溜めていたもの）
fn hand_over(c: &mut Core, id: ConnId, cn: &mut Conn) {
    if let Some(st) = &cn.stash {
        let _ = write_frame(&mut c.w, gate::RESUME, id, st);
    }
    cn.pending_bytes = 0;
    cn.told_queued = 0;
    for p in cn.pending.drain(..) {
        let _ = write_frame(&mut c.w, gate::PACKET, id, &p);
    }
}

/// Java の接続を本体の口へ中継する（両方向をそのまま写す）
fn java_relay(c: std::net::TcpStream, to: std::net::SocketAddr) {
    let Ok(mut b) = std::net::TcpStream::connect_timeout(&to, std::time::Duration::from_secs(3)) else {
        return;
    };
    let _ = c.set_read_timeout(None);
    let _ = c.set_nodelay(true);
    let _ = b.set_nodelay(true);
    let (Ok(peer), Ok(local)) = (c.peer_addr(), c.local_addr()) else { return };
    let (pi, li) = (peer.ip().to_canonical(), local.ip().to_canonical());
    let fam = if pi.is_ipv4() && li.is_ipv4() { "TCP4" } else { "TCP6" };
    let li = if fam == "TCP6" && li.is_ipv4() { local.ip() } else { li };
    let pi = if fam == "TCP6" && pi.is_ipv4() { peer.ip() } else { pi };
    if b.write_all(format!("PROXY {fam} {pi} {li} {} {}\r\n", peer.port(), local.port()).as_bytes()).is_err() {
        return;
    }
    let (Ok(mut c2), Ok(mut b2)) = (c.try_clone(), b.try_clone()) else { return };
    let up = std::thread::spawn(move || {
        let mut c = c;
        let _ = std::io::copy(&mut c, &mut b);
        let _ = b.shutdown(std::net::Shutdown::Write);
    });
    let _ = std::io::copy(&mut b2, &mut c2);
    let _ = c2.shutdown(std::net::Shutdown::Both);
    let _ = up.join();
}

/// SIGUSR2: サーバーの身元の鍵を keys/server_identity_key.pem へ保存する（BDS の serveridentity save と同じ。入口はコンソールを持たないので合図で）。
/// 入口は受け口ごとに NetherNet を持つが、保存したあとの起動では全部の受け口が同じ鍵ファイルを読む
static SAVE_IDENTITY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
extern "C" fn on_usr2(_: libc::c_int) {
    SAVE_IDENTITY.store(true, std::sync::atomic::Ordering::Relaxed);
}

pub fn main() -> std::io::Result<()> {
    unsafe {
        libc::signal(libc::SIGUSR2, on_usr2 as *const () as libc::sighandler_t);
    }
    let port: u16 = std::env::var("KARO_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(39140);
    // 本体のソケット: KARO_GATE_SERVERS="名前=パス,名前=パス"（最初が、新しく入った人の行き先）。無ければ KARO_GATE の 1 つ
    let servers: Vec<(String, String)> = match std::env::var("KARO_GATE_SERVERS") {
        Ok(v) if !v.trim().is_empty() => v.split(',').filter_map(|e| e.trim().split_once('=').map(|(n, p)| (n.trim().to_string(), p.trim().to_string()))).collect(),
        _ => vec![("main".to_string(), std::env::var("KARO_GATE").unwrap_or_else(|_| "gate.sock".into()))],
    };
    if servers.is_empty() {
        return Err(std::io::Error::other("KARO_GATE_SERVERS が読めない（名前=ソケット,名前=ソケット）"));
    }
    // 受け口: KARO_GATE_PORTS="本体の名前=TCP[/UDP[/外のUDP]],…"（その口から入った人の最初の行き先がその本体）。
    // 無ければ KARO_PORT の 1 つ（行き先は最初の本体）
    let mut ports: Vec<(usize, u16, Option<u16>, Option<u16>)> = vec![];
    match std::env::var("KARO_GATE_PORTS") {
        Ok(v) if !v.trim().is_empty() => {
            for e in v.split(',').filter(|e| !e.trim().is_empty()) {
                let (name, nums) = e.trim().split_once('=').ok_or_else(|| std::io::Error::other("KARO_GATE_PORTS は 名前=TCP[/UDP[/外のUDP]] の形"))?;
                let entry = servers.iter().position(|(n, _)| n == name.trim()).ok_or_else(|| std::io::Error::other(format!("KARO_GATE_PORTS の本体がない: {name}")))?;
                let mut it = nums.split('/').map(|x| x.trim().parse::<u16>().ok());
                let tcp = it.next().flatten().ok_or_else(|| std::io::Error::other("KARO_GATE_PORTS の TCP の番号が読めない"))?;
                ports.push((entry, tcp, it.next().flatten(), it.next().flatten()));
            }
        }
        _ => ports.push((
            0,
            port,
            std::env::var("KARO_UDP_PORT").ok().and_then(|p| p.parse().ok()),
            std::env::var("KARO_PUBLIC_UDP_PORT").ok().and_then(|p| p.parse().ok()),
        )),
    }
    let mut nets = Nets { list: vec![] };
    for (entry, tcp, udp, public_udp) in &ports {
        let net = NetherNetServer::bind(Config {
            port: *tcp,
            ips: vec![],
            allow_anonymous: std::env::var("KARO_ALLOW_ANON").is_ok(),
            udp_port: *udp,
            public_ip: std::env::var("KARO_PUBLIC_IP").ok().and_then(|p| p.parse().ok()),
            // 外の番号が中と違うとき（BDS の server-udp-ports=IP:外:中 の「外」）
            public_udp_port: *public_udp,
        })?;
        nets.list.push((net, *entry));
    }
    // Java 版を同じ番号で（本体の Java の口へ中継）
    if let Some(to) = std::env::var("KARO_GATE_JAVA").ok().and_then(|v| v.trim().parse::<std::net::SocketAddr>().ok()) {
        karo_server::nethernet::http::set_foreign(Box::new(move |c| {
            let _ = std::thread::Builder::new().name("gate-java".into()).spawn(move || java_relay(c, to));
        }));
        eprintln!("karo-gate: Java 版も TCP {port} で受け、本体 {to} へ中継する");
    }
    let mut slots: Vec<Slot> = vec![];
    for (name, sock) in &servers {
        let listener = Listener::bind(sock)?;
        listener.set_nonblocking(true)?;
        slots.push(Slot { name: name.clone(), listener, core: None, gone_at: Some(Instant::now()), catalog: 0 });
    }
    let names: Vec<String> = servers.iter().map(|(n, p)| format!("{n}={p}")).collect();
    eprintln!("karo-gate: 受け口 {} 個で待ち受け、本体は {} へ {:?}", nets.list.len(), names.join(", "), nets.list.iter().flat_map(|(n, _)| n.local_addrs()).collect::<Vec<_>>());

    let guid: i64 = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos() as i64;
    let raknet = OfflineHandler { server_guid: guid, max_mtu: 1400 };
    let mut motds: Vec<String> = ports.iter().map(|(_, tcp, udp, _)| format!("MCPE;KaroServer;0;0;0;100;{guid};karo-server;Survival;1;{tcp};{};0;0;", udp.unwrap_or(*tcp))).collect();

    let mut conns: HashMap<ConnId, Conn> = HashMap::new();
    let mut generation = 0u64;
    let (tx, rx) = mpsc::channel::<(u64, std::io::Result<(u8, u64, Vec<u8>)>)>();
    let mut last_queued = Instant::now();

    loop {
        if SAVE_IDENTITY.swap(false, std::sync::atomic::Ordering::Relaxed) {
            let root = std::path::PathBuf::from(std::env::var("KARO_ROOT").unwrap_or_else(|_| ".".into()));
            let (ok, msg) = karo_server::nethernet::identity::command(&root, "save");
            eprintln!("karo-gate: serveridentity save: {} {}", if ok { "成功" } else { "失敗" }, msg);
        }
        // 本体がつないできた
        for i in 0..slots.len() {
            match slots[i].listener.accept() {
                Ok(s) => {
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
                    // この本体の人を新しい本体へ: 引き継ぎがあれば続きから、無ければ（ログインの途中）切る
                    let mut cut = vec![];
                    let mut n = 0;
                    for (&id, cn) in conns.iter_mut().filter(|(_, cn)| cn.slot == i) {
                        if cn.stash.is_some() {
                            hand_over(&mut c, id, cn);
                            n += 1;
                        } else {
                            cut.push(id);
                        }
                    }
                    for id in cut {
                        conns.remove(&id);
                        nets.disconnect(id);
                    }
                    let _ = c.w.flush();
                    // 「本体がつないだ」は tools/deploy-test.sh などが待っている文言
                    if slots.len() == 1 {
                        eprintln!("karo-gate: 本体がつないだ（{n} 人を引き継ぐ）");
                    } else {
                        eprintln!("karo-gate: 本体がつないだ（{}・{n} 人を引き継ぐ）", slots[i].name);
                    }
                    slots[i].core = Some(c);
                    slots[i].gone_at = None;
                    tell_cores(&mut slots);
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) => eprintln!("karo-gate: accept: {e}"),
            }
        }
        // 本体から
        while let Ok((g, f)) = rx.try_recv() {
            let Some(i) = slots.iter().position(|s| s.core.as_ref().map(|c| c.generation) == Some(g)) else { continue };
            // その人を今持っている本体からのものだけ通す（移したあとに届いた前の本体のものは捨てる）
            let owns = |conns: &HashMap<ConnId, Conn>, id: ConnId| conns.get(&id).is_some_and(|c| c.slot == i);
            match f {
                Ok((gate::SEND, id, b)) => {
                    if owns(&conns, id) {
                        nets.send(id, &b);
                    }
                }
                Ok((gate::DISCONNECT, id, _)) => {
                    if !owns(&conns, id) {
                        continue;
                    }
                    // 本体が切った人: 切れたことをすぐ本体へ返す（返さないと、本体の側でその人が「閉じた」まま
                    // 残り続ける。キック・不正なパケット・二重ログインのたびに 1 人ぶん溜まり、0.5 秒ごとにログも出る）
                    if conns.remove(&id).is_some() {
                        if let Some(c) = slots[i].core.as_mut() {
                            let _ = write_frame(&mut c.w, gate::CLOSED, id, "本体が切った".as_bytes());
                        }
                    }
                    nets.disconnect(id);
                }
                Ok((gate::STASH, id, b)) => {
                    if let Some(c) = conns.get_mut(&id).filter(|c| c.slot == i) {
                        c.stash = Some(b);
                    }
                }
                Ok((gate::STATUS, _, b)) => {
                    // 外へ見せる状態（人数・MOTD）は、その本体が行き先の口のもの
                    let s = String::from_utf8_lossy(&b);
                    let mut it = s.splitn(2, '\0');
                    let (j, m) = (it.next().map(|x| x.to_string()), it.next().map(|x| x.to_string()));
                    for (n, (net, entry)) in nets.list.iter().enumerate() {
                        if *entry != i {
                            continue;
                        }
                        if let Some(j) = &j {
                            *net.status.write().unwrap() = j.clone();
                        }
                        if let Some(m) = &m {
                            motds[n] = m.clone();
                        }
                    }
                }
                Ok((gate::INFO, _, b)) => {
                    if let Some(v) = b.get(..8) {
                        slots[i].catalog = u64::from_le_bytes(v.try_into().unwrap());
                        tell_cores(&mut slots);
                    }
                }
                Ok((gate::MOVE, id, b)) => {
                    if !owns(&conns, id) {
                        continue;
                    }
                    let Some((target, stash, last)) = gate::parse_move(&b) else {
                        eprintln!("karo-gate: Move が読めない（conn={id}）");
                        continue;
                    };
                    // 前のワールドの物を消す最後のバッチを送ってから渡す
                    if !last.is_empty() {
                        nets.send(id, last);
                    }
                    // 行き先を知らなければ元の本体へ返す。行き先が今いなければ、戻るまで溜めて待つ（入れ替えのときと同じ）
                    let j = slots.iter().position(|s| s.name == target).unwrap_or(i);
                    let cn = conns.get_mut(&id).unwrap();
                    cn.stash = Some(stash.to_vec());
                    cn.slot = j;
                    eprintln!("karo-gate: conn={id} を {} → {} へ渡す", slots[i].name, slots[j].name);
                    if let Some(c) = slots[j].core.as_mut() {
                        hand_over(c, id, cn);
                    }
                }
                Ok((gate::DETACH, _, _)) => {
                    eprintln!("karo-gate: 本体が入れ替わる（{}）。接続はそのまま待つ", slots[i].name);
                    slots[i].core = None;
                    slots[i].gone_at = Some(Instant::now());
                    tell_cores(&mut slots);
                }
                Ok((k, _, _)) => eprintln!("karo-gate: 知らない種類 {k}"),
                Err(e) => {
                    eprintln!("karo-gate: 本体との接続が切れた（{}）: {e}", slots[i].name);
                    slots[i].core = None;
                    slots[i].gone_at = Some(Instant::now());
                    tell_cores(&mut slots);
                }
            }
        }
        // 本体が長く戻らなければ、その本体の人を切る
        for (i, sl) in slots.iter().enumerate() {
            let Some(t) = sl.gone_at else { continue };
            if t.elapsed() > Duration::from_secs(120) {
                let ids: Vec<ConnId> = conns.iter().filter(|(_, c)| c.slot == i).map(|(id, _)| *id).collect();
                if !ids.is_empty() {
                    eprintln!("karo-gate: 本体（{}）が 120 秒戻らないので {} 人を切る", sl.name, ids.len());
                    for id in ids {
                        nets.disconnect(id);
                        conns.remove(&id);
                    }
                }
            }
        }
        // プレイヤーから
        for (ni, ev) in nets.poll(Duration::from_millis(5)) {
            match ev {
                NetEvent::Connected(id, addr) => {
                    let key = nets.client_identity(id).0;
                    // この口から入った人の最初の行き先
                    let entry = nets.list[ni].1;
                    let cn = Conn { addr: addr.to_string(), key, stash: None, pending: vec![], pending_bytes: 0, told_queued: 0, slot: entry };
                    match slots[entry].core.as_mut() {
                        Some(c) => {
                            let body = format!("{}\0{}", cn.addr, cn.key.clone().unwrap_or_default());
                            let _ = write_frame(&mut c.w, gate::CONNECTED, id, body.as_bytes());
                            conns.insert(id, cn);
                        }
                        // 本体がいない間に来た人は入れない
                        None => nets.disconnect(id),
                    }
                }
                NetEvent::Packet(id, data) => {
                    let Some(cn) = conns.get_mut(&id) else { continue };
                    match slots[cn.slot].core.as_mut() {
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
                    if let Some(cn) = conns.remove(&id) {
                        if let Some(c) = slots[cn.slot].core.as_mut() {
                            let _ = write_frame(&mut c.w, gate::CLOSED, id, why.as_bytes());
                        }
                    }
                }
                NetEvent::OtherUdp { local, from, data } => {
                    if let Offline::Reply(r) | Offline::Opened { reply: r, .. } = raknet.handle(&data, from, &motds[ni]) {
                        nets.list[ni].0.send_udp(local, from, &r);
                    }
                }
            }
        }
        // 送り待ちの量を本体へ（本体はこれを見てチャンクを送る速さを決める）。256KB 単位で変わったときだけ。
        if last_queued.elapsed() > Duration::from_millis(250) {
            last_queued = Instant::now();
            for (&id, cn) in conns.iter_mut() {
                let Some(c) = slots[cn.slot].core.as_mut() else { continue };
                let q = nets.queued(id);
                let r = q >> 18;
                if r != cn.told_queued {
                    cn.told_queued = r;
                    let _ = write_frame(&mut c.w, gate::QUEUED, id, &(q as u64).to_le_bytes());
                }
            }
        }
        let mut lost = false;
        for sl in slots.iter_mut() {
            if let Some(c) = sl.core.as_mut() {
                if c.w.flush().is_err() {
                    sl.core = None;
                    sl.gone_at = Some(Instant::now());
                    lost = true;
                }
            }
        }
        if lost {
            tell_cores(&mut slots);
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
