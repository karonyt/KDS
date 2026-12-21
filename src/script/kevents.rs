//! karo だけのイベント（BDS に無い）。JS では `globalThis.karo.afterEvents.<名前>`・`karo.beforeEvents.<名前>`（js/api/99-karo.js）。
//! 一覧と欄は docs/karo-events.md。型は docs/karo-events.d.ts。
//!
//! - 番号は `K`（下の表）。購読は `wants(K::…)` で 1 ビットを見るだけ。購読が無ければ何も作らない（費用 0）。
//!   購読は JS の Signal.subscribe → N.ev_sub("KaroAfterEvents.<名前>") → `sub`。全部の購読が外れたら N.k_unsub で消す。
//! - after は `after(K::…, json)`（tick の終わりに JS へ）、before は `before(K::…, json)`（その場で JS を呼ぶ。読むだけ。
//!   返った JSON の cancel・書き換えた欄を読む。`cancelled`）。
//! - プレイヤーの状態（しゃがむ・走る・泳ぐ・滑空・落ち始め・盾・手の物・装備・乗る・経験値・空腹・チャンク・足のブロック・範囲・近く）は
//!   `scan` が毎 tick 前の写しと比べ、変わった時だけ出す。写しを作るのは、そのどれかが購読されているときだけ。
//! - 入力の印（PlayerAuthInput の InputData。Java は届く分を同じ名前に当てる）は `input` が受けたその場で比べる。
//! - ほかの担当のイベント（畑・額縁・釣り）も同じ表に入れる（番号を 1 か所で持つ）。
//!
//! 足し方: 下の `kev!` に 1 行（`名前 => "KaroAfterEvents.<名前>"`）→ 出す所で `if kevents::wants(K::名前) { kevents::after(K::名前, json!(…)) }`
//! → 99-karo.js の K_EVENTS に組み立てを 1 つ（before で欄を書き換えさせるなら K_WB にも）→ docs/karo-events.md に 1 行。

use super::events::{after_named, bdesc, before_named, idesc, mdesc, pdesc};
use super::*;
use serde_json::{json, Value as J};

macro_rules! kev {
    ($($c:ident => $n:literal,)*) => {
        /// karo だけのイベントの番号（NAMES の並び）
        #[allow(non_camel_case_types, clippy::upper_case_acronyms)]
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[repr(usize)]
        pub enum K { $($c,)* }
        /// JS の中の名前（Signal の _key）
        pub const NAMES: &[&str] = &[$($n,)*];
    };
}

kev! {
    // ---- 体の状態（scan。変わった時だけ）----
    SNEAK => "KaroAfterEvents.playerSneak",
    SPRINT => "KaroAfterEvents.playerSprint",
    SWIM => "KaroAfterEvents.playerSwim",
    GLIDE => "KaroAfterEvents.playerGlide",
    GLIDE_B => "KaroBeforeEvents.playerGlide",
    FLY => "KaroAfterEvents.playerFly",
    JUMP => "KaroAfterEvents.playerJump",
    LAND => "KaroAfterEvents.playerLand",
    FALL => "KaroAfterEvents.playerFallStart",
    SHIELD => "KaroAfterEvents.playerShield",
    HELD => "KaroAfterEvents.playerHeldItemChange",
    EQUIP => "KaroAfterEvents.playerEquipmentChange",
    MOUNT => "KaroAfterEvents.entityMount",
    MOUNT_B => "KaroBeforeEvents.entityMount",
    DISMOUNT => "KaroAfterEvents.entityDismount",
    XP => "KaroAfterEvents.playerXpChange",
    FOOD => "KaroAfterEvents.playerFoodChange",
    CHUNK => "KaroAfterEvents.playerChunkChange",
    FEET => "KaroAfterEvents.playerBlockEnter",
    // ---- 範囲・近く（scan）----
    REGION_IN => "KaroAfterEvents.regionEnter",
    REGION_IN_B => "KaroBeforeEvents.regionEnter",
    REGION_OUT => "KaroAfterEvents.regionLeave",
    NEAR => "KaroAfterEvents.entityNear",
    FAR => "KaroAfterEvents.entityFar",
    // ---- 入力（受けたその場）----
    INPUT => "KaroAfterEvents.playerInput",
    MOVE_VEC => "KaroAfterEvents.playerMoveVector",
    DIG => "KaroAfterEvents.playerBlockDig",
    // ---- サーバー ----
    TICK_END => "KaroAfterEvents.tickEnd",
    PING => "KaroAfterEvents.playerPingChange",
    // ---- ほかの担当（性能: 畑・コマンド: 額縁・戦い: 釣り）。出す所はそれぞれの担当 ----
    TRAMPLE_B => "KaroBeforeEvents.farmlandTrample",
    FRAME_TAKE_B => "KaroBeforeEvents.itemFrameItemRemove",
    FRAME_TAKE => "KaroAfterEvents.itemFrameItemRemove",
    FISH_CAST => "KaroAfterEvents.fishCast",
    FISH_BITE => "KaroAfterEvents.fishBite",
    FISH_CATCH_B => "KaroBeforeEvents.fishCatch",
    FISH_CATCH => "KaroAfterEvents.fishCatch",

    // ==== A: ブロックの変化（kev-blocks） ここから ====
    // 出す所は kevents_blocks.rs（原因ごとの差し込みの一覧もそこ）
    BLOCK_CHANGE => "KaroAfterEvents.blockChange",
    BLOCK_CHANGE_B => "KaroBeforeEvents.blockChange",
    // ==== A ここまで ====

    // ==== B: 容器・ホッパー（kev-cont） ここから ====
    // 出す所は src/script/kevents_cont.rs
    CONT_OPEN_B => "KaroBeforeEvents.containerOpen",
    CONT_OPEN => "KaroAfterEvents.containerOpen",
    ITEM_MOVE_B => "KaroBeforeEvents.containerItemMove",
    ITEM_MOVE => "KaroAfterEvents.containerItemMove",
    HOP_MOVE_B => "KaroBeforeEvents.hopperItemMove",
    HOP_MOVE => "KaroAfterEvents.hopperItemMove",
    // ==== B ここまで ====

    // ==== C: 傷・飛び道具・ワープ・湧き・チャンク（kev-dmg） ここから ====
    DAMAGE_B => "KaroBeforeEvents.entityDamage",
    PROJ_B => "KaroBeforeEvents.projectileHit",
    WARP_B => "KaroBeforeEvents.playerWarp",
    WARP => "KaroAfterEvents.playerWarp",
    PORTAL_B => "KaroBeforeEvents.playerPortal",
    SPAWN_B => "KaroBeforeEvents.entitySpawn",
    CHUNK_LOAD => "KaroAfterEvents.chunkLoad",
    CHUNK_UNLOAD => "KaroAfterEvents.chunkUnload",
    // ==== C ここまで ====

    // ==== D: 文字・コマンド（kev-text） ここから ====
    SIGN_B => "KaroBeforeEvents.signChange",
    SIGN => "KaroAfterEvents.signChange",
    BOOK_B => "KaroBeforeEvents.bookEdit",
    BOOK => "KaroAfterEvents.bookEdit",
    CMD_B => "KaroBeforeEvents.commandRun",
    CMD => "KaroAfterEvents.commandRun",
    // ==== D ここまで ====

    // ==== E: 作業台・取引・寝る・落とす（kev-work） ここから ====
    // 出す所は kevents_work.rs（持ち物の要求は game/inventory.rs の apply・醸造は blocks/mod.rs・寝るは sleep.rs・Java は java/play.rs）
    W_TRADE_B => "KaroBeforeEvents.villagerTrade",
    W_TRADE => "KaroAfterEvents.villagerTrade",
    W_ENCHANT_B => "KaroBeforeEvents.itemEnchant",
    W_ENCHANT => "KaroAfterEvents.itemEnchant",
    W_ANVIL_B => "KaroBeforeEvents.anvilUse",
    W_ANVIL => "KaroAfterEvents.anvilUse",
    W_GRIND_B => "KaroBeforeEvents.grindstoneUse",
    W_GRIND => "KaroAfterEvents.grindstoneUse",
    W_FURNACE_B => "KaroBeforeEvents.furnaceTake",
    W_FURNACE => "KaroAfterEvents.furnaceTake",
    W_BREW => "KaroAfterEvents.brewComplete",
    W_CRAFT_B => "KaroBeforeEvents.playerCraft",
    W_SLEEP_B => "KaroBeforeEvents.playerSleep",
    W_SLEEP => "KaroAfterEvents.playerSleep",
    W_WAKE => "KaroAfterEvents.playerWake",
    W_DROP_B => "KaroBeforeEvents.playerItemDrop",
    // ==== E ここまで ====

    // ==== F: 地図（jfx） ここから ====
    // 出す所は kevents_maps.rs（作業台・製図台で地図を写す。game/maps.rs の F の節）
    MAP_COPY_B => "KaroBeforeEvents.mapCopy",
    MAP_COPY => "KaroAfterEvents.mapCopy",
    // ==== F ここまで ====

    // ---- 壊したブロックのドロップ（kevents_drops.rs。game/players.rs の Event::Break から）----
    DROPS_B => "KaroBeforeEvents.blockDrops",
    DROPS => "KaroAfterEvents.blockDrops",
}

const WORDS: usize = 4;

thread_local! {
    /// 購読の印（256 個まで）
    static SUBS: Cell<[u64; WORDS]> = const { Cell::new([0; WORDS]) };
    static ST: RefCell<KState> = RefCell::new(KState::default());
    static PROF: bool = std::env::var_os("KARO_KEVENTS_PROF").is_some();
}

/// そのイベントが購読されているか
#[inline]
pub fn wants(k: K) -> bool {
    let i = k as usize;
    SUBS.with(|s| (s.get()[i / 64] >> (i % 64)) & 1 == 1)
}

/// どれか 1 つでも
#[inline]
pub fn wants_any(ks: &[K]) -> bool {
    let m = SUBS.with(|s| s.get());
    m.iter().any(|w| *w != 0) && ks.iter().any(|&k| (m[k as usize / 64] >> (k as usize % 64)) & 1 == 1)
}

fn set_bit(i: usize, on: bool) {
    SUBS.with(|s| {
        let mut m = s.get();
        if on {
            m[i / 64] |= 1 << (i % 64);
        } else {
            m[i / 64] &= !(1 << (i % 64));
        }
        s.set(m);
    });
}

/// JS の Signal.subscribe から（events::sub が "Karo…" を回す）
pub(crate) fn sub(key: &str) {
    if let Some(i) = NAMES.iter().position(|n| *n == key) {
        set_bit(i, true);
    }
}

/// 全部の購読が外れた（N.k_unsub）
pub(crate) fn unsub(key: &str) {
    if let Some(i) = NAMES.iter().position(|n| *n == key) {
        set_bit(i, false);
    }
}

/// after を積む（tick の終わりに JS へ）
pub fn after(k: K, ev: J) {
    after_named(NAMES[k as usize], ev);
}

/// before をその場で呼ぶ（読むだけ）。JS が変えたあとのイベント（cancel など）。呼べなければ None
pub fn before(k: K, ev: J) -> Option<J> {
    before_named(NAMES[k as usize], ev)
}

/// before の結果が cancel か
pub fn cancelled(r: &Option<J>) -> bool {
    super::events::cancelled(r)
}

// ---- 購読の options（Rust の側で絞るもの）----

/// subscribe の options を全部の購読でまとめたもの（N.k_opts。99-karo.js が購読のたびに作り直して渡す）
#[derive(Default)]
struct Opts {
    /// playerInput: 見るボタンの印（0 なら全部）
    input_mask: u128,
}

// ---- 範囲（karo.regions）----

#[derive(Clone, Debug)]
enum Shape {
    Box { min: [f64; 3], max: [f64; 3] },
    /// 球（中心・半径²）
    Sphere { c: [f64; 3], r2: f64 },
    /// 円柱（中心 x z・半径²・y の下と上）
    Cyl { c: [f64; 2], r2: f64, y0: f64, y1: f64 },
}

#[derive(Clone, Debug)]
struct Region {
    id: String,
    dim: i32,
    shape: Shape,
    /// 中に入れない（regionEnter の before を呼ぶ）
    alive: bool,
}

impl Region {
    fn contains(&self, dim: i32, p: [f64; 3]) -> bool {
        if !self.alive || dim != self.dim {
            return false;
        }
        match &self.shape {
            Shape::Box { min, max } => (0..3).all(|i| p[i] >= min[i] && p[i] < max[i]),
            Shape::Sphere { c, r2 } => (0..3).map(|i| (p[i] - c[i]).powi(2)).sum::<f64>() <= *r2,
            Shape::Cyl { c, r2, y0, y1 } => p[1] >= *y0 && p[1] < *y1 && (p[0] - c[0]).powi(2) + (p[2] - c[1]).powi(2) <= *r2,
        }
    }
    /// 覆うチャンク（x0, z0, x1, z1）
    fn chunks(&self) -> (i32, i32, i32, i32) {
        let (a, b) = match &self.shape {
            Shape::Box { min, max } => ([min[0], min[2]], [max[0], max[2]]),
            Shape::Sphere { c, r2 } => {
                let r = r2.sqrt();
                ([c[0] - r, c[2] - r], [c[0] + r, c[2] + r])
            }
            Shape::Cyl { c, r2, .. } => {
                let r = r2.sqrt();
                ([c[0] - r, c[1] - r], [c[0] + r, c[1] + r])
            }
        };
        ((a[0].floor() as i32) >> 4, (a[1].floor() as i32) >> 4, (b[0].floor() as i32) >> 4, (b[1].floor() as i32) >> 4)
    }
}

/// 近くを見張る（karo.nearby）
#[derive(Clone, Debug)]
struct Watch {
    id: String,
    types: Vec<String>,
    /// 近づいた（半径²）・離れた（半径²。少し大きくして境目でちらつかない）
    near2: f32,
    far2: f32,
    alive: bool,
}

/// 1 人の写し（前の tick）
#[derive(Default)]
struct Snap {
    flags: u32,
    held_slot: u8,
    held: Option<crate::game::items::Stack>,
    equip: [Option<crate::game::items::Stack>; 5],
    riding: Option<u64>,
    xp: i32,
    level: i32,
    food: i32,
    chunk: (i32, i32, i32),
    feet: Option<([i32; 3], u32)>,
    /// 範囲を調べた足のブロックと、範囲の世代
    reg_at: Option<(i32, [i32; 3], u64)>,
    regions: Vec<u32>,
    /// 前の位置（regionEnter を止めたら戻す）
    pos: [f32; 3],
    ping: Option<f32>,
    init: bool,
}

const F_SNEAK: u32 = 1;
const F_SPRINT: u32 = 2;
const F_SWIM: u32 = 4;
const F_GLIDE: u32 = 8;
const F_FLY: u32 = 16;
const F_FALL: u32 = 32;
const F_SHIELD: u32 = 64;

#[derive(Default)]
struct KState {
    opts: Opts,
    snaps: HashMap<u64, Snap>,
    regions: Vec<Region>,
    region_ids: HashMap<String, u32>,
    /// チャンク → 範囲（広すぎる物は big）
    grid: HashMap<(i32, i32, i32), Vec<u32>>,
    big: Vec<u32>,
    region_gen: u64,
    watches: Vec<Watch>,
    /// 近くにいる（プレイヤーの runtime id, 見張りの番号, 相手の runtime id）
    near: std::collections::HashSet<(u64, u32, u64)>,
    /// tickEnd の TPS（最後の 20 回の時刻）
    tick_times: std::collections::VecDeque<Instant>,
    /// 前の scan の購読（新しく購読された物があれば、写しを取り直して最初の比べで出さない）
    last_subs: [u64; WORDS],
    /// KARO_KEVENTS_PROF=1: scan の時間（回数・合計 µs・最大）
    prof: Option<(u64, u64, u64)>,
}

/// 範囲の登録（N.k_region_set）。json: {dimension, min, max} か {dimension, center, radius, height?}。空いていなければ上書き
pub(crate) fn region_set(id: &str, j: &str) -> std::result::Result<(), String> {
    let j: J = serde_json::from_str(j).map_err(|e| e.to_string())?;
    let v3 = |k: &str| -> Option<[f64; 3]> {
        let a = &j[k];
        Some([a["x"].as_f64()?, a["y"].as_f64()?, a["z"].as_f64()?])
    };
    let dim = j["dimension"].as_i64().unwrap_or(0) as i32;
    let shape = if let (Some(a), Some(b)) = (v3("min"), v3("max")) {
        let min = [a[0].min(b[0]), a[1].min(b[1]), a[2].min(b[2])];
        let max = [a[0].max(b[0]), a[1].max(b[1]), a[2].max(b[2])];
        Shape::Box { min, max }
    } else if let (Some(c), Some(r)) = (v3("center"), j["radius"].as_f64()) {
        if !(r.is_finite() && r > 0.0) {
            return Err("radius は正の数".into());
        }
        match j["height"].as_f64() {
            Some(h) => Shape::Cyl { c: [c[0], c[2]], r2: r * r, y0: c[1], y1: c[1] + h },
            None => Shape::Sphere { c, r2: r * r },
        }
    } else {
        return Err("min と max か、center と radius が要る".into());
    };
    let reg = Region { id: id.to_string(), dim, shape, alive: true };
    ST.with(|s| {
        let mut s = s.borrow_mut();
        if let Some(&i) = s.region_ids.get(id) {
            unindex(&mut s, i);
            s.regions[i as usize] = reg;
            index(&mut s, i);
        } else {
            // 消した席を使い回す
            let i = match s.regions.iter().position(|r| !r.alive) {
                Some(i) => {
                    s.regions[i] = reg;
                    i as u32
                }
                None => {
                    s.regions.push(reg);
                    (s.regions.len() - 1) as u32
                }
            };
            s.region_ids.insert(id.to_string(), i);
            index(&mut s, i);
        }
        s.region_gen += 1;
    });
    Ok(())
}

fn index(s: &mut KState, i: u32) {
    let r = &s.regions[i as usize];
    let (x0, z0, x1, z1) = r.chunks();
    let dim = r.dim;
    if (x1 - x0 + 1) as i64 * (z1 - z0 + 1) as i64 > 256 {
        s.big.push(i);
        return;
    }
    for x in x0..=x1 {
        for z in z0..=z1 {
            s.grid.entry((dim, x, z)).or_default().push(i);
        }
    }
}

fn unindex(s: &mut KState, i: u32) {
    s.big.retain(|&x| x != i);
    let r = &s.regions[i as usize];
    let (x0, z0, x1, z1) = r.chunks();
    let dim = r.dim;
    if (x1 - x0 + 1) as i64 * (z1 - z0 + 1) as i64 > 256 {
        return;
    }
    for x in x0..=x1 {
        for z in z0..=z1 {
            if let Some(v) = s.grid.get_mut(&(dim, x, z)) {
                v.retain(|&y| y != i);
                if v.is_empty() {
                    s.grid.remove(&(dim, x, z));
                }
            }
        }
    }
}

/// 範囲を消す（N.k_region_del）。中にいた人へは regionLeave を出す（次の scan）
pub(crate) fn region_del(id: &str) -> bool {
    ST.with(|s| {
        let mut s = s.borrow_mut();
        let Some(i) = s.region_ids.remove(id) else { return false };
        unindex(&mut s, i);
        s.regions[i as usize].alive = false;
        s.region_gen += 1;
        true
    })
}

/// 全部の範囲の名前（N.k_region_ids）
pub(crate) fn region_ids() -> Vec<String> {
    ST.with(|s| s.borrow().region_ids.keys().cloned().collect())
}

/// その人が今いる範囲（N.k_region_of。runtime id）
pub(crate) fn region_of(rid: u64) -> Vec<String> {
    ST.with(|s| {
        let s = s.borrow();
        s.snaps.get(&rid).map(|x| x.regions.iter().filter_map(|&i| s.regions.get(i as usize).filter(|r| r.alive).map(|r| r.id.clone())).collect()).unwrap_or_default()
    })
}

/// 点が入っている範囲（N.k_region_at）
pub(crate) fn region_at(dim: i32, p: [f64; 3]) -> Vec<String> {
    ST.with(|s| {
        let s = s.borrow();
        regions_at(&s, dim, p).into_iter().map(|i| s.regions[i as usize].id.clone()).collect()
    })
}

/// 範囲が 1 つでも登録されているか（ブロックの変化などを範囲で絞る担当が先に見る）
pub fn any_regions() -> bool {
    ST.with(|s| !s.borrow().region_ids.is_empty())
}

/// 点が登録した範囲のどれかに入っているか
pub fn region_hit(dim: i32, p: [f64; 3]) -> bool {
    ST.with(|s| !regions_at(&s.borrow(), dim, p).is_empty())
}

/// 点が、名前で指定した範囲のどれかに入っているか（A: blockChange の regionIds の絞り）
pub fn region_hit_named(dim: i32, p: [f64; 3], ids: &[String]) -> bool {
    ST.with(|s| {
        let s = s.borrow();
        regions_at(&s, dim, p).into_iter().any(|i| ids.iter().any(|x| *x == s.regions[i as usize].id))
    })
}

/// 点が入っている範囲の id（イベントの欄に入れるとき）
pub fn region_ids_at(dim: i32, p: [f64; 3]) -> Vec<String> {
    region_at(dim, p)
}

fn regions_at(s: &KState, dim: i32, p: [f64; 3]) -> Vec<u32> {
    let key = (dim, (p[0].floor() as i32) >> 4, (p[2].floor() as i32) >> 4);
    let mut v: Vec<u32> = s.grid.get(&key).into_iter().flatten().chain(s.big.iter()).copied().filter(|&i| s.regions[i as usize].contains(dim, p)).collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// 近くの見張り（N.k_near_set）。json: {types: [..], radius, leaveRadius?}
pub(crate) fn near_set(id: &str, j: &str) -> std::result::Result<(), String> {
    let j: J = serde_json::from_str(j).map_err(|e| e.to_string())?;
    let r = j["radius"].as_f64().filter(|r| r.is_finite() && *r > 0.0 && *r <= 256.0).ok_or("radius は 0 より大きく 256 まで")? as f32;
    let l = j["leaveRadius"].as_f64().map(|x| x as f32).unwrap_or(r + 1.0).max(r);
    let types: Vec<String> = j["types"].as_array().map(|a| a.iter().filter_map(|x| x.as_str()).map(|t| if t.contains(':') { t.to_string() } else { format!("minecraft:{t}") }).collect()).unwrap_or_default();
    if types.is_empty() {
        return Err("types（エンティティの種類）が要る".into());
    }
    let w = Watch { id: id.to_string(), types, near2: r * r, far2: l * l, alive: true };
    ST.with(|s| {
        let mut s = s.borrow_mut();
        match s.watches.iter().position(|x| x.id == id && x.alive) {
            Some(i) => s.watches[i] = w,
            None => match s.watches.iter().position(|x| !x.alive) {
                Some(i) => s.watches[i] = w,
                None => s.watches.push(w),
            },
        }
    });
    Ok(())
}

/// 見張りを消す（N.k_near_del）。近くにいた分の entityFar は出さない
pub(crate) fn near_del(id: &str) -> bool {
    ST.with(|s| {
        let mut s = s.borrow_mut();
        let Some(i) = s.watches.iter().position(|x| x.id == id && x.alive) else { return false };
        s.watches[i].alive = false;
        let i = i as u32;
        s.near.retain(|x| x.1 != i);
        true
    })
}

/// subscribe の options（N.k_opts）: playerInput の buttons（名前）
pub(crate) fn set_opts(j: &str) {
    let j: J = serde_json::from_str(j).unwrap_or(J::Null);
    let mut mask = 0u128;
    if let Some(a) = j["inputButtons"].as_array() {
        for n in a.iter().filter_map(|x| x.as_str()) {
            if let Some(i) = INPUT_NAMES.iter().position(|x| *x == n) {
                mask |= 1u128 << i;
            }
        }
    }
    ST.with(|s| s.borrow_mut().opts.input_mask = mask);
}

// ---- 入力（PlayerAuthInput の InputData。gophertunnel の InputFlag の並び）----

/// InputData の印の名前（番号 = ビット）。Java はこのうち Up・Down・Left・Right・JumpDown・Jumping・SneakDown・Sneaking・
/// SprintDown・Sprinting・StartJumping・StartSprinting・StopSprinting・StartSneaking・StopSneaking・StartSwimming・StopSwimming・
/// StartGliding・StopGliding・MissedSwing（腕を振った）・PerformItemInteraction（使う）・VerticalCollision・HorizontalCollision だけ
pub const INPUT_NAMES: &[&str] = &[
    "Ascend",
    "Descend",
    "NorthJump",
    "JumpDown",
    "SprintDown",
    "ChangeHeight",
    "Jumping",
    "AutoJumpingInWater",
    "Sneaking",
    "SneakDown",
    "Up",
    "Down",
    "Left",
    "Right",
    "UpLeft",
    "UpRight",
    "WantUp",
    "WantDown",
    "WantDownSlow",
    "WantUpSlow",
    "Sprinting",
    "AscendBlock",
    "DescendBlock",
    "SneakToggleDown",
    "PersistSneak",
    "StartSprinting",
    "StopSprinting",
    "StartSneaking",
    "StopSneaking",
    "StartSwimming",
    "StopSwimming",
    "StartJumping",
    "StartGliding",
    "StopGliding",
    "PerformItemInteraction",
    "PerformBlockActions",
    "PerformItemStackRequest",
    "HandledTeleport",
    "Emoting",
    "MissedSwing",
    "StartCrawling",
    "StopCrawling",
    "StartFlying",
    "StopFlying",
    "ClientAckServerData",
    "ClientPredictedVehicle",
    "PaddlingLeft",
    "PaddlingRight",
    "BlockBreakingDelayEnabled",
    "HorizontalCollision",
    "VerticalCollision",
    "DownLeft",
    "DownRight",
    "StartUsingItem",
    "CameraRelativeMovementEnabled",
    "RotControlledByMoveDirection",
    "StartSpinAttack",
    "StopSpinAttack",
    "IsHotbarTouchOnly",
    "JumpReleasedRaw",
    "JumpPressedRaw",
    "JumpCurrentRaw",
    "SneakReleasedRaw",
    "SneakPressedRaw",
    "SneakCurrentRaw",
    "InternalUpdate",
];

/// その時だけ立つ印（押した瞬間として pressed に入れ、離したは出さない）
const PULSE: &[usize] = &[25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 39, 40, 41, 42, 43, 44, 53, 56, 57, 59, 60, 62, 63, 65];

fn pulse_mask() -> u128 {
    PULSE.iter().fold(0u128, |m, &b| m | (1u128 << b))
}

fn names_of(bits: u128) -> Vec<&'static str> {
    (0..INPUT_NAMES.len()).filter(|&i| bits & (1u128 << i) != 0).map(|i| INPUT_NAMES[i]).collect()
}

/// 入力の印を受けた（統合版: session.rs の PlayerAuthInput、Java: java/input.rs）。prev は前の印
pub fn input(s: &Session, prev: u128, now: u128) {
    if !wants(K::INPUT) {
        return;
    }
    let all = (1u128 << INPUT_NAMES.len()) - 1;
    let pm = pulse_mask();
    let mask = ST.with(|x| x.borrow().opts.input_mask);
    let mask = if mask == 0 { all } else { mask };
    let held = (prev ^ now) & !pm & mask & all;
    let pulses = now & pm & mask;
    if held == 0 && pulses == 0 {
        return;
    }
    let pressed = (held & now) | pulses;
    let released = held & prev;
    after(K::INPUT, json!({ "player": pdesc(s), "pressed": names_of(pressed), "released": names_of(released), "held": names_of(now & !pm & all), "mv": s.move_vec, "mode": s.input_mode }));
}

/// 動かす向き（MoveVector）が変わった
pub fn move_vector(s: &Session, prev: [f32; 2]) {
    if wants(K::MOVE_VEC) && prev != s.move_vec {
        after(K::MOVE_VEC, json!({ "player": pdesc(s), "prev": prev, "mv": s.move_vec }));
    }
}

/// ブロックを掘る操作（統合版: PlayerAuthInput の BlockActions 0 始め・1 やめ・2 終わり・18 続ける、Java: PLAYER_ACTION 0・1・2）
pub fn dig(s: &Session, shared: &Shared, pos: [i32; 3], face: i32, action: i32) {
    if !wants(K::DIG) {
        return;
    }
    let a = match action {
        0 => "Start",
        1 => "Abort",
        2 => "Stop",
        18 => "Continue",
        _ => return,
    };
    let _d = crate::game::dim::enter(s.dim);
    let rid = shared.world().and_then(|w| w.block_at(pos, &shared.blocks, shared.air, shared.fallback_block)).unwrap_or(shared.air);
    after(K::DIG, json!({ "player": pdesc(s), "block": bdesc(shared, s.dim, pos, rid), "face": face, "action": a }));
}

/// 跳んだ（survival::on_input の START_JUMPING。統合版も Java もここを通る）
pub fn jump(s: &Session) {
    if wants(K::JUMP) {
        after(K::JUMP, json!({ "player": pdesc(s) }));
    }
}

/// 着地した（session.rs の update_fall。落ちた高さ・足の下のブロック）
pub fn land(s: &Session, shared: &Shared, fall: f32, block: u32, at: [i32; 3]) {
    if wants(K::LAND) && fall > 0.0 {
        after(K::LAND, json!({ "player": pdesc(s), "fall": fall, "block": bdesc(shared, s.dim, at, block), "gliding": s.body.gliding }));
    }
}

/// エリトラで滑空を始める前。止めたら true（survival::on_input）
pub fn glide_before(s: &Session) -> bool {
    wants(K::GLIDE_B) && cancelled(&before(K::GLIDE_B, json!({ "player": pdesc(s), "on": true })))
}

/// 乗る前。止めたら true（mobs/ride.rs の mount）
pub fn mount_before(s: &Session, m: &crate::game::mobs::Mob) -> bool {
    wants(K::MOUNT_B) && cancelled(&before(K::MOUNT_B, json!({ "rider": pdesc(s), "mount": mdesc(m) })))
}

/// 畑を踏み荒らす前（players.rs の Event::Trample。性能の担当の作）。止めたら true
pub fn trample_before(s: &Session, shared: &Shared, pos: [i32; 3], fall: f32, rid: u32) -> bool {
    wants(K::TRAMPLE_B) && cancelled(&before(K::TRAMPLE_B, json!({ "entity": pdesc(s), "block": bdesc(shared, s.dim, pos, rid), "fall": fall })))
}

/// 額縁から物を取る前（blocks::frame_punch。統合版の叩く・壊す、Java の叩く）。止めたら true
pub fn frame_take_before(s: &Session, shared: &Shared, pos: [i32; 3], rid: u32, item: &crate::game::items::Stack) -> bool {
    wants(K::FRAME_TAKE_B) && cancelled(&before(K::FRAME_TAKE_B, json!({ "player": pdesc(s), "block": bdesc(shared, s.dim, pos, rid), "item": idesc(shared, Some(item)) })))
}

/// 額縁から物を取った（落とした・クリエイティブで消した）
pub fn frame_take_after(s: &Session, shared: &Shared, pos: [i32; 3], rid: u32, item: &crate::game::items::Stack) {
    if wants(K::FRAME_TAKE) {
        after(K::FRAME_TAKE, json!({ "player": pdesc(s), "block": bdesc(shared, s.dim, pos, rid), "item": idesc(shared, Some(item)) }));
    }
}

/// tick の終わり（main.rs。その tick に本体が使った ms）
pub fn tick_end(tick: u64, ms: f32) {
    if !active() {
        return;
    }
    let now = Instant::now();
    let tps = ST.with(|s| {
        let mut s = s.borrow_mut();
        s.tick_times.push_back(now);
        while s.tick_times.len() > 21 {
            s.tick_times.pop_front();
        }
        let n = s.tick_times.len();
        if n < 2 {
            return 20.0;
        }
        let dt = now.duration_since(s.tick_times[0]).as_secs_f64();
        if dt <= 0.0 {
            20.0
        } else {
            ((n - 1) as f64 / dt).min(20.0)
        }
    });
    if wants(K::TICK_END) {
        after(K::TICK_END, json!({ "tick": tick, "ms": ms, "tps": tps }));
    }
}

// ---- 毎 tick の比べ（script::tick の初め）----

const SCAN: &[K] = &[
    K::SNEAK,
    K::SPRINT,
    K::SWIM,
    K::GLIDE,
    K::FLY,
    K::FALL,
    K::SHIELD,
    K::HELD,
    K::EQUIP,
    K::MOUNT,
    K::DISMOUNT,
    K::XP,
    K::FOOD,
    K::CHUNK,
    K::FEET,
    K::REGION_IN,
    K::REGION_IN_B,
    K::REGION_OUT,
    K::NEAR,
    K::FAR,
    K::PING,
];

fn same(a: Option<&crate::game::items::Stack>, b: Option<&crate::game::items::Stack>) -> bool {
    let a = a.filter(|x| !x.is_empty());
    let b = b.filter(|x| !x.is_empty());
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => x.same_kind(y) && x.count == y.count,
        _ => false,
    }
}

const EQUIP_SLOTS: [&str; 5] = ["Head", "Chest", "Legs", "Feet", "Offhand"];

/// 毎 tick（script::tick の初め）。前の写しと比べ、変わった所だけイベントにする
pub fn scan(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, ents: &Entities) {
    if !wants_any(SCAN) {
        return;
    }
    // 1) 比べて、出すものを集める（ここではセッションを借りたまま JS を呼ばない）
    let mut evs: Vec<(K, J)> = vec![];
    let mut enter_b: Vec<(ConnId, u64, u32, [f32; 3], J)> = vec![];
    let regions_on = wants_any(&[K::REGION_IN, K::REGION_IN_B, K::REGION_OUT]);
    let near_on = wants_any(&[K::NEAR, K::FAR]);
    let t0 = Instant::now();
    ST.with(|st| {
        let mut st = st.borrow_mut();
        let st = &mut *st;
        // 新しく購読された物がある: 今の状態を写しに取り直す（購読した瞬間に「変わった」を出さない。入っている範囲は残す）
        let subs = SUBS.with(|s| s.get());
        if (0..WORDS).any(|i| subs[i] & !st.last_subs[i] != 0) {
            for x in st.snaps.values_mut() {
                x.init = false;
            }
        }
        st.last_subs = subs;
        let mut seen: Vec<u64> = Vec::with_capacity(sessions.len());
        for (&cid, s) in sessions.iter() {
            if s.state != State::InGame {
                continue;
            }
            seen.push(s.runtime_id);
            let b = &s.body;
            let mut f = 0;
            for (on, bit) in [(b.sneaking, F_SNEAK), (b.sprinting, F_SPRINT), (b.swimming, F_SWIM), (b.gliding, F_GLIDE), (b.flying, F_FLY), (s.falling(), F_FALL), (b.blocking, F_SHIELD)] {
                if on {
                    f |= bit;
                }
            }
            let feet = [s.position[0] as f64, s.position[1] as f64 - 1.62, s.position[2] as f64];
            let fb = [feet[0].floor() as i32, feet[1].floor() as i32, feet[2].floor() as i32];
            let chunk = (s.dim, fb[0] >> 4, fb[2] >> 4);
            let (level, _) = b.level();
            let snap = st.snaps.entry(s.runtime_id).or_default();
            let first = !snap.init;
            snap.init = true;
            let p = || pdesc(s);
            // 状態の印
            if !first {
                let ch = f ^ snap.flags;
                for (bit, k, field) in [(F_SNEAK, K::SNEAK, "isSneaking"), (F_SPRINT, K::SPRINT, "isSprinting"), (F_SWIM, K::SWIM, "isSwimming"), (F_GLIDE, K::GLIDE, "isGliding"), (F_FLY, K::FLY, "isFlying"), (F_SHIELD, K::SHIELD, "isBlocking")] {
                    if ch & bit != 0 && wants(k) {
                        evs.push((k, json!({ "player": p(), "on": f & bit != 0, "f": field })));
                    }
                }
                if ch & F_FALL != 0 && f & F_FALL != 0 && wants(K::FALL) {
                    evs.push((K::FALL, json!({ "player": p() })));
                }
            }
            snap.flags = f;
            // 手の物
            let held = s.inv.held();
            if wants(K::HELD) && (snap.held_slot != s.inv.held_slot || !same(snap.held.as_ref(), held)) {
                if !first {
                    evs.push((K::HELD, json!({ "player": p(), "slot": s.inv.held_slot, "prevSlot": snap.held_slot, "before": idesc(shared, snap.held.as_ref().filter(|x| !x.is_empty())), "item": idesc(shared, held.filter(|x| !x.is_empty())) })));
                }
                snap.held_slot = s.inv.held_slot;
                snap.held = held.cloned();
            }
            // 装備（頭・胴・脚・足・左手）
            if wants(K::EQUIP) {
                for (i, name) in EQUIP_SLOTS.iter().enumerate() {
                    let cur = if i < 4 { s.inv.armor.get(i).and_then(|x| x.as_ref()) } else { s.inv.offhand.first().and_then(|x| x.as_ref()) };
                    if !same(snap.equip[i].as_ref(), cur) {
                        if !first {
                            evs.push((K::EQUIP, json!({ "player": p(), "slot": name, "before": idesc(shared, snap.equip[i].as_ref().filter(|x| !x.is_empty())), "item": idesc(shared, cur.filter(|x| !x.is_empty())) })));
                        }
                        snap.equip[i] = cur.cloned();
                    }
                }
            }
            // 乗る・降りる
            let riding = b.riding.map(|r| r.0);
            if riding != snap.riding {
                if !first {
                    if let Some(old) = snap.riding {
                        if wants(K::DISMOUNT) {
                            evs.push((K::DISMOUNT, json!({ "rider": p(), "mount": ent_desc(ents, old) })));
                        }
                    }
                    if let Some(new) = riding {
                        if wants(K::MOUNT) {
                            evs.push((K::MOUNT, json!({ "rider": p(), "mount": ent_desc(ents, new) })));
                        }
                    }
                }
                snap.riding = riding;
            }
            // 経験値・レベル
            let xt = b.xp_total();
            if xt != snap.xp || level != snap.level {
                if !first && wants(K::XP) {
                    evs.push((K::XP, json!({ "player": p(), "prevXp": snap.xp, "xp": xt, "prevLevel": snap.level, "level": level })));
                }
                snap.xp = xt;
                snap.level = level;
            }
            // 空腹
            if b.food != snap.food {
                if !first && wants(K::FOOD) {
                    evs.push((K::FOOD, json!({ "player": p(), "prev": snap.food, "food": b.food, "saturation": b.saturation })));
                }
                snap.food = b.food;
            }
            // チャンク
            if chunk != snap.chunk {
                if !first && wants(K::CHUNK) {
                    evs.push((K::CHUNK, json!({ "player": p(), "from": [snap.chunk.1, snap.chunk.2], "fromDim": snap.chunk.0, "to": [chunk.1, chunk.2], "dim": chunk.0 })));
                }
                snap.chunk = chunk;
            }
            // 足のブロック（種類が変わった時。動いていなければ読まない）
            if wants(K::FEET) && snap.feet.map(|x| x.0) != Some(fb) {
                let _d = crate::game::dim::enter(s.dim);
                let rid = shared.world().and_then(|w| w.block_at(fb, &shared.blocks, shared.air, shared.fallback_block)).unwrap_or(shared.air);
                let name = |r: u32| shared.blocks.by_hash(r).map(|x| x.name.as_str()).unwrap_or("");
                if let Some((_, old)) = snap.feet {
                    if name(old) != name(rid) && !first {
                        evs.push((K::FEET, json!({ "player": p(), "block": bdesc(shared, s.dim, fb, rid), "prevType": name(old) })));
                    }
                }
                snap.feet = Some((fb, rid));
            }
            // 通信の遅延（10 ms 以上変わった時）
            if wants(K::PING) {
                if let Some(ms) = s.ping_ms {
                    if snap.ping.is_none_or(|o| (o - ms).abs() >= 10.0) {
                        if !first {
                            evs.push((K::PING, json!({ "player": p(), "prev": snap.ping, "ping": ms })));
                        }
                        snap.ping = Some(ms);
                    }
                }
            }
            // 範囲（足のブロックか範囲の表が変わった時だけ調べる）
            let prev_pos = snap.pos;
            snap.pos = s.position;
            if regions_on {
                let key = (s.dim, fb, st.region_gen);
                let snap = st.snaps.get_mut(&s.runtime_id).unwrap();
                if snap.reg_at != Some(key) {
                    snap.reg_at = Some(key);
                    let now = regions_at(st, s.dim, feet);
                    let snap = st.snaps.get_mut(&s.runtime_id).unwrap();
                    let old = std::mem::take(&mut snap.regions);
                    let mut keep = vec![];
                    for &i in &old {
                        if !now.contains(&i) {
                            if wants(K::REGION_OUT) {
                                let r = &st.regions[i as usize];
                                evs.push((K::REGION_OUT, json!({ "player": p(), "id": r.id, "dim": s.dim })));
                            }
                        } else {
                            keep.push(i);
                        }
                    }
                    for &i in &now {
                        if old.contains(&i) {
                            continue;
                        }
                        let r = &st.regions[i as usize];
                        if wants(K::REGION_IN_B) && !first {
                            // 止められたら入らない（後で戻す。入ったことにしない）
                            enter_b.push((cid, s.runtime_id, i, prev_pos, json!({ "player": p(), "id": r.id, "dim": s.dim })));
                            continue;
                        }
                        if wants(K::REGION_IN) {
                            evs.push((K::REGION_IN, json!({ "player": p(), "id": r.id, "dim": s.dim })));
                        }
                        keep.push(i);
                    }
                    keep.sort_unstable();
                    let snap = st.snaps.get_mut(&s.runtime_id).unwrap();
                    snap.regions = keep;
                }
            }
        }
        // 抜けた人の写しを捨てる
        if st.snaps.len() != seen.len() {
            st.snaps.retain(|k, _| seen.contains(k));
            st.near.retain(|x| seen.contains(&x.0));
        }
        if near_on && st.watches.iter().any(|w| w.alive) {
            near_scan(st, sessions, ents, &mut evs);
        }
        // 費用を測る（KARO_KEVENTS_PROF=1。1200 回ごとに平均と最大）
        if PROF.with(|p| *p) {
            let us = t0.elapsed().as_micros() as u64;
            let p = st.prof.get_or_insert((0, 0, 0));
            p.0 += 1;
            p.1 += us;
            p.2 = p.2.max(us);
            if p.0 >= 1200 {
                eprintln!("kevents-prof: scan {} 回 平均 {:.1} µs 最大 {} µs（{} 人・範囲 {}・見張り {}）", p.0, p.1 as f64 / p.0 as f64, p.2, sessions.len(), st.region_ids.len(), st.watches.iter().filter(|w| w.alive).count());
                *p = (0, 0, 0);
            }
        }
    });
    // 2) before（範囲に入る）: 止められたら前の位置へ戻す
    for (cid, rid, i, back, j) in enter_b {
        let id = j["id"].clone();
        let dim = j["dim"].clone();
        let r = before(K::REGION_IN_B, j);
        let Some(s) = sessions.get_mut(&cid) else { continue };
        if cancelled(&r) {
            s.teleport(back);
            // 戻した位置で調べ直させる
            ST.with(|st| {
                if let Some(x) = st.borrow_mut().snaps.get_mut(&rid) {
                    x.reg_at = None;
                    x.pos = back;
                }
            });
            continue;
        }
        ST.with(|st| {
            if let Some(x) = st.borrow_mut().snaps.get_mut(&rid) {
                if !x.regions.contains(&i) {
                    x.regions.push(i);
                    x.regions.sort_unstable();
                }
            }
        });
        if wants(K::REGION_IN) {
            evs.push((K::REGION_IN, json!({ "player": pdesc(s), "id": id, "dim": dim })));
        }
    }
    for (k, j) in evs {
        after(k, j);
    }
}

/// 乗り物・近くの相手（モブか、ほかのプレイヤー）
fn ent_desc(ents: &Entities, rid: u64) -> J {
    match ents.mobs.list.get(&rid) {
        Some(m) => mdesc(m),
        None => json!({ "id": rid.to_string(), "p": 0 }),
    }
}

fn near_scan(st: &mut KState, sessions: &HashMap<ConnId, Session>, ents: &Entities, evs: &mut Vec<(K, J)>) {
    // 見張る種類のモブだけ先に集める（モブの数 × 見張りの数）
    let mut cands: Vec<(u32, u64, i32, [f32; 3], Option<&crate::game::mobs::Mob>, Option<&Session>)> = vec![];
    for (wi, w) in st.watches.iter().enumerate().filter(|(_, w)| w.alive) {
        for m in ents.mobs.list.values() {
            if m.dead.is_none() && w.types.iter().any(|t| *t == m.def().id) {
                cands.push((wi as u32, m.rid, m.dim, m.pos, Some(m), None));
            }
        }
        if w.types.iter().any(|t| t == "minecraft:player") {
            for o in sessions.values().filter(|o| o.state == State::InGame && !o.dead) {
                cands.push((wi as u32, o.runtime_id, o.dim, [o.position[0], o.position[1] - 1.62, o.position[2]], None, Some(o)));
            }
        }
    }
    let mut now: std::collections::HashSet<(u64, u32, u64)> = std::collections::HashSet::new();
    for s in sessions.values().filter(|s| s.state == State::InGame) {
        let me = [s.position[0], s.position[1] - 1.62, s.position[2]];
        for &(wi, rid, dim, pos, m, o) in &cands {
            if dim != s.dim || rid == s.runtime_id {
                continue;
            }
            let d2: f32 = (0..3).map(|i| (pos[i] - me[i]).powi(2)).sum();
            let w = &st.watches[wi as usize];
            let key = (s.runtime_id, wi, rid);
            let was = st.near.contains(&key);
            if d2 <= w.near2 || (was && d2 <= w.far2) {
                now.insert(key);
                if !was && wants(K::NEAR) {
                    let e = m.map(mdesc).or_else(|| o.map(pdesc)).unwrap_or(J::Null);
                    evs.push((K::NEAR, json!({ "player": pdesc(s), "e": e, "id": w.id, "dist": d2.sqrt() })));
                }
            }
        }
    }
    if wants(K::FAR) {
        for key in st.near.difference(&now) {
            let Some(s) = sessions.values().find(|s| s.runtime_id == key.0) else { continue };
            let e = ents.mobs.list.get(&key.2).map(mdesc).or_else(|| sessions.values().find(|o| o.runtime_id == key.2).map(pdesc)).unwrap_or_else(|| json!({ "id": key.2.to_string(), "p": 0 }));
            evs.push((K::FAR, json!({ "player": pdesc(s), "e": e, "id": st.watches[key.1 as usize].id })));
        }
    }
    st.near = now;
}
