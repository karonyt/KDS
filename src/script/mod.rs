//! ScriptAPI（@minecraft/server・server-ui・server-net・server-admin・server-gametest）を QuickJS で動かす。
//!
//! - スクリプトは JS のまま動かし、API の中身（プレイヤー・ワールド・保存・通信・フォーム）は Rust（host.rs）が持つ。
//!   JS 側（js/prelude.js）は API の形に合わせる薄い層。名前と列挙の値は js/api.json（ディスク上の index.d.ts から作る）。
//! - パックは `<ワールド>/world_behavior_packs.json` の順に、`<KARO_ROOT>/behavior_packs`・`development_behavior_packs`（KARO_BP_DIRS）から探し、
//!   manifest.json の `script` モジュール（entry）を読む。パックごとに別の文脈（グローバルが別。BDS と同じ）、ランタイムは 1 つ。
//! - スクリプトを持つパックが無ければ何も起こさない（`active()` が false。ほかの所の差し込みは何もしない）。
//! - ゲームの tick と同じ流れで動く（main の tick の中で `tick()`）。1 tick の時間は KARO_SCRIPT_STATS=1 で出す。
//! - 作っていない API は「未実装: 名前」を 1 回だけ出し、回数を数える（KARO_SCRIPT_MISSING_DUMP=<ファイル> で止めるときに書く）。

pub(crate) mod enhancer;
pub mod block_dyp;
pub mod events;
mod gc;
pub mod host;
pub mod kevents;
pub mod kevents_cont;
pub mod kevents_dmg;
pub mod kevents_text;
pub mod kevents_work;
pub mod kevents_blocks;
// ==== F: 地図（jfx） ここから ====
pub mod kevents_maps;
pub mod kevents_drops;
/// karo.display（その人にだけ見せる表示。js/api/99-karo-display.js）
pub mod kdisplay;
// ==== F ここまで ====
pub mod net;
pub(crate) mod qbc;
pub(crate) mod share;
pub mod dp_clean;
pub mod store;

use crate::game::commands::{self, Ent};
use crate::game::entities::Entities;
use crate::game::items::Rng;
use crate::game::players::Outbox;
use crate::game::session::{Session, Shared, State};
use crate::nethernet::server::ConnId;
use rquickjs::loader::{Loader, Resolver};
use rquickjs::{Context, Ctx, Function, Module, Runtime};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

static ACTIVE: AtomicBool = AtomicBool::new(false);

/// スクリプトが動いているか（パックが無ければ false。差し込みはこれだけ見て帰る）
#[inline]
pub fn active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

pub(crate) const API_JSON_BUILTIN: &str = include_str!("js/api.json");
/// 名前の表。KARO_SCRIPT_JS_DIR があり、その 1 つ上に api.json があればそれを（作り直さずに試すとき）
pub(crate) fn api_json() -> &'static str {
    static S: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    S.get_or_init(|| {
        std::env::var("KARO_SCRIPT_JS_DIR")
            .ok()
            .and_then(|d| std::fs::read_to_string(Path::new(&d).join("../api.json")).ok())
            .unwrap_or_else(|| API_JSON_BUILTIN.to_string())
    })
}
/// JS 側の部品（API ごと）。この順に 1 つの関数 `(function (N, API) { … })(__karo_native, __karo_api)` の中へつなぐ。
/// 部品を足すときは js/api/ にファイルを作ってここに 1 行足す（Rust 側の表は host/mod.rs の PARTS）。
const JS_PARTS: &[(&str, &str)] = &[
    ("00-base.js", include_str!("js/api/00-base.js")),
    ("10-entity.js", include_str!("js/api/10-entity.js")),
    ("20-inventory.js", include_str!("js/api/20-inventory.js")),
    ("21-entity-comp.js", include_str!("js/api/21-entity-comp.js")),
    ("30-dynprop.js", include_str!("js/api/30-dynprop.js")),
    ("40-dimension.js", include_str!("js/api/40-dimension.js")),
    ("50-scoreboard.js", include_str!("js/api/50-scoreboard.js")),
    ("60-world.js", include_str!("js/api/60-world.js")),
    ("61-system.js", include_str!("js/api/61-system.js")),
    ("62-world-cd.js", include_str!("js/api/62-world-cd.js")),
    ("62-blockcomp-data.js", include_str!("js/api/62-blockcomp-data.js")),
    ("63-item-more.js", include_str!("js/api/63-item-more.js")),
    ("63-world1.js", include_str!("js/api/63-world1.js")),
    ("64-clock.js", include_str!("js/api/64-clock.js")),
    ("65-player-new.js", include_str!("js/api/65-player-new.js")),
    ("66-virtual-sound.js", include_str!("js/api/66-virtual-sound.js")),
    ("70-commands.js", include_str!("js/api/70-commands.js")),
    ("80-ui.js", include_str!("js/api/80-ui.js")),
    ("81-net.js", include_str!("js/api/81-net.js")),
    ("82-admin.js", include_str!("js/api/82-admin.js")),
    ("83-ui-dd.js", include_str!("js/api/83-ui-dd.js")),
    ("84-sapi-misc.js", include_str!("js/api/84-sapi-misc.js")),
    ("85-gametest.js", include_str!("js/api/85-gametest.js")),
    ("89-s2-late.js", include_str!("js/api/89-s2-late.js")),
    ("89-storage-poi.js", include_str!("js/api/89-storage-poi.js")),
    ("90-modules.js", include_str!("js/api/90-modules.js")),
    ("99-hooks.js", include_str!("js/api/99-hooks.js")),
    ("99-clock-tick.js", include_str!("js/api/99-clock-tick.js")),
    ("99-world1-ev.js", include_str!("js/api/99-world1-ev.js")),
    ("99-sapi-ev.js", include_str!("js/api/99-sapi-ev.js")),
    ("99-karo-display.js", include_str!("js/api/99-karo-display.js")),
    ("99-karo.js", include_str!("js/api/99-karo.js")),
    ("99-karo-view.js", include_str!("js/api/99-karo-view.js")),
    // karo.blocks（ブロックをまとめて置く）
    ("99-karo-blocks.js", include_str!("js/api/99-karo-blocks.js")),
    ("99-karo-mobs.js", include_str!("js/api/99-karo-mobs.js")),
    ("99-prof.js", include_str!("js/api/99-prof.js")),
    ("99-early.js", include_str!("js/api/99-early.js")),
];

/// 部品をつないだ JS。KARO_SCRIPT_JS_DIR=<js/api のフォルダ> ならディスクから読む（作り直さずに試すとき）
fn prelude() -> String {
    let dir = std::env::var("KARO_SCRIPT_JS_DIR").ok();
    let mut s = String::from("(function (N, API) {\n");
    for (name, src) in JS_PARTS {
        let disk = dir.as_ref().and_then(|d| std::fs::read_to_string(Path::new(d).join(name)).ok());
        s.push_str(disk.as_deref().unwrap_or(src));
        s.push('\n');
    }
    s.push_str("})(__karo_native, __karo_api);\n");
    s
}

/// Rust が実際に出すイベント（これ以外を subscribe すると「未実装」に数える）
pub(crate) const EMITTED: &[&str] = &[
    "SystemBeforeEvents.startup",
    // 時計（js/api/64-clock.js が JS の中で出す）
    "WorldAfterEvents.worldClockOnTimeModified",
    // 入れた（購読できる）が、KDS にはエンティティの upgrade を起こす仕組みがまだ無く、いまは出ない（BDS で何が upgrade かは未確認）
    "WorldAfterEvents.entityUpgrade",
    "WorldAfterEvents.worldClockOnPaused",
    "WorldAfterEvents.worldClockOnResumed",
    "WorldAfterEvents.worldClockOnTimeMarker",
    "SystemBeforeEvents.shutdown",
    "SystemAfterEvents.scriptEventReceive",
    "WorldAfterEvents.worldLoad",
    "WorldAfterEvents.playerJoin",
    "WorldAfterEvents.playerSpawn",
    "WorldAfterEvents.playerLeave",
    "WorldBeforeEvents.playerLeave",
    "WorldBeforeEvents.chatSend",
    "WorldAfterEvents.chatSend",
    // A イベント（events.rs の KEYS と同じ並び。出す所は events.rs の説明）
    "WorldAfterEvents.entityDie",
    "WorldAfterEvents.entityHurt",
    "WorldBeforeEvents.entityHurt",
    "WorldAfterEvents.entityHitEntity",
    "WorldAfterEvents.entityHitBlock",
    "WorldAfterEvents.itemUse",
    "WorldBeforeEvents.itemUse",
    "WorldAfterEvents.itemCompleteUse",
    "WorldAfterEvents.itemStartUse",
    "WorldAfterEvents.itemReleaseUse",
    "WorldAfterEvents.playerInteractWithBlock",
    "WorldBeforeEvents.playerInteractWithBlock",
    "WorldAfterEvents.playerInteractWithEntity",
    "WorldBeforeEvents.playerInteractWithEntity",
    "WorldBeforeEvents.playerItemAttackEntity",
    "WorldAfterEvents.playerBreakBlock",
    "WorldBeforeEvents.playerBreakBlock",
    "WorldAfterEvents.playerPlaceBlock",
    "WorldBeforeEvents.playerPlaceBlock",
    "WorldAfterEvents.entitySpawn",
    "WorldAfterEvents.entityLoad",
    "WorldAfterEvents.entityRemove",
    "WorldBeforeEvents.entityRemove",
    "WorldAfterEvents.playerDimensionChange",
    "WorldAfterEvents.effectAdd",
    "WorldBeforeEvents.explosion",
    "WorldAfterEvents.explosion",
    "WorldAfterEvents.buttonPush",
    "WorldAfterEvents.leverAction",
    "WorldAfterEvents.playerHotbarSelectedSlotChange",
    "WorldAfterEvents.playerSwingStart",
    "WorldAfterEvents.playerButtonInput",
    "WorldAfterEvents.playerGameModeChange",
    "WorldAfterEvents.projectileHitEntity",
    "WorldAfterEvents.projectileHitBlock",
    "WorldAfterEvents.pressurePlatePush",
    "WorldBeforeEvents.entityItemPickup",
    "WorldAfterEvents.entityItemPickup",
    "WorldAfterEvents.entityItemDrop",
    "WorldAfterEvents.playerInventoryItemChange",
    "WorldAfterEvents.playerCraftRecipe",
    "WorldAfterEvents.entityTamed",
    "WorldAfterEvents.blockContainerOpened",
    "WorldAfterEvents.blockContainerClosed",
    "WorldAfterEvents.itemStopUse",
    "WorldAfterEvents.playerCursorItemGrab",
    "WorldAfterEvents.playerCursorItemRelease",
    "WorldAfterEvents.playerEmote",
    // server-net（受けたその場で before として呼ぶ。cancel でそのパケットを捨てる）
    "NetworkBeforeEvents.packetReceive",
    // 受け持ち 2 の残り（events.rs の k::DD_TRIGGER〜GAMEMODE_B と同じ並び）
    "WorldAfterEvents.dataDrivenEntityTrigger",
    "WorldAfterEvents.entityContainerOpened",
    "WorldAfterEvents.entityContainerClosed",
    "WorldAfterEvents.entityHeal",
    "WorldBeforeEvents.entityHeal",
    "WorldAfterEvents.entityHealthChanged",
    "WorldAfterEvents.itemStartUseOn",
    "WorldAfterEvents.itemStopUseOn",
    "WorldAfterEvents.playerInputModeChange",
    "WorldAfterEvents.playerInputPermissionCategoryChange",
    "WorldAfterEvents.playerUseNameTag",
    "WorldBeforeEvents.effectAdd",
    "WorldBeforeEvents.playerGameModeChange",
    // 受け持ち 1（host/world1.rs・js/api/99-world1-ev.js）
    "WorldAfterEvents.gameRuleChange",
    "WorldAfterEvents.weatherChange",
    "WorldBeforeEvents.weatherChange",
    "WorldAfterEvents.blockExplode",
    "WorldAfterEvents.pistonActivate",
    "WorldAfterEvents.pressurePlatePop",
    "WorldAfterEvents.targetBlockHit",
    "WorldAfterEvents.tripWireTrip",
    "SystemBeforeEvents.watchdogTerminate",
    "AdminBeforeEvents.asyncPlayerJoin",
    "WorldAfterEvents.messageReceive",
    "WorldAfterEvents.packSettingChange",
    "NetworkBeforeEvents.packetSend",
    // 12/8 sapi2: 1.26.66 で増えた出来事（events.rs の breaking・sneaking。番号は world1::bit で名前から引く）
    "WorldAfterEvents.entityStartSneaking",
    "WorldAfterEvents.entityStopSneaking",
    "WorldAfterEvents.playerStartBreakingBlock",
    "WorldAfterEvents.playerCancelBreakingBlock",
    "WorldBeforeEvents.entityTamed",
    // 2.13.0-beta の出来事。portalActivate は use_item.rs が出す。ほかは購読口だけ（出す元が無い。js/api/99-sapi-ev.js）
    "WorldAfterEvents.portalActivate",
    "WorldAfterEvents.soundCompleted",
    "WorldAfterEvents.virtualContainerClose",
    "WorldAfterEvents.virtualContainerItemChange",
    "WorldBeforeEvents.worldClockOnRestart",
];

/// ゲームからスクリプトへ渡す出来事（tick でまとめて渡す）
/// コマンドの出どころ（scriptevent の sourceType・sourceEntity・initiator・sourceBlock と、独自コマンドの CustomCommandOrigin）。
/// BDS 1.26.70.3（12/26 KaroNp1。#1652）: NPC の会話（ボタン・開いた・閉じた）から直接 → NPCDialogue・その NPC・押した人。
/// コマンドブロックから直接 → Block・そのブロック。それ以外と、間に execute が入ったとき → 実行者がいれば Entity（initiator は無し）、いなければ Server
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Source {
    pub entity: Option<String>,
    pub player: bool,
    pub npc_by: Option<String>,
    pub block: Option<([i32; 3], i32)>,
}

impl Source {
    fn json(&self) -> serde_json::Value {
        let ty = match self {
            Source { npc_by: Some(_), .. } => "NPCDialogue",
            Source { entity: Some(_), .. } => "Entity",
            Source { block: Some(_), .. } => "Block",
            _ => "Server",
        };
        serde_json::json!({"type": ty, "source": self.entity, "player": self.player, "by": self.npc_by, "block": self.block.map(|(p, d)| [p[0], p[1], p[2], d])})
    }
}

/// 次に動かす行が、execute などを挟まずに来た所
#[derive(Clone, Copy)]
pub enum Direct {
    /// NPC の会話（NPC の番号・押した人の番号）
    Npc(u64, u64),
    Block([i32; 3], i32),
}

thread_local! {
    static DIRECT: std::cell::Cell<Option<Direct>> = const { std::cell::Cell::new(None) };
}

/// run_line の直前に置き、終わったら None にする（command_block.rs・commands::tick）
pub fn set_direct(d: Option<Direct>) {
    DIRECT.with(|c| c.set(d));
}

/// コマンドの出どころ。印（DIRECT）は 1 回で消す（この先で動くスクリプトが打ったコマンドに付かないように）
fn source_of(w: &commands::W, ctx: &commands::Ctx) -> Source {
    let direct = DIRECT.with(|c| if w.depth == 0 { c.take() } else { None });
    let pid = |rt: u64| st(|st| st.id_of.get(&rt).cloned()).flatten();
    match ctx.executor {
        Some(Ent::Player(c)) => Source { entity: w.sessions.get(&c).and_then(|s| pid(s.runtime_id)), player: true, ..Default::default() },
        Some(Ent::Mob(r)) | Some(Ent::Item(r)) | Some(Ent::Proj(r)) => {
            let npc_by = match direct {
                Some(Direct::Npc(n, by)) if n == r => pid(by),
                _ => None,
            };
            Source { entity: Some(r.to_string()), npc_by, ..Default::default() }
        }
        None => Source { block: match direct { Some(Direct::Block(p, d)) => Some((p, d)), _ => None }, ..Default::default() },
    }
}

pub(crate) enum Ev {
    Join { id: String, name: String },
    Spawn { id: String, initial: bool },
    Leave { id: String, name: String },
    Chat { rid: u64, id: String, name: String, xuid: String, msg: String },
    ScriptEvent { id: String, msg: String, source: Source },
    Form { form: u32, data: Option<String>, cancel: i32 },
    /// 文脈の中で打たれた独自コマンド（入れ子になったので後で動かす）
    Cmd { pack: usize, name: String, source: Source, line: String },
    /// A イベントの after（events.rs が積む。名前と JSON をそのまま __karo_emit へ）
    Js { name: &'static str, json: String },
}

/// パックの JS の文脈
struct PackJs {
    name: String,
    ctx: Context,
}

struct Engine {
    rt: Runtime,
    packs: Vec<PackJs>,
    world_loaded: bool,
    stats: Stats,
    gc: gc::Log,
}

impl Drop for Engine {
    fn drop(&mut self) {
        // 共有の物（Persistent）は runtime より先に捨てる
        share::clear();
    }
}

#[derive(Default)]
struct Stats {
    on: bool,
    n: u32,
    sum_ms: f64,
    max_ms: f64,
}

/// 生きている間のゲームへの入口（tick・独自コマンド・抜ける人の処理の間だけ置く）
#[derive(Clone, Copy)]
pub(crate) struct Host {
    sessions: *mut HashMap<ConnId, Session>,
    shared: *const Shared,
    out: *mut Outbox,
    ents: *mut Entities,
    rng: *mut Rng,
    tick: u64,
}

/// スクリプトの状態（JS から呼ぶ関数が使う。JS を呼んでいる間も借りられるよう ENGINE とは分ける）
pub(crate) struct St {
    pub store: store::Store,
    /// プレイヤーの id（BDS の Entity.id）→ runtime id
    pub rid_of: HashMap<String, u64>,
    pub id_of: HashMap<u64, String>,
    pub queue: Vec<Ev>,
    /// 未実装の名前 → 呼ばれた回数
    pub missing: HashMap<String, u64>,
    /// 独自コマンド（名前空間つき・小文字）→ (パック, 権限の段)
    pub commands: HashMap<String, (usize, u8)>,
    /// フォームの番号 → (パック, プレイヤーの runtime id)
    pub forms: HashMap<u32, (usize, u64)>,
    pub next_form: u32,
    pub http: net::Http,
    /// server-admin の variables・secrets（<KARO_ROOT>/config/default/ と config/<パックの uuid>/）
    pub root: PathBuf,
    pub pack_uuids: Vec<String>,
}

thread_local! {
    static ENGINE: RefCell<Option<Engine>> = const { RefCell::new(None) };
    pub(crate) static ST: RefCell<Option<St>> = const { RefCell::new(None) };
    static HOST: Cell<Option<Host>> = const { Cell::new(None) };
    /// 読むだけの表（アイテム・ブロック）。main の Arc<Shared> は終わるまで生きている
    static SHARED: Cell<Option<*const Shared>> = const { Cell::new(None) };
    /// これより後まで JS が走ったら止める（無限ループ対策。BDS の watchdog と同じ考え）
    static DEADLINE: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// 表だけ読む（tick の外、モジュールを読んでいる間も使える）
pub(crate) fn shared() -> Option<&'static Shared> {
    // SAFETY: init で main の Arc<Shared> の中を指す。main は終わるまで Arc を持つ。
    SHARED.with(|s| s.get()).map(|p| unsafe { &*p })
}

pub(crate) fn st<R>(f: impl FnOnce(&mut St) -> R) -> Option<R> {
    ST.with(|s| s.borrow_mut().as_mut().map(f))
}

/// ゲームの世界（commands::W）を借りる。tick などの間だけ使える。
pub(crate) fn with_w<R>(f: impl FnOnce(&mut commands::W) -> R) -> Option<R> {
    let h = HOST.with(|h| h.get())?;
    // SAFETY: Host はゲームの main ループの中（同じスレッド）で、借りている参照から作って置き、終わったら外す。
    // JS から呼ばれる関数はその間にしか動かない。入れ子（独自コマンド → JS → runCommand）は同じものを指す。
    let mut w = unsafe { commands::W { sessions: &mut *h.sessions, shared: &*h.shared, ents: &mut *h.ents, out: &mut *h.out, rng: &mut *h.rng, tick: h.tick, depth: 0, ran: 0 } };
    Some(f(&mut w))
}

struct HostGuard(Option<Host>);
impl Drop for HostGuard {
    fn drop(&mut self) {
        HOST.with(|h| h.set(self.0));
    }
}
fn set_host(h: Host) -> HostGuard {
    HostGuard(HOST.with(|x| x.replace(Some(h))))
}
fn host_from_w(w: &mut commands::W) -> Host {
    Host { sessions: w.sessions as *mut _, shared: w.shared as *const _, out: w.out as *mut _, ents: w.ents as *mut _, rng: w.rng as *mut _, tick: w.tick }
}

// ---- パックを探す ----

struct ScriptPack {
    dir: PathBuf,
    name: String,
    uuid: String,
    entry: PathBuf,
}

impl ScriptPack {
    fn entry_abs(&self) -> String {
        let abs = if self.entry.is_absolute() { self.entry.clone() } else { std::env::current_dir().map(|d| d.join(&self.entry)).unwrap_or_else(|_| self.entry.clone()) };
        abs.to_string_lossy().into_owned()
    }
}

/// 準備だけの起動（main.rs の KARO_WARM）: アドオンを翻訳して script-cache に置く。何も動かさず、ワールドも開かない。
/// 入れ替えの前に、人が遊んでいる間に済ませておくための物
pub fn warm(root: &Path, world: Option<&Path>) {
    let Some(world) = world else { return };
    if std::env::var("KARO_SCRIPTS").as_deref() != Ok("1") {
        return;
    }
    let packs = script_packs(root, world);
    if packs.is_empty() {
        return;
    }
    let t = Instant::now();
    let rt = Runtime::new().expect("QuickJS");
    rt.set_gc_threshold(usize::MAX);
    rt.set_max_stack_size(8 << 20);
    rt.set_loader(KaroResolver, KaroLoader { exports: module_exports() });
    qbc::open(root);
    let js = prelude();
    for p in &packs {
        share::warm_next();
        let ctx = Context::full(&rt).expect("QuickJS の文脈");
        ctx.with(|ctx| {
            let r = qbc::global(&ctx, &js).and_then(|_| KaroLoader { exports: module_exports() }.load(&ctx, &p.entry_abs(), None).map(|_| ()));
            if let Err(e) = r {
                report_err(&ctx, &format!("準備: {} を翻訳できない", p.name), e);
            }
        });
    }
    qbc::finish();
    let s = qbc::stat();
    eprintln!("script: 準備 {} パック・翻訳した {} 個（{:?}）・もうあった {} 個（{:?}）", packs.len(), s.compiled, s.compile, s.cached, t.elapsed());
}

fn script_packs(root: &Path, world: &Path) -> Vec<ScriptPack> {
    let mut out = vec![];
    for p in crate::game::addon::find_packs(root, world) {
        let Ok(b) = std::fs::read(p.dir.join("manifest.json")) else { continue };
        let Some(j) = crate::game::addon::parse_json(&b) else { continue };
        let uuid = j["header"]["uuid"].as_str().unwrap_or("").to_ascii_lowercase();
        host::world1::note_settings(&uuid, &j["settings"]);
        for m in j["modules"].as_array().into_iter().flatten() {
            if m["type"].as_str() == Some("script") {
                if let Some(e) = m["entry"].as_str() {
                    out.push(ScriptPack { dir: p.dir.clone(), name: p.name.clone(), uuid: uuid.clone(), entry: p.dir.join(e) });
                }
            }
        }
    }
    out
}

// ---- モジュールの読み込み ----

/// BDS（1.26.66.1 で確かめた）と同じ補い方: 名前の末尾がちょうど `.js` でなければ `.js` を足す。
/// `./a` → a.js・`./x.min` → x.min.js・`./e.mjs` → e.mjs.js（無い）・`./m.JS` → m.JS.js（無い）。フォルダの index.js は読まない。
/// 大文字小文字は区別する。`./m` と `./m.js` は同じモジュール（1 回だけ評価）。
fn with_js(p: String) -> String {
    if p.ends_with(".js") { p } else { p + ".js" }
}

struct KaroResolver;
impl Resolver for KaroResolver {
    fn resolve<'js>(&mut self, _ctx: &Ctx<'js>, base: &str, name: &str, _a: Option<rquickjs::loader::ImportAttributes<'js>>) -> rquickjs::Result<String> {
        if name.starts_with("@minecraft/") {
            return Ok(name.to_string());
        }
        if name.starts_with("./") || name.starts_with("../") {
            let b = Path::new(base).parent().unwrap_or(Path::new("/"));
            let mut p = PathBuf::new();
            for c in b.join(name).components() {
                match c {
                    std::path::Component::ParentDir => {
                        p.pop();
                    }
                    std::path::Component::CurDir => {}
                    c => p.push(c),
                }
            }
            return Ok(with_js(p.to_string_lossy().into_owned()));
        }
        if name.starts_with('/') {
            return Ok(with_js(name.to_string()));
        }
        Err(rquickjs::Error::new_resolving(base, name))
    }
}

struct KaroLoader {
    /// モジュール名 → 出す名前（api.json の分）
    exports: HashMap<String, Vec<String>>,
}
impl Loader for KaroLoader {
    fn load<'js>(&mut self, ctx: &Ctx<'js>, name: &str, _a: Option<rquickjs::loader::ImportAttributes<'js>>) -> rquickjs::Result<Module<'js, rquickjs::module::Declared>> {
        if let Some(names) = self.exports.get(name) {
            let src = format!(
                "const M = globalThis.__karo_mods[{n:?}];\nexport const {{ {list} }} = M;\nexport default M;\n",
                n = name,
                list = names.join(", ")
            );
            return Module::declare(ctx.clone(), name, src);
        }
        if name.starts_with("@minecraft/") {
            return Err(rquickjs::Error::new_loading(name));
        }
        let src = std::fs::read(name).map_err(|_| rquickjs::Error::new_loading(name))?;
        // 中身が同じ大きなデータ（翻訳の表など）はパックの間で 1 つにする（share.rs）
        let src = match String::from_utf8(src) {
            Ok(t) => {
                let pack = Path::new(name).components().rev().nth(2).map(|c| c.as_os_str().to_string_lossy().to_string()).unwrap_or_else(|| name.to_string());
                share::transform(&pack, replace_for(&pack, t)).into_bytes()
            }
            Err(e) => e.into_bytes(),
        };
        qbc::declare(ctx, name, src)
    }
}

/// KARO_SCRIPT_REPLACE=<JSON のファイル>: パックのスクリプトを読み込むときに文字列を置き換える（ファイルは変えない）。
/// 形は [{"pack": "MakeCountry", "from": "…", "to": "…"}]。見つからなければ記録に出す。
/// 例: 実験サーバーで Earth のアドオンを world=dev として動かす（12/8 かろん「dev扱いにしといて」「コピーつくらなくて良い」）。
fn replace_for(pack: &str, mut src: String) -> String {
    static RULES: std::sync::OnceLock<Vec<(String, String, String)>> = std::sync::OnceLock::new();
    let rules = RULES.get_or_init(|| {
        let Some(p) = std::env::var_os("KARO_SCRIPT_REPLACE") else { return vec![] };
        let v: serde_json::Value = match std::fs::read_to_string(&p).map_err(|e| e.to_string()).and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string())) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("KARO_SCRIPT_REPLACE: 読めない {}: {e}", std::path::Path::new(&p).display());
                return vec![];
            }
        };
        let r: Vec<_> = v.as_array().into_iter().flatten().filter_map(|r| Some((r["pack"].as_str()?.to_string(), r["from"].as_str()?.to_string(), r["to"].as_str()?.to_string()))).collect();
        eprintln!("KARO_SCRIPT_REPLACE: 置き換え {} 件", r.len());
        r
    });
    for (p, from, to) in rules {
        if p == pack {
            let n = src.matches(from.as_str()).count();
            eprintln!("KARO_SCRIPT_REPLACE: {pack} の {from:?} → {to:?}（{n} か所）");
            if n > 0 {
                src = src.replace(from.as_str(), to);
            }
        }
    }
    src
}

fn module_exports() -> HashMap<String, Vec<String>> {
    let j: serde_json::Value = serde_json::from_str(api_json()).expect("api.json");
    let mut m = HashMap::new();
    for (mod_name, d) in j.as_object().unwrap() {
        let mut names: Vec<String> = vec![];
        for k in ["c", "e"] {
            names.extend(d[k].as_object().unwrap().keys().cloned());
        }
        for k in ["f", "v"] {
            names.extend(d[k].as_array().unwrap().iter().filter_map(|x| x.as_str().map(String::from)));
        }
        names.sort();
        names.dedup();
        m.insert(mod_name.clone(), names);
    }
    m
}

// ---- 起こす ----

/// スクリプトの例外。BDS の形なら「[時刻 ERROR] [Scripting] [どこ] 文」（src/console.rs）
fn script_err(what: &str, msg: &str) {
    let Some(msg) = crate::console::throttle(&format!("[{what}] {msg}")).map(|m| m.trim_start_matches(&format!("[{what}] ")).to_string()) else { return };
    let msg = msg.as_str();
    if crate::console::bds() {
        crate::console::script(crate::console::Level::Error, &format!("[{what}] {}", msg.trim_end()));
    } else {
        eprintln!("script: {what}: {msg}");
    }
}

/// いま JS が動いている（入れ子）か
pub(crate) fn engine_busy() -> bool {
    ENGINE.with(|e| e.try_borrow_mut().is_err())
}

/// 失敗の文: 「種類: 文」と呼んだ道（本体の JS は除き、ファイルは scripts/ からの名前。BDS のログと同じ形）
fn err_text(ex: &rquickjs::Exception) -> String {
    let mut s = ex.as_object().get::<_, String>("name").unwrap_or_else(|_| "Error".into());
    s.push_str(": ");
    s.push_str(&ex.message().unwrap_or_default());
    for l in ex.stack().unwrap_or_default().lines().filter(|l| !l.is_empty() && !l.contains("(eval_script")) {
        s.push('\n');
        match (l.find('('), l.find("/scripts/")) {
            (Some(a), Some(b)) if a < b => {
                s.push_str(&l[..=a]);
                s.push_str(&l[b + 9..]);
            }
            _ => s.push_str(l),
        }
    }
    s
}

pub(crate) fn report_err(ctx: &Ctx, what: &str, e: rquickjs::Error) {
    if let rquickjs::Error::Exception = e {
        let v = ctx.catch();
        let msg = if let Some(ex) = v.as_exception() {
            err_text(ex)
        } else {
            format!("{v:?}")
        };
        script_err(what, &msg);
    } else {
        script_err(what, &e.to_string());
    }
}

thread_local! {
    /// 受け取り手の無いまま失敗した Promise（目印・文）。drain の終わりに出す
    static UNHANDLED: std::cell::RefCell<Vec<(usize, String)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Promise の目印（オブジェクトの場所）。drain の終わりまでしか使わないので、場所が使い回されることはない
fn promise_key(p: &rquickjs::Value) -> usize {
    let raw = p.as_raw();
    // SAFETY: Promise はオブジェクトなので u.ptr が有効な欄
    unsafe { raw.u.ptr as usize }
}

fn report_unhandled() {
    for (_, msg) in UNHANDLED.with(|u| std::mem::take(&mut *u.borrow_mut())) {
        script_err("受け取られなかった Promise の失敗", &msg);
    }
}

fn drain(ctx: &Ctx, what: &str) {
    loop {
        match ctx.drain_jobs() {
            Ok(()) => {
                report_unhandled();
                break;
            }
            Err(e) => {
                let v = e.into_value(ctx).ok();
                let msg = v
                    .as_ref()
                    .and_then(|v| v.as_exception().map(err_text))
                    .unwrap_or_else(|| format!("{v:?}"));
                script_err(what, &format!("Promise の中で: {msg}"));
            }
        }
    }
}

/// 起動時に一度。**KARO_SCRIPTS=1 のときだけ**動かす（運営の決まり。既定では起こさない）。スクリプトのあるパックが無ければ何もしない。
pub fn init(root: &Path, world: Option<&Path>, sh: &Shared) {
    let Some(world) = world else { return };
    if std::env::var("KARO_SCRIPTS").as_deref() != Ok("1") {
        return;
    }
    let packs = script_packs(root, world);
    if packs.is_empty() {
        return;
    }
    let t = Instant::now();
    SHARED.with(|s| s.set(Some(sh as *const Shared)));
    let rt = Runtime::new().expect("QuickJS");
    // 読み込みの間は片付けない: QuickJS はメモリが 1.5 倍になるたびに全部の物をたどるので、0 から 400 MB まで育つ間に、
    // 最後の片付け（Earth で 0.35 秒）の 3 倍ほどの時間をかける。終わりに 1 回だけ片付ける
    rt.set_gc_threshold(usize::MAX);
    // 深い再帰に合わせて大きめ（BDS も深い）
    rt.set_max_stack_size(8 << 20);
    rt.set_interrupt_handler(Some(Box::new(|| {
        let hit = DEADLINE.with(|d| d.get().is_some_and(|t| Instant::now() > t));
        if hit {
            host::world1::WATCHDOG.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        hit
    })));
    // 失敗した時点ではまだ受け取り手が無くても、同じ流れの中で await や then が付けば受け取られる（async 関数が最初の await の前に
    // 投げ、呼んだ側がすぐ await する形など）。BDS（V8）はジョブを回し終えてもまだ受け取られていない物だけを出すので、ここでも
    // いったん預かって、受け取られたら外し、drain の終わりに残った物だけを出す（12/11 MakeCountry の MIDI の準備で KDS だけ出ていた）
    rt.set_host_promise_rejection_tracker(Some(Box::new(|ctx: Ctx<'_>, p, reason, handled| {
        let key = promise_key(&p);
        if handled {
            UNHANDLED.with(|u| u.borrow_mut().retain(|(k, _)| *k != key));
            return;
        }
        let msg = reason
            .as_exception()
            .map(err_text)
            .or_else(|| ctx.json_stringify(reason.clone()).ok().flatten().map(|s| s.to_string().unwrap_or_default()))
            .unwrap_or_default();
        UNHANDLED.with(|u| u.borrow_mut().push((key, msg)));
    })));
    rt.set_loader(KaroResolver, KaroLoader { exports: module_exports() });
    qbc::open(root);
    let store = store::Store::load(world);
    block_dyp::rebuild(store.owners().into_iter().filter(|o| o.starts_with("block:")));
    ST.with(|s| {
        *s.borrow_mut() = Some(St {
            store,
            rid_of: HashMap::new(),
            id_of: HashMap::new(),
            queue: vec![],
            missing: HashMap::new(),
            commands: HashMap::new(),
            forms: HashMap::new(),
            next_form: 1,
            http: net::Http::start(),
            root: root.to_path_buf(),
            pack_uuids: packs.iter().map(|p| p.uuid.clone()).collect(),
        })
    });
    drain_entity_dps();
    let mut out = vec![];
    let js = prelude();
    for (i, p) in packs.iter().enumerate() {
        let t1 = Instant::now();
        let ctx = Context::full(&rt).expect("QuickJS の文脈");
        let ok = ctx.with(|ctx| {
            let set = || -> rquickjs::Result<()> {
                ctx.globals().set("__karo_native", host::natives(&ctx, i)?)?;
                ctx.globals().set("__karo_api", ctx.json_parse(api_json())?)?;
                Ok(())
            };
            if let Err(e) = set() {
                report_err(&ctx, "準備", e);
                return false;
            }
            watch(Duration::from_secs(120));
            if let Err(e) = qbc::eval_global(&ctx, &js) {
                report_err(&ctx, "js/api", e);
                return false;
            }
            // N はつないだ JS の引数で渡し終えた。アドオンから N（host/fast.rs の共有の fbuf など）に届かないよう外す
            let _ = ctx.globals().remove("__karo_native");
            // 相対の道（./development_behavior_packs/…）のままだと、読み込みの道の組み立てで先頭の . が落ちて
            // /development_behavior_packs/… を探して失敗する（12/7 試験サーバー）。絶対の道にしてから渡す
            let entry = p.entry_abs();
            let r = Module::import(&ctx, entry.clone()).and_then(|pr| {
                drain(&ctx, &p.name);
                match pr.result::<rquickjs::Value>() {
                    Some(Err(e)) => Err(e),
                    _ => Ok(()),
                }
            });
            DEADLINE.with(|d| d.set(None));
            match r {
                Ok(()) => true,
                Err(e) => {
                    report_err(&ctx, &format!("{} の {entry} を読めない", p.name), e);
                    false
                }
            }
        });
        eprintln!(
            "script: [{i}] {} ({}) {} … {}・{:?}",
            p.name,
            &p.uuid[..8.min(p.uuid.len())],
            p.entry.strip_prefix(&p.dir).unwrap_or(&p.entry).display(),
            if ok { "読んだ" } else { "失敗" },
            t1.elapsed()
        );
        if std::env::var("KARO_SCRIPT_STATS").is_ok_and(|v| v == "full") {
            let mem = rt.memory_usage();
            let mb = |v: i64| v as f64 / 1e6;
            eprintln!(
                "script-mem: [{i}] 合計 {:.1} MB = 関数 {:.1}（うちコード {:.1}・行番号 {:.1}）・文字 {:.1}（{} 個）・atom {:.1}・オブジェクト {:.1}（{} 個）・プロパティ {:.1}・shape {:.1}・配列の中身 {}・バイナリ {:.1}",
                mb(mem.malloc_size),
                mb(mem.js_func_size),
                mb(mem.js_func_code_size),
                mb(mem.js_func_pc2line_size),
                mb(mem.str_size),
                mem.str_count,
                mb(mem.atom_size),
                mb(mem.obj_size),
                mem.obj_count,
                mb(mem.prop_size),
                mb(mem.shape_size),
                mem.fast_array_elements,
                mb(mem.binary_object_size)
            );
        }
        out.push(PackJs { name: p.name.clone(), ctx });
    }
    // 読み込みで出た輪になったごみを先に片付ける（次に物を作るときに 1 回。次に片付ける大きさも、そのとき QuickJS が決める）。
    // そのあとは、新しく作られた物だけの小さい掃除で済ませる（gc.rs）
    if let Some(p) = out.first() {
        p.ctx.with(|c| gc::start(&c));
    }
    rt.set_gc_threshold(0);
    if share::count() > 0 {
        eprintln!("script: パックの間で共有したデータ {} 個（share.rs）", share::count());
    }
    if std::env::var("KARO_SCRIPT_STATS").is_ok_and(|v| v == "full") {
        let m = rt.memory_usage();
        eprintln!("script-mem: GC の後 {:.1} MB（使用 {:.1} MB・オブジェクト {}）", m.malloc_size as f64 / 1e6, m.memory_used_size as f64 / 1e6, m.obj_count);
    }
    let stats =Stats { on: std::env::var_os("KARO_SCRIPT_STATS").is_some(), ..Default::default() };
    ENGINE.with(|e| *e.borrow_mut() = Some(Engine { rt, packs: out, world_loaded: false, stats, gc: gc::Log::default() }));
    ACTIVE.store(true, Ordering::SeqCst);
    // system.beforeEvents.startup（独自コマンドなどを登録する）
    ENGINE.with(|e| {
        let mut g = e.borrow_mut();
        let eng = g.as_mut().unwrap();
        for p in &eng.packs {
            p.ctx.with(|ctx| {
                let n = call_emit(&ctx, &p.name, "startup", "{}");
                if n > 0 {
                    eprintln!("script: {} の独自コンポーネント {n} 個は登録だけ（未実装）", p.name);
                }
                drain(&ctx, &p.name);
            });
        }
    });
    // 独自の次元（registerCustomDimension）の登録を締めて番号を決める（受付を開く前）
    crate::game::dim::finish_startup(Some(world));
    let n_cmd = st(|s| s.commands.len()).unwrap_or(0);
    qbc::clean();
    let q = qbc::stat();
    eprintln!(
        "script: {} 個のパックを起こした（{:?}。翻訳 {} 個 {:?}・翻訳ずみを読む {} 個 {:?}）・独自コマンド {n_cmd} 個",
        packs.len(),
        t.elapsed(),
        q.compiled,
        q.compile,
        q.cached,
        q.read
    );
}

fn call_emit(ctx: &Ctx, pack: &str, name: &str, json: &str) -> i32 {
    let f: rquickjs::Result<Function> = ctx.globals().get("__karo_emit");
    let Ok(f) = f else { return 0 };
    watch(Duration::from_secs(10));
    let r = f.call::<_, i32>((name, json));
    unwatch();
    match r {
        Ok(n) => n,
        Err(e) => {
            report_err(ctx, &format!("{pack} の {name}"), e);
            0
        }
    }
}

/// JS 1 回の長さの上限（BDS の watchdog と同じ server.properties の値に従う）。
/// script-watchdog-enable=false か script-watchdog-hang-exception=false なら止めない（Earth はこれ）。
/// 上限は script-watchdog-hang-threshold（ミリ秒、既定 10000）。止めるのは JS の実行だけで、サーバーは止めない
/// （script-watchdog-enable-shutdown=true でも止めない。BDS は手当てされない hang でサーバーごと止める）。
fn hang_limit(default: Duration) -> Option<Duration> {
    static LIMIT: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    let Some(sh) = shared() else { return Some(default) };
    let ms = *LIMIT.get_or_init(|| {
        let p = &sh.config.props;
        let off = |k: &str| p.get(k).is_some_and(|v| v.trim().eq_ignore_ascii_case("false"));
        if off("script-watchdog-enable") || off("script-watchdog-hang-exception") {
            eprintln!("script: watchdog は切ってある（server.properties）。長い JS も止めない");
            return None;
        }
        let ms = p.get("script-watchdog-hang-threshold").and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(10_000);
        Some(ms)
    });
    // 既定（10 秒）でない上限は、その値を使う。読み込み（既定 120 秒）は長いほうに合わせる
    ms.map(|ms| Duration::from_millis(ms).max(if default > Duration::from_secs(10) { default } else { Duration::ZERO }))
}

fn watch(d: Duration) {
    let until = hang_limit(d).map(|d| Instant::now() + d);
    DEADLINE.with(|x| x.set(until));
}
fn unwatch() {
    DEADLINE.with(|x| x.set(None));
}

// ---- 毎 tick ----

/// ゲームの tick ごと（main ループ）。出来事を渡し、system.run などの予定を進め、Promise を片付ける。
/// 送る直前（main.rs が送る列を縮める前）。NetworkBeforeEvents.packetSend を BDS と同じく送る前に呼び、cancel を効かせる
pub fn packet_send(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, ents: &mut Entities, rng: &mut Rng, tick: u64) {
    if !active() || !host::world1::PK_OUT.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let _g = set_host(Host { sessions, shared, out, ents, rng, tick });
    with_w(host::world1::pk_filter);
}

thread_local! {
    /// この回（main の 1 周）の仕事を始めた時刻。runJob の持ち時間を余りから決める
    static WORK_START: Cell<Option<Instant>> = const { Cell::new(None) };
}
/// main の 1 周の初めに呼ぶ
pub fn begin_work(at: Instant) {
    WORK_START.with(|w| w.set(Some(at)));
}
/// runJob の持ち時間（ms）。前は毎 tick 4ms 決め打ちで、QuickJS は V8 より 1 桁遅いので
/// ダンジョン 2 の起動後最初の入場（部屋 1940 個の下ごしらえ）が 16 秒かかった（12/14）。
/// 1 tick 50ms のうち、この回でまだ使っていない分を 40ms まで使う（最小 4ms・最大 30ms）。
fn job_budget_ms() -> f64 {
    let used = WORK_START.with(|w| w.get()).map(|t| t.elapsed().as_secs_f64() * 1000.0).unwrap_or(f64::MAX);
    job_budget_from(used)
}
fn job_budget_from(used_ms: f64) -> f64 {
    (40.0 - used_ms).clamp(4.0, 30.0)
}

pub fn tick(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, ents: &mut Entities, rng: &mut Rng, tick: u64) {
    if !active() {
        return;
    }
    let t0 = Instant::now();
    st(|s| s.store.set_now(tick));
    if tick % 600 == 0 {
        drop_gone(ents, tick, false);
    }
    events::inv_scan(sessions, shared);
    kevents::scan(sessions, shared, ents);
    events::use_on_scan(sessions, tick);
    let _g = set_host(Host { sessions, shared, out, ents, rng, tick });
    // 前の tick に setProperty で書いた値を入れる（BDS は tick の終わりに入る）
    with_w(host::entity_more::flush_props);
    // ゲームルール・天気の変化（受け持ち 1。before を呼ぶので ENGINE を借りる前）
    with_w(host::world1::tick);
    // karo.display のボスバー（仮のエンティティを人について行かせる・出し直す）
    with_w(kdisplay::tick);
    ENGINE.with(|e| {
        let Ok(mut g) = e.try_borrow_mut() else { return };
        let Some(eng) = g.as_mut() else { return };
        // world.afterEvents.worldLoad は最初の tick の、予定（system.run）のあと（BDS 1.26.66: 最上段の system.run が worldLoad より先。12/8 ee-probe）
        let first = !eng.world_loaded;
        eng.world_loaded = true;
        // 出来事
        let evs = st(|s| std::mem::take(&mut s.queue)).unwrap_or_default();
        for ev in evs {
            dispatch(eng, ev);
        }
        // 通信の返事
        let done = st(|s| s.http.take_done()).unwrap_or_default();
        for d in done {
            if let Some(p) = eng.packs.get(d.pack) {
                p.ctx.with(|ctx| {
                    if let Ok(f) = ctx.globals().get::<_, Function>("__karo_http_done") {
                        if let Err(e) = f.call::<_, ()>((d.id, d.status, d.body, d.headers)) {
                            report_err(&ctx, &format!("{} の http の返事", p.name), e);
                        }
                    }
                    drain(&ctx, &p.name);
                });
            }
        }
        // 予定（system.run・runInterval・runTimeout・runJob）
        for p in &eng.packs {
            p.ctx.with(|ctx| {
                if let Ok(f) = ctx.globals().get::<_, Function>("__karo_tick") {
                    watch(Duration::from_secs(10));
                    if let Err(e) = f.call::<_, i32>((tick as f64, job_budget_ms())) {
                        report_err(&ctx, &format!("{} の tick", p.name), e);
                    }
                    unwatch();
                }
                drain(&ctx, &p.name);
            });
        }
        if first {
            for p in &eng.packs {
                p.ctx.with(|ctx| {
                    call_emit(&ctx, &p.name, "worldLoad", "{}");
                    drain(&ctx, &p.name);
                });
            }
        }
        // 保存（変わっていれば 30 秒ごと）。/save hold の間は書かない: 写している途中に長さが変わると、控えが作れない
        // （12/24 まで見ていなくて、写す 10〜35 秒に重なるたびに 2 時間ごとの控えが捨てられていた）
        if tick % 600 == 0 && !shared.ws.save_hold.load(Ordering::SeqCst) {
            st(|s| s.store.save_if_dirty(false));
        }
        if let Some(p) = eng.packs.first() {
            p.ctx.with(|c| eng.gc.tick(&c, tick));
        }
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        let s = &mut eng.stats;
        if s.on {
            s.n += 1;
            s.sum_ms += ms;
            s.max_ms = s.max_ms.max(ms);
            if s.n >= 200 {
                // JS のヒープを数えるのは重い（Earth の 5 パックで 150〜350 ms）。KARO_SCRIPT_STATS=full のときだけ数え、ふだんはプロセスの RSS
                let full = std::env::var("KARO_SCRIPT_STATS").is_ok_and(|v| v == "full");
                let js = if full {
                    let mem = eng.rt.memory_usage();
                    format!(
                        "JS のメモリ {:.1} MB（使用 {:.1} MB・オブジェクト {}）",
                        mem.malloc_size as f64 / 1e6,
                        mem.memory_used_size as f64 / 1e6,
                        mem.obj_count
                    )
                } else {
                    format!("プロセスの RSS {:.0} MB", crate::os::proc_status_kb("VmRSS") as f64 * 1024.0 / 1e6)
                };
                let miss = st(|s| (s.missing.len(), s.missing.values().sum::<u64>())).unwrap_or_default();
                eprintln!(
                    "script-stats: 1 tick のスクリプト 平均 {:.3} ms・最大 {:.3} ms（{} tick）・{js}・未実装 {} 種 {} 回",
                    s.sum_ms / s.n as f64,
                    s.max_ms,
                    s.n,
                    miss.0,
                    miss.1
                );
                *s = Stats { on: true, ..Default::default() };
            }
        }
    });
}

fn emit_all(eng: &Engine, name: &str, json: &str) -> i32 {
    let mut r = 0;
    for p in &eng.packs {
        p.ctx.with(|ctx| {
            r |= call_emit(&ctx, &p.name, name, json);
            drain(&ctx, &p.name);
        });
    }
    r
}

fn dispatch(eng: &mut Engine, ev: Ev) {
    match ev {
        Ev::Join { id, name } => {
            emit_all(eng, "playerJoin", &serde_json::json!({"id": id, "name": name}).to_string());
        }
        Ev::Spawn { id, initial } => {
            // 入った人・出し直した人（AddPlayer で名札が元に戻る）に、スクリプトが変えた名札を送り直す
            with_w(|w| host::entity::resend_nametags(w, None));
            emit_all(eng, "playerSpawn", &serde_json::json!({"id": id, "initial": initial}).to_string());
        }
        Ev::Leave { id, name } => {
            emit_all(eng, "playerLeave", &serde_json::json!({"id": id, "name": name}).to_string());
        }
        Ev::Chat { rid, id, name, xuid, msg } => {
            let cancel = emit_all(eng, "chatSend", &serde_json::json!({"id": id, "message": msg}).to_string());
            if cancel == 0 {
                let (name, msg) = host::entity_more::chat_fmt(&id, name, msg);
                with_w(|w| {
                    eprintln!("chat: <{name}> {msg}");
                    let p = crate::proto::packets::text_chat(&name, &msg, &xuid);
                    w.broadcast(&p);
                });
            } else if std::env::var_os("KARO_DEBUG").is_some() {
                eprintln!("chat（スクリプトが止めた）: <{name}> {msg} rid={rid}");
            }
        }
        Ev::ScriptEvent { id, msg, source } => {
            emit_all(eng, "scriptEvent", &serde_json::json!({"id": id, "message": msg, "src": source.json()}).to_string());
        }
        Ev::Form { form, data, cancel } => {
            let Some((pack, _)) = st(|s| s.forms.remove(&form)).flatten() else { return };
            if let Some(p) = eng.packs.get(pack) {
                p.ctx.with(|ctx| {
                    if let Ok(f) = ctx.globals().get::<_, Function>("__karo_form_done") {
                        if let Err(e) = f.call::<_, ()>((form, data, cancel)) {
                            report_err(&ctx, &format!("{} のフォームの返事", p.name), e);
                        }
                    }
                    drain(&ctx, &p.name);
                });
            }
        }
        Ev::Js { name, json } => {
            emit_all(eng, name, &json);
        }
        Ev::Cmd { pack, name, source, line } => {
            if let Some(p) = eng.packs.get(pack) {
                p.ctx.with(|ctx| {
                    run_cmd_js(&ctx, &p.name, &name, &source, &line);
                    drain(&ctx, &p.name);
                });
            }
        }
    }
}

fn run_cmd_js(ctx: &Ctx, pack: &str, name: &str, source: &Source, line: &str) -> Option<(i32, String)> {
    let f: Function = ctx.globals().get("__karo_cmd").ok()?;
    watch(Duration::from_secs(10));
    let r = f.call::<_, String>((name, source.json().to_string(), line));
    unwatch();
    match r {
        Ok(s) => serde_json::from_str::<(i32, String)>(&s).ok(),
        Err(e) => {
            report_err(ctx, &format!("{pack} の独自コマンド {name}"), e);
            None
        }
    }
}

// ---- ゲームからの差し込み ----

/// BDS から来たモブの動的プロパティ（NBT の DynamicProperties）。store にまだ値が無い持ち主だけ取り込む（12/13 Earth で消えていた）。
/// スクリプトの用意より先にチャンクが読まれることがあるので、いったん溜めて、使えるようになったら入れる。
static PENDING_ENTITY_DP: std::sync::Mutex<Vec<(String, crate::proto::nbt::Compound)>> = std::sync::Mutex::new(Vec::new());

pub fn import_entity_bds_dps(owner: String, dp: crate::proto::nbt::Compound) {
    if let Ok(mut v) = PENDING_ENTITY_DP.lock() {
        v.push((owner, dp));
    }
    drain_entity_dps();
}

fn drain_entity_dps() {
    st(|st| {
        let Ok(mut v) = PENDING_ENTITY_DP.lock() else { return };
        let (mut owners, mut n) = (0, 0);
        for (o, d) in v.drain(..) {
            if !st.store.has_owner(&o) {
                n += st.store.import_bds(&o, &d);
                owners += 1;
            }
        }
        if owners > 0 {
            eprintln!("script: BDS のモブの動的プロパティ {n} 件（{owners} 体）を取り込んだ");
        }
    });
}

/// プレイヤーの記録の鍵（xuid）を付け替える（Java の人の前の ID → 今の XUID。java/play.rs）。移したら true
pub fn rename_player_key(old: &str, new: &str) -> bool {
    st(|st| st.store.rename_player_key(old, new)).unwrap_or(false)
}

/// プレイヤーのスクリプトの id（入ったときに決めたもの。スクリプトが動いていなければ None。src/console.rs の listd）
pub fn player_script_id(rid: u64) -> Option<String> {
    st(|s| s.id_of.get(&rid).cloned()).flatten()
}

/// プレイヤーの id（BDS の Entity.id の形の数字の文字）。xuid（無ければ名前）ごとに決めて保存する。
fn player_id(s: &Session) -> String {
    let key = if s.identity.xuid.is_empty() { format!("name:{}", s.identity.display_name) } else { s.identity.xuid.clone() };
    st(|st| {
        // KDS で初めての人: BDS から来たなら BDS と同じ id（UniqueID）にし、BDS の記録の動的プロパティを取り込む（12/13 Earth で消えていた）
        let fresh = !st.store.has_player(&key);
        let id = match (fresh, s.bds_uid) {
            (true, Some(u)) => st.store.set_player_id(&key, u.to_string()),
            _ => st.store.player_id(&key),
        };
        if !st.store.bds_merged(&key) {
            if let Some(dp) = &s.bds_dynprops {
                // 初めての人は全部、取り込む前に KDS へ来ていた人（資源4 12/12〜）は無いキーだけ
                let n = if fresh { st.store.import_bds(&id, dp) } else { st.store.import_bds_missing(&id, dp) };
                eprintln!("{}: BDS の動的プロパティ {n} 件を取り込んだ（id {id}・{}）", s.identity.display_name, if fresh { "初めて" } else { "無いキーだけ" });
            }
            st.store.mark_bds_merged(&key);
        }
        st.rid_of.insert(id.clone(), s.runtime_id);
        st.id_of.insert(s.runtime_id, id.clone());
        id
    })
    .unwrap_or_default()
}

/// 入れ替えで引き継いだ人を、playerJoin・playerSpawn を待たせている間もスクリプトから見えるようにする（world.getPlayers・
/// 出来事の player・entityHurt など）。12/18 21:55 ダンジョン3 #1577: 入れ替えの直後 25 秒（players.rs の LATE_JOIN_SECS）は
/// id が無く、出来事の player が undefined になってアドオンの entityHurt（ハンター HP へ移す）が失敗し、素のハートが削れて死んだ。
/// BDS には入れ替えが無いが、スクリプトの読み直し（/reload）では、いる人は getPlayers に最初から見え、playerJoin・playerSpawn は来ない
pub fn register_player(s: &Session) {
    if !active() {
        return;
    }
    let _ = player_id(s);
}

/// 入った（players.rs の Joined）。playerJoin と最初の playerSpawn を出す。
pub fn on_join(s: &Session) {
    if !active() {
        return;
    }
    let id = player_id(s);
    let name = s.identity.display_name.clone();
    st(|st| {
        st.queue.push(Ev::Join { id: id.clone(), name });
        st.queue.push(Ev::Spawn { id, initial: true });
        // bds_enhancer の system:on_join・system:on_spawn（enhancer.rs）
        enhancer::on_join(s, &mut st.queue);
    });
}

/// 生き返った（players.rs の Respawned）
pub fn on_respawn(s: &Session) {
    if !active() {
        return;
    }
    let Some(id) = st(|st| st.id_of.get(&s.runtime_id).cloned()).flatten() else { return };
    st(|st| st.queue.push(Ev::Spawn { id, initial: false }));
}

/// チャット（players.rs の Chat）。スクリプトが動いていれば true を返し、配るのは tick（chatSend を通したあと）。
pub fn on_chat(s: &Session, msg: &str) -> bool {
    if !active() {
        return false;
    }
    let Some(id) = st(|st| st.id_of.get(&s.runtime_id).cloned()).flatten() else { return false };
    st(|st| st.queue.push(Ev::Chat { rid: s.runtime_id, id, name: s.identity.display_name.clone(), xuid: s.identity.xuid.clone(), msg: msg.to_string() }));
    true
}

/// フォームの返事（session.rs の ModalFormResponse）
pub fn on_form_response(rid: u64, form: u32, data: Option<String>, cancel: Option<u8>) {
    if !active() {
        return;
    }
    st(|st| {
        if st.forms.get(&form).is_some_and(|f| f.1 == rid) {
            st.queue.push(Ev::Form { form, data, cancel: cancel.map(|c| c as i32).unwrap_or(-1) });
        }
    });
}

/// /scriptevent（commands.rs）。動いていなければ false。
pub fn on_scriptevent(w: &commands::W, ctx: &commands::Ctx, rest: &str) -> bool {
    if !active() {
        return false;
    }
    let rest = rest.trim();
    let (id, msg) = rest.split_once(char::is_whitespace).map(|(a, b)| (a, b.trim_start())).unwrap_or((rest, ""));
    let source = source_of(w, ctx);
    st(|st| st.queue.push(Ev::ScriptEvent { id: id.to_string(), msg: msg.to_string(), source }));
    true
}

/// その名前の独自コマンドが登録されているか（execute run の前の確かめ。cmd_execute.rs）
pub fn custom_command_exists(word: &str) -> bool {
    if !active() {
        return false;
    }
    let word = word.to_ascii_lowercase();
    st(|s| s.commands.contains_key(&word) || s.commands.keys().filter(|k| k.split(':').nth(1) == Some(word.as_str())).count() == 1).unwrap_or(false)
}

/// 独自コマンド（commands.rs の run_line で、組み込みに無い名前）。登録されていなければ None。
pub fn custom_command(w: &mut commands::W, ctx: &commands::Ctx, word: &str, rest: &str, o: &mut commands::Out) -> Option<()> {
    if !active() {
        return None;
    }
    let word = word.to_ascii_lowercase();
    let (full, pack, level) = st(|s| {
        if let Some(&(p, l)) = s.commands.get(&word) {
            return Some((word.clone(), p, l));
        }
        // 名前空間を省いた形（ほかと重ならなければ）
        let mut hit = s.commands.iter().filter(|(k, _)| k.split(':').nth(1) == Some(word.as_str()));
        let first = hit.next()?;
        if hit.next().is_some() {
            return None;
        }
        Some((first.0.clone(), first.1.0, first.1.1))
    })??;
    // 段が足りなければ error.permissions（名前空間つきの名前。/get でも makecountry:get。12/14 BDS 1.26.70.3 で確かめた）
    if level > ctx.level {
        o.err("commands.generic.error.permissions", vec![full]);
        return Some(());
    }
    let source = source_of(w, ctx);
    eprintln!("script: 独自コマンド /{full} {rest}");
    let _g = set_host(host_from_w(w));
    let res = ENGINE.with(|e| {
        let Ok(g) = e.try_borrow() else { return None };
        let eng = g.as_ref()?;
        let p = eng.packs.get(pack)?;
        Some(p.ctx.with(|c| {
            let r = run_cmd_js(&c, &p.name, &full, &source, rest);
            drain(&c, &p.name);
            r
        }))
    });
    match res {
        // スクリプトの中から打たれた（入れ子）: あとで動かす
        None => {
            st(|s| s.queue.push(Ev::Cmd { pack, name: full, source, line: rest.to_string() }));
            o.count();
        }
        Some(None) => o.err("commands.generic.exception", vec![]),
        Some(Some((0, m))) => {
            if m.is_empty() {
                o.count();
            } else {
                o.ok(&m, vec![]);
            }
        }
        Some(Some((_, m))) => o.err(if m.is_empty() { "commands.generic.unknown" } else { &m }, vec![]),
    }
    Some(())
}

/// 抜ける（main の Disconnected で、セッションを消す前）。beforeEvents.playerLeave をその場で、afterEvents は次の tick。
pub fn on_leave(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, ents: &mut Entities, rng: &mut Rng, conn: ConnId, tick: u64) {
    if !active() {
        return;
    }
    let Some(s) = sessions.get(&conn) else { return };
    let rid = s.runtime_id;
    let name = s.identity.display_name.clone();
    let Some(id) = st(|st| st.id_of.get(&rid).cloned()).flatten() else { return };
    {
        let _g = set_host(Host { sessions, shared, out, ents, rng, tick });
        ENGINE.with(|e| {
            let Ok(g) = e.try_borrow() else { return };
            let Some(eng) = g.as_ref() else { return };
            emit_all(eng, "playerLeaveBefore", &serde_json::json!({"id": id}).to_string());
        });
    }
    st(|st| {
        // 同じ人の新しい接続がもう同じ id を持っていれば、そちらは残す（二重ログインの前の接続が遅れて抜けたとき。
        // 前は新しい人の id まで消し、Player が無効になった。12/18 #1576）
        if st.rid_of.get(&id) == Some(&rid) {
            st.rid_of.remove(&id);
        }
        st.id_of.remove(&rid);
        host::entity::forget_nametag(rid);
        crate::game::view::forget_player(rid);
        host::entity_more::player_props_forget(rid);
        st.forms.retain(|_, f| f.1 != rid);
        st.queue.push(Ev::Leave { id, name });
    });
    // karo.display の物（ボスバー・その人だけのスコア・会話・設定画面）
    kdisplay::forget(rid);
}

/// 止める前（main の STOP）。system.beforeEvents.shutdown を出して保存する。
/// 動的プロパティを今すぐ書き終える（本体の入れ替え: main.rs の detach_and_exec）。30 秒ごとの書き出しを待たずに exec すると、
/// その間に変わった値が消えた。消えたダンジョンの敵は、アドオンが種類の元の級（A・B）で設定し直し、E 級の部屋に
/// HP 77 万の B 級が出て A 級の魔法石を落とした（12/18 22:49 の入れ替え・#1576）
pub fn save_now(ents: &Entities) {
    drop_gone_at_stop(ents);
    st(|s| s.store.save_if_dirty(true));
}

/// /save hold を受けた tick で: ここまでの動的プロパティを書くスレッドへ渡す（写しに、止めた時点の中身を入れる）。
/// 書き終わりは保存のスレッドが store::wait_written で待つ
pub fn save_for_hold() {
    st(|s| s.store.save_if_dirty(false));
}

/// 消えて GONE_GRACE たったエンティティの動的プロパティを捨てる（all なら待たずに全部）
fn drop_gone(ents: &Entities, tick: u64, all: bool) {
    let v = st(|s| s.store.take_gone(tick, all)).unwrap_or_default();
    // 同じ番号がまた出ている（書けなかったチャンクの記録から戻ったなど）なら捨てない
    let v: Vec<u64> = v.into_iter().filter(|&r| !ents.mobs.list.contains_key(&r) && !ents.items.contains_key(&r) && ents.proj(r).is_none()).collect();
    st(|s| v.iter().for_each(|r| s.store.remove_owner(&r.to_string())));
}

/// 止める・入れ替える前: 消えた分と、記録に書かれず次の本体に出てこない物（残さないモブ・飛んでいる矢など）の分を捨てる
fn drop_gone_at_stop(ents: &Entities) {
    drop_gone(ents, 0, true);
    // オーブは次の本体で別の番号になる（handoff）
    let v: Vec<u64> = ents.mobs.lost_at_stop().into_iter().chain(ents.orbs.list.keys().copied()).collect();
    st(|s| v.iter().for_each(|r| s.store.remove_owner(&r.to_string())));
}

pub fn shutdown(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, ents: &mut Entities, rng: &mut Rng, tick: u64) {
    if !active() {
        return;
    }
    let from = st(|s| s.http.mark()).unwrap_or(0);
    {
        let _g = set_host(Host { sessions, shared, out, ents, rng, tick });
        ENGINE.with(|e| {
            let Ok(g) = e.try_borrow() else { return };
            let Some(eng) = g.as_ref() else { return };
            emit_all(eng, "shutdown", "{}");
        });
    }
    // 合図の中で送った http（ためていたログなど）が出ていくのを待つ。相手が返事をしなくても 3 秒まで
    let left = st(|s| s.http.wait_since(from, std::time::Duration::from_secs(3))).unwrap_or(0);
    if left > 0 {
        eprintln!("script: 止める時の http が {left} 件終わらなかった");
    }
    drop_gone_at_stop(ents);
    st(|s| s.store.save_if_dirty(true));
    dump_missing();
}

/// 未実装で呼ばれた名前と回数（多い順）を KARO_SCRIPT_MISSING_DUMP のファイルへ。
pub fn dump_missing() {
    let Some(path) = std::env::var_os("KARO_SCRIPT_MISSING_DUMP") else { return };
    let mut v: Vec<(String, u64)> = st(|s| s.missing.iter().map(|(k, v)| (k.clone(), *v)).collect()).unwrap_or_default();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let txt: String = v.iter().map(|(k, n)| format!("{n}\t{k}\n")).collect();
    let _ = std::fs::write(&path, txt);
    // 作った API の一覧（docs の「作った」の欄）
    ENGINE.with(|e| {
        let Ok(g) = e.try_borrow() else { return };
        let Some(eng) = g.as_ref() else { return };
        let Some(p) = eng.packs.first() else { return };
        p.ctx.with(|ctx| {
            if let Ok(f) = ctx.globals().get::<_, Function>("__karo_implemented") {
                if let Ok(s) = f.call::<_, String>(()) {
                    let mut ip = PathBuf::from(&path);
                    ip.set_extension("implemented.txt");
                    let _ = std::fs::write(ip, s);
                }
            }
        });
    });
}

/// ModalFormRequest を送る（host.rs から）
pub(crate) fn send_form(w: &mut commands::W, conn: ConnId, form: u32, json: &str) {
    let p = crate::proto::packets::packet(100, |b| {
        b.varu32(form).string(json);
    });
    w.out.push(conn, p);
}

/// 状態の確認（試験用）: 入っている人の id
pub fn player_count() -> usize {
    st(|s| s.rid_of.len()).unwrap_or(0)
}

#[allow(dead_code)]
fn _state_check(s: &Session) -> bool {
    s.state == State::InGame
}

#[cfg(test)]
mod job_budget_tests {
    #[test]
    fn job_budget_uses_slack() {
        assert_eq!(super::job_budget_from(0.0), 30.0);
        assert_eq!(super::job_budget_from(20.0), 20.0);
        assert_eq!(super::job_budget_from(39.0), 4.0);
        assert_eq!(super::job_budget_from(f64::MAX), 4.0);
    }
}
