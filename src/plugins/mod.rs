//! KDS のプラグイン（Endstone のプラグインの代わり）。使い方は docs/plugins.md。
//!
//! - `<KARO_ROOT>/<plugins-dir>/<名前>/plugin.json` と JS（`main`）を読む。アドオンの ScriptAPI（src/script）とは別の
//!   QuickJS のランタイムで動かし、アドオンの API は渡さない。渡すのは `kds`（下の natives）だけ。
//! - server.properties: `plugins-enabled=true` で仕組みを起こす（既定 false）。`plugins-dir`（既定 plugins）。
//!   プラグインごとに `plugin.<名前>.enabled=true` のものだけ読む（既定 false）。`plugin.<名前>.<鍵>` は kds.config で読める。
//! - ファイルはプラグインの置き場（`plugin.<名前>.data-dir`・plugin.json の dataDirEnv/dataDir・`<プラグイン>/data` の順）の中にだけ書ける。
//!   書き出しは別スレッド（ゲームを止めない）。順番は守る。
//! - 動くのはゲームの main のスレッドだけ（thread_local）。ほかのスレッドから呼ばれた差し込みは何もしない。

use crate::game::players::Outbox;
use crate::game::session::{Session, State};
use crate::nethernet::server::ConnId;
use rquickjs::{Context, Ctx, Function, Object, Runtime, TypedArray, Value};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

static ACTIVE: AtomicBool = AtomicBool::new(false);
/// 送る粒の名前を書き換えたいプラグインがいるか（take_batch の速い道）
static PARTICLE_HOOK: AtomicBool = AtomicBool::new(false);

#[inline]
pub fn active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

struct Plugin {
    name: String,
    ctx: Context,
}

struct Engine {
    _rt: Runtime,
    plugins: Vec<Plugin>,
}

/// JS から積まれた、main のループで送る粒（次元, 位置, 名前, 送り先の名前（空なら全員））
struct ParticleReq {
    dim: i32,
    pos: [f32; 3],
    name: String,
    player: String,
}

thread_local! {
    static ENGINE: RefCell<Option<Engine>> = const { RefCell::new(None) };
    static PARTICLES: RefCell<Vec<ParticleReq>> = const { RefCell::new(Vec::new()) };
    /// 粒の名前の頭（プラグインの番号, 頭）
    static PARTICLE_PREFIXES: RefCell<Vec<(usize, Vec<u8>)>> = const { RefCell::new(Vec::new()) };
    static IN_HOOK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

// ---- 書き出しのスレッド ----

enum Job {
    Write(PathBuf, Vec<u8>),
    Png(PathBuf, u32, u32, Vec<u8>),
    Remove(PathBuf),
}

fn writer() -> &'static std::sync::Mutex<mpsc::Sender<Job>> {
    static W: std::sync::OnceLock<std::sync::Mutex<mpsc::Sender<Job>>> = std::sync::OnceLock::new();
    W.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name("kds-plugin-io".into())
            .spawn(move || {
                for j in rx {
                    let r = match &j {
                        Job::Write(p, b) => atomic_write(p, b),
                        Job::Png(p, w, h, b) => atomic_write(p, &png(b, *w, *h)),
                        Job::Remove(p) => match std::fs::remove_file(p) {
                            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                            r => r,
                        },
                    };
                    if let Err(e) = r {
                        let p = match &j {
                            Job::Write(p, _) | Job::Png(p, ..) | Job::Remove(p) => p,
                        };
                        eprintln!("plugin: {} に書けない: {e}", p.display());
                    }
                }
            })
            .expect("plugin io thread");
        std::sync::Mutex::new(tx)
    })
}

fn submit(j: Job) {
    let _ = writer().lock().unwrap().send(j);
}

fn atomic_write(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)
}

/// RGBA の PNG（色の種類 6・8 bit・フィルタなし・zlib 9。Endstone の skin capture の png.py と同じ組み立て）
pub fn png(rgba: &[u8], w: u32, h: u32) -> Vec<u8> {
    use std::io::Write;
    let stride = w as usize * 4;
    let mut rows = Vec::with_capacity((stride + 1) * h as usize);
    for y in 0..h as usize {
        rows.push(0);
        rows.extend_from_slice(rgba.get(y * stride..(y + 1) * stride).unwrap_or(&[]));
    }
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(9));
    let _ = z.write_all(&rows);
    let idat = z.finish().unwrap_or_default();
    fn chunk(out: &mut Vec<u8>, tag: &[u8], body: &[u8]) {
        out.extend_from_slice(&(body.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend_from_slice(tag);
        out.extend_from_slice(body);
        let crc = crc32(&out[start..]);
        out.extend_from_slice(&crc.to_be_bytes());
    }
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &idat);
    chunk(&mut out, b"IEND", b"");
    out
}

fn crc32(b: &[u8]) -> u32 {
    let mut c = 0xffff_ffffu32;
    for &x in b {
        c ^= x as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
        }
    }
    !c
}

/// 地方時を Python の time.strftime("%Y-%m-%dT%H:%M:%S%z") と同じ形で
fn local_iso() -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    #[cfg(unix)]
    {
        let secs = now as libc::time_t;
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        // SAFETY: localtime_r は渡した tm に書くだけ
        unsafe { libc::localtime_r(&secs, &mut tm) };
        let off = tm.tm_gmtoff / 60;
        let (sign, off) = if off < 0 { ('-', -off) } else { ('+', off) };
        format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{sign}{:02}{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec, off / 60, off % 60)
    }
    #[cfg(not(unix))]
    {
        let (y, mo, d, h, mi, s) = crate::os::local_time(now);
        format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}+0000")
    }
}

/// 置き場の中の道（.. や絶対の道は断る）
fn inside(base: &Path, rel: &str) -> Option<PathBuf> {
    let p = Path::new(rel);
    if rel.is_empty() || p.components().any(|c| !matches!(c, Component::Normal(_))) {
        return None;
    }
    Some(base.join(p))
}

fn expand_home(s: &str) -> PathBuf {
    match s.strip_prefix("~/") {
        Some(rest) => std::env::var_os("HOME").map(|h| PathBuf::from(h).join(rest)).unwrap_or_else(|| PathBuf::from(s)),
        None => PathBuf::from(s),
    }
}

// ---- 読み込み ----

/// main の起動のとき（ScriptAPI の init のあと）
pub fn init(root: &Path, props: &HashMap<String, String>) {
    if props.get("plugins-enabled").map(|v| v.trim()) != Some("true") {
        return;
    }
    let dir = props.get("plugins-dir").map(|v| v.trim()).filter(|v| !v.is_empty()).unwrap_or("plugins");
    let dir = if Path::new(dir).is_absolute() { PathBuf::from(dir) } else { root.join(dir) };
    let mut names: Vec<String> = match std::fs::read_dir(&dir) {
        Ok(rd) => rd.filter_map(|e| e.ok()).filter(|e| e.path().join("plugin.json").is_file()).map(|e| e.file_name().to_string_lossy().into_owned()).collect(),
        Err(e) => {
            eprintln!("plugin: {} を読めない: {e}", dir.display());
            return;
        }
    };
    names.sort();
    let rt = Runtime::new().expect("QuickJS");
    rt.set_max_stack_size(4 << 20);
    let mut plugins = vec![];
    for name in names {
        let key = |k: &str| format!("plugin.{name}.{k}");
        if props.get(&key("enabled")).map(|v| v.trim()) != Some("true") {
            eprintln!("plugin: {name} は {} が true でないので読まない", key("enabled"));
            continue;
        }
        let pdir = dir.join(&name);
        let Some(meta) = std::fs::read(pdir.join("plugin.json")).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()) else {
            eprintln!("plugin: {name} の plugin.json を読めない");
            continue;
        };
        let main = meta["main"].as_str().unwrap_or("main.js");
        let Some(src) = inside(&pdir, main).and_then(|p| std::fs::read_to_string(p).ok()) else {
            eprintln!("plugin: {name} の {main} を読めない");
            continue;
        };
        let data_dir = props
            .get(&key("data-dir"))
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .or_else(|| meta["dataDirEnv"].as_str().and_then(|e| std::env::var(e).ok()).filter(|v| !v.is_empty()))
            .or_else(|| meta["dataDir"].as_str().map(str::to_string))
            .map(|v| expand_home(&v))
            .map(|p| if p.is_absolute() { p } else { root.join(p) })
            .unwrap_or_else(|| pdir.join("data"));
        if let Err(e) = std::fs::create_dir_all(&data_dir) {
            eprintln!("plugin: {name} の置き場 {} を作れない: {e}", data_dir.display());
            continue;
        }
        let conf: HashMap<String, String> = props.iter().filter_map(|(k, v)| k.strip_prefix(&format!("plugin.{name}.")).map(|k| (k.to_string(), v.clone()))).collect();
        let idx = plugins.len();
        let ctx = Context::full(&rt).expect("QuickJS の文脈");
        let ok = ctx.with(|ctx| {
            let r = natives(&ctx, idx, &name, data_dir.clone(), conf).and_then(|k| ctx.globals().set("kds", k)).and_then(|_| ctx.eval::<(), _>(src));
            match r {
                Ok(()) => {
                    drain(&ctx);
                    true
                }
                Err(e) => {
                    report(&ctx, &name, e);
                    false
                }
            }
        });
        eprintln!("plugin: {name} … {}（置き場 {}）", if ok { "読んだ" } else { "失敗" }, data_dir.display());
        if ok {
            plugins.push(Plugin { name, ctx });
        } else {
            PARTICLE_PREFIXES.with(|p| p.borrow_mut().retain(|(i, _)| *i != idx));
        }
    }
    if plugins.is_empty() {
        return;
    }
    PARTICLE_HOOK.store(PARTICLE_PREFIXES.with(|p| !p.borrow().is_empty()), Ordering::SeqCst);
    ENGINE.with(|e| *e.borrow_mut() = Some(Engine { _rt: rt, plugins }));
    ACTIVE.store(true, Ordering::SeqCst);
}

fn report(ctx: &Ctx, name: &str, e: rquickjs::Error) {
    if let rquickjs::Error::Exception = e {
        let v = ctx.catch();
        let msg = v.as_exception().map(|x| format!("{}\n{}", x.message().unwrap_or_default(), x.stack().unwrap_or_default())).unwrap_or_else(|| format!("{v:?}"));
        eprintln!("plugin: {name} のエラー: {msg}");
    } else {
        eprintln!("plugin: {name} のエラー: {e}");
    }
}

fn drain(ctx: &Ctx) {
    while let Err(e) = ctx.drain_jobs() {
        let v = e.into_value(ctx).ok();
        eprintln!("plugin: Promise の中で: {v:?}");
    }
}

fn natives<'js>(ctx: &Ctx<'js>, idx: usize, name: &str, data_dir: PathBuf, conf: HashMap<String, String>) -> rquickjs::Result<Object<'js>> {
    let k = Object::new(ctx.clone())?;
    k.set("name", name)?;
    k.set("dataDir", data_dir.to_string_lossy().into_owned())?;
    let n = name.to_string();
    k.set("log", Function::new(ctx.clone(), move |msg: String| eprintln!("[plugin {n}] {msg}"))?)?;
    k.set("config", Function::new(ctx.clone(), move |key: String| conf.get(&key).cloned())?)?;
    k.set("now", Function::new(ctx.clone(), || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0))?)?;
    k.set("localTimeIso", Function::new(ctx.clone(), local_iso)?)?;
    k.set(
        "sha1Hex",
        Function::new(ctx.clone(), |b: TypedArray<u8>| {
            use sha1::Digest;
            // SAFETY: 読むあいだ JS は動かない
            let d = sha1::Sha1::digest(unsafe { b.as_slice() });
            d.iter().map(|x| format!("{x:02x}")).collect::<String>()
        })?,
    )?;
    // 粒（名前の頭を登録すると、送る前に onParticleSend が呼ばれる）
    k.set(
        "watchParticles",
        Function::new(ctx.clone(), move |prefix: String| {
            if !prefix.is_empty() {
                PARTICLE_PREFIXES.with(|p| p.borrow_mut().push((idx, prefix.into_bytes())));
            }
        })?,
    )?;
    k.set(
        "spawnParticle",
        Function::new(ctx.clone(), |dim: f64, name: String, x: f64, y: f64, z: f64, player: rquickjs::function::Opt<String>| {
            PARTICLES.with(|p| p.borrow_mut().push(ParticleReq { dim: dim as i32, pos: [x as f32, y as f32, z as f32], name, player: player.0.unwrap_or_default() }));
        })?,
    )?;
    // ファイル（置き場の中だけ）。書くものは別スレッド
    let fs = Object::new(ctx.clone())?;
    let d = data_dir.clone();
    fs.set("readText", Function::new(ctx.clone(), move |rel: String| inside(&d, &rel).and_then(|p| std::fs::read_to_string(p).ok()))?)?;
    let d = data_dir.clone();
    fs.set("exists", Function::new(ctx.clone(), move |rel: String| inside(&d, &rel).is_some_and(|p| p.exists()))?)?;
    let d = data_dir.clone();
    fs.set(
        "writeText",
        Function::new(ctx.clone(), move |rel: String, text: String| match inside(&d, &rel) {
            Some(p) => {
                submit(Job::Write(p, text.into_bytes()));
                true
            }
            None => false,
        })?,
    )?;
    let d = data_dir.clone();
    fs.set(
        "writeBytes",
        Function::new(ctx.clone(), move |rel: String, b: TypedArray<u8>| match inside(&d, &rel) {
            Some(p) => {
                // SAFETY: 写すあいだ JS は動かない
                submit(Job::Write(p, unsafe { b.as_slice() }.to_vec()));
                true
            }
            None => false,
        })?,
    )?;
    let d = data_dir.clone();
    fs.set(
        "writePng",
        Function::new(ctx.clone(), move |rel: String, w: u32, h: u32, b: TypedArray<u8>| {
            // SAFETY: 写すあいだ JS は動かない
            let v = unsafe { b.as_slice() }.to_vec();
            match inside(&d, &rel) {
                Some(p) if v.len() == w as usize * h as usize * 4 => {
                    submit(Job::Png(p, w, h, v));
                    true
                }
                _ => false,
            }
        })?,
    )?;
    let d = data_dir;
    fs.set(
        "remove",
        Function::new(ctx.clone(), move |rel: String| match inside(&d, &rel) {
            Some(p) => {
                submit(Job::Remove(p));
                true
            }
            None => false,
        })?,
    )?;
    k.set("fs", fs)?;
    // 受け取り手（プラグインが kds.on(名前, 関数) で置く）
    ctx.eval::<(), _>("globalThis.__kds_handlers = {};")?;
    k.set("on", ctx.eval::<Function, _>("(function (name, fn) { (__kds_handlers[name] ||= []).push(fn); })")?)?;
    Ok(k)
}

/// 全プラグインの受け取り手を呼ぶ。make は文脈ごとに引数を作る。返り値は最後に返された文字列（あれば）
fn emit(only: Option<&[usize]>, ev: &str, make: &dyn for<'js> Fn(&Ctx<'js>) -> rquickjs::Result<Value<'js>>) -> Option<String> {
    if IN_HOOK.with(|h| h.replace(true)) {
        return None;
    }
    let r = ENGINE.with(|e| {
        let g = e.borrow();
        let eng = g.as_ref()?;
        let mut ret = None;
        for (i, p) in eng.plugins.iter().enumerate() {
            if only.is_some_and(|o| !o.contains(&i)) {
                continue;
            }
            p.ctx.with(|ctx| {
                let run = || -> rquickjs::Result<Option<String>> {
                    let hs: Object = ctx.globals().get("__kds_handlers")?;
                    let Ok(list) = hs.get::<_, rquickjs::Array>(ev) else { return Ok(None) };
                    let arg = make(&ctx)?;
                    let mut out = None;
                    for f in list.iter::<Function>() {
                        let v: Value = f?.call((arg.clone(),))?;
                        if let Some(s) = v.as_string() {
                            out = Some(s.to_string()?);
                        }
                    }
                    Ok(out)
                };
                match run() {
                    Ok(Some(s)) => ret = Some(s),
                    Ok(None) => {}
                    Err(e) => report(&ctx, &p.name, e),
                }
                drain(&ctx);
            });
        }
        ret
    });
    IN_HOOK.with(|h| h.set(false));
    r
}

fn player_obj<'js>(ctx: &Ctx<'js>, s: &Session) -> rquickjs::Result<Object<'js>> {
    let o = Object::new(ctx.clone())?;
    o.set("name", s.identity.display_name.as_str())?;
    o.set("xuid", s.identity.xuid.as_str())?;
    o.set("locale", s.client.language_code.as_str())?;
    Ok(o)
}

fn skin_obj<'js>(ctx: &Ctx<'js>, s: &Session) -> rquickjs::Result<Object<'js>> {
    let o = Object::new(ctx.clone())?;
    o.set("id", s.skin.skin_id.as_str())?;
    o.set("width", s.skin.width)?;
    o.set("height", s.skin.height)?;
    o.set("persona", s.skin.persona)?;
    o.set("data", TypedArray::<u8>::new_copy(ctx.clone(), &s.skin.data)?)?;
    Ok(o)
}

fn player_event(ev: &str, s: &Session) {
    if !active() {
        return;
    }
    emit(None, ev, &|ctx| {
        let o = Object::new(ctx.clone())?;
        o.set("player", player_obj(ctx, s)?)?;
        o.set("skin", skin_obj(ctx, s)?)?;
        Ok(o.into_value())
    });
}

/// 入った（players.rs の Joined。Endstone の PlayerJoinEvent）
pub fn on_join(s: &Session) {
    player_event("playerJoin", s);
}

/// 着せ替えた（skins_bridge.rs。Endstone の PlayerSkinChangeEvent）
pub fn on_skin_change(s: &Session) {
    player_event("playerSkinChange", s);
}

/// main の tick ごと: プラグインが積んだ粒を送る
pub fn tick(sessions: &HashMap<ConnId, Session>, out: &mut Outbox) {
    if !active() {
        return;
    }
    let reqs = PARTICLES.with(|p| std::mem::take(&mut *p.borrow_mut()));
    for r in reqs {
        let pkt = crate::proto::packets_cmd::spawn_particle(r.dim as u8, r.pos, &r.name);
        for (&id, s) in sessions {
            // そのチャンクを持っている人だけ（12/21。前は同じ次元の全員）
            let (cx, cz) = ((r.pos[0].floor() as i32) >> 4, (r.pos[2].floor() as i32) >> 4);
            if s.state == State::InGame && s.wants_chunk_in(r.dim, cx, cz) && (r.player.is_empty() || s.identity.display_name == r.player) {
                out.push(id, &pkt);
            }
        }
    }
}

// ---- 送る粒の書き換え（Endstone の PacketSendEvent で SpawnParticleEffect を書き換えていたもの）----

const SPAWN_PARTICLE_EFFECT: u32 = 118;

fn varuint(b: &[u8], i: &mut usize) -> Option<u64> {
    let mut v = 0u64;
    for sh in (0..70).step_by(7) {
        let x = *b.get(*i)?;
        *i += 1;
        v |= ((x & 0x7f) as u64) << sh;
        if x < 0x80 {
            return Some(v);
        }
    }
    None
}

fn contains(h: &[u8], n: &[u8]) -> bool {
    !n.is_empty() && h.windows(n.len()).any(|w| w == n)
}

/// Session::take_batch から、まとめる前の中身（長さ付きの並び）を渡す。書き換えたら新しい中身を返す
pub fn rewrite_out(s: &Session, body: &[u8]) -> Option<Vec<u8>> {
    if !PARTICLE_HOOK.load(Ordering::Relaxed) || IN_HOOK.with(|h| h.get()) {
        return None;
    }
    let prefixes = PARTICLE_PREFIXES.with(|p| p.borrow().clone());
    if prefixes.is_empty() || !prefixes.iter().any(|(_, p)| contains(body, p)) {
        return None;
    }
    let mut out = Vec::with_capacity(body.len() + 32);
    let mut changed = false;
    let mut i = 0;
    while i < body.len() {
        let Some(n) = varuint(body, &mut i) else { return None };
        let p = body.get(i..i + n as usize)?;
        i += n as usize;
        match rewrite_particle(s, p, &prefixes) {
            Some(q) => {
                changed = true;
                crate::proto::batch::append(&mut out, &q);
            }
            None => crate::proto::batch::append(&mut out, p),
        }
    }
    changed.then_some(out)
}

fn rewrite_particle(s: &Session, p: &[u8], prefixes: &[(usize, Vec<u8>)]) -> Option<Vec<u8>> {
    let mut i = 0;
    let h = varuint(p, &mut i)? as u32;
    if h & 0x3ff != SPAWN_PARTICLE_EFFECT {
        return None;
    }
    // 次元 1 バイト・エンティティ（VarLong）・位置（f32 × 3）・名前
    i += 1;
    varuint(p, &mut i)?;
    i += 12;
    let at = i;
    let len = varuint(p, &mut i)? as usize;
    let name = p.get(i..i + len)?;
    let tail = p.get(i + len..)?;
    let who: Vec<usize> = prefixes.iter().filter(|(_, pre)| name.starts_with(pre)).map(|(k, _)| *k).collect();
    if who.is_empty() {
        return None;
    }
    let name_s = std::str::from_utf8(name).ok()?.to_string();
    let new = emit(Some(&who), "particleSend", &|ctx| {
        let o = Object::new(ctx.clone())?;
        o.set("player", player_obj(ctx, s)?)?;
        o.set("name", name_s.as_str())?;
        Ok(o.into_value())
    })?;
    if new == name_s {
        return None;
    }
    let mut w = p[..at].to_vec();
    let mut n = new.len() as u32;
    while n >= 0x80 {
        w.push((n as u8) | 0x80);
        n >>= 7;
    }
    w.push(n as u8);
    w.extend_from_slice(new.as_bytes());
    w.extend_from_slice(tail);
    Some(w)
}

