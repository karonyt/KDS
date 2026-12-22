//! karo だけのイベント（担当 E・kev-work）: 取引・エンチャント・金床・砥石・かまどの取り出し・醸造・作業台・ベッド・落とす。
//! 番号は kevents.rs の kev! の E の節（W_…）、JS は js/api/99-karo.js の E の節、一覧は docs/karo-events.md。
//!
//! - 持ち物の要求（統合版の ItemStackRequest・Java の窓の操作から作った要求。java/station.rs）は、Session::run_requests が
//!   `req_ctx` で文脈（プレイヤー・開いているブロック・取引の相手）を先に JSON にし、inventory.rs の apply が結果を作った所で呼ぶ。
//!   before で止めたら要求ごと断る（持ち物は元に戻り、持ち物を丸ごと送り直す）。結果を書き換えたら、出来上がりの取り出しの数が
//!   クライアントの見込みと合わなくても通し、残りは持ち物へ入れて丸ごと送り直す（統合版の ItemStackResponse は種類を運ばない）。
//!   after は要求が通ったときだけ（`ReqCtx::commit`）。
//! - 購読が無ければ `req_ctx` は None（JSON も作らない）。各関数も wants を最初に見る。

use super::events::{bdesc_at, pdesc};
use super::kevents::{self, K};
use crate::game::items::{Stack, Tables};
use crate::game::session::{Session, Shared};
use serde_json::{json, Value as J};

/// 持ち物の要求で出す E のイベント
const REQ_KS: &[K] = &[
    K::W_TRADE_B,
    K::W_TRADE,
    K::W_ENCHANT_B,
    K::W_ENCHANT,
    K::W_ANVIL_B,
    K::W_ANVIL,
    K::W_GRIND_B,
    K::W_GRIND,
    K::W_FURNACE_B,
    K::W_FURNACE,
    K::W_CRAFT_B,
    K::W_DROP_B,
];

/// 止めたときの理由（inventory.rs の Err。ログに出る）
pub const CANCELLED: &str = "スクリプトが止めた（karo.beforeEvents）";

/// 持ち物の要求の間の文脈（StationCtx.kev）
pub struct ReqCtx {
    player: J,
    block: J,
    trader: J,
    /// この要求の中で before が結果を書き換えた
    pub rewrote: bool,
    /// 書き換えた（持ち物を丸ごと送り直す。run_requests が見る）
    pub resync: bool,
    /// 通ったら出す after
    pend: Vec<(K, J)>,
}

impl ReqCtx {
    /// 要求が通った: after を積む
    pub fn commit(&mut self) {
        for (k, j) in self.pend.drain(..) {
            kevents::after(k, j);
        }
        self.rewrote = false;
    }
    /// 要求を断った: after は出さない
    pub fn discard(&mut self) {
        self.pend.clear();
        self.rewrote = false;
    }
}

fn block_in(shared: &Shared, dim: i32, p: [i32; 3]) -> J {
    let _d = crate::game::dim::enter(dim);
    bdesc_at(shared, p)
}

fn it(t: &Tables, s: &Stack) -> J {
    super::host::events::item(t, s)
}

fn it_opt(t: &Tables, s: Option<&Stack>) -> J {
    s.filter(|x| !x.is_empty()).map(|s| it(t, s)).unwrap_or(J::Null)
}

/// run_requests から: E の物が 1 つでも購読されていれば文脈を作る（無ければ None・費用 0）
pub fn req_ctx(s: &Session, shared: &Shared) -> Option<Box<ReqCtx>> {
    if !kevents::wants_any(REQ_KS) {
        return None;
    }
    let block = s.container.map(|c| block_in(shared, s.dim, c.pos)).unwrap_or(J::Null);
    let trader = s.trading.as_ref().map(|t| json!({ "id": t.villager.to_string(), "p": 0 })).unwrap_or(J::Null);
    Some(Box::new(ReqCtx { player: pdesc(s), block, trader, rewrote: false, resync: false, pend: vec![] }))
}

/// before を呼ぶ。止めたら Err。返った JSON（書き換えた欄を読む）と、書き換えた結果
fn ask(kb: K, t: &Tables, ev: &J) -> Result<(Option<J>, Option<Stack>), String> {
    if !kevents::wants(kb) {
        return Ok((None, None));
    }
    let r = kevents::before(kb, ev.clone());
    if kevents::cancelled(&r) {
        return Err(CANCELLED.into());
    }
    let out = r.as_ref().and_then(|j| j.get("out")).filter(|j| j.is_object()).and_then(|j| super::host::events::item_from(t, j));
    Ok((r, out))
}

/// 結果のある作業（取引・エンチャント・金床・砥石・作業台）の共通: before → 書き換え → after を積む
fn work(c: &mut ReqCtx, kb: K, ka: Option<K>, t: &Tables, mut ev: J, result: &Stack, fix: impl FnOnce(&Option<J>, &mut Stack, &mut J)) -> Result<Option<Stack>, String> {
    let wa = ka.is_some_and(kevents::wants);
    if !kevents::wants(kb) && !wa {
        return Ok(None);
    }
    ev["player"] = c.player.clone();
    ev["result"] = it(t, result);
    let (r, out) = ask(kb, t, &ev)?;
    let mut fin = out.clone().unwrap_or_else(|| result.clone());
    let before = fin.clone();
    fix(&r, &mut fin, &mut ev);
    let changed = out.is_some() || fin != before;
    if changed {
        c.rewrote = true;
        c.resync = true;
    }
    if let (Some(ka), true) = (ka, wa) {
        ev["result"] = it(t, &fin);
        for k in ["out", "cancel", "_r0"] {
            if let Some(o) = ev.as_object_mut() {
                o.remove(k);
            }
        }
        c.pend.push((ka, ev));
    }
    Ok(changed.then_some(fin))
}

/// 村人・行商人との取引（inventory.rs の取引の CraftRecipe）。inputs は払う物（回数を掛けた数）
pub fn trade(c: &mut ReqCtx, t: &Tables, inputs: &[Stack], result: &Stack) -> Result<Option<Stack>, String> {
    if !kevents::wants_any(&[K::W_TRADE_B, K::W_TRADE]) {
        return Ok(None);
    }
    let ev = json!({ "entity": c.trader, "inputs": inputs.iter().map(|s| it(t, s)).collect::<Vec<_>>() });
    work(c, K::W_TRADE_B, Some(K::W_TRADE), t, ev, result, |_, _, _| {})
}

/// エンチャントテーブル（apply の enchant_table）。cost は使うレベル（ラピスの数）・need は要るレベル
pub fn enchant(c: &mut ReqCtx, t: &Tables, item: Option<&Stack>, result: &Stack, ench: &[(i32, i32)], cost: i32, need: i32) -> Result<Option<Stack>, String> {
    if !kevents::wants_any(&[K::W_ENCHANT_B, K::W_ENCHANT]) {
        return Ok(None);
    }
    let list: Vec<J> = ench.iter().map(|&(id, lv)| json!([crate::game::enchant::def(id).map(|d| d.name).unwrap_or("unknown"), lv])).collect();
    let ev = json!({ "block": c.block, "item": it_opt(t, item), "ench": list, "cost": cost, "need": need });
    work(c, K::W_ENCHANT_B, Some(K::W_ENCHANT), t, ev, result, |_, _, _| {})
}

/// 金床（CraftOptional）。name は名前付けの新しい名前（JS で書き換えられる）
pub fn anvil(c: &mut ReqCtx, t: &Tables, left: &Stack, right: Option<&Stack>, result: &Stack, name: Option<&str>, cost: i32) -> Result<Option<Stack>, String> {
    if !kevents::wants_any(&[K::W_ANVIL_B, K::W_ANVIL]) {
        return Ok(None);
    }
    let ev = json!({ "block": c.block, "left": it(t, left), "right": it_opt(t, right), "name": name, "cost": cost });
    let name0 = name.map(str::to_string);
    work(c, K::W_ANVIL_B, Some(K::W_ANVIL), t, ev, result, |r, fin, ev| {
        let Some(r) = r else { return };
        // 名前を書き換えた（null は名前を消す）
        let n = r.get("name").map(|n| n.as_str().map(str::to_string));
        if let Some(n) = n.filter(|n| *n != name0) {
            crate::game::enchant::set_name(fin, n.as_deref().unwrap_or(""));
            ev["name"] = n.map(J::String).unwrap_or(J::Null);
        }
    })
}

/// 砥石（CraftGrindstone）。experience は書き換えられる
pub fn grindstone(c: &mut ReqCtx, t: &Tables, a: Option<&Stack>, b: Option<&Stack>, result: &Stack, xp: &mut i32) -> Result<Option<Stack>, String> {
    if !kevents::wants_any(&[K::W_GRIND_B, K::W_GRIND]) {
        return Ok(None);
    }
    let inputs: Vec<J> = [a, b].into_iter().flatten().filter(|x| !x.is_empty()).map(|s| it(t, s)).collect();
    let ev = json!({ "block": c.block, "inputs": inputs, "xp": *xp });
    let x0 = *xp;
    let mut nx = x0;
    let r = work(c, K::W_GRIND_B, Some(K::W_GRIND), t, ev, result, |r, _, ev| {
        if let Some(x) = r.as_ref().and_then(|r| r["xp"].as_i64()) {
            nx = x.clamp(0, 100_000) as i32;
            ev["xp"] = nx.into();
        }
    })?;
    *xp = nx;
    Ok(r)
}

/// 作業台・持ち物の 2×2・石切台のクラフト（CraftRecipe・AutoCraft。before だけ。after は正式の playerCraftRecipe）
pub fn craft(c: &mut ReqCtx, t: &Tables, recipe: &str, result: &Stack) -> Result<Option<Stack>, String> {
    if !kevents::wants(K::W_CRAFT_B) {
        return Ok(None);
    }
    let ev = json!({ "block": c.block, "recipe": recipe });
    work(c, K::W_CRAFT_B, None, t, ev, result, |_, _, _| {})
}

/// かまど・溶鉱炉・燻製器の出来上がりを取る（統合版: FURNACE_RESULT からの Take・Place）
pub fn furnace_take(c: &mut ReqCtx, t: &Tables, taken: &Stack) -> Result<(), String> {
    if !kevents::wants_any(&[K::W_FURNACE_B, K::W_FURNACE]) {
        return Ok(());
    }
    let ev = json!({ "player": c.player, "block": c.block, "item": it(t, taken), "xp": taken.count as i32 * crate::game::blocks::entity::smelt_xp(t.name(taken.id)) / 100 });
    ask(K::W_FURNACE_B, t, &ev)?;
    if kevents::wants(K::W_FURNACE) {
        c.pend.push((K::W_FURNACE, ev));
    }
    Ok(())
}

/// 落とす前（統合版の ItemStackRequest の Drop）。slot は持ち物の場所（持ち物でなければ None）
pub fn drop_req(c: &mut ReqCtx, t: &Tables, item: &Stack, slot: Option<u8>) -> Result<(), String> {
    if !kevents::wants(K::W_DROP_B) {
        return Ok(());
    }
    let ev = json!({ "player": c.player, "item": it(t, item), "slot": slot });
    ask(K::W_DROP_B, t, &ev).map(|_| ())
}

// ---- 持ち物の要求の外 ----

/// 落とす前（統合版の昔の InventoryTransaction の Drop・Java の Q と画面の外）。止めたら true
pub fn drop_before(s: &Session, shared: &Shared, item: &Stack, slot: Option<usize>) -> bool {
    if !kevents::wants(K::W_DROP_B) || item.is_empty() {
        return false;
    }
    let ev = json!({ "player": pdesc(s), "item": it(&shared.tables, item), "slot": slot });
    kevents::cancelled(&kevents::before(K::W_DROP_B, ev))
}

/// Java のかまど: 出来上がりを取った（クリックのあとに数が減った）。止めたら true（呼んだ側が元に戻す）
pub fn furnace_take_java(s: &Session, shared: &Shared, taken: &Stack) -> bool {
    if !kevents::wants_any(&[K::W_FURNACE_B, K::W_FURNACE]) {
        return false;
    }
    let block = s.container.map(|c| block_in(shared, s.dim, c.pos)).unwrap_or(J::Null);
    let ev = json!({ "player": pdesc(s), "block": block, "item": it(&shared.tables, taken), "xp": taken.count as i32 * crate::game::blocks::entity::smelt_xp(shared.tables.name(taken.id)) / 100 });
    if kevents::wants(K::W_FURNACE_B) && kevents::cancelled(&kevents::before(K::W_FURNACE_B, ev.clone())) {
        return true;
    }
    if kevents::wants(K::W_FURNACE) {
        kevents::after(K::W_FURNACE, ev);
    }
    false
}

/// Java の作業台・持ち物の 2×2（play.rs の craft_take）。止めたら Err・書き換えたら Some
pub fn craft_java(s: &Session, shared: &Shared, recipe: &str, result: &Stack) -> Result<Option<Stack>, ()> {
    if !kevents::wants(K::W_CRAFT_B) {
        return Ok(None);
    }
    let block = s.container.map(|c| block_in(shared, s.dim, c.pos)).unwrap_or(J::Null);
    let ev = json!({ "player": pdesc(s), "block": block, "recipe": recipe, "result": it(&shared.tables, result) });
    let (_, out) = ask(K::W_CRAFT_B, &shared.tables, &ev).map_err(|_| ())?;
    Ok(out)
}

/// 醸造台で出来上がった（blocks/mod.rs）。items はできた瓶
pub fn brewed(shared: &Shared, dim: i32, p: [i32; 3], rid: u32, items: &[Stack]) {
    if !kevents::wants(K::W_BREW) {
        return;
    }
    let list: Vec<J> = items.iter().map(|s| it(&shared.tables, s)).collect();
    kevents::after(K::W_BREW, json!({ "block": super::events::bdesc(shared, dim, p, rid), "items": list }));
}

/// ベッドで眠る前（sleep.rs の use_bed。眠れると決まった所）。止めたら true
pub fn sleep_before(s: &Session, shared: &Shared, dim: i32, head: [i32; 3], rid: u32) -> bool {
    if !kevents::wants(K::W_SLEEP_B) {
        return false;
    }
    kevents::cancelled(&kevents::before(K::W_SLEEP_B, json!({ "player": pdesc(s), "block": super::events::bdesc(shared, dim, head, rid) })))
}

/// 眠った
pub fn slept(s: &Session, shared: &Shared, dim: i32, head: [i32; 3], rid: u32) {
    if kevents::wants(K::W_SLEEP) {
        kevents::after(K::W_SLEEP, json!({ "player": pdesc(s), "block": super::events::bdesc(shared, dim, head, rid) }));
    }
}

/// 起きた（sleep.rs の tick）。reason: Morning・Left・Died・BedBroken・Moved
pub fn woke(s: &Session, shared: &Shared, dim: i32, head: [i32; 3], reason: &str) {
    if kevents::wants(K::W_WAKE) {
        kevents::after(K::W_WAKE, json!({ "player": pdesc(s), "block": block_in(shared, dim, head), "reason": reason }));
    }
}

/// 起きたの購読があるか（sleep.rs が理由を作るか決める）
pub fn wants_wake() -> bool {
    kevents::wants(K::W_WAKE)
}

/// かまどの取り出しの購読があるか（Java のクリックの前に写しを取るか決める）
pub fn wants_furnace() -> bool {
    kevents::wants_any(&[K::W_FURNACE_B, K::W_FURNACE])
}
