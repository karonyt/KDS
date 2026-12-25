//! ホッパー（ブロック）と、入れ物の出し入れの共通の道具（ドロッパー・ディスペンサー・クラフターも使う）。
//!
//! バニラ（統合版）と同じ動き:
//! - 8 tick（レッドストーンの 4 tick）に 1 回、向いている入れ物へ 1 個渡し（下か横。かまどは上から材料・横から燃料）、
//!   上の入れ物から 1 個取る（かまどはできた物だけ・醸造台は瓶だけ）。上が入れ物でなければ、上の 1 ブロックに落ちている物を吸う。
//!   堆肥箱へは堆肥にできる物を入れ、できた骨粉を取る。上の乗り物（チェスト付き/ホッパー付きトロッコ・チェスト付きボート）から取り、
//!   前の乗り物へ渡す（体の箱が少しでもそのマスに掛かっていれば。holder_cells）。
//!   空のジュークボックスへはレコードを 1 枚入れ（鳴り始める）、上のジュークボックスからは曲が終わったレコードだけ取る（jukebox.rs）。
//! - 信号が来ている間（toggle_bit）は止まる（toggle_bit はレッドストーンが書く）。
//! - 開いている人がいる入れ物は、開いている側（BlockWorld の loaded）を直し、見ている人へ InventorySlot を送る。
//!
//! 軽さ（5000 個でも軽く）:
//! - ワールドを探さない。ホッパーの位置をチャンクごとに覚える（地上のチャンクを読んだとき palette に hopper があれば一度だけ探す、
//!   置く・壊す・/fill はワールドの変化の知らせ（world/watch.rs の hop_*）で足し引きする）。
//! - 動かすのは「起きている」ホッパーだけ。何も動かせなかったホッパーは眠り、まわり（2 マス以内）のブロックか入れ物の中身が
//!   変わったとき・上に物が落ちてきたとき・トロッコが来たときにだけ起きる。動かせたら 8 tick 後にもう一度。
//! - 動かすのは、プレイヤーの近く（レッドストーンと同じ tick-distance）のチャンクだけ。遠いものは 1 秒ごとに見直す。
//! - 次元ごと（地上・ネザー・エンド）に表を持つ。ネザー・エンドは人がいなくて変化も無い tick は何もしない。
//! - 入れ物の記録は 1 tick にチャンクごと 1 回だけ読み、書くのも tick の終わりにまとめて 1 回（Acc）。

use super::entity;
use super::state::{self, V};
use super::{flush_one, load, send_slots, unload_if_idle, BlockWorld, Ctx};
use crate::game::entities::Entities;
use crate::game::items::{Rng, Stack, Tables};
use crate::game::players::Outbox;
use crate::game::redstone::kind::{Map, Set};
use crate::game::session::{Session, Shared};
use crate::nethernet::server::ConnId;
use crate::proto::nbt::{Compound, Value};
use crate::world::watch;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{LazyLock, Mutex};

type P = [i32; 3];

/// 動かした後の待ち（tick）
pub const COOLDOWN: u64 = 8;
/// 1 tick に動かすホッパーの上限（超えた分は次の tick へ）
const MAX_PER_TICK: usize = 4096;

fn side(p: P, f: u8) -> P {
    super::place::side(p, f)
}
fn opp(f: u8) -> u8 {
    super::place::opposite_face(f)
}

// ---- 入れ物の出し入れ ----

/// 開いた入れ物（ラージチェストは 2 つをつなげて 54）
pub struct Cont {
    pub id: &'static str,
    pub parts: Vec<P>,
    pub items: Vec<Option<Stack>>,
    /// BlockWorld に読み込まれている（開いている人がいる・かまどが燃えている）ときの鍵
    key: Option<P>,
    orig: Vec<Option<Stack>>,
    /// クラフターの止めた場所（ビット）
    pub disabled: u16,
}

impl Cont {
    pub fn changed(&self) -> bool {
        self.items != self.orig
    }
    pub fn is_empty(&self) -> bool {
        self.items.iter().all(|x| x.as_ref().is_none_or(|s| s.is_empty()))
    }
}

/// 1 回の処理の間の、入れ物の読み書き（チャンクごとに 1 回だけ読み、最後にまとめて書く）
pub struct Acc<'a> {
    pub c: &'a Ctx<'a>,
    bes: Map<P, Compound>,
    /// 読んだチャンクの生の並びと、位置 → 範囲（読むのは要るものだけ）
    raw: Map<(i32, i32), (Vec<u8>, Map<P, std::ops::Range<usize>>)>,
    dirty: Vec<P>,
}

/// クラフターの止めた場所（BDS の disabled_slots）
pub fn crafter_disabled(be: &Compound) -> u16 {
    be.int("disabled_slots").unwrap_or(0) as u16 & 0x1ff
}

fn static_id(id: &str) -> Option<&'static str> {
    Some(match id {
        "Chest" => "Chest",
        "Barrel" => "Barrel",
        "Furnace" => "Furnace",
        "BlastFurnace" => "BlastFurnace",
        "Smoker" => "Smoker",
        "Dispenser" => "Dispenser",
        "Dropper" => "Dropper",
        "Hopper" => "Hopper",
        "BrewingStand" => "BrewingStand",
        "ShulkerBox" => "ShulkerBox",
        "Crafter" => "Crafter",
        _ => return None,
    })
}

impl Cont {
    /// BlockWorld に読み込まれている（開いている人がいる・かまどなど）。中身はブロックエンティティではなくそちらが正
    pub fn is_loaded(&self) -> bool {
        self.key.is_some()
    }
}

impl<'a> Acc<'a> {
    pub fn new(c: &'a Ctx<'a>) -> Self {
        Acc { c, bes: Map::default(), raw: Map::default(), dirty: vec![] }
    }

    /// その位置のブロックエンティティ（チャンクの並びは 1 回だけ取って区切り、読むのはその 1 つだけ）
    pub fn be(&mut self, p: P) -> Option<&Compound> {
        if !self.bes.contains_key(&p) {
            let ch = (p[0] >> 4, p[2] >> 4);
            let s = self.c.shared;
            let (raw, idx) = self.raw.entry(ch).or_insert_with(|| {
                let raw = self.c.w.block_entities_raw(ch.0, ch.1, &s.blocks, s.fallback_block).unwrap_or_default();
                let mut idx = Map::default();
                for (q, r) in crate::world::source::index_block_entities(&raw) {
                    if let Some(q) = q {
                        idx.entry(q).or_insert(r);
                    }
                }
                (raw, idx)
            });
            let r = idx.get(&p)?.clone();
            let Ok((_, Value::Compound(mut c))) = crate::proto::nbt::read_root(&mut crate::proto::io::Reader::new(&raw[r]), crate::proto::nbt::Enc::LittleEndian) else { return None };
            // 宝の表があれば先に中身にする（ホッパーが吸う・落とす前）
            if c.get("LootTable").is_some() && crate::game::loot::unpack_at(s, p) {
                if let Some(nc) = self.c.w.block_entity(p, &s.blocks, s.fallback_block) {
                    c = nc;
                }
            }
            self.bes.insert(p, c);
        }
        self.bes.get(&p)
    }

    /// ブロックエンティティを置き換える（finish でまとめて書く）
    pub fn put_be(&mut self, p: P, be: Compound) {
        let _ = self.be(p);
        self.bes.insert(p, be);
        self.dirty.push(p);
    }

    /// ラージチェストの相手
    fn chest_pair(&mut self, p: P, rid: u32) -> Option<P> {
        // 決まりは super::pair_partner（BDS の片側だけの組も組にする）。読む所（自分・隣 4 つ・向いている先）を先に集める
        let mut near: Vec<P> = vec![p, [p[0] + 1, p[1], p[2]], [p[0] - 1, p[1], p[2]], [p[0], p[1], p[2] + 1], [p[0], p[1], p[2] - 1]];
        if let Some(be) = self.be(p) {
            if let (Some(x), Some(z)) = (be.int("pairx"), be.int("pairz")) {
                near.push([x as i32, p[1], z as i32]);
            }
        }
        let bes: Map<P, Compound> = near.iter().filter_map(|&q| self.be(q).cloned().map(|b| (q, b))).collect();
        let name = self.c.name(rid);
        super::pair_partner(p, |q| self.c.name(self.c.get(q)) == name, |q| bes.get(&q).cloned())
    }

    /// 入れ物を開く（入れ物でなければ None）。かまど・醸造台は BlockWorld に読み込む（入れたら焼き始めるように）。
    pub fn open(&mut self, bw: &mut BlockWorld, p: P) -> Option<Cont> {
        let rid = self.c.get(p);
        let n = self.c.name(rid);
        let id = entity::be_id(n)?;
        let size = entity::container_size(id);
        if size == 0 {
            return None;
        }
        let key = match bw.part_of.get(&p) {
            Some(k) => Some(*k),
            None if entity::is_smelter(id) || id == "BrewingStand" => Some(load(self.c, bw, p, rid, id)),
            None => None,
        };
        if let Some(k) = key {
            let l = bw.loaded.get(&k)?;
            let disabled = if l.id == "Crafter" { self.be(p).map(crafter_disabled).unwrap_or(0) } else { 0 };
            return Some(Cont { id: l.id, parts: l.parts.clone(), items: l.items.clone(), key: Some(k), orig: l.items.clone(), disabled });
        }
        // 記録の id が違う（作り直す前の古い記録など）ときもブロックの名前を正とする
        let id = self.be(p).and_then(|b| b.str("id")).and_then(static_id).filter(|x| *x == id).unwrap_or(id);
        let parts = match (id, self.chest_pair(p, rid)) {
            ("Chest", Some(q)) => {
                // 並びは開いている途中の書き換えも含めた記録で決める（super::chest_order_by）
                let (ba, bb) = (self.be(p).cloned(), self.be(q).cloned());
                super::chest_order_by(&self.c.shared.blocks, p, q, rid, ba.as_ref(), bb.as_ref())
            }
            _ => vec![p],
        };
        let t = &self.c.shared.tables;
        let mut items = vec![];
        for &q in &parts {
            match self.be(q) {
                Some(be) => items.extend(entity::items_from_nbt(be, size, t)),
                None => items.extend(std::iter::repeat_n(None, size)),
            }
        }
        let disabled = if id == "Crafter" { self.be(p).map(crafter_disabled).unwrap_or(0) } else { 0 };
        Some(Cont { id, parts, orig: items.clone(), items, key: None, disabled })
    }

    /// 開いた入れ物を閉じる（変わっていれば書く・見ている人へ送る）
    pub fn close(&mut self, bw: &mut BlockWorld, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, cont: Cont) {
        let changed = cont.changed();
        if let Some(k) = cont.key {
            if changed {
                if let Some(l) = bw.loaded.get_mut(&k) {
                    let mut diff = vec![];
                    for (i, s) in cont.items.iter().enumerate().take(l.items.len()) {
                        if l.items[i] != *s {
                            // かまどの出来上がりを抜いた: 経験値はかまどにたまる
                            if i == 2 {
                                if let (Some(sm), Some(old)) = (l.smelter.as_mut(), l.items[2].as_ref()) {
                                    let n = old.count as i32 - s.as_ref().map(|x| x.count as i32).unwrap_or(0);
                                    sm.xp = (sm.xp + n.max(0) * entity::smelt_xp(self.c.shared.tables.name(old.id))).min(i16::MAX as i32);
                                }
                            }
                            l.items[i] = s.clone();
                            diff.push((i, s.clone()));
                        }
                    }
                    l.dirty = true;
                    let viewers = l.viewers.clone();
                    send_slots(self.c, sessions, &viewers, None, &diff, out);
                }
                // すぐ書く（コンパレーターへ知らせる）。書いた記録を写しにも
                flush_one(self.c, bw, k);
                let s = self.c.shared;
                for q in &cont.parts {
                    if let Some(be) = self.c.w.block_entity(*q, &s.blocks, s.fallback_block) {
                        self.bes.insert(*q, be);
                    }
                }
            }
            unload_if_idle(self.c, bw, k);
            return;
        }
        if !changed {
            return;
        }
        let size = cont.items.len() / cont.parts.len().max(1);
        let s = self.c.shared;
        for (i, &q) in cont.parts.iter().enumerate() {
            let mut be = self.be(q).cloned().unwrap_or_default();
            be.insert("id", Value::String(entity::saved_id(cont.id).into()));
            let end = ((i + 1) * size).min(cont.items.len());
            be.insert("Items", entity::items_to_nbt(&cont.items[i * size..end], &s.tables, &s.blocks));
            self.put_be(q, be);
        }
    }

    /// 書きためたものを書く
    pub fn finish(&mut self) {
        if self.dirty.is_empty() {
            return;
        }
        let mut seen = Set::default();
        let list: Vec<(P, Option<Compound>)> = std::mem::take(&mut self.dirty).into_iter().filter(|p| seen.insert(*p)).map(|p| (p, self.bes.get(&p).cloned())).collect();
        let s = self.c.shared;
        self.c.w.set_block_entities(list, &s.blocks, s.fallback_block);
    }
}

/// そこへ入れてよい場所（from = 入れ物のどの面から入るか。1 = 上から）
pub fn insert_slots(cont: &Cont, from: u8, st: &Stack, t: &Tables) -> Vec<usize> {
    let name = t.name(st.id);
    let n = name.strip_prefix("minecraft:").unwrap_or(name);
    match cont.id {
        id if entity::is_smelter(id) => {
            if from == 1 {
                vec![0]
            } else if entity::fuel(name).is_some() {
                vec![1]
            } else {
                vec![]
            }
        }
        "BrewingStand" => {
            // 材料の枠は、材料になる物だけ（BDS 1.26.70.3。ほかの物はホッパーに残る。12/23）
            if from == 1 {
                if entity::brew_reagent(name, t) { vec![0] } else { vec![] }
            } else if n == "blaze_powder" {
                vec![4]
            } else if matches!(n, "potion" | "splash_potion" | "lingering_potion" | "glass_bottle") {
                (1..4).filter(|&i| cont.items[i].is_none()).collect()
            } else {
                vec![]
            }
        }
        "ShulkerBox" if n.ends_with("shulker_box") => vec![],
        // クラフター: 止めた場所（disabled_slots）には入れない。入っている数のいちばん少ない場所へ（バニラ）
        "Crafter" => vec![],
        _ => (0..cont.items.len()).collect(),
    }
}

/// そこから取ってよい場所（下の面から）
pub fn extract_slots(cont: &Cont, t: &Tables) -> Vec<usize> {
    match cont.id {
        // かまど類: 燃料の枠の空バケツ（溶岩バケツを燃やした残り）も取る。BDS 1.26.70.3 で測った決まり:
        // 取るのは空バケツだけ（水バケツ・石炭・溶岩バケツは取らない）・燃料の枠が先、できた物があとの順
        id if entity::is_smelter(id) => {
            let bucket = cont.items.get(1).and_then(|x| x.as_ref()).is_some_and(|x| !x.is_empty() && t.name(x.id) == "minecraft:bucket");
            if bucket { vec![1, 2] } else { vec![2] }
        }
        "BrewingStand" => vec![1, 2, 3],
        _ => (0..cont.items.len()).collect(),
    }
}

/// 1 個入れる（同じ物の重なる場所 → 空いている場所）。入れたら true
pub fn insert_one(items: &mut [Option<Stack>], slots: &[usize], st: &Stack, t: &Tables) -> bool {
    let max = t.max_count(st.id).max(1);
    let k = slots.iter().copied().find(|&i| items.get(i).and_then(|x| x.as_ref()).is_some_and(|y| y.same_kind(st) && y.count < max)).or_else(|| slots.iter().copied().find(|&i| items.get(i).is_some_and(|x| x.as_ref().is_none_or(|y| y.is_empty()))));
    let Some(k) = k else { return false };
    match &mut items[k] {
        Some(y) if !y.is_empty() => y.count += 1,
        slot => {
            let mut one = st.clone();
            one.count = 1;
            one.stack_id = 0;
            *slot = Some(one);
        }
    }
    true
}

/// k 番から 1 個取る
pub fn take_one(items: &mut [Option<Stack>], k: usize) -> Option<Stack> {
    let x = items.get_mut(k)?.as_mut()?;
    let mut one = x.clone();
    one.count = 1;
    x.count = x.count.saturating_sub(1);
    if x.count == 0 {
        items[k] = None;
    }
    Some(one)
}

/// 入れ物（cont）へ 1 個入れる（入れ物の面のきまりつき）
pub fn put_into(cont: &mut Cont, from: u8, st: &Stack, t: &Tables) -> bool {
    if cont.id == "Crafter" {
        // 止めていない場所のうち、入っている数のいちばん少ない場所へ（同じ物か空）
        let max = t.max_count(st.id).max(1);
        let k = (0..cont.items.len().min(9))
            .filter(|&i| cont.disabled & (1 << i) == 0)
            .filter(|&i| cont.items[i].as_ref().is_none_or(|y| y.is_empty() || (y.same_kind(st) && y.count < max)))
            .min_by_key(|&i| cont.items[i].as_ref().map(|y| y.count).unwrap_or(0));
        return match k {
            Some(k) => insert_one(&mut cont.items, &[k], st, t),
            None => false,
        };
    }
    let slots = insert_slots(cont, from, st, t);
    insert_one(&mut cont.items, &slots, st, t)
}

// ---- 堆肥箱 ----

/// 堆肥にできる物の確率（バニラの表）
pub fn compost_chance(name: &str) -> Option<f32> {
    // バニラの物は BDS 1.26.70.3 で測った表（下の手書きの表は 18 種が違っていた: 背の高い草 65・シダ 50・草 50・草ブロック 30 など）
    let full;
    let key = if name.contains(':') { name } else { full = format!("minecraft:{name}"); &full };
    if let Some(c) = crate::game::bds_items::compost(key) {
        return c;
    }
    let n = name.strip_prefix("minecraft:").unwrap_or(name);
    Some(match n {
        "wheat_seeds" | "beetroot_seeds" | "melon_seeds" | "pumpkin_seeds" | "torchflower_seeds" | "pitcher_pod" | "short_grass" | "kelp" | "sweet_berries" | "glow_berries" | "hanging_roots"
        | "mangrove_roots" | "moss_carpet" | "pink_petals" | "small_dripleaf_block" | "seagrass" | "dried_kelp" | "leaf_litter" | "wildflowers" | "bush" | "short_dry_grass" | "tall_dry_grass" => 0.3,
        _ if n.ends_with("_leaves") || n.ends_with("_sapling") || n.ends_with("_propagule") => 0.3,
        "cactus" | "dried_kelp_block" | "melon_slice" | "sugar_cane" | "tall_grass" | "vine" | "nether_sprouts" | "twisting_vines" | "weeping_vines" | "glow_lichen" | "cactus_flower" | "firefly_bush" => 0.5,
        "apple" | "beetroot" | "carrot" | "cocoa_beans" | "potato" | "wheat" | "fern" | "large_fern" | "waterlily" | "lily_pad" | "melon_block" | "pumpkin" | "carved_pumpkin" | "brown_mushroom"
        | "red_mushroom" | "nether_wart" | "sea_pickle" | "shroomlight" | "spore_blossom" | "crimson_fungus" | "warped_fungus" | "crimson_roots" | "warped_roots" | "big_dripleaf" | "moss_block"
        | "dandelion" | "poppy" | "blue_orchid" | "allium" | "azure_bluet" | "red_tulip" | "orange_tulip" | "white_tulip" | "pink_tulip" | "oxeye_daisy" | "cornflower" | "lily_of_the_valley"
        | "wither_rose" | "sunflower" | "lilac" | "rose_bush" | "peony" | "torchflower" | "pitcher_plant" | "azalea" | "red_flower" | "yellow_flower" | "double_plant" | "open_eyeblossom"
        | "closed_eyeblossom" | "mangrove_leaves_dummy" => 0.65,
        "baked_potato" | "bread" | "cookie" | "hay_block" | "brown_mushroom_block" | "red_mushroom_block" | "mushroom_stem" | "nether_wart_block" | "warped_wart_block" | "flowering_azalea" => 0.85,
        "cake" | "pumpkin_pie" => 1.0,
        _ => return None,
    })
}

// ---- ホッパーの登録と tick ----

#[derive(Default)]
struct Hs {
    /// この tick までは動かさない
    until: u64,
    /// due に入っている
    queued: bool,
    /// 上の物・トロッコで起こした tick（同じ物で毎 tick 起こさない）
    poked: u64,
}

#[derive(Default)]
struct Hoppers {
    init: bool,
    /// ホッパーのブロックの状態（全部）
    rids: HashSet<u32>,
    by_chunk: Map<(i32, i32), u32>,
    st: Map<P, Hs>,
    due: BTreeMap<u64, Vec<P>>,
    /// 一度探したチャンク
    scanned: Set<(i32, i32)>,
    /// 堆肥箱 7 → 8（できあがり）の予約
    ripen: Vec<(u64, P)>,
    last: u64,
    // 計測（200 tick）
    time_sum: u64,
    time_max: u64,
    runs: u64,
    moves: u64,
}

static HOP: LazyLock<[Mutex<Hoppers>; crate::game::dim::SLOTS]> = LazyLock::new(|| std::array::from_fn(|_| Mutex::new(Hoppers::default())));

/// 2 マス以内（ラージチェストの相手の上・横のホッパーまで届く）
static NEAR: LazyLock<Vec<P>> = LazyLock::new(|| {
    let mut v = vec![];
    for dy in -1..=1 {
        for dx in -2i32..=2 {
            for dz in -2i32..=2 {
                if dx.abs() + dz.abs() <= 2 {
                    v.push([dx, dy, dz]);
                }
            }
        }
    }
    v
});

impl Hoppers {
    fn add(&mut self, p: P, now: u64) {
        if self.st.contains_key(&p) {
            return;
        }
        self.st.insert(p, Hs::default());
        *self.by_chunk.entry((p[0] >> 4, p[2] >> 4)).or_default() += 1;
        self.wake(p, now);
    }
    fn remove(&mut self, p: P) {
        if self.st.remove(&p).is_some() {
            let k = (p[0] >> 4, p[2] >> 4);
            if let Some(n) = self.by_chunk.get_mut(&k) {
                *n -= 1;
                if *n == 0 {
                    self.by_chunk.remove(&k);
                }
            }
        }
    }
    fn wake(&mut self, p: P, now: u64) {
        if let Some(h) = self.st.get_mut(&p) {
            if !h.queued {
                h.queued = true;
                self.due.entry(now.max(h.until)).or_default().push(p);
            }
        }
    }
    /// 物・トロッコで起こす（8 tick に 1 回まで）
    fn poke(&mut self, p: P, now: u64) {
        if let Some(h) = self.st.get_mut(&p) {
            if h.queued || h.poked + COOLDOWN > now {
                return;
            }
            h.poked = now;
        }
        self.wake(p, now);
    }
    /// lo〜hi のマスのあるチャンクに、ホッパーがあるか
    fn any_in(&self, lo: P, hi: P) -> bool {
        (lo[0] >> 4..=hi[0] >> 4).any(|cx| (lo[2] >> 4..=hi[2] >> 4).any(|cz| self.by_chunk.contains_key(&(cx, cz))))
    }
    fn wake_around(&mut self, q: P, now: u64) {
        if !self.any_in([q[0] - 2, 0, q[2] - 2], [q[0] + 2, 0, q[2] + 2]) {
            return;
        }
        for d in NEAR.iter() {
            let p = [q[0] + d[0], q[1] + d[1], q[2] + d[2]];
            if self.st.contains_key(&p) {
                self.wake(p, now);
            }
        }
    }
    fn scan(&mut self, c: &Ctx, cx: i32, cz: i32, now: u64) {
        let s = c.shared;
        if c.w.chunk_has_any(cx, cz, &self.rids, &s.blocks, s.fallback_block) {
            for p in c.w.find_block_positions(cx, cz, &self.rids, &s.blocks, s.fallback_block) {
                self.add(p, now);
            }
        }
    }
}

/// 数（計測用）
pub fn count() -> usize {
    HOP.iter().map(|h| h.lock().map(|g| g.st.len()).unwrap_or(0)).sum()
}

/// 毎 tick（main から）。次元ごと
/// ホッパーの時計（最後に tick した時刻。手で入れた堆肥箱のできあがりの予約に使う）
static LAST_NOW: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// 手で入れて 7 段になった堆肥箱: 20 tick あとにできあがる（今の次元。touch.rs）
pub fn ripen_later(p: P) {
    let now = LAST_NOW.load(std::sync::atomic::Ordering::Relaxed);
    HOP[crate::game::dim::idx(crate::game::dim::current())].lock().unwrap().ripen.push((now + 20, p));
}

pub fn tick(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, ents: &mut Entities, rng: &mut Rng, now: u64) {
    LAST_NOW.store(now, std::sync::atomic::Ordering::Relaxed);
    for d in crate::game::dim::all() {
        let _dim = crate::game::dim::enter(d);
        tick_dim(sessions, shared, out, ents, rng, now, d);
    }
}

fn tick_dim(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, ents: &mut Entities, rng: &mut Rng, now: u64, d: i32) {
    let Some(c) = Ctx::new(shared) else { return };
    let started = std::time::Instant::now();
    let mut guard = HOP[crate::game::dim::idx(d)].lock().unwrap();
    let g = &mut *guard;
    if !g.init {
        g.init = true;
        g.rids = shared.blocks.states.iter().filter(|s| s.name == "minecraft:hopper").map(|s| s.network_hash).collect();
        watch::hop_enable();
        eprintln!("ホッパー: 状態 {} 個", g.rids.len());
    }
    if now <= g.last {
        return;
    }
    g.last = now;
    let loaded = watch::hop_take_loaded(d);
    let changes = watch::hop_take(d);
    // ネザー・エンド: 人がいなくて変化も無ければ何もしない
    if d != 0 && loaded.is_empty() && changes.is_empty() && g.ripen.is_empty() && shared.ws.ticking_in(d).is_empty() && !sessions.values().any(|s| s.state == crate::game::session::State::InGame && s.dim == d) {
        return;
    }
    // 1) 読んだチャンク
    for (cx, cz) in loaded {
        if g.scanned.insert((cx, cz)) {
            g.scan(&c, cx, cz, now);
        }
    }
    // 2) ワールドの変化（置く・壊す・入れ物の中身）
    if changes.len() >= watch::HOP_MAX_CHANGES {
        // あふれた: 近くのチャンクを探し直す
        eprintln!("ホッパー: 変化の知らせがあふれた。近くのチャンクを探し直す");
        for (cx, cz) in crate::game::redstone::active_chunks(sessions, shared) {
            g.scan(&c, cx, cz, now);
        }
        let all: Vec<P> = g.st.keys().copied().collect();
        for p in all {
            g.wake(p, now);
        }
    }
    for (p, old, new) in changes {
        if old != u32::MAX {
            let was = g.st.contains_key(&p);
            let is = g.rids.contains(&new);
            if is && !was {
                g.add(p, now);
            } else if was && !is {
                g.remove(p);
            }
        }
        g.wake_around(p, now);
    }
    // 堆肥箱のできあがり
    if !g.ripen.is_empty() {
        let due: Vec<P> = g.ripen.iter().filter(|(t, _)| *t <= now).map(|(_, p)| *p).collect();
        g.ripen.retain(|(t, _)| *t > now);
        for p in due {
            let r = c.get(p);
            if c.name(r) == "composter" && state::get_i(&shared.blocks, r, "composter_fill_level") == Some(7) {
                super::put(&c, sessions, out, p, state::set(&shared.blocks, r, &[("composter_fill_level", V::I(8))]));
                out.broadcast(sessions, &super::sound("block.composter.ready", p, -1), None);
            }
        }
    }
    if g.st.is_empty() {
        return;
    }
    // 3) 上に落ちている物・トロッコ（どのホッパーの上か）
    let mut items_at: Map<P, Vec<u64>> = Map::default();
    for e in ents.items.values() {
        if e.dim != d {
            continue;
        }
        let b = [e.pos[0].floor() as i32, e.pos[1].floor() as i32, e.pos[2].floor() as i32];
        // 背の低いブロック（泥 14/16・ソウルサンド）の上に乗った物は真ん中が 2 つ上のマスになる。底（真ん中 − 0.125）の下のマスも見る
        let bot = (e.pos[1] - crate::game::entities::ITEM_HALF).floor() as i32 - 1;
        let qs = [[b[0], b[1] - 1, b[2]], b, [b[0], bot, b[2]]];
        for (i, q) in qs.into_iter().enumerate() {
            if qs[..i].contains(&q) {
                continue;
            }
            if g.st.contains_key(&q) {
                items_at.entry(q).or_default().push(e.rid);
                g.poke(q, now);
            }
        }
    }
    let mut carts_at: Map<P, Vec<u64>> = Map::default();
    for m in ents.mobs.list.values() {
        if m.dim != d {
            continue;
        }
        let Some((lo, hi)) = holder_cells(m) else { continue };
        if !g.any_in([lo[0] - 1, 0, lo[2] - 1], [hi[0] + 1, 0, hi[2] + 1]) {
            continue;
        }
        for b in cells(lo, hi) {
            carts_at.entry(b).or_default().push(m.rid);
            for f in 0..6u8 {
                let q = side(b, f);
                if g.st.contains_key(&q) {
                    g.poke(q, now);
                }
            }
        }
    }
    // 4) 番の来たホッパー
    let due_keys: Vec<u64> = g.due.range(..=now).map(|(k, _)| *k).collect();
    let mut list: Vec<P> = vec![];
    for k in due_keys {
        list.extend(g.due.remove(&k).unwrap_or_default());
    }
    if list.len() > MAX_PER_TICK {
        let rest = list.split_off(MAX_PER_TICK);
        g.due.entry(now + 1).or_default().extend(rest);
    }
    if !list.is_empty() {
        let active = crate::game::redstone::active_chunks(sessions, shared);
        // 錠は Option で持つ（karo の hopperItemMove の before で JS を呼ぶ間は外す: run）
        let mut bwo = Some(shared.bw().lock().unwrap());
        let mut acc = Acc::new(&c);
        let mut cx = HopCtx { sessions, out, ents, rng, items_at: &items_at, carts_at: &carts_at, now, ripen: vec![], fed: vec![] };
        for p in list {
            let Some(h) = g.st.get_mut(&p) else { continue };
            if !h.queued {
                continue;
            }
            h.queued = false;
            // 受け取ったばかりで待ちの途中
            if h.until > now {
                h.queued = true;
                let at = h.until;
                g.due.entry(at).or_default().push(p);
                continue;
            }
            if !active.contains(&(p[0] >> 4, p[2] >> 4)) {
                // 遠い: 1 秒後に見直す
                h.queued = true;
                g.due.entry(now + 20).or_default().push(p);
                continue;
            }
            g.runs += 1;
            match run(&mut acc, &mut bwo, &mut cx, &g.rids, p) {
                Run::Gone => g.remove(p),
                Run::Moved => {
                    g.moves += 1;
                    if let Some(h) = g.st.get_mut(&p) {
                        h.until = now + COOLDOWN;
                    }
                    g.wake(p, now);
                }
                Run::Idle => {}
            }
            for q in std::mem::take(&mut cx.fed) {
                if let Some(h) = g.st.get_mut(&q) {
                    h.until = h.until.max(now + COOLDOWN);
                }
            }
        }
        acc.finish();
        // 乗り物を開いている人の画面を合わせる
        let open: HashSet<u64> = cx.sessions.values().filter_map(|s| s.entity_inv.map(|e| e.0)).collect();
        for rid in open.iter().filter(|r| carts_at.values().any(|l| l.contains(r))) {
            if let Some(m) = cx.ents.mobs.list.get(rid) {
                crate::game::mobs::ride::sync_viewers(m, cx.sessions, shared, None, cx.out);
            }
        }
        g.ripen.extend(cx.ripen);
        out.flush_broadcasts(sessions);
    }
    let us = started.elapsed().as_micros() as u64;
    g.time_sum += us;
    g.time_max = g.time_max.max(us);
    if now % 200 == 0 {
        if std::env::var_os("KARO_HOP_STATS").is_some() {
            let asleep = g.st.values().filter(|h| !h.queued).count();
            eprintln!("ホッパー（{}）: {} 個（眠り {}）200 tick 平均 {} µs 最大 {} µs・動かした {} 回・見た {} 回", crate::game::dim::name(d), g.st.len(), asleep, g.time_sum / 200, g.time_max, g.moves, g.runs);
        }
        g.time_sum = 0;
        g.time_max = 0;
        g.runs = 0;
        g.moves = 0;
    }
}

struct HopCtx<'a> {
    sessions: &'a mut HashMap<ConnId, Session>,
    out: &'a mut Outbox,
    ents: &'a mut Entities,
    rng: &'a mut Rng,
    items_at: &'a Map<P, Vec<u64>>,
    carts_at: &'a Map<P, Vec<u64>>,
    now: u64,
    ripen: Vec<(u64, P)>,
    /// 空のところへホッパーから受け取ったホッパー（8 tick 待たせる）
    fed: Vec<P>,
}

enum Run {
    Gone,
    Moved,
    Idle,
}

/// 入れ物つきの乗り物（チェスト付き・ホッパー付きのトロッコと、チェスト付きボート）の体の箱が掛かっているマス（小さい端と大きい端）。
/// ふちがちょうど触れるだけのマスは入れない。
///
/// BDS 1.26.70.3 12/24（bp/KaroHopS）: ホッパーもドロッパーも、箱が少しでも掛かっていれば出し入れした（マスの真ん中から横へ、トロッコは
/// 0.7・ボートは 0.95 ずれても動き、トロッコが 1.0 ずれると動かない）。満杯の乗り物の前では、ドロッパーは落とさずに持ったまま。
/// ディスペンサーは乗り物へ入れず、いつも撃ち出す。前は真ん中のあるマスだけを見て、ボートとドロッパーは見ていなかった
fn holder_cells(m: &crate::game::mobs::Mob) -> Option<(P, P)> {
    if m.dead.is_some() || !matches!(m.def().id.as_str(), "minecraft:chest_minecart" | "minecraft:hopper_minecart" | "minecraft:chest_boat") {
        return None;
    }
    Some(box_cells([m.pos[0], m.pos[1] - m.base_off(), m.pos[2]], m.size()))
}

/// 底の真ん中が at で、大きさが (幅, 高さ) の箱の掛かるマス
fn box_cells(at: [f32; 3], (w, h): (f32, f32)) -> (P, P) {
    let (lo, hi) = ([at[0] - w / 2.0, at[1], at[2] - w / 2.0], [at[0] + w / 2.0, at[1] + h, at[2] + w / 2.0]);
    (lo.map(|v| (v + 1e-3).floor() as i32), hi.map(|v| (v - 1e-3).floor() as i32))
}

fn cells(lo: P, hi: P) -> impl Iterator<Item = P> {
    (lo[0]..=hi[0]).flat_map(move |x| (lo[1]..=hi[1]).flat_map(move |y| (lo[2]..=hi[2]).map(move |z| [x, y, z])))
}

/// そのマスに体の箱が掛かっている、入れ物つきの乗り物（今の次元。いくつもあれば乱数で 1 つ）。ドロッパーの前（dispense.rs）
pub fn holder_at(ents: &Entities, q: P, rng: &mut Rng) -> Option<u64> {
    let d = crate::game::dim::current();
    let l: Vec<u64> = ents
        .mobs
        .list
        .values()
        .filter(|m| m.dim == d && (m.pos[0] - q[0] as f32 - 0.5).abs() < 2.0 && (m.pos[2] - q[2] as f32 - 0.5).abs() < 2.0)
        .filter(|m| holder_cells(m).is_some_and(|(lo, hi)| (0..3).all(|i| (lo[i]..=hi[i]).contains(&q[i]))))
        .map(|m| m.rid)
        .collect();
    pick(&l, rng)
}

fn pick(l: &[u64], rng: &mut Rng) -> Option<u64> {
    if l.len() > 1 { Some(l[rng.next() as usize % l.len()]) } else { l.first().copied() }
}

/// 乗り物の持ち物。開いている人がいても出し入れする（BDS 1.26.70.3 で測った 12/23。画面は呼んだ側が合わせる）
pub fn holder_inv(ents: &mut Entities, rid: u64) -> Option<&mut Vec<Option<Stack>>> {
    let m = ents.mobs.list.get_mut(&rid)?;
    let size = crate::game::mobs::ride::inventory_size(m)?;
    m.persistent = true;
    let inv = m.inv.get_or_insert_with(|| vec![None; size]);
    inv.resize(size, None);
    Some(inv)
}

/// そのマスに掛かっている乗り物の持ち物
fn cart_inv<'b>(cx: &'b mut HopCtx, q: P) -> Option<(u64, &'b mut Vec<Option<Stack>>)> {
    let rid = pick(cx.carts_at.get(&q)?, cx.rng)?;
    holder_inv(cx.ents, rid).map(|inv| (rid, inv))
}

fn run<'a>(acc: &mut Acc<'a>, bwo: &mut Option<std::sync::MutexGuard<'a, BlockWorld>>, cx: &mut HopCtx, rids: &HashSet<u32>, p: P) -> Run {
    use crate::script::kevents_cont as kc;
    let c = acc.c;
    let s = c.shared;
    let t = &s.tables;
    let rid = c.get(p);
    if !rids.contains(&rid) {
        return Run::Gone;
    }
    if state::get_b(&s.blocks, rid, "toggle_bit") {
        return Run::Idle;
    }
    let facing = match state::get_i(&s.blocks, rid, "facing_direction").unwrap_or(0) {
        f @ 0..=5 if f != 1 => f as u8,
        _ => 0,
    };
    let Some(mut me) = acc.open(bwo.as_mut().unwrap(), p) else { return Run::Idle };
    // karo の hopperItemMove（担当 B。src/script/kevents_cont.rs）: 購読があって範囲の中のときだけ。止めたらその動きをしない
    let kh = kc::hop_at(s, p, rid, Some(c.get(side(p, facing))));
    let mut moved = false;
    // 1) 前へ渡す
    if !me.is_empty() {
        let q = side(p, facing);
        let qr = c.get(q);
        if let Some(mut dst) = acc.open(bwo.as_mut().unwrap(), q) {
            // 空のホッパーへ渡したら、そのホッパーは 8 tick 待つ（BDS: 列の 1 段に 8 tick かかる）
            let was_empty = dst.id == "Hopper" && dst.is_empty();
            for i in 0..me.items.len() {
                let Some(st) = me.items[i].clone().filter(|x| !x.is_empty()) else { continue };
                let back = kh.as_ref().map(|_| dst.items.clone());
                if put_into(&mut dst, opp(facing), &st, t) {
                    if let (Some(h), Some(b)) = (&kh, back) {
                        let k = kc::slot_diff(&b, &dst.items);
                        if h.emit_locked(bwo, s, h.me(s, Some(i)), kc::at_block(s, h.dim(), q, qr, k), &st, 1) {
                            dst.items = b;
                            break;
                        }
                    }
                    take_one(&mut me.items, i);
                    moved = true;
                    if was_empty {
                        cx.fed.push(q);
                    }
                    break;
                }
            }
            acc.close(bwo.as_mut().unwrap(), cx.sessions, cx.out, dst);
        } else if c.name(qr) == "composter" {
            let lvl = state::get_i(&s.blocks, qr, "composter_fill_level").unwrap_or(0);
            if lvl < 7 {
                if let Some(i) = (0..me.items.len()).find(|&i| me.items[i].as_ref().is_some_and(|x| compost_chance(t.name(x.id)).is_some())) {
                    let stop = match &kh {
                        Some(h) => {
                            let st = me.items[i].clone().unwrap();
                            h.emit_locked(bwo, s, h.me(s, Some(i)), kc::at_block(s, h.dim(), q, qr, None), &st, 1)
                        }
                        None => false,
                    };
                    if !stop {
                        let st = take_one(&mut me.items, i).unwrap();
                        moved = true;
                        let ch = compost_chance(t.name(st.id)).unwrap_or(0.0);
                        if lvl == 0 || cx.rng.f32() < ch {
                            let nl = lvl + 1;
                            super::put(c, cx.sessions, cx.out, q, state::set(&s.blocks, qr, &[("composter_fill_level", V::I(nl))]));
                            cx.out.broadcast(cx.sessions, &super::sound("block.composter.fill_success", q, -1), None);
                            if nl == 7 {
                                cx.ripen.push((cx.now + 20, q));
                            }
                        } else {
                            cx.out.broadcast(cx.sessions, &super::sound("block.composter.fill", q, -1), None);
                        }
                    }
                }
            }
        } else if c.name(qr) == "jukebox" {
            // ジュークボックス: 空のときだけレコードを 1 枚入れる（入れたら鳴り始める。jukebox.rs）
            if let Some(i) = (0..me.items.len()).find(|&i| me.items[i].as_ref().is_some_and(|x| !x.is_empty() && super::jukebox::is_disc(t.name(x.id)))) {
                let st = me.items[i].clone().unwrap();
                // karo の hopperItemMove: 空のジュークボックスへ入れるときだけ（入っていれば入れない）
                let stop = match &kh {
                    Some(h) if super::jukebox::hopper_record(acc, q, false).is_none() => h.emit_locked(bwo, s, h.me(s, Some(i)), kc::at_block(s, h.dim(), q, qr, None), &st, 1),
                    _ => false,
                };
                if !stop && super::jukebox::hopper_put(acc, cx.sessions, cx.out, q, &st) {
                    take_one(&mut me.items, i);
                    moved = true;
                }
            }
        } else if let Some((crid, inv)) = cart_inv(cx, q) {
            let n = inv.len();
            let back = kh.as_ref().map(|_| inv.clone());
            let mut hit = None;
            for i in 0..me.items.len() {
                let Some(st) = me.items[i].clone().filter(|x| !x.is_empty()) else { continue };
                if insert_one(inv, &(0..n).collect::<Vec<_>>(), &st, t) {
                    hit = Some((i, st));
                    break;
                }
            }
            if let Some((i, st)) = hit {
                let mut ok = true;
                if let (Some(h), Some(b)) = (&kh, back) {
                    // JS には入れる前の中身を見せる
                    let k = kc::slot_diff(&b, inv);
                    let after = std::mem::replace(inv, b);
                    let to = cx.ents.mobs.list.get(&crid).map(|m| kc::at_entity(m, k)).unwrap_or(serde_json::Value::Null);
                    ok = !h.emit_locked(bwo, s, h.me(s, Some(i)), to, &st, 1)
                        && match holder_inv(cx.ents, crid) {
                            Some(inv) => {
                                *inv = after;
                                true
                            }
                            // JS がトロッコを消した
                            None => false,
                        };
                }
                if ok {
                    take_one(&mut me.items, i);
                    moved = true;
                }
            }
        }
    }
    // 2) 上から取る
    let all: Vec<usize> = (0..me.items.len()).collect();
    let u = side(p, 1);
    let ur = c.get(u);
    if let Some(mut src) = acc.open(bwo.as_mut().unwrap(), u) {
        for i in extract_slots(&src, t) {
            let Some(st) = src.items.get(i).cloned().flatten().filter(|x| !x.is_empty()) else { continue };
            let back = kh.as_ref().map(|_| me.items.clone());
            if insert_one(&mut me.items, &all, &st, t) {
                if let (Some(h), Some(b)) = (&kh, back) {
                    let k = kc::slot_diff(&b, &me.items);
                    if h.emit_locked(bwo, s, kc::at_block(s, h.dim(), u, ur, Some(i)), h.me(s, k), &st, 1) {
                        me.items = b;
                        break;
                    }
                }
                take_one(&mut src.items, i);
                moved = true;
                break;
            }
        }
        acc.close(bwo.as_mut().unwrap(), cx.sessions, cx.out, src);
    } else if c.name(ur) == "composter" {
        if state::get_i(&s.blocks, ur, "composter_fill_level") == Some(8) {
            if let Some(info) = t.by_name("minecraft:bone_meal") {
                let bm = Stack { id: info.id, meta: 0, count: 1, block_rid: 0, nbt: None, stack_id: 0 };
                let back = kh.as_ref().map(|_| me.items.clone());
                if insert_one(&mut me.items, &all, &bm, t) {
                    let stop = match (&kh, back) {
                        (Some(h), Some(b)) => {
                            let k = kc::slot_diff(&b, &me.items);
                            let stop = h.emit_locked(bwo, s, kc::at_block(s, h.dim(), u, ur, None), h.me(s, k), &bm, 1);
                            if stop {
                                me.items = b;
                            }
                            stop
                        }
                        _ => false,
                    };
                    if !stop {
                        moved = true;
                        super::put(c, cx.sessions, cx.out, u, state::set(&s.blocks, ur, &[("composter_fill_level", V::I(0))]));
                        cx.out.broadcast(cx.sessions, &super::sound("block.composter.empty", u, -1), None);
                    }
                }
            }
        }
    } else if c.name(ur) == "jukebox" {
        // 上のジュークボックス: 曲が終わったレコードだけ取る（再生中は取れない）。
        // 空いた場所があるときだけ（Java の JukeboxBlockEntity.canTakeItem）
        if let Some(k) = (0..me.items.len()).find(|&k| me.items[k].as_ref().is_none_or(|x| x.is_empty())) {
            // karo の hopperItemMove: 取れるレコードがあるときだけ
            let stop = match (&kh, super::jukebox::hopper_record(acc, u, true)) {
                (Some(h), Some(rec)) => h.emit_locked(bwo, s, kc::at_block(s, h.dim(), u, ur, None), h.me(s, Some(k)), &rec, 1),
                _ => false,
            };
            if stop {
                // 止めた: 取らない
            } else if let Some(mut rec) = super::jukebox::hopper_take(acc, cx.sessions, cx.out, u) {
                rec.stack_id = 0;
                me.items[k] = Some(rec);
                moved = true;
            }
        }
    } else if let Some((crid, inv)) = cart_inv(cx, u) {
        if let Some(k) = (0..inv.len()).find(|&k| inv[k].as_ref().is_some_and(|x| !x.is_empty())) {
            let st = inv[k].clone().unwrap();
            let back = kh.as_ref().map(|_| me.items.clone());
            if insert_one(&mut me.items, &all, &st, t) {
                if let (Some(h), Some(b)) = (&kh, back) {
                    let to = h.me(s, kc::slot_diff(&b, &me.items));
                    let from = cx.ents.mobs.list.get(&crid).map(|m| kc::at_entity(m, Some(k))).unwrap_or(serde_json::Value::Null);
                    // 止めた・JS がトロッコを消した・その場所が変わった: 戻す
                    let stop = h.emit_locked(bwo, s, from, to, &st, 1);
                    match holder_inv(cx.ents, crid) {
                        Some(inv) if !stop && inv.get(k).cloned().flatten().is_some_and(|x| x.same_kind(&st)) => {
                            take_one(inv, k);
                            moved = true;
                        }
                        _ => me.items = b,
                    }
                } else if let Some(inv) = holder_inv(cx.ents, crid) {
                    take_one(inv, k);
                    moved = true;
                }
            }
        }
    } else if !{
        let bx = s.tables.boxes(ur, s.air);
        bx.len() == 1 && bx[0] == [0.0, 0.0, 0.0, 1.0, 1.0, 1.0]
    } {
        // 上の 1 ブロックに落ちている物を吸う（上が丸ごとの箱のブロックなら吸わない。泥・ソウルサンドなど背の低いブロックの上の物は吸う:
        // Java の吸う範囲＝上の 1 マス＋漏斗。前は「6 面とも支えになる」で止めていて、泥越しのホッパーが動かなかった 12/14）
        if let Some(list) = cx.items_at.get(&p) {
            for &erid in list {
                let Some(e) = cx.ents.items.get_mut(&erid) else { continue };
                let (x, y, z) = (e.pos[0] - p[0] as f32, e.pos[1] - p[1] as f32, e.pos[2] - p[2] as f32);
                if !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&z) || !(y - 0.125 < 2.0 && y + 0.125 > 0.6875) || e.stack.is_empty() {
                    continue;
                }
                let back = kh.as_ref().map(|_| me.items.clone());
                let mut n = 0;
                while e.stack.count > 0 && insert_one(&mut me.items, &all, &e.stack, t) {
                    e.stack.count -= 1;
                    n += 1;
                }
                if n > 0 {
                    if let (Some(h), Some(b)) = (&kh, back) {
                        // JS には吸う前の数を見せる
                        e.stack.count += n;
                        let mut one = e.stack.clone();
                        one.count = n;
                        let from = kc::at_item(erid, e.pos, e.dim);
                        let to = h.me(s, kc::slot_diff(&b, &me.items));
                        let stop = h.emit_locked(bwo, s, from, to, &one, n);
                        // 止めた・JS が物を消した・減らした: 戻す
                        match cx.ents.items.get_mut(&erid) {
                            Some(e) if !stop && e.stack.count >= n => e.stack.count -= n,
                            _ => {
                                me.items = b;
                                break;
                            }
                        }
                    }
                    moved = true;
                    if cx.ents.items.get(&erid).is_some_and(|e| e.stack.count == 0) {
                        cx.ents.items.remove(&erid);
                        crate::script::events::owner_gone(erid);
                        cx.out.broadcast(cx.sessions, &crate::proto::packets::remove_actor(erid as i64), None);
                    }
                    break;
                }
            }
        }
    }
    acc.close(bwo.as_mut().unwrap(), cx.sessions, cx.out, me);
    if moved {
        Run::Moved
    } else {
        Run::Idle
    }
}

// ---- /replaceitem block ----

pub enum ReplaceErr {
    NoContainer,
    /// 場所の数
    BadSlot(usize),
    Keep,
}

/// 入れ物の slot 番目を置き換える（/replaceitem block … slot.container）。開いている人へも送る。
pub fn replace_slot(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, p: P, slot: i32, st: Option<Stack>, keep: bool) -> Result<(), ReplaceErr> {
    let c = Ctx::new(shared).ok_or(ReplaceErr::NoContainer)?;
    // 棚（中身の持ち方が違う。blocks/touch.rs）
    if c.name(c.get(p)).ends_with("_shelf") {
        return super::touch::shelf_replace(&c, sessions, out, p, slot, st, keep);
    }
    let mut acc = Acc::new(&c);
    let mut bw = shared.bw().lock().unwrap();
    let mut cont = acc.open(&mut bw, p).ok_or(ReplaceErr::NoContainer)?;
    let n = cont.items.len();
    let r = if slot < 0 || slot as usize >= n {
        Err(ReplaceErr::BadSlot(n))
    } else if keep && cont.items[slot as usize].is_some() {
        Err(ReplaceErr::Keep)
    } else {
        cont.items[slot as usize] = st;
        Ok(())
    };
    acc.close(&mut bw, sessions, out, cont);
    drop(bw);
    acc.finish();
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 出し入れするずれ（BDS 1.26.70.3 12/24 bp/KaroHopS。マスの真ん中から横へ）
    #[test]
    fn holders_reach_by_box() {
        let near = |dx: f32, size: (f32, f32)| {
            let (lo, hi) = box_cells([-7.5 + dx, 64.07, 3.5], size);
            cells(lo, hi).any(|c| c == [-8, 64, 3])
        };
        let (cart, boat) = ((0.98, 0.7), (1.4, 0.455));
        assert!([0.0, 0.45, 0.7, 0.95].into_iter().all(|d| near(d, cart) && near(-d, cart) && near(d, boat) && near(-d, boat)));
        assert!(!near(1.0, cart) && !near(-1.0, cart));
        // レールの上のトロッコは 1 マスだけ
        assert_eq!(box_cells([0.5, 64.0625, 0.5], cart), ([0, 64, 0], [0, 64, 0]));
        // となりのマスのふちに触れるだけ
        assert_eq!(box_cells([1.0, 64.0, 0.5], (1.0, 1.0)), ([0, 64, 0], [1, 64, 0]));
    }
}
