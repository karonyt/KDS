//! アドオンのプログラムを翻訳した結果（QuickJS のバイトコード）を取っておいて、次に読むときに使い回す。
//!
//! Earth のアドオンは 5 パックで 56 MB あり、起動と入れ替えのたびに翻訳し直していた（12/24 Earth: 入れ替えで動きが止まる
//! 10.6 秒のうち 6.4 秒がアドオンの読み込み）。中身が同じなら、翻訳ずみの物を読むだけにする（3 パックで翻訳 3.5 秒 → 読む 0.3 秒）。
//!
//! - 鍵は SHA-256（QuickJS の版・モジュールの名前・share.rs などで書き換えたあとの中身）。アドオンか部品が変われば翻訳し直す。
//! - ファイルの頭に中身の SHA-256 を持つ。合わない物（書きかけ・壊れ）と、読めない物は使わずに翻訳し直す。
//! - 置き場は <サーバーのフォルダ>/script-cache。この起動で使わなかった物は消す。KARO_SCRIPT_CACHE=0 で止める。
//! - 元の文字（Function.prototype.toString）と行番号も一緒に持つので、アドオンから見える動きとエラーの場所は変わらない。
//! - アドオンの中身（合言葉が入っていることもある）がそのまま読めるので、持ち主だけが読める形で置く。

use std::cell::{Cell, RefCell};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rquickjs::module::{Declared, WriteOptions};
use rquickjs::{Ctx, Error, Module, Result, qjs};
use sha2::{Digest, Sha256};

const MAGIC: &[u8; 8] = b"KDSQBC1\n";
const HEAD: usize = 8 + 32;
/// これより小さい物は毎回翻訳する（ファイルを読むほうが高い）
const MIN: usize = 64 * 1024;

/// 1 回の読み込みで、翻訳した数・翻訳ずみを使った数・それぞれにかかった時間
#[derive(Clone, Copy, Default)]
pub(crate) struct Stat {
    pub compiled: u32,
    pub cached: u32,
    pub compile: Duration,
    pub read: Duration,
}

thread_local! {
    static DIR: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    static USED: RefCell<Vec<PathBuf>> = const { RefCell::new(vec![]) };
    static WRITERS: RefCell<Vec<std::thread::JoinHandle<()>>> = const { RefCell::new(vec![]) };
    static STAT: Cell<Stat> = Cell::new(Stat::default());
    /// 土台（js/api）の翻訳ずみ。パックの数だけ使う
    static GLOBAL: RefCell<Option<(String, Vec<u8>)>> = const { RefCell::new(None) };
}

/// 置き場を決める（読み込みの前に呼ぶ）
pub(crate) fn open(root: &Path) {
    let on = std::env::var("KARO_SCRIPT_CACHE").as_deref() != Ok("0");
    let d = root.join("script-cache");
    let d = (on && std::fs::create_dir_all(&d).is_ok()).then_some(d);
    #[cfg(unix)]
    if let Some(d) = &d {
        let _ = std::fs::set_permissions(d, std::os::unix::fs::PermissionsExt::from_mode(0o700));
    }
    DIR.with(|x| *x.borrow_mut() = d);
    USED.with(|u| u.borrow_mut().clear());
    STAT.set(Stat::default());
}

pub(crate) fn stat() -> Stat {
    STAT.get()
}

fn note(f: impl FnOnce(&mut Stat)) {
    let mut s = STAT.get();
    f(&mut s);
    STAT.set(s);
}

fn key(kind: &str, name: &str, src: &[u8]) -> String {
    // SAFETY: 部品の中の決まった文字列
    let ver = unsafe { std::ffi::CStr::from_ptr(qjs::JS_GetVersion()) };
    let mut h = Sha256::new();
    for p in [MAGIC.as_slice(), ver.to_bytes(), std::env::consts::ARCH.as_bytes(), kind.as_bytes(), name.as_bytes(), src] {
        h.update((p.len() as u64).to_le_bytes());
        h.update(p);
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn path_for(kind: &str, name: &str, src: &[u8]) -> Option<PathBuf> {
    DIR.with(|d| d.borrow().as_ref().map(|d| d.join(key(kind, name, src) + ".qbc")))
}

/// 頭の SHA-256 が合う物だけ返す（使うのは HEAD から後ろ）
fn read(p: &Path) -> Option<Vec<u8>> {
    let b = std::fs::read(p).ok()?;
    let ok = b.len() > HEAD && b[..8] == *MAGIC && Sha256::digest(&b[HEAD..])[..] == b[8..HEAD];
    if !ok {
        eprintln!("script: 翻訳ずみのファイルが壊れている（作り直す）: {}", p.display());
        let _ = std::fs::remove_file(p);
    }
    ok.then_some(b)
}

/// 別のスレッドで書く。別名に書いてから名前を替えるので、途中で終わっても半端な物は使われない
fn write(p: PathBuf, body: Vec<u8>) {
    let h = std::thread::spawn(move || {
        let tmp = p.with_extension(format!("{}.tmp", std::process::id()));
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
        let r = o.open(&tmp).and_then(|mut f| {
            f.write_all(MAGIC)?;
            f.write_all(&Sha256::digest(&body))?;
            f.write_all(&body)?;
            drop(f);
            std::fs::rename(&tmp, &p)
        });
        if let Err(e) = r {
            eprintln!("script: 翻訳した物を置けない（次も翻訳する）: {}: {e}", p.display());
            let _ = std::fs::remove_file(&tmp);
        }
    });
    WRITERS.with(|w| w.borrow_mut().push(h));
}

/// 書き終わりを待つ（準備だけの起動が終わる前に呼ぶ）
pub(crate) fn finish() {
    for h in WRITERS.with(|w| std::mem::take(&mut *w.borrow_mut())) {
        let _ = h.join();
    }
}

/// この起動で使わなかった物を消す（アドオンが変わるたびに 40 MB ほど増えるため）。いま作っている途中かもしれない新しい物は残す
pub(crate) fn clean() {
    let Some(dir) = DIR.with(|d| d.borrow().clone()) else { return };
    let used = USED.with(|u| u.borrow().clone());
    std::thread::spawn(move || {
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let p = e.path();
            let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a > Duration::from_secs(600));
            let ours = matches!(p.extension().and_then(|x| x.to_str()), Some("qbc" | "tmp"));
            if ours && old && !used.contains(&p) {
                let _ = std::fs::remove_file(&p);
            }
        }
    });
}

/// モジュールを読む。中身が前と同じなら翻訳ずみを使う
pub(crate) fn declare<'js>(ctx: &Ctx<'js>, name: &str, src: Vec<u8>) -> Result<Module<'js, Declared>> {
    let path = if src.len() < MIN { None } else { path_for("module", name, &src) };
    let Some(path) = path else { return Module::declare(ctx.clone(), name, src) };
    let t = Instant::now();
    if let Some(b) = read(&path) {
        // SAFETY: この本体が書き、SHA-256 で確かめたバイトコード。版が違えば JS_ReadObject が断る（鍵にも版が入っている）
        match unsafe { Module::load(ctx.clone(), &b[HEAD..]) } {
            Ok(m) => {
                note(|s| (s.cached, s.read) = (s.cached + 1, s.read + t.elapsed()));
                USED.with(|u| u.borrow_mut().push(path));
                return Ok(m);
            }
            Err(e) => {
                let _ = ctx.catch();
                eprintln!("script: 翻訳ずみの {name} を読めない（作り直す）: {e}");
                let _ = std::fs::remove_file(&path);
            }
        }
    }
    let t = Instant::now();
    let m = Module::declare(ctx.clone(), name, src)?;
    note(|s| (s.compiled, s.compile) = (s.compiled + 1, s.compile + t.elapsed()));
    match m.write(WriteOptions::default()) {
        Ok(b) => {
            USED.with(|u| u.borrow_mut().push(path.clone()));
            write(path, b);
        }
        Err(e) => {
            let _ = ctx.catch();
            eprintln!("script: {name} の翻訳を取っておけない: {e}");
        }
    }
    Ok(m)
}

/// 土台（js/api）を全体の文脈で動かす。翻訳は 1 度だけにして、パックごとの文脈で使い回す（ctx.eval と同じ名前・同じ strict）
pub(crate) fn eval_global(ctx: &Ctx<'_>, src: &str) -> Result<()> {
    let Some(b) = global(ctx, src)? else { return ctx.eval::<(), _>(src) };
    let c = ctx.as_raw().as_ptr();
    // SAFETY: global() が作ったか、SHA-256 で確かめたバイトコード。JS_EvalFunction は v を受け取って放す
    unsafe {
        let v = qjs::JS_ReadObject(c, b.as_ptr(), b.len() as _, qjs::JS_READ_OBJ_BYTECODE as i32);
        if qjs::JS_IsException(v) {
            let _ = ctx.catch();
            return ctx.eval::<(), _>(src);
        }
        let r = qjs::JS_EvalFunction(c, v);
        let bad = qjs::JS_IsException(r);
        qjs::JS_FreeValue(c, r);
        if bad { Err(Error::Exception) } else { Ok(()) }
    }
}

/// 土台の翻訳ずみ（この起動で作った物 → 置いてある物 → 翻訳する）
pub(crate) fn global(ctx: &Ctx<'_>, src: &str) -> Result<Option<Vec<u8>>> {
    let Some(path) = path_for("global", "eval_script", src.as_bytes()) else { return Ok(None) };
    let id = path.to_string_lossy().into_owned();
    if let Some(b) = GLOBAL.with(|g| g.borrow().as_ref().filter(|(k, _)| *k == id).map(|(_, b)| b.clone())) {
        return Ok(Some(b));
    }
    USED.with(|u| u.borrow_mut().push(path.clone()));
    let b = match read(&path) {
        Some(mut b) => b.split_off(HEAD),
        None => {
            let text = std::ffi::CString::new(src)?;
            let flag = qjs::JS_EVAL_TYPE_GLOBAL | qjs::JS_EVAL_FLAG_STRICT | qjs::JS_EVAL_FLAG_COMPILE_ONLY;
            let c = ctx.as_raw().as_ptr();
            // SAFETY: text は 0 で終わる。JS_WriteObject の返す場所は js_free で放す
            let b = unsafe {
                let v = qjs::JS_Eval(c, text.as_ptr(), src.len() as _, c"eval_script".as_ptr(), flag as i32);
                if qjs::JS_IsException(v) {
                    return Err(Error::Exception);
                }
                let mut n = 0;
                let p = qjs::JS_WriteObject(c, &mut n, v, qjs::JS_WRITE_OBJ_BYTECODE as i32);
                qjs::JS_FreeValue(c, v);
                if p.is_null() {
                    let _ = ctx.catch();
                    return Ok(None);
                }
                let b = std::slice::from_raw_parts(p, n as usize).to_vec();
                qjs::js_free(c, p as _);
                b
            };
            write(path, b.clone());
            b
        }
    };
    GLOBAL.with(|g| *g.borrow_mut() = Some((id, b.clone())));
    Ok(Some(b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rquickjs::loader::{ImportAttributes, Loader, Resolver};
    use rquickjs::{Context, Runtime};

    struct R;
    impl Resolver for R {
        fn resolve<'js>(&mut self, _: &Ctx<'js>, _b: &str, n: &str, _a: Option<ImportAttributes<'js>>) -> Result<String> {
            Ok(n.to_string())
        }
    }
    struct L(String);
    impl Loader for L {
        fn load<'js>(&mut self, c: &Ctx<'js>, n: &str, _a: Option<ImportAttributes<'js>>) -> Result<Module<'js, Declared>> {
            let src = if n == "main" { self.0.clone() } else { "export const two = 2; export default class Dep { static n = 3 }".into() };
            declare(c, n, src.into_bytes())
        }
    }

    const BASE: &str = "globalThis.base = 40; function g() { return base + 1; }";
    const MAIN: &str = r##"
import Dep, { two } from "dep";
import * as ns from "dep";
const out = [];
class A {
    #x = 5; static s = 1; static { A.s += 1; }
    get x() { return this.#x; } set x(v) { this.#x = v; }
    *it() { yield 1; yield* [2, 3]; }
    async f(a, { b = 2, ...r } = {}, ...c) { await null; return [a, b, r, c.length]; }
}
const a = new A(); a.x += 2;
out.push(a.x, A.s, [...a.it()], two, ns.two, Dep.n, 12345678901234567890n.toString(), 0.1 + 0.2, Object.is(-0, 0));
out.push(/(?<y>\d{4})-(?<m>\d\d)/u.exec("2026-12")?.groups.y, "あ\u{1F600}".length, String.raw`a\n${1 + 1}`, base, g());
out.push(A.prototype.f.toString(), (() => { try { null.z; } catch (e) { return [e.message, e.stack]; } })());
label: for (let i = 0; i < 3; i++) { for (;;) { if (i == 1) { out.push(i); break label; } continue label; } }
out.push(await a.f(1, { q: 9 }, 7, 8));
globalThis.out = JSON.stringify(out);
export { out as default };
"##;

    fn run(dir: &Path, main: &str) -> (String, Stat) {
        let rt = Runtime::new().unwrap();
        rt.set_loader(R, L(main.into()));
        open(dir);
        let mut out = vec![];
        for _ in 0..2 {
            // パックごとの文脈: 土台は 1 度だけ翻訳して、どの文脈でも使う
            let c = Context::full(&rt).unwrap();
            out.push(c.with(|c| {
                eval_global(&c, BASE).unwrap();
                Module::import(&c, "main").unwrap();
                let mut p = std::ptr::null_mut();
                while unsafe { qjs::JS_ExecutePendingJob(qjs::JS_GetRuntime(c.as_raw().as_ptr()), &mut p) } > 0 {}
                c.globals().get::<_, String>("out").unwrap()
            }));
        }
        assert_eq!(out[0], out[1]);
        let s = stat();
        finish();
        GLOBAL.with(|g| *g.borrow_mut() = None);
        (out.remove(0), s)
    }

    #[test]
    fn cached_module_behaves_the_same() {
        let dir = std::env::temp_dir().join(format!("karo-qbc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let main = format!("{MAIN}//{}\n", "x".repeat(MIN));
        let (a, s) = run(&dir, &main);
        assert!(a.contains(r#"[7,2,[1,2,3],2,2,3,"12345678901234567890""#) && a.contains("async f(a, { b = 2") && a.contains("main:"), "{a}");
        // 1 回目: 1 つ目の文脈で翻訳。2 つ目の文脈では、書き終わっていれば使う
        assert_eq!((s.compiled + s.cached, s.compiled >= 1), (2, true));
        let (b, s) = run(&dir, &main);
        assert_eq!((s.compiled, s.cached), (0, 2));
        #[cfg(unix)]
        for e in std::fs::read_dir(dir.join("script-cache")).unwrap().flatten() {
            let m = std::os::unix::fs::PermissionsExt::mode(&e.metadata().unwrap().permissions());
            assert_eq!(m & 0o077, 0, "ほかの人が読める: {m:o}");
        }
        assert_eq!(a, b);
        // 壊れたファイルは使わない
        for e in std::fs::read_dir(dir.join("script-cache")).unwrap().flatten() {
            let mut v = std::fs::read(e.path()).unwrap();
            let n = v.len();
            v[n / 2] ^= 1;
            std::fs::write(e.path(), v).unwrap();
        }
        let (c, s) = run(&dir, &main);
        assert!(s.compiled >= 1);
        assert_eq!(a, c);
        // 中身が変われば翻訳し直す
        let (d, s) = run(&dir, &main.replace("a.x += 2", "a.x += 3"));
        assert!(s.compiled >= 1 && d.starts_with("[8,"), "{d}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn global_error_is_reported() {
        let dir = std::env::temp_dir().join(format!("karo-qbc-e-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        open(&dir);
        let rt = Runtime::new().unwrap();
        for src in ["throw new Error('だめ')", "throw new Error('だめ')", "let ("] {
            let c = Context::full(&rt).unwrap();
            c.with(|c| {
                assert!(matches!(eval_global(&c, src), Err(Error::Exception)));
                assert!(c.catch().as_exception().is_some());
            });
        }
        finish();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
