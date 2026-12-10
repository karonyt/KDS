//! ディスペンサー・ドロッパー（信号が入って triggered_bit が立った 4 tick 後に 1 回。redstone の Fx::Dispense から）。
//!
//! 中身の空でない場所をランダムに 1 つ選ぶ（バニラ）。
//! - ドロッパー: 前に入れ物があれば 1 個入れる（いっぱいなら何もしない）、無ければ前へ落とす。
//! - ディスペンサー: 物ごとのふるまい（Java/統合版の DispenseItemBehavior）。
//!   矢・効能付きの矢 → 撃つ（拾える）／雪玉・卵・スプラッシュ/残留ポーション・経験値の瓶 → 投げる／ファイヤーチャージ → 小さい火の玉／
//!   花火 → 前へ飛ばす／水・溶岩バケツ → 前に置いてバケツに／空のバケツ → 前の水源・溶岩源を汲む／TNT → 火のついた TNT／
//!   骨粉 → 前のブロックに使う／火打石 → 前に火（TNT なら火をつける。耐久 −1）／防具・エリトラ・頭・くりぬいたカボチャ → 前の人・防具立てに着せる／
//!   シュルカーボックス → 前に置く（中身ごと）／トロッコ → 前のレールに置く／ボート → 前の水に浮かべる／スポーンエッグ・防具立て → 前に出す／
//!   ガラス瓶 → 前の水を汲む（水入り瓶）／ハサミ → 前の羊などの毛を刈る（耐久 −1。刈れなければ失敗）／
//!   鞍 → 前のブタ・馬などに付ける／馬の鎧 → 前の飼い慣らした馬に着せる（どちらも付けられなければ落とす）／それ以外 → 前へ落とす。
//! - 音と粒（BDS 1.26.66 で撮った。12/8）: 前へ出した・使った → 煙 2000 と出す所の音 block.click（ドロッパーが落としたときは角にも block.click）、
//!   撃った → 1002 も、前の入れ物へ入れた → 何も無し、空・何もできない → 角に block.click.fail。バケツの音は出さない。

use super::hopper::{insert_one, put_into, take_one, Acc};
use super::state::{self, V};
use super::Ctx;
use crate::game::entities::Entities;
use crate::game::items::{Rng, Stack};
use crate::game::players::Outbox;
use crate::game::session::{Event, Session, Shared, State};
use crate::game::ticking::{kind::Liq, liquid, Queue, Tk};
use crate::nethernet::server::ConnId;
use crate::proto::packets as pk;
use std::collections::HashMap;

type P = [i32; 3];

const DIRS: [[f32; 3]; 6] = [[0.0, -1.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0], [0.0, 0.0, 1.0], [-1.0, 0.0, 0.0], [1.0, 0.0, 0.0]];

/// どうなったか
enum Done {
    /// 1 個使った
    Used,
    /// その場所の物を置き換えた（バケツ ⇔ 水入りバケツなど。1 個だけ使い、できた物をほかの場所へ入れる）
    Swap(Stack),
    /// 耐久を 1 減らした
    Worn,
    /// 撃った（1 個使った）
    Shot,
    /// 何もできなかった
    Fail,
    /// 落とす（ふつうの物）
    Drop,
}

/// 音（LevelSoundEvent。位置はそのまま）
fn sound_data(name: &str, pos: [f32; 3], data: i32) -> Vec<u8> {
    pk::packet(123, |w| {
        w.string(name).vec3(pos).vari32(data).string(":").bool(false).bool(false).i64(-1).bool(false);
    })
}

fn sound_at(name: &str, pos: [f32; 3]) -> Vec<u8> {
    pk::packet(123, |w| {
        w.string(name).vec3(pos).vari32(-1).string(":").bool(false).bool(false).i64(-1).bool(false);
    })
}

/// 空・何もできない: ブロックの角に block.click.fail（BDS）
fn click_fail(p: P) -> Vec<u8> {
    sound_at("block.click.fail", [p[0] as f32, p[1] as f32, p[2] as f32])
}

fn center(p: P) -> [f32; 3] {
    [p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5]
}

fn make(shared: &Shared, name: &str, meta: u32) -> Option<Stack> {
    let t = &shared.tables;
    let full = format!("minecraft:{name}");
    t.by_name(&full).map(|i| Stack { id: i.id, meta, count: 1, block_rid: t.item_block(&full, meta), nbt: None, stack_id: 0 })
}

/// 信号が入った（redstone の Fx::Dispense から）
#[allow(clippy::too_many_arguments)]
pub fn run(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, ents: &mut Entities, rng: &mut Rng, p: P, face: u8, dropper: bool) {
    let Some(c) = Ctx::new(shared) else { return };
    if c.name(c.get(p)) == "crafter" {
        return super::crafter::craft(sessions, shared, out, ents, rng, p);
    }
    let face = face.min(5);
    let at = center(p);
    let mut acc = Acc::new(&c);
    let me = {
        let mut bw = shared.bw().lock().unwrap();
        acc.open(&mut bw, p)
    };
    let Some(mut me) = me else {
        out.broadcast(sessions, &click_fail(p), None);
        return;
    };
    let full: Vec<usize> = (0..me.items.len()).filter(|&i| me.items[i].as_ref().is_some_and(|x| !x.is_empty())).collect();
    if full.is_empty() {
        out.broadcast(sessions, &click_fail(p), None);
        let mut bw = shared.bw().lock().unwrap();
        acc.close(&mut bw, sessions, out, me);
        return;
    }
    let i = full[(rng.next() as usize) % full.len()];
    let st = me.items[i].clone().unwrap();
    let front = super::place::side(p, face);
    // 前の入れ物へ入れた（BDS は音も煙も出さない）
    let mut into = false;
    let done = if dropper && c.name(c.get(front)) == "jukebox" {
        // ジュークボックス: 空ならレコードを 1 枚入れて鳴らす（BDS 1.26.70.3 で確かめた。12/9: 71 秒の曲 11 を入れると
        // 再生中だけ隣の線が 15・72 秒で終わって 0・下のホッパーがレコードを取った）。レコードでない物・もう入っているときは
        // 入れ物がいっぱいのときと同じく、何も出さない（ここは Java の ContainerSingleItem から。BDS では未確認）
        if super::jukebox::hopper_put(&mut acc, sessions, out, front, &st) {
            into = true;
            Done::Used
        } else {
            Done::Fail
        }
    } else if dropper {
        // 前の入れ物へ（入れ物の面のきまりつき）
        let dst = {
            let mut bw = shared.bw().lock().unwrap();
            acc.open(&mut bw, front)
        };
        match dst {
            Some(mut d) => {
                let ok = put_into(&mut d, super::place::opposite_face(face), &st, &shared.tables);
                let mut bw = shared.bw().lock().unwrap();
                acc.close(&mut bw, sessions, out, d);
                if ok {
                    into = true;
                    Done::Used
                } else {
                    Done::Fail
                }
            }
            None => Done::Drop,
        }
    } else {
        behaviour(&c, sessions, shared, out, ents, rng, p, face, front, &st)
    };
    let dir = DIRS[face as usize];
    let (shot, fail, dropped) = (matches!(done, Done::Shot), matches!(done, Done::Fail), matches!(done, Done::Drop));
    match done {
        Done::Fail => {
            out.broadcast(sessions, &click_fail(p), None);
        }
        Done::Drop => {
            let mut one = st.clone();
            one.count = 1;
            // 横向きの出る高さは真ん中の 0.23125 下（BDS 1.26.70.3: y 122 のディスペンサーで 122.26875。12/10 までは Java の 0.15625）
            let pos = [at[0] + dir[0] * 0.7, at[1] + dir[1] * 0.7 - if face <= 1 { 0.125 } else { 0.23125 }, at[2] + dir[2] * 0.7];
            // Java の DefaultDispenseItemBehavior: 速さ 0.2〜0.3・上へ 0.2・ばらつきは正規分布 0.0075×6
            // （BDS で 6 回: 横 −0.075〜0・上 0.126〜0.204。12/10 までは山形の乱数で、ばらつきが 4 割ほどだった）
            let sp = rng.f32() * 0.1 + 0.2;
            let g = |rng: &mut Rng| (-2.0 * rng.f32().max(1e-6).ln()).sqrt() * (std::f32::consts::TAU * rng.f32()).cos() * 0.0075 * 6.0;
            let v = [dir[0] * sp + g(rng), 0.2 + g(rng), dir[2] * sp + g(rng)];
            ents.spawn_item(shared, sessions, out, one, pos, v, 10);
            take_one(&mut me.items, i);
        }
        Done::Used | Done::Shot => {
            take_one(&mut me.items, i);
        }
        Done::Worn => {
            let dur = shared.tables.info(st.id).map(|x| x.durability).unwrap_or(0);
            me.items[i] = crate::game::survival::damage_stack(st.clone(), 1, dur);
            if me.items[i].is_none() {
                out.broadcast(sessions, &super::sound("break", p, -1), None);
            }
        }
        Done::Swap(new) => {
            if st.count <= 1 {
                me.items[i] = Some(new);
            } else {
                take_one(&mut me.items, i);
                let all: Vec<usize> = (0..me.items.len()).collect();
                if !insert_one(&mut me.items, &all, &new, &shared.tables) {
                    // 入らない: 前へ落とす
                    let pos = [at[0] + dir[0] * 0.7, at[1] + dir[1] * 0.7 - 0.15, at[2] + dir[2] * 0.7];
                    ents.spawn_item(shared, sessions, out, new, pos, [dir[0] * 0.2, 0.2, dir[2] * 0.2], 10);
                }
            }
        }
    }
    // 煙（2000）は出す所（前の面の外 0.7・0.2 下）に、data は向き (x+1)+(z+1)×3。撃った音 1002 は data 78642（高さ 1.2×65536）。
    // どちらも BDS 1.26.66 で撮った値（東 5・西 3・上 4）
    let dir = DIRS[face as usize];
    let mouth = [at[0] + dir[0] * 0.7, at[1] + dir[1] * 0.7 - 0.2, at[2] + dir[2] * 0.7];
    let smoke = (dir[0] as i32 + 1) + (dir[2] as i32 + 1) * 3;
    if fail || into {
    } else {
        if shot {
            out.broadcast(sessions, &pk::level_event(1002, mouth, 78642), None);
        }
        out.broadcast(sessions, &pk::level_event(2000, mouth, smoke), None);
        // BDS は煙の次の tick に鳴る（ここでは同じ tick）
        // 落としたときの data は空気のブロックの番号・使った/撃ったときは -1（BDS 1.26.70.3: -604749536 と -1）
        out.broadcast(sessions, &if dropped { sound_data("block.click", mouth, shared.air as i32) } else { sound_at("block.click", mouth) }, None);
        if dropper && dropped {
            out.broadcast(sessions, &sound_at("block.click", [p[0] as f32, p[1] as f32, p[2] as f32]), None);
        }
    }
    let mut bw = shared.bw().lock().unwrap();
    acc.close(&mut bw, sessions, out, me);
    drop(bw);
    acc.finish();
}

/// ディスペンサーのふるまい（ブロックエンティティのロックは持たずに呼ぶ）
#[allow(clippy::too_many_arguments)]
fn behaviour(c: &Ctx, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, ents: &mut Entities, rng: &mut Rng, p: P, face: u8, front: P, st: &Stack) -> Done {
    let t = &shared.tables;
    let full = t.name(st.id).to_string();
    let n = full.strip_prefix("minecraft:").unwrap_or(&full);
    let dir = DIRS[face as usize];
    let at = center(p);
    // 撃つ所（前の面のすぐ外）と向き（横向きは少し上へ）
    let from = [at[0] + dir[0] * 0.7, at[1] + dir[1] * 0.7 - if face <= 1 { 0.0 } else { 0.1 }, at[2] + dir[2] * 0.7];
    let aim = |power: f32, spread: f32, rng: &mut Rng| -> [f32; 3] {
        let d = [dir[0], dir[1] + if face <= 1 { 0.0 } else { 0.1 }, dir[2]];
        let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        let g = |rng: &mut Rng| (rng.f32() - 0.5 + rng.f32() - 0.5) * 0.0075 * spread;
        [(d[0] / l + g(rng)) * power, (d[1] / l + g(rng)) * power, (d[2] / l + g(rng)) * power]
    };
    let fr = c.get(front);
    let fname = c.name(fr).to_string();
    // かぼちゃ・ウィザースケルトンの頭: 前に置くとゴーレム・ウィザーの形ができるなら、置いて組み立てる（mobs/build.rs）。
    // できないなら、ほかの物と同じ（着せる・落とす）。BDS 1.26.70.3: 形が無いと、床の上でも置かずに落とした
    if matches!(n, "carved_pumpkin" | "lit_pumpkin" | "wither_skeleton_skull") && c.is_air(fr) && crate::game::mobs::build::from_dispenser(ents, sessions, shared, front, n, out) {
        return Done::Used;
    }
    match n {
        "arrow" => {
            let mut one = st.clone();
            one.count = 1;
            let v = aim(1.1, 6.0, rng);
            let ex = crate::game::mobs::arrows::ArrowEx { pickup: Some(one), ..Default::default() };
            crate::game::mobs::arrows::dispense(ents, sessions, shared, from, v, ex, out);
            Done::Shot
        }
        "fire_charge" => {
            let v = aim(0.8, 0.0, rng);
            let ex = crate::game::mobs::arrows::ArrowEx { fireball: 2, ..Default::default() };
            crate::game::mobs::arrows::dispense(ents, sessions, shared, from, v, ex, out);
            out.broadcast(sessions, &pk::level_event(1009, at, 0), None);
            Done::Used
        }
        "snowball" | "egg" | "brown_egg" | "blue_egg" | "splash_potion" | "lingering_potion" | "experience_bottle" | "wind_charge" => {
            // BDS 1.26.66: 出す所は前の面の外 0.7・0.2 下、速さは物の power（雪玉・卵・ウィンドチャージ 1.5、ポーション・瓶 0.5）で
            // ばらつきなし（ウィンドチャージだけ uncertainty_base 1）。撮った値と合わせた
            let Some(kind) = crate::game::mobs::thrown::Kind::of(&full, st.meta) else { return Done::Drop };
            let power = kind.physics().0;
            let spread = if n == "wind_charge" { 1.0 } else { 0.0 };
            let v = aim(power, spread, rng);
            let mouth = [at[0] + dir[0] * 0.7, at[1] + dir[1] * 0.7 - 0.2, at[2] + dir[2] * 0.7];
            crate::game::mobs::thrown::dispense(ents, sessions, shared, kind, mouth, v, out);
            Done::Shot
        }
        "firework_rocket" | "fireworks" => {
            let v = [dir[0] * 0.5, dir[1] * 0.5, dir[2] * 0.5];
            crate::game::mobs::firework::launch(ents, sessions, shared, None, from, v, st.nbt.clone(), true, None, out, rng);
            Done::Used
        }
        "tnt" => {
            // tntexplodes が false なら出さない（火のついた TNT にしない）
            if !crate::game::mobs::tnt::ignites(shared) {
                return Done::Fail;
            }
            if !c.replaceable(front) {
                return Done::Drop;
            }
            crate::game::mobs::tnt::spawn_at_block(&mut ents.mobs, shared, sessions, out, rng, front, crate::game::mobs::tnt::FUSE);
            Done::Used
        }
        "water_bucket" | "lava_bucket" | "bucket" | "bone_meal" | "flint_and_steel" | "glass_bottle" => {
            let Some(w) = shared.world() else { return Done::Fail };
            let mut q = Queue::default();
            let mut tk = Tk::new(shared, w, sessions, out, ents, rng, &mut q, 0);
            let r = match n {
                "water_bucket" | "lava_bucket" => {
                    let l = if n == "water_bucket" { Liq::Water } else { Liq::Lava };
                    if liquid::place_source(&mut tk, front, l) {
                        make(shared, "bucket", 0).map(Done::Swap).unwrap_or(Done::Used)
                    } else {
                        Done::Drop
                    }
                }
                "bucket" => match liquid::take_source(&mut tk, front) {
                    Some(l) => {
                        make(shared, if l == Liq::Water { "water_bucket" } else { "lava_bucket" }, 0).map(Done::Swap).unwrap_or(Done::Used)
                    }
                    None => Done::Drop,
                },
                "glass_bottle" => {
                    let water = tk.liquid(front).is_some_and(|(r, _)| state::name(&shared.blocks, r).ends_with("water"));
                    match water.then(|| make(shared, "potion", 0)).flatten() {
                        Some(s) => {
                            tk.sound("bottle.fill", front);
                            Done::Swap(s)
                        }
                        None => Done::Drop,
                    }
                }
                "bone_meal" => {
                    if crate::game::ticking::grow::bone_meal(&mut tk, front) {
                        tk.level_event(1505, front, 0);
                        Done::Used
                    } else {
                        Done::Fail
                    }
                }
                _ => {
                    // 火打石
                    if fname == "tnt" && !crate::game::mobs::tnt::ignites(shared) {
                        Done::Fail
                    } else if fname == "tnt" {
                        let air = tk.air();
                        tk.set(front, air);
                        crate::game::mobs::tnt::spawn_at_block(&mut tk.ents.mobs, shared, tk.sessions, tk.out, tk.rng, front, crate::game::mobs::tnt::FUSE);
                        Done::Worn
                    } else {
                        let before = tk.get(front);
                        crate::game::ticking::nature::start_fire(&mut tk, front);
                        if tk.get(front) != before {
                            tk.sound("ignite", front);
                            Done::Worn
                        } else {
                            Done::Fail
                        }
                    }
                }
            };
            tk.flush();
            r
        }
        _ if n.ends_with("shulker_box") => {
            if !c.replaceable(front) {
                return Done::Drop;
            }
            let rid = if st.block_rid != 0 { st.block_rid } else { t.item_block(&full, st.meta) };
            if rid == 0 {
                return Done::Drop;
            }
            let rid = state::set(&shared.blocks, rid, &[("facing_direction", V::I(face as i32))]);
            super::put(c, sessions, out, front, rid);
            let mut be = crate::proto::nbt::Compound::new();
            be.insert("id", crate::proto::nbt::Value::String("ShulkerBox".into()));
            be.insert("facing", crate::proto::nbt::Value::Byte(face as i8));
            if let Some(items) = st.nbt.as_ref().and_then(|x| x.get("Items")) {
                be.insert("Items", items.clone());
            }
            c.w.set_block_entity(front, Some(be), &shared.blocks, shared.fallback_block);
            Done::Used
        }
        "minecart" | "chest_minecart" | "hopper_minecart" | "tnt_minecart" | "command_block_minecart" => {
            let Some(spot) = crate::game::mobs::cart::place_spot(&mut ents.mobs, shared, front) else { return Done::Drop };
            let Some(def) = crate::game::mobs::tables().find(&full) else { return Done::Drop };
            ents.mobs.spawn(shared, def, spot, face_yaw(face), true);
            Done::Used
        }
        _ if n.ends_with("_boat") || n.ends_with("_raft") => {
            let chest = n.ends_with("_chest_boat");
            let wood = n.trim_end_matches("_chest_boat").trim_end_matches("_boat").trim_end_matches("_raft");
            let below = c.name(c.get([front[0], front[1] - 1, front[2]])).to_string();
            let spot = if fname.ends_with("water") {
                [front[0] as f32 + 0.5, front[1] as f32 + 0.9, front[2] as f32 + 0.5]
            } else if c.is_air(fr) && below.ends_with("water") {
                [front[0] as f32 + 0.5, front[1] as f32 - 0.1, front[2] as f32 + 0.5]
            } else {
                return Done::Drop;
            };
            let Some(def) = crate::game::mobs::tables().find(if chest { "minecraft:chest_boat" } else { "minecraft:boat" }) else { return Done::Drop };
            let rid = ents.mobs.spawn(shared, def, spot, face_yaw(face), true);
            if let Some(m) = ents.mobs.list.get_mut(&rid) {
                m.variant = crate::game::mobs::ride::boat_variant(wood);
            }
            Done::Used
        }
        "armor_stand" => {
            if !c.replaceable(front) {
                return Done::Drop;
            }
            let Some(def) = crate::game::mobs::tables().find("minecraft:armor_stand") else { return Done::Drop };
            ents.mobs.spawn(shared, def, [front[0] as f32 + 0.5, front[1] as f32, front[2] as f32 + 0.5], face_yaw(face), true);
            Done::Used
        }
        _ if n.ends_with("_spawn_egg") => {
            let mob = n.trim_end_matches("_spawn_egg");
            let Some(def) = crate::game::mobs::tables().find(mob) else { return Done::Drop };
            crate::game::mobs::summon(ents, shared, def, [front[0] as f32 + 0.5, front[1] as f32, front[2] as f32 + 0.5], face_yaw(face), None);
            Done::Used
        }
        "shears" => {
            // 前の羊などの毛を刈る（刈れる物がいなければ何もしない。バニラも落とさない）
            let ids = mobs_at(ents, front);
            let hit = ids.into_iter().any(|rid| crate::game::mobs::life::shear(ents, sessions, shared, out, rng, rid));
            if hit {
                Done::Worn
            } else {
                Done::Fail
            }
        }
        "saddle" => {
            let ids = mobs_at(ents, front);
            if ids.into_iter().any(|rid| ents.mobs.list.get_mut(&rid).is_some_and(|m| crate::game::mobs::life::saddle(m, out))) {
                Done::Used
            } else {
                Done::Drop
            }
        }
        _ if crate::game::mobs::ride::armor_points_of(&full) > 0.0 => {
            // 馬の鎧: 前の飼い慣らした馬（鎧なし）に着せる
            for rid in mobs_at(ents, front) {
                let Some(m) = ents.mobs.list.get_mut(&rid) else { continue };
                if crate::game::mobs::ride::put_body(m, st, &shared.tables, out) {
                    return Done::Used;
                }
            }
            Done::Drop
        }
        _ => {
            // 着る物: 前の人・防具立て
            if let Some(slot) = crate::game::mobs::armor_stand::slot_of(&full, t.info(st.id)) {
                if equip(sessions, shared, ents, out, front, slot, st) {
                    out.broadcast(sessions, &super::sound("armor.equip_generic", front, -1), None);
                    return Done::Used;
                }
            }
            Done::Drop
        }
    }
}

/// 前のブロックに体が重なっているモブ（近い順。ディスペンサーが動いたときだけ呼ぶ）
fn mobs_at(ents: &Entities, front: P) -> Vec<u64> {
    let dim = crate::game::dim::current();
    let (lo, hi) = ([front[0] as f32, front[1] as f32, front[2] as f32], [front[0] as f32 + 1.0, front[1] as f32 + 1.0, front[2] as f32 + 1.0]);
    let mut v: Vec<(f32, u64)> = ents
        .mobs
        .list
        .values()
        .filter(|m| m.dim == dim && m.dead.is_none())
        .filter(|m| {
            let d = m.def();
            let (w, h) = (d.width * m.scale() * 0.5, d.height * m.scale());
            m.pos[0] + w > lo[0] && m.pos[0] - w < hi[0] && m.pos[2] + w > lo[2] && m.pos[2] - w < hi[2] && m.pos[1] + h > lo[1] && m.pos[1] < hi[1]
        })
        .map(|m| {
            let dx = m.pos[0] - (front[0] as f32 + 0.5);
            let dz = m.pos[2] - (front[2] as f32 + 0.5);
            (dx * dx + dz * dz, m.rid)
        })
        .collect();
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    v.into_iter().map(|x| x.1).collect()
}

/// 向いている面 → 置く物の向き（yaw）
fn face_yaw(face: u8) -> f32 {
    match face {
        2 => 180.0,
        3 => 0.0,
        4 => 90.0,
        5 => 270.0,
        _ => 0.0,
    }
}

/// 前のブロックにいる人・防具立てに着せる（空いている場所だけ）
fn equip(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, ents: &mut Entities, out: &mut Outbox, front: P, slot: usize, st: &Stack) -> bool {
    let inside = |pos: [f32; 3]| {
        (pos[0] - (front[0] as f32 + 0.5)).abs() < 0.8 && (pos[2] - (front[2] as f32 + 0.5)).abs() < 0.8 && pos[1] > front[1] as f32 - 1.8 && pos[1] < front[1] as f32 + 1.0
    };
    let mut one = st.clone();
    one.count = 1;
    one.stack_id = 0;
    let dim = crate::game::dim::current();
    let who = sessions
        .iter()
        .find(|(_, s)| s.state == State::InGame && !s.dead && s.dim == dim && s.game_mode != 6 && inside([s.position[0], s.position[1] - 1.62, s.position[2]]) && s.inv.armor.get(slot).is_some_and(|x| x.is_none()))
        .map(|(&id, _)| id);
    if let Some(id) = who {
        let s = sessions.get_mut(&id).unwrap();
        s.inv.set(crate::game::inventory::Inv::Armor, slot, Some(one));
        s.send_inventory(shared);
        s.events.push(Event::Equipment);
        return true;
    }
    let stand = ents.mobs.list.values_mut().find(|m| m.dim == dim && m.dead.is_none() && m.stand.as_ref().is_some_and(|x| x.armor[slot].is_none()) && inside(m.pos));
    if let Some(m) = stand {
        if let Some(x) = m.stand.as_mut() {
            x.armor[slot] = Some(one);
        }
        m.persistent = true;
        crate::game::mobs::armor_stand::show(m, &shared.tables, out);
        return true;
    }
    false
}
