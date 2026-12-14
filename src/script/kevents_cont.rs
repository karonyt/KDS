//! karo だけのイベント: 容器・ホッパー（担当 B）。番号は kevents.rs の kev! の B の節、JS は js/api/99-karo.js の B の節、
//! 一覧は docs/karo-events.md の B の節。
//!
//! - `containerOpen`（before・after）: 入れ物・作業ブロックの画面を開く（blocks/mod.rs の use_on・mobs/ride.rs の interact_inventory）。
//!   before はブロックの錠（BlockWorld）を外して呼ぶ（JS が入れ物の中身を読めるように）。
//! - `containerItemMove`（before・after）: 持ち物の画面の中で物を動かす。統合版は ItemStackRequest の Take・Place・Swap・Drop・Destroy
//!   （session.rs の run_requests）、Java はクリックの前後の差（java/play.rs の SERVERBOUND_CONTAINER_CLICK）。
//!   止めたら、統合版は要求を丸ごと断り（ItemStackResponse の失敗）持ち物を送り直す。Java はクリックの前へ戻して送り直す。
//! - `hopperItemMove`（before・after）: ホッパー・ドロッパー・ディスペンサー（前へ落とす）の物の動き（blocks/hopper.rs・dispense.rs）。
//!   ホッパーは数が多いので、subscribe の `regionIds` を Rust でも見て、karo.regions の範囲の中のホッパーだけ JS を呼ぶ。
//!
//! 費用: どれも最初に購読のビット（kevents::wants）を見るだけ。購読が無ければ JSON も作らない。

use super::events::{bdesc, idesc, mdesc, pdesc};
use super::kevents::{self as kv, K};
use crate::game::blocks::place::Ctx;
use crate::game::blocks::BlockWorld;
use crate::game::inventory::{cid, inv_of, Action, Inv, Request, Slot, HORSE_EQUIP};
use crate::game::items::Stack;
use crate::game::mobs::Mob;
use crate::game::session::{Event, Session, Shared};
use crate::nethernet::server::ConnId;
use serde_json::{json, Value as J};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::MutexGuard;

type P = [i32; 3];

/// subscribe の options（N.k_cont_opts。99-karo.js の B の節が購読のたびに全部の購読から作り直す）
#[derive(Default)]
struct Opts {
    /// hopperItemMove: この範囲の中のホッパーだけ（None なら全部）
    hop_regions: Option<Vec<String>>,
    /// hopperItemMove: 行き先（to）がこの種類のブロックのときだけ（None なら全部）。`*` を含めば「何文字でも」（例 `mc:furniture_*_refrigerator`）
    hop_to: Option<Vec<String>>,
    /// containerItemMove: 持ち物の中だけの動き（入れ物・作業ブロックの場所に触れない）も出す
    move_player: bool,
}

thread_local! {
    static OPTS: RefCell<Opts> = RefCell::new(Opts::default());
}

/// N.k_cont_opts: `{ hopperRegionIds: null | [...], hopperToBlockTypes: null | [...], includePlayerInventory }`
pub(crate) fn set_opts(j: &str) {
    let j: J = serde_json::from_str(j).unwrap_or(J::Null);
    let list = |k: &str| j[k].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect::<Vec<_>>());
    let hop_regions = list("hopperRegionIds");
    let hop_to = list("hopperToBlockTypes");
    let move_player = j["includePlayerInventory"].as_bool().unwrap_or(false);
    OPTS.with(|o| *o.borrow_mut() = Opts { hop_regions, hop_to, move_player });
}

/// `*` を「何文字でも」とみなして比べる（`*` が無ければ同じ文字か）
fn glob(pat: &str, s: &str) -> bool {
    let Some((head, rest)) = pat.split_once('*') else { return pat == s };
    if !s.starts_with(head) {
        return false;
    }
    let mut t = &s[head.len()..];
    let parts: Vec<&str> = rest.split('*').collect();
    for (i, part) in parts.iter().enumerate() {
        if i == parts.len() - 1 {
            return t.ends_with(part);
        }
        match t.find(part) {
            Some(k) => t = &t[k + part.len()..],
            None => return false,
        }
    }
    true
}

/// hopperToBlockTypes の中の種類か（指定が無ければ true）
fn to_type_ok(name: &str) -> bool {
    OPTS.with(|o| match &o.borrow().hop_to {
        None => true,
        Some(ts) => ts.iter().any(|t| glob(t, name)),
    })
}

fn block_name(shared: &Shared, rid: u32) -> &str {
    shared.blocks.by_hash(super::host::view_rid(shared, rid)).map(|b| b.name.as_str()).unwrap_or("minecraft:air")
}

/// before を呼び、止められなければ after も積む。止めたら true
fn emit(b: K, a: K, ev: J) -> bool {
    if kv::wants(b) {
        let r = kv::before(b, ev.clone());
        if kv::cancelled(&r) {
            return true;
        }
    }
    if kv::wants(a) {
        kv::after(a, ev);
    }
    false
}

// ---- containerOpen ----

/// 上がふさがっていて開かない（チェスト・エンダーチェスト。blocks/mod.rs の activate と同じ）
fn blocked(c: &Ctx, p: P) -> bool {
    let above = c.get(crate::game::blocks::place::side(p, 1));
    !c.is_air(above) && c.shared.tables.blocks.get(&above).map(|b| b.diffuse.unwrap_or(15) > 2).unwrap_or(true)
}

/// 触ると画面が開くブロックか（blocks/mod.rs の activate の入れ物・作業ブロックの並びと同じ）
pub(crate) fn opens(c: &Ctx, p: P, rid: u32) -> bool {
    let n = c.name(rid);
    match n {
        "anvil" | "chipped_anvil" | "damaged_anvil" | "enchanting_table" | "grindstone" | "smithing_table" | "stonecutter_block" | "loom" | "cartography_table" | "beacon" | "crafting_table" => true,
        "ender_chest" => !blocked(c, p),
        _ if c.shared.tables.workbenches.contains(n) => true,
        _ => match crate::game::blocks::entity::be_id(n) {
            Some("Chest") => !blocked(c, p),
            Some(_) => true,
            None => false,
        },
    }
}

/// ブロックを触って開く前（blocks/mod.rs の use_on。activate の直前）。止めたら None。
/// 止めなければ Some(前からそこを開いていたか)（block_open_after に渡す）。JS を呼ぶ間はブロックの錠を外す。
pub fn block_open_before<'s>(c: &Ctx<'s>, bw: &mut Option<MutexGuard<'s, BlockWorld>>, sessions: &HashMap<ConnId, Session>, id: ConnId, pos: P, rid: u32) -> Option<bool> {
    if !kv::wants_any(&[K::CONT_OPEN_B, K::CONT_OPEN]) {
        return Some(false);
    }
    let Some(s) = sessions.get(&id) else { return Some(false) };
    let was = s.container.is_some_and(|r| r.pos == pos);
    if !kv::wants(K::CONT_OPEN_B) || was || !opens(c, pos, rid) {
        return Some(was);
    }
    let ev = json!({ "player": pdesc(s), "block": bdesc(c.shared, s.dim, pos, rid) });
    *bw = None;
    let stop = kv::cancelled(&kv::before(K::CONT_OPEN_B, ev));
    *bw = Some(c.shared.bw().lock().unwrap());
    (!stop).then_some(was)
}

/// 開いた（use_on の activate が true を返した後）。新しくそこを開いていれば after
pub fn block_open_after(c: &Ctx, sessions: &HashMap<ConnId, Session>, id: ConnId, pos: P, rid: u32, was: bool) {
    if !kv::wants(K::CONT_OPEN) || was {
        return;
    }
    let Some(s) = sessions.get(&id) else { return };
    if s.container.is_some_and(|r| r.pos == pos) && opens(c, pos, rid) {
        kv::after(K::CONT_OPEN, json!({ "player": pdesc(s), "block": bdesc(c.shared, s.dim, pos, rid) }));
    }
}

/// モブの持ち物（馬・ロバ・ラマ・チェスト付きトロッコ・ホッパー付きトロッコ・チェスト付きボート）を開く前。止めたら true
pub fn entity_open_before(s: &Session, m: &Mob) -> bool {
    kv::wants(K::CONT_OPEN_B) && kv::cancelled(&kv::before(K::CONT_OPEN_B, json!({ "player": pdesc(s), "e": mdesc(m) })))
}

/// モブの持ち物を開いた
pub fn entity_open_after(s: &Session, m: &Mob) {
    if kv::wants(K::CONT_OPEN) {
        kv::after(K::CONT_OPEN, json!({ "player": pdesc(s), "e": mdesc(m) }));
    }
}

// ---- containerItemMove ----

/// 開いている入れ物（ブロックなら block・モブなら e）。開いていなければ空
fn opened(s: &Session, shared: &Shared) -> serde_json::Map<String, J> {
    let mut m = serde_json::Map::new();
    if let Some(r) = s.container {
        let _d = crate::game::dim::enter(s.dim);
        m.insert("block".into(), super::events::bdesc_at(shared, r.pos));
    } else if let Some((rid, _)) = s.entity_inv {
        m.insert("e".into(), json!({ "id": rid.to_string(), "p": 0 }));
    }
    m
}

/// 場所の種類（JS の from.type・to.type）
fn kind_of(inv: Inv) -> &'static str {
    match inv {
        Inv::Main => "inventory",
        Inv::Armor => "armor",
        Inv::Offhand => "offhand",
        Inv::Ui => "ui",
        Inv::Opened | Inv::Ender => "container",
        Inv::Bundle(_) => "bundle",
    }
}

/// 入れ物・作業ブロックの場所に触れるか（触れない動きは includePlayerInventory の購読があるときだけ出す）
fn touches(t: &str) -> bool {
    matches!(t, "container" | "ui")
}

fn move_ev(s: &Session, shared: &Shared, ctx: &serde_json::Map<String, J>, from: (&str, Option<usize>), to: (&str, Option<usize>), item: &Stack, n: u8) -> J {
    let mut it = item.clone();
    it.count = n;
    let mut ev = ctx.clone();
    ev.insert("player".into(), pdesc(s));
    ev.insert("from".into(), json!({ "t": from.0, "s": from.1 }));
    ev.insert("to".into(), json!({ "t": to.0, "s": to.1 }));
    ev.insert("item".into(), idesc(shared, Some(&it)));
    ev.insert("n".into(), json!(n));
    J::Object(ev)
}

/// 統合版の要求の 1 か所（入れ物 → 持ち物の場所）
fn slot_inv(s: &Session, sl: &Slot) -> Option<Inv> {
    if sl.container == crate::game::bundle::CONTAINER {
        return sl.dyn_id.map(Inv::Bundle);
    }
    if sl.container == HORSE_EQUIP && s.inv.horse {
        return Some(Inv::Opened);
    }
    inv_of(sl.container)
}

fn slot_kind(s: &Session, sl: &Slot) -> &'static str {
    match sl.container {
        cid::CURSOR => "cursor",
        _ => slot_inv(s, sl).map(kind_of).unwrap_or("ui"),
    }
}

/// 要求を読んだ結果（moves_after へ渡す）
pub struct Moves {
    /// 止めた要求の番号
    cancelled: Vec<i32>,
    /// 止めなかった要求の after
    afters: Vec<J>,
}

impl Moves {
    /// 止めた要求を除いた並び（止めた物が無ければ None = そのまま）
    pub fn kept(&self, reqs: &[Request]) -> Option<Vec<Request>> {
        (!self.cancelled.is_empty()).then(|| reqs.iter().filter(|r| !self.cancelled.contains(&r.id)).cloned().collect())
    }
}

/// 統合版の ItemStackRequest を処理する前（session.rs の run_requests）。購読が無ければ None
pub fn moves_before(s: &Session, shared: &Shared, reqs: &[Request]) -> Option<Moves> {
    if !kv::wants_any(&[K::ITEM_MOVE_B, K::ITEM_MOVE]) {
        return None;
    }
    let player_too = OPTS.with(|o| o.borrow().move_player);
    let t = &shared.tables;
    let mut ctx: Option<serde_json::Map<String, J>> = None;
    let mut out = Moves { cancelled: vec![], afters: vec![] };
    for req in reqs {
        // 同じ要求の中の前の動きを写しで進める（あとの動きの「何を」を合わせる）
        let mut over: HashMap<(u8, Option<u32>, u8), Option<Stack>> = HashMap::new();
        let get = |over: &HashMap<(u8, Option<u32>, u8), Option<Stack>>, sl: &Slot| -> Option<Stack> {
            match over.get(&(sl.container, sl.dyn_id, sl.slot)) {
                Some(x) => x.clone(),
                None => slot_inv(s, sl).and_then(|inv| s.inv.get_owned(inv, sl.slot as usize, t)),
            }
        };
        let key = |sl: &Slot| (sl.container, sl.dyn_id, sl.slot);
        // (from, to, 物, 数)
        let mut mv: Vec<((&str, Option<usize>), (&str, Option<usize>), Stack, u8)> = vec![];
        for a in &req.actions {
            match a {
                Action::Take { count, src, dst } | Action::Place { count, src, dst } => {
                    let Some(x) = get(&over, src) else { continue };
                    let n = (*count).min(x.count);
                    mv.push(((slot_kind(s, src), Some(src.slot as usize)), (slot_kind(s, dst), Some(dst.slot as usize)), x.clone(), n));
                    let mut rest = x.clone();
                    rest.count -= n;
                    let mut to = get(&over, dst).unwrap_or_else(|| {
                        let mut e = x.clone();
                        e.count = 0;
                        e
                    });
                    to.count = to.count.saturating_add(n);
                    over.insert(key(src), (rest.count > 0).then_some(rest));
                    over.insert(key(dst), Some(to));
                }
                Action::Swap { src, dst } => {
                    let (x, y) = (get(&over, src), get(&over, dst));
                    let (a, b) = ((slot_kind(s, src), Some(src.slot as usize)), (slot_kind(s, dst), Some(dst.slot as usize)));
                    if let Some(x) = &x {
                        mv.push((a, b, x.clone(), x.count));
                    }
                    if let Some(y) = &y {
                        mv.push((b, a, y.clone(), y.count));
                    }
                    over.insert(key(src), y);
                    over.insert(key(dst), x);
                }
                Action::Drop { count, src, .. } | Action::Destroy { count, src } => {
                    let Some(x) = get(&over, src) else { continue };
                    let n = (*count).min(x.count);
                    let to = if matches!(a, Action::Drop { .. }) { "drop" } else { "destroy" };
                    mv.push(((slot_kind(s, src), Some(src.slot as usize)), (to, None), x.clone(), n));
                    let mut rest = x;
                    rest.count -= n;
                    over.insert(key(src), (rest.count > 0).then_some(rest));
                }
                _ => {}
            }
        }
        let mut evs = vec![];
        for (from, to, it, n) in mv {
            if n == 0 || !(player_too || touches(from.0) || touches(to.0)) {
                continue;
            }
            let c = ctx.get_or_insert_with(|| opened(s, shared));
            evs.push(move_ev(s, shared, c, from, to, &it, n));
        }
        let mut stop = false;
        if kv::wants(K::ITEM_MOVE_B) {
            for ev in &evs {
                if kv::cancelled(&kv::before(K::ITEM_MOVE_B, ev.clone())) {
                    stop = true;
                    break;
                }
            }
        }
        if stop {
            out.cancelled.push(req.id);
        } else if kv::wants(K::ITEM_MOVE) {
            out.afters.extend(evs);
        }
    }
    Some(out)
}

/// 要求を処理した後（run_requests の handle_at の直後・送り直す前）。止めた要求へ失敗を返し、送り直させる。
/// どれかの要求が失敗した（inv.rejected）ときは、どの要求が通ったか分からないので after は出さない。
pub fn moves_after(s: &mut Session, m: Moves) {
    let failed = s.inv.rejected;
    if !m.cancelled.is_empty() {
        // ItemStackResponse（148）: 失敗（status 1）
        s.queue(crate::proto::packets::packet(148, |w| {
            w.varu32(m.cancelled.len() as u32);
            for id in &m.cancelled {
                w.u8(1).vari32(*id).bool(false);
            }
        }));
        s.inv.rejected = true;
    }
    if !failed {
        for ev in m.afters {
            kv::after(K::ITEM_MOVE, ev);
        }
    }
}

// ---- Java のクリック ----

/// クリックの前の写し（java/play.rs）
pub struct JavaSnap {
    main: Vec<Option<Stack>>,
    armor: Vec<Option<Stack>>,
    offhand: Vec<Option<Stack>>,
    ui: Vec<Option<Stack>>,
    opened: Option<Vec<Option<Stack>>>,
    cursor: Option<Stack>,
    nev: usize,
}

/// クリックの前（購読が無ければ None）
pub fn java_snap(s: &Session, cursor: &Option<Stack>) -> Option<JavaSnap> {
    if !kv::wants_any(&[K::ITEM_MOVE_B, K::ITEM_MOVE]) {
        return None;
    }
    Some(JavaSnap { main: s.inv.main.clone(), armor: s.inv.armor.clone(), offhand: s.inv.offhand.clone(), ui: s.inv.ui.clone(), opened: s.inv.opened.clone(), cursor: cursor.clone(), nev: s.events.len() })
}

/// クリックの後: 前後の差を「どこからどこへ何個」に直して出す。止めたら持ち物と手の物をクリックの前へ戻して true（呼んだ側が送り直す）
pub fn java_check(s: &mut Session, shared: &Shared, cursor: &mut Option<Stack>, snap: JavaSnap) -> bool {
    // 減った所・増えた所（場所の種類・番号・物・数）
    let mut dec: Vec<((&str, Option<usize>), Stack, u8)> = vec![];
    let mut inc: Vec<((&str, Option<usize>), Stack, u8)> = vec![];
    let mut diff = |at: (&'static str, Option<usize>), b: Option<&Stack>, a: Option<&Stack>| {
        let b = b.filter(|x| !x.is_empty());
        let a = a.filter(|x| !x.is_empty());
        match (b, a) {
            (Some(x), Some(y)) if x.same_kind(y) => {
                if y.count < x.count {
                    dec.push((at, x.clone(), x.count - y.count));
                } else if y.count > x.count {
                    inc.push((at, y.clone(), y.count - x.count));
                }
            }
            (b, a) => {
                if let Some(x) = b {
                    dec.push((at, x.clone(), x.count));
                }
                if let Some(y) = a {
                    inc.push((at, y.clone(), y.count));
                }
            }
        }
    };
    let lists: [(&'static str, &Vec<Option<Stack>>, &Vec<Option<Stack>>); 4] = [("inventory", &snap.main, &s.inv.main), ("armor", &snap.armor, &s.inv.armor), ("offhand", &snap.offhand, &s.inv.offhand), ("ui", &snap.ui, &s.inv.ui)];
    for (k, b, a) in lists {
        for i in 0..b.len().max(a.len()) {
            diff((k, Some(i)), b.get(i).and_then(|x| x.as_ref()), a.get(i).and_then(|x| x.as_ref()));
        }
    }
    if let (Some(b), Some(a)) = (&snap.opened, &s.inv.opened) {
        for i in 0..b.len().max(a.len()) {
            diff(("container", Some(i)), b.get(i).and_then(|x| x.as_ref()), a.get(i).and_then(|x| x.as_ref()));
        }
    }
    diff(("cursor", Some(0)), snap.cursor.as_ref(), cursor.as_ref());
    for e in s.events.iter().skip(snap.nev) {
        if let Event::Drop(v) = e {
            for st in v {
                inc.push((("drop", None), st.clone(), st.count));
            }
        }
    }
    // 同じ物どうしを組にする（減った所 → 増えた所）
    let player_too = OPTS.with(|o| o.borrow().move_player);
    let ctx = opened(s, shared);
    let mut evs = vec![];
    for (from, it, mut left) in dec {
        for (to, y, room) in inc.iter_mut() {
            if left == 0 {
                break;
            }
            if *room == 0 || !y.same_kind(&it) {
                continue;
            }
            let n = left.min(*room);
            left -= n;
            *room -= n;
            if player_too || touches(from.0) || touches(to.0) {
                evs.push(move_ev(s, shared, &ctx, from, *to, &it, n));
            }
        }
    }
    if kv::wants(K::ITEM_MOVE_B) {
        for ev in &evs {
            if kv::cancelled(&kv::before(K::ITEM_MOVE_B, ev.clone())) {
                s.inv.main = snap.main;
                s.inv.armor = snap.armor;
                s.inv.offhand = snap.offhand;
                s.inv.ui = snap.ui;
                s.inv.opened = snap.opened;
                *cursor = snap.cursor;
                s.events.truncate(snap.nev);
                return true;
            }
        }
    }
    if kv::wants(K::ITEM_MOVE) {
        for ev in evs {
            kv::after(K::ITEM_MOVE, ev);
        }
    }
    false
}

// ---- hopperItemMove ----

/// 1 つのホッパー（ドロッパー・ディスペンサー）の動きを出す準備。購読が無い・範囲の外なら作らない
pub struct Hop {
    dim: i32,
    p: P,
    rid: u32,
    regions: Vec<String>,
}

/// その位置のホッパーの動きを出すか（購読・範囲・行き先の種類で絞る。hopper.rs の run・dispense.rs の run の初めに 1 回）。
/// `fwd` は前のブロック（渡す先）。hopperToBlockTypes があれば、自分（吸う・取る先）も前も当たらないホッパーは何も作らない
pub fn hop_at(shared: &Shared, p: P, rid: u32, fwd: Option<u32>) -> Option<Hop> {
    if !kv::wants_any(&[K::HOP_MOVE_B, K::HOP_MOVE]) {
        return None;
    }
    if OPTS.with(|o| o.borrow().hop_to.is_some()) && !to_type_ok(block_name(shared, rid)) && !fwd.is_some_and(|f| to_type_ok(block_name(shared, f))) {
        return None;
    }
    let dim = crate::game::dim::current();
    let regions = if kv::any_regions() { kv::region_ids_at(dim, [p[0] as f64 + 0.5, p[1] as f64 + 0.5, p[2] as f64 + 0.5]) } else { vec![] };
    let ok = OPTS.with(|o| match &o.borrow().hop_regions {
        None => true,
        Some(ids) => regions.iter().any(|r| ids.contains(r)),
    });
    ok.then_some(Hop { dim, p, rid, regions })
}

/// 動きの端（from・to）: ブロック（slot は入れ物の場所。堆肥箱は無し）
pub fn at_block(shared: &Shared, dim: i32, q: P, rid: u32, slot: Option<usize>) -> J {
    json!({ "k": "block", "b": bdesc(shared, dim, q, rid), "s": slot })
}

/// 動きの端: モブ（トロッコ）の持ち物
pub fn at_entity(m: &Mob, slot: Option<usize>) -> J {
    json!({ "k": "entity", "e": mdesc(m), "s": slot })
}

/// 動きの端: 落ちている物
pub fn at_item(rid: u64, pos: [f32; 3], dim: i32) -> J {
    json!({ "k": "item", "e": { "id": rid.to_string(), "p": 0, "t": "minecraft:item", "l": pos, "d": dim } })
}

/// 動きの端: 前へ落とす（ドロッパー・ディスペンサー）
pub fn at_world() -> J {
    json!({ "k": "world" })
}

/// 入れた場所（前と後で違う最初の場所）
pub fn slot_diff(b: &[Option<Stack>], a: &[Option<Stack>]) -> Option<usize> {
    (0..a.len().max(b.len())).find(|&i| b.get(i).cloned().flatten() != a.get(i).cloned().flatten())
}

impl Hop {
    pub fn dim(&self) -> i32 {
        self.dim
    }
    /// このホッパー自身の場所
    pub fn me(&self, shared: &Shared, slot: Option<usize>) -> J {
        at_block(shared, self.dim, self.p, self.rid, slot)
    }
    fn ev(&self, shared: &Shared, from: J, to: J, item: &Stack, n: u8) -> J {
        let mut it = item.clone();
        it.count = n;
        json!({ "block": bdesc(shared, self.dim, self.p, self.rid), "from": from, "to": to, "item": idesc(shared, Some(&it)), "regions": self.regions })
    }
    /// 行き先が hopperToBlockTypes に当たるか（当たらなければ JSON を作らず JS も呼ばない）
    fn to_ok(to: &J) -> bool {
        OPTS.with(|o| o.borrow().hop_to.is_none()) || (to["k"] == "block" && to["b"]["t"].as_str().is_some_and(to_type_ok))
    }
    /// 出す（錠を持っていない所から。dispense.rs）。止めたら true
    pub fn emit(&self, shared: &Shared, from: J, to: J, item: &Stack, n: u8) -> bool {
        if !Self::to_ok(&to) {
            return false;
        }
        emit(K::HOP_MOVE_B, K::HOP_MOVE, self.ev(shared, from, to, item, n))
    }
    /// 出す（ブロックの錠を持っている所から。hopper.rs）。before の JS を呼ぶ間は錠を外す。止めたら true
    pub fn emit_locked<'a>(&self, bw: &mut Option<MutexGuard<'a, BlockWorld>>, shared: &'a Shared, from: J, to: J, item: &Stack, n: u8) -> bool {
        if !Self::to_ok(&to) {
            return false;
        }
        let ev = self.ev(shared, from, to, item, n);
        if !kv::wants(K::HOP_MOVE_B) {
            return emit(K::HOP_MOVE_B, K::HOP_MOVE, ev);
        }
        *bw = None;
        let stop = emit(K::HOP_MOVE_B, K::HOP_MOVE, ev);
        *bw = Some(shared.bw().lock().unwrap());
        stop
    }
}

#[cfg(test)]
mod glob_tests {
    use super::glob;
    #[test]
    fn globs() {
        assert!(glob("mc:furniture_*_refrigerator", "mc:furniture_white_refrigerator"));
        assert!(!glob("mc:furniture_*_refrigerator", "mc:furniture_white_wine_rack"));
        assert!(glob("mc:package_*", "mc:package_box"));
        assert!(glob("minecraft:chest", "minecraft:chest"));
        assert!(!glob("minecraft:chest", "minecraft:trapped_chest"));
        assert!(glob("*chest", "minecraft:trapped_chest"));
        assert!(glob("a*b*c", "a_x_b_y_c"));
        assert!(!glob("a*b*c", "a_x_c_y_b"));
    }
}
