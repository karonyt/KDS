//! 明るさの近似（光の計算は担当 E が作る。それまでの仮。あとで E の光に差し替えられるよう、ここだけで使う）。
//! - 空の光: 真上を最大 64 マス見て、光を通さないブロックがあれば 0、葉や水は diffuse の分だけ減らす。時刻は見ない（生の明るさ）。
//! - ブロックの光: 半径 7 の箱の中の光るブロックから、マンハッタン距離の分だけ減らした最大（壁で遮らない）。光るブロックは 16³ の区画ごとに覚える。

use super::Tk;
use crate::game::session::Shared;
use crate::world::source::KwfWorld;

/// 真上を見る高さ
const SKY_SCAN: i32 = 64;

/// 空の光（0〜15）
pub fn sky(tk: &mut Tk, p: [i32; 3]) -> u8 {
    if p[1] >= crate::world::terrain_gen::y_cur().1 - 1 {
        return 15;
    }
    let top = (p[1] + SKY_SCAN).min(crate::world::terrain_gen::y_cur().1 - 1);
    let s = tk.sh;
    let col = tk.w.read_box([p[0], p[1] + 1, p[2]], [p[0], top, p[2]], &s.blocks, s.air, s.fallback_block);
    let mut att = 0u32;
    for r in col {
        if r == tk.air() {
            continue;
        }
        let d = tk.info(r).diffuse as u32;
        if d >= 15 {
            return 0;
        }
        att += d;
        if att >= 15 {
            return 0;
        }
    }
    (15 - att) as u8
}

/// ブロックの光（0〜15）
/// 12/8: 毎回 15×15×15 の箱を読んでいた（Earth の形・人が散った 45 人で本体の 27%）。
/// 16×16×16 の区画ごとに「光るブロックの一覧」を覚えて使い回す。ブロックが変わった区画だけ捨てる（世界の変化の控えで見る）。
pub fn block(tk: &mut Tk, p: [i32; 3]) -> u8 {
    block_at(tk.sh, tk.w, p)
}

/// block と同じ。Tk の無い所（モブの行き先選び）から使う
pub fn block_at(sh: &Shared, w: &KwfWorld, p: [i32; 3]) -> u8 {
    const R: i32 = 7;
    let lo = [p[0] - R, (p[1] - R).max(crate::world::terrain_gen::y_cur().0), p[2] - R];
    let hi = [p[0] + R, (p[1] + R).min(crate::world::terrain_gen::y_cur().1 - 1), p[2] + R];
    let mut best = 0i32;
    let mut g = EMIT.lock().unwrap();
    g.sync(w);
    for sx in (lo[0] >> 4)..=(hi[0] >> 4) {
        for sy in (lo[1] >> 4)..=(hi[1] >> 4) {
            for sz in (lo[2] >> 4)..=(hi[2] >> 4) {
                let key = (w.dim, sx, sy, sz);
                if !g.map.contains_key(&key) {
                    let l = emitters(sh, w, [sx, sy, sz]);
                    if g.map.len() >= EMIT_MAX || g.n + l.len() > EMIT_BLOCKS {
                        g.map.clear();
                        g.n = 0;
                    }
                    g.n += l.len();
                    g.map.insert(key, l);
                }
                for &(q, l) in &g.map[&key] {
                    let l = l as i32;
                    if l <= best || q[0] < lo[0] || q[0] > hi[0] || q[1] < lo[1] || q[1] > hi[1] || q[2] < lo[2] || q[2] > hi[2] {
                        continue;
                    }
                    let d = (q[0] - p[0]).abs() + (q[1] - p[1]).abs() + (q[2] - p[2]).abs();
                    best = best.max(l - d);
                }
            }
        }
    }
    best.clamp(0, 15) as u8
}

/// 覚えておく区画の数の上限（1 つは空の Vec なら数十バイト）
const EMIT_MAX: usize = 200_000;
/// 覚えておく光るブロックの数の上限（1 つ 16 バイトで約 32 MB）。溶岩だけの区画は 1 つで数万バイトになり、区画の数だけで数えると、ネザーで
/// モブが行き先を選ぶうちにたまり続けた（12/25 点検）
const EMIT_BLOCKS: usize = 2_000_000;

type Key = (i32, i32, i32, i32);

#[derive(Default)]
struct Emit {
    map: crate::game::redstone::kind::Map<Key, Vec<([i32; 3], u8)>>,
    /// map の中の光るブロックの数
    n: usize,
    /// 次元ごとの、見た変化の番号
    seq: [Option<u64>; 3],
    buf: Vec<([i32; 3], u32, u32)>,
}

impl Emit {
    fn drop_dim(&mut self, dim: i32) {
        self.map.retain(|k, _| k.0 != dim);
        self.n = self.map.values().map(Vec::len).sum();
    }

    /// 前に見たときから変わったブロックの区画を捨てる
    fn sync(&mut self, w: &crate::world::source::KwfWorld) {
        let Some(slot) = usize::try_from(w.dim).ok().filter(|&d| d < 3) else {
            self.map.clear();
            self.n = 0;
            return;
        };
        let now = w.edit_seq();
        match self.seq[slot] {
            Some(s) if s == now => {}
            Some(s) => {
                self.buf.clear();
                match w.edits_since_with(s, &mut self.buf) {
                    Some(_) => {
                        for &(q, ..) in &self.buf {
                            if let Some(o) = self.map.remove(&(w.dim, q[0] >> 4, q[1] >> 4, q[2] >> 4)) {
                                self.n -= o.len();
                            }
                        }
                    }
                    None => self.drop_dim(w.dim),
                }
                self.seq[slot] = Some(now);
            }
            None => {
                self.drop_dim(w.dim);
                self.seq[slot] = Some(now);
            }
        }
    }
}

static EMIT: std::sync::LazyLock<std::sync::Mutex<Emit>> = std::sync::LazyLock::new(Default::default);

/// 区画の中の光るブロック（位置, 光）。6 面とも同じ明るさ以上の光るブロックに囲まれた物（溶岩の中）は入れない: 外のどこから見ても、
/// 囲んでいる物の方が近い
fn emitters(sh: &Shared, w: &KwfWorld, s: [i32; 3]) -> Vec<([i32; 3], u8)> {
    let lo = [s[0] << 4, (s[1] << 4).max(crate::world::terrain_gen::y_cur().0), s[2] << 4];
    let hi = [lo[0] + 15, ((s[1] << 4) + 15).min(crate::world::terrain_gen::y_cur().1 - 1), lo[2] + 15];
    if lo[1] > hi[1] {
        return vec![];
    }
    let kinds = super::kind::kinds(sh);
    let v = w.read_box(lo, hi, &sh.blocks, sh.air, sh.fallback_block);
    let (sy, sz) = ((hi[1] - lo[1] + 1) as usize, (hi[2] - lo[2] + 1) as usize);
    let mut out = vec![];
    for (i, &r) in v.iter().enumerate() {
        if r == sh.air {
            continue;
        }
        let l = kinds.get(r).light;
        if l == 0 {
            continue;
        }
        let (dy, dz, dx) = (i % sy, (i / sy) % sz, i / sy / sz);
        let inside = dy > 0 && dy + 1 < sy && dz > 0 && dz + 1 < sz && dx > 0 && dx < 15;
        if inside && [i - 1, i + 1, i - sy, i + sy, i - sy * sz, i + sy * sz].iter().all(|&j| v[j] == r || v[j] != sh.air && kinds.get(v[j]).light >= l) {
            continue;
        }
        let (y, z, x) = (dy as i32 + lo[1], dz as i32 + lo[2], dx as i32 + lo[0]);
        out.push(([x, y, z], l as u8));
    }
    out
}

/// 明るさ（空とブロックの大きい方）
pub fn light(tk: &mut Tk, p: [i32; 3]) -> u8 {
    let s = sky(tk, p);
    if s >= 15 {
        return 15;
    }
    s.max(block(tk, p))
}

/// 作物が育つ明るさ（9）
const GROW: u8 = 9;

/// 次元ごとの、横にも広がる光の覚え（モブの湧きと同じ計算。サブチャンクごとに覚え、光の変わる変化のときだけ捨てる）
static SPREAD: std::sync::LazyLock<std::sync::Mutex<[crate::game::mobs::light::Light; 3]>> = std::sync::LazyLock::new(Default::default);

/// 横からも回り込む空の光（0〜15。時刻・天気は引かない）
fn spread(tk: &mut Tk, p: [i32; 3]) -> u8 {
    let Some(slot) = usize::try_from(tk.w.dim).ok().filter(|&d| d < 3) else { return 0 };
    let mut g = SPREAD.lock().unwrap();
    g[slot].sync(tk.sh, Some(tk.w));
    g[slot].at(tk.sh, tk.w, p).0 as u8
}

/// light と同じ（時刻を見ない）。真上がふさがって暗いときは、横から回り込む空の光も見る
pub fn light_side(tk: &mut Tk, p: [i32; 3]) -> u8 {
    let l = light(tk, p);
    if l >= GROW || !crate::game::dim::has_sky(tk.w.dim) { l } else { l.max(spread(tk, p)) }
}

/// 空が見えるか（雨が当たるか）
pub fn sees_sky(tk: &mut Tk, p: [i32; 3]) -> bool {
    sky(tk, p) >= 15
}

/// 今の明るさ（空の光から時刻と雨の分を引く。夜は 4）。空の光の無い次元（エンドなど）では空の分は 0。
/// BDS 1.26.70.3（12/22・bp/Ticknt。夜の野外で randomtickspeed 100 を 800 tick）: 小麦・樫の苗木・草の広がりは 1 つも進まず、
/// スイートベリー・菌糸・マングローブの芽は進んだ。前は時刻を見ず、作物が夜も育っていた（12/22 まで）
/// 真上が石で横の開いた畑（12/23・Karo1223N）: BDS は昼も昼の雨でも育つ（奥行き 3〜5 マス）。前の KDS は真上だけを見て 1 つも育たなかった。
/// 横の光は、足りないときだけ・横の光で足りうる時刻だけ計算する
pub fn now(tk: &mut Tk, p: [i32; 3]) -> u8 {
    let mut lv = 0;
    let s = if crate::game::dim::has_sky(tk.w.dim) {
        lv = crate::game::mobs::spawn::sky_level(tk.sh.time.load(std::sync::atomic::Ordering::Relaxed), tk.sh.ws.weather.lock().unwrap().rain);
        crate::game::mobs::spawn::sky_now(sky(tk, p) as i32, lv) as u8
    } else {
        0
    };
    if s >= 15 {
        return 15;
    }
    let l = s.max(block(tk, p));
    if l >= GROW || crate::game::mobs::spawn::sky_now(14, lv) < GROW as i32 || !crate::game::dim::has_sky(tk.w.dim) {
        return l;
    }
    l.max(crate::game::mobs::spawn::sky_now(spread(tk, p) as i32, lv) as u8)
}

/// 薄氷のマスの明るさ。now と同じ数え方で、9 より明るいときも横から回り込む空の光まで見る（11 まで要る）。
/// 横からの光は薄氷に入るとき 4 減っているので、block と同じ「1 マスで 1 減る」数え方にそろえる
pub fn on_frosted(tk: &mut Tk, p: [i32; 3]) -> u8 {
    let l = now(tk, p);
    if l >= 11 || !crate::game::dim::has_sky(tk.w.dim) {
        return l;
    }
    let lv = crate::game::mobs::spawn::sky_level(tk.sh.time.load(std::sync::atomic::Ordering::Relaxed), tk.sh.ws.weather.lock().unwrap().rain);
    if crate::game::mobs::spawn::sky_now(14, lv) <= l as i32 {
        return l;
    }
    l.max(crate::game::mobs::spawn::sky_now((spread(tk, p) as i32 + 3).min(14), lv) as u8)
}

/// 横にも広がる空の光（0〜15。時刻・天気は引かない）。真上が開いていれば 15、ふさがっていれば 14 マス先までたどる。
/// 日照センサーの分（12/22 BDS 1.26.70.3: 上に石を 1 つ置いたセンサーの昼は 14。屋内では 0。前の KDS は屋内でも 15 だった）
pub fn sky_spread(shared: &crate::game::session::Shared, w: &crate::world::source::KwfWorld, p: [i32; 3]) -> u8 {
    use std::collections::HashMap;
    let k = super::kind::kinds(shared);
    let (ylo, yhi) = crate::world::terrain_gen::y_cur();
    let lo = (p[1] - 14).max(ylo);
    // 列ごとの、下から順のブロックの光の減り（lo〜てっぺん）と、上からの光
    struct Col {
        dim: Vec<u8>,
        sky: Vec<u8>,
    }
    let top = (p[1] + SKY_SCAN).min(yhi - 1);
    let load = |x: i32, z: i32| -> Col {
        let v = w.read_box([x, lo, z], [x, top, z], &shared.blocks, shared.air, shared.fallback_block);
        let dim: Vec<u8> = v.iter().map(|&r| if r == shared.air { 0 } else { k.get(r).diffuse.min(15) }).collect();
        let mut sky = vec![0u8; dim.len()];
        let mut l = 15u8;
        for i in (0..dim.len()).rev() {
            l = l.saturating_sub(dim[i]);
            sky[i] = l;
        }
        Col { dim, sky }
    };
    let mut cols: HashMap<(i32, i32), Col> = HashMap::new();
    let up = (p[1] + 1 - lo) as usize;
    let c = cols.entry((p[0], p[2])).or_insert_with(|| load(p[0], p[2]));
    // センサー自身の形は光を止めない: 真上の光をそのまま受ける
    let mut best = c.sky.get(up).copied().unwrap_or(15);
    if best >= 14 {
        return best;
    }
    // 近い順にたどる（減りは 1 マス 1、葉・水などはその分）
    let mut seen: HashMap<[i32; 3], u8> = HashMap::from([(p, 0)]);
    let mut rings: Vec<Vec<[i32; 3]>> = vec![vec![]; 16];
    rings[0].push(p);
    for cost in 0..15u8 {
        if 15 - cost <= best {
            break;
        }
        let mut i = 0;
        while i < rings[cost as usize].len() {
            let q = rings[cost as usize][i];
            i += 1;
            if seen.get(&q).is_some_and(|&c| c < cost) {
                continue;
            }
            for f in super::FACES {
                let n = super::add(q, f);
                if n[1] < lo || n[1] > top {
                    continue;
                }
                let c = cols.entry((n[0], n[2])).or_insert_with(|| load(n[0], n[2]));
                let y = (n[1] - lo) as usize;
                let (d, s) = (c.dim[y], c.sky[y]);
                if d >= 15 {
                    continue;
                }
                // q へ入ってくる光 = n の光 − 1（q 自身の減りは cost に入れてある）
                best = best.max(s.saturating_sub(cost + 1));
                let nc = cost + d.max(1);
                if nc < 15 && seen.get(&n).is_none_or(|&o| nc < o) {
                    seen.insert(n, nc);
                    rings[nc as usize].push(n);
                }
            }
        }
    }
    best
}
