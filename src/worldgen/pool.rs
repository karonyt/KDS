//! 別スレッドで作る仕組みと、1 段目の写し。
//!
//! - チャンクの仕上げ（2 段目の地物）は、となり 8 チャンクの 1 段目も見る（はみ出す木や鉱石を、どちらのチャンクにも同じに置く）。
//!   1 段目は少しのあいだ覚えておく（プレイヤーは続けて隣を読むので、作り直しが減る）。
//! - スレッドの数は上限つき（既定 2）。ゲームの tick は止めない（頼んで、できたら知らせを受ける）。

use super::terrain::Proto;
use super::{Generated, Overworld};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Condvar, Mutex};

/// 1 段目の写し（古いものから捨てる）
pub struct ProtoCache {
    cap: usize,
    map: HashMap<(i32, i32), Arc<Proto>>,
    order: VecDeque<(i32, i32)>,
}

impl ProtoCache {
    pub fn new(cap: usize) -> Self {
        ProtoCache { cap: cap.max(9), map: HashMap::new(), order: VecDeque::new() }
    }

    pub fn get(&self, k: (i32, i32)) -> Option<Arc<Proto>> {
        self.map.get(&k).cloned()
    }

    pub fn put(&mut self, k: (i32, i32), p: Arc<Proto>) {
        if self.map.insert(k, p).is_none() {
            self.order.push_back(k);
        }
        while self.map.len() > self.cap {
            if let Some(o) = self.order.pop_front() {
                self.map.remove(&o);
            } else {
                break;
            }
        }
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

fn proto_of(ow: &Overworld, cache: &mut ProtoCache, k: (i32, i32)) -> Arc<Proto> {
    if let Some(p) = cache.get(k) {
        return p;
    }
    let p = Arc::new(ow.proto(k.0, k.1));
    cache.put(k, p.clone());
    p
}

/// チャンクを 1 つ仕上げる（1 つのスレッドの中で）
/// 地物を置くときに見るまわりのチャンクの半径（5×5）。12/13: 3×3 だと、となりのチャンクの木を置き直すときに、そのまた外のチャンクの
/// 葉や木が無いものとして決めるので、となりのチャンク自身を作ったときと木の有無が変わり、葉が境目でまっすぐ切れていた
/// （森で多い。地形の高さはずれていない）。5×5 なら、となりの地物はそのまた外の地物まで見て、自身のときと同じに決まる
pub const DECO_R: i32 = 2;

pub fn generate(ow: &Overworld, cache: &mut ProtoCache, cx: i32, cz: i32) -> Generated {
    let center = proto_of(ow, cache, (cx, cz));
    let r = DECO_R;
    let mut around: Vec<Arc<Proto>> = Vec::with_capacity(((2 * r + 1) * (2 * r + 1)) as usize);
    for dx in -r..=r {
        for dz in -r..=r {
            if dx == 0 && dz == 0 {
                around.push(center.clone());
            } else {
                around.push(proto_of(ow, cache, (cx + dx, cz + dz)));
            }
        }
    }
    let cache = std::cell::RefCell::new(cache);
    ow.features.finish(ow, &around, Some(&|k| proto_of(ow, &mut cache.borrow_mut(), k)))
}

/// 共有の写し（スレッドどうしで使う）
pub struct Shared {
    pub ow: Arc<Overworld>,
    cache: Mutex<ProtoCache>,
    /// 作っている最中の 1 段目（同じものを 2 本のスレッドで作らない）
    busy: Mutex<std::collections::HashSet<(i32, i32)>>,
    cv: Condvar,
}

impl Shared {
    pub fn new(ow: Arc<Overworld>, cap: usize) -> Self {
        Shared { ow, cache: Mutex::new(ProtoCache::new(cap)), busy: Mutex::new(Default::default()), cv: Condvar::new() }
    }

    fn proto(&self, k: (i32, i32)) -> Arc<Proto> {
        loop {
            if let Some(p) = self.cache.lock().unwrap().get(k) {
                return p;
            }
            let mut b = self.busy.lock().unwrap();
            if b.contains(&k) {
                // ほかのスレッドが作っている: できるまで待つ
                let _b = self.cv.wait_while(b, |b| b.contains(&k)).unwrap();
                continue;
            }
            b.insert(k);
            drop(b);
            let p = Arc::new(self.ow.proto(k.0, k.1));
            self.cache.lock().unwrap().put(k, p.clone());
            self.busy.lock().unwrap().remove(&k);
            self.cv.notify_all();
            return p;
        }
    }

    pub fn generate(&self, cx: i32, cz: i32) -> Generated {
        let r = DECO_R;
        let mut around: Vec<Arc<Proto>> = Vec::with_capacity(((2 * r + 1) * (2 * r + 1)) as usize);
        for dx in -r..=r {
            for dz in -r..=r {
                around.push(self.proto((cx + dx, cz + dz)));
            }
        }
        self.ow.features.finish(&self.ow, &around, Some(&|k| self.proto(k)))
    }
}

/// できたら Some（作ったもの）。もうだれの近くでもなくなって取りやめたら None
type Done = Box<dyn FnOnce(Option<Generated>) + Send>;

/// 頼みを受けて、決まった数のスレッドで作る。
pub struct Pool {
    q: Arc<(Mutex<PoolQ>, Condvar)>,
}

#[derive(Default)]
struct PoolQ {
    /// 頼まれた順（近い所を先に頼んでもらう）
    order: VecDeque<(i32, i32)>,
    waiting: HashMap<(i32, i32), Vec<Done>>,
    stop: bool,
}

impl Pool {
    /// dim: この列の次元（0 地上・1 ネザー・2 エンド）。近い所を選ぶのは、同じ次元にいる人だけで見る
    pub fn start(shared: Arc<Shared>, threads: usize, dim: i32) -> Self {
        let q: Arc<(Mutex<PoolQ>, Condvar)> = Arc::new((Mutex::new(PoolQ::default()), Condvar::new()));
        for i in 0..threads.max(1) {
            let q = q.clone();
            let sh = shared.clone();
            std::thread::Builder::new()
                .name(format!("worldgen-{i}"))
                .spawn(move || loop {
                    let k = {
                        let (m, cv) = &*q;
                        let mut g = cv.wait_while(m.lock().unwrap(), |g| g.order.is_empty() && !g.stop).unwrap();
                        if g.stop {
                            return;
                        }
                        // だれの近くでもなくなった頼み（抜けた・遠くへ行った）は作らずに捨てる。
                        // 前は頼まれた分を最後まで作っていて、描画距離の広い人が抜けたあとも何分も CPU を使い続けた（12/9 Windows の実機）
                        let focus = focus_list(dim);
                        let dropped = prune(&mut g, &focus);
                        if !dropped.is_empty() {
                            drop(g);
                            for cb in dropped {
                                cb(None);
                            }
                            continue;
                        }
                        // 立っている人に近いものから
                        let i = nearest(&g.order, &focus.iter().map(|f| (f.0, f.1)).collect::<Vec<_>>());
                        g.order.remove(i).unwrap()
                    };
                    let t = std::time::Instant::now();
                    let out = sh.generate(k.0, k.1);
                    note_time(t.elapsed());
                    let cbs = q.0.lock().unwrap().waiting.remove(&k).unwrap_or_default();
                    let mut out = Some(out);
                    let n = cbs.len();
                    for (i, cb) in cbs.into_iter().enumerate() {
                        // 1 つ目以外へは作り直さずに写しを渡す
                        let g = if i + 1 == n { out.take().unwrap() } else { clone_gen(out.as_ref().unwrap()) };
                        cb(Some(g));
                    }
                })
                .expect("worldgen thread");
        }
        Pool { q }
    }

    /// 頼む。できたら done が（作ったスレッドで）呼ばれる。同じチャンクの頼みはまとめる。
    pub fn request(&self, cx: i32, cz: i32, done: Done) {
        let (m, cv) = &*self.q;
        let mut g = m.lock().unwrap();
        let k = (cx, cz);
        match g.waiting.get_mut(&k) {
            Some(v) => v.push(done),
            None => {
                g.waiting.insert(k, vec![done]);
                g.order.push_back(k);
                cv.notify_one();
            }
        }
    }

    /// 待っている数
    pub fn pending(&self) -> usize {
        self.q.0.lock().unwrap().order.len()
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        self.q.0.lock().unwrap().stop = true;
        self.q.1.notify_all();
    }
}

/// 地形を作る人の立っている所（キーは誰か・値は (次元, チャンク x, z, 見える半径, いつ)）。FOCUS_SECS より古いものは見ない
/// （本体が 1 秒ごとに全員ぶんを知らせ直す: main.rs。抜けた人は知らせが止まって消える）
static FOCUS: std::sync::LazyLock<Mutex<HashMap<u64, (i32, i32, i32, i32, std::time::Instant)>>> = std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));
const FOCUS_SECS: u64 = 10;
/// 見える半径より、これだけ外までの頼みは残す（session の sent_chunks は半径 + 2 まで覚えている。それより外は、戻ったときに頼み直される）
const KEEP_MARGIN: i32 = 4;

/// 人の居場所と見える半径（チャンク）を知らせる。dim はこの次元の列だけで使う
pub fn set_focus(who: u64, dim: i32, cx: i32, cz: i32, radius: i32) {
    FOCUS.lock().unwrap().insert(who, (dim, cx, cz, radius, std::time::Instant::now()));
}

fn focus_list(dim: i32) -> Vec<(i32, i32, i32)> {
    let mut f = FOCUS.lock().unwrap();
    f.retain(|_, v| v.4.elapsed().as_secs() < FOCUS_SECS);
    f.values().filter(|v| v.0 == dim).map(|v| (v.1, v.2, v.3)).collect()
}

/// だれかの見える範囲（半径 + KEEP_MARGIN）に入っているか
fn wanted(k: (i32, i32), focus: &[(i32, i32, i32)]) -> bool {
    focus.iter().any(|&(fx, fz, r)| {
        let (dx, dz, r) = ((k.0 - fx) as i64, (k.1 - fz) as i64, (r + KEEP_MARGIN) as i64);
        dx * dx + dz * dz <= r * r
    })
}

/// 列から、だれの近くでもない頼みを外す。返すのは、取りやめを知らせる相手
fn prune(g: &mut PoolQ, focus: &[(i32, i32, i32)]) -> Vec<Done> {
    if g.order.iter().all(|&k| wanted(k, focus)) {
        return vec![];
    }
    let mut out = vec![];
    let PoolQ { order, waiting, .. } = g;
    order.retain(|k| {
        if wanted(*k, focus) {
            return true;
        }
        out.extend(waiting.remove(k).unwrap_or_default());
        false
    });
    out
}

/// 列の中で、だれかにいちばん近いものの位置。人がいなければ先頭
fn nearest(order: &VecDeque<(i32, i32)>, focus: &[(i32, i32)]) -> usize {
    if focus.is_empty() {
        return 0;
    }
    let mut best = (i64::MAX, 0);
    for (i, &(x, z)) in order.iter().enumerate() {
        let d = focus.iter().map(|&(fx, fz)| { let (dx, dz) = ((x - fx) as i64, (z - fz) as i64); dx * dx + dz * dz }).min().unwrap();
        if d < best.0 {
            best = (d, i);
        }
    }
    best.1
}

/// 既定のスレッドの数: CPU の数 − 1（ゲームの tick に 1 つ残す）。上限は無い
pub fn default_threads() -> usize {
    std::thread::available_parallelism().map(|n| n.get().saturating_sub(1)).unwrap_or(2).max(1)
}

fn clone_gen(g: &Generated) -> Generated {
    Generated { cx: g.cx, cz: g.cz, min_y: g.min_y, height: g.height, blocks: g.blocks.clone(), water_layer: g.water_layer.clone(), biomes: g.biomes.clone(), heights: g.heights, block_entities: g.block_entities.clone(), entities: g.entities.clone() }
}

/// 作った数と時間（200 チャンクごとに平均と RSS をログへ）
fn note_time(d: std::time::Duration) {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    static US: AtomicU64 = AtomicU64::new(0);
    let us = US.fetch_add(d.as_micros() as u64, Ordering::Relaxed) + d.as_micros() as u64;
    let n = N.fetch_add(1, Ordering::Relaxed) + 1;
    if n % 200 == 0 {
        let rss = crate::os::proc_status_kb("VmRSS");
        eprintln!("地形生成: {n} チャンク・1 チャンク平均 {:.1} ms（1 スレッドあたり）・RSS {rss} KB", us as f64 / n as f64 / 1000.0);
    }
}

#[cfg(test)]
mod prune_tests {
    use super::*;
    #[test]
    fn drops_requests_nobody_wants() {
        let mut g = PoolQ::default();
        let hits = Arc::new(Mutex::new(vec![]));
        for k in [(0, 0), (10, 0), (40, 0), (100, 100)] {
            let h = hits.clone();
            g.waiting.insert(k, vec![Box::new(move |r: Option<Generated>| h.lock().unwrap().push((k, r.is_some())))]);
            g.order.push_back(k);
        }
        // 半径 32 の人が (0, 0) にいる: 36 チャンクまで残す
        let dropped = prune(&mut g, &[(0, 0, 32)]);
        assert_eq!(g.order.iter().copied().collect::<Vec<_>>(), vec![(0, 0), (10, 0)]);
        assert_eq!(dropped.len(), 2);
        for cb in dropped {
            cb(None);
        }
        assert_eq!(*hits.lock().unwrap(), vec![((40, 0), false), ((100, 100), false)]);
        // だれもいなければ全部やめる
        let dropped = prune(&mut g, &[]);
        assert!(g.order.is_empty() && g.waiting.is_empty());
        assert_eq!(dropped.len(), 2);
    }
}
