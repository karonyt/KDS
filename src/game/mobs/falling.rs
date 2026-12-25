//! 落ちるブロック（minecraft:falling_block のエンティティ）: 砂・砂利・コンクリートパウダー・金床・ドラゴンの卵、
//! 支えを失って落ちる鍾乳石・つらら（blocks/speleothem.rs）。
//!
//! BDS 1.26.70.3 で撮ったもの（12/9。setblock で宙に砂を置いた）:
//! - ブロックが消えて AddActor（位置はブロックの真ん中 = y + 0.5、速さ (0, −0.0392, 0)）。metadata は フラグ 48・49、
//!   2（variant）= ブロックの番号、53・54 = 0.98。クライアントはこの番号のブロックを描く。
//! - 動きは 1 tick ごとに v = (v − 0.04) × 0.98 を足す（位置は毎 tick 届く）。
//! - 着地でエンティティが消え、その場所にブロックが置かれる。置けない所（たいまつ・ハーフの上など）ではアイテムになる。
//! - 鍾乳石・つららは 1 つずつ落ち、着地で LevelEvent 2021（かけら）・1064（音）とアイテム（置かれない）。
//!
//! 着地してブロックを置くのはブロックの tick（ticking/fall.rs の land_all）: 水の層・コンクリートパウダーが固まる・
//! 隣への知らせをそちらの道具でそろえるため、ここでは「着いた」を landed に積むだけ。
//! 当たる（金床・鍾乳石）: 着地のとき箱に重なっている人・モブへ min(⌈落ちた高さ − 1⌉ × 倍率, 上限)（Java の FallingBlockEntity）。
//! 止めるとき（main.rs）は finish_step と Ticker::settle で、落ちている途中の物を最後まで落としてから保存する。
//! 本体の入れ替えでは、引き継ぎのファイル（Entities::handoff_save）に入れて、次の本体で続きから落とす（to_nbt・resume）。

use super::*;

/// 当たったときのダメージ（1 ブロックあたり・上限・人の死因のキー・モブの cause）
#[derive(Clone, Copy)]
pub struct Hurt {
    pub per: f32,
    pub max: f32,
    pub key: &'static str,
    pub cause: &'static str,
}

impl Hurt {
    /// 金床: 1 ブロック 2・上限 40
    pub const ANVIL: Hurt = Hurt { per: 2.0, max: 40.0, key: "death.attack.anvil", cause: "anvil" };
    /// 鍾乳石・つららの先: ⌈落ちた高さ − 1⌉ × 6、上限 40（Java の setHurtsEntities。大きさは最低 6）
    pub const STALACTITE: Hurt = Hurt { per: 6.0, max: 40.0, key: "death.attack.stalactite", cause: "stalactite" };
}

pub struct Falling {
    pub rid: u64,
    /// 箱の底の中心
    pub pos: [f32; 3],
    pub vel: [f32; 3],
    pub block: u32,
    pub dim: i32,
    start_y: f32,
    hurt: Option<Hurt>,
    /// 鍾乳石・つらら: 着地で置かれずにアイテムになる
    speleothem: bool,
    age: u32,
    pub(super) viewers: HashSet<ConnId>,
    /// 前の本体から引き継いだ（あとから入ってくる人にも見せる）
    resumed: bool,
}

/// 着いた（ブロックの tick が置く）
pub struct Landed {
    pub dim: i32,
    pub cell: [i32; 3],
    pub block: u32,
    pub speleothem: bool,
    /// 落ちた高さ（切り上げ − 1。金床の傷みに使う）
    pub fell: i32,
}

const SIZE: f32 = 0.98;
/// 送る位置の高さのずれ（ブロックの真ん中）
const OFFSET: f32 = 0.5;

fn ty(w: &mut Writer, key: u32, t: u32) {
    w.varu32(key).varu32(t).u8(t as u8);
}

fn add_packet(f: &Falling) -> Vec<u8> {
    packet(13, |w| {
        w.vari64(f.rid as i64).varu64(f.rid).string("minecraft:falling_block");
        w.vec3([f.pos[0], f.pos[1] + OFFSET, f.pos[2]]).vec3(f.vel).f32(0.0).f32(0.0).f32(0.0).f32(0.0);
        w.varu32(0);
        w.varu32(7);
        // 0 = フラグ: 48 当たり判定・49 重力
        ty(w, 0, 7);
        w.vari64((1 << 48) | (1 << 49));
        ty(w, 1, 2);
        w.vari32(1);
        // 2 = variant: 描くブロックの番号
        ty(w, 2, 2);
        w.vari32(f.block as i32);
        ty(w, 38, 3);
        w.f32(1.0);
        ty(w, 53, 3);
        w.f32(SIZE);
        ty(w, 54, 3);
        w.f32(SIZE);
        ty(w, 92, 7);
        w.vari64(0);
        w.varu32(0).varu32(0);
        w.varu32(0);
        w.bool(false);
    })
}

/// ブロックの位置 p から落とし始める（ブロックを消すのは呼ぶ側）。今の次元で。
pub fn spawn(m: &mut Mobs, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, p: [i32; 3], block: u32, hurt: Option<Hurt>, speleothem: bool) -> u64 {
    let dim = crate::game::dim::current();
    let rid = shared.next_entity_id();
    let (cx, cz) = (p[0] >> 4, p[2] >> 4);
    let viewers: HashSet<ConnId> = sessions.iter().filter(|(_, o)| o.state == State::InGame && o.wants_chunk_in(dim, cx, cz)).map(|(&i, _)| i).collect();
    let mut f = Falling { rid, pos: [p[0] as f32 + 0.5, p[1] as f32, p[2] as f32 + 0.5], vel: [0.0, -0.0392, 0.0], block, dim, start_y: p[1] as f32, hurt, speleothem, age: 0, viewers, resumed: false };
    send_to(out, &f.viewers, &add_packet(&f));
    if !speleothem {
        // 落ち始めた tick にもう 1 回動く（BDS 1.26.70.3 12/25・bp/KaroFb1: 出た時の高さは 99.97、1 マス下に置かれるのは 6 tick 後。
        // 前は 7 tick 後）。下のマスは空いている（ticking/fall.rs の neighbour）。鍾乳石は測っていないので変えない
        f.pos[1] += f.vel[1];
        f.vel[1] = (f.vel[1] - 0.04) * 0.98;
    }
    crate::script::events::other_spawned(rid, "minecraft:falling_block", f.pos, dim);
    m.falling.insert(rid, f);
    rid
}

/// 入れ替えで次の本体へ渡す形。着いてまだ置かれていない物は、そのマスの中で落とし直す
/// （ハーフなど低い物の上に着いた分もそのマスで止まるように、いちばん高い 15/16 から）
pub fn to_nbt(m: &Mobs) -> Vec<Compound> {
    let one = |dim: i32, pos: [f32; 3], vel: [f32; 3], start_y: f32, block: u32, hurt: Option<Hurt>, speleothem: bool| {
        let mut c = in_flight_nbt("falling", dim, pos, vel);
        c.insert("StartY", Value::Float(start_y));
        c.insert("Block", Value::Int(block as i32));
        c.insert("Hurt", Value::String(hurt.map_or("", |h| h.cause).into()));
        c.insert("Speleothem", Value::Byte(speleothem as i8));
        c
    };
    let landed = m.falling_landed.iter().map(|l| one(l.dim, [l.cell[0] as f32 + 0.5, l.cell[1] as f32 + 0.9375, l.cell[2] as f32 + 0.5], [0.0, -0.0392, 0.0], (l.cell[1] + l.fell + 1) as f32, l.block, None, l.speleothem));
    m.falling.values().map(|f| one(f.dim, f.pos, f.vel, f.start_y, f.block, f.hurt, f.speleothem)).chain(landed).collect()
}

/// 前の本体で落ちている途中だった物を、続きから落とす（今の次元で）
pub fn resume(m: &mut Mobs, shared: &Shared, c: &Compound) -> bool {
    let f3 = crate::game::entities::nbt_f3;
    let (Some(pos), Some(vel), Some(block)) = (f3(c, "Pos"), f3(c, "Motion"), c.int("Block")) else { return false };
    let block = block as u32;
    if shared.blocks.by_hash(block).is_none() {
        return false;
    }
    let start_y = if let Some(Value::Float(y)) = c.get("StartY") { *y } else { pos[1] };
    let hurt = [Hurt::ANVIL, Hurt::STALACTITE].into_iter().find(|h| c.str("Hurt") == Some(h.cause));
    let rid = shared.next_entity_id();
    m.falling.insert(rid, Falling { rid, pos, vel, block, dim: crate::game::dim::current(), start_y, hurt, speleothem: c.int("Speleothem").unwrap_or(0) != 0, age: 0, viewers: HashSet::new(), resumed: true });
    true
}

/// 全部を 1 tick ぶん落とす。着いた・奈落へ落ちた・古すぎる物の番号を返す（列ごとに低い物から）。
/// BDS は 1 つずつ動かして、着いたらすぐ置くので、縦に続いて落ちる砂は重なる（1.26.70.3 の実測 12/24・bp/KaroStopF）。こちらは着いた物を
/// ブロックの tick でまとめて置くので、1 tick に 1 マスより速い物（約 18 マス以上落ちた物）は続けて同じマスに着き、2 つ目からアイテムになっていた。
/// 同じ tick に下で着いた物があれば、その上で次の tick まで待たせる
fn step(m: &mut Mobs, shared: &Shared) -> Vec<u64> {
    let Mobs { falling, terrain, terrain_x, buf, .. } = m;
    let mut order: Vec<([i32; 3], f32, u64)> = falling.values().map(|f| ([f.dim, f.pos[0].floor() as i32, f.pos[2].floor() as i32], f.pos[1], f.rid)).collect();
    order.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2)));
    let mut top: Option<([i32; 3], f32)> = None; // この列で、この tick に着いた（待っている）物の上の面
    let mut done = vec![];
    for (col, from, rid) in order {
        let Some(f) = falling.get_mut(&rid) else { continue };
        let _dim = crate::game::dim::enter(f.dim);
        let terrain = if f.dim == 0 { &mut *terrain } else { &mut terrain_x[crate::game::dim::idx(f.dim).max(1) - 1] };
        f.age += 1;
        // 出た tick の速さ（−0.0392）でまず動き、そのあと重さと抵抗
        let mv = physics::move_box(terrain, shared, f.pos, SIZE, SIZE, f.vel, buf, false);
        f.pos = mv.pos;
        // 横の速さはスクリプトの applyImpulse でだけ付く（BDS 1.26.70.3 12/23・bp/OpVa: 0.3 → 0.29 → 0.29 → 0.28）
        f.vel = [f.vel[0] * 0.98, (f.vel[1] - 0.04) * 0.98, f.vel[2] * 0.98];
        if let Some((_, y)) = top.filter(|t| t.0 == col && from >= t.1 && f.pos[1] < t.1) {
            f.pos[1] = y;
            top = Some((col, y + 1.0));
            continue;
        }
        if gone(f) {
            done.push(rid);
        } else if mv.on_ground {
            done.push(rid);
            top = Some((col, landed(f).cell[1] as f32 + 1.0));
        }
    }
    done
}

/// 奈落へ落ちた・いつまでも着かない（置かずに消す）
fn gone(f: &Falling) -> bool {
    crate::world::terrain_gen::in_void(f.pos[1] + OFFSET) || f.age > 1200
}

pub(super) fn tick(m: &mut Mobs, ents: &mut Entities, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox) {
    if m.falling.is_empty() {
        return;
    }
    // 入れ替えで引き継いだ物を、見える所へ来た人に見せる
    for f in m.falling.values_mut().filter(|f| f.resumed) {
        let _dim = crate::game::dim::enter(f.dim);
        for i in newcomers(sessions, &mut f.viewers, f.dim, f.pos) {
            out.push(i, add_packet(f));
        }
    }
    let done = step(m, shared);
    let landed_now: HashSet<u64> = done.iter().copied().collect();
    // たくさん落ちている間は、位置を間引いて送る（クライアントが間をつなぐ。1 個 1 個の番号でずらして、毎 tick 同じくらいの数にする）
    let every = match m.falling.len() {
        0..=200 => 1,
        201..=600 => 2,
        _ => 4,
    };
    for f in m.falling.values().filter(|f| !landed_now.contains(&f.rid) && (f.age as u64 + f.rid) % every == 0) {
        send_to(out, &f.viewers, &crate::proto::packets_cmd::move_actor_absolute(f.rid, [f.pos[0], f.pos[1] + OFFSET, f.pos[2]], 0));
    }
    for rid in done {
        // 着いた・置けずに物になった・奈落（BDS 1.26.70.3 12/23・bp/OpVd: どれも entityRemove の before・after が出る）
        lend_removing(m, ents, rid, false);
        let Some(f) = m.falling.remove(&rid) else { continue };
        send_to(out, &f.viewers, &pk::remove_actor(f.rid as i64));
        let _dim = crate::game::dim::enter(f.dim);
        if gone(&f) {
            continue;
        }
        // 当たる: 着いた箱に重なっている人・モブ
        if let Some(h) = f.hurt {
            let dmg = (((f.start_y - f.pos[1]).ceil() - 1.0).max(0.0) * h.per).floor().min(h.max);
            if dmg >= 1.0 {
                let (lo, hi) = ([f.pos[0] - 0.49, f.pos[1], f.pos[2] - 0.49], [f.pos[0] + 0.49, f.pos[1] + SIZE, f.pos[2] + 0.49]);
                for s in sessions.values_mut() {
                    if s.state != State::InGame || s.dim != f.dim || s.dead || matches!(s.game_mode, 1 | 6) {
                        continue;
                    }
                    let p = [s.position[0], s.position[1] - 1.62, s.position[2]];
                    if p[0] + 0.3 > lo[0] && p[0] - 0.3 < hi[0] && p[2] + 0.3 > lo[2] && p[2] - 0.3 < hi[2] && p[1] + 1.8 > lo[1] && p[1] < hi[1] {
                        crate::game::survival::hurt(s, shared, dmg, crate::game::survival::Source::new(h.key, true, true, false));
                    }
                }
                for mb in m.list.values_mut() {
                    // 乗り物・クリスタル・防具立ては傷まない（mobs::lifeless と同じ試験。防具立ては 6 のまま）
                    if mb.dim != f.dim || mb.dead.is_some() || super::lifeless(mb) || mb.stand.is_some() {
                        continue;
                    }
                    let (w, ht) = mb.size();
                    let w = w * 0.5;
                    if mb.pos[0] + w > lo[0] && mb.pos[0] - w < hi[0] && mb.pos[2] + w > lo[2] && mb.pos[2] - w < hi[2] && mb.pos[1] + ht > lo[1] && mb.pos[1] < hi[1] {
                        mb.hurt(dmg, &Hit { player: None, fire: false, from: None, kb: 0.0, cause: h.cause }, out);
                    }
                }
            }
        }
        m.falling_landed.push(landed(&f));
    }
}

/// 止めるとき: 落ちている途中の物を 1 tick ぶん落とす（着いた物は landed へ。置く・アイテムになるのは、ふだんと同じ ticking/fall.rs の
/// land_all＝Ticker::settle）。残りがあれば true。同じ所へ続けて落ちる物が重なるように、呼ぶ側は 1 tick ごとに置いてから次へ進む。
/// 止めるときなので、人やモブには当てない。
/// BDS はエンティティのまま保存して、次に起きたときに続きから落とすので、行き先は同じになる。
/// 前はここで空気のマスへ置いていて、ハーフ・たいまつのマスや水の中にある物は消え、水へ落ちる物は水の上に置かれていた
pub fn finish_step(m: &mut Mobs, shared: &Shared) -> bool {
    m.terrain.sync(shared.worlds.first());
    for (i, t) in m.terrain_x.iter_mut().enumerate() {
        t.sync(shared.worlds.get(i + 1));
    }
    for rid in step(m, shared) {
        let Some(f) = m.falling.remove(&rid) else { continue };
        let _dim = crate::game::dim::enter(f.dim);
        if !gone(&f) {
            m.falling_landed.push(landed(&f));
        }
    }
    !m.falling.is_empty()
}

/// 着いた物の、置く場所と落ちた高さ
fn landed(f: &Falling) -> Landed {
    Landed { dim: f.dim, cell: [f.pos[0].floor() as i32, (f.pos[1] + 0.05).floor() as i32, f.pos[2].floor() as i32], block: f.block, speleothem: f.speleothem, fell: ((f.start_y - f.pos[1]).ceil() as i32 - 1).max(0) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 縦に続いて速く落ちる物は、同じ tick に同じマスへ着かず、下が置かれるのを上で待つ
    #[test]
    fn a_falling_column_stacks() {
        let _ = crate::data::vanilla();
        let sh = Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap());
        let ground = sh.flat.iter().map(|x| x.0).max().unwrap();
        let sand = sh.blocks.default_of("minecraft:sand").unwrap().network_hash;
        let mut m = Mobs::default();
        for k in 0..3 {
            let rid = spawn(&mut m, &sh, &HashMap::new(), &mut Outbox::new(), [4, ground + 41 + k, 4], sand, None, false);
            m.falling.get_mut(&rid).unwrap().vel[1] = -1.9;
        }
        let mut done = vec![];
        while done.is_empty() {
            done = step(&mut m, &sh);
        }
        let mut y: Vec<(f32, bool)> = m.falling.values().map(|f| (f.pos[1] - (ground + 1) as f32, done.contains(&f.rid))).collect();
        y.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert_eq!(y, [(0.0, true), (1.0, false), (2.0, false)]);
    }

    /// 1 マス落ちて着くのは、落ち始めた tick から数えて 6 tick 後（BDS 1.26.70.3・bp/KaroFb1）
    #[test]
    fn one_block_takes_six_ticks() {
        let _ = crate::data::vanilla();
        let sh = Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap());
        let ground = sh.flat.iter().map(|x| x.0).max().unwrap();
        let sand = sh.blocks.default_of("minecraft:sand").unwrap().network_hash;
        let mut m = Mobs::default();
        spawn(&mut m, &sh, &HashMap::new(), &mut Outbox::new(), [4, ground + 2, 4], sand, None, false);
        let n = (1..20).find(|_| !step(&mut m, &sh).is_empty());
        assert_eq!(n, Some(6));
    }

    /// 引き継ぎのファイルを通しても、落ちている途中の物は同じ tick に同じ所へ同じ高さから着く
    #[test]
    fn falling_blocks_go_on_after_handoff() {
        let _ = crate::data::vanilla();
        let sh = Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap());
        let ground = sh.flat.iter().map(|x| x.0).max().unwrap();
        let anvil = sh.blocks.default_of("minecraft:anvil").unwrap().network_hash;
        let file = std::env::temp_dir().join(format!("karo-falling-{}.nbt", std::process::id()));
        let hand_over = |e: Entities| {
            assert_eq!(e.handoff_save(&file, &sh, true, &[]).unwrap(), 1);
            let mut n = Entities::default();
            assert_eq!(n.handoff_load(&file, &sh, &mut vec![]), 1);
            n
        };
        // (着いた tick, マス, 落ちた高さ)
        let land = |mut e: Entities, swap_at: Option<u32>| {
            for t in 0..400 {
                if swap_at == Some(t) {
                    e = hand_over(e);
                    assert_eq!(e.mobs.falling.values().next().unwrap().hurt.map(|h| h.cause), Some("anvil"));
                }
                let mut m = std::mem::take(&mut e.mobs);
                tick(&mut m, &mut e, &sh, &mut HashMap::new(), &mut Outbox::new());
                if let Some(l) = m.falling_landed.pop() {
                    assert_eq!((l.block, l.speleothem, l.dim), (anvil, false, 0));
                    return (t, l.cell, l.fell);
                }
                e.mobs = m;
            }
            panic!("着かない");
        };
        let start = || {
            let mut e = Entities::default();
            spawn(&mut e.mobs, &sh, &HashMap::new(), &mut Outbox::new(), [4, ground + 21, -8], anvil, Some(Hurt::ANVIL), false);
            e
        };
        let straight = land(start(), None);
        assert_eq!((straight.1, straight.2), ([4, ground + 1, -8], 19));
        for t in [0, 1, 9, straight.0] {
            assert_eq!(land(start(), Some(t)), straight, "{t} tick 目に入れ替え");
        }
        // 着いてまだ置かれていない物も、同じマスへ同じ高さで着く
        let mut e = Entities::default();
        e.mobs.falling_landed.push(Landed { dim: 0, cell: [4, ground + 1, -8], block: anvil, speleothem: false, fell: 19 });
        let again = land(hand_over(e), None);
        assert_eq!((again.1, again.2), ([4, ground + 1, -8], 19));
    }
}
