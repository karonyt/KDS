//! ブロックの更新: 予約 tick・ランダム tick・隣の変化（dragonfly の world/tick.go と block/*.go が手本）。
//!
//! 軽さの決まり（PLAN.md）: ワールドを毎 tick 全部は見ない。
//! - 隣の変化: ワールドが記録した「変わった位置」（source.rs の changes）だけを見る。1 tick の上限つき。
//! - 予約 tick: 位置・ブロック・時刻のキュー。1 tick の上限つき（大きな水の流れは次の tick へ回す）。
//! - ランダム tick: プレイヤーの周りの tick-distance チャンクの中だけ、サブチャンクごとに randomtickspeed × 2.5 個（RANDOM_TICK_X256）。
//!   育つブロックが palette に無いサブチャンクは飛ばす。
//! 変わったブロックは、そのチャンクを持っている人にだけ UpdateBlock を送る。
//! 予約はチャンクの PendingTicks 記録（0x33、BDS と同じ形）に書く（save.rs）。

pub mod copper;
pub mod dripleaf;
pub mod cauldron;
pub mod fall;
pub mod frost;
pub mod grow;
pub mod kind;
pub mod light;
pub mod liquid;
pub mod nature;
pub mod bubble;
pub mod plants;
pub mod save;
pub mod shot;
pub mod storm;
pub mod scaffold;
pub mod portal;
pub mod sulfur;
pub mod tool_use;
pub mod use_item;

use super::entities::Entities;
use super::items::{Rng, Stack};
use super::players::Outbox;
use super::session::{Session, Shared, State};
use crate::nethernet::server::ConnId;
use crate::world::source::{Change, KwfWorld};
use kind::{Info, Kinds, K};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::time::Instant;

/// ランダム tick の数: サブチャンク（16×16×16）ごと・1 tick ごとに、randomtickspeed 1 あたり何個引くか（1/256 単位）。
/// minecraft.wiki「Tick」#Random tick・「Random Tick」: Java 版は random_tick_speed がそのまま個数（既定 3）、統合版は
/// randomTickSpeed（既定 1）が「相対の速さで、個数そのものではない」とだけあり、個数は書かれていない。
/// そこで BDS 1.26.70.3 で実測した（12/20・/srv/bulk/work/rtick。グロウストーンの下の氷が 1 回のランダム tick で溶けるのを数えた）:
/// 1 ブロック 1 tick あたり randomtickspeed × 約 2.5 / 4096（速さ 1・50・100 で同じ。チャンクの距離 0〜4・高さ -50〜250・
/// サブチャンクの中の数（16 個〜588 個）で変わらない）。前の KDS は × 1 で、作物・サトウキビ・氷などが BDS の 2.1〜2.6 倍遅かった。
pub const RANDOM_TICK_X256: u32 = 640;

/// 1 tick に動かす予約 tick の上限（超えた分は次の tick へ）。
const SCHED_CAP: usize = 1024;
/// 1 tick に見る「変わった位置」の上限。
const CHANGE_CAP: usize = 2048;
/// 1 tick に見直す「落ちるのを待っている物」の上限（もう下が埋まっている物も多い）
const FALL_LOOK: usize = 1024;
/// チャンクが無い位置（読めない）。何も流れ込まない・壊せない。
pub const UNLOADED: u32 = u32::MAX - 7;

/// 6 方向（下・上・北・南・西・東。統合版の面の番号と同じ）
pub const FACES: [[i32; 3]; 6] = [[0, -1, 0], [0, 1, 0], [0, 0, -1], [0, 0, 1], [-1, 0, 0], [1, 0, 0]];
pub const HORIZ: [[i32; 3]; 4] = [[0, 0, -1], [0, 0, 1], [-1, 0, 0], [1, 0, 0]];

#[inline]
pub fn add(p: [i32; 3], d: [i32; 3]) -> [i32; 3] {
    [p[0] + d[0], p[1] + d[1], p[2] + d[2]]
}

/// 予約 tick のキュー（dragonfly の scheduledTickQueue と同じ考え: 位置とブロックごとに、いちばん遅い予約より早いものは足さない）。
#[derive(Default)]
pub struct Queue {
    due: BTreeMap<u64, Vec<([i32; 3], u32)>>,
    furthest: HashMap<([i32; 3], u32), u64>,
    /// 予約が変わったチャンク（保存のとき書き直す）
    pub dirty: HashSet<(i32, i32)>,
    pub len: usize,
    pub falls: Falls,
}

/// 落ちるのを待っている砂・砂利・コンクリートパウダー・雪の層（fall.rs の neighbour が入れる）。
/// 統合版は、隣が変わった砂を 2 tick 後の予約にし、予約は人の近く（tick-distance）のチャンクだけで動かす。残りはチャンクの記録に
/// 書かれて、近くに人が来るまで待つ（BDS の作ったワールドの記録で確かめた。1024 チャンクのうち 63 に、砂と砂利の予約が
/// 15,207 個残っていた。12/25）。前の KDS は、読み込んであるチャンクなら遠くでもその場で落としていた
#[derive(Default)]
pub struct Falls {
    /// 人の近くでないチャンクの分。近くに入ったら line へ移す
    asleep: HashMap<(i32, i32), HashSet<([i32; 3], u32)>>,
    /// 1 tick の上限を超えた分（先に入った順）
    line: VecDeque<([i32; 3], u32)>,
    lined: HashSet<([i32; 3], u32)>,
    /// この tick に落とし始めた数
    pub begun: usize,
}

impl Queue {
    pub fn schedule(&mut self, p: [i32; 3], rid: u32, now: u64, delay: u64) {
        let t = now + delay.max(1);
        let key = (p, rid);
        if let Some(&f) = self.furthest.get(&key) {
            if f >= t && f > now {
                return;
            }
        }
        self.furthest.insert(key, t);
        self.due.entry(t).or_default().push((p, rid));
        self.dirty.insert((p[0] >> 4, p[2] >> 4));
        self.len += 1;
    }

    /// 時刻が来たものを上限まで取り出す。
    fn take_due(&mut self, now: u64, cap: usize) -> Vec<([i32; 3], u32)> {
        let mut out = vec![];
        while out.len() < cap {
            let Some((&t, _)) = self.due.iter().next() else { break };
            if t > now {
                break;
            }
            let v = self.due.get_mut(&t).unwrap();
            let n = (cap - out.len()).min(v.len());
            let rest = v.split_off(n);
            let taken = std::mem::replace(v, rest);
            if v.is_empty() {
                self.due.remove(&t);
            }
            out.extend(taken);
        }
        for (p, rid) in &out {
            self.len -= 1;
            self.dirty.insert((p[0] >> 4, p[2] >> 4));
            if self.furthest.get(&(*p, *rid)).is_some_and(|&f| f <= now) {
                self.furthest.remove(&(*p, *rid));
            }
        }
        out
    }

    /// 全部の予約（位置, ブロック, 時刻）をチャンクごとに。落ちるのを待つ物も入れる（統合版の予約と同じ 2 tick 後）。
    pub fn by_chunk(&self, now: u64) -> HashMap<(i32, i32), Vec<([i32; 3], u32, u64)>> {
        let mut m: HashMap<(i32, i32), Vec<([i32; 3], u32, u64)>> = HashMap::new();
        for (&t, v) in &self.due {
            for &(p, rid) in v {
                m.entry((p[0] >> 4, p[2] >> 4)).or_default().push((p, rid, t));
            }
        }
        for &(p, rid) in self.falls.line.iter().chain(self.falls.asleep.values().flatten()) {
            m.entry((p[0] >> 4, p[2] >> 4)).or_default().push((p, rid, now + 2));
        }
        m
    }

    /// 落ちるのは、近くに人が来てから
    pub fn fall_later(&mut self, p: [i32; 3], rid: u32) {
        let c = (p[0] >> 4, p[2] >> 4);
        if self.falls.asleep.entry(c).or_default().insert((p, rid)) {
            self.dirty.insert(c);
        }
    }

    /// 落ちるのは、次の tick から順に
    pub fn fall_next(&mut self, p: [i32; 3], rid: u32) {
        if self.falls.lined.insert((p, rid)) {
            self.falls.line.push_back((p, rid));
            self.dirty.insert((p[0] >> 4, p[2] >> 4));
        }
    }

    fn take_fall(&mut self) -> Option<([i32; 3], u32)> {
        let x = self.falls.line.pop_front()?;
        self.falls.lined.remove(&x);
        self.dirty.insert((x.0[0] >> 4, x.0[2] >> 4));
        Some(x)
    }

    /// tick の始め: 近くに入ったチャンクの分を、低い物から順番の列へ
    fn wake_falls(&mut self, near: &[(i32, i32)]) {
        self.falls.begun = 0;
        if self.falls.asleep.is_empty() {
            return;
        }
        for c in near {
            let Some(v) = self.falls.asleep.remove(c) else { continue };
            let mut v: Vec<([i32; 3], u32)> = v.into_iter().collect();
            v.sort_unstable_by_key(|x| (x.0[1], x.0, x.1));
            for (p, rid) in v {
                self.fall_next(p, rid);
            }
        }
    }
}

/// 1 tick の処理に渡す道具（ワールド・送る先・落とし物・乱数・予約）。
pub struct Tk<'a> {
    pub sh: &'a Shared,
    pub w: &'a KwfWorld,
    pub k: &'static Kinds,
    pub sessions: &'a mut HashMap<ConnId, Session>,
    pub out: &'a mut Outbox,
    pub ents: &'a mut Entities,
    pub rng: &'a mut Rng,
    pub q: &'a mut Queue,
    pub now: u64,
    /// 動かしているチャンク（人の tick-distance の中と /tickingarea。並べてある）。None なら見分けない（道具・発射装置など）
    pub near: Option<&'a [(i32, i32)]>,
    /// いま知らせている砂などが落ち始めるまでの tick（0 はその場で。fall.rs の wait）
    fall_wait: u64,
    /// この tick で読んだブロック（同じ位置を何度も読むので）
    cache: HashMap<[i32; 3], (u32, u32)>,
    /// 送る UpdateBlock（位置, ブロック, レイヤー）
    sends: Vec<([i32; 3], u32, u8)>,
    /// 送るそのほかのパケット（位置, パケット）
    extra: Vec<([i32; 3], Vec<u8>)>,
    pub n_set: usize,
    /// karo.blockChange の原因（script/kevents_blocks.rs の番号。0 は出さない）と source（実体かブロック）
    pub kc: u8,
    pub ksrc: serde_json::Value,
}

impl<'a> Tk<'a> {
    pub fn new(sh: &'a Shared, w: &'a KwfWorld, sessions: &'a mut HashMap<ConnId, Session>, out: &'a mut Outbox, ents: &'a mut Entities, rng: &'a mut Rng, q: &'a mut Queue, now: u64) -> Self {
        Self { sh, w, k: kind::kinds(sh), sessions, out, ents, rng, q, now, near: None, fall_wait: 0, cache: HashMap::new(), sends: vec![], extra: vec![], n_set: 0, kc: 0, ksrc: serde_json::Value::Null }
    }

    /// p のチャンクを動かしているか
    pub fn ticks(&self, p: [i32; 3]) -> bool {
        self.near.is_none_or(|n| n.binary_search(&(p[0] >> 4, p[2] >> 4)).is_ok())
    }

    pub fn layers(&mut self, p: [i32; 3]) -> (u32, u32) {
        if !self.w.y_ok(p[1]) {
            return (self.k.air, self.k.air);
        }
        if let Some(&v) = self.cache.get(&p) {
            return v;
        }
        let s = self.sh;
        let v = self.w.layers_at(p, &s.blocks, s.air, s.fallback_block).unwrap_or((UNLOADED, s.air));
        self.cache.insert(p, v);
        v
    }
    #[inline]
    pub fn get(&mut self, p: [i32; 3]) -> u32 {
        self.layers(p).0
    }
    #[inline]
    pub fn info(&self, rid: u32) -> &'static Info {
        self.k.get(rid)
    }
    #[inline]
    pub fn air(&self) -> u32 {
        self.k.air
    }
    /// 予約の残り tick
    pub fn left(&self, p: [i32; 3], rid: u32) -> Option<u64> {
        self.q.furthest.get(&(p, rid)).and_then(|t| t.checked_sub(self.now)).filter(|&n| n > 0)
    }
    /// 同じ物の予約がもうあれば足さない（待ち時間を延ばさない）
    pub fn schedule_once(&mut self, p: [i32; 3], rid: u32, delay: u64) {
        if !self.q.furthest.contains_key(&(p, rid)) {
            self.q.schedule(p, rid, self.now, delay);
        }
    }
    /// 読んだ写しを捨てる（ほかの仕組みがブロックを変えたあと）
    pub fn forget(&mut self) {
        self.cache.clear();
    }

    pub fn set(&mut self, p: [i32; 3], rid: u32) -> bool {
        self.set_l(p, 0, rid)
    }

    pub fn set_l(&mut self, p: [i32; 3], layer: u8, rid: u32) -> bool {
        let s = self.sh;
        // karo.blockChange（購読と原因の絞りに当たるときだけ。止められたら変えない）
        let mut kev = None;
        if self.kc != 0 && crate::script::kevents_blocks::on(self.kc) {
            use crate::script::kevents_blocks as kb;
            let v = self.layers(p);
            let old = if layer == 0 { v.0 } else { v.1 };
            if old != UNLOADED {
                match kb::pre(&s.blocks, crate::game::dim::current(), p, layer, old, rid, self.kc, &|| self.ksrc.clone()) {
                    kb::Pre::Cancel => return false,
                    kb::Pre::Go(j) => kev = Some(j),
                    kb::Pre::Skip => {}
                }
            }
        }
        if !self.w.set_block_layer(p, layer as usize, rid, &s.blocks, s.air, s.fallback_block) {
            return false;
        }
        if let Some(j) = kev {
            crate::script::kevents_blocks::post(j, rid);
        }
        let mut v = self.layers(p);
        if layer == 0 {
            v.0 = rid;
        } else {
            v.1 = rid;
        }
        self.cache.insert(p, v);
        self.sends.push((p, rid, layer));
        self.n_set += 1;
        true
    }

    /// 液体（ふつうのブロックの層、なければ 2 層目）。(ブロック, レイヤー)
    pub fn liquid(&mut self, p: [i32; 3]) -> Option<(u32, u8)> {
        let (a, b) = self.layers(p);
        if self.k.liq(a).is_some() {
            return Some((a, 0));
        }
        if self.k.liq(b).is_some() {
            return Some((b, 1));
        }
        // 昆布・海草は 2 層目が無くても水源の中（BDS が作ったワールドの昆布は 2 層目が空。前はこれを「水の外」と見て、
        // 隣が変わるたびに昆布を壊し、伸びた直後に水へ戻っていた。12/14 Earth の出現地点）
        if b == self.k.air && a != UNLOADED && self.always_wet(a) {
            return Some((self.k.liquid_rid(kind::Liq::Water, 8, false, true), 1));
        }
        None
    }

    /// 2 層目が無くても水の中のブロック（昆布・海草）
    pub fn always_wet(&self, a: u32) -> bool {
        let i = self.info(a);
        matches!(i.k, K::Kelp | K::Bubble) || (i.disp == 2 && crate::game::blocks::state::short(&self.sh.blocks, a) == "seagrass")
    }

    pub fn schedule(&mut self, p: [i32; 3], rid: u32, delay: u64) {
        self.q.schedule(p, rid, self.now, delay);
    }

    pub fn rand(&mut self, n: u32) -> u32 {
        if n == 0 {
            return 0;
        }
        (self.rng.next() % n as u64) as u32
    }
    pub fn f(&mut self) -> f32 {
        self.rng.f32()
    }

    /// 近くの人へ（そのチャンクを持っている人）
    pub fn send_near(&mut self, p: [i32; 3], pk: Vec<u8>) {
        self.extra.push((p, pk));
    }
    pub fn sound(&mut self, name: &str, p: [i32; 3]) {
        self.send_near(p, super::blocks::sound(name, p, -1));
    }
    pub fn level_event(&mut self, id: i32, p: [i32; 3], data: i32) {
        self.send_near(p, crate::proto::packets::level_event(id, [p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5], data));
    }

    /// 壊す（壊れる粒・落とし物）。
    pub fn break_block(&mut self, p: [i32; 3], drops: bool) {
        let old = self.get(p);
        if old == self.k.air || old == UNLOADED || !self.set(p, self.k.air) {
            return;
        }
        self.level_event(2001, p, old as i32);
        if drops {
            self.drop_of(p, old);
        }
    }

    /// 粒を出さずに消す（葉が枯れる）。落とし物は出す。
    pub fn remove_block(&mut self, p: [i32; 3], drops: bool) {
        let old = self.get(p);
        if old == self.k.air || old == UNLOADED || !self.set(p, self.k.air) {
            return;
        }
        if drops {
            self.drop_of(p, old);
        }
    }

    /// そのブロックの、道具なしの落とし物を出す。
    pub fn drop_of(&mut self, p: [i32; 3], rid: u32) {
        let list = super::blocks::natural_drops(self.sh, rid, self.rng);
        for d in list {
            self.drop_item(p, d);
        }
    }

    pub fn drop_item(&mut self, p: [i32; 3], st: Stack) {
        let v = [(self.rng.f32() - 0.5) * 0.2, 0.2, (self.rng.f32() - 0.5) * 0.2];
        let pos = [p[0] as f32 + 0.5, p[1] as f32 + 0.3, p[2] as f32 + 0.5];
        self.ents.spawn_item(self.sh, self.sessions, self.out, st, pos, v, 10);
    }

    /// 下がっているつららを落とす（とけた。src/game/blocks/speleothem.rs）
    pub fn icicle_fall(&mut self, p: [i32; 3]) {
        super::blocks::speleothem_fall(self.sessions, self.sh, p, self.out, self.ents, self.rng);
        self.cache.clear();
    }

    /// 支えの確かめ・隣で決まる形（src/game/blocks の can_stay と derive）。
    pub fn support(&mut self, p: [i32; 3], changed: [i32; 3]) {
        let n = self.n_set;
        super::blocks::support_check(self.sessions, self.sh, p, changed, self.out, self.ents, self.rng);
        let _ = n;
        self.cache.remove(&p);
        for f in FACES {
            self.cache.remove(&add(p, f));
        }
    }

    /// 溜めた UpdateBlock とそのほかを、チャンクを持っている人へ。
    pub fn flush(&mut self) {
        if self.sends.is_empty() && self.extra.is_empty() {
            return;
        }
        let mut pks: Vec<((i32, i32), Vec<u8>)> = Vec::with_capacity(self.sends.len() + self.extra.len());
        for &(p, rid, layer) in &self.sends {
            pks.push(((p[0] >> 4, p[2] >> 4), update_block(p, rid, layer)));
        }
        for (p, pk) in self.extra.drain(..) {
            pks.push(((p[0] >> 4, p[2] >> 4), pk));
        }
        self.sends.clear();
        for (&id, s) in self.sessions.iter() {
            if s.state != State::InGame {
                continue;
            }
            for (c, pk) in &pks {
                if s.wants_chunk(c.0, c.1) {
                    self.out.push(id, pk.clone());
                }
            }
        }
    }
}

/// UpdateBlock（レイヤーつき。1 は水を含むブロックの水）
pub fn update_block(p: [i32; 3], rid: u32, layer: u8) -> Vec<u8> {
    crate::proto::packets::packet(21, |w| {
        w.block_pos(p).varu32(rid).varu32(3).varu32(layer as u32);
    })
}

/// ブロックの更新の状態（main が 1 つ持つ）。
#[derive(Default)]
pub struct Ticker {
    now: u64,
    q: Queue,
    pending: VecDeque<Change>,
    /// 前に止めた時の残りの変化（changes*.txt）を読んだか
    read_changes: bool,
    /// 予約の記録（0x33）を読んだチャンク
    loaded: HashSet<(i32, i32)>,
    /// 扱わないブロックの予約（そのまま書き戻す。(位置, 残り tick, blockState)）
    foreign: HashMap<(i32, i32), Vec<save::Foreign>>,
    /// 計測（KARO_TICK_STATS=1 で 1 秒ごとに出す）
    stat: Stat,
}

#[derive(Default)]
struct Stat {
    ticks: u64,
    max_us: u128,
    sum_us: u128,
    sched: usize,
    random: usize,
    changes: usize,
    sets: usize,
}

fn tick_distance(shared: &Shared) -> i32 {
    shared.config.props.get("tick-distance").and_then(|v| v.parse().ok()).unwrap_or(4).clamp(0, 12)
}

impl Ticker {
    /// 毎 tick（main から）。now は起動からの tick。
    pub fn tick(&mut self, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, ents: &mut Entities, rng: &mut Rng, now: u64) {
        let Some(w) = shared.world() else { return };
        if self.now == 0 {
            self.now = now.max(1);
            return;
        }
        if now <= self.now {
            return;
        }
        let steps = (now - self.now).min(3);
        self.now = now - steps;
        for _ in 0..steps {
            self.now += 1;
            self.step(sessions, shared, w, out, ents, rng);
        }
        self.now = now;
        if now % 600 == 0 {
            self.save(shared, w);
        }
    }

    fn step(&mut self, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, w: &KwfWorld, out: &mut Outbox, ents: &mut Entities, rng: &mut Rng) {
        let t0 = Instant::now();
        let now = self.now;
        // 予約の記録を、プレイヤーの近くのチャンクに入ったときに読む（1 秒ごと）
        w.next_epoch();
        let near = ticking_chunks(sessions, shared, tick_distance(shared));
        // 近くに入ったチャンクの予約を読む。まとめて読むと 1 tick が跳ねるので、1 tick に 16 個まで
        let mut budget = 16;
        for &c in &near {
            if budget == 0 {
                break;
            }
            if !self.loaded.contains(&c) {
                self.load_chunk(shared, w, c);
                budget -= 1;
            }
        }
        self.q.wake_falls(&near);
        let mut tk = Tk::new(shared, w, sessions, out, ents, rng, &mut self.q, now);
        tk.near = Some(&near);
        // 0. 前の tick に落としきれなかった砂など・近くに入ったチャンクで待っていた砂など
        for _ in 0..FALL_LOOK {
            if fall::full(&tk) {
                break;
            }
            let Some((p, rid)) = tk.q.take_fall() else { break };
            fall::again(&mut tk, p, rid);
        }
        // 1. 予約 tick
        let due = tk.q.take_due(now, SCHED_CAP);
        let n_sched = due.len();
        for (p, rid) in due {
            scheduled(&mut tk, p, rid);
        }
        // 氷渡りの足もと（frost.rs）
        tk.kc = 0;
        frost::walkers(&mut tk);
        // 大きなドリップリーフの傾き始め（乗った人・モブ・飛び道具）
        dripleaf::walkers(&mut tk);
        // 飛び道具で割れるブロック・雷雨の落雷
        shot::tick(&mut tk);
        // 雷雨の自然の落雷（統合版の仕様。12/22 かろん「落ちるのが仕様なんじゃないの」）。止めるときは KARO_NATURAL_LIGHTNING=0
        static STORM: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if *STORM.get_or_init(|| !std::env::var("KARO_NATURAL_LIGHTNING").is_ok_and(|v| v == "0")) {
            storm::tick(&mut tk, &near);
        }
        storm::fires(&mut tk);
        // 2. ランダム tick
        let speed = super::world_state::rule_int(&shared.body.gamerules, "randomtickspeed", 1);
        let mut n_random = 0;
        if speed > 0 && !near.is_empty() {
            let k = tk.k;
            let mut list = vec![];
            let par = if near.len() >= 256 { crate::game::regions::threads() } else { 1 };
            let seeds: Vec<u64> = if par > 1 { (0..par).map(|_| tk.rng.next()).collect() } else { vec![] };
            let rng2 = &mut *tk.rng;
            let mut rnd = || rng2.next() as u32;
            // 写しの控え（次元ごと。src/world/source.rs SampleMemo）。par > 1 なら near を par 本に分けて別のスレッドで引く
            thread_local! {
                static MEMO: std::cell::RefCell<Vec<crate::world::source::SampleMemo>> = const { std::cell::RefCell::new(Vec::new()) };
            }
            let slot = crate::game::dim::idx(w.dim);
            MEMO.with(|m| {
                let mut m = m.borrow_mut();
                while m.len() <= slot {
                    m.push(Default::default());
                }
                w.sample_random_memo(&mut m[slot], &near, par, speed.min(4096) as u32 * RANDOM_TICK_X256, &mut rnd, &seeds, &|r| k.get(r).random, &mut list, &shared.blocks, shared.fallback_block);
            });
            n_random = list.len();
            for (p, rid) in list {
                random_tick(&mut tk, p, rid);
            }
        }
        // 着いた落ちるブロックを置く（mobs/falling.rs → fall.rs）
        fall::land_all(&mut tk);
        // 3. 隣の変化（このあいだに変わったもの全部。上限を超えた分は次へ）
        if !self.read_changes {
            self.read_changes = true;
            read_changes(&mut self.pending, tk.sh, w.dim);
        }
        self.pending.extend(w.take_changes());
        let n = self.pending.len().min(CHANGE_CAP);
        let batch: Vec<Change> = self.pending.drain(..n).collect();
        let n_changes = batch.len();
        neighbour_updates(&mut tk, &batch);
        tk.flush();
        let sets = tk.n_set;
        drop(tk);
        let us = t0.elapsed().as_micros();
        let st = &mut self.stat;
        st.ticks += 1;
        st.max_us = st.max_us.max(us);
        st.sum_us += us;
        st.sched += n_sched;
        st.random += n_random;
        st.changes += n_changes;
        st.sets += sets;
        if now % 20 == 0 {
            if std::env::var_os("KARO_TICK_STATS").is_some() && (st.sched + st.changes + st.sets > 0 || st.max_us > 2000) {
                eprintln!(
                    "ブロックの更新: 20 tick で 最大 {}µs 平均 {}µs・予約 {}（残り {}）・ランダム {}・変化 {}（残り {}）・置き換え {}",
                    st.max_us,
                    st.sum_us / st.ticks.max(1) as u128,
                    st.sched,
                    self.q.len,
                    st.random,
                    st.changes,
                    self.pending.len(),
                    st.sets
                );
            }
            self.stat = Stat::default();
        }
    }

    /// 止めるとき: 着いた落ちるブロックを置く・アイテムにする（この次元の分。mobs/falling.rs の finish_step のあと）
    pub fn settle(&mut self, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, ents: &mut Entities, rng: &mut Rng) {
        let Some(w) = shared.world() else { return };
        let mut tk = Tk::new(shared, w, sessions, out, ents, rng, &mut self.q, self.now);
        fall::land_all(&mut tk);
        tk.flush();
    }

    fn load_chunk(&mut self, shared: &Shared, w: &KwfWorld, c: (i32, i32)) {
        self.loaded.insert(c);
        let pos = crate::world::bedrock::ChunkPos { x: c.0, z: c.1, dim: w.dim };
        let Some(raw) = w.chunk_record(pos, save::TAG_PENDING_TICKS, &shared.blocks, shared.fallback_block) else { return };
        let (mine, foreign) = save::decode(&raw, shared);
        let k = kind::kinds(shared);
        let n = mine.len();
        for (p, rid, delay) in mine {
            if save::falls(k, rid) {
                self.q.fall_later(p, rid);
            } else if save::handled(k, rid) {
                self.q.schedule(p, rid, self.now, delay);
            }
        }
        if !foreign.is_empty() {
            self.foreign.insert(c, foreign);
        }
        if std::env::var_os("KARO_DEBUG").is_some() {
            eprintln!("ブロックの更新: チャンク {c:?} の予約 {n} 件を読んだ");
        }
    }

    /// 予約の変わったチャンクへ PendingTicks を書く（ワールドの保存の前に）。
    pub fn save(&mut self, shared: &Shared, w: &KwfWorld) {
        if self.q.dirty.is_empty() {
            return;
        }
        let dirty: Vec<(i32, i32)> = self.q.dirty.drain().collect();
        for &c in &dirty {
            if !self.loaded.contains(&c) {
                self.load_chunk(shared, w, c);
            }
        }
        let by = self.q.by_chunk(self.now);
        let mut n = 0;
        for c in dirty {
            let mine = by.get(&c).map(|v| v.as_slice()).unwrap_or(&[]);
            let foreign = self.foreign.get(&c).map(|v| v.as_slice()).unwrap_or(&[]);
            let rec = save::encode(mine, foreign, self.now, shared);
            let pos = crate::world::bedrock::ChunkPos { x: c.0, z: c.1, dim: w.dim };
            w.set_chunk_record(pos, save::TAG_PENDING_TICKS, rec, &shared.blocks, shared.fallback_block);
            n += mine.len();
        }
        if std::env::var_os("KARO_DEBUG").is_some() {
            eprintln!("ブロックの更新: 予約 {n} 件をチャンクへ書いた");
        }
    }
}

/// プレイヤーの周りの tick-distance のチャンク（円）。
fn near_chunks(sessions: &HashMap<ConnId, Session>, r: i32) -> Vec<(i32, i32)> {
    let d = crate::game::dim::current();
    // 12/12: 毎 tick 全員のまわりを集めて並べ直していた（散らばった 200 人で 1 万チャンク）。人がチャンクをまたいだ分だけ足し引きする
    thread_local! {
        static NEAR: std::cell::RefCell<Vec<crate::game::regions::NearIndex>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    let slot = crate::game::dim::idx(d);
    NEAR.with(|n| {
        let mut n = n.borrow_mut();
        while n.len() <= slot {
            n.push(Default::default());
        }
        n[slot].update(sessions, d, r, 0);
        n[slot].sorted().clone()
    })
}

/// プレイヤーの近く＋/tickingarea のチャンク
fn ticking_chunks(sessions: &HashMap<ConnId, Session>, shared: &Shared, r: i32) -> Vec<(i32, i32)> {
    let mut v = near_chunks(sessions, r);
    // /tickingarea（今の次元）
    let t = shared.ws.ticking_in(crate::game::dim::current());
    if !t.is_empty() {
        let have: HashSet<(i32, i32)> = v.iter().copied().collect();
        v.extend(t.iter().copied().filter(|c| !have.contains(c)));
        v.sort();
    }
    v
}

use crate::script::kevents_blocks::{FIRE as KB_FIRE, FLUID as KB_FLUID};

/// karo.blockChange の原因（予約・ランダム tick の種類から。script/kevents_blocks.rs）
fn cause_of(k: K) -> u8 {
    use crate::script::kevents_blocks as kb;
    match k {
        K::Liquid { .. } => kb::FLUID,
        K::Fire | K::SoulFire => kb::FIRE,
        K::Crop { .. } | K::Stem { .. } | K::Cane | K::Cactus | K::Bamboo | K::BambooSapling | K::Kelp | K::Wart | K::Cocoa | K::Berry | K::Sapling(_) | K::Grass | K::Mycelium | K::Vine | K::Mushroom | K::ChorusFlower | K::Propagule => kb::GROW,
        K::Leaves => kb::LEAF_DECAY,
        K::Ice | K::FrostedIce | K::Snow => kb::MELT,
        _ => kb::NONE,
    }
}

/// 予約 tick（その位置のブロックが予約したときと同じなら動かす）。
fn scheduled(tk: &mut Tk, p: [i32; 3], rid: u32) {
    let (a, b) = tk.layers(p);
    let r = if a == rid {
        a
    } else if b == rid && tk.k.liq(b).is_some() {
        b
    } else {
        return;
    };
    tk.kc = cause_of(tk.info(r).k);
    if r == a && tk.info(a).k == K::Bubble {
        bubble::scheduled(tk, p, a);
        if tk.get(p) != a {
            return;
        }
    }
    // 2 層目の無い昆布・海草は水源として隣へ流れる（wet_plant_neighbour が予約した tick）
    if r == a && b == tk.k.air && tk.always_wet(a) {
        tk.kc = KB_FLUID;
        liquid::wet_plant(tk, p);
        return;
    }
    match tk.info(r).k {
        K::Liquid { .. } => liquid::scheduled(tk, p, r),
        K::Fire | K::SoulFire => nature::fire_tick(tk, p, r),
        K::Cauldron => cauldron::rain_tick(tk, p, r),
        K::Sulfur => sulfur::scheduled(tk, p, r),
        K::FrostedIce => frost::scheduled(tk, p, r),
        K::Coral(_) => nature::coral_dies(tk, p, r),
        K::Dripleaf => dripleaf::scheduled(tk, p, r),
        K::Eyeblossom => plants::eyeblossom(tk, p, r),
        K::Ghast => plants::ghast_step(tk, p, r),
        K::Falling | K::Powder(_) | K::Snow => fall::again(tk, p, r),
        _ => {}
    }
}

/// ランダム tick。
fn random_tick(tk: &mut Tk, p: [i32; 3], rid: u32) {
    if tk.get(p) != rid {
        return;
    }
    // 溶岩のランダム tick は周りに火をつける（Fire）
    tk.kc = match tk.info(rid).k {
        K::Liquid { .. } => KB_FIRE,
        k => cause_of(k),
    };
    match tk.info(rid).k {
        K::Crop { .. } => grow::crop_random(tk, p, rid),
        K::Pitcher => grow::pitcher_random(tk, p, rid),
        K::Stem { melon } => grow::stem_random(tk, p, rid, melon),
        K::Cane => grow::cane_random(tk, p, rid),
        K::Cactus => grow::cactus_random(tk, p, rid),
        K::Bamboo => grow::bamboo_random(tk, p, rid),
        K::BambooSapling => grow::bamboo_sapling_random(tk, p, rid),
        K::Kelp => grow::kelp_random(tk, p, rid),
        K::Wart => grow::wart_random(tk, p, rid),
        K::Cocoa => grow::cocoa_random(tk, p, rid),
        K::Berry => grow::berry_random(tk, p, rid),
        K::Tendril { up } => grow::tendril_random(tk, p, rid, up),
        K::Sapling(t) => grow::sapling_random(tk, p, rid, t),
        K::Grass | K::Mycelium => nature::grass_random(tk, p, rid),
        K::Leaves => nature::leaves_random(tk, p, rid),
        K::Ice => nature::ice_random(tk, p),
        // 予約を失った薄氷（読み込み直しなど）もいつかとける
        K::FrostedIce => frost::wake(tk, p, rid),
        K::Snow => nature::snow_random(tk, p),
        K::Fire | K::SoulFire => nature::fire_tick(tk, p, rid),
        K::Farmland => nature::farmland_random(tk, p, rid),
        // 光っているレッドストーン鉱石は、ランダム tick で消える
        K::LitOre(unlit) => {
            tk.set(p, unlit);
        }
        K::Vine => nature::vine_random(tk, p, rid),
        K::Icicle => nature::icicle_random(tk, p, rid),
        K::Dripstone => nature::dripstone_random(tk, p, rid),
        K::Cauldron => cauldron::arm(tk, p, rid),
        K::Budding => grow::budding_random(tk, p, rid),
        K::Mushroom => plants::mushroom_random(tk, p, rid),
        K::ChorusFlower => plants::chorus_random(tk, p, rid),
        K::Nylium => nature::nylium_random(tk, p),
        K::Eyeblossom => plants::eyeblossom(tk, p, rid),
        K::Turtle => plants::turtle_random(tk, p, rid),
        K::Heart => plants::heart(tk, p, rid),
        K::Ghast => plants::ghast_arm(tk, p, rid),
        K::Propagule => plants::propagule_random(tk, p, rid),
        K::Sulfur => sulfur::random(tk, p, rid),
        K::Portal => portal::random(tk, p),
        K::Liquid { t: kind::Liq::Lava, .. } => nature::lava_random(tk, p),
        // 銅の錆び（copper.rs）
        _ if tk.info(rid).random => copper::random_tick(tk, p, rid),
        _ => {}
    }
}

/// 変わった位置の後始末（水を含むブロック）と、その位置と周り 6 つへの知らせ。
fn neighbour_updates(tk: &mut Tk, batch: &[Change]) {
    if batch.is_empty() {
        return;
    }
    // その位置が変わった: 2 層目の水を動かす・消す・入れる（dragonfly の setBlock の液体の扱い）
    let trace = std::env::var_os("KARO_TICK_TRACE").is_some();
    tk.kc = 0;
    // コマンドの後で形を計算し直した塀・鉄格子など（cmd_blocks::reshape_changes）のうち、この組に入っている物
    BATCH_RESHAPED.with(|r| {
        let mut r = r.borrow_mut();
        r.clear();
        let mut g = CMD_RESHAPED.lock().unwrap();
        if let Some(set) = g.as_mut().filter(|s| !s.is_empty()) {
            for c in batch {
                if set.remove(&(tk.w.dim, c.pos)) {
                    r.insert(c.pos);
                }
            }
        }
    });
    for c in batch {
        if c.layer == 0 {
            if trace {
                let b = &tk.sh.blocks;
                let now = tk.get(c.pos);
                eprintln!("ブロックの更新: {:?} {} -> {}", c.pos, crate::game::blocks::state::short(b, c.old), crate::game::blocks::state::short(b, now));
            }
            displace(tk, c);
            // 原木・葉が無くなった: 周りの葉に「消えるか確かめる」印
            nature::on_removed(tk, c.pos, c.old);
        }
    }
    // 知らせる位置（同じ位置は 1 回。自分自身が変わったものを先に）
    let mut targets: HashMap<[i32; 3], [i32; 3]> = HashMap::with_capacity(batch.len() * 4);
    for c in batch {
        targets.insert(c.pos, c.pos);
    }
    for c in batch {
        for f in FACES {
            targets.entry(add(c.pos, f)).or_insert(c.pos);
        }
    }
    let mut list: Vec<([i32; 3], [i32; 3])> = targets.into_iter().collect();
    // 同じ高さでは、変わった物自身を後に見る（支えの無いドア・壁の看板・ツツジをサボテンの隣に置くと、落ちる前にサボテンが壊れる。
    // BDS 1.26.70.3 12/23・bp/KaroSmA で 12 回とも。前はハッシュの順で決まっていなかった）
    list.sort_by_key(|(p, c)| (p[0] >> 4, p[2] >> 4, p[1], p == c));
    // まとめて読んで、動くものだけ残す
    let ps: Vec<[i32; 3]> = list.iter().map(|x| x.0).collect();
    let mut ls = vec![(0u32, 0u32); ps.len()];
    let s = tk.sh;
    tk.w.layers_many(&ps, &mut ls, &s.blocks, s.air, s.fallback_block);
    // 同じ高さではサボテンを先に見る（隣の隣のドアが先に落ちると、連れて落ちたドアを見る前にサボテンが残った。
    // BDS 1.26.70.3・bp/Tickfa「棘」: ドア・壁の看板・ツツジ・コーラスの花は、支えが無くてもサボテンを壊す）
    let mut order: Vec<usize> = (0..list.len()).collect();
    let cactus = |i: usize| tk.info(ls[i].0).k == K::Cactus;
    if order.iter().any(|&i| cactus(i)) {
        order.sort_by_key(|&i| {
            let (p, c) = list[i];
            (p[0] >> 4, p[2] >> 4, p[1], p == c || !cactus(i))
        });
    }
    // ピストンに関わる変化（砂の落ち始めに使う）: 着いた所・頭の縮んだ所。同じブロックが続くことが多いので、名前は変わった時だけ引く
    let mut piston: HashMap<[i32; 3], fall::Old> = HashMap::new();
    let mut last = (u32::MAX, None);
    for c in batch.iter().filter(|c| c.layer == 0 && c.old != tk.k.air) {
        if c.old != last.0 {
            last = (c.old, fall::Old::of(crate::game::blocks::state::short(&tk.sh.blocks, c.old)));
        }
        if let Some(o) = last.1 {
            piston.insert(c.pos, o);
        }
    }
    for i in order {
        let ((q, changed), (a, b)) = (list[i], ls[i]);
        let ia = tk.info(a);
        let reacts = ia.k != K::None || !ia.full || b != tk.k.air;
        if !reacts || a == tk.k.air && b == tk.k.air {
            continue;
        }
        tk.cache.entry(q).or_insert((a, b));
        tk.fall_wait = match ia.k {
            K::Falling | K::Powder(_) => fall::wait(tk, q, changed, piston.get(&changed).copied()),
            // 宙に置いた雪の層も 1 tick 後（bp/KaroFb2）
            K::Snow if q == changed => 1,
            _ => 0,
        };
        neighbour(tk, q, changed);
    }
    tk.fall_wait = 0;
    drop_marks(tk.w.dim, batch.iter().map(|c| c.pos));
}

/// 昆布・海草・泡の柱を、水ごと空にした位置（displace が水を戻さないように）
static DRIED: std::sync::Mutex<Vec<(i32, [i32; 3])>> = std::sync::Mutex::new(Vec::new());

pub fn mark_dried(dim: i32, p: [i32; 3]) {
    let mut g = DRIED.lock().unwrap();
    if g.len() < 4096 {
        g.push((dim, p));
    }
}

fn take_dried(dim: i32, p: [i32; 3]) -> bool {
    let mut g = DRIED.lock().unwrap();
    let n = g.len();
    g.retain(|x| *x != (dim, p));
    g.len() != n
}

fn displace(tk: &mut Tk, c: &Change) {
    let p = c.pos;
    let (a, b) = tk.layers(p);
    let air = tk.k.air;
    if a == UNLOADED {
        return;
    }
    if a == air {
        if tk.k.liq(b).is_some() {
            // 水を含むブロックが壊れた: 水を 1 層目へ
            tk.set_l(p, 0, b);
            tk.set_l(p, 1, air);
        } else if take_dried(tk.w.dim, p) {
            // スポンジが水ごと吸った・泡の柱をバケツですくった
        } else if b == air && c.old != air && c.old != UNLOADED && tk.always_wet(c.old) {
            // 2 層目の無い昆布・海草が壊れた: 水源が残る（BDS 1.26.70.3: 切った昆布の上は kelp → water で送られた）
            let w = tk.k.liquid_rid(kind::Liq::Water, 8, false, true);
            tk.set_l(p, 0, w);
        }
        return;
    }
    if tk.k.liq(a).is_some() {
        if b != air {
            tk.set_l(p, 1, air);
        }
        return;
    }
    let ia = tk.info(a);
    if ia.disp == 0 {
        if b != air {
            tk.set_l(p, 1, air);
        }
    } else if b == air && tk.always_wet(a) {
        // 昆布・海草（いつも水の中）を水の中に置いた・伸びた: 2 層目に水源を入れる。サーバーはこのマスを前から水源と見ている
        // （Tk::liquid）が、2 層目が空のままだと統合版のクライアントは水の外として描き（水中にボタンを置いたときの空気の膜）、
        // 泳げない（12/21 Earth 8182,-677 の運営の報告）。BDS のころの昆布は 2 層目に水源を持っていた（同じ場所の記録 39 マス）。
        // 12/14 の f7e4bf04 は、BDS が伸びた昆布の UpdateBlock を 1 層目だけ送ることから 2 層目を外していたが、保存は水入り。
        if tk.k.liq(c.old).is_some_and(|(t, ..)| t == kind::Liq::Water) {
            let w = tk.k.liquid_rid(kind::Liq::Water, 8, false, true);
            tk.set_l(p, 1, w);
        }
    } else if b == air {
        // 水の中に置いた: 前の水を 2 層目へ
        if let Some((t, depth, falling, _)) = tk.k.liq(c.old) {
            if liquid::can_displace(ia, t, depth, falling) {
                tk.set_l(p, 1, c.old);
            }
        }
    }
}

/// コマンド（setblock・fill・clone）で置いた位置。置いた時点ではそのブロック自身の支えを確かめない
/// （BDS 1.26.70.3: 支えの無いレバー・洞窟のツタ・ボタンを setblock しても、隣が変わるまで残る。12/10 tools/use-cmp/touch.py）
static CMD_PLACED: std::sync::Mutex<Option<HashSet<(i32, [i32; 3])>>> = std::sync::Mutex::new(None);

/// そのうち、同じコマンドで 6 方向の隣が変わらなかった位置（静かな水が流れ出さない。neighbour の water の所）
static CMD_ALONE: std::sync::Mutex<Option<HashSet<(i32, [i32; 3])>>> = std::sync::Mutex::new(None);

pub fn mark_cmd_placed(dim: i32, ps: impl Iterator<Item = [i32; 3]>) {
    let ps: Vec<[i32; 3]> = ps.collect();
    let mine: HashSet<[i32; 3]> = ps.iter().copied().collect();
    let alone = ps.iter().copied().filter(|p| !SIDES.iter().any(|d| mine.contains(&[p[0] + d[0], p[1] + d[1], p[2] + d[2]])));
    {
        let mut g = CMD_ALONE.lock().unwrap();
        let set = g.get_or_insert_with(HashSet::new);
        if set.len() > 200_000 {
            set.clear();
        }
        set.extend(alone.map(|p| (dim, p)));
    }
    let mut g = CMD_PLACED.lock().unwrap();
    let set = g.get_or_insert_with(HashSet::new);
    // 読み込まれていない所に置いた分が残り続けないように
    if set.len() > 200_000 {
        set.clear();
    }
    set.extend(ps.into_iter().map(|p| (dim, p)));
}

/// スクリプトで置いた位置 → そのあと同じ組の中でスクリプトが変えた隣（無ければ None）。
/// 置いたあとに隣が変わった物は支えを見る（BDS 1.26.70.3 12/23・bp/KaroRgA: 石の上に置いて同じ tick に下の石を消す・宙に置いて
/// 隣に石を置くと、カーペット・レール・感圧板・はしご・小麦・草・サボテン・看板・ドアなど全部壊れた。隣を先に置いた場面は残った）
static SCRIPT_PLACED: std::sync::Mutex<Option<HashMap<(i32, [i32; 3]), Option<[i32; 3]>>>> = std::sync::Mutex::new(None);

fn take_script_placed(dim: i32, p: [i32; 3]) -> Option<Option<[i32; 3]>> {
    SCRIPT_PLACED.lock().unwrap().as_mut().filter(|s| !s.is_empty()).and_then(|s| s.remove(&(dim, p)))
}

/// スクリプト（setPermutation・setType）で 1 つ置いた位置。コマンドと同じく、置いた物自身の支えは隣が変わるまで見ない
/// （BDS 1.26.70.3 12/22: 石の上に置いた麦・苗木・サボテンなど 109 通りが残った。前は置いてすぐ壊れていた）。
/// 液体は SCRIPT_ALONE で見る
pub fn mark_script_placed(dim: i32, p: [i32; 3]) {
    let mut g = CMD_PLACED.lock().unwrap();
    let set = g.get_or_insert_with(HashSet::new);
    if set.len() > 200_000 {
        set.clear();
    }
    set.insert((dim, p));
    drop(g);
    {
        let mut g = SCRIPT_PLACED.lock().unwrap();
        let map = g.get_or_insert_with(HashMap::new);
        if map.len() > 200_000 {
            map.clear();
        }
        for d in SIDES {
            if let Some(v) = map.get_mut(&(dim, [p[0] + d[0], p[1] + d[1], p[2] + d[2]])) {
                *v = Some(p);
            }
        }
        map.insert((dim, p), None);
    }
    let mut g = SCRIPT_ALONE.lock().unwrap();
    let set = g.get_or_insert_with(HashSet::new);
    if set.len() > 200_000 {
        set.clear();
    }
    for d in SIDES {
        set.remove(&(dim, [p[0] + d[0], p[1] + d[1], p[2] + d[2]]));
    }
    set.insert((dim, p));
}

/// 変化を片付けた位置の「コマンド・スクリプトが置いた」印を消す。空気・石など動かない物は neighbour まで来ないので印が残り、
/// あとで人がそこへバケツで入れた水・溶岩が「置いただけの静かな液体」と扱われて流れなかった（BDS 1.26.70.3 12/23・gt-ops/OpRg:
/// setType("air")・/setblock air・スクリプトが置いた石を掘った所の 3 通りとも、水 37 マス・溶岩 13 マスに広がる）
fn drop_marks(dim: i32, ps: impl Iterator<Item = [i32; 3]> + Clone) {
    for m in [&CMD_PLACED, &CMD_ALONE, &SCRIPT_ALONE] {
        if let Some(s) = m.lock().unwrap().as_mut().filter(|s| !s.is_empty()) {
            for p in ps.clone() {
                s.remove(&(dim, p));
            }
        }
    }
    if let Some(s) = SCRIPT_PLACED.lock().unwrap().as_mut().filter(|s| !s.is_empty()) {
        for p in ps {
            s.remove(&(dim, p));
        }
    }
}

const SIDES: [[i32; 3]; 6] = [[1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0], [0, 0, 1], [0, 0, -1]];

/// コマンドのあとで形を計算し直した位置（cmd_blocks::reshape_changes。塀・鉄格子・板ガラス・柵）。
/// コマンドで置いたブロック自身は確かめないが、そのせいで隣の塀などの形が変わったときは、その変化を隣の変化として受け取る
/// （BDS 1.26.70.3: 3 つ並べた塀の真ん中の上に setblock した足場は、下の塀が tall に変わったのを受けて stability_check が 1 になった。
/// tools/use-cmp/wallzp/genwall2.py の top_scaffolding。前は塀を tick で直していたので、その変化が別の組で届いていた）
static CMD_RESHAPED: std::sync::Mutex<Option<HashSet<(i32, [i32; 3])>>> = std::sync::Mutex::new(None);

thread_local! {
    static BATCH_RESHAPED: std::cell::RefCell<HashSet<[i32; 3]>> = std::cell::RefCell::new(HashSet::new());
}

pub fn mark_cmd_reshaped(dim: i32, ps: impl Iterator<Item = [i32; 3]>) {
    let mut g = CMD_RESHAPED.lock().unwrap();
    let set = g.get_or_insert_with(HashSet::new);
    if set.len() > 200_000 {
        set.clear();
    }
    set.extend(ps.map(|p| (dim, p)));
}

/// スクリプトが置いたあと、隣にスクリプトが何も置いていない位置
static SCRIPT_ALONE: std::sync::Mutex<Option<HashSet<(i32, [i32; 3])>>> = std::sync::Mutex::new(None);

fn take_script_alone(dim: i32, p: [i32; 3]) -> bool {
    SCRIPT_ALONE.lock().unwrap().as_mut().is_some_and(|s| !s.is_empty() && s.remove(&(dim, p)))
}

fn take_cmd_placed(dim: i32, p: [i32; 3]) -> bool {
    CMD_PLACED.lock().unwrap().as_mut().is_some_and(|s| !s.is_empty() && s.remove(&(dim, p)))
}

fn take_cmd_alone(dim: i32, p: [i32; 3]) -> bool {
    CMD_ALONE.lock().unwrap().as_mut().is_some_and(|s| !s.is_empty() && s.remove(&(dim, p)))
}

/// 隣が変わった（dragonfly の NeighbourUpdateTick）。
fn neighbour(tk: &mut Tk, q: [i32; 3], mut changed: [i32; 3]) {
    if q == changed {
        let r = tk.get(q);
        if r != UNLOADED && tk.info(r).k == K::Cauldron {
            cauldron::arm(tk, q, r);
        }
    }
    let (a, b) = tk.layers(q);
    let ia = tk.info(a);
    let mut support = !ia.full && a != tk.k.air && a != UNLOADED;
    // 隣の変化で壊れる・形が変わるのは原因に入れない（液体・火だけ）
    tk.kc = match ia.k {
        K::Liquid { .. } => KB_FLUID,
        K::Fire | K::SoulFire => KB_FIRE,
        _ => 0,
    };
    // コマンドで置いたばかりのブロック自身: 液体・落ちる物・粉だけ動かす（支えや育ち方の確かめはしない）
    if q == changed && take_cmd_placed(tk.w.dim, q) {
        if let Some(n) = BATCH_RESHAPED.with(|r| {
            let r = r.borrow();
            FACES.iter().map(|f| add(q, *f)).find(|n| r.contains(n))
        }) {
            take_cmd_alone(tk.w.dim, q);
            return neighbour(tk, q, n);
        }
        // 静かな水（water）は、同じコマンドで隣が変わらなければ流れ出さない。あとで隣が変わったら流れる（BDS 1.26.70.3:
        // setblock の water は宙に置いて 6 秒そのまま、隣に石を置くと流れ出した。flowing_water は置いてすぐ流れた。
        // lava も同じ。前は「すぐ流れた」としていたが、12/22 の bp/Tickmx・Tickbb では床・宙・柱の上の 3 通りとも 60〜100 tick そのまま、隣に石を置いて 30 tick 後に流れた。
        // fill で 2 つ並べた water は互いが隣の変化になって流れた。tools/eye-water/water.py）
        let alone = take_cmd_alone(tk.w.dim, q);
        // スクリプトが置いた静かな水・溶岩は、あとで隣が変わるまで流れない（BDS 1.26.70.3 12/22・bp/Tickfl: 石の溝の端に置いた
        // water・lava は 420 tick そのまま。置いたあとに隣へ石を置いた場面は流れた）。固まるか・凍るかだけは見る
        if take_script_alone(tk.w.dim, q) && matches!(ia.k, K::Liquid { still: true, .. }) {
            liquid::settle(tk, q, a);
            return;
        }
        if alone && matches!(ia.k, K::Liquid { still: true, .. }) {
            liquid::settle(tk, q, a);
            return;
        }
        // スクリプトが置いた物: あとで隣が変わったか、置いた時点でも支えを見る物（ボタン・レール・向きの決まったたいまつ）なら、
        // ふつうの隣の変化として扱う。レバーはどちらでも残る（BDS 1.26.70.3 12/23・bp/KaroRgA）
        let script = take_script_placed(tk.w.dim, q);
        let checks = script.is_some_and(|later| {
            let name = crate::game::blocks::state::name(&tk.sh.blocks, a);
            let n = name.strip_prefix("minecraft:").unwrap_or(name);
            // 壁のサンゴも（BDS 1.26.70.3 12/23・bp/KaroSmB: 支えの無い壁の扇はその場で消えた。死んだ扇は残る）
            let on_place = n.ends_with("_button") || n.ends_with("coral_wall_fan") && !n.starts_with("dead_") || n == "rail" || n.ends_with("_rail") || n.ends_with("torch") && crate::game::blocks::state::get_s(&tk.sh.blocks, a, "torch_facing_direction") != Some("unknown");
            n != "lever" && !matches!(ia.k, K::Fire | K::SoulFire) && (later.is_some() || on_place)
        });
        if checks {
            // 足場は自分の変化として確かめる（隣の足場がまだ確かめていないと見送るため。scaffold.rs）
            if let Some(n) = script.flatten().filter(|_| crate::game::blocks::state::name(&tk.sh.blocks, a) != "minecraft:scaffolding") {
                changed = n;
            }
        }
        if !checks && !matches!(ia.k, K::Liquid { .. } | K::Falling | K::Powder(_) | K::Sulfur | K::Coral(true) | K::Sponge | K::Ghast | K::Snow | K::Heart | K::Eyeblossom | K::FrostedIce) {
            // コマンドで置いた火が黒曜石の枠の中ならネザーゲートを開く（BDS 1.26.70.3: setblock fire で開いた）
            if matches!(ia.k, K::Fire) && !use_item::light_portal(tk, q) && tk.get(q) == a {
                // 置いた火も燃え広がり、いつか消える（BDS 1.26.70.3 12/22: 石の上の火は 300 tick で 4 割・800 tick で全部消えた。
                // 前は予約を入れず、たまに来るランダム tick でしか動かなかった＝燃え方が 5 倍ほど遅かった）
                nature::fire_placed(tk, q, a);
            }
            if ia.k == K::SoulFire {
                nature::fire_neighbour(tk, q, changed, a);
            }
            if let Some((_, ..)) = tk.k.liq(b) {
                if tk.get(q) == a && tk.layers(q).1 == b {
                    liquid::neighbour(tk, q, b);
                }
            }
            // 向きの決まっていないたいまつは、置いたときに向きが決まる
            if crate::game::blocks::state::get_s(&tk.sh.blocks, a, "torch_facing_direction") == Some("unknown") {
                tk.support(q, changed);
            } else if script.is_some() {
                // スクリプトで置いた柵・塀・板ガラス・格子・柵のゲート・階段の角は、置いた時点で隣とつながる（BDS 1.26.70.3 12/23・bp/KaroSup。
                // 支えの要らない物なので、壊れることはない。コマンドの分は cmd_blocks::reshape_changes）
                let n = crate::game::blocks::state::short(&tk.sh.blocks, a);
                let has = |k| crate::game::blocks::state::has(&tk.sh.blocks, a, k);
                if matches!(n, "chorus_plant" | "trip_wire") {
                    // コーラスの茎も置いた時点で隣とつながる（BDS 1.26.70.3 12/25・bp/KaroShpA。支えは、隣が変わった時に見る）
                    let d = crate::game::blocks::place::Ctx::new(tk.sh).map_or(a, |c| crate::game::blocks::place::derive(&c, q, a));
                    if d != a {
                        tk.set(q, d);
                    }
                } else if n == "fence" || n.ends_with("_fence") || n.ends_with("fence_gate") || has("wall_post_bit") || has("minecraft:corner") || has("minecraft:connection_north") && !matches!(n, "fire" | "soul_fire") {
                    tk.support(q, changed);
                }
            }
            return;
        }
    }
    match ia.k {
        K::Liquid { t, .. } => {
            liquid::neighbour(tk, q, a);
            if t == kind::Liq::Lava {
                nature::lava_neighbour(tk, q);
            } else {
                bubble::water_neighbour(tk, q, changed);
            }
            support = false;
        }
        K::Falling => {
            if fall::neighbour(tk, q, a) {
                return;
            }
        }
        // 雪の層も下が無くなると落ちる（BDS 1.26.70.3 12/22・bp/Tickph: 宙に置いた雪は falling_block になって落ち、床に積もった）
        // 載っていられる床（海草・落ち葉・ヒカリゴケなど、体の通る物も）なら落ちない（12/23・bp/KaroSmF）
        K::Snow => {
            if !fall::snow_stays(tk, q, a) && fall::neighbour(tk, q, a) {
                return;
            }
        }
        K::Heart => plants::heart(tk, q, a),
        // 置いた薄氷（setblock・スクリプトも）にとける予約を入れる（BDS 1.26.70.3 12/23・bp/KaroB2fs）
        K::FrostedIce if q == changed => frost::wake(tk, q, a),
        // 置いたとき、時刻に合わなければ少しあとに開く・閉じる（BDS 1.26.70.3 12/22・bp/Ticknt3: 夜に置いた閉じた花 9 本が 4 tick 後に開いた）
        K::Eyeblossom if q == changed => tk.schedule_once(q, a, 4),
        K::Powder(c) => {
            if fall::powder(tk, q, a, c) {
                return;
            }
        }
        K::Farmland | K::Path => nature::farmland_neighbour(tk, q),
        // 水が無くなったサンゴ: 草は 4 tick・ブロックは 40 tick あとに死ぬ。扇は死なない
        K::Coral(true) => nature::coral_dry(tk, q, a),
        K::Coral(false) if !crate::game::blocks::state::short(&tk.sh.blocks, a).ends_with("_fan") => {
            nature::coral_plant(tk, q, a);
            support = false;
        }
        K::Fire | K::SoulFire => {
            nature::fire_neighbour(tk, q, changed, a);
            support = false;
        }
        K::Cactus => {
            grow::cactus_neighbour(tk, q);
            support = false;
        }
        K::Kelp => {
            grow::kelp_neighbour(tk, q, changed, a);
            support = false;
        }
        K::Bamboo | K::BambooSapling => {
            grow::bamboo_neighbour(tk, q);
            support = false;
        }
        K::Cocoa => {
            grow::cocoa_neighbour(tk, q, a);
            support = false;
        }
        K::Stem { melon } => grow::stem_neighbour(tk, q, a, melon),
        K::Berry => {
            grow::berry_neighbour(tk, q);
            support = false;
        }
        K::Tendril { up } => {
            grow::tendril_neighbour(tk, q, a, up);
            support = false;
        }
        K::Scaffold => {
            scaffold::neighbour(tk, q, a, changed);
            support = false;
        }
        // 置いた時も（q == changed）。BDS は setblock で置いた硫黄もすぐ状態を決める
        K::Sulfur => sulfur::neighbour(tk, q, a),
        K::Bubble => bubble::neighbour(tk, q, a),
        K::Sponge => plants::sponge(tk, q),
        K::Ghast => plants::ghast_arm(tk, q, a),
        _ => {}
    }
    // 2 層目の無い昆布・海草（BDS が作った海のもの）も水源として隣へ流れる。
    // BDS 1.26.70.3 で確かめた（ticket-ops/incident-1588/water/t1 gen3）: 水の中に setblock した昆布 2 本・海草 2 本の間のガラスを
    // 空気にすると、間は水源になった。KDS は昆布・海草を「水の中」と見るだけで流れを出さず、間が空気のまま残った（#1588 の調べで見つけた）
    if b == tk.k.air && tk.always_wet(a) && tk.get(q) == a {
        tk.schedule(q, a, liquid::delay(kind::Liq::Water));
    }
    if let Some((t, ..)) = tk.k.liq(b) {
        if tk.get(q) == a && tk.layers(q).1 == b {
            let _ = t;
            tk.kc = KB_FLUID;
            liquid::neighbour(tk, q, b);
        }
    }
    if support && tk.get(q) == a {
        tk.support(q, changed);
    }
}

/// 止める前に（main から）: 予約をチャンクへ書く。
pub fn flush_all(t: &mut Ticker, shared: &Shared) {
    if let Some(w) = shared.world() {
        // 残っている変化の分も予約にしておく（水を含むブロックは今は扱わない）
        let ch = w.take_changes();
        t.pending.extend(ch);
        let k = kind::kinds(shared);
        let mut extra = vec![];
        for c in t.pending.iter() {
            for f in std::iter::once([0, 0, 0]).chain(FACES) {
                let q = add(c.pos, f);
                if let Some((a, b)) = w.layers_at(q, &shared.blocks, shared.air, shared.fallback_block) {
                    for r in [a, b] {
                        if let Some((lt, ..)) = k.liq(r) {
                            extra.push((q, r, liquid::delay(lt)));
                        }
                    }
                }
            }
        }
        for (q, r, d) in extra {
            t.q.schedule(q, r, t.now, d);
        }
        write_changes(t, shared, w.dim);
        t.pending.clear();
        t.save(shared, w);
    }
}

/// 残りの変化のファイル名（次元ごと。redstone.txt と同じ所）
fn changes_name(d: i32) -> String {
    match crate::game::dim::idx(d) {
        0 => "changes.txt".into(),
        1 => "changes_nether.txt".into(),
        2 => "changes_the_end.txt".into(),
        _ => format!("changes_{d}.txt"),
    }
}

/// 止める・入れ替える時に、まだ隣へ知らせていない変化を書く。
/// 前は捨てていたので、その瞬間に崩れている途中だった物（大きいネザーゲート・支えを失ったブロック）が、崩れ残って浮いていた（12/23 運営）
fn write_changes(t: &Ticker, shared: &Shared, dim: i32) {
    let Some(root) = shared.players_dir.parent() else { return };
    let path = root.join(changes_name(dim));
    // まだ読んでいなければ、前の残りも引き継ぐ（起きてすぐ止めたとき）
    let mut all = VecDeque::new();
    if !t.read_changes {
        read_changes(&mut all, shared, dim);
    }
    all.extend(t.pending.iter().copied());
    if all.is_empty() {
        let _ = std::fs::remove_file(path);
    } else if let Err(e) = crate::config::write_atomic(&path, changes_text(&all).as_bytes()) {
        eprintln!("ブロックの更新: {} に書けない: {e}", path.display());
    }
}

fn changes_text(list: &VecDeque<Change>) -> String {
    use std::fmt::Write;
    let mut s = String::with_capacity(list.len() * 32);
    for c in list {
        let _ = writeln!(s, "{} {} {} {} {}", c.pos[0], c.pos[1], c.pos[2], c.layer, c.old);
    }
    s
}

/// 1 行 = 位置・レイヤー・前のブロック。読めない行は飛ばす
fn parse_changes(s: &str) -> impl Iterator<Item = Change> + '_ {
    s.lines().filter_map(|l| {
        let mut i = l.split(' ');
        let mut n = || i.next()?.parse::<i32>().ok();
        let (pos, layer) = ([n()?, n()?, n()?], n()?);
        Some(Change { pos, old: i.next()?.parse().ok()?, layer: u8::try_from(layer).ok()? })
    })
}

fn read_changes(to: &mut VecDeque<Change>, shared: &Shared, dim: i32) {
    let Some(root) = shared.players_dir.parent() else { return };
    let Ok(s) = std::fs::read_to_string(root.join(changes_name(dim))) else { return };
    let n = to.len();
    // 前の版にしか無いブロックは空気とみなす
    to.extend(parse_changes(&s).map(|c| Change { old: if shared.blocks.by_hash(c.old).is_some() { c.old } else { shared.air }, ..c }));
    eprintln!("ブロックの更新: 止めた時の残り {} 件を読んだ（{}）", to.len() - n, crate::game::dim::name(dim));
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 止めた時に残っていた変化は、書いて読んでも同じ
    #[test]
    fn changes_roundtrip() {
        let v: VecDeque<Change> = [Change { pos: [-1234, 179, -5], old: 4_000_000_000, layer: 0 }, Change { pos: [1, -64, 2], old: 7, layer: 1 }].into();
        let t = changes_text(&v);
        assert_eq!(parse_changes(&t).collect::<VecDeque<_>>(), v);
        assert_eq!(parse_changes("x\n1 2 3\n1 2 3 0 9\n").count(), 1);
    }
    #[test]
    fn queue_order_and_dedupe() {
        let mut q = Queue::default();
        q.schedule([0, 0, 0], 1, 10, 5);
        q.schedule([0, 0, 0], 1, 10, 3); // もっと遅い予約があるので足さない
        q.schedule([1, 0, 0], 1, 10, 1);
        assert_eq!(q.len, 2);
        assert_eq!(q.take_due(11, 10), vec![([1, 0, 0], 1)]);
        assert!(q.take_due(14, 10).is_empty());
        assert_eq!(q.take_due(15, 10), vec![([0, 0, 0], 1)]);
        assert_eq!(q.len, 0);
        // 上限で分ける
        for i in 0..5 {
            q.schedule([i, 0, 0], 2, 20, 1);
        }
        assert_eq!(q.take_due(21, 3).len(), 3);
        assert_eq!(q.take_due(21, 3).len(), 2);
    }

    /// 空気だけのチャンク（y 64〜79）を cxs に置いた世界
    fn air_world(tag: &str, cxs: &[i32]) -> (Shared, std::path::PathBuf) {
        let _ = crate::data::vanilla();
        let mut sh = Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap());
        let root = std::env::temp_dir().join(format!("karo-tick-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("region")).unwrap();
        std::fs::write(root.join("kwf.json"), r#"{"format":"kwf","version":1,"source":"new"}"#).unwrap();
        let w = KwfWorld::open(&root, &sh.blocks).unwrap();
        for &x in cxs {
            assert!(w.install_generated(crate::world::bedrock::ChunkPos { x, z: 0, dim: 0 }, vec![(4, vec![sh.air; 4096], None)], vec![0; 512], &sh.blocks, sh.fallback_block));
        }
        sh.worlds = (0..crate::game::dim::SLOTS).map(|s| w.in_dim(crate::game::dim::of_slot(s))).collect();
        (sh, root)
    }

    /// 1 人だけいる世界で Ticker を回す
    struct Run {
        ss: HashMap<ConnId, Session>,
        out: Outbox,
        ents: Entities,
        rng: Rng,
        now: u64,
    }

    impl Run {
        fn new(x: f32) -> Self {
            let mut s = Session::new(7, [x, 71.62, 8.5]);
            s.state = State::InGame;
            Self { ss: HashMap::from([(1, s)]), out: Outbox::new(), ents: Entities::default(), rng: Rng::seeded(5), now: 0 }
        }
        fn go(&mut self, t: &mut Ticker, sh: &Shared, n: u64) {
            for _ in 0..n {
                self.now += 1;
                t.tick(&mut self.ss, sh, &mut self.out, &mut self.ents, &mut self.rng, self.now);
            }
        }
    }

    /// 下が空いた砂は、人の近くのチャンクでだけ落ちる。遠い分は予約の記録に残り、入れ替えのあとでも、近くに人が来ると落ちる
    #[test]
    fn far_sand_waits_for_someone() {
        let (sh, root) = air_world("far", &[0, 9]);
        let w = sh.world().unwrap();
        let id = |n: &str| sh.blocks.default_of(n).unwrap().network_hash;
        let (sand, stone) = (id("minecraft:sand"), id("minecraft:stone"));
        let set = |p, r| assert!(w.set_block(p, r, &sh.blocks, sh.air, sh.fallback_block));
        let at = |p| w.block_at(p, &sh.blocks, sh.air, sh.fallback_block).unwrap();
        let (near, far) = ([8, 71, 8], [152, 71, 8]);
        for p in [near, far] {
            set(add(p, [0, -1, 0]), stone);
            set(p, sand);
        }
        let (mut t, mut r) = (Ticker::default(), Run::new(8.5));
        r.go(&mut t, &sh, 3);
        assert_eq!((at(near), at(far), r.ents.mobs.falling.len()), (sand, sand, 0), "下に石があれば落ちない");
        for p in [near, far] {
            set(add(p, [0, -1, 0]), sh.air);
        }
        r.go(&mut t, &sh, 3);
        assert_eq!((at(near), at(far), r.ents.mobs.falling.len()), (sh.air, sand, 1), "近い方だけ落ちる");
        t.save(&sh, w);
        // 次の本体: 遠いままなら落ちず、近くに来たら落ちる
        let (mut t, mut r) = (Ticker::default(), Run::new(8.5));
        r.go(&mut t, &sh, 5);
        assert_eq!((at(far), r.ents.mobs.falling.len()), (sand, 0));
        r.ss.get_mut(&1).unwrap().position[0] = 152.5;
        r.go(&mut t, &sh, 5);
        assert_eq!((at(far), r.ents.mobs.falling.len()), (sh.air, 1));
        // 落ちたら予約も消える
        t.save(&sh, w);
        let pos = crate::world::bedrock::ChunkPos { x: 9, z: 0, dim: 0 };
        assert!(w.chunk_record(pos, save::TAG_PENDING_TICKS, &sh.blocks, sh.fallback_block).is_none_or(|x| x.is_empty()));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 落ち始めるまでの tick（BDS 1.26.70.3・bp/KaroFb1）: 宙に置くと 1 遅れ・ピストンで着くと 2・下をピストンで横へ引かれると 3・下へ引かれると 1・下が消えるとその場
    #[test]
    fn sand_waits_like_bds() {
        let (sh, root) = air_world("wait", &[0]);
        let w = sh.world().unwrap();
        let id = |n: &str| sh.blocks.default_of(n).unwrap().network_hash;
        let (sand, stone, moving) = (id("minecraft:sand"), id("minecraft:stone"), id("minecraft:moving_block"));
        let set = |p, r| assert!(w.set_block(p, r, &sh.blocks, sh.air, sh.fallback_block));
        let p = [8, 75, 8];
        let (below, side, under) = (add(p, [0, -1, 0]), add(p, [1, -1, 0]), add(p, [0, -2, 0]));
        for (name, wait, refill) in [("消えた", 0, false), ("置いた", 1, false), ("着いた", 2, false), ("引いた", 3, false), ("引いて次が来た", 99, true), ("下へ引いた", 1, false)] {
            for q in [p, below, side, under] {
                set(q, sh.air);
            }
            let (mut t, mut r) = (Ticker::default(), Run::new(8.5));
            r.go(&mut t, &sh, 5);
            match name {
                "置いた" => set(p, sand),
                "着いた" => {
                    set(p, moving);
                    r.go(&mut t, &sh, 2);
                    set(p, sand);
                }
                _ => {
                    set(below, stone);
                    set(p, sand);
                    r.go(&mut t, &sh, 5);
                    set(below, sh.air);
                    if name.starts_with("引") {
                        set(side, moving);
                    } else if name.starts_with("下へ") {
                        set(under, moving);
                    }
                }
            }
            let mut n = 0;
            for k in 0..8 {
                r.go(&mut t, &sh, 1);
                if refill && k == 1 {
                    set(below, stone);
                }
                if w.block_at(p, &sh.blocks, sh.air, sh.fallback_block) != Some(sand) {
                    break;
                }
                n += 1;
            }
            assert_eq!(n, wait.min(8), "{name}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// いっぺんに支えを失った砂は、1 tick に落とし始める数を抑えて、残りは次の tick から全部落ちる
    #[test]
    fn many_falls_are_spread() {
        let (sh, root) = air_world("many", &[0]);
        let w = sh.world().unwrap();
        let id = |n: &str| sh.blocks.default_of(n).unwrap().network_hash;
        let (sand, stone) = (id("minecraft:sand"), id("minecraft:stone"));
        let cells: Vec<[i32; 3]> = (0..16).flat_map(|x| (0..16).map(move |z| [x, 75, z])).collect();
        let put = |y: i32, r: u32| {
            for p in &cells {
                assert!(w.set_block([p[0], y, p[2]], r, &sh.blocks, sh.air, sh.fallback_block));
            }
        };
        put(74, stone);
        put(75, sand);
        let (mut t, mut r) = (Ticker::default(), Run::new(8.5));
        r.go(&mut t, &sh, 3);
        put(74, sh.air);
        let left = || cells.iter().filter(|p| w.block_at(**p, &sh.blocks, sh.air, sh.fallback_block) == Some(sand)).count();
        let mut seen = vec![];
        for _ in 0..4 {
            r.go(&mut t, &sh, 1);
            seen.push(left());
        }
        assert_eq!(seen, [156, 56, 0, 0]);
        assert_eq!(r.ents.mobs.falling.len(), 256);
        assert!(t.q.falls.line.is_empty() && t.q.falls.lined.is_empty() && t.q.falls.asleep.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }
}
