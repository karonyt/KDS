//! N.* の 通信（@minecraft/server-net）。http は src/script/net.rs、WebSocket はこのファイルの ws。登録は host/mod.rs の PARTS。
//!
//! **宛先は KARO_SCRIPT_NET_ALLOW にあるものだけ**（運営の決まり。本番の Core などへはまだ接続しない）。
//! ほかは失敗（UriNotAllowedError）を返し「止めた: 宛先」を記録する。つなぎに行くことはしない。
//! 試験用: KARO_SCRIPT_WS_TO=<ws://host:port> で、すべての WebSocket の宛先の「scheme://host:port」をこれに置き換える（置き換えた後の宛先で許しを見る）。

use super::*;

pub(super) fn register<'js>(ctx: &Ctx<'js>, o: &Object<'js>, p: &Pk) -> Result<()> {
    #[allow(unused_variables)]
    let (pi, uuid, pack_name) = (p.pi, p.uuid.clone(), p.name.clone());
    o.set(
        "http",
        Function::new(ctx.clone(), move |method: String, url: String, headers: String, body: String, timeout: f64| -> f64 {
            // [[名前, 値], ...]。値が {"secret": 名前} なら secrets の中身をここで入れる（JS には見せない）
            let raw: Vec<(String, serde_json::Value)> = serde_json::from_str(&headers).unwrap_or_default();
            let hs: Vec<(String, String)> = raw
                .into_iter()
                .map(|(k, v)| {
                    let v = match &v {
                        serde_json::Value::String(s) => s.clone(),
                        serde_json::Value::Object(o) => o.get("secret").and_then(|n| n.as_str()).and_then(|n| super::admin::secret_value(pi, n)).unwrap_or_default(),
                        v => v.to_string(),
                    };
                    (k, v)
                })
                .collect();
            st(|s| s.http.request(crate::script::net::Req { pack: pi, id: 0, method, url, headers: hs, body, timeout }) as f64).unwrap_or(0.0)
        })?,
    )?;
    // WebSocket: つなぐ（番号を返す。止めたときは -1、数の上限は -2）。結果は ws_poll の "open"/"fail"
    o.set("ws_connect", Function::new(ctx.clone(), move |url: String| -> f64 { ws::connect(pi, &url) as f64 })?)?;
    // 送る（0 ok・1 つながっていない・2 大きすぎる）
    o.set("ws_send", Function::new(ctx.clone(), |id: f64, text: String| -> f64 { ws::send(id as u32, text) as f64 })?)?;
    // 閉じる（0 ok・1 つながっていない）
    o.set("ws_close", Function::new(ctx.clone(), |id: f64| -> f64 { ws::close(id as u32) as f64 })?)?;
    // このパックに届いた出来事（JSON の配列: [番号, 種類, 中身]。種類は open・msg・close・fail）
    o.set("ws_poll", Function::new(ctx.clone(), move || -> String { ws::poll(pi) })?)?;
    Ok(())
}

pub(crate) mod ws {
    use std::collections::HashMap;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpStream, ToSocketAddrs};
    use std::sync::mpsc;
    use std::sync::Mutex;
    use std::time::Duration;

    /// 同時につなげる数（BDS の WebSocketLimitExceededError）。KARO_SCRIPT_WS_MAX で変えられる
    fn max_conns() -> usize {
        std::env::var("KARO_SCRIPT_WS_MAX").ok().and_then(|v| v.parse().ok()).unwrap_or(16)
    }
    /// 受ける 1 通の上限
    const MAX_IN: u64 = 16 << 20;
    /// 送る 1 通の上限（BDS の RequestBodyTooLargeError）
    pub const MAX_OUT: usize = 16 << 20;

    enum Out {
        Text(String),
        Close,
    }

    struct Conn {
        pack: usize,
        tx: mpsc::Sender<Out>,
        open: bool,
    }

    #[derive(Default)]
    struct State {
        next: u32,
        conns: HashMap<u32, Conn>,
        /// パック → [番号, 種類, 中身]
        events: HashMap<usize, Vec<(u32, &'static str, String)>>,
    }

    static S: Mutex<Option<State>> = Mutex::new(None);

    fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
        let mut g = S.lock().unwrap();
        f(g.get_or_insert_with(Default::default))
    }

    fn push(pack: usize, id: u32, kind: &'static str, data: String) {
        with(|s| {
            if kind == "close" || kind == "fail" {
                if let Some(c) = s.conns.get_mut(&id) {
                    c.open = false;
                }
                s.conns.remove(&id);
            }
            if kind == "open" {
                if let Some(c) = s.conns.get_mut(&id) {
                    c.open = true;
                }
            }
            s.events.entry(pack).or_default().push((id, kind, data));
        });
    }

    /// 宛先を置き換える（KARO_SCRIPT_WS_TO）
    pub fn rewrite(url: &str) -> String {
        match std::env::var("KARO_SCRIPT_WS_TO") {
            Ok(to) if !to.is_empty() => crate::script::net::rewrite(url, Some(&to)),
            _ => url.to_string(),
        }
    }

    pub fn connect(pack: usize, url: &str) -> i64 {
        let url = rewrite(url);
        let hp = crate::script::net::host_port(&url);
        if !crate::script::net::allowed(&crate::script::net::allow_list(), &hp) {
            crate::script::net::note_blocked("ws", &hp, &format!("connect {}", url.split('?').next().unwrap_or("")));
            return -1;
        }
        let (id, rx) = {
            let (tx, rx) = mpsc::channel::<Out>();
            let r = with(|s| {
                if s.conns.len() >= max_conns() {
                    return None;
                }
                s.next = s.next.wrapping_add(1).max(1);
                let id = s.next;
                s.conns.insert(id, Conn { pack, tx, open: false });
                Some(id)
            });
            match r {
                Some(id) => (id, rx),
                None => return -2,
            }
        };
        let url2 = url.clone();
        std::thread::Builder::new()
            .name("script-ws".into())
            .spawn(move || run(pack, id, &url2, rx))
            .ok();
        id as i64
    }

    pub fn send(id: u32, text: String) -> i32 {
        if text.len() > MAX_OUT {
            return 2;
        }
        with(|s| match s.conns.get(&id) {
            Some(c) if c.open => {
                if c.tx.send(Out::Text(text)).is_ok() {
                    0
                } else {
                    1
                }
            }
            _ => 1,
        })
    }

    /// 自分から閉じる。BDS はその場で isOpen=false にし、close（reason 1）を出す
    pub fn close(id: u32) -> i32 {
        let c = with(|s| s.conns.remove(&id));
        match c {
            Some(c) if c.open => {
                let _ = c.tx.send(Out::Close);
                with(|s| s.events.entry(c.pack).or_default().push((id, "close", "1".into())));
                0
            }
            Some(c) => {
                // つなぎかけ: 止める（open が来ても捨てる）
                let _ = c.tx.send(Out::Close);
                0
            }
            None => 1,
        }
    }

    pub fn poll(pack: usize) -> String {
        let ev = with(|s| s.events.remove(&pack)).unwrap_or_default();
        if ev.is_empty() {
            return String::new();
        }
        serde_json::to_string(&ev.iter().map(|(i, k, d)| serde_json::json!([i, k, d])).collect::<Vec<_>>()).unwrap_or_default()
    }

    fn alive(id: u32) -> bool {
        with(|s| s.conns.contains_key(&id))
    }

    fn os_err(e: &std::io::Error) -> String {
        let c = e.raw_os_error().unwrap_or(-1);
        format!("{c}\t{c:#x}")
    }

    /// つなぐ・読む（このスレッド）・書く（別スレッド）
    fn run(pack: usize, id: u32, url: &str, rx: mpsc::Receiver<Out>) {
        let fail = |m: String| push(pack, id, "fail", m);
        let Some(rest) = url.strip_prefix("ws://") else {
            // wss は TLS がまだ（読み込む crate を増やしていない）
            eprintln!("script-ws: {} はまだつなげない（ws:// だけ）", url.split('?').next().unwrap_or(""));
            return fail("-1\twss はまだ".into());
        };
        let (auth, path) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, "/"),
        };
        let hp = crate::script::net::host_port(url);
        let addr = match hp.to_socket_addrs().ok().and_then(|mut a| a.next()) {
            Some(a) => a,
            None => return fail("-1\tname".into()),
        };
        let mut sock = match TcpStream::connect_timeout(&addr, Duration::from_secs(5)) {
            Ok(s) => s,
            Err(e) => return fail(os_err(&e)),
        };
        let _ = sock.set_nodelay(true);
        let mut key = [0u8; 16];
        let _ = getrandom::fill(&mut key);
        use base64::Engine;
        let key = base64::engine::general_purpose::STANDARD.encode(key);
        let req = format!("GET {path} HTTP/1.1\r\nHost: {auth}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\nUser-Agent: karo-server\r\n\r\n");
        let _ = sock.set_read_timeout(Some(Duration::from_secs(10)));
        if let Err(e) = sock.write_all(req.as_bytes()) {
            return fail(os_err(&e));
        }
        let mut rd = BufReader::new(match sock.try_clone() {
            Ok(s) => s,
            Err(e) => return fail(os_err(&e)),
        });
        let mut status = String::new();
        if rd.read_line(&mut status).is_err() || !status.split_whitespace().nth(1).is_some_and(|c| c == "101") {
            eprintln!("script-ws: {} が WebSocket に切り替えない: {}", url.split('?').next().unwrap_or(""), status.trim());
            return fail("21\t0x15".into());
        }
        loop {
            let mut l = String::new();
            match rd.read_line(&mut l) {
                Ok(0) | Err(_) => return fail("104\t0x68".into()),
                Ok(_) if l == "\r\n" || l == "\n" => break,
                Ok(_) => {}
            }
        }
        if !alive(id) {
            // つなぐ間に close() された
            let _ = sock.write_all(&frame(8, &1000u16.to_be_bytes()));
            return;
        }
        let _ = sock.set_read_timeout(None);
        push(pack, id, "open", String::new());
        // 書く
        let mut w = match sock.try_clone() {
            Ok(s) => s,
            Err(e) => return push(pack, id, "close", format!("0\t{}", os_err(&e))),
        };
        let _ = w.set_write_timeout(Some(Duration::from_secs(10)));
        let wsock = sock.try_clone().ok();
        std::thread::Builder::new()
            .name("script-ws-w".into())
            .spawn(move || {
                for m in rx {
                    match m {
                        Out::Text(t) => {
                            if w.write_all(&frame(1, t.as_bytes())).is_err() {
                                break;
                            }
                        }
                        Out::Close => {
                            let _ = w.write_all(&frame(8, &1000u16.to_be_bytes()));
                            if let Some(s) = &wsock {
                                let _ = s.shutdown(std::net::Shutdown::Both);
                            }
                            break;
                        }
                    }
                }
            })
            .ok();
        // 読む
        let mut text: Vec<u8> = vec![];
        loop {
            let mut h = [0u8; 2];
            if rd.read_exact(&mut h).is_err() {
                break;
            }
            let fin = h[0] & 0x80 != 0;
            let op = h[0] & 0x0f;
            let masked = h[1] & 0x80 != 0;
            let mut n = (h[1] & 0x7f) as u64;
            if n == 126 {
                let mut b = [0u8; 2];
                if rd.read_exact(&mut b).is_err() {
                    break;
                }
                n = u16::from_be_bytes(b) as u64;
            } else if n == 127 {
                let mut b = [0u8; 8];
                if rd.read_exact(&mut b).is_err() {
                    break;
                }
                n = u64::from_be_bytes(b);
            }
            if n > MAX_IN || text.len() as u64 + n > MAX_IN {
                eprintln!("script-ws: 受けたものが大きすぎるので切る（{n} バイト）");
                break;
            }
            let mut mask = [0u8; 4];
            if masked && rd.read_exact(&mut mask).is_err() {
                break;
            }
            let mut data = vec![0u8; n as usize];
            if rd.read_exact(&mut data).is_err() {
                break;
            }
            if masked {
                for (i, b) in data.iter_mut().enumerate() {
                    *b ^= mask[i % 4];
                }
            }
            match op {
                0 | 1 | 2 => {
                    text.extend_from_slice(&data);
                    if fin {
                        let t = String::from_utf8_lossy(&std::mem::take(&mut text)).into_owned();
                        if !alive(id) {
                            return;
                        }
                        push(pack, id, "msg", t);
                    }
                }
                8 => {
                    // 相手が閉じた: 返して終わる
                    let _ = with(|s| s.conns.get(&id).map(|c| c.tx.send(Out::Close)));
                    break;
                }
                9 => {
                    // ping → pong（書くスレッドを通さずに。小さいので同じソケットへ）
                    let _ = sock.write_all(&frame(10, &data));
                }
                _ => {}
            }
        }
        if alive(id) {
            // 相手から閉じた・切れた（BDS は reason 0）
            push(pack, id, "close", "0".into());
        }
    }

    /// クライアントから送る枠（マスクあり）
    fn frame(op: u8, data: &[u8]) -> Vec<u8> {
        let mut f = vec![0x80 | op];
        let n = data.len();
        if n < 126 {
            f.push(0x80 | n as u8);
        } else if n < 65536 {
            f.push(0x80 | 126);
            f.extend_from_slice(&(n as u16).to_be_bytes());
        } else {
            f.push(0x80 | 127);
            f.extend_from_slice(&(n as u64).to_be_bytes());
        }
        let mut m = [0u8; 4];
        let _ = getrandom::fill(&mut m);
        f.extend_from_slice(&m);
        f.extend(data.iter().enumerate().map(|(i, b)| b ^ m[i % 4]));
        f
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn blocked_without_allow() {
            // 許しの一覧に無い宛先は、つなぎに行かず -1（cargo test では KARO_SCRIPT_NET_ALLOW を置かない）
            if std::env::var_os("KARO_SCRIPT_NET_ALLOW").is_none() {
                assert_eq!(super::connect(0, "ws://127.0.0.1:1/x"), -1);
                assert_eq!(super::connect(0, "ws://core.invalid:28901/x"), -1);
            }
        }
        #[test]
        fn frame_small() {
            let f = super::frame(1, b"hi");
            assert_eq!(f[0], 0x81);
            assert_eq!(f[1], 0x82);
            assert_eq!(f.len(), 2 + 4 + 2);
        }
    }
}
