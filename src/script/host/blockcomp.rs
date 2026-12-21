//! N.w1_bcc と、独自ブロックのコンポーネント（BlockComponentRegistry.registerCustomComponent）の出来事（受け持ち 1）。
//! JS 側は js/api/46-blockcomp.js。
//!
//! - ブロックの JSON の名前空間つきのコンポーネント（"ns:comp": {…}）と、古い形の "minecraft:custom_components": ["ns:comp"] を、
//!   addon_blocks.rs が Phys.custom に持つ。状態ごとの permutations も重ねる（同じ名前は後のものが勝つ）。
//! - onTick（minecraft:tick の interval_range・looping）と onRandomTick: プレイヤーのまわりの tick-distance のチャンクを 40 tick ごとに
//!   find_block_positions で探して位置を覚え、予定の tick に出す。ランダム tick はバニラと同じ割合（randomTickSpeed × 2.5 / 4096 / tick。ticking/mod.rs RANDOM_TICK_X256）。
//! - onStepOn・onStepOff・onEntityFallOn: プレイヤーの足の下のブロックを毎 tick 見る（独自のコンポーネントのあるブロックだけ）。
//! - JS が登録したコンポーネントの名前だけを見る（`want`）。登録が無ければ何もしない。

use super::*;
use crate::script::Ev;
use serde_json::{json, Value as J};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

#[derive(Default)]
struct Bc {
    /// 見る rid（tick かランダムの名前を持つもの）
    scan_rids: HashSet<u32>,
    scan_built: bool,
    /// (次元, 位置) → (rid, 次の tick。0 は tick なし)
    known: HashMap<(i32, [i32; 3]), (u32, u64)>,
    /// プレイヤーの runtime id → 足の下 (次元, 位置, rid)・前の tick に地面にいたか・落ちた高さ
    feet: HashMap<u64, ((i32, [i32; 3], u32), bool, f32)>,
    last_scan: u64,
}

struct Info {
    comps: Vec<(String, J)>,
    tick: Option<([i32; 2], bool)>,
    bits: u8,
}

thread_local! {
    static BC: RefCell<Bc> = RefCell::new(Bc::default());
    /// JS が登録した名前 → 持っている出来事のビット（1 tick・2 ランダム・4 踏む）
    static WANT: RefCell<HashMap<String, u8>> = RefCell::new(HashMap::new());
    /// rid → そのブロックのコンポーネント（名前, 中身）と tick の間隔
    static INFO: RefCell<HashMap<u32, Option<std::rc::Rc<Info>>>> = RefCell::new(HashMap::new());
}

/// rid → コンポーネント（独自ブロックでなければ None）
fn info_of(rid: u32) -> Option<std::rc::Rc<Info>> {
    let sh = crate::script::shared()?;
    if let Some(i) = INFO.with(|m| m.borrow().get(&rid).cloned()) {
        return i;
    }
    {
        let r = (|| {
            let _ = &sh;
            let a = crate::game::addon::get()?;
            let (comps, tick) = a.block_custom.lock().unwrap().get(&rid)?.clone();
            let mut bits = 0u8;
            WANT.with(|w| {
                let w = w.borrow();
                for (n, _) in &comps {
                    bits |= w.get(n).copied().unwrap_or(0);
                }
            });
            Some(std::rc::Rc::new(Info { comps, tick, bits }))
        })();
        INFO.with(|m| m.borrow_mut().insert(rid, r.clone()));
        r
    }
}

/// onPlayerInteract を持つと登録されたコンポーネントの名前（ゲームの tick のスレッドから読む）
static INTERACT: std::sync::Mutex<Option<HashSet<String>>> = std::sync::Mutex::new(None);

/// rid のブロックが onPlayerInteract を登録したコンポーネントを持つか。BDS ではそういうブロックは「触れる」ブロックで、
/// 素手でも使えば onPlayerInteract が出て、手の物は置かない（茶の木 mc:tea_bush の新芽を摘む。前は素手だと「何も起きなかった」扱いで出なかった）
pub(crate) fn interacts(rid: u32) -> bool {
    let g = INTERACT.lock().unwrap();
    let Some(names) = g.as_ref().filter(|n| !n.is_empty()) else { return false };
    let Some(a) = crate::game::addon::get() else { return false };
    let m = a.block_custom.lock().unwrap();
    m.get(&rid).is_some_and(|(comps, _)| comps.iter().any(|(n, _)| names.contains(n)))
}

/// JS の registerCustomComponent（name・出来事のビット）
fn register_name(name: String, bits: u8) {
    if bits & 32 != 0 {
        INTERACT.lock().unwrap().get_or_insert_with(HashSet::new).insert(name.clone());
    }
    WANT.with(|w| *w.borrow_mut().entry(name).or_insert(0) |= bits);
    INFO.with(|m| m.borrow_mut().clear());
    BC.with(|b| b.borrow_mut().scan_built = false);
}

fn build_scan(sh: &crate::game::session::Shared) {
    let built = BC.with(|b| b.borrow().scan_built);
    if built {
        return;
    }
    let mut set = HashSet::new();
    let _ = sh;
    if let Some(a) = crate::game::addon::get() {
        let rids: Vec<u32> = a.block_custom.lock().unwrap().keys().copied().collect();
        for rid in rids {
            // 位置を覚えるもの: tick・ランダム tick・レッドストーン（redstone_consumer を持つものだけ）
            if info_of(rid).is_some_and(|i| i.bits & 3 != 0 || (i.bits & 8 != 0 && i.comps.iter().any(|c| c.0 == "minecraft:redstone_consumer"))) {
                set.insert(rid);
            }
        }
    }
    BC.with(|b| {
        let mut b = b.borrow_mut();
        b.scan_rids = set;
        b.scan_built = true;
    });
}

/// その tick の出来事をまとめて 1 回で渡す（パックごとの JSON の読み・呼び出しを 1 回にする）
fn push_all(list: Vec<J>) {
    // KARO_SCRIPT_PROF=1 のとき: 1200 tick ごとに出来事の種類とブロックの数を書く
    thread_local! {
        static PROF: RefCell<(u32, HashMap<String, u32>, usize)> = RefCell::new((0, HashMap::new(), 0));
    }
    if std::env::var_os("KARO_SCRIPT_PROF").is_some() {
        PROF.with(|p| {
            let mut p = p.borrow_mut();
            p.0 += 1;
            for e in &list {
                *p.1.entry(format!("{} {}", e["k"].as_str().unwrap_or("?"), e["block"]["r"])).or_default() += 1;
            }
            if p.0 % 1200 == 0 {
                let known = BC.with(|b| b.borrow().known.len());
                let mut v: Vec<_> = p.1.drain().collect();
                v.sort_by(|a, b| b.1.cmp(&a.1));
                eprintln!("blockcomp: 1200 tick で {:?}・覚えている位置 {known}", &v[..v.len().min(10)]);
            }
        });
    }
    if !list.is_empty() {
        st(|s| s.queue.push(Ev::Js { name: "karo:blockcomp", json: J::Array(list).to_string() }));
    }
}

fn interval(rng: &mut crate::game::items::Rng, t: ([i32; 2], bool)) -> u64 {
    let (a, b) = (t.0[0].max(1), t.0[1].max(t.0[0].max(1)));
    (if b > a { rng.range(a, b + 1) } else { a }) as u64
}

type ScanMemo = (HashSet<u32>, HashMap<(i32, i32, i32), (u64, Vec<([i32; 3], u32)>)>);
thread_local! {
    /// 探す種類と、チャンク → （探したときのチャンクの番号・見つけた位置と種類）
    static SCAN_MEMO: std::cell::RefCell<ScanMemo> = std::cell::RefCell::new((HashSet::new(), HashMap::new()));
}

/// 毎 tick（script::tick の中、host::world1::tick から）
pub(crate) fn tick(w: &mut W) {
    let any = WANT.with(|w| !w.borrow().is_empty());
    if !any {
        return;
    }
    let sh = w.shared;
    build_scan(sh);
    let mut out: Vec<J> = vec![];
    let now = w.tick;
    // KARO_SCRIPT_BLOCK_TICK=0 で onTick・onRandomTick を止める（既定は BDS と同じく動かす。Earth では MakeCountry の
    // mc:storage_restrictions が間隔 1 tick で、置いてある数だけ毎 tick JS を呼ぶ。重いときの逃げ道）
    static TICK_ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let tick_on = *TICK_ON.get_or_init(|| std::env::var("KARO_SCRIPT_BLOCK_TICK").as_deref() != Ok("0"));
    let rs_want = WANT.with(|w| w.borrow().values().any(|v| v & 8 != 0));
    let has_scan = (tick_on || rs_want) && BC.with(|b| !b.borrow().scan_rids.is_empty());
    // 1) 位置を探す（40 tick ごと）
    if has_scan && BC.with(|b| now >= b.borrow().last_scan + 40) {
        let rids = BC.with(|b| b.borrow().scan_rids.clone());
        let r = 4;
        let mut chunks: HashSet<(i32, i32, i32)> = HashSet::new();
        for s in w.sessions.values().filter(|s| s.state == State::InGame) {
            let (cx, cz) = ((s.position[0].floor() as i32) >> 4, (s.position[2].floor() as i32) >> 4);
            for dx in -r..=r {
                for dz in -r..=r {
                    chunks.insert((s.dim, cx + dx, cz + dz));
                }
            }
        }
        let mut found: HashMap<(i32, [i32; 3]), u32> = HashMap::new();
        // チャンクごとの控え: チャンクの番号（world::source::chunk_gen）が同じなら探し直さない
        // （12/13 Earth: 40 tick ごとに全員のまわり 9×9 チャンクを探し、そのたびにチャンクを展開し直して本体の 11%）
        SCAN_MEMO.with(|m| {
            let mut m = m.borrow_mut();
            if m.0 != rids {
                m.0 = rids.clone();
                m.1.clear();
            }
            m.1.retain(|k, _| chunks.contains(k));
            for &(d, cx, cz) in &chunks {
                let g = crate::world::source::chunk_gen(d, cx, cz);
                if let Some((mg, list)) = m.1.get(&(d, cx, cz)) {
                    if *mg == g {
                        for &(p, rid) in list {
                            found.insert((d, p), rid);
                        }
                        continue;
                    }
                }
                let Some(world) = sh.world_in(d) else { continue };
                let mut list = vec![];
                for p in world.find_block_positions(cx, cz, &rids, &sh.blocks, sh.fallback_block) {
                    if let Some(rid) = world.block_at(p, &sh.blocks, sh.air, sh.fallback_block) {
                        found.insert((d, p), rid);
                        list.push((p, rid));
                    }
                }
                // 読む前の番号で覚える（読んでいる間に変わっていれば、次は探し直す）。まだ無いチャンクも空で覚える
                // （作られたら install_generated が Edited に入れる＝番号が進む）
                m.1.insert((d, cx, cz), (g, list));
            }
        });
        let fresh: Vec<((i32, [i32; 3]), u32)> = BC.with(|b| {
            let mut b = b.borrow_mut();
            b.last_scan = now;
            b.known.retain(|k, v| found.get(k) == Some(&v.0));
            found.into_iter().filter(|(k, _)| !b.known.contains_key(k)).collect()
        });
        for (k, rid) in fresh {
            let next = info_of(rid).and_then(|i| i.tick.filter(|_| i.bits & 1 != 0)).map(|t| now + interval(w.rng, t)).unwrap_or(0);
            BC.with(|b| b.borrow_mut().known.insert(k, (rid, next)));
        }
    }
    // 2') レッドストーンの強さ（redstone/mod.rs が前の tick に量った値）と、状態の変化
    redstone_and_state(w, &mut out);
    // 2) tick・ランダム tick
    if has_scan && tick_on {
        let speed = crate::game::world_state::rule_int(&sh.body.gamerules, "randomtickspeed", 1).max(0) as u32;
        let mut fire: Vec<(i32, [i32; 3], u32, bool)> = vec![];
        let rng = &mut *w.rng;
        let infos: HashMap<u32, std::rc::Rc<Info>> = BC.with(|b| b.borrow().known.values().map(|v| v.0).collect::<HashSet<u32>>()).into_iter().filter_map(|r| info_of(r).map(|i| (r, i))).collect();
        BC.with(|b| {
            let mut b = b.borrow_mut();
            for (&(d, p), v) in b.known.iter_mut() {
                let Some(i) = infos.get(&v.0) else { continue };
                if v.1 != 0 && now >= v.1 {
                    fire.push((d, p, v.0, false));
                    v.1 = match i.tick {
                        Some(t) if t.1 => now + interval(rng, t),
                        _ => 0,
                    };
                }
                if i.bits & 2 != 0 && speed > 0 && (rng.range(0, 4096 * 256 - 1) as u32) < speed.min(4096) * crate::game::ticking::RANDOM_TICK_X256 {
                    fire.push((d, p, v.0, true));
                }
            }
        });
        for (d, p, rid, random) in fire {
            // まだそのブロックか（消えたものは出さない）
            if sh.world_in(d).and_then(|wd| wd.block_at(p, &sh.blocks, sh.air, sh.fallback_block)) != Some(rid) {
                continue;
            }
            // JS は d・p・r だけ使う（種類と状態は rid から。bdesc の状態の JSON は作らない）
            out.push(json!({ "k": if random { "onRandomTick" } else { "onTick" }, "block": { "d": d, "p": p, "r": rid } }));
        }
    }
    // 3) 踏む・離れる・落ちる（プレイヤー）
    let step = WANT.with(|w| w.borrow().values().any(|v| v & 4 != 0));
    if step {
        let mut evs = vec![];
        for s in w.sessions.values().filter(|s| s.state == State::InGame && !s.dead) {
            let feet = [s.position[0].floor() as i32, (s.position[1] - 1.62 - 0.05).floor() as i32, s.position[2].floor() as i32];
            let rid = sh.world_in(s.dim).and_then(|wd| wd.block_at(feet, &sh.blocks, sh.air, sh.fallback_block)).unwrap_or(sh.air);
            let cur = (s.dim, feet, rid);
            let fy = s.position[1] - 1.62;
            let ground = (fy - fy.round()).abs() < 0.02 && rid != sh.air;
            let y = s.position[1];
            let prev = BC.with(|b| b.borrow_mut().feet.insert(s.runtime_id, (cur, ground, y)));
            let pdesc = || crate::script::events::pdesc(s);
            if let Some((old, was_ground, top)) = prev {
                if old != cur || ground != was_ground {
                    if was_ground && info_of(old.2).is_some_and(|i| i.bits & 4 != 0) && (old != cur || !ground) {
                        evs.push(json!({ "k": "onStepOff", "block": crate::script::events::bdesc(sh, old.0, old.1, old.2), "e": pdesc() }));
                    }
                    if ground && info_of(rid).is_some_and(|i| i.bits & 4 != 0) && (old != cur || !was_ground) {
                        let fall = (top - y).max(0.0);
                        if !was_ground && fall > 0.0 {
                            evs.push(json!({ "k": "onEntityFallOn", "block": crate::script::events::bdesc(sh, s.dim, feet, rid), "e": pdesc(), "fall": fall }));
                        }
                        evs.push(json!({ "k": "onStepOn", "block": crate::script::events::bdesc(sh, s.dim, feet, rid), "e": pdesc() }));
                    }
                }
                // 落ちている間はいちばん高い所を覚える
                if !ground {
                    BC.with(|b| {
                        if let Some(f) = b.borrow_mut().feet.get_mut(&s.runtime_id) {
                            f.2 = top.max(y);
                        }
                    });
                }
            }
        }
        out.extend(evs);
    }
    push_all(out);
}

pub(super) fn register<'js>(ctx: &Ctx<'js>, o: &Object<'js>, _p: &Pk) -> Result<()> {
    // rid → [[名前, 中身], …]（独自のコンポーネントが無ければ []）
    o.set(
        "w1_bcc",
        Function::new(ctx.clone(), |c: Ctx<'js>, rid: f64| -> Result<Value<'js>> {
            let j = info_of(rid as u32).map(|i| J::Array(i.comps.iter().map(|(n, v)| json!([n, v])).collect())).unwrap_or(json!([]));
            c.json_parse(j.to_string())
        })?,
    )?;
    // registerCustomComponent（名前, ビット: 1 onTick・2 onRandomTick・4 踏む/落ちる）
    o.set("w1_bcreg", Function::new(ctx.clone(), |name: String, bits: f64| register_name(name, bits as u8))?)?;
    Ok(())
}

// ---- onRedstoneUpdate・onBlockStateChange ----

/// レッドストーンの強さを量ってほしい位置（次元, 位置）。blockcomp が決め、redstone/mod.rs が回路の tick のあとに量る
pub(crate) static RS_WATCH: std::sync::Mutex<Vec<(i32, [i32; 3])>> = std::sync::Mutex::new(Vec::new());
/// 量った強さ
pub(crate) static RS_POWER: std::sync::Mutex<Vec<((i32, [i32; 3]), u8)>> = std::sync::Mutex::new(Vec::new());
/// onBlockStateChange を登録したパックがあるか（無ければ redstone/mod.rs は何も積まない）
pub(crate) static STATE_WANT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// 状態が変わったブロック（次元, 位置, 前, 後）
static STATE_CH: std::sync::Mutex<Vec<(i32, [i32; 3], u32, u32)>> = std::sync::Mutex::new(Vec::new());

thread_local! {
    /// 前に出した強さ（無ければまだ一度も出していない = firstUpdate）
    static RS_PREV: RefCell<HashMap<(i32, [i32; 3]), (u8, bool)>> = RefCell::new(HashMap::new());
}

/// redstone/mod.rs の、ワールドのブロックの変化から（同じブロックで状態だけ変わったもの）
#[inline]
pub(crate) fn state_changed(d: i32, p: [i32; 3], old: u32, new: u32) {
    if old == new || old == u32::MAX || !STATE_WANT.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    if let Ok(mut q) = STATE_CH.lock() {
        if q.len() < 4096 {
            q.push((d, p, old, new));
        }
    }
}

fn min_power(i: &Info) -> u8 {
    i.comps.iter().find(|c| c.0 == "minecraft:redstone_consumer").and_then(|c| c.1["min_power"].as_i64()).unwrap_or(0).clamp(0, 15) as u8
}

fn redstone_and_state(w: &mut W, out: &mut Vec<J>) {
    let sh = w.shared;
    let rs_want = WANT.with(|w| w.borrow().values().any(|v| v & 8 != 0));
    if rs_want {
        // 量った値を見て、変わったものを出す（BDS: 強さが min_power 以上のときだけ）
        let got = std::mem::take(&mut *RS_POWER.lock().unwrap());
        let known: HashMap<(i32, [i32; 3]), u32> = BC.with(|b| b.borrow().known.iter().map(|(k, v)| (*k, v.0)).collect());
        for (k, pw) in got {
            let Some(&rid) = known.get(&k) else { continue };
            let Some(i) = info_of(rid) else { continue };
            // (前の強さ, もう出したか)。firstUpdate は「この位置で初めて出す」（0 を量っただけでは出していない）
            let (prev, fired) = RS_PREV.with(|m| m.borrow().get(&k).copied()).map_or((None, false), |(p, f)| (Some(p), f));
            let fire = prev != Some(pw) && pw >= min_power(&i);
            RS_PREV.with(|m| m.borrow_mut().insert(k, (pw, fired || fire)));
            if !fire {
                continue;
            }
            out.push(json!({ "k": "onRedstoneUpdate", "block": { "d": k.0, "p": k.1, "r": rid }, "pw": pw, "prev": prev.unwrap_or(0), "first": !fired }));
        }
        // 次に量る位置
        let list: Vec<(i32, [i32; 3])> = BC.with(|b| b.borrow().known.iter().filter(|(_, v)| info_of(v.0).is_some_and(|i| i.bits & 8 != 0)).map(|(k, _)| *k).collect());
        let keep: std::collections::HashSet<&(i32, [i32; 3])> = list.iter().collect();
        RS_PREV.with(|m| m.borrow_mut().retain(|k, _| keep.contains(k)));
        *RS_WATCH.lock().unwrap() = list;
    }
    let st_want = WANT.with(|w| w.borrow().values().any(|v| v & 16 != 0));
    STATE_WANT.store(st_want, std::sync::atomic::Ordering::Relaxed);
    if st_want {
        for (d, p, old, new) in std::mem::take(&mut *STATE_CH.lock().unwrap()) {
            // 種類が変わったもの（置いた・壊した）は数えない
            if crate::game::blocks::state::name(&sh.blocks, old) != crate::game::blocks::state::name(&sh.blocks, new) {
                continue;
            }
            if info_of(new).is_some_and(|i| i.bits & 16 != 0) {
                out.push(json!({ "k": "onBlockStateChange", "block": { "d": d, "p": p, "r": new }, "pp": old }));
            }
        }
    }
}
