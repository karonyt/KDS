//! 足りなかったコマンド（12/7）: /ride・/event entity・/changesetting・/scriptevent（受け口だけ）。
//!
//! 形は data/vanilla/1.26.66/commands.json の overloads のとおり。返事の言葉の鍵は BDS の表に無いので確かめていない
//! （commands.json にあるのは description だけ）。成功の数（SuccessCount）は BDS と同じく対象の数。
//!
//! - /ride <乗る物> start_riding <乗られる物> [teleport_rider|teleport_ride] [if_group_fits|until_full]・stop_riding・
//!   <乗られる物> evict_riders・summon_rider <種類> [出来事] [名前]・<乗る物> summon_ride <種類> [出来事] [名前]
//!   モブがモブに乗る（mobs/ride.rs の mob_riders。Mob.mount）。人がモブに乗るのは ride::mount（乗れるモブだけ）。
//!   未: 人の上に乗る・乗せる数の上限（if_group_fits/until_full は読むだけ）・乗っている形の保存。
//! - /event entity <対象> <出来事>: 独自モブ（行動パック）の出来事を起こす（mobs/custom.rs の fire）。バニラのモブは minecraft:on_tame だけ。
//! - /changesetting allow-cheats <bool>（動いている間だけ。server.properties は書かない）・difficulty <名前|数>。
//! - /scriptevent <id> <message>: スクリプトの担当が受け取る口だけ（take_script_events）。ここからは何も送らない。

use super::commands::{syntax, targets, Ctx, Ent, Out, W};
use super::cmd_parse::Args;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Mutex;

/// allow-cheats の上書き（0 = 設定のまま・1 = false・2 = true）
static CHEATS: AtomicU8 = AtomicU8::new(0);

/// いまの allow-cheats（/changesetting で変えたもの、無ければ server.properties）
pub fn cheats(cfg: &crate::config::Config) -> bool {
    match CHEATS.load(Ordering::Relaxed) {
        1 => false,
        2 => true,
        _ => cfg.allow_cheats,
    }
}

/// /scriptevent で来たもの（id・message・出どころ）。スクリプト（src/script/）が take_script_events で取り出す
#[derive(Clone, Debug)]
pub struct ScriptEvent {
    pub id: String,
    pub message: String,
    /// 実行した人（プレイヤー名）。コマンドブロック・サーバーなら None
    pub source: Option<String>,
    /// 実行の位置と次元
    pub pos: [f64; 3],
    pub dim: i32,
}

static SCRIPT_EVENTS: Mutex<Vec<ScriptEvent>> = Mutex::new(Vec::new());

/// スクリプトの担当向け: 溜まった /scriptevent を全部取り出す（取り出されないと 256 件で古いものから捨てる）
pub fn take_script_events() -> Vec<ScriptEvent> {
    SCRIPT_EVENTS.lock().map(|mut v| std::mem::take(&mut *v)).unwrap_or_default()
}

pub fn scriptevent(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    let Some(id) = a.next() else { return syntax(a, o) };
    // id は名前空間つき（BDS: "namespace:id"。minecraft: は使えない）
    if !id.contains(':') || id.starts_with("minecraft:") {
        return o.err("commands.scriptevent.invalidNamespace", vec![]);
    }
    let message = a.rest().unwrap_or("").to_string();
    let source = match ctx.executor {
        Some(Ent::Player(p)) => w.sessions.get(&p).map(|s| s.identity.display_name.clone()),
        _ => None,
    };
    if let Ok(mut v) = SCRIPT_EVENTS.lock() {
        if v.len() >= 256 {
            v.remove(0);
        }
        v.push(ScriptEvent { id: id.clone(), message, source, pos: ctx.pos, dim: ctx.dim });
    }
    o.ok("Script event %%s has been sent", vec![id]);
}

pub fn changesetting(w: &mut W, a: &mut Args, o: &mut Out) {
    if !a.eat("allow-cheats") {
        return syntax(a, o);
    }
    let Some(v) = a.boolean() else { return syntax(a, o) };
    CHEATS.store(if v { 2 } else { 1 }, Ordering::Relaxed);
    // コマンドの一覧を送り直す（チートのコマンドが出る/消える）
    for s in w.sessions.values_mut().filter(|s| s.state == super::session::State::InGame) {
        let p = s.permission;
        s.set_permission(p, v);
    }
    eprintln!("changesetting: allow-cheats = {v}（動いている間だけ）");
    o.ok("commands.changesetting.success", vec!["allow-cheats".into(), v.to_string()]);
}

/// /event entity <対象> <出来事>
pub fn event(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    if !a.eat("entity") {
        return syntax(a, o);
    }
    let Some(ts) = targets(w, ctx, a, o, false) else { return };
    let Some(ev) = a.next().map(|e| super::cmd_parse::unquote(&e)) else { return syntax(a, o) };
    let mut n = 0;
    let first_ty = ts.first().map(|e| w.type_id(*e).to_string()).unwrap_or_default();
    let mut done: Vec<String> = vec![];
    for e in ts {
        let Ent::Mob(r) = e else { continue };
        let (before, ty) = (n, w.type_id(e).to_string());
        if let Some(m) = w.ents.mobs.list.get_mut(&r) {
            if m.def().custom.is_some() {
                super::mobs::custom::fire(m, &ev, w.rng);
                n += 1;
            } else if super::mobs::tame::on_event(m, &ev) {
                // 飼う動物・小さな動物の出来事（on_tame・on_trust・become_angry など。mobs/tame.rs）
                n += 1;
            } else if ev == "minecraft:on_tame" && (m.def().ride.is_some() || m.def().tame.is_some()) {
                m.tamed = true;
                m.meta_dirty = true;
                n += 1;
            }
        }
        if n > before {
            done.push(ty);
        }
    }
    if n == 0 {
        // 2 つ目は相手の種類（12/8 BDS で確かめた: ["minecraft:nosuch" "minecraft:player"]）
        return o.err("commands.event.error.failed", vec![ev, first_ty]);
    }
    // できた相手の種類を並べる（12/22 BDS）
    o.ok("commands.event.success", vec![ev, done.join(", ")]);
    o.success += done.len() as u32 - 1;
}

/// モブを乗せる（rider が mob の上に）。乗せたら true
pub(crate) fn mob_on_mob(w: &mut W, rider: u64, ride: u64) -> bool {
    if rider == ride {
        return false;
    }
    let mobs = &mut w.ents.mobs;
    let Some(v) = mobs.list.get(&ride).filter(|x| x.dead.is_none()).map(|x| x.dim) else { return false };
    // rideable の乗り物は seat_count まで（人 + もう乗っているモブ。BDS 1.26.70.3: ボートに 3 体めは乗らない）
    if let Some(seats) = mobs.list.get(&ride).and_then(|x| x.def().ride.as_ref().map(|r| (r.seat_count.max(1), x.rider_count()))) {
        let mobs_on = mobs.list.values().filter(|x| x.mount == Some(ride) && x.rid != rider && x.dead.is_none()).count();
        if seats.1 + mobs_on >= seats.0 {
            return false;
        }
    }
    // 乗っている先をたどって輪にならない
    let mut cur = Some(ride);
    for _ in 0..8 {
        match cur {
            Some(c) if c == rider => return false,
            Some(c) => cur = mobs.list.get(&c).and_then(|x| x.mount),
            None => break,
        }
    }
    let Some(x) = mobs.list.get_mut(&rider).filter(|x| x.dead.is_none() && x.dim == v) else { return false };
    if x.mount == Some(ride) {
        return false;
    }
    unlink(x, w.out);
    x.mount = Some(ride);
    true
}

/// 乗っているモブを降ろす（見えている人へ外す絵）。ボートなどの席に座っていたら BDS 1.26.70.3 の /ride stop_riding と同じ
/// immediate なし・rider_initiated あり（12/14 に撮った）
pub(crate) fn unlink(x: &mut super::mobs::Mob, out: &mut super::players::Outbox) {
    let seated = x.ai.ride_seat.is_some();
    if let Some(v) = x.mount.take() {
        for &c in &x.mount_sent {
            out.push(c, crate::proto::packets::set_actor_link(v as i64, x.rid as i64, 0, !seated, seated));
        }
        x.mount_sent.clear();
    }
}

fn summon_at(w: &mut W, ty: &str, pos: [f32; 3], ev: Option<&str>, name: Option<String>) -> Option<u64> {
    let def = super::mobs::tables().find(ty)?;
    // karo の entitySpawn（before。script/kevents_dmg.rs）
    if crate::script::kevents_dmg::spawn_before(def, pos, crate::game::dim::current(), "Command") {
        return None;
    }
    Some(super::mobs::summon_ex(w.ents, w.shared, def, pos, 0.0, name, ev))
}

fn pos_of(w: &W, e: Ent) -> Option<([f32; 3], i32)> {
    match e {
        Ent::Mob(r) => w.ents.mobs.list.get(&r).map(|m| (m.pos, m.dim)),
        Ent::Player(id) => w.sessions.get(&id).map(|s| ([s.position[0], s.position[1] - 1.62, s.position[2]], s.dim)),
        Ent::Proj(r) => w.ents.mobs.proj(r).map(|p| (p.pos, p.dim)),
        Ent::Item(_) => None,
    }
}

/// minecraft:rideable があるか（行動パックのモブは custom の側で見るので通す）
fn rideable(w: &W, r: u64) -> bool {
    w.ents.mobs.list.get(&r).is_some_and(|m| m.def().ride.is_some() || m.def().custom.is_some())
}

/// rider が ride の family_types に合うか
fn family_fits(w: &W, rider: u64, ride: u64) -> bool {
    let l = &w.ents.mobs.list;
    let (Some(a), Some(b)) = (l.get(&rider), l.get(&ride)) else { return false };
    b.def().custom.is_some() || b.def().ride.as_ref().is_none_or(|q| q.families.is_empty() || a.def().families.iter().any(|f| q.families.contains(f)))
}

pub fn ride(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    let Some(first) = targets(w, ctx, a, o, false) else { return };
    let mode = a.next().unwrap_or_default().to_ascii_lowercase();
    let mut n = 0;
    let mut failed = false;
    match mode.as_str() {
        "start_riding" => {
            let Some(ride) = targets(w, ctx, a, o, false) else { return };
            let tp_ride = match a.next().as_deref() {
                Some("teleport_ride") => true,
                Some("teleport_rider") | None => false,
                Some(_) => return syntax(a, o),
            };
            let _fill = a.next(); // if_group_fits / until_full（数の上限は見ていない）
            let [r_ent] = ride[..] else { return o.err("commands.ride.startRiding.tooManyRides", vec![]) };
            // 乗り物がモブでなければ（自分に乗る等）BDS は何も返さない（12/8 BDS で確かめた）
            let Ent::Mob(r) = r_ent else { return o.count() };
            // 乗れる種類でなければ notRideable（12/22 BDS: 防具立て）
            if !rideable(w, r) {
                return o.err("commands.ride.startRiding.notRideable", vec![]);
            }
            for e in first {
                // 乗れる仲間（rideable の family_types）でなければ failure [名前]（12/22 BDS: ゾンビはブタに乗れない）
                if let Ent::Mob(x) = e {
                    if !family_fits(w, x, r) {
                        let who = w.name(e);
                        o.err("commands.ride.startRiding.failure", vec![who]);
                        failed = true;
                        continue;
                    }
                }
                if tp_ride {
                    if let (Some((p, d)), Some(m)) = (pos_of(w, e), w.ents.mobs.list.get(&r)) {
                        if d == m.dim {
                            super::mobs::teleport(w.ents, r, p, None, w.out);
                        }
                    }
                }
                let ok = match e {
                    Ent::Mob(x) => mob_on_mob(w, x, r),
                    Ent::Player(id) => {
                        if !tp_ride {
                            if let Some(p) = w.ents.mobs.list.get(&r).map(|m| m.pos) {
                                if let Some(s) = w.sessions.get_mut(&id) {
                                    s.teleport([p[0], p[1] + 1.62, p[2]]);
                                }
                            }
                        }
                        super::mobs::ride::mount(w.ents, w.sessions, id, r, w.out, w.rng)
                    }
                    Ent::Item(_) | Ent::Proj(_) => false,
                };
                n += ok as i32;
            }
        }
        "stop_riding" => {
            for e in first {
                match e {
                    Ent::Mob(x) => {
                        if let Some(m) = w.ents.mobs.list.get_mut(&x) {
                            if m.mount.is_some() {
                                unlink(m, w.out);
                                n += 1;
                            }
                        }
                    }
                    Ent::Player(id) => {
                        if w.sessions.get(&id).is_some_and(|s| s.body.riding.is_some()) {
                            super::mobs::ride::dismount(w.ents, w.sessions, id, w.out);
                            n += 1;
                        }
                    }
                    Ent::Item(_) | Ent::Proj(_) => {}
                }
            }
        }
        "evict_riders" => {
            for e in first {
                let Ent::Mob(r) = e else { continue };
                let riders: Vec<u64> = w.ents.mobs.list.values().filter(|x| x.mount == Some(r)).map(|x| x.rid).collect();
                for x in riders {
                    if let Some(m) = w.ents.mobs.list.get_mut(&x) {
                        unlink(m, w.out);
                        n += 1;
                    }
                }
                let people: Vec<_> = w.ents.mobs.list.get(&r).map(|m| m.people().map(|x| x.0).collect()).unwrap_or_default();
                for id in people {
                    super::mobs::ride::dismount(w.ents, w.sessions, id, w.out);
                    n += 1;
                }
            }
        }
        "summon_rider" | "summon_ride" => {
            let Some(ty) = a.next() else { return syntax(a, o) };
            let ev = a.next().map(|e| super::cmd_parse::unquote(&e));
            let name = a.next().map(|e| super::cmd_parse::unquote(&e));
            if super::mobs::tables().find(&ty).is_none() {
                // 知らない種類は構文の誤り（12/22 BDS）
                a.i = a.toks.iter().position(|t| t.s == ty).unwrap_or(a.i);
                return syntax(a, o);
            }
            for e in first {
                if let (Ent::Mob(r), true) = (e, mode == "summon_rider") {
                    if !rideable(w, r) {
                        let who = w.name(e);
                        o.err("commands.ride.summonRider.ridesWithNoRideableComp", vec![who]);
                        continue;
                    }
                }
                if let (Ent::Mob(x), true, Some(d)) = (e, mode == "summon_ride", super::mobs::tables().find(&ty)) {
                    let d = &super::mobs::tables().defs[d];
                    let fits = d.custom.is_some() || d.ride.as_ref().is_some_and(|q| q.families.is_empty() || w.ents.mobs.list.get(&x).is_some_and(|m| m.def().families.iter().any(|f| q.families.contains(f))));
                    if !fits {
                        let who = w.name(e);
                        o.err("commands.ride.summonRide.failed", vec![who]);
                        continue;
                    }
                }
                let Some((p, d)) = pos_of(w, e) else { continue };
                let _dim = super::dim::enter(d);
                // 乗せられなければ summonRider/summonRide.failed [名前]（12/8 BDS で確かめた）
                let who = w.name(e);
                let ok = if mode == "summon_rider" {
                    match e {
                        Ent::Mob(r) => summon_at(w, &ty, p, ev.as_deref(), name.clone()).is_some_and(|x| mob_on_mob(w, x, r)),
                        _ => false,
                    }
                } else {
                    match summon_at(w, &ty, p, ev.as_deref(), name.clone()) {
                        Some(r) => match e {
                            Ent::Mob(x) => mob_on_mob(w, x, r),
                            Ent::Player(id) => super::mobs::ride::mount(w.ents, w.sessions, id, r, w.out, w.rng),
                            Ent::Item(_) | Ent::Proj(_) => false,
                        },
                        None => false,
                    }
                };
                if ok {
                    n += 1;
                } else {
                    o.err(if mode == "summon_rider" { "commands.ride.summonRider.failed" } else { "commands.ride.summonRide.failed" }, vec![who]);
                }
            }
        }
        _ => return syntax(a, o),
    }
    if n == 0 {
        // 乗り降りが 1 つも無ければ BDS は何も返さない（summon_* は上で失敗を返している）
        if mode == "summon_rider" || mode == "summon_ride" || failed {
            return;
        }
        return o.count();
    }
    o.ok("commands.ride.success", vec![]);
    o.success = n as u32;
}
