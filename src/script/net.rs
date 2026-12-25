//! @minecraft/server-net の http を本物の HTTP で出す（別スレッド 2 本・ureq）。返事は tick で Promise に返す。
//! **既定ではどこにも出さない**（運営の決まり。本番の Core などへはまだ接続しない）。
//! KARO_SCRIPT_NET_ALLOW=<host:port,host:port,...> に書いた宛先だけ通す（* なら全部通す。12/12 かろん「全部許可する設定を」）。ほかは失敗（UriNotAllowedError）を返し「止めた: 宛先」を記録する。
//! 返事の status が負のときは失敗（JS の 81-net.js が例外にする）: -1 止めた（body は宛先）・-2 届かない（body は「番号\t文」。BDS の InternalHttpRequestError）。
//! 試験用: KARO_SCRIPT_HTTP_TO=<http://host:port> で、すべての宛先の「scheme://host:port」をこれに置き換える（置き換えた後の宛先で許しを見る）。
//!         KARO_SCRIPT_HTTP=off で、どこにも出さず status 0 を返す。

use std::collections::HashMap;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub struct Req {
    pub pack: usize,
    pub id: u32,
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
    pub timeout: f64,
}

pub struct Done {
    pub pack: usize,
    pub id: u32,
    pub status: i32,
    pub body: String,
    /// [[名前, 値], ...] の JSON
    pub headers: String,
}

/// 止めた（KARO_SCRIPT_NET_ALLOW に無い）
pub const BLOCKED: i32 = -1;
/// 届かない・時間切れ（BDS の InternalHttpRequestError）
pub const FAILED: i32 = -2;

/// "Get http://host:port/path?q" → "Get http://host:port/…"（道と問いを隠す）
fn redact(what: &str) -> String {
    let mut out = String::new();
    for (i, w) in what.split(' ').enumerate() {
        if i > 0 {
            out.push(' ');
        }
        match w.find("://") {
            Some(k) => {
                let rest = &w[k + 3..];
                let host_end = rest.find(['/', '?']).unwrap_or(rest.len());
                out.push_str(&w[..k + 3 + host_end]);
                if host_end < rest.len() {
                    out.push_str("/…");
                }
            }
            None => out.push_str(w),
        }
    }
    out
}

/// 止めた宛先を記録する（同じ宛先は 2 回目から書かない）。http と WebSocket で共通
pub fn note_blocked(kind: &str, hp: &str, what: &str) {
    static SEEN: Mutex<Option<std::collections::HashSet<String>>> = Mutex::new(None);
    let mut g = SEEN.lock().unwrap();
    if g.get_or_insert_with(Default::default).insert(format!("{kind} {hp}")) {
        // 道（パス）・問い（?…）は書かない: Discord の webhook など、道にトークンが入っているものがある（12/7 記録に出た）
        let what = redact(what);
        eprintln!("script-{kind}: 止めた: {hp}（{what}。KARO_SCRIPT_NET_ALLOW に無い。同じ宛先は 2 回目から書かない）");
    }
}

pub struct Http {
    tx: Option<mpsc::Sender<Req>>,
    rx: mpsc::Receiver<Done>,
    done_tx: mpsc::Sender<Done>,
    next: u32,
}

/// 宛先を置き換える（KARO_SCRIPT_HTTP_TO）
pub fn rewrite(url: &str, to: Option<&str>) -> String {
    let Some(to) = to else { return url.to_string() };
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let path = rest.find('/').map(|i| &rest[i..]).unwrap_or("/");
    format!("{}{}", to.trim_end_matches('/'), path)
}

/// URL の「host:port」（port が無ければ http=80・https=443）
pub fn host_port(url: &str) -> String {
    let (scheme, rest) = url.split_once("://").unwrap_or(("http", url));
    let auth = rest.split(['/', '?', '#']).next().unwrap_or("");
    let auth = auth.rsplit_once('@').map(|(_, a)| a).unwrap_or(auth).to_ascii_lowercase();
    let has_port = if auth.starts_with('[') { auth.contains("]:") } else { auth.contains(':') };
    if has_port {
        auth
    } else {
        format!("{auth}:{}", if scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("wss") { 443 } else { 80 })
    }
}

/// 宛先を通すか（KARO_SCRIPT_NET_ALLOW に * があれば全部通す）
pub fn allowed(list: &[String], hp: &str) -> bool {
    list.iter().any(|a| a == "*" || a == hp)
}

/// 許す宛先の一覧（KARO_SCRIPT_NET_ALLOW）。空なら何も通さない・* なら全部通す
pub fn allow_list() -> Vec<String> {
    std::env::var("KARO_SCRIPT_NET_ALLOW")
        .unwrap_or_default()
        .split([',', ' '])
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect()
}

impl Http {
    pub fn start() -> Http {
        let (done_tx, rx) = mpsc::channel::<Done>();
        let off = std::env::var("KARO_SCRIPT_HTTP").is_ok_and(|v| v == "off");
        let to = std::env::var("KARO_SCRIPT_HTTP_TO").ok();
        if let Some(t) = &to {
            eprintln!("script: http の宛先をすべて {t} に置き換える（KARO_SCRIPT_HTTP_TO）");
        }
        if off {
            eprintln!("script: http は出さない（KARO_SCRIPT_HTTP=off）");
        }
        let allow = Arc::new(allow_list());
        if allow.is_empty() {
            eprintln!("script: server-net の通信はすべて止める（KARO_SCRIPT_NET_ALLOW が空）");
        } else {
            eprintln!("script: server-net の通信は {} だけ通す（KARO_SCRIPT_NET_ALLOW）", allow.join(", "));
        }
        let (tx, req_rx) = mpsc::channel::<Req>();
        let req_rx = Arc::new(Mutex::new(req_rx));
        for _ in 0..2 {
            let (rx, done) = (req_rx.clone(), done_tx.clone());
            let to = to.clone();
            let allow = allow.clone();
            std::thread::spawn(move || {
                let mut agents: HashMap<u64, ureq::Agent> = HashMap::new();
                loop {
                    let Ok(r) = rx.lock().unwrap().recv() else { return };
                    let url = rewrite(&r.url, to.as_deref());
                    let hp = host_port(&url);
                    if !allowed(&allow, &hp) {
                        note_blocked("http", &hp, &format!("{} {}", r.method, r.url.split('?').next().unwrap_or("")));
                        if done.send(Done { pack: r.pack, id: r.id, status: BLOCKED, body: hp, headers: "[]".into() }).is_err() {
                            return;
                        }
                        continue;
                    }
                    let d = if off { Done { pack: r.pack, id: r.id, status: FAILED, body: "-2147467259\t0x80004005".into(), headers: "[]".into() } } else { run(&mut agents, r, to.as_deref()) };
                    if done.send(d).is_err() {
                        return;
                    }
                }
            });
        }
        Http { tx: Some(tx), rx, done_tx, next: 1 }
    }

    pub fn request(&mut self, mut r: Req) -> u32 {
        let id = self.next;
        self.next = self.next.wrapping_add(1).max(1);
        r.id = id;
        let pack = r.pack;
        if self.tx.as_ref().is_none_or(|t| t.send(r).is_err()) {
            let _ = self.done_tx.send(Done { pack, id, status: FAILED, body: "-2147467259\t0x80004005".into(), headers: "[]".into() });
        }
        id
    }

    pub fn take_done(&mut self) -> Vec<Done> {
        self.rx.try_iter().collect()
    }

    /// 次に頼む番号（wait_since の始まり）
    pub fn mark(&self) -> u32 {
        self.next
    }

    /// 番号 from より後に頼んだ物が全部終わるまで待つ（最大 max）。終わらなかった数を返す。
    /// 止める時だけ使う: system.beforeEvents.shutdown の中で送った物が、本体が終わって途中で消えないように
    /// （12/26: 止めるたびに、アドオンがためていた設置・破壊・死亡のログが届いていなかった）
    pub fn wait_since(&mut self, from: u32, max: Duration) -> u32 {
        let mut left = self.next.saturating_sub(from);
        let end = std::time::Instant::now() + max;
        while left > 0 {
            match self.rx.recv_timeout(end.saturating_duration_since(std::time::Instant::now())) {
                Ok(d) if d.id >= from => left -= 1,
                Ok(_) => {}
                Err(_) => break,
            }
        }
        left
    }
}

fn run(agents: &mut HashMap<u64, ureq::Agent>, r: Req, to: Option<&str>) -> Done {
    let url = rewrite(&r.url, to);
    let secs = r.timeout.clamp(1.0, 600.0);
    let agent = agents.entry(secs as u64).or_insert_with(|| {
        ureq::Agent::new_with_config(ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(Duration::from_secs_f64(secs))).build())
    });
    let method = match r.method.to_ascii_lowercase().as_str() {
        "post" => "POST",
        "put" => "PUT",
        "delete" => "DELETE",
        "head" => "HEAD",
        "patch" => "PATCH",
        _ => "GET",
    };
    let mut b = ureq::http::Request::builder().method(method).uri(&url);
    for (k, v) in &r.headers {
        b = b.header(k.as_str(), v.as_str());
    }
    let res = b.body(r.body.clone()).map_err(|e| e.to_string()).and_then(|req| agent.run(req).map_err(|e| e.to_string()));
    match res {
        Ok(mut resp) => {
            let status = resp.status().as_u16() as i32;
            let hs: Vec<(String, String)> = resp.headers().iter().map(|(k, v)| (k.to_string(), v.to_str().unwrap_or("").to_string())).collect();
            let body = resp.body_mut().with_config().limit(64 << 20).read_to_string().unwrap_or_default();
            if std::env::var_os("KARO_DEBUG").is_some() {
                eprintln!("script-http: {method} {} → {status}（{} バイト）", url.split('?').next().unwrap_or(""), body.len());
            }
            Done { pack: r.pack, id: r.id, status, body, headers: serde_json::to_string(&hs).unwrap_or_else(|_| "[]".into()) }
        }
        Err(e) => {
            eprintln!("script-http: {method} {} に届かない: {e}", url.split('?').next().unwrap_or(""));
            // BDS（libHttpClient）は届かないとき E_FAIL（0x80004005）を返す
            Done { pack: r.pack, id: r.id, status: FAILED, body: "-2147467259\t0x80004005".into(), headers: "[]".into() }
        }
    }
}

#[cfg(test)]
mod tests {
    /// 止める時は、合図のあとに頼んだ物だけを待つ（前から待っている受け取り待ちの要求には付き合わない）
    #[test]
    fn waits_only_for_new_requests() {
        use std::sync::mpsc;
        use std::time::Duration;
        let (done_tx, rx) = mpsc::channel();
        let (tx, _req) = mpsc::channel();
        let mut h = super::Http { tx: Some(tx), rx, done_tx: done_tx.clone(), next: 5 };
        let from = h.mark();
        assert_eq!(h.wait_since(from, Duration::from_secs(5)), 0, "何も頼んでいなければ待たない");
        h.next = 7;
        let done = |id| super::Done { pack: 0, id, status: 200, body: String::new(), headers: "[]".into() };
        std::thread::spawn(move || {
            for id in [3, 6, 5] {
                std::thread::sleep(Duration::from_millis(20));
                let _ = done_tx.send(done(id));
            }
        });
        assert_eq!(h.wait_since(from, Duration::from_secs(5)), 0, "新しい 2 つが終わった");
        h.next = 8;
        assert_eq!(h.wait_since(7, Duration::from_millis(50)), 1, "終わらない物は上限で切り上げる");
    }
    #[test]
    fn rewrite() {
        assert_eq!(super::rewrite("http://10.0.0.1:28901/api/x?a=1", Some("http://127.0.0.1:39329")), "http://127.0.0.1:39329/api/x?a=1");
        assert_eq!(super::rewrite("https://core.example/", Some("http://127.0.0.1:1/")), "http://127.0.0.1:1/");
        assert_eq!(super::rewrite("http://a", Some("http://b:2")), "http://b:2/");
        assert_eq!(super::rewrite("http://a/b", None), "http://a/b");
    }
    #[test]
    fn host_port() {
        assert_eq!(super::host_port("http://127.0.0.1:39325/x?a"), "127.0.0.1:39325");
        assert_eq!(super::host_port("https://Karon.jp/api"), "karon.jp:443");
        assert_eq!(super::host_port("http://u:p@mc-01/x"), "mc-01:80");
        assert_eq!(super::host_port("ws://203.0.113.10:28901"), "203.0.113.10:28901");
    }
}
