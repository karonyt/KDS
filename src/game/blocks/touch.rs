//! 触ると何かが起きるブロック: ケーキ・ろうそくケーキ・スイートベリー・コンポスター・飾り壺・模様入りの本棚・ドラゴンの卵。
//! use_on（mod.rs）から、ふつうの「触る」（activate）の前に呼ぶ。
//!
//! BDS 1.26.70.3 で撮った（12/9 夜。tools/use-cmp の cases1・cases3）:
//! - ケーキ: 空腹のとき食べる（bite_counter +1・7 口めで消える・満腹度 +2）。音 burp（食べた人の目の 0.1 下・minecraft:player）。
//!   かじっていないケーキにろうそく → <色>candle_cake（lit 0）・音 cake.add_candle（ブロックの角）・ろうそく −1。
//!   かじったケーキにろうそくを持って触ると、食べるだけ。ろうそくケーキを食べると cake（bite_counter 1）になり、ろうそくが落ちる。
//! - スイートベリー: growth 2 以上で摘める（何を持っていても）。growth 1 に戻り、実が落ちる。音 block.sweet_berry_bush.pick
//!   （位置は x+0.5, y, z+0.5）。数は growth 2〜3 で 1〜2・4〜7 で 2〜3（1 回ずつの測定からの推測: 1,2,3,2,2,3）。
//! - コンポスター: 入れると確率で 1 段（0 段のときは必ず）。LevelEvent 2005（data 0・位置は角の y+0.75）・音 block.composter.fill_success
//!   （外れは block.composter.fill）。7 段で 20 tick あとに 8 段（できあがり。hopper.rs）、8 段で触ると骨粉が出て 0 段に。
//! - 飾り壺: 同じ物だけ 1 スタックまで重なる。ブロックエンティティ item {Count,Damage,Name,WasPickedUp}・animation 2・
//!   音 block.decorated_pot.insert（角・data = (0.7 + 0.5×数/最大)×1000 = 1 本めの棒で 707・2 本めで 715）。
//!   違う物・空の手は animation 1・音 block.decorated_pot.insert_fail。何を持っていても、壺には置けない。
//! - 模様入りの本棚: 正面（direction 0 = 南）の 6 つの枠（上段 0〜2・下段 3〜5）。本を入れると books_stored の bit・
//!   Items[6]・LastInteractedSlot = 枠 + 1・音 insert（中心・data = 変わる前のブロック番号）。入っている枠を触ると取り出す（音 pickup）。
//!   全部出すと Items・LastInteractedSlot は無くなる。正面でない面は何も起きない。
//! - ドラゴンの卵: 触ると近くの空気へ飛ぶ。LevelEvent 2010（位置は元の所・data = |dx|<<16 | |dy|<<8 | |dz| と、
//!   元 − 先 が負の軸の印 bit 24/25/26）。飛ぶ範囲は Java と同じ ±15・±7・±15 とした（BDS の 2 回は (+10,0,−4)・(+4,+5,+6)）。
//!
//! - 洞窟のツタ: 実の付いた所を触ると摘む（cave_vines に戻る・age はそのまま・実 1 つ・音 pick_berries.cave_vines＝ブロックの角）。
//!   何を持っていても摘む（骨粉でも）。伸びる・支え・骨粉は ticking/grow.rs、置くのは place.rs。
//!
//! - ロードストーン: コンパスをつなぐ（game/lodestone.rs）。
//!
//! - ろうそく: 火の点いたろうそくを空の手で触ると消える（音 extinguish.candle＝ブロックの角）。物を持っていると何もしない。
//!   同じろうそくを足す（candles +1）のは place.rs（同じブロックに足す置き方）。
//! - 焚き火: 焼ける食べ物（かまどの表の campfire の印）を空いている枠に 1 つ置く（4 つまで・LevelEvent 1040）。焼くのは mobs/campfire.rs。
//!
//! まだ:・エンチャントの本の音（insert_enchanted）以外の細かい違い。
use super::*;

fn stack_of(shared: &Shared, name: &str, count: u8) -> Option<Stack> {
    let info = shared.tables.by_name(name)?;
    Some(Stack { id: info.id, meta: 0, count, block_rid: shared.tables.item_block(name, 0), nbt: None, stack_id: 0 })
}

/// 手の物を 1 つ減らす（クリエイティブ＝slot なしは減らない）
fn take_one(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, slot: Option<u8>, out: &mut Outbox) {
    let Some(slot) = slot else { return };
    let me = sessions.get_mut(&id).unwrap();
    let next = me.inv.main[slot as usize].clone().and_then(|mut x| {
        x.count = x.count.saturating_sub(1);
        (x.count > 0).then_some(x)
    });
    me.inv.set(Inv::Main, slot as usize, next);
    let sl = me.inv.main[slot as usize].clone();
    out.push(id, inv::inventory_slot(0, slot as u32, &sl, &shared.tables));
    let eq = inv::mob_equipment(me.runtime_id, &me.inv.held().cloned(), me.inv.held_slot, 0, &shared.tables);
    out.broadcast(sessions, &eq, Some(id));
}

fn drop_at(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, ents: &mut Entities, rng: &mut Rng, st: Stack, at: [f32; 3]) {
    let v = [(rng.f32() - 0.5) * 0.2, 0.2, (rng.f32() - 0.5) * 0.2];
    ents.spawn_item(shared, sessions, out, st, at, v, 10);
}

fn corner(p: [i32; 3]) -> [f32; 3] {
    [p[0] as f32, p[1] as f32, p[2] as f32]
}

fn centre(p: [i32; 3]) -> [f32; 3] {
    [p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5]
}

/// ろうそくのアイテムなら、ケーキに立てたときのブロックの名前（candle → candle_cake・red_candle → red_candle_cake）
fn candle_cake_of(item: &str) -> Option<String> {
    let n = item.strip_prefix("minecraft:").unwrap_or(item);
    (n == "candle" || n.ends_with("_candle")).then(|| format!("minecraft:{n}_cake"))
}

/// 置いたときに age が乱数になるツタ（洞窟のツタ・垂れるツタ・ねじれツタ）の、age の名前
pub(super) fn tendril_key(n: &str) -> Option<&'static str> {
    match n {
        "cave_vines" => Some("growing_plant_age"),
        "weeping_vines" => Some("weeping_vines_age"),
        "twisting_vines" => Some("twisting_vines_age"),
        _ => None,
    }
}

/// 模様入りの本棚: 正面の面と、クリックした位置から枠（0〜5）。正面でなければ None
/// 棚の音（BDS 1.26.70.3 で測った名前。置く・取るは同じ音、入れ替えは別）
const SHELF_PLACE: &str = "place_item";
const SHELF_TAKE: &str = "place_item";
const SHELF_SWAP: &str = "single_swap";

/// 棚の当てた列（正面の面だけ。BDS 1.26.70.3 で測った: 高さ 4/16〜11/16 の帯だけが効き、列の境目は 5/16 と 11/16。
/// 帯の外・ほかの面は「触る」にならず、手のブロックを置く）
fn shelf_column(direction: i32, face: u8, click: [f32; 3]) -> Option<usize> {
    let (front, u) = match direction {
        0 => (3, click[0]),
        1 => (4, click[2]),
        2 => (2, 1.0 - click[0]),
        _ => (5, 1.0 - click[2]),
    };
    if face != front || !(0.25..0.6875).contains(&click[1]) {
        return None;
    }
    Some(if u < 0.3125 { 0 } else if u < 0.6875 { 1 } else { 2 })
}

fn shelf_slot(direction: i32, face: u8, click: [f32; 3]) -> Option<usize> {
    // direction 0 南・1 西・2 北・3 東。横の位置は、正面から見て左から右
    let (front, u) = match direction {
        0 => (3, click[0]),
        1 => (4, click[2]),
        2 => (2, 1.0 - click[0]),
        _ => (5, 1.0 - click[2]),
    };
    if face != front {
        return None;
    }
    let col = ((u.clamp(0.0, 0.999)) * 3.0) as usize;
    let row = if click[1] >= 0.5 { 0 } else { 1 };
    Some(col + row * 3)
}

/// ドラゴンの卵が飛んだときの LevelEvent 2010 の data（d = 元 − 先）
fn egg_data(d: [i32; 3]) -> i32 {
    let mut v = (d[0].abs() << 16) | (d[1].abs() << 8) | d[2].abs();
    for (i, x) in d.iter().enumerate() {
        if *x < 0 {
            v |= 1 << (24 + i);
        }
    }
    v
}

/// 食べられるか（サバイバルは空腹のとき・クリエイティブはいつでも）
fn can_eat(s: &Session) -> bool {
    s.game_mode == 1 || s.body.food < 20
}

/// ケーキを 1 口食べたあとの音と満腹度
fn ate(sessions: &mut HashMap<ConnId, Session>, id: ConnId, out: &mut Outbox) {
    let me = sessions.get_mut(&id).unwrap();
    crate::game::survival::saturate(me, 2, 0.4);
    let at = [me.position[0], me.position[1] - 0.1, me.position[2]];
    out.broadcast(sessions, &crate::game::mobs::mob_sound("burp", at, "minecraft:player"), None);
}

/// 棚の中身（3 つ）
fn shelf_items(c: &Ctx, p: [i32; 3]) -> Vec<Option<Stack>> {
    let shared = c.shared;
    let mut items: Vec<Option<Stack>> = match c.w.block_entity(p, &shared.blocks, shared.fallback_block).filter(|be| be.str("id") == Some("Shelf")).as_ref().and_then(|be| be.get("Items")) {
        Some(Value::List(_, l)) => l.iter().map(|v| if let Value::Compound(c) = v { inv::stack_from_nbt(c, &shared.tables).map(|(_, s)| s).filter(|s| !s.is_empty()) } else { None }).collect(),
        _ => vec![],
    };
    items.resize(3, None);
    items
}

/// 棚の中身を書く（全部空なら Items を書かない。BDS は {id: Shelf} だけを送る）
fn shelf_store(c: &Ctx, p: [i32; 3], items: &[Option<Stack>]) -> Compound {
    let shared = c.shared;
    let mut be = Compound::new();
    be.insert("id", Value::String("Shelf".into()));
    if items.iter().any(|s| s.is_some()) {
        be.insert("BlockEntityVersion", Value::Int(0));
        let l = items.iter().map(|s| Value::Compound(s.as_ref().map(|s| item_nbt(s, shared)).unwrap_or_else(empty_item))).collect();
        be.insert("Items", Value::List(10, l));
    }
    c.w.set_block_entity(p, Some(be.clone()), &shared.blocks, shared.fallback_block);
    be
}

/// /replaceitem block … slot.container 0〜2 が棚にも効く（BDS 1.26.70.3。ブロックとブロックエンティティを送り直す）
pub(super) fn shelf_replace(c: &Ctx, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, p: [i32; 3], slot: i32, st: Option<Stack>, keep: bool) -> Result<(), super::hopper::ReplaceErr> {
    use super::hopper::ReplaceErr;
    let mut items = shelf_items(c, p);
    if !(0..3).contains(&slot) {
        return Err(ReplaceErr::BadSlot(3));
    }
    if keep && items[slot as usize].is_some() {
        return Err(ReplaceErr::Keep);
    }
    items[slot as usize] = st.filter(|s| !s.is_empty());
    let be = shelf_store(c, p, &items);
    out.broadcast(sessions, &pk::update_block(p, c.get(p)), None);
    out.broadcast(sessions, &block_actor_data(p, &with_pos(&be, p)), None);
    Ok(())
}

/// 通電した棚をクリックした: つながった棚（左から 1〜3 つ）の中身と、ホットバーの右寄せの場所（棚 3 つなら 0〜8・2 つなら 3〜8・
/// 1 つなら 6〜8）を丸ごと入れ替える。BDS 1.26.70.3 で測った（どの列を触っても同じ・音は multi_swap）。
fn shelf_multi_swap(c: &Ctx, sessions: &mut HashMap<ConnId, Session>, id: ConnId, p: [i32; 3], rid: u32, f: usize, out: &mut Outbox) {
    use crate::game::redstone::engine::shelf_sides;
    let shared = c.shared;
    // つながれる隣（同じ向きで通電している棚）の型
    let link = |q: [i32; 3]| -> Option<i32> {
        let r = c.get(q);
        let same = c.name(r).ends_with("_shelf") && state::get_s(&shared.blocks, r, "minecraft:cardinal_direction") == state::get_s(&shared.blocks, rid, "minecraft:cardinal_direction") && state::get_i(&shared.blocks, r, "powered_bit") == Some(1);
        same.then(|| state::get_i(&shared.blocks, r, "powered_shelf_type").unwrap_or(0))
    };
    let (lp, rp) = shelf_sides(p, f);
    let mut chain = vec![p];
    match state::get_i(&shared.blocks, rid, "powered_shelf_type").unwrap_or(0) {
        // 右端: 左に中か左端
        1 => match link(lp) {
            Some(2) => {
                chain.insert(0, lp);
                let ll = shelf_sides(lp, f).0;
                if link(ll) == Some(3) {
                    chain.insert(0, ll);
                }
            }
            Some(3) => chain.insert(0, lp),
            _ => {}
        },
        2 => {
            if link(lp) == Some(3) {
                chain.insert(0, lp);
            }
            if link(rp) == Some(1) {
                chain.push(rp);
            }
        }
        3 => match link(rp) {
            Some(2) => {
                chain.push(rp);
                let rr = shelf_sides(rp, f).1;
                if link(rr) == Some(1) {
                    chain.push(rr);
                }
            }
            Some(1) => chain.push(rp),
            _ => {}
        },
        _ => {}
    }
    let n = chain.len();
    let mut any = false;
    let mut slots = vec![];
    for (i, &q) in chain.iter().enumerate() {
        let mut items = shelf_items(c, q);
        let me = sessions.get_mut(&id).unwrap();
        for (j, it) in items.iter_mut().enumerate() {
            let k = 9 - (n - i) * 3 + j;
            let hand = me.inv.main[k].clone().filter(|s| !s.is_empty());
            if hand.is_none() && it.is_none() {
                continue;
            }
            any = true;
            let inside = it.take();
            *it = hand;
            me.inv.set(Inv::Main, k, inside);
            slots.push(k);
        }
        shelf_store(c, q, &items);
    }
    if !any {
        return;
    }
    out.broadcast(sessions, &sound_at("multi_swap", corner(p), -1), None);
    for &q in &chain {
        out.broadcast(sessions, &pk::update_block(q, c.get(q)), None);
    }
    for &q in &chain {
        let be = c.w.block_entity(q, &shared.blocks, shared.fallback_block).unwrap_or_default();
        out.broadcast(sessions, &block_actor_data(q, &with_pos(&be, q)), None);
    }
    let me = sessions.get_mut(&id).unwrap();
    for k in slots {
        let sl = me.inv.main[k].clone();
        out.push(id, inv::inventory_slot(0, k as u32, &sl, &shared.tables));
    }
    let eq = inv::mob_equipment(me.runtime_id, &me.inv.held().cloned(), me.inv.held_slot, 0, &shared.tables);
    out.broadcast(sessions, &eq, Some(id));
}

fn item_nbt(st: &Stack, shared: &Shared) -> Compound {
    let mut nbt = inv::stack_to_nbt(st, 0, &shared.tables, &shared.blocks);
    nbt.0.retain(|(k, _)| k != "Slot");
    nbt
}

fn empty_item() -> Compound {
    let mut c = Compound::new();
    c.insert("Count", Value::Byte(0));
    c.insert("Damage", Value::Short(0));
    c.insert("Name", Value::String(String::new()));
    c.insert("WasPickedUp", Value::Byte(0));
    c
}

/// 触った。何かしたら true（置く・ふつうの触るへは進まない）
#[allow(clippy::too_many_arguments)]
pub(super) fn use_on(c: &Ctx, sessions: &mut HashMap<ConnId, Session>, id: ConnId, p: [i32; 3], face: u8, click: [f32; 3], rid: u32, held: Option<&Stack>, slot: Option<u8>, out: &mut Outbox, ents: &mut Entities, rng: &mut Rng) -> bool {
    let shared = c.shared;
    let n = c.name(rid);
    // ブラシ（怪しげな砂・砂利をはく。brush.rs）
    if let Some(h) = held.filter(|h| shared.tables.name(h.id) == "minecraft:brush") {
        return super::brush::use_on(c, sessions, id, p, face, rid, h, slot, out, ents, rng);
    }
    if !(matches!(n, "cake" | "sweet_berry_bush" | "composter" | "decorated_pot" | "chiseled_bookshelf" | "dragon_egg" | "cave_vines_head_with_berries" | "cave_vines_body_with_berries" | "lodestone" | "candle" | "campfire" | "soul_campfire") || n.ends_with("candle_cake") || n.ends_with("_candle") || n.ends_with("_shelf")) {
        return false;
    }
    let held_name = held.map(|h| shared.tables.name(h.id).to_string()).unwrap_or_default();
    let get_i = |k: &str| state::get_i(&shared.blocks, rid, k).unwrap_or(0);
    let may = crate::game::players::may_edit(&sessions[&id], shared, p);
    match n {
        "cake" => {
            let bite = get_i("bite_counter");
            if let Some(cc) = candle_cake_of(&held_name).filter(|_| bite == 0) {
                let Some(nr) = state::of(&shared.blocks, &cc, &[("lit", V::B(false))]) else { return false };
                if !may {
                    return true;
                }
                put(c, sessions, out, p, nr);
                out.broadcast(sessions, &sound_at("cake.add_candle", corner(p), -1), None);
                take_one(sessions, shared, id, slot, out);
                return true;
            }
            if !can_eat(&sessions[&id]) {
                return false;
            }
            if !may {
                return true;
            }
            let nr = if bite >= 6 { shared.air } else { state::set(&shared.blocks, rid, &[("bite_counter", V::I(bite + 1))]) };
            put(c, sessions, out, p, nr);
            ate(sessions, id, out);
            true
        }
        _ if n.ends_with("candle_cake") => {
            // 火をつける・消すのは別の所（ticking/use_item.rs・activate）。食べられないときはそちらへ
            let lighter = matches!(held_name.as_str(), "minecraft:flint_and_steel" | "minecraft:fire_charge");
            if lighter || state::get_b(&shared.blocks, rid, "lit") || !can_eat(&sessions[&id]) {
                return false;
            }
            if !may {
                return true;
            }
            let Some(nr) = state::of(&shared.blocks, "minecraft:cake", &[("bite_counter", V::I(1))]) else { return false };
            put(c, sessions, out, p, nr);
            if let Some(st) = stack_of(shared, &format!("minecraft:{}", n.trim_end_matches("_cake")), 1) {
                drop_at(sessions, shared, out, ents, rng, st, centre(p));
            }
            ate(sessions, id, out);
            true
        }
        "sweet_berry_bush" => {
            let g = get_i("growth");
            // 骨粉は、育ちきっていなければ育てるほうへ（ticking/use_item.rs）
            if g < 2 || (held_name == "minecraft:bone_meal" && g < 7) {
                return false;
            }
            if !may {
                return true;
            }
            put(c, sessions, out, p, state::set(&shared.blocks, rid, &[("growth", V::I(1))]));
            // 実は 1 つずつ落ちる
            let count = if g >= 4 { rng.range(2, 3) } else { rng.range(1, 2) };
            for _ in 0..count {
                if let Some(st) = stack_of(shared, "minecraft:sweet_berries", 1) {
                    drop_at(sessions, shared, out, ents, rng, st, centre(p));
                }
            }
            out.broadcast(sessions, &sound_at("block.sweet_berry_bush.pick", [p[0] as f32 + 0.5, p[1] as f32, p[2] as f32 + 0.5], -1), None);
            true
        }
        "cave_vines_head_with_berries" | "cave_vines_body_with_berries" => {
            // 何を持っていても摘む（骨粉でも）。実 1 つ・音はブロックの角
            let Some(nr) = state::of(&shared.blocks, "minecraft:cave_vines", &[("growing_plant_age", V::I(get_i("growing_plant_age")))]) else { return false };
            if !may {
                return true;
            }
            put(c, sessions, out, p, nr);
            if let Some(st) = stack_of(shared, "minecraft:glow_berries", 1) {
                drop_at(sessions, shared, out, ents, rng, st, centre(p));
            }
            out.broadcast(sessions, &sound_at("pick_berries.cave_vines", corner(p), -1), None);
            true
        }
        _ if n == "candle" || n.ends_with("_candle") => {
            // 空の手で触ると火が消える（BDS 1.26.70.3: 音 extinguish.candle＝ブロックの角。物を持っていると何もしない）
            if held.is_some_and(|h| !h.is_empty()) || !state::get_b(&shared.blocks, rid, "lit") {
                return false;
            }
            if !may {
                return true;
            }
            put(c, sessions, out, p, state::set(&shared.blocks, rid, &[("lit", V::B(false))]));
            out.broadcast(sessions, &sound_at("extinguish.candle", corner(p), -1), None);
            true
        }
        "campfire" | "soul_campfire" => {
            // 焼ける食べ物を空いている枠（4 つ）に 1 つ置く。焼くのは mobs/campfire.rs
            // （BDS 1.26.70.3: ブロックエンティティ Item1{Count,Damage,Name,WasPickedUp}・ItemTime1〜4・LevelEvent 1040＝ブロックの角）
            let Some(h) = held.filter(|h| !h.is_empty()) else { return false };
            if crate::game::mobs::campfire::cooked(shared, h, n == "soul_campfire").is_none() {
                return false;
            }
            let mut be = c.w.block_entity(p, &shared.blocks, shared.fallback_block).unwrap_or_default();
            if be.str("id") != Some("Campfire") {
                be = Compound::new();
                be.insert("id", Value::String("Campfire".into()));
            }
            let Some(i) = (1..=4).find(|i| be.compound(&format!("Item{i}")).is_none()) else { return false };
            if !may {
                return true;
            }
            let mut one = h.clone();
            one.count = 1;
            be.insert(&format!("Item{i}"), Value::Compound(item_nbt(&one, shared)));
            for k in 1..=4 {
                if k == i || be.get(&format!("ItemTime{k}")).is_none() {
                    be.insert(&format!("ItemTime{k}"), Value::Int(0));
                }
            }
            c.w.set_block_entity(p, Some(be.clone()), &shared.blocks, shared.fallback_block);
            out.broadcast(sessions, &block_actor_data(p, &with_pos(&be, p)), None);
            out.broadcast(sessions, &pk::level_event(1040, corner(p), 0), None);
            take_one(sessions, shared, id, slot, out);
            crate::game::mobs::campfire::changed();
            true
        }
        "lodestone" => {
            // コンパスをつなぐ（位置の台帳は game/lodestone.rs）。つないだコンパスを使っても音だけ
            let linked = held_name == "minecraft:lodestone_compass";
            if !linked && held_name != "minecraft:compass" {
                return false;
            }
            if !may {
                return true;
            }
            out.broadcast(sessions, &sound("lodestone_compass.link_compass_to_lodestone", p, -1), None);
            if linked {
                return true;
            }
            let Some(mut st) = stack_of(shared, "minecraft:lodestone_compass", 1) else { return true };
            let dim = sessions[&id].dim;
            let (handle, news) = crate::game::lodestone::link(shared, dim, p);
            if let Some(pk) = news {
                let all: Vec<ConnId> = sessions.iter().filter(|(_, s)| s.state == State::InGame).map(|(&i, _)| i).collect();
                for i in all {
                    out.push(i, pk.clone());
                }
            }
            let mut tag = Compound::new();
            tag.insert("trackingHandle", Value::Int(handle));
            st.nbt = Some(tag);
            // 1 本だけなら手の中で入れ替わる。束なら 1 本減って、つないだ物が持ち物に入る（同じ番号の物があれば重なる）
            let me = sessions.get_mut(&id).unwrap();
            let single = held.is_some_and(|h| h.count == 1);
            if let (true, Some(sl)) = (single, slot) {
                me.inv.set(Inv::Main, sl as usize, Some(st));
                let now = me.inv.main[sl as usize].clone();
                out.push(id, inv::inventory_slot(0, sl as u32, &now, &shared.tables));
                let eq = inv::mob_equipment(me.runtime_id, &me.inv.held().cloned(), me.inv.held_slot, 0, &shared.tables);
                out.broadcast(sessions, &eq, Some(id));
            } else {
                take_one(sessions, shared, id, slot, out);
                let me = sessions.get_mut(&id).unwrap();
                let (rest, touched) = me.inv.add(st, &shared.tables);
                for s in touched {
                    let sl = me.inv.main[s].clone();
                    out.push(id, inv::inventory_slot(0, s as u32, &sl, &shared.tables));
                }
                if let Some(r) = rest {
                    drop_at(sessions, shared, out, ents, rng, r, centre(p));
                }
            }
            true
        }
        "composter" => {
            let lvl = get_i("composter_fill_level");
            if lvl >= 8 {
                if !may {
                    return true;
                }
                put(c, sessions, out, p, state::set(&shared.blocks, rid, &[("composter_fill_level", V::I(0))]));
                if let Some(st) = stack_of(shared, "minecraft:bone_meal", 1) {
                    drop_at(sessions, shared, out, ents, rng, st, [p[0] as f32 + 0.5, p[1] as f32 + 1.1, p[2] as f32 + 0.5]);
                }
                out.broadcast(sessions, &sound("block.composter.empty", p, -1), None);
                return true;
            }
            let Some(ch) = hopper::compost_chance(&held_name) else { return false };
            if lvl == 7 || !may {
                return true;
            }
            if lvl == 0 || rng.f32() < ch {
                put(c, sessions, out, p, state::set(&shared.blocks, rid, &[("composter_fill_level", V::I(lvl + 1))]));
                out.broadcast(sessions, &pk::level_event(2005, [p[0] as f32, p[1] as f32 + 0.75, p[2] as f32], 0), None);
                out.broadcast(sessions, &sound("block.composter.fill_success", p, -1), None);
                if lvl + 1 == 7 {
                    hopper::ripen_later(p);
                }
            } else {
                out.broadcast(sessions, &sound("block.composter.fill", p, -1), None);
            }
            take_one(sessions, shared, id, slot, out);
            true
        }
        "decorated_pot" => {
            if !may {
                return true;
            }
            let mut be = c.w.block_entity(p, &shared.blocks, shared.fallback_block).unwrap_or_default();
            if be.str("id") != Some("DecoratedPot") {
                be.insert("id", Value::String("DecoratedPot".into()));
            }
            be.0.retain(|(k, _)| k != "animation");
            let inside = be.compound("item").and_then(|i| inv::stack_from_nbt(i, &shared.tables)).map(|(_, s)| s).filter(|s| !s.is_empty());
            let fits = held.filter(|h| !h.is_empty()).filter(|h| match &inside {
                None => true,
                Some(i) => i.id == h.id && i.meta == h.meta && crate::proto::nbt::same_item_nbt(&i.nbt, &h.nbt) && i.count < shared.tables.max_count(h.id),
            });
            let (anim, snd) = match fits {
                Some(h) => {
                    let mut one = h.clone();
                    one.count = inside.as_ref().map(|i| i.count).unwrap_or(0) + 1;
                    let max = shared.tables.max_count(h.id).max(1) as f32;
                    let data = ((0.7 + 0.5 * one.count as f32 / max) * 1000.0) as i32;
                    be.insert("item", Value::Compound(item_nbt(&one, shared)));
                    (2, sound_at("block.decorated_pot.insert", corner(p), data))
                }
                None => (1, sound_at("block.decorated_pot.insert_fail", corner(p), -1)),
            };
            c.w.set_block_entity(p, Some(be.clone()), &shared.blocks, shared.fallback_block);
            // 揺れ（animation）は送るだけで、ワールドには書かない
            be.insert("animation", Value::Byte(anim));
            out.broadcast(sessions, &block_actor_data(p, &with_pos(&be, p)), None);
            out.broadcast(sessions, &snd, None);
            if fits.is_some() {
                take_one(sessions, shared, id, slot, out);
            }
            true
        }
        "chiseled_bookshelf" => {
            let Some(i) = shelf_slot(get_i("direction"), face, click) else { return false };
            let mut be = c.w.block_entity(p, &shared.blocks, shared.fallback_block).unwrap_or_default();
            if be.str("id") != Some("ChiseledBookshelf") {
                be = Compound::new();
                be.insert("id", Value::String("ChiseledBookshelf".into()));
            }
            let mut items: Vec<Option<Stack>> = match be.get("Items") {
                Some(Value::List(_, l)) => l.iter().map(|v| if let Value::Compound(c) = v { inv::stack_from_nbt(c, &shared.tables).map(|(_, s)| s).filter(|s| !s.is_empty()) } else { None }).collect(),
                _ => vec![],
            };
            items.resize(6, None);
            let is_book = matches!(held_name.as_str(), "minecraft:book" | "minecraft:writable_book" | "minecraft:written_book" | "minecraft:enchanted_book");
            let taken = items[i].take();
            let snd = match (&taken, held.filter(|_| is_book)) {
                (Some(t), _) => if shared.tables.name(t.id) == "minecraft:enchanted_book" { "pickup_enchanted" } else { "pickup" },
                (None, Some(h)) => {
                    let mut one = h.clone();
                    one.count = 1;
                    items[i] = Some(one);
                    if held_name == "minecraft:enchanted_book" { "insert_enchanted" } else { "insert" }
                }
                (None, None) => return false,
            };
            if !may {
                return true;
            }
            let bits = items.iter().enumerate().fold(0, |a, (k, s)| if s.is_some() { a | (1 << k) } else { a });
            be.0.retain(|(k, _)| k != "Items" && k != "LastInteractedSlot");
            if bits != 0 {
                be.insert("BlockEntityVersion", Value::Int(0));
                let l = items.iter().map(|s| Value::Compound(s.as_ref().map(|s| item_nbt(s, shared)).unwrap_or_else(empty_item))).collect();
                be.insert("Items", Value::List(10, l));
                be.insert("LastInteractedSlot", Value::Int(i as i32 + 1));
            }
            let nr = state::set(&shared.blocks, rid, &[("books_stored", V::I(bits))]);
            put(c, sessions, out, p, nr);
            c.w.set_block_entity(p, Some(be.clone()), &shared.blocks, shared.fallback_block);
            out.broadcast(sessions, &block_actor_data(p, &with_pos(&be, p)), None);
            // 音の data は、変わる前のブロック番号（BDS: 入れるとき = 空の本棚・出すとき = 入っていた本棚）
            out.broadcast(sessions, &sound(snd, p, rid as i32), None);
            match taken {
                Some(t) => {
                    // 取り出した本は持ち物へ（入らなければ落とす）
                    let me = sessions.get_mut(&id).unwrap();
                    let (rest, touched) = me.inv.add(t, &shared.tables);
                    for s in touched {
                        let sl = me.inv.main[s].clone();
                        out.push(id, inv::inventory_slot(0, s as u32, &sl, &shared.tables));
                    }
                    if let Some(r) = rest {
                        drop_at(sessions, shared, out, ents, rng, r, centre(p));
                    }
                }
                None => take_one(sessions, shared, id, slot, out),
            }
            true
        }
        // 棚（物を 3 つ置ける。正面を触ると、当てた列の物と手の物を丸ごと入れ替える）
        _ if n.ends_with("_shelf") => {
            let dir = match state::get_s(&shared.blocks, rid, "minecraft:cardinal_direction") {
                Some("south") => 0,
                Some("west") => 1,
                Some("north") => 2,
                _ => 3,
            };
            let Some(i) = shelf_column(dir, face, click) else { return false };
            // 通電している棚は、つながった棚ごとホットバーと入れ替える
            if state::get_i(&shared.blocks, rid, "powered_bit") == Some(1) {
                if may {
                    shelf_multi_swap(c, sessions, id, p, rid, dir as usize, out);
                }
                return true;
            }
            let mut be = c.w.block_entity(p, &shared.blocks, shared.fallback_block).unwrap_or_default();
            if be.str("id") != Some("Shelf") {
                be = Compound::new();
                be.insert("id", Value::String("Shelf".into()));
            }
            let mut items: Vec<Option<Stack>> = match be.get("Items") {
                Some(Value::List(_, l)) => l.iter().map(|v| if let Value::Compound(c) = v { inv::stack_from_nbt(c, &shared.tables).map(|(_, s)| s).filter(|s| !s.is_empty()) } else { None }).collect(),
                _ => vec![],
            };
            items.resize(3, None);
            let hand = held.filter(|h| !h.is_empty()).cloned();
            let inside = items[i].take();
            let snd = match (&hand, &inside) {
                (None, None) => return false,
                (Some(_), None) => SHELF_PLACE,
                (None, Some(_)) => SHELF_TAKE,
                (Some(_), Some(_)) => SHELF_SWAP,
            };
            if !may {
                return true;
            }
            // 素手で触ったのに、いま選んでいる枠に物がある（同じ周で先に受け取った・持ち替えた）なら、上書きせずに送り直す
            if slot.is_none() && hand.is_none() {
                let me = sessions.get_mut(&id).unwrap();
                if me.inv.held().is_some_and(|h| !h.is_empty()) {
                    let sl = me.inv.held_slot as usize;
                    me.resend_slot(sl);
                    out.push(id, block_actor_data(p, &with_pos(&be, p)));
                    return true;
                }
            }
            items[i] = hand;
            // 全部空なら Items を書かない（BDS は {id: Shelf} だけを送る）
            be.0.retain(|(k, _)| k != "Items" && k != "BlockEntityVersion");
            if items.iter().any(|s| s.is_some()) {
                be.insert("BlockEntityVersion", Value::Int(0));
                let l = items.iter().map(|s| Value::Compound(s.as_ref().map(|s| item_nbt(s, shared)).unwrap_or_else(empty_item))).collect();
                be.insert("Items", Value::List(10, l));
            }
            c.w.set_block_entity(p, Some(be.clone()), &shared.blocks, shared.fallback_block);
            out.broadcast(sessions, &pk::update_block(p, rid), None);
            out.broadcast(sessions, &block_actor_data(p, &with_pos(&be, p)), None);
            out.broadcast(sessions, &sound_at(snd, corner(p), -1), None);
            // 手の物を、棚にあった物（無ければ空）に置き換える
            // （素手のときは slot が None なので、いま選んでいる場所を使う）
            {
                let me = sessions.get_mut(&id).unwrap();
                let slot = slot.unwrap_or(me.inv.held_slot as u8);
                me.inv.set(Inv::Main, slot as usize, inside);
                let sl = me.inv.main[slot as usize].clone();
                out.push(id, inv::inventory_slot(0, slot as u32, &sl, &shared.tables));
                let eq = inv::mob_equipment(me.runtime_id, &me.inv.held().cloned(), me.inv.held_slot, 0, &shared.tables);
                out.broadcast(sessions, &eq, Some(id));
            }
            true
        }
        "dragon_egg" => {
            if !may {
                return true;
            }
            for _ in 0..1000 {
                let to = [p[0] + rng.below(16) - rng.below(16), p[1] + rng.below(8) - rng.below(8), p[2] + rng.below(16) - rng.below(16)];
                if to == p || !c.is_air(c.get(to)) || c.w.block_at(to, &shared.blocks, shared.air, shared.fallback_block).is_none() {
                    continue;
                }
                let tick = sessions[&id].tick;
                let Some(w) = shared.world() else { return true };
                let mut q = crate::game::ticking::Queue::default();
                let mut tk = crate::game::ticking::Tk::new(shared, w, sessions, out, ents, rng, &mut q, tick);
                tk.set(p, shared.air);
                tk.set(to, rid);
                tk.send_near(p, pk::level_event(2010, corner(p), egg_data([p[0] - to[0], p[1] - to[1], p[2] - to[2]])));
                tk.flush();
                return true;
            }
            true
        }
        _ => false,
    }
}

/// 壊れた飾り壺・模様入りの本棚の中身を落とす
pub(super) fn broken(s: &Shared, sessions: &mut HashMap<ConnId, Session>, be: &Compound, p: [i32; 3], out: &mut Outbox, ents: &mut Entities, rng: &mut Rng) {
    let mut all: Vec<Stack> = vec![];
    if let Some(i) = be.compound("item") {
        all.extend(inv::stack_from_nbt(i, &s.tables).map(|(_, x)| x));
    }
    if let Some(Value::List(_, l)) = be.get("Items") {
        for v in l {
            if let Value::Compound(c) = v {
                all.extend(inv::stack_from_nbt(c, &s.tables).map(|(_, x)| x));
            }
        }
    }
    // 焚き火の上の食べ物（生のまま落ちる）
    for i in 1..=4 {
        if let Some(c) = be.compound(&format!("Item{i}")) {
            all.extend(inv::stack_from_nbt(c, &s.tables).map(|(_, x)| x));
        }
    }
    for st in all.into_iter().filter(|x| !x.is_empty()) {
        drop_at(sessions, s, out, ents, rng, st, centre(p));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shelf_slots() {
        // 南向き（direction 0）: 正面は南の面（3）。真ん中の少し上 = 上段の中 = 枠 1（BDS: books_stored 2・LastInteractedSlot 2）
        assert_eq!(shelf_slot(0, 3, [0.5, 0.5, 1.0]), Some(1));
        assert_eq!(shelf_slot(0, 3, [0.1, 0.9, 1.0]), Some(0));
        assert_eq!(shelf_slot(0, 3, [0.9, 0.1, 1.0]), Some(5));
        assert_eq!(shelf_slot(0, 2, [0.5, 0.5, 0.0]), None);
        // 北向き: 左右が逆
        assert_eq!(shelf_slot(2, 2, [0.1, 0.9, 0.0]), Some(2));
        assert_eq!(shelf_slot(2, 3, [0.5, 0.5, 1.0]), None);
        assert_eq!(shelf_slot(1, 4, [0.0, 0.2, 0.9]), Some(5));
        assert_eq!(shelf_slot(3, 5, [1.0, 0.7, 0.9]), Some(0));
    }

    #[test]
    fn egg_event_data() {
        // BDS: [758 120 0] → [768 120 -4] で 17432580、[972 120 0] → [976 125 6] で 117703942
        assert_eq!(egg_data([758 - 768, 0, 0 - (-4)]), 17432580);
        assert_eq!(egg_data([972 - 976, 120 - 125, 0 - 6]), 117703942);
    }

    #[test]
    fn candle_names() {
        assert_eq!(candle_cake_of("minecraft:candle").as_deref(), Some("minecraft:candle_cake"));
        assert_eq!(candle_cake_of("minecraft:red_candle").as_deref(), Some("minecraft:red_candle_cake"));
        assert_eq!(candle_cake_of("minecraft:stick"), None);
    }
}
