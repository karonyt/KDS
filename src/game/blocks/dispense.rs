//! ディスペンサー・ドロッパー（信号が入って triggered_bit が立った 4 tick 後に 1 回。redstone の Fx::Dispense から）。
//!
//! 中身の空でない場所をランダムに 1 つ選ぶ（バニラ）。
//! - ドロッパー: 前に入れ物（ブロック。無ければチェスト付き・ホッパー付きのトロッコかチェスト付きボート）があれば 1 個入れる
//!   （いっぱいなら何もしない）、無ければ前へ落とす。
//! - ディスペンサー: 物ごとのふるまい（Java/統合版の DispenseItemBehavior）。
//!   矢・効能付きの矢 → 撃つ（拾える）／雪玉・卵・スプラッシュ/残留ポーション・経験値の瓶 → 投げる／ファイヤーチャージ → 小さい火の玉／
//!   花火 → 前へ飛ばす／水・溶岩バケツ → 前に置いてバケツに／空のバケツ → 前の水源・溶岩源を汲む／TNT → 火のついた TNT／
//!   骨粉 → 前のブロックに使う／火打石 → 前に火（TNT なら火をつける。耐久 −1）／防具・エリトラ・頭・くりぬいたカボチャ → 前の人・防具立てに着せる／
//!   シュルカーボックス → 前に置く（中身ごと）／トロッコ → 前のレールに置く／ボート → 前の水に浮かべる／スポーンエッグ・防具立て → 前に出す／
//!   ガラス瓶 → 前の水を汲む（水入り瓶）／ハサミ → 前の羊などの毛を刈る（耐久 −1。刈れなければ失敗）／
//!   鞍 → 前のブタ・馬などに付ける／馬の鎧 → 前の飼い慣らした馬に着せる（どちらも付けられなければ落とす）／それ以外 → 前へ落とす。
//! - 音と粒（BDS 1.26.66 で撮った。12/8）: 前へ出した・使った → 煙 2000 と出す所の音 block.click（ドロッパーが落としたときは角にも block.click）、
//!   撃った → 1002 も、前の入れ物へ入れた → 何も無し、空・何もできない → 角に block.click.fail。バケツの音は出さない。

use super::hopper::{holder_at, holder_inv, insert_one, put_into, take_one, Acc};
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
    /// 耐久を減らした（減らす量）
    Worn(i32),
    /// 撃った（1 個使った）
    Shot,
    /// 撃った（1 個使った）。カチッの音なし（雪玉・卵・ポーション・経験値の瓶。BDS 1.26.70.3）
    ShotQuiet,
    /// 1 個使った。カチッの音なし（シュルカーボックス・ファイヤーチャージ）
    UsedQuiet,
    /// 何も使わず、煙だけ（相手のいないハサミ・ブラシ）
    Nothing,
    /// 何も使わず、煙と block.click.fail（出す所で。data は 育てる物のない骨粉 1000・火をつけられない火打石 -1）
    FailSmoke(i32),
    /// 1 個使った。カチッはその位置で（着せる・蝋を塗る: 前のブロックの角。BDS 1.26.70.3）
    UsedAt([f32; 3]),
    /// 耐久を減らした。カチッはその位置で（ハサミ: 前のブロックの真ん中）
    WornAt(i32, [f32; 3]),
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
fn click_fail(c: &Ctx, p: P) -> Vec<u8> {
    // data はディスペンサー自身のブロックの番号（BDS 1.26.70.3: 2091830699 = 南向き・triggered。12/10 までは -1）
    sound_data("block.click.fail", [p[0] as f32, p[1] as f32, p[2] as f32], c.get(p) as i32)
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
        out.broadcast(sessions, &click_fail(&c, p), None);
        return;
    };
    let full: Vec<usize> = (0..me.items.len()).filter(|&i| me.items[i].as_ref().is_some_and(|x| !x.is_empty())).collect();
    if full.is_empty() {
        out.broadcast(sessions, &click_fail(&c, p), None);
        let mut bw = shared.bw().lock().unwrap();
        acc.close(&mut bw, sessions, out, me);
        return;
    }
    let i = full[(rng.next() as usize) % full.len()];
    let st = me.items[i].clone().unwrap();
    let front = super::place::side(p, face);
    // karo の hopperItemMove（担当 B。src/script/kevents_cont.rs）: 前の入れ物へ入れる・前へ落とす。止めたら何もしない（失敗の音）
    let kh = crate::script::kevents_cont::hop_at(shared, p, c.get(p), Some(c.get(front)));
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
                let back = kh.as_ref().map(|_| d.items.clone());
                let mut ok = put_into(&mut d, super::place::opposite_face(face), &st, &shared.tables);
                if let (true, Some(h), Some(b)) = (ok, &kh, back) {
                    use crate::script::kevents_cont as kc;
                    let to = kc::at_block(shared, h.dim(), front, c.get(front), kc::slot_diff(&b, &d.items));
                    if h.emit(shared, h.me(shared, Some(i)), to, &st, 1) {
                        d.items = b;
                        ok = false;
                    }
                }
                let mut bw = shared.bw().lock().unwrap();
                acc.close(&mut bw, sessions, out, d);
                if ok {
                    into = true;
                    Done::Used
                } else {
                    Done::Fail
                }
            }
            // 前のマスに掛かっている乗り物へ（満杯なら、入れ物と同じく落とさずに持ったまま）
            None => match holder_at(ents, front, rng) {
                Some(v) => {
                    into = into_holder(sessions, shared, out, ents, v, &st, i, kh.as_ref());
                    if into { Done::Used } else { Done::Fail }
                }
                None => Done::Drop,
            },
        }
    } else {
        behaviour(&c, sessions, shared, out, ents, rng, p, face, front, &st)
    };
    let done = match (done, &kh) {
        (Done::Drop, Some(h)) if h.emit(shared, h.me(shared, Some(i)), crate::script::kevents_cont::at_world(), &st, 1) => Done::Fail,
        (d, _) => d,
    };
    let dir = DIRS[face as usize];
    let (shot, fail, dropped) = (matches!(done, Done::Shot | Done::ShotQuiet), matches!(done, Done::Fail), matches!(done, Done::Drop));
    // カチッの音の data: 落とすと空気のブロックの番号・バケツの入れ替えは 1000・使った/撃ったは -1・鳴らない物もある（BDS 1.26.70.3）
    let click_at = match &done {
        Done::UsedAt(q) | Done::WornAt(_, q) => Some(*q),
        _ => None,
    };
    let done = match done {
        Done::UsedAt(_) => Done::Used,
        Done::WornAt(by, _) => Done::Worn(by),
        d => d,
    };
    let click: Option<i32> = match &done {
        // 落とすときの data は前のブロックの番号（空気 -604749536・石 -2144268767・大釜 1277015822）
        Done::Drop => Some(c.get(front) as i32),
        // バケツを空けたとき（水・溶岩・粉雪・モブを出した）は 1000・すくったとき/瓶に水は -1
        Done::Swap(new) => Some(if shared.tables.name(new.id) == "minecraft:bucket" { 1000 } else { -1 }),
        Done::Used | Done::Shot | Done::Worn(_) => Some(-1),
        _ => None,
    };
    let fail_smoke = if let Done::FailSmoke(d) = &done { Some(*d) } else { None };
    match done {
        Done::Fail => {
            out.broadcast(sessions, &click_fail(&c, p), None);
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
        Done::Used | Done::Shot | Done::ShotQuiet | Done::UsedQuiet => {
            take_one(&mut me.items, i);
        }
        Done::Nothing | Done::FailSmoke(_) => {}
        Done::UsedAt(_) | Done::WornAt(..) => {}
        Done::Worn(by) => {
            let dur = shared.tables.info(st.id).map(|x| x.durability).unwrap_or(0);
            me.items[i] = crate::game::survival::damage_stack(st.clone(), by, dur);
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
        if let Some(d) = click {
            out.broadcast(sessions, &sound_data("block.click", click_at.unwrap_or(mouth), d), None);
        }
        if let Some(d) = fail_smoke {
            out.broadcast(sessions, &sound_data("block.click.fail", mouth, d), None);
        }
        if dropper && dropped {
            out.broadcast(sessions, &sound_at("block.click", [p[0] as f32, p[1] as f32, p[2] as f32]), None);
        }
    }
    let mut bw = shared.bw().lock().unwrap();
    acc.close(&mut bw, sessions, out, me);
    drop(bw);
    acc.finish();
}

/// ドロッパーの前の乗り物（チェスト付き・ホッパー付きのトロッコ、チェスト付きボート）へ、i 番の物を 1 個入れる。入れたら true。
/// BDS 1.26.70.3 12/24（bp/KaroHopS）: 上・下・横のどの向きでも入る。前は前へ落としていた
#[allow(clippy::too_many_arguments)]
fn into_holder(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, ents: &mut Entities, v: u64, st: &Stack, i: usize, kh: Option<&crate::script::kevents_cont::Hop>) -> bool {
    use crate::script::kevents_cont as kc;
    let Some(inv) = holder_inv(ents, v) else { return false };
    let mut now = inv.clone();
    let all: Vec<usize> = (0..now.len()).collect();
    if !insert_one(&mut now, &all, st, &shared.tables) {
        return false;
    }
    if let Some(h) = kh {
        // JS には入れる前の中身を見せる
        let slot = kc::slot_diff(inv, &now);
        let Some(to) = ents.mobs.list.get(&v).map(|m| kc::at_entity(m, slot)) else { return false };
        if h.emit(shared, h.me(shared, Some(i)), to, st, 1) {
            return false;
        }
    }
    // JS が乗り物を消していたら入れない
    let Some(inv) = holder_inv(ents, v) else { return false };
    *inv = now;
    if let Some(m) = ents.mobs.list.get(&v) {
        crate::game::mobs::ride::sync_viewers(m, sessions, shared, None, out);
    }
    true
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
        // ばらつきは正規分布 0.0075 × uncertainty（BDS 1.26.70.3 で 6〜8 発ずつ: 矢 16・ファイヤーチャージ 10・トライデント 1。
        // 12/10 までは山形の乱数で、矢は 6 にしていた＝実際の 1/6 ほどのばらつきだった）
        let g = |rng: &mut Rng| (-2.0 * rng.f32().max(1e-6).ln()).sqrt() * (std::f32::consts::TAU * rng.f32()).cos() * 0.0075 * spread;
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
            let v = aim(1.1, 16.0, rng);
            let ex = crate::game::mobs::arrows::ArrowEx { pickup: Some(one), ..Default::default() };
            crate::game::mobs::arrows::dispense(ents, sessions, shared, from, v, ex, out);
            Done::Shot
        }
        "trident" => {
            // トライデントも撃つ（統合版だけ。BDS 1.26.70.3: 速さ 4・出す所は矢と同じ・拾える）
            let mut one = st.clone();
            one.count = 1;
            let v = aim(4.0, 1.0, rng);
            let e = |k: i32| crate::game::enchant::level(&one, k);
            let tr = crate::game::mobs::arrows::Trident { loyalty: 0, channeling: e(32) > 0, impaling: e(29), slot: 0, item: one.clone() };
            let ex = crate::game::mobs::arrows::ArrowEx { trident: Some(tr), ..Default::default() };
            let mouth = [at[0] + dir[0] * 0.7, at[1] + dir[1] * 0.7 - 0.2, at[2] + dir[2] * 0.7];
            crate::game::mobs::arrows::dispense(ents, sessions, shared, mouth, v, ex, out);
            Done::Shot
        }
        "fire_charge" => {
            // 速さ 1.3・ばらつき 10・上向きの足しなし・出す所から（BDS 1.26.70.3 で 8 発: 前 1.03〜1.33・横と縦 ±0.2。12/10 までは 0.8 でまっすぐ）
            let g = |rng: &mut Rng| (-2.0 * rng.f32().max(1e-6).ln()).sqrt() * (std::f32::consts::TAU * rng.f32()).cos() * 0.075;
            let v = [(dir[0] + g(rng)) * 1.3, (dir[1] + g(rng)) * 1.3, (dir[2] + g(rng)) * 1.3];
            let ex = crate::game::mobs::arrows::ArrowEx { fireball: 2, ..Default::default() };
            let mouth = [at[0] + dir[0] * 0.7, at[1] + dir[1] * 0.7 - 0.2, at[2] + dir[2] * 0.7];
            crate::game::mobs::arrows::dispense(ents, sessions, shared, mouth, v, ex, out);
            // 撃った音は 1008（data 78642）を出す所で（BDS 1.26.70.3。12/10 までは 1009 をディスペンサーの真ん中で）
            out.broadcast(sessions, &pk::level_event(1008, mouth, 78642), None);
            Done::UsedQuiet
        }
        // 氷の玉（1.26.70）も雪玉と同じに撃つ（BDS 1.26.70.3: 速さ 1.5。12/10 までは落としていた）
        "snowball" | "ice_ball" | "egg" | "brown_egg" | "blue_egg" | "splash_potion" | "lingering_potion" | "experience_bottle" | "wind_charge" => {
            // BDS 1.26.66: 出す所は前の面の外 0.7・0.2 下、速さは物の power（雪玉・卵・ウィンドチャージ 1.5、ポーション・瓶 0.5）で
            // ばらつきなし（ウィンドチャージだけ uncertainty_base 1）。撮った値と合わせた
            let Some(kind) = crate::game::mobs::thrown::Kind::of(&full, st.meta) else { return Done::Drop };
            let power = kind.physics().0;
            let spread = if n == "wind_charge" { 1.0 } else { 0.0 };
            let v = aim(power, spread, rng);
            let mouth = [at[0] + dir[0] * 0.7, at[1] + dir[1] * 0.7 - 0.2, at[2] + dir[2] * 0.7];
            crate::game::mobs::thrown::dispense(ents, sessions, shared, kind, mouth, v, out);
            // カチッは氷の玉とウィンドチャージで鳴る（矢・トライデントも鳴る。雪玉・卵・ポーション・瓶は鳴らない）
            if matches!(n, "ice_ball" | "wind_charge") { Done::Shot } else { Done::ShotQuiet }
        }
        "firework_rocket" | "fireworks" => {
            // 出る所: 横向きは前の面の外 0.125・真ん中の高さ、上向きは上の面ちょうど、下向きは体の高さ 0.25 だけ下（BDS 1.26.70.3 12/24
            // bp/KaroVh1・KaroTn4: 1 tick 後に y +0.551・+1.051、下向きは −0.25 のまま上へ動けない）
            let p0 = [at[0] + dir[0] * 0.625, at[1] + dir[1] * if dir[1] < 0.0 { 0.75 } else { 0.5 }, at[2] + dir[2] * 0.625];
            crate::game::mobs::firework::launch_dispensed(ents, sessions, shared, p0, st.nbt.clone(), out, rng);
            Done::Used
        }
        "tnt" => {
            // tntexplodes が false なら出さない（火のついた TNT にしない）
            if !crate::game::mobs::tnt::ignites(shared) {
                return Done::Fail;
            }
            // 前がふさがっていても出す（BDS 1.26.70.3: 前が石でも TNT が出て、石の上へ押し出された。12/10 までは落としていた）
            // 導火線の音は出す所で・TNT は面から 0.49 先のディスペンサーの真ん中の高さに出る
            // （BDS 1.26.70.3: y 120 の南向きで (x+0.5, 120.99, 0.49)。12/10 までは前のブロックの床の真ん中）
            let mouth = [at[0] + dir[0] * 0.7, at[1] + dir[1] * 0.7 - 0.2, at[2] + dir[2] * 0.7];
            out.broadcast(sessions, &pk::level_event(1005, mouth, 0), None);
            let pos = [at[0] + dir[0] * 0.99, at[1] + dir[1] * 0.99, at[2] + dir[2] * 0.99];
            crate::game::mobs::tnt::spawn(&mut ents.mobs, shared, sessions, out, rng, pos, crate::game::mobs::tnt::FUSE, None);
            Done::Used
        }
        _ if crate::game::mobs::bucket::mob_of(n).is_some() => {
            // 魚・ウーパールーパー・オタマジャクシのバケツ: 水を置いてモブを出す（BDS 1.26.70.3。12/10 までは落としていた）
            let Some(w) = shared.world() else { return Done::Fail };
            let placed = {
                let mut q = Queue::default();
                let mut tk = Tk::new(shared, w, sessions, out, ents, rng, &mut q, 0);
                let ok = liquid::place_source(&mut tk, front, Liq::Water);
                tk.flush();
                ok
            };
            if !placed {
                return Done::Drop;
            }
            crate::game::mobs::bucket::release(ents, sessions, shared, out, n, st.nbt.as_ref(), front);
            make(shared, "bucket", 0).map(Done::Swap).unwrap_or(Done::Used)
        }
        "powder_snow_bucket" => {
            // 粉雪を置いて空のバケツに（BDS 1.26.70.3。12/10 までは落としていた）。
            // 前がネザーゲートのマスでも置く（BDS 1.26.70.3: 粉雪が入り、つながったゲートは同じ tick に全部消える。粒・音なし。
            // 12/14 までは置けずにバケツを落としていた＝「ディスペンサーの粉雪でネザーゲートを壊せない」）
            let portal = fname == "portal";
            if !c.replaceable(front) && !portal {
                return Done::Drop;
            }
            let Some(rid) = state::of(&shared.blocks, "minecraft:powder_snow", &[]) else { return Done::Drop };
            if portal {
                // 周りへ知らせてゲートを連鎖で消す（Tk の set は隣を調べ直す）
                let Some(w) = shared.world() else { return Done::Fail };
                let mut q = Queue::default();
                let mut tk = Tk::new(shared, w, sessions, out, ents, rng, &mut q, 0);
                tk.set(front, rid);
                tk.flush();
            } else {
                super::put(c, sessions, out, front, rid);
            }
            make(shared, "bucket", 0).map(Done::Swap).unwrap_or(Done::Used)
        }
        "sulfur_cube_bucket" => {
            // 硫黄キューブ（1.26.70）を前のブロックの床の真ん中に出す（水は置かない・出た音なし。BDS 1.26.70.3）
            if !c.replaceable(front) {
                return Done::Drop;
            }
            crate::game::mobs::bucket::release_dry(ents, shared, n, st.nbt.as_ref(), front);
            make(shared, "bucket", 0).map(Done::Swap).unwrap_or(Done::Used)
        }
        "water_bucket" | "lava_bucket" | "bucket" | "bone_meal" | "flint_and_steel" | "glass_bottle" => {
            let Some(w) = shared.world() else { return Done::Fail };
            let mut q = Queue::default();
            let mut tk = Tk::new(shared, w, sessions, out, ents, rng, &mut q, 0);
            // karo.blockChange（Dispenser。source はディスペンサー）
            if crate::script::kevents_blocks::on(crate::script::kevents_blocks::DISPENSER) {
                tk.kc = crate::script::kevents_blocks::DISPENSER;
                tk.ksrc = crate::script::kevents_blocks::blk(crate::game::dim::current(), p, c.get(p));
            }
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
                    // 粉雪もすくう（BDS 1.26.70.3: 前の粉雪が消えて、カチッの data は -1）
                    None if fname == "powder_snow" => {
                        let air = tk.air();
                        tk.set(front, air);
                        make(shared, "powder_snow_bucket", 0).map(Done::Swap).unwrap_or(Done::Used)
                    }
                    None => Done::Drop,
                },
                // 蜜がいっぱいの巣からハチミツ入りの瓶（BDS 1.26.70.3: 巣が 0 に戻る・カチッ -1 だけ。5 未満なら瓶を落とす）
                "glass_bottle" if matches!(fname.as_str(), "beehive" | "bee_nest") => {
                    if state::get_i(&shared.blocks, fr, "honey_level").unwrap_or(0) >= 5 {
                        tk.set(front, state::set(&shared.blocks, fr, &[("honey_level", V::I(0))]));
                        make(shared, "honey_bottle", 0).map(Done::Swap).unwrap_or(Done::Used)
                    } else {
                        Done::Drop
                    }
                }
                "glass_bottle" => {
                    let water = tk.liquid(front).is_some_and(|(r, _)| state::name(&shared.blocks, r).ends_with("water"));
                    match water.then(|| make(shared, "potion", 0)).flatten() {
                        // 瓶に水を入れる音（bottle.fill）は鳴らない（BDS 1.26.70.3: 煙とカチッだけ。12/10 までは鳴らしていた）
                        Some(s) => Done::Swap(s),
                        None => Done::Drop,
                    }
                }
                "bone_meal" => {
                    // 粒は grow.rs の 2005 だけ（BDS 1.26.70.3。12/10 までは 1505 も送っていた）
                    if crate::game::ticking::grow::bone_meal(&mut tk, front) {
                        Done::Used
                    } else {
                        Done::FailSmoke(1000)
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
                        Done::Worn(1)
                    } else if fname == "candle" || fname.ends_with("_candle") || fname.ends_with("candle_cake") || fname == "campfire" || fname == "soul_campfire" {
                        // ろうそく・焚き火に火をつける（BDS 1.26.70.3: ignite がそのブロックの角で鳴る。もうついていれば失敗）
                        let lit = if fname.ends_with("campfire") { state::set(&shared.blocks, fr, &[("extinguished", V::B(false))]) } else { state::set(&shared.blocks, fr, &[("lit", V::B(true))]) };
                        if lit != fr && tk.set(front, lit) {
                            let corner = [front[0] as f32, front[1] as f32, front[2] as f32];
                            tk.out.broadcast(tk.sessions, &sound_at("ignite", corner), None);
                            Done::Worn(1)
                        } else {
                            Done::FailSmoke(-1)
                        }
                    } else {
                        let before = tk.get(front);
                        crate::game::ticking::nature::start_fire(&mut tk, front);
                        if tk.get(front) != before {
                            // 火をつけた音（ignite）は鳴らない（BDS 1.26.70.3: 煙とカチッだけ。12/10 までは鳴らしていた）
                            Done::Worn(1)
                        } else {
                            // 火をつけられない（前が石・水など）: 煙と block.click.fail（data -1・出す所。12/10 まではブロックの角で煙なし）
                            Done::FailSmoke(-1)
                        }
                    }
                }
            };
            tk.flush();
            r
        }
        _ if n.ends_with("shulker_box") => {
            // 置けなければ煙だけ（BDS 1.26.70.3: 前が石だと何も出ない。12/10 までは落としていた）
            if !c.replaceable(front) {
                return Done::Nothing;
            }
            let rid = if st.block_rid != 0 { st.block_rid } else { t.item_block(&full, st.meta) };
            if rid == 0 {
                return Done::Drop;
            }
            // 向きは、前の下が空いていればディスペンサーの向き・床があれば上（BDS 1.26.70.3: 床の上に南向きで出して facing 1）
            let below = [front[0], front[1] - 1, front[2]];
            let facing = if c.is_air(c.get(below)) { face } else { 1 };
            let rid = state::set(&shared.blocks, rid, &[("facing_direction", V::I(facing as i32))]);
            let kb = crate::script::kevents_blocks::DISPENSER;
            let dim = crate::game::dim::current();
            if crate::script::kevents_blocks::guard(shared, dim, front, rid, kb, &|| crate::script::kevents_blocks::blk(dim, p, c.get(p)), || super::put(c, sessions, out, front, rid)).is_none() {
                // 止められたら置けないときと同じ（煙だけ・箱は残す）
                return Done::Nothing;
            }
            let mut be = crate::proto::nbt::Compound::new();
            be.insert("id", crate::proto::nbt::Value::String("ShulkerBox".into()));
            be.insert("facing", crate::proto::nbt::Value::Byte(facing as i8));
            be.insert("Findable", crate::proto::nbt::Value::Byte(0));
            be.insert("Items", st.nbt.as_ref().and_then(|x| x.get("Items")).cloned().unwrap_or(crate::proto::nbt::Value::List(10, vec![])));
            let mut shown = be.clone();
            shown.insert("BlockEntityVersion", crate::proto::nbt::Value::Int(0));
            for (k, v) in [("x", front[0]), ("y", front[1]), ("z", front[2])] {
                shown.insert(k, crate::proto::nbt::Value::Int(v));
            }
            c.w.set_block_entity(front, Some(be), &shared.blocks, shared.fallback_block);
            out.broadcast(sessions, &super::block_actor_data(front, &shown), None);
            Done::UsedQuiet
        }
        "minecart" | "chest_minecart" | "hopper_minecart" | "tnt_minecart" | "command_block_minecart" => {
            let Some(spot) = crate::game::mobs::cart::place_spot(&mut ents.mobs, shared, front) else { return Done::Drop };
            let Some(def) = crate::game::mobs::tables().find(&full) else { return Done::Drop };
            // 出る所は面から 0.625 先（BDS 1.26.70.3: 真ん中から 1.125。12/10 まではレールのブロックの真ん中）
            let spot = [spot[0] + dir[0] * 0.125, spot[1], spot[2] + dir[2] * 0.125];
            ents.mobs.spawn(shared, def, spot, face_yaw(face), true);
            Done::Used
        }
        _ if n.ends_with("_boat") || n.ends_with("_raft") => {
            let chest = n.ends_with("_chest_boat");
            let wood = n.trim_end_matches("_chest_boat").trim_end_matches("_boat").trim_end_matches("_raft");
            let below = c.name(c.get([front[0], front[1] - 1, front[2]])).to_string();
            // 出る所は真ん中から 1.5 先・前が水ならその上の段・下が水なら少し沈めて
            // （BDS 1.26.70.3: 南向き y 120 で z = 面 + 1.0・知らせの高さ 121.375 / 121.3 = 足元 121.0 / 120.925。12/10 までは前のブロックの真ん中）
            let (bx, bz) = (at[0] + dir[0] * 1.5, at[2] + dir[2] * 1.5);
            let spot = if fname.ends_with("water") {
                [bx, front[1] as f32 + 1.0, bz]
            } else if c.is_air(fr) && below.ends_with("water") {
                [bx, front[1] as f32 + 0.925, bz]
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
        // 防具立ては置かずに落とす（BDS 1.26.70.3。Java は置く。12/10 までは置いていた）
        "armor_stand" => Done::Drop,
        _ if n.ends_with("_spawn_egg") => {
            let mob = n.trim_end_matches("_spawn_egg");
            let t = crate::game::mobs::tables();
            let Some(def) = crate::game::mobs::egg_def(mob) else { return Done::Drop };
            // 出る所は、体が前の面に接する所（面の真ん中から 幅の半分 だけ前。高さはディスペンサーの真ん中）。
            // BDS 1.26.70.3: 南向きで z = 面 + 幅/2（アレイ 0.175・牛 0.45・ラクダ 0.85）・y + 0.5。12/10 までは前のブロックの床の真ん中
            let (wd, ht, id) = (t.defs[def].width, t.defs[def].height, t.defs[def].id.clone());
            // 上向きは上の面の上・下向きは下の面から体の高さぶん下（牛: y 122 の上向きで 123.0・y 124 の下向きで 122.7）
            let k = 0.5 + wd / 2.0;
            let pos = if dir[1] > 0.0 {
                [at[0], at[1] + 0.5, at[2]]
            } else if dir[1] < 0.0 {
                [at[0], at[1] - 0.5 - ht, at[2]]
            } else if c.solid(front, 1) {
                // 前がふさがっていれば、その上（BDS 1.26.70.3: 前が石で牛が y + 1 に出た）
                [at[0] + dir[0] * k, front[1] as f32 + 1.0, at[2] + dir[2] * k]
            } else {
                [at[0] + dir[0] * k, at[1], at[2] + dir[2] * k]
            };
            // karo の entitySpawn（before）: 取消すると出さない（卵は減らない。script/kevents_dmg.rs）
            if crate::script::kevents_dmg::spawn_before(def, pos, crate::game::dim::current(), "SpawnEgg") {
                return Done::Fail;
            }
            crate::game::mobs::summon(ents, shared, def, pos, face_yaw(face), None);
            // 出た音は、出す所（前の面の外 0.7・0.2 下）の 目の高さ上（BDS: アレイ 120.3 + 0.51）。
            // 水の中へ出た魚は鳴らない（BDS 1.26.70.3: タラ・サケ。牛は水の中でも鳴る）
            let fish = matches!(id.as_str(), "minecraft:cod" | "minecraft:salmon" | "minecraft:tropicalfish" | "minecraft:pufferfish");
            if !(fish && fname.ends_with("water")) {
                let mouth = [at[0] + dir[0] * 0.7, at[1] + dir[1] * 0.7 - 0.2 + ht * 0.85, at[2] + dir[2] * 0.7];
                out.broadcast(sessions, &crate::game::mobs::mob_sound("spawn", mouth, &id), None);
            }
            Done::Used
        }
        "shears" => {
            // 前の羊などの毛を刈る（刈れる物がいなければ何もしない。バニラも落とさない）
            // 音は出す所で ent なし・カチッは前のブロックの真ん中（BDS 1.26.70.3: 羊・スノーゴーレム・ムーシュルーム・沼地のスケルトン・蜂の巣）
            let mouth = [at[0] + dir[0] * 0.7, at[1] + dir[1] * 0.7 - 0.2, at[2] + dir[2] * 0.7];
            // 蜜がいっぱいの巣: ハニカムを 3 つ落として 0 に戻す（音は block.beehive.shear）
            if matches!(fname.as_str(), "beehive" | "bee_nest") {
                if state::get_i(&shared.blocks, fr, "honey_level").unwrap_or(0) < 5 {
                    return Done::Nothing;
                }
                super::put(c, sessions, out, front, state::set(&shared.blocks, fr, &[("honey_level", V::I(0))]));
                if let Some(comb) = make(shared, "honeycomb", 0) {
                    for _ in 0..3 {
                        let q = [front[0] as f32 + 0.15 + rng.f32() * 0.7, front[1] as f32 + 0.5 + rng.f32() * 0.4, front[2] as f32 + 0.15 + rng.f32() * 0.7];
                        let v = [(rng.f32() - 0.5) * 0.2, 0.2, (rng.f32() - 0.5) * 0.2];
                        ents.spawn_item(shared, sessions, out, comb.clone(), q, v, 10);
                    }
                }
                out.broadcast(sessions, &sound_at("block.beehive.shear", mouth), None);
                return Done::WornAt(1, center(front));
            }
            let ids = mobs_at(ents, front);
            let hit = ids.into_iter().any(|rid| {
                crate::game::mobs::life::shear_mooshroom_at(ents, sessions, shared, out, rng, rid, Some(mouth))
                    || crate::game::mobs::more::shear_bogged(ents, sessions, shared, out, rid, mouth)
                    || crate::game::mobs::life::shear_at(ents, sessions, shared, out, rng, rid, Some(mouth))
            });
            if hit {
                Done::WornAt(1, center(front))
            } else {
                // 相手がいなければ煙だけ（BDS 1.26.70.3: 物も音も出ない。12/10 までは block.click.fail）
                Done::Nothing
            }
        }
        "brush" => {
            // 前の大人のアルマジロをこすって甲羅のかけらを落とす（耐久 16。手でこするのと同じ）。いなければ煙だけ（BDS 1.26.70.3）
            let hit = mobs_at(ents, front).into_iter().find(|rid| {
                ents.mobs.list.get(rid).is_some_and(|m| m.def().special == crate::game::mobs::newmob::Special::Armadillo && !m.is_baby())
            });
            let Some(rid) = hit else { return Done::Nothing };
            let pos = ents.mobs.list[&rid].center();
            if let Some(info) = shared.tables.by_name("minecraft:armadillo_scute") {
                let scute = Stack { id: info.id, meta: 0, count: 1, block_rid: 0, nbt: None, stack_id: 0 };
                ents.spawn_item(shared, sessions, out, scute, pos, [0.0, 0.2, 0.0], 10);
            }
            // 音は出す所で鳴る（BDS 1.26.70.3: mob.armadillo.brush が煙と同じ位置・ent なし）
            let mouth = [at[0] + dir[0] * 0.7, at[1] + dir[1] * 0.7 - 0.2, at[2] + dir[2] * 0.7];
            out.broadcast(sessions, &sound_at("mob.armadillo.brush", mouth), None);
            Done::Worn(16)
        }
        "saddle" => {
            // BDS 1.26.70.3: 豚は音が出す所で ent なし・ラクダは足元で ent つき。ストライダーには付けず落とす
            let mouth = [at[0] + dir[0] * 0.7, at[1] + dir[1] * 0.7 - 0.2, at[2] + dir[2] * 0.7];
            for rid in mobs_at(ents, front) {
                let Some(m) = ents.mobs.list.get_mut(&rid) else { continue };
                let id = m.def().id.clone();
                if id == "minecraft:strider" || !crate::game::mobs::life::saddle_quiet(m) {
                    continue;
                }
                let snd = if id == "minecraft:pig" { sound_at("saddle", mouth) } else { crate::game::mobs::said(m, "saddle", m.pos) };
                out.broadcast(sessions, &snd, None);
                return Done::Used;
            }
            Done::Drop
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
        // ハニカム: 前の銅に蝋を塗る（BDS 1.26.70.3: 2030 はブロックの中心・カチッは前のブロックの角。塗れなければ落とす）
        "honeycomb" => {
            let Some(w) = shared.world() else { return Done::Drop };
            let mut q = Queue::default();
            let mut tk = Tk::new(shared, w, sessions, out, ents, rng, &mut q, 0);
            let done = crate::game::ticking::copper::wax_at(&mut tk, front);
            tk.flush();
            if done {
                Done::UsedAt([front[0] as f32, front[1] as f32, front[2] as f32])
            } else {
                Done::Drop
            }
        }
        // 水入りの瓶: 前の土・粗い土・根付いた土を泥にする（BDS 1.26.70.3: 音 splash が出す所で・空の瓶が残る。草ブロック・石は落とす）
        "potion" if st.meta == 0 && matches!(fname.as_str(), "dirt" | "coarse_dirt" | "dirt_with_roots" | "rooted_dirt") => {
            let Some(mud) = state::of(&shared.blocks, "minecraft:mud", &[]) else { return Done::Drop };
            super::put(c, sessions, out, front, mud);
            let mouth = [at[0] + dir[0] * 0.7, at[1] + dir[1] * 0.7 - 0.2, at[2] + dir[2] * 0.7];
            out.broadcast(sessions, &sound_data("splash", mouth, 8388607), None);
            make(shared, "glass_bottle", 0).map(Done::Swap).unwrap_or(Done::Used)
        }
        // グロウストーン: 前のリスポーンアンカーにためる（BDS 1.26.70.3: 音はブロックの中心。いっぱいなら落とす）
        "glowstone" if fname == "respawn_anchor" => {
            let charge = state::get_i(&shared.blocks, fr, "respawn_anchor_charge").unwrap_or(0);
            if charge >= 4 {
                return Done::Drop;
            }
            super::put(c, sessions, out, front, state::set(&shared.blocks, fr, &[("respawn_anchor_charge", V::I(charge + 1))]));
            out.broadcast(sessions, &crate::game::mobs::mob_sound("respawn_anchor.charge", center(front), ""), None);
            Done::Used
        }
        // ハーネス: 前のハッピーガストに付ける（BDS 1.26.70.3: 音 armor.equip_generic もカチッも出す所で）
        _ if n.ends_with("_harness") => {
            let mouth = [at[0] + dir[0] * 0.7, at[1] + dir[1] * 0.7 - 0.2, at[2] + dir[2] * 0.7];
            for rid in mobs_at(ents, front) {
                if crate::game::mobs::more::harness(ents, shared, out, rid, st) {
                    out.broadcast(sessions, &sound_at("armor.equip_generic", mouth), None);
                    return Done::Used;
                }
            }
            Done::Drop
        }
        _ => {
            // 着せる・持たせる: 前の人・防具立て・装備を受け取るモブ。カチッは前のブロックの角（BDS 1.26.70.3）
            if equip(sessions, shared, ents, out, front, &full, st) {
                Done::UsedAt([front[0] as f32, front[1] as f32, front[2] as f32])
            } else {
                Done::Drop
            }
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
            let (w, h) = m.size();
            let w = w * 0.5;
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

/// 前のブロックにいる人・防具立て・装備を受け取るモブに着せる・持たせる（空いている場所だけ）
fn equip(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, ents: &mut Entities, out: &mut Outbox, front: P, name: &str, st: &Stack) -> bool {
    let mut one = st.clone();
    one.count = 1;
    one.stack_id = 0;
    if let Some(slot) = crate::game::mobs::armor_stand::slot_of(name, shared.tables.info(st.id)) {
        if equip_player(sessions, shared, front, slot, &one) {
            return true;
        }
    }
    for rid in mobs_at(ents, front) {
        let Some(m) = ents.mobs.list.get_mut(&rid) else { continue };
        if crate::game::mobs::gear::dispense_onto(m, one.clone(), &shared.tables, out) {
            return true;
        }
    }
    false
}

/// 前のブロックにいる人に着せる（空いている場所だけ）
fn equip_player(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, front: P, slot: usize, one: &Stack) -> bool {
    let inside = |pos: [f32; 3]| {
        (pos[0] - (front[0] as f32 + 0.5)).abs() < 0.8 && (pos[2] - (front[2] as f32 + 0.5)).abs() < 0.8 && pos[1] > front[1] as f32 - 1.8 && pos[1] < front[1] as f32 + 1.0
    };
    let dim = crate::game::dim::current();
    let who = sessions
        .iter()
        .find(|(_, s)| s.state == State::InGame && !s.dead && s.dim == dim && s.game_mode != 6 && inside([s.position[0], s.position[1] - 1.62, s.position[2]]) && s.inv.armor.get(slot).is_some_and(|x| x.is_none()))
        .map(|(&id, _)| id);
    if let Some(id) = who {
        let s = sessions.get_mut(&id).unwrap();
        let worn = s.worn();
        s.inv.set(crate::game::inventory::Inv::Armor, slot, Some(one.clone()));
        s.send_inventory(shared);
        s.events.push(Event::Equipment);
        // 着る音（素材ごと。高さは手で着るときと同じ）
        s.equip_sounds(&worn, &shared.tables);
        return true;
    }
    false
}
