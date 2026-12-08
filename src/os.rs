//! OS ごとの違い（Linux と Windows）を 1 か所にまとめる。Linux の動きは元のまま。
//! Windows では、取れない計測は 0、malloc_trim は何もしない。

use std::fs::File;
use std::io;

/// 位置を指定して読む（Linux の pread・Windows の seek_read）
pub trait ReadAt {
    fn read_at(&self, buf: &mut [u8], off: u64) -> io::Result<usize>;
    fn read_exact_at(&self, mut buf: &mut [u8], mut off: u64) -> io::Result<()> {
        while !buf.is_empty() {
            match self.read_at(buf, off) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(n) => {
                    buf = &mut buf[n..];
                    off += n as u64;
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
}

#[cfg(unix)]
impl ReadAt for File {
    fn read_at(&self, buf: &mut [u8], off: u64) -> io::Result<usize> {
        std::os::unix::fs::FileExt::read_at(self, buf, off)
    }
}

#[cfg(windows)]
impl ReadAt for File {
    fn read_at(&self, buf: &mut [u8], off: u64) -> io::Result<usize> {
        std::os::windows::fs::FileExt::seek_read(self, buf, off)
    }
}

/// 読み込みで使った領域を OS へ返す（glibc のみ。それ以外は何もしない）
pub fn malloc_trim() {
    #[cfg(all(unix, target_env = "gnu"))]
    // SAFETY: 引数は 0（余りを返すだけ）
    unsafe {
        libc::malloc_trim(0);
    }
}

/// /proc/self/status の 1 項目（KB）。Windows は VmRSS（WorkingSetSize）と VmHWM（PeakWorkingSetSize）だけ。ほかは 0
pub fn proc_status_kb(key: &str) -> u64 {
    #[cfg(target_os = "linux")]
    {
        let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        s.lines().find(|l| l.starts_with(key)).and_then(|l| l.split_whitespace().nth(1)?.parse().ok()).unwrap_or(0)
    }
    #[cfg(windows)]
    {
        #[repr(C)]
        #[derive(Default)]
        struct Pmc {
            cb: u32,
            page_fault_count: u32,
            peak_working_set_size: usize,
            working_set_size: usize,
            quota_peak_paged_pool_usage: usize,
            quota_paged_pool_usage: usize,
            quota_peak_non_paged_pool_usage: usize,
            quota_non_paged_pool_usage: usize,
            pagefile_usage: usize,
            peak_pagefile_usage: usize,
        }
        unsafe extern "system" {
            fn GetCurrentProcess() -> isize;
            fn K32GetProcessMemoryInfo(process: isize, pmc: *mut Pmc, cb: u32) -> i32;
        }
        let mut m = Pmc { cb: std::mem::size_of::<Pmc>() as u32, ..Default::default() };
        // SAFETY: m は大きさを cb に書いた有効な書き込み先。GetCurrentProcess は閉じなくてよい疑似ハンドル
        let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut m, m.cb) } != 0;
        if !ok {
            return 0;
        }
        match key {
            "VmRSS" => m.working_set_size as u64 / 1024,
            "VmHWM" => m.peak_working_set_size as u64 / 1024,
            _ => 0,
        }
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = key;
        0
    }
}

/// このスレッドが使った CPU 時間（µs）（Windows は GetThreadTimes）
pub fn thread_cpu_us() -> u64 {
    #[cfg(unix)]
    {
        let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
        // SAFETY: ts は有効な書き込み先
        unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) };
        ts.tv_sec as u64 * 1_000_000 + ts.tv_nsec as u64 / 1000
    }
    #[cfg(windows)]
    {
        unsafe extern "system" {
            fn GetCurrentThread() -> isize;
            fn GetThreadTimes(thread: isize, creation: *mut u64, exit: *mut u64, kernel: *mut u64, user: *mut u64) -> i32;
        }
        let (mut c, mut e, mut k, mut u) = (0u64, 0u64, 0u64, 0u64);
        // SAFETY: 4 つとも有効な書き込み先（FILETIME は 100ns 単位の 64 ビット）
        if unsafe { GetThreadTimes(GetCurrentThread(), &mut c, &mut e, &mut k, &mut u) } == 0 {
            return 0;
        }
        (k + u) / 10
    }
    #[cfg(not(any(unix, windows)))]
    0
}

/// プロセス全体の CPU 時間（秒）（Windows は GetProcessTimes）
pub fn process_cpu_secs() -> f64 {
    #[cfg(unix)]
    {
        let mut ru: libc::rusage = unsafe { std::mem::zeroed() };
        // SAFETY: ru は有効な書き込み先
        unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut ru) };
        (ru.ru_utime.tv_sec + ru.ru_stime.tv_sec) as f64 + (ru.ru_utime.tv_usec + ru.ru_stime.tv_usec) as f64 / 1e6
    }
    #[cfg(windows)]
    {
        unsafe extern "system" {
            fn GetCurrentProcess() -> isize;
            fn GetProcessTimes(process: isize, creation: *mut u64, exit: *mut u64, kernel: *mut u64, user: *mut u64) -> i32;
        }
        let (mut c, mut e, mut k, mut u) = (0u64, 0u64, 0u64, 0u64);
        // SAFETY: 4 つとも有効な書き込み先（FILETIME は 100ns 単位の 64 ビット）
        if unsafe { GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u) } == 0 {
            return 0.0;
        }
        (k + u) as f64 / 1e7
    }
    #[cfg(not(any(unix, windows)))]
    0.0
}

/// 地方時 (年, 月, 日, 時, 分, 秒)
pub fn local_time(secs: i64) -> (i32, i32, i32, i32, i32, i32) {
    #[cfg(unix)]
    {
        let secs = secs as libc::time_t;
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        // SAFETY: localtime_r は渡した tm に書くだけ
        unsafe { libc::localtime_r(&secs, &mut tm) };
        (tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec)
    }
    #[cfg(windows)]
    {
        #[repr(C)]
        #[derive(Default)]
        struct SystemTime {
            y: u16,
            mo: u16,
            dow: u16,
            d: u16,
            h: u16,
            mi: u16,
            s: u16,
            ms: u16,
        }
        unsafe extern "system" {
            fn GetLocalTime(t: *mut SystemTime);
        }
        let _ = secs;
        let mut t = SystemTime::default();
        // SAFETY: t は有効な書き込み先
        unsafe { GetLocalTime(&mut t) };
        (t.y as i32, t.mo as i32, t.d as i32, t.h as i32, t.mi as i32, t.s as i32)
    }
}

/// Ctrl-C・Ctrl-Break・コンソールを閉じたときに f を呼ぶ（Windows のみ。Linux は main.rs の signal）
#[cfg(windows)]
pub fn on_ctrl(f: fn()) {
    static CB: std::sync::OnceLock<fn()> = std::sync::OnceLock::new();
    unsafe extern "system" fn handler(_kind: u32) -> i32 {
        if let Some(f) = CB.get() {
            f();
        }
        1
    }
    unsafe extern "system" {
        fn SetConsoleCtrlHandler(h: Option<unsafe extern "system" fn(u32) -> i32>, add: i32) -> i32;
    }
    let _ = CB.set(f);
    // SAFETY: handler は CB を読んで f を呼ぶだけ
    unsafe { SetConsoleCtrlHandler(Some(handler), 1) };
}
