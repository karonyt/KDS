//! 「ときどき固まる」を調べる記録（常時オン・軽い）。標準エラーへ 1 行ずつ（console.rs で `[karo]` 行になる）。
//! - 遅い tick（KARO_SLOW_TICK_MS、既定 200 ms）: 内訳・人数・モブ数。同じ一番重い段が続くときは 10 秒に 1 回
//! - プレイヤーごと: 送り待ち 1MB 超・PlayerAuthInput が 5 秒来ない・アンチチートで位置を戻した（同じ人・同じ種類は 10 秒に 1 回）
//! - 入場に 5 秒以上かかった人の段階ごとの時刻

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::session::{Session, State};

const EVERY: Duration = Duration::from_secs(10);

fn now_str() -> String {
    chrono_like()
}

/// 時刻（ローカル時刻 HH:MM:SS）
fn chrono_like() -> String {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    // 日本時間で出す（本番は JST）
    let s = (t + 9 * 3600) % 86400;
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

pub fn slow_ms() -> f32 {
    static V: OnceLock<f32> = OnceLock::new();
    *V.get_or_init(|| std::env::var("KARO_SLOW_TICK_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(200.0))
}

/// 前に出した時刻（種類ごと）。出してよければ true
fn allow(key: String) -> bool {
    static LAST: Mutex<Option<HashMap<String, Instant>>> = Mutex::new(None);
    let mut g = LAST.lock().unwrap();
    let m = g.get_or_insert_with(HashMap::new);
    let now = Instant::now();
    if m.len() > 4096 {
        m.retain(|_, t| now.duration_since(*t) < EVERY);
    }
    match m.get(&key) {
        Some(t) if now.duration_since(*t) < EVERY => false,
        _ => {
            m.insert(key, now);
            true
        }
    }
}

/// 遅い tick（parts: 段階ごとの ms）
pub fn slow_tick(tick: u64, ms: f32, parts: &[(&'static str, f32)], players: usize, mobs: usize) {
    if ms < slow_ms() {
        return;
    }
    let top = parts.iter().fold(("", 0.0f32), |a, p| if p.1 > a.1 { *p } else { a });
    if !allow(format!("tick:{}", top.0)) {
        return;
    }
    let s: Vec<String> = parts.iter().filter(|p| p.1 >= 1.0).map(|(n, ms)| format!("{n} {ms:.0}")).collect();
    eprintln!("遅い tick: {} tick {tick} {ms:.0} ms（{}）{players} 人・モブ {mobs} 体", now_str(), s.join("・"));
}

/// アンチチートで位置を戻した
pub fn corrected(name: &str, kind: &str) {
    if allow(format!("ac:{name}")) {
        eprintln!("位置を戻した: {} {name}（{kind}）", now_str());
    }
}

/// 送ったパケットの記録（1 人あたり直近 KEEP ぶん・上限 CAP 個）。全員の画面が同時に固まったとき（12/16 21:37 Earth で 24 人）、
/// 固まる直前に何を送ったかを「入力が来ない」の最初の 1 回で出す
struct Sent {
    at: Instant,
    id: u16,
    len: u32,
    head: [u8; 24],
}
const KEEP: Duration = Duration::from_secs(12);
const CAP: usize = 6000;

static SENT: Mutex<Option<HashMap<u64, std::collections::VecDeque<Sent>>>> = Mutex::new(None);

/// take_batch の直前に呼ぶ（body: 長さつきパケットの並び）
pub fn sent_batch(rid: u64, body: &[u8]) {
    let now = Instant::now();
    let mut g = SENT.lock().unwrap();
    let q = g.get_or_insert_with(HashMap::new).entry(rid).or_default();
    let mut i = 0usize;
    while i < body.len() {
        let Some((n, k)) = varint(&body[i..]) else { break };
        i += k;
        let end = (i + n as usize).min(body.len());
        let p = &body[i..end];
        let id = varint(p).map(|(v, _)| (v & 0x3ff) as u16).unwrap_or(0);
        let mut head = [0u8; 24];
        let h = p.len().min(24);
        head[..h].copy_from_slice(&p[..h]);
        q.push_back(Sent { at: now, id, len: n, head });
        i = end;
    }
    while q.len() > CAP || q.front().is_some_and(|s| now.duration_since(s.at) > KEEP) {
        q.pop_front();
    }
}

fn varint(b: &[u8]) -> Option<(u32, usize)> {
    let mut v = 0u32;
    for (i, &x) in b.iter().enumerate().take(5) {
        v |= ((x & 0x7f) as u32) << (7 * i);
        if x & 0x80 == 0 {
            return Some((v, i + 1));
        }
    }
    None
}

/// 最後の入力の 3 秒前〜1 秒後に送ったものを、種類ごとに（個数・合計・最大）。いちばん大きいものの頭 24 バイトも
fn dump_sent(rid: u64, name: &str, input_at: Instant) {
    let g = SENT.lock().unwrap();
    let Some(q) = g.as_ref().and_then(|m| m.get(&rid)) else { return };
    let from = input_at.checked_sub(Duration::from_secs(3)).unwrap_or(input_at);
    let to = input_at + Duration::from_secs(1);
    let mut by: std::collections::BTreeMap<u16, (u32, u64, u32)> = Default::default();
    let mut big: Option<&Sent> = None;
    for s in q.iter().filter(|s| s.at >= from && s.at <= to) {
        let e = by.entry(s.id).or_default();
        e.0 += 1;
        e.1 += s.len as u64;
        e.2 = e.2.max(s.len);
        if big.is_none_or(|b| s.len > b.len) {
            big = Some(s);
        }
    }
    let list: Vec<String> = by.iter().map(|(id, (n, sum, mx))| format!("{id}×{n}({sum}B/最大{mx})")).collect();
    let hex = big.map(|b| b.head[..(b.len as usize).min(24)].iter().map(|x| format!("{x:02x}")).collect::<String>()).unwrap_or_default();
    eprintln!("固まる前に送ったもの: {name} 入力の 3 秒前〜1 秒後: {} ／ 最大 id={} {}B 頭 {hex}", list.join(" "), big.map_or(0, |b| b.id), big.map_or(0, |b| b.len));
}

struct Watch {
    client_tick: u64,
    input_at: Instant,
    state: State,
    stages: Vec<(State, Instant)>,
    reported_join: bool,
    dumped: bool,
}

static WATCH: Mutex<Option<HashMap<u64, Watch>>> = Mutex::new(None);

/// 本体の 1 回ごとに、各プレイヤーについて呼ぶ（queued: そのプレイヤーへの送り待ちバイト）
pub fn watch(id: u64, s: &Session, queued: usize) {
    let now = Instant::now();
    let mut g = WATCH.lock().unwrap();
    let m = g.get_or_insert_with(HashMap::new);
    let w = m.entry(id).or_insert_with(|| Watch { client_tick: s.client_tick, input_at: now, state: s.state, stages: vec![(s.state, now)], reported_join: false, dumped: false });
    let name = &s.identity.display_name;
    if s.state != w.state {
        w.state = s.state;
        w.stages.push((s.state, now));
        w.input_at = now;
        if s.state == State::InGame && !w.reported_join {
            w.reported_join = true;
            let t0 = w.stages[0].1;
            let total = now.duration_since(t0);
            if total >= Duration::from_secs(5) {
                let st: Vec<String> = w.stages.windows(2).map(|p| format!("{:?}→{:?} {:.1}s", p[0].0, p[1].0, p[1].1.duration_since(p[0].1).as_secs_f32())).collect();
                eprintln!("入場が遅い: {} {name} 合計 {:.1}s（{}）", now_str(), total.as_secs_f32(), st.join("・"));
            }
        }
    }
    if s.client_tick != w.client_tick {
        w.client_tick = s.client_tick;
        w.input_at = now;
        w.dumped = false;
    }
    if s.state != State::InGame {
        return;
    }
    if queued > 1 << 20 && allow(format!("q:{name}")) {
        eprintln!("送り待ちが多い: {} {name} {} KB", now_str(), queued / 1024);
    }
    let idle = now.duration_since(w.input_at);
    if idle >= Duration::from_secs(5) && allow(format!("in:{name}")) {
        eprintln!("入力が来ない: {} {name} {:.0} 秒（PlayerAuthInput なし・送り待ち {} KB）", now_str(), idle.as_secs_f32(), queued / 1024);
        if !w.dumped {
            w.dumped = true;
            dump_sent(s.runtime_id, name, w.input_at);
        }
    }
}

/// 抜けた人を消す（残っているものから、今いない id を消す）
pub fn retain(alive: impl Fn(u64) -> bool) {
    if let Some(m) = WATCH.lock().unwrap().as_mut() {
        m.retain(|k, _| alive(*k));
    }
}

/// 抜けた人の送った記録を消す（runtime_id で）
pub fn retain_sent(alive: impl Fn(u64) -> bool) {
    if let Some(m) = SENT.lock().unwrap().as_mut() {
        m.retain(|k, _| alive(*k));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn sent_records_ids() {
        let mut body = vec![];
        crate::proto::batch::append(&mut body, &[0x0a, 1, 2, 3]);
        crate::proto::batch::append(&mut body, &vec![0xc2, 0x01].into_iter().chain(std::iter::repeat_n(7u8, 300)).collect::<Vec<u8>>());
        super::sent_batch(999_001, &body);
        let g = super::SENT.lock().unwrap();
        let q = &g.as_ref().unwrap()[&999_001];
        assert_eq!(q.iter().map(|s| (s.id, s.len)).collect::<Vec<_>>(), vec![(10, 4), (194, 302)]);
    }

    #[test]
    fn allow_limits() {
        assert!(super::allow("t:x".into()));
        assert!(!super::allow("t:x".into()));
    }
}
