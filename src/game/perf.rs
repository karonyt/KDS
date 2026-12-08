//! サーバーの重さ（/tps）と、プレイヤーの ping（/ping）。
//! TPS: 本体の回るたびに、進めた tick の数と、かかった時間を記録する（60 秒ぶん）。
//! ping: NetworkStackLatency（id 115）を送り、返ってくるまでの時間を測る（クライアントは値を 1000 倍・1/1000 にして返すことがあるので、どちらも受ける）。

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

struct Sample {
    at: Instant,
    ticks: u64,
    ms: f32,
}

static SAMPLES: Mutex<VecDeque<Sample>> = Mutex::new(VecDeque::new());

/// 本体が 1 回まわった（進めた tick 数・かかった ms）。
pub fn record(ticks: u64, ms: f32) {
    let mut s = SAMPLES.lock().unwrap();
    let now = Instant::now();
    s.push_back(Sample { at: now, ticks, ms });
    while s.front().is_some_and(|x| now.duration_since(x.at) > Duration::from_secs(61)) {
        s.pop_front();
    }
}

pub struct Report {
    /// 5 秒・1 分の TPS
    pub tps: [f32; 2],
    /// 1 tick あたりの平均・最大 ms（5 秒）
    pub mspt: f32,
    pub mspt_max: f32,
}

pub fn report() -> Report {
    let s = SAMPLES.lock().unwrap();
    let now = Instant::now();
    let tps = |secs: u64| {
        let win = Duration::from_secs(secs);
        let first = s.iter().find(|x| now.duration_since(x.at) <= win);
        let Some(first) = first else { return 20.0 };
        let span = now.duration_since(first.at).as_secs_f32().max(1.0);
        let t: u64 = s.iter().filter(|x| now.duration_since(x.at) <= win).map(|x| x.ticks).sum();
        (t as f32 / span).min(20.0)
    };
    let recent: Vec<&Sample> = s.iter().filter(|x| now.duration_since(x.at) <= Duration::from_secs(5) && x.ticks > 0).collect();
    let ticks: u64 = recent.iter().map(|x| x.ticks).sum();
    let ms: f32 = recent.iter().map(|x| x.ms).sum();
    let mspt = if ticks > 0 { ms / ticks as f32 } else { 0.0 };
    let mspt_max = recent.iter().map(|x| x.ms / x.ticks as f32).fold(0.0, f32::max);
    Report { tps: [tps(5), tps(60)], mspt, mspt_max }
}

/// NetworkStackLatency（返事を求める）
pub fn latency_packet(v: i64) -> Vec<u8> {
    crate::proto::packets::packet(115, |w| {
        w.i64(v).bool(true);
    })
}

/// 返ってきた値が送ったものと同じか（そのまま・1000 倍・1/1000）
pub fn matches(sent: i64, got: i64) -> bool {
    got == sent || got == sent.wrapping_mul(1000) || got.wrapping_mul(1000) == sent
}

/// 1 回の処理を段階ごとに測り、重かった（25 ms 以上）ときだけ内訳をログに出す（1 秒に 1 回まで）。
pub struct Lap {
    last: Instant,
    start: Instant,
    /// このスレッドが使った CPU 時間（始め、µs）。壁の時間との差は、CPU の順番待ち・ロックの待ちなど
    cpu0: u64,
    parts: Vec<(&'static str, f32)>,
}

/// このスレッドが使った CPU 時間（µs）
pub fn thread_cpu_us() -> u64 {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: ts は有効な書き込み先
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) };
    ts.tv_sec as u64 * 1_000_000 + ts.tv_nsec as u64 / 1000
}

static LAST_SLOW: Mutex<Option<Instant>> = Mutex::new(None);
static PHASE_SUMS: Mutex<Vec<(&'static str, f64)>> = Mutex::new(Vec::new());

/// 足しておいた段階ごとの時間を取り出す（ms の合計）
pub fn take_phase_sums() -> Vec<(&'static str, f64)> {
    std::mem::take(&mut *PHASE_SUMS.lock().unwrap())
}

impl Lap {
    pub fn new(start: Instant) -> Self {
        Lap { last: start, start, cpu0: thread_cpu_us(), parts: Vec::with_capacity(8) }
    }
    pub fn mark(&mut self, name: &'static str) {
        let now = Instant::now();
        self.parts.push((name, now.duration_since(self.last).as_secs_f32() * 1000.0));
        self.last = now;
    }
    /// 段階ごとの時間を足しておく（KARO_PERF_STATS の内訳）
    pub fn add_to_sums(&self) {
        let mut g = PHASE_SUMS.lock().unwrap();
        for &(n, ms) in &self.parts {
            match g.iter_mut().find(|x| x.0 == n) {
                Some(x) => x.1 += ms as f64,
                None => g.push((n, ms as f64)),
            }
        }
    }
    /// n: この回に進めた tick の数（遅れを取り戻すときは 2 以上）
    pub fn report(&self, tick: u64, n: u64) {
        let total = self.start.elapsed().as_secs_f32() * 1000.0;
        if total < 25.0 {
            return;
        }
        let mut g = LAST_SLOW.lock().unwrap();
        if g.is_some_and(|t| t.elapsed() < Duration::from_secs(1)) {
            return;
        }
        *g = Some(Instant::now());
        let s: Vec<String> = self.parts.iter().filter(|p| p.1 >= 1.0).map(|(n, ms)| format!("{n} {ms:.1}")).collect();
        let cpu = (thread_cpu_us() - self.cpu0) as f32 / 1000.0;
        eprintln!("重い tick {tick}: {total:.1} ms・CPU {cpu:.1} ms・{n} tick ぶん（{}）", s.join("・"));
    }
}

/// 起動の段ごとのメモリ（KARO_MEM_TRACE=1 のとき。RssAnon＝本当に使っているメモリ、前の段からの差も）
pub fn mem_mark(label: &str) {
    static LAST: Mutex<u64> = Mutex::new(0);
    if std::env::var_os("KARO_MEM_TRACE").is_none() {
        return;
    }
    let kb = std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|t| t.lines().find(|l| l.starts_with("RssAnon:")).and_then(|l| l.split_whitespace().nth(1).and_then(|v| v.parse::<u64>().ok())))
        .unwrap_or(0);
    let mut last = LAST.lock().unwrap();
    eprintln!("メモリ: {label} … RssAnon {} MB（+{} MB）", kb / 1024, kb.saturating_sub(*last) / 1024);
    *last = kb;
}
