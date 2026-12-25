//! ブロックまわり: 置く（向き・2 マスのもの・支え）、触る（ドア・トラップドア・門・レバー・ボタン・入れ物・作業台・看板）、
//! 壊したときの後始末（もう片方・支えの無くなったもの・入れ物の中身）、ブロックエンティティ（チェスト・かまどなど）。
//!
//! 軽さの決まり: 毎 tick 見るのは「開いている・燃えている入れ物」と「戻る時刻を予約したボタン」だけ。
//! 入れ物の中身はワールドのブロックエンティティ（KWF のチャンクの BlockEntity 記録）に書き、BDS と同じ形で LevelDB へ戻せる。

pub mod brittle;
pub mod brush;
pub mod crafter;
pub mod dispense;
pub mod entity;
pub mod hopper;
pub mod ice;
pub mod jukebox;
pub mod speleothem;
pub mod lectern;
mod flowerpot;
mod touch;
pub mod spawner;
pub mod replaced;
pub mod place;
pub mod rail;
pub mod state;

use super::entities::Entities;
use super::inventory::{self as inv, Inv};
use super::items::{Rng, Stack};
use super::players::Outbox;
use super::session::{Session, Shared, State};
use crate::nethernet::server::ConnId;
use crate::proto::nbt::{self, Compound, Enc, Value};
use crate::proto::packets::{self as pk, packet};
use place::{side, Ctx, Dir, UseOn};
use state::V;
use std::collections::{BTreeMap, HashMap};

/// セッションから全体の処理へ渡す、ブロックの出来事。
pub enum BlockEv {
    /// ブロックに右クリック（触る・置く）。held はサーバーの持ち物（クリエイティブはクライアントの物）、slot は減らす場所
    /// first: 押した 1 回目（押し続けの繰り返しは false）
    UseOn { pos: [i32; 3], face: u8, click: [f32; 3], held: Option<Stack>, slot: Option<u8>, first: bool, quiet: bool, at: Option<[f32; 3]> },
    /// 開いている入れ物の中身を動かした
    ContainerChanged,
    /// 入れ物を閉じた
    ContainerClosed,
    /// 看板の文字（BlockActorData）
    SignEdit([i32; 3], Compound),
    /// 金床を使った（12% で一段傷む）
    AnvilUsed,
    /// クラフターの場所を止める・戻す（位置・場所・止める）
    CrafterToggle([i32; 3], u8, bool),
    /// 書見台のページ（LecternUpdate。lectern.rs）
    LecternPage([i32; 3], u8),
    /// 書見台の本を取る（Java の窓のボタン 3）
    LecternTake([i32; 3]),
}

/// プレイヤーが開いている入れ物
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OpenRef {
    pub pos: [i32; 3],
    pub window: u8,
    pub ty: u8,
}

/// 読み込んだ入れ物（開いている・燃えている間だけ持つ）
struct Loaded {
    id: &'static str,
    /// ブロックエンティティの位置（場所の並び順。ラージチェストは 2 つ）
    parts: Vec<[i32; 3]>,
    items: Vec<Option<Stack>>,
    smelter: Option<entity::Smelter>,
    brewer: Option<entity::Brewer>,
    viewers: Vec<(ConnId, u8)>,
    dirty: bool,
}

#[derive(Default)]
pub struct BlockWorld {
    loaded: HashMap<[i32; 3], Loaded>,
    part_of: HashMap<[i32; 3], [i32; 3]>,
    /// 戻すボタン（tick → 位置）
    buttons: BTreeMap<u64, Vec<[i32; 3]>>,
    next_window: u8,
    smelt: Option<entity::SmeltTable>,
    last_tick: u64,
    /// 燃えているかまど・溶鉱炉・燻製器の次のパチパチの tick
    crackle: HashMap<[i32; 3], u64>,
}

impl BlockWorld {
    /// その位置の入れ物が読み込まれている（開いている人がいる・かまどなど。中身はチャンクではなくこちらが正）
    pub fn is_loaded_part(&self, p: [i32; 3]) -> bool {
        self.part_of.contains_key(&p)
    }

    /// その入れ物を読み込んでいる（だれかが開いている。中身はここが正）
    pub fn is_loaded(&self, p: [i32; 3]) -> bool {
        self.part_of.contains_key(&p)
    }
    pub fn window(&mut self) -> u8 {
        self.next_window = if self.next_window >= 99 { 1 } else { self.next_window + 1 };
        self.next_window
    }
    fn smelt(&mut self) -> &entity::SmeltTable {
        self.smelt.get_or_insert_with(|| {
            let t = entity::SmeltTable::load();
            eprintln!("かまどのレシピ {} 件", t.len());
            t
        })
    }
}

// ---- パケット ----

pub fn block_event(p: [i32; 3], ty: i32, data: i32) -> Vec<u8> {
    packet(26, |w| {
        w.block_pos(p).vari32(ty).vari32(data);
    })
}

/// LevelSoundEvent（1.26 では音の名前が文字列）。位置はブロックの中心
pub fn sound(name: &str, p: [i32; 3], data: i32) -> Vec<u8> {
    sound_at(name, [p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5], data)
}

/// 同じ。位置をそのまま渡す（BDS がブロックの角や足元から鳴らす音）
pub fn sound_at(name: &str, at: [f32; 3], data: i32) -> Vec<u8> {
    packet(123, |w| {
        w.string(name).vec3(at).vari32(data).string(":").bool(false).bool(false).i64(-1).bool(false);
    })
}

/// くり返し鳴る音（コンジット・ビーコン・焚き火）を、今の次元で reach マス以内の人だけへ。遠い人には聞こえない
pub fn sound_near(name: &str, at: [f32; 3], reach: f32, sessions: &HashMap<ConnId, Session>, out: &mut Outbox) {
    let d = super::dim::current();
    let mut pkt: Option<Vec<u8>> = None;
    for (&id, s) in sessions {
        if s.state == State::InGame && s.dim == d && (0..3).map(|i| (s.position[i] - at[i]).powi(2)).sum::<f32>() <= reach * reach {
            out.push(id, pkt.get_or_insert_with(|| sound_at(name, at, -1)));
        }
    }
}

pub fn block_actor_data(p: [i32; 3], be: &Compound) -> Vec<u8> {
    let mut v = Value::Compound(be.clone());
    // block_placer だけの物（作物など）の Block を外す（前に保存した物も。#1598。items.rs）
    crate::game::items::strip_placer_block(&mut v);
    // 入っている品の動的プロパティは送らない（items.rs strip_dp_for_client）
    let v = crate::game::items::strip_dp_for_client(&v);
    packet(56, |w| {
        w.block_pos(p);
        nbt::write_root(w, Enc::Network, "", &v);
    })
}

fn container_set_data(window: u8, key: i32, value: i32) -> Vec<u8> {
    packet(51, |w| {
        w.u8(window).vari32(key).vari32(value);
    })
}

/// 看板の、プレイヤー（位置 at）が向かっている面が表か
fn sign_front(shared: &Shared, rid: u32, p: [i32; 3], at: [f32; 3]) -> bool {
    let n = state::short(&shared.blocks, rid);
    let yaw: f32 = if n.ends_with("wall_sign") {
        // 向きが下・上（/setblock の既定の 0 など）は南向きとして扱う（BDS 1.26.70.3: 南から触ると表）
        match state::get_i(&shared.blocks, rid, "facing_direction").unwrap_or(2) {
            4 => 90.0,
            5 => -90.0,
            2 => 180.0,
            _ => 0.0,
        }
    } else {
        state::get_i(&shared.blocks, rid, "ground_sign_direction").unwrap_or(0) as f32 * 22.5
    };
    let (dx, dz) = (at[0] - (p[0] as f32 + 0.5), at[2] - (p[2] as f32 + 0.5));
    let r = yaw.to_radians();
    dx * -r.sin() + dz * r.cos() > 0.0
}

/// 蝋を塗った看板に触れたときの音（BDS: block.sign.waxed_interact_fail。位置はブロックの角）
fn sign_wax_fail(p: [i32; 3]) -> Vec<u8> {
    sound_at("block.sign.waxed_interact_fail", [p[0] as f32, p[1] as f32, p[2] as f32], -1)
}

/// 看板のブロックエンティティに、BDS が持っている欄を補う（/setblock で置いた看板には欄が無い）
fn sign_fill(be: &mut Compound, hanging: bool) {
    if be.str("id").is_none() {
        be.insert("id", Value::String(if hanging { "HangingSign" } else { "Sign" }.into()));
    }
    if be.get("IsWaxed").is_none() {
        be.insert("IsWaxed", Value::Byte(0));
    }
    for k in ["FrontText", "BackText"] {
        let mut side = be.compound(k).cloned().unwrap_or_default();
        for (key, v) in [("SignTextColor", Value::Int(-16777216)), ("IgnoreLighting", Value::Byte(0)), ("HideGlowOutline", Value::Byte(0)), ("PersistFormatting", Value::Byte(1)), ("Text", Value::String(String::new())), ("TextOwner", Value::String(String::new()))] {
            if side.get(key).is_none() {
                side.insert(key, v);
            }
        }
        be.insert(k, Value::Compound(side));
    }
}

/// 看板の文字の色（染料。ARGB）。大釜の水の色と同じ表で、黒だけ 000000（BDS 1.26.70.3 で 16 色を採った）
fn sign_dye(item: &str) -> Option<i32> {
    if item == "black_dye" {
        return Some(0xFF00_0000u32 as i32);
    }
    crate::game::ticking::cauldron::dye_color(item)
}

/// 看板に物を使う: 染料で文字の色・光るイカスミで光らせる・イカスミで光を消す・ハニカムで蝋を塗る。使えたら true。
/// BDS 1.26.70.3 で撮った（12/9 夜）:
/// - 染料: 向かっている面（FrontText / BackText）に文字があり、色が違うとき、SignTextColor が染料の色に。LevelEvent 1065
///   （data 0・位置はブロックの角）。同じ色・文字の無い面なら使われず、編集画面が開く。
/// - 光るイカスミ: 文字があり光っていない面の IgnoreLighting が 1 に。イカスミ: 光っている面が 0 に。どちらも LevelEvent 1066。
///   もう光っている（光っていない）面なら使われず、編集画面が開く。
/// - ハニカム: IsWaxed が 1 に（文字が無くてもよい）。LevelEvent 2030（data 0・位置はブロックの中心）。
/// - 蝋を塗った看板は、何を使っても失敗の音だけ（物は減らない）。
/// - 使えたときは物が 1 つ減り、ブロックエンティティが配られる。吊り看板・壁の看板も同じ。
fn sign_use(c: &Ctx, sessions: &mut HashMap<ConnId, Session>, id: ConnId, p: [i32; 3], rid: u32, held: Option<&Stack>, slot: Option<u8>, out: &mut Outbox) -> bool {
    let s = c.shared;
    if !c.name(rid).ends_with("_sign") {
        return false;
    }
    let Some(h) = held else { return false };
    let Some(me) = sessions.get(&id) else { return false };
    let item = s.tables.name(h.id).to_string();
    let item = item.strip_prefix("minecraft:").unwrap_or(&item);
    if !matches!(item, "honeycomb" | "glow_ink_sac" | "ink_sac") && sign_dye(item).is_none() {
        return false;
    }
    if !may_interact(me, p) || !crate::game::players::may_edit(me, s, p) {
        return false;
    }
    let mut be = c.w.block_entity(p, &s.blocks, s.fallback_block).unwrap_or_default();
    if be.int("IsWaxed") == Some(1) {
        out.broadcast(sessions, &sign_wax_fail(p), None);
        return true;
    }
    sign_fill(&mut be, c.name(rid).ends_with("hanging_sign"));
    let key = if sign_front(s, rid, p, me.position) { "FrontText" } else { "BackText" };
    let mut side = be.compound(key).cloned().unwrap_or_default();
    let has_text = side.str("Text").is_some_and(|t| !t.is_empty());
    let glowing = side.int("IgnoreLighting") == Some(1);
    let corner = [p[0] as f32, p[1] as f32, p[2] as f32];
    let ev = match item {
        "honeycomb" => {
            be.insert("IsWaxed", Value::Byte(1));
            pk::level_event(2030, [corner[0] + 0.5, corner[1] + 0.5, corner[2] + 0.5], 0)
        }
        "glow_ink_sac" | "ink_sac" if has_text && glowing != (item == "glow_ink_sac") => {
            side.insert("IgnoreLighting", Value::Byte((item == "glow_ink_sac") as i8));
            be.insert(key, Value::Compound(side));
            pk::level_event(1066, corner, 0)
        }
        _ => match sign_dye(item) {
            Some(col) if has_text && side.int("SignTextColor").unwrap_or(-16777216) != col as i64 => {
                side.insert("SignTextColor", Value::Int(col));
                be.insert(key, Value::Compound(side));
                pk::level_event(1065, corner, 0)
            }
            // 使えない: 編集画面が開く（activate）
            _ => return false,
        },
    };
    c.w.set_block_entity(p, Some(be.clone()), &s.blocks, s.fallback_block);
    out.broadcast(sessions, &ev, None);
    out.broadcast(sessions, &block_actor_data(p, &with_pos(&be, p)), None);
    // サバイバル: 1 つ減る
    if let Some(slot) = slot {
        let me = sessions.get_mut(&id).unwrap();
        if let Some(mut cur) = me.inv.main[slot as usize].clone().filter(|x| x.id == h.id) {
            cur.count = cur.count.saturating_sub(1);
            me.inv.set(inv::Inv::Main, slot as usize, (cur.count > 0).then_some(cur));
            let sl = me.inv.main[slot as usize].clone();
            out.push(id, inv::inventory_slot(0, slot as u32, &sl, &s.tables));
        }
    }
    true
}

/// 看板の編集画面を開かせた人と場所・時刻（BDS 1.26.70.3: 開いている看板をもう一度クリックしても開き直さない。
/// 置いた直後の押し続けの繰り返し（trigger 2）が新しい看板に当たり、KDS は OpenSign をもう一度送って編集画面が二重に開いていた。
/// 文字が届く（BlockActorData）か 3 秒で外す）
static OPEN_SIGN: std::sync::Mutex<Option<HashMap<ConnId, ([i32; 3], std::time::Instant)>>> = std::sync::Mutex::new(None);

fn sign_opened(id: ConnId, p: [i32; 3]) {
    let now = std::time::Instant::now();
    OPEN_SIGN.lock().unwrap().get_or_insert_with(HashMap::new).insert(id, (p, now));
    edit_note(EDITING.lock().unwrap().get_or_insert_with(HashMap::new), id, crate::game::dim::current(), p, now);
}

/// 編集画面を開かせた看板（人ごとに新しい 8 つ・1 時間）。看板の文字は、ここにある物の分だけ受ける（sign_may_edit）。
/// OPEN_SIGN は「開き直さない」ための 3 秒の覚えで、ゆっくり書いている人の分は消えるので、別に持つ。
/// 1 つだけにしないのは、続けて 2 枚置いて、1 枚目の画面の文字が 2 枚目を開いたあとに届くことがあるため
type SignEdits = HashMap<ConnId, Vec<(i32, [i32; 3], std::time::Instant)>>;
static EDITING: std::sync::Mutex<Option<SignEdits>> = std::sync::Mutex::new(None);
const EDIT_KEEP: std::time::Duration = std::time::Duration::from_secs(3600);

fn edit_note(m: &mut SignEdits, id: ConnId, dim: i32, p: [i32; 3], now: std::time::Instant) {
    m.retain(|_, v| {
        v.retain(|e| now.saturating_duration_since(e.2) < EDIT_KEEP);
        !v.is_empty()
    });
    let v = m.entry(id).or_default();
    v.retain(|e| (e.0, e.1) != (dim, p));
    v.push((dim, p, now));
    if v.len() > 8 {
        v.remove(0);
    }
}

fn edit_ok(mine: Option<&Vec<(i32, [i32; 3], std::time::Instant)>>, dim: i32, p: [i32; 3], now: std::time::Instant, swapped: bool) -> bool {
    match mine {
        Some(v) => v.iter().any(|e| (e.0, e.1) == (dim, p) && now.saturating_duration_since(e.2) < EDIT_KEEP),
        None => swapped,
    }
}

/// その人に編集画面を開かせた看板か（players.rs の Event::Block が、看板の文字を受ける前に見る）。
/// 本体を入れ替えた時に開いていた画面は覚えていないので、入れ替えで引き継いだ人の分は 10 分だけ受ける
pub fn sign_may_edit(id: ConnId, me: &Session, p: [i32; 3]) -> bool {
    let swapped = me.resumed && crate::game::players::uptime_secs() < 600.0;
    edit_ok(EDITING.lock().unwrap().as_ref().and_then(|m| m.get(&id)), me.dim, p, std::time::Instant::now(), swapped)
}

/// 今の看板の文字を送り直す（クライアントは書いたつもりなので）
pub fn resend_sign(shared: &Shared, out: &mut Outbox, id: ConnId, p: [i32; 3]) {
    let Some(w) = shared.world() else { return };
    if let Some(be) = w.block_entity(p, &shared.blocks, shared.fallback_block).filter(|b| b.str("id").is_some()) {
        out.push(id, block_actor_data(p, &with_pos(&be, p)));
    }
}

#[cfg(test)]
mod sign_edit_tests {
    use super::{edit_note, edit_ok, SignEdits};
    use std::time::{Duration, Instant};

    #[test]
    fn only_signs_opened_for_the_player() {
        let (mut m, t) = (SignEdits::new(), Instant::now());
        let (a, b) = ([1, 64, 2], [2, 64, 2]);
        edit_note(&mut m, 7, 0, a, t);
        edit_note(&mut m, 7, 0, b, t);
        // 続けて 2 枚置いた: どちらの文字も受ける。ゆっくり書いてもよい
        assert!(edit_ok(m.get(&7), 0, a, t + Duration::from_secs(1200), false));
        assert!(edit_ok(m.get(&7), 0, b, t, false));
        // 開かせていない看板・別の次元の同じ座標・ほかの人
        assert!(!edit_ok(m.get(&7), 0, [9, 64, 9], t, false));
        assert!(!edit_ok(m.get(&7), 1, a, t, false));
        assert!(!edit_ok(m.get(&8), 0, a, t, false));
        // 入れ替えで引き継いだ人は、覚えが無い間だけ受ける
        assert!(edit_ok(m.get(&8), 0, a, t, true));
        assert!(!edit_ok(m.get(&7), 0, [9, 64, 9], t, true));
        // 1 時間で忘れる・覚えるのは新しい 8 つ
        assert!(!edit_ok(m.get(&7), 0, a, t + Duration::from_secs(3601), false));
        for i in 0..8 {
            edit_note(&mut m, 7, 0, [i, 70, 0], t);
        }
        assert!(!edit_ok(m.get(&7), 0, a, t, false) && edit_ok(m.get(&7), 0, [0, 70, 0], t, false));
        edit_note(&mut m, 8, 0, a, t + Duration::from_secs(4000));
        assert!(m.get(&7).is_none());
    }
}

fn sign_is_open(id: ConnId, p: [i32; 3]) -> bool {
    let mut g = OPEN_SIGN.lock().unwrap();
    let m = g.get_or_insert_with(HashMap::new);
    match m.get(&id) {
        Some(&(q, t)) if t.elapsed().as_secs_f32() < 3.0 => q == p,
        Some(_) => {
            m.remove(&id);
            false
        }
        None => false,
    }
}

fn sign_closed(id: ConnId) {
    if let Some(m) = OPEN_SIGN.lock().unwrap().as_mut() {
        m.remove(&id);
    }
}

fn open_sign(p: [i32; 3], front: bool) -> Vec<u8> {
    packet(303, |w| {
        w.block_pos(p).bool(front);
    })
}

/// BlockActorData（クライアントから）: 位置と NBT
pub fn read_block_actor_data(r: &mut crate::proto::io::Reader) -> crate::proto::io::Result<([i32; 3], Compound)> {
    let p = r.block_pos()?;
    let c = nbt::read_compound(r, Enc::Network)?;
    Ok((p, c))
}

fn with_pos(be: &Compound, p: [i32; 3]) -> Compound {
    let mut b = be.clone();
    b.insert("x", Value::Int(p[0]));
    b.insert("y", Value::Int(p[1]));
    b.insert("z", Value::Int(p[2]));
    b
}

fn same(a: &Option<Stack>, b: &Option<Stack>) -> bool {
    match (a.as_ref().filter(|x| !x.is_empty()), b.as_ref().filter(|x| !x.is_empty())) {
        (None, None) => true,
        (Some(x), Some(y)) => x.same_kind(y) && x.count == y.count,
        _ => false,
    }
}

fn debug() -> bool {
    std::env::var_os("KARO_DEBUG").is_some()
}

/// ブロックを置き換えて全員へ知らせる。
pub(crate) fn put(c: &Ctx, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, p: [i32; 3], rid: u32) -> bool {
    let s = c.shared;
    if !c.w.set_block(p, rid, &s.blocks, s.air, s.fallback_block) {
        return false;
    }
    out.broadcast(sessions, &pk::update_block(p, c.get(p)), None);
    true
}

/// 元に戻す（クライアントの予測を取り消す）
fn revert(c: &Ctx, out: &mut Outbox, id: ConnId, ps: &[[i32; 3]]) {
    if QUIET.with(|q| q.get()) {
        return;
    }
    for &p in ps {
        out.push(id, pk::update_block(p, c.get(p)));
    }
}

/// クリックしたブロックと隣を、それぞれ上下 1 マスずつ含めて送り直す（スクリプトが playerInteractWithBlock を止めたとき。players.rs）。
/// クライアントはドアを上下 2 マスとも開いた形に先回りで変えるので、押したマスだけ戻すと残りの半分が開いて見えた（12/14）。
/// BDS 1.26.70.3 も止めたときは [押した所, 上, 下, 隣, 隣の上, 隣の下] の順に 6 つ送る（tools/use-cmp/README.md「止めた使用」）
pub fn revert_use(shared: &Shared, out: &mut Outbox, id: ConnId, pos: [i32; 3], face: u8) {
    let Some(c) = Ctx::new(shared) else { return };
    revert(&c, out, id, &revert_use_cells(pos, face));
}

pub(crate) fn revert_use_cells(pos: [i32; 3], face: u8) -> [[i32; 3]; 6] {
    let o = side(pos, face);
    let col = |p: [i32; 3]| [p, [p[0], p[1] + 1, p[2]], [p[0], p[1] - 1, p[2]]];
    let (a, b) = (col(pos), col(o));
    [a[0], a[1], a[2], b[0], b[1], b[2]]
}

#[cfg(test)]
mod revert_use_tests {
    #[test]
    fn door_other_half_is_resent() {
        // ドアの下（y=100）を西の面（face 4）から押した: BDS と同じ順に上の半分（y=101）も入る
        assert_eq!(super::revert_use_cells([102, 100, 0], 4), [[102, 100, 0], [102, 101, 0], [102, 99, 0], [101, 100, 0], [101, 101, 0], [101, 99, 0]]);
        // 上の半分を押したら下の半分も
        assert!(super::revert_use_cells([102, 101, 0], 4).contains(&[102, 100, 0]));
    }
}

fn resend_slot(sessions: &HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, id: ConnId, slot: Option<u8>) {
    if QUIET.with(|q| q.get()) {
        return;
    }
    if let (Some(slot), Some(me)) = (slot, sessions.get(&id)) {
        out.push(id, inv::inventory_slot(0, slot as u32, &me.inv.main[slot as usize], &shared.tables));
    }
}

/// 扉・スイッチ（DoorsAndSwitches の印が要るもの。鉄の扉・鉄のトラップドアは手で開かないので入れない）
pub(crate) fn is_door_or_switch(n: &str) -> bool {
    ((n.ends_with("_door") || n == "wooden_door" || n == "trapdoor" || n.ends_with("_trapdoor")) && !n.starts_with("iron_"))
        || n.ends_with("fence_gate")
        || n == "lever"
        || n.ends_with("button")
}

/// アドオンが外した印（karo.abilities.set）で、このブロックを触れないか（扉・スイッチ・入れ物）
fn ability_blocked(c: &Ctx, me: &Session, pos: [i32; 3], rid: u32) -> bool {
    use crate::proto::packets::ability::{DOORS_AND_SWITCHES, OPEN_CONTAINERS};
    if me.ability_deny & (DOORS_AND_SWITCHES | OPEN_CONTAINERS) == 0 {
        return false;
    }
    let n = c.name(rid);
    (me.ability_denied(DOORS_AND_SWITCHES) && is_door_or_switch(n)) || (me.ability_denied(OPEN_CONTAINERS) && crate::script::kevents_cont::opens(c, pos, rid))
}

/// 触ってよいか（ビジター・スペクテイターは不可・届く距離）
pub(crate) fn may_interact(me: &Session, p: [i32; 3]) -> bool {
    let d2: f32 = (0..3).map(|i| (p[i] as f32 + 0.5 - me.position[i]).powi(2)).sum();
    me.permission != crate::config::Permission::Visitor && me.game_mode != 6 && d2 <= 14.0 * 14.0 && (me.game_mode == 1 || me.health > 0.0)
}

// ---- 入口 ----

thread_local! {
    /// 直前の UseOn で何も起きなかった（触れないブロック・置けない物・空の手）。BDS 1.26.66 はそのとき after の playerInteractWithBlock も
    /// itemStartUseOn も出さない（12/8 use-probe で撮った）。players.rs が take_unused で読む
    static UNUSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
thread_local! {
    /// いまの UseOn は返事をしない（客も「何も起きない」と予測した。UseItem::quiet）。
    /// BDS 1.26.70.3（12/23 KaroGhV）: 体と重なる・使い道の無い物・スクリプトが止めた、のどれでも、客の予測が失敗なら何も送らない
    /// （押し始めでも押しっぱなしでも同じ）。成功と予測した使用と、届かない所への使用には 6 マスを送り直す。
    /// 前は毎回「空気」を送り返していた。足元へ縦に積むと、跳び上がる間の失敗への返事が往復の遅れのぶん後に届き、
    /// そのあと客が先に置いたブロックを客の画面から消していた（遅れ 0.05 秒以上で起きる。#1630）
    static QUIET: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
fn mark_unused() {
    UNUSED.with(|c| c.set(true));
}
pub fn take_unused() -> bool {
    UNUSED.with(|c| c.replace(false))
}
thread_local! {
    /// 直前の UseOn でブロックを置いた（Java の人が腕を振った理由。players.rs が take_placed で読む）
    static PLACED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
pub fn take_placed() -> bool {
    PLACED.with(|c| c.replace(false))
}

pub fn handle(
    sessions: &mut HashMap<ConnId, Session>,
    shared: &Shared,
    id: ConnId,
    ev: BlockEv,
    out: &mut Outbox,
    ents: &mut Entities,
    rng: &mut Rng,
) {
    let Some(c) = Ctx::new(shared) else { return };
    let mut bw = shared.bw().lock().unwrap();
    match ev {
        BlockEv::UseOn { pos, face, click, held, slot, quiet, at, .. } => {
            let mut g = Some(bw);
            QUIET.with(|q| q.set(quiet));
            use_on(&c, &mut g, sessions, id, pos, face, click, held, slot, at, out, ents, rng);
            QUIET.with(|q| q.set(false));
        }
        BlockEv::ContainerChanged => container_changed(&c, &mut bw, sessions, id, out),
        BlockEv::AnvilUsed => anvil_used(&c, sessions, id, out, rng),
        BlockEv::ContainerClosed => close_container(&c, &mut bw, sessions, id, out, false),
        BlockEv::SignEdit(p, data) => sign_edit(&c, sessions, id, p, &data, out),
        BlockEv::LecternPage(p, page) => lectern::turn(&c, &mut bw, sessions, id, p, page, out),
        BlockEv::LecternTake(p) => lectern::take(&c, &mut bw, sessions, id, p, out, ents),
        BlockEv::CrafterToggle(p, slot, on) => {
            drop(bw);
            crafter::toggle(sessions, shared, id, p, slot, on, out);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn use_on<'s>(
    c: &Ctx<'s>,
    bw: &mut Option<std::sync::MutexGuard<'s, BlockWorld>>,
    sessions: &mut HashMap<ConnId, Session>,
    id: ConnId,
    pos: [i32; 3],
    face: u8,
    click: [f32; 3],
    held: Option<Stack>,
    slot: Option<u8>,
    at: Option<[f32; 3]>,
    out: &mut Outbox,
    ents: &mut Entities,
    rng: &mut Rng,
) {
    let shared = c.shared;
    let Some(me) = sessions.get(&id) else { return };
    let clicked = c.get(pos);
    let other = side(pos, face);
    if c.is_air(clicked) || !may_interact(me, pos) {
        eprintln!("使えない: {} {:?} air={} 距離2乗={:.1} 許可={:?} ゲームモード={} 位置={:?}", me.identity.display_name, pos, c.is_air(clicked), (0..3).map(|i| (pos[i] as f32 + 0.5 - me.position[i]).powi(2)).sum::<f32>(), me.permission, me.game_mode, me.position);
        mark_unused();
        QUIET.with(|q| q.set(false)); // 届かない所は、客の予測が失敗でも送り直す（BDS と同じ）
        revert(c, out, id, &revert_use_cells(pos, face));
        resend_slot(sessions, shared, out, id, slot);
        return;
    }
    // 額縁（入れる・回す。スニーク中は手が空のときだけ）
    if (!me.body.sneaking || held.is_none()) && frame_use(c, sessions, id, pos, clicked, held.as_ref(), slot, out) {
        revert(c, out, id, &[other]);
        return;
    }
    // 書見台（本を置く・開く。lectern.rs）
    if (!sessions[&id].body.sneaking || held.is_none()) && lectern::use_on(c, bw.as_mut().unwrap(), sessions, id, pos, clicked, held.as_ref(), slot, out) {
        revert(c, out, id, &[other]);
        return;
    }
    // ジュークボックス（レコードを入れる・出す。jukebox.rs）
    if (!sessions[&id].body.sneaking || held.is_none()) && jukebox::use_on(c, sessions, id, pos, clicked, held.as_ref(), slot, out, ents) {
        revert(c, out, id, &[other]);
        return;
    }
    // 植木鉢（植える・取り出す。flowerpot.rs）
    if (!sessions[&id].body.sneaking || held.is_none()) && flowerpot::use_on(c, sessions, id, pos, clicked, held.as_ref(), slot, out, ents) {
        revert(c, out, id, &[other]);
        return;
    }
    // モンスタースポナーにスポーンエッグ（クリエイティブ。spawner.rs）
    if spawner::use_egg(c, sessions, id, pos, clicked, held.as_ref(), out) {
        revert(c, out, id, &[other]);
        return;
    }
    // 銅のゴーレムの像に素手で触る: 姿勢（Pose）を変える（src/game/ticking/copper.rs）
    if held.is_none() && crate::game::ticking::copper::statue_touch(sessions, shared, id, pos, out) {
        revert(c, out, id, &[other]);
        return;
    }
    // 銅: 斧で錆を削る・蝋を取る、ハニカムで蝋を塗る（ドアより先。src/game/ticking/copper.rs）
    // 銅のドア・トラップドアは、立って使うと開くほうが先。しゃがんで使うと塗る・削るだけで、何も起きないときも開かない（BDS 1.26.70.3 で測った 12/22）
    let copper_door = matches!(c.name(clicked), n if n.contains("copper_") && n.ends_with("door"));
    let sneaking = sessions[&id].body.sneaking;
    if let Some(h) = held.as_ref().filter(|_| !copper_door || sneaking) {
        if crate::game::ticking::copper::use_on(sessions, shared, id, pos, h, slot, out, ents, rng) {
            revert(c, out, id, &[other]);
            return;
        }
    }
    // リードでつないだモブを柵に結ぶ（mobs/hanging.rs）
    if c.name(clicked).ends_with("_fence") && crate::game::mobs::hanging::tie_to_fence(ents, sessions, shared, id, pos, out) {
        revert(c, out, id, &[other]);
        resend_slot(sessions, shared, out, id, slot);
        return;
    }
    // レッドストーン鉱石は、触ると光る（BDS: 何を持っていても。ブロックを持っていれば置きもする）
    if matches!(c.name(clicked), "redstone_ore" | "deepslate_redstone_ore") {
        if let Some(lit) = state::rename(&shared.blocks, clicked, &format!("minecraft:lit_{}", c.name(clicked))) {
            put(c, sessions, out, pos, lit);
        }
    }
    let Some(me) = sessions.get(&id) else { return };
    // 触る（スニーク中は手が空のときと、しゃがんでいても触る道具のとき。touch_first）
    if !me.body.sneaking || held.as_ref().is_none_or(|h| {
        let n = shared.tables.name(h.id);
        touch_first(n) && !(copper_door && (n.ends_with("_axe") || n == "minecraft:honeycomb"))
    }) {
        // ベッド・リスポーンアンカー（眠る・出現地点・爆発。src/game/sleep.rs）
        let done = match c.name(clicked) {
            "bed" | "straw_bed" => crate::game::sleep::use_bed(c, sessions, id, pos, clicked, ents, out),
            "respawn_anchor" => crate::game::sleep::use_anchor(c, sessions, id, pos, clicked, held.as_ref(), slot, out),
            // 巣（ハサミ・瓶）・保管庫（鍵）: mobs/newmob.rs・trial.rs
            "beehive" | "bee_nest" | "vault" => crate::game::mobs::newmob::use_block(ents, sessions, shared, id, pos, clicked, held.as_ref(), slot, out, rng),
            // 鐘（村人が家へ・襲撃者が光る。mobs/bell.rs）
            "bell" => {
                crate::game::mobs::bell::ring(sessions, shared, out, me.dim, pos, clicked, face);
                // 鳴らすたびに toggle_bit が入れ替わる（BDS 1.26.70.3）
                let t = state::get_b(&shared.blocks, clicked, "toggle_bit");
                put(c, sessions, out, pos, state::set(&shared.blocks, clicked, &[("toggle_bit", V::B(!t))]));
                true
            }
            _ => false,
        };
        if done {
            revert(c, out, id, &[other]);
            resend_slot(sessions, shared, out, id, slot);
            return;
        }
        // 看板に染料・光るイカスミ・イカスミ・ハニカム（使えなければ、下の activate が編集画面を開く）
        if sign_use(c, sessions, id, pos, clicked, held.as_ref(), slot, out) {
            revert(c, out, id, &[other]);
            resend_slot(sessions, shared, out, id, slot);
            return;
        }
        // ケーキ・スイートベリー・コンポスター・飾り壺・模様入りの本棚・ドラゴンの卵（touch.rs）
        if touch::use_on(c, sessions, id, pos, face, click, clicked, held.as_ref(), slot, out, ents, rng) {
            revert(c, out, id, &[other]);
            resend_slot(sessions, shared, out, id, slot);
            return;
        }
        // アドオンが外した印（karo.abilities.set）: 扉・スイッチ・入れ物は触らない（予測も印で止まっている）
        if ability_blocked(c, &sessions[&id], pos, clicked) {
            revert(c, out, id, &[pos, other]);
            resend_slot(sessions, shared, out, id, slot);
            return;
        }
        // karo の containerOpen（担当 B。src/script/kevents_cont.rs）: 止めたら開かない
        let Some(kwas) = crate::script::kevents_cont::block_open_before(c, bw, sessions, id, pos, clicked) else {
            revert(c, out, id, &[other]);
            resend_slot(sessions, shared, out, id, slot);
            return;
        };
        if activate(c, bw.as_mut().unwrap(), sessions, id, pos, clicked, out) {
            crate::script::kevents_cont::block_open_after(c, sessions, id, pos, clicked, kwas);
            // 置こうとしていた予測を取り消す
            revert(c, out, id, &[other]);
            resend_slot(sessions, shared, out, id, slot);
            return;
        }
        // 独自ブロックの onPlayerInteract（スクリプトが登録したもの）: 入れ物などを開いたあと（上の activate）で、触ったことにして置かない。
        // 前は開くより先にここで返していて、段ボールなど入れ物つきの独自ブロックが開けなかった（12/22 0:03〜0:4x）。after の playerInteractWithBlock が onPlayerInteract を出す
        if crate::script::host::blockcomp::interacts(clicked) {
            revert(c, out, id, &[other]);
            resend_slot(sessions, shared, out, id, slot);
            return;
        }
    }
    let Some(h) = held else {
        mark_unused();
        revert(c, out, id, &[other]);
        return;
    };
    // 白紙の地図: ブロックに向けて使っても地図になる（maps.rs）。触れるブロックなら上で先に触る（BDS 1.26.70.3。前は session.rs で触るより先に地図にしていた）
    if shared.tables.name(h.id) == "minecraft:empty_map" {
        if sessions.get_mut(&id).is_some_and(|s| crate::game::maps::use_empty(s, shared)) {
            revert(c, out, id, &[other]);
            return;
        }
    }
    // 花火: ブロックの当たった所から打ち上げる（同じく触るのが先。前は session.rs で先に打ち上げていた）
    if shared.tables.name(h.id) == "minecraft:firework_rocket" && sessions.get(&id).is_some_and(|s| s.game_mode != 6) {
        // 体（幅・高さ 0.25）が面の外に出る所: 横の面は外へ 0.125、下の面は 0.25 下（BDS 1.26.70.3 12/24 bp/KaroTn4。前は当たった点そのまま）
        let o = match face {
            0 => [0.0, -0.25, 0.0],
            2 => [0.0, 0.0, -0.125],
            3 => [0.0, 0.0, 0.125],
            4 => [-0.125, 0.0, 0.0],
            5 => [0.125, 0.0, 0.0],
            _ => [0.0; 3],
        };
        let at = [0, 1, 2].map(|i| pos[i] as f32 + click[i] + o[i]);
        if let Some(sl) = slot {
            let s = sessions.get_mut(&id).unwrap();
            let mut h2 = h.clone();
            h2.count -= 1;
            s.inv.set(Inv::Main, sl as usize, (h2.count > 0).then_some(h2));
            s.resend_slot(sl as usize);
        }
        crate::game::mobs::firework::use_on_block(ents, sessions, shared, id, at, h.nbt.clone(), out, rng);
        revert(c, out, id, &[other]);
        return;
    }
    // 釣り竿: ブロックへ向けて使っても投げる・巻く（mobs/fishing.rs。何もない所への使用と同じクリックなら 1 回だけ）
    if shared.tables.name(h.id) == "minecraft:fishing_rod" {
        let me = sessions.get_mut(&id).unwrap();
        if me.body.age >= me.body.rod_ready {
            me.body.rod_ready = me.body.age + 4;
            crate::game::mobs::fishing::use_rod(ents, sessions, shared, id, out, rng);
        }
        revert(c, out, id, &[other]);
        return;
    }
    // ボーダーの柱には、クリエイティブの人しか置けない（ボート・防具立て・スポーンエッグ・火・液体。BDS 1.26.70.3・12/25 par/bp/KaroBord2）。
    // ブロックは下で、置くマスごとに見る
    let places = {
        let n = shared.tables.name(h.id);
        matches!(n, "minecraft:flint_and_steel" | "minecraft:fire_charge" | "minecraft:armor_stand" | "minecraft:end_crystal" | "minecraft:painting")
            || ["bucket", "_boat", "_raft", "minecart", "_spawn_egg", "cushion"].iter().any(|t| n.ends_with(t)) && n != "minecraft:milk_bucket"
    };
    if places && crate::game::players::border_shut(&sessions[&id], shared, other) {
        revert(c, out, id, &[pos, other]);
        resend_slot(sessions, shared, out, id, slot);
        return;
    }
    // ボート・トロッコ・スポーンエッグ（mobs/ride.rs）
    if crate::game::mobs::ride::place_item(ents, sessions, shared, id, pos, face, &h, out) {
        return;
    }
    // 斧・シャベル・クワ・ハサミ・水入り瓶・バケツ（粉雪）をブロックに使う（src/game/ticking/tool_use.rs）
    if crate::game::ticking::tool_use::use_on(sessions, shared, id, pos, face, &h, slot, out, ents, rng) {
        revert(c, out, id, &[other]);
        return;
    }
    // バケツ・骨粉（src/game/ticking）
    if crate::game::ticking::use_item::use_on(sessions, shared, id, pos, face, &h, slot, out, ents, rng) {
        return;
    }
    let item_name = shared.tables.name(h.id).to_string();
    let Some(block) = place::block_for_item(shared, &item_name, h.block_rid) else {
        mark_unused();
        revert(c, out, id, &[other]);
        return;
    };
    // 行動パックの block_placer の use_on: クリックしたブロックが合わなければ置かない（mc:rice_seed は耕地だけ。BDS 1.26.70.3）
    if let Some(x) = crate::game::bp::item::get(&item_name).filter(|x| !x.block_on.is_empty()) {
        let on = crate::game::bp::block::full(c.name(c.get(pos)));
        if !x.block_on.iter().any(|f| crate::game::bp::block::matches(f, &on)) {
            mark_unused();
            revert(c, out, id, &[other]);
            return;
        }
    }
    // コマンドブロックはオペレーターのクリエイティブだけ（BDS の advMode.notAllowed）
    if super::command_block::is_name(c.name(block)) && !super::command_block::may_edit(&sessions[&id]) {
        revert(c, out, id, &[pos, other]);
        resend_slot(sessions, shared, out, id, slot);
        return;
    }
    let me = &sessions[&id];
    // アドベンチャーモード: 手の物の CanPlaceOn にクリックしたブロックがあれば置ける（players::adventure_may_place）
    let edit = |q: [i32; 3]| !crate::game::players::border_shut(me, shared, q) && (crate::game::players::may_edit(me, shared, q) || crate::game::players::adventure_may_place(me, shared, q, clicked, &h));
    if !edit(other) && !edit(pos) {
        revert(c, out, id, &[pos, other]);
        resend_slot(sessions, shared, out, id, slot);
        return;
    }
    let u = UseOn { pos, face, click, yaw: me.yaw, pitch: me.pitch, eye: me.position };
    let plan = place::plan(c, &u, block, h.meta, h.nbt.as_ref());
    let mob_in_way = plan.as_ref().is_some_and(|pl| !pl.ignore_bbox && pl.sets.iter().any(|(p, rid)| crate::game::mobs::blocks_placing(&ents.mobs, *p, *rid, shared)));
    let ok = plan.as_ref().is_some_and(|pl| {
        !me.ability_denied(crate::proto::packets::ability::BUILD)
            && pl.sets.iter().all(|(p, rid)| (edit(*p) || c.name(*rid) == "scaffolding" && !crate::game::players::border_shut(me, shared, *p) && crate::game::players::may_stack(me, shared, pos, *p)) && (pl.ignore_bbox || !crate::game::players::player_inside_at(sessions, *p, *rid, shared, Some((id, at)))))
            && !mob_in_way
    });
    let has_plan = plan.is_some();
    let inside = plan.as_ref().map(|pl| pl.sets.iter().any(|(p, rid)| !pl.ignore_bbox && crate::game::players::player_inside_at(sessions, *p, *rid, shared, Some((id, at))))).unwrap_or(false);
    let Some(mut plan) = plan.filter(|_| ok) else {
        // 理由が分かるように、いつも出す（kds-log のときだけ表に出る）
        eprintln!("置けない: {} {:?} face={face} {} 形={has_plan} 人と重なる={inside} モブと重なる={mob_in_way} 位置={:?}", item_name, pos, c.name(block), me.position);
        revert(c, out, id, &[pos, other, side(other, 1)]);
        resend_slot(sessions, shared, out, id, slot);
        return;
    };
    // 隣で決まる形（階段の角・柵のつながりなど）
    for (p, rid) in plan.sets.iter_mut() {
        *rid = place::derive(c, *p, *rid);
    }
    // スクリプトの beforeEvents.playerPlaceBlock（止めたら置かない）。JS を呼ぶ間はブロックの錠を外す（src/script/events.rs）
    if crate::script::events::wants(crate::script::events::k::PLACE_B) {
        let (p0, r0) = plan.sets[0];
        *bw = None;
        let res = crate::script::events::place_before(&sessions[&id], shared, p0, face, click, r0);
        *bw = Some(shared.bw().lock().unwrap());
        if let Ok(Some(nr)) = res {
            plan.sets[0].1 = nr;
        }
        if res.is_err() {
            revert(c, out, id, &[pos, other, side(other, 1)]);
            resend_slot(sessions, shared, out, id, slot);
            return;
        }
    }
    let mut placed = vec![];
    for &(p, rid) in &plan.sets {
        // ツタは置いたときに age が 0〜25 の乱数になる（音の data は age 0 のまま。BDS 1.26.70.3）
        let rid = match touch::tendril_key(c.name(rid)) {
            Some(k) => state::set(&shared.blocks, rid, &[(k, V::I(rng.range(0, 25)))]),
            None => rid,
        };
        if put(c, sessions, out, p, rid) {
            placed.push(p);
        }
    }
    if placed.is_empty() {
        revert(c, out, id, &[pos, other]);
        resend_slot(sessions, shared, out, id, slot);
        return;
    }
    if debug() {
        eprintln!("置く: {} → {:?}", item_name, plan.sets.iter().map(|(p, r)| (*p, shared.world().map(|w| w.describe(*r)).unwrap_or_default(), state_dump(c, *r))).collect::<Vec<_>>());
    }
    let placer = sessions.get(&id).map(|s| s.runtime_id as i64).unwrap_or(0);
    // 見た目の実体のブロック（エンダーチェスト・鐘・焚き火など。world/source.rs の SHOWN_BE）は保存するが、送る姿は下の first_shown（BDS の測り）
    let shown_kind = plan.sets.first().is_some_and(|&(_, r0)| crate::world::source::shown_be_id(&format!("minecraft:{}", c.name(r0))).is_some());
    for (p, be) in &plan.bes {
        let s = c.shared;
        c.w.set_block_entity(*p, Some(be.clone()), &s.blocks, s.fallback_block);
        if shown_kind && plan.sets.first().is_some_and(|&(p0, _)| p0 == *p) {
            continue;
        }
        // 送る姿は BDS に合わせる（place::shown_on_place。保存した物とは別）
        match place::shown_on_place(be, placer) {
            Some((shown, true)) => out.broadcast(sessions, &block_actor_data(*p, &with_pos(&shown, *p)), None),
            Some((shown, false)) => out.broadcast(sessions, &block_actor_data(*p, &shown), None),
            None => {}
        }
    }
    // 中身を保存せずに置くブロックの、最初の姿（ビーコン・鐘・焚き火・大釜・植木鉢・ジュークボックスなど）
    if let Some(&(p0, r0)) = plan.sets.first() {
        if shown_kind || plan.bes.iter().all(|(p, _)| *p != p0) {
            for shown in place::first_shown(c.name(r0)) {
                out.broadcast(sessions, &block_actor_data(p0, &with_pos(&shown, p0)), None);
            }
        }
    }
    // チェストは隣のチェストと組になる
    let (p0, r0) = plan.sets[0];
    if matches!(c.name(r0), "chest" | "trapped_chest") || c.name(r0).ends_with("copper_chest") {
        pair_chest(c, bw.as_mut().unwrap(), sessions, p0, r0, out, &[]);
    }
    // 置いた音。種・グロウベリーは当てたブロックの中心・カカオは置いた所の角（BDS 1.26.70.3）
    // ブロックのアイテムは、アイテムとしての番号（向きを付ける前の既定の状態。BDS: はしご・たいまつ・グロウライケン）
    // グロウライケンは、全部の面が付いた状態がアイテムの番号（BDS: multi_face_direction_bits 63。スカルクヴェインは 0）
    let data = if c.name(r0) == "glow_lichen" {
        state::set(&c.shared.blocks, r0, &[("multi_face_direction_bits", V::I(63))])
    } else if state::get_i(&c.shared.blocks, r0, "multi_face_direction_bits").is_some() {
        state::set(&c.shared.blocks, r0, &[("multi_face_direction_bits", V::I(0))])
    } else if h.block_rid != 0 && c.name(h.block_rid) == c.name(r0) {
        h.block_rid
    } else {
        r0
    } as i32;
    let snd = if let Some((name, at, d)) = plan.sound {
        sound_at(name, at, d)
    } else if place::is_crop(c.name(r0)) || c.name(r0) == "cave_vines" {
        sound("place", pos, r0 as i32)
    } else if c.name(r0) == "cocoa" || c.name(r0) == "redstone_wire" || place::is_door(c.name(r0)) || c.name(r0).ends_with("standing_sign") {
        // カカオ・レッドストーンの粉・扉・立て看板は、置いた所の角（BDS 1.26.70.3: 全アイテムを置いて比べた）
        sound_at("place", [p0[0] as f32, p0[1] as f32, p0[2] as f32], r0 as i32)
    } else if matches!(c.name(r0), "candle" | "sea_pickle" | "snow_layer") || c.name(r0).ends_with("_candle") {
        // ろうそく・シーピクルス・雪は item.use.on（BDS 1.26.70.3）
        sound("item.use.on", p0, data)
    } else {
        sound("place", p0, data)
    };
    out.broadcast(sessions, &snd, None);
    // レール: 隣のレールとつなぐ（自分と、つながった隣の形が変わる。rail.rs）
    let mut placed = placed;
    if rail::is_rail_name(c.name(r0)) && placed.contains(&p0) {
        for (q, r) in rail::on_place(&mut RailCtx(c), p0, false) {
            if put(c, sessions, out, q, r) && !placed.contains(&q) {
                placed.push(q);
            }
        }
    }
    for &p in &placed {
        update_around(c, bw.as_mut().unwrap(), sessions, p, out, ents, rng, 0);
    }
    if let Some(sp) = plan.open_sign {
        sign_opened(id, sp);
        out.push(id, open_sign(sp, true));
    }
    // 持ち物を減らす（サバイバル）
    if let Some(slot) = slot {
        let me = sessions.get_mut(&id).unwrap();
        let cur = me.inv.main[slot as usize].clone();
        let next = cur.and_then(|mut x| {
            x.count = x.count.saturating_sub(1);
            (x.count > 0).then_some(x)
        });
        me.inv.set(Inv::Main, slot as usize, next);
        let sl = me.inv.main[slot as usize].clone();
        out.push(id, inv::inventory_slot(0, slot as u32, &sl, &shared.tables));
        let eq = inv::mob_equipment(me.runtime_id, &me.inv.held().cloned(), me.inv.held_slot, 0, &shared.tables);
        out.broadcast(sessions, &eq, Some(id));
    }
    PLACED.with(|c| c.set(true));
    crate::script::events::placed(&sessions[&id], shared, p0);
    // ウィザースケルトンの頭でウィザーの形ができたら呼び出す（mobs/wither.rs）
    if c.name(r0) == "wither_skeleton_skull" {
        crate::game::mobs::wither::on_skull_placed(ents, sessions, shared, p0, out);
    }
    // かぼちゃでゴーレムの形ができたら出す（mobs/build.rs）
    if matches!(c.name(r0), "carved_pumpkin" | "lit_pumpkin") {
        crate::game::mobs::build::on_pumpkin_placed(ents, sessions, shared, p0, out);
    }
}

/// しゃがんでいても、手が空のときと同じく触るブロックを先に触る道具（BDS 1.26.70.3 で測った: 火打石・ハサミ・クワ・斧・ハニカム。
/// レバー・柵のゲート・ディスペンサー・チェストで、しゃがんで使うと開く・切り替わる。シャベル・ファイヤーチャージ・バケツ・
/// 瓶・骨粉・剣・食べ物・ブロックなどは、しゃがむと触らずに使う・置く。tools/use-cmp/README.md の「触るのが先か」）
fn touch_first(item: &str) -> bool {
    let n = item.strip_prefix("minecraft:").unwrap_or(item);
    matches!(n, "flint_and_steel" | "shears" | "honeycomb") || n.ends_with("_hoe") || n.ends_with("_axe")
}

fn state_dump(c: &Ctx, rid: u32) -> String {
    c.shared.blocks.by_hash(rid).map(|b| format!("{:?}", b.states.0.iter().map(|(k, v)| format!("{k}={v:?}")).collect::<Vec<_>>())).unwrap_or_default()
}

// ---- 触る ----

/// 右クリックで動くブロックなら動かして true。
fn activate(c: &Ctx, bw: &mut BlockWorld, sessions: &mut HashMap<ConnId, Session>, id: ConnId, p: [i32; 3], rid: u32, out: &mut Outbox) -> bool {
    let n = c.name(rid);
    let shared = c.shared;
    let get_i = |k: &str| state::get_i(&shared.blocks, rid, k);
    if (n.ends_with("_door") || n == "wooden_door") && n != "iron_door" {
        let open = get_i("open_bit") != Some(1);
        put(c, sessions, out, p, state::set(&shared.blocks, rid, &[("open_bit", V::B(open))]));
        let q = if get_i("upper_block_bit") == Some(1) { side(p, 0) } else { side(p, 1) };
        let qr = c.get(q);
        if c.name(qr) == n {
            put(c, sessions, out, q, state::set(&shared.blocks, qr, &[("open_bit", V::B(open))]));
        }
        out.broadcast(sessions, &sound(if open { "door.open" } else { "door.close" }, p, rid as i32), None);
        return true;
    }
    if n.ends_with("trapdoor") && n != "iron_trapdoor" {
        let open = get_i("open_bit") != Some(1);
        // 音の data は変わった後の番号（BDS 1.26.70.3。ドアは変わる前のまま）
        let nr = state::set(&shared.blocks, rid, &[("open_bit", V::B(open))]);
        put(c, sessions, out, p, nr);
        out.broadcast(sessions, &sound(if open { "trapdoor.open" } else { "trapdoor.close" }, p, nr as i32), None);
        return true;
    }
    if n.ends_with("fence_gate") {
        let open = get_i("open_bit") != Some(1);
        let mut facing = Dir::from_name(state::get_s(&shared.blocks, rid, "minecraft:cardinal_direction").unwrap_or("north")).unwrap_or(Dir::N);
        let pd = Dir::from_yaw(sessions[&id].yaw);
        if open && facing.opposite() == pd {
            facing = facing.opposite();
        }
        let nr = state::set(&shared.blocks, rid, &[("open_bit", V::B(open)), ("minecraft:cardinal_direction", V::S(facing.name()))]);
        put(c, sessions, out, p, nr);
        out.broadcast(sessions, &sound(if open { "fence_gate.open" } else { "fence_gate.close" }, p, nr as i32), None);
        return true;
    }
    if n == "lever" {
        let on = get_i("open_bit") != Some(1);
        // 音はボタンと同じ名前・data は変わった後の番号（BDS 1.26.70.3）
        let nr = state::set(&shared.blocks, rid, &[("open_bit", V::B(on))]);
        put(c, sessions, out, p, nr);
        out.broadcast(sessions, &sound(if on { "button.click_on" } else { "button.click_off" }, p, nr as i32), None);
        crate::script::events::lever_action(&sessions[&id], shared, p, on);
        return true;
    }
    if n.ends_with("_button") {
        if get_i("button_pressed_bit") == Some(1) {
            return true;
        }
        let r = state::set(&shared.blocks, rid, &[("button_pressed_bit", V::B(true))]);
        put(c, sessions, out, p, r);
        out.broadcast(sessions, &sound("button.click_on", p, r as i32), None);
        // 木のボタンは 1.5 秒、石のボタンは 1 秒で戻る（予約）
        let wooden = !(n == "stone_button" || n == "polished_blackstone_button");
        let at = sessions[&id].tick + if wooden { 30 } else { 20 };
        bw.buttons.entry(at).or_default().push(p);
        crate::script::events::button_pushed(&sessions[&id], shared, p);
        return true;
    }
    if super::command_block::is_name(n) {
        if !super::command_block::may_edit(&sessions[&id]) {
            return false;
        }
        if !ready_screen(c, bw, sessions, id, out) {
            return true;
        }
        let w = bw.window();
        if super::command_block::on_use(shared, sessions, id, p, w, out) {
            sessions.get_mut(&id).unwrap().container = Some(OpenRef { pos: p, window: w, ty: super::command_block::CONTAINER_TYPE });
        }
        return true;
    }
    // ストラクチャーブロック: 中身を送ってから編集の画面を開く（ContainerOpen の種類 14 = StructureEditor）。
    // 12/12 実機で、送らないと腕を振るだけで開かなかった（BDS がどう開かせているかは gt-join では見えず未確認）
    if super::structure_block::is_name(n) {
        if !super::structure_block::may_edit(&sessions[&id]) {
            return false;
        }
        if let Some(be) = super::structure_block::ensure(shared, sessions, out, p) {
            out.push(id, block_actor_data(p, &be));
        }
        if !ready_screen(c, bw, sessions, id, out) {
            return true;
        }
        let w = bw.window();
        out.push(id, crate::proto::packets::container_open(w, 14, p, -1));
        sessions.get_mut(&id).unwrap().container = Some(OpenRef { pos: p, window: w, ty: 14 });
        return true;
    }
    // リピーターの遅延・コンパレーターのモード・日照センサーの反転・音符ブロックの高さ（redstone/）
    if let Some(r2) = super::redstone::on_use(sessions, shared, out, p, rid) {
        if r2 != rid {
            put(c, sessions, out, p, r2);
        }
        return true;
    }
    // 作業ブロック（中身は持たない。UI の場所は持ち物の ui に入り、閉じるとクライアントが戻す）
    let station = match n {
        "anvil" | "chipped_anvil" | "damaged_anvil" => Some(crate::game::inventory::station::ANVIL),
        "enchanting_table" => Some(crate::game::inventory::station::ENCHANTMENT),
        "grindstone" => Some(crate::game::inventory::station::GRINDSTONE),
        "smithing_table" => Some(crate::game::inventory::station::SMITHING_TABLE),
        "stonecutter_block" => Some(crate::game::inventory::station::STONECUTTER),
        "loom" => Some(crate::game::inventory::station::LOOM),
        "cartography_table" => Some(crate::game::inventory::station::CARTOGRAPHY),
        "beacon" => Some(crate::game::inventory::station::BEACON),
        _ => None,
    };
    if let Some(ty) = station {
        if !ready_screen(c, bw, sessions, id, out) {
            return true;
        }
        let w = bw.window();
        let shelves = if n == "enchanting_table" { bookshelves(c, p) } else { 0 };
        let me = sessions.get_mut(&id).unwrap();
        me.container = Some(OpenRef { pos: p, window: w, ty });
        me.bookshelves = shelves;
        out.push(id, pk::container_open(w, ty, p, -1));
        // BDS は開いた窓の中身（空の場所）も送る: 金床・砥石・鍛冶台・製図台 3・ストーンカッター・エンチャント 2・機織り機 4・ビーコン 1
        // （BDS 1.26.70.3。12/10 tools/use-cmp/touch.py）
        let slots = match n {
            "stonecutter_block" | "enchanting_table" => 2,
            "loom" => 4,
            "beacon" => 1,
            _ => 3,
        };
        out.push(id, inv::inventory_content(w as u32, &vec![None; slots], &shared.tables));
        if ty == crate::game::inventory::station::BEACON {
            crate::game::beacon::on_open(shared, sessions, id, p, out);
        }
        return true;
    }
    if n == "crafting_table" || c.shared.tables.workbenches.contains(n) {
        if !ready_screen(c, bw, sessions, id, out) {
            return true;
        }
        let w = bw.window();
        let me = sessions.get_mut(&id).unwrap();
        me.container = Some(OpenRef { pos: p, window: w, ty: 1 });
        out.push(id, pk::container_open(w, 1, p, -1));
        return true;
    }
    if n.ends_with("_sign") {
        let be = c.w.block_entity(p, &shared.blocks, shared.fallback_block).unwrap_or_default();
        if be.int("IsWaxed") == Some(1) {
            // 蝋を塗った看板は開かない（BDS: 失敗の音。位置はブロックの角）
            out.broadcast(sessions, &sign_wax_fail(p), None);
            return true;
        }
        // 開いている（置いた直後・編集中）看板は開き直さない。BDS はクリックを置く方へ回す（看板を持っていれば隣に置く）
        if sign_is_open(id, p) {
            return false;
        }
        let front = sign_front(shared, rid, p, sessions[&id].position);
        // BDS は開く前に看板のブロックエンティティを送る
        if be.str("id").is_some() {
            out.push(id, block_actor_data(p, &with_pos(&be, p)));
        }
        sign_opened(id, p);
        out.push(id, open_sign(p, front));
        return true;
    }
    if n == "ender_chest" {
        // 上がふさがっていると開かない（チェストと同じ）
        let above = c.get(side(p, 1));
        if !c.is_air(above) && shared.tables.blocks.get(&above).map(|b| b.diffuse.unwrap_or(15) > 2).unwrap_or(true) {
            return true;
        }
        open_ender(c, bw, sessions, id, p, out);
        return true;
    }
    if let Some(be_id) = entity::be_id(n) {
        // チェストは上がふさがっていると開かない
        if be_id == "Chest" {
            let above = c.get(side(p, 1));
            if !c.is_air(above) && shared.tables.blocks.get(&above).map(|b| b.diffuse.unwrap_or(15) > 2).unwrap_or(true) {
                return true;
            }
        }
        open_container(c, bw, sessions, id, p, rid, be_id, out);
        return true;
    }
    false
}

// ---- 入れ物 ----

/// チェストの組の相手（ブロックエンティティの pairx/pairz）
fn chest_pair(c: &Ctx, p: [i32; 3], rid: u32) -> Option<[i32; 3]> {
    let s = c.shared;
    let name = c.name(rid);
    pair_partner(p, |q| c.name(c.get(q)) == name, |q| c.w.block_entity(q, &s.blocks, s.fallback_block))
}

/// ラージチェストの相手を、BDS と同じ決まりで探す。
/// - BDS の保存では、組の片方（pairlead:1）だけが pairx/pairz を持ち、もう片方は何も持たない（forceunpair:1 だけのことも）ことが多い。
///   BDS は読み込んだあと pairx/pairz を持つ側から組にし直し、両方に pairx/pairz を付けてクライアントへ送る（12/13 Earth の
///   (7879〜7880, 71〜75, -3140〜-3135) のチェストの壁を BDS 1.26.70 で読み込んで確かめた）。クライアントも同じく組にする。
///   前の KDS は「お互いに向いているときだけ」組にしていたので、片方だけ向いている組を 1 つずつのチェスト（27）として開き、
///   ラージチェスト（54）と思っているクライアントの取る・置く要求が番号の違いで断られていた（12/13 Earth「チェストから取れない」）。
/// - 決まり: 自分が向いている相手（隣・同じブロック）が、ほかのチェストを向いていなければ組。自分が誰も向いていなければ、
///   隣で自分を向いているチェスト（同じブロック）と組（2 つあれば pairlead:1 の方、それでも決まらなければ組にしない）。
/// same: その位置が同じ種類のチェストか。be_at: その位置のブロックエンティティ
pub(crate) fn pair_partner(p: [i32; 3], same: impl Fn([i32; 3]) -> bool, be_at: impl Fn([i32; 3]) -> Option<Compound>) -> Option<[i32; 3]> {
    let points = |be: &Compound| -> Option<[i32; 3]> { Some([be.int("pairx")? as i32, p[1], be.int("pairz")? as i32]) };
    let adjacent = |q: [i32; 3]| (q[0] - p[0]).abs() + (q[2] - p[2]).abs() == 1;
    let be = be_at(p)?;
    if let Some(q) = points(&be) {
        if !adjacent(q) || !same(q) {
            return None;
        }
        // 相手がほかのチェストを向いていれば組にしない（向いていない・自分を向いているなら組）
        return match be_at(q).as_ref().and_then(points) {
            Some(r) if r != p => None,
            _ => Some(q),
        };
    }
    let mut found: Vec<([i32; 3], bool)> = vec![];
    for q in [[p[0] + 1, p[1], p[2]], [p[0] - 1, p[1], p[2]], [p[0], p[1], p[2] + 1], [p[0], p[1], p[2] - 1]] {
        if !same(q) {
            continue;
        }
        if let Some(qb) = be_at(q) {
            if points(&qb) == Some(p) {
                found.push((q, qb.int("pairlead").unwrap_or(0) != 0));
            }
        }
    }
    match found.as_slice() {
        [(q, _)] => Some(*q),
        [..] => {
            let leads: Vec<_> = found.iter().filter(|f| f.1).collect();
            (leads.len() == 1).then(|| leads[0].0)
        }
    }
}

/// ラージチェストの並び（先の方が 0〜26、後の方が 27〜53）。ブロックエンティティは世界の記録から読む
fn chest_order(c: &Ctx, a: [i32; 3], b: [i32; 3], rid: u32) -> Vec<[i32; 3]> {
    let s = c.shared;
    let ba = c.w.block_entity(a, &s.blocks, s.fallback_block);
    let bb = c.w.block_entity(b, &s.blocks, s.fallback_block);
    chest_order_by(&s.blocks, a, b, rid, ba.as_ref(), bb.as_ref())
}

/// 記録（pairlead・pairx/pairz）だけで a が先と決まれば Some(true)、b が先なら Some(false)、決まらなければ None
pub(crate) fn a_first_by_record(a: [i32; 3], b: [i32; 3], ba: Option<&Compound>, bb: Option<&Compound>) -> Option<bool> {
    let lead = |be: Option<&Compound>| be.and_then(|x| x.int("pairlead")).unwrap_or(0) != 0;
    let points = |be: Option<&Compound>, to: [i32; 3]| be.is_some_and(|x| x.int("pairx") == Some(to[0] as i64) && x.int("pairz") == Some(to[2] as i64));
    match (lead(ba), lead(bb)) {
        (true, false) => return Some(true),
        (false, true) => return Some(false),
        _ => {}
    }
    match (points(ba, b), points(bb, a)) {
        (true, false) => Some(true),
        (false, true) => Some(false),
        _ => None,
    }
}

/// ラージチェストの並びの決まり（BDS 1.26.70.3 と同じ）:
/// - pairlead:1 の方が先（0〜26）。BDS は先に置いた方を pairlead:1 にし、開いたとき・スクリプトの 54 マスの入れ物・保存の
///   どれでも pairlead:1 の方を前の 27 マスにする（12/14 BDS で 4 向き×置く順 2 通りを作って確かめた。向きでは決まらない）。
/// - pairlead が決まらない（両方 0・両方 1・記録が無い）ときは、pairx/pairz を持つ方だけなら先（BDS の保存は pairlead:1 の側だけが
///   pairx/pairz を持つことが多い）。それでも決まらなければ、向きの右側にある方が先（前の KDS の決まり）。
/// 前の KDS は向きだけで決めていたので、BDS で作ったラージチェストの半分ほどで上下（左右のチェスト）が入れ替わって見えていた（12/14 Earth）。
pub(crate) fn chest_order_by(blocks: &crate::data::Blocks, a: [i32; 3], b: [i32; 3], rid: u32, ba: Option<&Compound>, bb: Option<&Compound>) -> Vec<[i32; 3]> {
    match a_first_by_record(a, b, ba, bb) {
        Some(true) => return vec![a, b],
        Some(false) => return vec![b, a],
        None => {}
    }
    let facing = Dir::from_name(state::get_s(blocks, rid, "minecraft:cardinal_direction").unwrap_or("north")).unwrap_or(Dir::N);
    if side(a, facing.right().face()) == b {
        vec![b, a]
    } else {
        vec![a, b]
    }
}

/// 読み込む（すでに読み込んでいればその鍵）
fn load(c: &Ctx, bw: &mut BlockWorld, p: [i32; 3], rid: u32, be_id: &'static str) -> [i32; 3] {
    if let Some(k) = bw.part_of.get(&p) {
        return *k;
    }
    let s = c.shared;
    let parts = match (be_id, chest_pair(c, p, rid)) {
        ("Chest", Some(q)) if !bw.part_of.contains_key(&q) => chest_order(c, p, q, rid),
        _ => vec![p],
    };
    let size = entity::container_size(be_id);
    let mut items = vec![];
    let mut smelter = None;
    let mut brewer = None;
    for &q in &parts {
        crate::game::loot::unpack_at(s, q);
    }
    for &q in &parts {
        let be = c.w.block_entity(q, &s.blocks, s.fallback_block).unwrap_or_default();
        items.extend(entity::items_from_nbt(&be, size, &s.tables));
        if entity::is_smelter(be_id) {
            smelter = Some(entity::Smelter::from_nbt(&be));
        }
        if be_id == "BrewingStand" {
            brewer = Some(entity::Brewer::from_nbt(&be));
        }
    }
    let key = parts[0];
    for &q in &parts {
        bw.part_of.insert(q, key);
    }
    bw.loaded.insert(key, Loaded { id: be_id, parts, items, smelter, brewer, viewers: vec![], dirty: false });
    key
}

#[allow(clippy::too_many_arguments)]
fn open_container(c: &Ctx, bw: &mut BlockWorld, sessions: &mut HashMap<ConnId, Session>, id: ConnId, p: [i32; 3], rid: u32, be_id: &'static str, out: &mut Outbox) {
    if crate::java::is_java(id) && sessions[&id].container.is_some_and(|r| r.pos == p) {
        return;
    }
    if !ready_screen(c, bw, sessions, id, out) {
        return;
    }
    let shared = c.shared;
    let key = load(c, bw, p, rid, be_id);
    let w = bw.window();
    let ty = entity::container_type(be_id);
    let l = bw.loaded.get_mut(&key).unwrap();
    let first = l.viewers.is_empty();
    l.viewers.push((id, w));
    let items = l.items.clone();
    let parts = l.parts.clone();
    let sm = l.smelter.clone();
    let br = l.brewer.clone();
    let me = sessions.get_mut(&id).unwrap();
    me.container = Some(OpenRef { pos: p, window: w, ty });
    me.inv.opened = Some(vec![None; items.len()]);
    me.inv.opened_id = be_id.to_string();
    for (i, s) in items.into_iter().enumerate() {
        me.inv.set(Inv::Opened, i, s);
    }
    out.push(id, pk::container_open(w, ty, p, -1));
    out.push(id, inv::inventory_content(w as u32, me.inv.opened.as_ref().unwrap(), &shared.tables));
    if let Some(sm) = sm {
        out.push(id, container_set_data(w, 0, sm.cook_time));
        out.push(id, container_set_data(w, 1, sm.burn_time));
        out.push(id, container_set_data(w, 2, sm.burn_duration));
    }
    // 醸造台: 0 = 醸造の残り時間・1 = 燃料・2 = 燃料の最大
    if let Some(b) = br {
        out.push(id, container_set_data(w, 0, b.brew_time));
        out.push(id, container_set_data(w, 1, b.fuel));
        out.push(id, container_set_data(w, 2, b.fuel_total));
    }
    if first {
        open_anim(c, sessions, &parts, be_id, true, out);
    }
    crate::script::events::container(&sessions[&id], shared, p, true);
}

/// エンダーチェストを開いている人の数（次元・位置 → 人数）。ふたの開け閉めに使う
static ENDER_VIEWERS: std::sync::Mutex<Option<HashMap<(i32, [i32; 3]), u32>>> = std::sync::Mutex::new(None);

/// エンダーチェスト: その人の中身（PlayerInventory.ender）を 27 か所の窓で見せる。中身は閉じるときに戻す（動かすたびにも写す）
fn open_ender(c: &Ctx, bw: &mut BlockWorld, sessions: &mut HashMap<ConnId, Session>, id: ConnId, p: [i32; 3], out: &mut Outbox) {
    if crate::java::is_java(id) && sessions[&id].container.is_some_and(|r| r.pos == p) {
        return;
    }
    if !ready_screen(c, bw, sessions, id, out) {
        return;
    }
    let w = bw.window();
    let me = sessions.get_mut(&id).unwrap();
    let items = me.inv.ender.clone();
    me.container = Some(OpenRef { pos: p, window: w, ty: 0 });
    me.inv.opened = Some(vec![None; items.len()]);
    me.inv.opened_id.clear();
    me.inv.ender_open = true;
    for (i, s) in items.into_iter().enumerate() {
        me.inv.set(Inv::Opened, i, s);
    }
    out.push(id, pk::container_open(w, 0, p, -1));
    out.push(id, inv::inventory_content(w as u32, me.inv.opened.as_ref().unwrap(), &c.shared.tables));
    let dim = me.dim;
    let first = {
        let mut g = ENDER_VIEWERS.lock().unwrap();
        let n = g.get_or_insert_with(HashMap::new).entry((dim, p)).or_insert(0);
        *n += 1;
        *n == 1
    };
    if first {
        out.broadcast(sessions, &block_event(p, 1, 1), None);
        out.broadcast(sessions, &sound("enderchest.open", p, c.get(p) as i32), None);
    }
    crate::script::events::container(&sessions[&id], c.shared, p, true);
}

/// エンダーチェストを閉じた（close_container から）。中身を戻し、最後の人ならふたを閉じる
fn close_ender(c: &Ctx, sessions: &mut HashMap<ConnId, Session>, id: ConnId, r: OpenRef, out: &mut Outbox) {
    let Some(me) = sessions.get_mut(&id) else { return };
    if let Some(v) = me.inv.opened.take() {
        me.inv.ender = v.into_iter().map(|x| x.filter(|x| !x.is_empty())).collect();
        me.inv.ender.resize(27, None);
    }
    me.inv.ender_open = false;
    let dim = me.dim;
    let last = {
        let mut g = ENDER_VIEWERS.lock().unwrap();
        let m = g.get_or_insert_with(HashMap::new);
        let n = m.entry((dim, r.pos)).or_insert(1);
        *n = n.saturating_sub(1);
        let last = *n == 0;
        if last {
            m.remove(&(dim, r.pos));
        }
        last
    };
    if last {
        out.broadcast(sessions, &block_event(r.pos, 1, 0), None);
        out.broadcast(sessions, &sound("enderchest.closed", r.pos, c.get(r.pos) as i32), None);
    }
    crate::script::events::container(&sessions[&id], c.shared, r.pos, false);
}

/// 開く・閉じる見た目と音（チェスト・シュルカーは BlockEvent、樽は open_bit）
fn open_anim(c: &Ctx, sessions: &HashMap<ConnId, Session>, parts: &[[i32; 3]], be_id: &str, open: bool, out: &mut Outbox) {
    let p = parts[0];
    match be_id {
        "Chest" => {
            for &q in parts {
                out.broadcast(sessions, &block_event(q, 1, open as i32), None);
            }
            // 音の data はそのブロックの番号（BDS 1.26.70.3。樽は開いた/閉じた後の番号）
            out.broadcast(sessions, &sound(if open { "chest.open" } else { "chest.closed" }, p, c.get(p) as i32), None);
        }
        "ShulkerBox" => {
            out.broadcast(sessions, &block_event(p, 1, open as i32), None);
            out.broadcast(sessions, &sound(if open { "shulkerbox.open" } else { "shulkerbox.closed" }, p, c.get(p) as i32), None);
        }
        "Barrel" => {
            let r = c.get(p);
            if c.name(r) == "barrel" {
                put(c, sessions, out, p, state::set(&c.shared.blocks, r, &[("open_bit", V::B(open))]));
            }
            out.broadcast(sessions, &sound(if open { "block.barrel.open" } else { "block.barrel.close" }, p, c.get(p) as i32), None);
        }
        _ => {}
    }
}

/// 新しい画面を開く前に必ず通す。false なら何も開かない（Session::screen_gate）。
/// true のとき、前の画面の扱いはもう残っていない（2 つの画面が同じ inv.opened を指すことは無い）
fn ready_screen(c: &Ctx, bw: &mut BlockWorld, sessions: &mut HashMap<ConnId, Session>, id: ConnId, out: &mut Outbox) -> bool {
    use crate::game::session::ScreenGate;
    // Java は「開く」だけで前の画面が置き換わる（返事を待たない）
    if crate::java::is_java(id) {
        if let Some(me) = sessions.get_mut(&id) {
            if me.trading.take().is_some() {
                me.return_trade_inputs(c.shared);
            }
        }
        close_container(c, bw, sessions, id, out, true);
        return true;
    }
    let Some(me) = sessions.get_mut(&id) else { return false };
    match me.screen_gate() {
        ScreenGate::Free => true,
        ScreenGate::Wait => false,
        ScreenGate::Stale => {
            eprintln!("{}: 開いたままの扱いの画面を片付けて、次の画面を開く（ブロック {:?}・モブ {:?}・取引 {}・持ち物 {}）", me.identity.display_name, me.container, me.entity_inv, me.trading.is_some(), me.inv_opened);
            // クライアントに画面は無いので、閉じる合図は送らない（送ると、返事の前に次の ContainerOpen が並ぶ）。
            // 「閉じた」の返事を待ったままのクライアントは次の画面を出さないので、返事だけは先に送る
            let open = [me.container.map(|r| r.window), me.entity_inv.map(|e| e.1), me.trading.as_ref().map(|t| t.window), me.inv_opened.then_some(0)];
            for w in std::mem::take(&mut me.closed).into_iter().chain(open.into_iter().flatten()) {
                out.push(id, pk::container_close(w, 247, false));
            }
            me.inv_opened = false;
            if me.trading.take().is_some() {
                me.return_trade_inputs(c.shared);
            }
            me.return_grid(c.shared);
            crate::game::mobs::ride::end_entity_screen(me, id, out, false);
            close_container(c, bw, sessions, id, out, false);
            true
        }
    }
}

/// ready_screen を、ブロックの外（モブの持ち物・取引・自分の持ち物）から呼ぶ
pub(crate) fn ready_screen_for(shared: &Shared, sessions: &mut HashMap<ConnId, Session>, id: ConnId, out: &mut Outbox) -> bool {
    let Some(dim) = sessions.get(&id).map(|s| s.dim) else { return false };
    let _dim = super::dim::enter(dim);
    // ワールドが無い（単体試験だけ）なら、片付けるブロックの画面も無い
    let Some(c) = Ctx::new(shared) else {
        return sessions.get_mut(&id).is_some_and(|s| s.screen_gate() == crate::game::session::ScreenGate::Free);
    };
    let mut bw = shared.bw().lock().unwrap();
    ready_screen(&c, &mut bw, sessions, id, out)
}

/// 閉じる。server_side なら閉じる合図もこちらから送る。
fn close_container(c: &Ctx, bw: &mut BlockWorld, sessions: &mut HashMap<ConnId, Session>, id: ConnId, out: &mut Outbox, server_side: bool) {
    let Some(me) = sessions.get_mut(&id) else { return };
    // モブ・乗り物の持ち物を開いた扱いが残っていれば、先に終わらせる
    if server_side {
        crate::game::mobs::ride::end_entity_screen(me, id, out, true);
    }
    let Some(r) = me.container.take() else { return };
    if server_side {
        me.closing_sent(r.window);
    }
    if me.inv.ender_open {
        if server_side {
            out.push(id, pk::container_close(r.window, r.ty, true));
        }
        return close_ender(c, sessions, id, r, out);
    }
    me.inv.opened = None;
    me.inv.opened_id.clear();
    if server_side {
        out.push(id, pk::container_close(r.window, r.ty, true));
    }
    if bw.part_of.contains_key(&r.pos) {
        crate::script::events::container(&sessions[&id], c.shared, r.pos, false);
    }
    let Some(&key) = bw.part_of.get(&r.pos) else { return };
    let Some(l) = bw.loaded.get_mut(&key) else { return };
    l.viewers.retain(|(v, _)| *v != id);
    if l.viewers.is_empty() {
        let (parts, be_id) = (l.parts.clone(), l.id);
        open_anim(c, sessions, &parts, be_id, false, out);
        flush_one(c, bw, key);
        unload_if_idle(c, bw, key);
    }
}

/// 開いている入れ物（チェスト・樽・シュルカーボックス・かまどなど）を全員ぶん、こちらから閉じる（中身を書き出し・ふたを閉じ・ContainerClose を送る）。
/// 本体の入れ替え（SIGUSR1）と止めるときに使う。BDS には入れ替えが無く、止めるときは入っている人を切る＝入れ物は閉じられる。
/// 入れ替えでは閉じずに次の本体へ移っていて、クライアントの画面だけが開いたまま残っていた（12/19 #1589）
pub fn close_all_open(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox) {
    let open: Vec<(ConnId, i32)> = sessions.iter().filter(|(_, s)| s.container.is_some()).map(|(&id, s)| (id, s.dim)).collect();
    for (id, dim) in open {
        let _dim = super::dim::enter(dim);
        let Some(c) = Ctx::new(shared) else { continue };
        let mut bw = shared.bw().lock().unwrap();
        close_container(&c, &mut bw, sessions, id, out, true);
    }
}

/// エンチャントテーブルのまわりの本棚の数（dragonfly の searchBookshelves。間は空気、最大 15）
fn bookshelves(c: &Ctx, pos: [i32; 3]) -> i32 {
    // 本棚の力を通す物（BDS 1.26.70.3 で 100 種ほど置いて測った。草・花・松明・レール・柵・コケのカーペットなどは塞ぐ）
    let open = |p: [i32; 3]| {
        let r = c.get(p);
        let n = c.name(r);
        c.is_air(r)
            || matches!(n, "water" | "flowing_water" | "snow_layer" | "daylight_detector" | "daylight_detector_inverted")
            || n.starts_with("light_block")
            || n.ends_with("_slab")
            || n.ends_with("_pressure_plate")
            || n.ends_with("trapdoor")
            || (n.ends_with("_carpet") && !matches!(n, "moss_carpet" | "pale_moss_carpet"))
    };
    let is = |d: [i32; 3], name: &str| c.name(c.get([pos[0] + d[0], pos[1] + d[1], pos[2] + d[2]])) == name;
    let mut n = 0;
    for x in -1..=1 {
        for z in -1..=1 {
            // 台のとなりの列は、台の高さとその上の両方が空いていること（BDS 1.26.70.3: 下だけガラス・上だけガラス、
            // どちらでも上下 2 段の本棚がどれも効かない。前は塞いだ段の分だけ減った）
            if (x == 0 && z == 0) || (0..=1).any(|y| !open([pos[0] + x, pos[1] + y, pos[2] + z])) {
                continue;
            }
            for y in 0..=1 {
                n += is([x * 2, y, z * 2], "bookshelf") as i32;
                if x != 0 && z != 0 {
                    n += is([x * 2, y, z], "bookshelf") as i32;
                    n += is([x, y, z * 2], "bookshelf") as i32;
                }
                if n >= 15 {
                    return 15;
                }
            }
        }
    }
    n
}

/// 金床を使った: 音を出し、12% で一段傷む（anvil → chipped → damaged → 壊れる）
fn anvil_used(c: &Ctx, sessions: &mut HashMap<ConnId, Session>, id: ConnId, out: &mut Outbox, rng: &mut Rng) {
    let Some(r) = sessions.get(&id).and_then(|s| s.container) else { return };
    let rid = c.get(r.pos);
    let n = c.name(rid);
    if !n.ends_with("anvil") {
        return;
    }
    let creative = sessions.get(&id).is_some_and(|s| s.game_mode == 1);
    if creative || rng.f32() >= 0.12 {
        out.broadcast(sessions, &pk::level_event(1021, [r.pos[0] as f32, r.pos[1] as f32, r.pos[2] as f32], 0), None);
        return;
    }
    let next = match n {
        "anvil" => Some("minecraft:chipped_anvil"),
        "chipped_anvil" => Some("minecraft:damaged_anvil"),
        _ => None,
    };
    match next.and_then(|nn| state::rename(&c.shared.blocks, rid, nn)) {
        Some(nr) => {
            put(c, sessions, out, r.pos, nr);
            out.broadcast(sessions, &pk::level_event(1021, [r.pos[0] as f32, r.pos[1] as f32, r.pos[2] as f32], 0), None);
        }
        None => {
            // 壊れた: 閉じて空気に
            if let Some(me) = sessions.get_mut(&id) {
                me.container = None;
                me.closing_sent(r.window);
                out.push(id, pk::container_close(r.window, r.ty, true));
            }
            put(c, sessions, out, r.pos, c.shared.air);
            out.broadcast(sessions, &pk::level_event(1020, [r.pos[0] as f32, r.pos[1] as f32, r.pos[2] as f32], 0), None);
        }
    }
}

/// 火のついた見た目のかまど・溶鉱炉・燻製器か
fn lit_smelter(c: &Ctx, p: [i32; 3]) -> bool {
    matches!(c.name(c.get(p)).trim_start_matches("minecraft:"), "lit_furnace" | "lit_blast_furnace" | "lit_smoker")
}

fn unload_if_idle(c: &Ctx, bw: &mut BlockWorld, key: [i32; 3]) {
    let t = &c.shared.tables;
    let idle = {
        let Some(l) = bw.loaded.get(&key) else { return };
        let active = match (&l.smelter, &l.brewer) {
            (Some(sm), _) => entity::smelter_active(sm, &l.items, l.id, bw.smelt.get_or_insert_with(entity::SmeltTable::load), t),
            (_, Some(b)) => entity::brewer_active(b, &l.items, t),
            _ => false,
        };
        // 火のついた見た目のままでは手放さない（次の tick で消えた見た目へ戻す）
        let lit = l.smelter.is_some() && lit_smelter(c, key);
        l.viewers.is_empty() && !active && !lit
    };
    if idle {
        flush_one(c, bw, key);
        if let Some(l) = bw.loaded.remove(&key) {
            for q in l.parts {
                bw.part_of.remove(&q);
            }
        }
    }
}

/// 中身をワールドのブロックエンティティへ書く。
fn flush_one(c: &Ctx, bw: &mut BlockWorld, key: [i32; 3]) {
    let Some(l) = bw.loaded.get_mut(&key) else { return };
    if !l.dirty {
        return;
    }
    l.dirty = false;
    let s = c.shared;
    let size = entity::container_size(l.id);
    for (i, &q) in l.parts.iter().enumerate() {
        let mut be = c.w.block_entity(q, &s.blocks, s.fallback_block).unwrap_or_default();
        be.insert("id", Value::String(entity::saved_id(l.id).into()));
        let end = ((i + 1) * size).min(l.items.len());
        be.insert("Items", entity::items_to_nbt(&l.items[i * size..end], &s.tables, &s.blocks));
        if let Some(sm) = &l.smelter {
            sm.to_nbt(&mut be);
        }
        if let Some(b) = &l.brewer {
            b.to_nbt(&mut be);
        }
        c.w.set_block_entity(q, Some(be), &s.blocks, s.fallback_block);
    }
}

/// 中身を動かした人の持ち物（opened）から、入れ物と、ほかに開いている人へ写す。
fn container_changed(c: &Ctx, bw: &mut BlockWorld, sessions: &mut HashMap<ConnId, Session>, id: ConnId, out: &mut Outbox) {
    // エンダーチェストは自分の中身へ写すだけ（ほかの人とは分かち合わない）
    if let Some(me) = sessions.get_mut(&id) {
        if me.inv.ender_open {
            if let Some(v) = me.inv.opened.clone() {
                me.inv.ender = v.into_iter().map(|x| x.filter(|x| !x.is_empty())).collect();
                me.inv.ender.resize(27, None);
            }
            return;
        }
    }
    let Some(me) = sessions.get(&id) else { return };
    let (Some(r), Some(opened)) = (me.container, me.inv.opened.clone()) else { return };
    let Some(&key) = bw.part_of.get(&r.pos) else { return };
    let Some(l) = bw.loaded.get_mut(&key) else { return };
    let mut changed = vec![];
    let mut xp = 0;
    for (i, s) in opened.iter().enumerate().take(l.items.len()) {
        if !same(&l.items[i], s) {
            // かまど・溶鉱炉・燻製器の出来上がりを取った: 取った数の経験値と、ホッパーが抜いた分のたまった経験値
            if i == 2 {
                if let (Some(sm), Some(old)) = (l.smelter.as_mut(), l.items[2].as_ref()) {
                    let left = s.as_ref().filter(|x| x.id == old.id).map(|x| x.count as i32).unwrap_or(0);
                    if left < old.count as i32 {
                        xp = std::mem::take(&mut sm.xp) + (old.count as i32 - left) * entity::smelt_xp(c.shared.tables.name(old.id));
                    }
                }
            }
            l.items[i] = s.clone().filter(|x| !x.is_empty());
            changed.push(i);
        }
    }
    if changed.is_empty() {
        return;
    }
    l.dirty = true;
    let viewers = l.viewers.clone();
    let items: Vec<(usize, Option<Stack>)> = changed.iter().map(|&i| (i, l.items[i].clone())).collect();
    send_slots(c, sessions, &viewers, Some(id), &items, out);
    let n = entity::xp_points(xp, &mut Rng::new());
    if n > 0 {
        if let Some(me) = sessions.get_mut(&id) {
            // その場で足さず、目の所にオーブで出す（BDS 1.26.70.3 12/23・gt-ops/OpXz: 出る所は人の 1.62 上・分け方は split・修繕にも入る）
            me.body.orb_xp += n;
        }
    }
    // シュルカーボックスなどに持ち物を入れたら、すぐ書く（止まっても消えないように）
    flush_one(c, bw, key);
}

/// ほかに開いている人の持ち物を変えて、InventorySlot を送る。
fn send_slots(c: &Ctx, sessions: &mut HashMap<ConnId, Session>, viewers: &[(ConnId, u8)], except: Option<ConnId>, items: &[(usize, Option<Stack>)], out: &mut Outbox) {
    for &(v, w) in viewers {
        if Some(v) == except {
            continue;
        }
        let Some(s) = sessions.get_mut(&v) else { continue };
        if s.inv.opened.is_none() {
            continue;
        }
        for (i, it) in items {
            s.inv.set(Inv::Opened, *i, it.clone());
            let now = s.inv.opened.as_ref().and_then(|o| o.get(*i).cloned()).flatten();
            out.push(v, inv::inventory_slot(w as u32, *i as u32, &now, &c.shared.tables));
        }
    }
}

/// /setblock・/fill で置いたチェストも組にする（BDS は組にする。12/8 BDS で撮った: 同じ向き・横並び・相手が組でなければ）
pub fn pair_placed_chests(shared: &Shared, sessions: &mut HashMap<ConnId, Session>, ps: &[[i32; 3]], out: &mut Outbox) {
    let Some(c) = Ctx::new(shared) else { return };
    let mut bw = shared.bw().lock().unwrap();
    for &p in ps {
        let r = c.get(p);
        let n = c.name(r);
        if matches!(n, "chest" | "trapped_chest") || n.ends_with("copper_chest") {
            pair_chest(&c, &mut bw, sessions, p, r, out, ps);
        }
    }
}

/// 置いたチェストを、隣の同じ向きのチェストと組にする（dragonfly の Chest.UseOnBlock）。
/// pairlead（ラージチェストの前の 27 マス）は先にあった方（BDS 1.26.70.3。12/14 スクリプトで置く順を変えて 8 通り確かめた:
/// 向きに関係なく先に置いた方が pairlead:1）。batch: 同じコマンドで一緒に置いた位置（/fill）。相手も一緒に置いたなら
/// 座標の小さい方（/fill は小さい方から置く。12/8 撮った: 北向き x=0 と 1 → 0、東向き z=4 と 5 → 4）
fn pair_chest(c: &Ctx, bw: &mut BlockWorld, sessions: &mut HashMap<ConnId, Session>, p: [i32; 3], rid: u32, out: &mut Outbox, batch: &[[i32; 3]]) {
    let s = c.shared;
    let facing = Dir::from_name(state::get_s(&s.blocks, rid, "minecraft:cardinal_direction").unwrap_or("north")).unwrap_or(Dir::N);
    for d in [facing.left(), facing.right()] {
        let q = side(p, d.face());
        let qr = c.get(q);
        if c.name(qr) != c.name(rid) || state::get_s(&s.blocks, qr, "minecraft:cardinal_direction") != Some(facing.name()) {
            continue;
        }
        let qbe = c.w.block_entity(q, &s.blocks, s.fallback_block).unwrap_or_else(|| {
            let mut b = Compound::new();
            b.insert("id", Value::String("Chest".into()));
            b.insert("Items", Value::List(10, vec![]));
            b
        });
        if qbe.get("pairx").is_some() && chest_pair(c, q, qr).is_some() {
            continue; // もう組になっている
        }
        // 相手を開いている人がいれば閉じてもらう（中身の並びが変わるので）
        force_close_at(c, bw, sessions, q, out);
        let order = if batch.contains(&q) && (p[0], p[2]) < (q[0], q[2]) { vec![p, q] } else { vec![q, p] };
        for (i, &(a, b)) in [(p, q), (q, p)].iter().enumerate() {
            let mut be = if i == 0 { c.w.block_entity(a, &s.blocks, s.fallback_block).unwrap_or_default() } else { qbe.clone() };
            be.insert("id", Value::String("Chest".into()));
            be.insert("pairx", Value::Int(b[0]));
            be.insert("pairz", Value::Int(b[2]));
            be.insert("pairlead", Value::Byte((order[0] == a) as i8));
            c.w.set_block_entity(a, Some(be.clone()), &s.blocks, s.fallback_block);
            out.broadcast(sessions, &block_actor_data(a, &with_pos(&be, a)), None);
        }
        return;
    }
}

/// その位置の入れ物を開いている人を全員閉じて、書き出して手放す。
fn force_close_at(c: &Ctx, bw: &mut BlockWorld, sessions: &mut HashMap<ConnId, Session>, p: [i32; 3], out: &mut Outbox) {
    let Some(&key) = bw.part_of.get(&p) else { return };
    let viewers: Vec<ConnId> = bw.loaded.get(&key).map(|l| l.viewers.iter().map(|v| v.0).collect()).unwrap_or_default();
    for v in viewers {
        close_container(c, bw, sessions, v, out, true);
    }
    flush_one(c, bw, key);
    if let Some(l) = bw.loaded.remove(&key) {
        for q in l.parts {
            bw.part_of.remove(&q);
        }
    }
}

// ---- 看板 ----

fn sign_edit(c: &Ctx, sessions: &HashMap<ConnId, Session>, id: ConnId, p: [i32; 3], data: &Compound, out: &mut Outbox) {
    sign_closed(id);
    let Some(me) = sessions.get(&id) else { return };
    let rid = c.get(p);
    let n = c.name(rid);
    if !n.ends_with("_sign") || !may_interact(me, p) || data.str("id").is_some_and(|x| x != "Sign" && x != "HangingSign") {
        return;
    }
    let s = c.shared;
    let mut be = c.w.block_entity(p, &s.blocks, s.fallback_block).unwrap_or_default();
    if be.int("IsWaxed") == Some(1) {
        return;
    }
    sign_fill(&mut be, n.ends_with("hanging_sign"));
    for k in ["FrontText", "BackText"] {
        let Some(text) = data.compound(k).and_then(|t| t.str("Text")) else { continue };
        let text = text.trim_end_matches('\n');
        if text.len() > 256 {
            return;
        }
        let mut side = be.compound(k).cloned().unwrap_or_default();
        side.insert("Text", Value::String(text.to_string()));
        side.insert("TextOwner", Value::String(me.identity.xuid.clone()));
        if side.get("SignTextColor").is_none() {
            side.insert("SignTextColor", Value::Int(-16777216));
        }
        be.insert(k, Value::Compound(side));
    }
    c.w.set_block_entity(p, Some(be.clone()), &s.blocks, s.fallback_block);
    out.broadcast(sessions, &block_actor_data(p, &with_pos(&be, p)), None);
}

// ---- 壊したあと ----

/// 落とす物の表（dragonfly.json）に無いブロックの、自分自身のドロップ（ボタン・壁の看板・はしご・レール・たいまつなど）。
/// iron_door / iron_trapdoor はプレイヤーが壊すときはつるはしが要るので、支えが無くなったときだけ（detached）。
fn self_drop(c: &Ctx, rid: u32, detached: bool) -> Option<Stack> {
    let n = c.name(rid);
    let item = if n.ends_with("_button")
        || n.ends_with("hanging_sign")
        || n.ends_with("rail")
        || n == "ladder"
        || n == "flower_pot"
        || n.starts_with("colored_torch_")
        || n == "underwater_torch"
        || n == "torchflower"
        || n == "wildflowers"
        || n == "cactus_flower"
        || n == "pale_moss_carpet"
        || (detached && speleothem::is(n))
        // 氷の結晶: 支えを失うと自分を落とす（BDS 1.26.70.3 で見た。id 855）
        || (detached && n == "ice_crystal")
        // 石臼: 素手では落ちないが、支えを失うと落ちる（BDS 1.26.70.3。12/22）
        || (detached && n == "grindstone")
    {
        n.to_string()
    } else if n == "wall_sign" {
        "oak_sign".into()
    } else if n == "darkoak_wall_sign" {
        "dark_oak_sign".into()
    } else if let Some(w) = n.strip_suffix("_wall_sign") {
        format!("{w}_sign")
    } else if detached && n == "iron_door" && state::get_i(&c.shared.blocks, rid, "upper_block_bit") != Some(1) {
        n.to_string()
    } else if detached && n == "iron_trapdoor" {
        n.to_string()
    } else {
        return None;
    };
    let t = &c.shared.tables;
    let info = t.by_name(&format!("minecraft:{item}"))?;
    Some(Stack { id: info.id, meta: 0, count: 1, block_rid: t.item_block(&format!("minecraft:{item}"), 0), nbt: None, stack_id: 0 })
}


thread_local! {
    /// いまプレイヤーが壊しているブロックの、壊した人とシルクタッチか（broken の間だけ。巣のミツバチ: removed_be）
    static BREAKER: std::cell::Cell<Option<(ConnId, bool)>> = const { std::cell::Cell::new(None) };
    /// クリエイティブのプレイヤーが壊している（broken の間だけ。ミツバチの入った巣は Occupants つきで落とす）
    static CREATIVE_BREAK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// ブロックを壊した（もう空気にしてある）あとの後始末。drops はプレイヤーの手で出るドロップ（変えてよい）。
/// by = 壊した人と、シルクタッチの道具か（巣の中のミツバチをアイテムに入れるか・外に出して怒らせるか）。
#[allow(clippy::too_many_arguments)]
pub fn broken(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, p: [i32; 3], old: u32, survival: bool, by: Option<(ConnId, bool)>, drops: &mut Vec<Stack>, out: &mut Outbox, ents: &mut Entities, rng: &mut Rng) {
    BREAKER.with(|b| b.set(by));
    CREATIVE_BREAK.with(|b| b.set(by.is_some() && !survival));
    broken_inner(sessions, shared, p, old, survival, drops, out, ents, rng);
    BREAKER.with(|b| b.set(None));
    CREATIVE_BREAK.with(|b| b.set(false));
}

#[allow(clippy::too_many_arguments)]
fn broken_inner(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, p: [i32; 3], old: u32, survival: bool, drops: &mut Vec<Stack>, out: &mut Outbox, ents: &mut Entities, rng: &mut Rng) {
    let Some(c) = Ctx::new(shared) else { return };
    let mut bw = shared.bw().lock().unwrap();
    // サバイバルで壊したのに表にドロップが無いもの（ボタン・壁の看板など）
    if drops.is_empty() && survival {
        drops.extend(self_drop(&c, old, false));
    }
    // クリエイティブでも中身の入ったシュルカーボックス・ミツバチの入った巣は、それごと落とす（BDS 1.26.70.3。
    // 空なら何も落とさない。中身・Occupants は removed_be で付ける）
    let n = c.name(old);
    if !survival && (n.ends_with("shulker_box") || matches!(n, "beehive" | "bee_nest")) {
        // 開いている人がいれば閉じて、いまの中身をワールドへ書いてから見る（after_remove でも同じことをする）
        force_close_at(&c, &mut bw, sessions, p, out);
        let key = if n.ends_with("shulker_box") { "Items" } else { "Occupants" };
        let full = c.w.block_entity(p, &shared.blocks, shared.fallback_block).is_some_and(|be| matches!(be.get(key), Some(Value::List(_, l)) if !l.is_empty()));
        // self_drop はシュルカーボックスを知らない（None になり、13 日まで何も落ちていなかった）。ブロックと同じ名前のアイテムを作る
        if full {
            let t = &shared.tables;
            let item = format!("minecraft:{}", c.name(old));
            if let Some(info) = t.by_name(&item) {
                drops.push(Stack { id: info.id, meta: 0, count: 1, block_rid: t.item_block(&item, 0), nbt: None, stack_id: 0 });
            }
        }
    }
    // 飾り壺を道具（剣・斧・ツルハシ・シャベル・クワ・トライデント・メイス）で壊すと割れて、陶片（無地はレンガ）4 つになる
    // （BDS 1.26.70.3: ツルハシで壊すとレンガ 4 つ）
    if survival && c.name(old) == "decorated_pot" {
        let by = BREAKER.with(|b| b.get()).map(|(id, _)| id);
        let tool = by.and_then(|id| sessions.get(&id)).and_then(|me| me.inv.held()).map(|h| shared.tables.name(h.id).to_string()).is_some_and(|n| {
            ["_sword", "_axe", "_pickaxe", "_shovel", "_hoe"].iter().any(|t| n.ends_with(t)) || matches!(n.as_str(), "minecraft:trident" | "minecraft:mace")
        });
        let silk = BREAKER.with(|b| b.get()).is_some_and(|(_, s)| s);
        if tool && silk {
            // シルクタッチなら割れずに壺ごと落ちる（BDS 1.26.70.3: ツルハシ＋シルクタッチ → decorated_pot 1）
            if !drops.iter().any(|d| shared.tables.name(d.id) == "minecraft:decorated_pot") {
                if let Some(info) = shared.tables.by_name("minecraft:decorated_pot") {
                    drops.push(Stack { id: info.id, meta: 0, count: 1, block_rid: shared.tables.item_block("minecraft:decorated_pot", 0), nbt: None, stack_id: 0 });
                }
            }
        } else if tool {
            let sherds: Vec<String> = match c.w.block_entity(p, &shared.blocks, shared.fallback_block).as_ref().and_then(|be| be.get("sherds")) {
                Some(Value::List(_, l)) => l.iter().map(|v| if let Value::String(n) = v { n.clone() } else { String::new() }).collect(),
                _ => vec![],
            };
            drops.retain(|d| shared.tables.name(d.id) != "minecraft:decorated_pot");
            for i in 0..4 {
                let n = sherds.get(i).filter(|n| !n.is_empty()).cloned().unwrap_or_else(|| "minecraft:brick".into());
                if let Some(info) = shared.tables.by_name(&n) {
                    drops.push(Stack { id: info.id, meta: 0, count: 1, block_rid: 0, nbt: None, stack_id: 0 });
                }
            }
        }
    }
    after_remove(&c, &mut bw, sessions, p, old, drops, out, ents, rng);
    let mut extra = vec![];
    // クリエイティブでピストンの頭を壊すと、根元は物を落とさずに消える（BDS 1.26.70.3）。サバイバルは redstone の piston_lost が落とす
    let base = if survival { None } else { place::piston_base(&c, p, old) };
    if let Some(q) = place::other_half(&c, p, old).or(base) {
        // もう片方（ドアの上下・ベッド・2 マスの草花）はドロップなしで消す
        let qr = c.get(q);
        if put(&c, sessions, out, q, shared.air) {
            // ベッドの相方は、角からのかけら 2021（BDS 1.26.70.3。ふつうのベッドもわらのベッドも）
            if matches!(c.name(qr), "bed" | "straw_bed") {
                out.broadcast(sessions, &pk::level_event(2021, [q[0] as f32, q[1] as f32, q[2] as f32], qr as i32), None);
            } else {
                out.broadcast(sessions, &pk::level_event(2001, [q[0] as f32 + 0.5, q[1] as f32 + 0.5, q[2] as f32 + 0.5], qr as i32), None);
            }
            after_remove(&c, &mut bw, sessions, q, qr, &mut extra, out, ents, rng);
            update_around(&c, &mut bw, sessions, q, out, ents, rng, 0);
        }
    }
    update_around(&c, &mut bw, sessions, p, out, ents, rng, 0);
}

/// 消えたブロックのブロックエンティティの後始末（中身を落とす・組を解く・ドロップに色や中身を付ける）。
#[allow(clippy::too_many_arguments)]
fn after_remove(c: &Ctx, bw: &mut BlockWorld, sessions: &mut HashMap<ConnId, Session>, p: [i32; 3], old: u32, drops: &mut Vec<Stack>, out: &mut Outbox, ents: &mut Entities, rng: &mut Rng) {
    let s = c.shared;
    // 開いていれば閉じて書き出す
    force_close_at(c, bw, sessions, p, out);
    crate::game::loot::unpack_at(s, p);
    let be = match c.w.block_entity(p, &s.blocks, s.fallback_block) {
        Some(be) => be,
        // ブロックエンティティの無い旗（/setblock で置いた物）は、色 0・種類 0 の旗として落ちる（BDS 1.26.70.3・12/25 par/bp/KaroRod1）
        None if matches!(c.name(old), "standing_banner" | "wall_banner") => Compound::new().with("id", Value::String("Banner".into())),
        None => return,
    };
    c.w.set_block_entity(p, None, &s.blocks, s.fallback_block);
    removed_be(c, bw, sessions, p, &be, drops, out, ents, rng);
    // 名前（CustomName）は、そのブロック自身のアイテムの tag の display.Name へ（BDS 1.26.70.3: チェスト・樽・シュルカーで確かめた）
    if let Some(name) = be.str("CustomName").filter(|n| !n.is_empty()) {
        let own = format!("minecraft:{}", c.name(old));
        for d in drops.iter_mut() {
            if c.shared.tables.name(d.id) == own {
                let mut tag = d.nbt.clone().unwrap_or_default();
                let mut disp = match tag.get("display") {
                    Some(Value::Compound(x)) => x.clone(),
                    _ => Compound::new(),
                };
                disp.insert("Name", Value::String(name.to_string()));
                tag.insert("display", Value::Compound(disp));
                d.nbt = Some(tag);
            }
        }
    }
}

// ---- ピストン（redstone/engine/piston.rs）----

/// ピストンで動かす・壊す前: 開いている画面を閉じ、中身をワールドへ書いて手放す（読み込んだままだと古い中身で上書きしてしまう）
pub fn piston_detach(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, ps: &[[i32; 3]], out: &mut Outbox) {
    let Some(c) = Ctx::new(shared) else { return };
    let mut bw = shared.bw().lock().unwrap();
    for &p in ps {
        force_close_at(&c, &mut bw, sessions, p, out);
        crate::game::loot::unpack_at(shared, p);
    }
}

/// ピストンで動いて落ち着いた: 燃えているかまど・醸造台を読み込み直して続ける
pub fn piston_attach(shared: &Shared, p: [i32; 3]) {
    let Some(c) = Ctx::new(shared) else { return };
    let rid = c.get(p);
    let Some(id) = entity::be_id(c.name(rid)) else { return };
    if !(entity::is_smelter(id) || id == "BrewingStand") {
        return;
    }
    let mut bw = shared.bw().lock().unwrap();
    let key = load(&c, &mut bw, p, rid, id);
    unload_if_idle(&c, &mut bw, key);
}

/// ピストンで壊れた（ブロックエンティティはエンジンが読んで消してある）
#[allow(clippy::too_many_arguments)]
pub fn piston_broken_be(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, p: [i32; 3], be: &Compound, drops: &mut Vec<Stack>, out: &mut Outbox, ents: &mut Entities, rng: &mut Rng) {
    let Some(c) = Ctx::new(shared) else { return };
    let mut bw = shared.bw().lock().unwrap();
    removed_be(&c, &mut bw, sessions, p, be, drops, out, ents, rng);
}

/// 消えたブロックエンティティの中身の後始末（after_remove とピストンで共通）
#[allow(clippy::too_many_arguments)]
fn removed_be(c: &Ctx, bw: &mut BlockWorld, sessions: &mut HashMap<ConnId, Session>, p: [i32; 3], be: &Compound, drops: &mut Vec<Stack>, out: &mut Outbox, ents: &mut Entities, rng: &mut Rng) {
    let s = c.shared;
    let be = be.clone();
    let id = be.str("id").unwrap_or("").to_string();
    match id.as_str() {
        "ShulkerBox" => {
            // 中身ごとアイテムに。空でも Items:[] を付ける（BDS 1.26.70.3: サバイバルで壊した空のシュルカーも、setblock で置いたものも Items:[]）
            let l = match be.get("Items") {
                Some(Value::List(_, l)) => l.clone(),
                _ => vec![],
            };
            for d in drops.iter_mut() {
                if s.tables.name(d.id).ends_with("shulker_box") {
                    let mut tag = d.nbt.clone().unwrap_or_default();
                    tag.insert("Items", Value::List(10, l.clone()));
                    d.nbt = Some(tag);
                }
            }
        }
        "Beehive" => {
            // BDS 1.26.70.3: シルクタッチで壊すと巣のアイテムの tag に {Occupants:[…]}（ハチごと持ち運べる）。
            // ほかの壊れ方（シルクタッチなし・爆発・ピストン・コマンド）ではハチが外に出る。プレイヤーが壊したならその人に怒る
            // （BDS は怒った音 mob.warning も鳴らす。KDS は前から鳴らしていない）
            let (by, silk) = match BREAKER.with(|b| b.get()) {
                Some((id, silk)) => (Some(id), silk),
                None => (None, false),
            };
            if let Some(occ) = be.get("Occupants").filter(|v| matches!(v, Value::List(_, l) if !l.is_empty())) {
                let mut kept = false;
                // クリエイティブで壊しても、ハチは外に出ず巣のアイテムに入る（BDS 1.26.70.3）
                if silk || CREATIVE_BREAK.with(|b| b.get()) {
                    if let Some(d) = drops.iter_mut().find(|d| matches!(s.tables.name(d.id), "minecraft:beehive" | "minecraft:bee_nest")) {
                        let mut tag = d.nbt.clone().unwrap_or_default();
                        tag.insert("Occupants", occ.clone());
                        d.nbt = Some(tag);
                        kept = true;
                    }
                }
                if !kept {
                    crate::game::mobs::hive::release_all(&mut ents.mobs, s, p, &be, by, rng);
                }
            }
        }
        "Bed" => {
            let color = be.int("color").unwrap_or(0) as u32;
            for d in drops.iter_mut() {
                if s.tables.name(d.id) == "minecraft:bed" {
                    d.meta = color;
                }
            }
        }
        "Banner" => {
            // 色は meta、模様と種類は tag へ（置いたときの tag に戻す）
            let base = be.int("Base").unwrap_or(0) as u32;
            let pats = match be.get("Patterns") {
                Some(Value::List(_, l)) if !l.is_empty() => Some(l.clone()),
                _ => None,
            };
            let ty = be.int("Type").unwrap_or(0) as i32;
            for d in drops.iter_mut() {
                if s.tables.name(d.id) == "minecraft:banner" {
                    d.meta = base;
                    // Type は普通の旗（0）にも付く（無いと、作業台で作った旗と重ならない。12/25 BDS 1.26.70.3 par/bp/KaroRod1）。
                    // BDS は BlockEntityVersion 0 も付けるが、作った旗と別の物になるだけなので付けない
                    let mut tag = d.nbt.clone().unwrap_or_default();
                    if let Some(p) = &pats {
                        tag.insert("Patterns", Value::List(10, p.clone()));
                    }
                    tag.insert("Type", Value::Int(ty));
                    d.nbt = Some(tag);
                }
            }
        }
        "Lectern" => lectern::broken(c, bw, sessions, &be, p, out, ents, rng),
        "FlowerPot" => flowerpot::broken(s, sessions, &be, p, out, ents, rng),
        "Jukebox" => jukebox::broken(s, sessions, &be, p, out, ents, rng),
        "DecoratedPot" | "ChiseledBookshelf" | "Campfire" | "Shelf" => touch::broken(s, sessions, &be, p, out, ents, rng),
        "ItemFrame" | "GlowItemFrame" => {
            // 壊れた額縁の中身（叩かずに壊れた: 支えが無くなった・爆発など）
            if let Some(it) = frame_item(&be, s) {
                if rng.f32() <= float_of(&be, "ItemDropChance", 1.0) {
                    let v = [(rng.f32() - 0.5) * 0.2, 0.2, (rng.f32() - 0.5) * 0.2];
                    ents.spawn_item(s, sessions, out, it, [p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5], v, 10);
                }
            }
        }
        x if entity::container_size(x) > 0 || x == "DataDriven" => {
            // 独自ブロックの入れ物（DataDriven）は場所の数が BE に無いので、Slot の番号のまま全部
            let size = if x == "DataDriven" { 256 } else { entity::container_size(x) };
            // かまど・溶鉱炉・燻製器を壊すと、中のできた物の経験値と、ホッパーが抜いた分のたまった経験値が出る
            // （BDS 1.26.70.3: /setblock destroy で 金 3 個 → 1 つ・残骸 3 個 → 2 つ・金を 10 個抜いたかまど → 2 つのオーブ）
            if entity::is_smelter(x) {
                let done = entity::items_from_nbt(&be, size, &s.tables).into_iter().nth(2).flatten().map(|i| i.count as i32 * entity::smelt_xp(s.tables.name(i.id))).unwrap_or(0);
                let n = entity::xp_points(be.int("StoredXPInt").unwrap_or(0) as i32 + done, rng);
                if n > 0 {
                    ents.orbs.spawn(s, sessions, out, [p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5], n, rng);
                }
            }
            for it in entity::items_from_nbt(&be, size, &s.tables).into_iter().flatten() {
                let v = [(rng.f32() - 0.5) * 0.2, 0.2, (rng.f32() - 0.5) * 0.2];
                let pos = [p[0] as f32 + 0.25 + rng.f32() * 0.5, p[1] as f32 + 0.25 + rng.f32() * 0.5, p[2] as f32 + 0.25 + rng.f32() * 0.5];
                ents.spawn_item(s, sessions, out, it, pos, v, 10);
            }
            // ラージチェストの組を解く
            // 自分を向いている隣のチェストから pairx/pairz を外す（BDS の保存は片側だけ向いていることが多いので、自分が向いていなくても見る）
            if x == "Chest" {
                for q in [[p[0] + 1, p[1], p[2]], [p[0] - 1, p[1], p[2]], [p[0], p[1], p[2] + 1], [p[0], p[1], p[2] - 1]] {
                    let Some(mut qb) = c.w.block_entity(q, &s.blocks, s.fallback_block) else { continue };
                    if qb.int("pairx") != Some(p[0] as i64) || qb.int("pairz") != Some(p[2] as i64) {
                        continue;
                    }
                    force_close_at(c, bw, sessions, q, out);
                    qb.0.retain(|(k, _)| k != "pairx" && k != "pairz" && k != "pairlead");
                    c.w.set_block_entity(q, Some(qb.clone()), &s.blocks, s.fallback_block);
                    out.broadcast(sessions, &block_actor_data(q, &with_pos(&qb, q)), None);
                }
            }
        }
        _ => {}
    }
}

/// 道具なしで壊れたときの落とし物（液体に流された・支えが無くなったなど。src/game/ticking から）。
pub fn natural_drops(shared: &Shared, rid: u32, rng: &mut Rng) -> Vec<Stack> {
    match Ctx::new(shared) {
        Some(c) => natural_drops_c(&c, rid, rng),
        None => shared.tables.drops_for(rid, None, rng).0,
    }
}

fn natural_drops_c(c: &Ctx, rid: u32, rng: &mut Rng) -> Vec<Stack> {
    // gamerule dotiledrops が false なら落とさない（12/22 BDS: 支えの消えた松明・サボテンなど。前の KDS は /setblock と爆発でしか見ていなかった）
    if !c.shared.body.gamerules.bool("dotiledrops") {
        return vec![];
    }
    let n = c.name(rid);
    // BDS 1.26.70.3（12/22 par-loot）: ドア・ヒマワリなどの上の半分は、下が無くなって消えるとき何も落とさない（草・シダの種だけは出る）。
    // コーラスの花も、支えを失う・押される・流されるでは落ちない（手・爆発・destroy では落ちる）
    if matches!(n, "portal" | "chorus_flower" | "bed" | "straw_bed") || (c.i(rid, "upper_block_bit") == Some(1) && !matches!(n, "tall_grass" | "large_fern" | "pale_moss_carpet")) {
        return vec![];
    }
    // クモの巣は水に流されると糸（素手で壊すと何も。BDS 1.26.70.3）
    if n == "web" {
        return c.shared.tables.drops_with_right_tool(rid, rng);
    }
    let (mut drops, _) = c.shared.tables.drops_for(rid, None, rng);
    if drops.is_empty() {
        drops.extend(self_drop(c, rid, true));
    }
    drops
}

/// 大釜のブロックエンティティの中身: (PotionId, PotionType, CustomColor)。
/// PotionId はポーションの番号（無ければ −1）、PotionType は 0 ふつう・1 スプラッシュ・2 残留（入れたことが無ければ −1）、
/// CustomColor は染めた水の色（ARGB。染めていなければ無い）
pub fn cauldron_brew(shared: &Shared, p: [i32; 3]) -> (i16, i16, Option<i32>) {
    let be = Ctx::new(shared).and_then(|c| c.w.block_entity(p, &shared.blocks, shared.fallback_block)).filter(|b| b.str("id") == Some("Cauldron"));
    match be {
        Some(b) => (b.int("PotionId").unwrap_or(-1) as i16, b.int("PotionType").unwrap_or(-1) as i16, b.int("CustomColor").map(|c| c as i32)),
        None => (-1, -1, None),
    }
}

/// 大釜のブロックエンティティ（BDS と同じ形。無ければ作る）を書いて、送るパケットを返す（ticking/cauldron.rs）
pub fn cauldron_be(shared: &Shared, p: [i32; 3]) -> Option<Vec<u8>> {
    cauldron_be_with(shared, p, None)
}

/// 同じ。brew があれば中身（cauldron_brew と同じ並び）を書き換える。
/// 空（目盛り 0）か、水でない中身のときは、ポーションと色は消える（BDS: 種類 PotionType だけは残る）
pub fn cauldron_be_with(shared: &Shared, p: [i32; 3], brew: Option<(i16, i16, Option<i32>)>) -> Option<Vec<u8>> {
    let c = Ctx::new(shared)?;
    let (mut potion, kind, mut color) = brew.unwrap_or_else(|| cauldron_brew(shared, p));
    let r = c.get(p);
    if state::get_i(&shared.blocks, r, "fill_level").unwrap_or(0) == 0 || state::get_s(&shared.blocks, r, "cauldron_liquid").is_some_and(|l| l != "water") {
        potion = -1;
        color = None;
    }
    let mut be = Compound::new();
    be.insert("id", Value::String("Cauldron".into()));
    be.insert("Items", Value::List(10, vec![]));
    be.insert("PotionId", Value::Short(potion));
    be.insert("PotionType", Value::Short(kind));
    if let Some(col) = color {
        be.insert("CustomColor", Value::Int(col));
    }
    c.w.set_block_entity(p, Some(be.clone()), &shared.blocks, shared.fallback_block);
    Some(block_actor_data(p, &with_pos(&be, p)))
}

/// 下がっているつらら・鍾乳石を q から落とす（とけたつらら。src/game/ticking/nature.rs から）
pub fn speleothem_fall(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, q: [i32; 3], out: &mut Outbox, ents: &mut Entities, rng: &mut Rng) {
    let Some(c) = Ctx::new(shared) else { return };
    let mut bw = shared.bw().lock().unwrap();
    speleothem::fall(&c, &mut bw, sessions, q, out, ents, rng, 0);
}

/// 爆発で壊れたベッドの、落とさないほうの半分か（両方とも壊れたら足のほうだけが 1 つ落とす。BDS 1.26.70.3: 合わせて 1 つ）。
/// 頭だけが壊れたなら頭が落とし、残った足は何も落とさずに消える（place::lost_half）
pub fn bed_second_half(shared: &Shared, p: [i32; 3], rid: u32, broken: &[[i32; 3]]) -> bool {
    if !matches!(shared.blocks.by_hash(rid).map(|b| b.name.as_str()), Some("minecraft:bed" | "minecraft:straw_bed")) {
        return false;
    }
    let Some(c) = Ctx::new(shared) else { return false };
    c.i(rid, "head_piece_bit") == Some(1) && place::bed_partner(&c, p, rid).is_some_and(|q| broken.contains(&q))
}

/// 投げたトライデントが鍾乳石・つららに当たった（mobs/arrows.rs から）: 壊してアイテムを落とす。
/// 上を失った下がっている列は落ちる（update_around → speleothem::fall）。壊したら true。
/// Java 26.4 の SpeleothemBlock.onProjectileHit（level.destroyBlock(pos, true)）から。BDS では未確認
pub fn speleothem_hit(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, q: [i32; 3], out: &mut Outbox, ents: &mut Entities, rng: &mut Rng) -> bool {
    let Some(c) = Ctx::new(shared) else { return false };
    let r = c.get(q);
    if !speleothem::is(c.name(r)) {
        return false;
    }
    let mut bw = shared.bw().lock().unwrap();
    if !put(&c, sessions, out, q, place::left_after(&c, r)) {
        return false;
    }
    out.broadcast(sessions, &pk::level_event(2001, [q[0] as f32 + 0.5, q[1] as f32 + 0.5, q[2] as f32 + 0.5], r as i32), None);
    let (mut drops, _) = shared.tables.drops_for(r, None, rng);
    if drops.is_empty() {
        drops.extend(self_drop(&c, r, true));
    }
    if !shared.body.gamerules.bool("dotiledrops") {
        drops.clear();
    }
    for d in drops {
        let v = [(rng.f32() - 0.5) * 0.2, 0.2, (rng.f32() - 0.5) * 0.2];
        ents.spawn_item(shared, sessions, out, d, [q[0] as f32 + 0.5, q[1] as f32 + 0.3, q[2] as f32 + 0.5], v, 10);
    }
    update_around(&c, &mut bw, sessions, q, out, ents, rng, 0);
    true
}

/// 支えを失って壊れたブロックの落とし物の出る位置と勢い。
/// BDS 1.26.70.3（#1594 Earth のサトウキビの回収機を写して測った。ticket-ops/incident-1594-cane/runs/b-lev）:
/// ピストンで壊れた物と同じく、マスの中の 0.15〜0.85 のどこかに、横 ±0.1・上 0.2 の勢いで出る。ただし見えるのは 1 tick 動いたあと
/// （3 段目の物は y 77.48〜77.83・上 0.1568＝(0.2−0.04)×0.98、天井（78）に当たる物は 77.875・上 0）。ピストンで壊れた 2 段目の物は動く前の値（76.33〜76.95・上 0.2）。
/// 前の KDS はマスの真ん中 +0.3 に上 0.2 で出し、天井の下でも 77.3 から上へ飛んでいた。
fn support_drop_spawn(c: &Ctx, q: [i32; 3], rng: &mut Rng) -> ([f32; 3], [f32; 3]) {
    let mut pos = [0, 1, 2].map(|i| q[i] as f32 + 0.15 + rng.f32() * 0.7);
    let mut v = [rng.f32() * 0.2 - 0.1, 0.2, rng.f32() * 0.2 - 0.1];
    // 1 tick 分の動き（上の当たり: 真上のマスの箱の下面で止める。横は同じマスの中なので見ない）
    let half = crate::game::entities::ITEM_HALF;
    let up = [q[0], q[1] + 1, q[2]];
    let ceil = c
        .shared
        .tables
        .boxes(c.get(up), c.shared.air)
        .iter()
        .filter(|b| pos[0] - half < up[0] as f32 + b[3] && pos[0] + half > up[0] as f32 + b[0] && pos[2] - half < up[2] as f32 + b[5] && pos[2] + half > up[2] as f32 + b[2])
        .map(|b| up[1] as f32 + b[1])
        .fold(f32::MAX, f32::min);
    let ny = pos[1] + v[1];
    if ny + half > ceil {
        pos[1] = ceil - half;
        v[1] = 0.0;
    } else {
        pos[1] = ny;
        v[1] = (v[1] - 0.04) * 0.98;
    }
    pos[0] += v[0];
    pos[2] += v[2];
    v[0] *= 0.98;
    v[2] *= 0.98;
    (pos, v)
}

/// その位置の支えと形を確かめる（ブロックの更新＝src/game/ticking の隣の知らせから。update_around の 1 か所分）。
/// changed = 変わった隣（上からの知らせだけで崩れる物がある。place::lost_half）
pub fn support_check(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, q: [i32; 3], changed: [i32; 3], out: &mut Outbox, ents: &mut Entities, rng: &mut Rng) {
    let Some(c) = Ctx::new(shared) else { return };
    let mut bw = shared.bw().lock().unwrap();
    check_one(&c, &mut bw, sessions, q, changed, out, ents, rng, 0);
}

/// 変わった位置のまわり 6 方向を見て、支えが無くなったものは壊し（ドロップあり）、隣で決まる形は直す。
#[allow(clippy::too_many_arguments)]
fn update_around(c: &Ctx, bw: &mut BlockWorld, sessions: &mut HashMap<ConnId, Session>, p: [i32; 3], out: &mut Outbox, ents: &mut Entities, rng: &mut Rng, depth: u32) {
    // 昆布・サトウキビ・足場などの高い柱が上まで崩れるように 64 段まで
    if depth > 64 {
        return;
    }
    for f in 0..6u8 {
        check_one(c, bw, sessions, side(p, f), p, out, ents, rng, depth);
    }
}

#[allow(clippy::too_many_arguments)]
fn check_one(c: &Ctx, bw: &mut BlockWorld, sessions: &mut HashMap<ConnId, Session>, q: [i32; 3], changed: [i32; 3], out: &mut Outbox, ents: &mut Entities, rng: &mut Rng, depth: u32) {
    let s = c.shared;
    {
        let r = c.get(q);
        if c.is_air(r) {
            return;
        }
        // 鍾乳石・つらら・硫黄のとげは、上か下が変わったときだけ支えを見る。横が変わっても残る（BDS 1.26.70.3 12/23: 支えの無いとげは、
        // 横に石や水が来ても残り、上か下に石・水が来る・空くと壊れる）
        if speleothem::is(c.name(r)) && changed != q && changed[1] == q[1] {
            let d = place::derive(c, q, r);
            if d != r {
                put(c, sessions, out, q, d);
            }
            return;
        }
        if (!place::can_stay(c, q, r) && !place::stays_once_placed(c.name(r))) || place::lost_half(c, q, r, changed) {
            // 下がっている鍾乳石・つららは壊れずに落ちる（speleothem.rs）
            if speleothem::fall(c, bw, sessions, q, out, ents, rng, depth) {
                return;
            }
            if c.name(r) == "portal" {
                break_portal(c, bw, sessions, q, out, ents, rng, depth);
                return;
            }
            if !put(c, sessions, out, q, place::left_after(c, r)) {
                return;
            }
            // 壊れた粒（ネザーゲートは出さない。BDS 1.26.70.3: 枠の中に水・粉雪が入って連鎖で消えたとき粒なし）
            if c.name(r) != "portal" {
                out.broadcast(sessions, &pk::level_event(2001, [q[0] as f32 + 0.5, q[1] as f32 + 0.5, q[2] as f32 + 0.5], r as i32), None);
            }
            let mut drops = natural_drops_c(c, r, rng);
            after_remove(c, bw, sessions, q, r, &mut drops, out, ents, rng);
            for d in drops {
                let (pos, v) = support_drop_spawn(c, q, rng);
                ents.spawn_item(s, sessions, out, d, pos, v, 10);
            }
            if let Some(o) = place::other_half(c, q, r) {
                if put(c, sessions, out, o, s.air) {
                    update_around(c, bw, sessions, o, out, ents, rng, depth + 1);
                }
            }
            update_around(c, bw, sessions, q, out, ents, rng, depth + 1);
            return;
        }
        let d = place::derive(c, q, r);
        if d != r {
            put(c, sessions, out, q, d);
        }
    }
}

/// 支えを失ったネザーゲートを、つながっている所まで全部その場で消す（粒・落とし物は出さない）。
/// ふつうの連鎖（update_around）は 64 段で止まるので、10×10 より大きいゲートは 1 tick で消えきらずに残っていた（21×21 で最大 315 マス）
#[allow(clippy::too_many_arguments)]
fn break_portal(c: &Ctx, bw: &mut BlockWorld, sessions: &mut HashMap<ConnId, Session>, q: [i32; 3], out: &mut Outbox, ents: &mut Entities, rng: &mut Rng, depth: u32) {
    let mut gone = vec![];
    let mut todo = vec![q];
    while let Some(p) = todo.pop() {
        let r = c.get(p);
        if c.name(r) != "portal" || place::can_stay(c, p, r) || !put(c, sessions, out, p, place::left_after(c, r)) {
            continue;
        }
        gone.push(p);
        todo.extend((0..6u8).map(|f| side(p, f)));
    }
    // まわりのゲートでない物
    for p in gone {
        for f in 0..6u8 {
            let o = side(p, f);
            if c.name(c.get(o)) != "portal" {
                check_one(c, bw, sessions, o, p, out, ents, rng, depth + 1);
            }
        }
    }
}

// ---- tick ----

/// 毎 tick（予約したボタン・燃えているかまど・開いている入れ物だけ）。
pub fn tick(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, now: u64, out: &mut Outbox) {
    let Some(c) = Ctx::new(shared) else { return };
    let mut guard = shared.bw().lock().unwrap();
    let bw = &mut *guard;
    if bw.last_tick == 0 {
        bw.last_tick = now;
    }
    let from = bw.last_tick;
    if now <= from {
        return;
    }
    bw.last_tick = now;
    let steps = (now - from).min(5);
    // ボタンを戻す
    let due: Vec<u64> = bw.buttons.range(..=now).map(|(k, _)| *k).collect();
    for k in due {
        for p in bw.buttons.remove(&k).unwrap_or_default() {
            let r = c.get(p);
            if c.name(r) == "lectern" {
                lectern::unpower(&c, sessions, out, p, r);
                continue;
            }
            if c.name(r).ends_with("_button") && state::get_b(&shared.blocks, r, "button_pressed_bit") {
                let r2 = state::set(&shared.blocks, r, &[("button_pressed_bit", V::B(false))]);
                put(&c, sessions, out, p, r2);
                out.broadcast(sessions, &sound("button.click_off", p, r2 as i32), None);
            }
        }
    }
    // 読んだチャンクのかまど・醸造台: 燃えている途中のものを続ける（再起動や入れ替えのあと、開くまで止まっていた）。
    // 火が消えているのに火のついた見た目で残っているものも、ここで拾って戻す（12/22）
    for (cx, cz) in crate::world::watch::smelt_take_loaded(super::dim::current(), 4) {
        for be in c.w.block_entities_in(cx, cz, &shared.blocks, shared.fallback_block) {
            if !matches!(be.str("id"), Some("Furnace" | "BlastFurnace" | "Smoker" | "BrewingStand")) {
                continue;
            }
            let (Some(x), Some(y), Some(z)) = (be.int("x"), be.int("y"), be.int("z")) else { continue };
            let p = [x as i32, y as i32, z as i32];
            let rid = c.get(p);
            if let Some(id) = entity::be_id(c.name(rid)).filter(|id| entity::is_smelter(id) || *id == "BrewingStand") {
                let key = load(&c, bw, p, rid, id);
                unload_if_idle(&c, bw, key);
            }
        }
    }
    // かまど
    let keys: Vec<[i32; 3]> = bw.loaded.iter().filter(|(_, l)| l.smelter.is_some()).map(|(k, _)| *k).collect();
    if !keys.is_empty() {
        bw.smelt();
    }
    for key in keys {
        let mut shown = lit_smelter(&c, key);
        for _ in 0..steps {
            let table = bw.smelt.as_ref().unwrap();
            let l = bw.loaded.get_mut(&key).unwrap();
            let sm = l.smelter.as_mut().unwrap();
            // 燃料が尽きた次の tick は、動かす物が無くても 1 回見て火を消す。前はここで止めていたので、燃料を使い切ったかまどが
            // 火のついた見た目のまま残った（12/22 運営の報告。最初の実装 12/6 から）
            if !shown && !entity::smelter_active(sm, &l.items, l.id, table, &shared.tables) {
                break;
            }
            let before = sm.clone();
            let (lit, changed) = entity::tick_smelter(sm, &mut l.items, l.id, table, &shared.tables);
            let after = sm.clone();
            l.dirty |= !changed.is_empty() || before.burn_time != after.burn_time || before.cook_time != after.cook_time || before.burn_duration != after.burn_duration;
            let viewers = l.viewers.clone();
            for &(v, w) in &viewers {
                if before.cook_time != after.cook_time {
                    out.push(v, container_set_data(w, 0, after.cook_time));
                }
                if before.burn_time != after.burn_time {
                    out.push(v, container_set_data(w, 1, after.burn_time));
                }
                if before.burn_duration != after.burn_duration {
                    out.push(v, container_set_data(w, 2, after.burn_duration));
                }
            }
            if !changed.is_empty() {
                let items: Vec<(usize, Option<Stack>)> = changed.iter().map(|&i| (i, l.items[i].clone())).collect();
                send_slots(&c, sessions, &viewers, None, &items, out);
                // 中身が変わったらすぐ書く（下のホッパー・コンパレーターがすぐ気づく。BDS の自動かまど）
                flush_one(&c, bw, key);
            }
            // いま出ている見た目と比べる（前後の燃え具合だけで比べると、ずれたときに戻らない）
            if lit != shown {
                shown = lit;
                // 火のついた見た目へ（lit_furnace ⇔ furnace）
                let p = key;
                let r = c.get(p);
                let n = c.name(r);
                let next = if lit { format!("minecraft:lit_{n}") } else { format!("minecraft:{}", n.trim_start_matches("lit_")) };
                if let Some(r2) = state::rename(&shared.blocks, r, &next) {
                    put(&c, sessions, out, p, r2);
                }
            }
        }
    }
    // 燃えているかまどのパチパチ（BDS 1.26.70.3 12/25 bp/KaroMsP1: 火がついた次の tick と、そのあと 20〜100 tick ごと。3 種とも。前は 40〜100）。
    // 溶鉱炉と燻製器は、公式の sounds.json に自分の音がある。12/25 までは、この 2 つは無音だった
    let voice = |n: &str| match n {
        "lit_furnace" => Some("block.furnace.lit"),
        "lit_blast_furnace" => Some("block.blastfurnace.fire_crackle"),
        "lit_smoker" => Some("block.smoker.smoke"),
        _ => None,
    };
    let lit: Vec<([i32; 3], &'static str)> = bw.loaded.iter().filter(|(_, l)| l.smelter.is_some()).filter_map(|(k, _)| Some((*k, voice(c.name(c.get(*k)))?))).collect();
    bw.crackle.retain(|k, _| lit.iter().any(|x| x.0 == *k));
    for (p, name) in lit {
        let due = *bw.crackle.entry(p).or_insert(now + 1);
        if now >= due {
            let h = (now ^ (p[0] as u64).wrapping_mul(0x9E37_79B9) ^ (p[2] as u64).wrapping_mul(0x85EB_CA6B) ^ (p[1] as u64)).wrapping_mul(0x2545_F491_4F6C_DD1D) >> 40;
            bw.crackle.insert(p, now + 20 + h % 81);
            out.broadcast(sessions, &sound(name, p, -1), None);
        }
    }
    // 醸造台
    let keys: Vec<[i32; 3]> = bw.loaded.iter().filter(|(_, l)| l.brewer.is_some()).map(|(k, _)| *k).collect();
    for key in keys {
        for _ in 0..steps {
            let l = bw.loaded.get_mut(&key).unwrap();
            let b = l.brewer.as_mut().unwrap();
            if !entity::brewer_active(b, &l.items, &shared.tables) {
                break;
            }
            let before = b.clone();
            let (changed, done) = entity::tick_brewer(b, &mut l.items, &shared.tables);
            let after = b.clone();
            l.dirty = true;
            let viewers = l.viewers.clone();
            for &(v, w) in &viewers {
                if before.brew_time != after.brew_time {
                    out.push(v, container_set_data(w, 0, after.brew_time));
                }
                if before.fuel != after.fuel {
                    out.push(v, container_set_data(w, 1, after.fuel));
                }
                if before.fuel_total != after.fuel_total {
                    out.push(v, container_set_data(w, 2, after.fuel_total));
                }
            }
            if !changed.is_empty() {
                let items: Vec<(usize, Option<Stack>)> = changed.iter().map(|&i| (i, l.items[i].clone())).collect();
                send_slots(&c, sessions, &viewers, None, &items, out);
            }
            if done {
                out.broadcast(sessions, &sound("potion.brewed", key, -1), None);
                // karo.afterEvents.brewComplete（できた瓶）
                if crate::script::kevents::wants(crate::script::kevents::K::W_BREW) {
                    let made: Vec<Stack> = changed.iter().filter(|&&i| (1..4).contains(&i)).filter_map(|&i| l.items[i].clone()).collect();
                    crate::script::kevents_work::brewed(shared, crate::game::dim::current(), key, c.get(key), &made);
                }
            }
        }
    }
    // 1 秒ごと: 書き出し・閉じ忘れ（抜けた人）の片付け・使っていない物を手放す
    if now / 20 != from / 20 {
        let keys: Vec<[i32; 3]> = bw.loaded.keys().copied().collect();
        for key in keys {
            let l = bw.loaded.get_mut(&key).unwrap();
            let before = l.viewers.len();
            l.viewers.retain(|(v, w)| sessions.get(v).is_some_and(|s| s.state == State::InGame && s.container.is_some_and(|r| r.window == *w)));
            if before > 0 && l.viewers.is_empty() {
                let (parts, id) = (l.parts.clone(), l.id);
                open_anim(&c, sessions, &parts, id, false, out);
            }
            flush_one(&c, bw, key);
            unload_if_idle(&c, bw, key);
        }
    }
}

/// 止める前に、読み込んでいる入れ物を全部ワールドへ書く。
pub fn flush_all(shared: &Shared) {
    super::command_block::flush_all(shared);
    super::redstone::flush_all(shared);
    // 次元ごとの開いている入れ物
    for d in crate::game::dim::all() {
        let _dim = super::dim::enter(d);
        let Some(c) = Ctx::new(shared) else { return };
        let mut bw = shared.bw().lock().unwrap();
        let keys: Vec<[i32; 3]> = bw.loaded.keys().copied().collect();
        for k in keys {
            flush_one(&c, &mut bw, k);
        }
    }
}

// ---- 額縁（frame・glow_frame） ----
// ブロックエンティティは BDS と同じ形: id ItemFrame / GlowItemFrame・Item（物の NBT、Slot なし）・ItemRotation（度の Float、45 刻み）・
// ItemDropChance（Float、1.0）。Earth の写しの額縁もこの形（ItemRotation 180.0 など）。
// 右クリック: 空なら手の物を 1 つ入れる・入っていれば 45 度回す（地図は 90 度ずつ）。叩く: 物を落とす（クリエイティブは消すだけ）。物が無ければふつうに壊れる。

pub fn is_frame_rid(shared: &Shared, rid: u32) -> bool {
    matches!(state::name(&shared.blocks, rid), "minecraft:frame" | "minecraft:glow_frame")
}

pub fn is_frame_at(shared: &Shared, p: [i32; 3]) -> bool {
    shared.world().and_then(|w| w.block_at(p, &shared.blocks, shared.air, shared.fallback_block)).is_some_and(|r| is_frame_rid(shared, r))
}

/// その位置の額縁のブロックエンティティ（無ければ空の額縁）
fn frame_be(c: &Ctx, p: [i32; 3], rid: u32) -> Compound {
    let s = c.shared;
    let id = if c.name(rid) == "glow_frame" { "GlowItemFrame" } else { "ItemFrame" };
    let mut be = c.w.block_entity(p, &s.blocks, s.fallback_block).unwrap_or_default();
    if be.str("id") != Some(id) {
        be = Compound::new();
        be.insert("id", Value::String(id.into()));
        be.insert("ItemDropChance", Value::Float(1.0));
        be.insert("ItemRotation", Value::Float(0.0));
    }
    be
}

fn frame_item(be: &Compound, shared: &Shared) -> Option<Stack> {
    be.compound("Item").and_then(|i| inv::stack_from_nbt(i, &shared.tables)).map(|(_, s)| s).filter(|s| !s.is_empty())
}

fn float_of(be: &Compound, k: &str, d: f32) -> f32 {
    match be.get(k) {
        Some(Value::Float(x)) => *x,
        Some(Value::Byte(x)) => *x as f32,
        Some(Value::Int(x)) => *x as f32,
        _ => d,
    }
}

/// ブロックエンティティを書いて見せる。地図が入っていれば item_frame_map_bit を立てる
fn frame_write(c: &Ctx, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, p: [i32; 3], rid: u32, be: Compound) {
    let s = c.shared;
    let map = frame_item(&be, s).is_some_and(|i| s.tables.name(i.id) == "minecraft:filled_map");
    let nr = state::set(&s.blocks, rid, &[("item_frame_map_bit", V::B(map))]);
    if nr != rid {
        put(c, sessions, out, p, nr);
    }
    c.w.set_block_entity(p, Some(be.clone()), &s.blocks, s.fallback_block);
    out.broadcast(sessions, &block_actor_data(p, &with_pos(&be, p)), None);
}

fn frame_sound(sessions: &HashMap<ConnId, Session>, out: &mut Outbox, p: [i32; 3], ev: i32) {
    out.broadcast(sessions, &pk::level_event(ev, [p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5], 0), None);
}

/// 右クリック（入れる・回す）。額縁でなければ false
#[allow(clippy::too_many_arguments)]
fn frame_use(c: &Ctx, sessions: &mut HashMap<ConnId, Session>, id: ConnId, p: [i32; 3], rid: u32, held: Option<&Stack>, slot: Option<u8>, out: &mut Outbox) -> bool {
    let shared = c.shared;
    if !is_frame_rid(shared, rid) {
        return false;
    }
    if !crate::game::players::may_edit(&sessions[&id], shared, p) {
        return true;
    }
    let mut be = frame_be(c, p, rid);
    if let Some(it) = frame_item(&be, shared) {
        // 45 度ずつ（8 段）。地図も同じ（クライアントは地図を「45 度の段 % 4」×90 度で描くので、90 度ずつにすると 2 向きしか出ない。12/7 実機）
        let _ = it;
        let step = 45.0;
        let cur = float_of(&be, "ItemRotation", 0.0);
        let r = ((cur / step).round() * step + step).rem_euclid(360.0);
        be.insert("ItemRotation", Value::Float(r));
        frame_sound(sessions, out, p, 1044);
        frame_write(c, sessions, out, p, rid, be);
        return true;
    }
    let Some(h) = held.filter(|h| !h.is_empty()) else { return true };
    let mut one = h.clone();
    one.count = 1;
    let mut nbt = inv::stack_to_nbt(&one, 0, &shared.tables, &shared.blocks);
    nbt.0.retain(|(k, _)| k != "Slot");
    be.insert("Item", Value::Compound(nbt));
    be.insert("ItemRotation", Value::Float(0.0));
    be.insert("ItemDropChance", Value::Float(1.0));
    frame_sound(sessions, out, p, 1040);
    frame_write(c, sessions, out, p, rid, be);
    // サバイバル: 1 つ減らす
    if let Some(slot) = slot {
        let me = sessions.get_mut(&id).unwrap();
        let cur = me.inv.main[slot as usize].clone();
        let next = cur.and_then(|mut x| {
            x.count = x.count.saturating_sub(1);
            (x.count > 0).then_some(x)
        });
        me.inv.set(Inv::Main, slot as usize, next);
        let sl = me.inv.main[slot as usize].clone();
        out.push(id, inv::inventory_slot(0, slot as u32, &sl, &shared.tables));
        let eq = inv::mob_equipment(me.runtime_id, &me.inv.held().cloned(), me.inv.held_slot, 0, &shared.tables);
        out.broadcast(sessions, &eq, Some(id));
    }
    if debug() {
        eprintln!("額縁: {:?} に {} を入れた", p, shared.tables.name(h.id));
    }
    true
}

/// 叩いた: 物が入っていれば落とし（クリエイティブは消すだけ）true
pub fn frame_punch(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, p: [i32; 3], out: &mut Outbox, ents: &mut Entities, rng: &mut Rng) -> bool {
    if lectern::punch(sessions, shared, id, p, out, ents) {
        return true;
    }
    let Some(c) = Ctx::new(shared) else { return false };
    let rid = c.get(p);
    if !is_frame_rid(shared, rid) {
        return false;
    }
    let Some(me) = sessions.get(&id) else { return false };
    if !may_interact(me, p) || !crate::game::players::may_edit(me, shared, p) {
        return false;
    }
    let creative = me.game_mode == 1;
    let mut be = frame_be(&c, p, rid);
    let Some(item) = frame_item(&be, shared) else { return false };
    // karo.beforeEvents.itemFrameItemRemove: 止めたら物を残す（叩いたあとの「壊す」も 6 tick は額縁を残すよう印を付ける）
    if crate::script::kevents::frame_take_before(me, shared, p, rid, &item) {
        resend_frame(shared, p, out, id);
        if let Some(me) = sessions.get_mut(&id) {
            me.body.frame_pop = Some((p, me.body.age));
        }
        return true;
    }
    if !creative && rng.f32() <= float_of(&be, "ItemDropChance", 1.0) {
        let v = [(rng.f32() - 0.5) * 0.1, 0.1, (rng.f32() - 0.5) * 0.1];
        ents.spawn_item(shared, sessions, out, item.clone(), [p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5], v, 10);
    }
    be.0.retain(|(k, _)| k != "Item");
    be.insert("ItemRotation", Value::Float(0.0));
    frame_sound(sessions, out, p, 1043);
    frame_write(&c, sessions, out, p, rid, be);
    if let Some(me) = sessions.get_mut(&id) {
        me.body.frame_pop = Some((p, me.body.age));
        crate::script::kevents::frame_take_after(me, shared, p, rid, &item);
    }
    if debug() {
        eprintln!("額縁: {:?} の {} を落とした（クリエイティブ {creative}）", p, shared.tables.name(item.id));
    }
    true
}

/// 壊させなかった額縁を、その人へ送り直す（クライアントは壊れたと思っている）
pub fn resend_frame(shared: &Shared, p: [i32; 3], out: &mut Outbox, id: ConnId) {
    let Some(c) = Ctx::new(shared) else { return };
    let rid = c.get(p);
    out.push(id, pk::update_block(p, rid));
    if let Some(be) = c.w.block_entity(p, &shared.blocks, shared.fallback_block) {
        out.push(id, block_actor_data(p, &with_pos(&be, p)));
    }
}

/// レールのつながりを決めるときの読み口（rail.rs）
pub(crate) struct RailCtx<'a, 'b>(pub &'a Ctx<'b>);

impl rail::Access for RailCtx<'_, '_> {
    fn get(&mut self, p: [i32; 3]) -> u32 {
        self.0.get(p)
    }
    fn blocks(&self) -> &crate::data::Blocks {
        &self.0.shared.blocks
    }
}

#[cfg(test)]
mod pair_tests {
    use super::pair_partner;
    use crate::proto::nbt::{Compound, Value};
    use std::collections::HashMap;

    fn be(pair: Option<([i32; 3], bool)>, force_unpair: bool) -> Compound {
        let mut b = Compound::new();
        b.insert("id", Value::String("Chest".into()));
        if let Some((q, lead)) = pair {
            b.insert("pairx", Value::Int(q[0]));
            b.insert("pairz", Value::Int(q[2]));
            b.insert("pairlead", Value::Byte(lead as i8));
        }
        if force_unpair {
            b.insert("forceunpair", Value::Byte(1));
        }
        b
    }

    fn run(w: &HashMap<[i32; 3], Compound>, p: [i32; 3]) -> Option<[i32; 3]> {
        pair_partner(p, |q| w.contains_key(&q), |q| w.get(&q).cloned())
    }

    #[test]
    fn mutual_pair() {
        let (a, b) = ([0, 0, 0], [1, 0, 0]);
        let w = HashMap::from([(a, be(Some((b, true)), false)), (b, be(Some((a, false)), false))]);
        assert_eq!(run(&w, a), Some(b));
        assert_eq!(run(&w, b), Some(a));
    }

    /// 12/13 Earth (7879/7880, 75, -3138): 向いているのは pairlead:1 の側だけ・相手は forceunpair:1 だけ。BDS は組にする
    #[test]
    fn one_sided_pair_from_bds() {
        let (lead, other) = ([7879, 75, -3138], [7880, 75, -3138]);
        let w = HashMap::from([(lead, be(Some((other, true)), false)), (other, be(None, true))]);
        assert_eq!(run(&w, lead), Some(other));
        assert_eq!(run(&w, other), Some(lead));
    }

    /// 壁のように並んだチェスト: x で組・z で組が隣り合っても、向いている相手どうしだけを組にする
    #[test]
    fn wall_of_chests() {
        let mut w = HashMap::new();
        // z = 0: 0↔1（0 だけ向く）、z = 1: 1→0（1 だけ向く）、z = 2: 組なし 2 つ
        w.insert([0, 0, 0], be(Some(([1, 0, 0], true)), false));
        w.insert([1, 0, 0], be(None, true));
        w.insert([0, 0, 1], be(None, true));
        w.insert([1, 0, 1], be(Some(([0, 0, 1], true)), false));
        w.insert([0, 0, 2], be(None, false));
        w.insert([1, 0, 2], be(None, false));
        assert_eq!(run(&w, [1, 0, 0]), Some([0, 0, 0]));
        assert_eq!(run(&w, [0, 0, 1]), Some([1, 0, 1]));
        assert_eq!(run(&w, [0, 0, 2]), None);
        assert_eq!(run(&w, [1, 0, 2]), None);
    }

    /// 並び（前の 27 マスになる方）: BDS 1.26.70.3 で 4 向き×置く順 2 通りに作って保存した記録（12/14）。
    /// どれも pairlead:1 の方が前。向き・座標の大小では決まらない（前の KDS は向きで決めていて 8 通りのうち 4 通りが逆だった）
    #[test]
    fn order_follows_pairlead_like_bds() {
        use super::a_first_by_record;
        // (p0, p1, p0 が pairlead) … BDS の保存のとおり（両方が pairx/pairz を持つ）
        let cases = [
            ([10, 100, 10], [11, 100, 10], true),  // north・p0 を先に置いた
            ([16, 100, 10], [17, 100, 10], false), // north・p1 を先に
            ([22, 100, 10], [22, 100, 11], true),  // east
            ([28, 100, 10], [28, 100, 11], false),
            ([34, 100, 10], [35, 100, 10], true), // south
            ([40, 100, 10], [41, 100, 10], false),
            ([46, 100, 10], [46, 100, 11], true), // west
            ([52, 100, 10], [52, 100, 11], false),
        ];
        for (p0, p1, lead0) in cases {
            let (b0, b1) = (be(Some((p1, lead0)), false), be(Some((p0, !lead0)), false));
            assert_eq!(a_first_by_record(p0, p1, Some(&b0), Some(&b1)), Some(lead0), "{p0:?}");
            assert_eq!(a_first_by_record(p1, p0, Some(&b1), Some(&b0)), Some(!lead0), "{p0:?}");
        }
        // 片方だけが向いている（BDS の保存・pairlead が無い記録）: 向いている方が前
        let (a, b) = ([0, 0, 0], [1, 0, 0]);
        let mut only = Compound::new();
        only.insert("pairx", Value::Int(1));
        only.insert("pairz", Value::Int(0));
        assert_eq!(a_first_by_record(a, b, Some(&only), Some(&be(None, true))), Some(true));
        assert_eq!(a_first_by_record(b, a, Some(&be(None, true)), Some(&only)), Some(false));
        // 片方だけ pairlead:1（相手は forceunpair だけ）: pairlead の方
        assert_eq!(a_first_by_record(b, a, Some(&be(None, true)), Some(&be(Some((b, true)), false))), Some(false));
        // 何も決まらない: None（向きで決める）
        assert_eq!(a_first_by_record(a, b, None, None), None);
    }

    /// 相手がほかのチェストを向いていれば組にしない
    #[test]
    fn partner_points_elsewhere() {
        let mut w = HashMap::new();
        w.insert([0, 0, 0], be(Some(([1, 0, 0], true)), false));
        w.insert([1, 0, 0], be(Some(([2, 0, 0], true)), false));
        w.insert([2, 0, 0], be(None, false));
        assert_eq!(run(&w, [0, 0, 0]), None);
        assert_eq!(run(&w, [1, 0, 0]), Some([2, 0, 0]));
        assert_eq!(run(&w, [2, 0, 0]), Some([1, 0, 0]));
    }

    /// 誰も向いていない所で 2 つから向かれたら pairlead:1 の方。決まらなければ組にしない。隣でない・違うブロックは組にしない
    #[test]
    fn ambiguous_and_invalid() {
        let mut w = HashMap::new();
        w.insert([1, 0, 0], be(None, false));
        w.insert([0, 0, 0], be(Some(([1, 0, 0], true)), false));
        w.insert([2, 0, 0], be(Some(([1, 0, 0], false)), false));
        assert_eq!(run(&w, [1, 0, 0]), Some([0, 0, 0]));
        w.insert([2, 0, 0], be(Some(([1, 0, 0], true)), false));
        assert_eq!(run(&w, [1, 0, 0]), None);
        let w = HashMap::from([([0, 0, 0], be(Some(([2, 0, 0], true)), false)), ([2, 0, 0], be(None, false))]);
        assert_eq!(run(&w, [0, 0, 0]), None);
        let w = HashMap::from([([0, 0, 0], be(Some(([1, 0, 0], true)), false))]);
        assert_eq!(run(&w, [0, 0, 0]), None);
    }
}
