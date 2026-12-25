//! Java の人 1 人: 入る・届いたパケットを Session の値と出来事へ・ゲームの状態から Java のパケットを作る。

use super::codec::{self, Nbt, R, W};

/// play の clientbound パケットを始める。番号は呼ぶ所ごとに 1 回だけ引く（表は 1 つだけなので使い回せる。毎回の文字列の引きが重かった）
macro_rules! pk {
    ($d:expr, $n:literal) => {{
        static P: std::sync::OnceLock<i32> = std::sync::OnceLock::new();
        W::packet(*P.get_or_init(|| $d.pid("play", "clientbound", $n)))
    }};
}
use super::data::JavaData;
use super::net::{Joined, WCmd};
use super::{CONN_BASE, Chunks, JavaServer, Key};
use crate::game::blocks::BlockEv;
use crate::game::inventory::Inv;
use crate::game::items::Stack;
use crate::game::session::{Event, Session, Shared, State};
use crate::nethernet::server::ConnId;
use std::collections::{HashMap, HashSet, VecDeque};
use std::io;
use std::sync::mpsc::Sender;

pub(crate) const EYE: f32 = 1.62;
/// 1 人 1 tick に送るチャンクの数の上限
const CHUNKS_PER_TICK: usize = 16;

/// 開いている入れ物（Java の窓）
struct Win {
    id: u8,
    /// 統合版の窓（s.container.window）
    bedrock: u8,
    size: usize,
    /// 統合版の入れ物の種類（OpenRef.ty: 2 かまど・27 溶鉱炉・28 燻製器・4 醸造台・6/7 発射・ドロッパー・8 ホッパー）
    kind: u8,
}

impl Win {
    /// Java の窓の場所（入れ物の部分）→ 統合版の場所。醸造台だけ並びが違う（統合版 0 材料・1〜3 瓶・4 燃料、Java 0〜2 瓶・3 材料・4 燃料）
    fn map(&self, j: usize) -> usize {
        if self.kind == 4 {
            [1, 2, 3, 0, 4].get(j).copied().unwrap_or(j)
        } else if self.kind == MOUNT_CHEST || self.kind == MOUNT_LLAMA {
            // ロバ・ラバ・ラマ: Java 0 鞍・1 体（無い）・2〜 箱 → 統合版 0 鞍・1〜 箱。
            // ラマは鞍を付けられない（Java の画面では 0 番が出ない）・1 番のじゅうたんは見せるだけ（send_window_content）
            match j {
                0 if self.kind == MOUNT_LLAMA => usize::MAX,
                0 => 0,
                1 => usize::MAX,
                j => j - 1,
            }
        } else {
            j
        }
    }
}

/// 動物・乗り物の持ち物（統合版の s.entity_inv）。馬（0 鞍・1 鎧）と、ロバ・ラバ（0 鞍・1〜 箱）・ラマ（1〜 箱。じゅうたんは Mob.decor）。
/// チェスト付きボート・トロッコ・ホッパー付きトロッコは ENT_BOX（ふつうの箱の窓）
const MOUNT_HORSE: u8 = 201;
const MOUNT_CHEST: u8 = 202;
const MOUNT_LLAMA: u8 = 203;
const ENT_BOX: u8 = 200;
/// クラフター（統合版の ContainerTypeCrafter）。Java は crafter_3x3（MenuType 7）: 0〜8 並び・9〜44 持ち物・45 見本。
/// 止めた場所は ContainerSetData の 0〜8（1 = 止めた）
const CRAFTER: u8 = 36;
/// 今クリックしている人のクラフターの止めた場所（accepts が見る。Java の処理は 1 スレッド）
static CRAFTER_OFF: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);

/// 開いているクラフターの止めた場所（ビット）
fn crafter_off(s: &Session, shared: &Shared) -> u16 {
    let Some(c) = s.container.filter(|c| c.ty == CRAFTER) else { return 0 };
    shared.world_in(s.dim).and_then(|w| w.block_entity(c.pos, &shared.blocks, shared.fallback_block)).map(|be| crate::game::blocks::hopper::crafter_disabled(&be)).unwrap_or(0)
}

/// 開いているクラフターに信号が入っているか（triggered_bit。Java の画面の矢印 = ContainerSetData の 9）
fn crafter_powered(s: &Session, shared: &Shared) -> bool {
    let Some(c) = s.container.filter(|c| c.ty == CRAFTER) else { return false };
    shared.world_in(s.dim).and_then(|w| w.block_at(c.pos, &shared.blocks, shared.air, shared.fallback_block)).is_some_and(|rid| crate::game::blocks::state::get_b(&shared.blocks, rid, "triggered_bit"))
}

/// クラフターの結果の見本（Java の 45 番）。並びが変わったときだけレシピを引く。
/// 作る物は信号が入ったときと同じ探し方（game/blocks/crafter.rs の find）
fn crafter_preview(st: &mut super::station::State, s: &Session, shared: &Shared) -> Option<Stack> {
    let mut grid: [Option<Stack>; 9] = Default::default();
    for (i, g) in grid.iter_mut().enumerate() {
        *g = s.inv.get(Inv::Opened, i).cloned();
    }
    let refs: Vec<Option<&Stack>> = grid.iter().map(|x| x.as_ref()).collect();
    let key = equip_raw(&refs);
    match &st.crafter_res {
        Some((k, r)) if *k == key => r.clone(),
        _ => {
            let r = crate::game::blocks::crafter::find(&shared.tables, &grid);
            st.crafter_res = Some((key, r.clone()));
            r
        }
    }
}

fn is_smelter_kind(k: u8) -> bool {
    matches!(k, 2 | 27 | 28)
}

/// 作業台の窓（Win.kind。統合版の作業台 OpenRef.ty = 1 と同じ）
const CRAFT: u8 = 1;
/// クラフトの並びを置く持ち物の ui の場所（統合版の作業台と同じ: 2×2 は 28〜31・3×3 は 32〜40）
fn grid_ui(gw: usize, i: usize) -> usize {
    if gw == 2 { 28 + i } else { 32 + i }
}

/// いま使っている並びの幅（作業台を開いていれば 3・ほかは持ち物の 2）
fn grid_w(jp: &JP) -> usize {
    if jp.win.as_ref().is_some_and(|w| w.kind == CRAFT) { 3 } else { 2 }
}

fn grid(s: &Session, gw: usize) -> Vec<Option<Stack>> {
    (0..gw * gw).map(|i| s.inv.get(Inv::Ui, grid_ui(gw, i)).cloned().filter(|x| x.count > 0)).collect()
}

/// 並びの物を持ち物へ戻す（閉じた・抜けた）。入らなければ足もとへ
pub(crate) fn return_grid(jp: &mut JP, s: &mut Session, shared: &Shared) {
    let mut back = vec![];
    if let Some(c) = jp.cursor.take() {
        back.push(c);
    }
    for i in (28..41).chain(super::station::UI_SLOTS) {
        if let Some(st) = s.inv.get(Inv::Ui, i).cloned().filter(|x| x.count > 0) {
            s.inv.set(Inv::Ui, i, None);
            back.push(st);
        }
    }
    for st in back {
        let (rest, _) = s.inv.add(st, &shared.tables);
        if let Some(r) = rest {
            s.events.push(Event::Drop(vec![r]));
        }
    }
}

/// Java の作業台の特別な物（レシピの表に無い。BDS の multi・Java の special。決まりは game/craft_special.rs）
fn special_cells(s: &Session, gw: usize) -> Vec<crate::game::craft_special::Cell> {
    grid(s, gw).into_iter().enumerate().filter_map(|(i, x)| x.filter(|x| x.count > 0).map(|st| crate::game::craft_special::Cell { slot: i, x: i % gw, y: i / gw, st })).collect()
}

/// 見本（写せない地図なら出さない）
fn craft_special_preview(s: &Session, shared: &Shared, gw: usize) -> Option<Stack> {
    let sp = crate::game::craft_special::find(&shared.tables, &special_cells(s, gw)).ok()?;
    // ==== F: 地図（jfx） ここから ====
    if let (Some(id), "map_clone") = (sp.map, sp.kind) {
        let w = crate::script::kevents_maps::who(s, shared);
        if crate::game::maps::copy_block_reason(id, w.id.as_deref()).is_some() {
            return None;
        }
    }
    // ==== F ここまで ====
    (sp.out.count <= shared.tables.max_count(sp.out.id)).then_some(sp.out)
}

/// 特別な物を作る（シフトクリックは、同じ物が出来るあいだ続ける）
fn craft_take_special(jp: &mut JP, s: &mut Session, shared: &Shared, gw: usize, mode: i32) {
    let mut first = None;
    let times = if mode == 1 { 64 } else { 1 };
    for _ in 0..times {
        if !craft_special_once(jp, s, shared, gw, mode, &mut first) {
            break;
        }
    }
}

/// 特別な物を 1 回作る（統合版の crafting_multi と同じ決まり）。作れたら true。first = 続けて作っている物の種類（違う物になったら作らない）
fn craft_special_once(jp: &mut JP, s: &mut Session, shared: &Shared, gw: usize, mode: i32, first: &mut Option<i16>) -> bool {
    let t = &shared.tables;
    let cells = special_cells(s, gw);
    let Ok(sp) = crate::game::craft_special::find(t, &cells) else { return false };
    if sp.out.count > t.max_count(sp.out.id) || *first.get_or_insert(sp.out.id) != sp.out.id {
        return false;
    }
    // シフトクリック: 持ち物に入り切らなければ作らない（足もとへ落とさない）
    if mode == 1 && s.inv.room(&sp.out, t) < sp.out.count as u32 {
        return false;
    }
    // ==== F: 地図（jfx） ここから ====
    let w = crate::script::kevents_maps::who(s, shared);
    if let (Some(id), "map_clone") = (sp.map, sp.kind) {
        if crate::script::kevents_maps::copy_before(&w, id, "crafting_table", sp.out.count).is_err() {
            kev_resync(jp);
            return false;
        }
    }
    // ==== F ここまで ====
    let out = sp.out.clone();
    if mode == 0 {
        match &mut jp.cursor {
            None => jp.cursor = Some(out),
            Some(c) if c.same_kind(&out) && c.count as u32 + out.count as u32 <= t.max_count(c.id).max(1) as u32 => c.count += out.count,
            Some(_) => return false,
        }
    } else {
        let targets: Vec<(Inv, usize)> = (0..9).rev().chain((9..36).rev()).map(|i| (Inv::Main, i)).collect();
        if let Some(rest) = move_into(s, shared, out, &targets) {
            s.events.push(Event::Drop(vec![rest]));
        }
    }
    for c in &cells {
        if !sp.keep.contains(&c.slot) {
            let at = grid_ui(gw, c.slot);
            let mut st = c.st.clone();
            st.count -= 1;
            s.inv.set(Inv::Ui, at, (st.count > 0).then_some(st));
        }
    }
    // ==== F: 地図（jfx） ここから ====
    if let (Some(id), "map_clone") = (sp.map, sp.kind) {
        crate::script::kevents_maps::copied(&w, id, "crafting_table", sp.out.count);
    }
    // ==== F ここまで ====
    jp.craft_key = u64::MAX;
    true
}

/// 出来上がりの場所を押した（mode 0: 手に取る・1: できるだけ作って持ち物へ）
fn craft_take(jp: &mut JP, s: &mut Session, shared: &Shared, mode: i32) {
    let t = &shared.tables;
    let gw = grid_w(jp);
    let times = if mode == 1 { 64 } else if mode == 0 { 1 } else { return };
    let mut first: Option<String> = None;
    // スクリプトの itemCrafted（統合版の run_requests と同じく、作ったレシピと回数）
    let mut made: Option<(u32, u8)> = None;
    // karo.beforeEvents.playerCraft で書き換えた出来上がり（1 回目に聞き、シフトで続けて作る間も同じ物）
    let mut over: Option<Stack> = None;
    for _ in 0..times {
        let g = grid(s, gw);
        let Some(r) = super::craft::find(t, super::data::get(), &g, gw) else {
            // 表に無い特別な物（地図の写し・花火など）
            if first.is_none() {
                craft_take_special(jp, s, shared, gw, mode);
            }
            break;
        };
        let is_first = first.is_none();
        if first.get_or_insert_with(|| r.id.clone()) != &r.id {
            break;
        }
        if is_first {
            match crate::script::kevents_work::craft_java(s, shared, &r.id, &r.outputs[0]) {
                Ok(n) => over = n,
                Err(()) => {
                    kev_resync(jp);
                    break;
                }
            }
        }
        let nid = match made {
            Some((nid, _)) => Some(nid),
            None => t.recipes.iter().find(|(_, x)| std::ptr::eq(*x, r)).map(|(&nid, _)| nid),
        };
        let mut out = over.clone().unwrap_or_else(|| r.outputs[0].clone());
        out.stack_id = 0;
        // シュルカーボックス・バンドルの染め直し: 中身を引き継ぐ
        if over.is_none() && nid.is_some_and(|n| t.user_data_recipes.contains(&n)) {
            crate::game::craft_special::carry_user_data(t, &special_cells(s, gw), &mut out);
        }
        // シフトクリック: 持ち物に入り切らなくなったら止める（足もとへ落とさない）
        if mode == 1 && s.inv.room(&out, t) < out.count as u32 {
            break;
        }
        if mode == 0 {
            match &mut jp.cursor {
                None => jp.cursor = Some(out),
                Some(c) if c.same_kind(&out) && c.count as u32 + out.count as u32 <= t.max_count(c.id).max(1) as u32 => c.count += out.count,
                Some(_) => break,
            }
        } else {
            let targets: Vec<(Inv, usize)> = (0..9).rev().chain((9..36).rev()).map(|i| (Inv::Main, i)).collect();
            if let Some(rest) = move_into(s, shared, out, &targets) {
                s.events.push(Event::Drop(vec![rest]));
            }
        }
        // 材料を 1 つずつ使う（バケツなどは残る）
        for i in 0..gw * gw {
            let at = grid_ui(gw, i);
            if let Some(mut st) = s.inv.get(Inv::Ui, at).cloned().filter(|x| x.count > 0) {
                let rem = super::craft::remainder(t, &st);
                st.count -= 1;
                if st.count == 0 {
                    s.inv.set(Inv::Ui, at, rem);
                } else {
                    s.inv.set(Inv::Ui, at, Some(st));
                    if let Some(r) = rem {
                        let (rest, _) = s.inv.add(r, t);
                        if let Some(r) = rest {
                            s.events.push(Event::Drop(vec![r]));
                        }
                    }
                }
            }
        }
        if let Some(nid) = nid {
            made = Some((nid, made.map_or(1, |m| m.1.saturating_add(1))));
        }
    }
    jp.craft_key = u64::MAX;
    if let Some(m) = made {
        crate::script::events::crafted(s, shared, &[m], s.container.map(|c| c.pos));
    }
}

pub(crate) struct JP {
    pub tx: Sender<WCmd>,
    /// 中継（ロビーの KDS）を通って来た人。移動は中継元へ頼む（proxy.rs）
    pub forwarded: bool,
    pub conn: ConnId,
    pub name: String,
    pub uuid: [u8; 16],
    pub rid: u64,
    /// 最後に合わせた人の一覧（roster の値。変わったときだけ一覧を比べる）
    pub(crate) roster: u64,
    pub view: i32,
    pub dim: i32,
    pub(crate) loaded: super::fast::FastSet<(i32, i32)>,
    /// Session へ写した持っているチャンクの印（数・中心・次元。mod.rs）
    pub(crate) mirrored: Option<(usize, (i32, i32), i32)>,
    pub(crate) center: (i32, i32),
    /// 送りたいチャンク（近い順）
    want: VecDeque<(i32, i32)>,
    /// 中身が変わったので送り直すチャンク
    reload: HashSet<(i32, i32)>,
    /// クライアントが知っている自分の位置（目の高さ）。サーバーが動かしたら送り直す
    known_pos: [f32; 3],
    /// 位置を断って戻した。サーバーの位置が変わっていなくても、もう一度送る
    tp_again: bool,
    tp_wait: Option<i32>,
    next_tp: i32,
    pub(crate) ents: super::fast::FastMap<u64, super::ents::Tracked>,
    /// 見えるものの見た目の控え（ents.rs）
    pub(crate) ev: super::ents::View,
    pub(crate) listed: super::fast::FastSet<[u8; 16]>,
    inv_sent: Vec<Option<JI>>,
    /// 持ち物の生の値（変わった場所だけ直す）
    inv_raw: Vec<u64>,
    cursor: Option<Stack>,
    cursor_sent: Option<JI>,
    state_id: i32,
    health_sent: (f32, i32, f32),
    xp_sent: (i32, f32),
    mode_sent: i32,
    /// 送った「すぐ生き返る・難しさ・世界の出現地点・OP の段」（変わったら送り直す。send_misc）
    misc_sent: Option<(bool, u8, Option<[i32; 3]>, u8)>,
    held_sent: u8,
    dead_sent: bool,
    /// 生き返った（同じ次元でも RESPAWN を送る。Java は RESPAWN が来るまで死んだ画面のまま）
    respawned: bool,
    /// 自分の死んだときの文（death.*。PLAYER_COMBAT_KILL に入れる）
    death_msg: Option<Nbt>,
    /// 死んでからの tick（死んだときの文は Died の処理の後に届くので、文が来るか 3 tick 待ってから PLAYER_COMBAT_KILL）
    dead_wait: u8,
    keepalive: (std::time::Instant, Option<i64>),
    acks: Vec<i32>,
    win: Option<Win>,
    /// 持ち物を開いているラマの体のじゅうたん（ラマでなければ None。sync で毎 tick 入れる）
    llama_body: Option<Option<Stack>>,
    /// 統合版から届いた入れ物の数値（ContainerSetData: 窓・番号・値）。窓を開いたあとに Java の形で送る
    wdata: Vec<(u8, i32, i32)>,
    /// タイトル・ボスバー・スコアボード・効果（display.rs）
    disp: super::display::Display,
    forms: super::form::Forms,
    station: super::station::State,
    passengers: super::fast::FastMap<u64, Vec<i32>>,
    drag: (i8, Vec<i16>),
    /// クラフトの並びの中身の値（変わったら結果を出し直す）と送った結果
    craft_key: u64,
    craft_sent: Option<JI>,
    on_ground: bool,
    loaded_sent: bool,
    /// 最初に動きが届いた tick（入りたての猶予の起点）
    first_move_tick: u64,
    time_sent: u64,
    started: bool,
    perm_sent: Option<u8>,
    /// 送ったコマンドの形（統合版のパケットの指紋。cmds.rs の補完で使う）
    cmd_hash: u64,
    /// 額縁（エンティティとして見せる。frames.rs）
    frames: super::frames::Frames,
    /// 入力（エリトラ・盾・壊す・inputpermission。input.rs）
    inp: super::input::State,
    /// 自分の操作（壊す・置く。fx.rs が自分の分の効果を送らないため）
    pub(crate) own: super::fx::Own,
}

impl JP {
    pub fn send(&self, w: W) {
        let _ = self.tx.send(WCmd::Pkt(w.finish()));
    }
    pub fn reload_all(&mut self) {
        self.reload.extend(self.loaded.iter().copied());
    }
    pub fn disconnect(&self, data: &JavaData, why: &str) {
        let mut w = W::packet(data.pid("play", "clientbound", "CLIENTBOUND_DISCONNECT"));
        w.text(why);
        self.send(w);
        let _ = self.tx.send(WCmd::Close);
    }
}


fn dim_name(d: i32) -> &'static str {
    match d {
        1 => "minecraft:the_nether",
        2 => "minecraft:the_end",
        _ => "minecraft:overworld",
    }
}

fn java_mode(m: i32) -> u8 {
    match m {
        1 => 1,
        2 => 2,
        6 => 3,
        _ => 0,
    }
}

fn spawn_info(w: &mut W, data: &JavaData, s: &Session) {
    let dt = data.registry_index("minecraft:dimension_type", match s.dim {
        1 => "minecraft:the_nether",
        2 => "minecraft:the_end",
        _ => "minecraft:overworld",
    });
    w.varint(dt.unwrap_or(0) as i32).string(dim_name(s.dim)).i64(0).varint(java_mode(s.game_mode) as i32).varint(0).bool(false).bool(false).bool(false).varint(0).varint(63);
}

/// Java の人の XUID（数字だけ。xuid.rs）。中継されて来た人は中継元が決めた番号（この鯖の表にも残す）
pub(crate) fn xuid_for(shared: &Shared, j: &Joined) -> String {
    let dir = super::xuid::dir_of(shared);
    if let Some(x) = j.xuid.as_deref().filter(|x| !x.is_empty()) {
        if let Some(x) = super::xuid::record_forwarded(&dir, &j.uuid, x) {
            return x;
        }
        eprintln!("java: 中継元の XUID {x} は範囲の外（この鯖で決める）");
    }
    super::xuid::get_or_assign(&dir, &j.uuid)
}

/// 前の ID（"java-<uuid>"）の保存を今の XUID へ移す（まだ今の XUID の保存が無いときだけ・1 回）
fn migrate_legacy(shared: &Shared, uuid: &[u8; 16], xid: &str, display: &str) {
    let old = super::xuid::legacy(uuid);
    if old == xid {
        return;
    }
    // players/<id>.dat
    let (from, to) = (shared.players_dir.join(format!("{old}.dat")), shared.players_dir.join(format!("{xid}.dat")));
    if from.exists() && !to.exists() {
        match std::fs::rename(&from, &to) {
            Ok(()) => eprintln!("java: {display} の保存を {old} から {xid} へ移した"),
            Err(e) => eprintln!("java: {display} の保存を {old} から {xid} へ移せない: {e}"),
        }
    }
    // スクリプトの記録（xuid → player.id の対応）
    if crate::script::rename_player_key(&old, xid) {
        eprintln!("java: {display} のスクリプトの記録（player.id）を {old} から {xid} へ移した");
    }
    // 権限
    let cfg = &shared.config;
    let p = cfg.permission_of(&old);
    if p != cfg.permission_of("") && cfg.permission_of(xid) == cfg.permission_of("") {
        if cfg.set_permission(xid, p).is_ok() {
            let _ = cfg.set_permission(&old, cfg.permission_of(""));
            eprintln!("java: {display} の権限を {old} から {xid} へ移した");
        }
    }
}

/// 入れる（Session を作り、Java の login と最初の状態を送る）
pub(crate) fn join(js: &mut JavaServer, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, j: Box<Joined>, rid: u64) {
    let data = js.data;
    let conn = CONN_BASE + j.id;
    let display = format!("{}{}", super::prefix(), j.name);
    if !j.props.is_empty() {
        profile_props().lock().unwrap().insert(j.uuid, j.props.clone());
    }
    let xid = xuid_for(shared, &j);
    migrate_legacy(shared, &j.uuid, &xid, &display);
    super::proxy::set_xuid(j.id, &xid);
    let reject = |why: &str| {
        let mut w = pk!(data, "CLIENTBOUND_DISCONNECT");
        w.text(why);
        let _ = j.tx.send(WCmd::Pkt(w.finish()));
        let _ = j.tx.send(WCmd::Close);
        eprintln!("java: {display} を断った: {why}");
    };
    if sessions.values().any(|s| s.state != State::Closed && (s.identity.display_name.eq_ignore_ascii_case(&display) || s.identity.xuid == xid)) {
        reject(&format!("同じ名前（{display}）の人がもう入っています"));
        return;
    }
    if shared.config.allow_list && shared.config.allowed(&display, &xid).is_none() {
        reject("allowlist に入っていません");
        return;
    }
    // 満員でも allowlist の ignoresPlayerLimit の人は入れる（統合版の session.rs と同じ）
    if shared.online.load(std::sync::atomic::Ordering::SeqCst) >= shared.ws.max_players.load(std::sync::atomic::Ordering::Relaxed)
        && !shared.config.allowed(&display, &xid).is_some_and(|e| e.ignores_player_limit)
    {
        reject("満員です");
        return;
    }
    let mut s = Session::new(rid, crate::game::respawn::first_join(shared));
    s.identity = crate::game::login::Identity { display_name: display.clone(), xuid: xid.clone(), uuid: codec::uuid_dashed(&j.uuid), public_key: String::new(), authenticated: j.online };
    s.uuid = j.uuid;
    s.permission = shared.config.permission_of(&xid);
    s.game_mode = shared.config.gamemode;
    s.load_data(shared);
    s.skin = java_skin();
    s.client.language_code = j.locale.clone();
    s.skin_parts = j.skin_parts & 0x7f;
    // 統合版の人へ送る PlayerList/AddPlayer の BuildPlatform。0 は統合版の列挙に無く、受け取った統合版のクライアントが「invalid enum value」で切れる（12/7 実機）。Win10（7）として見せる
    s.client.device_os = 1; // 7（Win10）は「enum value is deprecated」で同じく切れた（12/7 実機）。実機の統合版が送ってくる 1 を使う
    s.client.game_version = format!("java {}", data.version);
    // スクリプトの clientSystemInfo.maxRenderDistance（統合版はログインの MaxViewDistance）
    s.client.raw["MaxViewDistance"] = serde_json::json!(j.view);
    s.chunk_radius = j.view.min(16);
    s.state = State::InGame;
    s.counted = true;
    shared.online.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    s.events.push(Event::Joined);
    eprintln!("java: 入った {display} id={xid} {} conn={conn} from={} 位置 {:?}", if j.online { "オンライン" } else { "オフライン" }, j.addr, s.position);
    let mut jp = JP {
        tx: j.tx.clone(),
        forwarded: j.forwarded,
        conn,
        name: j.name.clone(),
        uuid: j.uuid,
        rid: s.runtime_id,
        roster: 0,
        view: j.view.clamp(2, 16),
        dim: s.dim,
        loaded: Default::default(),
        mirrored: None,
        frames: Default::default(),
        own: Default::default(),
        center: (i32::MIN, i32::MIN),
        want: VecDeque::new(),
        reload: HashSet::new(),
        known_pos: s.position,
        tp_again: false,
        tp_wait: None,
        next_tp: 1,
        ents: Default::default(),
        ev: Default::default(),
        listed: Default::default(),
        inv_sent: vec![None; 46],
        inv_raw: vec![u64::MAX; 46],
        cursor: None,
        cursor_sent: None,
        state_id: 1,
        health_sent: (-1.0, -1, -1.0),
        xp_sent: (-1, -1.0),
        mode_sent: -1,
        misc_sent: None,
        held_sent: 255,
        dead_sent: false,
        respawned: false,
        death_msg: None,
        dead_wait: 0,
        keepalive: (std::time::Instant::now(), None),
        acks: vec![],
        win: None,
        llama_body: None,
        wdata: vec![],
        disp: { let mut d = super::display::Display::default(); d.effects_reset(); d },
        forms: Default::default(),
        station: Default::default(),
        passengers: Default::default(),
        drag: (-1, vec![]),
        craft_key: 0,
        craft_sent: None,
        on_ground: true,
        loaded_sent: false,
        first_move_tick: 0,
        time_sent: 0,
        started: false,
        perm_sent: None,
        cmd_hash: 0,
        inp: Default::default(),
    };
    // login（play）
    let mut w = pk!(data, "CLIENTBOUND_LOGIN");
    w.i32(super::ents::eid(s.runtime_id)).bool(false).varint(3);
    for d in 0..3 {
        w.string(dim_name(d));
    }
    w.varint(shared.config.max_players as i32).varint(jp.view).varint(jp.view).bool(false).bool(true).bool(false);
    spawn_info(&mut w, data, &s);
    w.bool(j.online).bool(false);
    jp.send(w);
    jp.mode_sent = s.game_mode;
    // 難しさ・出現地点・能力・コマンド
    let mut w = pk!(data, "CLIENTBOUND_CHANGE_DIFFICULTY");
    w.u8(shared.body.difficulty() as u8).bool(false);
    jp.send(w);
    send_spawn_pos(&jp, data, shared, &s);
    send_abilities(&jp, data, &s);
    send_commands(&mut jp, data, &s, shared);
    jp.send(super::station::recipes_packet(data, shared));
    jp.send(super::recipe_book::add_packet(super::data::get(), shared));
    // 自分を一覧へ
    send_player_info(&jp, data, &s);
    jp.listed.insert(s.uuid);
    teleport(&mut jp, data, &s);
    js.players.insert(conn, jp);
    sessions.insert(conn, s);
}

/// 統合版の人に見せる Java の人の肌（無地は透明になるので、色を塗る。Java の肌は後の段階）
fn java_skin() -> crate::proto::packets::Skin {
    let mut sk = crate::proto::packets::Skin::classic(false, vec![]);
    sk.skin_id = "karo-java".into();
    sk.full_id = "karo-java".into();
    let mut d = vec![0u8; 64 * 64 * 4];
    for y in 0..64usize {
        for x in 0..64usize {
            // 頭（上 16 行の左半分）は肌色・体と腕は青・脚は紺
            let c: [u8; 4] = if y < 16 && x < 32 {
                [0xc6, 0x96, 0x6c, 0xff]
            } else if y < 16 {
                [0, 0, 0, 0]
            } else if y < 32 {
                [0x2b, 0x9a, 0xc8, 0xff]
            } else if y >= 48 && (16..48).contains(&x) {
                [0x2b, 0x9a, 0xc8, 0xff]
            } else {
                [0x3a, 0x3f, 0x8f, 0xff]
            };
            d[(y * 64 + x) * 4..(y * 64 + x) * 4 + 4].copy_from_slice(&c);
        }
    }
    sk.data = d;
    sk
}

fn send_spawn_pos(jp: &JP, data: &JavaData, shared: &Shared, s: &Session) {
    // /setworldspawn があればそれ（統合版の SetSpawnPosition と同じ。コンパスが向く所）
    let sp = crate::game::world_state::spawn_point(shared.spawn, &shared.ws, None);
    let mut w = pk!(data, "CLIENTBOUND_SET_DEFAULT_SPAWN_POSITION");
    w.string(dim_name(0)).position([sp[0].floor() as i32, (sp[1] - EYE).floor() as i32, sp[2].floor() as i32]).f32(0.0).f32(0.0);
    let _ = s;
    jp.send(w);
}

/// すぐ生き返る（GAME_EVENT 11）・難しさ・世界の出現地点・OP の段（自分への ENTITY_EVENT 24〜28）を、変わったら送る。
/// 統合版は GameRulesChanged・SetDifficulty・SetSpawnPosition・権限の送り直しで届く（入ったときだけでなく /gamerule・/difficulty・/setworldspawn・/op のあとも）
fn send_misc(jp: &mut JP, data: &JavaData, shared: &Shared, s: &Session) {
    let imm = shared.body.gamerules.bool("doimmediaterespawn");
    let diff = shared.body.difficulty() as u8;
    let ws = *shared.ws.world_spawn.lock().unwrap();
    // Java の OP の段: 4 ならゲームモードの切り替え（F3+F4）など。統合版のオペレーターに当てる
    let op = if s.permission == crate::config::Permission::Operator { 4 } else { 0 };
    let now = (imm, diff, ws, op);
    let old = jp.misc_sent;
    if old == Some(now) {
        return;
    }
    jp.misc_sent = Some(now);
    if old.map(|o| o.0) != Some(imm) {
        let mut w = pk!(data, "CLIENTBOUND_GAME_EVENT");
        w.u8(11).f32(if imm { 1.0 } else { 0.0 });
        jp.send(w);
    }
    // 難しさと出現地点は入ったときに送っている（join）。変わったときだけ
    if old.is_some_and(|o| o.1 != diff) {
        let mut w = pk!(data, "CLIENTBOUND_CHANGE_DIFFICULTY");
        w.u8(diff).bool(false);
        jp.send(w);
    }
    if old.is_some_and(|o| o.2 != ws) {
        send_spawn_pos(jp, data, shared, s);
    }
    if old.map(|o| o.3) != Some(op) {
        let mut w = pk!(data, "CLIENTBOUND_ENTITY_EVENT");
        w.i32(super::ents::eid(jp.rid)).u8(24 + op);
        jp.send(w);
    }
}

fn send_abilities(jp: &JP, data: &JavaData, s: &Session) {
    // 0x01 無敵・0x02 飛んでいる・0x04 飛べる・0x08 すぐ壊せる
    let f: u8 = match s.game_mode {
        1 => 0x01 | 0x04 | 0x08 | if s.body.flying { 0x02 } else { 0 },
        6 => 0x01 | 0x02 | 0x04,
        _ => 0,
    };
    let mut w = pk!(data, "CLIENTBOUND_PLAYER_ABILITIES");
    w.u8(f).f32(0.05).f32(0.1);
    jp.send(w);
}

/// コマンドの木（実装済みのコマンドの名前と別名。引数は 1 つの文字列で受けて、本体のコマンドの処理へ渡す）
fn send_commands(jp: &mut JP, data: &JavaData, s: &Session, shared: &Shared) {
    // 統合版と同じ中身（実装済み・権限・チート・スクリプトの独自コマンド）を brigadier の木にして送る（cmds.rs）
    jp.perm_sent = Some(s.permission as u8);
    let (p, h) = super::cmds::packet(data, s.permission, shared.config.allow_cheats);
    jp.cmd_hash = h;
    jp.send(W(p));
}

/// Java の人のプロフィールの性質（hasJoined の textures の value・signature）。uuid ごと。player_info_update の add_player にそのまま入れる
pub(super) fn profile_props() -> &'static std::sync::Mutex<HashMap<[u8; 16], Vec<(String, String, Option<String>)>>> {
    static P: std::sync::OnceLock<std::sync::Mutex<HashMap<[u8; 16], Vec<(String, String, Option<String>)>>>> = std::sync::OnceLock::new();
    P.get_or_init(Default::default)
}

/// 肌（textures）が変わった人を、この Java の人の画面から一度消す（次の sync で一覧・体を出し直す。src/java/skins.rs）
pub(super) fn relist(jp: &mut JP, data: &JavaData, uuid: [u8; 16], rid: u64) {
    if jp.ents.remove(&rid).is_some() {
        let mut w = pk!(data, "CLIENTBOUND_REMOVE_ENTITIES");
        w.varint(1).varint(super::ents::eid(rid));
        jp.send(w);
    }
    if jp.listed.remove(&uuid) {
        let mut w = pk!(data, "CLIENTBOUND_PLAYER_INFO_REMOVE");
        w.varint(1).uuid(&uuid);
        jp.send(w);
    }
    // 一覧を比べ直させる（遠くにいる人も一覧へ出し直す）
    jp.roster = 0;
}

pub(crate) fn send_player_info(jp: &JP, data: &JavaData, o: &Session) {
    // ADD_PLAYER 0x01・UPDATE_GAME_MODE 0x04・UPDATE_LISTED 0x08・UPDATE_LATENCY 0x10（jar の Action の順）
    let mut w = pk!(data, "CLIENTBOUND_PLAYER_INFO_UPDATE");
    w.u8(0x01 | 0x04 | 0x08 | 0x10).varint(1);
    w.uuid(&o.uuid);
    let name: String = o.identity.display_name.chars().take(16).collect();
    w.string(&name);
    {
        let props = profile_props().lock().unwrap();
        let list = props.get(&o.uuid).map(|v| v.as_slice()).unwrap_or(&[]);
        w.varint(list.len() as i32);
        for (k, v, sig) in list {
            w.string(k).string(v);
            match sig {
                Some(sg) => {
                    w.bool(true).string(sg);
                }
                None => {
                    w.bool(false);
                }
            }
        }
    }
    w.varint(java_mode(o.game_mode) as i32).bool(true).varint(o.ping_ms.unwrap_or(0.0) as i32);
    jp.send(w);
}

/// 一覧に出している人のピング・ゲームモード（PLAYER_INFO_UPDATE の UPDATE_GAME_MODE 0x04・UPDATE_LATENCY 0x10）
pub(crate) fn refresh_list(jp: &mut JP, data: &JavaData, sessions: &std::collections::HashMap<crate::nethernet::server::ConnId, Session>) {
    let list: Vec<&Session> = sessions.values().filter(|o| jp.listed.contains(&o.uuid)).collect();
    if list.is_empty() {
        return;
    }
    let mut w = pk!(data, "CLIENTBOUND_PLAYER_INFO_UPDATE");
    w.u8(0x04 | 0x10).varint(list.len() as i32);
    for o in list {
        w.uuid(&o.uuid).varint(java_mode(o.game_mode) as i32).varint(o.ping_ms.unwrap_or(0.0) as i32);
    }
    jp.send(w);
}

fn teleport(jp: &mut JP, data: &JavaData, s: &Session) {
    let id = jp.next_tp;
    jp.next_tp += 1;
    jp.tp_wait = Some(id);
    jp.tp_again = false;
    jp.known_pos = s.position;
    let p = s.position;
    let mut w = pk!(data, "CLIENTBOUND_PLAYER_POSITION");
    w.varint(id).f64(p[0] as f64).f64((p[1] - EYE) as f64).f64(p[2] as f64).f64(0.0).f64(0.0).f64(0.0).f32(s.yaw).f32(s.pitch).i32(0);
    jp.send(w);
}

// ---------------- 入力 ----------------

fn sb(data: &JavaData, name: &str) -> i32 {
    data.pid("play", "serverbound", name)
}

pub(crate) fn handle(jp: &mut JP, s: &mut Session, shared: &Shared, data: &JavaData, p: &[u8]) -> io::Result<()> {
    let mut r = R::new(p);
    let id = r.varint()?;
    macro_rules! is {
        ($n:literal) => {{
            static P: std::sync::OnceLock<i32> = std::sync::OnceLock::new();
            id == *P.get_or_init(|| sb(data, $n))
        }};
    }
    if is!("SERVERBOUND_KEEP_ALIVE") {
        let v = r.i64()?;
        if jp.keepalive.1 == Some(v) {
            jp.keepalive.1 = None;
            s.ping_ms = Some(jp.keepalive.0.elapsed().as_secs_f32() * 1000.0);
        }
    } else if is!("SERVERBOUND_ACCEPT_TELEPORTATION") {
        let t = r.varint()?;
        if jp.tp_wait == Some(t) {
            jp.tp_wait = None;
        }
    } else if is!("SERVERBOUND_MOVE_PLAYER_POS") || is!("SERVERBOUND_MOVE_PLAYER_POS_ROT") || is!("SERVERBOUND_MOVE_PLAYER_ROT") || is!("SERVERBOUND_MOVE_PLAYER_STATUS_ONLY") {
        let has_pos = is!("SERVERBOUND_MOVE_PLAYER_POS") || is!("SERVERBOUND_MOVE_PLAYER_POS_ROT");
        let has_rot = is!("SERVERBOUND_MOVE_PLAYER_ROT") || is!("SERVERBOUND_MOVE_PLAYER_POS_ROT");
        let pos = if has_pos { Some([r.f64()? as f32, r.f64()? as f32, r.f64()? as f32]) } else { None };
        let rot = if has_rot { Some((r.f32()?, r.f32()?)) } else { None };
        let flags = r.u8().unwrap_or(0);
        let was_ground = jp.on_ground;
        jp.on_ground = flags & 1 != 0;
        if jp.tp_wait.is_some() || s.dead || s.dim_changing.is_some() {
            return Ok(());
        }
        // サーバーが動かした（/tp など）のをまだ送っていない間に来た動きは古い位置なので受け取らない
        // （受け取るとテレポートが消え、高い所から落ちたことになる）。sync がテレポートを送り、ACCEPT のあとから受け取る
        if s.body.riding.is_none() && (jp.tp_again || (0..3).any(|i| (s.position[i] - jp.known_pos[i]).abs() > 0.01)) {
            return Ok(());
        }
        let before = s.position;
        let mut moved = false;
        // 乗っている間の位置は乗り物が決める（Java は MOVE_VEHICLE で送る。ride.rs）
        if let Some(p) = pos.filter(|_| s.body.riding.is_none()) {
            if p.iter().all(|v| v.is_finite()) {
                let eye = [p[0], p[1] + EYE, p[2]];
                // 入りたては縦を見ない（loading_grace）: PLAYER_LOADED の前（最初の動きから 30 秒まで）と、最初の動きから 5 秒
                // （PLAYER_LOADED を地形より先に送るクライアント（mineflayer など）が、足元の地形が届く前に落ちる分）
                if jp.first_move_tick == 0 {
                    jp.first_move_tick = s.tick.max(1);
                }
                if (!jp.loaded_sent && s.tick < jp.first_move_tick + 600) || s.tick < jp.first_move_tick + 100 {
                    crate::game::anticheat::movement::loading_grace(s);
                }
                // チート対策: 統合版と同じ動きの検査（anticheat::movement。戻したらサーバーの位置 → sync がテレポートで送る）
                let asked = crate::game::anticheat::movement::asked_at(s);
                let acc = crate::game::anticheat::movement::on_input(s, shared, eye, s.input_flags, s.tick);
                // 断って戻した先が、いまのサーバーの位置と同じこともある（まっすぐ壁へ歩いた）。sync は位置の差で送るので、
                // 差が無いと戻したことが伝わらず、本人の画面だけ壁の先へ進んでいた（12/25）
                let now = crate::game::anticheat::movement::asked_at(s);
                jp.tp_again |= acc != eye && now.is_some() && now != asked;
                moved |= acc != s.position;
                s.position = acc;
                s.client_pos = eye;
                if acc == eye {
                    jp.known_pos = eye;
                }
            }
        }
        if let Some((yaw, pitch)) = rot {
            moved |= yaw != s.yaw || pitch != s.pitch;
            s.yaw = yaw;
            s.pitch = pitch.clamp(-90.0, 90.0);
            s.head_yaw = yaw;
            crate::game::anticheat::combat::note_look(s);
        }
        if s.body.riding.is_none() {
            s.update_fall(shared);
        }
        // 地面・跳ぶ・横にぶつかった・泳ぐ・盾 → 統合版の入力の印と同じ処理（input.rs）
        super::input::on_move(&mut jp.inp, s, shared, was_ground, flags & 1 != 0, flags & 2 != 0, before, pos.is_some());
        // inputpermission で動きを止めている: 戻す
        if let Some(back) = super::input::held_still(s, before) {
            s.position = back;
            s.client_pos = back;
            jp.known_pos = [f32::MAX; 3];
            moved = false;
        }
        if moved {
            s.push_moved();
        }
        crate::game::anticheat::movement::after_input(s);
    } else if is!("SERVERBOUND_PLAYER_INPUT") {
        // forward 1・backward 2・left 4・right 8・jump 16・shift 32・sprint 64（乗り物の操作・降りる: ride.rs）
        let f = r.u8()?;
        jp.inp.jump_key = f & 0x10 != 0;
        super::ride::input(s, f);
        super::input::keys(&mut jp.inp, s, f);
    } else if is!("SERVERBOUND_MOVE_VEHICLE") {
        super::ride::move_vehicle(s, &mut r)?;
    } else if is!("SERVERBOUND_PLAYER_COMMAND") {
        let _eid = r.varint()?;
        let a = r.varint()?;
        match a {
            1 => s.body.sprinting = s.body.food > 6,
            2 => s.body.sprinting = false,
            0 => s.body.sleeping = None,
            // 乗っている間の持ち物キー（OPEN_INVENTORY）: 馬・ロバ・ラバ・ラマ・チェスト付きボートの持ち物を開く（ride.rs）
            5 if s.body.riding.is_some() && !s.dead => s.events.push(Event::MountInv(false)),
            // エリトラで飛び始めた（input.rs）
            6 => super::input::fall_flying(&mut jp.inp, s, shared),
            _ => {}
        }
    } else if is!("SERVERBOUND_CONTAINER_BUTTON_CLICK") {
        // 石切台・機織り機の選択・エンチャントテーブルの 3 つ（station.rs）
        let win = r.varint()?;
        let button = r.varint()?;
        if let Some(kind) = jp.win.as_ref().filter(|w| w.id as i32 == win).map(|w| w.kind) {
            if kind == super::lectern::KIND {
                super::lectern::button(s, shared, button);
            } else if kind == crate::game::inventory::station::ENCHANTMENT {
                super::station::enchant(s, shared, button);
                jp.station.reset();
            } else if button >= 0 {
                jp.station.pick = Some(button as usize);
            }
            station_after(jp, s, shared, data);
        }
    } else if is!("SERVERBOUND_EDIT_BOOK") {
        // 本と羽ペン: ページ（最大 100）と、署名なら題（game/books.rs）
        let slot = r.varint()?;
        let n = r.varint()?.clamp(0, 100);
        let mut pages = Vec::with_capacity(n as usize);
        for _ in 0..n {
            pages.push(r.string()?);
        }
        let title = if r.bool()? { Some(r.string()?) } else { None };
        if (0..9).contains(&slot) {
            // スクリプトが karo の bookEdit を見ているときは players.rs で（src/script/kevents_text.rs）
            if crate::script::kevents_text::wants_book() {
                s.events.push(Event::BookEdit(Box::new(crate::script::kevents_text::BookReq::Java(slot as usize, pages, title))));
            } else {
                crate::game::books::java_edit(s, shared, slot as usize, pages, title);
            }
        }
    } else if is!("SERVERBOUND_RENAME_ITEM") {
        let name: String = r.string()?.chars().take(50).collect();
        jp.station.rename = Some(name);
        station_after(jp, s, shared, data);
    } else if is!("SERVERBOUND_SELECT_TRADE") {
        let idx = r.varint()?;
        if jp.win.as_ref().is_some_and(|w| w.kind == super::station::TRADE) {
            super::station::select_trade(&mut jp.station, s, shared, idx);
            send_window_content(jp, s, shared, data);
            station_after(jp, s, shared, data);
        }
    } else if is!("SERVERBOUND_SET_BEACON") {
        let p = if r.bool()? { Some(r.varint()?) } else { None };
        let q = if r.bool()? { Some(r.varint()?) } else { None };
        super::station::beacon(s, shared, p, q);
        station_after(jp, s, shared, data);
    } else if is!("SERVERBOUND_CUSTOM_CLICK_ACTION") {
        // ダイアログ（統合版のフォーム）の返事
        if let Some(o) = super::gui::custom_click(data, &jp.uuid, &r.b[r.off..]) {
            gui_out(jp, o);
        } else if let Some((form, data, cancel)) = super::form::click(&mut jp.forms, &mut r)? {
            crate::script::on_form_response(s.runtime_id, form, data, cancel);
        }
    } else if is!("SERVERBOUND_CHAT") {
        let msg = r.string()?;
        let msg: String = msg.chars().take(256).collect();
        if !msg.trim().is_empty() {
            s.events.push(Event::Chat(msg));
        }
    } else if is!("SERVERBOUND_COMMAND_SUGGESTION") {
        if let Some(w) = super::cmds::suggest(data, jp.cmd_hash, &mut r)? {
            jp.send(w);
        }
    } else if is!("SERVERBOUND_CHAT_COMMAND") || is!("SERVERBOUND_CHAT_COMMAND_SIGNED") {
        let line = r.string()?;
        let origin = crate::proto::packets_cmd::CommandOrigin { origin: "player".into(), uuid_raw: [0; 16], request_id: String::new(), player_unique_id: s.runtime_id as i64 };
        // Java の書き方（distance=..5・effect give など）は統合版の書き方に（java_cmd.rs）
        s.events.push(Event::Command(format!("/{}", super::java_cmd::rewrite(&line)), origin));
    } else if is!("SERVERBOUND_CLIENT_INFORMATION") {
        s.client.language_code = r.string()?;
        let v = r.u8()? as i8 as i32;
        jp.view = v.clamp(2, 16);
        jp.center = (i32::MIN, i32::MIN);
        // 続き: チャットの表示（varint）・色（bool）・スキンのパーツ（u8）。設定を変えたら送り直す（自分は ents::sync_self、ほかの人は ents の見た目の控えが変わりを見る）
        let _chat = r.varint();
        let _colors = r.bool();
        if let Ok(p) = r.u8() {
            s.skin_parts = p & 0x7f;
        }
    } else if is!("SERVERBOUND_SET_CARRIED_ITEM") {
        let slot = r.i16()?;
        if (0..9).contains(&slot) {
            jp.held_sent = slot as u8;
            // 使いながら持ち替えた: 本物の Java のサーバーと同じく、そこで使うのをやめる（弓は撃たない）
            if slot as u8 != s.inv.held_slot {
                crate::game::survival::stop_using(s, shared);
            }
            // 統合版の MobEquipment と同じ（スクリプトの playerHotbarSelectedSlotChange も）
            s.select_hand(slot as u8, shared);
            super::input::switched(&mut jp.inp, s, shared);
        }
    } else if is!("SERVERBOUND_PLAYER_ACTION") {
        let a = r.varint()?;
        let pos = r.position()?;
        let face = r.u8()?;
        let seq = r.varint()?;
        jp.acks.push(seq);
        jp.own.action(a, pos);
        player_action(jp, s, shared, a, pos, face);
    } else if is!("SERVERBOUND_USE_ITEM_ON") {
        let hand = r.varint()?;
        let pos = r.position()?;
        let face = r.varint()? as u8;
        let click = [r.f32()?, r.f32()?, r.f32()?];
        let _inside = r.bool()?;
        let _border = r.bool()?;
        let seq = r.varint()?;
        jp.acks.push(seq);
        jp.own.place(pos, face);
        if hand != 0 || s.dead {
            return Ok(());
        }
        // 統合版の UseItem（ブロックをクリック）と同じ道: 不正の検査（届く距離・空気・裏の面・壁越し）・白紙の地図・花火
        let held = s.inv.held().map(|h| crate::proto::packets::HeldItem { network_id: h.id, meta: h.meta, block_rid: h.block_rid }).unwrap_or(crate::proto::packets::HeldItem { network_id: 0, meta: 0, block_rid: 0 });
        let u = crate::proto::packets::UseItem { action: 0, pos, face, hotbar: s.inv.held_slot as i32, held, block_rid: 0, player_pos: s.position, click, trigger: 1, predicted: true };
        s.use_item(u, crate::game::session::UseVia::Packet, shared);
        // ブラシ: このあと放すまで何も来ないので、サーバーがくり返す（input.rs）
        super::input::brush_start(&mut jp.inp, s, shared);
    } else if is!("SERVERBOUND_USE_ITEM") {
        let hand = r.varint()?;
        let seq = r.varint()?;
        jp.acks.push(seq);
        // karo.afterEvents.playerInput: 使う（統合版の PerformItemInteraction に当てる）
        super::input::pulse(s, crate::proto::packets::input::PERFORM_ITEM_INTERACTION);
        // 水・溶岩を狙ったバケツ・瓶・ボート・スイレン（Java は位置なしで来る。fluid_use.rs）
        if !s.dead && hand == 0 && super::fluid_use::use_on_fluid(s, shared) {
            return Ok(());
        }
        if s.dead {
            return Ok(());
        }
        // 防具・エリトラ: 本物のクライアントは返事を待たずに着せ替えて見せる。アドオンや呪いで着られなかったときに戻るよう、
        // 着る枠と手の枠を必ず送り直す（着られたときは、同じ物がもう 1 回届くだけ）
        let from = if hand == 0 { s.inv.held() } else { s.inv.get(Inv::Offhand, 0) };
        let wear = from.and_then(|h| crate::game::survival::armour_slot(shared, h.id));
        let at = if hand == 0 { 36 + s.inv.held_slot as usize } else { 45 };
        super::input::use_item(&mut jp.inp, s, shared, hand);
        if hand == 0 {
            // 統合版と同じ道（スクリプトの itemUse の before/after を通す。ガチャチケット・防具・盾など）
            let b = super::input::before_use(s, shared);
            s.click_air_or_defer(shared);
            super::input::after_use(s, shared, b);
        }
        if let Some(w) = wear {
            for j in [5 + w, at] {
                jp.inv_raw[j] = u64::MAX;
                jp.inv_sent[j] = Some((-1, 0, 0));
            }
        }
    } else if is!("SERVERBOUND_ATTACK") {
        let eid = r.varint()?;
        super::input::mark(&mut jp.inp, s, "Attack");
        // 額縁（frames.rs）でなければ
        if !super::frames::attack(&jp.frames, s, eid) && !s.dead {
            let target = super::dragon_parts::owner(&jp.ents, data, super::ents::rid_of(&jp.ents, eid));
            s.note_smash(shared);
            s.events.push(Event::Attack(target, None));
        }
    } else if is!("SERVERBOUND_INTERACT") {
        let eid = r.varint()?;
        let hand = r.varint()?;
        if !super::frames::interact(&jp.frames, s, eid, hand) && hand == 0 && !s.dead {
            let target = super::dragon_parts::owner(&jp.ents, data, super::ents::rid_of(&jp.ents, eid));
            // 触った所（相手の足もとから）。防具立てから取る物を、狙った高さで決める（前は読まずに、いつも上から順に取れていた）
            let at = r.lp_vec3()?;
            s.events.push(Event::Interact(target, Some(at)));
        }
    } else if is!("SERVERBOUND_PUNCH") {
        // 左クリックで腕を振った（殴る・掘る・空振り。input.rs）
        super::input::punch(&mut jp.inp, s, shared);
    } else if is!("SERVERBOUND_CLIENT_COMMAND") {
        if r.varint()? == 0 && s.dead {
            respawn(s, shared);
            jp.respawned = true;
        }
    } else if is!("SERVERBOUND_CONTAINER_CLICK") {
        let win = r.varint()?;
        let _state = r.varint()?;
        let slot = r.i16()?;
        let button = r.u8()? as i8;
        let mode = r.varint()?;
        if let Some(o) = super::gui::click(data, &jp.uuid, win, slot, mode, button) {
            gui_out(jp, o);
        } else {
            let before = jp.cursor.clone();
            // karo の containerItemMove（担当 B。src/script/kevents_cont.rs）: 止めたらクリックの前へ戻して送り直す
            let ksnap = crate::script::kevents_cont::java_snap(s, &jp.cursor);
            // karo.beforeEvents/afterEvents.furnaceTake（担当 E）: かまどの出来上がり（窓の 2）を押したら、押す前を写しておき、減ったら聞く
            let smelt = jp.win.as_ref().is_some_and(|w| w.id as i32 == win && is_smelter_kind(w.kind)) && slot == 2 && mode != 4 && crate::script::kevents_work::wants_furnace();
            let snap = smelt.then(|| (s.inv.main.clone(), s.inv.armor.clone(), s.inv.offhand.clone(), s.inv.opened.clone(), s.events.len()));
            click(jp, s, shared, data, win, slot, button, mode);
            if ksnap.is_some_and(|k| crate::script::kevents_cont::java_check(s, shared, &mut jp.cursor, k)) {
                jp.inv_raw.fill(u64::MAX);
                jp.inv_sent.fill(Some((-1, 0, 0)));
                jp.cursor_sent = Some((-1, 0, 0));
                send_window_content(jp, s, shared, data);
            } else if let Some((main, armor, offhand, opened, n)) = snap {
                let had = opened.as_ref().and_then(|o| o.get(2).cloned().flatten()).filter(|x| !x.is_empty());
                let now = s.inv.opened.as_ref().and_then(|o| o.get(2).cloned().flatten()).map(|x| x.count).unwrap_or(0);
                if let Some(mut taken) = had.filter(|h| h.count > now) {
                    taken.count -= now;
                    if crate::script::kevents_work::furnace_take_java(s, shared, &taken) {
                        (s.inv.main, s.inv.armor, s.inv.offhand, s.inv.opened) = (main, armor, offhand, opened);
                        s.events.truncate(n);
                        jp.cursor = before.clone();
                        kev_resync(jp);
                    }
                }
            }
            // スクリプトの playerInventoryItemChange 系（統合版の run_requests と同じく、掴んだ・置いた）
            if jp.cursor != before {
                let mut moves = vec![];
                if let Some(b) = before {
                    moves.push((false, b));
                }
                if let Some(c) = jp.cursor.clone() {
                    moves.push((true, c));
                }
                crate::script::events::cursor(s, shared, &moves);
            }
        }
    } else if is!("SERVERBOUND_CONTAINER_SLOT_STATE_CHANGED") {
        // クラフターの場所を止める・戻す（場所・窓・使えるか）→ 統合版の PlayerToggleCrafterSlotRequest と同じ処理
        let slot = r.varint()?;
        let win = r.varint()?;
        let enabled = r.bool()?;
        if let (Some(c), true, 0..=8) = (s.container.filter(|c| c.ty == CRAFTER), jp.win.as_ref().is_some_and(|w| w.id as i32 == win && w.kind == CRAFTER), slot) {
            s.events.push(Event::Block(BlockEv::CrafterToggle(c.pos, slot as u8, !enabled)));
        }
    } else if is!("SERVERBOUND_CONTAINER_CLOSE") {
        let win = r.varint()?;
        if let Some(o) = super::gui::close(&jp.uuid, win) {
            gui_out(jp, o);
        } else {
            close_window(jp, s, shared, win);
        }
    } else if is!("SERVERBOUND_SET_CREATIVE_MODE_SLOT") {
        let slot = r.i16()?;
        let st = read_slot(&mut r, data, shared);
        if s.game_mode != 1 {
            // 統合版の run_requests と同じく、クリエイティブでない人のクリエイティブの取り出しを記録する
            crate::game::anticheat::items::report_creative(s, "Java: クリエイティブの物を置く");
        }
        if s.game_mode == 1 {
            if slot < 0 {
                if let Some(st) = st.filter(|st| !crate::script::kevents_work::drop_before(s, shared, st, None)) {
                    s.events.push(Event::Drop(vec![st]));
                }
            } else if let Some((inv, i)) = inv_slot(slot as usize) {
                s.inv.set(inv, i, st);
                if inv != Inv::Main || i == s.inv.held_slot as usize || inv == Inv::Armor || inv == Inv::Offhand {
                    s.events.push(Event::Equipment);
                }
            }
        }
    } else if is!("SERVERBOUND_PICK_ITEM_FROM_BLOCK") || is!("SERVERBOUND_PICK_ITEM_FROM_ENTITY") {
        // 選ぶ（真ん中クリック。pick.rs）
        super::pick::handle(&jp.frames, &jp.ents, s, is!("SERVERBOUND_PICK_ITEM_FROM_ENTITY"), &mut r)?;
    } else if is!("SERVERBOUND_PLAYER_LOADED") {
        jp.loaded_sent = true;
    } else if is!("SERVERBOUND_BUNDLE_ITEM_SELECTED") {
        // バンドルの中で選んだ物（次の右クリックで出す。bundle_click.rs）
        let _slot = r.varint()?;
        let idx = r.varint()?;
        super::bundle_click::select(&jp.uuid, idx);
    } else if is!("SERVERBOUND_PLACE_RECIPE") {
        // レシピ本で選んだ（recipe_book.rs）: 材料を並びへ移す・足りなければ薄く見せる
        let win = r.varint()?;
        let id = r.varint()?;
        let all = r.bool()?;
        let gw = grid_w(jp);
        if let Some(w) = super::recipe_book::place(s, shared, super::data::get(), gw, win, id, all) {
            jp.send(w);
        }
    } else if is!("SERVERBOUND_SET_COMMAND_BLOCK") {
        // コマンドブロックの設定の画面の「完了」（cmdblock.rs）
        let pos = r.position()?;
        let command: String = r.string()?.chars().take(32767).collect();
        let mode = r.varint()?;
        let flags = r.u8()?;
        super::cmdblock::set(s, shared, pos, command, mode, flags);
    } else if is!("SERVERBOUND_SET_STRUCTURE_BLOCK") {
        // ストラクチャーブロックの画面（structblock.rs）。26.3: 位置・更新 varint・種類 varint・名前・ずらし byte×3・大きさ byte×3・
        // 鏡 varint・回す varint・メタデータ・完全さ float・種 varlong・印 byte（1 実体を無視・2 空気を見せる・4 枠を見せる・8 厳密）
        let pos = r.position()?;
        let update = r.varint()?;
        let mode = r.varint()?;
        let name = r.string()?;
        let mut offset = [0i32; 3];
        for o in offset.iter_mut() {
            *o = (r.u8()? as i8 as i32).clamp(-48, 48);
        }
        let mut size = [0i32; 3];
        for z in size.iter_mut() {
            *z = (r.u8()? as i8 as i32).clamp(0, 48);
        }
        let mirror = r.varint()?;
        let rotation = r.varint()?;
        let data = r.string()?;
        let integrity = r.f32()?.clamp(0.0, 1.0);
        let seed = r.varlong()?;
        let flags = r.u8()?;
        super::structblock::set(s, shared, super::structblock::Set { pos, update, mode, name, offset, size, mirror, rotation, data, integrity, seed, flags });
    } else if is!("SERVERBOUND_PLAYER_ABILITIES") {
        // クリエイティブで飛ぶ・やめる（0x02）→ 統合版の START/STOP_FLYING と同じ body.flying（疲れ・スクリプトの isFlying）
        let f = r.u8()?;
        s.body.flying = f & 0x02 != 0 && matches!(s.game_mode, 1 | 6);
    } else if is!("SERVERBOUND_SIGN_UPDATE") {
        // 看板の文字（表か裏・4 行）→ 統合版と同じ看板の書き換え（BlockEv::SignEdit。確かめはそちら）
        // 26.3 の jar: 位置・4 行（数なしの固定長の並び）・SignTextSlot（varint: 0 裏・1 表）
        let pos = r.position()?;
        let mut lines = vec![];
        for _ in 0..4 {
            lines.push(r.string()?);
        }
        let front = r.varint()? == 1;
        let mut side = crate::proto::nbt::Compound::default();
        side.insert("Text", crate::proto::nbt::Value::String(lines.join("\n")));
        let mut c = crate::proto::nbt::Compound::default();
        c.insert(if front { "FrontText" } else { "BackText" }, crate::proto::nbt::Value::Compound(side));
        s.events.push(Event::Block(BlockEv::SignEdit(pos, c)));
    }
    Ok(())
}

fn player_action(jp: &mut JP, s: &mut Session, shared: &Shared, a: i32, pos: [i32; 3], face: u8) {
    // karo.afterEvents.playerBlockDig（Java: 0 始め・2 やめた・3 壊し終えた → 統合版の BlockAction 0 始め・1 やめ・2 終わりに当てる。面の番号は同じ）
    match a {
        0 => crate::script::kevents::dig(s, shared, pos, face as i32, 0),
        2 => crate::script::kevents::dig(s, shared, pos, face as i32, 1),
        3 => crate::script::kevents::dig(s, shared, pos, face as i32, 2),
        _ => {}
    }
    // このあと来る PUNCH（腕を振った）の理由
    match a {
        0 | 3 => super::input::mark(&mut jp.inp, s, "Mine"),
        4 | 5 => super::input::mark(&mut jp.inp, s, "DropItem"),
        _ => {}
    }
    // jar の ServerboundPlayerActionPacket$Action の順: 0 壊し始め・1 向きを変えた・2 やめた・3 壊し終えた・4 全部捨てる・5 1 つ捨てる・6 使うのをやめた・7 持ち替え・8 突く
    match a {
        // 壊す: 統合版と同じくサーバーが時間を数えて壊す（input.rs）。断ったらそのチャンクを送り直す
        0 => {
            // 書見台: 統合版と同じく叩くと本が落ちる（blocks/lectern.rs）
            if crate::game::blocks::lectern::has_book_at(shared, pos) {
                s.events.push(Event::FramePunch(pos));
            }
            if let Some(p) = super::input::dig_start(s, shared, pos, face) {
                jp.reload.insert((p[0] >> 4, p[2] >> 4));
            }
        }
        2 => super::input::dig_abort(s),
        3 => {
            if let Some(p) = super::input::dig_stop(s, shared, pos) {
                jp.reload.insert((p[0] >> 4, p[2] >> 4));
            }
        }
        // スペクテイターは捨てられない・持ち替えられない（handlePlayerAction の isSpectator）
        4 | 5 | 7 if s.game_mode == 6 => jp.inv_sent.fill(Some((-1, 0, 0))),
        4 | 5 if lock_of(s.inv.held()) != 0 => {
            // ロックした物は捨てない（見た目を戻す）
            s.events.push(Event::Equipment);
            jp.inv_sent.fill(Some((-1, 0, 0)));
        }
        4 | 5 => {
            let slot = s.inv.held_slot as usize;
            if s.inv.held().is_some_and(|h| a == 4 || h.count == 1) {
                crate::game::survival::stop_using(s, shared);
            }
            if let Some(mut h) = s.inv.held().cloned() {
                let n = if a == 4 { h.count } else { 1 };
                let mut d = h.clone();
                d.count = n;
                // karo.beforeEvents.playerItemDrop（止めたら持ち物を送り直す）
                if crate::script::kevents_work::drop_before(s, shared, &d, Some(slot)) {
                    kev_resync(jp);
                    return;
                }
                h.count -= n;
                s.inv.set(Inv::Main, slot, (h.count > 0).then_some(h));
                s.events.push(Event::Drop(vec![d]));
                s.events.push(Event::Equipment);
            }
        }
        6 => {
            super::input::release(&mut jp.inp, s, shared);
            crate::game::survival::release(s, shared, 0);
        }
        7 if lock_of(s.inv.held()) == 1 || lock_of(s.inv.get(Inv::Offhand, 0)) == 1 => {
            jp.inv_sent.fill(Some((-1, 0, 0)));
        }
        7 => {
            crate::game::survival::stop_using(s, shared);
            let slot = s.inv.held_slot as usize;
            let h = s.inv.get(Inv::Main, slot).cloned();
            let o = s.inv.get(Inv::Offhand, 0).cloned();
            s.inv.set(Inv::Main, slot, o);
            s.inv.set(Inv::Offhand, 0, h);
            s.events.push(Event::Equipment);
        }
        8 => super::input::stab(s, shared),
        _ => {}
    }
}

/// 毎 tick（mod.rs）: 壊す時間・inputpermission・エリトラの花火（input.rs）
pub(crate) fn input_tick(jp: &mut JP, s: &mut Session, shared: &Shared, me: crate::nethernet::server::ConnId, mobs: &crate::game::mobs::Mobs, data: &JavaData) {
    if let Some(p) = super::input::tick(&mut jp.inp, s, shared) {
        jp.reload.insert((p[0] >> 4, p[2] >> 4));
    }
    if let Some((p, face)) = super::input::brush_tick(&mut jp.inp, s, shared) {
        jp.own.place(p, face);
    }
    if let Some(w) = super::input::locks(&mut jp.inp, s, data) {
        jp.send(w);
    }
    if let Some((cat, ticks)) = super::input::cooled(&mut jp.inp, s, shared) {
        let mut w = pk!(data, "CLIENTBOUND_COOLDOWN");
        w.string(&super::fx::cooldown_group(cat)).varint(ticks as i32);
        jp.send(w);
    }
    if !mobs.rockets.is_empty() {
        let seen = |r: u64| jp.ents.contains_key(&r);
        for w in super::input::rockets(&mut jp.inp, me, s.runtime_id, mobs, &seen, data) {
            jp.send(w);
        }
    }
}

fn respawn(s: &mut Session, shared: &Shared) {
    s.dead = false;
    s.health = 20.0;
    s.body.reset();
    let (d, spawn) = crate::game::sleep::respawn_target(s, shared);
    if s.dim != d {
        s.change_dimension(shared, d, spawn, true);
    }
    s.teleport(spawn);
    s.events.push(Event::Respawned);
}

// ---------------- 持ち物 ----------------

/// Java の持ち物の窓（0）の場所 → 統合版の場所
fn inv_slot(j: usize) -> Option<(Inv, usize)> {
    match j {
        1..=4 => Some((Inv::Ui, grid_ui(2, j - 1))),
        5..=8 => Some((Inv::Armor, j - 5)),
        9..=35 => Some((Inv::Main, j)),
        36..=44 => Some((Inv::Main, j - 36)),
        45 => Some((Inv::Offhand, 0)),
        _ => None,
    }
}

/// 開いている窓の場所 → 統合版の場所
fn win_slot(jp: &JP, win: i32, j: i16) -> Option<(Inv, usize)> {
    if j < 0 {
        return None;
    }
    let j = j as usize;
    match &jp.win {
        Some(w) if win == w.id as i32 && w.kind == CRAFT => match j {
            0 => None,
            1..=9 => Some((Inv::Ui, grid_ui(3, j - 1))),
            10..=36 => Some((Inv::Main, j - 10 + 9)),
            37..=45 => Some((Inv::Main, j - 37)),
            _ => None,
        },
        Some(w) if win == w.id as i32 => {
            if j < w.size {
                if let Some(u) = super::station::ui_of(w.kind, j) {
                    // 作業ブロック: 入れる場所は統合版の UI の場所・出来上がりは None（station.rs）
                    return u.map(|u| (Inv::Ui, u));
                }
                Some((Inv::Opened, w.map(j)))
            } else if j < w.size + 27 {
                Some((Inv::Main, j - w.size + 9))
            } else if j < w.size + 36 {
                Some((Inv::Main, j - w.size - 27))
            } else {
                None
            }
        }
        _ if win == 0 => inv_slot(j),
        _ => None,
    }
}

fn get(s: &Session, at: (Inv, usize)) -> Option<Stack> {
    s.inv.get(at.0, at.1).cloned()
}

fn put(s: &mut Session, at: (Inv, usize), st: Option<Stack>) {
    s.inv.set(at.0, at.1, st.filter(|x| x.count > 0));
}

#[allow(clippy::too_many_arguments)]
/// 物のロック（統合版の minecraft:item_lock）: 0 なし・1 スロットから動かせない・2 持ち物から出せない。
/// 統合版はクライアントが守るが、Java のクライアントは知らないので、サーバーが断る（12/9 ロビーの Java で効いていなかった）
fn lock_of(st: Option<&Stack>) -> u8 {
    st.and_then(|s| s.nbt.as_ref()).and_then(|n| n.get("minecraft:item_lock")).map(|v| match v {
        crate::proto::nbt::Value::Byte(b) => *b as u8,
        crate::proto::nbt::Value::Int(i) => *i as u8,
        _ => 0,
    }).unwrap_or(0)
}

/// このクリックでロックした物が動くか（動くなら断る）
fn click_breaks_lock(jp: &JP, s: &Session, win: i32, slot: i16, button: i8, mode: i32) -> bool {
    let at = win_slot(jp, win, slot);
    let here = at.and_then(|a| get(s, a));
    let here_lock = lock_of(here.as_ref());
    let cur_lock = lock_of(jp.cursor.as_ref());
    let in_box = at.is_some_and(|a| a.0 == Inv::Opened);
    // 捨てる（外へ・Q）
    if (mode == 0 && slot == -999 && cur_lock != 0) || (mode == 4 && here_lock != 0) {
        return true;
    }
    // スロットに固定した物は、その場から何をしても動かさない
    if here_lock == 1 {
        return true;
    }
    // 持ち物から出せない物を、箱の中へ置く・箱の中と入れ替える
    if in_box && cur_lock == 2 {
        return true;
    }
    match mode {
        // シフトクリック: 開いた箱があれば、持ち物の物は箱へ動く
        1 => here_lock == 2 && jp.win.is_some() && !in_box,
        // 数字キーでホットバーと入れ替え（button はホットバーの番号。40 は左手）
        2 => {
            let hb = if button == 40 { s.inv.get(Inv::Offhand, 0) } else { s.inv.get(Inv::Main, button.clamp(0, 8) as usize) };
            let l = lock_of(hb);
            l == 1 || (l == 2 && in_box) || (here_lock == 2 && in_box)
        }
        // ダブルクリックで集める: 固定した物も集めてしまうので、同じ種類に固定した物があれば断る
        6 => jp.cursor.as_ref().is_some_and(|c| (0..36).any(|i| s.inv.get(Inv::Main, i).is_some_and(|x| x.same_kind(c) && lock_of(Some(x)) == 1))),
        _ => false,
    }
}

fn click(jp: &mut JP, s: &mut Session, shared: &Shared, data: &JavaData, win: i32, slot: i16, button: i8, mode: i32) {
    CRAFTER_OFF.store(crafter_off(s, shared), std::sync::atomic::Ordering::Relaxed);
    // スペクテイターは持ち物を動かせない（handleContainerClick は見た目を戻すだけ）
    if s.game_mode == 6 || click_breaks_lock(jp, s, win, slot, button, mode) {
        // 断った: クライアントの見た目を元に戻す
        send_window_content(jp, s, shared, data);
        return;
    }
    let t = &shared.tables;
    let max = |st: &Stack| t.max_count(st.id).max(1);
    let at = win_slot(jp, win, slot);
    let wk = jp.win.as_ref().map(|w| w.kind).unwrap_or(0);
    if slot == 0 && (win == 0 || (wk == CRAFT && jp.win.as_ref().is_some_and(|w| w.id as i32 == win))) {
        craft_take(jp, s, shared, mode);
        return;
    }
    if let Some(w) = jp.win.as_ref().filter(|w| w.id as i32 == win && slot >= 0 && super::station::ui_of(w.kind, slot as usize) == Some(None)) {
        // 作業ブロックの出来上がりを取る（統合版の要求で。station.rs）
        let kind = w.kind;
        super::station::take(&mut jp.station, s, shared, data, kind, &mut jp.cursor, mode);
        station_after(jp, s, shared, data);
        if !matches!(mode, 0 | 1) {
            // 数字キー・Q では取れない: クライアントは先に取って見せているので、元に戻す
            send_window_content(jp, s, shared, data);
        }
        return;
    }
    let before_held = s.inv.held().cloned();
    let before_worn = (s.inv.armor.clone(), s.inv.offhand.clone());
    let before_opened = s.inv.opened.clone();
    match mode {
        0 => {
            if slot == -999 {
                // karo.beforeEvents.playerItemDrop（手の物を画面の外へ。止めたら手に残す）
                if let Some(c) = jp.cursor.as_ref() {
                    let mut d = c.clone();
                    if button == 1 {
                        d.count = 1;
                    }
                    if crate::script::kevents_work::drop_before(s, shared, &d, None) {
                        kev_resync(jp);
                        return;
                    }
                }
                if let Some(mut c) = jp.cursor.take() {
                    if button == 1 && c.count > 1 {
                        let mut one = c.clone();
                        one.count = 1;
                        c.count -= 1;
                        s.events.push(Event::Drop(vec![one]));
                        jp.cursor = Some(c);
                    } else {
                        s.events.push(Event::Drop(vec![c]));
                    }
                }
            } else if let Some((c, h)) = at.filter(|a| button == 1 && matches!(a.0, Inv::Main | Inv::Opened)).and_then(|a| super::bundle_click::right_click(t, &jp.uuid, jp.cursor.as_ref(), get(s, a).as_ref())) {
                // バンドルの出し入れ（bundle_click.rs）
                jp.cursor = c;
                if let Some(at) = at {
                    put(s, at, h);
                }
            } else if let Some(at) = at {
                let cur = jp.cursor.take();
                let here = get(s, at);
                match (cur, here, button) {
                    (None, Some(h), 0) => {
                        jp.cursor = Some(h);
                        put(s, at, None);
                    }
                    (None, Some(mut h), _) => {
                        let take = h.count.div_ceil(2);
                        let mut c = h.clone();
                        c.count = take;
                        h.count -= take;
                        jp.cursor = Some(c);
                        put(s, at, Some(h));
                    }
                    (Some(c), None, 0) => {
                        if accepts(wk, at, &c, shared) {
                            put(s, at, Some(c));
                        } else {
                            jp.cursor = Some(c);
                        }
                    }
                    (Some(mut c), None, _) => {
                        if accepts(wk, at, &c, shared) {
                            let mut one = c.clone();
                            one.count = 1;
                            c.count -= 1;
                            put(s, at, Some(one));
                        }
                        jp.cursor = (c.count > 0).then_some(c);
                    }
                    (Some(mut c), Some(mut h), b) => {
                        if c.same_kind(&h) && !accepts(wk, at, &c, shared) {
                            // 出来上がりの場所: 手の物と同じなら拾って重ねる
                            let n = h.count.min(max(&c).saturating_sub(c.count));
                            c.count += n;
                            h.count -= n;
                            put(s, at, Some(h));
                            jp.cursor = Some(c);
                        } else if c.same_kind(&h) {
                            let room = max(&h).saturating_sub(h.count);
                            let n = if b == 0 { c.count.min(room) } else { 1.min(room) };
                            h.count += n;
                            c.count -= n;
                            put(s, at, Some(h));
                            jp.cursor = (c.count > 0).then_some(c);
                        } else if accepts(wk, at, &c, shared) {
                            put(s, at, Some(c));
                            jp.cursor = Some(h);
                        } else {
                            jp.cursor = Some(c);
                        }
                    }
                    (None, None, _) => {}
                }
            }
        }
        1 => {
            // シフトクリック: 反対側へ
            if let Some(at) = at {
                if let Some(h) = get(s, at) {
                    let targets: Vec<(Inv, usize)> = match (&jp.win, at.0) {
                        // クラフトの並びから → 持ち物。作業台を開いているときの持ち物どうしは、持ち物の中で動かす
                        (_, Inv::Ui) => (9..36).chain(0..9).map(|i| (Inv::Main, i)).collect(),
                        (Some(w), Inv::Main) if w.kind == CRAFT && at.1 < 9 => (9..36).map(|i| (Inv::Main, i)).collect(),
                        (Some(w), Inv::Main) if w.kind == CRAFT => (0..9).map(|i| (Inv::Main, i)).collect(),
                        (Some(w), Inv::Opened) => (9..36).rev().map(|i| (Inv::Main, i)).chain((0..9).rev().map(|i| (Inv::Main, i))).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().into_iter().filter(|_| w.size > 0).collect(),
                        (Some(w), _) if super::station::spec(w.kind).is_some() => {
                            // その物を置ける場所へ。どこにも置けない物は、持ち物の中で動かす（各 Menu の quickMoveStack）
                            let ins = super::station::spec(w.kind).map(|sp| sp.inputs).unwrap_or(&[]);
                            let v: Vec<(Inv, usize)> = ins
                                .iter()
                                .map(|&u| (Inv::Ui, u))
                                .filter(|&a| accepts(w.kind, a, &h, shared) && super::station::shift_into(data, shared, a.1, &h, get(s, a).is_none()))
                                .collect();
                            match v.is_empty() {
                                false => v,
                                true if at.1 < 9 => (9..36).map(|i| (Inv::Main, i)).collect(),
                                true => (0..9).map(|i| (Inv::Main, i)).collect(),
                            }
                        }
                        (Some(w), _) => (0..w.size).map(|i| (Inv::Opened, w.map(i))).filter(|&a| accepts(w.kind, a, &h, shared)).collect(),
                        (None, Inv::Main) if at.1 < 9 => (9..36).map(|i| (Inv::Main, i)).collect(),
                        (None, Inv::Main) => (0..9).map(|i| (Inv::Main, i)).collect(),
                        (None, _) => (9..36).chain(0..9).map(|i| (Inv::Main, i)).collect(),
                    };
                    let rest = move_into(s, shared, h, &targets);
                    put(s, at, rest);
                }
            }
        }
        2 => {
            // 数字キー: ホットバー（0〜8）か左手（40）と入れ替え
            if let Some(at) = at {
                let other = if button == 40 { Some((Inv::Offhand, 0)) } else if (0..9).contains(&button) { Some((Inv::Main, button as usize)) } else { None };
                if let Some(o) = other {
                    let a = get(s, at);
                    let b = get(s, o);
                    // 置けない場所（鞍・体の場所、出来上がり、止めた場所、防具）へは入れ替えない（無い場所へ置くと物が消える）
                    if b.as_ref().is_none_or(|b| accepts(wk, at, b, shared)) {
                        put(s, at, b);
                        put(s, o, a);
                    }
                }
            }
        }
        3 => {
            if s.game_mode == 1 && jp.cursor.is_none() {
                if let Some(mut h) = at.and_then(|a| get(s, a)) {
                    h.count = max(&h);
                    jp.cursor = Some(h);
                }
            }
        }
        4 => {
            if let Some(at) = at {
                if let Some(mut h) = get(s, at) {
                    let n = if button == 1 { h.count } else { 1 };
                    let mut d = h.clone();
                    d.count = n;
                    // karo.beforeEvents.playerItemDrop（画面の中で Q。止めたら送り直す）
                    if crate::script::kevents_work::drop_before(s, shared, &d, (at.0 == Inv::Main).then_some(at.1)) {
                        kev_resync(jp);
                        return;
                    }
                    h.count -= n;
                    put(s, at, Some(h));
                    s.events.push(Event::Drop(vec![d]));
                }
            }
        }
        5 => {
            // 引きずって配る: 始め（0 左・4 右・8 中）→ 足す（1・5・9）→ 終わり（2・6・10）
            match button {
                0 | 4 | 8 => jp.drag = (button, vec![]),
                1 | 5 | 9 => {
                    if !jp.drag.1.contains(&slot) {
                        jp.drag.1.push(slot);
                    }
                }
                2 | 6 | 10 => {
                    let (kind, slots) = std::mem::replace(&mut jp.drag, (-1, vec![]));
                    if let Some(mut c) = jp.cursor.take() {
                        let ats: Vec<(Inv, usize)> = slots.iter().filter_map(|&sl| win_slot(jp, win, sl)).filter(|a| get(s, *a).is_none_or(|h| h.same_kind(&c)) && accepts(wk, *a, &c, shared)).collect();
                        if !ats.is_empty() {
                            let per = match kind {
                                0 => (c.count as usize / ats.len()).max(1) as u8,
                                8 if s.game_mode == 1 => max(&c),
                                _ => 1,
                            };
                            for a in ats {
                                if c.count == 0 && kind != 8 {
                                    break;
                                }
                                let mut h = get(s, a).unwrap_or_else(|| {
                                    let mut e = c.clone();
                                    e.count = 0;
                                    e
                                });
                                let n = per.min(max(&h).saturating_sub(h.count)).min(if kind == 8 { 255 } else { c.count });
                                h.count += n;
                                if kind != 8 {
                                    c.count -= n;
                                }
                                put(s, a, Some(h));
                            }
                        }
                        jp.cursor = (c.count > 0).then_some(c);
                    }
                }
                _ => {}
            }
        }
        6 => {
            // ダブルクリック: 同じ物を手に集める
            if let Some(mut c) = jp.cursor.take() {
                let all: Vec<(Inv, usize)> = match &jp.win {
                    Some(w) => (0..w.size).map(|i| (Inv::Opened, i)).chain((0..36).map(|i| (Inv::Main, i))).collect(),
                    None => (0..36).map(|i| (Inv::Main, i)).collect(),
                };
                for a in all {
                    if c.count >= max(&c) {
                        break;
                    }
                    if let Some(mut h) = get(s, a).filter(|h| h.same_kind(&c)) {
                        let n = (max(&c) - c.count).min(h.count);
                        c.count += n;
                        h.count -= n;
                        put(s, a, Some(h));
                    }
                }
                jp.cursor = Some(c);
            }
        }
        _ => {}
    }
    station_after(jp, s, shared, data);
    if s.inv.held().cloned() != before_held || (s.inv.armor.clone(), s.inv.offhand.clone()) != before_worn {
        s.events.push(Event::Equipment);
    }
    if s.container.is_some() && s.inv.opened != before_opened {
        s.events.push(Event::Block(BlockEv::ContainerChanged));
    }
    // 動物・乗り物の持ち物が変わった → モブへ戻す（ride.rs inventory_changed。統合版の run_requests と同じ）
    if s.entity_inv.is_some() && s.inv.opened != before_opened {
        s.events.push(Event::EntityInv(false));
    }
}

/// 防具の場所には、その場所の防具だけ
fn accepts(kind: u8, at: (Inv, usize), st: &Stack, shared: &Shared) -> bool {
    if at.0 == Inv::Opened {
        let name = shared.tables.name(st.id);
        let short = name.strip_prefix("minecraft:").unwrap_or(name);
        return match (kind, at.1) {
            // 馬の仲間: 0 は鞍だけ・馬の 1 は馬の鎧だけ
            (MOUNT_HORSE | MOUNT_CHEST, 0) => short == "saddle",
            (MOUNT_HORSE, 1) => short.ends_with("_horse_armor") || short.ends_with("_nautilus_armor"),
            (MOUNT_CHEST | MOUNT_LLAMA, usize::MAX) => false,
            // クラフター: 止めた場所には置けない
            (CRAFTER, i) if i < 9 && CRAFTER_OFF.load(std::sync::atomic::Ordering::Relaxed) >> i & 1 == 1 => false,
            // かまど: 2 は出来上がり（置けない）・1 は燃料だけ
            (k, 2) if is_smelter_kind(k) => false,
            (k, 1) if is_smelter_kind(k) => crate::game::blocks::entity::fuel(name).is_some(),
            // 醸造台: 4 はブレイズパウダー・1〜3 は瓶
            (4, 4) => short == "blaze_powder",
            (4, 1..=3) => short.contains("potion") || short == "glass_bottle",
            _ => true,
        };
    }
    // 作業ブロックの入れる場所（機織り機の旗・染料・模様など）
    if at.0 == Inv::Ui && super::station::spec(kind).is_some() {
        if kind == crate::game::inventory::station::GRINDSTONE {
            return super::station::grinds(shared, st);
        }
        return super::station::fits(at.1, shared.tables.name(st.id));
    }
    if at.0 != Inv::Armor {
        return true;
    }
    let want = ["head", "chest", "legs", "feet"][at.1.min(3)];
    let name = shared.tables.name(st.id);
    shared.tables.info(st.id).and_then(|i| i.armour.as_deref()).is_some_and(|a| a == want) || (at.1 == 1 && name == "minecraft:elytra") || (at.1 == 0 && (name.ends_with("_head") || name.ends_with("_skull") || name == "minecraft:carved_pumpkin"))
}

/// 並びへ入れる（重ねる → 空き）。入らなかった分を返す。
fn move_into(s: &mut Session, shared: &Shared, mut st: Stack, targets: &[(Inv, usize)]) -> Option<Stack> {
    let max = shared.tables.max_count(st.id).max(1);
    for &a in targets {
        if st.count == 0 {
            break;
        }
        if let Some(mut h) = get(s, a).filter(|h| h.same_kind(&st) && h.count < max) {
            let n = (max - h.count).min(st.count);
            h.count += n;
            st.count -= n;
            put(s, a, Some(h));
        }
    }
    for &a in targets {
        if st.count == 0 {
            break;
        }
        if get(s, a).is_none() {
            put(s, a, Some(st.clone()));
            st.count = 0;
        }
    }
    (st.count > 0).then_some(st)
}

/// 作業ブロックの窓: 入れ物が変わったら出来上がりの見本と値（property）を作り直して送る（station.rs）
fn station_after(jp: &mut JP, s: &mut Session, shared: &Shared, data: &JavaData) {
    let Some((id, kind)) = jp.win.as_ref().filter(|w| super::station::spec(w.kind).is_some()).map(|w| (w.id, w.kind)) else { return };
    if super::station::refresh(&mut jp.station, s, shared, data, kind) {
        send_window_content(jp, s, shared, data);
        for (k, v) in super::station::props(kind, &jp.station, s, data) {
            set_data(jp, data, id, k as i16, v);
        }
    }
}

fn close_window(jp: &mut JP, s: &mut Session, shared: &Shared, win: i32) {
    // 手の物とクラフトの並びは持ち物へ戻す
    return_grid(jp, s, shared);
    if let Some(w) = jp.win.as_ref().filter(|w| w.id as i32 == win) {
        if w.kind == super::station::TRADE {
            s.trading = None;
        }
        jp.win = None;
        jp.station.reset();
        if s.container.is_some() {
            s.events.push(Event::Block(BlockEv::ContainerClosed));
        } else if s.entity_inv.is_some() {
            s.events.push(Event::EntityInv(true));
        }
    }
}

/// gui.rs（フォームのチェストの画面）の返したものを送る。閉じたら持ち物を送り直す（下の段を隠していた）
/// karo のイベント（E）で止めた・書き換えた: 持ち物と手（カーソル）を送り直す（クライアントの見込みを戻す）
fn kev_resync(jp: &mut JP) {
    jp.inv_raw.fill(u64::MAX);
    jp.inv_sent.fill(Some((-1, 0, 0)));
    jp.cursor_sent = Some((-1, 0, 0));
}

fn gui_out(jp: &mut JP, o: super::gui::Out) {
    for w in o.pkts {
        jp.send(w);
    }
    if o.resync {
        jp.inv_raw.fill(u64::MAX);
        jp.inv_sent.fill(Some((-1, 0, 0)));
        jp.cursor_sent = Some((-1, 0, 0));
    }
}

/// Java の物（番号・数・部品の番号 comp.rs。0 = 部品なし）
pub(crate) type JI = (i32, u8, u32);

/// Java の Slot（数・番号・部品）
pub(crate) fn write_slot(w: &mut W, it: Option<JI>) {
    match it {
        Some((id, n, c)) if n > 0 => {
            w.varint(n as i32).varint(id);
            super::comp::write(w, c);
        }
        _ => {
            w.varint(0);
        }
    }
}

/// 統合版の物 → Java（番号, 数）。知らない物・アドオンは石
pub(crate) fn jitem(data: &JavaData, shared: &Shared, st: Option<&Stack>) -> Option<JI> {
    let st = st.filter(|s| !s.is_empty())?;
    let x = super::rpack::item(data, &shared.tables, st).unwrap_or_else(|| {
        let name = shared.tables.name(st.id);
        let id = data.item_of(name, st.meta).or_else(|| data.item_of("minecraft:stone", 0)).unwrap_or(1);
        (id as i32, st.count, super::comp::of(data, &shared.tables, st))
    });
    let x = super::comp_more::apply(data, shared, st, x);
    // 返ってきたとき（クリエイティブ）に元の物へ戻せるように覚える（comp.rs recall）
    super::comp::remember(x.0, x.2, st);
    Some(x)
}

/// Java の Slot を読む（クリエイティブ）。送った物（独自アイテム・名前・エンチャント付き）なら元の統合版の物に戻す（comp.rs recall）
fn read_slot(r: &mut R, data: &JavaData, shared: &Shared) -> Option<Stack> {
    let n = r.varint().ok()?;
    if n <= 0 {
        return None;
    }
    let id = r.varint().ok()?;
    let back = super::comp::read_untrusted(r);
    if let Some((idx, model)) = &back {
        let st = super::comp::recall(id, *idx).or_else(|| model.as_deref().and_then(|m| super::rpack::item_by_model(data, &shared.tables, m)));
        if let Some(mut st) = st {
            st.count = n.clamp(1, 255) as u8;
            return Some(st);
        }
    }
    let it = data.items.get(id as usize)?;
    let info = shared.tables.by_name(&it.bedrock)?;
    let mut block = shared.tables.item_block(&it.bedrock, it.data);
    if block == 0 {
        block = shared.tables.item_block(&it.bedrock, 0);
    }
    Some(Stack { id: info.id, meta: it.data, count: n.clamp(1, 255) as u8, block_rid: block, nbt: None, stack_id: 0 })
}

// ---------------- 出力（ゲームの状態から作る） ----------------

/// 統合版のメッセージのパケット（Text 9・CommandOutput 79・SetTitle 88）から文を取り出して、Java の system_chat で出す。
/// ほかの統合版のパケットは捨てる。
/// 看板が変わったら、その位置を返す（チャンクの使い回しを捨てるため）
pub(crate) fn bedrock_message(jp: &mut JP, data: &JavaData, p: &[u8], name_of: &dyn Fn(i64) -> Option<String>) -> Option<([i32; 3], Option<W>)> {
    let mut r = crate::proto::io::Reader::new(p);
    let Ok(id) = crate::proto::batch::read_header(&mut r) else { return None };
    static DEBUG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *DEBUG.get_or_init(|| std::env::var("KARO_JAVA_DEBUG").is_ok_and(|v| v == "1")) {
        eprintln!("java-debug: {} へ統合版のパケット {id}（{} バイト）", jp.name, p.len());
    }
    super::ents::observe(jp, data, id, p);
    if let Some(ws) = super::display::handle(&mut jp.disp, data, id, &mut r, jp.rid, name_of) {
        for w in ws {
            jp.send(w);
        }
        return None;
    }
    if id == 100 || id == 310 {
        // フォーム → Java 用リソースパックが入っていればチェストの画面（gui.rs）、無ければダイアログ（form.rs）
        if super::gui::active(&jp.uuid) {
            let mut r2 = crate::proto::io::Reader::new(&p[p.len() - r.remaining()..]);
            if let Some(o) = super::gui::show(data, &jp.uuid, jp.rid, id, &mut r2) {
                gui_out(jp, o);
                return None;
            }
        }
        if let Some(w) = super::form::show(&mut jp.forms, data, id, &mut r) {
            jp.send(w);
        }
        return None;
    }
    if id == 56 || id == 303 {
        // BlockActorData（看板の文字が変わった）・OpenSign（置いた看板の文字を書く）
        let v = (|| -> crate::proto::io::Result<Option<([i32; 3], Option<W>)>> {
            let [x, y, z] = r.block_pos()?;
            if id == 303 {
                let front = r.bool()?;
                let mut w = pk!(data, "CLIENTBOUND_OPEN_SIGN_EDITOR");
                // 26.3: 位置・SignTextSlot（varint: 0 裏・1 表）
                w.position([x, y, z]).varint(front as i32);
                jp.send(w);
            } else {
                let be = crate::proto::nbt::read_compound(&mut r, crate::proto::nbt::Enc::Network)?;
                super::frames::on_block_actor(&mut jp.frames, [x, y, z], &be);
                super::fx::bell(jp, data, [x, y, z], &be);
                if let Some((ty, n)) = super::blockent::java(&be).or_else(|| super::be_look::from_update(data, &be)) {
                    // 送るのは呼び手（ブロックの変化のあと）。先に送ると、いま置いた物はまだブロックが無くて捨てられる
                    // （12/25 まで、模様つきの旗・絵のある飾り壺を置くと、ほかの Java の人には無地に見えた）
                    let mut w = pk!(data, "CLIENTBOUND_BLOCK_ENTITY_DATA");
                    w.position([x, y, z]).varint(ty);
                    n.write(&mut w.0);
                    return Ok(Some(([x, y, z], Some(w))));
                }
                // ベッドの色・植木鉢の中身・書見台の本・像の姿は状態で見せる（be_look.rs: 呼び手が送り直す）
                if matches!(be.str("id"), Some("Bed" | "FlowerPot" | "Chest" | "Skull" | "Lectern" | "CopperGolemStatue")) {
                    return Ok(Some(([x, y, z], None)));
                }
            }
            Ok(None)
        })();
        return v.ok().flatten();
    }
    if id == 51 {
        // ContainerSetData（窓 u8・番号・値）: 窓を開いたあとに sync_inventory で Java の形にする
        let v = (|| -> crate::proto::io::Result<(u8, i32, i32)> { Ok((r.u8()?, r.vari32()?, r.vari32()?)) })();
        if let Ok(v) = v {
            if jp.wdata.len() < 64 {
                jp.wdata.push(v);
            }
        }
        return None;
    }
    let msg: Option<(Nbt, bool)> = (|| -> crate::proto::io::Result<Option<(Nbt, bool)>> {
        Ok(match id {
            // 眠っている人数（sleep.rs の tell）→ Java はアクションバーの sleep.players_sleeping（眠っている人/要る人）
            124 => {
                if r.vari32()? != 9801 {
                    return Ok(None);
                }
                let mut v = [0i32; 3];
                for x in &mut v {
                    r.u8()?;
                    r.string()?;
                    *x = r.vari32()?;
                }
                let [able, need, sleeping] = v;
                (able == 1 && sleeping > 0).then(|| (tr("sleep.players_sleeping", &[sleeping.to_string(), need.to_string()]), true))
            }
            9 => {
                let _tr = r.bool()?;
                let cat = r.u8()?;
                let ty = r.u8()?;
                match cat {
                    // 種類: 0 raw・1 chat・2 translation・3 popup・4 jukebox_popup・5 tip・6 system・7 whisper・8 announcement・9 json_whisper・10 json・11 json_announcement
                    // 3・4・5 はアクションバー。文の途中の "%キー" も直す（textc.rs）
                    0 => {
                        let m = r.string()?;
                        Some((if ty >= 9 { super::textc::rawtext(&m) } else { super::textc::inline(&m) }, matches!(ty, 3..=5)))
                    }
                    1 => {
                        let src = r.string()?;
                        let m = r.string()?;
                        // 人のチャットは書いたまま
                        if ty == 1 {
                            Some((Nbt::Str(format!("<{src}> {m}")), false))
                        } else {
                            let body = super::textc::inline(&m);
                            Some((if src.is_empty() { body } else { super::textc::join(vec![super::textc::inline(&format!("[{src}] ")), body]) }, matches!(ty, 3..=5)))
                        }
                    }
                    _ => {
                        let key = r.string()?;
                        let n = r.varu32()?;
                        let mut args = vec![];
                        for _ in 0..n.min(16) {
                            args.push(r.string()?);
                        }
                        let m = tr(&key, &args);
                        // 自分の死んだときの文は死んだ画面にも出す
                        if key.contains("death.") && args.first().is_some_and(|a| *a == jp.name || a.trim_start_matches('.') == jp.name.trim_start_matches('.')) {
                            if jp.dead_sent {
                                // 死んだ画面を先に出していた: 文つきで出し直す
                                let mut w = pk!(data, "CLIENTBOUND_PLAYER_COMBAT_KILL");
                                w.varint(super::ents::eid(jp.rid));
                                m.write(&mut w.0);
                                jp.send(w);
                            } else {
                                jp.death_msg = Some(m.clone());
                            }
                        }
                        Some((m, matches!(ty, 3..=5)))
                    }
                }
            }
            79 => {
                let _o = r.string()?;
                r.take(16)?;
                let _rq = r.string()?;
                let _uid = r.i64()?;
                let _ty = r.string()?;
                let _n = r.u32()?;
                let n = r.varu32()?;
                let mut parts = vec![];
                for _ in 0..n.min(32) {
                    let key = r.string()?;
                    let _ok = r.bool()?;
                    let k = r.varu32()?;
                    let mut args = vec![];
                    for _ in 0..k.min(16) {
                        args.push(r.string()?);
                    }
                    parts.push(tr(&key, &args));
                }
                if parts.is_empty() {
                    None
                } else if parts.len() == 1 {
                    Some((parts.pop().unwrap(), false))
                } else {
                    let mut l = vec![];
                    for (i, p) in parts.into_iter().enumerate() {
                        if i > 0 {
                            l.push(Nbt::Str("\n".into()));
                        }
                        l.push(p);
                    }
                    Some((Nbt::Compound(vec![("text".into(), Nbt::Str(String::new())), ("extra".into(), Nbt::List(l))]), false))
                }
            }
            88 => {
                let a = r.vari32()?;
                let t = r.string()?;
                // 4 = アクションバー（ふだんは display.rs が先に扱う）
                if a == 4 { Some((super::textc::inline(&t), true)) } else { None }
            }
            _ => None,
        })
    })()
    .ok()
    .flatten();
    if let Some((m, bar)) = msg {
        let mut w = pk!(data, "CLIENTBOUND_SYSTEM_CHAT");
        m.write(&mut w.0);
        w.bool(bar);
        jp.send(w);
    }
    None
}

/// 統合版の翻訳キー（"§e%multiplayer.player.joined" など）→ Java の文字の部品（textc.rs）
fn tr(key: &str, args: &[String]) -> Nbt {
    super::textc::tr(key, args)
}

/// 先頭に並ぶ § の書式を Java の文字の部品の項目へ（残りの文字・項目）。途中の § はそのまま残す
pub(crate) fn legacy_style(pre: &str) -> (String, Vec<(String, Nbt)>) {
    let mut st: Vec<(String, Nbt)> = Vec::new();
    let mut it = pre.chars().peekable();
    while it.peek() == Some(&'§') {
        it.next();
        let Some(c) = it.next() else { break };
        let color = match c {
            '0' => Some("black"), '1' => Some("dark_blue"), '2' => Some("dark_green"), '3' => Some("dark_aqua"),
            '4' => Some("dark_red"), '5' => Some("dark_purple"), '6' => Some("gold"), '7' => Some("gray"),
            '8' => Some("dark_gray"), '9' => Some("blue"), 'a' => Some("green"), 'b' => Some("aqua"),
            'c' => Some("red"), 'd' => Some("light_purple"), 'e' => Some("yellow"), 'f' => Some("white"),
            // 統合版だけの色（§m・§n も統合版では色）
            'g' => Some("#DDD605"), 'h' => Some("#E3D4D1"), 'i' => Some("#CECACA"), 'j' => Some("#443A3B"),
            'm' => Some("#971607"), 'n' => Some("#B4684D"), 'p' => Some("#DEB12D"), 'q' => Some("#47A036"),
            's' => Some("#2CBAA8"), 't' => Some("#21497B"), 'u' => Some("#9A5CC6"), 'v' => Some("#EB7114"),
            _ => None,
        };
        let flag = match c { 'l' => Some("bold"), 'o' => Some("italic"), 'k' => Some("obfuscated"), _ => None };
        if let Some(col) = color {
            st.retain(|(k, _)| k != "color");
            st.push(("color".into(), Nbt::Str(col.into())));
        } else if let Some(f) = flag {
            st.push((f.into(), Nbt::Byte(1)));
        } else if c == 'r' {
            st.clear();
        }
    }
    (it.collect(), st)
}

/// 1 tick ぶん: 自分の状態・チャンク・ブロック・見えるもの・持ち物を送る
#[allow(clippy::too_many_arguments)]
pub(crate) fn sync(jp: &mut JP, s: &Session, sessions: &HashMap<ConnId, Session>, shared: &Shared, ents: &crate::game::entities::Entities, data: &JavaData, chunks: &mut Chunks, changed: &HashMap<Key, Vec<[i32; 3]>>, tick: u64, roster: &Roster) {
    // 次元が変わった: respawn で入れ替え、チャンクと見えるものを忘れる
    if s.dim != jp.dim || (jp.respawned && !s.dead) {
        jp.respawned = false;
        jp.xp_sent = (-1, -1.0);
        jp.death_msg = None;
        let mut w = pk!(data, "CLIENTBOUND_RESPAWN");
        spawn_info(&mut w, data, s);
        w.u8(0);
        jp.send(w);
        super::ents::reset_self(jp);
        jp.dim = s.dim;
        jp.loaded.clear();
        jp.want.clear();
        jp.reload.clear();
        jp.center = (i32::MIN, i32::MIN);
        jp.ents.clear();
        jp.passengers.clear();
        jp.mode_sent = s.game_mode;
        teleport(jp, data, s);
        send_abilities(jp, data, s);
        jp.health_sent = (-1.0, -1, -1.0);
        jp.inv_sent = vec![None; 46];
        jp.inv_raw = vec![u64::MAX; 46];
        jp.started = false;
        jp.disp.effects_reset();
    }
    // 効果を全部送り直す（入った直後・RESPAWN のあと。display.rs）
    for w in super::display::effects_sync(&mut jp.disp, data, jp.rid, &s.body.effects) {
        jp.send(w);
    }
    // サーバーが動かした（/tp・生き返る・ベッドなど）
    let dp = (0..3).map(|i| (s.position[i] - jp.known_pos[i]).abs()).fold(0.0f32, f32::max);
    if s.body.riding.is_some() {
        // 乗っている間は送らない。Java のクライアントは乗り物の位置・向きと SET_PASSENGERS の並びから自分の席を決める（バニラも乗っている人へ
        // PLAYER_POSITION を送らない）。ここの位置は統合版の席（目の高さ）なので、送ると Java の席とずれ、向きも s.yaw へ戻されていた。
        // 降りたら、降りた位置との差でここが送る
        jp.known_pos = s.position;
        jp.tp_again = false;
    } else if dp > 0.01 || jp.tp_again {
        teleport(jp, data, s);
    }
    // ゲームモード・権限
    if s.game_mode != jp.mode_sent {
        jp.mode_sent = s.game_mode;
        let mut w = pk!(data, "CLIENTBOUND_GAME_EVENT");
        w.u8(3).f32(java_mode(s.game_mode) as f32);
        jp.send(w);
        // 自分の一覧のゲームモードも（Java の LocalPlayer.isSpectator はこちらを見る。無いとスペクテイターでも壁を抜けない）
        let mut w = pk!(data, "CLIENTBOUND_PLAYER_INFO_UPDATE");
        w.u8(0x04).varint(1).uuid(&s.uuid).varint(java_mode(s.game_mode) as i32);
        jp.send(w);
        send_abilities(jp, data, s);
    }
    send_misc(jp, data, shared, s);
    // 権限が変わった・スクリプトの独自コマンドが変わった（5 秒ごとに見る）
    if jp.perm_sent != Some(s.permission as u8) || (tick % 100 == jp.conn as u64 % 100 && super::cmds::packet(data, s.permission, shared.config.allow_cheats).1 != jp.cmd_hash) {
        let mut tmp_view = jp.view;
        std::mem::swap(&mut tmp_view, &mut jp.view);
        send_commands(jp, data, s, shared);
    }
    // keep alive（10 秒ごと。30 秒返事がなければ切る）
    if jp.keepalive.0.elapsed().as_secs() >= 10 {
        if jp.keepalive.1.is_some() && jp.keepalive.0.elapsed().as_secs() >= 30 {
            jp.disconnect(data, "タイムアウト");
        } else if jp.keepalive.1.is_none() {
            let v = tick as i64 ^ 0x6b61726f;
            jp.keepalive = (std::time::Instant::now(), Some(v));
            let mut w = pk!(data, "CLIENTBOUND_KEEP_ALIVE");
            w.i64(v);
            jp.send(w);
        }
    }
    // 時刻（1 秒に 1 回）
    if tick >= jp.time_sent + 20 {
        jp.time_sent = tick;
        let t = shared.time.load(std::sync::atomic::Ordering::Relaxed);
        let mut w = pk!(data, "CLIENTBOUND_SET_TIME");
        w.i64(t);
        let run = shared.body.gamerules.bool("dodaylightcycle");
        let clock = match s.dim {
            2 => data.registry_index("minecraft:world_clock", "minecraft:the_end"),
            1 => None,
            _ => data.registry_index("minecraft:world_clock", "minecraft:overworld"),
        };
        match clock {
            Some(c) => {
                w.varint(1).varint(c as i32).varlong(t).f32(0.0).f32(if run { 1.0 } else { 0.0 });
            }
            None => {
                w.varint(0);
            }
        }
        jp.send(w);
    }
    // ブロックを置いた・壊した返事
    for seq in std::mem::take(&mut jp.acks) {
        let mut w = pk!(data, "CLIENTBOUND_BLOCK_CHANGED_ACK");
        w.varint(seq);
        jp.send(w);
    }
    // ワールドの変化
    for (k, ps) in changed {
        if k.0 != jp.dim || !jp.loaded.contains(&(k.1, k.2)) {
            continue;
        }
        if ps.len() > 64 {
            jp.reload.insert((k.1, k.2));
            continue;
        }
        let Some(w) = shared.world_in(k.0) else { continue };
        // 光る独自ブロック: クライアントが計算し直して消した光を、サーバーの光で上書きする（addon_light.rs）
        let now_lit = ps.iter().any(|&p| w.layers_at(p, &shared.blocks, shared.air, shared.fallback_block).is_some_and(|b| super::addon_light::is_custom(data.state_of(b.0))));
        let relight = super::addon_light::after_change(shared, data, k.0, k.1, k.2, now_lit);
        // 隣の独自ブロックも送り直す（借りたバニラの状態＝板ガラス・柵・塀・音符ブロックなどは、クライアントが隣の変化で形の状態を変えてしまう: rpack.rs neighbours）
        for p in super::rpack::with_neighbours(ps, |q| w.layers_at(q, &shared.blocks, shared.air, shared.fallback_block).is_some_and(|b| super::rpack::custom_state(data, data.state_of(b.0)))) {
            let b = w.layers_at(p, &shared.blocks, shared.air, shared.fallback_block).unwrap_or((shared.air, shared.air));
            let mut st = super::be_look::state_at(shared, data, w, p, data.state_of(b.0));
            if shared.blocks.by_hash(b.1).is_some_and(|x| x.name == "minecraft:water" || x.name == "minecraft:flowing_water") {
                st = data.waterlogged[st as usize];
            }
            let mut wr = pk!(data, "CLIENTBOUND_BLOCK_UPDATE");
            wr.position(p).varint(st as i32);
            jp.send(wr);
        }
        if let Some(l) = relight {
            jp.send(l);
        }
    }
    send_chunks(jp, s, data, chunks);
    let tx = jp.tx.clone();
    jp.frames.sync(shared, data, s.runtime_id, tick, jp.dim, &jp.loaded, changed, &mut |w| send(&tx, w));
    if !jp.started && jp.loaded.len() >= 9.min(((2 * jp.view + 1) * (2 * jp.view + 1)) as usize) {
        jp.started = true;
        // 読み込みの画面を閉じてよい（LEVEL_CHUNKS_LOAD_START）
        let mut w = pk!(data, "CLIENTBOUND_GAME_EVENT");
        w.u8(13).f32(0.0);
        jp.send(w);
    }
    sync_body(jp, s, shared, data);
    // 地図の中身（物より先に。maps.rs）
    super::maps::sync(s, sessions, shared, data, tick, super::rpack::map_deco(&jp.uuid), &mut |w| jp.send(w));
    // 開いている持ち物がラマなら、体のじゅうたん（馬の画面の 1 番に見せる）
    jp.llama_body = s.entity_inv.and_then(|e| ents.mobs.list.get(&e.0)).filter(|m| matches!(m.def().id.as_str(), "minecraft:llama" | "minecraft:trader_llama")).map(|m| m.decor.clone());
    sync_inventory(jp, s, shared, data);
    super::ents::sync(jp, s, sessions, shared, ents, data, roster);
    // 乗っている人（SET_PASSENGERS。ride.rs）
    let me = s.runtime_id;
    let ents_seen = &jp.ents;
    let out = super::ride::sync(&mut jp.passengers, &roster.riders, &|v| ents_seen.contains_key(&v) || v == me, &|v| super::ents::seats_of(ents_seen, v), data);
    for w in out {
        jp.send(w);
    }
}

fn send_chunks(jp: &mut JP, s: &Session, data: &JavaData, chunks: &mut Chunks) {
    let c = ((s.position[0].floor() as i32) >> 4, (s.position[2].floor() as i32) >> 4);
    if c != jp.center {
        jp.center = c;
        let mut w = pk!(data, "CLIENTBOUND_SET_CHUNK_CACHE_CENTER");
        w.varint(c.0).varint(c.1);
        jp.send(w);
        let v = jp.view;
        // 外れたものを捨てる
        let gone: Vec<(i32, i32)> = jp.loaded.iter().copied().filter(|&(x, z)| (x - c.0).abs() > v + 1 || (z - c.1).abs() > v + 1).collect();
        for (x, z) in gone {
            jp.loaded.remove(&(x, z));
            let mut w = pk!(data, "CLIENTBOUND_FORGET_LEVEL_CHUNK");
            w.i32(z).i32(x);
            jp.send(w);
        }
        let mut want: Vec<(i32, i32)> = vec![];
        for dx in -v..=v {
            for dz in -v..=v {
                let k = (c.0 + dx, c.1 + dz);
                if !jp.loaded.contains(&k) {
                    want.push(k);
                }
            }
        }
        want.sort_by_key(|&(x, z)| (x - c.0).pow(2) + (z - c.1).pow(2));
        jp.want = want.into();
    }
    // 中身の変わったチャンクを送り直す
    if !jp.reload.is_empty() {
        let rl: Vec<(i32, i32)> = jp.reload.drain().filter(|k| jp.loaded.contains(k)).collect();
        for k in rl {
            jp.loaded.remove(&k);
            jp.want.push_front(k);
        }
    }
    let mut sent = 0;
    let mut i = 0;
    let mut batch = vec![];
    while i < jp.want.len() && sent < CHUNKS_PER_TICK && i < 64 {
        let k = jp.want[i];
        match chunks.get((jp.dim, k.0, k.1)) {
            Some(b) => {
                batch.push(b);
                jp.loaded.insert(k);
                jp.want.remove(i);
                sent += 1;
            }
            None => i += 1,
        }
    }
    if !batch.is_empty() {
        jp.send(pk!(data, "CLIENTBOUND_CHUNK_BATCH_START"));
        let n = batch.len();
        for b in batch {
            let _ = jp.tx.send(WCmd::Pre(b));
        }
        let mut w = pk!(data, "CLIENTBOUND_CHUNK_BATCH_FINISHED");
        w.varint(n as i32);
        jp.send(w);
    }
}

fn sync_body(jp: &mut JP, s: &Session, shared: &Shared, data: &JavaData) {
    let hp = if s.dead { 0.0 } else { s.health.max(if s.health > 0.0 { 0.5 } else { 0.0 }) };
    let cur = (hp, s.body.food, s.body.saturation);
    if cur != jp.health_sent {
        if cur.0 < jp.health_sent.0 && jp.health_sent.0 > 0.0 && cur.0 > 0.0 {
            // 痛がる（赤く光る・音）
            let mut w = pk!(data, "CLIENTBOUND_DAMAGE_EVENT");
            w.varint(super::ents::eid(s.runtime_id)).varint(data.registry_index("minecraft:damage_type", "minecraft:generic").unwrap_or(0) as i32).varint(0).varint(0).bool(false);
            jp.send(w);
        }
        jp.health_sent = cur;
        let mut w = pk!(data, "CLIENTBOUND_SET_HEALTH");
        w.f32(cur.0).varint(cur.1).f32(cur.2);
        jp.send(w);
    }
    if s.dead && !jp.dead_sent && jp.death_msg.is_none() && jp.dead_wait < 3 {
        jp.dead_wait += 1;
    } else if s.dead && !jp.dead_sent {
        jp.dead_sent = true;
        jp.dead_wait = 0;
        let mut w = pk!(data, "CLIENTBOUND_PLAYER_COMBAT_KILL");
        w.varint(super::ents::eid(s.runtime_id));
        match jp.death_msg.take() {
            Some(m) => m.write(&mut w.0),
            None => Nbt::Str(String::new()).write(&mut w.0),
        }
        jp.send(w);
    }
    if !s.dead {
        jp.dead_sent = false;
    }
    let (lv, prog) = s.body.level();
    if (lv, prog) != jp.xp_sent {
        jp.xp_sent = (lv, prog);
        let mut w = pk!(data, "CLIENTBOUND_SET_EXPERIENCE");
        w.f32(prog.clamp(0.0, 1.0)).varint(lv).varint(s.body.xp_total());
        jp.send(w);
    }
    let _ = shared;
}

fn sync_inventory(jp: &mut JP, s: &Session, shared: &Shared, data: &JavaData) {
    // 入れ物を開いた・閉じた（ゲームの状態 s.container と s.inv.opened から）
    let open_now = s.container.filter(|c| s.inv.opened.is_some() || c.ty == CRAFT || c.ty == super::lectern::KIND || super::station::spec(c.ty).is_some()).map(|c| c.window).or_else(|| s.trading.as_ref().map(|t| t.window)).or_else(|| s.entity_inv.filter(|_| s.inv.opened.is_some()).map(|e| e.1));
    match (&jp.win, open_now) {
        (Some(w), Some(b)) if w.bedrock == b => {}
        (_, Some(b)) => {
            let size = s.inv.opened.as_ref().map(|v| v.len()).unwrap_or(0);
            let ent = s.entity_inv.filter(|e| e.1 == b && s.container.is_none());
            let kind = match (s.container, &s.trading) {
                _ if ent.is_some() && s.inv.horse => if size == 2 { MOUNT_HORSE } else if jp.llama_body.is_some() { MOUNT_LLAMA } else { MOUNT_CHEST },
                _ if ent.is_some() => ENT_BOX,
                (None, Some(_)) => super::station::TRADE,
                (c, _) => c.map(|c| c.ty).unwrap_or(0),
            };
            // 馬の仲間は MOUNT_SCREEN_OPEN（窓・箱の列の数・エンティティ）。欄は 0 鞍・1 体の鎧・2〜 箱（列×3）
            let mut mount_open = false;
            if let (Some(e), true) = (ent, matches!(kind, MOUNT_HORSE | MOUNT_CHEST | MOUNT_LLAMA)) {
                let cols = if kind == MOUNT_HORSE { 0 } else { size.saturating_sub(1) / 3 };
                let id = (jp.win.as_ref().map(|w| w.id).unwrap_or(0) % 100) + 1;
                let mut w = pk!(data, "CLIENTBOUND_MOUNT_SCREEN_OPEN");
                w.varint(id as i32).varint(cols as i32).i32(e.0 as i32);
                jp.send(w);
                jp.win = Some(Win { id, bedrock: b, size: 2 + cols * 3, kind });
                jp.craft_key = u64::MAX;
                jp.station.reset();
                send_window_content(jp, s, shared, data);
                mount_open = true;
            }
            // MenuType の番号（26.3 の jar の登録順）と題
            let st = super::station::spec(kind);
            let size = st.as_ref().map(|x| x.size()).unwrap_or(if kind == super::lectern::KIND { 1 } else { size });
            let menu: Option<(i32, &str)> = match (kind, size) {
                _ if st.is_some() => st.as_ref().map(|x| (x.menu, x.title)),
                (super::lectern::KIND, _) => Some((super::lectern::MENU, "container.lectern")),
                (CRAFT, _) => Some((12, "container.crafting")),
                (2, 3) => Some((14, "container.furnace")),
                (27, 3) => Some((10, "container.blast_furnace")),
                (28, 3) => Some((22, "container.smoker")),
                (4, 5) => Some((11, "container.brewing")),
                (CRAFTER, 9) => Some((7, "container.crafter")),
                (6, 9) => Some((6, "container.dispenser")),
                (7, 9) => Some((6, "container.dropper")),
                (_, 5) => Some((16, "container.hopper")),
                (_, 9) => Some((0, "container.chest")),
                (_, 18) => Some((1, "container.chest")),
                (_, 27) => Some((2, "container.chest")),
                (_, 36) => Some((3, "container.chest")),
                (_, 45) => Some((4, "container.chest")),
                (_, 54) => Some((5, "container.chestDouble")),
                _ => None,
            };
            let id = (jp.win.as_ref().map(|w| w.id).unwrap_or(0) % 100) + 1;
            match menu.filter(|_| !mount_open) {
                _ if mount_open => {}
                Some((m, title)) => {
                    let mut w = pk!(data, "CLIENTBOUND_OPEN_SCREEN");
                    w.varint(id as i32).varint(m);
                    codec::translate(title, &[]).write(&mut w.0);
                    jp.send(w);
                    jp.win = Some(Win { id, bedrock: b, size: if kind == CRAFT { 10 } else { size }, kind });
                    jp.craft_key = u64::MAX;
                    jp.station.reset();
                    send_window_content(jp, s, shared, data);
                    if is_smelter_kind(kind) {
                        // 焼き上がりまでの全体（かまど 200・溶鉱炉と燻製器 100。blocks/entity.rs と同じ）
                        set_data(jp, data, id, 3, if kind == 2 { 200 } else { 100 });
                    }
                }
                None => {
                    // 窓の形が無い入れ物（かまどなど）は後の段階
                    jp.win = None;
                }
            }
        }
        (Some(w), None) => {
            let mut wr = pk!(data, "CLIENTBOUND_CONTAINER_CLOSE");
            wr.varint(w.id as i32);
            jp.send(wr);
            jp.win = None;
        }
        (None, None) => {}
    }
    // 村人との取引の一覧（開いたとき・回数が変わったとき）
    if let Some(w) = jp.win.as_ref().filter(|w| w.kind == super::station::TRADE) {
        let k = super::station::offers_key(s);
        if k != jp.station.offers_key {
            jp.station.offers_key = k;
            if let Some(p) = super::station::offers_packet(data, shared, s, w.id) {
                jp.send(p);
            }
        }
    }
    // クラフターの止めた場所（開いたとき・変わったとき）
    if let Some(id) = jp.win.as_ref().filter(|w| w.kind == CRAFTER).map(|w| w.id) {
        let off = crafter_off(s, shared);
        let prev = jp.station.crafter_off.unwrap_or(0);
        if jp.station.crafter_off != Some(off) {
            for i in 0..9 {
                if (off ^ prev) >> i & 1 == 1 {
                    set_data(jp, data, id, i, (off >> i & 1) as i32);
                }
            }
            jp.station.crafter_off = Some(off);
        }
        // 信号が入っている（9 番。画面の矢印が赤くなる）
        let on = crafter_powered(s, shared);
        if jp.station.crafter_on != Some(on) {
            jp.station.crafter_on = Some(on);
            set_data(jp, data, id, 9, on as i32);
        }
    }
    // 書見台のページ（property 0。lectern.rs）
    if let Some(id) = jp.win.as_ref().filter(|w| w.kind == super::lectern::KIND).map(|w| w.id) {
        let page = super::lectern::book(s, shared).map(|b| b.1);
        if page.is_some() && page != jp.station.page {
            jp.station.page = page;
            set_data(jp, data, id, 0, page.unwrap_or(0));
        }
    }
    // かまど・醸造台の進み（統合版の ContainerSetData → Java の ContainerSetData）
    for (bw, k, v) in std::mem::take(&mut jp.wdata) {
        let Some(w) = jp.win.as_ref().filter(|w| w.bedrock == bw) else { continue };
        let (id, kind) = (w.id, w.kind);
        // かまど: 統合版 0 焼き・1 燃料の残り・2 燃料の全体 → Java 2・0・1。醸造台: 0 醸造の残り・1 燃料 → Java 0・1
        let jk = match (is_smelter_kind(kind), kind == 4, k) {
            (true, _, 0) => Some(2),
            (true, _, 1) => Some(0),
            (true, _, 2) => Some(1),
            (_, true, 0) => Some(0),
            (_, true, 1) => Some(1),
            _ => None,
        };
        if let Some(jk) = jk {
            set_data(jp, data, id, jk, v);
        }
    }
    // 自分の持ち物（窓 0。開いている窓があってもこちらへ送るとクライアントが持ち物の部分を直す）
    let mut changed = vec![];
    // フォームのチェストの画面の間は送らない（下の段＝持ち物の欄を隠している。閉じたら gui_out の resync で送り直す）
    let gui_open = super::gui::is_open(&jp.uuid);
    for j in (1..46usize).filter(|_| !gui_open) {
        let st = inv_slot(j).and_then(|(inv, i)| s.inv.get(inv, i));
        // 中身（バンドル・名前など NBT）だけが変わったときも送る: 置き直すと stack_id が変わる
        let raw = equip_raw(&[st]) ^ st.map(|x| (x.stack_id as u32 as u64).rotate_left(29)).unwrap_or(0);
        if jp.inv_raw[j] == raw {
            continue;
        }
        jp.inv_raw[j] = raw;
        let it = jitem(data, shared, st);
        if jp.inv_sent[j] != it {
            jp.inv_sent[j] = it;
            changed.push((j, it));
        }
    }
    for (j, it) in changed {
        jp.state_id = jp.state_id.wrapping_add(1);
        let mut w = pk!(data, "CLIENTBOUND_CONTAINER_SET_SLOT");
        w.varint(0).varint(jp.state_id).i16(j as i16);
        write_slot(&mut w, it);
        jp.send(w);
    }
    if let Some(win) = &jp.win {
        // 入れ物の中身（ほかの人が変えたときも）: 毎 tick 全部を比べるのは大きいので、窓の中身を 5 tick ごと
        if s.tick % 5 == 0 {
            let _ = win;
            send_window_content(jp, s, shared, data);
        }
    }
    // クラフトの結果（並びが変わったときだけレシピを引く）
    let gw = grid_w(jp);
    let mut refs: [Option<&Stack>; 9] = [None; 9];
    for (i, r) in refs.iter_mut().enumerate().take(gw * gw) {
        *r = s.inv.get(Inv::Ui, grid_ui(gw, i));
    }
    let key = equip_raw(&refs[..gw * gw]) ^ gw as u64;
    if key != jp.craft_key {
        jp.craft_key = key;
        let g = grid(s, gw);
        let res = super::craft::find(&shared.tables, super::data::get(), &g, gw).and_then(|r| {
            let mut o = r.outputs.first()?.clone();
            // シュルカーボックス・バンドルの染め直しは中身ごと見せる
            if shared.tables.recipes.iter().any(|(n, x)| std::ptr::eq(x, r) && shared.tables.user_data_recipes.contains(n)) {
                crate::game::craft_special::carry_user_data(&shared.tables, &special_cells(s, gw), &mut o);
            }
            jitem(data, shared, Some(&o))
        });
        // 表に無い特別な物（game/craft_special.rs）
        let res = res.or_else(|| craft_special_preview(s, shared, gw).and_then(|o| jitem(data, shared, Some(&o))));
        let win = if gw == 3 { jp.win.as_ref().map(|w| w.id as i32).unwrap_or(0) } else { 0 };
        jp.craft_sent = res;
        jp.state_id = jp.state_id.wrapping_add(1);
        let mut w = pk!(data, "CLIENTBOUND_CONTAINER_SET_SLOT");
        w.varint(win).varint(jp.state_id).i16(0);
        write_slot(&mut w, res);
        jp.send(w);
    }
    let cur = jitem(data, shared, jp.cursor.as_ref());
    if cur != jp.cursor_sent {
        jp.cursor_sent = cur;
        let mut w = pk!(data, "CLIENTBOUND_SET_CURSOR_ITEM");
        write_slot(&mut w, cur);
        jp.send(w);
    }
    if s.inv.held_slot != jp.held_sent {
        jp.held_sent = s.inv.held_slot;
        let mut w = pk!(data, "CLIENTBOUND_SET_HELD_SLOT");
        w.varint(s.inv.held_slot as i32);
        jp.send(w);
    }
}

fn set_data(jp: &JP, data: &JavaData, win: u8, key: i16, v: i32) {
    let mut w = pk!(data, "CLIENTBOUND_CONTAINER_SET_DATA");
    w.varint(win as i32).i16(key).i16(v.clamp(i16::MIN as i32, i16::MAX as i32) as i16);
    jp.send(w);
}

fn send_window_content(jp: &mut JP, s: &Session, shared: &Shared, data: &JavaData) {
    // クラフターは持ち物の後ろ（45 番）に結果の見本が付く（CrafterMenu: 0〜8 並び・9〜44 持ち物・45 見本）
    let preview = if jp.win.as_ref().is_some_and(|w| w.kind == CRAFTER) { Some(crafter_preview(&mut jp.station, s, shared)) } else { None };
    let Some(win) = &jp.win else { return };
    let mut w = pk!(data, "CLIENTBOUND_CONTAINER_SET_CONTENT");
    jp.state_id = jp.state_id.wrapping_add(1);
    w.varint(win.id as i32).varint(jp.state_id).varint((win.size + 36 + preview.is_some() as usize) as i32);
    for i in 0..win.size {
        if win.kind == MOUNT_LLAMA && i == 1 {
            // ラマの体の場所: 着けているじゅうたん（空で送ると、クライアントのラマからじゅうたんが消えて見える）
            write_slot(&mut w, jitem(data, shared, jp.llama_body.as_ref().and_then(|b| b.as_ref())));
            continue;
        }
        if win.kind == CRAFT && i == 0 {
            // 出来上がり（並びから出した結果。空で送ると 5 tick ごとに消えて見える）
            write_slot(&mut w, jp.craft_sent);
            continue;
        }
        if win.kind == super::lectern::KIND {
            write_slot(&mut w, jitem(data, shared, super::lectern::book(s, shared).map(|b| b.0).as_ref()));
            continue;
        }
        if let Some(u) = super::station::ui_of(win.kind, i) {
            let st = match u {
                Some(u) => s.inv.get(Inv::Ui, u),
                None => jp.station.out.as_ref(),
            };
            write_slot(&mut w, jitem(data, shared, st));
            continue;
        }
        let st = match (win.kind, i) {
            (CRAFT, 0) => None,
            (CRAFT, i) => s.inv.get(Inv::Ui, grid_ui(3, i - 1)),
            _ => s.inv.get(Inv::Opened, win.map(i)),
        };
        write_slot(&mut w, jitem(data, shared, st));
    }
    for i in (9..36).chain(0..9) {
        write_slot(&mut w, jitem(data, shared, s.inv.get(Inv::Main, i)));
    }
    if let Some(p) = &preview {
        write_slot(&mut w, jitem(data, shared, p.as_ref()));
    }
    write_slot(&mut w, jitem(data, shared, jp.cursor.as_ref()));
    jp.send(w);
}

/// その tick の人の一覧（全員で 1 回だけ作る）
pub(crate) struct Roster {
    pub present: super::fast::FastSet<[u8; 16]>,
    pub key: u64,
    /// 乗り物 → 乗っている人（ride.rs）
    pub riders: super::fast::FastMap<u64, Vec<i32>>,
}

impl Roster {
    pub fn new(sessions: &HashMap<ConnId, Session>) -> Roster {
        let present: super::fast::FastSet<[u8; 16]> = sessions.values().filter(|o| o.state == State::InGame).map(|o| o.uuid).collect();
        let mut key = present.len() as u64;
        for u in &present {
            key = key.wrapping_add(u64::from_le_bytes(u[0..8].try_into().unwrap()) ^ u64::from_le_bytes(u[8..16].try_into().unwrap()).rotate_left(17));
        }
        super::cmds::names_for(key, sessions);
        Roster { present, key, riders: super::ride::riders(sessions) }
    }
}

/// 持ち物の手・防具の生の値（変わったときだけ Java の番号に直す）
pub(crate) fn equip_raw(st: &[Option<&Stack>]) -> u64 {
    let mut h: u64 = 1469598103934665603;
    for x in st {
        let v = x.map(|s| (s.id as u16 as u64) << 40 | (s.meta as u64 & 0xffff) << 8 | s.count as u64).unwrap_or(0);
        h = (h ^ v).wrapping_mul(1099511628211);
    }
    h
}

fn send(tx: &Sender<WCmd>, w: W) {
    let _ = tx.send(WCmd::Pkt(w.finish()));
}
