//! 銅の錆び（酸化）: ランダム tick で 錆びていない → 少し錆びた（exposed）→ 錆びた（weathered）→ 酸化した（oxidized）。
//! 斧で 1 段削る（蝋が塗ってあれば蝋を取る）、ハニカムで蝋を塗る（waxed_ は錆びない）、雷で錆が落ちる。
//! 確率は Java/dragonfly の block/oxidizable.go と同じ: ランダム tick ごとに 64/1125 で試し、マンハッタン距離 4 以内の
//! 蝋の無い銅に自分より若いものがあればやめる。(より錆びた数+1)/(全部+1) の 2 乗（錆びていない段は ×0.75）で 1 段進む。
//! 対象: ブロック・切り込み・階段・ハーフ（2 枚も）・ドア・トラップドア・電球・格子・模様入り・鎖・鉄格子・ランタン・避雷針。
//! 銅のチェストは変えない（BDS 1.26.70.3 でも斧・ハニカムで開くだけ）。
//! 銅のゴーレムの像（12/14 BDS 1.26.70.3 と cases-statue.txt で比べた）: 錆びない（ランダム tick では進めない）。
//! 斧で 1 段削る（2032）・蝋を取る（2031）、ハニカムで蝋を塗る（2030）。ブロックエンティティ（Pose）はそのまま送り直す。
//! 錆の無い・蝋の無い像を斧で削ると、像が消えて銅のゴーレムに戻る（2032・ゴーレムは錆なし）。素手で触ると Pose が 1 つ進む（0〜3）。
//! 名前の付け方は BDS の 1.26 の表から: 段の前に exposed_/weathered_/oxidized_、蝋は waxed_、錆びていない銅ブロックだけ copper_block。

use super::Tk;
use crate::game::blocks::state;
use crate::game::entities::Entities;
use crate::game::inventory as inv;
use crate::game::items::{Rng, Stack};
use crate::game::players::Outbox;
use crate::game::session::{Session, Shared};
use crate::nethernet::server::ConnId;
use std::collections::HashMap;

const STAGES: [&str; 4] = ["", "exposed_", "weathered_", "oxidized_"];
/// 錆びない・削れない銅（ブロックエンティティのある銅のチェスト）
const SKIP: [&str; 1] = ["copper_chest"];
/// 銅のゴーレムの像（削る・蝋はできるが、ランダム tick では錆びない）
const STATUE: &str = "copper_golem_statue";

/// 1 つの状態の、段の行き先（同じ状態のまま名前だけ変えたもの。無ければ None）
#[derive(Clone, Copy, Debug)]
pub struct Copper {
    pub stage: u8,
    pub waxed: bool,
    /// 1 段錆びる・1 段戻る・蝋を塗る/取る・錆びていない段
    pub next: Option<u32>,
    pub prev: Option<u32>,
    pub wax: Option<u32>,
    pub unwax: Option<u32>,
    pub first: Option<u32>,
}

fn full_name(base: &str, stage: usize, waxed: bool) -> String {
    let core = if stage == 0 && base == "copper" && !waxed { "copper_block".to_string() } else { format!("{}{base}", STAGES[stage]) };
    format!("minecraft:{}{core}", if waxed { "waxed_" } else { "" })
}

/// 名前 → (土台, 段, 蝋)
fn parse(n: &str) -> Option<(String, usize, bool)> {
    let n = n.strip_prefix("minecraft:")?;
    let (waxed, rest) = match n.strip_prefix("waxed_") {
        Some(r) => (true, r),
        None => (false, n),
    };
    let rest = if rest == "copper_block" { "copper" } else { rest };
    let (stage, base) = STAGES.iter().enumerate().skip(1).find_map(|(i, p)| rest.strip_prefix(p).map(|b| (i, b))).unwrap_or((0, rest));
    if !(base.contains("copper") || base == "lightning_rod") || SKIP.contains(&base) || base.ends_with("_ore") || base.starts_with("raw_") || base == "copper_torch" {
        return None;
    }
    Some((base.to_string(), stage, waxed))
}

pub fn table(shared: &Shared) -> &'static HashMap<u32, Copper> {
    static T: std::sync::OnceLock<HashMap<u32, Copper>> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let b = &shared.blocks;
        let mut m = HashMap::new();
        for s in &b.states {
            let Some((base, stage, waxed)) = parse(&s.name) else { continue };
            // 自分の名前が組み立て直せる物だけ（copper_block ⇔ copper など）
            if full_name(&base, stage, waxed) != s.name {
                continue;
            }
            let rid = s.network_hash;
            let to = |st: usize, wx: bool| state::rename(b, rid, &full_name(&base, st, wx)).filter(|&r| r != rid);
            let c = Copper {
                stage: stage as u8,
                waxed,
                next: if stage < 3 { to(stage + 1, waxed) } else { None },
                prev: if stage > 0 { to(stage - 1, waxed) } else { None },
                wax: if waxed { None } else { to(stage, true) },
                unwax: if waxed { to(stage, false) } else { None },
                first: if stage > 0 { to(0, waxed) } else { None },
            };
            m.insert(rid, c);
        }
        eprintln!("銅: 錆びる・削る・蝋の表 {} 状態", m.len());
        m
    })
}

/// ランダム tick で錆びる状態か
pub fn ages(shared: &Shared, rid: u32) -> bool {
    table(shared).get(&rid).is_some_and(|c| !c.waxed && c.next.is_some()) && !is_statue(shared, rid)
}

fn is_statue(shared: &Shared, rid: u32) -> bool {
    state::name(&shared.blocks, rid).ends_with(STATUE)
}

/// ドアのもう片方（上下）
fn door_other(tk: &mut Tk, p: [i32; 3], rid: u32) -> Option<[i32; 3]> {
    let b = &tk.sh.blocks;
    if !state::name(b, rid).ends_with("_door") {
        return None;
    }
    Some(if state::get_i(b, rid, "upper_block_bit") == Some(1) { [p[0], p[1] - 1, p[2]] } else { [p[0], p[1] + 1, p[2]] })
}

/// 変える（ドアは上下とも同じ段へ）
fn change(tk: &mut Tk, p: [i32; 3], rid: u32, f: fn(&Copper) -> Option<u32>) -> bool {
    let t = table(tk.sh);
    let Some(nr) = t.get(&rid).and_then(f) else { return false };
    if !tk.set(p, nr) {
        return false;
    }
    if let Some(q) = door_other(tk, p, rid) {
        let qr = tk.get(q);
        if let Some(qn) = t.get(&qr).and_then(f) {
            tk.set(q, qn);
        }
    }
    true
}

/// ランダム tick
pub fn random_tick(tk: &mut Tk, p: [i32; 3], rid: u32) {
    let t = table(tk.sh);
    let Some(me) = t.get(&rid).copied() else { return };
    if me.waxed || me.next.is_none() || is_statue(tk.sh, rid) {
        return;
    }
    // ドアは下の段だけが進める（上は下に合わせる）
    if door_other(tk, p, rid).is_some() && state::get_i(&tk.sh.blocks, rid, "upper_block_bit") == Some(1) {
        return;
    }
    if tk.f() > 64.0 / 1125.0 {
        return;
    }
    let (mut all, mut higher) = (0u32, 0u32);
    for dx in -4i32..=4 {
        for dy in -4i32..=4 {
            for dz in -4i32..=4 {
                let d = dx.abs() + dy.abs() + dz.abs();
                if d == 0 || d > 4 {
                    continue;
                }
                let q = [p[0] + dx, p[1] + dy, p[2] + dz];
                let Some(o) = t.get(&tk.get(q)) else { continue };
                if o.waxed {
                    continue;
                }
                if o.stage < me.stage {
                    return;
                }
                all += 1;
                if o.stage > me.stage {
                    higher += 1;
                }
            }
        }
    }
    let mut chance = (higher + 1) as f32 / (all + 1) as f32;
    chance *= chance;
    if me.stage == 0 {
        chance *= 0.75;
    }
    if tk.f() < chance {
        change(tk, p, rid, |c| c.next);
    }
}

/// 雷が落ちた（p は当たったブロック）: 当たった銅は錆びていない段へ。そこから 3〜5 回、まわりを歩いて 1 段ずつ削る（Java の LightningRodBlock）
pub fn lightning(shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, p: [i32; 3], rng: &mut Rng) {
    let Some(w) = shared.world() else { return };
    let t = table(shared);
    let get = |q: [i32; 3]| w.block_at(q, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
    let mut set = |q: [i32; 3], r: u32| {
        if w.set_block(q, r, &shared.blocks, shared.air, shared.fallback_block) {
            out.broadcast(sessions, &crate::proto::packets::update_block(q, r), None);
        }
    };
    let rid = get(p);
    let Some(c) = t.get(&rid) else { return };
    if c.waxed {
        return;
    }
    if let Some(f) = c.first {
        set(p, f);
    }
    let walks = rng.range(3, 5);
    for _ in 0..walks {
        let mut q = p;
        let steps = rng.range(1, 5);
        for _ in 0..steps {
            // 隣（26 方向）の蝋の無い銅へ
            let mut found = None;
            for _ in 0..10 {
                let n = [q[0] + rng.range(-1, 1), q[1] + rng.range(-1, 1), q[2] + rng.range(-1, 1)];
                let nr = get(n);
                if t.get(&nr).is_some_and(|c| !c.waxed) {
                    found = Some((n, nr));
                    break;
                }
            }
            let Some((n, nr)) = found else { break };
            q = n;
            if let Some(pr) = t.get(&nr).and_then(|c| c.prev) {
                set(n, pr);
            }
        }
    }
}

/// 斧・ハニカムを銅に使った。使えたら true（置く・触るへは進まない）
/// ディスペンサーのハニカム: 前の銅に蝋を塗る（LevelEvent 2030 はブロックの中心）。塗れたら true
pub fn wax_at(tk: &mut Tk, pos: [i32; 3]) -> bool {
    let rid = tk.get(pos);
    if table(tk.sh).get(&rid).and_then(|c| c.wax).is_none() {
        return false;
    }
    let done = change(tk, pos, rid, |c| c.wax);
    if done {
        tk.level_event(2030, pos, 0);
    }
    done
}

#[allow(clippy::too_many_arguments)]
pub fn use_on(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, pos: [i32; 3], held: &Stack, slot: Option<u8>, out: &mut Outbox, ents: &mut Entities, rng: &mut Rng) -> bool {
    let item = shared.tables.name(held.id);
    let axe = item.ends_with("_axe");
    if !axe && item != "minecraft:honeycomb" {
        return false;
    }
    let Some(w) = shared.world() else { return false };
    let rid = w.block_at(pos, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
    let Some(c) = table(shared).get(&rid).copied() else { return false };
    // 何が起きるか（LevelEvent: 2030 蝋を塗る・2031 蝋を取る・2032 錆を削る）
    let (f, ev): (fn(&Copper) -> Option<u32>, i32) = if !axe {
        (|c| c.wax, 2030)
    } else if c.waxed {
        (|c| c.unwax, 2031)
    } else {
        (|c| c.prev, 2032)
    };
    let statue = is_statue(shared, rid);
    // 錆も蝋も無い像を斧で削る: 銅のゴーレムに戻る
    let revive = statue && axe && !c.waxed && c.stage == 0;
    if f(&c).is_none() && !revive {
        return false;
    }
    let me = &sessions[&id];
    if !crate::game::players::may_edit(me, shared, pos) {
        return false;
    }
    if revive {
        let yaw = match state::get_s(&shared.blocks, rid, "minecraft:cardinal_direction").unwrap_or("south") {
            "north" => 180.0,
            "east" => -90.0,
            "west" => 90.0,
            _ => 0.0,
        };
        let mut q = super::Queue::default();
        let tick = me.tick;
        let mut tk = Tk::new(shared, w, sessions, out, ents, rng, &mut q, tick);
        let air = tk.air();
        let ok = tk.set(pos, air);
        if ok {
            tk.level_event(2032, pos, 0);
        }
        tk.flush();
        drop(tk);
        if !ok {
            return false;
        }
        w.set_block_entity(pos, None, &shared.blocks, shared.fallback_block);
        if let Some(def) = crate::game::mobs::tables().find("minecraft:copper_golem") {
            let at = [pos[0] as f32 + 0.5, pos[1] as f32, pos[2] as f32 + 0.5];
            ents.mobs.spawn_ex(shared, def, at, yaw, true, Some("minecraft:from_serialized_entity"));
        }
        if crate::game::mobs::dbg() {
            eprintln!("銅: 像 {pos:?} を削ってゴーレムに戻した（{item}）");
        }
        wear(sessions, shared, id, held, slot, true, out);
        return true;
    }
    let mut q = super::Queue::default();
    let tick = me.tick;
    let mut tk = Tk::new(shared, w, sessions, out, ents, rng, &mut q, tick);
    let done = change(&mut tk, pos, rid, f);
    if done {
        tk.level_event(ev, pos, 0);
    }
    tk.flush();
    drop(tk);
    if !done {
        return false;
    }
    // 像のブロックエンティティ（Pose）は変えずに送り直す（BDS も送る）
    if statue {
        let be = statue_be(shared, pos);
        send_statue(sessions, out, pos, &be);
    }
    if crate::game::mobs::dbg() {
        eprintln!("銅: {:?} {} → {}（{}）", pos, state::short(&shared.blocks, rid), state::short(&shared.blocks, f(&c).unwrap_or(0)), item);
    }
    wear(sessions, shared, id, held, slot, axe, out);
    true
}

/// 像のブロックエンティティ（無ければ置いたときと同じもの。setblock・地形の像には無いことがある）
fn statue_be(shared: &Shared, pos: [i32; 3]) -> crate::proto::nbt::Compound {
    use crate::proto::nbt::{Compound, Value};
    let w = shared.world();
    let mut be = w.and_then(|w| w.block_entity(pos, &shared.blocks, shared.fallback_block)).unwrap_or_default();
    if be.get("Actor").is_none() {
        let mut actor = Compound::new();
        actor.insert("ActorIdentifier", Value::String("minecraft:copper_golem<>".into()));
        actor.insert("SaveData", Value::Compound(Compound::new()));
        be.insert("Actor", Value::Compound(actor));
    }
    for (k, v) in [("BlockEntityVersion", 0), ("Pose", 0)] {
        if be.get(k).is_none() {
            be.insert(k, Value::Int(v));
        }
    }
    be.insert("id", Value::String("CopperGolemStatue".into()));
    if let Some(w) = w {
        w.set_block_entity(pos, Some(be.clone()), &shared.blocks, shared.fallback_block);
    }
    be
}

/// 像のブロックエンティティを見ている人へ送る（位置つき）
fn send_statue(sessions: &HashMap<ConnId, Session>, out: &mut Outbox, pos: [i32; 3], be: &crate::proto::nbt::Compound) {
    use crate::proto::nbt::Value;
    let mut shown = be.clone();
    shown.insert("x", Value::Int(pos[0])).insert("y", Value::Int(pos[1])).insert("z", Value::Int(pos[2]));
    out.broadcast(sessions, &crate::game::blocks::block_actor_data(pos, &shown), None);
}

/// 素手で像に触る: Pose を 1 つ進める（0〜3。BDS 1.26.70.3 は BlockActorData を送り直す）。進めたら true
pub fn statue_touch(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, pos: [i32; 3], out: &mut Outbox) -> bool {
    let Some(w) = shared.world() else { return false };
    let rid = w.block_at(pos, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
    if !is_statue(shared, rid) || !crate::game::players::may_edit(&sessions[&id], shared, pos) {
        return false;
    }
    let mut be = statue_be(shared, pos);
    let pose = (be.int("Pose").unwrap_or(0) + 1).rem_euclid(4);
    be.insert("Pose", crate::proto::nbt::Value::Int(pose as i32));
    w.set_block_entity(pos, Some(be.clone()), &shared.blocks, shared.fallback_block);
    send_statue(sessions, out, pos, &be);
    true
}

/// サバイバル: 斧は耐久 1、ハニカムは 1 つ減る
fn wear(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, held: &Stack, slot: Option<u8>, axe: bool, out: &mut Outbox) {
    let Some(slot) = slot else { return };
    let s = sessions.get_mut(&id).unwrap();
    let Some(cur) = s.inv.main[slot as usize].clone().filter(|c| c.id == held.id) else { return };
    let next = if axe {
        let dur = shared.tables.info(held.id).map(|i| i.durability).unwrap_or(0);
        if dur > 0 { crate::game::survival::damage_stack(cur, 1, dur) } else { Some(cur) }
    } else {
        let mut c = cur;
        c.count = c.count.saturating_sub(1);
        (c.count > 0).then_some(c)
    };
    let broke = next.is_none();
    s.inv.set(inv::Inv::Main, slot as usize, next);
    let sl = s.inv.main[slot as usize].clone();
    out.push(id, inv::inventory_slot(0, slot as u32, &sl, &shared.tables));
    if broke {
        let (p, rid2, held2, hs) = (s.position, s.runtime_id, s.inv.held().cloned(), s.inv.held_slot);
        if axe {
            out.broadcast(sessions, &crate::game::mobs::mob_sound("break", p, "minecraft:player"), None);
        }
        out.broadcast(sessions, &inv::mob_equipment(rid2, &held2, hs, 0, &shared.tables), Some(id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(parse("minecraft:copper_block"), Some(("copper".into(), 0, false)));
        assert_eq!(parse("minecraft:waxed_copper"), Some(("copper".into(), 0, true)));
        assert_eq!(parse("minecraft:waxed_weathered_cut_copper_stairs"), Some(("cut_copper_stairs".into(), 2, true)));
        assert_eq!(parse("minecraft:oxidized_double_cut_copper_slab"), Some(("double_cut_copper_slab".into(), 3, false)));
        assert_eq!(parse("minecraft:exposed_lightning_rod"), Some(("lightning_rod".into(), 1, false)));
        assert_eq!(parse("minecraft:copper_ore"), None);
        assert_eq!(parse("minecraft:raw_copper_block"), None);
        assert_eq!(parse("minecraft:copper_chest"), None);
        // 像は削る・蝋の表に入る（12/13 までは入っておらず、斧もハニカムも効かなかった）
        assert_eq!(parse("minecraft:oxidized_copper_golem_statue"), Some(("copper_golem_statue".into(), 3, false)));
        assert_eq!(parse("minecraft:waxed_copper_golem_statue"), Some(("copper_golem_statue".into(), 0, true)));
        assert_eq!(full_name("copper_golem_statue", 2, true), "minecraft:waxed_weathered_copper_golem_statue");
        assert_eq!(full_name("copper", 0, false), "minecraft:copper_block");
        assert_eq!(full_name("copper", 0, true), "minecraft:waxed_copper");
        assert_eq!(full_name("copper", 1, true), "minecraft:waxed_exposed_copper");
        assert_eq!(full_name("copper_door", 3, false), "minecraft:oxidized_copper_door");
    }
}
