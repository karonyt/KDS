//! A イベント: ゲームの出来事を ScriptAPI のイベント（world.afterEvents / beforeEvents）へ。
//!
//! - **after** はその場で JSON を作って積み（`after`）、tick の終わり（`script::tick`）にまとめて JS へ渡す（BDS と同じく次の区切りで届く）。
//!   消えたモブ（entityDie・entityRemove）は、そのときの種類・位置・次元を写しとして渡す（JS の Entity が写しを使う。10-entity.js）。
//! - **before** はその場で JS を呼び（`before`）、cancel・damage などを受け取る。BDS と同じく **読むだけ**（read-only）で動かす:
//!   JS の側（99-hooks.js）で書く関数（runCommand・teleport・持ち物を変える など）を呼ぶと例外にする。ゲームの側は借りたままなので、書かせない。
//!   ワールドは `frame`（players::process の初めに毎 tick 置く）の入口で読む。モブの tick の中（ents.mobs を外している間）はモブの一覧が空に見える。
//!   ほかの JS が動いている間（入れ子）は呼ばない（cancel しなかったことになる）。
//! - 購読されていないイベントは何もしない（`wants`。ビット 1 つを見るだけ）。購読は JS の Signal.subscribe が N.ev_sub で知らせる。
//! - 差し込み先: players.rs（壊す・触る・殴る・使う・次元）、blocks/mod.rs（置く）、mobs（傷・死・出す・消す・効果・爆発）、survival.rs（傷・効果・食べ終わる）、session.rs（使う・持ち替え・振る）。

use super::*;
use crate::game::mobs::Mob;
use serde_json::{json, Value as J};

/// イベントの番号（EMITTED の A の並びの何番目か）
pub mod k {
    pub const DIE: usize = 0;
    pub const HURT: usize = 1;
    pub const HURT_B: usize = 2;
    pub const HIT_ENT: usize = 3;
    pub const HIT_BLOCK: usize = 4;
    pub const USE: usize = 5;
    pub const USE_B: usize = 6;
    pub const USE_DONE: usize = 7;
    pub const USE_START: usize = 8;
    pub const USE_REL: usize = 9;
    pub const IWB: usize = 10;
    pub const IWB_B: usize = 11;
    pub const IWE: usize = 12;
    pub const IWE_B: usize = 13;
    pub const ATK_B: usize = 14;
    pub const BREAK: usize = 15;
    pub const BREAK_B: usize = 16;
    pub const PLACE: usize = 17;
    pub const PLACE_B: usize = 18;
    pub const SPAWN: usize = 19;
    pub const LOAD: usize = 20;
    pub const REMOVE: usize = 21;
    pub const REMOVE_B: usize = 22;
    pub const DIM: usize = 23;
    pub const EFFECT: usize = 24;
    pub const EXPL_B: usize = 25;
    pub const EXPL: usize = 26;
    pub const BUTTON: usize = 27;
    pub const LEVER: usize = 28;
    pub const SLOT: usize = 29;
    pub const SWING: usize = 30;
    pub const BUTTON_IN: usize = 31;
    pub const GAMEMODE: usize = 32;
    pub const PROJ_ENT: usize = 33;
    pub const PROJ_BLOCK: usize = 34;
    pub const PLATE: usize = 35;
    pub const PICKUP_B: usize = 36;
    pub const PICKUP: usize = 37;
    pub const DROP: usize = 38;
    pub const INV: usize = 39;
    pub const CRAFT: usize = 40;
    pub const TAMED: usize = 41;
    pub const C_OPEN: usize = 42;
    pub const C_CLOSE: usize = 43;
    pub const USE_STOP: usize = 44;
    pub const GRAB: usize = 45;
    pub const RELEASE: usize = 46;
    pub const EMOTE: usize = 47;
    pub const PACKET: usize = 48;
    pub const DD_TRIGGER: usize = 49;
    pub const E_OPEN: usize = 50;
    pub const E_CLOSE: usize = 51;
    pub const HEAL: usize = 52;
    pub const HEAL_B: usize = 53;
    pub const HEALTH: usize = 54;
    pub const USE_ON_START: usize = 55;
    pub const USE_ON_STOP: usize = 56;
    pub const INPUT_MODE: usize = 57;
    pub const INPUT_PERM: usize = 58;
    pub const NAME_TAG: usize = 59;
    pub const EFFECT_B: usize = 60;
    pub const GAMEMODE_B: usize = 61;
}

const FIRST: &str = "WorldAfterEvents.entityDie";

thread_local! {
    static SUBS: Cell<u128> = const { Cell::new(0) };
    static FRAME: Cell<Option<Host>> = const { Cell::new(None) };
    /// スクリプトの呼び出しの中（nested）: いま動いているパックの文脈
    static NEST: Cell<Option<std::ptr::NonNull<rquickjs::qjs::JSContext>>> = const { Cell::new(None) };
    /// 直前の explosion_before が取り消されたか（createExplosion の返り値）
    static EXPL_CANCEL: Cell<bool> = const { Cell::new(false) };
    /// 接続 → プレイヤーの runtime id（Hit.player などの ConnId から Entity.id を出す）
    static CONNS: RefCell<HashMap<ConnId, u64>> = RefCell::new(HashMap::new());
    /// 次の傷の相手（呼ぶ側が置き、傷の所で取る）: (殴った物, 飛び道具)
    static DAMAGER: RefCell<Option<(J, Option<J>)>> = const { RefCell::new(None) };
    /// 最後の傷（entityDie の damageSource）: runtime id → (cause, 相手)
    static LAST: RefCell<HashMap<u64, (String, Option<J>)>> = RefCell::new(HashMap::new());
}

fn first() -> usize {
    EMITTED.iter().position(|k| *k == FIRST).unwrap_or(0)
}

/// そのイベントが購読されているか（スクリプトが動いていなければ false）
#[inline]
pub fn wants(bit: usize) -> bool {
    SUBS.with(|s| (s.get() >> bit) & 1 == 1)
}

/// どれか 1 つでも
#[inline]
pub fn wants_any(bits: &[usize]) -> bool {
    let m = SUBS.with(|s| s.get());
    m != 0 && bits.iter().any(|&b| (m >> b) & 1 == 1)
}

/// JS の Signal.subscribe から（N.ev_sub）
pub(crate) fn sub(key: &str) {
    if key.starts_with("Karo") {
        super::kevents::sub(key);
        return;
    }
    let f = first();
    if let Some(i) = EMITTED.iter().position(|k| *k == key) {
        if i >= f && i - f < 128 {
            SUBS.with(|s| s.set(s.get() | (1u128 << (i - f))));
        }
    }
}

/// 毎 tick（players::process の初め）。before を呼ぶときのワールドの入口。
pub fn frame(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, ents: &mut Entities, rng: &mut Rng, tick: u64) {
    if !active() {
        return;
    }
    FRAME.with(|f| f.set(Some(Host { sessions, shared, out, ents, rng, tick })));
}

/// 入った人の接続（players.rs の Joined）
pub fn bind_conn(conn: ConnId, rid: u64) {
    if active() {
        CONNS.with(|c| c.borrow_mut().insert(conn, rid));
    }
}

// ---- 物の書き方（JS の 99-hooks.js の E_・B_・I_ が読む） ----

/// プレイヤー（Entity.id は script の表から）
pub fn pdesc(s: &Session) -> J {
    let id = st(|x| x.id_of.get(&s.runtime_id).cloned()).flatten();
    json!({ "id": id, "p": 1, "t": "minecraft:player", "l": [s.position[0], s.position[1] - 1.62, s.position[2]], "d": s.dim, "n": s.identity.display_name })
}

/// 接続から（位置は JS が今のものを読む）
pub fn conn_desc(conn: ConnId) -> J {
    let rid = CONNS.with(|c| c.borrow().get(&conn).copied());
    let id = rid.and_then(|r| st(|x| x.id_of.get(&r).cloned()).flatten());
    match id {
        Some(id) => json!({ "id": id, "p": 1 }),
        None => J::Null,
    }
}

/// モブ（消えても使えるよう種類・位置・次元を写す）
pub fn mdesc(m: &Mob) -> J {
    json!({ "id": m.rid.to_string(), "p": 0, "t": m.def().id, "l": m.pos, "d": m.dim, "n": m.name })
}

/// モブの写しにタグと体力も入れる（entityDie・entityHurt・entityRemove 用）。
/// KDS は after を tick の終わりに配るので、配る時点では死んだモブが消えていることがある。
/// BDS では deadEntity の hasTag・getTags・体力が読めるので、写しから答える（10-entity.js・21-entity-comp.js）
pub fn mdesc_full(m: &Mob) -> J {
    let mut j = mdesc(m);
    let tags = super::shared().and_then(|sh| sh.ws.entity_tags.lock().ok().map(|g| g.get(&m.rid).cloned().unwrap_or_default())).unwrap_or_default();
    j["g"] = json!(tags);
    j["h"] = json!(m.health.max(0.0));
    j
}

/// ブロック（次元・位置・種類・状態）
pub fn bdesc(shared: &Shared, dim: i32, p: [i32; 3], rid: u32) -> J {
    let rid = super::host::view_rid(shared, rid);
    match shared.blocks.by_hash(rid) {
        Some(b) => json!({ "d": dim, "p": p, "r": rid, "t": b.name, "s": super::host::states_json(&b.states) }),
        None => json!({ "d": dim, "p": p, "r": shared.air, "t": "minecraft:air", "s": {} }),
    }
}

/// 今の次元のブロック
pub fn bdesc_at(shared: &Shared, p: [i32; 3]) -> J {
    let dim = crate::game::dim::current();
    let rid = shared.world().and_then(|w| w.block_at(p, &shared.blocks, shared.air, shared.fallback_block)).unwrap_or(shared.air);
    bdesc(shared, dim, p, rid)
}

/// 持ち物の 1 つ
pub fn idesc(shared: &Shared, s: Option<&crate::game::items::Stack>) -> J {
    match s {
        // C の inventory::item_json と同じ形（JS は ItemStack._from(d)）
        Some(s) => crate::script::host::events::item(&shared.tables, s),
        None => J::Null,
    }
}

// ---- 積む・呼ぶ ----

/// after を積む（tick の終わりに JS へ）
pub fn after(bit: usize, ev: J) {
    after_named(EMITTED[first() + bit], ev);
}

/// 名前で after を積む（karo だけのイベント。kevents.rs）
pub(crate) fn after_named(name: &'static str, ev: J) {
    st(|s| s.queue.push(Ev::Js { name, json: ev.to_string() }));
}

/// before をその場で呼ぶ（読むだけ）。返すのは JS が変えたあとのイベント（cancel・damage など）。呼べなければ None。
pub fn before(bit: usize, ev: J) -> Option<J> {
    if super::engine_busy() {
        return nested_before(EMITTED[first() + bit], ev);
    }
    before_named(EMITTED[first() + bit], ev)
}

/// スクリプトの呼び出し（applyDamage・addEffect・kill・createExplosion・runCommand）の間、f の中で起きる before を同期で出す。
/// BDS 1.26.70.3 はこれらでも entityHurt・effectAdd・playerGameModeChange・explosion の before を呼び出しの中で出し、取り消せる
/// （12/22 に測った。前は出さず、アドオンの保護が効かなかった）。ほかのパックの文脈へは入れないので、いま動いているパックだけに出す
pub(crate) fn nested<R>(ctx: &rquickjs::Ctx, f: impl FnOnce() -> R) -> R {
    struct Back(Option<std::ptr::NonNull<rquickjs::qjs::JSContext>>);
    impl Drop for Back {
        fn drop(&mut self) {
            NEST.with(|n| n.set(self.0));
        }
    }
    let _back = Back(NEST.with(|n| n.replace(Some(ctx.as_raw()))));
    f()
}

fn nested_before(name: &'static str, ev: J) -> Option<J> {
    // ハンドラの中からさらに起きた分は出さない（取り出しておく）
    let raw = NEST.with(|n| n.take())?;
    // SAFETY: nested の引数の ctx が生きている間だけ置いてある（同じスレッド）
    let ctx = unsafe { rquickjs::Ctx::from_raw(raw) };
    let r = ctx.globals().get::<_, rquickjs::Function>("__karo_before").ok().and_then(|f| match f.call::<_, String>((name, ev.to_string())) {
        Ok(s) if !s.is_empty() => serde_json::from_str(&s).ok(),
        Ok(_) => None,
        Err(e) => {
            super::report_err(&ctx, name, e);
            None
        }
    });
    NEST.with(|n| n.set(Some(raw)));
    r
}

/// 名前で before を呼ぶ（karo だけのイベント。kevents.rs）
pub(crate) fn before_named(name: &'static str, ev: J) -> Option<J> {
    let h = FRAME.with(|f| f.get())?;
    let t0 = Instant::now();
    // 本体スレッドが本当に使った CPU（混んだ機械では壁の時間が CPU の順番待ちで膨らむ。12/8 耐久の「平均 44ms」はほぼ待ちだった）
    let cpu_start = crate::game::perf::thread_cpu_us();
    let r = ENGINE.with(|e| {
        // JS の中から来た（入れ子）なら呼ばない
        let Ok(g) = e.try_borrow_mut() else { return None };
        let eng = g.as_ref()?;
        let _hg = set_host(h);
        let prof = bprof::on();
        let cpu0 = cpu_start;
        let mut cur = ev.to_string();
        let mut changed = false;
        let mut per = [0.0f32; 8];
        for (i, p) in eng.packs.iter().enumerate() {
            p.ctx.with(|ctx| {
                let t1 = Instant::now();
                let c1 = if prof { crate::game::perf::thread_cpu_us() } else { 0 };
                let Ok(f) = ctx.globals().get::<_, Function>("__karo_before") else { return };
                watch(Duration::from_secs(10));
                let r = f.call::<_, String>((name, cur.as_str()));
                unwatch();
                let t2 = Instant::now();
                let c2 = if prof { crate::game::perf::thread_cpu_us() } else { 0 };
                match r {
                    // 返ってきた JSON は次のパックへそのまま渡し、読むのは最後に 1 回だけ
                    Ok(s) if !s.is_empty() => {
                        changed = true;
                        cur = s;
                    }
                    Ok(_) => {}
                    Err(e) => report_err(&ctx, &format!("{} の {name}", p.name), e),
                }
                drain(&ctx, &p.name);
                if let Some(x) = per.get_mut(i) {
                    *x = t1.elapsed().as_secs_f32() * 1000.0;
                }
                if prof {
                    bprof::add(name, i, (t2 - t1).as_micros() as u64, t2.elapsed().as_micros() as u64, c2.saturating_sub(c1));
                }
            });
        }
        let out = if changed { serde_json::from_str::<J>(&cur).ok() } else { None };
        if prof {
            bprof::total(name, t0.elapsed().as_micros() as u64, crate::game::perf::thread_cpu_us().saturating_sub(cpu0));
        }
        Some((out, per, eng.packs.len().min(8)))
    });
    let (r, per, np) = r.unwrap_or((None, [0.0; 8], 0));
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    if ms > 20.0 {
        // どのパックで時間がかかったか（[番号] ms。JS のハンドラと Promise の片付けを含む）
        let packs: Vec<String> = per[..np].iter().enumerate().filter(|(_, m)| **m >= 1.0).map(|(i, m)| format!("[{i}] {m:.1}")).collect();
        let cpu = crate::game::perf::thread_cpu_us().saturating_sub(cpu_start) as f64 / 1000.0;
        eprintln!("script: {name} の before が重い（{ms:.1} ms・CPU {cpu:.1} ms・{}）", packs.join(" "));
    }
    r
}

/// KARO_BEFORE_PROF=1: before イベントの費用を、パックごとに「JS を呼んでいる間（JS の中の組み立て・ハンドラ）」と
/// 「呼んだあと（結果の読み取り・Promise の片付け drain）」に分けて数え、200 回ごとに書く。
/// JS の中の内訳（JSON.parse とイベントの組み立て / ハンドラ / 結果の JSON）は 99-hooks.js が「before-prof(js)」で書く。
mod bprof {
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    #[derive(Default)]
    struct S {
        n: u64,
        total: u64,
        cpu: u64,
        max: u64,
        /// パックごと（JS を呼ぶ・そのあと・呼ぶ間に本当に使った CPU）
        packs: Vec<(u64, u64, u64)>,
    }
    thread_local! {
        static M: RefCell<BTreeMap<&'static str, S>> = RefCell::new(BTreeMap::new());
        static ON: bool = std::env::var_os("KARO_BEFORE_PROF").is_some();
    }
    pub fn on() -> bool {
        ON.with(|o| *o)
    }
    pub fn add(name: &'static str, pack: usize, call: u64, after: u64, cpu: u64) {
        M.with(|m| {
            let mut m = m.borrow_mut();
            let s = m.entry(name).or_default();
            if s.packs.len() <= pack {
                s.packs.resize(pack + 1, (0, 0, 0));
            }
            s.packs[pack].0 += call;
            s.packs[pack].1 += after;
            s.packs[pack].2 += cpu;
        });
    }
    pub fn total(name: &'static str, us: u64, cpu: u64) {
        M.with(|m| {
            let mut m = m.borrow_mut();
            let s = m.entry(name).or_default();
            s.n += 1;
            s.total += us;
            s.cpu += cpu;
            s.max = s.max.max(us);
            if s.n >= 200 {
                let per = |x: u64| x as f64 / s.n as f64 / 1000.0;
                let packs: Vec<String> = s.packs.iter().enumerate().map(|(i, &(c, a, u))| format!("[{i}] 呼ぶ {:.2}（CPU {:.2}）・後 {:.2}", per(c), per(u), per(a))).collect();
                eprintln!("before-prof: {name} {} 回 平均 {:.2} ms（本体スレッドの CPU {:.2} ms）最大 {:.1} ms（{}）", s.n, per(s.total), per(s.cpu), s.max as f64 / 1000.0, packs.join("・"));
                *s = S::default();
            }
        });
    }
}

/// before を呼ぶときのワールドの入口を、f の間だけ h に置き換える（コマンドの W の中から before を呼ぶとき。kevents_text.rs）
pub(crate) fn with_frame<R>(h: Host, f: impl FnOnce() -> R) -> R {
    let old = FRAME.with(|x| x.replace(Some(h)));
    let r = f();
    FRAME.with(|x| x.set(old));
    r
}

pub(crate) fn cancelled(r: &Option<J>) -> bool {
    r.as_ref().is_some_and(|j| j["cancel"].as_bool() == Some(true))
}

// ---- 傷・死 ----

/// 次の傷の相手を置く（モブの近接・飛び道具など。呼ぶ側が傷の直前に）
pub fn damager(by: J, projectile: Option<J>) {
    if wants_any(&[k::HURT, k::HURT_B, k::DIE]) || super::kevents_dmg::wants_damage() {
        DAMAGER.with(|d| *d.borrow_mut() = Some((by, projectile)));
    }
}

/// BDS の EntityDamageCause（モブの Hit.cause は BDS の snake_case）
pub(crate) fn camel(s: &str) -> String {
    // 風玉の当たりは projectile（BDS 1.26.70.3: 牛に当てると entityHurt の cause が projectile・量 1）
    if s == "wind_charge" {
        return "projectile".to_string();
    }
    let mut o = String::new();
    let mut up = false;
    for c in s.chars() {
        if c == '_' {
            up = true;
        } else if up {
            o.push(c.to_ascii_uppercase());
            up = false;
        } else {
            o.push(c);
        }
    }
    o
}

/// EntityDamageCause（スクリプト）と DamageCause（コマンド・パック）の名前
pub const CAUSES: &[(&str, &str)] = &[
    ("anvil", "anvil"), ("blockExplosion", "block_explosion"), ("campfire", "campfire"), ("charging", "charging"), ("contact", "contact"), ("dehydration", "dehydration"), ("drowning", "drowning"),
    ("entityAttack", "entity_attack"), ("entityExplosion", "entity_explosion"), ("fall", "fall"), ("fallingBlock", "falling_block"), ("fire", "fire"), ("fireTick", "fire_tick"), ("fireworks", "fireworks"),
    ("flyIntoWall", "fly_into_wall"), ("freezing", "freezing"), ("lava", "lava"), ("lightning", "lightning"), ("maceSmash", "mace_smash"), ("magic", "magic"), ("magma", "magma"), ("none", "none"),
    ("override", "override"), ("piston", "piston"), ("projectile", "projectile"), ("ramAttack", "ram_attack"), ("selfDestruct", "self_destruct"), ("sonicBoom", "sonic_boom"), ("soulCampfire", "soul_campfire"),
    ("stalactite", "stalactite"), ("stalagmite", "stalagmite"), ("starve", "starve"), ("suffocation", "suffocation"), ("temperature", "temperature"), ("thorns", "thorns"), ("void", "void"), ("wither", "wither"),
];

thread_local! {
    /// いま与えている傷の EntityDamageCause（翻訳キーからは分からない campfire・override など。applyDamage・/damage が入れる）
    static CAUSE: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
}

/// 傷の原因の名前を決めて f を呼ぶ
pub fn with_cause<R>(cause: &'static str, f: impl FnOnce() -> R) -> R {
    let prev = CAUSE.with(|c| c.replace(Some(cause)));
    let r = f();
    CAUSE.with(|c| c.set(prev));
    r
}

/// プレイヤーの死因の翻訳キー → EntityDamageCause
fn with_proj(c: &'static str, proj: &Option<J>) -> &'static str {
    if c == "entityAttack" && proj.is_some() { "projectile" } else { c }
}

pub fn cause_of_key(key: &str) -> &'static str {
    if let Some(c) = CAUSE.with(|c| c.get()) {
        return c;
    }
    match key.trim_start_matches("death.attack.").split('.').next().unwrap_or("") {
        "mob" | "player" | "generic_kill" => "entityAttack",
        "arrow" | "thrown" | "trident" | "fireball" | "windCharge" => "projectile",
        "fireworks" => "fireworks",
        "fall" => "fall",
        "outOfWorld" => "void",
        "drown" => "drowning",
        "lava" => "lava",
        "inFire" => "fire",
        "onFire" => "fireTick",
        "cactus" | "sweetBerry" => "contact",
        "magma" | "hotFloor" => "magma",
        "starve" => "starve",
        "explosion" => "entityExplosion",
        "magic" | "indirectMagic" => "magic",
        "wither" => "wither",
        "lightningBolt" => "lightning",
        "thorns" => "thorns",
        "inWall" => "suffocation",
        "flyIntoWall" => "flyIntoWall",
        "freeze" => "freezing",
        "anvil" => "anvil",
        "fallingBlock" => "fallingBlock",
        "sonicBoom" => "sonicBoom",
        "stalagmite" => "stalagmite",
        "stalactite" => "stalactite",
        "dehydration" => "dehydration",
        "kill" => "selfDestruct",
        _ => "none",
    }
}

/// 次の傷の相手を見る（取らない。karo の entityDamage: kevents_dmg.rs）
pub(crate) fn peek_damager() -> Option<(J, Option<J>)> {
    DAMAGER.with(|d| d.borrow().clone())
}

fn take_damager() -> Option<(J, Option<J>)> {
    DAMAGER.with(|d| d.borrow_mut().take())
}

/// モブが傷つく前（Mob::hurt）。None = 止める、Some(量) で続ける。
pub fn mob_hurt_before(m: &Mob, dmg: f32, cause: &'static str, player: Option<ConnId>) -> Option<f32> {
    if !wants_any(&[k::HURT, k::HURT_B, k::DIE]) {
        return Some(dmg);
    }
    let (by, proj) = match take_damager() {
        Some((b, p)) => (b, p),
        None => (player.map(conn_desc).unwrap_or(J::Null), None),
    };
    let cause = camel(cause);
    if wants(k::DIE) {
        LAST.with(|l| l.borrow_mut().insert(m.rid, (cause.clone(), (!by.is_null()).then(|| by.clone()))));
    }
    // 傷の after は、通ったあと（mob_hurt_after）
    DAMAGER.with(|d| *d.borrow_mut() = Some((by.clone(), proj.clone())));
    if !wants(k::HURT_B) {
        return Some(dmg);
    }
    let r = before(k::HURT_B, json!({ "hurt": mdesc_full(m), "damage": dmg, "cause": cause, "by": by, "proj": proj }));
    if cancelled(&r) {
        DAMAGER.with(|d| d.borrow_mut().take());
        return None;
    }
    Some(r.and_then(|j| j["damage"].as_f64()).map(|d| d as f32).unwrap_or(dmg))
}

/// モブが傷ついたあと（与えた量 > 0）
pub fn mob_hurt_after(m: &Mob, dealt: f32, cause: &'static str, touched: bool) {
    let d = DAMAGER.with(|d| d.borrow_mut().take());
    // entityHurt → entityHealthChanged の順（BDS 1.26.70.3）
    if (dealt > 0.0 || touched) && wants(k::HURT) {
        let (by, proj) = d.unwrap_or((J::Null, None));
        after(k::HURT, json!({ "hurt": mdesc_full(m), "damage": dealt, "cause": camel(cause), "by": by, "proj": proj }));
    }
    if dealt > 0.0 && wants(k::HEALTH) {
        health_changed(mdesc(m), m.health + dealt, m.health.max(0.0));
    }
}

/// モブを kill() ・/kill で倒す（mobs::kill。体力を 0 にする前に）。BDS 1.26.70.3 は残りの体力ぶんの傷（selfDestruct）として
/// beforeEvents.entityHurt → entityHurt → entityHealthChanged → entityDie を出す。before の取り消しで生き残るかは測っていないので、取り消しは見ない
pub fn mob_killed(m: &Mob) {
    if !wants_any(&[k::HURT, k::HURT_B, k::DIE, k::HEALTH]) || m.health <= 0.0 {
        return;
    }
    if wants(k::DIE) {
        LAST.with(|l| l.borrow_mut().insert(m.rid, ("selfDestruct".into(), None)));
    }
    if wants(k::HURT_B) {
        before(k::HURT_B, json!({ "hurt": mdesc_full(m), "damage": m.health, "cause": "selfDestruct", "by": J::Null, "proj": J::Null }));
    }
    if wants(k::HURT) {
        after(k::HURT, json!({ "hurt": mdesc_full(m), "damage": m.health, "cause": "selfDestruct", "by": J::Null, "proj": J::Null }));
    }
    if wants(k::HEALTH) {
        health_changed(mdesc(m), m.health, 0.0);
    }
}

/// プレイヤーが傷つく前（survival::hurt）
pub fn player_hurt_before(s: &Session, dmg: f32, key: &str) -> Option<f32> {
    if !wants_any(&[k::HURT, k::HURT_B, k::DIE]) {
        return Some(dmg);
    }
    let (by, proj) = take_damager().unwrap_or((J::Null, None));
    // 飛び道具つきの傷は projectile（シュルカーの弾・ラマの唾は文が「殺された」の mob。BDS 1.26.70.3）
    let cause = with_proj(cause_of_key(key), &proj);
    if wants(k::DIE) {
        LAST.with(|l| l.borrow_mut().insert(s.runtime_id, (cause.to_string(), (!by.is_null()).then(|| by.clone()))));
    }
    DAMAGER.with(|d| *d.borrow_mut() = Some((by.clone(), proj.clone())));
    if !wants(k::HURT_B) {
        return Some(dmg);
    }
    let r = before(k::HURT_B, json!({ "hurt": pdesc(s), "damage": dmg, "cause": cause, "by": by, "proj": proj }));
    if cancelled(&r) {
        DAMAGER.with(|d| d.borrow_mut().take());
        return None;
    }
    Some(r.and_then(|j| j["damage"].as_f64()).map(|d| d as f32).unwrap_or(dmg))
}

/// JS の中（applyDamage）からプレイヤーを傷つけるときの beforeEvents.entityHurt。
/// BDS 1.26.70 は script の applyDamage でも beforeEvents.entityHurt を同期で出す。アドオンのハンター HP はここで取り消して
/// ハンター HP へ振り替える（solo-leveling/hunter/health.ts。自分の差し込み 0.01 は replayingHits で見分けている）。
/// KDS は入れ子の before を出さなかったので、スキル（magic の applyDamage）の傷がそのままハートに入って即死していた（12/19 #1576）。
/// 入れ子では、ほかのパックの文脈へは入れない（同じ Runtime を使っている）ので、いま動いているパックだけに出す。
/// 返り値: None = 出さなかった / Some(None) = 取り消された / Some(Some(量))
pub fn player_hurt_before_nested(ctx: &rquickjs::Ctx, hurt: J, dmg: f32, cause: &str, by: J) -> Option<Option<f32>> {
    if !wants(k::HURT_B) || FRAME.with(|f| f.get()).is_none() || !super::engine_busy() {
        return None;
    }
    let name = EMITTED[first() + k::HURT_B];
    let f: rquickjs::Function = ctx.globals().get("__karo_before").ok()?;
    let ev = json!({ "hurt": hurt, "damage": dmg, "cause": cause, "by": by, "proj": J::Null });
    let r: String = match f.call((name, ev.to_string())) {
        Ok(s) => s,
        Err(e) => {
            super::report_err(ctx, name, e);
            return None;
        }
    };
    if r.is_empty() {
        return Some(Some(dmg));
    }
    let j: J = serde_json::from_str(&r).ok()?;
    if j["cancel"].as_bool() == Some(true) {
        return Some(None);
    }
    Some(Some(j["damage"].as_f64().map(|d| d as f32).unwrap_or(dmg)))
}

/// dealt: 体力（と衝撃吸収）から引いた量。None = 効かなかった。Some(0) は耐性 V で消えた傷（BDS は量 0 で出す）
pub fn player_hurt_after(s: &Session, dealt: Option<f32>, key: &str) {
    let d = DAMAGER.with(|d| d.borrow_mut().take());
    let Some(dealt) = dealt else { return };
    if wants(k::HURT) {
        let (by, proj) = d.unwrap_or((J::Null, None));
        after(k::HURT, json!({ "hurt": pdesc(s), "damage": dealt, "cause": with_proj(cause_of_key(key), &proj), "by": by, "proj": proj }));
    }
    if dealt > 0.0 && wants(k::HEALTH) {
        health_changed(pdesc(s), s.health + dealt, s.health.max(0.0));
    }
}

/// モブが死んだ（mobs の on_death）
pub fn mob_died(m: &Mob) {
    let last = LAST.with(|l| l.borrow_mut().remove(&m.rid));
    if !wants(k::DIE) {
        return;
    }
    let (cause, by) = last.unwrap_or(("none".into(), None));
    after(k::DIE, json!({ "dead": mdesc_full(m), "cause": cause, "by": by }));
}

/// プレイヤーが死んだ（players.rs の Died）
pub fn player_died(s: &Session, key: &str) {
    let last = LAST.with(|l| l.borrow_mut().remove(&s.runtime_id));
    if !wants(k::DIE) {
        return;
    }
    let (cause, by) = last.unwrap_or((cause_of_key(key).into(), None));
    after(k::DIE, json!({ "dead": pdesc(s), "cause": cause, "by": by }));
}

// ---- モブが出る・消える ----

thread_local! {
    /// 次に出るモブの entitySpawn の cause（繁殖の子は "Born"。born_scope で立てる）
    static SPAWN_CAUSE: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
}

/// f の間に出たモブの entitySpawn（after）の cause を "Born" にする（繁殖の子。BDS の EntityInitializationCause.Born）。
/// 前は繁殖の子も "Spawned" で、アドオンの繁殖の数え方（ストーリー・デイリークエスト）が進まなかった
pub fn born_scope<R>(f: impl FnOnce() -> R) -> R {
    let prev = SPAWN_CAUSE.with(|c| c.replace(Some("Born")));
    let r = f();
    SPAWN_CAUSE.with(|c| c.set(prev));
    r
}

/// 出た（Mobs::spawn_ex）。load は読み込み（チャンク・引き継ぎ）
pub fn mob_spawned(m: &Mob, load: bool) {
    let bit = if load { k::LOAD } else { k::SPAWN };
    if wants(bit) {
        let cause = if load { "Loaded" } else { SPAWN_CAUSE.with(|c| c.get()).unwrap_or("Spawned") };
        after(bit, json!({ "e": mdesc(m), "cause": cause }));
    }
}

/// 消える前（Mobs::remove）
pub fn mob_removing(m: &Mob) {
    LAST.with(|l| l.borrow_mut().remove(&m.rid));
    if wants(k::REMOVE_B) {
        before(k::REMOVE_B, json!({ "e": mdesc_full(m) }));
    }
    if wants(k::REMOVE) {
        after(k::REMOVE, json!({ "id": m.rid.to_string(), "t": m.def().id }));
    }
}

/// 効果が付いた（Mob・Session の add_effect）
pub fn effect_added(e: J, id: i32, amplifier: i32, ticks: i32) {
    if wants(k::EFFECT) {
        after(k::EFFECT, json!({ "e": e, "id": effect_name(id), "amp": amplifier, "dur": ticks }));
    }
}

const EFFECT_NAMES: &[&str] = &[
    "speed", "slowness", "haste", "mining_fatigue", "strength", "instant_health", "instant_damage", "jump_boost", "nausea", "regeneration", "resistance", "fire_resistance", "water_breathing",
    "invisibility", "blindness", "night_vision", "hunger", "weakness", "poison", "wither", "health_boost", "absorption", "saturation", "levitation", "fatal_poison", "conduit_power", "slow_falling",
    "darkness", "bad_omen", "village_hero", "trial_omen", "wind_charged", "weaving", "oozing", "infested", "raid_omen", "breath_of_the_nautilus",
];

/// 効果の番号 → 名前（"speed" など）
pub fn effect_name(id: i32) -> &'static str {
    EFFECT_NAMES.iter().copied().find(|n| crate::game::effects::id_of(n) == Some(id)).unwrap_or("unknown")
}

// ---- プレイヤーの操作（players.rs から。ワールドを全部持っている所） ----

/// runtime id の物（モブ・落ちている物・プレイヤー）
pub fn target_desc(sessions: &HashMap<ConnId, Session>, ents: &Entities, rid: u64) -> J {
    if let Some(m) = ents.mobs.list.get(&rid) {
        return mdesc(m);
    }
    if let Some(i) = ents.items.get(&rid) {
        return json!({ "id": rid.to_string(), "p": 0, "t": "minecraft:item", "l": i.pos, "d": i.dim });
    }
    match sessions.values().find(|s| s.runtime_id == rid) {
        Some(s) => pdesc(s),
        None => J::Null,
    }
}

/// モブがプレイヤーを殴る（mobs の Melee）: entityHitEntity・傷の相手
pub fn mob_melee(m: &Mob, s: &Session) {
    if wants(k::HIT_ENT) {
        after(k::HIT_ENT, json!({ "by": mdesc(m), "hit": pdesc(s) }));
    }
    super::kevents_dmg::clear_hit();
    damager(mdesc(m), None);
}

pub fn clear_damager() {
    DAMAGER.with(|d| d.borrow_mut().take());
    super::kevents_dmg::clear_hit();
}

/// プレイヤーが叩く（players.rs の Attack）: beforeEvents.playerItemAttackEntity（止めたら true）・afterEvents.entityHitEntity・傷の相手を置く
pub fn attack(sessions: &HashMap<ConnId, Session>, shared: &Shared, ents: &Entities, id: ConnId, target: u64) -> bool {
    if !wants_any(&[k::ATK_B, k::HIT_ENT, k::HURT, k::HURT_B, k::DIE]) && !super::kevents_dmg::wants_damage() {
        return false;
    }
    let Some(s) = sessions.get(&id) else { return false };
    let t = target_desc(sessions, ents, target);
    if t.is_null() {
        return false;
    }
    if wants(k::ATK_B) {
        let (ry, rp) = (s.yaw.to_radians(), s.pitch.to_radians());
        let dir = [-ry.sin() * rp.cos(), -rp.sin(), ry.cos() * rp.cos()];
        let r = before(k::ATK_B, json!({ "player": pdesc(s), "target": t, "item": idesc(shared, s.inv.held()), "aim": dir }));
        if cancelled(&r) {
            return true;
        }
    }
    if wants(k::HIT_ENT) {
        after(k::HIT_ENT, json!({ "by": pdesc(s), "hit": t }));
    }
    damager(pdesc(s), None);
    false
}

/// 触る前（playerInteractWithEntity）。止めたら true
pub fn interact_entity(sessions: &HashMap<ConnId, Session>, shared: &Shared, ents: &Entities, id: ConnId, target: u64) -> bool {
    if !wants(k::IWE_B) {
        return false;
    }
    let Some(s) = sessions.get(&id) else { return false };
    let t = target_desc(sessions, ents, target);
    if t.is_null() {
        return false;
    }
    let r = before(k::IWE_B, json!({ "player": pdesc(s), "target": t, "item": idesc(shared, s.inv.held()) }));
    cancelled(&r)
}

/// 触ったあと（playerInteractWithEntity）
pub fn interacted_entity(sessions: &HashMap<ConnId, Session>, shared: &Shared, ents: &Entities, id: ConnId, target: u64, before_item: Option<&crate::game::items::Stack>) {
    if !wants(k::IWE) {
        return;
    }
    let Some(s) = sessions.get(&id) else { return };
    let t = target_desc(sessions, ents, target);
    if !t.is_null() {
        after(k::IWE, json!({ "player": pdesc(s), "target": t, "before": idesc(shared, before_item), "item": idesc(shared, s.inv.held()) }));
    }
}

/// ブロックに触ったあと（playerInteractWithBlock）
pub fn interacted_block(s: &Session, shared: &Shared, pos: [i32; 3], face: u8, click: [f32; 3], before_item: Option<&crate::game::items::Stack>, first: bool) {
    if wants(k::IWB) {
        after(k::IWB, json!({ "player": pdesc(s), "block": bdesc_at(shared, pos), "face": face, "fl": click, "before": idesc(shared, before_item), "item": idesc(shared, s.inv.held()), "first": first }));
    }
    // 物を持ってブロックに使った: itemStartUseOn は押し始め（と、押し続けたまま別のブロックへ移ったとき）に 1 回。
    // itemStopUseOn は離したとき（繰り返しが USE_ON_GAP tick 来なくなった・別のブロックへ移った・押し直した）に 1 回。use_on_scan で見る
    if before_item.is_none() || !wants_any(&[k::USE_ON_START, k::USE_ON_STOP]) {
        return;
    }
    let now = USE_NOW.with(|c| c.get());
    let ev = json!({ "player": pdesc(s), "block": bdesc_at(shared, pos), "face": face, "item": idesc(shared, before_item) });
    let prev = USE_HOLD.with(|h| {
        let mut h = h.borrow_mut();
        let same = h.get(&s.runtime_id).is_some_and(|x| !first && x.0 == pos);
        if same {
            if let Some(x) = h.get_mut(&s.runtime_id) {
                x.2 = now;
            }
            return Err(());
        }
        Ok(h.insert(s.runtime_id, (pos, ev.clone(), now)))
    });
    let Ok(prev) = prev else { return };
    if let Some((_, old, _)) = prev {
        if wants(k::USE_ON_STOP) {
            after(k::USE_ON_STOP, old);
        }
    }
    if wants(k::USE_ON_START) {
        after(k::USE_ON_START, ev);
    }
}

/// 押し続けの繰り返しがこれだけ来なければ離したことにする（tick）
const USE_ON_GAP: u64 = 6;
thread_local! {
    /// ブロックへの使用を押し続けている人（runtime_id → 位置・itemStopUseOn に出す中身・最後に来た tick）
    static USE_HOLD: std::cell::RefCell<HashMap<u64, ([i32; 3], J, u64)>> = std::cell::RefCell::new(HashMap::new());
    static USE_NOW: Cell<u64> = const { Cell::new(0) };
}

/// 毎 tick: 押し続けが途切れた人に itemStopUseOn
pub fn use_on_scan(sessions: &HashMap<ConnId, Session>, tick: u64) {
    USE_NOW.with(|c| c.set(tick));
    let ended: Vec<J> = USE_HOLD.with(|h| {
        let mut h = h.borrow_mut();
        if h.is_empty() {
            return vec![];
        }
        let alive: std::collections::HashSet<u64> = sessions.values().map(|s| s.runtime_id).collect();
        let gone: Vec<u64> = h.iter().filter(|(r, x)| !alive.contains(r) || tick.saturating_sub(x.2) > USE_ON_GAP).map(|(r, _)| *r).collect();
        gone.into_iter().filter_map(|r| h.remove(&r)).map(|x| x.1).collect()
    });
    if wants(k::USE_ON_STOP) {
        for ev in ended {
            after(k::USE_ON_STOP, ev);
        }
    }
}

/// 使った（itemUse の after。click_air の前の持ち物で）
pub fn used(s: &Session, shared: &Shared) {
    if wants(k::USE) && s.inv.held().is_some() {
        after(k::USE, json!({ "player": pdesc(s), "item": idesc(shared, s.inv.held()) }));
    }
}

/// 次元を変えた（players.rs の DimChanged。前の位置は持っていないので今の位置）
pub fn dim_changed(s: &Session, old: i32) {
    if wants(k::DIM) {
        let l = [s.position[0], s.position[1] - 1.62, s.position[2]];
        after(k::DIM, json!({ "player": pdesc(s), "from": old, "to": s.dim, "fl": l, "tl": l }));
    }
}

/// ブロックに触る前（playerInteractWithBlock）。止めたら true
pub fn interact_block_before(s: &Session, shared: &Shared, pos: [i32; 3], face: u8, click: [f32; 3], first: bool) -> bool {
    if !wants(k::IWB_B) {
        return false;
    }
    let r = before(k::IWB_B, json!({ "player": pdesc(s), "block": bdesc_at(shared, pos), "face": face, "fl": click, "item": idesc(shared, s.inv.held()), "first": first }));
    cancelled(&r)
}

/// 壊す前（playerBreakBlock）。止めたら true
pub fn break_before(s: &Session, shared: &Shared, pos: [i32; 3], old: u32) -> bool {
    if !wants(k::BREAK_B) {
        return false;
    }
    let r = before(k::BREAK_B, json!({ "player": pdesc(s), "block": bdesc(shared, s.dim, pos, old), "item": idesc(shared, s.inv.held()) }));
    cancelled(&r)
}

/// 壊したあと（playerBreakBlock）
pub fn broke(s: &Session, shared: &Shared, pos: [i32; 3], old: u32, held_before: Option<&crate::game::items::Stack>) {
    if wants(k::BREAK) {
        after(k::BREAK, json!({ "player": pdesc(s), "block": bdesc_at(shared, pos), "old": bdesc(shared, s.dim, pos, old), "before": idesc(shared, held_before), "after": idesc(shared, s.inv.held()) }));
    }
}

/// 置いたあと（playerPlaceBlock）
pub fn placed(s: &Session, shared: &Shared, pos: [i32; 3]) {
    if wants(k::PLACE) {
        after(k::PLACE, json!({ "player": pdesc(s), "block": bdesc_at(shared, pos) }));
    }
}

/// 置く前（playerPlaceBlock）。止めたら true
/// 置く前。止めたら Err(())、続けるなら Ok(置き換える物)（独自コンポーネントの beforeOnPlayerPlace が permutationToPlace を書き換えたとき）
pub fn place_before(s: &Session, shared: &Shared, pos: [i32; 3], face: u8, click: [f32; 3], rid: u32) -> Result<Option<u32>, ()> {
    if !wants(k::PLACE_B) {
        return Ok(None);
    }
    let r = before(k::PLACE_B, json!({ "player": pdesc(s), "block": bdesc_at(shared, pos), "face": face, "fl": click, "perm": bdesc(shared, s.dim, pos, rid) }));
    if cancelled(&r) {
        return Err(());
    }
    Ok(r.as_ref().and_then(|j| j["place"].as_u64()).map(|x| x as u32).filter(|&x| x != rid && shared.blocks.by_hash(x).is_some()))
}

/// 使う前（itemUse）。止めたら true
pub fn use_before(s: &Session, shared: &Shared) -> bool {
    if !wants(k::USE_B) || s.inv.held().is_none() {
        return false;
    }
    let r = before(k::USE_B, json!({ "player": pdesc(s), "item": idesc(shared, s.inv.held()) }));
    cancelled(&r)
}

/// 爆発の前。止めたら None、続けるなら壊すブロック（変えられる）
pub fn explosion_before(shared: &Shared, dim: i32, source: J, blocks: &[[i32; 3]]) -> Option<Vec<[i32; 3]>> {
    EXPL_CANCEL.with(|c| c.set(false));
    if !wants(k::EXPL_B) {
        return Some(blocks.to_vec());
    }
    let list: Vec<J> = blocks.iter().map(|&p| bdesc_at(shared, p)).collect();
    let r = before(k::EXPL_B, json!({ "d": dim, "source": source, "blocks": list }));
    if cancelled(&r) {
        EXPL_CANCEL.with(|c| c.set(true));
        return None;
    }
    match r.as_ref().and_then(|j| j["blocks"].as_array()) {
        Some(a) => Some(a.iter().filter_map(|b| serde_json::from_value::<[i32; 3]>(b["p"].clone()).ok()).collect()),
        None => Some(blocks.to_vec()),
    }
}

/// 直前の爆発が before で取り消されたか（読んだら戻す）
pub(crate) fn take_explosion_cancelled() -> bool {
    EXPL_CANCEL.with(|c| c.replace(false))
}

/// 爆発した（after。壊したブロックは壊す前の種類で）
pub fn exploded(shared: &Shared, dim: i32, source: J, blocks: &[[i32; 3]], olds: &[u32]) {
    if !wants(k::EXPL) {
        return;
    }
    let list: Vec<J> = blocks.iter().zip(olds).map(|(&p, &r)| bdesc(shared, dim, p, r)).collect();
    after(k::EXPL, json!({ "d": dim, "source": source, "blocks": list }));
}

/// 爆発の元（モブ）の印。購読が無ければ作らない
pub fn explosion_wanted() -> bool {
    active() && wants_any(&[k::EXPL, k::EXPL_B])
}

/// 使う（click_air）を players.rs へ回すか（itemUse を購読しているときだけ）
pub fn defer_use() -> bool {
    active() && wants_any(&[k::USE, k::USE_B])
}

// ---- 使う・持ち替え・振る（session.rs・survival.rs から。積むだけ） ----

/// 使い始め・食べ終わり・放した（itemStartUse・itemCompleteUse・itemReleaseUse）
pub fn item_use(bit: usize, s: &Session, shared: &Shared, item: Option<&crate::game::items::Stack>, dur: i64) {
    if wants(bit) {
        after(bit, json!({ "player": pdesc(s), "item": idesc(shared, item), "dur": dur }));
    }
}

/// ホットバーの選択を変えた（MobEquipment）
pub fn slot_changed(s: &Session, shared: &Shared, prev: u8, now: u8) {
    // まだスクリプトにいない人（入ったばかり・本体の入れ替えで入り直す途中）の持ち替えは出さない。
    // 出すと player が undefined になる（12/20 入れ替えのたびに Earth のアドオンが「cannot read property 'id' of undefined」を 6 件出していた）。
    // BDS も、スクリプトに現れる前の人の持ち替えは出さない
    if wants(k::SLOT) && prev != now && st(|x| x.id_of.contains_key(&s.runtime_id)).unwrap_or(false) {
        after(k::SLOT, json!({ "player": pdesc(s), "prev": prev, "now": now, "item": idesc(shared, s.inv.main.get(now as usize).and_then(|x| x.as_ref())) }));
    }
}

/// 腕を振った（Animate 1）。source: Attack / Mine / UseItem / None など
pub fn swing(s: &Session, shared: &Shared, source: &str) {
    if wants(k::SWING) {
        after(k::SWING, json!({ "player": pdesc(s), "src": source, "item": idesc(shared, s.inv.held()) }));
    }
}

/// ボタンの入力（ジャンプ・しゃがむ）。button: Jump / Sneak
pub fn button_input(s: &Session, button: &str, pressed: bool) {
    // スクリプトにまだ出ていない人（入った直後・サーバー移動の引き継ぎ直後）は出さない。
    // 出すと player が undefined になり、アドオンの event.player.id で TypeError になっていた（12/19 Earth で 15 回）。
    // BDS も、ワールドに出る前の人のボタン入力はイベントにしない（推測。出ていない人の Player は作れない）
    if !st(|x| x.id_of.contains_key(&s.runtime_id)).unwrap_or(false) {
        return;
    }
    if wants(k::BUTTON_IN) {
        after(k::BUTTON_IN, json!({ "player": pdesc(s), "button": button, "state": if pressed { "Pressed" } else { "Released" } }));
    }
}

/// ボタンの印（JumpDown・SneakDown）が変わったら playerButtonInput（押した・離した）。prev は前の入力の印
pub fn buttons(s: &Session, prev: u128, now: u128) {
    if !wants(k::BUTTON_IN) {
        return;
    }
    use crate::proto::packets::input as fl;
    for (bit, name) in [(fl::JUMP_DOWN, "Jump"), (fl::SNEAK_DOWN, "Sneak")] {
        let (a, b) = (prev & (1u128 << bit) != 0, now & (1u128 << bit) != 0);
        if a != b {
            button_input(s, name, b);
        }
    }
}

/// ゲームモードが変わった（0 survival 1 creative 2 adventure 3 spectator）
pub fn gamemode_changed(s: &Session, from: i32, to: i32) {
    if wants(k::GAMEMODE) && from != to {
        after(k::GAMEMODE, json!({ "player": pdesc(s), "from": from, "to": to }));
    }
}


// ---- ボタン・レバー・感圧板・叩いたブロック・飛び道具・拾う・落とす・持ち物・クラフト・飼い慣らす・入れ物 ----

/// プレイヤーの次元でブロックを読む
fn bdesc_in(shared: &Shared, dim: i32, p: [i32; 3]) -> J {
    let _d = crate::game::dim::enter(dim);
    bdesc_at(shared, p)
}

/// ボタンを押した（blocks/mod.rs）
pub fn button_pushed(s: &Session, shared: &Shared, p: [i32; 3]) {
    if wants(k::BUTTON) {
        after(k::BUTTON, json!({ "source": pdesc(s), "block": bdesc_in(shared, s.dim, p) }));
    }
}

/// レバーを倒した（blocks/mod.rs）
pub fn lever_action(s: &Session, shared: &Shared, p: [i32; 3], on: bool) {
    if wants(k::LEVER) {
        after(k::LEVER, json!({ "player": pdesc(s), "block": bdesc_in(shared, s.dim, p), "on": on }));
    }
}

/// 感圧板が押された（redstone/mod.rs。強さが上がったとき）
pub fn plate_pushed(source: J, shared: &Shared, dim: i32, p: [i32; 3], rid: u32, prev: u8, now: u8) {
    after(k::PLATE, json!({ "source": source, "block": bdesc(shared, dim, p, rid), "prev": prev, "power": now }));
}

/// プレイヤーがブロックを叩いた（session.rs の PlayerAction 0 = 壊し始め）
pub fn hit_block(s: &Session, shared: &Shared, p: [i32; 3], face: i32) {
    if wants(k::HIT_BLOCK) {
        after(k::HIT_BLOCK, json!({ "by": pdesc(s), "block": bdesc_in(shared, s.dim, p), "face": face }));
    }
}

/// 壊し始めた・やめた（session.rs の PlayerAuthInput のブロック操作 0・1）。名前で引く（world1::bit）
pub fn breaking(s: &Session, shared: &Shared, p: [i32; 3], face: i32, cancel: bool, progress: f32) {
    let bit = crate::script::host::world1::bit(if cancel { "WorldAfterEvents.playerCancelBreakingBlock" } else { "WorldAfterEvents.playerStartBreakingBlock" });
    if wants(bit) {
        after(bit, json!({ "player": pdesc(s), "block": bdesc_in(shared, s.dim, p), "face": face, "item": idesc(shared, s.inv.held()), "progress": progress.clamp(0.0, 1.0) }));
    }
}

/// しゃがんだ・立った（session.rs の入力フラグ）
pub fn sneaking(s: &Session, start: bool) {
    let bit = crate::script::host::world1::bit(if start { "WorldAfterEvents.entityStartSneaking" } else { "WorldAfterEvents.entityStopSneaking" });
    if wants(bit) {
        after(bit, json!({ "e": pdesc(s) }));
    }
}

/// 飛び道具が当たった（mobs/arrows.rs）。proj は写し（矢はまだ Entity として触れない）
pub fn projectile_hit(proj: J, source: J, dim: i32, at: [f32; 3], vel: [f32; 3], entity: Option<J>, block: Option<(J, i32)>) {
    match (entity, block) {
        (Some(e), _) if wants(k::PROJ_ENT) => after(k::PROJ_ENT, json!({ "proj": proj, "src": source, "d": dim, "l": at, "v": vel, "hit": e })),
        (None, Some((b, face))) if wants(k::PROJ_BLOCK) => after(k::PROJ_BLOCK, json!({ "proj": proj, "src": source, "d": dim, "l": at, "v": vel, "block": b, "face": face })),
        _ => {}
    }
}

/// 拾う前（entities.rs）。止めたら true
pub fn pickup_before(player: J, item: J) -> bool {
    cancelled(&before(k::PICKUP_B, json!({ "e": player, "item": item })))
}

/// 拾った（entities.rs）。拾った数だけの持ち物
pub fn picked_up(s: &Session, shared: &Shared, st: &crate::game::items::Stack) {
    after(k::PICKUP, json!({ "e": pdesc(s), "items": [idesc(shared, Some(st))] }));
}

/// 投げ捨てた（players.rs の Drop）。items は落ちている物の runtime id
pub fn dropped(s: &Session, sessions: &HashMap<ConnId, Session>, ents: &Entities, items: &[u64]) {
    if !wants(k::DROP) || items.is_empty() {
        return;
    }
    let list: Vec<J> = items.iter().map(|&r| target_desc(sessions, ents, r)).filter(|j| !j.is_null()).collect();
    after(k::DROP, json!({ "e": pdesc(s), "items": list }));
}

thread_local! {
    /// 持ち物の写し（runtime id → main の 36 枠）。playerInventoryItemChange を購読しているときだけ持つ
    static INV_SNAP: RefCell<HashMap<u64, Vec<Option<crate::game::items::Stack>>>> = RefCell::new(HashMap::new());
}

/// 毎 tick（script::tick の初め）。持ち物の枠が変わったら playerInventoryItemChange
pub fn inv_scan(sessions: &HashMap<ConnId, Session>, shared: &Shared) {
    if !wants(k::INV) {
        return;
    }
    fn norm(x: Option<&crate::game::items::Stack>) -> Option<&crate::game::items::Stack> {
        x.filter(|s| !s.is_empty())
    }
    INV_SNAP.with(|m| {
        let mut m = m.borrow_mut();
        let mut seen = Vec::with_capacity(sessions.len());
        for s in sessions.values() {
            if s.state != State::InGame {
                continue;
            }
            seen.push(s.runtime_id);
            let cur = &s.inv.main;
            let Some(old) = m.get_mut(&s.runtime_id) else {
                m.insert(s.runtime_id, cur.clone());
                continue;
            };
            if old.len() != cur.len() {
                *old = cur.clone();
                continue;
            }
            for i in 0..cur.len() {
                let (a, b) = (norm(old[i].as_ref()), norm(cur[i].as_ref()));
                let (same, qty) = match (a, b) {
                    (None, None) => (true, false),
                    (Some(x), Some(y)) if x.same_kind(y) => (x.count == y.count, true),
                    _ => (false, false),
                };
                if same {
                    continue;
                }
                let ty = if i < 9 { "Hotbar" } else { "Inventory" };
                after(k::INV, json!({ "player": pdesc(s), "slot": i, "type": ty, "before": idesc(shared, a), "item": idesc(shared, b), "q": qty }));
                old[i] = cur[i].clone();
            }
        }
        if m.len() != seen.len() {
            m.retain(|k, _| seen.contains(k));
        }
    });
}

/// クラフトした（session.rs。ItemStackRequest の CraftRecipe が通ったあと）。block は開いている作業台
pub fn crafted(s: &Session, shared: &Shared, recipes: &[(u32, u8)], block: Option<[i32; 3]>) {
    if !wants(k::CRAFT) {
        return;
    }
    let b = block.map(|p| bdesc_in(shared, s.dim, p)).unwrap_or(J::Null);
    for &(recipe, times) in recipes {
        let Some(r) = shared.tables.recipes.get(&recipe) else { continue };
        for o in &r.outputs {
            let mut st = o.clone();
            st.count = st.count.saturating_mul(times.max(1));
            after(k::CRAFT, json!({ "player": pdesc(s), "item": idesc(shared, Some(&st)), "block": b }));
        }
    }
}

/// 飼い慣らす前（BDS 1.26.66: tameable.tame() でも出る。12/8 pl-probe）。false なら止める
pub fn tamed_before(m: &Mob, by: Option<&Session>) -> bool {
    let bit = crate::script::host::world1::bit("WorldBeforeEvents.entityTamed");
    if !wants(bit) {
        return true;
    }
    !cancelled(&before(bit, json!({ "e": mdesc(m), "by": by.map(pdesc).unwrap_or(J::Null) })))
}

/// 飼い慣らした（mobs の life.rs・ride.rs）
pub fn tamed(m: &Mob, by: Option<&Session>) {
    if wants(k::TAMED) {
        after(k::TAMED, json!({ "e": mdesc(m), "by": by.map(pdesc).unwrap_or(J::Null) }));
    }
}

/// 入れ物を開けた・閉じた（blocks/mod.rs）
pub fn container(s: &Session, shared: &Shared, p: [i32; 3], open: bool) {
    let bit = if open { k::C_OPEN } else { k::C_CLOSE };
    if wants(bit) {
        after(bit, json!({ "player": pdesc(s), "block": bdesc_in(shared, s.dim, p) }));
    }
}

/// 飛び道具が消えた（mobs の arrows.rs・thrown.rs）: entityRemove と、その動的プロパティを捨てる（BDS と同じく消えた物の分は残さない）
pub fn proj_gone(rid: u64, ty: &str) {
    if !active() {
        return;
    }
    owner_gone(rid);
    if wants(k::REMOVE) {
        after(k::REMOVE, json!({ "id": rid.to_string(), "t": ty }));
    }
}

#[cfg(test)]
thread_local! {
    /// 単体試験: owner_gone に来た番号
    pub static GONE_SEEN: std::cell::RefCell<Vec<u64>> = const { std::cell::RefCell::new(vec![]) };
}

/// エンティティが本当に消えた: 動的プロパティを捨てる（すぐではなく store::GONE_GRACE のあと）。
/// チャンクの手放し・入れ替え・巣箱やバケツへの出入りのように、記録に残って戻ってくる物では呼ばない（ペット・NPC・店の値が消える）。
/// 12/23 まで飛び道具でしか捨てず、倒したダンジョンの敵の分がたまり続けた（1 週間で 7 万体・134 万件）
pub fn owner_gone(rid: u64) {
    #[cfg(test)]
    GONE_SEEN.with(|g| g.borrow_mut().push(rid));
    if active() {
        st(|s| s.store.owner_gone(rid));
    }
}

/// モブ以外の物（落ちた物・釣りの浮き・矢・トライデント・投げた物・火の玉・花火・火のついた TNT）が出た: entitySpawn（cause "Spawned"）。
/// 飛び道具は 12/23 まで出ておらず、MakeCountry がレンジャーの矢へダメージを書き込めなかった（BDS 1.26.70.3・gt-ops/OpTs・OpTu）。
/// BDS はどの実体でも entitySpawn を出す（index.d.ts: "This event fires when an entity is spawned."）。
/// 12/20 まで KDS はモブだけで、落ちた物と浮きでは出ていなかった。MakeCountry の特殊釣り（domain/fishing/player-fishing-after-event.ts）は
/// 浮きの entitySpawn（持ち主）・浮きの beforeEvents.entityRemove・釣れた物の entitySpawn で釣果を見つけて差し替えるので、
/// KDS ではバニラの魚のままだった（チケット #1602）。
pub fn other_spawned(rid: u64, ty: &str, pos: [f32; 3], dim: i32) {
    other_spawned_as(rid, ty, pos, dim, "Spawned");
}

pub fn other_spawned_as(rid: u64, ty: &str, pos: [f32; 3], dim: i32, cause: &str) {
    if wants(k::SPAWN) {
        after(k::SPAWN, json!({ "e": { "id": rid.to_string(), "p": 0, "t": ty, "l": pos, "d": dim }, "cause": cause }));
    }
}

/// 経験値オーブ・落ちるブロック・効果の雲・エンダーアイが消える（一覧から外す前に呼ぶ）: entityRemove の before・after を出し、動的プロパティとタグを捨てる。
/// died（kill()・/kill）なら entityDie（selfDestruct）も。entityHurt は出ない（BDS 1.26.70.3 12/23・bp/OpVb）
pub fn light_removing(rid: u64, ty: &str, pos: [f32; 3], dim: i32, died: bool) {
    if !active() {
        return owner_gone(rid);
    }
    let sh = super::shared();
    if wants(k::REMOVE_B) || (died && wants(k::DIE)) {
        let tags = sh.as_ref().and_then(|sh| sh.ws.entity_tags.lock().ok().and_then(|g| g.get(&rid).cloned())).unwrap_or_default();
        let e = json!({ "id": rid.to_string(), "p": 0, "t": ty, "l": pos, "d": dim, "g": tags });
        if wants(k::REMOVE_B) {
            before(k::REMOVE_B, json!({ "e": e }));
        }
        if died && wants(k::DIE) {
            after(k::DIE, json!({ "dead": e, "cause": "selfDestruct", "by": J::Null }));
        }
    }
    if let Some(mut g) = sh.as_ref().and_then(|sh| sh.ws.entity_tags.lock().ok()) {
        g.remove(&rid);
    }
    proj_gone(rid, ty);
}

/// 釣りの浮きが消える（巻いた・持ち替えた・離れた）: beforeEvents.entityRemove（その場で。写しつき）→ afterEvents.entityRemove。
/// 浮きは ents.mobs.hooks から外したあとに呼ぶので、JS の removedEntity は写し（種類・位置・次元）で答える。
pub fn hook_gone(rid: u64, pos: [f32; 3], dim: i32) {
    if !active() {
        return;
    }
    if wants(k::REMOVE_B) {
        before(k::REMOVE_B, json!({ "e": { "id": rid.to_string(), "p": 0, "t": "minecraft:fishing_hook", "l": pos, "d": dim } }));
    }
    proj_gone(rid, "minecraft:fishing_hook");
}

/// 使うのをやめた（survival.rs の release）
pub fn item_stop(s: &Session, shared: &Shared, item: Option<&crate::game::items::Stack>, dur: i64) {
    if wants(k::USE_STOP) {
        after(k::USE_STOP, json!({ "player": pdesc(s), "item": idesc(shared, item), "dur": dur }));
    }
}

/// 持ち物の画面でカーソルに掴んだ・カーソルから置いた（session.rs。ItemStackRequest が通ったあと）
pub fn cursor(s: &Session, shared: &Shared, moves: &[(bool, crate::game::items::Stack)]) {
    for (grab, st) in moves {
        let bit = if *grab { k::GRAB } else { k::RELEASE };
        if wants(bit) {
            after(bit, json!({ "player": pdesc(s), "item": idesc(shared, Some(st)) }));
        }
    }
}

/// エモート（session.rs の Emote）
pub fn emote(s: &Session, piece: &str) {
    if wants(k::EMOTE) {
        after(k::EMOTE, json!({ "player": pdesc(s), "piece": piece }));
    }
}

/// server-net の PacketId の名前（よく使うものだけ。ほかは見張れない）
const PACKET_NAMES: &[(u32, &str)] = &[
    (1, "LoginPacket"),
    (9, "TextPacket"),
    (19, "MovePlayerPacket"),
    (30, "InventoryTransactionPacket"),
    (31, "MobEquipmentPacket"),
    (33, "InteractPacket"),
    (34, "BlockPickRequestPacket"),
    (36, "PlayerActionPacket"),
    (44, "AnimatePacket"),
    (45, "RespawnPacket"),
    (47, "ContainerClosePacket"),
    (48, "PlayerHotbarPacket"),
    (69, "RequestChunkRadiusPacket"),
    (77, "CommandRequestPacket"),
    (93, "PlayerSkinPacket"),
    (97, "BookEditPacket"),
    (98, "NpcRequestPacket"),
    (101, "ModalFormResponsePacket"),
    (113, "SetLocalPlayerAsInitializedPacket"),
    (123, "LevelSoundEventPacket"),
    (129, "ClientCacheStatusPacket"),
    (138, "EmotePacket"),
    (144, "PlayerAuthInputPacket"),
    (147, "ItemStackRequestPacket"),
];

thread_local! {
    /// 見張るパケット（packetReceive の monitoredPacketIds）。全部を見張るのは重いので受けない
    static NET_WATCH: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
}

/// JS の packetReceive.subscribe から（N.net_watch）。知らない名前は false
pub(crate) fn net_watch(name: &str) -> bool {
    // 受け持ち 1: 表に無い名前は全部の表（host/world1.rs の PACKET_IDS）から
    let Some(id) = PACKET_NAMES.iter().find(|(_, n)| *n == name).map(|x| x.0).or_else(|| super::host::world1::pk_id(name)) else { return false };
    NET_WATCH.with(|w| {
        let mut w = w.borrow_mut();
        if !w.contains(&id) {
            w.push(id);
        }
    });
    true
}

/// 受けたパケット（session.rs の handle_packet の前）。見張っている種類なら before をその場で呼ぶ。
/// 返すのは cancel されたか（true ならそのパケットを捨てる。BDS と同じ）
#[inline]
pub fn packet_received(s: &Session, pid: u32, size: usize) -> bool {
    if !NET_WATCH.with(|w| { let w = w.borrow(); !w.is_empty() && w.contains(&pid) }) {
        return false;
    }
    let name = PACKET_NAMES.iter().find(|(i, _)| *i == pid).map(|x| x.1).unwrap_or_else(|| super::host::world1::pk_name(pid));
    cancelled(&before(k::PACKET, json!({ "player": pdesc(s), "pid": name, "size": size })))
}

// ---- 受け持ち 2 の残り（12/7）: 独自イベント・実体の入れ物・回復・体力・入力・名札・効果とゲームモードの before ----

/// 独自の実体の出来事（custom::fire）。足した・外した component_groups を添える
pub fn dd_trigger(m: &Mob, name: &str, added: &[String], removed: &[String]) {
    if wants(k::DD_TRIGGER) {
        after(k::DD_TRIGGER, json!({ "e": mdesc(m), "id": name, "add": added, "rm": removed }));
    }
}

/// 実体（馬・チェスト付きトロッコ・ボート）の持ち物を開けた・閉じた（mobs/ride.rs）
pub fn entity_container(s: &Session, m: &Mob, open: bool) {
    let bit = if open { k::E_OPEN } else { k::E_CLOSE };
    if wants(bit) {
        after(bit, json!({ "e": mdesc(m), "player": pdesc(s) }));
    }
}

/// 回復の前。返すのは回復する量（止められたら 0）。cause は EntityHealCause（Heal・Regeneration・SelfHeal・TotemOfUndying）
pub fn healing(e: impl FnOnce() -> J, amount: f32, cause: &str) -> f32 {
    if !wants(k::HEAL_B) || amount <= 0.0 {
        return amount;
    }
    let r = before(k::HEAL_B, json!({ "e": e(), "heal": amount, "cause": cause }));
    if cancelled(&r) {
        return 0.0;
    }
    r.and_then(|j| j["heal"].as_f64()).map(|v| v.max(0.0) as f32).unwrap_or(amount)
}

/// 回復した（after）と体力が変わった
pub fn healed(e: impl FnOnce() -> J, old: f32, new: f32, cause: &str) {
    if new <= old || !wants_any(&[k::HEAL, k::HEALTH]) {
        return;
    }
    let e = e();
    if wants(k::HEAL) {
        after(k::HEAL, json!({ "e": e, "heal": new - old, "cause": cause }));
    }
    health_changed(e, old, new);
}

/// 体力が変わった（傷・回復・スクリプト）
pub fn health_changed(e: J, old: f32, new: f32) {
    if wants(k::HEALTH) && old != new {
        after(k::HEALTH, json!({ "e": e, "old": old, "new": new }));
    }
}

thread_local! {
    /// プレイヤーの runtime id → 最後の入力モード（PlayerAuthInput の InputMode: 1 マウス・2 タッチ・3 ゲームパッド・4 モーション）
    static INPUT_MODES: RefCell<HashMap<u64, u32>> = RefCell::new(HashMap::new());
}

/// PlayerAuthInput の入力モード（毎回来る。変わったときだけ出す）
pub fn input_mode(s: &Session, mode: u32) {
    if !wants(k::INPUT_MODE) {
        return;
    }
    let prev = INPUT_MODES.with(|m| m.borrow_mut().insert(s.runtime_id, mode));
    if let Some(p) = prev.filter(|&p| p != mode) {
        after(k::INPUT_MODE, json!({ "player": pdesc(s), "prev": p, "now": mode }));
    }
}

/// inputpermission で許可を変えた（category は InputPermissionCategory の番号）
pub fn input_perm(s: &Session, category: u32, enabled: bool) {
    if wants(k::INPUT_PERM) {
        after(k::INPUT_PERM, json!({ "player": pdesc(s), "cat": category, "on": enabled }));
    }
}

/// 名札で名前を付けた（mobs/life.rs）
pub fn name_tag(s: &Session, m: &Mob, prev: Option<&str>) {
    if wants(k::NAME_TAG) {
        after(k::NAME_TAG, json!({ "player": pdesc(s), "e": mdesc(m), "prev": prev, "name": m.name }));
    }
}

/// 効果を付ける前。None なら止める、Some なら長さ（変えられる）
pub fn effect_before(e: impl FnOnce() -> J, id: i32, ticks: i32) -> Option<i32> {
    if !wants(k::EFFECT_B) {
        return Some(ticks);
    }
    let r = before(k::EFFECT_B, json!({ "e": e(), "id": effect_name(id), "dur": ticks }));
    if cancelled(&r) {
        return None;
    }
    Some(r.and_then(|j| j["dur"].as_i64()).map(|v| v as i32).unwrap_or(ticks))
}

/// ゲームモードを変える前。None なら止める、Some なら変える先（変えられる）
pub fn gamemode_before(s: &Session, from: i32, to: i32) -> Option<i32> {
    if !wants(k::GAMEMODE_B) || from == to {
        return Some(to);
    }
    let r = before(k::GAMEMODE_B, json!({ "player": pdesc(s), "from": from, "to": to }));
    if cancelled(&r) {
        return None;
    }
    Some(r.and_then(|j| j["to"].as_i64()).map(|v| v as i32).unwrap_or(to))
}

// ---- 独自アイテムの耐久（ItemCustomComponent.onBeforeDurabilityDamage。63-item-more.js の __karo_item_dd） ----
thread_local! {
    /// onBeforeDurabilityDamage を持つ独自コンポーネントが登録されたか（N.idd_on）
    static ITEM_DD: Cell<bool> = const { Cell::new(false) };
}

pub(crate) fn want_item_dd() {
    ITEM_DD.with(|c| c.set(true));
}

/// onBeforeDurabilityDamage を呼ぶことがあるか（呼ぶ側が相手の写しを作るかどうか）
pub fn item_dd_on() -> bool {
    ITEM_DD.with(|c| c.get())
}

/// 殴って手の物の耐久が減る直前（その場で JS を呼ぶ）。JS が書き換えた量を返す（呼べなければ n のまま）。
/// 独自アイテム（minecraft: 以外）だけ。/damage・applyDamage では呼ばない（BDS 1.26.66 も呼ばず減らさない。dur-probe で撮った）
pub fn item_durability_before(shared: &Shared, item: &crate::game::items::Stack, by: J, hit: J, n: i32) -> i32 {
    if !ITEM_DD.with(|c| c.get()) || shared.tables.name(item.id).starts_with("minecraft:") {
        return n;
    }
    let Some(h) = FRAME.with(|f| f.get()) else { return n };
    let arg = json!({ "item": idesc(shared, Some(item)), "by": by, "hit": hit, "dd": n }).to_string();
    ENGINE.with(|e| {
        let Ok(g) = e.try_borrow_mut() else { return n };
        let Some(eng) = g.as_ref() else { return n };
        let _hg = set_host(h);
        let mut cur = n;
        for p in &eng.packs {
            p.ctx.with(|ctx| {
                let Ok(f) = ctx.globals().get::<_, Function>("__karo_item_dd") else { return };
                watch(Duration::from_secs(10));
                let r = f.call::<_, f64>((arg.as_str(), cur));
                unwatch();
                match r {
                    Ok(x) if x.is_finite() => cur = x as i32,
                    Ok(_) => {}
                    Err(e) => report_err(&ctx, &format!("{} の onBeforeDurabilityDamage", p.name), e),
                }
                drain(&ctx, &p.name);
            });
        }
        cur
    })
}

#[cfg(test)]
mod born_cause_tests {
    use super::*;

    #[test]
    fn born_scope_sets_and_restores() {
        assert_eq!(SPAWN_CAUSE.with(|c| c.get()), None);
        let inner = born_scope(|| SPAWN_CAUSE.with(|c| c.get()));
        assert_eq!(inner, Some("Born"));
        assert_eq!(SPAWN_CAUSE.with(|c| c.get()), None);
    }
}
