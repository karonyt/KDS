//! 「ときどき固まる」を調べる記録（常時オン・軽い）。標準エラーへ 1 行ずつ（console.rs で `[karo]` 行になる）。
//! - 遅い tick（KARO_SLOW_TICK_MS、既定 200 ms）: 内訳・人数・モブ数。同じ一番重い段が続くときは 10 秒に 1 回
//! - プレイヤーごと: 送り待ち 1MB 超・PlayerAuthInput が 5 秒来ない・アンチチートで位置を戻した（同じ人・同じ種類は 10 秒に 1 回）
//! - 入っている人の半分以上の入力が同時に止まった（全員の画面が固まった）: 共通に送ったものをログへ・全員の直前の送信を logs/kds-freeze-*.txt へ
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

/// 送ったパケットの記録（1 人あたり直近 KEEP ぶん・上限 CAP 個）。全員の画面が同時に固まったとき（12/16 21:37 Earth で 24 人・
/// 12/19 20:33 と 21:15:46 Earth で約 30 人）、固まる直前に何を送ったかを「入力が来ない」の最初の 1 回で出す。
///
/// 12/19: この記録は本番で 1 回も出ていなかった。本体の毎 tick の送り（main.rs の「溜まったものを送る」）は
/// Session::take_batch を通らずに s.out をそのまま圧縮のスレッドへ渡していて、sent_batch が呼ばれるのは
/// ログインの途中などの take_batch だけだった（SENT にその人の記録が無く、dump_sent が何も出さずに戻っていた）。
/// 今は main.rs の送りの直前でも sent_batch を呼ぶ。
struct Sent {
    at: Instant,
    id: u16,
    len: u32,
    head: [u8; 24],
    /// 中身の全部（BODY_MAX 以下で、チャンクでないもの。1 人あたり BODY_BUDGET まで）。全員が同時に固まったときにファイルへ出す
    body: Option<Box<[u8]>>,
}
const KEEP: Duration = Duration::from_secs(12);
const CAP: usize = 6000;
/// 中身を残す 1 つの大きさの上限と、1 人あたりの合計（30 人で 60MB まで。超えたら古いものの中身から捨てる）
const BODY_MAX: usize = 16 * 1024;
const BODY_BUDGET: usize = 2 << 20;
/// 中身を残さない種類（1 人ずつ違い、量が多い）: LevelChunk 58・SubChunk 174
const NO_BODY: [u16; 2] = [58, 174];

#[derive(Default)]
struct SentQ {
    q: std::collections::VecDeque<Sent>,
    body_bytes: usize,
    /// これより前（q の番号）は中身を捨て済み。中身は古いものから捨てる（固まる直前の新しいものを残す）
    body_from: usize,
}

static SENT: Mutex<Option<HashMap<u64, SentQ>>> = Mutex::new(None);

/// 送るまとめを作る直前に呼ぶ（body: 長さつきパケットの並び）。take_batch と main.rs の毎 tick の送りの両方から
pub fn sent_batch(rid: u64, body: &[u8]) {
    let now = Instant::now();
    let mut g = SENT.lock().unwrap();
    let sq = g.get_or_insert_with(HashMap::new).entry(rid).or_default();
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
        let keep_body = p.len() <= BODY_MAX && !NO_BODY.contains(&id);
        if keep_body {
            sq.body_bytes += p.len();
        }
        sq.q.push_back(Sent { at: now, id, len: n, head, body: keep_body.then(|| p.into()) });
        i = end;
    }
    while sq.q.len() > CAP || sq.q.front().is_some_and(|s| now.duration_since(s.at) > KEEP) {
        if let Some(s) = sq.q.pop_front() {
            sq.body_bytes -= s.body.as_ref().map_or(0, |b| b.len());
            sq.body_from = sq.body_from.saturating_sub(1);
        }
    }
    while sq.body_bytes > BODY_BUDGET && sq.body_from < sq.q.len() {
        if let Some(b) = sq.q[sq.body_from].body.take() {
            sq.body_bytes -= b.len();
        }
        sq.body_from += 1;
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

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// 最後の入力の 3 秒前〜1 秒後に送ったものを、種類ごとに（個数・合計・最大）。いちばん大きいものの頭 24 バイトも
fn dump_sent(rid: u64, name: &str, input_at: Instant) {
    let g = SENT.lock().unwrap();
    let Some(sq) = g.as_ref().and_then(|m| m.get(&rid)) else {
        // 12/19: 記録が無いときも黙って戻らない（本番で 1 行も出ず、出ない理由が分からなかった）
        eprintln!("固まる前に送ったもの: {name} 記録なし（runtime_id {rid}）");
        return;
    };
    let from = input_at.checked_sub(Duration::from_secs(3)).unwrap_or(input_at);
    let to = input_at + Duration::from_secs(1);
    let mut by: std::collections::BTreeMap<u16, (u32, u64, u32)> = Default::default();
    let mut big: Option<&Sent> = None;
    for s in sq.q.iter().filter(|s| s.at >= from && s.at <= to) {
        let e = by.entry(s.id).or_default();
        e.0 += 1;
        e.1 += s.len as u64;
        e.2 = e.2.max(s.len);
        if big.is_none_or(|b| s.len > b.len) {
            big = Some(s);
        }
    }
    let list: Vec<String> = by.iter().map(|(id, (n, sum, mx))| format!("{id}×{n}({sum}B/最大{mx})")).collect();
    let hx = big.map(|b| hex(&b.head[..(b.len as usize).min(24)])).unwrap_or_default();
    eprintln!("固まる前に送ったもの: {name} 入力の 3 秒前〜1 秒後: {} ／ 最大 id={} {}B 頭 {hx}", list.join(" "), big.map_or(0, |b| b.id), big.map_or(0, |b| b.len));
}

/// 同じものかを比べる鍵（中身があれば中身の全部、無ければ種類・長さ・頭 24 バイト）
fn sent_key(s: &Sent) -> (u16, u32, u64) {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    match &s.body {
        Some(b) => b.hash(&mut h),
        None => s.head.hash(&mut h),
    }
    (s.id, s.len, h.finish())
}

/// 全員が同時に固まったときに 1 回だけ（10 分に 1 回まで）: 止まった人みんなの「最後の入力の 3 秒前〜0.5 秒後」に送ったものから、
/// ほとんどの人（8 割以上）に共通して送ったもの（同じ中身）をログへ。全員分の直前 5 秒の送信（中身つき）を logs/kds-freeze-*.txt へ
fn dump_mass(stopped: &[(u64, String, Instant)], ingame: usize, dir: &std::path::Path) {
    let g = SENT.lock().unwrap();
    let empty = SentQ::default();
    let first = stopped.iter().map(|s| s.2).min().unwrap();
    let last = stopped.iter().map(|s| s.2).max().unwrap();
    let wall = std::time::SystemTime::now();
    let ago = |t: Instant| Instant::now().duration_since(t);
    let wall_of = |t: Instant| wall.checked_sub(ago(t)).unwrap_or(wall);
    let hms = |t: std::time::SystemTime| {
        let d = t.duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        let s = (d.as_secs() + 9 * 3600) % 86400;
        format!("{:02}:{:02}:{:02}.{:03}", s / 3600, s / 60 % 60, s % 60, d.subsec_millis())
    };
    // 共通に送ったもの: 鍵 → (人数, 例)
    let mut common: HashMap<(u16, u32, u64), (usize, &Sent)> = HashMap::new();
    let mut by_id: HashMap<u16, usize> = HashMap::new();
    for (rid, _, at) in stopped {
        let q = g.as_ref().and_then(|m| m.get(rid)).unwrap_or(&empty);
        let from = at.checked_sub(Duration::from_secs(3)).unwrap_or(*at);
        let to = *at + Duration::from_millis(500);
        let mut seen = std::collections::HashSet::new();
        let mut ids = std::collections::HashSet::new();
        for s in q.q.iter().filter(|s| s.at >= from && s.at <= to) {
            let k = sent_key(s);
            if seen.insert(k) {
                common.entry(k).or_insert((0, s)).0 += 1;
            }
            ids.insert(s.id);
        }
        for id in ids {
            *by_id.entry(id).or_default() += 1;
        }
    }
    let need = (stopped.len() * 8).div_ceil(10).max(2);
    let mut c: Vec<(&(u16, u32, u64), &(usize, &Sent))> = common.iter().filter(|(_, v)| v.0 >= need).collect();
    c.sort_by_key(|(k, v)| (std::cmp::Reverse(v.0), k.0, k.1));
    let mut ids: Vec<(u16, usize)> = by_id.into_iter().filter(|v| v.1 >= need).collect();
    ids.sort();
    let stamp = {
        let d = wall.duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
        let (y, mo, da, h, mi, se) = crate::os::local_time(d);
        format!("{y:04}{mo:02}{da:02}-{h:02}{mi:02}{se:02}")
    };
    let file = dir.join(format!("kds-freeze-{stamp}.txt"));
    let file = file.display();
    eprintln!(
        "全員が同時に固まった: {} 人中 {} 人の入力が止まった（最後の入力 {}〜{}）。8 割以上（{need} 人）に送った種類: {} ／ 詳しくは {file}",
        ingame,
        stopped.len(),
        hms(wall_of(first)),
        hms(wall_of(last)),
        ids.iter().map(|(id, n)| format!("{id}({n})")).collect::<Vec<_>>().join(" ")
    );
    for (k, (n, s)) in c.iter().take(40) {
        let b: &[u8] = s.body.as_deref().unwrap_or(&s.head[..(s.len as usize).min(24)]);
        eprintln!("同時に固まった・共通に送ったもの: id={} {}B {} 人 頭 {}", k.0, k.1, n, hex(&b[..b.len().min(48)]));
    }
    // ファイル: 共通のものは中身の全部、ひとりずつは直前 5 秒〜1 秒後の全部（中身は 1 つ 512 バイトまで）
    let mut t = String::new();
    use std::fmt::Write as _;
    let _ = writeln!(t, "# 全員が同時に固まった {}（{} 人中 {} 人）。時刻は日本時間。id はパケットの番号（下位 10 ビット）", hms(wall), ingame, stopped.len());
    let _ = writeln!(t, "## 8 割以上（{need} 人）に同じ中身を送ったもの（人数・id・長さ・中身の全部の 16 進）");
    for (k, (n, s)) in &c {
        let b: &[u8] = s.body.as_deref().unwrap_or(&s.head[..(s.len as usize).min(24)]);
        let _ = writeln!(t, "{n}\t{}\t{}\t{}{}", k.0, k.1, hex(b), if s.body.is_none() { "（頭だけ）" } else { "" });
    }
    for (rid, name, at) in stopped {
        let _ = writeln!(t, "## {name}（runtime_id {rid}）最後の入力 {}。列: 入力からの ms・id・長さ・中身", hms(wall_of(*at)));
        let q = g.as_ref().and_then(|m| m.get(rid)).unwrap_or(&empty);
        let from = at.checked_sub(Duration::from_secs(5)).unwrap_or(*at);
        let to = *at + Duration::from_secs(1);
        for s in q.q.iter().filter(|s| s.at >= from && s.at <= to) {
            let ms = s.at.duration_since(from).as_millis() as i64 - 5000;
            let b: &[u8] = s.body.as_deref().unwrap_or(&s.head[..(s.len as usize).min(24)]);
            let _ = writeln!(t, "{ms}\t{}\t{}\t{}{}", s.id, s.len, hex(&b[..b.len().min(512)]), if s.body.is_none() || b.len() > 512 { "…" } else { "" });
        }
    }
    drop(g);
    let _ = std::fs::create_dir_all(dir);
    if let Err(e) = std::fs::write(file.to_string(), t) {
        eprintln!("全員が同時に固まった: {file} を書けない（エラー {e}）");
    }
}

struct Watch {
    client_tick: u64,
    input_at: Instant,
    state: State,
    stages: Vec<(State, Instant)>,
    reported_join: bool,
    dumped: bool,
    rid: u64,
    name: String,
}

static WATCH: Mutex<Option<HashMap<u64, Watch>>> = Mutex::new(None);

/// 本体の 1 回ごとに、各プレイヤーについて呼ぶ（queued: そのプレイヤーへの送り待ちバイト）
pub fn watch(id: u64, s: &Session, queued: usize) {
    let now = Instant::now();
    let mut g = WATCH.lock().unwrap();
    let m = g.get_or_insert_with(HashMap::new);
    let w = m.entry(id).or_insert_with(|| Watch { client_tick: s.client_tick, input_at: now, state: s.state, stages: vec![(s.state, now)], reported_join: false, dumped: false, rid: s.runtime_id, name: s.identity.display_name.clone() });
    w.rid = s.runtime_id;
    let name = &s.identity.display_name;
    if w.name != *name {
        w.name = name.clone();
    }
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
        // 短く止まって戻った（2〜5 秒）も残す。5 秒以上は「入力が来ない」で出している（12/21 運営「たまに数秒固まる」。
        // 5 秒未満は記録に出ず、原因の送りが見えなかった）。戻った時点でも直前 12 秒の送りは残っている（KEEP）
        let idle = now.duration_since(w.input_at);
        if s.state == State::InGame && idle >= Duration::from_secs(2) {
            if idle < Duration::from_secs(5) {
                if allow(format!("sh:{name}")) {
                    eprintln!("入力が止まって戻った: {} {name} {:.1} 秒（送り待ち {} KB）", now_str(), idle.as_secs_f32(), queued / 1024);
                    dump_sent(s.runtime_id, name, w.input_at);
                }
            } else {
                eprintln!("入力が戻った: {} {name} {:.1} 秒止まっていた", now_str(), idle.as_secs_f32());
            }
        }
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

/// 全員が同時に固まったかを見る（本体の 1 回ごと、watch を全員に呼んだあと）。
/// 入っている人が 3 人以上で、その半分以上の入力が 5 秒以上止まり、止まった時刻が 3 秒以内にまとまっていれば、
/// 最初の人が止まって 8 秒たったところで（遅れて 5 秒に届く人も入れるため）dump_mass を 1 回。次は 10 分あける
pub fn mass_check() {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let now = Instant::now();
    let stopped: Vec<(u64, String, Instant)>;
    let ingame;
    {
        let g = WATCH.lock().unwrap();
        let Some(m) = g.as_ref() else { return };
        let inn: Vec<&Watch> = m.values().filter(|w| w.state == State::InGame).collect();
        ingame = inn.len();
        if ingame < 3 {
            return;
        }
        let idle: Vec<&&Watch> = inn.iter().filter(|w| now.duration_since(w.input_at) >= Duration::from_secs(5)).collect();
        if idle.len() < 3 || idle.len() * 2 < ingame {
            return;
        }
        let first = idle.iter().map(|w| w.input_at).min().unwrap();
        if now.duration_since(first) < Duration::from_secs(8) {
            return;
        }
        stopped = idle.iter().filter(|w| w.input_at <= first + Duration::from_secs(3)).map(|w| (w.rid, w.name.clone(), w.input_at)).collect();
        if stopped.len() < 3 || stopped.len() * 2 < ingame {
            return;
        }
    }
    {
        let mut l = LAST.lock().unwrap();
        if l.is_some_and(|t| now.duration_since(t) < Duration::from_secs(600)) {
            return;
        }
        *l = Some(now);
    }
    dump_mass(&stopped, ingame, std::path::Path::new("logs"));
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
        assert_eq!(q.q.iter().map(|s| (s.id, s.len)).collect::<Vec<_>>(), vec![(10, 4), (194, 302)]);
    }

    /// 本体の毎 tick の送りでも記録し、中身も残す（チャンクは頭だけ）。古いものと中身の量は捨てる
    #[test]
    fn sent_keeps_body_except_chunks() {
        let mut body = vec![];
        crate::proto::batch::append(&mut body, &[0x09, 5, 6]);
        crate::proto::batch::append(&mut body, &[58, 1, 2, 3]);
        super::sent_batch(999_002, &body);
        let g = super::SENT.lock().unwrap();
        let q = &g.as_ref().unwrap()[&999_002];
        assert_eq!(q.q[0].body.as_deref(), Some(&[0x09u8, 5, 6][..]));
        assert!(q.q[1].body.is_none());
        assert_eq!(q.body_bytes, 3);
        drop(g);
        // 中身の合計が上限を超えたら、古いものから中身だけ捨てる（頭は残す）
        let mut big = vec![];
        for _ in 0..200 {
            crate::proto::batch::append(&mut big, &[0x09].into_iter().chain(std::iter::repeat_n(1u8, 15_000)).collect::<Vec<u8>>());
        }
        super::sent_batch(999_002, &big);
        let g = super::SENT.lock().unwrap();
        let q = &g.as_ref().unwrap()[&999_002];
        assert!(q.body_bytes <= super::BODY_BUDGET);
        assert!(q.q[0].body.is_none() && q.q.back().unwrap().body.is_some());
        assert_eq!(q.q.len(), 202);
    }

    /// 同時に固まった人みんなに同じ中身を送ったものを見つけ、ファイルに書く
    #[test]
    fn mass_dump_finds_common() {
        let dir = std::env::temp_dir().join(format!("kds-freeze-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut stopped = vec![];
        let at = std::time::Instant::now();
        for r in 0..4u64 {
            let mut body = vec![];
            crate::proto::batch::append(&mut body, &[0x0a, 0xde, 0xad]);
            crate::proto::batch::append(&mut body, &[0x6f, r as u8]);
            super::sent_batch(999_100 + r, &body);
            stopped.push((999_100 + r, format!("p{r}"), at));
        }
        super::dump_mass(&stopped, 5, &dir);
        let f = std::fs::read_dir(&dir).unwrap().next().unwrap().unwrap().path();
        let t = std::fs::read_to_string(&f).unwrap();
        assert!(t.contains("4\t10\t3\t0adead"), "{t}");
        // 人ごとに違うもの（MoveActorDelta 111）は共通に入れない。人ごとの欄には入る
        let (common, each) = t.split_once("## p").unwrap();
        assert!(!common.contains("\t111\t"), "{t}");
        assert!(each.contains("\t111\t2\t6f"), "{t}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn allow_limits() {
        assert!(super::allow("t:x".into()));
        assert!(!super::allow("t:x".into()));
    }
}

/// 10 分のあいだに送ったパケット（圧縮前）を、量の多い種類から 15 個ログへ（12/21 クライアントのラグの的を決めるため。batch.rs count_sent）
pub fn log_sent_stats() {
    let (top, total) = crate::proto::batch::sent_report(15);
    if total == 0 {
        return;
    }
    let list: Vec<String> = top
        .iter()
        .map(|&(id, n, b)| {
            let name = crate::script::host::world1::pk_name(id as u32).trim_end_matches("Packet");
            format!("{}({id}) {:.1}%・{}KB・{n}回", if name.is_empty() { "?" } else { name }, b as f64 * 100.0 / total as f64, b / 1024)
        })
        .collect();
    eprintln!("送った量（10 分・圧縮前）: 計 {} MB: {}", total / (1 << 20), list.join(" "));
}
