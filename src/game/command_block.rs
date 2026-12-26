//! コマンドブロック（インパルス・チェーン・リピート）。BDS 1.26.66 と同じ動きと NBT にする。
//!
//! 確かめたこと（12/6 本物の BDS 1.26.66.1 に gt-join の cb モードで入って見た）:
//! - ブロックエンティティ（BlockActorData）のキーと型: BlockEntityVersion(int 0)・Command・CustomName・ExecuteOnFirstTick(byte)・
//!   LPCommandMode(int)・LPCondionalMode(byte、綴りは BDS のまま)・LPRedstoneMode(byte)・LastExecution(long)・LastOutput・
//!   LastOutputParams(文字のリスト)・SuccessCount(int)・TickDelay(int)・TrackOutput(byte)・Version(int 55)・auto(byte)・
//!   conditionMet(byte)・conditionalMode(byte)・id "CommandBlock"・powered(byte)・x y z。
//! - 置いたときの既定: インパルスは auto 0、リピートは ExecuteOnFirstTick 1・auto 0、チェーンは auto 1。TrackOutput 1。
//! - CommandBlockUpdate を受けたら保存して BlockActorData を返す。SuccessCount は 0 に戻す。TrackOutput 0 なら出力を消す。
//! - インパルスは「常時実行」に変わったとき（auto 0→1）か、信号が来たときだけ動く。すでに auto 1 なら設定し直しても動かない。
//! - リピートの TickDelay 20 は 1 秒に 1 回。チェーンは向きの先へ同じ tick に続く。条件付きは後ろのブロックの SuccessCount を見る。
//! - say の名前は CustomName（空なら "!"）に §r を付けたもの（"[!§r] hello"）。
//! - commandblockoutput が true なら、出力を Text（type 10 = object）の rawtext で
//!   `§7§o[名前§r: 翻訳キー(引数)]` の形にして送る。
//! - commandblocksenabled が false の間も設定の保存はする。実行の時刻（LastExecution）は進むが、コマンドは動かず成功 0。
//! - 遠すぎる（約 14 マス）CommandBlockUpdate は無視される。素手で右クリックしても BDS は ContainerOpen を送らない
//!   （画面はクライアントが自分で開くと見ている。KARO_CB_OPEN=1 で type 16 の ContainerOpen を送る）。
//!
//! 軽さの決まり: 毎 tick 見るのは「予約された実行の表（tick → 位置）」だけ。リピートは実行のたびに次を予約し直す。
//! コマンドブロックを知るのは、(1) コマンドブロックの入ったチャンクを読んだとき（world/watch.rs の目印）、
//! (2) コマンドブロックが置かれたとき（watch に登録したブロックの変化）。信号は、まわりのブロックが変わったときだけ見直す。
//! 1 tick に動かす数は MAX_PER_TICK まで（あふれたら次の tick へ）。重いもの（1 回 2ms 以上）は位置つきでログに出す。
//! 次元（12/7）: 覚える表・見張り・信号は次元ごと（0 地上・1 ネザー・2 エンド）。動かすのはその次元の、人の近くか /tickingarea の中。
//! コマンドはブロックの次元で動く（セレクタ・~ の位置・/setblock などはその次元）。
//!
//! レッドストーンの差し込み口: 本物のレッドストーンができたら `redstone_signal(p, on)` を呼び、`SIMPLE_POWER` を false にする。
//! それまでは、隣のレバー・ボタン・レッドストーンブロック・レッドストーンのたいまつ・感圧板などの状態だけで判定する（`simple_power`）。

use super::blocks::place::{side, Ctx as BCtx};
use super::blocks::state::{self, V};
use super::commands::{self, Ctx, Out, W};
use super::entities::Entities;
use super::items::Rng;
use super::players::Outbox;
use super::session::{Session, Shared, State};
use crate::config::Permission;
use crate::nethernet::server::ConnId;
use crate::proto::io::Reader;
use crate::proto::nbt::{Compound, Value};
use crate::proto::packets as pk;
use crate::world::watch;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::Instant;

/// BDS 1.26.66 の CommandBlock の Version
pub const VERSION: i32 = 55;
/// 1 tick に動かすコマンドブロックの数の上限（チェーンも 1 つずつ数える）
pub const MAX_PER_TICK: usize = 1000;
/// これより長くかかった 1 回はログに出す
const HEAVY: std::time::Duration = std::time::Duration::from_millis(2);
/// CommandBlockUpdate を受ける距離（BDS は約 10 マスで通り約 15 マスで無視した）
const REACH: f32 = 12.0;
/// コマンドの長さの上限（BDS の入力欄と同じ程度）
const MAX_COMMAND: usize = 32767;
/// ContainerOpen の種類（gophertunnel protocol/container.go の ContainerTypeCommandBlock）
pub const CONTAINER_TYPE: u8 = 16;

/// 隣の状態で信号を判定する（本物のレッドストーンができたら false にして redstone_signal を使う）
pub static SIMPLE_POWER: AtomicBool = AtomicBool::new(true);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Impulse = 0,
    Repeat = 1,
    Chain = 2,
}

impl Mode {
    pub fn of_name(n: &str) -> Option<Mode> {
        match n.strip_prefix("minecraft:").unwrap_or(n) {
            "command_block" => Some(Mode::Impulse),
            "repeating_command_block" => Some(Mode::Repeat),
            "chain_command_block" => Some(Mode::Chain),
            _ => None,
        }
    }
    fn from_u32(v: u32) -> Mode {
        match v {
            1 => Mode::Repeat,
            2 => Mode::Chain,
            _ => Mode::Impulse,
        }
    }
    pub fn block_name(self) -> &'static str {
        match self {
            Mode::Impulse => "minecraft:command_block",
            Mode::Repeat => "minecraft:repeating_command_block",
            Mode::Chain => "minecraft:chain_command_block",
        }
    }
}

/// ブロックの名前（minecraft: あり・なし）がコマンドブロックか
pub fn is_name(n: &str) -> bool {
    Mode::of_name(n).is_some()
}

/// 置く・設定する・壊すのを許すか（オペレーターでクリエイティブ。BDS の advMode.notAllowed）
pub fn may_edit(me: &Session) -> bool {
    me.permission == Permission::Operator && me.game_mode == 1
}

// ---- ブロックエンティティ ----

/// コマンドブロックの中身（BDS の NBT と 1 対 1）
#[derive(Clone, Debug, PartialEq)]
pub struct Cb {
    pub command: String,
    pub custom_name: String,
    pub last_output: String,
    pub last_params: Vec<String>,
    pub success: i32,
    pub tick_delay: i32,
    pub track_output: bool,
    pub first_tick: bool,
    pub auto: bool,
    pub condition_met: bool,
    pub conditional_mode: bool,
    pub powered: bool,
    pub lp_mode: i32,
    pub lp_cond: bool,
    pub lp_redstone: bool,
    pub last_execution: i64,
    /// 知らないキー（そのまま書き戻す）
    pub extra: Compound,
}

const KNOWN_KEYS: &[&str] = &[
    "id", "x", "y", "z", "BlockEntityVersion", "Command", "CustomName", "ExecuteOnFirstTick", "LPCommandMode", "LPCondionalMode", "LPRedstoneMode",
    "LastExecution", "LastOutput", "LastOutputParams", "SuccessCount", "TickDelay", "TrackOutput", "Version", "auto", "conditionMet", "conditionalMode", "powered",
];

impl Cb {
    /// 置いたときの既定（BDS で確かめた値）
    pub fn new(mode: Mode) -> Self {
        Cb {
            command: String::new(),
            custom_name: String::new(),
            last_output: String::new(),
            last_params: vec![],
            success: 0,
            tick_delay: 0,
            track_output: true,
            first_tick: mode == Mode::Repeat,
            auto: mode == Mode::Chain,
            condition_met: false,
            conditional_mode: false,
            powered: false,
            lp_mode: 0,
            lp_cond: false,
            lp_redstone: false,
            last_execution: 0,
            extra: Compound::new(),
        }
    }

    pub fn from_nbt(be: &Compound, mode: Mode) -> Self {
        let d = Cb::new(mode);
        let b = |k: &str, def: bool| be.int(k).map(|v| v != 0).unwrap_or(def);
        let params = match be.get("LastOutputParams") {
            Some(Value::List(_, l)) => l.iter().filter_map(|v| if let Value::String(s) = v { Some(s.clone()) } else { None }).collect(),
            _ => vec![],
        };
        Cb {
            command: be.str("Command").unwrap_or("").to_string(),
            custom_name: be.str("CustomName").unwrap_or("").to_string(),
            last_output: be.str("LastOutput").unwrap_or("").to_string(),
            last_params: params,
            success: be.int("SuccessCount").unwrap_or(0) as i32,
            tick_delay: be.int("TickDelay").unwrap_or(0).max(0) as i32,
            track_output: b("TrackOutput", d.track_output),
            first_tick: b("ExecuteOnFirstTick", d.first_tick),
            auto: b("auto", d.auto),
            condition_met: b("conditionMet", false),
            conditional_mode: b("conditionalMode", false),
            powered: b("powered", false),
            lp_mode: be.int("LPCommandMode").unwrap_or(0) as i32,
            lp_cond: b("LPCondionalMode", false),
            lp_redstone: b("LPRedstoneMode", false),
            last_execution: be.int("LastExecution").unwrap_or(0),
            extra: Compound(be.0.iter().filter(|(k, _)| !KNOWN_KEYS.contains(&k.as_str())).cloned().collect()),
        }
    }

    /// BDS と同じキー・型の NBT（x y z も入れる）
    pub fn to_nbt(&self, p: [i32; 3]) -> Compound {
        let by = |b: bool| Value::Byte(b as i8);
        let mut c = Compound::new();
        c.insert("BlockEntityVersion", Value::Int(0));
        c.insert("Command", Value::String(self.command.clone()));
        c.insert("CustomName", Value::String(self.custom_name.clone()));
        c.insert("ExecuteOnFirstTick", by(self.first_tick));
        c.insert("LPCommandMode", Value::Int(self.lp_mode));
        c.insert("LPCondionalMode", by(self.lp_cond));
        c.insert("LPRedstoneMode", by(self.lp_redstone));
        c.insert("LastExecution", Value::Long(self.last_execution));
        c.insert("LastOutput", Value::String(self.last_output.clone()));
        c.insert("LastOutputParams", Value::List(8, self.last_params.iter().map(|s| Value::String(s.clone())).collect()));
        c.insert("SuccessCount", Value::Int(self.success));
        c.insert("TickDelay", Value::Int(self.tick_delay));
        c.insert("TrackOutput", by(self.track_output));
        c.insert("Version", Value::Int(VERSION));
        c.insert("auto", by(self.auto));
        c.insert("conditionMet", by(self.condition_met));
        c.insert("conditionalMode", by(self.conditional_mode));
        c.insert("id", Value::String("CommandBlock".into()));
        c.insert("powered", by(self.powered));
        for (k, v) in &self.extra.0 {
            c.insert(k.clone(), v.clone());
        }
        c.insert("x", Value::Int(p[0]));
        c.insert("y", Value::Int(p[1]));
        c.insert("z", Value::Int(p[2]));
        c
    }

    /// 動く状態か（常時実行か、信号がある）
    pub fn active(&self) -> bool {
        self.auto || self.powered
    }

    /// say などに出る名前（BDS は名前のあとに §r を付ける）
    pub fn speaker(&self) -> String {
        let n = if self.custom_name.is_empty() { "!" } else { self.custom_name.as_str() };
        format!("{n}§r")
    }
}

// ---- パケット ----

/// CommandBlockUpdate（id 78、gophertunnel packet/command_block_update.go）
#[derive(Clone, Debug)]
pub struct Update {
    pub block: bool,
    pub pos: [i32; 3],
    pub mode: u32,
    pub needs_redstone: bool,
    pub conditional: bool,
    pub minecart: u64,
    pub command: String,
    pub last_output: String,
    pub name: String,
    pub filtered_name: String,
    pub track_output: bool,
    pub tick_delay: u32,
    pub first_tick: bool,
}

pub const ID_UPDATE: u32 = 78;

pub fn read_update(r: &mut Reader) -> crate::proto::io::Result<Update> {
    let block = r.bool()?;
    let (mut pos, mut mode, mut needs_redstone, mut conditional, mut minecart) = ([0; 3], 0, false, false, 0);
    if block {
        pos = r.block_pos()?;
        mode = r.varu32()?;
        needs_redstone = r.bool()?;
        conditional = r.bool()?;
    } else {
        minecart = r.varu64()?;
    }
    Ok(Update {
        block,
        pos,
        mode,
        needs_redstone,
        conditional,
        minecart,
        command: r.string()?,
        last_output: r.string()?,
        name: r.string()?,
        filtered_name: r.string()?,
        track_output: r.bool()?,
        tick_delay: r.u32()?,
        first_tick: r.bool()?,
    })
}

/// Text type 10（object: rawtext の JSON。BDS が commandblockoutput に使う形）
fn text_object(json: &str) -> Vec<u8> {
    pk::packet(pk::id::TEXT, |w| {
        w.bool(false).u8(0).u8(10).string(json);
        w.string("").string("").bool(false);
    })
}

/// プレイヤーのコマンドを、ほかのオペレーターへ知らせる Text（commandblockoutput と同じ形。commands.rs の reply）
pub fn notice_packet(speaker: &str, key: &str, params: &[String]) -> Vec<u8> {
    text_object(&output_json(speaker, key, params))
}

/// commandblockoutput の文（BDS と同じ形。末尾に改行が付く）
fn output_json(speaker: &str, key: &str, params: &[String]) -> String {
    let mut parts = vec![serde_json::json!({"text": "§7§o["}), serde_json::json!({"translate": speaker}), serde_json::json!({"text": ": "})];
    if params.is_empty() {
        parts.push(serde_json::json!({ "translate": key }));
    } else {
        let with: Vec<serde_json::Value> = params.iter().map(|p| serde_json::json!({ "text": p })).collect();
        parts.push(serde_json::json!({"translate": key, "with": {"rawtext": with}}));
    }
    parts.push(serde_json::json!({"text": "]"}));
    format!("{}\n", serde_json::json!({ "rawtext": parts }))
}

// ---- 全体の状態 ----

struct Loaded {
    cb: Cb,
    mode: Mode,
    facing: u8,
    conditional: bool,
    /// ワールドへまだ書いていない
    dirty: bool,
    /// 最後に動いた tick などだけが変わった（止めるときに書く）
    stale: bool,
    /// 予約している tick
    scheduled: Option<u64>,
}

#[derive(Default)]
struct CbWorld {
    known: HashMap<[i32; 3], Loaded>,
    /// 予約（tick → 位置）
    queue: BTreeMap<u64, Vec<[i32; 3]>>,
    ready: bool,
    /// 重いものをログに出した時刻（同じ位置は 1 分に 1 回）
    heavy_logged: HashMap<[i32; 3], u64>,
    budget_logged: u64,
    /// /tickingarea のチャンクで、コマンドブロックを探し終えたもの（人が来ていなくても動かすため）
    scanned: HashSet<(i32, i32)>,
}

static CBW: LazyLock<[Mutex<CbWorld>; super::dim::SLOTS]> = LazyLock::new(Default::default);
/// 本物のレッドストーンからの信号（次元, 位置, 入ったか）。tick で取る
static SIGNALS: Mutex<Vec<(i32, [i32; 3], bool)>> = Mutex::new(Vec::new());

/// 今の次元（dim::current）の表
fn cbw() -> std::sync::MutexGuard<'static, CbWorld> {
    CBW[super::dim::idx(super::dim::current())].lock().unwrap()
}

/// レッドストーンの差し込み口: 今の次元のコマンドブロックの位置の信号が変わった。次の tick で反映する。
pub fn redstone_signal(p: [i32; 3], on: bool) {
    if let Ok(mut s) = SIGNALS.lock() {
        s.push((super::dim::current(), p, on));
    }
}

fn debug() -> bool {
    std::env::var_os("KARO_DEBUG").is_some()
}

/// 隣のブロックだけで見る簡単な信号（レバー・ボタン・レッドストーンブロック・たいまつ・感圧板など）。
pub fn simple_power(c: &BCtx, p: [i32; 3]) -> bool {
    let b = &c.shared.blocks;
    (0..6u8).any(|f| {
        let q = side(p, f);
        let r = c.get(q);
        let n = c.name(r);
        match n {
            "redstone_block" => true,
            "lever" => state::get_b(b, r, "open_bit"),
            // コマンドブロックの上に立てたたいまつは、そのブロックを動かさない
            "redstone_torch" => !(f == 1 && state::get_s(b, r, "torch_facing_direction") == Some("top")),
            "powered_repeater" | "powered_comparator" => true,
            _ if n.ends_with("_button") => state::get_b(b, r, "button_pressed_bit"),
            _ => state::get_i(b, r, "redstone_signal").unwrap_or(0) > 0,
        }
    })
}

fn mode_of_rid(c: &BCtx, rid: u32) -> Option<(Mode, u8, bool)> {
    let m = Mode::of_name(c.name(rid))?;
    let b = &c.shared.blocks;
    let f = state::get_i(b, rid, "facing_direction").unwrap_or(0).clamp(0, 5) as u8;
    Some((m, f, state::get_b(b, rid, "conditional_bit")))
}

/// そのチャンクが誰かの tick の範囲（server.properties の tick-distance。既定 4 チャンクの円）にあるか。
/// BDS はプレイヤーから tick-distance の中のチャンクだけを動かす（コマンドブロックも）。
/// 12/14 Earth: 前は見えている範囲（view-distance 10）なら動かしていた。ロビー（x≈95 z≈15016）のリピートの
/// effect @a[r=1000]（毎 tick の MobEffect 2 個）・clone（毎 tick の UpdateBlock）が、BDS では止まっている
/// 110 マス先（Karon8442 の家 x≈208）でも動き、近くの人へ送られ続けていた
fn chunk_loaded(sessions: &HashMap<ConnId, Session>, shared: &Shared, p: [i32; 3]) -> bool {
    let (cx, cz) = (p[0] >> 4, p[2] >> 4);
    let r = shared.config.props.get("tick-distance").and_then(|v| v.parse::<i32>().ok()).unwrap_or(4).clamp(0, 12);
    let d = super::dim::current();
    sessions.values().any(|s| {
        if s.state != State::InGame || s.dim != d || !s.wants_chunk(cx, cz) {
            return false;
        }
        let (dx, dz) = (((s.position[0].floor() as i32) >> 4) - cx, ((s.position[2].floor() as i32) >> 4) - cz);
        dx * dx + dz * dz <= r * r
    })
}

impl CbWorld {
    fn init(&mut self, shared: &Shared) {
        if self.ready {
            return;
        }
        self.ready = true;
        let rids: Vec<u32> = shared.blocks.states.iter().filter(|s| is_name(&s.name)).map(|s| s.network_hash).collect();
        if debug() {
            eprintln!("コマンドブロック: 見張るブロックの状態 {} 個", rids.len());
        }
        watch::watch_rids(rids);
    }

    fn schedule(&mut self, p: [i32; 3], at: u64) {
        let Some(l) = self.known.get_mut(&p) else { return };
        if l.scheduled.is_some_and(|s| s <= at) {
            return;
        }
        l.scheduled = Some(at);
        self.queue.entry(at).or_default().push(p);
    }

    /// 覚える（ブロックエンティティが無ければ既定で作って書く）。コマンドブロックでなければ false。
    fn load(&mut self, c: &BCtx, p: [i32; 3], be: Option<Compound>, sessions: &HashMap<ConnId, Session>, out: &mut Outbox) -> bool {
        if self.known.contains_key(&p) {
            return true;
        }
        let rid = c.get(p);
        let Some((mode, facing, conditional)) = mode_of_rid(c, rid) else { return false };
        let s = c.shared;
        let be = be.or_else(|| c.w.block_entity(p, &s.blocks, s.fallback_block)).filter(|b| b.str("id") == Some("CommandBlock"));
        let (cb, fresh) = match be {
            Some(b) => (Cb::from_nbt(&b, mode), false),
            None => (Cb::new(mode), true),
        };
        if fresh {
            let nbt = cb.to_nbt(p);
            c.w.set_block_entity(p, Some(nbt.clone()), &s.blocks, s.fallback_block);
            out.broadcast(sessions, &super::blocks::block_actor_data(p, &nbt), None);
        }
        for q in std::iter::once(p).chain((0..6u8).map(|f| side(p, f))) {
            watch::watch_chunk(q[0] >> 4, q[2] >> 4, true);
        }
        let repeat_on = mode == Mode::Repeat && cb.active();
        self.known.insert(p, Loaded { cb, mode, facing, conditional, dirty: false, stale: false, scheduled: None });
        if debug() {
            eprintln!("コマンドブロック: 覚えた {:?} {:?}", p, mode);
        }
        repeat_on
    }

    fn forget(&mut self, c: &BCtx, p: [i32; 3]) {
        if self.known.remove(&p).is_some() {
            let s = c.shared;
            if c.w.block_entity(p, &s.blocks, s.fallback_block).is_some_and(|b| b.str("id") == Some("CommandBlock")) {
                c.w.set_block_entity(p, None, &s.blocks, s.fallback_block);
            }
            if debug() {
                eprintln!("コマンドブロック: 消えた {:?}", p);
            }
        }
    }

    /// 信号が変わったら記録し、立ち上がりで動かす
    fn set_power(&mut self, p: [i32; 3], on: bool, now: u64) {
        let Some(l) = self.known.get_mut(&p) else { return };
        if l.cb.powered == on {
            return;
        }
        let was = l.cb.active();
        l.cb.powered = on;
        l.dirty = true;
        let rising = !was && l.cb.active();
        let (mode, delay, first) = (l.mode, l.cb.tick_delay.max(0) as u64, l.cb.first_tick);
        if rising {
            self.activate(p, mode, delay, first, now);
        }
    }

    /// 動き始め（インパルスは 1 回、リピートは繰り返しの開始）
    fn activate(&mut self, p: [i32; 3], mode: Mode, delay: u64, first: bool, now: u64) {
        match mode {
            Mode::Impulse => self.schedule(p, now + delay),
            Mode::Repeat => self.schedule(p, if first { now } else { now + delay.max(1) }),
            Mode::Chain => {}
        }
    }
}

// ---- 入口 ----

/// 右クリック（blocks::activate から）。オペレーターでクリエイティブなら画面を開く扱いにして true。
pub fn on_use(shared: &Shared, sessions: &HashMap<ConnId, Session>, id: ConnId, p: [i32; 3], window: u8, out: &mut Outbox) -> bool {
    let Some(me) = sessions.get(&id) else { return false };
    if !may_edit(me) {
        return false;
    }
    // 開く前に、最新の中身を送る
    if let Some(c) = BCtx::new(shared) {
        let mut g = cbw();
        g.init(shared);
        g.load(&c, p, None, sessions, out);
        if let Some(l) = g.known.get(&p) {
            out.push(id, super::blocks::block_actor_data(p, &l.cb.to_nbt(p)));
        }
    }
    // 編集の画面を開く（BDS と同じく ContainerOpen の種類 16）
    out.push(id, pk::container_open(window, CONTAINER_TYPE, p, -1));
    true
}

/// CommandBlockUpdate を受けた（players::process から）。
pub fn update(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, u: Update, out: &mut Outbox, now: u64) {
    let Some(me) = sessions.get(&id) else { return };
    let who = me.identity.display_name.clone();
    if !u.block {
        // コマンドブロック付きのトロッコはまだ無い
        if debug() {
            eprintln!("コマンドブロック: トロッコ {} の設定は未対応（{}）", u.minecart, who);
        }
        return;
    }
    let p = u.pos;
    let d2: f32 = (0..3).map(|i| (p[i] as f32 + 0.5 - me.position[i]).powi(2)).sum();
    if !may_edit(me) || d2 > REACH * REACH {
        eprintln!("コマンドブロック: {} の設定を受けない {:?}（権限 {:?} モード {} 距離 {:.1}）", who, p, me.permission, me.game_mode, d2.sqrt());
        return;
    }
    let Some(c) = BCtx::new(shared) else { return };
    let rid = c.get(p);
    if mode_of_rid(&c, rid).is_none() {
        return;
    }
    let mut g = cbw();
    g.init(shared);
    g.load(&c, p, None, sessions, out);
    // ブロックの種類・条件付きを変える（向きはそのまま）
    let mode = Mode::from_u32(u.mode);
    let new_rid = state::rename(&shared.blocks, rid, mode.block_name()).map(|r| state::set(&shared.blocks, r, &[("conditional_bit", V::B(u.conditional))])).unwrap_or(rid);
    if new_rid != rid && c.w.set_block(p, new_rid, &shared.blocks, shared.air, shared.fallback_block) {
        out.broadcast(sessions, &pk::update_block(p, new_rid), None);
    }
    let powered = SIMPLE_POWER.load(Ordering::Relaxed) && simple_power(&c, p);
    let Some(l) = g.known.get_mut(&p) else { return };
    let (was_active, was_mode) = (l.cb.active(), l.mode);
    // BDS は先頭の / も含めてそのまま保存する（実行のときに取る）
    l.cb.command = u.command.chars().take(MAX_COMMAND).collect();
    l.cb.custom_name = u.name.chars().take(256).collect();
    l.cb.track_output = u.track_output;
    l.cb.tick_delay = u.tick_delay.min(i32::MAX as u32) as i32;
    l.cb.first_tick = u.first_tick;
    l.cb.auto = !u.needs_redstone;
    l.cb.conditional_mode = u.conditional;
    l.cb.success = 0;
    if SIMPLE_POWER.load(Ordering::Relaxed) {
        l.cb.powered = powered;
    }
    if !l.cb.track_output {
        l.cb.last_output.clear();
        l.cb.last_params.clear();
    }
    l.mode = mode;
    l.conditional = u.conditional;
    l.dirty = true;
    let nbt = l.cb.to_nbt(p);
    let (active, delay, first) = (l.cb.active(), l.cb.tick_delay as u64, l.cb.first_tick);
    eprintln!("コマンドブロック: {} が {:?} を設定 {:?} 条件付き={} 常時={} 遅延={} 「{}」", who, p, mode, u.conditional, !u.needs_redstone, delay, nbt.str("Command").unwrap_or(""));
    c.w.set_block_entity(p, Some(nbt.clone()), &shared.blocks, shared.fallback_block);
    if let Some(l) = g.known.get_mut(&p) {
        l.dirty = false;
    }
    out.broadcast(sessions, &super::blocks::block_actor_data(p, &nbt), None);
    // 動き始め: インパルスは止まっていたものが動く状態になったとき（auto 0→1・種類を変えたとき）。リピートは動く状態なら
    let start = match mode {
        Mode::Impulse => active && (!was_active || was_mode != Mode::Impulse),
        Mode::Repeat => active,
        Mode::Chain => false,
    };
    if start {
        g.activate(p, mode, delay, first, now);
    }
}

/// 止める前・定期: 変えた中身をワールドへ書く。
pub fn flush_all(shared: &Shared) {
    for d in crate::game::dim::all() {
        let _dim = super::dim::enter(d);
        let Some(c) = BCtx::new(shared) else { continue };
        let mut g = cbw();
        for l in g.known.values_mut() {
            if l.stale {
                l.dirty = true;
                l.stale = false;
            }
        }
        flush(&c, &mut g);
    }
}

fn flush(c: &BCtx, g: &mut CbWorld) {
    let s = c.shared;
    let mut items = vec![];
    for (p, l) in g.known.iter_mut().filter(|(_, l)| l.dirty) {
        l.dirty = false;
        items.push((*p, Some(l.cb.to_nbt(*p))));
    }
    if !items.is_empty() {
        c.w.set_block_entities(items, &s.blocks, s.fallback_block);
    }
}

/// 毎 tick（main から）。見るのは予約の表と、見張りにたまった変化だけ。次元ごと（ネザー・エンドはワールドがあるときだけ）。
pub fn tick(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, ents: &mut Entities, rng: &mut Rng, now: u64) {
    // ストラクチャーブロックの赤石（同じ信号の口。structure_block.rs）
    super::structure_block::tick(&mut W { sessions, shared, ents, out, rng, tick: now, depth: 0, ran: 0 });
    let mut signals = SIGNALS.lock().map(|mut s| std::mem::take(&mut *s)).unwrap_or_default();
    for d in crate::game::dim::all() {
        if d > 0 && shared.world_in(d).is_none() {
            continue;
        }
        let _dim = super::dim::enter(d);
        let mine: Vec<([i32; 3], bool)> = signals.iter().filter(|s| super::dim::idx(s.0) == super::dim::idx(d)).map(|s| (s.1, s.2)).collect();
        signals.retain(|s| super::dim::idx(s.0) != super::dim::idx(d));
        tick_dim(sessions, shared, out, ents, rng, now, d, mine);
    }
}

#[allow(clippy::too_many_arguments)]
fn tick_dim(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, ents: &mut Entities, rng: &mut Rng, now: u64, d: i32, signals: Vec<([i32; 3], bool)>) {
    let Some(c) = BCtx::new(shared) else { return };
    let mut guard = cbw();
    let g = &mut *guard;
    g.init(shared);
    // 1) コマンドブロックの入ったチャンクを読んだ
    for (cx, cz) in watch::take_loaded(d) {
        for be in c.w.block_entities_in(cx, cz, &shared.blocks, shared.fallback_block) {
            if be.str("id") != Some("CommandBlock") {
                continue;
            }
            let (Some(x), Some(y), Some(z)) = (be.int("x"), be.int("y"), be.int("z")) else { continue };
            let p = [x as i32, y as i32, z as i32];
            if !g.known.contains_key(&p) && g.load(&c, p, Some(be), sessions, out) {
                // 動いていたリピートは続きから
                g.schedule(p, now + 1);
            }
        }
    }
    // 2) まわりの変化（置かれた・壊れた・信号）
    // 1b) /tickingarea のチャンク（人が来ていないと読まれない）のコマンドブロックを探す。1 tick に 4 チャンクまで
    if now % 10 == 0 {
        let todo: Vec<(i32, i32)> = shared.ws.ticking_in(d).iter().copied().filter(|c| !g.scanned.contains(c)).take(4).collect();
        for (cx, cz) in todo {
            g.scanned.insert((cx, cz));
            for be in c.w.block_entities_in(cx, cz, &shared.blocks, shared.fallback_block) {
                if be.str("id") != Some("CommandBlock") {
                    continue;
                }
                let (Some(x), Some(y), Some(z)) = (be.int("x"), be.int("y"), be.int("z")) else { continue };
                let p = [x as i32, y as i32, z as i32];
                if !g.known.contains_key(&p) && g.load(&c, p, Some(be), sessions, out) {
                    g.schedule(p, now + 1);
                }
            }
        }
    }
    let changes = watch::take_changes(d);
    let simple = SIMPLE_POWER.load(Ordering::Relaxed);
    let mut recheck: HashSet<[i32; 3]> = HashSet::new();
    for (p, rid) in changes {
        let cb_here = Mode::of_name(state::short(&shared.blocks, rid)).is_some();
        match (g.known.contains_key(&p), cb_here) {
            (true, false) => g.forget(&c, p),
            (true, true) => {
                if let Some((m, f, cond)) = mode_of_rid(&c, rid) {
                    let l = g.known.get_mut(&p).unwrap();
                    (l.mode, l.facing, l.conditional) = (m, f, cond);
                    l.cb.conditional_mode = cond;
                }
                recheck.insert(p);
            }
            (false, true) => {
                if g.load(&c, p, None, sessions, out) {
                    g.schedule(p, now + 1);
                }
                recheck.insert(p);
            }
            (false, false) => {}
        }
        if simple {
            for f in 0..6u8 {
                let q = side(p, f);
                if g.known.contains_key(&q) {
                    recheck.insert(q);
                }
            }
        }
    }
    if simple {
        for p in recheck {
            if g.known.contains_key(&p) {
                let on = simple_power(&c, p);
                g.set_power(p, on, now);
            }
        }
    }
    for (p, on) in signals {
        g.set_power(p, on, now);
    }
    // 3) 予約したものを動かす
    let due: Vec<u64> = g.queue.range(..=now).map(|(k, _)| *k).collect();
    let mut budget = MAX_PER_TICK;
    let max_chain = match shared.body.gamerules.get("maxcommandchainlength") {
        Some(super::survival::RuleValue::Int(i)) => i.clamp(0, 65535) as usize,
        _ => 65535,
    };
    let mut w = W { sessions, shared, ents, out, rng, tick: now, depth: 0, ran: 0 };
    let mut overflow = 0usize;
    for k in due {
        let list = g.queue.remove(&k).unwrap_or_default();
        for p in list {
            let Some(l) = g.known.get_mut(&p) else { continue };
            if l.scheduled != Some(k) {
                continue; // 予約し直された
            }
            l.scheduled = None;
            let (mode, active, delay) = (l.mode, l.cb.active(), l.cb.tick_delay.max(0) as u64);
            if budget == 0 {
                overflow += 1;
                g.schedule(p, now + 1);
                continue;
            }
            if !(chunk_loaded(w.sessions, shared, p) || shared.ws.in_ticking_area((p[0] >> 4, p[2] >> 4))) {
                // 誰も近くにいないチャンクは動かさない（1 秒ごとに見直す）
                g.schedule(p, now + 20);
                continue;
            }
            match mode {
                Mode::Repeat if !active => continue,
                Mode::Chain if !active => continue,
                _ => {}
            }
            let mut visited = HashSet::new();
            run_chain(&c, g, &mut w, p, now, &mut budget, max_chain, &mut visited);
            if mode == Mode::Repeat {
                g.schedule(p, now + delay.max(1));
            }
        }
    }
    if overflow > 0 && now >= g.budget_logged + 200 {
        g.budget_logged = now;
        eprintln!("コマンドブロック: 1 tick の上限 {MAX_PER_TICK} を超えた。{overflow} 個を次の tick へ回した");
    }
    // 4) 1 秒ごとに書き出す
    if now % 20 == 0 {
        flush(&c, g);
    }
}

/// p を動かし、向きの先のチェーンを同じ tick に続けて動かす。
#[allow(clippy::too_many_arguments)]
fn run_chain(c: &BCtx, g: &mut CbWorld, w: &mut W, start: [i32; 3], now: u64, budget: &mut usize, max_chain: usize, visited: &mut HashSet<[i32; 3]>) {
    let mut cur = start;
    let mut count = 0usize;
    loop {
        visited.insert(cur);
        exec_one(c, g, w, cur, now);
        *budget = budget.saturating_sub(1);
        count += 1;
        let Some(facing) = g.known.get(&cur).map(|l| l.facing) else { return };
        let next = side(cur, facing);
        if visited.contains(&next) || count >= max_chain {
            return;
        }
        if !g.known.contains_key(&next) {
            // まだ覚えていないチェーン（読み込み前など）
            let out = &mut *w.out;
            if !g.load(c, next, None, w.sessions, out) {
                return;
            }
        }
        let l = &g.known[&next];
        if l.mode != Mode::Chain || !l.cb.active() {
            return;
        }
        let delay = l.cb.tick_delay.max(0) as u64;
        if delay > 0 {
            g.schedule(next, now + delay);
            return;
        }
        if *budget == 0 {
            g.schedule(next, now + 1);
            return;
        }
        cur = next;
    }
}

/// 1 個を動かす（条件付き・ゲームルール・出力の記録・commandblockoutput）。成功したら true。
fn exec_one(_c: &BCtx, g: &mut CbWorld, w: &mut W, p: [i32; 3], now: u64) -> bool {
    let Some(l) = g.known.get(&p) else { return false };
    let (facing, conditional, mode) = (l.facing, l.conditional, l.mode);
    // 条件付き: 後ろ（向きの反対）のコマンドブロックが成功していたか
    let met = if conditional {
        let back = side(p, super::blocks::place::opposite_face(facing));
        g.known.get(&back).is_some_and(|b| b.cb.success > 0)
    } else {
        true
    };
    let enabled = w.shared.body.gamerules.bool("commandblocksenabled");
    let before = l.cb.clone();
    let mut o = Out::default();
    let t0 = Instant::now();
    if met && enabled && !before.command.trim().is_empty() {
        let ctx = Ctx {
            executor: None,
            pos: [p[0] as f64 + 0.5, p[1] as f64 + 0.5, p[2] as f64 + 0.5],
            rot: [0.0, 0.0],
            eyes: false,
            // BDS のコマンドブロックの権限（gamedirectors）
            level: 1,
            name: before.speaker(),
            // ブロックの次元
            dim: super::dim::current(),
        };
        w.depth = 0;
        w.ran = 0;
        crate::script::kevents_text::mark("CommandBlock");
        crate::script::set_direct(Some(crate::script::Direct::Block(p, ctx.dim)));
        commands::run_line(w, &ctx, &before.command, &mut o);
        crate::script::set_direct(None);
    }
    let took = t0.elapsed();
    if took >= HEAVY && now >= g.heavy_logged.get(&p).copied().unwrap_or(0) {
        g.heavy_logged.insert(p, now + 1200);
        eprintln!("重いコマンドブロック {:?} {:.1}ms: {}", p, took.as_secs_f64() * 1000.0, before.command);
    }
    let Some(l) = g.known.get_mut(&p) else { return false };
    l.cb.condition_met = met;
    l.cb.last_execution = now as i64;
    l.cb.lp_mode = mode as i32;
    l.cb.lp_cond = conditional;
    l.cb.lp_redstone = !l.cb.auto;
    l.cb.success = if met && enabled { o.success as i32 } else { 0 };
    let last = o.msgs.last().cloned();
    if l.cb.track_output {
        if let Some((key, _, params)) = &last {
            l.cb.last_output = key.clone();
            l.cb.last_params = params.clone();
        }
    }
    let changed = l.cb.last_output != before.last_output || l.cb.last_params != before.last_params || l.cb.success != before.success || l.cb.condition_met != before.condition_met;
    // 書き戻すのは中身が変わったときだけ（毎回書くと、1 秒ごとにチャンクのブロックデータを全部読み直して重い。
    // 最後に動いた tick だけの違いは、止めるときの flush_all で書く）
    if changed {
        l.dirty = true;
    } else {
        l.stale = true;
    }
    let speaker = l.cb.speaker();
    let nbt = changed.then(|| l.cb.to_nbt(p));
    let success = l.cb.success > 0;
    if let Some(nbt) = nbt {
        w.out.broadcast(w.sessions, &super::blocks::block_actor_data(p, &nbt), None);
    }
    // commandblockoutput: オペレーターへ出力を知らせる
    if let Some((key, _, params)) = last {
        if w.shared.body.gamerules.bool("commandblockoutput") {
            let msg = text_object(&output_json(&speaker, &key, &params));
            let ops: Vec<ConnId> = w.sessions.iter().filter(|(_, s)| s.state == State::InGame && s.permission == Permission::Operator).map(|(&i, _)| i).collect();
            for id in ops {
                w.out.push(id, msg.clone());
            }
        }
    }
    success
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nbt_roundtrip() {
        let mut cb = Cb::new(Mode::Repeat);
        cb.command = "say hi".into();
        cb.last_params = vec!["Tester".into()];
        cb.extra.insert("isMovable", Value::Byte(1));
        let n = cb.to_nbt([1, 2, 3]);
        assert_eq!(n.str("id"), Some("CommandBlock"));
        assert_eq!(n.int("Version"), Some(55));
        assert!(matches!(n.get("LastExecution"), Some(Value::Long(0))));
        assert!(matches!(n.get("LPCondionalMode"), Some(Value::Byte(0))));
        let back = Cb::from_nbt(&n, Mode::Repeat);
        assert_eq!(back, cb);
    }

    #[test]
    fn defaults_like_bds() {
        assert!(!Cb::new(Mode::Impulse).auto);
        assert!(Cb::new(Mode::Repeat).first_tick);
        assert!(Cb::new(Mode::Chain).auto);
        assert_eq!(Cb::new(Mode::Impulse).speaker(), "!§r");
    }

    #[test]
    fn output_like_bds() {
        let j = output_json("Nm§r", "commands.testfor.success", &["Tester".into()]);
        assert_eq!(
            j,
            "{\"rawtext\":[{\"text\":\"§7§o[\"},{\"translate\":\"Nm§r\"},{\"text\":\": \"},{\"translate\":\"commands.testfor.success\",\"with\":{\"rawtext\":[{\"text\":\"Tester\"}]}},{\"text\":\"]\"}]}\n"
        );
    }
}
