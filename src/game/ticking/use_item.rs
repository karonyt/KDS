//! アイテムをブロックに使う: バケツ（汲む・置く・水を含むブロックへ）・ガラス瓶（水を汲んで水入り瓶）と骨粉（dragonfly の item/bucket.go・bone_meal と各ブロックの BoneMeal）。
//! src/game/blocks の use_on から、置くブロックを探す前に呼ぶ。

use super::kind::Liq;
use super::{liquid, Queue, Tk};
use crate::game::blocks::place::side;
use crate::game::entities::Entities;
use crate::game::inventory as inv;
use crate::game::items::{Rng, Stack};
use crate::game::players::Outbox;
use crate::game::session::{Session, Shared};
use crate::nethernet::server::ConnId;
use std::collections::HashMap;

/// 使えたら true（置く処理へは進まない）。
#[allow(clippy::too_many_arguments)]
pub fn use_on(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, pos: [i32; 3], face: u8, held: &Stack, slot: Option<u8>, out: &mut Outbox, ents: &mut Entities, rng: &mut Rng) -> bool {
    let Some(w) = shared.world() else { return false };
    let item = shared.tables.name(held.id).to_string();
    let item = item.strip_prefix("minecraft:").unwrap_or(&item);
    // 魚・ウーパールーパー・オタマジャクシ入りのバケツ（mobs/bucket.rs）は、水を置いて中のモブを出す
    let fish = crate::game::mobs::bucket::mob_of(item).is_some();
    let mut released = None;
    let general = fish
        || matches!(item, "bone_meal" | "bucket" | "water_bucket" | "lava_bucket" | "flint_and_steel" | "fire_charge" | "ender_eye" | "glass_bottle" | "powder_snow_bucket" | "sulfur_cube_bucket");
    let mut cube_at = None;
    // 大釜に使う物（cauldron.rs）。粉雪のバケツ・ポーション・染料・革の装備・矢などは、大釜のときだけここで扱う
    let on_cauldron = super::cauldron::takes(item)
        && w.block_at(pos, &shared.blocks, shared.air, shared.fallback_block).is_some_and(|r| crate::game::blocks::state::short(&shared.blocks, r) == "cauldron");
    if !general && !on_cauldron {
        return false;
    }
    let me = &sessions[&id];
    if !crate::game::players::may_edit(me, shared, pos) && !crate::game::players::may_edit(me, shared, side(pos, face)) {
        return false;
    }
    let mut q = Queue::default();
    let tick = me.tick;
    // 使った人の足元（BDS はバケツですくう音をここから鳴らす）
    let feet = [me.position[0], me.position[1] - 1.62, me.position[2]];
    // 骨粉で育つのは karo.blockChange の Grow（source はプレイヤー）。ほかはプレイヤーが置く・壊すなので出さない
    let ksrc = (item == "bone_meal" && crate::script::kevents_blocks::on(crate::script::kevents_blocks::GROW)).then(|| crate::script::events::pdesc(me));
    let mut tk = Tk::new(shared, w, sessions, out, ents, rng, &mut q, tick);
    if let Some(j) = ksrc {
        tk.kc = crate::script::kevents_blocks::GROW;
        tk.ksrc = j;
    }
    let mut new_item: Option<&str> = None;
    let mut in_cauldron = None;
    let used = match item {
        _ if on_cauldron => {
            let dyed = held.nbt.as_ref().is_some_and(|n| n.get("customColor").is_some());
            in_cauldron = super::cauldron::use_item(&mut tk, pos, item, held.meta, held.count, dyed);
            in_cauldron.is_some()
        }
        "bone_meal" => super::grow::bone_meal(&mut tk, pos),
        "ender_eye" => fill_end_frame(&mut tk, pos),
        "flint_and_steel" | "fire_charge" => {
            use crate::game::blocks::state::{self, V};
            let r = tk.get(pos);
            let n = state::name(&shared.blocks, r).strip_prefix("minecraft:").unwrap_or("").to_string();
            // tntexplodes が false なら TNT に火はつかない（何も起きない）
            if n == "tnt" && !crate::game::mobs::tnt::ignites(shared) {
                return false;
            }
            if n == "tnt" {
                // TNT に火をつける（ブロックを消して、火のついた TNT を出す）
                let air = tk.air();
                tk.set(pos, air);
                let fuse = crate::game::mobs::tnt::FUSE;
                crate::game::mobs::tnt::spawn_at_block(&mut tk.ents.mobs, shared, tk.sessions, tk.out, tk.rng, pos, fuse);
            }
            let lit = if n == "tnt" {
                Some(tk.air())
            } else if n == "candle" || n.ends_with("_candle") || n.ends_with("candle_cake") {
                Some(state::set(&shared.blocks, r, &[("lit", V::B(true))]))
            } else if n == "campfire" || n == "soul_campfire" {
                Some(state::set(&shared.blocks, r, &[("extinguished", V::B(false))]))
            } else {
                None
            };
            // 火のついた焚き火に火打石: 何も変わらないが道具は傷む（BDS 1.26.70.3 12/22）
            let relit = item == "flint_and_steel" && lit == Some(r) && (n == "campfire" || n == "soul_campfire");
            let done = match lit {
                Some(nr) if nr != r => {
                    tk.set(pos, nr);
                    true
                }
                Some(_) => false,
                None if light_portal(&mut tk, side(pos, face)) => {
                    // portalActivate（after）。BDS の出る条件・location は未確認（火をつけた所を渡す）
                    let b = crate::script::host::world1::bit("WorldAfterEvents.portalActivate");
                    if crate::script::events::wants(b) {
                        let at = side(pos, face);
                        let s = &tk.sessions[&id];
                        crate::script::events::after(b, serde_json::json!({ "d": s.dim, "l": [at[0], at[1], at[2]], "player": crate::script::events::pdesc(s) }));
                    }
                    true
                }
                None => {
                    // 火が残れない所（支えも燃える物も無い）でも、空いていれば使ったことになる（BDS: 音と道具の傷みだけ）
                    let to = side(pos, face);
                    let before = tk.get(to);
                    super::nature::start_fire(&mut tk, to);
                    tk.get(to) != before || before == tk.air()
                }
            };
            if done {
                // BDS 1.26.70.3: 火打石の音は ignite。ろうそく・焚き火に点けたときはそのブロックの角、火を置いたときは火の中心。
                // TNT は導火線の音（LevelEvent 1005。tnt.rs）だけ。ファイヤーチャージは LevelEvent 1008（data 78642・火を置いた所の角）
                let at = if lit.is_none() { side(pos, face) } else { pos };
                let corner = [at[0] as f32, at[1] as f32, at[2] as f32];
                if item == "fire_charge" {
                    // 1008 はいつも当てた面の先の角。ろうそく・焚き火に点けたときは ignite（そのブロックの角）も鳴る
                    let to = side(pos, face);
                    tk.send_near(pos, crate::proto::packets::level_event(1008, [to[0] as f32, to[1] as f32, to[2] as f32], 78642));
                    if lit.is_some() && n != "tnt" {
                        tk.send_near(pos, crate::game::blocks::sound_at("ignite", corner, -1));
                    }
                } else if n == "tnt" {
                } else if lit.is_none() {
                    tk.send_near(pos, crate::game::blocks::sound_at("ignite", [corner[0] + 0.5, corner[1] + 0.5, corner[2] + 0.5], -1));
                } else {
                    tk.send_near(pos, crate::game::blocks::sound_at("ignite", corner, -1));
                }
                // 焚き火に点けると、ブロックエンティティが送り直される（BDS）
                if n == "campfire" || n == "soul_campfire" {
                    let be = campfire_be(&tk, pos);
                    tk.send_near(pos, crate::game::blocks::block_actor_data(pos, &be));
                }
            }
            done || relit
        }
        "glass_bottle" => {
            // 水（源でも流れでも）に向けると水入り瓶（potion の 0）。水は減らない（BDS・Java と同じ）
            let water = [pos, side(pos, face)].into_iter().find(|&p| { let r = tk.get(p); tk.k.liq(r).is_some_and(|l| l.0 == Liq::Water) });
            match water {
                Some(p) => {
                    tk.sound("bottle.fill", p);
                    new_item = Some("potion");
                    true
                }
                None => false,
            }
        }
        "bucket" => {
            let mut got = None;
            for p in [pos, side(pos, face)] {
                if let Some(t) = liquid::take_source(&mut tk, p) {
                    got = Some((t, p));
                    break;
                }
            }
            match got {
                Some((t, p)) => {
                    tk.send_near(p, crate::game::blocks::sound_at(if t == Liq::Water { "bucket.fill.water" } else { "bucket.fill.lava" }, feet, -1));
                    new_item = Some(if t == Liq::Water { "water_bucket" } else { "lava_bucket" });
                    true
                }
                // 粉雪をすくう（クリックした粉雪そのもの。どの面でも。BDS 1.26.70.3: 音は足元から bucket.fill.powder_snow）
                None if crate::game::blocks::state::short(&shared.blocks, tk.get(pos)) == "powder_snow" => {
                    let air = tk.air();
                    tk.set(pos, air);
                    tk.send_near(pos, crate::game::blocks::sound_at("bucket.fill.powder_snow", feet, -1));
                    new_item = Some("powder_snow_bucket");
                    true
                }
                None => false,
            }
        }
        "powder_snow_bucket" | "sulfur_cube_bucket" => {
            // 粉雪のバケツ: クリックした面の先に粉雪を置く（音は足元から bucket.empty.powder_snow）。
            // 硫黄キューブのバケツ（1.26.70）: 面の先に硫黄キューブを出す（水は置かない。音は bucket.empty.land_animal）。BDS 1.26.70.3
            let a = tk.get(pos);
            // その場に入るのは、重ねた雪に使ったときだけ。草・液体の上面なら 1 つ上（BDS 1.26.70.3・12/23）
            let target = if thin_snow(&tk, a) { pos } else { side(pos, face) };
            let b = tk.get(target);
            if b != tk.air() && !tk.info(b).replaceable && !thin_snow(&tk, b) {
                false
            } else if item == "powder_snow_bucket" {
                match crate::game::blocks::state::of(&shared.blocks, "minecraft:powder_snow", &[]) {
                    Some(r) => {
                        tk.set(target, r);
                        tk.send_near(target, crate::game::blocks::sound_at("bucket.empty.powder_snow", feet, -1));
                        new_item = Some("bucket");
                        true
                    }
                    None => false,
                }
            } else {
                tk.send_near(target, crate::game::blocks::sound_at("bucket.empty.land_animal", feet, -1));
                cube_at = Some(target);
                new_item = Some("bucket");
                true
            }
        }
        _ => {
            let t = if item == "water_bucket" || fish { Liq::Water } else { Liq::Lava };
            let a = tk.get(pos);
            let i = tk.info(a);
            // 置く所（BDS 1.26.70.3 で 21 種 × バケツ 4 種 × 面 3 つを測った。12/23）: ふつうはクリックした面の先。水源・溶岩（源も流れも）・草の
            // 上面に使えば 1 つ上で、下の源は消えない（前はその場に置いて、溶岩源へ水・水源へ溶岩で源が消えていた）。
            // その場に入るのは、水を含める物・水の流れ・重ねた雪だけ。生き物のバケツは物に水を含めない（水源にはそのまま出せる）
            // 背の高い草は、水ならその場（溶岩は 1 つ上）
            let tall = t == Liq::Water && matches!(crate::game::blocks::state::short(&shared.blocks, a), "tall_grass" | "large_fern");
            let at_pos = a == tk.air()
                || thin_snow(&tk, a)
                || tall
                || match liquid::of(&tk, a) {
                    Some(l) => t == Liq::Water && l.t == Liq::Water && (fish || l.depth != 8 || l.falling),
                    None => !fish && i.disp > 0 && liquid::can_displace(i, t, 8, false),
                };
            let target = if at_pos { pos } else { side(pos, face) };
            // 生き物のバケツ: 水を含める物（柵など）には置けない。もう水を含んでいれば出せる
            let refused = fish && {
                let (b, l1) = tk.layers(target);
                let j = tk.info(b);
                b != tk.air() && tk.k.liq(b).is_none() && !thin_snow(&tk, b) && !j.replaceable && j.removable == 0 && j.disp > 0 && tk.k.liq(l1).is_none()
            };
            if !refused && liquid::place_source(&mut tk, target, t) {
                if fish {
                    // BDS 1.26.70.3: 音は使った人の足元から（ウーパールーパーとオタマジャクシは水の音）
                    let snd = if matches!(item, "axolotl_bucket" | "tadpole_bucket") { "bucket.empty.water" } else { "bucket.empty.fish" };
                    tk.send_near(target, crate::game::mobs::mob_sound(snd, feet, ""));
                    released = Some(target);
                } else {
                    tk.sound(if t == Liq::Water { "bucket.empty.water" } else { "bucket.empty.lava" }, target);
                }
                new_item = Some("bucket");
                true
            } else {
                false
            }
        }
    };
    tk.flush();
    drop(tk);
    if !used {
        return false;
    }
    if let Some(at) = released {
        crate::game::mobs::bucket::release(ents, sessions, shared, out, item, held.nbt.as_ref(), at);
    }
    if let Some(at) = cube_at {
        // すくった硫黄キューブなら、その記録（大きさ・吸い込んだブロック）で戻す
        crate::game::mobs::bucket::release_dry(ents, shared, item, held.nbt.as_ref(), at);
    }
    if let Some(u) = in_cauldron {
        cauldron_result(sessions, shared, id, slot, u, out, ents);
        return true;
    }
    // サバイバル: 骨粉を 1 つ減らす・バケツを入れ替える・火打石は耐久を減らす
    let Some(slot) = slot else { return true };
    if item == "flint_and_steel" {
        // 耐久を 1 減らす（火打石は道具の種類が無いので wear_held では減らない。耐久力のエンチャントも見る）
        let s = sessions.get_mut(&id).unwrap();
        if s.game_mode != 1 {
            let dur = shared.tables.info(held.id).map(|i| i.durability).unwrap_or(0);
            if let Some(cur) = s.inv.main[slot as usize].clone().filter(|c| c.id == held.id && dur > 0) {
                let next = crate::game::survival::damage_stack(cur, 1, dur);
                if next.is_none() {
                    let p = s.position;
                    out.broadcast(sessions, &crate::game::mobs::mob_sound("break", p, "minecraft:player"), None);
                }
                let s = sessions.get_mut(&id).unwrap();
                s.inv.set(inv::Inv::Main, slot as usize, next);
                let sl = s.inv.main[slot as usize].clone();
                out.push(id, inv::inventory_slot(0, slot as u32, &sl, &shared.tables));
            }
        }
        return true;
    }
    let t = &shared.tables;
    let s = sessions.get_mut(&id).unwrap();
    let cur = s.inv.main[slot as usize].clone();
    let Some(mut cur) = cur else { return true };
    let make = |n: &str| t.by_name(&format!("minecraft:{n}")).map(|info| Stack { id: info.id, meta: 0, count: 1, block_rid: t.item_block(&format!("minecraft:{n}"), 0), nbt: None, stack_id: 0 });
    match new_item.and_then(make) {
        Some(ni) if cur.count <= 1 => {
            s.inv.set(inv::Inv::Main, slot as usize, Some(ni));
        }
        other => {
            cur.count -= 1;
            s.inv.set(inv::Inv::Main, slot as usize, (cur.count > 0).then_some(cur));
            if let Some(ni) = other {
                let (left, touched) = s.inv.add(ni, t);
                for i in touched {
                    let sl = s.inv.main[i].clone();
                    out.push(id, inv::inventory_slot(0, i as u32, &sl, t));
                }
                if let Some(l) = left {
                    let pos = s.position;
                    ents.spawn_item(shared, sessions, out, l, [pos[0], pos[1] - 1.0, pos[2]], [0.0, 0.1, 0.0], 40);
                }
            }
        }
    }
    let s = sessions.get_mut(&id).unwrap();
    let sl = s.inv.main[slot as usize].clone();
    out.push(id, inv::inventory_slot(0, slot as u32, &sl, t));
    true
}

/// 大釜に物を使った結果を、手の物（持ち物の slot）に当てる。クリエイティブ（slot なし）は手の物を変えない
pub(super) fn cauldron_result(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, slot: Option<u8>, u: super::cauldron::Used, out: &mut Outbox, ents: &mut Entities) {
    use super::cauldron::Used;
    let Some(slot) = slot else { return };
    let slot = slot as usize;
    let t = &shared.tables;
    let s = sessions.get_mut(&id).unwrap();
    let Some(mut cur) = s.inv.main[slot].clone() else { return };
    let make = |n: &str, meta: u32, count: u8| {
        let name = format!("minecraft:{n}");
        t.by_name(&name).map(|info| Stack { id: info.id, meta, count, block_rid: t.item_block(&name, meta), nbt: None, stack_id: 0 })
    };
    // 手に入りきらず、持ち物へ足す物
    let mut extra: Option<Stack> = None;
    match u {
        Used::Swap(n, meta) => {
            let ni = make(n, meta, 1);
            if cur.count <= 1 {
                s.inv.set(inv::Inv::Main, slot, ni);
            } else {
                cur.count -= 1;
                s.inv.set(inv::Inv::Main, slot, Some(cur));
                extra = ni;
            }
        }
        Used::Consume => {
            cur.count -= 1;
            s.inv.set(inv::Inv::Main, slot, (cur.count > 0).then_some(cur));
        }
        Used::Color(c) => {
            let mut nbt = cur.nbt.take().unwrap_or_default();
            nbt.0.retain(|(k, _)| k != "customColor");
            if let Some(c) = c {
                nbt.insert("customColor", crate::proto::nbt::Value::Int(c));
            }
            cur.nbt = (!nbt.0.is_empty()).then_some(nbt);
            s.inv.set(inv::Inv::Main, slot, Some(cur));
        }
        Used::Become(n) => {
            if let Some(mut ni) = make(n, 0, cur.count) {
                ni.nbt = cur.nbt.take();
                s.inv.set(inv::Inv::Main, slot, Some(ni));
            }
        }
        Used::Tip(n, aux) => {
            let tipped = make("arrow", aux, n.min(cur.count));
            if n >= cur.count {
                s.inv.set(inv::Inv::Main, slot, tipped);
            } else {
                cur.count -= n;
                s.inv.set(inv::Inv::Main, slot, Some(cur));
                extra = tipped;
            }
        }
    }
    if let Some(e) = extra {
        let (left, touched) = s.inv.add(e, t);
        for i in touched {
            let sl = s.inv.main[i].clone();
            out.push(id, inv::inventory_slot(0, i as u32, &sl, t));
        }
        if let Some(l) = left {
            let pos = s.position;
            ents.spawn_item(shared, sessions, out, l, [pos[0], pos[1] - 1.0, pos[2]], [0.0, 0.1, 0.0], 40);
        }
    }
    let s = sessions.get_mut(&id).unwrap();
    let sl = s.inv.main[slot].clone();
    out.push(id, inv::inventory_slot(0, slot as u32, &sl, t));
}

/// 黒曜石の枠（中 2〜21 × 3〜21）の中なら、ネザーゲートで埋める（BDS と同じ大きさ）。
/// 火打石・ファイヤーチャージのほか、延焼・溶岩からの着火で火が置かれたときも（nature.rs。BDS 1.26.70.3 は延焼の火でも開いた）。
pub(crate) fn light_portal(tk: &mut Tk, p: [i32; 3]) -> bool {
    use crate::game::blocks::state::{self, V};
    let obs = |tk: &mut Tk, q: [i32; 3]| state::name(&tk.sh.blocks, tk.get(q)) == "minecraft:obsidian";
    let empty = |tk: &mut Tk, q: [i32; 3]| {
        let r = tk.get(q);
        r == tk.air() || state::name(&tk.sh.blocks, r) == "minecraft:fire"
    };
    if !empty(tk, p) {
        return false;
    }
    for (axis, d) in [("x", [1, 0, 0]), ("z", [0, 0, 1])] {
        let at = |q: [i32; 3], k: i32, h: i32| [q[0] + d[0] * k, q[1] + h, q[2] + d[2] * k];
        // 下の枠まで降りる
        let mut b = p;
        let mut n = 0;
        while empty(tk, [b[0], b[1] - 1, b[2]]) && n < 21 {
            b[1] -= 1;
            n += 1;
        }
        if !obs(tk, [b[0], b[1] - 1, b[2]]) {
            continue;
        }
        // 左の端まで
        let mut k0 = 0;
        while k0 > -21 && empty(tk, at(b, k0 - 1, 0)) && obs(tk, at(b, k0 - 1, -1)) {
            k0 -= 1;
        }
        if !obs(tk, at(b, k0 - 1, 0)) {
            continue;
        }
        let mut w = 1;
        while w < 22 && empty(tk, at(b, k0 + w, 0)) && obs(tk, at(b, k0 + w, -1)) {
            w += 1;
        }
        if !(2..=21).contains(&w) || !obs(tk, at(b, k0 + w, 0)) {
            continue;
        }
        // 高さ: 両側が黒曜石で中が空の段を数える
        let mut h = 0;
        'up: while h < 22 {
            if !obs(tk, at(b, k0 - 1, h)) || !obs(tk, at(b, k0 + w, h)) {
                break;
            }
            for k in 0..w {
                if !empty(tk, at(b, k0 + k, h)) {
                    break 'up;
                }
            }
            h += 1;
        }
        if !(3..=21).contains(&h) || !(0..w).all(|k| obs(tk, at(b, k0 + k, h))) {
            continue;
        }
        let Some(portal) = state::of(&tk.sh.blocks, "minecraft:portal", &[("portal_axis", V::S(axis))]) else { return false };
        let mut placed = Vec::with_capacity((w * h) as usize);
        for y in 0..h {
            for k in 0..w {
                tk.set(at(b, k0 + k, y), portal);
                placed.push(at(b, k0 + k, y));
            }
        }
        // 開いた瞬間に、ブロックごとにゾンビピグリンが湧くか試す（BDS 1.26.70.3。portal.rs）
        super::portal::opened(tk, &placed);
        // 音は出さない（BDS 1.26.70.3: 火打石では ignite だけ・延焼では何も鳴らない。12/14 までは portal.trigger を鳴らしていた）
        return true;
    }
    false
}

/// エンダーアイをエンドポータルの枠へ入れる。12 個そろったら中の 3×3 をエンドポータルにする（src/game/dimension.rs）。
fn fill_end_frame(tk: &mut Tk, p: [i32; 3]) -> bool {
    use crate::game::blocks::state::{self, V};
    let sh = tk.sh;
    let blocks = &sh.blocks;
    let r = tk.get(p);
    if state::name(blocks, r) != "minecraft:end_portal_frame" || state::get_b(blocks, r, "end_portal_eye_bit") {
        return false;
    }
    tk.set(p, state::set(blocks, r, &[("end_portal_eye_bit", V::B(true))]));
    // 位置は上の面の中心（BDS 1.26.70.3）
    tk.send_near(p, crate::game::blocks::sound_at("block.end_portal_frame.fill", [p[0] as f32 + 0.5, p[1] as f32 + 1.0, p[2] as f32 + 0.5], -1));
    let mut get = |q: [i32; 3]| {
        let b = tk.get(q);
        (state::name(blocks, b) == "minecraft:end_portal_frame", state::get_b(blocks, b, "end_portal_eye_bit"))
    };
    if let Some(inside) = crate::game::dimension::end_ring(&mut get, p) {
        if let Some(ep) = state::of(blocks, "minecraft:end_portal", &[]) {
            for q in inside {
                tk.set(q, ep);
            }
            tk.sound("block.end_portal.spawn", p);
        }
    }
    true
}

/// 焚き火のブロックエンティティ（送る形。無ければ空の枠 4 つ）
pub(super) fn campfire_be(tk: &Tk, p: [i32; 3]) -> crate::proto::nbt::Compound {
    use crate::proto::nbt::Value;
    let mut be = tk.w.block_entity(p, &tk.sh.blocks, tk.sh.fallback_block).filter(|b| b.str("id") == Some("Campfire")).unwrap_or_default();
    be.insert("id", Value::String("Campfire".into()));
    for i in 1..=4 {
        if be.get(&format!("ItemTime{i}")).is_none() {
            be.insert(&format!("ItemTime{i}"), Value::Int(0));
        }
    }
    be.insert("x", Value::Int(p[0]));
    be.insert("y", Value::Int(p[1]));
    be.insert("z", Value::Int(p[2]));
    be
}

/// 重ねた雪（いっぱいの 8 段でない物）。バケツの液体・粉雪はこれをその場で置き換える（BDS 1.26.70.3 で 1 段と 4 段を測った。12/23）
fn thin_snow(tk: &Tk, r: u32) -> bool {
    tk.info(r).k == super::kind::K::Snow && crate::game::blocks::state::get_i(&tk.sh.blocks, r, "height").is_some_and(|h| h < 7)
}
