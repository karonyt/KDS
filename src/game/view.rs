//! 見る人ごとの見え方（スクリプトの karo.view。src/script/host/view.rs・js/api/99-karo-view.js）。
//!
//! 見る人（プレイヤー）1 人にだけ、ほかの人とは違う物を見せる:
//! - 頭の上の名前（SetActorData の 4 番 Name）
//! - モブ・プレイヤーを隠す（AddActor・AddPlayer などを送らない）
//! - 偽ブロック（UpdateBlock。当たり判定・壊す・置くはサーバーの本当のブロックのまま）
//! - 時刻（SetTime）・天気（LevelEvent 3001〜3004）
//! - ゲームルール（GameRulesChanged。showCoordinates など、クライアントが使うもの）
//!
//! 仕組み: 送る直前（Session の out を縮める前。main.rs の送る所と Session::take_batch）に、その人あての
//! パケットの並びを 1 つずつ見て、書き換える・捨てる・後ろに足す（filter）。ゲームのほかの所は何も知らなくてよいので、
//! 近づいた・離れた・チャンクを送り直した・本当のブロックが変わった・全体の時刻を合わせた、のどれでも上書きが残る。
//! 上書きはこの鯖の中だけ（保存しない）。見る人が抜ける・別の鯖へ移ると消える（forget_player・retain）。
//! パケットの形は src/proto/packets.rs と gophertunnel v1.59.0（minecraft/protocol/packet/）で確かめた。

use super::session::Session;
use super::survival::RuleValue;
use crate::proto::io::{Reader, Writer};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

// パケットの番号（gophertunnel packet/id.go）
const SET_TIME: u32 = 10;
const ADD_PLAYER: u32 = 12;
const ADD_ACTOR: u32 = 13;
const ADD_ITEM_ACTOR: u32 = 15;
const MOVE_ACTOR_ABSOLUTE: u32 = 18;
const MOVE_PLAYER: u32 = 19;
const UPDATE_BLOCK: u32 = 21;
const ADD_PAINTING: u32 = 22;
const LEVEL_EVENT: u32 = 25;
const ACTOR_EVENT: u32 = 27;
const MOB_EFFECT: u32 = 28;
const UPDATE_ATTRIBUTES: u32 = 29;
const MOB_EQUIPMENT: u32 = 31;
const MOB_ARMOR_EQUIPMENT: u32 = 32;
const SET_ACTOR_DATA: u32 = 39;
const SET_ACTOR_MOTION: u32 = 40;
const LEVEL_CHUNK: u32 = 58;
const GAME_RULES_CHANGED: u32 = 72;
const UPDATE_BLOCK_SYNCED: u32 = 110;
const MOVE_ACTOR_DELTA: u32 = 111;
const UPDATE_SUB_CHUNK_BLOCKS: u32 = 172;
const SUB_CHUNK: u32 = 174;

/// チャンクを送ったあと、偽ブロックをもう一度送るまでの tick（クライアントがチャンクを読み終える前に届いた
/// UpdateBlock を捨てることがあるかもしれないので、念のため。本物のクライアントで要るかは確かめていない）
const RESEND_AFTER: u64 = 20;

/// ゲームルールの値（GameRulesChanged の型 1 bool・2 int（u32）・3 float）
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Rv {
    Bool(bool),
    Int(i32),
    Float(f32),
}

impl From<RuleValue> for Rv {
    fn from(v: RuleValue) -> Self {
        match v {
            RuleValue::Bool(b) => Rv::Bool(b),
            RuleValue::Int(i) => Rv::Int(i),
        }
    }
}

/// 時刻の上書き
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TimeOv {
    /// 止めた時刻（その人だけ doDayLightCycle も false に見せる。クライアントが自分で進めないように）
    Fixed(i64),
    /// 全体の時刻からのずれ（全体と同じ速さで進む）
    Offset(i64),
}

#[derive(Default)]
struct Viewer {
    /// 相手の runtime id → 見せる名前
    names: HashMap<u64, String>,
    /// 隠す相手の runtime id
    hidden: HashSet<u64>,
    /// (次元, チャンク x, チャンク z) → 位置 → 見せるブロックの runtime id
    blocks: HashMap<(i32, i32, i32), HashMap<[i32; 3], u32>>,
    time: Option<TimeOv>,
    /// (雨, 雷)
    weather: Option<(bool, bool)>,
    /// 小文字の名前 → (BDS の書き方の名前, 値)
    rules: HashMap<String, (String, Rv)>,
    /// 偽ブロックを送り直す予定（tick, 次元, チャンク x, z）
    resend: Vec<(u64, i32, i32, i32)>,
}

impl Viewer {
    fn is_empty(&self) -> bool {
        self.names.is_empty() && self.hidden.is_empty() && self.blocks.is_empty() && self.time.is_none() && self.weather.is_none() && self.rules.is_empty()
    }
    fn fake_at(&self, dim: i32, p: [i32; 3]) -> Option<u32> {
        self.blocks.get(&(dim, p[0] >> 4, p[2] >> 4))?.get(&p).copied()
    }
    /// 実際に見せるゲームルール（止めた時刻のときは doDayLightCycle = false を足す。自分で決めてあればそちら）
    fn eff_rules(&self) -> Vec<(String, String, Rv)> {
        let mut v: Vec<(String, String, Rv)> = self.rules.iter().map(|(k, (n, x))| (k.clone(), n.clone(), *x)).collect();
        if matches!(self.time, Some(TimeOv::Fixed(_))) && !self.rules.contains_key("dodaylightcycle") {
            v.push(("dodaylightcycle".into(), super::world_state::rule_canonical("dodaylightcycle"), Rv::Bool(false)));
        }
        v
    }
}

/// 上書きが 1 つでもあるか（無ければ filter はすぐ戻る）
static ACTIVE: AtomicBool = AtomicBool::new(false);
static VIEW: Mutex<Option<HashMap<u64, Viewer>>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut HashMap<u64, Viewer>) -> R) -> R {
    let mut g = VIEW.lock().unwrap_or_else(|e| e.into_inner());
    let m = g.get_or_insert_with(HashMap::new);
    let r = f(m);
    m.retain(|_, v| !v.is_empty());
    ACTIVE.store(!m.is_empty(), Ordering::Relaxed);
    r
}

fn viewer<R>(rid: u64, f: impl FnOnce(&mut Viewer) -> R) -> R {
    with(|m| f(m.entry(rid).or_default()))
}

// ---- 変える（src/script/host/view.rs から。送るパケットは呼んだ側が積む） ----

/// 名前を見せる（None で外す）。前の上書きがあったか
pub fn set_name(viewer_rid: u64, target: u64, name: Option<String>) -> bool {
    viewer(viewer_rid, |v| match name {
        Some(n) => v.names.insert(target, n).is_some(),
        None => v.names.remove(&target).is_some(),
    })
}
pub fn name_of(viewer_rid: u64, target: u64) -> Option<String> {
    with(|m| m.get(&viewer_rid)?.names.get(&target).cloned())
}
/// その人の名前の上書きを全部外す（外した相手）
pub fn clear_names(viewer_rid: u64) -> Vec<u64> {
    viewer(viewer_rid, |v| v.names.drain().map(|(k, _)| k).collect())
}

/// 隠す（true）・見せる（false）。変わったか
pub fn set_hidden(viewer_rid: u64, target: u64, hide: bool) -> bool {
    if viewer_rid == target {
        return false;
    }
    viewer(viewer_rid, |v| if hide { v.hidden.insert(target) } else { v.hidden.remove(&target) })
}
pub fn is_hidden(viewer_rid: u64, target: u64) -> bool {
    with(|m| m.get(&viewer_rid).is_some_and(|v| v.hidden.contains(&target)))
}
pub fn clear_hidden(viewer_rid: u64) -> Vec<u64> {
    viewer(viewer_rid, |v| v.hidden.drain().collect())
}

/// 偽ブロック（None で外す）。前の値
pub fn set_block(viewer_rid: u64, dim: i32, p: [i32; 3], rid: Option<u32>) -> Option<u32> {
    viewer(viewer_rid, |v| {
        let key = (dim, p[0] >> 4, p[2] >> 4);
        match rid {
            Some(r) => v.blocks.entry(key).or_default().insert(p, r),
            None => {
                let c = v.blocks.get_mut(&key)?;
                let old = c.remove(&p);
                if c.is_empty() {
                    v.blocks.remove(&key);
                }
                old
            }
        }
    })
}
pub fn block_of(viewer_rid: u64, dim: i32, p: [i32; 3]) -> Option<u32> {
    with(|m| m.get(&viewer_rid)?.fake_at(dim, p))
}
/// 偽ブロックを全部外す（外した (次元, 位置)）
pub fn clear_blocks(viewer_rid: u64) -> Vec<(i32, [i32; 3])> {
    viewer(viewer_rid, |v| {
        v.resend.clear();
        v.blocks.drain().flat_map(|((d, _, _), c)| c.into_keys().map(move |p| (d, p))).collect()
    })
}
/// 偽ブロックの数
pub fn block_count(viewer_rid: u64) -> usize {
    with(|m| m.get(&viewer_rid).map_or(0, |v| v.blocks.values().map(|c| c.len()).sum()))
}

pub fn set_time(viewer_rid: u64, t: Option<TimeOv>) -> Option<TimeOv> {
    viewer(viewer_rid, |v| std::mem::replace(&mut v.time, t))
}
pub fn time_of(viewer_rid: u64) -> Option<TimeOv> {
    with(|m| m.get(&viewer_rid)?.time)
}
pub fn set_weather(viewer_rid: u64, w: Option<(bool, bool)>) -> Option<(bool, bool)> {
    viewer(viewer_rid, |v| std::mem::replace(&mut v.weather, w))
}
pub fn weather_of(viewer_rid: u64) -> Option<(bool, bool)> {
    with(|m| m.get(&viewer_rid)?.weather)
}
/// ゲームルール（None で外す）。名前は大文字小文字を問わない
pub fn set_rule(viewer_rid: u64, name: &str, val: Option<Rv>) -> Option<Rv> {
    let k = name.to_ascii_lowercase();
    viewer(viewer_rid, |v| match val {
        Some(x) => v.rules.insert(k, (super::world_state::rule_canonical(name), x)).map(|o| o.1),
        None => v.rules.remove(&k).map(|o| o.1),
    })
}
pub fn rule_of(viewer_rid: u64, name: &str) -> Option<Rv> {
    with(|m| m.get(&viewer_rid)?.rules.get(&name.to_ascii_lowercase()).map(|x| x.1))
}
pub fn rule_names(viewer_rid: u64) -> Vec<String> {
    with(|m| m.get(&viewer_rid).map(|v| v.rules.values().map(|x| x.0.clone()).collect()).unwrap_or_default())
}
/// 時刻を止めているときに、その人だけ見せている doDayLightCycle（ルールを外すときに、本当の値へ戻すかを決める）
pub fn daylight_forced(viewer_rid: u64) -> bool {
    with(|m| m.get(&viewer_rid).is_some_and(|v| matches!(v.time, Some(TimeOv::Fixed(_))) && !v.rules.contains_key("dodaylightcycle")))
}

// ---- 後片付け ----

/// 抜けた人（見る人としての上書きと、ほかの人がこの人に付けた上書き）を忘れる（script::on_leave から）
pub fn forget_player(rid: u64) {
    if !ACTIVE.load(Ordering::Relaxed) {
        return;
    }
    with(|m| {
        m.remove(&rid);
        for v in m.values_mut() {
            v.names.remove(&rid);
            v.hidden.remove(&rid);
        }
    });
}

/// いなくなった見る人・相手を忘れる（main.rs から 10 秒に 1 回）。alive は相手の runtime id がまだいるか
pub fn retain(viewer_alive: impl Fn(u64) -> bool, target_alive: impl Fn(u64) -> bool) {
    if !ACTIVE.load(Ordering::Relaxed) {
        return;
    }
    with(|m| {
        m.retain(|&k, _| viewer_alive(k));
        for v in m.values_mut() {
            v.names.retain(|&t, _| target_alive(t));
            v.hidden.retain(|&t| target_alive(t));
        }
    });
}

// ---- パケット ----

/// 名前（メタデータの 4 番・文字）だけの SetActorData（script/host/entity.rs の nametag_pk と同じ形）
pub fn name_packet(rid: u64, name: &str, tick: u64) -> Vec<u8> {
    crate::proto::packets::packet(SET_ACTOR_DATA, |w| {
        w.varu64(rid);
        w.varu32(1);
        // 型は varu32 のあとに同じ値の u8（gophertunnel protocol/reader.go EntityMetadata の legacyDataType）
        w.varu32(4).varu32(4).u8(4);
        w.string(name);
        w.varu32(0).varu32(0); // entity properties
        w.varu64(tick);
    })
}

/// 天気の LevelEvent 2 つ（world_state::Weather::packets と同じ: 3001 雨・3002 雷・3003 雨やむ・3004 雷やむ）
pub fn weather_packets(rain: bool, thunder: bool) -> Vec<Vec<u8>> {
    let ev = |id: i32, data: i32| crate::proto::packets::level_event(id, [0.0; 3], data);
    vec![if rain { ev(3001, 30000) } else { ev(3003, 0) }, if thunder { ev(3002, 30000) } else { ev(3004, 0) }]
}

/// GameRulesChanged（変えたものだけ。gophertunnel packet/game_rules_changed.go・protocol/writer.go GameRule）
pub fn rules_packet(rules: &[(String, Rv)]) -> Vec<u8> {
    crate::proto::packets::packet(GAME_RULES_CHANGED, |w| {
        w.varu32(rules.len() as u32);
        for (k, v) in rules {
            w.string(k).bool(false);
            write_rv(w, *v);
        }
    })
}

fn write_rv(w: &mut Writer, v: Rv) {
    match v {
        Rv::Bool(b) => {
            w.varu32(1).bool(b);
        }
        Rv::Int(i) => {
            w.varu32(2).u32(i as u32);
        }
        Rv::Float(f) => {
            w.varu32(3).f32(f);
        }
    }
}

/// 時刻の上書きを当てた SetTime の値
pub fn apply_time(t: TimeOv, world: i64) -> i64 {
    match t {
        TimeOv::Fixed(x) => x,
        TimeOv::Offset(o) => world + o,
    }
}

fn header(p: &[u8]) -> Option<(u32, Reader<'_>)> {
    let mut r = Reader::new(p);
    let h = r.varu32().ok()? & 0x3ff;
    Some((h, r))
}

/// 1 つのパケットをどうするか
enum Act {
    Keep,
    Drop,
    Replace(Vec<u8>),
}

/// その人あての送る列（batch::append の並び）を書き換える。送る直前に呼ぶ（main.rs・Session::take_batch）
pub fn filter(s: &mut Session) {
    if !ACTIVE.load(Ordering::Relaxed) {
        return;
    }
    let (me, dim, tick) = (s.runtime_id, s.dim, s.tick);
    let mut g = VIEW.lock().unwrap_or_else(|e| e.into_inner());
    let Some(v) = g.as_mut().and_then(|m| m.get_mut(&me)) else { return };
    // 送り直す予定の来たチャンク
    let mut due: Vec<(i32, i32, i32)> = vec![];
    v.resend.retain(|&(at, d, x, z)| {
        if at <= tick {
            due.push((d, x, z));
            false
        } else {
            true
        }
    });
    if s.out.is_empty() && due.is_empty() {
        return;
    }
    let body = std::mem::take(&mut s.out);
    let mut out = Vec::with_capacity(body.len() + 64);
    let mut i = 0;
    let mut chunks: Vec<(i32, i32, i32)> = vec![];
    while i < body.len() {
        let mut r = Reader::new(&body[i..]);
        let Ok(n) = r.varu32() else { break };
        let start = i + r.off;
        let Some(p) = body.get(start..start + n as usize) else { break };
        i = start + n as usize;
        let mut after: Vec<Vec<u8>> = vec![];
        match one(v, me, dim, tick, p, &mut after, &mut chunks) {
            Act::Keep => crate::proto::batch::append(&mut out, p),
            Act::Drop => {}
            Act::Replace(q) => crate::proto::batch::append(&mut out, &q),
        }
        for a in after {
            crate::proto::batch::append(&mut out, &a);
        }
    }
    // チャンクを送った所の偽ブロック: すぐ後ろに 1 回・少しあとにもう 1 回
    chunks.sort_unstable();
    chunks.dedup();
    for &(d, x, z) in &chunks {
        if let Some(c) = v.blocks.get(&(d, x, z)) {
            for (&p, &rid) in c {
                crate::proto::batch::append(&mut out, &crate::proto::packets::update_block(p, rid));
            }
            let at = tick + RESEND_AFTER;
            if !v.resend.iter().any(|e| (e.1, e.2, e.3) == (d, x, z)) {
                v.resend.push((at, d, x, z));
            }
        }
    }
    for (d, x, z) in due {
        if d != dim {
            continue;
        }
        if let Some(c) = v.blocks.get(&(d, x, z)) {
            for (&p, &rid) in c {
                crate::proto::batch::append(&mut out, &crate::proto::packets::update_block(p, rid));
            }
        }
    }
    s.out = out;
}

/// 1 つのパケット。after は直後に足すもの・chunks は偽ブロックを送り直すチャンク
fn one(v: &Viewer, me: u64, dim: i32, tick: u64, p: &[u8], after: &mut Vec<Vec<u8>>, chunks: &mut Vec<(i32, i32, i32)>) -> Act {
    let Some((id, mut r)) = header(p) else { return Act::Keep };
    match id {
        ADD_ACTOR | ADD_ITEM_ACTOR | ADD_PAINTING => {
            // unique id（varint64）・runtime id（varuint64）
            let Ok(_) = r.vari64() else { return Act::Keep };
            let Ok(rid) = r.varu64() else { return Act::Keep };
            entity(v, me, rid, tick, after)
        }
        ADD_PLAYER => {
            // UUID・名前・runtime id
            if r.take(16).is_err() || r.string().is_err() {
                return Act::Keep;
            }
            let Ok(rid) = r.varu64() else { return Act::Keep };
            entity(v, me, rid, tick, after)
        }
        SET_ACTOR_DATA => {
            let Ok(rid) = r.varu64() else { return Act::Keep };
            entity(v, me, rid, tick, after)
        }
        MOVE_ACTOR_ABSOLUTE | MOVE_PLAYER | ACTOR_EVENT | MOB_EFFECT | UPDATE_ATTRIBUTES | MOB_EQUIPMENT | MOB_ARMOR_EQUIPMENT | SET_ACTOR_MOTION
        | MOVE_ACTOR_DELTA => {
            // 先頭が runtime id のもの: 隠している相手の分は送らない（クライアントは知らない相手の分を捨てるが、送らない方が軽い）
            match r.varu64() {
                Ok(rid) if rid != me && v.hidden.contains(&rid) => Act::Drop,
                _ => Act::Keep,
            }
        }
        SET_TIME => match (v.time, r.vari32()) {
            (Some(t), Ok(x)) => Act::Replace(crate::proto::packets::set_time(apply_time(t, x as i64) as i32)),
            _ => Act::Keep,
        },
        LEVEL_EVENT => {
            let Some((rain, thunder)) = v.weather else { return Act::Keep };
            let Ok(ev) = r.vari32() else { return Act::Keep };
            match ev {
                3001 | 3003 => Act::Replace(weather_packets(rain, thunder).swap_remove(0)),
                3002 | 3004 => Act::Replace(weather_packets(rain, thunder).swap_remove(1)),
                _ => Act::Keep,
            }
        }
        GAME_RULES_CHANGED => {
            let eff = v.eff_rules();
            if eff.is_empty() {
                return Act::Keep;
            }
            match rewrite_rules(&mut r, &eff) {
                Some(q) => Act::Replace(q),
                None => Act::Keep,
            }
        }
        UPDATE_BLOCK | UPDATE_BLOCK_SYNCED => {
            if v.blocks.is_empty() {
                return Act::Keep;
            }
            let Ok(pos) = r.block_pos() else { return Act::Keep };
            let Some(fake) = v.fake_at(dim, pos) else { return Act::Keep };
            let (Ok(_rid), Ok(flags), Ok(layer)) = (r.varu32(), r.varu32(), r.varu32()) else { return Act::Keep };
            if layer != 0 {
                return Act::Keep;
            }
            let rest = &p[r.off..];
            Act::Replace(crate::proto::packets::packet(id, |w| {
                w.block_pos(pos).varu32(fake).varu32(flags).varu32(layer).bytes(rest);
            }))
        }
        UPDATE_SUB_CHUNK_BLOCKS => {
            if v.blocks.is_empty() {
                return Act::Keep;
            }
            // 位置（サブチャンクの角）・ブロックの並び（layer 0）・extra（layer 1）。protocol/block.go BlockChangeEntry
            let Ok(_) = r.block_pos() else { return Act::Keep };
            let Ok(n) = r.varu32() else { return Act::Keep };
            for _ in 0..n.min(65536) {
                let Ok(pos) = r.block_pos() else { break };
                if r.varu32().is_err() || r.varu32().is_err() || r.varu64().is_err() || r.varu32().is_err() {
                    break;
                }
                if let Some(fake) = v.fake_at(dim, pos) {
                    after.push(crate::proto::packets::update_block(pos, fake));
                }
            }
            Act::Keep
        }
        LEVEL_CHUNK => {
            if v.blocks.is_empty() {
                return Act::Keep;
            }
            let (Ok(x), Ok(z), Ok(d)) = (r.vari32(), r.vari32(), r.vari32()) else { return Act::Keep };
            chunks.push((d, x, z));
            Act::Keep
        }
        SUB_CHUNK => {
            if v.blocks.is_empty() {
                return Act::Keep;
            }
            // packets.rs の sub_chunk の形（キャッシュなし）: キャッシュ・次元・位置（i32 × 3: チャンク x・サブチャンク y・チャンク z）・並び
            let (Ok(_), Ok(d), Ok(x), Ok(_y), Ok(z)) = (r.bool(), r.vari32(), r.i32(), r.i32(), r.i32()) else { return Act::Keep };
            let Ok(n) = r.varu32() else { return Act::Keep };
            let mut cols: Vec<(i32, i32)> = vec![];
            for _ in 0..n.min(4096) {
                let (Ok(ox), Ok(_oy), Ok(oz), Ok(_res)) = (r.u8(), r.u8(), r.u8(), r.u8()) else { break };
                let col = (x + ox as i8 as i32, z + oz as i8 as i32);
                if !cols.contains(&col) {
                    cols.push(col);
                }
                if sub_entry_rest(&mut r).is_none() {
                    break;
                }
            }
            if cols.is_empty() {
                // 読めなかった: 位置だけで
                cols.push((x, z));
            }
            for (cx, cz) in cols {
                chunks.push((d, cx, cz));
            }
            Act::Keep
        }
        _ => Act::Keep,
    }
}

/// SubChunk の 1 つ分の残り（中身・高さの地図 2 つ・blob hash）を読み飛ばす
fn sub_entry_rest(r: &mut Reader) -> Option<()> {
    if r.bool().ok()? {
        r.byte_slice().ok()?;
    }
    for _ in 0..2 {
        r.u8().ok()?;
        if r.bool().ok()? {
            for _ in 0..16 {
                let n = r.varu32().ok()? as usize;
                r.take(n).ok()?;
            }
        }
    }
    if r.bool().ok()? {
        r.u64().ok()?;
    }
    Some(())
}

/// エンティティを出す・状態を変えるパケット: 隠していれば捨てる・名前を上書きしていれば直後に名前を足す
fn entity(v: &Viewer, me: u64, rid: u64, tick: u64, after: &mut Vec<Vec<u8>>) -> Act {
    if rid != me && v.hidden.contains(&rid) {
        return Act::Drop;
    }
    if let Some(n) = v.names.get(&rid) {
        after.push(name_packet(rid, n, tick));
    }
    Act::Keep
}

/// GameRulesChanged の値を上書きする（上書きの無いルールはそのまま）
fn rewrite_rules(r: &mut Reader, eff: &[(String, String, Rv)]) -> Option<Vec<u8>> {
    let n = r.varu32().ok()?;
    let mut list: Vec<(String, bool, Option<Rv>)> = Vec::with_capacity(n as usize);
    let mut changed = false;
    for _ in 0..n.min(1024) {
        let name = r.string().ok()?;
        let editable = r.bool().ok()?;
        let val = match r.varu32().ok()? {
            0 => None,
            1 => Some(Rv::Bool(r.bool().ok()?)),
            2 => Some(Rv::Int(r.u32().ok()? as i32)),
            3 => Some(Rv::Float(r.f32().ok()?)),
            _ => return None,
        };
        let ov = eff.iter().find(|(k, _, _)| k.eq_ignore_ascii_case(&name)).map(|x| x.2);
        match ov {
            Some(o) if Some(o) != val => {
                changed = true;
                list.push((name, editable, Some(o)));
            }
            _ => list.push((name, editable, val)),
        }
    }
    if !changed {
        return None;
    }
    Some(crate::proto::packets::packet(GAME_RULES_CHANGED, |w| {
        w.varu32(list.len() as u32);
        for (k, e, v) in &list {
            w.string(k).bool(*e);
            match v {
                Some(x) => write_rv(w, *x),
                None => {
                    w.varu32(0);
                }
            }
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrite_set_time_and_rules() {
        let v = Viewer { time: Some(TimeOv::Fixed(18000)), ..Default::default() };
        let mut after = vec![];
        let mut ch = vec![];
        match one(&v, 1, 0, 0, &crate::proto::packets::set_time(6000), &mut after, &mut ch) {
            Act::Replace(q) => assert_eq!(q, crate::proto::packets::set_time(18000)),
            _ => panic!(),
        }
        let p = rules_packet(&[("doDayLightCycle".into(), Rv::Bool(true)), ("showCoordinates".into(), Rv::Bool(false))]);
        match one(&v, 1, 0, 0, &p, &mut after, &mut ch) {
            Act::Replace(q) => assert_eq!(q, rules_packet(&[("doDayLightCycle".into(), Rv::Bool(false)), ("showCoordinates".into(), Rv::Bool(false))])),
            _ => panic!(),
        }
    }

    #[test]
    fn hide_and_name() {
        let mut v = Viewer::default();
        v.hidden.insert(7);
        v.names.insert(8, "x".into());
        let mut after = vec![];
        let mut ch = vec![];
        assert!(matches!(one(&v, 1, 0, 0, &crate::proto::packets::set_actor_motion(7, [0.0; 3], 0), &mut after, &mut ch), Act::Drop));
        assert!(matches!(one(&v, 1, 0, 5, &name_packet(8, "y", 0), &mut after, &mut ch), Act::Keep));
        assert_eq!(after, vec![name_packet(8, "x", 5)]);
    }

    #[test]
    fn fake_block_update() {
        let mut v = Viewer::default();
        v.blocks.entry((0, 0, -1)).or_default().insert([1, 64, -3], 99);
        let mut after = vec![];
        let mut ch = vec![];
        match one(&v, 1, 0, 0, &crate::proto::packets::update_block([1, 64, -3], 5), &mut after, &mut ch) {
            Act::Replace(q) => assert_eq!(q, crate::proto::packets::update_block([1, 64, -3], 99)),
            _ => panic!(),
        }
        assert!(matches!(one(&v, 1, 0, 0, &crate::proto::packets::update_block([2, 64, -3], 5), &mut after, &mut ch), Act::Keep));
        // 次元が違えば変えない
        assert!(matches!(one(&v, 1, 1, 0, &crate::proto::packets::update_block([1, 64, -3], 5), &mut after, &mut ch), Act::Keep));
        let lc = crate::proto::packets::level_chunk(0, -1, 0, 0, &[]);
        assert!(matches!(one(&v, 1, 0, 0, &lc, &mut after, &mut ch), Act::Keep));
        assert_eq!(ch, vec![(0, 0, -1)]);
        // SubChunk（要求方式）: 並びの中の列を読む。中身・高さの地図があっても読み飛ばせる
        use crate::proto::packets::{sub_chunk, SubEntry};
        let e = |o: [i8; 3], pl: Option<Vec<u8>>, hm: Option<[[i8; 16]; 16]>| SubEntry { offset: o, result: 1, payload: pl, hm: (if hm.is_some() { 1 } else { 2 }, hm), rhm: (4, None), blob: None };
        let sc = sub_chunk(0, [-1, -4, 3], &[e([0, 0, 0], Some(vec![1, 2, 3]), Some([[5; 16]; 16])), e([1, 2, -4], None, None)]);
        ch.clear();
        assert!(matches!(one(&v, 1, 0, 0, &sc, &mut after, &mut ch), Act::Keep));
        assert_eq!(ch, vec![(0, -1, 3), (0, 0, -1)]);
    }
}
