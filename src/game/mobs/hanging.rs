//! 壁や柵に掛かるエンティティ: 絵画（minecraft:painting）と首ひもの結び目（minecraft:leash_knot）。
//! モブの表（Mob）に入れ、Brain::Hang で考えない・動かない・落ちない。BDS 1.26.66 に合わせたこと:
//! - 絵画を見せるのは AddPainting（22: unique id・runtime id・位置・Direction・Title=種類の名前）。AddActor は使わない。
//!   位置は絵の箱の真ん中（壁から 1/32 手前）。Direction は 0 南・1 西・2 北・3 東（絵が向いている向き）。
//! - 置く: 壁の横の面をクリック（上・下の面は不可）。置ける大きさの中で、いちばん大きい面積のものからでたらめに選ぶ
//!   （Earth/Wind/Water/Fire は選ばない）。広がり方は anchor（クリックした面の外）から、幅は ceil(w/2)-1 だけ右へずらして左へ、
//!   高さは ceil(h/2)-1 だけ下げて上へ（PMMP と同じ。Earth の絵画 247 枚の位置と合う）。置けなければ物は減らない。
//! - 支え: 100 tick ごとに、後ろが全部当たりのあるブロック・絵の所が全部当たりのないブロック・ほかの絵と重ならないかを見て、
//!   だめなら壊れて落ちる（BDS は 1〜2 秒で壊れた）。
//! - 壊れる: 殴る（クリエイティブは物を落とさない）・爆発・矢など・/kill。LevelEvent 1041（音）と 2021（破片。oak_planks）、
//!   絵画のアイテムを落とす（doentitydrops）。
//! - 保存（チャンクの 0x32 → BDS へは actorprefix）: BDS 1.26.66 が書く形 {identifier, definitions:[], Pos, Rotation, Motion,
//!   Direction, Dir, Motif, Sitting, Tags, UniqueID}。Dir と Rotation は南北が逆（Direction 0 → Dir 2・Rotation 180、
//!   2 → Dir 0・Rotation 0、西 1 → 1・90、東 3 → 3・270）。Earth の絵画で確かめた。
//! - BDS で置いた絵画・結び目（globals の actorprefix + digp）は、チャンクを読むときに karo のものにする。
//!   取り込んだ StorageKey は <ワールド>/bds-actors-taken.txt に書き、karo-world export が元の actorprefix を消す（二重にしない）。
//! 首ひもの結び目:
//! - リードでつないだモブを連れて柵をクリック → 柵に結び目（無ければ作る）を出し、7 ブロック以内のつないだモブをそこへ付け替える。
//! - 結び目を殴る → 消えて、つないでいたモブのリードを落とす（クリエイティブは落とさない）。触る → つないでいたモブを自分につなぎ直す。
//! - つないでいるモブがいなくなる・柵が無くなると消える（音 leashknot.break）。置く音は leashknot.place。
//! - モブの保存の LeasherID = 結び目の UniqueID（結び目ごとのでたらめな数。読み直しても同じ）。

use super::*;
use crate::game::items::Stack;

pub struct Motive {
    pub id: &'static str,
    pub w: i32,
    pub h: i32,
    /// 置いたときに選ばれる（Earth・Wind・Water・Fire は選ばれない）
    pub random: bool,
}

const fn mo(id: &'static str, w: i32, h: i32) -> Motive {
    Motive { id, w, h, random: true }
}

/// 1.26.66 の絵の種類（BDS の Motif の名前。古いものは大文字で始まる）
pub const MOTIVES: &[Motive] = &[
    mo("Kebab", 1, 1),
    mo("Aztec", 1, 1),
    mo("Alban", 1, 1),
    mo("Aztec2", 1, 1),
    mo("Bomb", 1, 1),
    mo("Plant", 1, 1),
    mo("Wasteland", 1, 1),
    mo("meditative", 1, 1),
    mo("Wanderer", 1, 2),
    mo("Graham", 1, 2),
    mo("prairie_ride", 1, 2),
    mo("Pool", 2, 1),
    mo("Courbet", 2, 1),
    mo("Sunset", 2, 1),
    mo("Sea", 2, 1),
    mo("Creebet", 2, 1),
    mo("Match", 2, 2),
    mo("Bust", 2, 2),
    mo("Stage", 2, 2),
    mo("Void", 2, 2),
    mo("SkullAndRoses", 2, 2),
    mo("Wither", 2, 2),
    mo("baroque", 2, 2),
    mo("humble", 2, 2),
    Motive { id: "Earth", w: 2, h: 2, random: false },
    Motive { id: "Wind", w: 2, h: 2, random: false },
    Motive { id: "Water", w: 2, h: 2, random: false },
    Motive { id: "Fire", w: 2, h: 2, random: false },
    mo("bouquet", 3, 3),
    mo("cavebird", 3, 3),
    mo("cotan", 3, 3),
    mo("endboss", 3, 3),
    mo("fern", 3, 3),
    mo("owlemons", 3, 3),
    mo("sunflowers", 3, 3),
    mo("tides", 3, 3),
    mo("dennis", 3, 3),
    mo("backyard", 3, 4),
    mo("pond", 3, 4),
    mo("Fighters", 4, 2),
    mo("changing", 4, 2),
    mo("finding", 4, 2),
    mo("lowmist", 4, 2),
    mo("passage", 4, 2),
    mo("Skeleton", 4, 3),
    mo("DonkeyKong", 4, 3),
    mo("Pointer", 4, 4),
    mo("Pigscene", 4, 4),
    mo("BurningSkull", 4, 4),
    mo("unpacked", 4, 4),
    mo("orb", 4, 4),
];

pub fn motive_of(name: &str) -> Option<usize> {
    MOTIVES.iter().position(|m| m.id == name).or_else(|| MOTIVES.iter().position(|m| m.id.eq_ignore_ascii_case(name)))
}

#[derive(Clone, Debug)]
pub enum Hang {
    /// 絵画（種類・Direction）
    Painting { motive: usize, dir: u8 },
    /// 首ひもの結び目（保存する UniqueID = モブの LeasherID）
    Knot { key: i64 },
    /// クッション（1.26.70。色は Mob.variant。killed = /kill で消えた: 物も音も出さない）
    Cushion { killed: bool },
}

pub const CUSHION: &str = "minecraft:cushion";
/// クッションの支えを見る間隔（BDS 1.26.70.3: 出てから 4.3〜6.0 秒で壊れた。下のブロックを消す時刻を変えても、出てからの時間はほぼ同じ
/// = 出てから数える 100 tick ごとの見回り。12/10 の朝に「2 秒ほど」と見たのは、消すのが遅かっただけ）
const CUSHION_CHECK: u64 = 100;
/// Variant の順（BDS 1.26.70.3 で測った: 黒 0・赤 1・白 15 = 染料の番号）
const CUSHION_COLORS: [&str; 16] = ["black", "red", "green", "brown", "blue", "purple", "cyan", "light_gray", "gray", "pink", "lime", "yellow", "light_blue", "magenta", "orange", "white"];

/// クッションのアイテムの色（Variant）
pub fn cushion_variant(item: &str) -> Option<i32> {
    let c = item.trim_start_matches("minecraft:").strip_suffix("_cushion")?;
    CUSHION_COLORS.iter().position(|x| *x == c).map(|i| i as i32)
}

fn cushion_color(m: &Mob) -> &'static str {
    CUSHION_COLORS[m.variant.clamp(0, 15) as usize]
}

/// クッションの下に支えがあるか。BDS 1.26.70.3 で測った: 石・ガラス・葉・上付きハーフ・階段・柵・ソウルサンド・泥・ハチミツ・農地は残り、
/// 下付きハーフ・雪・カーペット・ランタン・エンドポータルの枠・空気は壊れる（= 当たりの箱の上の面が足もとまで届いているか。1/16 のすき間は残る）
/// クッションのいる所が、埋まると壊れるブロックか（見回りのときだけ見る）。
/// BDS 1.26.70.3 で 535 種を測った（16×16 に召喚して 1 つずつ置いた。tools/use-cmp/cushin.py）: 6 面とも固い不透明のブロック
/// （石・板・土・ソウルサンド・農地・土の道など 369 種）は壊れ、ガラス・葉・氷・グロウストーン・シーランタン・遮光ガラス・ビーコン・
/// チェスト・シュルカーボックス・ハチミツブロック・草花など 165 種は残る。光を通すのに壊れるのは、バリア・銅の格子・スポナー・ピストン・
/// スライムブロック・トライアルスポナー・保管庫。
fn cushion_smothered(shared: &Shared, pos: [f32; 3]) -> bool {
    let p = [pos[0].floor() as i32, (pos[1] + 0.01).floor() as i32, pos[2].floor() as i32];
    let h = block(shared, p);
    if h == shared.air {
        return false;
    }
    let name = shared.blocks.by_hash(h).map(|b| b.name.trim_start_matches("minecraft:")).unwrap_or("");
    if matches!(name, "glowstone" | "tinted_glass") {
        return false;
    }
    let Some(props) = shared.tables.blocks.get(&h) else { return true };
    if !props.solid.iter().all(|x| *x) {
        return false;
    }
    props.diffuse.is_none() || matches!(name, "barrier" | "mob_spawner" | "piston" | "sticky_piston" | "slime" | "trial_spawner" | "vault") || name.ends_with("copper_grate")
}

fn cushion_supported(shared: &Shared, pos: [f32; 3]) -> bool {
    let p = [pos[0].floor() as i32, (pos[1] - 0.01).floor() as i32, pos[2].floor() as i32];
    let h = block(shared, p);
    let need = pos[1] - p[1] as f32 - 0.07;
    shared.tables.boxes(h, shared.air).iter().any(|b| b[4] >= need)
}

/// クッションを置く（ブロックの上の面だけ。ride.rs の place_item から）。置いたら true。
pub fn place_cushion(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, pos: [i32; 3], face: u8, variant: i32, out: &mut Outbox) -> bool {
    let Some(s) = sessions.get(&id) else { return false };
    if face != 1 || !crate::game::players::may_edit(s, shared, [pos[0], pos[1] + 1, pos[2]]) {
        return false;
    }
    let at = [pos[0] as f32 + 0.5, pos[1] as f32 + 1.0, pos[2] as f32 + 0.5];
    // 同じ所にもうあれば置けない
    if ents.mobs.list.values().any(|x| x.dim == s.dim && x.dead.is_none() && x.def().id == CUSHION && (x.pos[0] - at[0]).abs() < 0.999 && (x.pos[2] - at[2]).abs() < 0.999 && (x.pos[1] - at[1]).abs() < 0.249) {
        return false;
    }
    let Some(def) = tables().find(CUSHION) else { return false };
    // 置いた人の方を向く（BDS: 向き 0 で置くと -180）
    let yaw = (s.yaw + 180.0).rem_euclid(360.0) - 360.0 * ((s.yaw + 180.0).rem_euclid(360.0) >= 180.0) as i32 as f32;
    let gm = s.game_mode;
    let rid = ents.mobs.spawn(shared, def, at, yaw, true);
    if let Some(m) = ents.mobs.list.get_mut(&rid) {
        m.variant = variant;
        m.meta_dirty = true;
    }
    out.broadcast(sessions, &mob_sound("spawn", at, CUSHION), None);
    if gm != 1 {
        super::life::use_held(sessions, shared, id, None, out);
    }
    if dbg() {
        eprintln!("置く: クッション {rid} {at:?} 色 {variant}");
    }
    true
}

/// 支えを見る間隔
const CHECK: u64 = 100;
/// 結び目へ付け替えるモブの範囲
const KNOT_RANGE: f32 = 7.0;

pub fn is_hang_id(id: &str) -> bool {
    id == "minecraft:painting" || id == "minecraft:leash_knot" || id == CUSHION
}

/// 絵が向いている向き（外向き）
fn normal(dir: u8) -> [i32; 3] {
    match dir & 3 {
        0 => [0, 0, 1],
        1 => [-1, 0, 0],
        2 => [0, 0, -1],
        _ => [1, 0, 0],
    }
}

/// 幅の伸びる向き（向きを反時計回りに 90 度。PMMP の Facing::rotateY(facing, false)）
fn along(dir: u8) -> [i32; 3] {
    match dir & 3 {
        2 => [-1, 0, 0], // 北 → 西
        1 => [0, 0, 1],  // 西 → 南
        0 => [1, 0, 0],  // 南 → 東
        _ => [0, 0, -1], // 東 → 北
    }
}

/// クリックした面 → Direction（上・下は None）
pub fn dir_of_face(face: u8) -> Option<u8> {
    match face {
        2 => Some(2),
        3 => Some(0),
        4 => Some(1),
        5 => Some(3),
        _ => None,
    }
}

/// BDS の Dir（南北が逆）と Rotation の向き
fn bds_dir(dir: u8) -> u8 {
    [2, 1, 0, 3][(dir & 3) as usize]
}
fn bds_rot(dir: u8) -> f32 {
    [180.0, 90.0, 0.0, 270.0][(dir & 3) as usize]
}

/// anchor から広げた絵の所のブロック
fn area_from_anchor(anchor: [i32; 3], dir: u8, w: i32, h: i32) -> Vec<[i32; 3]> {
    let r = along(dir);
    let hs = (w + 1) / 2 - 1;
    let vs = (h + 1) / 2 - 1;
    let start = [anchor[0] - r[0] * hs, anchor[1] - vs, anchor[2] - r[2] * hs];
    let mut v = Vec::with_capacity((w * h) as usize);
    for i in 0..w {
        for j in 0..h {
            v.push([start[0] + r[0] * i, start[1] + j, start[2] + r[2] * i]);
        }
    }
    v
}

/// 絵の所のブロックの真ん中から、位置（箱の真ん中・壁から 1/32）
fn center_of(area: &[[i32; 3]], dir: u8) -> [f32; 3] {
    let n = normal(dir);
    let k = area.len() as f32;
    let mut c = [0.0f32; 3];
    for b in area {
        for i in 0..3 {
            c[i] += b[i] as f32 + 0.5;
        }
    }
    [c[0] / k - n[0] as f32 * 15.0 / 32.0, c[1] / k - n[1] as f32 * 15.0 / 32.0, c[2] / k - n[2] as f32 * 15.0 / 32.0]
}

/// 位置・向き・大きさから、絵の所のブロック
fn area_of(pos: [f32; 3], dir: u8, w: i32, h: i32) -> Vec<[i32; 3]> {
    let n = normal(dir);
    let c = [pos[0] + n[0] as f32 * 15.0 / 32.0, pos[1], pos[2] + n[2] as f32 * 15.0 / 32.0];
    let r = along(dir);
    let axis = if r[0] != 0 { 0 } else { 2 };
    let other = 2 - axis;
    let s_h = (c[axis] - w as f32 / 2.0).round() as i32;
    let s_v = (c[1] - h as f32 / 2.0).round() as i32;
    let fixed = c[other].floor() as i32;
    let mut v = vec![];
    for i in 0..w {
        for j in 0..h {
            let mut b = [0; 3];
            b[axis] = s_h + i;
            b[1] = s_v + j;
            b[other] = fixed;
            v.push(b);
        }
    }
    v
}

fn block(shared: &Shared, p: [i32; 3]) -> u32 {
    shared.world().and_then(|w| w.block_at(p, &shared.blocks, shared.air, shared.fallback_block)).unwrap_or(shared.air)
}

fn solid(shared: &Shared, p: [i32; 3]) -> bool {
    !shared.tables.boxes(block(shared, p), shared.air).is_empty()
}

/// ほかの絵画が、その所のどれかに掛かっているか（skip は自分）
fn overlaps(m: &Mobs, dim: i32, area: &[[i32; 3]], skip: Option<u64>) -> bool {
    m.list.values().any(|o| {
        if Some(o.rid) == skip || o.dim != dim || o.dead.is_some() {
            return false;
        }
        let Some(Hang::Painting { motive, dir }) = o.hang.as_deref() else { return false };
        let mo = &MOTIVES[*motive];
        let a = area_of(o.pos, *dir, mo.w, mo.h);
        a.iter().any(|b| area.contains(b))
    })
}

/// その所に掛けられるか
fn fits(m: &Mobs, shared: &Shared, dim: i32, area: &[[i32; 3]], dir: u8, skip: Option<u64>) -> bool {
    let n = normal(dir);
    area.iter().all(|b| !solid(shared, *b) && solid(shared, [b[0] - n[0], b[1] - n[1], b[2] - n[2]])) && !overlaps(m, dim, area, skip)
}

/// 絵画を置く（ride::place_item から。物を減らすのは呼んだ側）。置いたら true。
pub fn place_painting(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, pos: [i32; 3], face: u8, out: &mut Outbox) -> bool {
    let Some(dir) = dir_of_face(face) else { return false };
    let Some(s) = sessions.get(&id) else { return false };
    let anchor = crate::game::blocks::place::side(pos, face);
    if !crate::game::players::may_edit(s, shared, anchor) {
        return false;
    }
    let dim = s.dim;
    let m = &mut ents.mobs;
    let mut best: Vec<(usize, Vec<[i32; 3]>)> = vec![];
    let mut best_area = 0;
    for (i, mo) in MOTIVES.iter().enumerate() {
        if !mo.random || mo.w * mo.h < best_area {
            continue;
        }
        let area = area_from_anchor(anchor, dir, mo.w, mo.h);
        if !fits(m, shared, dim, &area, dir, None) {
            continue;
        }
        if mo.w * mo.h > best_area {
            best_area = mo.w * mo.h;
            best.clear();
        }
        best.push((i, area));
    }
    if best.is_empty() {
        if dbg() {
            eprintln!("絵画: {pos:?} 面 {face} には掛けられない");
        }
        return false;
    }
    let k = (m.rng.next() as usize) % best.len();
    let (motive, area) = best.swap_remove(k);
    let at = center_of(&area, dir);
    let Some(def) = tables().find("minecraft:painting") else { return false };
    let rid = m.spawn(shared, def, at, bds_rot(dir), true);
    if let Some(x) = m.list.get_mut(&rid) {
        x.hang = Some(Box::new(Hang::Painting { motive, dir }));
        x.ai.next_think = (m.tick + rid) % CHECK;
    }
    // 掛けた音（ItemFramePlace と同じ。BDS の物を使う操作は gt-join から試せず、確かめていない）
    let _d = crate::game::dim::enter(dim);
    out.broadcast(sessions, &pk::level_event(1042, at, 0), None);
    if dbg() {
        eprintln!("絵画: {} を {at:?} 向き {dir} に掛けた（候補 {} 個）", MOTIVES[motive].id, best.len() + 1);
    }
    true
}

/// AddPainting（22）
pub fn add_painting(m: &Mob, motive: usize, dir: u8) -> Vec<u8> {
    packet(22, |w| {
        w.vari64(m.rid as i64).varu64(m.rid).vec3(m.pos).vari32(dir as i32).string(MOTIVES[motive].id);
    })
}

/// 見せる（mobs::tick の見せる処理・Mob::add_packet から）。絵画は AddPainting、結び目は AddActor のまま。
pub fn add_packet(m: &Mob) -> Option<Vec<u8>> {
    match m.hang.as_deref()? {
        Hang::Painting { motive, dir } => Some(add_painting(m, *motive, *dir)),
        Hang::Knot { .. } | Hang::Cushion { .. } => None,
    }
}

fn planks_hash(shared: &Shared) -> u32 {
    static H: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *H.get_or_init(|| shared.blocks.default_of("minecraft:oak_planks").map(|b| b.network_hash).unwrap_or(0))
}

/// 壊れた（音・破片）。落とす物を返す（落とすのは呼んだ側）。消すのは dead（次の tick）。
fn broke(m: &mut Mob, shared: &Shared, out: &mut Outbox, drop_item: bool) -> Option<(Stack, [f32; 3])> {
    m.dead = Some(19); // 次の tick で消える（倒れる動きは出さない）
    match m.hang.as_deref() {
        Some(Hang::Painting { .. }) => {
            send_to(out, &m.viewers, &pk::level_event(1041, m.pos, 0));
            send_to(out, &m.viewers, &pk::level_event(2021, m.pos, planks_hash(shared) as i32));
            if drop_item && shared.body.gamerules.bool("doentitydrops") {
                if let Some(info) = shared.tables.by_name("minecraft:painting") {
                    return Some((Stack { id: info.id, meta: 0, count: 1, block_rid: 0, nbt: None, stack_id: 0 }, m.pos));
                }
            }
        }
        Some(Hang::Knot { .. }) => {
            send_to(out, &m.viewers, &mob_sound("leashknot.break", m.pos, ""));
        }
        // クッション: /kill は何も出さずに消える。ほかは、色の羊毛のかけら（2021）・death の音・クッションのアイテム（BDS 1.26.70.3）
        Some(Hang::Cushion { killed: true }) => {}
        Some(Hang::Cushion { killed: false }) => {
            let color = cushion_color(m);
            let wool = shared.blocks.default_of(&format!("minecraft:{color}_wool")).map(|b| b.network_hash).unwrap_or(0);
            let mid = [m.pos[0], m.pos[1] + 0.1245, m.pos[2]];
            send_to(out, &m.viewers, &pk::level_event(2021, mid, wool as i32));
            send_to(out, &m.viewers, &said(m, "death", mid));
            if drop_item && shared.body.gamerules.bool("doentitydrops") {
                if let Some(info) = shared.tables.by_name(&format!("minecraft:{color}_cushion")) {
                    return Some((Stack { id: info.id, meta: 0, count: 1, block_rid: 0, nbt: None, stack_id: 0 }, [m.pos[0], m.pos[1] + 0.125, m.pos[2]]));
                }
            }
        }
        None => {}
    }
    None
}

fn drop_at(ents: &mut Entities, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, d: Option<(Stack, [f32; 3])>) {
    if let Some((st, p)) = d {
        let v = [(rng.f32() - 0.5) * 0.2, 0.2, (rng.f32() - 0.5) * 0.2];
        ents.spawn_item(shared, sessions, out, st, p, v, 10);
    }
}

/// 体力が 0 になった（爆発・矢・/kill）。mobs::on_death から（m は ents の外）。
pub fn on_death(m: &mut Mob, shared: &Shared, ents: &mut Entities, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng) {
    let by_creative = m.last_player_hit.is_some_and(|(p, at, _)| m.age <= at + 1 && sessions.get(&p).is_some_and(|s| s.game_mode == 1));
    let d = broke(m, shared, out, !by_creative);
    drop_at(ents, shared, sessions, out, rng, d);
    if dbg() {
        eprintln!("掛かる物: {} {} が壊れた", m.def().id, m.rid);
    }
}

/// 傷を受けた: 絵画・結び目は 1 回で壊れる（火・溶岩・落下・魔法では壊れない）。Mob::hurt_inner から。
pub fn hurt(m: &mut Mob, hit: &Hit) -> f32 {
    // クッションはどんな傷でも壊れる（BDS 1.26.70.3: /damage 1 で壊れた。溶岩も）
    let cushion = matches!(m.hang.as_deref(), Some(Hang::Cushion { .. }));
    if !cushion && (hit.fire || matches!(hit.cause, "fall" | "lava" | "fire_tick" | "magic" | "drowning" | "suffocation" | "void")) {
        return 0.0;
    }
    if let Some((p, looting)) = hit.player {
        m.last_player_hit = Some((p, m.age, looting));
    }
    m.health = 0.0;
    1.0
}

/// プレイヤーが殴った（届く距離・may_edit はここで見る）。
pub fn attack(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, attacker: ConnId, target: u64, out: &mut Outbox, rng: &mut Rng) {
    let Some(a) = sessions.get(&attacker) else { return };
    let creative = a.game_mode == 1;
    let eye = a.position;
    let Some(m) = ents.mobs.list.get(&target) else { return };
    if m.dead.is_some() {
        return;
    }
    let d2: f32 = (0..3).map(|i| (eye[i] - m.pos[i]).powi(2)).sum();
    if d2 > if creative { 10.0f32 * 10.0 } else { 8.0 * 8.0 } {
        return;
    }
    let bp = [m.pos[0].floor() as i32, m.pos[1].floor() as i32, m.pos[2].floor() as i32];
    if !crate::game::players::may_edit(a, shared, bp) {
        if dbg() {
            eprintln!("掛かる物: {} は {target} を壊せない（権限・保護）", a.identity.display_name);
        }
        return;
    }
    let who = a.identity.display_name.clone();
    if matches!(m.hang.as_deref(), Some(Hang::Knot { .. })) {
        release_knot(ents, sessions, shared, target, !creative, out);
    }
    let m = ents.mobs.list.get_mut(&target).unwrap();
    let d = broke(m, shared, out, !creative);
    drop_at(ents, shared, sessions, out, rng, d);
    if dbg() {
        eprintln!("掛かる物: {who} が {target} を壊した");
    }
}

// ---- 首ひもの結び目 ----

fn is_fence(shared: &Shared, p: [i32; 3]) -> bool {
    let n = shared.blocks.by_hash(block(shared, p)).map(|b| b.name.as_str()).unwrap_or("");
    n.ends_with("_fence")
}

fn knot_at(m: &Mobs, dim: i32, p: [i32; 3]) -> Option<u64> {
    m.list
        .values()
        .find(|o| o.dim == dim && o.dead.is_none() && matches!(o.hang.as_deref(), Some(Hang::Knot { .. })) && [o.pos[0].floor() as i32, o.pos[1].floor() as i32, o.pos[2].floor() as i32] == p)
        .map(|o| o.rid)
}

/// 結び目の番号（保存の UniqueID・LeasherID。BDS の UniqueID と重ならないよう、負の大きな数）
pub fn new_key(rng: &mut Rng) -> i64 {
    -((rng.next() as i64 & 0x3fff_ffff_ffff) | 0x4000_0000_0000)
}

/// 柵に結び目を出す（位置は BDS の /summon と同じ柵の真ん中・足元。番号は spawn_ex が付ける）
fn spawn_knot(m: &mut Mobs, shared: &Shared, p: [i32; 3]) -> Option<u64> {
    let def = tables().find("minecraft:leash_knot")?;
    let at = [p[0] as f32 + 0.5, p[1] as f32, p[2] as f32 + 0.5];
    Some(m.spawn(shared, def, at, 0.0, true))
}

/// リードでつないだモブを連れて柵をクリックした（blocks::use_on から）。結んだら true。
pub fn tie_to_fence(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, pos: [i32; 3], out: &mut Outbox) -> bool {
    if !is_fence(shared, pos) {
        return false;
    }
    let Some(s) = sessions.get(&id) else { return false };
    let feet = [s.position[0], s.position[1] - 1.62, s.position[2]];
    let dim = s.dim;
    if !crate::game::players::may_edit(s, shared, pos) {
        return false;
    }
    let m = &mut ents.mobs;
    let mine: Vec<u64> = m
        .list
        .values()
        .filter(|x| x.dim == dim && x.dead.is_none() && x.leash.is_some_and(|l| l.0 == id) && (0..3).map(|i| (x.pos[i] - feet[i]).powi(2)).sum::<f32>() <= KNOT_RANGE * KNOT_RANGE)
        .map(|x| x.rid)
        .collect();
    if mine.is_empty() {
        return false;
    }
    let (knot, new) = match knot_at(m, dim, pos) {
        Some(k) => (k, false),
        None => {
            let _d = crate::game::dim::enter(dim);
            match spawn_knot(m, shared, pos) {
                Some(k) => (k, true),
                None => return false,
            }
        }
    };
    for rid in &mine {
        let x = m.list.get_mut(rid).unwrap();
        x.leash = None;
        x.knot = Some(knot);
        x.meta_dirty = true;
    }
    let at = m.list[&knot].pos;
    let _d = crate::game::dim::enter(dim);
    out.broadcast(sessions, &mob_sound("leashknot.place", at, ""), None);
    if dbg() {
        eprintln!("結び目: {} 体を {pos:?} に結んだ（結び目 {knot}{}）", mine.len(), if new { " 新しく" } else { "" });
    }
    true
}

/// 結び目につないでいたモブを外す（drop ならリードを落とす）
pub fn release_knot(ents: &mut Entities, sessions: &HashMap<ConnId, Session>, shared: &Shared, knot: u64, drop: bool, out: &mut Outbox) {
    for c in release_in(&mut ents.mobs, knot, out) {
        if drop {
            super::life::drop_lead(ents, shared, sessions, out, c);
        }
    }
}

/// 結び目のモブを外し、リードを落とす所を返す
fn release_in(m: &mut Mobs, knot: u64, out: &mut Outbox) -> Vec<[f32; 3]> {
    let mut at = vec![];
    for x in m.list.values_mut().filter(|x| x.knot == Some(knot)) {
        let c = x.center();
        if super::life::unleash(x, out) {
            at.push(c);
        }
    }
    at
}

/// 触った（mobs::player_interact から）。何かしたら true。
pub fn interact(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, target: u64, out: &mut Outbox) -> bool {
    let Some(m) = ents.mobs.list.get(&target) else { return false };
    if !matches!(m.hang.as_deref(), Some(Hang::Knot { .. })) || m.dead.is_some() {
        return m.hang.is_some();
    }
    let p = [m.pos[0].floor() as i32, m.pos[1].floor() as i32, m.pos[2].floor() as i32];
    // つないで連れているモブがいれば、この結び目へ
    if tie_to_fence(ents, sessions, shared, id, p, out) {
        return true;
    }
    let Some(s) = sessions.get(&id) else { return false };
    if !crate::game::players::may_edit(s, shared, p) {
        return false;
    }
    let uid = s.runtime_id;
    // 結び目のモブを自分につなぎ直し、結び目を消す
    let tied: Vec<u64> = ents.mobs.list.values().filter(|x| x.knot == Some(target)).map(|x| x.rid).collect();
    for rid in &tied {
        let x = ents.mobs.list.get_mut(rid).unwrap();
        x.knot = None;
        x.leash = Some((id, uid));
        x.meta_dirty = true;
    }
    let m = ents.mobs.list.get_mut(&target).unwrap();
    broke(m, shared, out, false);
    if dbg() {
        eprintln!("結び目: {} 体を {id} につなぎ直した", tied.len());
    }
    true
}

// ---- 毎 tick（mobs::tick から） ----

pub fn tick(m: &mut Mobs, shared: &Shared, ents: &mut Entities, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng) {
    let now = m.tick;
    // 支え（100 tick ごと。番号でずらす）・結び目の空き
    // クッションは出た tick にも見る（BDS: 支えの無い所に置く・召喚するとその場で壊れる）
    let due = |x: &Mob| match x.hang.as_deref() {
        // （出た次の tick = 見ている人に出してから。かけらと音が届くように）
        Some(Hang::Cushion { .. }) => x.age == 2 || x.age % CUSHION_CHECK == 0,
        Some(_) => (now + x.rid) % CHECK == 0,
        None => false,
    };
    let ids: Vec<u64> = m.list.values().filter(|x| x.dead.is_none() && due(x)).map(|x| x.rid).collect();
    for rid in ids {
        let x = &m.list[&rid];
        let dim = x.dim;
        let _d = crate::game::dim::enter(dim);
        let ok = match x.hang.as_deref().unwrap() {
            Hang::Painting { motive, dir } => {
                let mo = &MOTIVES[*motive];
                let area = area_of(x.pos, *dir, mo.w, mo.h);
                fits(m, shared, dim, &area, *dir, Some(rid))
            }
            Hang::Knot { key } => {
                let p = [x.pos[0].floor() as i32, x.pos[1].floor() as i32, x.pos[2].floor() as i32];
                is_fence(shared, p) && (x.age < 200 || m.list.values().any(|o| o.knot == Some(rid) || o.knot_wait == Some(*key)) || !m.around_loaded(dim, x.chunk()))
            }
            Hang::Cushion { .. } => cushion_supported(shared, x.pos) && !(x.age > 2 && cushion_smothered(shared, x.pos)),
        };
        if !ok {
            let knot = matches!(x.hang.as_deref(), Some(Hang::Knot { .. }));
            if knot {
                for c in release_in(m, rid, out) {
                    super::life::drop_lead(ents, shared, sessions, out, c);
                }
            }
            let x = m.list.get_mut(&rid).unwrap();
            let d = broke(x, shared, out, true);
            drop_at(ents, shared, sessions, out, rng, d);
            if dbg() {
                eprintln!("掛かる物: {rid} の支えが無くなった");
            }
        }
    }
    // 読み直したモブを結び目へ（LeasherID）
    if now % 20 == 0 {
        let waiting: Vec<(u64, i64)> = m.list.values().filter_map(|x| x.knot_wait.map(|k| (x.rid, k))).collect();
        for (rid, key) in waiting {
            let found = m.knot_keys.get(&key).copied().filter(|k| m.list.get(k).is_some_and(|o| o.dead.is_none()));
            let around = m.around_loaded(m.list[&rid].dim, m.list[&rid].chunk());
            let x = m.list.get_mut(&rid).unwrap();
            if let Some(k) = found {
                x.knot = Some(k);
                x.knot_wait = None;
                x.meta_dirty = true;
            } else if x.age > 400 && around {
                // まわりを全部読んでも結び目が来ない: リードを落とす
                x.knot_wait = None;
                let c = x.center();
                super::life::drop_lead(ents, shared, sessions, out, c);
            }
        }
    }
    // 結び目へ引く（4 より離れたら歩く。切れる長さは人が持つときと同じ: life::break_distance）。
    // ハッピーガストは 8 まで好きに漂い、上へも引く（BDS 1.26.70.3 12/22: エンドで 200 秒、4 体とも結び目から 7.8〜8.1 まで・切れない。
    // 前は 4 より離れると横だけ引き、真上へは止まらずに 10 で切れていた。資源3「リードが勝手に切れる」）
    if now % 5 == 0 {
        let tied: Vec<(u64, u64)> = m.list.values().filter_map(|x| x.knot.map(|k| (x.rid, k))).collect();
        for (rid, k) in tied {
            let kp = m.list.get(&k).filter(|o| o.dead.is_none()).map(|o| o.pos);
            let x = m.list.get_mut(&rid).unwrap();
            let Some(kp) = kp else {
                let c = x.center();
                if super::life::unleash(x, out) {
                    super::life::drop_lead(ents, shared, sessions, out, c);
                }
                continue;
            };
            let d2: f32 = (0..3).map(|i| (kp[i] - x.pos[i]).powi(2)).sum();
            let flies = x.def().flies;
            let slack = if x.def().id == "minecraft:happy_ghast" { 8.0f32 } else { 4.0 };
            if super::life::knot_span(x, kp) > super::life::break_distance(x) {
                let c = x.center();
                if super::life::unleash(x, out) {
                    super::life::drop_lead(ents, shared, sessions, out, c);
                }
            } else if d2 > slack * slack && x.rider.is_none() {
                let (dx, dy, dz) = (kp[0] - x.pos[0], if flies { kp[1] - x.pos[1] } else { 0.0 }, kp[2] - x.pos[2]);
                let l = (dx * dx + dy * dy + dz * dz).sqrt().max(0.01);
                x.vel[0] = dx / l * 0.25;
                x.vel[2] = dz / l * 0.25;
                if flies {
                    x.vel[1] = dy / l * 0.25;
                }
                // 飛ぶものは引き戻すだけ（行き先にすると結び目まで飛んでいく）
                x.ai.goal = (!flies).then_some(([kp[0], x.pos[1], kp[2]], 1.2));
            }
        }
    }
}

// ---- 保存 ----

fn f3v(v: [f32; 3]) -> Value {
    Value::List(5, v.iter().map(|&x| Value::Float(x)).collect())
}

/// BDS 1.26.66 と同じ形の NBT
pub fn save(m: &Mob, h: &Hang, tags: &[String]) -> Compound {
    let mut c = Compound::default();
    c.insert("identifier", Value::String(m.def().id.clone()));
    c.insert("definitions", Value::List(8, vec![]));
    c.insert("Pos", f3v(m.pos));
    match h {
        Hang::Painting { motive, dir } => {
            c.insert("Rotation", Value::List(5, vec![Value::Float(bds_rot(*dir)), Value::Float(0.0)]));
            c.insert("Motion", f3v([0.0; 3]));
            c.insert("Direction", Value::Byte(*dir as i8));
            c.insert("Dir", Value::Byte(bds_dir(*dir) as i8));
            c.insert("Motif", Value::String(MOTIVES[*motive].id.to_string()));
            c.insert("UniqueID", Value::Long(m.rid as i64));
        }
        Hang::Knot { key } => {
            c.insert("Rotation", Value::List(5, vec![Value::Float(0.0), Value::Float(0.0)]));
            c.insert("Motion", f3v([0.0; 3]));
            c.insert("UniqueID", Value::Long(*key));
        }
        Hang::Cushion { .. } => {
            c.insert("Rotation", Value::List(5, vec![Value::Float(m.yaw), Value::Float(0.0)]));
            c.insert("Motion", f3v([0.0; 3]));
            c.insert("Variant", Value::Int(m.variant));
            c.insert("UniqueID", Value::Long(m.rid as i64));
        }
    }
    c.insert("Sitting", Value::Byte(0));
    c.insert("Tags", Value::List(8, tags.iter().map(|t| Value::String(t.clone())).collect()));
    c
}

fn floats(c: &Compound, k: &str) -> Option<Vec<f32>> {
    match c.get(k) {
        Some(Value::List(_, l)) => Some(l.iter().filter_map(|v| if let Value::Float(f) = v { Some(*f) } else { None }).collect()),
        _ => None,
    }
}

/// 構造物で回したとき: 絵の向きの欄を yaw に合わせる
pub fn turn(c: &mut Compound, yaw: f32) {
    if c.str("identifier") == Some("minecraft:painting") {
        if let Some(d) = (0..4u8).find(|&d| (bds_rot(d) - yaw).rem_euclid(360.0) < 1.0 || (bds_rot(d) - yaw).rem_euclid(360.0) > 359.0) {
            c.insert("Direction", Value::Byte(d as i8));
            c.insert("Dir", Value::Byte(bds_dir(d) as i8));
        }
    }
}

/// 保存から出す（karo の 0x32 と、BDS の actorprefix の両方）。出したら rid。
pub fn load(m: &mut Mobs, shared: &Shared, c: &Compound) -> Option<u64> {
    let id = c.str("identifier")?;
    let p = floats(c, "Pos").filter(|p| p.len() == 3)?;
    let pos = [p[0], p[1], p[2]];
    let rid = match id {
        "minecraft:painting" => {
            let motive = motive_of(c.str("Motif").or_else(|| c.str("Motive")).unwrap_or("Kebab")).unwrap_or(0);
            let dir = c.int("Direction").unwrap_or(0).clamp(0, 3) as u8;
            let def = tables().find(id)?;
            let rid = m.spawn_ex(shared, def, pos, bds_rot(dir), true, None);
            m.list.get_mut(&rid)?.hang = Some(Box::new(Hang::Painting { motive, dir }));
            rid
        }
        "minecraft:leash_knot" => {
            let def = tables().find(id)?;
            let rid = m.spawn_ex(shared, def, pos, 0.0, true, None);
            // 保存の UniqueID を結び目の番号に（モブの LeasherID が指す）
            if let Some(key) = c.int("UniqueID").filter(|&k| k != 0 && k != -1) {
                if let Some(Hang::Knot { key: old }) = m.list.get(&rid)?.hang.as_deref() {
                    m.knot_keys.remove(old);
                }
                m.list.get_mut(&rid)?.hang = Some(Box::new(Hang::Knot { key }));
                m.knot_keys.insert(key, rid);
            }
            rid
        }
        CUSHION => {
            let def = tables().find(id)?;
            let yaw = floats(c, "Rotation").and_then(|r| r.first().copied()).unwrap_or(0.0);
            let rid = m.spawn_ex(shared, def, pos, yaw, true, None);
            let x = m.list.get_mut(&rid)?;
            x.variant = c.int("Variant").unwrap_or(15).clamp(0, 15) as i32;
            // 読み直したときは、出た tick の支えの点検をしない（チャンクがまだ読めていないことがある）
            x.age = 3;
            rid
        }
        _ => return None,
    };
    if let Some(Value::List(_, tags)) = c.get("Tags") {
        let t: Vec<String> = tags.iter().filter_map(|v| if let Value::String(s) = v { Some(s.clone()) } else { None }).collect();
        if !t.is_empty() {
            shared.ws.entity_tags.lock().unwrap().insert(rid, t);
        }
    }
    Some(rid)
}

// ---- BDS のワールドにあるエンティティ（globals の actorprefix）----
// 12/8: 前は絵画・結び目だけを取り込んでいた。BDS から替えたワールドの牛・狼・猫・馬・村人・防具立て・名前つきのモブは
// karo の中に出てこなかった（export では残る）。今は karo が知っている種類（tables）は全部取り込む。
// 絵画・結び目は hanging::load、ほかは Mobs::load_chunk の 0x32 と同じ読み方（BDS の NBT と同じ欄の名前）。
// 落ちている物・経験値（minecraft:item / xp_orb）は karo ではモブでないので取り込まない（BDS の記録のまま残る）。

/// まだ karo のものにしていない BDS のエンティティ（次元, チャンク x, z → (StorageKey の 16 進, NBT)）
#[derive(Default)]
pub struct Bds {
    loaded: bool,
    pending: HashMap<(i32, i32, i32), Packed>,
    /// 取り込んだ StorageKey（16 進）。止めるとき・保存のときに bds-actors-taken.txt へ
    taken: Vec<String>,
    taken_written: usize,
    /// 別のスレッドで読んでいる途中（preload）
    job: Option<std::thread::JoinHandle<Scanned>>,
    /// 読み終わる前に読み込んだチャンク（次元, x, z）。読み終えたら Mobs::late_bds が取り込む
    waiting: Vec<(i32, i32, i32)>,
}

pub const TAKEN_FILE: &str = "bds-actors-taken.txt";

/// BDS の actorprefix から取り込む種類（絵画・結び目のほか）: karo のモブの表にあるもの。落ちている物・経験値・プレイヤーは除く
fn takes_bds(id: &str) -> bool {
    // 刺さったトライデント・矢も（arrows.rs が読み戻す。12/13 まで BDS の記録に残したまま KDS では出していなかった）
    // 落とし物（minecraft:item）も（load_chunk が Entities::items へ出す。12/18 #1577 まで BDS の記録の落とし物は出していなかった）
    id == super::ITEM_ID || super::arrows::is_saved_id(id) || (!matches!(id, "minecraft:xp_orb" | "minecraft:player") && super::tables().find(id).is_some())
}

fn world_root(shared: &Shared) -> Option<std::path::PathBuf> {
    shared.world()?;
    shared.players_dir.parent().map(|p| p.to_path_buf())
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// まだ取り込んでいない BDS のエンティティ 1 チャンク分。NBT は広げずに、生のバイトを deflate で縮めて持つ（読むときに広げる）。
/// 12/20: 資源3 の globals.kwg には BDS の落とし物（minecraft:item）が 120 万個あり、#1577（12/18）から全部を Compound に
/// 広げて持っていたので、人がいなくても起動だけで 5〜6 GB になっていた（生の NBT は 1.1 GB、縮めると 1 割ほど）。
/// 1 件の形: StorageKey 8 バイト・NBT の長さ u32 LE・NBT（リトルエンディアン）
#[derive(Default)]
pub struct Packed {
    segs: Vec<Vec<u8>>,
    raw: Vec<u8>,
}

impl Packed {
    fn push(&mut self, sk: &[u8], nbt: &[u8]) {
        self.raw.extend_from_slice(sk);
        self.raw.extend_from_slice(&(nbt.len() as u32).to_le_bytes());
        self.raw.extend_from_slice(nbt);
    }
    /// 溜めた生のバイトを縮めて segs へ
    fn seal(&mut self) {
        if self.raw.is_empty() {
            return;
        }
        use std::io::Write;
        let mut e = flate2::write::DeflateEncoder::new(Vec::with_capacity(self.raw.len() / 4), flate2::Compression::fast());
        let _ = e.write_all(&self.raw);
        let mut z = e.finish().unwrap_or_default();
        z.shrink_to_fit();
        self.segs.push(z);
        self.raw = Vec::new();
    }
    /// (StorageKey の 16 進, NBT) に広げる。読めないものは飛ばす
    fn unpack(self) -> Vec<(String, Compound)> {
        use std::io::Read;
        let mut out = vec![];
        for z in self.segs.iter().map(|v| v.as_slice()).chain(std::iter::once(&[][..])) {
            let mut b = vec![];
            if z.is_empty() {
                b.extend_from_slice(&self.raw);
            } else if flate2::read::DeflateDecoder::new(z).read_to_end(&mut b).is_err() {
                continue;
            }
            let mut i = 0;
            while i + 12 <= b.len() {
                let sk = &b[i..i + 8];
                let n = u32::from_le_bytes(b[i + 8..i + 12].try_into().unwrap()) as usize;
                let Some(nbt) = b.get(i + 12..i + 12 + n) else { break };
                if let Ok(c) = crate::proto::nbt::read_compound(&mut crate::proto::io::Reader::new(nbt), crate::proto::nbt::Enc::LittleEndian) {
                    out.push((hex(sk), c));
                }
                i += 12 + n;
            }
        }
        out
    }
}

/// まとめて縮めるまでに溜める生のバイト（全チャンクの合計）
const PACK_FLUSH: usize = 32 << 20;

/// BDS の記録（globals.kwg 全部）を流し読みして、取り込むエンティティをチャンクごとに分ける。
/// Earth の globals.kwg では数秒かかる（12/14: 最初に入った人のチャンクを読んだとき本線で 5 秒ほど止まり、その間に
/// 届いた SubChunkRequest が上限を超えて捨てられ、まわりのチャンクが中身の来ないまま残っていた）。
/// 2 回読む: 1 回目は digp（StorageKey → チャンク）だけ、2 回目でエンティティを見て、そのチャンクの Packed へ縮めて入れる
/// （12/20: 前は 1 回で読み、エンティティを全部 Compound で持ってから digp で分けていた）。
fn scan(root: &std::path::Path) -> Option<(Vec<String>, HashMap<(i32, i32, i32), Packed>)> {
    if !root.join("globals.kwg").exists() {
        return None;
    }
    let t0 = std::time::Instant::now();
    let taken: std::collections::HashSet<String> = std::fs::read_to_string(root.join(TAKEN_FILE)).unwrap_or_default().lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect();
    let taken_list: Vec<String> = taken.iter().cloned().collect();
    // 1 回目: StorageKey → (次元, チャンク x, z)。同じ鍵が二つの digp にあれば先のもの（前と同じ）
    let mut owner: HashMap<[u8; 8], (i32, i32, i32)> = HashMap::new();
    {
        let Ok(mut g) = crate::world::kwf::GlobalsReader::open(root) else { return Some((taken_list, HashMap::new())) };
        while let Ok(Some((k, v))) = g.next_entry() {
            if k.starts_with(b"digp") && (k.len() == 12 || k.len() == 16) {
                let x = i32::from_le_bytes(k[4..8].try_into().unwrap());
                let z = i32::from_le_bytes(k[8..12].try_into().unwrap());
                let dim = if k.len() == 16 { i32::from_le_bytes(k[12..16].try_into().unwrap()) } else { 0 };
                for sk in v.chunks_exact(8) {
                    owner.entry(sk.try_into().unwrap()).or_insert((dim, x, z));
                }
            }
        }
    }
    let mut pending: HashMap<(i32, i32, i32), Packed> = HashMap::new();
    let mut n = 0;
    if !owner.is_empty() {
        let Ok(mut g) = crate::world::kwf::GlobalsReader::open(root) else { return Some((taken_list, HashMap::new())) };
        let mut held = 0usize;
        while let Ok(Some((k, v))) = g.next_entry() {
            if k.len() != 19 || !k.starts_with(b"actorprefix") {
                continue;
            }
            let sk = &k[11..];
            let Some(&pos) = owner.get(sk) else { continue };
            if taken.contains(&hex(sk)) {
                continue;
            }
            let Ok(c) = crate::proto::nbt::read_compound(&mut crate::proto::io::Reader::new(&v), crate::proto::nbt::Enc::LittleEndian) else { continue };
            if !c.str("identifier").is_some_and(|id| is_hang_id(id) || takes_bds(id)) {
                continue;
            }
            pending.entry(pos).or_default().push(sk, &v);
            n += 1;
            held += 12 + v.len();
            if held >= PACK_FLUSH {
                // 大きく溜まったチャンクだけ縮める（小さいものまで毎回縮めると、deflate を何十万回も作り直して遅い）。
                // それでも半分より減らなければ全部
                pending.values_mut().filter(|p| p.raw.len() >= 16 << 10).for_each(Packed::seal);
                held = pending.values().map(|p| p.raw.len()).sum();
                if held >= PACK_FLUSH / 2 {
                    pending.values_mut().for_each(Packed::seal);
                    held = 0;
                }
            }
        }
        pending.values_mut().for_each(Packed::seal);
    }
    drop(owner);
    pending.shrink_to_fit();
    if n > 0 || dbg() {
        let z: usize = pending.values().map(|p| p.segs.iter().map(Vec::len).sum::<usize>()).sum();
        eprintln!("BDS のワールドのエンティティ {n} 個を見つけた（{} チャンク・縮めて {} MB・{:.1}s）", pending.len(), z >> 20, t0.elapsed().as_secs_f32());
    }
    Some((taken_list, pending))
}

type Scanned = Option<(Vec<String>, HashMap<(i32, i32, i32), Packed>)>;
static PRELOAD: std::sync::Mutex<Option<(std::path::PathBuf, std::thread::JoinHandle<Scanned>)>> = std::sync::Mutex::new(None);

/// 起動のときに別のスレッドで読み始める（main.rs）。最初のチャンクを読むときに本線で数秒止まらないように
pub fn preload(shared: &Shared) {
    let Some(root) = world_root(shared) else { return };
    let r = root.clone();
    if let Ok(h) = std::thread::Builder::new().name("bds-actors".into()).spawn(move || scan(&r)) {
        *PRELOAD.lock().unwrap() = Some((root, h));
    }
}

impl Bds {
    /// 記録を読み終えたか。別のスレッドでまだ読んでいれば、待たずに false。
    /// 12/25 までは最初のチャンクを読むときに終わるのを待っていて、人がいるまま入れ替えると最初の tick が資源3 で 10 秒・
    /// 資源2 で 4 秒止まっていた（落とし物の記録が 120 万個ある）。起動の時に読み始めていなければ、ここで読む
    fn ready(&mut self, shared: &Shared) -> bool {
        if self.loaded {
            return true;
        }
        if self.job.is_none() {
            let Some(root) = world_root(shared) else {
                self.loaded = true;
                return true;
            };
            match PRELOAD.lock().unwrap().take().filter(|(r, _)| *r == root) {
                Some((_, h)) => self.job = Some(h),
                None => {
                    self.fill(scan(&root));
                    return true;
                }
            }
        }
        if self.job.as_ref().is_some_and(|h| !h.is_finished()) {
            return false;
        }
        let got = self.job.take().and_then(|h| h.join().ok()).flatten();
        self.fill(got);
        true
    }

    fn fill(&mut self, got: Scanned) {
        self.loaded = true;
        let Some((taken, pending)) = got else { return };
        self.taken_written = taken.len();
        self.taken = taken;
        self.pending = pending;
    }

    /// 読み終わる前に読み込んだチャンクを 1 つ取り出す（まだ読んでいる途中なら None）
    pub fn next_waiting(&mut self, shared: &Shared) -> Option<(i32, i32, i32)> {
        if self.waiting.is_empty() || !self.ready(shared) {
            return None;
        }
        self.waiting.pop()
    }

    /// そのチャンクの BDS の絵画・結び目を出す。ほかのモブは NBT を返す（Mobs::load_chunk が 0x32 と同じく読み、
    /// 読めたら taken_mob で取り込み済みにする）
    pub fn take(m: &mut Mobs, shared: &Shared, cx: i32, cz: i32) -> Vec<(String, Compound)> {
        let dim = crate::game::dim::current();
        if !m.bds.ready(shared) {
            m.bds.waiting.push((dim, cx, cz));
            return vec![];
        }
        let Some(list) = m.bds.pending.remove(&(dim, cx, cz)) else { return vec![] };
        let mut rest = vec![];
        for (sk, c) in list.unpack() {
            if c.str("identifier").is_some_and(is_hang_id) {
                if load(m, shared, &c).is_some() {
                    m.bds.taken.push(sk);
                }
            } else {
                rest.push((sk, c));
            }
        }
        rest
    }

    /// load_chunk が BDS のモブを読めた
    pub fn taken_mob(&mut self, sk: String) {
        self.taken.push(sk);
    }

    /// 取り込んだ StorageKey を書く（Mobs::save_all から。チャンクの記録と一緒に残す）
    pub fn write_taken(&mut self, shared: &Shared) {
        if self.taken.len() == self.taken_written {
            return;
        }
        let Some(root) = world_root(shared) else { return };
        let mut s = self.taken.join("\n");
        s.push('\n');
        // すぐには書かない（12/8）: 取り込んだ絵画はチャンクの記録に書かれるまでディスクに無い。先に「取り込み済み」だけ書いて
        // チャンクの保存の前に落ちると、元の記録も読まれず絵画が消える。ワールドの保存が済んだら flush_taken が書く
        *PENDING_TAKEN.lock().unwrap() = Some((root.join(TAKEN_FILE), s));
        self.taken_written = self.taken.len();
    }
}

static PENDING_TAKEN: std::sync::Mutex<Option<(std::path::PathBuf, String)>> = std::sync::Mutex::new(None);

/// ワールド（チャンク）の保存が済んだあとに呼ぶ: 取り込んだ BDS の絵画・結び目の一覧を書く
pub fn flush_taken() {
    let Some((path, s)) = PENDING_TAKEN.lock().unwrap().take() else { return };
    if let Err(e) = crate::config::write_atomic(&path, s.as_bytes()) {
        eprintln!("{} を書けない: {e}", path.display());
        let mut g = PENDING_TAKEN.lock().unwrap();
        if g.is_none() {
            *g = Some((path, s));
        }
    }
}

#[cfg(test)]
mod bds_pack_tests {
    use super::*;

    #[test]
    fn packed_round_trip() {
        let mut c = Compound::default();
        c.insert("identifier", crate::proto::nbt::Value::String("minecraft:item".into()));
        let nbt = crate::proto::nbt::to_bytes(crate::proto::nbt::Enc::LittleEndian, &c);
        let mut p = Packed::default();
        for i in 0..1000u64 {
            p.push(&i.to_le_bytes(), &nbt);
            if i == 600 {
                p.seal();
            }
        }
        let out = p.unpack();
        assert_eq!(out.len(), 1000);
        assert_eq!(out[0].0, hex(&0u64.to_le_bytes()));
        assert_eq!(out[999].0, hex(&999u64.to_le_bytes()));
        assert!(out.iter().all(|(_, c)| c.str("identifier") == Some("minecraft:item")));
    }

    /// 記録を読んでいる途中に読み込んだチャンクは待たずに空で返り、読み終えてから 1 回だけ出る（入れ替えのあとの最初の tick を止めない）
    #[test]
    fn chunk_loaded_while_reading_is_taken_later() {
        let _ = crate::data::vanilla();
        let sh = Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap());
        let mut c = Compound::default();
        c.insert("identifier", crate::proto::nbt::Value::String("minecraft:item".into()));
        let mut p = Packed::default();
        p.push(&7u64.to_le_bytes(), &crate::proto::nbt::to_bytes(crate::proto::nbt::Enc::LittleEndian, &c));
        p.seal();
        let mut m = Mobs::default();
        let (go, wait) = std::sync::mpsc::channel::<()>();
        m.bds.job = Some(std::thread::spawn(move || {
            wait.recv().unwrap();
            Some((vec!["00".to_string()], HashMap::from([((0, 3, -4), p)])))
        }));
        let t = std::time::Instant::now();
        assert!(Bds::take(&mut m, &sh, 3, -4).is_empty());
        assert!(Bds::take(&mut m, &sh, 9, 9).is_empty());
        assert!(m.bds.next_waiting(&sh).is_none() && t.elapsed() < std::time::Duration::from_millis(500));
        go.send(()).unwrap();
        while !m.bds.job.as_ref().unwrap().is_finished() {
            std::thread::yield_now();
        }
        let mut got = vec![];
        while let Some((d, x, z)) = m.bds.next_waiting(&sh) {
            got.push(((d, x, z), Bds::take(&mut m, &sh, x, z).len()));
        }
        got.sort_unstable();
        assert_eq!(got, vec![((0, 3, -4), 1), ((0, 9, 9), 0)]);
        assert_eq!(m.bds.taken, vec!["00".to_string()]);
        assert!(Bds::take(&mut m, &sh, 3, -4).is_empty());
    }

    /// KARO_TEST_WORLD=<KWF のワールド> cargo test --release bds_scan_world -- --ignored --nocapture
    #[test]
    #[ignore]
    fn bds_scan_world() {
        let root = std::path::PathBuf::from(std::env::var("KARO_TEST_WORLD").unwrap());
        let (_, pending) = scan(&root).unwrap();
        let z: usize = pending.values().map(|p| p.segs.iter().map(Vec::len).sum::<usize>() + p.raw.len()).sum();
        let mut n = 0;
        let mut ids: HashMap<String, usize> = HashMap::new();
        for (_, p) in pending {
            for (_, c) in p.unpack() {
                n += 1;
                *ids.entry(c.str("identifier").unwrap_or("?").to_string()).or_default() += 1;
            }
        }
        let mut v: Vec<_> = ids.into_iter().collect();
        v.sort_by(|a, b| b.1.cmp(&a.1));
        println!("広げ直した {n} 個・縮めて {} MB・{:?}", z >> 20, &v[..v.len().min(8)]);
    }
}
