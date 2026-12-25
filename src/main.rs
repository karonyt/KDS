// KDS 独自のログを出すか（kds-log。lib.rs と同じ。既定は出さない）
macro_rules! eprintln {
    ($($t:tt)*) => {{
        let __s = ::std::format!($($t)*);
        if karo_server::console::kds_log_line(&__s) {
            ::std::eprintln!("{}", __s);
        }
    }};
}
/// メモリの確保・解放を速くする（glibc の malloc より、細かい確保が多いときに軽い）
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

// mimalloc（v3）の設定。番号は c_src/mimalloc/v3/include/mimalloc.h の mi_option_e の並び
unsafe extern "C" {
    fn mi_option_set(option: i32, value: std::ffi::c_long);
}
const MI_OPTION_ARENA_EAGER_COMMIT: i32 = 4;
const MI_OPTION_PURGE_DELAY: i32 = 15;

/// 解放したメモリをすぐ OS へ返す（12/7 試験サーバーが MemoryMax 1G に張り付いた）。
/// 既定（purge_delay 10ms・arena を先に commit）のままだと、起動時の一時的な確保（アドオン・表の JSON など）を
/// 返さずに持ち続け、同じ設定でも起動後の RSS が 250〜435MB と揺れていた。返すと 214〜239MB で揺れない。
/// 環境変数 MIMALLOC_PURGE_DELAY・MIMALLOC_ARENA_EAGER_COMMIT があればそちらを使う（mimalloc が読む）。
fn mimalloc_return_freed() {
    // SAFETY: mimalloc の設定を変えるだけ（いつ呼んでもよい）
    unsafe {
        if std::env::var_os("MIMALLOC_PURGE_DELAY").is_none() {
            mi_option_set(MI_OPTION_PURGE_DELAY, 0);
        }
        if std::env::var_os("MIMALLOC_ARENA_EAGER_COMMIT").is_none() {
            mi_option_set(MI_OPTION_ARENA_EAGER_COMMIT, 0);
        }
    }
}

use karo_server::game::players::{self, Outbox};
use karo_server::game::session::{Session, Shared, State};
use karo_server::nethernet::server::{Config, ConnId, NetEvent, NetherNetServer};
use karo_server::raknet::offline::{Offline, OfflineHandler};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

static STOP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// SIGUSR1: 本体を入れ替える（入口を通しているときだけ。保存して、ディスク上の新しい本体へ exec する）
static RELOAD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 起動したときの本体の場所（入れ替えの exec で使う）。argv[0] が「bedrock_server」のように / を含まない名前でも
/// （bds_enhancer は PATH ではなく作業フォルダの bedrock_server を起こす）、起動時のフォルダから決めておく。
static EXE: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

fn exe_path() -> std::path::PathBuf {
    let a0 = std::env::args_os().next().unwrap_or_default();
    let p = std::path::PathBuf::from(&a0);
    if a0.to_string_lossy().contains(['/', '\\']) {
        return std::env::current_dir().map(|d| d.join(&p)).unwrap_or(p);
    }
    // / の無い名前: 作業フォルダにあればそれ、無ければ /proc/self/exe（入れ替え前に読んでおく）
    let here = std::env::current_dir().map(|d| d.join(&p)).unwrap_or_else(|_| p.clone());
    if here.is_file() {
        return here;
    }
    #[cfg(unix)]
    return std::fs::read_link("/proc/self/exe").unwrap_or(p);
    #[cfg(not(unix))]
    return std::env::current_exe().unwrap_or(p);
}

#[cfg(unix)]
extern "C" fn on_signal(_: libc::c_int) {
    STOP.store(true, std::sync::atomic::Ordering::SeqCst);
}

#[cfg(unix)]
extern "C" fn on_reload(_: libc::c_int) {
    RELOAD.store(true, std::sync::atomic::Ordering::SeqCst);
}

/// 通信: 直接（NetherNet を自分で持つ）か、入口（karo-gate）を通すか。
enum Net {
    Direct(NetherNetServer),
    Gate { c: karo_server::gate::GateClient, keys: HashMap<ConnId, Option<String>>, path: String, queued: HashMap<ConnId, usize> },
}

enum Ev {
    Net(NetEvent),
    /// 前の本体から引き継ぐ人
    Resume(ConnId, karo_server::gate::Stash),
    /// 本体が入れ替わっている間に届いた包み（true = 中の「閉じた」には前の本体の返事が済んでいる）
    Gap(ConnId, bool, Vec<u8>),
    /// 入口との接続が切れた（つながっていた人は全員いなくなった）
    GateLost,
}

impl Net {
    fn poll(&mut self, wait: Duration) -> Vec<Ev> {
        match self {
            Net::Direct(n) => n.poll(wait).into_iter().map(Ev::Net).collect(),
            Net::Gate { c, keys, queued, .. } => {
                use karo_server::gate as g;
                let mut out = vec![];
                let mut first = c.rx.recv_timeout(wait).ok();
                while let Some((kind, id, body)) = first.take().or_else(|| c.rx.try_recv().ok()) {
                    match kind {
                        g::CONNECTED => {
                            let t = String::from_utf8_lossy(&body).to_string();
                            let mut it = t.splitn(2, '\0');
                            let addr = it.next().unwrap_or("").parse().unwrap_or_else(|_| "0.0.0.0:0".parse().unwrap());
                            let key = it.next().filter(|k| !k.is_empty()).map(String::from);
                            keys.insert(id, key);
                            out.push(Ev::Net(NetEvent::Connected(id, addr)));
                        }
                        g::PACKET => out.push(Ev::Net(NetEvent::Packet(id, body))),
                        g::QUEUED => {
                            let q = body.get(..8).map(|b| u64::from_le_bytes(b.try_into().unwrap()) as usize).unwrap_or(0);
                            queued.insert(id, q);
                        }
                        g::CLOSED => {
                            keys.remove(&id);
                            queued.remove(&id);
                            out.push(Ev::Net(NetEvent::Disconnected(id, String::from_utf8_lossy(&body).to_string())));
                        }
                        g::CORES => karo_server::game::moving::set_cores(g::parse_cores(&body)),
                        g::RESUME => match g::Stash::decode(&body) {
                            Some(st) => out.push(Ev::Resume(id, st)),
                            None => c.send(g::DISCONNECT, id, &[]),
                        },
                        0 => {
                            out.push(Ev::GateLost);
                            break;
                        }
                        k => eprintln!("gate: 知らない種類 {k}"),
                    }
                }
                out
            }
        }
    }
    fn send(&mut self, id: ConnId, b: &[u8]) {
        match self {
            Net::Direct(n) => n.send(id, b),
            Net::Gate { c, .. } => c.send(karo_server::gate::SEND, id, b),
        }
    }
    fn disconnect(&mut self, id: ConnId) {
        match self {
            Net::Direct(n) => n.disconnect(id),
            Net::Gate { c, keys, .. } => {
                keys.remove(&id);
                c.send(karo_server::gate::DISCONNECT, id, &[]);
            }
        }
    }
    /// 送り待ちの量（入口を通すときは入口が持つので 0）
    fn queued(&self, id: ConnId) -> usize {
        match self {
            Net::Direct(n) => n.queued(id),
            Net::Gate { queued, .. } => queued.get(&id).copied().unwrap_or(0),
        }
    }
    fn client_key(&self, id: ConnId) -> Option<String> {
        match self {
            Net::Direct(n) => n.client_identity(id).0,
            Net::Gate { keys, .. } => keys.get(&id).cloned().flatten(),
        }
    }
    fn set_status(&mut self, json: &str, motd: &str) {
        match self {
            Net::Direct(n) => *n.status.write().unwrap() = json.to_string(),
            Net::Gate { c, .. } => c.send(karo_server::gate::STATUS, 0, format!("{json}\0{motd}").as_bytes()),
        }
    }
    fn flush(&mut self) {
        if let Net::Gate { c, .. } = self {
            c.flush();
        }
    }
    /// この人を切らずに別の本体へ渡す（ロード画面なしのサーバー移動: src/game/moving.rs）
    fn move_to(&mut self, id: ConnId, target: &str, stash: &[u8], last: &[u8]) {
        if let Net::Gate { c, keys, queued, .. } = self {
            keys.remove(&id);
            queued.remove(&id);
            c.send(karo_server::gate::MOVE, id, &karo_server::gate::move_body(target, stash, last));
        }
    }
    /// 入口へ、この本体のアイテム・ブロックの一覧のハッシュを知らせる（同じ本体どうしだけ移れる）
    fn info(&mut self, catalog: u64) {
        if let Net::Gate { c, .. } = self {
            c.send(karo_server::gate::INFO, 0, &catalog.to_le_bytes());
        }
    }
    fn stash(&mut self, id: ConnId, st: &karo_server::gate::Stash) {
        if let Net::Gate { c, .. } = self {
            c.send(karo_server::gate::STASH, id, &st.encode());
        }
    }
}

/// 入口につなぐまで待つ。待っている間に止める合図（SIGTERM など）が来たら None（12/8: 入口が先に止まると、
/// 本体が合図を受けても待ち続けて止まらなかった。systemctl stop が時間切れまで待たされる）
/// 1 人 1 tick に読み出しへ頼むチャンクの数（既定 64）
fn chunk_per_tick() -> usize {
    static N: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *N.get_or_init(|| std::env::var("KARO_CHUNK_PER_TICK").ok().and_then(|v| v.trim().parse().ok()).filter(|n| (1..=4096).contains(n)).unwrap_or(64))
}

fn connect_gate(path: &str) -> Option<karo_server::gate::GateClient> {
    let mut n = 0;
    loop {
        match karo_server::gate::GateClient::connect(path) {
            Ok(c) => return Some(c),
            Err(_) if STOP.load(std::sync::atomic::Ordering::SeqCst) => return None,
            Err(e) => {
                if n % 10 == 0 {
                    eprintln!("karo-server: 入口 {path} につなげない（待つ）: {e}");
                }
                n += 1;
                std::thread::sleep(Duration::from_millis(500));
            }
        }
    }
}

/// 準備だけの起動（KARO_WARM）に対応している印。入れ替える先の本体にこの文字が無ければ（古い版へ戻すとき）、準備をせずに入れ替える
const WARM_MARK: &str = "kds-warm-start/1";

/// 準備だけの起動: アドオンの翻訳（script::warm）とリソースパックの zip を作って終わる。ワールドは開かず、人も受けない。
/// KARO_WARM はワールドのフォルダ（手で起こすときは 1 で、設定から決める）
fn warm(world: std::path::PathBuf) -> std::io::Result<()> {
    let t = Instant::now();
    #[cfg(target_os = "linux")]
    unsafe {
        libc::prctl(libc::PR_SET_NAME, c"kds-warm".as_ptr());
    }
    let root = std::path::PathBuf::from(std::env::var("KARO_ROOT").unwrap_or_else(|_| ".".into()));
    let config = karo_server::config::Config::load(&root)?;
    config.apply_env_from_props();
    let world = match world.to_str() {
        Some("1") => match std::env::var("KARO_WORLD") {
            Ok(w) if !w.is_empty() => w.into(),
            _ => root.join("worlds").join(config.props.get("level-name").cloned().unwrap_or_else(|| "Bedrock level".into())),
        },
        _ => world,
    };
    karo_server::script::warm(&root, Some(&world));
    karo_server::game::packs::Packs::load(&root, Some(&world), false);
    eprintln!("準備だけの起動を終わる（{WARM_MARK}・{:?}）", t.elapsed());
    Ok(())
}

/// 入れ替えの前に、新しい本体を準備だけで走らせて終わりを待つスレッド。アドオンの翻訳は数秒かかるので、人が遊んでいる間に済ませる
/// （12/24 まで: 入れ替えるたびに全員の動きが 10 秒止まっていた。翻訳はそのうち 1 秒ほど）
fn warm_new_exe() -> std::thread::JoinHandle<()> {
    std::thread::spawn(|| {
        let t = Instant::now();
        let exe = EXE.get().cloned().unwrap_or_else(exe_path);
        // 対応していない本体を起こすと、同じワールドをもう 1 つの本体が開いてしまう。印を確かめ、そのうえワールドと入口も渡さない
        let mark = WARM_MARK.as_bytes();
        if !std::fs::read(&exe).is_ok_and(|b| b.windows(mark.len()).any(|w| w == mark)) {
            eprintln!("karo-server: 新しい本体は準備だけの起動に対応していない。そのまま入れ替える");
            return;
        }
        let child = std::process::Command::new("nice")
            .args(["-n", "10"])
            .arg(&exe)
            .args(std::env::args_os().skip(1))
            .env("KARO_WARM", std::env::var_os("KARO_WORLD").unwrap_or_else(|| "1".into()))
            .env("KARO_WORLD", "none")
            .env("KARO_PORT", "0")
            .env_remove("KARO_GATE")
            .stdin(std::process::Stdio::null())
            .spawn();
        match child {
            Ok(mut c) => loop {
                match c.try_wait() {
                    Ok(None) if t.elapsed() < Duration::from_secs(60) => std::thread::sleep(Duration::from_millis(50)),
                    Ok(None) => {
                        eprintln!("karo-server: 準備が 60 秒で終わらない。やめて入れ替える");
                        let _ = c.kill();
                        let _ = c.wait();
                        break;
                    }
                    r => {
                        eprintln!("karo-server: 準備が済んだ（{:?}・{}）", t.elapsed(), r.map(|s| s.map(|s| s.to_string()).unwrap_or_default()).unwrap_or_else(|e| e.to_string()));
                        break;
                    }
                }
            },
            Err(e) => eprintln!("karo-server: 準備だけの起動ができない（{e}）。そのまま入れ替える"),
        }
    })
}

fn main() -> std::io::Result<()> {
    mimalloc_return_freed();
    if let Some(w) = std::env::var_os("KARO_WARM") {
        return warm(w.into());
    }
    // BDS と同じ形のログ・標準入力のコンソール（src/console.rs）。標準エラーのつなぎ替えがあるので最初に
    karo_server::console::init();
    let _ = EXE.set(exe_path());
    // SIGTERM・SIGINT・SIGHUP（tmux のセッションを消されたとき）で、保存してから終わる
    #[cfg(unix)]
    unsafe {
        libc::signal(libc::SIGTERM, on_signal as *const () as libc::sighandler_t);
        libc::signal(libc::SIGINT, on_signal as *const () as libc::sighandler_t);
        libc::signal(libc::SIGHUP, on_signal as *const () as libc::sighandler_t);
        libc::signal(libc::SIGUSR1, on_reload as *const () as libc::sighandler_t);
    }
    // Windows: Ctrl-C・Ctrl-Break・コンソールを閉じる、で保存して終わる（入れ替えは無い）
    #[cfg(windows)]
    karo_server::os::on_ctrl(|| STOP.store(true, std::sync::atomic::Ordering::SeqCst));
    // 設定は KARO_ROOT（既定はカレントフォルダ）の server.properties など（BDS と同じ）
    let root = std::path::PathBuf::from(std::env::var("KARO_ROOT").unwrap_or_else(|_| ".".into()));
    let config = karo_server::config::Config::load(&root)?;
    // server.properties に書いた KDS の設定（worldgen-threads=8 など）を環境変数として入れる。環境変数があればそちらが勝つ
    for (k, env) in config.apply_env_from_props() {
        eprintln!("設定: server.properties の {k} → {env}");
    }
    let echo = std::env::var("KARO_ECHO").is_ok();
    resolve_world(&root, &config);
    // 待ち受け: 環境変数（KARO_PORT・KARO_UDP_PORT・KARO_PUBLIC_IP）があればそれ、無ければ server.properties（server-port・server-udp-ports）
    let (prop_port, prop_udp, prop_ip) = config.listen_from_props();
    let port: u16 = std::env::var("KARO_PORT").ok().and_then(|p| p.parse().ok()).or(prop_port).unwrap_or(39140);
    let udp_port: Option<u16> = std::env::var("KARO_UDP_PORT").ok().and_then(|p| p.parse().ok()).or(prop_udp);
    let public_ip: Option<std::net::IpAddr> = std::env::var("KARO_PUBLIC_IP").ok().and_then(|p| p.parse().ok()).or(prop_ip);
    // 外に知らせる UDP の番号（KARO_PUBLIC_UDP_PORT。無ければ server-udp-ports の外の番号）
    let public_udp_port: Option<u16> = std::env::var("KARO_PUBLIC_UDP_PORT").ok().and_then(|p| p.parse().ok()).or_else(|| config.public_udp_from_props());
    karo_server::game::perf::mem_mark("設定");
    // BDS の起動の行（Starting Server・Version・Level Name など）
    let level_name = config.props.get("level-name").cloned().unwrap_or_else(|| "Bedrock level".into());
    karo_server::console::startup(&level_name, config.gamemode, config.difficulty, &config.props);
    eprintln!(
        "設定: {} gamemode={} difficulty={} allow-cheats={} 最大 {} 人 既定の権限={} allow-list={} 権限の登録 {} 人",
        root.join("server.properties").display(),
        config.gamemode,
        config.difficulty,
        config.allow_cheats,
        config.max_players,
        config.default_permission.name(),
        config.allow_list,
        config.permissions.read().unwrap().len()
    );
    // online-mode=false か KARO_OFFLINE=1 で Xbox の認証を確かめない（試験用）。既定は確かめる。
    let verifier = if std::env::var("KARO_OFFLINE").is_ok() || !config.online_mode {
        eprintln!("karo-server: 試験モード（Xbox の認証を確かめない）");
        None
    } else {
        let v = karo_server::game::auth::Verifier::default();
        match v.refresh() {
            Ok(n) => eprintln!("karo-server: 認証サービスの公開鍵 {n} 本を取った"),
            Err(e) => eprintln!("karo-server: 認証サービスの公開鍵を取れない（あとで取り直す）: {e}"),
        }
        Some(v)
    };
    // リソースパックの準備（zip にする・CDN にあるかを聞く）は、下の表を作る間に別のスレッドで済ませる
    let packs = std::env::var("KARO_WORLD").ok().map(|w| {
        let (root, required) = (root.clone(), config.props.get("texturepack-required").is_some_and(|v| v == "true"));
        std::thread::spawn(move || karo_server::game::packs::Packs::load(&root, Some(std::path::Path::new(&w)), required))
    });
    // 行動パック（独自ブロック・アイテム）は Shared::new より前に読む（addon.rs）
    karo_server::game::addon::init(&root, std::env::var("KARO_WORLD").ok().as_deref().map(std::path::Path::new));
    karo_server::game::perf::mem_mark("アドオンの表");
    let mut shared = Shared::new(verifier, config);
    karo_server::game::perf::mem_mark("Shared（ブロック・アイテムの表）");
    // ワールド（KARO_WORLD。resolve_world が決めて入れる）。KARO_WORLD=none のときだけ平らな地面。
    if let Ok(w) = std::env::var("KARO_WORLD") {
        let wp = std::path::Path::new(&w);
        shared.use_world(wp).expect("KARO_WORLD を開けない");
        // BDS から替えたワールドのエンティティ（globals.kwg の流し読み。本番で Earth 1.8 秒・資源1 4.2 秒・資源2 7.4 秒）を別のスレッドで読み始める。
        // ワールドを開いたらすぐ: 12/23 までは人を受ける直前に始めていて、入れ替えのあとの最初の tick がこの時間だけまるごと待っていた。
        // このあとのスクリプトの読み込み（12 秒ほど）と並べれば、最初の tick までに終わる
        karo_server::game::mobs::hanging::preload(&shared);
        shared.packs = packs.expect("KARO_WORLD は上で見た").join().expect("リソースパックを読むスレッド");
        karo_server::game::perf::mem_mark("ワールド・RP");
    }
    let v = karo_server::data::vanilla();
    karo_server::game::perf::mem_mark("バニラの表");
    eprintln!("Karon Dedicated Server (KDS) {}: バニラ {}（protocol {}）{}・ブロック {} 状態・データ定義のブロック {}", env!("CARGO_PKG_VERSION"), v.game_version, v.protocol, v.dir, shared.blocks.states.len(), shared.block_entries.len());
    let shared = Arc::new(shared);
    karo_server::worldgen::server::set_main(&shared);
    // チート対策（設定・ブロックの分類・アンチ X-ray。src/game/anticheat）
    karo_server::game::anticheat::init(&shared);
    karo_server::game::perf::mem_mark("アンチチート");
    // スクリプト（ScriptAPI）。スクリプトのあるパックが無ければ何もしない（src/script）
    karo_server::script::init(&root, std::env::var("KARO_WORLD").ok().as_deref().map(std::path::Path::new), &shared);
    karo_server::plugins::init(&root, &shared.config.props);
    karo_server::game::perf::mem_mark("スクリプト");
    // 待ち受けは読み込み（スクリプトも）が終わってから（途中で入ろうとした人が待たされて切れないように）
    // KARO_GATE=<ソケット> なら入口（karo-gate）を通す。無ければ自分で NetherNet を持つ。
    // Windows 版は入口（karo-gate）・本体の入れ替えを持たない
    #[cfg(windows)]
    if std::env::var_os("KARO_GATE").is_some() {
        eprintln!("karo-server: KARO_GATE（入口 karo-gate）は Windows では使えない。KARO_GATE を外して起動し直す");
        std::process::exit(1);
    }
    let mut net = match std::env::var("KARO_GATE") {
        Ok(path) => {
            let Some(c) = connect_gate(&path) else {
                eprintln!("karo-server: 入口を待つ間に止める合図を受けた。終わる");
                return Ok(());
            };
            eprintln!("karo-server: 入口 {path} につないだ");
            karo_server::game::moving::enable();
            let mut n = Net::Gate { c, keys: HashMap::new(), path, queued: HashMap::new() };
            n.info(shared.catalog);
            n
        }
        Err(_) => Net::Direct(NetherNetServer::bind(Config {
            port,
            ips: vec![],
            allow_anonymous: std::env::var("KARO_ALLOW_ANON").is_ok(),
            // KARO_UDP_PORT・KARO_PUBLIC_IP: VPS 経由で外から入れるとき（BDS の server-udp-ports=IP:UDP:TCP と同じ）
            udp_port,
            public_ip,
            public_udp_port,
        })?),
    };
    // チャンクの読み出し（2 本）と、保存（1 本）のスレッド
    // 頼み・返事は (接続, 次元, x, z)
    // 頼みの Sub は SubChunkRequest（次元・中心・ずれ・送ってあるチャンク）。返事の位置が None なら送ったかを見ずに渡す
    enum Job {
        /// 最後の bool: 地形を作り終えたあとの読み直しか（前は頼みが重なるだけで「作っても読めない」と数えていた）
        Chunk(ConnId, i32, i32, i32, bool),
        Sub(ConnId, i32, [i32; 3], Vec<[i8; 3]>, std::collections::HashSet<(i32, i32)>),
    }
    let (req_tx, req_rx) = mpsc::channel::<Job>();
    let (res_tx, res_rx) = mpsc::channel::<(ConnId, Option<(i32, i32, i32)>, Vec<u8>)>();
    let req_rx = Arc::new(Mutex::new(req_rx));
    // 地上のまだ無いチャンクは地形生成（src/worldgen。use_world で始める）に頼み、できたら読み直す
    // 読み出しのスレッド数（既定 4。KARO_CHUNK_READERS で変える。12/15 Earth の描画距離 20 で 2 本が詰まった）
    let readers: usize = std::env::var("KARO_CHUNK_READERS").ok().and_then(|v| v.trim().parse().ok()).filter(|n| (1..=32).contains(n)).unwrap_or(4);
    for _ in 0..readers {
        let (rx, tx, sh, again) = (req_rx.clone(), res_tx.clone(), shared.clone(), req_tx.clone());
        std::thread::spawn(move || loop {
            let Ok(job) = rx.lock().unwrap().recv() else { return };
            let (id, dim, x, z, after) = match job {
                Job::Chunk(id, dim, x, z, after) => (id, dim, x, z, after),
                Job::Sub(id, dim, center, offs, sent) => {
                    let cache = karo_server::game::blobcache::is_on(id).then_some(id);
                    let p = karo_server::game::subchunk::answer(&sh, dim, center, &offs, &|x, z| sent.contains(&(x, z)), cache);
                    if tx.send((id, None, p)).is_err() {
                        return;
                    }
                    continue;
                }
            };
            let Some(w) = sh.world_in(dim) else {
                // 届けられない: 空の返事で session に知らせる（sent に残したままにしない）
                if tx.send((id, Some((dim, x, z)), vec![])).is_err() {
                    return;
                }
                continue;
            };
            let pos = karo_server::world::bedrock::ChunkPos { x, z, dim };
            let sub_mode = karo_server::game::subchunk::enabled();
            let got = if sub_mode {
                match karo_server::game::subchunk::level_chunk(&sh, dim, x, z, karo_server::game::blobcache::is_on(id).then_some(id)) {
                    Ok(Some(p)) => {
                        if tx.send((id, Some((dim, x, z)), p)).is_err() {
                            return;
                        }
                        continue;
                    }
                    Ok(None) => Ok(None),
                    Err(e) => Err(e),
                }
            } else {
                w.network_chunk(pos, &sh.blocks, sh.air, sh.fallback_block)
            };
            // 作ってもまだ読めないチャンク（入れるのに失敗した）を、何度も作り直さない: 3 回で空のチャンクを送って知らせる。
            // 数えるのは「作り終えたあとの読み直し」だけ。12/15 資源4: エリトラで進むと生成待ちの頼み（1 秒ごとの頼み直し・
            // 同じチャンクの重なった頼み）が 4 つ重なり、まだ作っていないだけのチャンクを「作っても読めない」として
            // 空で送り（届いた扱い）、そのチャンクは再起動まで穴（切り立った谷）のままだった（821 個）
            let stuck = after && matches!(got, Ok(None)) && {
                static TRIES: Mutex<Option<HashMap<(i32, i32, i32), u8>>> = Mutex::new(None);
                let mut g = TRIES.lock().unwrap();
                let m = g.get_or_insert_with(HashMap::new);
                if m.len() > 100_000 {
                    m.clear();
                }
                let n = m.entry((dim, x, z)).or_insert(0);
                *n = n.saturating_add(1);
                if *n == 4 {
                    eprintln!("地形生成: チャンク {x},{z}（次元 {dim}）は作っても読めない。作り直しをやめて空で送る");
                }
                *n >= 4
            };
            if matches!(got, Ok(None)) && !stuck && karo_server::worldgen::server::request_dim(&sh, dim, x, z, Box::new({
                let (again, lost) = (again.clone(), tx.clone());
                move |made| {
                    // 取りやめ（だれの近くでもなくなった）なら、空の返事で session に知らせる。まだ範囲にあれば頼み直す
                    // （前は何もしなかったので、sent に残ったチャンクが範囲の外へ出るまで送られなかった）
                    if made {
                        let _ = again.send(Job::Chunk(id, dim, x, z, true));
                    } else {
                        let _ = lost.send((id, Some((dim, x, z)), vec![]));
                    }
                }
            })) {
                continue;
            }
            let p = match got {
                Ok(Some(c)) => karo_server::proto::packets::level_chunk(x, z, dim, c.sub_count, &c.payload),
                other => {
                    if let Err(e) = other {
                        eprintln!("チャンク {x},{z} を読めない: {e}");
                    }
                    karo_server::proto::packets::level_chunk(x, z, dim, 0, &karo_server::game::session::empty_chunk_in(dim))
                }
            };
            if tx.send((id, Some((dim, x, z)), p)).is_err() {
                return;
            }
        });
    }
    {
        let sh = shared.clone();
        std::thread::spawn(move || loop {
            // 30 秒ごと。1 分ごとのプレイヤー・モブの保存のすぐあとにも起こされる（save_nudge）: プレイヤーのファイルとチャンクを
            // 同じころに書き、落ちたときに「持ち物は戻ったのにチェストは新しい」のようなずれ（増える・消える）を小さくする
            let (m, cv) = &karo_server::game::world_state::SAVE_NUDGE;
            let g = m.lock().unwrap();
            let (mut g, _) = cv.wait_timeout_while(g, Duration::from_secs(30), |n| !*n).unwrap();
            *g = false;
            drop(g);
            if sh.ws.hold_state.load(std::sync::atomic::Ordering::SeqCst) == 1 {
                hold_write(&sh);
            } else {
                save_world(&sh);
            }
        });
    }
    let guid: i64 = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos() as i64;
    // 一覧に見せる名前・人数の上限・ワールド名・ゲームモードは server.properties から（BDS と同じ。12/8 まで決め打ちだった）
    let server_name = shared.config.server_name.clone();
    let game_type = shared.config.gamemode;
    let game_type_name = match game_type {
        1 => "Creative",
        2 => "Adventure",
        _ => "Survival",
    };
    let set_status = |net: &mut Net, players: usize| {
        let max = shared.ws.max_players.load(std::sync::atomic::Ordering::Relaxed);
        let (adv_proto, adv_ver) = karo_server::proto::v2670::advertised();
        let j = serde_json::json!({
            "name": server_name, "protocol": adv_proto, "version": adv_ver,
            "level": level_name, "players": players, "maxPlayers": max, "gameType": game_type
        })
        .to_string();
        let m = format!("MCPE;{server_name};{adv_proto};{adv_ver};{players};{max};{guid};{level_name};{game_type_name};1;{port};{port};0;0;");
        net.set_status(&j, &m);
    };
    set_status(&mut net, 0);
    let raknet = OfflineHandler { server_guid: guid, max_mtu: 1400 };
    let motd = format!(
        "MCPE;{server_name};{};{};0;{};{guid};{level_name};{game_type_name};1;{port};{port};0;0;",
        karo_server::proto::v2670::advertised().0,
        karo_server::proto::v2670::advertised().1,
        shared.ws.max_players.load(std::sync::atomic::Ordering::Relaxed)
    );
    if let Net::Direct(n) = &net {
        eprintln!("karo-server: TCP/UDP {port} で待ち受け中 {:?}", n.local_addrs());
    }
    // BDS の「Server started.」。ここから標準入力のコマンドを受ける
    karo_server::console::started(matches!(net, Net::Direct(_)).then_some(port));
    karo_server::console::log(karo_server::console::Level::Info, &format!("[karo] アイテム・ブロックの一覧のハッシュ {:016x}（入口につないだ本体どうしで同じなら、ロード画面なしで移れる）", shared.catalog));
    karo_server::console::start_stdin();
    // 「Player connected」を出した人（抜けたときに「Player disconnected」を出す）
    let mut announced: std::collections::HashSet<ConnId> = std::collections::HashSet::new();
    // ほかの karo への口（鯖移動で運んだ地図の絵を渡す。KARO_PEER_URL・KARO_PEER_TOKEN があるときだけ答える）
    let _ = karo_server::nethernet::http::PEER_MAP.set(karo_server::game::maps::peer_serve);
    // 入口（KARO_GATE）につないだ本体は TCP の番号を持たないので、地図の絵を渡す口だけ別のポートで開く
    if let Some(a) = std::env::var("KARO_PEER_BIND").ok().and_then(|v| v.trim().parse::<std::net::SocketAddr>().ok()) {
        match karo_server::nethernet::http::serve_peer_only(a) {
            Ok(()) => eprintln!("karo-server: ほかの karo への口を {a} で開いた"),
            Err(e) => eprintln!("karo-server: ほかの karo への口 {a} を開けない: {e}"),
        }
    }
    let handoff_ents = root.join("handoff-entities.nbt");

    let mut sessions: HashMap<ConnId, Session> = HashMap::new();
    let mut ents = karo_server::game::entities::Entities::default();
    let mut rng = karo_server::game::items::Rng::new();
    let mut tickers: [karo_server::game::ticking::Ticker; karo_server::game::dim::SLOTS] = Default::default();
    // 止めたときの落ちている物（ワールドのフォルダ。karo-world export も読む）と、入れ替え（exec）のときの引き継ぎ
    let ground_ents = std::env::var("KARO_WORLD").ok().map(|w| std::path::Path::new(&w).join("handoff-entities.nbt"));
    if let Ok(w) = std::env::var("KARO_WORLD") {
        let n = karo_server::world::kwf::remove_stale_tmp(std::path::Path::new(&w));
        if n > 0 {
            eprintln!("karo-server: 前に落ちたときの書きかけの一時ファイル {n} 個を消した");
        }
        karo_server::world::bds_players::ensure(std::path::Path::new(&w));
    }
    let mut input = vec![];
    let n = ground_ents.as_ref().map(|g| ents.handoff_load(g, &shared, &mut vec![])).unwrap_or(0) + ents.handoff_load(&handoff_ents, &shared, &mut input);
    if n + input.len() > 0 {
        eprintln!("karo-server: 前の本体から落ちている物など {n} 個・まだ扱っていない操作 {} 個を引き継いだ", input.len());
    }
    // 引き継いだ人の、たまっていた操作
    let mut held = Held::default();
    for l in input {
        held.left.entry(l.id).or_default().push(l);
    }
    // 切断のメッセージが届くよう、閉じるのは少し待ってから。
    let mut closing: Vec<(ConnId, Instant)> = vec![];
    // 別の本体へ移る途中の人（暗転を送ってから少し待って渡す: src/game/moving.rs）
    let mut departing: Vec<(ConnId, String, Instant)> = vec![];
    let mut pre_swept = Instant::now();
    // 入れ替えの合図を受けて、新しい本体に準備をさせている（warm_new_exe）
    let mut warming: Option<std::thread::JoinHandle<()>> = None;
    let mut outbox = Outbox::new();
    // Java 版の入口（KARO_JAVA_PORT・server.properties の java-port / java-enabled。src/java）
    let mut java = karo_server::java::JavaServer::start(&shared, if matches!(net, Net::Direct(_)) { Some(port) } else { None });
    karo_server::game::perf::mem_mark("Java の入口");
    let started = Instant::now();
    let mut last_tick = 0u64;
    let mut ticked = 0u64;
    // 入れ替えの合図を受けたときの ticked
    let mut reload_from: Option<u64> = None;
    // 計測（KARO_PERF_STATS=1 で 10 秒ごと）: 回った回数・届いたパケットの処理・tick の仕事・送る（圧縮）の時間
    let perf_stats = std::env::var_os("KARO_PERF_STATS").is_some();
    let mut ps = PerfStats::default();
    // まとめの圧縮は別スレッドで（接続ごとに同じスレッドなので順番は変わらない）
    let mut encoder = Encoder::new();
    karo_server::world::source::lock_stats::mark_main();
    loop {
        if STOP.load(std::sync::atomic::Ordering::SeqCst) || shared.ws.stop.load(std::sync::atomic::Ordering::SeqCst) {
            eprintln!("karo-server: 止める合図を受けた。保存して終わる");
            karo_server::console::stopping();
            karo_server::script::shutdown(&mut sessions, &shared, &mut outbox, &mut ents, &mut rng, last_tick);
            // 開いている入れ物を閉じて書き出し、カーソル・作業の枠の物を持ち物へ戻す（バニラも止めるときは入っている人を切り、入れ物は閉じられる。12/19 #1589）
            players::close_screens_all(&mut sessions, &shared, &mut outbox, &mut ents);
            if let Some(j) = java.as_mut() {
                j.shutdown("サーバーを止めます");
            }
            encoder.finish(&mut net);
            for (&id, s) in sessions.iter_mut() {
                if s.state == State::InGame {
                    s.queue(karo_server::proto::packets::disconnect(0, "サーバーを止めます"));
                    if let Some(b) = s.take_batch() {
                        net.send(id, &b);
                    }
                }
            }
            net.flush();
            let _ = net.poll(Duration::from_millis(300));
            for s in sessions.values() {
                s.save_data(&shared);
            }
            karo_server::game::session::player_io::wait();
            // 落ちている途中のブロック（砂など）を最後まで落として、置いてから（置けない所ではアイテムにして）保存する
            loop {
                let more = karo_server::game::mobs::falling::finish_step(&mut ents.mobs, &shared);
                if !ents.mobs.falling_landed.is_empty() {
                    for (d, t) in tickers.iter_mut().enumerate().filter(|(d, _)| karo_server::game::dim::slot_used(*d)) {
                        let _dim = karo_server::game::dim::enter(karo_server::game::dim::of_slot(d));
                        t.settle(&mut sessions, &shared, &mut outbox, &mut ents, &mut rng);
                    }
                }
                if !more {
                    break;
                }
            }
            karo_server::game::blocks::flush_all(&shared);
            // ピストンが壊した物は、下の save_all より前に落とす（ブロックと同じ保存に入れる）
            karo_server::game::redstone::drop_broken(&mut sessions, &shared, &mut outbox, &mut ents, &mut rng);
            // 動いている途中のピストンを先に終わらせる（その分の変化も、残りの変化として書く）
            karo_server::game::redstone::flush_all(&shared);
            for (d, t) in tickers.iter_mut().enumerate().filter(|(d, _)| karo_server::game::dim::slot_used(*d)) {
                let _dim = karo_server::game::dim::enter(karo_server::game::dim::of_slot(d));
                karo_server::game::ticking::flush_all(t, &shared);
            }
            ents.mobs.save_all(&shared, &ents.items); // モブと落ちている物をチャンクの記録へ
            // 経験値（とワールドの無い次元の落ちている物）も残す（次に起きたときに読む。karo-world export は BDS のエンティティにする）。
            // 落ちている物はチャンクの記録にあるので書かない（12/18 #1577）
            if let Err(e) = ents.handoff_save(ground_ents.as_ref().unwrap_or(&handoff_ents), &shared, false, &[]) {
                eprintln!("karo-server: 落ちている物を書けない: {e}");
            }
            shared.ws.save_hold.store(false, std::sync::atomic::Ordering::SeqCst);
            save_world(&shared);
            eprintln!("karo-server: 終わった");
            karo_server::console::quit();
            return Ok(());
        }
        // 入れ替えの合図: 先に新しい本体に準備だけさせる（人は遊んだまま）
        if RELOAD.swap(false, std::sync::atomic::Ordering::SeqCst) {
            if !matches!(net, Net::Gate { .. }) {
                eprintln!("karo-server: 入れ替え（SIGUSR1）は入口を通しているときだけ。KARO_GATE が無いので何もしない");
            } else if warming.is_none() && reload_from.is_none() {
                warming = Some(warm_new_exe());
                // 準備の間にワールドも保存しておく（入れ替えの直前に書く分が減る）
                karo_server::game::world_state::save_nudge();
            }
        }
        // 準備が済んだあと、もう届いている操作をふつうの tick で 1 回扱ってから入れ替える（重い tick の間にたまった分も）。
        // モブの番号は次の本体で変わり、スクリプトの出来事は tick で配るので、攻撃・触る・文字はここで扱わないと空振りになる
        if let Some(w) = warming.take_if(|w| w.is_finished()) {
            let _ = w.join();
            reload_from = Some(ticked);
        }
        if reload_from.is_some_and(|t| ticked > t) && !held.busy(u64::MAX) {
            reload_from = None;
            let t = Instant::now();
            {
                if let Some(j) = java.as_mut() {
                    j.before_exec(&mut sessions, &shared);
                }
                encoder.finish(&mut net);
                // 開いている入れ物を閉じて書き出し、画面の手の中（カーソル・作業の枠）の物を持ち物へ戻す。BDS には入れ替えが無いので、
                // 止めるときと同じに揃える。閉じずに exec していて、カーソルに持った物が持ち物からも入れ物からも消えた
                // （12/19 12:54 Earth #1589: 樽へ移す途中の投票チケット 64 枚。UI の窓はプレイヤーのデータに書かない）。
                // 閉じる合図（ContainerClose）も送る: 次の本体は開いた画面を知らないので、クライアントの画面だけが開いたまま残っていた
                players::close_screens_all(&mut sessions, &shared, &mut outbox, &mut ents);
                outbox.flush_broadcasts(&sessions);
                for (id, body) in outbox.per_conn.iter_mut() {
                    if let Some(s) = sessions.get_mut(id) {
                        s.out.extend_from_slice(body);
                    }
                    body.clear();
                }
                // 入れ替えの前に、入っている人へ知らせる（数秒、動きが止まる・入れ替えのあとは自動でつながる）
                for (&id, s) in sessions.iter_mut() {
                    if s.state == State::InGame {
                        s.queue(karo_server::proto::packets::text_raw("§e[サーバー] 更新のため、数秒だけ動きが止まります。切断はされません。"));
                        if let Some(b) = s.take_batch() {
                            net.send(id, &b);
                        }
                    }
                }
                net.flush();
                eprintln!("karo-server: 画面を閉じて知らせるまで {:?}", t.elapsed());
                detach_and_exec(&mut net, &mut sessions, &shared, &mut ents, &mut tickers, &handoff_ents, &mut outbox, &mut rng);
            }
        }
        let now = Instant::now();
        // 入る途中で止まった人（放置・ゆっくり送る荒らし）を切る（src/game/net_guard.rs）
        if now.duration_since(pre_swept) >= Duration::from_secs(1) {
            pre_swept = now;
            for (&id, s) in sessions.iter_mut() {
                if s.state == State::InGame || s.state == State::Closed || id >= karo_server::script::host::sim1::SIM_BASE {
                    continue;
                }
                // 12/19 #1590: パックを URL（packs.karon.jp）から取っている間、クライアントは何も送らない。
                // 回線の遅い人が 60 秒の PRE_IDLE で切られ、理由の無い Terracotta になっていた。パックの段は PRE_TOTAL だけで見る
                if let Some(why) = s.pre.expired(now, s.state == State::Packs) {
                    eprintln!("閉じる conn={id}: {why}（{:?}）", s.state);
                    // 理由を送ってから閉じる（送らずに閉じると本人には Terracotta としか出ない）
                    s.queue(karo_server::proto::packets::disconnect(0, "入る途中で応答がなくなりました。もう一度入り直してください。"));
                    s.close_reason = Some(why.into());
                    s.state = State::Closed;
                    closing.push((id, now + Duration::from_millis(500)));
                }
            }
        }
        closing.retain(|&(id, t)| {
            if now >= t {
                // gametest の SimulatedPlayer（接続の無いもの）は下で Disconnected として片付ける
                if !karo_server::script::host::sim1::closed(id) {
                    net.disconnect(id);
                }
                false
            } else {
                true
            }
        });
        // 次の tick の境目まで待つ（届いたものはすぐ処理する）
        let next_tick = Duration::from_millis((started.elapsed().as_millis() as u64 / 50 + 1) * 50);
        let mut wait = next_tick.saturating_sub(started.elapsed()).clamp(Duration::from_millis(1), Duration::from_millis(50));
        // 圧縮を待っているものがあれば、すぐ送れるよう短く待つ
        if encoder.pending > 0 {
            wait = wait.min(Duration::from_millis(1));
        }
        if held.busy(ticked) {
            wait = Duration::ZERO;
        }
        let mut evs = held.pace(net.poll(wait), ticked);
        // ここから周の終わりまでは、保存のスレッドに写しを取らせない（周と周の間に取る）
        let _round = karo_server::world::source::round();
        // 引き継ぎは、つないですぐにまとめて来る（来なかった人の分は捨てる）
        if started.elapsed() > Duration::from_secs(10) {
            held.left.clear();
        }
        for id in karo_server::script::host::sim1::take_gone() {
            evs.push(Ev::Net(NetEvent::Disconnected(id, "simulated player".into())));
        }
        encoder.drain(&mut net);
        let busy_start = Instant::now();
        let cpu_start = karo_server::game::perf::thread_cpu_us();
        ps.loops += 1;
        for ev in evs {
            let ev = match ev {
                Ev::Net(e) => e,
                Ev::Gap(id, closed_done, data) => {
                    if let Some(s) = sessions.get_mut(&id) {
                        s.next_gap = Some(closed_done);
                    }
                    NetEvent::Packet(id, data)
                }
                Ev::Resume(id, st) => {
                    // この本体に同じ人の前の接続がまだ残っている（ダンジョンでアプリを落とす→すぐ入り直す→入口の最初の本体から
                    // ここへ移ってきた。入口が前の接続の切断に気づくのは十数秒あと）: ふつうのログインの二重ログインと同じく、
                    // 前の接続を「別の場所でログイン」で切り、先に保存してから読む（resume の load_data は保存待ちの中身を使う）。
                    // 前は前の接続が残ったまま読み、まだ書いていない .dat（ワールドの初期地点）や古い位置で出て、アドオンの
                    // 「抜けた所から続ける」が入口へ送っていた。前の接続が切れたときにはスクリプトの id も消え、新しい接続の
                    // Player が無効になった（12/18 21:43 ダンジョン1 #1576。手元の再現: tools/move-test の a→b で SIGKILL → 入り直し）。
                    // BDS 1.26.70.3: 同じ人が入り直すと前の接続を loggedinOtherLocation で切り、最後の位置で出る（playerSpawn の時点で）
                    if let Ok((ident, _)) = karo_server::game::login::parse(&st.login, None) {
                        let key = |xuid: &str, name: &str| if xuid.is_empty() { format!("name:{}", name.to_lowercase()) } else { xuid.to_string() };
                        let me = key(&ident.xuid, &ident.display_name);
                        let dups: Vec<ConnId> = sessions
                            .iter()
                            .filter(|(o, x)| **o != id && x.state != State::NetworkSettings && x.state != State::Login && key(&x.identity.xuid, &x.identity.display_name) == me)
                            .map(|(o, _)| *o)
                            .collect();
                        for d in dups {
                            eprintln!("二重ログイン: {} の前の接続 conn={d} を切る（移ってきた接続 conn={id}）", ident.display_name);
                            if let Some(old) = sessions.get_mut(&d) {
                                let k = old.kick("disconnectionScreen.loggedinOtherLocation");
                                old.queue(k);
                                if let Some(b) = old.take_batch() {
                                    net.send(d, &b);
                                }
                            }
                            // 抜けた後始末（NetEvent::Disconnected と同じ。スクリプトの playerLeave を新しい人の playerJoin より先に）
                            karo_server::script::on_leave(&mut sessions, &shared, &mut outbox, &mut ents, &mut rng, d, last_tick);
                            players::return_ui_items(&mut sessions, &shared, d, &mut outbox, &mut ents);
                            karo_server::game::moving::unbind(d);
                            departing.retain(|x| x.0 != d);
                            closing.retain(|c| c.0 != d);
                            if let Some(s) = sessions.remove(&d) {
                                if announced.remove(&d) {
                                    karo_server::console::player_disconnected(&s);
                                }
                                karo_server::script::host::admin::join::forget(s.runtime_id);
                                s.save_data(&shared);
                                if s.counted {
                                    shared.online.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                                }
                                players::left(&sessions, &s, &mut outbox);
                            }
                            net.disconnect(d);
                        }
                    }
                    match Session::resume(st, &shared) {
                        Some(s) => {
                            karo_server::game::moving::bind(id, s.runtime_id);
                            // 入口に預けてある引き継ぎを、この本体のものに置き換える（別の本体から移ってきた人の「移ってきた」印を
                            // 残すと、次にこの本体を入れ替えたときにもう一度「移ってきた」扱いになる）
                            if let Some(st2) = s.stash(&shared) {
                                net.stash(id, &st2);
                            }
                            announced.insert(id);
                            sessions.insert(id, s);
                        }
                        None => net.disconnect(id),
                    }
                    set_status(&mut net, sessions.values().filter(|s| s.state == State::InGame).count());
                    continue;
                }
                Ev::GateLost => {
                    eprintln!("karo-server: 入口との接続が切れた。つながっていた {} 人のデータを保存して、つなぎ直す", sessions.len());
                    let ids: Vec<ConnId> = sessions.keys().copied().collect();
                    for id in ids {
                        players::return_ui_items(&mut sessions, &shared, id, &mut outbox, &mut ents);
                    }
                    for (id, s) in sessions.iter() {
                        if announced.remove(id) {
                            karo_server::console::player_disconnected(s);
                        }
                        s.save_data(&shared);
                        if s.counted {
                            shared.online.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                        }
                        karo_server::game::moving::unbind(*id);
                    }
                    sessions.clear();
                    departing.clear();
                    closing.clear();
                    // 切れた入口へ送るはずだったものは捨てる（つなぎ直した入口へ古いものを送らない）
                    encoder.discard();
                    if let Net::Gate { c, keys, path, queued } = &mut net {
                        // 止める合図なら、つながないまま上の「保存して終わる」へ
                        let Some(nc) = connect_gate(path) else { continue };
                        *c = nc;
                        keys.clear();
                        queued.clear();
                        eprintln!("karo-server: 入口につなぎ直した");
                    }
                    net.info(shared.catalog);
                    // 状態（GET /v1/join の中身・MOTD）も送り直す。人の出入りが無い本体は送らないままになり、入口を起動し直したあと
                    // その口が空の中身を返して、ログイン鯖の /serverready が「落ちている」と答えた（12/18 16:23 の入口の再起動のあと、ダンジョン1・資源5）
                    set_status(&mut net, 0);
                    continue;
                }
            };
            match ev {
                NetEvent::Connected(id, addr) => {
                    eprintln!("接続 conn={id} from={addr}");
                    // 入口を通した人の番号は、エンティティと別の範囲から（別の本体へ移っても番号がぶつからない: moving.rs）
                    // 入口が本体を 1 つしか持たないとき（ふつうの構成）は今までどおり
                    let rid = if karo_server::game::moving::multi() { karo_server::game::moving::PLAYER_BASE + id } else { shared.next_entity_id() };
                    let mut s = Session::new(rid, karo_server::game::respawn::first_join(&shared));
                    karo_server::game::moving::bind(id, rid);
                    s.transport_key = net.client_key(id);
                    sessions.insert(id, s);
                }
                NetEvent::Disconnected(id, why) => {
                    karo_server::script::on_leave(&mut sessions, &shared, &mut outbox, &mut ents, &mut rng, id, last_tick);
                    // カーソル・作業の枠の物を持ち物へ戻してから保存する（BDS 1.26.70.3 と同じ。12/19 #1589）
                    players::return_ui_items(&mut sessions, &shared, id, &mut outbox, &mut ents);
                    karo_server::game::moving::unbind(id);
                    departing.retain(|d| d.0 != id);
                    if let Some(s) = sessions.remove(&id) {
                        eprintln!("切断 conn={id} {} ({why})", s.identity.display_name);
                        if announced.remove(&id) {
                            karo_server::console::player_disconnected(&s);
                        }
                        karo_server::script::host::admin::join::forget(s.runtime_id);
                        s.save_data(&shared);
                        if s.counted {
                            shared.online.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                        }
                        players::left(&sessions, &s, &mut outbox);
                    }
                    set_status(&mut net, sessions.values().filter(|s| s.state == State::InGame).count());
                }
                NetEvent::Packet(id, data) => {
                    if echo {
                        net.send(id, &data);
                        continue;
                    }
                    // 同じ回の中で相手が変わっていることがある（抜けた人のスクリプトなど）
                    let moving_mob_items = sessions.get(&id).is_some_and(|s| s.entity_inv.is_some());
                    if moving_mob_items {
                        karo_server::game::mobs::ride::sync_open(&ents.mobs, &mut sessions, &shared, &mut outbox);
                    }
                    let Some(s) = sessions.get_mut(&id) else { continue };
                    let before = s.state;
                    // この人の次元で読む（src/game/dim.rs）
                    let _dim = karo_server::game::dim::enter(s.dim);
                    // 1 人の壊れたパケットでサーバー全体を落とさない: 読む途中で panic したら、その人だけ切る
                    let got = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| s.handle_batch(&shared, &data)));
                    match got {
                        Ok(bs) => {
                            for b in bs {
                                encoder.raw(id, b);
                            }
                        }
                        Err(_) => {
                            eprintln!("閉じる conn={id}: パケットの処理で panic（{}）", s.identity.display_name);
                            s.close_reason = Some("パケットの処理で panic".into());
                            s.state = State::Closed;
                        }
                    }
                    if moving_mob_items {
                        karo_server::game::mobs::ride::commit_open(&mut ents, &mut sessions, &shared, id, &mut outbox);
                    }
                    let Some(s) = sessions.get_mut(&id) else { continue };
                    if s.state == State::Closed && !closing.iter().any(|(c, _)| *c == id) {
                        // 閉じたあとに届いたまとめでは書かない（荒らしでログを埋めない）
                        eprintln!("閉じる conn={id}: {}", s.close_reason.clone().unwrap_or_default());
                        closing.push((id, Instant::now() + Duration::from_millis(500)));
                    }
                    if before == State::Login && s.state == State::Packs {
                        // 同じ人が二重に入った（落ちてすぐ入り直し、前の接続がまだ切れていない）: 前の接続を BDS と同じく
                        // 「別の場所でログイン」で切る。前の分を先に保存してから、新しい接続の持ち物・位置を読み直す
                        // （そうしないと前の接続が切れるときの保存で、どちらかの持ち物が消える・増える）
                        let key = |x: &Session| if x.identity.xuid.is_empty() { format!("name:{}", x.identity.display_name.to_lowercase()) } else { x.identity.xuid.clone() };
                        let me = key(s);
                        let dups: Vec<ConnId> = sessions
                            .iter()
                            // 切ったばかりでまだ残っている接続（Closed）も含める
                            .filter(|(o, x)| **o != id && !x.handed_over && x.state != State::NetworkSettings && x.state != State::Login && key(x) == me)
                            .map(|(o, _)| *o)
                            .collect();
                        for d in &dups {
                            // 手の中の物（カーソル・作業の枠・取引の材料）を持ち物へ戻してから保存する（抜けたときと同じ）
                            players::return_ui_items(&mut sessions, &shared, *d, &mut outbox, &mut ents);
                            let Some(old) = sessions.get_mut(d) else { continue };
                            eprintln!("二重ログイン: {} の前の接続 conn={d} を切る（新しい接続 conn={id}）", old.identity.display_name);
                            old.save_data(&shared);
                            // ここから先の保存は新しい接続がする
                            old.handed_over = true;
                            if old.state == State::Closed {
                                continue;
                            }
                            let k = old.kick("disconnectionScreen.loggedinOtherLocation");
                            old.queue(k);
                            if let Some(b) = old.take_batch() {
                                encoder.raw(*d, b);
                            }
                            closing.push((*d, Instant::now() + Duration::from_millis(500)));
                        }
                        if !dups.is_empty() {
                            if let Some(s) = sessions.get_mut(&id) {
                                s.load_data(&shared);
                            }
                        }
                        // BDS の「Player connected: 名前, xuid: 数字」（bds_enhancer が system:on_join を打つ）
                        if let Some(s) = sessions.get(&id) {
                            karo_server::console::player_connected(s);
                            announced.insert(id);
                        }
                    }
                    let Some(s) = sessions.get_mut(&id) else { continue };
                    if before != s.state && s.state == State::InGame {
                        // 入ったら、入口に引き継ぎを預ける（本体が急に落ちても続きから扱えるように）
                        if let Some(st) = sessions.get(&id).and_then(|s| s.stash(&shared)) {
                            net.stash(id, &st);
                        }
                        set_status(&mut net, sessions.values().filter(|s| s.state == State::InGame).count());
                    }
                }
                NetEvent::OtherUdp { local, from, data } => {
                    if let (Offline::Reply(r) | Offline::Opened { reply: r, .. }, Net::Direct(n)) = (raknet.handle(&data, from, &motd), &net) {
                        n.send_udp(local, from, &r);
                    }
                }
            }
        }
        let work_start = Instant::now();
        karo_server::script::begin_work(work_start);
        ps.packets_us += work_start.duration_since(busy_start).as_micros() as u64;
        let tick = (started.elapsed().as_millis() / 50) as u64;
        // 時刻を進める（20 tick = 1 秒）。ときどき全員へ合わせる
        if tick > last_tick {
            // doDayLightCycle が false（/daylock・/gamerule）なら時刻を止める
            let step = if shared.body.gamerules.bool("dodaylightcycle") { (tick - last_tick) as i64 } else { 0 };
            let t = shared.time.fetch_add(step, std::sync::atomic::Ordering::Relaxed);
            if tick / 200 != last_tick / 200 {
                let p = karo_server::proto::packets::set_time(t as i32);
                for (&id, s) in sessions.iter() {
                    if s.state == State::InGame {
                        outbox.push(id, p.clone());
                    }
                }
            }
            last_tick = tick;
        }
        // 体（空腹・効果・環境のダメージ）を先に進めて、出た出来事を同じ回で配る
        let mut lap = karo_server::game::perf::Lap::new(work_start);
        for _ in 0..(tick - ticked).min(5) {
            karo_server::game::survival::tick_all(&mut sessions, &shared, &mut outbox);
            // ゲートの中にいる人を飛ばす（src/game/dimension.rs）
            karo_server::game::dimension::tick(&mut sessions, &shared, &mut outbox);
        }
        lap.mark("体");
        if let Some(j) = java.as_mut() {
            j.poll(&mut sessions, &shared, &mut outbox, &mut ents, &mut rng, last_tick);
        }
        players::process(&mut sessions, &shared, tick, &mut outbox, &mut ents, &mut rng);
        karo_server::game::skins_bridge::tick(&mut sessions);
        karo_server::game::anticheat::live::tick(&mut sessions, &shared, &ents, &mut outbox, tick);
        lap.mark("プレイヤー");
        // 眠る・夜を飛ばす・ベッド/アンカーの爆発（src/game/sleep.rs。眠っている人がいなければ何もしない）
        for _ in 0..(tick - ticked).min(5) {
            karo_server::game::sleep::tick(&mut sessions, &shared, &mut outbox, &mut ents, &mut rng);
        }
        for _ in 0..(tick - ticked).min(5) {
            ents.tick(&shared, &mut sessions, &mut outbox);
        }
        lap.mark("エンティティ");
        // 予約した function・天気（コマンドの仕組み）
        for t in (ticked + 1).max(tick.saturating_sub(4))..=tick {
            karo_server::game::commands::tick(&mut sessions, &shared, &mut outbox, &mut ents, &mut rng, t);
            lap.mark("予約のコマンド");
            karo_server::game::command_block::tick(&mut sessions, &shared, &mut outbox, &mut ents, &mut rng, t);
            lap.mark("コマンドブロック");
            karo_server::game::blocks::jukebox::tick(&mut sessions, &shared, &mut outbox, t);
            // 地形生成へ、いる人の居場所を 1 秒ごとに知らせ直す（知らせの止まった人＝抜けた人の頼みは捨てられる: worldgen/pool.rs）
            if t % 20 == 0 {
                for (_, s) in sessions.iter().filter(|(id, _)| !karo_server::java::is_java(**id)) {
                    karo_server::worldgen::pool::set_focus(s.runtime_id, s.dim, (s.position[0].floor() as i32) >> 4, (s.position[2].floor() as i32) >> 4, s.chunk_radius);
                }
            }
            karo_server::game::redstone::tick(&mut sessions, &shared, &mut outbox, &mut ents, &mut rng, t);
            karo_server::game::blocks::hopper::tick(&mut sessions, &shared, &mut outbox, &mut ents, &mut rng, t);
            karo_server::game::blocks::brittle::tick(&mut sessions, &shared, &mut outbox, &ents, t);
            karo_server::game::blocks::brush::tick(&mut sessions, &shared, &mut outbox, t);
            karo_server::game::lodestone::tick(&sessions, &shared, &mut outbox, t);
            karo_server::game::beacon::tick(&mut sessions, &shared, &mut outbox, t);
            karo_server::game::conduit::tick(&mut sessions, &shared, &mut ents, &mut outbox, &mut rng, t);
            karo_server::game::maps::tick(&mut sessions, &shared, &mut outbox, t);
            lap.mark("レッドストーン");
        }
        lap.mark("コマンド・レッドストーン");
        // ブロックの更新（予約 tick・ランダム tick・隣の変化。src/game/ticking）
        // 次元ごと（ネザー・エンドはワールドがあるときだけ）
        for (d, t) in tickers.iter_mut().enumerate().filter(|(d, _)| karo_server::game::dim::slot_used(*d)) {
            let _dim = karo_server::game::dim::enter(karo_server::game::dim::of_slot(d));
            t.tick(&mut sessions, &shared, &mut outbox, &mut ents, &mut rng, tick);
        }
        lap.mark("ブロックの更新");
        // スクリプト（ScriptAPI。動いていなければ何もしない。src/script）
        for t in (ticked + 1).max(tick.saturating_sub(4))..=tick {
            karo_server::world::watch::rs_script(true);
            karo_server::script::tick(&mut sessions, &shared, &mut outbox, &mut ents, &mut rng, t);
            karo_server::world::watch::rs_script(false);
            karo_server::plugins::tick(&sessions, &mut outbox);
        }
        lap.mark("スクリプト");
        // 標準入力のコマンド（BDS のコンソールと同じ。src/console.rs）
        karo_server::console::tick(&mut sessions, &shared, &mut outbox, &mut ents, &mut rng, tick);
        // ロード画面なしのサーバー移動（src/game/moving.rs）: 頼まれた人に暗転を送り、少し待ってから入口へ渡す
        for (id, target) in karo_server::game::moving::take_requests() {
            let Some(s) = sessions.get(&id) else { continue };
            if departing.iter().any(|d| d.0 == id) {
                continue;
            }
            match karo_server::game::moving::check(s, &shared, &target) {
                Ok(()) => {
                    outbox.push(id, karo_server::game::moving::fade_packet());
                    departing.push((id, target, Instant::now() + karo_server::game::moving::FADE_WAIT));
                }
                Err((ja, en)) => outbox.push(id, karo_server::proto::packets::text_raw(karo_server::game::session::lang_text(&s.client.language_code, ja, en))),
            }
        }
        if departing.iter().any(|d| Instant::now() >= d.2) {
            let now = Instant::now();
            let (go, wait): (Vec<_>, Vec<_>) = std::mem::take(&mut departing).into_iter().partition(|d| now >= d.2);
            departing = wait;
            for (id, target, _) in go {
                // 待っている間に条件が変わっていないか（行き先が止まった・死んだ）
                let ok = sessions.get(&id).map(|s| karo_server::game::moving::check(s, &shared, &target));
                match ok {
                    Some(Ok(())) => {}
                    Some(Err((ja, en))) => {
                        let s = &sessions[&id];
                        outbox.push(id, karo_server::proto::packets::text_raw(karo_server::game::session::lang_text(&s.client.language_code, ja, en)));
                        continue;
                    }
                    None => continue,
                }
                karo_server::script::on_leave(&mut sessions, &shared, &mut outbox, &mut ents, &mut rng, id, last_tick);
                // 持ち物はワールドごと: 手の中の物はこのワールドの持ち物へ戻してから移す
                players::return_ui_items(&mut sessions, &shared, id, &mut outbox, &mut ents);
                let Some((stash, last)) = karo_server::game::moving::depart(&mut sessions, &shared, id, &mut outbox, &mut ents.mobs) else { continue };
                let Some(s) = sessions.remove(&id) else { continue };
                eprintln!("移動 conn={id} {} → {target}", s.identity.display_name);
                if announced.remove(&id) {
                    karo_server::console::player_disconnected(&s);
                }
                karo_server::script::host::admin::join::forget(s.runtime_id);
                if s.counted {
                    shared.online.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                }
                players::left(&sessions, &s, &mut outbox);
                karo_server::game::moving::unbind(id);
                closing.retain(|c| c.0 != id);
                net.move_to(id, &target, &stash, &last);
                set_status(&mut net, sessions.values().filter(|s| s.state == State::InGame).count());
            }
        }
        // 開いているモブ・乗り物の持ち物の画面を、この回の変化に合わせる（次のパケットを読む前に）
        karo_server::game::mobs::ride::sync_open(&ents.mobs, &mut sessions, &shared, &mut outbox);
        // 1 分ごとにプレイヤーのデータを保存（/save hold 中は書かない）
        if tick / 1200 != ticked / 1200 && !shared.ws.save_hold.load(std::sync::atomic::Ordering::SeqCst) {
            for s in sessions.values() {
                s.save_data(&shared);
            }
            save_nudge();
        }
        lap.mark("保存");
        lap.report(tick, (tick - ticked).min(5));
        lap.slow(tick, sessions.len(), ents.mobs.list.len());
        if perf_stats {
            lap.add_to_sums();
        }
        let work_us = work_start.elapsed().as_micros() as u64;
        karo_server::game::perf::record((tick - ticked).min(5), work_us as f32 / 1000.0);
        // karo.afterEvents.tickEnd（その tick に本体が使った ms・TPS。次の tick のスクリプトで届く）
        karo_server::script::kevents::tick_end(tick, work_us as f32 / 1000.0);
        if tick > ticked {
            ps.ticks += tick - ticked;
            ps.tick_max_us = ps.tick_max_us.max(work_us);
        }
        ps.work_us += work_us;
        // tick が進んだ回だけ、溜めたものをまとめて送る（1 人 1 tick 1 回の圧縮）。
        // その間に届いたパケットの返事（handle_batch）は、溜まっている分も一緒に順番どおりすぐ送る。
        let tick_advanced = tick > ticked;
        ticked = tick;
        let send_start = Instant::now();
        // 送り直す持ち物の場所（送るのは tick の境目なので、そのときだけ見る）
        for (&id, s) in sessions.iter_mut().filter(|_| tick_advanced) {
            // スクリプトの asyncPlayerJoin で待っている人（決まれば入れる・切る）
            if s.state == State::Packs {
                if let Some(b) = s.join_gate(&shared) {
                    encoder.raw(id, b);
                }
            }
            for slot in std::mem::take(&mut s.pending_slots) {
                use karo_server::game::inventory::{inventory_content, inventory_slot, window};
                use karo_server::game::session::{PENDING_ARMOR, PENDING_OFFHAND};
                if slot < 36 {
                    outbox.push(id, inventory_slot(0, slot as u32, &s.inv.main[slot], &shared.tables));
                } else if slot == PENDING_OFFHAND {
                    // 左手は InventoryContent(119)（クライアントは左手の InventorySlot を無視する。BDS と同じ送り方）
                    outbox.push(id, inventory_content(window::OFFHAND, &s.inv.offhand, &shared.tables));
                } else if (PENDING_ARMOR..PENDING_ARMOR + 4).contains(&slot) {
                    let n = slot - PENDING_ARMOR;
                    outbox.push(id, inventory_slot(window::ARMOUR, n as u32, &s.inv.armor[n], &shared.tables));
                }
            }
            // この tick に替えた枠の覚えを忘れる（送り直しはここまでで済んだ。inventory.rs の set）
            s.inv.end_tick();
            // バンドル: 番号を付ける・中身を送る（game/bundle.rs）
            let win = s.container.as_ref().map(|c| c.window as u32);
            for p in s.inv.bundle_sync(&shared.tables, win) {
                outbox.push(id, p);
            }
        }
        // コマンドで出された人を閉じる
        for (&id, s) in sessions.iter() {
            if s.state == State::Closed && !closing.iter().any(|(c, _)| *c == id) {
                eprintln!("閉じる conn={id}: {}", s.close_reason.clone().unwrap_or_default());
                closing.push((id, Instant::now() + Duration::from_millis(500)));
            }
        }
        if let Some(j) = java.as_mut() {
            j.tick(&mut sessions, &shared, &ents, &mut outbox, tick);
        }
        // チャンクは 1 人 1 tick に 24 個まで（KARO_CHUNK_PER_TICK で変える）。送り待ちが 1MB を超えている人（回線が細い・遠い）は待つ。
        // 待っている間に遠ざかったものは送らない。
        let per_tick = chunk_per_tick();
        for (&id, s) in sessions.iter_mut() {
            if id >= karo_server::script::host::sim1::SIM_BASE {
                s.chunk_requests.clear();
                continue;
            }
            // 届かなかったチャンクを頼み直す（1 秒ごと。session.rs retry_lost_chunks）
            if tick % 20 == 0 {
                s.retry_lost_chunks();
            }
            if s.chunk_requests.is_empty() || net.queued(id) > 1 << 20 {
                continue;
            }
            // 頼みの列は、いまの中心に近い順に並べ直す（高速で動くと、古い位置のまわりの頼みが先に並んだままになる）
            if s.chunk_requests.len() > per_tick {
                let (cx, cz) = s.center;
                s.chunk_requests.sort_by_key(|&(x, z)| (x - cx).pow(2) + (z - cz).pow(2));
            }
            let n = s.chunk_requests.len().min(per_tick);
            let take: Vec<(i32, i32)> = s.chunk_requests.drain(..n).collect();
            for (x, z) in take {
                if s.wants_chunk_in(s.dim, x, z) {
                    let _ = req_tx.send(Job::Chunk(id, s.dim, x, z, false));
                }
            }
        }
        // クライアントのキャッシュ（blobcache.rs）: 有効な人を読み出しのスレッドへ知らせ、頼まれた blob を返す
        for (&id, s) in sessions.iter_mut() {
            if s.blob_cache != karo_server::game::blobcache::is_on(id) {
                karo_server::game::blobcache::set(id, s.blob_cache);
            }
            for (miss, hit) in std::mem::take(&mut s.blob_status) {
                let (p, lost) = karo_server::game::blobcache::respond(id, &miss, &hit);
                if lost > 0 {
                    eprintln!("キャッシュ: {} に頼まれた blob {lost} 個を覚えていない（頼み {} 個）", s.identity.display_name, miss.len());
                }
                outbox.push(id, p);
            }
        }
        if tick % 200 == 0 {
            karo_server::game::blobcache::retain(|id| sessions.contains_key(&id));
            let rids: std::collections::HashSet<u64> = sessions.values().map(|s| s.runtime_id).collect();
            karo_server::game::players::equip_forget(|c, r| sessions.contains_key(&c) && rids.contains(&r));
        }
        if tick % 12000 == 0 && tick > 0 {
            karo_server::game::stall::log_sent_stats();
        }
        // SubChunkRequest（要求方式。送ってあるチャンクだけ返す）
        for (&id, s) in sessions.iter_mut() {
            for (dim, center, offs) in std::mem::take(&mut s.sub_requests) {
                let sent = offs.iter().map(|o| (center[0] + o[0] as i32, center[2] + o[2] as i32)).filter(|&(x, z)| s.wants_chunk_in(dim, x, z)).collect();
                let _ = req_tx.send(Job::Sub(id, dim, center, offs, sent));
            }
        }
        while let Ok((id, at, p)) = res_rx.try_recv() {
            if p.is_empty() {
                if let (Some((dim, x, z)), Some(s)) = (at, sessions.get_mut(&id)) {
                    s.chunk_lost(dim, x, z);
                }
                continue;
            }
            if sessions.get(&id).is_some_and(|s| at.is_none_or(|(dim, x, z)| s.wants_chunk_in(dim, x, z))) {
                outbox.push(id, p);
                if let (Some((dim, x, z)), Some(s)) = (at, sessions.get_mut(&id)) {
                    s.chunk_delivered(&shared, dim, x, z);
                }
            }
        }
        // client-side-chunk-generation-enabled=true: 届けたチャンクを SavedChunks で知らせる（BDS と同じくチャンクのあと）
        if shared.config.client_side_chunk_generation {
            for (&id, s) in sessions.iter_mut() {
                if let Some(p) = s.take_saved_publisher(&shared) {
                    outbox.push(id, p);
                }
            }
        }
        // 配る箱から各人の送る列へ（箱の Vec は空にして使い回す。いなくなった人の箱は捨てる）
        outbox.per_conn.retain(|id, body| match sessions.get_mut(id) {
            Some(s) => {
                // 送る列が空なら（ほとんどの回）写さずに入れ替える。12/7: 200 人で本体スレッドの約 13% がここの写し（memcpy と伸ばし直し）だった
                if s.out.is_empty() {
                    std::mem::swap(&mut s.out, body);
                } else {
                    s.out.extend_from_slice(body);
                }
                body.clear();
                // チャンクなどで大きくなった箱は持ち続けない（メモリ）
                if body.capacity() > 64 * 1024 {
                    *body = Vec::new();
                }
                true
            }
            None => false,
        });
        // 送る前の packetSend（ScriptAPI。購読が無ければすぐ戻る）
        if tick_advanced {
            karo_server::script::packet_send(&mut sessions, &shared, &mut outbox, &mut ents, &mut rng, tick);
        }
        // 溜まったものを送る（コマンドなどで自分の箱に入れたものも）
        if tick_advanced {
            for (&id, s) in sessions.iter_mut() {
                // gametest の SimulatedPlayer は送り先が無いので、縮めずに捨てる
                if id >= karo_server::script::host::sim1::SIM_BASE {
                    s.out.clear();
                    continue;
                }
                // 見る人ごとの見え方（karo.view。src/game/view.rs。上書きが無ければすぐ戻る）
                if s.state == State::InGame {
                    karo_server::game::view::filter(s);
                }
                if !s.out.is_empty() {
                    // プラグインが送る粒の名前を書き換える（plugins::rewrite_out。take_batch と同じ。12/19: 毎 tick の送りが通っていなかった）
                    if karo_server::plugins::active() {
                        if let Some(b) = karo_server::plugins::rewrite_out(s, &s.out) {
                            s.out = b;
                        }
                    }
                    // 固まる前に送ったものの記録（stall.rs。12/19: ここが take_batch を通らないので、記録が空のままだった）
                    if s.state == State::InGame {
                        karo_server::game::stall::sent_batch(s.runtime_id, &s.out);
                    }
                    // 次の tick も同じくらい溜まるので、同じ大きさで用意しておく（伸ばし直しを減らす）
                    let cap = s.out.len().min(64 * 1024);
                    encoder.encode(id, s.codec, std::mem::replace(&mut s.out, Vec::with_capacity(cap)));
                }
            }
        }
        encoder.drain(&mut net);
        net.flush();
        if tick_advanced {
            // Java の人は PlayerAuthInput を送らない（いつも「入力が来ない」になり、10 秒ごとに出て、全員が固まったかの数え方にも入っていた）
            for (&id, s) in sessions.iter().filter(|(id, _)| !karo_server::java::is_java(**id)) {
                karo_server::game::stall::watch(id, s, net.queued(id));
            }
            karo_server::game::stall::mass_check();
            if tick % 200 == 0 {
                // karo.view: いなくなった見る人・相手の上書きを忘れる
                karo_server::game::view::retain(
                    |rid| sessions.values().any(|s| s.runtime_id == rid && s.state == State::InGame),
                    |rid| sessions.values().any(|s| s.runtime_id == rid) || ents.mobs.list.get(&rid).is_some_and(|m| m.dead.is_none()) || ents.items.contains_key(&rid) || ents.proj(rid).is_some(),
                );
                karo_server::game::stall::retain(|id| sessions.contains_key(&id));
                karo_server::game::stall::retain_sent(|rid| sessions.values().any(|s| s.runtime_id == rid));
            }
        }
        let end = Instant::now();
        if let Some(s) = held.stat.as_mut().filter(|s| s.start.is_some()) {
            s.now += end.duration_since(busy_start);
            if tick_advanced {
                s.max = s.max.max(std::mem::take(&mut s.now));
            }
        }
        ps.send_us += end.duration_since(send_start).as_micros() as u64;
        ps.busy_us += end.duration_since(busy_start).as_micros() as u64;
        ps.main_cpu_us += karo_server::game::perf::thread_cpu_us().saturating_sub(cpu_start);
        if perf_stats && end.duration_since(ps.since) >= Duration::from_secs(10) {
            let secs = end.duration_since(ps.since).as_secs_f64();
            let players = sessions.values().filter(|s| s.state == State::InGame).count();
            let rss = karo_server::os::proc_status_kb("VmRSS:");
            let cpu = karo_server::os::process_cpu_secs();
            let t = ps.ticks.max(1) as f64;
            eprintln!(
                "重さ: {players} 人・モブ {} 体・TPS {:.1}・tick 平均 {:.2} ms 最大 {:.1} ms・パケット {:.2} ms/tick・送る {:.2} ms/tick・本体スレッド {:.0}%（CPU {:.2} ms/tick）・CPU 全体 {:.0}%・回った {}/秒・RSS {} MB",
                ents.mobs.list.len(),
                ps.ticks as f64 / secs,
                ps.work_us as f64 / t / 1000.0,
                ps.tick_max_us as f64 / 1000.0,
                ps.packets_us as f64 / t / 1000.0,
                ps.send_us as f64 / t / 1000.0,
                ps.busy_us as f64 / secs / 1e4,
                ps.main_cpu_us as f64 / t / 1000.0,
                (cpu - ps.cpu) / secs * 100.0,
                (ps.loops as f64 / secs) as u64,
                rss / 1024
            );
            let (raw, outb) = (karo_server::proto::batch::RAW_BYTES.swap(0, std::sync::atomic::Ordering::Relaxed), karo_server::proto::batch::OUT_BYTES.swap(0, std::sync::atomic::Ordering::Relaxed));
            let phases: Vec<String> = karo_server::game::perf::take_phase_sums().iter().filter(|p| p.1 / t >= 0.05).map(|(n, ms)| format!("{n} {:.2}", ms / t)).collect();
            eprintln!("重さ: 送った量 {:.2} MB/秒（圧縮前 {:.2} MB/秒）・tick の内訳 ms/tick: {}", outb as f64 / secs / 1e6, raw as f64 / secs / 1e6, phases.join("・"));
            if karo_server::world::source::lock_stats::on() {
                let v = karo_server::world::source::lock_stats::take();
                let (wm, hm): (u64, u64) = v.iter().filter(|x| x.1).fold((0, 0), |a, x| (a.0 + x.3, a.1 + x.4));
                let (wo, ho): (u64, u64) = v.iter().filter(|x| !x.1).fold((0, 0), |a, x| (a.0 + x.3, a.1 + x.4));
                let top: Vec<String> = v.iter().take(8).map(|x| format!("{}{} {}回 待ち{:.1}ms 持ち{:.1}ms", x.0, if x.1 { "(本体)" } else { "" }, x.2, x.3 as f64 / 1000.0, x.4 as f64 / 1000.0)).collect();
                eprintln!("重さ: ワールドの錠 10 秒で 本体 待ち {:.0} ms・持ち {:.0} ms／ほか 待ち {:.0} ms・持ち {:.0} ms・多い所 {}", wm as f64 / 1000.0, hm as f64 / 1000.0, wo as f64 / 1000.0, ho as f64 / 1000.0, top.join("・"));
            }
            {
                use std::sync::atomic::Ordering::Relaxed;
                use karo_server::world::xray::{STAT_CHUNKS, STAT_HIDDEN, STAT_NS, STAT_SEAM};
                let (n, ns, h) = (STAT_CHUNKS.swap(0, Relaxed), STAT_NS.swap(0, Relaxed), STAT_HIDDEN.swap(0, Relaxed));
                if n > 0 {
                    eprintln!("重さ: アンチ X-ray {n} チャンク・平均 {:.1} µs・隠した鉱石 {h}（読み出しのスレッド）", ns as f64 / n as f64 / 1000.0);
                }
                let [n, ns, h, tns] = STAT_SEAM.each_ref().map(|s| s.swap(0, Relaxed));
                if n > 0 {
                    eprintln!("重さ: アンチ X-ray の境 新しいチャンク {n}・平均 {:.1} µs（作るスレッド）・開いていた鉱石 {h}・知らせる {:.3} ms/tick", ns as f64 / n as f64 / 1000.0, tns as f64 / t / 1e6);
                }
            }
            let [n, cells, skips, ns, max] = karo_server::world::backfill::take_stats();
            if n > 0 {
                eprintln!("重さ: 鉱石のあと足し {n} チャンク・平均 {:.2} ms・最長 {:.2} ms・足した {cells}・飛ばした {skips}", ns as f64 / n as f64 / 1e6, max as f64 / 1e6);
            }
            if let Some(w) = shared.world() {
                let (cn, cb, en, eb, rn) = w.mem_stats();
                eprintln!("重さ: チャンクの写し {cn} 個 {:.1} MB・作った/変えたチャンク {en} 個 {:.1} MB・開いたリージョン {rn}", cb as f64 / 1e6, eb as f64 / 1e6);
            }
            ps = PerfStats { cpu, ..Default::default() };
        }
    }
}

/// 本体の回りの計測（KARO_PERF_STATS）
struct PerfStats {
    since: Instant,
    loops: u64,
    ticks: u64,
    packets_us: u64,
    work_us: u64,
    tick_max_us: u64,
    send_us: u64,
    busy_us: u64,
    /// 本体スレッドが本当に使った CPU（µs）。壁の時間との差は CPU の順番待ち
    main_cpu_us: u64,
    cpu: f64,
}

impl Default for PerfStats {
    fn default() -> Self {
        PerfStats { since: Instant::now(), loops: 0, ticks: 0, packets_us: 0, work_us: 0, tick_max_us: 0, send_us: 0, busy_us: 0, main_cpu_us: 0, cpu: 0.0 }
    }
}

/// まとめの圧縮をするスレッド（接続ごとに決まった 1 本へ頼むので、同じ人への順番は変わらない）。
/// 本体は頼むだけで待たず、できたものを次の回で送る。圧縮しないもの（ログインの途中の返事）も同じ列に並べる。
struct Encoder {
    txs: Vec<mpsc::Sender<(ConnId, EncodeJob)>>,
    rx: mpsc::Receiver<(ConnId, Vec<u8>)>,
    /// 頼んで、まだ受け取っていない数
    pending: usize,
}

enum EncodeJob {
    Encode(karo_server::proto::batch::BatchCodec, Vec<u8>),
    Raw(Vec<u8>),
}

impl Encoder {
    fn new() -> Self {
        let n = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2).clamp(2, 4);
        let (rtx, rx) = mpsc::channel();
        let txs = (0..n)
            .map(|_| {
                let (tx, jrx) = mpsc::channel::<(ConnId, EncodeJob)>();
                let rtx = rtx.clone();
                std::thread::spawn(move || {
                    for (id, job) in jrx {
                        let b = match job {
                            EncodeJob::Encode(c, o) => c.encode_body(&o),
                            EncodeJob::Raw(b) => b,
                        };
                        if rtx.send((id, b)).is_err() {
                            return;
                        }
                    }
                });
                tx
            })
            .collect();
        Encoder { txs, rx, pending: 0 }
    }
    fn submit(&mut self, id: ConnId, job: EncodeJob) {
        let n = self.txs.len();
        if self.txs[(id as usize) % n].send((id, job)).is_ok() {
            self.pending += 1;
        }
    }
    fn encode(&mut self, id: ConnId, codec: karo_server::proto::batch::BatchCodec, packets: Vec<u8>) {
        self.submit(id, EncodeJob::Encode(codec, packets));
    }
    fn raw(&mut self, id: ConnId, b: Vec<u8>) {
        self.submit(id, EncodeJob::Raw(b));
    }
    /// できたものを送る（待たない）
    fn drain(&mut self, net: &mut Net) {
        while let Ok((id, b)) = self.rx.try_recv() {
            self.pending -= 1;
            net.send(id, &b);
        }
    }
    /// 頼んだものができるのを待って捨てる（入口との接続が切れたとき）
    fn discard(&mut self) {
        while self.pending > 0 {
            if self.rx.recv().is_err() {
                break;
            }
            self.pending -= 1;
        }
    }
    /// 頼んだものを全部送る（止める・入れ替えの前）
    fn finish(&mut self, net: &mut Net) {
        while self.pending > 0 {
            let Ok((id, b)) = self.rx.recv() else { break };
            self.pending -= 1;
            net.send(id, &b);
        }
        net.flush();
    }
}

/// 引き継いだ人ごとの、まだ扱っていない包み。前の本体が扱わなかった分・入口の取り置き・そのあと届いた分の順に、1 回りに 1 つずつ扱う。
/// 1 回りでは動きがその場で進み、置く・壊す・触るは回りの終わりに今の位置で確かめるので、まとめて扱うと、
/// 入れ替えの間（本番で 9 秒ほど）に歩きながらした分が、最後にいる所からは届かないと断られる
#[derive(Default)]
struct Held {
    /// 引き継ぎのファイルにあった分。その人の Resume を待つ
    left: HashMap<ConnId, Vec<karo_server::gate::Left>>,
    line: HashMap<ConnId, Line>,
    /// 起動のあと、たまっていた分を扱い終えるまで（ログ用）
    stat: Option<HeldStat>,
}

struct Line {
    /// 引き継いだ tick
    from: u64,
    q: VecDeque<Ev>,
    /// いまの tick と、その間に扱った数（None = まだ始めていない）
    done: Option<(u64, u32)>,
}

#[derive(Default)]
struct HeldStat {
    start: Option<Instant>,
    n: usize,
    /// いまの tick・いちばん長い tick に、本体が使った時間
    now: Duration,
    max: Duration,
}

impl Held {
    /// 始めるまでの tick。入った出来事（playerSpawn など）がスクリプトに届いてからにする（BDS では、入る前の人は何もできない）
    const START: u64 = 2;
    /// 1 人が 1 tick に扱う数（1 つがクライアントの 1 tick ぶん。入れ替えの 10 秒を 1 秒で扱う）。
    /// 一度に扱うと、その tick が長くなり、続いた長さで見る動きの検査も効かない
    const PER_TICK: u32 = 10;
    /// これだけたっても残る分は、まとめて扱う（tick）
    const MAX: u64 = 200;

    /// この tick にまだ扱える分があるか
    fn busy(&self, tick: u64) -> bool {
        self.line.values().any(|l| !l.q.is_empty() && tick >= l.from + Self::START && l.done.is_none_or(|(t, n)| t != tick || n < Self::PER_TICK))
    }

    /// 届いた分を並べ、この回りで扱う分を返す
    fn pace(&mut self, evs: Vec<Ev>, tick: u64) -> Vec<Ev> {
        let empty = self.line.values().all(|l| l.q.is_empty());
        if let Some(HeldStat { start: Some(at), n, now, max }) = self.stat.take_if(|s| s.start.is_some() && empty) {
            eprintln!("karo-server: 入れ替えの間の操作 {n} 個を {} ms で扱った（1 tick の最長 {:.1} ms）", at.elapsed().as_millis(), now.max(max).as_secs_f64() * 1e3);
        }
        let mut out = Vec::with_capacity(evs.len());
        for e in evs {
            match &e {
                Ev::Net(NetEvent::Packet(id, _)) => {
                    if let Some(l) = self.line.get_mut(id) {
                        l.q.push_back(e);
                        continue;
                    }
                }
                // 抜けた・入り直した: 残りを先に扱う
                Ev::Net(NetEvent::Disconnected(id, _)) | Ev::Resume(id, _) => out.extend(self.line.remove(id).into_iter().flat_map(|l| l.q)),
                Ev::GateLost => out.extend(self.line.drain().flat_map(|(_, l)| l.q)),
                _ => {}
            }
            if let Ev::Resume(id, _) = &e {
                let q = self.left.remove(id).unwrap_or_default().into_iter().map(|l| Ev::Gap(l.id, l.closed_done, l.data)).collect();
                self.line.insert(*id, Line { from: tick, q, done: None });
                if tick < Self::MAX {
                    self.stat.get_or_insert_default();
                }
            }
            out.push(e);
        }
        let before = out.len();
        // 空になっても 2 秒は並べる（入口の取り置きは Resume に続けて来る）
        self.line.retain(|_, l| {
            if tick < l.from + Self::START {
                return true;
            }
            let (t, n) = l.done.get_or_insert_with(|| {
                // ここまでに届いていたのは、入れ替えの間の分
                for e in &mut l.q {
                    if let Ev::Net(NetEvent::Packet(id, d)) = e {
                        *e = Ev::Gap(*id, false, std::mem::take(d));
                    }
                }
                (tick, 0)
            });
            if *t != tick {
                (*t, *n) = (tick, 0);
            }
            let k = if tick >= l.from + Self::MAX { l.q.len() } else { l.q.len().min((*n < Self::PER_TICK) as usize) };
            *n += k as u32;
            out.extend(l.q.drain(..k));
            !l.q.is_empty() || tick < l.from + 40
        });
        if let Some(s) = self.stat.as_mut().filter(|_| out.len() > before) {
            s.start.get_or_insert_with(Instant::now);
            s.n += out.len() - before;
        }
        out
    }
}

/// 入れ替えの前にこちらから閉じた画面の「閉じた」が、もう届いていれば返事をする（返事が無いと、クライアントは次の画面を出さない）。
/// まだの分は、入口が取っておいた「閉じた」と、引き継いだ番号（Stash::closed）で次の本体が返事をする。
/// 一緒に届いていた動き・設置・文字は、この本体ではもう扱えないので、次の本体へ渡す（返す値）
fn answer_closed(net: &mut Net, sessions: &mut HashMap<ConnId, Session>, shared: &Arc<Shared>) -> Vec<karo_server::gate::Left> {
    for s in sessions.values_mut() {
        s.leaving = true;
    }
    let mut left = vec![];
    for ev in net.poll(Duration::ZERO) {
        // 抜けた・入ってきたは見ない: 入口が覚えていて、次の本体がつないだときに片付く
        let Ev::Net(NetEvent::Packet(id, data)) = ev else { continue };
        let Some(s) = sessions.get_mut(&id).filter(|s| s.state == State::InGame) else { continue };
        for b in s.handle_batch(shared, &data) {
            net.send(id, &b);
        }
        if let Some(b) = s.take_batch() {
            net.send(id, &b);
        }
        left.push(karo_server::gate::Left { id, closed_done: true, data });
    }
    left
}

/// 本体を入れ替える: 引き継ぎを入口に預け、クライアントからほかの人と物を消し、全部保存して、新しい本体へ exec する。
fn detach_and_exec(net: &mut Net, sessions: &mut HashMap<ConnId, Session>, shared: &Arc<Shared>, ents: &mut karo_server::game::entities::Entities, tickers: &mut [karo_server::game::ticking::Ticker], handoff_ents: &std::path::Path, outbox: &mut karo_server::game::players::Outbox, rng: &mut karo_server::game::items::Rng) {
    let t = Instant::now();
    eprintln!("karo-server: 入れ替えを始める（{} 人）", sessions.len());
    let ids = ents.all_ids();
    let others: Vec<(u64, [u8; 16])> = sessions.values().filter(|s| s.state == State::InGame).map(|s| (s.runtime_id, s.uuid)).collect();
    for (&id, s) in sessions.iter_mut() {
        if s.handed_over {
            // 同じ人の新しい接続がもうある: 次の本体へ引き継がない
            net.disconnect(id);
            continue;
        }
        if s.stash(shared).is_none() {
            // ログインの途中の人は入口が切る
            continue;
        }
        // karo.display のボスバー（仮の slime）・仮の目的・仮の NPC と、ほかのボスバーも消す。新しい本体は覚えていないので、
        // 残すとアドオンが出し直した分と 2 本重なる（#1578 12/20 ゲートの「この階の討伐」）。
        // 12/21 運営「ボスバーが出ている状態で入れ替えるとボスバーが増殖する」: 前はボス（エンティティ）を RemoveActor で
        // 消したあとにバーを消していて、クライアントは消えたエンティティのバーの「消す」を受け付けず、入れ替えのたびに 1 本ずつ残った。
        // バーを先に消す（ロード画面なしの移動 moving::depart と同じ順）
        for p in karo_server::script::kdisplay::detach_packets(s.runtime_id) {
            s.queue(p);
        }
        for p in karo_server::game::moving::detach_boss_packets(id) {
            s.queue(p);
        }
        // 次の本体が出し直すので、ほかの人・落ちている物を消しておく
        for &(rid, uuid) in &others {
            if rid != s.runtime_id {
                s.queue(karo_server::proto::packets::remove_actor(rid as i64));
            }
            s.queue(karo_server::proto::packets::player_list_remove(&[uuid]));
        }
        for &rid in &ids {
            s.queue(karo_server::proto::packets::remove_actor(rid as i64));
        }
        // PrimitiveShapesManager の浮かぶ文字（TextPrimitive）。新しい本体は番号を 1 から数え直すので、残すと消せなくなる（12/21）
        for p in karo_server::script::host::shape_clear_packets() {
            s.queue(p);
        }
        if let Some(b) = s.take_batch() {
            net.send(id, &b);
        }
    }
    net.flush();
    let mut left = answer_closed(net, sessions, shared);
    for (&id, s) in sessions.iter() {
        if let Some(st) = s.stash(shared) {
            net.stash(id, &st);
        }
    }
    // 送る物はここまで。入口にはここで知らせ、このあと届いた物（画面の「閉じた」・動き）を次の本体のために取っておいてもらう。
    // 前は保存のあとに知らせていて、保存している間（Earth で 0.4〜0.7 秒）に届いた物がなくなっていた
    if let Net::Gate { c, .. } = net {
        c.send(karo_server::gate::DETACH, 0, &[]);
        c.flush();
    }
    let told = Instant::now();
    let gave = t.elapsed();
    // ここから下は保存だけ（時間がかかっても、その間に届いた物は入口が取っておく）。
    // 止めるときと同じく、モブ（絵画・防具立て・村人など）と予約の tick もチャンクへ書く。
    // 書いていなかったので、入れ替えのたびに読み込み中のチャンクのモブ・絵画が消えていた（12/7 実機）
    // 動いている途中のピストンを先に終わらせる（その分の変化も、残りの変化として書く）
    karo_server::game::redstone::flush_all(shared);
    // ピストンが壊した物は、下の save_all より前に落とす（ブロックと同じ保存に入れる）
    karo_server::game::redstone::drop_broken(sessions, shared, outbox, ents, rng);
    for (d, t) in tickers.iter_mut().enumerate().filter(|(d, _)| karo_server::game::dim::slot_used(*d)) {
        let _dim = karo_server::game::dim::enter(karo_server::game::dim::of_slot(d));
        karo_server::game::ticking::flush_all(t, shared);
    }
    ents.mobs.save_all(shared, &ents.items);
    for s in sessions.values() {
        s.save_data(shared);
    }
    karo_server::game::session::player_io::wait();
    let people = t.elapsed();
    karo_server::game::blocks::flush_all(shared);
    // 動的プロパティ（敵のハンター HP・級・ゲートの ID など）も書き終えてから exec する（script::save_now）
    karo_server::script::save_now(ents);
    let script = t.elapsed();
    shared.ws.save_hold.store(false, std::sync::atomic::Ordering::SeqCst);
    save_world(shared);
    let world = t.elapsed();
    // 入口が知らせを読むまでの間に送ってきた分も、次の本体へ渡す（保存の間も受け取る糸が読んでいる）
    let saved = Instant::now();
    while saved.elapsed() < Duration::from_secs(1) {
        let evs = net.poll(Duration::from_millis(50).saturating_sub(told.elapsed()).max(Duration::from_millis(5)));
        if evs.is_empty() && told.elapsed() >= Duration::from_millis(50) {
            break;
        }
        for ev in evs {
            if let Ev::Net(NetEvent::Packet(id, data)) = ev
                && sessions.get(&id).is_some_and(|s| s.state == State::InGame && !s.handed_over)
            {
                left.push(karo_server::gate::Left { id, closed_done: false, data });
            }
        }
    }
    match ents.handoff_save(handoff_ents, shared, true, &left) {
        Ok(n) => eprintln!("karo-server: 落ちている物など {n} 個・まだ扱っていない操作 {} 個を次の本体へ", left.len()),
        Err(e) => eprintln!("karo-server: 落ちている物を書けない: {e}"),
    }
    let all = t.elapsed();
    eprintln!(
        "karo-server: 保存まで {all:?}（引き継ぎ {gave:?}・人 {:?}・動的プロパティ {:?}・ワールド {:?}・物 {:?}）。新しい本体を起こす",
        people - gave,
        script - people,
        world - script,
        all - world
    );
    // ディスク上の本体（入れ替えたファイル）を同じ引数・環境で起こし直す。PID は変わらない（systemd から見て同じ）
    // 起動時に決めた場所（argv[0] が / の無い名前でも PATH を探さない）。argv[0] はそのまま（ps の名前を変えない）
    let exe = EXE.get().cloned().unwrap_or_else(exe_path);
    #[cfg(unix)]
    let err = {
        let mut cmd = std::process::Command::new(&exe);
        std::os::unix::process::CommandExt::arg0(&mut cmd, std::env::args_os().next().unwrap_or_default());
        std::os::unix::process::CommandExt::exec(cmd.args(std::env::args_os().skip(1)))
    };
    // Windows では入れ替えを使わない（RELOAD を立てる信号が無い）
    #[cfg(not(unix))]
    let err = std::io::Error::other("Windows では本体の入れ替えは使えない");
    eprintln!("karo-server: exec できない（{}）: {err}。止まる", exe.display());
    std::process::exit(1);
}

use karo_server::game::world_state::save_nudge;

/// /save hold の写しを書く（保存のスレッド。tick は止めない）。書き終えたら save query が一覧を返す
fn hold_write(shared: &Shared) {
    let t = Instant::now();
    eprintln!("save hold: 書き始め");
    karo_server::game::session::player_io::wait();
    karo_server::script::store::wait_written();
    shared.ws.save(&shared.body, shared.time.load(std::sync::atomic::Ordering::Relaxed));
    karo_server::game::maps::save_forced(shared);
    let mut ok = true;
    if let Some(w) = shared.world_in(0) {
        if let Err(e) = w.save() {
            eprintln!("save hold: 保存に失敗: {e}");
            ok = false;
        }
        // 保存のあいだに変わったチャンク（tick は動いている）は写しに入らない。BDS も hold を受けた時点までの中身
    }
    if ok {
        karo_server::game::mobs::hanging::flush_taken();
    }
    let root = shared.players_dir.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    let files = karo_server::game::commands::hold_file_list(&root);
    let n = files.len();
    *shared.ws.hold_files.lock().unwrap() = files;
    // resume が先に来ていたら（0）そのまま
    let _ = shared.ws.hold_state.compare_exchange(1, if ok { 2 } else { 3 }, std::sync::atomic::Ordering::SeqCst, std::sync::atomic::Ordering::SeqCst);
    eprintln!("save hold: 写してよい（ファイル {n} 個・{:?}）", t.elapsed());
}

fn save_world(shared: &Shared) {
    // /save hold 中は書かない（写しを取っている間）
    if shared.ws.save_hold.load(std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let t0 = Instant::now();
    shared.ws.save(&shared.body, shared.time.load(std::sync::atomic::Ordering::Relaxed));
    karo_server::game::maps::save(shared);
    karo_server::game::lodestone::save(shared);
    if t0.elapsed() > Duration::from_secs(1) {
        eprintln!("保存: 状態と地図に {:?}（ディスクが遅い。save hold はこのあとになる）", t0.elapsed());
    }
    // 保存は全部の次元で共通（どの見方からでも全部書く）
    if let Some(w) = shared.world_in(0) {
        if w.dirty() > 0 {
            let t = Instant::now();
            match w.save() {
                Ok(n) => eprintln!("保存: チャンク {n} 個 {:?}", t.elapsed()),
                Err(e) => {
                    eprintln!("保存に失敗: {e}");
                    return;
                }
            }
        }
    }
    // チャンクを書けたあとで、取り込んだ BDS の絵画の一覧を書く
    karo_server::game::mobs::hanging::flush_taken();
}

/// どのワールドを開くかを決めて、KARO_WORLD に入れる（ほかの所は KARO_WORLD を読む）。
/// - KARO_WORLD=none: ワールドなし（平らな地面。試験用）
/// - KARO_WORLD=<フォルダ>: そこ（今までどおり）
/// - 無ければ BDS と同じく <KARO_ROOT>/worlds/<level-name>:
///   - KWF なら（kwf.json がある）そのまま開く
///   - BDS のワールドなら（db/ がある）初回だけ KWF に変えて、同じフォルダに置く（db/ は消さずに残す）
///   - 無い・空なら、新しいワールドを作る（地形は出現地点のまわりから生成）
fn resolve_world(root: &std::path::Path, config: &karo_server::config::Config) {
    use karo_server::world::kwf;
    let set = |p: &std::path::Path| unsafe { std::env::set_var("KARO_WORLD", p) };
    let wp = match std::env::var("KARO_WORLD") {
        Ok(v) if v == "none" => {
            unsafe { std::env::remove_var("KARO_WORLD") };
            return;
        }
        Ok(v) if !v.is_empty() => std::path::PathBuf::from(v),
        _ => {
            let name = config.props.get("level-name").cloned().filter(|n| !n.trim().is_empty()).unwrap_or_else(|| "Bedrock level".into());
            root.join("worlds").join(name)
        }
    };
    let name = config.props.get("level-name").cloned().unwrap_or_else(|| "Bedrock level".into());
    if kwf::is_world(&wp) {
        set(&wp);
        return;
    }
    if wp.join("db").is_dir() {
        // BDS のワールド → KWF（karo-world import を使う。本体と同じフォルダにある）
        eprintln!("BDS のワールドを KDS の形式（KWF）に変える: {}（初回だけ。db/ は残す）", wp.display());
        let tmp = wp.join(".kds-import");
        let _ = std::fs::remove_dir_all(&tmp);
        let exe = EXE.get().cloned().unwrap_or_default();
        let tool = exe.parent().map(|d| d.join(if cfg!(windows) { "karo-world.exe" } else { "karo-world" })).unwrap_or_default();
        let ok = std::process::Command::new(&tool).arg("import").arg(wp.join("db")).arg(&tmp).status().map(|s| s.success()).unwrap_or(false);
        if !ok {
            panic!("ワールドを変えられない（{} import {} {}）。karo-world が本体と同じフォルダにあるか確かめる", tool.display(), wp.join("db").display(), tmp.display());
        }
        // 出来たもの（kwf.json・globals.kwg・region/ など）を、ワールドのフォルダへ移す。level.dat は元のものを使う
        let mut moved = vec![];
        for e in std::fs::read_dir(&tmp).expect("変えたワールドを読めない").flatten() {
            let n = e.file_name();
            if n == "level.dat" {
                continue;
            }
            let to = wp.join(&n);
            if to.exists() {
                panic!("{} がもうあるので、変えたワールドを置けない（{} に残してある）", to.display(), tmp.display());
            }
            moved.push(n);
        }
        // kwf.json を最後に置く（途中で止まっても、次の起動でやり直せる）
        moved.sort_by_key(|n| n == "kwf.json");
        for n in moved {
            std::fs::rename(tmp.join(&n), wp.join(&n)).expect("変えたワールドを移せない");
        }
        let _ = std::fs::remove_dir_all(&tmp);
        set(&wp);
        return;
    }
    let empty = !wp.exists() || (wp.is_dir() && std::fs::read_dir(&wp).map(|mut d| d.next().is_none()).unwrap_or(false));
    if !empty {
        panic!("{} は KDS のワールドでも BDS のワールドでもない（kwf.json も db/ も無い）", wp.display());
    }
    let seed = if config.props.get("level-seed").is_some_and(|s| !s.trim().is_empty()) {
        config.level_seed
    } else {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        (t.as_nanos() as i64 ^ ((std::process::id() as i64) << 32)) as i32 as i64
    };
    if let Some(p) = wp.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    match kwf::create_new(&wp, &name, seed, config.gamemode, config.difficulty) {
        Ok(()) => eprintln!("新しいワールドを作った: {}（{name}・シード {seed}）", wp.display()),
        Err(e) => panic!("新しいワールドを作れない（{}）: {e}", wp.display()),
    }
    set(&wp);
}
