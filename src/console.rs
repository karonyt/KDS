//! BDS と同じ運用の口（12/8）: 標準入力のコンソールと、BDS 1.26.66 と同じ形のログ。
//!
//! 外の道具（bds_enhancer・systemd の ExecStop・bds-safestop.sh・Ops パネル・見張り）は BDS の標準出力の行を読み、
//! 標準入力（tmux の send-keys）へコマンドを打つ。道具の側は直さず、こちらを BDS に合わせる。
//!
//! - KARO_LOG_STYLE=bds（既定）: 標準出力へ `[YYYY-MM-DD HH:MM:SS:mmm INFO] …` の形で書く。最初の行だけ
//!   `NO LOG FILE! - ` が付く（BDS をパイプにつないだときと同じ）。karo 自身の診断（eprintln!）は標準エラーを
//!   パイプで受けて `[時刻 INFO] [karo] …` にして同じ標準出力へ流す（BDS の形を壊さない）。
//! - KARO_LOG_STYLE=karo: 今までどおり標準エラーへ日本語のログ。BDS の出来事の行（Player connected など）は出さない。
//!   コンソールの返事は、どちらの形でも標準出力へ BDS の形で出す（スクリプトの出力は今までどおり標準エラー）。
//!
//! 行の文字・順は BDS 1.26.66.1 をパイプで起こし、同じコマンドを打って撮ったものに合わせた
//! （撮り方は docs/console.md）。

use crate::game::cmd_parse::Args;
use crate::game::commands::{self, Ctx, Ent, Out, W};
use crate::game::entities::Entities;
use crate::game::items::Rng;
use crate::game::players::Outbox;
use crate::game::session::{Session, Shared};
use crate::nethernet::server::ConnId;
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::sync::atomic::Ordering;
use std::sync::{Mutex, OnceLock, mpsc};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    Info,
    Warn,
    Error,
}

impl Level {
    fn tag(self) -> &'static str {
        match self {
            Level::Info => "INFO",
            Level::Warn => "WARN",
            Level::Error => "ERROR",
        }
    }
}

static KDS_LOG: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
/// KDS 独自のログを出すか（0 = まだ読んでいない・1 = 出さない・2 = 出す）。server.properties を読んだあと refresh_kds_log で読み直す
pub fn kds_log() -> bool {
    match KDS_LOG.load(Ordering::Relaxed) {
        0 => refresh_kds_log(),
        v => v == 2,
    }
}
pub fn refresh_kds_log() -> bool {
    let on = std::env::var("KARO_KDS_LOG").map(|v| matches!(v.trim(), "true" | "1" | "on" | "yes")).unwrap_or(false);
    KDS_LOG.store(if on { 2 } else { 1 }, Ordering::Relaxed);
    on
}
/// この 1 行を出すか（オフでも、失敗・誤り・エラー・パニック・待ち受け・ログイン（login: と入る前に切った理由）の行は出す。
/// 12/18 #1570: 特定の人だけ入れない件で、ロビーにも Earth にも断った理由が残っていなかった）
pub fn kds_log_line(s: &str) -> bool {
    kds_log() || ["失敗", "誤り", "エラー", "error", "Error", "panic", "待ち受け", "login: ", "入る前に切った", "閉じる conn=", "nethernet: ", "固まる前に送ったもの", "同時に固まった"].iter().any(|k| s.contains(k))
}

/// BDS の形でログを書くか（KARO_LOG_STYLE=karo のときだけ今までの形）
pub fn bds() -> bool {
    static B: OnceLock<bool> = OnceLock::new();
    *B.get_or_init(|| std::env::var("KARO_LOG_STYLE").map(|v| v.trim() != "karo").unwrap_or(true))
}

/// 標準出力（fd 1 を写したもの。1 回の書き込みを 1 回の write にして、スレッドの間で行が混ざらないように）
static OUT: Mutex<Option<std::fs::File>> = Mutex::new(None);

fn write_out(s: &str) {
    let mut g = OUT.lock().unwrap_or_else(|e| e.into_inner());
    match g.as_mut() {
        Some(f) => {
            let _ = f.write_all(s.as_bytes());
        }
        None => {
            let mut o = std::io::stdout().lock();
            let _ = o.write_all(s.as_bytes());
            let _ = o.flush();
        }
    }
}

/// 時刻（BDS と同じ「2026-12-08 14:45:29:573」。その機の地方時）
pub fn stamp() -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let (y, mo, d, h, mi, s) = crate::os::local_time(now.as_secs() as i64);
    format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}:{:03}", now.subsec_millis())
}

/// 1 件を BDS の形で書く（msg に改行があればそのまま。BDS も複数行の 1 件をそのまま出す）
pub fn log(level: Level, msg: &str) {
    write_out(&format!("[{} {}] {msg}\n", stamp(), level.tag()));
    // ファイルには karo 自身の診断（[karo] の行）を入れない（BDS のログと同じ中身にする）。誤り・パニックだけは入れる
    if !msg.starts_with("[karo]") || level != Level::Info {
        logfile::write(level, msg);
    }
}

/// 12/19 ログのファイル（BDS＋endstone の logs/latest.log と同じ形）。
///
/// KDS は標準出力（tmux の画面）にしか書いていなかったので、12/13 に Earth を KDS へ替えてから、ログのファイルを読む道具
/// （日報の「遊んだ人」・新規・端末・カジノ・アンケート）が全部 0 になっていた。BDS の頃と同じ形・同じ置き場で書く:
/// - `logs/latest.log` に `[HH:MM:SS] [Server/INFO]: 文`（警告は WARNING、誤りは ERROR。複数行は 1 行ずつ頭を付ける）
/// - 入った・抜けたは endstone と同じ `名前 joined the game` / `名前 left the game` も書く（画面には出さない）
/// - 日付が変わったら、前の日の分を `YYYY-MM-DD-N.log.gz` にする（N は空いている番号）。入れ替えで 2 つの本体が
///   同時に書いても、片方だけがまとめる（logs/.latest.lock の flock の中で、latest.log の最後に書いた日を見る）
/// - KARO_LOG_FILE で置き場を変えられる（`off` で書かない）。BDS の形のとき（KARO_LOG_STYLE が karo でない）だけ
pub mod logfile {
    use super::Level;
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    struct State {
        path: PathBuf,
        file: Option<std::fs::File>,
        day: (i32, i32, i32),
        off: bool,
    }
    static S: Mutex<Option<State>> = Mutex::new(None);

    fn local(secs: i64) -> (i32, i32, i32, i32, i32, i32) {
        crate::os::local_time(secs)
    }
    fn now_secs() -> i64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
    }

    /// 1 件を書く文字（`[HH:MM:SS] [Server/INFO]: 文` を行ごとに。末尾の空の行は書かない）
    pub fn format(h: i32, mi: i32, se: i32, level: Level, msg: &str) -> String {
        let tag = match level {
            Level::Info => "INFO",
            Level::Warn => "WARNING",
            Level::Error => "ERROR",
        };
        let mut out = String::new();
        for line in msg.trim_end_matches(['\n', '\r']).split('\n') {
            out.push_str(&format!("[{h:02}:{mi:02}:{se:02}] [Server/{tag}]: {}\n", line.trim_end_matches('\r')));
        }
        out
    }

    /// 前の日の latest.log をまとめる（同じ日なら何もしない）。lock の中で呼ぶ
    pub fn rotate(path: &Path, today: (i32, i32, i32)) {
        let Ok(meta) = std::fs::metadata(path) else { return };
        if meta.len() == 0 {
            return;
        }
        let mt = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0);
        let (y, m, d, ..) = local(mt);
        if (y, m, d) == today {
            return;
        }
        let dir = path.parent().unwrap_or(Path::new("."));
        let mut n = 1;
        let base = loop {
            let b = dir.join(format!("{y:04}-{m:02}-{d:02}-{n}.log"));
            let gz = dir.join(format!("{y:04}-{m:02}-{d:02}-{n}.log.gz"));
            if !b.exists() && !gz.exists() {
                break b;
            }
            n += 1;
        };
        if std::fs::rename(path, &base).is_err() {
            return;
        }
        // 縮めるのは別のスレッドで（本線を止めない）。縮め終わってから元を消す
        let _ = std::thread::Builder::new().name("karo-logzip".into()).spawn(move || {
            let gz = base.with_extension("log.gz");
            let tmp = base.with_extension("log.gz.tmp");
            let ok = (|| -> std::io::Result<()> {
                let mut r = std::fs::File::open(&base)?;
                let mut e = flate2::write::GzEncoder::new(std::fs::File::create(&tmp)?, flate2::Compression::default());
                std::io::copy(&mut r, &mut e)?;
                e.finish()?.sync_all()?;
                std::fs::rename(&tmp, &gz)
            })();
            if ok.is_ok() {
                let _ = std::fs::remove_file(&base);
            } else {
                let _ = std::fs::remove_file(&tmp);
            }
        });
    }

    fn open(st: &mut State, today: (i32, i32, i32)) {
        let dir = st.path.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
        let _ = std::fs::create_dir_all(&dir);
        // 入れ替えの間は 2 つの本体が書くので、まとめるのは flock の中で 1 つだけ
        let lock = std::fs::OpenOptions::new().create(true).append(true).open(dir.join(".latest.lock")).ok();
        #[cfg(unix)]
        if let Some(l) = &lock {
            use std::os::fd::AsRawFd;
            // SAFETY: 開いている fd に flock するだけ。閉じると外れる
            unsafe { libc::flock(l.as_raw_fd(), libc::LOCK_EX) };
        }
        rotate(&st.path, today);
        st.file = std::fs::OpenOptions::new().create(true).append(true).open(&st.path).ok();
        st.day = today;
        drop(lock);
    }

    pub fn write(level: Level, msg: &str) {
        let mut g = S.lock().unwrap_or_else(|e| e.into_inner());
        let st = g.get_or_insert_with(|| {
            let v = std::env::var("KARO_LOG_FILE").unwrap_or_default();
            let off = !super::bds() || matches!(v.trim(), "off" | "0" | "false" | "no");
            State { path: PathBuf::from(if v.trim().is_empty() || off { "logs/latest.log" } else { v.trim() }), file: None, day: (0, 0, 0), off }
        });
        if st.off {
            return;
        }
        let (y, m, d, h, mi, se) = local(now_secs());
        if st.file.is_none() || st.day != (y, m, d) {
            open(st, (y, m, d));
        }
        if let Some(f) = st.file.as_mut() {
            let _ = f.write_all(format(h, mi, se, level, msg).as_bytes());
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn lines_look_like_endstone() {
            assert_eq!(format(7, 7, 0, Level::Warn, "[Scripting] [devicelog] {\"a\":1}\n"), "[07:07:00] [Server/WARNING]: [Scripting] [devicelog] {\"a\":1}\n");
            assert_eq!(format(23, 5, 34, Level::Info, "a\nb"), "[23:05:34] [Server/INFO]: a\n[23:05:34] [Server/INFO]: b\n");
        }
        #[test]
        fn rotates_old_day_only() {
            let dir = std::env::temp_dir().join(format!("karo-logrot-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let p = dir.join("latest.log");
            std::fs::write(&p, "x\n").unwrap();
            let (y, m, d, ..) = local(now_secs());
            rotate(&p, (y, m, d));
            assert!(p.exists(), "今日の分はまとめない");
            std::fs::write(dir.join(format!("{y:04}-{m:02}-{d:02}-1.log.gz")), "").unwrap();
            rotate(&p, (y + 1, m, d));
            assert!(!p.exists());
            let moved = dir.join(format!("{y:04}-{m:02}-{d:02}-2.log"));
            let gz = dir.join(format!("{y:04}-{m:02}-{d:02}-2.log.gz"));
            for _ in 0..100 {
                if gz.exists() && !moved.exists() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            assert!(gz.exists() && !moved.exists(), "空いている番号 2 へ移して縮める");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

/// 時刻の付かない行（「Quit correctly」）
pub fn raw_line(s: &str) {
    write_out(&format!("{s}\n"));
}

/// BDS の出来事の行（Player connected など）。karo の形のときは出さない（日本語のログがある）
pub fn event(msg: &str) {
    if bds() {
        log(Level::Info, msg);
    }
}

/// スクリプトの同じ文の繰り返しを間引く（12/9 実験サーバー: 外への通信を止めているので同じ誤りが 3 時間で約 10 万行出て、
/// 本当の誤りが埋もれた）。数字を除いて同じ文は 1 分に KARO_LOG_REPEAT 回（既定 3、0 = 間引かない）まで。
/// 省いた数は、次に同じ文を出すときに頭へ付ける。出さないなら None
pub fn throttle(msg: &str) -> Option<String> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    use std::time::Instant;
    static LIMIT: OnceLock<u32> = OnceLock::new();
    let limit = *LIMIT.get_or_init(|| std::env::var("KARO_LOG_REPEAT").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(3));
    // bds_enhancer の約束の行は外のプロセスが読むので間引かない
    if limit == 0 || msg.starts_with("bds_enhancer:") {
        return Some(msg.to_string());
    }
    let key: String = msg.chars().take(200).filter(|c| !c.is_ascii_digit()).collect();
    static SEEN: Mutex<Option<HashMap<String, (Instant, u32, u32)>>> = Mutex::new(None);
    let mut g = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let m = g.get_or_insert_with(HashMap::new);
    if m.len() > 4096 {
        m.retain(|_, v| v.0.elapsed().as_secs() < 60);
    }
    let now = Instant::now();
    let e = m.entry(key).or_insert((now, 0, 0));
    if now.duration_since(e.0).as_secs() >= 60 {
        let skipped = e.2;
        *e = (now, 1, 0);
        return Some(if skipped > 0 { format!("（同じ文を {skipped} 回省いた）{msg}") } else { msg.to_string() });
    }
    e.1 += 1;
    if e.1 > limit {
        e.2 += 1;
        return None;
    }
    Some(msg.to_string())
}

/// スクリプトの console.*。BDS は本文のあとに改行を 1 つ足して出す（空の行が続く）
pub fn script(level: Level, msg: &str) {
    log(level, &format!("[Scripting] {msg}\n"));
}

/// 起動のいちばん初めに一度。標準出力を写し、BDS の形なら標準エラーを [karo] 行へつなぎ替える
pub fn init() {
    // SAFETY: fd 1 を写すだけ。写した fd はこの File が持つ
    #[cfg(unix)]
    unsafe {
        let fd = libc::fcntl(1, libc::F_DUPFD_CLOEXEC, 3);
        if fd >= 0 {
            use std::os::fd::FromRawFd;
            *OUT.lock().unwrap_or_else(|e| e.into_inner()) = Some(std::fs::File::from_raw_fd(fd));
        }
    }
    session_id();
    if !bds() {
        return;
    }
    write_out("NO LOG FILE! - setting up server logging...\n");
    // Windows では標準エラーの [karo] 行へのつなぎ替えはしない（標準エラーはそのまま出る）
    #[cfg(unix)]
    redirect_stderr();
}

#[cfg(unix)]
fn redirect_stderr() {
    // 標準エラー → パイプ → [karo] の行。読む側はこのプロセスの中なので、外の読み手が止まっても eprintln! は失敗しない
    let mut fds = [0i32; 2];
    // SAFETY: pipe2 は fds に 2 つ書くだけ。dup2 で fd 2 をパイプの書き口にする
    let ok = unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } == 0;
    if ok {
        unsafe {
            libc::dup2(fds[1], 2);
            libc::close(fds[1]);
        }
        let r = unsafe {
            use std::os::fd::FromRawFd;
            std::fs::File::from_raw_fd(fds[0])
        };
        std::thread::Builder::new()
            .name("karo-log".into())
            .spawn(move || {
                let mut r = std::io::BufReader::new(r);
                let mut buf = Vec::new();
                loop {
                    buf.clear();
                    match r.read_until(b'\n', &mut buf) {
                        Ok(0) | Err(_) => return,
                        Ok(_) => {
                            let line = String::from_utf8_lossy(&buf);
                            let line = line.trim_end_matches(['\n', '\r']);
                            let level = if line.contains("panic") { Level::Error } else { Level::Info };
                            log(level, &format!("[karo] {line}"));
                        }
                    }
                }
            })
            .ok();
    }
    // panic は標準エラー（パイプ）を通さず、その場で書く（すぐ落ちてもログに残る）
    std::panic::set_hook(Box::new(|info| {
        let t = std::thread::current();
        log(Level::Error, &format!("[karo] panic（{}）: {info}", t.name().unwrap_or("?")));
        let bt = std::backtrace::Backtrace::capture();
        if bt.status() == std::backtrace::BacktraceStatus::Captured {
            log(Level::Error, &format!("[karo] {bt}"));
        }
    }));
}

/// BDS の Session ID（起動ごと。listd の activeSessionId にも使う）
pub fn session_id() -> &'static str {
    static S: OnceLock<String> = OnceLock::new();
    S.get_or_init(|| {
        let mut b = [0u8; 16];
        let _ = getrandom::fill(&mut b);
        b[6] = (b[6] & 0x0f) | 0x40;
        b[8] = (b[8] & 0x3f) | 0x80;
        uuid_str(&b)
    })
}

pub fn uuid_str(b: &[u8; 16]) -> String {
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

/// 起動の行（BDS の「Starting Server」〜「Level Name」の分。BDS の形のときだけ）
pub fn startup(level_name: &str, gamemode: i32, difficulty: i32, props: &HashMap<String, String>) {
    if !bds() {
        return;
    }
    let v = crate::data::vanilla();
    log(Level::Info, "Starting Server");
    log(Level::Info, &format!("Version: {}", v.game_version));
    log(Level::Info, &format!("Session ID: {}", session_id()));
    log(Level::Info, &format!("Build ID: karo-server {}", env!("CARGO_PKG_VERSION")));
    log(Level::Info, "Branch: karo-server");
    log(Level::Info, "Configuration: Publish");
    let sorted: std::collections::BTreeMap<&String, &String> = props.iter().collect();
    log(Level::Info, &format!("Contents of server.properties: {}", serde_json::to_string(&sorted).unwrap_or_default()));
    log(Level::Info, &format!("Level Name: {level_name}"));
    let gm = match gamemode {
        1 => "Creative",
        2 => "Adventure",
        3 => "Spectator",
        _ => "Survival",
    };
    log(Level::Info, &format!("Game mode: {gamemode} {gm}"));
    let df = match difficulty {
        0 => "PEACEFUL",
        2 => "NORMAL",
        3 => "HARD",
        _ => "EASY",
    };
    log(Level::Info, &format!("Difficulty: {difficulty} {df}"));
}

/// 待ち受けを始めた（BDS の「IPv4 supported, port: N: Used for gameplay」と「Server started.」）
pub fn started(port: Option<u16>) {
    if !bds() {
        return;
    }
    if let Some(p) = port {
        log(Level::Info, &format!("IPv4 supported, port: {p}: Used for gameplay"));
    }
    log(Level::Info, "Server started.");
}

/// 止め始めた（BDS の「Stopping server...」）
pub fn stopping() {
    if bds() {
        log(Level::Info, "Stopping server...");
    }
}

/// 止まった（BDS の「Quit correctly」。時刻は付かない）
pub fn quit() {
    if bds() {
        // 標準エラー（[karo] の行）を読むスレッドが書き終えるのを少し待つ（「Quit correctly」を最後の行にする）
        std::thread::sleep(std::time::Duration::from_millis(150));
        raw_line("Quit correctly");
    }
}

// ---- プレイヤーの出来事 ----

/// PlayFab の id（BDS は認証の通った人だけ大文字で出す。試験モード（online-mode=false）では空。12/8 撮った）
fn pfid(s: &Session) -> String {
    if !s.identity.authenticated {
        return String::new();
    }
    s.client.raw["PlayFabId"].as_str().unwrap_or("").to_ascii_uppercase()
}

/// ログインが通った（BDS の「Player connected: 名前, xuid: 数字」。bds_enhancer が system:on_join を打つ）
pub fn player_connected(s: &Session) {
    event(&format!("Player connected: {}, xuid: {}", s.identity.display_name, s.identity.xuid));
}

/// ワールドに入った（BDS の「Player Spawned: 名前 xuid: 数字, pfid: X」。bds_enhancer が system:on_spawn を打つ）
pub fn player_spawned(s: &Session) {
    event(&format!("Player Spawned: {} xuid: {}, pfid: {}", s.identity.display_name, s.identity.xuid, pfid(s)));
    // endstone の行（ファイルだけ。日報などがこれを数える）
    logfile::write(Level::Info, &format!("{} joined the game", s.identity.display_name));
}

/// 抜けた（BDS の「Player disconnected: 名前, xuid: 数字, pfid: X」）
pub fn player_disconnected(s: &Session) {
    event(&format!("Player disconnected: {}, xuid: {}, pfid: {}", s.identity.display_name, s.identity.xuid, pfid(s)));
    logfile::write(Level::Info, &format!("{} left the game", s.identity.display_name));
}

// ---- 標準入力 ----

static LINES: Mutex<Option<mpsc::Receiver<String>>> = Mutex::new(None);

/// 標準入力を 1 行ずつ読むスレッドを起こす。閉じても（/dev/null・パイプの切断）止まらない（読むのをやめるだけ）
pub fn start_stdin() {
    let (tx, rx) = mpsc::channel();
    *LINES.lock().unwrap_or_else(|e| e.into_inner()) = Some(rx);
    std::thread::Builder::new()
        .name("karo-stdin".into())
        .spawn(move || {
            let stdin = std::io::stdin();
            let mut r = stdin.lock();
            let mut buf = Vec::new();
            loop {
                buf.clear();
                match r.read_until(b'\n', &mut buf) {
                    Ok(0) => return,
                    Ok(_) => {
                        let line = String::from_utf8_lossy(&buf).trim_end_matches(['\n', '\r']).to_string();
                        if tx.send(line).is_err() {
                            return;
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => return,
                }
            }
        })
        .ok();
}

fn take_lines() -> Vec<String> {
    let g = LINES.lock().unwrap_or_else(|e| e.into_inner());
    let Some(rx) = g.as_ref() else { return vec![] };
    let mut v = vec![];
    while let Ok(l) = rx.try_recv() {
        v.push(l);
    }
    v
}

/// 本体の回りから毎回呼ぶ: 届いたコマンドを実行する（本体のスレッドで。スクリプトも同じスレッド）
pub fn tick(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, ents: &mut Entities, rng: &mut Rng, tick: u64) {
    for line in take_lines() {
        let mut w = W { sessions: &mut *sessions, shared, ents: &mut *ents, out: &mut *out, rng: &mut *rng, tick, depth: 0, ran: 0 };
        run(&mut w, &line);
    }
}

/// コンソールの文脈（BDS のサーバーのコマンドの出どころ: 段 4・名前 Server・ワールドの出現地点）
pub fn console_ctx(w: &W) -> Ctx {
    let sp = commands::spawn_of(w, None);
    Ctx { executor: None, pos: sp, rot: [0.0, 0.0], eyes: false, level: 4, name: "Server".into(), dim: 0 }
}

/// コンソールの 1 行
pub fn run(w: &mut W, line: &str) {
    let line = line.trim();
    if line.is_empty() {
        return;
    }
    let ctx = console_ctx(w);
    let word = line.split_whitespace().next().unwrap_or("").trim_start_matches('/').to_ascii_lowercase();
    match word.as_str() {
        "stop" => {
            log(Level::Info, "Server stop requested.");
            w.shared.ws.stop.store(true, Ordering::SeqCst);
            return;
        }
        "listd" => {
            log(Level::Info, &listd(w));
            return;
        }
        // コマンドを隠す・段を変える（src/game/cmd_perms.rs。ゲーム内の /karocmd と同じ）
        "karocmd" => {
            let rest = line.trim_start_matches('/')[word.len()..].trim();
            let (ok, lines, changed) = crate::game::cmd_perms::karocmd(rest);
            for l in lines {
                log(if ok { Level::Info } else { Level::Warn }, &l);
            }
            if changed {
                commands::resend_commands(w);
            }
            return;
        }
        _ => {}
    }
    let mut o = Out::default();
    commands::run_line(w, &ctx, line, &mut o);
    // コンソールで知らないコマンドは「Unknown command」（ゲームの中は構文の誤り。12/8 BDS で撮った）
    if o.success == 0 && o.msgs.len() == 1 && o.msgs[0].0 == "commands.generic.syntax" && o.msgs[0].2.first().is_some_and(|b| b.is_empty()) {
        let first = Args::new(line.trim_start_matches('/')).toks.first().map(|t| t.s.to_ascii_lowercase());
        if first.as_deref() == o.msgs[0].2.get(1).map(|s| s.to_ascii_lowercase()).as_deref() && crate::game::command_tree::tree().get(&word).is_none() {
            o.msgs[0] = ("commands.generic.unknown".into(), false, vec![word.clone()]);
        }
    }
    // コンソールの BDS は行の頭の「/」も「前」に数える（「/kick>><<」「/transfer>><<」。12/8 撮った）。
    // ゲームの中・スクリプトは数えない（["" "nosuchcommand" ""]）ので、ここでだけ足す。
    for m in o.msgs.iter_mut().filter(|m| m.0 == "commands.generic.syntax") {
        if let Some(b) = m.2.first_mut() {
            if b.chars().count() < 10 {
                b.insert(0, '/');
            }
        }
    }
    if let Some((level, text)) = render(&o) {
        log(level, &text);
    }
}

/// コマンドの返事を BDS のコンソールの文に（1 件にまとめる。成功が 1 つでもあれば INFO、無ければ ERROR）
pub fn render(o: &Out) -> Option<(Level, String)> {
    if o.msgs.is_empty() {
        return None;
    }
    let lines: Vec<String> = o.msgs.iter().map(|(k, _, p)| english(k, p)).collect();
    let level = if o.success > 0 || o.msgs.iter().all(|m| m.1) { Level::Info } else { Level::Error };
    Some((level, lines.join("\n")))
}

// ---- 英語の文（en_US.lang） ----

fn lang() -> &'static HashMap<String, String> {
    static T: OnceLock<HashMap<String, String>> = OnceLock::new();
    T.get_or_init(|| {
        use std::io::Read;
        let mut s = String::new();
        let mut m = HashMap::new();
        if flate2::read::GzDecoder::new(&include_bytes!("../data/vanilla/1.26.66/en_US.lang.gz")[..]).read_to_string(&mut s).is_ok() {
            for l in s.lines() {
                if let Some((k, v)) = l.split_once('=') {
                    // 値の後ろの「\t#」からは注釈
                    let v = v.split("\t#").next().unwrap_or(v).trim_end_matches('\t');
                    m.insert(k.to_string(), v.to_string());
                }
            }
        }
        m
    })
}

/// 翻訳キーの英語（無ければ None）
pub fn en(key: &str) -> Option<&'static str> {
    lang().get(key).map(|s| s.as_str())
}

/// 翻訳キーと引数 → 英文（BDS のコンソールと同じ）。キーが表に無ければ、キーそのものを文として埋める
pub fn english(key: &str, params: &[String]) -> String {
    let params: Vec<String> = params.iter().map(|p| param_text(p)).collect();
    match en(key) {
        Some(t) => fill(t, &params),
        // 「Script event %%s has been sent」のように、文そのものを送っているもの
        None => fill(&key.replace("%%s", "%s"), &params),
    }
}

/// 引数のうち「%tile.stone.name」のような翻訳キーは英語に
fn param_text(p: &str) -> String {
    if let Some(k) = p.strip_prefix('%') {
        if let Some(v) = en(k) {
            return v.to_string();
        }
    }
    p.to_string()
}

/// %s・%d・%1$s・%2$d・%% を埋める
pub fn fill(t: &str, params: &[String]) -> String {
    let b = t.as_bytes();
    let mut out = String::with_capacity(t.len() + 16);
    let mut next = 0usize;
    let mut i = 0;
    let mut lit = 0;
    while i < b.len() {
        if b[i] != b'%' {
            i += 1;
            continue;
        }
        // %% → %
        if b.get(i + 1) == Some(&b'%') {
            out.push_str(&t[lit..i + 1]);
            i += 2;
            lit = i;
            continue;
        }
        // %n$s / %n$d
        let mut j = i + 1;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        let (idx, end) = if j > i + 1 && b.get(j) == Some(&b'$') && matches!(b.get(j + 1), Some(b's' | b'd' | b'f')) {
            (t[i + 1..j].parse::<usize>().ok().map(|n| n.saturating_sub(1)), j + 2)
        } else if j == i + 1 && matches!(b.get(i + 1), Some(b's' | b'd' | b'f')) {
            let n = next;
            next += 1;
            (Some(n), i + 2)
        } else {
            i += 1;
            continue;
        };
        out.push_str(&t[lit..i]);
        if let Some(n) = idx {
            out.push_str(params.get(n).map(|s| s.as_str()).unwrap_or(""));
        }
        i = end;
        lit = i;
    }
    out.push_str(&t[lit..]);
    out
}

// ---- listd ----

/// プレイヤーのスクリプトの id（BDS の Entity.id。listd の id・querytarget の id と同じ）
pub fn player_id(s: &Session) -> i64 {
    crate::script::player_script_id(s.runtime_id).and_then(|v| v.parse().ok()).unwrap_or(-(s.runtime_id as i64))
}

fn color_of(rid: u64) -> &'static str {
    // BDS が人ごとに付ける色（表から順に）
    const C: [&str; 10] = ["ffededed", "ff54ffff", "ffffa900", "ff5ac85a", "ffff5555", "ff55ffff", "ffaa55ff", "ffff55ff", "ffffff55", "ff5555ff"];
    C[(rid as usize) % C.len()]
}

/// BDS の listd と同じ: 「There are N/M players online:」・名前・###* {json} *###（1 件）
pub fn listd(w: &W) -> String {
    let ids = w.players();
    let names: Vec<String> = ids.iter().map(|i| w.sessions[i].identity.display_name.clone()).collect();
    let max = w.shared.ws.max_players.load(Ordering::Relaxed);
    let mut list = vec![];
    for (&id, s) in ids.iter().map(|i| (i, &w.sessions[i])) {
        let raw = &s.client.raw;
        let device = raw["DeviceId"].as_str().unwrap_or("").to_string();
        let random = raw["ClientRandomId"].as_i64().or_else(|| raw["ClientRandomId"].as_u64().map(|v| v as i64)).unwrap_or(0);
        let uuid = if s.identity.uuid.is_empty() { uuid_str(&s.uuid) } else { s.identity.uuid.clone() };
        let corr = &uuid_str(&s.uuid).replace('-', "")[..16];
        let mut m = serde_json::Map::new();
        m.insert("activeSessionId".into(), session_id().into());
        m.insert("clientId".into(), format!("nethernet:{id}").into());
        m.insert("color".into(), color_of(s.runtime_id).into());
        m.insert("deviceSessionId".into(), device.into());
        m.insert("globalMultiplayerCorrelationId".into(), format!("<nethernet>{}-{}-{}-{}", &corr[0..4], &corr[4..8], &corr[8..12], &corr[12..16]).into());
        m.insert("id".into(), player_id(s).into());
        m.insert("name".into(), s.identity.display_name.clone().into());
        m.insert("pfid".into(), pfid(s).into());
        m.insert("randomId".into(), random.into());
        m.insert("split-screen-player".into(), false.into());
        m.insert("uuid".into(), uuid.into());
        m.insert("xuid".into(), s.identity.xuid.clone().into());
        list.push(serde_json::Value::Object(m));
    }
    let j = serde_json::json!({ "command": "listd", "result": list });
    // 名前の行は誰もいなければ無い（list は空の行を出すが listd は出さない。12/8 撮った）
    let names = if names.is_empty() { String::new() } else { format!("{}\n", names.join(", ")) };
    format!("There are {}/{max} players online:\n{names}###* {j}\n *###", ids.len())
}

// ---- querytarget ----

/// BDS の querytarget の数の書き方（12/8 撮った: 0.5 → 0.50・-60 → -60.0・-58.38f → -58.37998962402344）。
/// 有効 16 桁（%.16g）で書き、小数点が無ければ「.0」、小数が 1 桁なら 0 を足す
#[cfg(unix)]
fn fmt_g16(v: f64) -> String {
    let mut buf = [0u8; 64];
    // SAFETY: buf の大きさを渡して書かせるだけ
    let n = unsafe { libc::snprintf(buf.as_mut_ptr() as *mut libc::c_char, buf.len(), c"%.16g".as_ptr(), v) };
    String::from_utf8_lossy(&buf[..(n.max(0) as usize).min(buf.len() - 1)]).to_string()
}

/// %.16g（Windows 用。指数が -4 未満か 16 以上は Rust の指数表記になり、C と少し違う）
#[cfg(not(unix))]
fn fmt_g16(v: f64) -> String {
    if !v.is_finite() {
        return if v.is_nan() { "nan".into() } else if v < 0.0 { "-inf".into() } else { "inf".into() };
    }
    if v == 0.0 {
        return if v.is_sign_negative() { "-0".into() } else { "0".into() };
    }
    let e = format!("{:.15e}", v);
    let exp: i32 = e.split('e').nth(1).and_then(|x| x.parse().ok()).unwrap_or(0);
    if !(-4..16).contains(&exp) {
        return e;
    }
    let mut s = format!("{:.*}", (15 - exp).max(0) as usize, v);
    if s.contains('.') {
        s = s.trim_end_matches('0').trim_end_matches('.').to_string();
    }
    s
}

fn num(v: f64) -> String {
    let mut s = fmt_g16(v);
    if s.contains(['e', 'n', 'i']) {
        return s;
    }
    match s.find('.') {
        None => s.push_str(".0"),
        Some(i) if s.len() - i - 1 == 1 && !s.ends_with('0') => s.push('0'),
        _ => {}
    }
    s
}

/// /querytarget <対象>（BDS: 「Target data: [ … ]」。JSON は 3 文字の字下げ・キーは名前順）
pub fn querytarget(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    if a.done() {
        return commands::syntax(a, o);
    }
    let Some(es) = commands::targets(w, ctx, a, o, false) else { return };
    let mut s = String::from("[\n");
    let n = es.len();
    for (i, e) in es.iter().enumerate() {
        let (id, pos, yrot, uniq) = match *e {
            Ent::Player(c) => {
                let p = &w.sessions[&c];
                let uuid = if p.identity.uuid.is_empty() { uuid_str(&p.uuid) } else { p.identity.uuid.clone() };
                (player_id(p), [p.position[0] as f64, p.position[1] as f64, p.position[2] as f64], p.yaw as f64, uuid)
            }
            other => {
                let f = w.feet(other).unwrap_or_default();
                let r = match other {
                    Ent::Mob(r) | Ent::Item(r) | Ent::Proj(r) => r,
                    Ent::Player(_) => 0,
                };
                (r as i64, f, w.rot(other)[0] as f64, format!("{r}"))
            }
        };
        let dim = w.dim_of(*e);
        s.push_str(&format!(
            "   {{\n      \"dimension\" : {dim},\n      \"id\" : {id},\n      \"position\" : {{\n         \"x\" : {},\n         \"y\" : {},\n         \"z\" : {}\n      }},\n      \"uniqueId\" : \"{uniq}\",\n      \"yRot\" : {}\n   }}{}\n",
            num(pos[0]),
            num(pos[1]),
            num(pos[2]),
            num(yrot),
            if i + 1 < n { "," } else { "" }
        ));
    }
    s.push_str("]\n");
    o.ok("commands.querytarget.success", vec![s]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills() {
        assert_eq!(fill("There are %1$d/%2$d players online:", &["2".into(), "10".into()]), "There are 2/10 players online:");
        assert_eq!(fill("Syntax error: Unexpected \"%2$s\": at \"%1$s>>%2$s<<%3$s\"", &["as @a run ".into(), "knw".into(), "".into()]), "Syntax error: Unexpected \"knw\": at \"as @a run >>knw<<\"");
        assert_eq!(english("Script event %%s has been sent", &["probe:x".into()]), "Script event probe:x has been sent");
        assert_eq!(english("commands.kick.success.reason", &["A".into(), "bye now".into()]), "Kicked A from the game: 'bye now'");
        assert_eq!(fill("100%% %s", &["x".into()]), "100% x");
    }

    #[test]
    fn nums() {
        assert_eq!(num(0.5), "0.50");
        assert_eq!(num(-60.0), "-60.0");
        assert_eq!(num(-58.37999f32 as f64), "-58.37998962402344");
        assert_eq!(num(-58.38f32 as f64), "-58.38000106811523");
        assert_eq!(num(-25.799862f32 as f64), "-25.79986190795898");
        assert_eq!(num(0.0), "0.0");
    }
}
