//! バニラのレッドストーン（統合版 BDS 1.26.66 に合わせる）。計算は engine.rs、部品の表は kind.rs、ピストンは engine/piston.rs。
//!
//! ここはサーバーとのつなぎ:
//! - 変化を知る: world/watch.rs の rs_* が、ワールドへの書き込み（前と後のブロック）を全部ためる。
//!   ここで「レッドストーンの部品が入っているチャンク」（サブチャンクの palette だけ見る・一度だけ）の変化と、
//!   部品そのものの変化だけをエンジンへ渡す。部品の無いチャンクの fill などは読み捨てる。
//! - 書く: 1 tick の書き込みをまとめて set_blocks（サブチャンクごとに 1 回詰め直す）、そのチャンクを持つ人へ UpdateBlock。
//! - 動かすのは、プレイヤーから tick-distance（server.properties、既定 4 チャンク）以内のチャンクだけ。
//! - 1 tick の仕事の上限（engine::MAX_WORK）を超えたら次へ回し、位置つきでログに出す（同じ所は 1 分に 1 回）。
//! - 続きの予約（リピーター・ランプ・コンパレーターの強さ・火のついた TNT・日照センサー）は <ワールド>/redstone.txt
//!   （ネザーは redstone_nether.txt、エンドは redstone_the_end.txt）に保存する。
//! - コマンドブロックへは command_block::redstone_signal で知らせる（SIMPLE_POWER は false にする。次元ごと）。
//! - 次元ごと: エンジン・読んだ写し・変化の見張り（watch.rs）は次元ごとに持つ。部品の表は共通。
//!   ネザー・エンドは、その次元に人がいなくて変化も届いていない tick は何もしない（重さ 0）。

pub mod engine;
pub mod kind;
mod repeater;

#[cfg(test)]
mod tests;

use super::blocks::place::Ctx as BCtx;
use super::blocks::state;
use super::entities::Entities;
use super::items::Rng;
use super::players::Outbox;
use super::session::{Session, Shared, State};
use crate::nethernet::server::ConnId;
use crate::proto::io::Reader;
use crate::proto::nbt::{read_compound, to_bytes, Compound, Enc, Value};
use crate::proto::packets as pk;
use crate::world::watch;
use engine::{Engine, Fx, World};
use kind::{Table, K, P};
use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};

/// 部品の表（全部の次元で共通）
struct Tab {
    t: Table,
    /// レッドストーンの部品の状態（チャンクに入っているか見る）
    relevant: HashSet<u32>,
}

static TAB: std::sync::OnceLock<Tab> = std::sync::OnceLock::new();

fn tab(shared: &Shared) -> &'static Tab {
    TAB.get_or_init(|| {
        let t = Table::build(&shared.blocks, &shared.tables, shared.air);
        let relevant: HashSet<u32> = t.relevant_rids().collect();
        watch::rs_enable();
        if let Some(r) = super::blocks::state::of(&shared.blocks, "minecraft:moving_block", &[]) {
            watch::set_moving_rid(r);
        }
        super::command_block::SIMPLE_POWER.store(false, std::sync::atomic::Ordering::Relaxed);
        eprintln!("レッドストーン: 部品の状態 {} 個", relevant.len());
        Tab { t, relevant }
    })
}

/// 信号を通す、1 マス丸ごとの不透明なブロックか（コウモリがぶら下がれるか: mobs/critters.rs）
pub(crate) fn conductor(shared: &Shared, rid: u32) -> bool {
    tab(shared).t.conductor(rid)
}

/// 次元ごとの状態
struct Glue {
    e: Engine,
    /// チャンク → 部品が入っているか
    chunks: HashMap<(i32, i32), bool>,
    /// 上限を超えたログ（位置 → 次に出してよい tick）
    logged: HashMap<P, u64>,
    loaded_file: bool,
    /// 保存の前に動きを終わらせたとき、ピストンが壊した物（ブロック・中身）。起きたあとに 1 回だけ落とす（drops_due）
    drops: Vec<Pushed>,
    /// 計測（200 tick の合計と最大、µs）
    time_sum: u64,
    time_max: u64,
    time_apply: u64,
    last: u64,
    /// 見た目を遅らせて送る線（送る tick, 位置）
    late_send: Vec<(u64, P)>,
    /// save hold で動きを終わらせた物のうち、次の tick に送るブロックエンティティ（ブロックは late_send）
    late_be: Vec<(P, Compound)>,
    /// 読んだブロックの写し（tick をまたぐ）
    cache: kind::Map<P, u32>,
}

static RS: LazyLock<[Mutex<Glue>; super::dim::SLOTS]> = LazyLock::new(|| {
    std::array::from_fn(|_| Mutex::new(Glue { e: Engine::new(), chunks: HashMap::new(), logged: HashMap::new(), loaded_file: false, drops: vec![], time_sum: 0, time_max: 0, time_apply: 0, last: 0, late_send: vec![], late_be: vec![], cache: Default::default() }))
});

/// 受ける部品（大きなドリップリーフ）が、いま信号を受けているか（ticking/dripleaf.rs から）。回路の tick の最中なら受けていないとみなす
pub fn consumer_powered(dim: i32, p: P) -> bool {
    RS[super::dim::idx(dim)].try_lock().map(|g| g.e.is_powered(p)).unwrap_or(false)
}

/// 飛び道具が当たった的ブロック（次元, 位置, 強さ, tick 数）。次の回路の tick で engine へ渡す
static TARGET_HITS: Mutex<Vec<(i32, P, u8, u64)>> = Mutex::new(Vec::new());

/// 人が壊した・爆発で消えた糸（次元, 位置, ハサミか）。次の回路の tick で engine へ渡す（engine/tripwire.rs）
static TRIP_CUTS: Mutex<Vec<(i32, P, bool)>> = Mutex::new(Vec::new());

/// 糸なら書いておく（players.rs の壊した所・mobs の explode から）
pub fn trip_cut(shared: &Shared, dim: i32, p: P, old: u32, shears: bool) {
    if state::name(&shared.blocks, old) == "minecraft:trip_wire" {
        if let Ok(mut v) = TRIP_CUTS.lock() {
            v.push((dim, p, shears));
        }
    }
}

/// 動かない物がかかっている糸の覚え（次元ごと: 番号 → (位置, 糸)）
static TRIP_SEEN: Mutex<Vec<(i32, kind::Map<u64, ([f32; 3], Vec<P>)>)>> = Mutex::new(Vec::new());

/// 体の箱（底の真ん中 at・幅・高さ）がかかっている糸
fn trip_cells(t: &Table, w: &mut Wd, at: [f32; 3], wide: f32, tall: f32) -> Vec<P> {
    let r = (wide / 2.0 - 1e-4).max(0.0);
    let mut v = vec![];
    for y in at[1].floor() as i32..=(at[1] + tall).floor() as i32 {
        if at[1] >= y as f32 + engine::WIRE_TOP || at[1] + tall <= y as f32 {
            continue;
        }
        for x in (at[0] - r).floor() as i32..=(at[0] + r).floor() as i32 {
            for z in (at[2] - r).floor() as i32..=(at[2] + r).floor() as i32 {
                if matches!(t.trip(w.get([x, y, z])), Some(kind::Trip::Wire { .. })) {
                    v.push([x, y, z]);
                }
            }
        }
    }
    v
}

/// 糸を踏んでいる物を集めて、回路へ渡す。人は毎 tick、ほかは 2 tick に 1 回見る（動いていない物は覚えを使う）
fn trips(g: &mut Glue, t: &Table, w: &mut Wd, sessions: &HashMap<ConnId, Session>, ents: &Entities, shared: &Shared, d: i32, now: u64) {
    let cuts: Vec<(P, bool)> = TRIP_CUTS.lock().map(|mut v| {
        let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut *v).into_iter().partition(|x| x.0 == d);
        *v = rest;
        mine.into_iter().map(|x| (x.1, x.2)).collect()
    }).unwrap_or_default();
    for (p, shears) in cuts {
        g.e.trip_cut(t, w, p, shears, now);
    }
    let Ok(mut all) = TRIP_SEEN.lock() else { return };
    let i = all.iter().position(|x| x.0 == d).unwrap_or_else(|| {
        all.push((d, Default::default()));
        all.len() - 1
    });
    let seen = &mut all[i].1;
    if std::mem::take(&mut g.e.trip_dirty) {
        seen.clear();
    }
    if now % 2 == 0 {
        let mut next: kind::Map<u64, ([f32; 3], Vec<P>)> = Default::default();
        let mut look = |w: &mut Wd, id: u64, at: [f32; 3], wide: f32, tall: f32| {
            let v = match seen.remove(&id) {
                Some((was, v)) if was == at => v,
                _ => trip_cells(t, w, at, wide, tall),
            };
            next.insert(id, (at, v));
        };
        for m in ents.mobs.list.values() {
            if m.dim == d && m.hang.is_none() && !matches!(m.def().id.as_str(), "minecraft:xp_orb" | "minecraft:lightning_bolt") {
                let (wide, tall) = m.size();
                look(w, m.rid, [m.pos[0], m.pos[1] - m.base_off(), m.pos[2]], wide, tall);
            }
        }
        for it in ents.items.values().filter(|i| i.dim == d) {
            look(w, it.rid, [it.pos[0], it.pos[1] - super::entities::ITEM_HALF, it.pos[2]], 0.25, 0.25);
        }
        *seen = next;
    }
    // 速い物・すぐ消える物は毎 tick 見る。投げた物は当たった tick に消えるので、次に進む分も見る（途中にブロックがあればそこまで）
    let mut quick: Vec<(u64, Vec<P>)> = vec![];
    for (id, at, vel, wide) in ents.mobs.wire_steppers(d) {
        let far = vel.iter().fold(0.0f32, |a, v| a.max(v.abs()));
        let n = (far / 0.2).ceil().clamp(0.0, 40.0) as i32;
        let mut v: Vec<P> = vec![];
        for i in 0..=n {
            let k = if n == 0 { 0.0 } else { i as f32 / n as f32 };
            let q = [at[0] + vel[0] * k, at[1] + vel[1] * k, at[2] + vel[2] * k];
            let r = w.get(q.map(|x| x.floor() as i32));
            if i > 0 && r != t.air && t.trip(r).is_none() {
                break;
            }
            for c in trip_cells(t, w, q, wide, wide) {
                if !v.contains(&c) {
                    v.push(c);
                }
            }
        }
        if !v.is_empty() {
            quick.push((id, v));
        }
    }
    let mut cells: kind::Set<P> = seen.values().flat_map(|x| x.1.iter().copied()).collect();
    let walks = |s: &&Session| s.state == State::InGame && s.dim == d && !s.dead && s.game_mode != 6;
    let foot = |s: &Session| [s.position[0], s.position[1] - 1.62, s.position[2]];
    for s in sessions.values().filter(walks) {
        cells.extend(trip_cells(t, w, foot(s), 0.6, 1.8));
    }
    cells.extend(quick.iter().flat_map(|x| x.1.iter().copied()));
    cells.retain(|&p| w.active(p));
    let begun = g.e.trips_tick(t, w, cells, now);
    if begun.is_empty() || !crate::script::host::world1::wants_trip() {
        return;
    }
    for p in begun {
        let mut src: Vec<serde_json::Value> = sessions.values().filter(walks).filter(|s| trip_cells(t, w, foot(s), 0.6, 1.8).contains(&p)).map(crate::script::events::pdesc).collect();
        for id in all[i].1.iter().filter(|x| x.1 .1.contains(&p)).map(|x| x.0).chain(quick.iter().filter(|x| x.1.contains(&p)).map(|x| &x.0)) {
            src.push(ents.mobs.list.get(id).map(crate::script::events::mdesc).unwrap_or_else(|| crate::script::events::target_desc(sessions, ents, *id)));
        }
        crate::script::host::world1::trip_wire(shared, d, p, w.get(p), src);
    }
}

/// 飛び道具が的ブロックに当たった（mobs/arrows.rs・thrown.rs から）。hit = 当たった所（ブロックの面の上の位置）
pub fn target_hit(dim: i32, p: P, hit: [f32; 3], arrow: bool) {
    let power = target_power(p, hit);
    // 矢は 20 tick・雪玉など投げた物は 8 tick（Java 26.4 の TargetBlock。BDS 1.26.70.3 で矢は 0.8〜1.6 秒・雪玉は 0.8 秒未満を確かめた。トライデントは未確認: conduct.py target）
    let ticks = if arrow { 20 } else { 8 };
    if let Ok(mut v) = TARGET_HITS.lock() {
        if v.len() < 1000 {
            v.push((dim, p, power, ticks));
        }
    }
}

/// 的の強さ: 当たった面の中心からの離れ（面の 2 軸の大きい方）d で決まる。BDS 1.26.70.3 で、上の面へ矢を落として測った表
/// （中心 15・0.05 ごとに 1 下がり 0.35 で 8・0.4 で 6・0.45 で 5・0.49 で 4。Java の ⌈15 × (0.5 − d) / 0.5⌉ とは違う。tools/use-cmp/conduct.py target）。
/// 当たった面は、中心からいちばん離れている軸（面の上の点なのでその軸は ±0.5）
pub fn target_power(p: P, hit: [f32; 3]) -> u8 {
    const T: [(f32, u8); 11] = [(0.0, 15), (0.05, 14), (0.1, 13), (0.15, 12), (0.2, 11), (0.25, 10), (0.3, 9), (0.35, 8), (0.4, 6), (0.45, 5), (0.49, 4)];
    let l = [(hit[0] - p[0] as f32 - 0.5).abs(), (hit[1] - p[1] as f32 - 0.5).abs(), (hit[2] - p[2] as f32 - 0.5).abs()];
    let d = if l[1] >= l[0] && l[1] >= l[2] {
        l[0].max(l[2])
    } else if l[0] >= l[2] {
        l[1].max(l[2])
    } else {
        l[0].max(l[1])
    };
    T.iter().rev().find(|(x, _)| d + 0.001 >= *x).map_or(15, |x| x.1)
}

/// ピストンが壊した物（位置・ブロック・中身）
type Pushed = (P, u32, Option<Compound>);

/// 壊した物のファイル。落とす前に消すので、redstone.txt とは分ける（あちらは起きたあとも次の保存まで残る）
fn drops_path(root: &std::path::Path, d: i32) -> std::path::PathBuf {
    root.join(save_name(d).replace("redstone", "redstone_drops"))
}

fn drops_text(l: &[Pushed]) -> String {
    let mut s = String::new();
    for (p, r, be) in l {
        s += &format!("{} {} {} {r}", p[0], p[1], p[2]);
        if let Some(be) = be {
            s.push(' ');
            for x in to_bytes(Enc::LittleEndian, be) {
                s += &format!("{x:02x}");
            }
        }
        s.push('\n');
    }
    s
}

fn drops_parse(s: &str) -> Vec<Pushed> {
    let one = |l: &str| -> Option<Pushed> {
        let f: Vec<&str> = l.split_whitespace().collect();
        let be = match f.get(4) {
            Some(h) => {
                let b: Option<Vec<u8>> = (0..h.len() / 2).map(|i| u8::from_str_radix(h.get(2 * i..2 * i + 2)?, 16).ok()).collect();
                Some(read_compound(&mut Reader::new(&b?), Enc::LittleEndian).ok()?)
            }
            None => None,
        };
        Some(([f.first()?.parse().ok()?, f.get(1)?.parse().ok()?, f.get(2)?.parse().ok()?], f.get(3)?.parse().ok()?, be))
    };
    s.lines().filter_map(one).collect()
}

/// 残りをファイルへ書く。無ければ消す。できなければ false
fn drops_store(path: &std::path::Path, l: &[Pushed]) -> bool {
    if l.is_empty() {
        return match std::fs::remove_file(path) {
            Err(e) => e.kind() == std::io::ErrorKind::NotFound,
            Ok(()) => true,
        };
    }
    crate::config::write_atomic(path, drops_text(l).as_bytes()).is_ok()
}

/// いま落としてよい物を取り出す（live = 近くに人がいる）。先にファイルから消し、消せなければ落とさない:
/// 落としたあとに異常終了しても、次に起きたときに落とすのは 1 回だけになる
fn drops_due(l: &mut Vec<Pushed>, path: &std::path::Path, live: impl FnMut(&Pushed) -> bool) -> Vec<Pushed> {
    let (due, rest): (Vec<_>, Vec<_>) = std::mem::take(l).into_iter().partition(live);
    if due.is_empty() || drops_store(path, &rest) {
        *l = rest;
        return due;
    }
    eprintln!("レッドストーン: {} を書き直せないので、壊した物 {} 個を落とすのを待つ", path.display(), due.len());
    *l = due;
    l.extend(rest);
    vec![]
}

/// 続きの予約のファイル名（次元ごと）
fn save_name(d: i32) -> String {
    match super::dim::idx(d) {
        1 => "redstone_nether.txt".into(),
        2 => "redstone_the_end.txt".into(),
        0 => "redstone.txt".into(),
        // 独自の次元は番号つき
        _ => format!("redstone_{d}.txt"),
    }
}

/// 1 tick のワールドの窓口（読んだ物の写し・書いた物をためる）
struct Wd<'a> {
    c: &'a BCtx<'a>,
    cache: kind::Map<P, u32>,
    writes: Vec<(P, u32)>,
    /// 見た目を 2 tick 遅らせる位置
    late: kind::Set<P>,
    /// この tick にすぐ見せる値（遅らせる前に書いた値）
    shown: kind::Map<P, u32>,
    /// 書くブロックエンティティ（tick の終わりに write_bes でまとめて書く。1 つずつ書くと、そのたびにチャンクの記録を並べ直す）
    bes: kind::Map<P, Option<Compound>>,
    fx: Vec<Fx>,
    active: &'a kind::Set<(i32, i32)>,
}

impl World for Wd<'_> {
    fn get(&mut self, p: P) -> u32 {
        if let Some(&r) = self.cache.get(&p) {
            return r;
        }
        let r = self.c.get(p);
        self.cache.insert(p, r);
        r
    }
    fn set(&mut self, p: P, rid: u32) {
        if !crate::world::terrain_gen::y_in(p[1]) {
            return;
        }
        self.cache.insert(p, rid);
        self.writes.push((p, rid));
        self.late.remove(&p);
        self.shown.insert(p, rid);
    }
    fn sky(&mut self, p: P) -> u8 {
        // 広がりを調べるのは少し重いので、センサー 1 つにつき 5 秒は覚えておく
        thread_local! {
            static MEMO: std::cell::RefCell<std::collections::HashMap<(i32, P), (std::time::Instant, u8)>> = Default::default();
        }
        let key = (self.c.w.dim, p);
        MEMO.with(|m| {
            let mut m = m.borrow_mut();
            if let Some((at, v)) = m.get(&key) {
                if at.elapsed().as_millis() < 5000 {
                    return *v;
                }
            }
            if m.len() > 4096 {
                m.clear();
            }
            let v = super::ticking::light::sky_spread(self.c.shared, self.c.w, p);
            m.insert(key, (std::time::Instant::now(), v));
            v
        })
    }
    fn set_late(&mut self, p: P, rid: u32) {
        if !crate::world::terrain_gen::y_in(p[1]) {
            return;
        }
        self.cache.insert(p, rid);
        self.writes.push((p, rid));
        self.late.insert(p);
    }
    fn be(&mut self, p: P) -> Option<Compound> {
        if let Some(b) = self.bes.get(&p) {
            return b.clone();
        }
        let s = self.c.shared;
        self.c.w.block_entity(p, &s.blocks, s.fallback_block)
    }
    fn set_be(&mut self, p: P, be: Option<Compound>) {
        self.bes.insert(p, be);
    }
    fn active(&mut self, p: P) -> bool {
        self.active.contains(&(p[0] >> 4, p[2] >> 4))
    }
    fn fx(&mut self, fx: Fx) {
        self.fx.push(fx);
    }
    fn blocks(&self) -> &crate::data::Blocks {
        &self.c.shared.blocks
    }
    fn max_stack(&self, name: &str) -> u8 {
        self.c.shared.tables.by_name(name).map(|i| i.max_count).unwrap_or(64)
    }
    fn tnt_ignites(&self) -> bool {
        super::mobs::tnt::ignites(self.c.shared)
    }
}

impl Glue {
    /// そのチャンクに部品が入っているか（一度だけ palette を見る）
    fn chunk_has(&mut self, c: &BCtx, relevant: &HashSet<u32>, cx: i32, cz: i32) -> bool {
        if let Some(&b) = self.chunks.get(&(cx, cz)) {
            return b;
        }
        let s = c.shared;
        let b = c.w.chunk_has_any(cx, cz, relevant, &s.blocks, s.fallback_block);
        if self.chunks.len() > 100_000 {
            self.chunks.clear();
        }
        self.chunks.insert((cx, cz), b);
        b
    }

    /// 外からの変化がレッドストーンに関わるか: 部品そのもの（中身の変化も）か、2 マス以内に部品の入ったチャンクがある
    fn near(&mut self, c: &BCtx, relevant: &HashSet<u32>, p: P, old: u32, new: u32) -> bool {
        if old == u32::MAX {
            return true;
        }
        if relevant.contains(&new) || relevant.contains(&old) {
            self.chunks.insert((p[0] >> 4, p[2] >> 4), true);
            return true;
        }
        let (x0, x1, z0, z1) = ((p[0] - 2) >> 4, (p[0] + 2) >> 4, (p[2] - 2) >> 4, (p[2] + 2) >> 4);
        (x0..=x1).any(|cx| (z0..=z1).any(|cz| self.chunk_has(c, relevant, cx, cz)))
    }
}

/// 今の次元（dim::current）で、近くにプレイヤーがいるチャンク（tick-distance 以内）と /tickingarea（その次元）のチャンク
pub(crate) fn active_chunks(sessions: &HashMap<ConnId, Session>, shared: &Shared) -> kind::Set<(i32, i32)> {
    let r: i32 = shared.config.props.get("tick-distance").and_then(|v| v.parse().ok()).unwrap_or(4).clamp(2, 12);
    let d = super::dim::current();
    // 12/12: 毎 tick 作り直していた（散らばった 200 人で 1 万チャンク・本体の約 3%）。人がチャンクをまたいだ分だけ足し引きする
    thread_local! {
        static NEAR: std::cell::RefCell<Vec<crate::game::regions::NearIndex>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    let slot = super::dim::idx(d);
    let mut set = NEAR.with(|n| {
        let mut n = n.borrow_mut();
        while n.len() <= slot {
            n.push(Default::default());
        }
        n[slot].update(sessions, d, r, 1);
        n[slot].set().clone()
    });
    set.extend(shared.ws.ticking_in(d).iter().copied());
    set
}

/// 進めた信号の tick の数（mobs/arrows.rs が、実体の tick と信号の tick のずれを見る）
static STEPS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

pub fn steps() -> u32 {
    STEPS.load(std::sync::atomic::Ordering::Relaxed)
}

/// 毎 tick（main から）。次元ごと（ネザー・エンドは人がいるか変化が届いたときだけ）
pub fn tick(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, ents: &mut Entities, rng: &mut Rng, now: u64) {
    STEPS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tb = tab(shared);
    // 回路の中の時刻は 1000 から数える。起きてすぐの tick は 0 に近く、続きの予約の「何 tick 前に変わった」（起きる前の時刻）が書けない
    let now = now + 1000;
    for d in crate::game::dim::all() {
        let _dim = super::dim::enter(d);
        tick_dim(sessions, shared, out, ents, rng, now, tb, d);
    }
}

#[allow(clippy::too_many_arguments)]
/// KARO_RS_DEBUG・KARO_RS_STATS は起動時に 1 度だけ読む（毎 tick・次元ごとに環境変数を引いていた）
fn rs_debug() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var_os("KARO_RS_DEBUG").is_some())
}

fn rs_stats() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var_os("KARO_RS_STATS").is_some())
}

fn tick_dim(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, ents: &mut Entities, rng: &mut Rng, now: u64, tb: &'static Tab, d: i32) {
    let Some(c) = BCtx::new(shared) else { return };
    let started = std::time::Instant::now();
    let mut guard = RS[super::dim::idx(d)].lock().unwrap();
    let g = &mut *guard;
    if now <= g.last {
        return;
    }
    g.last = now;
    if !g.loaded_file {
        g.loaded_file = true;
        if let Some(root) = shared.players_dir.parent() {
            if let Ok(s) = std::fs::read_to_string(root.join(save_name(d))) {
                g.e.load_text(&s, now);
                eprintln!("レッドストーン: 続きの予約を読んだ（{}）", super::dim::name(d));
            }
            if let Ok(s) = std::fs::read_to_string(drops_path(root, d)) {
                g.drops = drops_parse(&s);
            }
        }
    }
    let mut changes = watch::rs_take(d);
    // ネザー・エンド: 人がいなくて変化も無ければ何もしない（予約はその次元に人が来てから進む）
    if d != 0 && changes.is_empty() && shared.ws.ticking_in(d).is_empty() && !sessions.values().any(|s| s.state == State::InGame && s.dim == d) {
        return;
    }
    let active = active_chunks(sessions, shared);
    let t = &tb.t;
    let debug = rs_debug();
    // 読んだブロックの写しは tick をまたいで使う（ワールドのブロックの変化は全部 watch から届くので、届いた所だけ消す）
    let mut cache = std::mem::take(&mut g.cache);
    if changes.len() >= watch::RS_MAX_CHANGES {
        g.e.forget_calm();
        cache.clear();
    } else if cache.len() > 200_000 {
        cache.clear();
    }
    for (p, old, ..) in &changes {
        if *old != u32::MAX {
            cache.remove(p);
        }
    }
    {
        let mut w = Wd { c: &c, cache, writes: vec![], late: Default::default(), shown: Default::default(), bes: Default::default(), fx: vec![], active: &active };
        // 1) 外からの変化
        for (p, old, new, _) in &mut changes {
            if *old != u32::MAX {
                *new = g.e.replaced(t, &mut w, *p, *old, *new);
            }
        }
        for (p, old, new, script) in changes {
            crate::script::host::blockcomp::state_changed(d, p, old, new);
            let near_rs = g.near(&c, &tb.relevant, p, old, new);
            if near_rs {
                let (o, n) = if old == u32::MAX { (0, 0) } else { (old, new) };
                if debug {
                    eprintln!("レッドストーン: tick {now} 外 {:?} {} {}", p, state::name(&shared.blocks, n), dbg_states(shared, n));
                }
                if script {
                    g.e.changed_by_script(t, &mut w, p, o, n, now);
                } else {
                    g.e.changed(t, &mut w, p, o, n, now);
                }
            }
        }
        // 飛び道具が当たった的ブロック
        let hits: Vec<(P, u8, u64)> = TARGET_HITS.lock().map(|mut v| {
            let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut *v).into_iter().partition(|x| x.0 == d);
            *v = rest;
            mine.into_iter().map(|x| (x.1, x.2, x.3)).collect()
        }).unwrap_or_default();
        for (p, power, ticks) in hits {
            g.e.target_hit(t, &mut w, p, power, ticks, now);
        }
        // 日照センサー・動いている途中のまま残った物（MovingBlock）の入ったチャンクを読んだ
        for (cx, cz) in watch::rs_take_loaded(d) {
            for be in c.w.block_entities_in(cx, cz, &shared.blocks, shared.fallback_block) {
                let (Some(id), Some(x), Some(y), Some(z)) = (be.str("id"), be.int("x"), be.int("y"), be.int("z")) else { continue };
                let p = [x as i32, y as i32, z as i32];
                match id {
                    "DaylightDetector" => {
                        g.e.daylight.insert(p);
                    }
                    "PistonArm" => g.e.settle_left(t, &mut w, p, &be),
                    // MovingBlock と、moving_block の所にある入れ物（中身の記録だけ着いたあとの形で残った物）
                    _ if matches!(t.kind(w.get(p)), K::Moving) && g.e.restore_left(t, &mut w, p) => {
                        eprintln!("レッドストーン: 動いている途中のまま残っていた物を戻した {p:?}（{}） {}", super::dim::name(d), state::name(&shared.blocks, w.get(p)));
                    }
                    _ => {}
                }
            }
        }
        // 2) 感圧板（2 tick に 1 回、人・モブ・落ちている物の足もと）
        if now % 2 == 0 {
            let mut cells: kind::Map<P, (u32, u32)> = Default::default();
            // cart = トロッコ（ディテクターレールはトロッコだけを数える）
            let mut look = |w: &mut Wd, pos: [f32; 3], mob: bool, cart: bool| {
                let b = [pos[0].floor() as i32, (pos[1] + 0.01).floor() as i32, pos[2].floor() as i32];
                if !w.active(b) {
                    return;
                }
                let k = t.kind(w.get(b));
                if matches!(k, K::PressurePlate { kind: kind::Plate::Detector, .. }) && !cart {
                    return;
                }
                if matches!(k, K::PressurePlate { .. }) {
                    let e = cells.entry(b).or_insert((0, 0));
                    if mob {
                        e.0 += 1;
                    } else {
                        e.1 += 1;
                    }
                }
            };
            // この次元の人・モブ・落ちている物だけ
            for s in sessions.values() {
                if s.state == State::InGame && s.dim == d && !s.dead && s.game_mode != 6 {
                    look(&mut w, [s.position[0], s.position[1] - 1.62, s.position[2]], true, false);
                }
            }
            for m in ents.mobs.list.values() {
                if m.dim == d {
                    look(&mut w, m.pos, true, m.def().vehicle == Some(crate::game::mobs::defs::VehicleKind::Minecart));
                }
            }
            for it in ents.items.values() {
                if it.dim == d {
                    look(&mut w, it.pos, false, false);
                }
            }
            // スクリプトの pressurePlatePush（購読しているときだけ。強さが上がった板）
            let ev = crate::script::events::wants(crate::script::events::k::PLATE);
            let olds: Vec<(P, u8)> = if ev {
                cells.keys().map(|&p| (p, if let K::PressurePlate { power, .. } = t.kind(w.get(p)) { power } else { 0 })).collect()
            } else {
                vec![]
            };
            g.e.plates_tick(t, &mut w, &cells);
            for (p, old) in olds {
                let r = w.get(p);
                let K::PressurePlate { power, .. } = t.kind(r) else { continue };
                if power <= old {
                    continue;
                }
                let at = |pos: [f32; 3]| [pos[0].floor() as i32, (pos[1] + 0.01).floor() as i32, pos[2].floor() as i32] == p;
                let src = sessions
                    .values()
                    .find(|s| s.state == State::InGame && s.dim == d && !s.dead && at([s.position[0], s.position[1] - 1.62, s.position[2]]))
                    .map(crate::script::events::pdesc)
                    .or_else(|| ents.mobs.list.values().find(|m| m.dim == d && at(m.pos)).map(crate::script::events::mdesc))
                    .or_else(|| ents.items.iter().find(|(_, i)| i.dim == d && at(i.pos)).map(|(&r, _)| crate::script::events::target_desc(sessions, ents, r)))
                    .unwrap_or(serde_json::Value::Null);
                crate::script::events::plate_pushed(src, shared, d, p, r, old, power);
            }
        }
        trips(g, t, &mut w, sessions, ents, shared, d, now);
        // 3) 予約と回路（この tick に動き出すピストンの入れ物は、先に画面を閉じて中身を書かせる）
        let due = g.e.detach_due();
        if !due.is_empty() {
            super::blocks::piston_detach(sessions, shared, &due, out);
        }
        g.e.watched = crate::script::host::blockcomp::RS_WATCH.lock().is_ok_and(|v| v.iter().any(|x| x.0 == d));
        g.e.tick(t, &mut w, now);
        // 保存の前にピストンが壊した物を落とす。同じブロックがまだそこにあれば（ワールドを書く前に異常終了した）、壊れていないので落とさない
        if !g.drops.is_empty() {
            if let Some(root) = shared.players_dir.parent() {
                for (p, r, be) in drops_due(&mut g.drops, &drops_path(root, d), |x| w.active(x.0)) {
                    if w.get(p) != r {
                        w.fx(Fx::Drop(p, r, be));
                    }
                }
            }
        }
        // ScriptAPI の onRedstoneUpdate: 見てほしい位置の強さを量る（購読が無ければ空）
        {
            let watch: Vec<P> = crate::script::host::blockcomp::RS_WATCH.lock().map(|v| v.iter().filter(|x| x.0 == d).map(|x| x.1).collect()).unwrap_or_default();
            if !watch.is_empty() {
                let got: Vec<((i32, P), u8)> = watch.into_iter().map(|p| ((d, p), g.e.input_power(t, &mut w, p))).collect();
                if let Ok(mut r) = crate::script::host::blockcomp::RS_POWER.lock() {
                    r.extend(got);
                }
            }
        }
        // 4) 日照センサー（1 秒ごと）。ネザー・エンドには空の光が無いので、夜中（18000）として扱う
        if now % 20 == 0 && !g.e.daylight.is_empty() {
            let time = if d == 0 { shared.time.load(std::sync::atomic::Ordering::Relaxed) } else { 18000 };
            let storm = shared.ws.weather.lock().map(|x| (d == 0 && x.rain, d == 0 && x.thunder)).unwrap_or((false, false));
            g.e.daylight_tick(t, &mut w, time, storm);
        }
        // 遅らせた見た目を送る
        if !g.late_send.is_empty() {
            let due: Vec<P> = g.late_send.iter().filter(|(at, _)| *at <= now).map(|(_, p)| *p).collect();
            g.late_send.retain(|(at, _)| *at > now);
            for p in due {
                send_block(sessions, out, p, c.get(p));
            }
        }
        for (p, be) in std::mem::take(&mut g.late_be) {
            out.broadcast(sessions, &super::blocks::block_actor_data(p, &be), None);
        }
        let Wd { writes, fx, late, shown, bes, cache, .. } = w;
        g.cache = cache;
        write_bes(&c, bes);
        // 同じ tick に先に書いた値（BDS は先にこれを送り、キャパシタで戻った値を次の eval で送る）
        for p in &late {
            if let Some(&r) = shown.get(p) {
                send_block(sessions, out, *p, r);
                if debug {
                    eprintln!("レッドストーン: tick {now} 書く {:?} {} {}", p, state::name(&shared.blocks, r), dbg_states(shared, r));
                }
            }
        }
        for (p, _) in &writes {
            if late.contains(p) {
                g.late_send.push((now + 2, *p));
            }
        }
        let ta = std::time::Instant::now();
        apply(&c, sessions, shared, out, ents, rng, writes, fx, now, &late);
        g.time_apply += ta.elapsed().as_micros() as u64;
    }
    // 計測（KARO_RS_STATS があるとき、200 tick ごとに平均と最大）
    let us = started.elapsed().as_micros() as u64;
    g.time_sum += us;
    g.time_max = g.time_max.max(us);
    if now % 200 == 0 {
        if rs_stats() {
            let s = &g.e.stats;
            let dn = if d == 0 { String::new() } else { format!("（{}）", super::dim::name(d)) };
            eprintln!("レッドストーン{dn}: 200 tick 平均 {} µs（うち書き込みと送信 {} µs）最大 {} µs（計算 {} 回・線 {}・キャパシタ {}・受け {}・書き込み {}・読み {}・人が離れて止めたチャンク {} の予約 {}）", g.time_sum / 200, g.time_apply / 200, g.time_max, s.evals, s.wires, s.caps, s.cons, s.writes, s.reads, g.e.still_chunks(), g.e.still_len());
            g.e.stats = Default::default();
        }
        g.time_sum = 0;
        g.time_max = 0;
        g.time_apply = 0;
    }
    // 5) 上限を超えたログ（同じ所は 1 分に 1 回）
    for (p, n) in std::mem::take(&mut g.e.overflow) {
        let key = [p[0] >> 4, 0, p[2] >> 4];
        if g.logged.get(&key).is_none_or(|&at| at <= now) {
            g.logged.insert(key, now + 1200);
            eprintln!("レッドストーン: 1 tick の上限 {} を超えた。{:?} ほか {n} か所を次の tick へ回した", engine::MAX_WORK, p);
        }
    }
    if g.logged.len() > 10_000 {
        g.logged.retain(|_, &mut at| at > now);
    }
}

/// tick の間にためたブロックエンティティを書く。ブロック（writes）より先に書く（前と同じ順）
fn write_bes(c: &BCtx, bes: kind::Map<P, Option<Compound>>) {
    if !bes.is_empty() {
        watch::rs_quiet(|| c.w.set_block_entities(bes.into_iter().collect(), &c.shared.blocks, c.shared.fallback_block));
    }
}

/// そのチャンクを持っている人へ UpdateBlock
fn send_block(sessions: &HashMap<ConnId, Session>, out: &mut Outbox, p: P, r: u32) {
    let pkt = pk::update_block(p, r);
    let (cx, cz) = (p[0] >> 4, p[2] >> 4);
    for (&id, s) in sessions.iter() {
        if s.state == State::InGame && s.wants_chunk(cx, cz) {
            out.push(id, pkt.clone());
        }
    }
}

/// 書き込みをワールドへ、知らせを全員へ
#[allow(clippy::too_many_arguments)]
fn apply(c: &BCtx, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, ents: &mut Entities, rng: &mut Rng, writes: Vec<(P, u32)>, fx: Vec<Fx>, now: u64, late: &kind::Set<P>) {
    if !writes.is_empty() {
        // 同じ位置は最後の値だけ
        let mut last: HashMap<P, u32> = HashMap::with_capacity(writes.len());
        let mut order = vec![];
        for (p, r) in writes {
            if last.insert(p, r).is_none() {
                order.push(p);
            }
        }
        let list: Vec<(P, u32)> = order.iter().map(|p| (*p, last[p])).collect();
        if rs_debug() {
            for (p, r) in &list {
                let at = if late.contains(p) { now + 2 } else { now };
                eprintln!("レッドストーン: tick {at} 書く {:?} {} {}", p, state::name(&shared.blocks, *r), dbg_states(shared, *r));
            }
        }
        watch::rs_quiet(|| c.w.set_blocks(&list, &shared.blocks, shared.air, shared.fallback_block));
        for (p, r) in list {
            if !late.contains(&p) {
                send_block(sessions, out, p, r);
            }
        }
    }
    let mut door_done: std::collections::HashSet<[i32; 3]> = Default::default();
    let moved = moved_now(&fx);
    for f in fx {
        match f {
            Fx::Sound(name, p, data) => {
                let pkt = if name == "fizz" || name.starts_with("piston.") || matches!(name, "activate" | "deactivate") { sound_corner(name, p, data) } else { super::blocks::sound(name, p, data) };
                out.broadcast(sessions, &pkt, None);
                crate::script::host::world1::redstone_sound(shared, super::dim::current(), name, p, data);
            }
            Fx::Trip(name, p, data) => out.broadcast(sessions, &super::blocks::sound_at(name, [p[0] as f32 + 0.5, p[1] as f32 + 0.1, p[2] as f32 + 0.5], data), None),
            Fx::TripOff(p) => {
                if crate::script::host::world1::wants_trip() {
                    let d = super::dim::current();
                    let rid = shared.world().and_then(|w| w.block_at(p, &shared.blocks, shared.air, shared.fallback_block)).unwrap_or(0);
                    crate::script::host::world1::trip_wire(shared, d, p, rid, vec![]);
                }
            }
            Fx::Be(p, be) => out.broadcast(sessions, &super::blocks::block_actor_data(p, &be), None),
            // コマンドブロック（今の次元。12/7 からネザー・エンドも）
            Fx::Cmd(p, on) => {
                super::command_block::redstone_signal(p, on);
                super::structure_block::redstone_signal(p, on);
            }
            Fx::Note(p, inst, pitch) => {
                // BDS は BlockEvent（type = 楽器・data = 高さ。音符の粒）を先に送る
                out.broadcast(sessions, &super::blocks::block_event(p, inst, pitch), None);
                out.broadcast(sessions, &note_packet(p, inst, pitch), None);
            }
            Fx::Head(p, inst, note) => head_note(sessions, out, p, inst, note),
            Fx::Bell(p) => {
                let rid = shared.world().and_then(|w| w.block_at(p, &shared.blocks, shared.air, shared.fallback_block)).unwrap_or(0);
                super::mobs::bell::ring(sessions, shared, out, super::dim::current(), p, rid, 255);
            }
            Fx::Drop(p, r, be) => {
                let mut drops = if shared.body.gamerules.bool("dotiledrops") { shared.tables.drops_pushed(r, state::name(&shared.blocks, r), rng) } else { vec![] };
                // ドア: もう半分は落とさずに消す（BDS 1.26.70.3: 1 個だけ落ちる。12/10 までは残った半分も落とし、2 個になっていた）
                if state::name(&shared.blocks, r).ends_with("_door") {
                    if door_done.contains(&p) {
                        continue;
                    }
                    let upper = state::get_b(&shared.blocks, r, "upper_block_bit");
                    let o = [p[0], p[1] + if upper { -1 } else { 1 }, p[2]];
                    door_done.insert(o);
                    let or = c.get(o);
                    if state::name(&shared.blocks, or) == state::name(&shared.blocks, r) {
                        // 落とすのは下の半分だけなので、上を押したときも下の物を（drops_with_right_tool）
                        if upper {
                            drops = shared.tables.drops_pushed(or, state::name(&shared.blocks, or), rng);
                        }
                        // ふつうの置き方で（レッドストーンの側にも知らせる。黙って消すと、次に押したときにもう 1 個落ちた）
                        super::blocks::put(c, sessions, out, o, shared.air);
                    }
                }
                if let Some(be) = be {
                    // 中身を撒く・シュルカーボックスの中身や旗の模様をドロップへ
                    super::blocks::piston_broken_be(sessions, shared, p, &be, &mut drops, out, ents, rng);
                }
                // 出る位置と勢い: BDS 1.26.70.3 はマスの中の 0.15〜0.85 のどこか（3 軸とも）に、横 ±0.1・上 0.2 の勢いで出す
                // （#1594 Earth のサトウキビの回収機を写して測った: x 0.16〜0.82・y 0.44〜0.59、勢い x −0.09〜0.06・y 0.2。
                // ticket-ops/incident-1594-cane）。前の KDS はマスの真ん中に上 0.1 だけで出していた
                for st in drops {
                    let pos = [0, 1, 2].map(|i| p[i] as f32 + 0.15 + rng.f32() * 0.7);
                    let v = [rng.f32() * 0.2 - 0.1, 0.2, rng.f32() * 0.2 - 0.1];
                    ents.spawn_item(shared, sessions, out, st, pos, v, 10);
                }
            }
            Fx::Unload(ps) => super::blocks::piston_detach(sessions, shared, &ps, out),
            Fx::Support(ps) => {
                for p in &ps {
                    for f in 0..6u8 {
                        let q = kind::side(*p, f);
                        if !ps.contains(&q) {
                            super::blocks::support_check(sessions, shared, q, *p, out, ents, rng);
                        }
                    }
                }
            }
            Fx::Shove(from, dir, prog, head) => shove(c, shared, sessions, out, ents, &from, dir, prog, head, &moved),
            Fx::Attach(p) => super::blocks::piston_attach(shared, p),
            Fx::Tnt(p) => {
                // 火のついた TNT（動き・爆発は mobs/tnt.rs）。ブロックはエンジンが消してある
                super::mobs::tnt::spawn_at_block(&mut ents.mobs, shared, sessions, out, rng, p, super::mobs::tnt::FUSE);
            }
            Fx::Explode(p) => {
                // 前の版で保存した導火線（tnt の予約）だけがここへ来る。tntexplodes が false なら爆発しない
                if !super::mobs::tnt::ignites(shared) {
                    continue;
                }
                let mut mobs = std::mem::take(&mut ents.mobs);
                let d = shared.body.difficulty();
                let center = [p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5];
                mobs.boom_tnt = true;
                super::mobs::explode(&mut mobs, shared, ents, sessions, out, rng, center, 4.0, shared.body.gamerules.bool("tntexplodes"), d, None);
                mobs.boom_tnt = false;
                ents.mobs = mobs;
            }
            Fx::Dispense(p, face, dropper) => dispense(c, sessions, shared, out, ents, rng, p, face, dropper),
        }
    }
}

/// 音符ブロック: 音（楽器 << 8 | 高さ）と BlockEvent（音符の粒）
fn note_packet(p: P, inst: i32, pitch: i32) -> Vec<u8> {
    crate::proto::packets::packet(123, |w| {
        // 位置はブロックの角・だれの音かは空（BDS 1.26.70.3）
        w.string("note").vec3([p[0] as f32, p[1] as f32, p[2] as f32]).vari32((inst << 8) | pitch).string("").bool(false).bool(false).i64(-1).bool(false);
    })
}

/// 上に頭のある音符ブロック（BDS 1.26.70.3）: BlockEvent（type = 楽器・data = 音符の値）と、
/// 音 note（楽器 << 8 | 9。高さは音符の値によらず 9）
fn head_note(sessions: &HashMap<ConnId, Session>, out: &mut Outbox, p: P, inst: i32, note: i32) {
    out.broadcast(sessions, &super::blocks::block_event(p, inst, note), None);
    out.broadcast(sessions, &note_packet(p, inst, 9), None);
}

/// ディスペンサー・ドロッパー（ふるまいは blocks/dispense.rs）
#[allow(clippy::too_many_arguments)]
fn dispense(_c: &BCtx, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, ents: &mut Entities, rng: &mut Rng, p: P, face: u8, dropper: bool) {
    super::blocks::dispense::run(sessions, shared, out, ents, rng, p, face, dropper);
}

/// 右クリック（リピーターの遅延・コンパレーターのモード・日照センサーの反転・音符ブロックの高さ）。触ったら true。
pub fn on_use(sessions: &HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, p: P, rid: u32) -> Option<u32> {
    let n = state::short(&shared.blocks, rid);
    if !(n == "noteblock" || n.ends_with("_repeater") || n.ends_with("_comparator") || n.starts_with("daylight_detector")) {
        return None;
    }
    let c = BCtx::new(shared)?;
    if n == "noteblock" {
        let mut be = c.w.block_entity(p, &shared.blocks, shared.fallback_block).unwrap_or_default();
        let note = (be.int("note").unwrap_or(0) + 1) % 25;
        be.insert("id", Value::String("Music".into()));
        be.insert("note", Value::Byte(note as i8));
        if be.get("powered").is_none() {
            be.insert("powered", Value::Byte(0));
        }
        c.w.set_block_entity(p, Some(be), &shared.blocks, shared.fallback_block);
        let above = c.get(kind::side(p, 1));
        if let Some(h) = engine::head_above(state::short(&shared.blocks, above)) {
            if let Some(inst) = h {
                head_note(sessions, out, p, inst, note as i32);
                crate::game::mobs::sculk::vibrate(crate::game::dim::current(), [p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5], None, crate::game::mobs::sculk::VKind::Note);
            }
        } else if above == shared.air {
            let inst = engine::instrument(state::short(&shared.blocks, c.get(kind::side(p, 0))));
            out.broadcast(sessions, &super::blocks::block_event(p, inst, note as i32), None);
            out.broadcast(sessions, &note_packet(p, inst, note as i32), None);
            // 鳴った振動（アレイが好きになる・スカルクセンサー）
            crate::game::mobs::sculk::vibrate(crate::game::dim::current(), [p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5], None, crate::game::mobs::sculk::VKind::Note);
        }
        return Some(rid);
    }
    let t = &tab(shared).t;
    let mut guard = RS[super::dim::idx(super::dim::current())].lock().unwrap();
    let g = &mut *guard;
    let none: kind::Set<(i32, i32)> = Default::default();
    let mut w = Wd { c: &c, cache: Default::default(), writes: vec![], late: Default::default(), shown: Default::default(), bes: Default::default(), fx: vec![], active: &none };
    let r = g.e.on_use(t, &mut w, p);
    for f in std::mem::take(&mut w.fx) {
        if let Fx::Sound(name, q, d) = f {
            out.broadcast(sessions, &super::blocks::sound(name, q, d), None);
        }
    }
    r
}

/// 音（位置はブロックの角。BDS のたいまつの焼き切れ fizz・ピストンの音）
fn sound_corner(name: &str, p: P, data: i32) -> Vec<u8> {
    pk::packet(123, |w| {
        w.string(name).vec3([p[0] as f32, p[1] as f32, p[2] as f32]).vari32(data).string(":").bool(false).bool(false).i64(-1).bool(false);
    })
}

/// 止める前: 動いているピストンを終わらせ、続きの予約を書く（次元ごと）
pub fn flush_all(shared: &Shared) {
    // 一度も動いていなければ書くものは無い
    let Some(tb) = TAB.get() else { return };
    for d in crate::game::dim::all() {
        let _dim = super::dim::enter(d);
        flush_dim(shared, tb, d);
    }
}

/// flush_all で動きを終わらせたときにピストンが壊した物を、その場で落とす（flush_all のあと・save_all の前に呼ぶ）。
/// 落ちた物が、壊れて消えたブロックと同じ保存（チャンクの記録と、次の本体への引き継ぎ）に入る。起きたあとに落とすと、落ちた物が
/// 次の保存まで記録に無く、入れ替えの直後に異常終了したとき、ブロックは消えたまま物だけ無くなった（12/23）。
/// 人が近くにいないチャンクの分は redstone_drops.txt に残し、前と同じく、起きて人が来てから落とす（drops_due）
pub fn drop_broken(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, ents: &mut Entities, rng: &mut Rng) {
    let Some(root) = shared.players_dir.parent() else { return };
    for d in crate::game::dim::all() {
        let _dim = super::dim::enter(d);
        let Some(c) = BCtx::new(shared) else { continue };
        let due = {
            let mut g = RS[super::dim::idx(d)].lock().unwrap();
            if g.drops.is_empty() {
                continue;
            }
            let active = active_chunks(sessions, shared);
            drops_due(&mut g.drops, &drops_path(root, d), |x| active.contains(&(x.0[0] >> 4, x.0[2] >> 4)))
        };
        let fx: Vec<Fx> = due.into_iter().filter(|(p, r, _)| c.get(*p) != *r).map(|(p, r, be)| Fx::Drop(p, r, be)).collect();
        apply(&c, sessions, shared, out, ents, rng, vec![], fx, 0, &Default::default());
    }
}

fn flush_dim(shared: &Shared, tb: &Tab, d: i32) {
    let Some(c) = BCtx::new(shared) else { return };
    let mut guard = RS[super::dim::idx(d)].lock().unwrap();
    let g = &mut *guard;
    // まだ続きの予約を読んでいない（起きてすぐの入れ替え・停止）: ファイルに残っている予約をそのまま次へ渡す
    if !g.loaded_file {
        return;
    }
    let none: kind::Set<(i32, i32)> = Default::default();
    let mut w = Wd { c: &c, cache: Default::default(), writes: vec![], late: Default::default(), shown: Default::default(), bes: Default::default(), fx: vec![], active: &none };
    // 最後の回路の tick のあとに起きた外からの変化（作物が伸びた・入れ物の中身が変わった など）も、回路へ渡してから保存する。
    // 渡さないと、オブザーバー・コンパレーターがその 1 回を見落とし、装置が止まったまま残る
    let mut changes = watch::rs_take(d);
    for (p, old, new, _) in &mut changes {
        if *old != u32::MAX {
            *new = g.e.replaced(&tb.t, &mut w, *p, *old, *new);
        }
    }
    for (p, old, new, _) in changes {
        if g.near(&c, &tb.relevant, p, old, new) {
            let (o, n) = if old == u32::MAX { (0, 0) } else { (old, new) };
            g.e.changed(&tb.t, &mut w, p, o, n, g.last);
        }
    }
    // 動きを終わらせる。ピストンが壊した物は、ここでは落とせないので起きたあとに落とす（前は捨てていて、物が消えた）
    g.e.finish_moves(&tb.t, &mut w);
    for f in std::mem::take(&mut w.fx) {
        match f {
            Fx::Drop(p, r, be) => g.drops.push((p, r, be)),
            // save hold のあとも遊んでいる人へは、次の tick に送る（前は送らず、画面では動いている途中のまま残った）
            Fx::Be(p, be) => g.late_be.push((p, be)),
            _ => {}
        }
    }
    let s = g.e.save_text(&tb.t, &mut w);
    write_bes(&c, std::mem::take(&mut w.bes));
    let writes = std::mem::take(&mut w.writes);
    g.late_send.extend(writes.iter().map(|(p, _)| (g.last + 1, *p)));
    if !writes.is_empty() {
        watch::rs_quiet(|| c.w.set_blocks(&writes, &shared.blocks, shared.air, shared.fallback_block));
    }
    // tick をまたいで使う写しは捨てる。上で書いた分は watch に届かず（rs_quiet）、上で受け取った変化も tick は見ない。
    // 残すと、save hold のあとも動き続けるとき、動きを終わらせたマスが写しでは「動いている途中」のままで、そのピストンが
    // 外から変わるまで動かなくなった
    g.cache.clear();
    if let Some(root) = shared.players_dir.parent() {
        if !drops_store(&drops_path(root, d), &g.drops) {
            eprintln!("レッドストーン: ピストンが壊した物 {} 個を書けない", g.drops.len());
        }
        let path = root.join(save_name(d));
        // 偶奇の 1 行（par）だけなら、続きの予約は無い
        if s.lines().count() <= 1 {
            let _ = std::fs::remove_file(path);
        } else if let Err(e) = crate::config::write_atomic(&path, s.as_bytes()) {
            eprintln!("レッドストーン: {} に書けない: {e}", path.display());
        }
    }
}

/// 調べる用: 状態を 1 行に（redstone_signal=15 など、数と文字だけ）
fn dbg_states(shared: &Shared, r: u32) -> String {
    let Some(b) = shared.blocks.by_hash(r) else { return String::new() };
    let mut v: Vec<String> = vec![];
    for k in ["redstone_signal", "powered_bit", "open_bit", "output_lit_bit", "redstone_north", "redstone_east", "redstone_south", "redstone_west", "rail_data_bit"] {
        if let Some(i) = b.states.int(k) {
            v.push(format!("{k}={i}"));
        } else if let Some(x) = b.states.str(k) {
            v.push(format!("{k}={x}"));
        }
    }
    v.join(",")
}

/// 計測用: 数
pub fn stats() -> engine::Stats {
    RS[0].lock().map(|g| g.e.stats.clone()).unwrap_or_default()
}

/// この tick に 1 マス動き終えたブロックと頭の、行き先のマス（向きつき）。体と一緒に同じだけ動くので、体の先をふさがない。
/// 入れない物（ふさぐ）: ピストンの本体（頭の合図は本体のマスを持っている。本体は動かない）・動き始め（進み 0.5）の物（まだ元のマスにある）。
/// 向きの違う物は、使う側（shove）で外す
fn moved_now(fx: &[Fx]) -> Vec<(P, u8)> {
    let mut v = vec![];
    for f in fx {
        if let Fx::Shove(from, dir, prog, _) = f {
            if *prog >= 1.0 {
                v.extend(from.iter().map(|&(q, _)| (kind::side(q, *dir), *dir)));
            }
        }
    }
    v
}

/// ピストンで動くブロックがエンティティを押す（BDS 1.26.70.3 で gt-join の cmd モード・KARO_ENT_FINE=1 で測った）:
/// - 動くブロックの箱（元の位置 + 向き × 進み）に体の箱が重なっていれば、体の箱の後ろの端をブロックの前の面にそろえる
///   （牛 1.5 → 1.95 → 2.45・落ちている物 1.5 → 1.625 → 2.125・人 1.5 → 1.8 → 2.3。上向きは足もとを上の面へ）。
/// - 村人（pushable だけ）・NPC（pushable も pushable_by_block も無い）も押された。止めるのは pushable の
///   is_pushable_by_piston: false だけにした（バニラには無い。推測: BDS もこれで止まる）。
/// - 人: 押した tick ごとに、本人へ MoveActorDelta（ForceMoveLocalEntity）を送って体を動かす（12/23 #1628 で測った）。
///   それでも本人がそこへ来ないときだけ CorrectPlayerMovePrediction で直す（anticheat::movement::shove_step）。
/// - 先にブロックがあるとき（12/23 #1610）: トロッコ・防具立て・人・落ちた物はその手前で止まる。モブとボートは先のブロックの中まで押され、
///   次の tick に戻って、押したブロックに埋まったまま止まる（physics::shove_delta・depen）。
/// - 縮むとき、頭の前にいたものは戻らない（粘着ピストンでも）。引かれるブロックの先にいるものは押す。
#[allow(clippy::too_many_arguments)]
fn shove(c: &BCtx, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, ents: &mut Entities, from: &[(P, u32)], dir: u8, prog: f32, head_last: bool, moved: &[(P, u8)]) {
    use super::mobs::physics;
    let o = kind::side([0, 0, 0], dir);
    let ax = (0..3).find(|&i| o[i] != 0).unwrap_or(1);
    let sg = o[ax] as f32;
    let d = super::dim::current();
    // 動いているブロックの箱
    let boxes: Vec<([f32; 3], [f32; 3])> = from
        .iter()
        .map(|(q, _)| {
            let lo = [0, 1, 2].map(|i| q[i] as f32 + o[i] as f32 * prog);
            (lo, lo.map(|v| v + 1.0))
        })
        .collect();
    // 体の箱（下の角, 上の角）から、押した後の位置の差（向きの軸だけ）と、押したのがピストンの頭か
    let push_by = |lo: [f32; 3], hi: [f32; 3]| -> Option<(f32, bool)> {
        let mut best: Option<(f32, bool)> = None;
        for (k, (bl, bh)) in boxes.iter().enumerate() {
            if (0..3).all(|i| lo[i] < bh[i] - 1e-4 && hi[i] > bl[i] + 1e-4) {
                let dv = if sg > 0.0 { bh[ax] - lo[ax] } else { bl[ax] - hi[ax] };
                if best.is_none_or(|b| dv.abs() > b.0.abs()) {
                    best = Some((dv, head_last && k + 1 == boxes.len()));
                }
            }
        }
        best
    };
    // 矢のほかの体を押す箱（世界の座標）。BDS 1.26.70.3 で測った（12/23 #1610・gt-ops/src/OpEd.js・OpEe.js）:
    // - 頭は 0.5・1.0 と 2 回に分けて押す。動くブロックは、1 回目は元の位置の箱（まだ動いていない）、2 回目は行き先の箱で押す
    //   （後ろの端が 1.05〜1.95 の体は、1 回目は動かず 2 回目に 2.0 へそろう。前は 1 回目に 1.5 へ押していた）
    // - ブロックの当たりの箱で押す: レールなど箱の無い物は押さない・上付きハーフは低い物（落ちた物）を押さない・柵は柱の先まで
    let mut pushers: Vec<physics::Aabb> = vec![];
    // 同じ向きへ一緒に動いた隣のブロックも、先をふさぐ物に数えない（BDS 1.26.70.3 12/23: 並んだピストンの台にまたがって立つ人も 1 段上がる）。
    // 前は隣が「前から埋まっているブロック」になって、押す量が 0 だった
    let mut skip: Vec<P> = moved.iter().filter(|m| m.1 == dir).map(|m| m.0).collect();
    for (k, &(q, r)) in from.iter().enumerate() {
        let head = head_last && k + 1 == from.len();
        let p = if head { prog } else if prog < 1.0 { 0.0 } else { 1.0 };
        skip.extend([q, kind::side(q, dir)]);
        let mut add = |b: &[f32; 6]| pushers.push([0, 1, 2, 3, 4, 5].map(|i| (q[i % 3] as f32 + o[i % 3] as f32 * p) + b[i]));
        if head {
            add(&[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
        } else {
            shared.tables.boxes(r, shared.air).iter().for_each(&mut add);
        }
    }
    // まわりの動かないブロックの箱（押しているブロックの元と先のマスは除く）
    let still = |b: &physics::Aabb, dv: f32| {
        let mut v = vec![];
        let (mut lo, mut hi) = ([0, 1, 2].map(|i| b[i] - 0.01), [3, 4, 5].map(|i| b[i] + 0.01));
        lo[ax] += dv.min(0.0);
        hi[ax] += dv.max(0.0);
        for x in lo[0].floor() as i32..=hi[0].floor() as i32 {
            for z in lo[2].floor() as i32..=hi[2].floor() as i32 {
                for y in lo[1].floor() as i32..=hi[1].floor() as i32 {
                    if skip.contains(&[x, y, z]) {
                        continue;
                    }
                    let r = c.get([x, y, z]);
                    if r != shared.air {
                        // 柵・板ガラスの腕も（体の当たりと同じ箱）
                        v.extend(physics::shape_with(shared, &mut |q| c.get(q), [x, y, z], r).iter().map(|bx| [x as f32 + bx[0], y as f32 + bx[1], z as f32 + bx[2], x as f32 + bx[3], y as f32 + bx[4], z as f32 + bx[5]]));
                    }
                }
            }
        }
        v
    };
    let shove_body = |b: physics::Aabb, how: physics::Shoved| -> Option<[f32; 3]> {
        let (by, dv) = physics::pushed_by(&b, &pushers, ax, sg)?;
        Some(physics::shove_delta(&b, &by, ax, dv, &still(&b, dv), how))
    };
    // 中で止まる体（トロッコ・防具立て）は、一緒に動いている先のブロックの手前でも止まる（BDS 1.26.70.3 12/23 #1560・gt-ops/src/CpP2.js:
    // 石 2 つの列の手前の石に埋まったトロッコは 0.51・防具立ては 0.75 で止まり、石だけが先へ行く。前は 2 マス先まで一緒に運んでいた）
    let shove_stop = |b: physics::Aabb| -> Option<[f32; 3]> {
        let (by, dv) = physics::pushed_by(&b, &pushers, ax, sg)?;
        let mut v = still(&b, dv);
        // 押される前から重なっている物は数えない（2 マスにまたがる防具立ては、縦の列・スライムの横の動きでそのまま運ばれる）
        v.extend(pushers.iter().filter(|o| **o != by && !physics::inside(&b, o, 0.01)));
        Some(physics::shove_delta(&b, &by, ax, dv, &v, physics::Shoved::Stop))
    };
    for m in ents.mobs.list.values_mut() {
        if m.dim != d || m.dead.is_some() || m.mount.is_some() {
            continue;
        }
        let def = m.def();
        if def.bpx.as_deref().is_some_and(|b| b.piston == Some(false)) {
            continue;
        }
        let (w, h) = m.size();
        // ボート・トロッコの位置は体の底より高い（hull.rs）
        let off = super::mobs::hull::base_offset(def);
        let b = physics::aabb([m.pos[0], m.pos[1] - off, m.pos[2]], w, h);
        let how = if def.id == "minecraft:ender_crystal" {
            physics::Shoved::Through
        } else if super::mobs::depenetrates(m) {
            physics::Shoved::Body
        } else {
            physics::Shoved::Stop
        };
        if let Some(v) = if how == physics::Shoved::Stop { shove_stop(b) } else { shove_body(b, how) } {
            // 絵画は押されるとすぐ外れる（BDS 1.26.70.3 12/23・OpEf。前は絵がブロックの前へずれて、4 秒後に外れた）
            if m.hang.is_some() {
                m.health = 0.0;
                continue;
            }
            if v == [0.0; 3] {
                continue;
            }
            for i in 0..3 {
                m.pos[i] += v[i];
            }
            // 前から別のブロックに埋まっていて手前で止まったモブは、次の tick に越えて出ない（BDS: ゴーレム z 0.3 は 2.3 で止まったまま）
            m.nudged = how != physics::Shoved::Body || v.iter().filter(|x| **x != 0.0).count() > 1 || physics::pushed_by(&b, &pushers, ax, sg).is_some_and(|x| (x.1 - v[ax]).abs() < 1e-3);
            m.ai.path.clear();
            super::mobs::send_pos(m, out);
        }
    }
    // 矢・トライデント（刺さった物も。BDS 1.26.70.3: どちらも pushable_by_block。頭の箱の先へ押し出す）
    for a in ents.mobs.arrows.values_mut() {
        if a.dim != d || a.ex.fireball != 0 || a.ex.returning || a.age > 1_000_000 {
            continue;
        }
        let (w, h) = super::mobs::arrows::body_box(a);
        let lo = [a.pos[0] - w, a.pos[1], a.pos[2] - w];
        let hi = [a.pos[0] + w, a.pos[1] + h, a.pos[2] + w];
        if let Some((dv, by_head)) = push_by(lo, hi) {
            a.pos[ax] += dv;
            // 押した先がブロックなら、その手前で止まる（BDS 1.26.70.3: 先に石があると石の面にそろう・床へ押すと床の上。前は中へめり込んだ）
            let (hw, h) = super::mobs::arrows::body_box(a);
            let (mut blo, mut bhi) = ([a.pos[0] - hw, a.pos[1], a.pos[2] - hw], [a.pos[0] + hw, a.pos[1] + h, a.pos[2] + hw]);
            let mut shift = 0.0f32;
            for x in blo[0].floor() as i32..=bhi[0].floor() as i32 {
                for y in blo[1].floor() as i32..=bhi[1].floor() as i32 {
                    for z in blo[2].floor() as i32..=bhi[2].floor() as i32 {
                        let rid = c.get([x, y, z]);
                        if rid == shared.air {
                            continue;
                        }
                        let cell = [x, y, z];
                        for bx in physics::clip_with(shared, &mut |q| c.get(q), cell, rid) {
                            let (l, u) = ([0, 1, 2].map(|i| cell[i] as f32 + bx[i]), [0, 1, 2].map(|i| cell[i] as f32 + bx[i + 3]));
                            if !(0..3).all(|i| blo[i] < u[i] - 1e-4 && bhi[i] > l[i] + 1e-4) {
                                continue;
                            }
                            // 押す向きの先にあるブロックだけ（体の後ろの端より前から始まる箱）
                            if sg > 0.0 && l[ax] >= blo[ax] - 1e-3 {
                                shift = shift.min(l[ax] - bhi[ax]);
                            } else if sg < 0.0 && u[ax] <= bhi[ax] + 1e-3 {
                                shift = shift.max(u[ax] - blo[ax]);
                            }
                        }
                    }
                }
            }
            if shift != 0.0 {
                a.pos[ax] += shift;
                blo[ax] += shift;
                bhi[ax] += shift;
            }
            // 横（と下）へ頭に押された物は刺さったまま（BDS 1.26.70.3: 床のトライデント・矢は頭の先へ滑るだけで、頭が縮むときに刺さり直す音）。
            // 上へ押された物・動くブロックに押された物（刺さっていたブロックごと動いた）は外れて落ちる
            // 横へ押されている間は、押される向きへ先を向けて水平に寝る（BDS: ピストンで押し続けたトライデントはこの向き。12/16 運営の画像。
            // 縦に立ったり、投げたときの向きのまま 4 方向どれでも同じ向きだったりしない）。上下は今までどおり
            if ax != 1 {
                let (dx, dz) = if ax == 0 { (sg, 0.0f32) } else { (0.0f32, sg) };
                // 向きは 1 tick に差の 2 割ずつ寄っていく（Java の飛び道具の lerpRotation と同じ。BDS でも「ちょっとずつ変わる」。12/16 運営）
                let to = dx.atan2(dz).to_degrees();
                let [p0, y0] = a.ex.rot.unwrap_or([0.0, to]);
                let dy = (to - y0 + 540.0).rem_euclid(360.0) - 180.0;
                a.ex.rot = Some([p0 + (0.0 - p0) * 0.2, y0 + dy * 0.2]);
            }
            super::mobs::arrows::pushed(a, out, by_head && !(ax == 1 && sg > 0.0));
        }
    }
    for e in ents.items.values_mut() {
        if e.dim != d {
            continue;
        }
        // 位置は箱の真ん中（entities::ITEM_HALF）。BDS 1.26.70.3: 上向きの頭に押されると 121.625・122.125（頭の上 + 0.125）
        let hh = crate::game::entities::ITEM_HALF;
        let b = [e.pos[0] - 0.125, e.pos[1] - hh, e.pos[2] - 0.125, e.pos[0] + 0.125, e.pos[1] + hh, e.pos[2] + 0.125];
        // 横へブロックに押された物は、先のブロックの手前で止まる（BDS 1.26.70.3 12/23: 先が石なら 1.875）。上へ押された物と、
        // 頭だけに押された物（#1594 のガラスの中へ入って戻る動き）は今までどおり
        let by_head = push_by([b[0], b[1], b[2]], [b[3], b[4], b[5]]).is_some_and(|x| x.1);
        let how = if ax == 1 || by_head { physics::Shoved::Through } else { physics::Shoved::Stop };
        if let Some(v) = shove_body(b, how).filter(|v| *v != [0.0; 3]) {
            for i in 0..3 {
                e.pos[i] += v[i];
            }
            e.resend(sessions, out);
        }
    }
    for s in sessions.values_mut() {
        if s.state != State::InGame || s.dim != d || s.dead || s.game_mode == 6 || s.body.riding.is_some() {
            continue;
        }
        use crate::game::anticheat::movement;
        let body = |p: [f32; 3]| [p[0] - 0.3, p[1] - 1.62, p[2] - 0.3, p[0] + 0.3, p[1] - 1.62 + 1.8, p[2] + 0.3];
        // 人は先のブロックの手前で止まる（BDS 1.26.70.3 12/23・OpEf: 先が石なら 1.7。前は石の中 2.3 へ送っていた）
        let push = |b| shove_body(b, physics::Shoved::Stop).map(|v| v[ax]).filter(|v| *v != 0.0);
        let mut dv = push(body(s.position));
        // 遅れの長い人は、直しが届くまで申告の横の位置が床の外に出ている。床に立っているはずの体（線の上）が押されるなら、その人も一緒に上げる。
        // 前は床だけが先へ行き、体が床のブロックに埋まって、昇降機が止まると端から落ちた（12/24・往復 0.5 秒: 6 回で落下 6。
        // BDS 1.26.70.3 はサーバーの体を押すので 5 回で 1）
        if dv.is_none() && ax == 1 && sg > 0.0 && s.push_line.at().is_some() && movement::line_ok(s) {
            s.push_line.check(s.position);
            if let Some((e, v)) = s.push_line.stands_at().and_then(|e| Some((e, push(body(e))?))) {
                (s.position[1], dv) = (e[1], Some(v));
                s.push_line.mark(s.position);
            }
        }
        if let Some(dv) = dv {
            let b = body(s.position);
            // 本人へ送る横の位置: 前の通知が届くまでの間は、送った位置に歩いた分を足した線の上（anticheat::pushline）。
            // そこに立っていても同じだけ押されて、ほかのブロックに入らない所だけ
            let line = movement::line_ok(s);
            if line {
                s.push_line.check(s.position);
            } else {
                s.push_line.clear();
            }
            let q = s.push_line.aim([s.position[0], s.position[2]], |q| {
                let e = movement::with_xz([b[0] + 0.3, b[1], b[2] + 0.3], q, ax);
                let mut a = [e[0] - 0.3, b[1], e[2] - 0.3, e[0] + 0.3, b[4], e[2] + 0.3];
                if shove_body(a, physics::Shoved::Stop).is_none_or(|v| (v[ax] - dv).abs() > 1e-3) {
                    return false;
                }
                a[ax] += dv;
                a[ax + 3] += dv;
                !still(&a, 0.0).iter().any(|o| (0..3).all(|i| a[i] < o[i + 3] - 1e-3 && a[i + 3] > o[i] + 1e-3))
            });
            s.position[ax] += dv;
            let p = s.position;
            s.shoved = Some((ax, sg, p[ax], s.tick));
            // 本人の体も動かす。クライアントは自分では床と一緒に上がらないので、これが無いと上がったブロックに埋まる
            // （12/23 運営の PC・#1628）。BDS 1.26.70.3 は、押した tick ごとに 1 回送る（動くブロックの上なら 1 回・頭の上なら 0.5 と 1.0 の 2 回）
            let to = movement::shove_eye(movement::with_xz(p, q, ax));
            // BDS は前に送った値と同じ軸を省く。同じ所で 2 回目に押されると中身が空になり、体が動かないので、ここでは 3 軸とも付ける
            s.queue(crate::proto::packets_cmd::move_local_player(s.runtime_id, to.map(Some)));
            s.push_line.mark(p);
            if line {
                s.push_line.pushed(to, ax, ax == 1 && sg > 0.0, s.tick);
            }
            // 引き上げ（頭の無い動き）で床に追い越された人は、次の入力を待たずにここで直す（BDS と同じ tick）
            if ax == 1 && sg > 0.0 && !head_last && prog >= 1.0 {
                movement::pulled_up(s, shared);
            }
            // チート対策に押された分を伝える（昇降機で押し上げられて「飛ぶ」と戻されていた #1581）
            movement::note_shove(s, ax, dv);
            s.push_moved();
        }
    }
}
