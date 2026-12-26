//! 落ちている物（アイテムのエンティティ）。落ちる・止まる・拾われる・消える。
//! 数値は dragonfly の entity/item.go（重力 0.04・空気抵抗 0.02・拾えるまで 0.5 秒/捨てた物は 2 秒・5 分で消える）。
//!
//! 残し方（12/18 #1577）: Minecraft Wiki「Item (entity)」の Despawning: "Items despawn after 6000 game ticks (5 minutes) of being
//! in a loaded, entity-ticking chunk." "The 5-minute timer is paused when the chunk is unloaded or no longer processing entities."
//! なので、年齢と動きはエンティティを動かすチャンク（mobs の near_set・/tickingarea。Mobs::ticks_chunk）の中だけで進め、
//! チャンクを手放すときはモブと同じチャンクの記録（0x32）へ minecraft:item として書き、読み込んだとき戻す（mobs/mod.rs store_chunk・load_chunk）。
//! 前はメモリの一覧だけで持ち、人のいない所でも 5 分で消え、止めて起こすと（handoff-entities.nbt が無いと）消えていた。

use super::items::{Stack, Tables};
use super::players::Outbox;
use super::session::{Session, Shared, State};
use crate::nethernet::server::ConnId;
use crate::proto::io::Writer;
use crate::proto::packets::{self as pk, packet};
use std::collections::HashMap;

pub struct ItemEntity {
    pub rid: u64,
    pub pos: [f32; 3],
    pub vel: [f32; 3],
    pub stack: Stack,
    pub pickup_delay: u32,
    pub age: u32,
    pub on_ground: bool,
    sent_pos: [f32; 3],
    /// 次元（src/game/dim.rs）
    pub dim: i32,
    /// 体力（爆発で減り、0 で消える。BDS と同じ 5）
    pub health: f32,
    /// この物を出してある人（AddItemActor を送った相手）。動き・拾う・消すはこの人たちにだけ送る。
    /// 12/21 クライアントのラグ: 前は同じ次元の全員へ出して動きも送っていて、Earth で 1 人あたり毎秒 MoveActorAbsolute 約 250 が届いていた。
    /// そのチャンクを持っている人（wants_chunk_in）にだけ出す（持っていないチャンクの物は画面に出ないので見た目は変わらない）。
    /// 10 tick ごとに見直す（show_items）
    pub viewers: std::collections::HashSet<ConnId>,
}

#[derive(Default)]
pub struct Entities {
    pub items: HashMap<u64, ItemEntity>,
    /// 経験値のオーブ（xp.rs）
    pub orbs: super::xp::Orbs,
    /// モブ（mobs/）
    pub mobs: super::mobs::Mobs,
    /// 落ちている物を出す・消す見直しの数え（show_items）
    vis_tick: u64,
}

/// 落とし物のいるチャンク
pub fn item_chunk(e: &ItemEntity) -> (i32, i32) {
    ((e.pos[0].floor() as i32) >> 4, (e.pos[2].floor() as i32) >> 4)
}

/// チャンクの記録に書く形（BDS の minecraft:item と同じ。Minecraft Wiki「Bedrock Edition level format/Entity format」の Item entity:
/// Age(Short)・Health(Short)・Item・OwnerID(Long) と共通の identifier・Pos・Motion・Rotation・UniqueID。bds_export.rs の ground_entity と同じ欄）。
/// PickupDelay は KDS が読み戻すために足す（BDS は知らない欄を読み飛ばす）。
pub fn item_nbt(e: &ItemEntity, shared: &Shared) -> crate::proto::nbt::Compound {
    use crate::proto::nbt::{Compound, Value};
    let f3 = |v: [f32; 3]| Value::List(5, v.iter().map(|x| Value::Float(*x)).collect());
    let mut it = super::inventory::stack_to_nbt(&e.stack, 0, &shared.tables, &shared.blocks);
    it.0.retain(|(n, _)| n != "Slot");
    let mut c = Compound::new();
    c.insert("Age", Value::Short(e.age.min(i16::MAX as u32) as i16));
    c.insert("Health", Value::Short(e.health.round().clamp(0.0, 5.0) as i16));
    c.insert("Item", Value::Compound(it));
    c.insert("Motion", f3(e.vel));
    c.insert("OwnerID", Value::Long(-1));
    c.insert("OwnerNew", Value::Long(-1));
    c.insert("PickupDelay", Value::Short(e.pickup_delay.min(i16::MAX as u32) as i16));
    c.insert("Pos", f3(e.pos));
    c.insert("Rotation", Value::List(5, vec![Value::Float(0.0), Value::Float(0.0)]));
    c.insert("Tags", Value::List(8, vec![]));
    c.insert("UniqueID", Value::Long(e.rid as i64));
    c.insert("definitions", Value::List(8, vec![]));
    c.insert("identifier", Value::String(super::mobs::ITEM_ID.into()));
    c
}

pub(super) fn nbt_f3(c: &crate::proto::nbt::Compound, k: &str) -> Option<[f32; 3]> {
    use crate::proto::nbt::Value;
    match c.get(k) {
        Some(Value::List(_, l)) if l.len() == 3 => {
            let g = |i: usize| match l[i] {
                Value::Float(x) => x,
                Value::Double(x) => x as f32,
                _ => 0.0,
            };
            Some([g(0), g(1), g(2)])
        }
        _ => None,
    }
}

impl ItemEntity {
    /// サーバーが位置を変えた（ピストンで押された）: 全員へ送る
    pub fn resend(&mut self, _sessions: &HashMap<ConnId, Session>, out: &mut Outbox) {
        self.sent_pos = self.pos;
        to_viewers(out, &self.viewers, &move_actor_absolute(self.rid, self.pos, self.on_ground));
    }

    /// 近くの同じ物とまとまる tick か（出てから 25 tick ごと。Entities::merge_items）
    fn merges_now(&self) -> bool {
        self.age > 0 && self.age % 25 == 0
    }

    /// 出してある人へ（動き・拾う・数・消す）
    pub fn send_viewers(&self, out: &mut Outbox, p: &[u8]) {
        to_viewers(out, &self.viewers, p);
    }
}

fn to_viewers(out: &mut Outbox, viewers: &std::collections::HashSet<ConnId>, p: &[u8]) {
    for &v in viewers {
        out.push(v, p);
    }
}

/// その人に落ちている物を出すか: 物のチャンクを持っている（送ってある）人
fn item_visible(s: &Session, e: &ItemEntity) -> bool {
    let (cx, cz) = item_chunk(e);
    s.state == super::session::State::InGame && s.wants_chunk_in(e.dim, cx, cz)
}

impl ItemEntity {
}

fn write_item_metadata(w: &mut Writer) {
    // flags（重力 49）・幅と高さ 0.25
    let ty = |w: &mut Writer, key: u32, t: u32| {
        w.varu32(key).varu32(t).u8(t as u8);
    };
    w.varu32(3);
    ty(w, 0, 7);
    w.vari64(1 << 49);
    ty(w, 53, 3);
    w.f32(0.25);
    ty(w, 54, 3);
    w.f32(0.25);
}

pub fn add_item_actor(e: &ItemEntity, t: &Tables) -> Vec<u8> {
    packet(15, |w| {
        w.vari64(e.rid as i64).varu64(e.rid);
        super::inventory::write_instance(w, &Some(e.stack.clone()), t);
        w.vec3(e.pos).vec3(e.vel);
        write_item_metadata(w);
        w.bool(false);
    })
}

/// 落ちている物の箱の半分の高さ（0.25 角）。位置は箱の真ん中（BDS 1.26.66 は床の上 0.125 に置く）
pub const ITEM_HALF: f32 = 0.125;

/// 拾える所か（足の位置から）。プレイヤーの箱（幅 0.6・高さ 1.8）を横 1・縦 0.5 広げた箱に物の箱が触れる。
/// BDS 1.26.66 で測った: 横は 1.422 で拾い 1.45 で拾わない、上は 2.412 で拾った、下 -0.875 は拾わない。
pub fn in_reach(item: [f32; 3], feet: [f32; 3]) -> bool {
    const H: f32 = 0.3 + 1.0 + ITEM_HALF;
    let dy = item[1] - feet[1];
    (item[0] - feet[0]).abs() <= H && (item[2] - feet[2]).abs() <= H && (-0.5 - ITEM_HALF..=1.8 + 0.5 + ITEM_HALF).contains(&dy)
}

pub fn take_item_actor(item: u64, taker: u64) -> Vec<u8> {
    packet(17, |w| {
        w.varu64(item).varu64(taker);
    })
}

fn move_actor_absolute(rid: u64, pos: [f32; 3], on_ground: bool) -> Vec<u8> {
    packet(18, |w| {
        w.varu64(rid).u8(if on_ground { 1 } else { 0 }).vec3(pos).u8(0).u8(0).u8(0);
    })
}

/// 今の次元（src/game/dim.rs）にいる人へ

impl Entities {
    /// 物を出す（pickup_delay は tick）。pos は物の真ん中（底から ITEM_HALF 上。BDS と同じ）。
    pub fn spawn_item(&mut self, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, stack: Stack, pos: [f32; 3], vel: [f32; 3], pickup_delay: u32) {
        // スクリプトの entitySpawn（新しく出た物だけ。記録・引き継ぎから戻す物は出さない）。釣った魚もここを通る（#1602）
        if let Some(rid) = self.spawn_item_as(shared, sessions, out, stack, pos, vel, pickup_delay, None) {
            crate::script::events::other_spawned(rid, "minecraft:item", pos, super::dim::current());
        }
    }

    /// 番号を決めて出す（記録・引き継ぎから戻すとき。いま使われていない、JS の数で表せる番号だけ使う）。出した番号を返す
    #[allow(clippy::too_many_arguments)]
    fn spawn_item_as(&mut self, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, stack: Stack, pos: [f32; 3], vel: [f32; 3], pickup_delay: u32, reuse: Option<u64>) -> Option<u64> {
        if stack.is_empty() {
            return None;
        }
        let rid = match reuse {
            Some(u) if u > 0 && u < (1 << 53) && !self.items.contains_key(&u) && !self.mobs.list.contains_key(&u) => {
                shared.bump_entity_id(u);
                u
            }
            _ => shared.next_entity_id(),
        };
        let mut s = stack;
        s.stack_id = 0;
        let mut e = ItemEntity { rid, pos, vel, stack: s, pickup_delay, age: 0, on_ground: false, sent_pos: pos, dim: super::dim::current(), health: 5.0, viewers: Default::default() };
        let add = add_item_actor(&e, &shared.tables);
        for (&id, o) in sessions.iter() {
            if item_visible(o, &e) {
                out.push(id, &add);
                e.viewers.insert(id);
            }
        }
        self.items.insert(rid, e);
        Some(rid)
    }

    /// チャンクの記録の minecraft:item を 1 つ出す（今の次元。mobs::tick から）。同じ番号の物がこの次元にもう出ていれば出さない
    /// （入れ替えで引き継いだ物が、あとで読んだチャンクの記録にもある）。
    pub fn restore_item(&mut self, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, c: &crate::proto::nbt::Compound) -> bool {
        let d = super::dim::current();
        let uid = c.int("UniqueID").filter(|&u| u > 0).map(|u| u as u64);
        let Some(it) = c.compound("Item") else { return false };
        let Some((_, st)) = super::inventory::stack_from_nbt(it, &shared.tables) else { return false };
        // 同じ番号の同じ種類の物がこの次元にもう出ていれば、それが本人（引き継いだ物・記録へ書いたあとも手元にいた物）
        if uid.is_some_and(|u| self.items.get(&u).is_some_and(|e| e.dim == d && e.stack.same_kind(&st))) {
            return false;
        }
        let Some(pos) = nbt_f3(c, "Pos") else { return false };
        let vel = nbt_f3(c, "Motion").unwrap_or([0.0; 3]);
        let delay = c.int("PickupDelay").unwrap_or(0).max(0) as u32;
        let Some(rid) = self.spawn_item_as(shared, sessions, out, st, pos, vel, delay, uid) else { return false };
        if let Some(e) = self.items.get_mut(&rid) {
            e.age = c.int("Age").unwrap_or(0).max(0) as u32;
            if let Some(h) = c.int("Health").filter(|&h| h > 0) {
                e.health = h as f32;
            }
        }
        true
    }

    /// 記録へ書いた落とし物を手放す（見ている人から消す）
    pub fn forget_items(&mut self, _sessions: &HashMap<ConnId, Session>, out: &mut Outbox, rids: &[u64]) {
        for rid in rids {
            if let Some(e) = self.items.remove(rid) {
                e.send_viewers(out, &pk::remove_actor(*rid as i64));
            }
        }
    }

    /// 入ってきた人に、その人の次元（今の次元）にある物を見せる。落ちている物は、チャンクが届いてから show_items が出す
    pub fn show_all(&self, _shared: &Shared, id: ConnId, out: &mut Outbox) {
        let d = super::dim::current();
        self.orbs.show_all(id, d, out);
    }

    /// 落ちている物を出す・消す（10 tick ごとに 1 回ずつ、物ごとにずらす。新しく出た物は spawn で出してある）
    fn show_items(&mut self, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox) {
        self.vis_tick = self.vis_tick.wrapping_add(1);
        let t = self.vis_tick;
        for e in self.items.values_mut() {
            if (t + e.rid) % 10 != 0 {
                continue;
            }
            e.viewers.retain(|v| sessions.get(v).is_some_and(|s| s.state == super::session::State::InGame));
            for (&id, o) in sessions.iter() {
                let see = item_visible(o, e);
                if see && !e.viewers.contains(&id) {
                    out.push(id, add_item_actor(e, &shared.tables));
                    e.viewers.insert(id);
                } else if !see && e.viewers.remove(&id) {
                    out.push(id, pk::remove_actor(e.rid as i64));
                }
            }
        }
    }

    /// 次元を変えた人へ: 前の次元の物を消し、新しい次元の物を見せる（モブは mobs の見える範囲の処理が入れ替える）。
    pub fn dim_changed(&mut self, _shared: &Shared, id: ConnId, old: i32, new: i32, out: &mut Outbox) {
        // 前の次元で出してあった物を消す（新しい次元の物はチャンクが届いてから show_items が出す）
        for e in self.items.values_mut() {
            if e.viewers.remove(&id) {
                out.push(id, pk::remove_actor(e.rid as i64));
            }
        }
        self.orbs.hide_all(id, old, out);
        self.orbs.show_all(id, new, out);
    }

    /// 1 tick 進める。
    pub fn tick(&mut self, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox) {
        let mut gone = vec![];
        // エンティティを動かさないチャンク（人から tick-distance の外。見える距離の中なので手放してはいない）の物は、年齢も動きも止める
        // （Minecraft Wiki Item (entity): "The 5-minute timer is paused when the chunk is unloaded or no longer processing entities."）
        let frozen: std::collections::HashSet<u64> = self.items.values().filter(|e| !self.mobs.ticks_chunk(shared, e.dim, item_chunk(e))).map(|e| e.rid).collect();
        for e in self.items.values_mut() {
            if frozen.contains(&e.rid) {
                continue;
            }
            // 物の次元で動かす（src/game/dim.rs）
            let _dim = super::dim::enter(e.dim);
            let world = shared.world();
            e.age += 1;
            if e.pickup_delay > 0 {
                e.pickup_delay -= 1;
            }
            if e.age > 6000 {
                gone.push(e.rid);
                continue;
            }
            // 水（流れに押される・浮く。src/game/fluid_push.rs）
            // 埋まった物を横へ押し出している tick（下の着地で、もう重なっているブロックの上へは乗せない）
            let mut side_push = false;
            // 上へ押し出され始めた 2 tick（まだ動かない）
            let mut hold = false;
            let wet = world.and_then(|w| {
                // 2 層目の水（ボタンなどに水を含ませた水源）も水として見る（fluid_push::merge）
                let mut get = |q: [i32; 3]| super::fluid_push::merge(shared, w.layers_at(q, &shared.blocks, shared.air, shared.fallback_block).unwrap_or((shared.air, shared.air)));
                super::fluid_push::touching(shared, &mut get, e.pos, ITEM_HALF, e.pos[1] - ITEM_HALF, 2.0 * ITEM_HALF)
                    .then(|| super::fluid_push::push_item(shared, &mut get, e.pos, ITEM_HALF, e.pos[1] - ITEM_HALF, 2.0 * ITEM_HALF))
            });
            // ブロックに埋まった物・階段と醸造台のマスに入った物を外へ出す（dig_out）。
            // 前は埋まったまま止まり、満タンの巣をディスペンサーで刈ったハニカムが巣の中に残っていた（12/14 運営報告）
            if let Some(w) = world {
                // ピストンの頭（piston_arm_collision）は押し出しの相手にしない（下の is_arm を参照）
                let mut get = |q: [i32; 3]| {
                    let r = w.block_at(q, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
                    if is_arm(shared, r) || super::mobs::physics::is_moving(shared, r) { shared.air } else { r }
                };
                match dig_out(shared, &mut get, e.pos) {
                    None => {}
                    Some(Dig::To(q)) => {
                        e.pos = q;
                        (e.vel[0], e.vel[2]) = (0.0, 0.0);
                        e.on_ground = false;
                    }
                    Some(Dig::Part(q)) => {
                        side_push = true;
                        e.pos = q;
                        (e.vel[0], e.vel[2]) = (0.0, 0.0);
                        e.on_ground = false;
                    }
                    Some(Dig::Up(v)) => {
                        // 止まっていた物（足が着いている → 速さ 0）は、2 tick のあいだ動かない
                        hold = e.on_ground || e.vel == [0.0; 3];
                        e.vel = [0.0, if e.on_ground { 0.0 } else { v }, 0.0];
                        e.on_ground = false;
                    }
                    Some(Dig::Drift(axis, v)) => {
                        side_push = true;
                        e.vel = [0.0; 3];
                        e.vel[axis] = v;
                        e.on_ground = false;
                    }
                    Some(Dig::Stay) => side_push = true,
                }
            }
            // 止まっている物も、足元の箱が無くなったら落ちる（乗っていたブロックを壊した・ピストンで動いた・水が引いた）。
            // 前は止まった物は物理を眠らせたままで、足元が消えても空中に止まっていた（12/14 20:10 運営報告）。
            // 読めないチャンク（None）は支えありとみなす（境目で落とさない）
            if e.on_ground {
                if let Some(w) = world {
                    if !supported(shared, w, e.pos) {
                        e.on_ground = false;
                    }
                }
            }
            // 溶岩（燃えないネザライトの物は浮く。fluid_push::item_in_lava）
            let lava = world.filter(|_| wet.is_none()).map_or(0.0, |w| {
                let mut get = |q: [i32; 3]| w.block_at(q, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
                super::fluid_push::lava_depth(shared, &mut get, e.pos, ITEM_HALF, e.pos[1] - ITEM_HALF, 2.0 * ITEM_HALF)
            });
            if !hold && (!e.on_ground || e.vel.iter().any(|v| v.abs() > 1e-3) || wet.is_some_and(|(d, f)| d > 0.0 && f != [0.0; 3] || d > super::fluid_push::FLOAT_DEPTH) || lava > super::fluid_push::LAVA_FLOAT) {
                match wet {
                    Some((depth, f)) if depth > 0.0 => {
                        // マスが変わっても横の速さはそのまま（水路で速くなり、水から出ても勢いのまま飛ぶ）。
                        // BDS 1.26.70.3 で測った（ticket-ops/incident-1588/water/t2）: 長さ 5 の水路で 1 tick の動きが 0.045 → 0.229 と
                        // マスをまたいでも増え続け、段の端から 0.28 の勢いで出て 7 ブロック先に落ちた。12/16 に試しで入れた
                        // 「新しい水のマスに入ったら横の速さを捨てる」（f20b9dcc）は、マスごとに 0 に戻るので水路で 0.14 までしか速くならず、
                        // 段の端の落ちる水のマスでも 0 になって真下へ落ちていた（#1588「水流のアイテムが空中に出ると慣性なしで真下に落ちる」）
                        super::fluid_push::item_in_water(&mut e.vel, depth, f);
                        // 泡の柱（ソウルサンドで上・マグマで下）に押される（mobs/physics.rs の bubble_push と同じ式。泡の柱は
                        // 表では丸ごとの箱で、前は物が柱の上に乗って止まっていた。12/18 #1566 で箱を外したので、押しも入れる）
                        if let Some(w) = world {
                            let mut get = |q: [i32; 3]| w.block_at(q, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
                            super::mobs::physics::bubble_push_with(&mut get, shared, [e.pos[0], e.pos[1] - ITEM_HALF, e.pos[2]], 2.0 * ITEM_HALF, 2.0 * ITEM_HALF, &mut e.vel);
                        }
                    }
                    _ if lava > 0.0 => super::fluid_push::item_in_lava(&mut e.vel, lava),
                    _ => e.vel[1] -= 0.04,
                }
                // クモの巣・粉雪の中では遅い（fluid_push::slowed）
                let slow = world.and_then(|w| {
                    let mut get = |q: [i32; 3]| w.block_at(q, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
                    super::fluid_push::slowed(shared, &mut get, e.pos.map(|v| v - ITEM_HALF), e.pos.map(|v| v + ITEM_HALF))
                });
                if let Some(k) = slow {
                    e.vel = [e.vel[0] * k[0], e.vel[1] * k[1], e.vel[2] * k[0]];
                }
                let mut np = [e.pos[0] + e.vel[0], e.pos[1] + e.vel[1], e.pos[2] + e.vel[2]];
                // ボーダーの柱は、体の箱が触れる所で止まる（BDS 1.26.70.3 12/25 bp/KaroBord1。mobs/physics.rs の border_walls）
                let free = super::mobs::physics::border_stop(shared, [e.pos[0], e.pos[2]], ITEM_HALF, [e.vel[0], e.vel[2]]);
                for (i, d) in [(0, free[0]), (2, free[1])] {
                    if d != e.vel[i] {
                        np[i] = e.pos[i] + d;
                        e.vel[i] = 0.0;
                    }
                }
                // 上の当たり判定（頭の上のブロックの箱の下面で止める）。12/19 #1588: 前は上へは見ておらず、上向きの速さ（壊した
                // ブロックの落とし物・下向きのドロッパー・ディスペンサーは上へ 0.2）で天井や出したドロッパーの中へ入り、埋まった物の
                // 押し出し（周りが丸ごとのブロックなら上）で石の柱を地上まで上っていた（Earth: 天井のシュルカーボックスを壊すと
                // 上の地面に出た・下向きのドロッパーの物が上に出た）。BDS 1.26.70.3 は天井で止まって下へ落ちる（tools: ticket-ops/incident-1588/swimdrop）
                if e.vel[1] > 0.0 {
                    if let Some(w) = world {
                        let mut get = |q: [i32; 3]| w.block_at(q, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
                        let stuck = super::fluid_push::box_hits(shared, &mut get, e.pos, ITEM_HALF, e.pos[1] - ITEM_HALF, 2.0 * ITEM_HALF);
                        if !stuck {
                            let e2 = 0.001;
                            let (lo, hi) = ([e.pos[0] - ITEM_HALF + e2, e.pos[2] - ITEM_HALF + e2], [e.pos[0] + ITEM_HALF - e2, e.pos[2] + ITEM_HALF - e2]);
                            let (top, old_top) = (np[1] + ITEM_HALF, e.pos[1] + ITEM_HALF);
                            let mut ceil: Option<f32> = None;
                            for by in (old_top.floor() as i32)..=(top.floor() as i32) {
                                for bx in lo[0].floor() as i32..=hi[0].floor() as i32 {
                                    for bz in lo[1].floor() as i32..=hi[1].floor() as i32 {
                                        let h = get([bx, by, bz]);
                                        for b in super::mobs::physics::shape_with(shared, &mut get, [bx, by, bz], h) {
                                            let (x0, x1, z0, z1) = (bx as f32 + b[0], bx as f32 + b[3], bz as f32 + b[2], bz as f32 + b[5]);
                                            if !(lo[0] < x1 && hi[0] > x0 && lo[1] < z1 && hi[1] > z0) {
                                                continue;
                                            }
                                            let under = by as f32 + b[1];
                                            if top > under && old_top <= under + e2 && ceil.is_none_or(|c| under < c) {
                                                ceil = Some(under);
                                            }
                                        }
                                    }
                                }
                            }
                            if let Some(c) = ceil {
                                np[1] = c - ITEM_HALF;
                                e.vel[1] = 0.0;
                            }
                        }
                    }
                }
                // 下の当たり判定（足元のブロックの箱の上面）。位置は物の真ん中（底 + ITEM_HALF。BDS と同じ）
                e.on_ground = false;
                if let Some(w) = world {
                    // 物の足元の四角（±ITEM_HALF）に掛かる箱だけを見る。前は真ん中の列のブロックの一番高い箱を見ていて、
                    // フェンスの柱の横（柱に当たっていない所）で 1.5 の高さの空中に止まり、柱に半分掛かった物は柱を抜けていた（12/14）
                    let e2 = 0.001;
                    let (lo, hi) = ([e.pos[0] - ITEM_HALF + e2, e.pos[2] - ITEM_HALF + e2], [e.pos[0] + ITEM_HALF - e2, e.pos[2] + ITEM_HALF - e2]);
                    let (bot, old_bot) = (np[1] - ITEM_HALF, e.pos[1] - ITEM_HALF);
                    let mut land: Option<f32> = None;
                    // 前の底のマスから今の底の 1 つ下まで見る。速く落ちると 1 tick で薄い箱（雪 1 層・カーペット・感圧板・コンポスターの底）の
                    // マスを飛び越え、その下のブロックで止まっていた（12/17 KDS で測った。BDS はカーペット 0.0625・雪 0.125 で止まる）
                    for by in ((bot.floor() as i32 - 1)..=(old_bot.floor() as i32).max(bot.floor() as i32)).rev() {
                        for bx in lo[0].floor() as i32..=hi[0].floor() as i32 {
                            for bz in lo[1].floor() as i32..=hi[1].floor() as i32 {
                                let mut get = |q: [i32; 3]| w.block_at(q, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
                                let h = get([bx, by, bz]);
                                let arm = is_arm(shared, h);
                                for b in super::mobs::physics::shape_with(shared, &mut get, [bx, by, bz], h) {
                                    let (x0, x1, z0, z1) = (bx as f32 + b[0], bx as f32 + b[3], bz as f32 + b[2], bz as f32 + b[5]);
                                    if !(lo[0] < x1 && hi[0] > x0 && lo[1] < z1 && hi[1] > z0) {
                                        continue;
                                    }
                                    // 前の tick にもう頭の箱の中にいた物・横へ押し出している物がもう重なっている箱は、その上へ乗せない（抜けて落ちる）。
                                    // 前は 0.6 の余裕で、ガラスに押し込まれた物がガラスの上（3 段目）へ乗せられていた（#1594）
                                    if (arm || side_push) && already_inside(e.pos, [bx as f32 + b[0], by as f32 + b[1], bz as f32 + b[2]], [x1, by as f32 + b[4], z1]) {
                                        continue;
                                    }
                                    let top = by as f32 + b[4];
                                    // 前から見ていた 2 マスは今までどおり 0.6 の余裕。飛び越えたマスは、前の tick に上面より上にいたときだけ
                                    // 頭の箱と、横へ押し出している物は 0.6 の余裕を使わない（横から頭の板へ入った物を頭の上へ持ち上げていた。#1594）
                                    let tol = if !(arm || side_push) && by >= bot.floor() as i32 - 1 && by <= bot.floor() as i32 { 0.6 } else { 0.001 };
                                    if e.vel[1] <= 0.0 && bot < top && old_bot >= top - tol && land.is_none_or(|l| top > l) {
                                        land = Some(top);
                                    }
                                }
                            }
                        }
                    }
                    if let Some(top) = land {
                        np[1] = top + ITEM_HALF;
                        // スライム・ベッドの上では跳ねる（BDS 1.26.70.3 で毎 tick の位置を測った 12/22）
                        let back = if e.vel[1] < -0.15 {
                            let under = [e.pos[0].floor() as i32, (top - 0.05).floor() as i32, e.pos[2].floor() as i32];
                            super::mobs::land_block(shared, w.block_at(under, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air)).1
                        } else {
                            0.0
                        };
                        e.vel[1] = -e.vel[1] * back;
                        e.on_ground = back == 0.0;
                    }
                }
                // 横の当たり判定。本家は 縦 → x → z の順に動かし、壁にぴったり付くまで進む（BDS 1.26.70.3 12/26 pack-tests の KaroIt3:
                // 満杯のホッパーの上を流れる物は、縁に乗ったまま くぼみを越える。くぼみの壁では 4.750 で止まる）。
                // 前は横を先に動かし、当たる tick の動きを丸ごと捨てていた（くぼみに落ち、壁の 0.02〜0.22 手前で止まった）
                if let Some(w) = world {
                    let mut get = |q: [i32; 3]| w.block_at(q, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
                    let bottom = np[1] - ITEM_HALF;
                    // もう埋まっている物（ピストンなど）は止めない
                    if !super::fluid_push::box_hits(shared, &mut get, [e.pos[0], np[1], e.pos[2]], ITEM_HALF, bottom, 2.0 * ITEM_HALF) {
                        let mut at = [e.pos[0], np[1], e.pos[2]];
                        for i in [0, 2] {
                            let d = np[i] - e.pos[i];
                            if let Some(c) = super::fluid_push::clip_side(shared, &mut get, at, ITEM_HALF, bottom, 2.0 * ITEM_HALF, i, d) {
                                np[i] = c;
                                e.vel[i] = 0.0;
                            }
                            at[i] = np[i];
                        }
                    }
                }
                // 奈落（下限の 16 マス下より下）では消える
                if crate::world::terrain_gen::in_void(np[1]) {
                    gone.push(e.rid);
                    continue;
                }
                e.pos = np;
                // 地面の摩擦（氷の上は滑る。BDS の氷の水路で確かめた）
                let f = if e.on_ground {
                    let under = world
                        .and_then(|w| w.block_at([e.pos[0].floor() as i32, (e.pos[1] - ITEM_HALF - 0.01).floor() as i32, e.pos[2].floor() as i32], &shared.blocks, shared.air, shared.fallback_block))
                        .map(|r| super::fluid_push::slipperiness(super::blocks::state::short(&shared.blocks, r)))
                        .unwrap_or(0.6);
                    under * 0.98
                } else {
                    0.98
                };
                e.vel[0] *= f;
                e.vel[2] *= f;
                e.vel[1] *= 0.98;
                if slow.is_some() || e.on_ground && e.vel[0].abs() < 0.003 && e.vel[2].abs() < 0.003 {
                    e.vel = [0.0; 3];
                }
                let moved: f32 = (0..3).map(|i| (e.pos[i] - e.sent_pos[i]).powi(2)).sum();
                if moved > 0.0025 || (e.on_ground && moved > 0.0) {
                    e.sent_pos = e.pos;
                    to_viewers(out, &e.viewers, &move_actor_absolute(e.rid, e.pos, e.on_ground));
                }
            }
        }
        // 火・魂の火・溶岩・サボテンで燃える/壊れる（12/12 資源4: 画面では消えるのにサーバーに残っていた）。
        // 火と溶岩は 3 tick・魂の火は 2 tick（fluid_push::burns）・サボテンは 5 tick（1 tick に 1 減る）。ネザライトの物は火と溶岩で燃えない。マグマブロックでは消えない
        if let Some(w) = shared.world() {
            for e in self.items.values_mut() {
                if gone.contains(&e.rid) || frozen.contains(&e.rid) {
                    continue;
                }
                let _dim = super::dim::enter(e.dim);
                let bot = e.pos[1] - ITEM_HALF;
                let name = shared.tables.name(e.stack.id);
                let mut dmg = 0.0f32;
                if !name.contains("netherite") && name != "minecraft:ancient_debris" {
                    let mut get = |q: [i32; 3]| w.block_at(q, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
                    dmg = super::fluid_push::burns(shared, &mut get, e.pos.map(|v| v - ITEM_HALF), e.pos.map(|v| v + ITEM_HALF));
                }
                // サボテンの上に乗った物も傷む（BDS 1.26.70.3 12/24 bp/KaroSt2: 着いてから 5 tick で消える。前は残った）
                let under = w.block_at([e.pos[0].floor() as i32, (bot - 0.02).floor() as i32, e.pos[2].floor() as i32], &shared.blocks, shared.air, shared.fallback_block);
                if e.on_ground && under.is_some_and(|r| super::blocks::state::short(&shared.blocks, r) == "cactus") {
                    dmg = dmg.max(1.0);
                }
                // サボテンは横に触れても（当たり判定がブロックより 1/16 小さい）
                if dmg <= 0.0 {
                    'c: for dx in [-0.13f32, 0.0, 0.13] {
                        for dz in [-0.13f32, 0.0, 0.13] {
                            let q = [(e.pos[0] + dx).floor() as i32, (bot + 0.01).floor() as i32, (e.pos[2] + dz).floor() as i32];
                            let r = w.block_at(q, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
                            if shared.blocks.by_hash(r).is_some_and(|b| b.name == "minecraft:cactus") {
                                dmg = 1.0;
                                break 'c;
                            }
                        }
                    }
                }
                if dmg <= 0.0 {
                    continue;
                }
                e.health -= dmg;
                if e.health <= 0.0 {
                    gone.push(e.rid);
                }
            }
        }
        // 近くの同じ物を 1 つにまとめる（バニラと同じ。無いと爆発のあと落ちた物が何千個にもなり、
        // 動きの知らせでクライアントが重くなっていた。12/7 実機）
        // 相手を探すのは、その物が出てから 25 tick ごと（BDS 1.26.70.3 12/25・bp/KaroShpA: 同じ所に出したレンガ 4 個は、12 通りの
        // どの tick に出しても 25 tick 後に 1 つになった。前は全体の 10 tick ごとで、割れた壺のレンガが出てすぐ 4 つ組になった）
        if self.items.len() > 1 && self.items.values().any(|e| e.merges_now()) {
            self.merge_items(shared, sessions, out, &mut gone, &frozen);
        }
        // スクリプトの beforeEvents.entityItemPickup（購読しているときだけ。止められた組は今回は拾わない）
        let mut blocked: Vec<(ConnId, u64)> = vec![];
        if crate::script::events::wants(crate::script::events::k::PICKUP_B) {
            let mut cand: Vec<(ConnId, u64, serde_json::Value)> = vec![];
            for (&cid, s) in sessions.iter() {
                if s.state != State::InGame || s.game_mode == 6 || s.health <= 0.0 {
                    continue;
                }
                let feet = [s.position[0], s.position[1] - 1.62, s.position[2]];
                for e in self.items.values() {
                    if e.pickup_delay > 0 || gone.contains(&e.rid) || e.dim != s.dim {
                        continue;
                    }
                    if !in_reach(e.pos, feet) {
                        continue;
                    }
                    cand.push((cid, e.rid, crate::script::events::pdesc(s)));
                }
            }
            for (cid, rid, who) in cand {
                let item = serde_json::json!({ "id": rid.to_string(), "p": 0, "t": "minecraft:item", "l": self.items[&rid].pos, "d": self.items[&rid].dim });
                if crate::script::events::pickup_before(who, item) {
                    blocked.push((cid, rid));
                }
            }
        }
        let pick_ev = crate::script::events::wants(crate::script::events::k::PICKUP);
        // 拾う
        for (&cid, s) in sessions.iter_mut() {
            if s.state != State::InGame || s.game_mode == 6 || s.health <= 0.0 {
                continue;
            }
            let feet = [s.position[0], s.position[1] - 1.62, s.position[2]];
            for e in self.items.values_mut() {
                if e.pickup_delay > 0 || gone.contains(&e.rid) || e.dim != s.dim || blocked.contains(&(cid, e.rid)) {
                    continue;
                }
                let _dim = super::dim::enter(e.dim);
                if !in_reach(e.pos, feet) {
                    continue;
                }
                let before = e.stack.count;
                let (rest, touched) = s.inv.add(e.stack.clone(), &shared.tables);
                if touched.is_empty() {
                    continue;
                }
                for slot in touched {
                    let p = super::inventory::inventory_slot(0, slot as u32, &s.inv.main[slot], &shared.tables);
                    out.push(cid, p);
                }
                if pick_ev {
                    let mut got = e.stack.clone();
                    got.count = before - rest.as_ref().map(|r| r.count).unwrap_or(0);
                    if got.count > 0 {
                        crate::script::events::picked_up(s, shared, &got);
                    }
                }
                // 拾う動き（出してある人に見せる）
                to_viewers(out, &e.viewers, &take_item_actor(e.rid, s.runtime_id));
                match rest {
                    Some(r) => e.stack = r,
                    None => gone.push(e.rid),
                }
            }
        }
        // 拾う動き（TakeItemActor）は消す（RemoveActor）より先に送る。クライアントは知っている落ちた物にだけ、吸い込まれる動きと
        // ポップ音（クライアントが鳴らす。BDS 1.26.70.3 も音は送らない）を出す。前は消してから送っていて、拾っても音が鳴らなかった（12/14 実機）
        out.flush_broadcasts(sessions);
        for rid in gone {
            if let Some(e) = self.items.remove(&rid) {
                crate::script::events::owner_gone(rid);
                e.send_viewers(out, &pk::remove_actor(rid as i64));
            }
        }
        self.show_items(shared, sessions, out);
        self.orbs.tick(shared, sessions, out);
        super::mobs::tick(self, shared, sessions, out);
        self.struck(sessions, out);
    }

    /// 雷が落ちた所の、落ちている物と経験値の玉を消す（mobs/lightning.rs の in_bolt の箱。ネザライトの物も。BDS 1.26.70.3 12/24 bp/KaroAs2・KaroAs3: どれも
    /// 落ちた tick に消えた。前は物が燃えずに残った）
    fn struck(&mut self, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox) {
        for (dim, p, bolt) in super::mobs::lightning::take_struck() {
            let _dim = super::dim::enter(dim);
            let hit = |q: [f32; 3], bottom: f32| super::mobs::lightning::in_bolt(p, [q[0], bottom, q[2]], ITEM_HALF, 2.0 * ITEM_HALF);
            let items: Vec<u64> = self.items.values().filter(|e| e.dim == dim && e.rid < bolt && hit(e.pos, e.pos[1] - ITEM_HALF)).map(|e| e.rid).collect();
            for rid in items {
                if let Some(e) = self.items.remove(&rid) {
                    crate::script::events::owner_gone(rid);
                    e.send_viewers(out, &pk::remove_actor(rid as i64));
                }
            }
            let orbs: Vec<u64> = self.orbs.list.values().filter(|o| o.dim == dim && o.rid < bolt && hit(o.pos, o.pos[1])).map(|o| o.rid).collect();
            for rid in orbs {
                if self.orbs.list.remove(&rid).is_some() {
                    out.broadcast_later(pk::remove_actor(rid as i64));
                }
            }
            out.flush_broadcasts(sessions);
        }
    }
}


// ---- 本体の入れ替え（落ちている物と経験値のオーブを次の本体へ渡す） ----

impl Entities {
    /// 今いるエンティティの番号（入れ替える前に、クライアントから消すため）。
    /// 25 tick ごとの番が来た物（merges_now）が、近くの同じ物とまとまる: 横 0.75 未満（物の箱 0.25 を横に 0.5 広げた箱と重なる。minecraft.wiki Item (entity) Merging）・縦 0.5 以内、
    /// （12/18 #1569 ネザーで掘ると重い・拾いきれない: 前は横 0.5 で、BDS 1.26.70.3 で 2 列 21 個ずつ並べたネザーラックを壊すと
    /// BDS は 42 個が 28 個に、KDS は 34 個にしかまとまらなかった）同じ種類、合わせて最大数以内。数の多い方へ寄せ、
    /// 少ない方は消す（RemoveActor）。残った方の数は ActorEvent 69（UpdateStackSize）で知らせる。
    fn merge_items(&mut self, shared: &Shared, _sessions: &HashMap<ConnId, Session>, out: &mut Outbox, gone: &mut Vec<u64>, frozen: &std::collections::HashSet<u64>) {
        let mut cells: HashMap<(i32, i32, i32, i32), Vec<u64>> = HashMap::new();
        let mut ids: Vec<u64> = self.items.keys().copied().filter(|r| !gone.contains(r) && !frozen.contains(r)).collect();
        ids.sort_unstable();
        for &rid in &ids {
            let e = &self.items[&rid];
            cells.entry((e.dim, e.pos[0].floor() as i32, e.pos[1].floor() as i32, e.pos[2].floor() as i32)).or_default().push(rid);
        }
        let mut dead: std::collections::HashSet<u64> = std::collections::HashSet::new();
        for &rid in &ids {
            if dead.contains(&rid) || !self.items[&rid].merges_now() {
                continue;
            }
            let (dim, p) = { let e = &self.items[&rid]; (e.dim, e.pos) };
            let c = [p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32];
            for dx in -1..=1 {
                for dy in -1..=1 {
                    for dz in -1..=1 {
                        let Some(list) = cells.get(&(dim, c[0] + dx, c[1] + dy, c[2] + dz)) else { continue };
                        for &other in list {
                            if other == rid || dead.contains(&other) || dead.contains(&rid) {
                                continue;
                            }
                            let (a, b) = (&self.items[&rid], &self.items[&other]);
                            if (a.pos[0] - b.pos[0]).abs() >= 0.75 || (a.pos[1] - b.pos[1]).abs() > 0.5 || (a.pos[2] - b.pos[2]).abs() >= 0.75 || !a.stack.same_kind(&b.stack) {
                                continue;
                            }
                            let max = shared.tables.info(a.stack.id).map(|i| i.max_count).unwrap_or(64) as u32;
                            let total = a.stack.count as u32 + b.stack.count as u32;
                            if total > max || a.stack.count as u32 >= max || b.stack.count as u32 >= max {
                                continue;
                            }
                            // 数の多い方（同じなら番号の若い方）へ寄せる
                            let (keep, drop) = if b.stack.count > a.stack.count { (other, rid) } else { (rid, other) };
                            let (d_age, d_delay) = { let d = &self.items[&drop]; (d.age, d.pickup_delay) };
                            let k = self.items.get_mut(&keep).unwrap();
                            k.stack.count = total as _;
                            k.age = k.age.min(d_age);
                            k.pickup_delay = k.pickup_delay.max(d_delay);
                            k.send_viewers(out, &crate::proto::packets::actor_event(keep, 69, total as i32));
                            dead.insert(drop);
                        }
                    }
                }
            }
        }
        for rid in dead {
            if let Some(e) = self.items.remove(&rid) {
                crate::script::events::owner_gone(rid);
                e.send_viewers(out, &crate::proto::packets::remove_actor(rid as i64));
            }
        }
    }

    /// モブ・人・落ちている物のほかのエンティティ（飛び道具・TNT・花火・落ちるブロック・効果の雲・経験値オーブ）のようす
    pub fn proj(&self, r: u64) -> Option<super::mobs::arrows::ProjView> {
        self.mobs.proj(r).or_else(|| self.orbs.view(r))
    }

    /// 消す（died: kill()・/kill）。オーブ・落ちるブロック・雲はその場で消える（BDS 1.26.70.3 12/23・bp/OpVa: 呼んだすぐ後に isValid が false）
    pub fn proj_remove(&mut self, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, r: u64, died: bool) -> bool {
        self.mobs.light_remove(r, out, died) || self.mobs.proj_remove(r) || self.orbs.discard(sessions, out, r, died)
    }

    pub fn all_ids(&self) -> Vec<u64> {
        // モブ・飛んでいる物も（入れ替えのあと次の本体は別の番号で出し直すので、消さないと前の姿が画面に残る。12/7 実機）
        let m = &self.mobs;
        self.items.keys().chain(self.orbs.list.keys()).chain(m.list.keys()).chain(m.arrows.keys()).chain(m.thrown.keys()).chain(m.hooks.keys()).chain(m.rockets.keys()).chain(m.tnt.keys()).chain(m.clouds.keys()).chain(m.falling.keys()).copied().chain(m.eyes.iter().map(|e| e.rid)).chain(m.magic.seen().map(|f| f.0)).collect()
    }

    /// ファイルへ書く（LittleEndian NBT。Entities: [{Kind, Pos, Motion, Item | Value, Age, UniqueID}]）。
    /// `items`: 入れ替えか（落とし物と、空中にある途中の物 mobs::in_flight も書く）。ワールドのある次元の落とし物はチャンクの記録（save_all）にもあるので、止めるときは書かない
    /// （karo-world export が記録と両方から出して二重になる）。入れ替え（exec）では書き、次の本体は同じ番号で出す（記録から読んだ同じ番号は出さない）。
    /// `left`: 入れ替えのとき、まだ扱っていない操作（Input: [{Conn, ClosedDone, Data}]）
    pub fn handoff_save(&self, path: &std::path::Path, shared: &Shared, items: bool, left: &[crate::gate::Left]) -> std::io::Result<usize> {
        use crate::proto::nbt::{Compound, Value};
        let f3 = |v: [f32; 3]| Value::List(5, v.iter().map(|x| Value::Float(*x)).collect());
        let mut list = vec![];
        for e in self.items.values().filter(|e| items || shared.world_in(e.dim).is_none()) {
            let mut c = Compound::new();
            c.insert("Kind", Value::String("item".into()));
            c.insert("Pos", f3(e.pos));
            c.insert("Motion", f3(e.vel));
            c.insert("Item", Value::Compound(super::inventory::stack_to_nbt(&e.stack, 0, &shared.tables, &shared.blocks)));
            c.insert("Age", Value::Int(e.age as i32));
            c.insert("PickupDelay", Value::Int(e.pickup_delay as i32));
            c.insert("DimensionId", Value::Int(e.dim));
            c.insert("UniqueID", Value::Long(e.rid as i64));
            list.push(Value::Compound(c));
        }
        for o in self.orbs.list.values() {
            let mut c = Compound::new();
            c.insert("Kind", Value::String("orb".into()));
            c.insert("Pos", f3(o.pos));
            c.insert("Value", Value::Int(o.value));
            c.insert("DimensionId", Value::Int(o.dim));
            list.push(Value::Compound(c));
        }
        if items {
            list.extend(super::mobs::in_flight(&self.mobs).into_iter().map(Value::Compound));
        }
        let n = list.len();
        let mut root = Compound::new();
        root.insert("Entities", Value::List(10, list));
        if !left.is_empty() {
            root.insert("Input", Value::List(10, left.iter().map(crate::gate::Left::to_nbt).collect()));
        }
        crate::config::write_atomic(path, &crate::proto::nbt::to_bytes(crate::proto::nbt::Enc::LittleEndian, &root))?;
        Ok(n)
    }

    /// ファイルから戻す（読んだら消す）。前の本体が扱っていなかった操作は left へ。
    pub fn handoff_load(&mut self, path: &std::path::Path, shared: &Shared, left: &mut Vec<crate::gate::Left>) -> usize {
        use crate::proto::nbt::Value;
        let Ok(b) = std::fs::read(path) else { return 0 };
        let _ = std::fs::remove_file(path);
        let Ok(root) = crate::proto::nbt::read_compound(&mut crate::proto::io::Reader::new(&b), crate::proto::nbt::Enc::LittleEndian) else { return 0 };
        let f3 = |v: Option<&Value>| -> [f32; 3] {
            match v {
                Some(Value::List(_, l)) if l.len() == 3 => {
                    let g = |i: usize| if let Value::Float(x) = l[i] { x } else { 0.0 };
                    [g(0), g(1), g(2)]
                }
                _ => [0.0; 3],
            }
        };
        if let Some(Value::List(_, l)) = root.get("Input") {
            left.extend(l.iter().filter_map(crate::gate::Left::from_nbt));
        }
        let sessions = HashMap::new();
        let mut out = Outbox::new();
        let mut rng = super::items::Rng::new();
        let mut n = 0;
        if let Some(Value::List(_, l)) = root.get("Entities") {
            for v in l {
                let Value::Compound(c) = v else { continue };
                let _dim = super::dim::enter(c.int("DimensionId").unwrap_or(0) as i32);
                match c.get("Kind") {
                    Some(Value::String(k)) if k == "item" => {
                        let Some(Value::Compound(it)) = c.get("Item") else { continue };
                        let Some((_, st)) = super::inventory::stack_from_nbt(it, &shared.tables) else { continue };
                        let delay = c.int("PickupDelay").unwrap_or(0).max(0) as u32;
                        // 前の本体と同じ番号で出す（記録にも同じ番号で書いてあるので、チャンクを読んだとき二重に出さない）
                        let uid = c.int("UniqueID").filter(|&u| u > 0).map(|u| u as u64);
                        if let Some(rid) = self.spawn_item_as(shared, &sessions, &mut out, st, f3(c.get("Pos")), f3(c.get("Motion")), delay, uid) {
                            if let Some(e) = self.items.get_mut(&rid) {
                                e.age = c.int("Age").unwrap_or(0).max(0) as u32;
                                if let Some(u) = uid.filter(|_| shared.world_in(e.dim).is_some()) {
                                    self.mobs.hold_item(e.dim, item_chunk(e), u);
                                }
                            }
                            n += 1;
                        }
                    }
                    Some(Value::String(k)) if k == "orb" => {
                        self.orbs.restore(shared, &sessions, &mut out, f3(c.get("Pos")), c.int("Value").unwrap_or(1) as i32, &mut rng);
                        n += 1;
                    }
                    _ => n += super::mobs::resume_in_flight(&mut self.mobs, shared, c) as usize,
                }
            }
        }
        n
    }
}

/// 埋まった物の動かし方
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Dig {
    /// 横の境目へすぐ出る
    To([f32; 3]),
    /// 横へ 0.25 だけ動く（まだ中）
    Part([f32; 3]),
    /// 上へ（このあと重力の 0.04 が引かれる）
    Up(f32),
    /// 階段・醸造台のマスの中: 近い空きへ、毎 tick この速さで（軸, 速さ。上下の速さは 0 から）
    Drift(usize, f32),
    /// 階段・醸造台のマスの中で、近い空きが上（または四方がふさがっている）: 動かさない。もう重なっている箱の上へも乗せない
    Stay,
}

/// ブロックに埋まった物（pos は真ん中）をどう動かすか。BDS 1.26.70.3 12/24 bp/KaroPo1 で毎 tick の位置を測った:
/// - 石・ガラス・ハーフ・チェスト・スライムを物の上に置く: 四方のうち出た先が空いている、いちばん近い側へ。残りが 0.5 以下ならその tick に境目の外（箱の
///   端 + 0.125）で止まり、遠ければ 0.25 ずつ動く（真ん中の物は −0.25 → −0.625・0.2 ずれた物はすぐ 0.625）。同じ近さなら西・東・北・南の順
/// - 四方がふさがっている: 上へ 1 tick に (箱の上の面 + 0.25 − 底) の 1/4 − 0.04（石で 0.272・0.205・0.153…、上に乗って止まる）。止まっていた物は
///   2 tick 動かず、3 tick 目から上がる（12/25 bp/KaroAs4 で 14 種とも。経験値の玉も同じで、上への速さだけ違う: xp.rs）
/// - 押し出さないブロック（no_push。同 KaroAs4）: 動かない（前は焚き火の上へ出していた）。上の面まで 0.25 以内の薄い物は、その tick に上へ乗る
/// - 階段のマスの中（体の箱に触れていなくても）: 近い側へ 0.1 ずつ。上がいちばん近い間・四方が丸ごとのブロックなら動かない。
///   だから階段の低い段に落ちた物は、外へすべり落ちる。高い側に埋まった物は、境目まで 0.4 を切ったら外へ出る
/// - 醸造台のマスの中: 0.25 ずつ（同じ決まり）。柵・塀・板ガラス・ホッパー・金床などのマスでは何も起きない
/// 前は Java の式（どのブロックも 1/4 ずつ近づく）で、階段の上の物はそのまま止まっていた
pub(super) fn dig_out(shared: &Shared, get: &mut impl FnMut([i32; 3]) -> u32, pos: [f32; 3]) -> Option<Dig> {
    const SIDES: [(usize, f32); 4] = [(0, -1.0), (0, 1.0), (2, -1.0), (2, 1.0)];
    let e = 0.001;
    let bot = pos[1] - ITEM_HALF;
    let (lo, hi) = (pos.map(|v| v - ITEM_HALF + e), pos.map(|v| v + ITEM_HALF - e));
    let mut hits: Vec<[f32; 6]> = vec![];
    let (mut still, mut lift) = (false, None::<f32>);
    for x in lo[0].floor() as i32..=hi[0].floor() as i32 {
        for y in lo[1].floor() as i32..=hi[1].floor() as i32 {
            for z in lo[2].floor() as i32..=hi[2].floor() as i32 {
                let r = get([x, y, z]);
                if r == shared.air {
                    continue;
                }
                for b in super::mobs::physics::shape_with(shared, get, [x, y, z], r) {
                    let o = [x as f32 + b[0], y as f32 + b[1], z as f32 + b[2], x as f32 + b[3], y as f32 + b[4], z as f32 + b[5]];
                    if (0..3).all(|i| lo[i] < o[i + 3] && hi[i] > o[i]) {
                        let (quiet, thin) = no_push(super::blocks::state::short(&shared.blocks, r));
                        if (quiet || thin) && o[4] - bot <= 0.25 {
                            lift = Some(lift.map_or(o[4], |t| t.max(o[4])));
                        } else if quiet {
                            still = true;
                        } else {
                            hits.push(o);
                        }
                    }
                }
            }
        }
    }
    // その向きへ出たあとの位置と、そこまでの長さ（出た先が別のブロックの中なら None）
    let mut exit = |get: &mut dyn FnMut([i32; 3]) -> u32, axis: usize, sign: f32| -> Option<([f32; 3], f32)> {
        let edge = hits.iter().map(|o| if sign > 0.0 { o[axis + 3] } else { -o[axis] }).fold(f32::MIN, f32::max) * sign;
        let mut q = pos;
        q[axis] = edge + sign * (ITEM_HALF + pos[axis].abs() * 1.2e-7);
        let free = !super::fluid_push::box_hits(shared, &mut |p| get(p), q, ITEM_HALF, q[1] - ITEM_HALF, 2.0 * ITEM_HALF);
        free.then_some((q, (q[axis] - pos[axis]).abs()))
    };
    let b = [pos[0].floor() as i32, (bot + e).floor() as i32, pos[2].floor() as i32];
    let own = get(b);
    let name = super::blocks::state::short(&shared.blocks, own);
    let speed = if own == shared.air {
        0.0
    } else if name.ends_with("_stairs") {
        0.1
    } else if name == "brewing_stand" {
        0.25
    } else {
        0.0
    };
    if speed > 0.0 {
        let fr = [pos[0] - b[0] as f32, bot - b[1] as f32, pos[2] - b[2] as f32];
        let mut best: Option<(usize, f32, f32)> = None;
        for (axis, sign) in SIDES {
            let mut q = b;
            q[axis] += sign as i32;
            let d = if sign < 0.0 { fr[axis] } else { 1.0 - fr[axis] };
            let r = get(q);
            if best.is_none_or(|x| d < x.2) && shared.tables.boxes(r, shared.air) != [[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]] {
                best = Some((axis, sign, d));
            }
        }
        let Some((axis, sign, _)) = best.filter(|x| x.2 <= 1.0 - fr[1]) else { return Some(Dig::Stay) };
        let high = super::mobs::physics::shape_with(shared, get, b, own).iter().any(|o| o[4] >= 1.0 && fr[0] >= o[0] && fr[0] <= o[3] && fr[2] >= o[2] && fr[2] <= o[5]);
        if high && !hits.is_empty() {
            if let Some((q, _)) = exit(get, axis, sign).filter(|x| x.1 <= 0.4) {
                return Some(Dig::To(q));
            }
        }
        return Some(Dig::Drift(axis, sign * speed));
    }
    if hits.is_empty() {
        if let Some(top) = lift.filter(|_| !still) {
            let q = [pos[0], top + ITEM_HALF, pos[2]];
            if !super::fluid_push::box_hits(shared, get, q, ITEM_HALF, top, 2.0 * ITEM_HALF) {
                return Some(Dig::To(q));
            }
        }
        return (still || lift.is_some()).then_some(Dig::Stay);
    }
    let mut best: Option<([f32; 3], f32, usize, f32)> = None;
    for (axis, sign) in SIDES {
        if let Some((q, d)) = exit(get, axis, sign) {
            if best.is_none_or(|x| d < x.1 - e) {
                best = Some((q, d, axis, sign));
            }
        }
    }
    // 角（横と前の 2 つのブロックに掛かっている）: 真ん中のあるマスの中で、x と z の両方を境目へ寄せる。#1594（12/21）: ガラス（前）と
    // 丸石（横）の角に掛かった物は、片方ずつ寄せても掛かりが消えず、上への押し出しで頭の上（3 段目）へ出されていた
    if best.is_none() {
        let mut corner: Option<([f32; 3], f32)> = None;
        for ex in [ITEM_HALF, 1.0 - ITEM_HALF] {
            for ez in [ITEM_HALF, 1.0 - ITEM_HALF] {
                let q = [b[0] as f32 + ex, pos[1], b[2] as f32 + ez];
                let d = ((q[0] - pos[0]).powi(2) + (q[2] - pos[2]).powi(2)).sqrt();
                if corner.is_none_or(|x| d < x.1) && !super::fluid_push::box_hits(shared, get, q, ITEM_HALF, q[1] - ITEM_HALF, 2.0 * ITEM_HALF) {
                    corner = Some((q, d));
                }
            }
        }
        if let Some((q, _)) = corner {
            return Some(Dig::To(q));
        }
    }
    Some(match best {
        Some((q, d, ..)) if d <= 0.5 => Dig::To(q),
        Some((_, _, axis, sign)) => {
            let mut q = pos;
            q[axis] += sign * 0.25;
            Dig::Part(q)
        }
        None => Dig::Up(0.25 * (hits.iter().map(|o| o[4]).fold(f32::MIN, f32::max) + 0.25 - bot)),
    })
}

/// 中に入った物を押し出さないブロックか（動かさない, 薄い所だけ上へ乗せる）。BDS 1.26.70.3 12/25 bp/KaroAs4: 止まっている物・玉の上へ置いて
/// 40 tick 見た。焚き火・雪の層・土の道・農地・石切台・スカルクセンサー・ランタン・植木鉢・足場・竹では床の上のまま、カーペット・閉じたふた・
/// コンポスターでは次の tick に上の面（0.0625・0.1825・0.125）へ乗った。石・ハーフ・ソウルサンド・チェスト・エンチャント台・日照センサー・ケーキ・
/// ハチミツ・エンドポータルフレーム・書見台・マグマ・サボテンは押し出す。測っていないブロックは押し出す側のまま
fn no_push(n: &str) -> (bool, bool) {
    let quiet = n.ends_with("campfire")
        || n.ends_with("sculk_sensor")
        || matches!(n, "snow_layer" | "grass_path" | "farmland" | "stonecutter_block" | "lantern" | "soul_lantern" | "flower_pot" | "scaffolding" | "bamboo");
    (quiet, n.ends_with("carpet") || n.ends_with("trapdoor") || n == "composter")
}

/// ピストンの頭（piston_arm_collision）か。#1594（12/21）: サトウキビの回収機（ピストンが 2 段目を押し、前がガラス・上が天井）で、
/// 刈った物が 3 段目（頭の上）に溜まった。頭が伸びると物は頭の先（ガラスの中）へ押され、北（頭のマス）へ戻る途中で
/// (1) 頭の箱に重なると埋まった物の押し出しで上（3 段目）へ出され、(2) 下の当たり判定の 0.6 の余裕で頭の上に乗せられていた。
/// クロックで頭が 8 tick ごとに伸びるので、縮んだ間に落ち切れず、また頭の上へ戻されていた。
/// BDS 1.26.70.3 は、ガラスに押された物が頭のマスへ戻ってそのまま下へ落ちる（ticket-ops/incident-1594-cane/NOTES.txt の 2）。
/// 頭の箱は、もう重なっている物を押し出さず、上にも乗せない（新しく上から落ちてきた物は今までどおり頭の上に乗る）。
pub(super) fn is_arm(shared: &Shared, r: u32) -> bool {
    shared.blocks.by_hash(r).is_some_and(|b| matches!(b.name.as_str(), "minecraft:piston_arm_collision" | "minecraft:sticky_piston_arm_collision"))
}

/// 前の位置（真ん中）の物の箱が、箱 lo〜hi にもう重なっていたか（当たり判定は、重なっていない所から入るのだけを止める）。
fn already_inside(pos: [f32; 3], lo: [f32; 3], hi: [f32; 3]) -> bool {
    let e = 0.001;
    let (a, b) = ([pos[0] - ITEM_HALF + e, pos[1] - ITEM_HALF + e, pos[2] - ITEM_HALF + e], [pos[0] + ITEM_HALF - e, pos[1] + ITEM_HALF - e, pos[2] + ITEM_HALF - e]);
    (0..3).all(|i| a[i] < hi[i] && b[i] > lo[i])
}

/// 物の足元の四角（±ITEM_HALF）の真下 0.02 以内に箱の上面があるか。読めないブロックは支えありとみなす。
fn supported(shared: &Shared, w: &crate::world::source::KwfWorld, pos: [f32; 3]) -> bool {
    let e2 = 0.001;
    let (lo, hi) = ([pos[0] - ITEM_HALF + e2, pos[2] - ITEM_HALF + e2], [pos[0] + ITEM_HALF - e2, pos[2] + ITEM_HALF - e2]);
    let bot = pos[1] - ITEM_HALF;
    for by in [(bot - 0.02).floor() as i32, (bot + 0.02).floor() as i32] {
        for bx in lo[0].floor() as i32..=hi[0].floor() as i32 {
            for bz in lo[1].floor() as i32..=hi[1].floor() as i32 {
                let Some(h) = w.block_at([bx, by, bz], &shared.blocks, shared.air, shared.fallback_block) else { return true };
                let mut get = |q: [i32; 3]| w.block_at(q, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
                for b in super::mobs::physics::shape_with(shared, &mut get, [bx, by, bz], h) {
                    let (x0, x1, z0, z1) = (bx as f32 + b[0], bx as f32 + b[3], bz as f32 + b[2], bz as f32 + b[5]);
                    let top = by as f32 + b[4];
                    if lo[0] < x1 && hi[0] > x0 && lo[1] < z1 && hi[1] > z0 && (top - bot).abs() < 0.02 {
                        return true;
                    }
                }
            }
        }
    }
    false
}

#[cfg(test)]
mod arm_inside_tests {
    use super::*;

    /// #1594: 頭の板（南向きのピストン: z 0.75〜1.0・高さ 0〜1）にもう重なっている物は「中にいた」、上に乗っている物・横の物は違う
    #[test]
    fn already_inside_head_plate() {
        let (lo, hi) = ([-501.0, 76.0, -4103.25], [-500.0, 77.0, -4103.0]);
        // ガラスから頭のマスへ戻ってきた物（底 76.6・z -4103.04）: 重なっている → 頭の上へ乗せない
        assert!(already_inside([-500.5, 76.725, -4103.04], lo, hi));
        // 頭の上に乗っている物（底 77.0）: 重なっていない → 今までどおり乗る
        assert!(!already_inside([-500.5, 77.125, -4103.1], lo, hi));
        // 頭の前（ガラスの中・z -4102.875）: 重なっていない
        assert!(!already_inside([-500.5, 76.6, -4102.875], lo, hi));
    }
}
