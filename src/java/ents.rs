//! Java の人に見せるエンティティ（ほかの人・モブ・落ちている物・経験値のオーブ・釣りの浮き）。
//!
//! - ゲームの状態（Session・Entities）から毎 tick 作り、変わった所だけ送る（位置・向き・体力・装備・entity data・大きさ）。
//! - Java に無い統合版の種類（アドオンの独自モブ・NPC）は、data/java/custom-entities.tsv の表、無ければ大きさと形から近いバニラに当てる。
//!   生き物でないもの（ゲート・機械）は「触れる箱（interaction）＋物の見た目（item_display）」。独自モデル（item_model）を表に書けば、それを重ねる。
//! - 複数行の名札（スクリプトの Player.nameTag・改行のあるモブの名前）は、頭上に text_display を出す。人は本来の名前をチームで隠す。
//! - 統合版の人へ送るパケットのうち、腕を振る（Animate）・モブの攻撃（ActorEvent 4）・名札（SetActorData の 4）は observe で読む。
//!
//! entity data の中身は meta.rs。

use super::codec::{Nbt, W};
use super::data::JavaData;
use super::fast::FastMap;
use super::meta::{self, Meta};
use super::play::{EYE, JI, JP, Roster, equip_raw, jitem, send_player_info, write_slot};
use crate::game::items::Stack;
use crate::game::mobs::Mob;
use crate::game::session::{Session, Shared, State};
use crate::nethernet::server::ConnId;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use std::sync::mpsc::Sender;

macro_rules! pk {
    ($d:expr, $n:literal) => {{
        static P: OnceLock<i32> = OnceLock::new();
        W::packet(*P.get_or_init(|| $d.pid("play", "clientbound", $n)))
    }};
}

/// 見せているエンティティ 1 つ（送った値の控え）
pub(crate) struct Tracked {
    pub pos: [f32; 3],
    pub rot: [u8; 3],
    pub health: f32,
    pub equip: u64,
    /// 落ちている物の中身（変わったら送り直す）
    pub item: u64,
    /// entity data の値（変わったら送り直す）
    meta: u64,
    /// 大きさ（attribute の scale）
    scale: f32,
    /// 頭上の文字（文字の値。0 = 出していない）
    label: u64,
    /// 頭上の文字を乗せている（人）
    mounted: bool,
    /// 物の見た目（item_display）を出している
    visual: bool,
    /// リードを持っている者（Java の番号。0 = なし）
    leash: i32,
    /// 見えなくなった（次の tick に消す）
    gone: bool,
    /// 頭上の文字・物の見た目の高さ
    height: f32,
    /// Java の種類
    pub(crate) ty: u32,
    /// 独自モデルの形の動き（ent_anim.rs）
    pub(crate) anim: super::ent_anim::Anim,
    /// 骨ごとの item_display の数（rig.rs。0 = 骨ごとに動かしていない）
    bones: u8,
    /// 独自の乗り物の席（見えない item_display）の数（seat_points。0 = 席なし）
    seats: u8,
    /// 位置を送り続けている席（人が乗っている席だけ動かす。空いた席は止めたままにし、乗ったときに今の位置へ送る）
    seat_live: u8,
    rig: super::rig::State,
    /// 前に動かしてから歩いた距離
    rig_moved: f32,
    /// 1 回だけの出来事で始まる動きの印（mob_look::cues）
    cues: u8,
    /// 声の種類（mob_look::voice）。fx.rs が音を選ぶ
    pub(crate) voice: &'static str,
}

impl Tracked {
    /// 体の幅と高さ（大人の大きさ × scale）
    pub(crate) fn size(&self, data: &JavaData) -> [f32; 2] {
        data.entities.get(self.ty as usize).map_or([0.6, 1.0], |e| [e.width * self.scale, e.height * self.scale])
    }

    /// 口もと（頭の向きへ体の幅の半分だけ前・高さの 3/4）
    pub(crate) fn mouth(&self, data: &JavaData) -> [f32; 3] {
        let [w, h] = self.size(data);
        let (sin, cos) = (self.rot[2] as f32 / 256.0 * std::f32::consts::TAU).sin_cos();
        [self.pos[0] - sin * w / 2.0, self.pos[1] + h * 0.75, self.pos[2] + cos * w / 2.0]
    }
}

/// 1 人の Java の人の、見た目の控え
#[derive(Default)]
pub(crate) struct View {
    /// スクリプトで変えた人の名札（runtime id → 文字。SetActorData の 4 から）
    tags: HashMap<u64, String>,
    /// 本来の名前を隠している人（チーム karo_nametag の中）
    hidden: HashSet<String>,
    team: bool,
    /// 自分: 眠る・最大体力・吸収
    self_sleep: Option<Option<[i32; 3]>>,
    self_hp: (f32, f32),
    /// 自分に送ったスキンのパーツ（player_mode_customisation）
    self_skin: Option<u8>,
}

// 見た目だけのエンティティの番号は、ぜんぶ負の側に置く。本体の番号は 1 から増え続けて（ワールドに覚えて次の起動へ続く。Earth は 12/24 に
// 2.2 億、1 日に約 1,200 万）、正の側に置くと、そのうち本物とぶつかる（前は 0x2000_0000 = 5.4 億からが見た目用だった）。
//   0x8… 物の見た目・0x9… 頭上の文字・0xA…〜0xB… 額縁（frames.rs）・0xC…〜0xD… 骨・0xE… 席・0xF0… 粒や文字の display（custom.rs の new_id）
/// 本体の番号 → Java へ送る番号（下 31 ビット）。前は下 32 ビットだったので、2^31 を超えると負になり、上の見た目用の番号とぶつかった。
/// 一周したあとに古い物と同じ番号になるのは、2^31 だけ離れた 2 つが同時に見えている時だけ
pub(crate) fn eid(rid: u64) -> i32 {
    (rid & 0x7fff_ffff) as i32
}
/// 頭上の文字の番号（本体の番号から作る）
fn label_id(rid: u64) -> i32 {
    (0x9000_0000 | (rid as u32 & 0x0fff_ffff)) as i32
}
/// 物の見た目の番号
fn visual_id(rid: u64) -> i32 {
    (0x8000_0000 | (rid as u32 & 0x0fff_ffff)) as i32
}
/// 骨ごとの item_display（rig.rs）の番号: 本体の番号 × 64 + 骨（形のある骨の順）
fn bone_id(rid: u64, i: usize) -> i32 {
    (0xC000_0000 | ((rid as u32 & 0x007f_ffff) << 6) | (i as u32 & 63)) as i32
}
/// 独自の乗り物の席（見えない item_display。seat_points）の番号: 本体の番号 × 8 + 席
pub(crate) fn seat_id(rid: u64, i: usize) -> i32 {
    (0xE000_0000 | ((rid as u32 & 0x01ff_ffff) << 3) | (i as u32 & 7)) as i32
}

/// Java から届いた entity id → 本体の番号。Java へは下 31 ビット（eid）だけを送っているので、見せている物の中から探して戻す。
/// 入口（karo-gate）を通した統合版の人の番号は moving::PLAYER_BASE（2^40）＋接続の番号なので、届いた数のままでは見つからない
/// （12/24: Java の人が統合版の人を右クリックしても殴っても、相手がいないことになっていた）
pub(crate) fn rid_of<V>(ents: &FastMap<u64, V>, id: i32) -> u64 {
    let low = id as u32 as u64;
    for r in [low, crate::game::moving::PLAYER_BASE | low] {
        if ents.contains_key(&r) {
            return r;
        }
    }
    ents.keys().copied().find(|r| eid(*r) == id).unwrap_or(low)
}

#[cfg(test)]
mod id_tests {
    use super::*;

    #[test]
    fn looks_never_meet_the_real_ids() {
        for rid in [1u64, 77, (1 << 24) + 5, 220_039_664, 0x1fff_ffff, 0x2000_0001, 0x5555_5555, 0x7fff_ffff, crate::game::moving::PLAYER_BASE + 5123] {
            let mut all = vec![visual_id(rid), label_id(rid)];
            all.extend((0..64).map(|i| bone_id(rid, i)));
            all.extend((0..8).map(|i| seat_id(rid, i)));
            for p in [[0, -64, 0], [511, 319, -512], [-1, 255, 1023], [960, 0, 5]] {
                all.push(super::super::frames::eid_of(p));
            }
            let mut shown = super::super::custom::Shown::default();
            all.push(shown.new_id());
            all.push(shown.new_id());
            // 本物は正の側（2^31 まで）なので、負なら重ならない
            assert!(all.iter().all(|e| *e < 0), "{rid}: {all:x?}");
            let n = all.len();
            all.sort_unstable();
            all.dedup();
            assert_eq!(all.len(), n, "{rid}");
        }
    }

    /// 2^31 を超えた番号も正の側のまま（見た目用とぶつからない）で、届いた番号から元の物が見つかる
    #[test]
    fn ids_past_two_to_the_31() {
        let mut m: FastMap<u64, ()> = Default::default();
        let ids = [5u64, 0x7fff_fff0, 0x8000_0007, 0xffff_fff1, (1 << 32) + 9, crate::game::moving::PLAYER_BASE + 12];
        for r in ids {
            m.insert(r, ());
        }
        for r in ids {
            assert!(eid(r) >= 0);
            assert_eq!(rid_of(&m, eid(r)), r, "{r:x}");
        }
    }

    #[test]
    fn clicked_id_goes_back_to_the_player() {
        let mut m: FastMap<u64, ()> = Default::default();
        let base = crate::game::moving::PLAYER_BASE;
        let far = (3u64 << 40) + 9;
        for r in [220_000_001u64, base + 5123, far] {
            m.insert(r, ());
        }
        assert_eq!(rid_of(&m, 220_000_001), 220_000_001);
        assert_eq!(rid_of(&m, 5123), base + 5123);
        assert_eq!(rid_of(&m, 9), far);
        // 見えていない相手は、届いた数のまま（ドラゴンの部位は dragon_parts.rs が直す）
        assert_eq!(rid_of(&m, 1234), 1234);
    }
}

/// 席の item_display を、統合版の人の目の高さに Java の人の目が来る所へ置くための上げ幅。
/// - 統合版: 乗る人の位置（目）= 乗り物 + seats.position + 1.22（mobs/ride.rs の RIDER_EYE）→ 足 = 目 − 1.62。
/// - Java: 乗る人の足 = 乗り物（ここでは席）の passenger の点 − 人の vehicle の点（26.3 の Avatar.DEFAULT_VEHICLE_ATTACHMENT = 0.6。
///   Entity.positionRider）。item_display は大きさ 0 なので passenger の点は自分の位置。
/// → 席 = 乗り物 + seats.position.y + 1.22 − 1.62 + 0.6
const SEAT_UP: f32 = 1.22 - 1.62 + 0.6;

/// 独自の乗り物（行動パックの minecraft:rideable）の席の、Java で席の item_display を置く点（seats.position を体の向きで回す）。
/// Java で独自のモブに乗ると、乗る人はクライアントが「見せている種類（鉄のゴーレムなど）の当たり判定の上の真ん中」に置く。
/// 統合版の席（汽車の 6 席など）とずれ、何人乗っても同じ点に重なるので、席ごとに見えない item_display を置いて、そこへ乗せる（ride::sync）。
/// 席の向き: x = 左（Java の yaw の左 = (cos, sin)）・z = 前（(−sin, cos)）。バニラのモブ（馬・ボートなど）は Java のクライアントの席のままにする
pub(crate) fn seat_points(m: &Mob, pos: [f32; 3], yaw: f32) -> Vec<[f32; 3]> {
    let d = m.def();
    if d.custom.is_none() {
        return vec![];
    }
    let Some(r) = d.bpx.as_deref().and_then(|b| b.rideable.as_ref()) else { return vec![] };
    let k = m.scale();
    let (s, c) = yaw.to_radians().sin_cos();
    r.seats
        .iter()
        .take(8)
        .map(|p| {
            let (x, y, z) = (p[0] * k, p[1] * k, p[2] * k);
            [pos[0] + x * c - z * s, pos[1] + y + SEAT_UP, pos[2] + x * s + z * c]
        })
        .collect()
}

/// 席の並び（add_mob_riders）で空いている席の印
pub(crate) const SEAT_EMPTY: i32 = -1;

/// 人が乗っている席（ビット）。roster の並びは独自の乗り物なら「席の数だけの枠（空は SEAT_EMPTY）+ 席の無い人」
fn occupied_seats(roster: &Roster, v: u64, n: u8) -> u8 {
    let Some(list) = roster.riders.get(&v) else { return 0 };
    let mut b = 0u8;
    for (i, p) in list.iter().take(n.min(8) as usize).enumerate() {
        if *p != SEAT_EMPTY {
            b |= 1 << i;
        }
    }
    b
}

/// 見せている乗り物の席の数（ride::sync が SET_PASSENGERS を席へ向ける）
pub(crate) fn seats_of(ents: &super::fast::FastMap<u64, Tracked>, v: u64) -> u8 {
    ents.get(&v).map(|t| t.seats).unwrap_or(0)
}

fn add_seats(tx: &Sender<super::net::WCmd>, data: &JavaData, rid: u64, pts: &[[f32; 3]]) -> u8 {
    let Some(vt) = jtype(data, "item_display") else { return 0 };
    for (i, p) in pts.iter().enumerate() {
        add_entity(tx, data, seat_id(rid, i), &uuid_tagged(rid, 0x60 | i as u8), vt, *p, [0, 0, 0], 0);
        // 物を持たない item_display は見えない。動きは体の見た目（meta::visual）と同じく 3 tick でなめらかに
        let mut vm = Meta::new(&data.entities[vt as usize]);
        vm.int("pos_rot_interpolation_duration", 3);
        send_meta(tx, data, seat_id(rid, i), &vm);
    }
    pts.len() as u8
}

/// 骨を動かす遠さ（見ている人からの距離。これより遠いと休みの姿勢のまま）
const RIG_DIST: f32 = 24.0;

/// 骨ごとの見せ方（rig.rs）→ item_display の SET_ENTITY_DATA
fn rig_meta<'d>(data: &'d JavaData, vt: u32, p: &super::rig::Pose, interp: bool) -> Meta<'d> {
    let mut md = Meta::new(&data.entities[vt as usize]);
    if interp {
        md.int("transformation_interpolation_start_delta_ticks", 0);
        md.int("transformation_interpolation_duration", super::rig::EVERY as i32);
    }
    md.vec3("translation", p.t);
    md.quat("left_rotation", p.q);
    md.vec3("scale", p.s);
    md
}

pub(crate) fn uuid_of(rid: u64) -> [u8; 16] {
    let mut u = [0u8; 16];
    u[0..8].copy_from_slice(&0x6b61_726f_6a61_7661u64.to_be_bytes());
    u[8..16].copy_from_slice(&rid.to_be_bytes());
    u[6] = (u[6] & 0x0f) | 0x40;
    u[8] = (u[8] & 0x3f) | 0x80;
    u
}

fn uuid_tagged(rid: u64, tag: u8) -> [u8; 16] {
    let mut u = uuid_of(rid);
    u[7] ^= tag;
    u
}

fn rot_bytes(yaw: f32, pitch: f32, head: f32) -> [u8; 3] {
    let a = |d: f32| ((d / 360.0 * 256.0).round() as i32 & 0xff) as u8;
    [a(yaw), a(pitch), a(head)]
}

fn send(tx: &Sender<super::net::WCmd>, w: W) {
    let _ = tx.send(super::net::WCmd::Pkt(w.finish()));
}

/// Java の種類の番号（名前から）
pub(crate) fn jtype_pub(data: &JavaData, name: &str) -> Option<u32> {
    jtype(data, name)
}

fn jtype(data: &JavaData, name: &str) -> Option<u32> {
    static M: OnceLock<HashMap<String, u32>> = OnceLock::new();
    M.get_or_init(|| data.entities.iter().enumerate().map(|(i, e)| (e.name.trim_start_matches("minecraft:").to_string(), i as u32)).collect()).get(name).copied()
}

/// Java の種類の名前（minecraft: を除く）
fn jname(data: &JavaData, ty: u32) -> &str {
    data.entities.get(ty as usize).map(|e| e.name.trim_start_matches("minecraft:")).unwrap_or("")
}

// ---------------- 独自の種類の当て方 ----------------

/// 表の 1 行
#[derive(Clone)]
struct Row {
    java: String,
    item: String,
    model: String,
    baby: bool,
    noscale: bool,
    fixed: Option<f32>,
}

fn table() -> &'static Vec<(String, Row)> {
    static T: OnceLock<Vec<(String, Row)>> = OnceLock::new();
    T.get_or_init(|| {
        let mut v = vec![];
        // パックの横の表を先に（同じ名前なら、そちらが勝つ）
        let side = super::rpack::side_table("custom-entities.tsv");
        for line in side.lines().chain(include_str!("../../data/java/custom-entities.tsv").lines()) {
            if line.starts_with('#') || line.trim().is_empty() {
                continue;
            }
            let f: Vec<&str> = line.split('\t').collect();
            let flags: Vec<&str> = f.get(4).map(|x| x.split(',').map(|s| s.trim()).collect()).unwrap_or_default();
            v.push((
                f[0].trim().to_string(),
                Row {
                    java: f.get(1).map(|s| s.trim().to_string()).unwrap_or_default(),
                    item: f.get(2).map(|s| s.trim().to_string()).unwrap_or_default(),
                    model: f.get(3).map(|s| s.trim().to_string()).unwrap_or_default(),
                    baby: flags.contains(&"baby"),
                    noscale: flags.contains(&"noscale"),
                    fixed: flags.iter().find_map(|x| x.strip_prefix('x').and_then(|n| n.parse().ok())),
                },
            ));
        }
        v
    })
}

/// リソースパックの担当が作った独自エンティティの形（統合版の名前 → item_model・足りない倍率）。
/// 形は item_display の fixed で描き、足元が形の中心・正面は北（item_display の向き 0 で南を向く＝モブと同じ）
fn models() -> &'static HashMap<String, (String, f32)> {
    static T: OnceLock<HashMap<String, (String, f32)>> = OnceLock::new();
    T.get_or_init(|| {
        // 埋め込みの表のあとにパックの横の表（同じ名前なら、あとの横の表が勝つ）
        let side = super::rpack::side_table("entity-models.tsv");
        include_str!("../../data/java/entity-models.tsv")
            .lines()
            .chain(side.lines())
            .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
            .filter_map(|l| {
                let f: Vec<&str> = l.split('\t').collect();
                Some((f.first()?.trim().to_string(), (f.get(1)?.trim().to_string(), f.get(2).and_then(|x| x.trim().parse().ok()).unwrap_or(1.0))))
            })
            .collect()
    })
}

/// 表を先に読む（mod.rs の warmer）
pub(crate) fn warm() {
    let _ = table();
    let _ = models();
    super::ent_skin::warm();
}

fn lookup(id: &str) -> Option<&'static Row> {
    table().iter().find(|(k, _)| match k.strip_suffix('*') {
        Some(p) => id.starts_with(p),
        None => k == id,
    }).map(|(_, r)| r).filter(|r| r.java != "-")
}

/// 表に無い生き物: 大きさ（幅・高さ）と形（飛ぶ・四つ足・二本足）から近いバニラを選ぶ
fn guess(d: &crate::game::mobs::defs::MobDef, w: f32, h: f32) -> &'static str {
    let fam = |f: &str| d.families.iter().any(|x| x == f);
    if fam("inanimate") || !(fam("mob") || fam("monster") || fam("npc") || fam("animal") || d.health > 0.0) {
        return "display";
    }
    if fam("npc") || fam("human") && !fam("monster") {
        return "mannequin";
    }
    if fam("sl_flying") || fam("flying") {
        return if w >= 2.5 { "ghast" } else if h >= 1.4 { "blaze" } else if w >= 0.8 { "phantom" } else { "vex" };
    }
    if fam("human") {
        return "vindicator";
    }
    if fam("skeleton") {
        return if h >= 2.2 { "wither_skeleton" } else { "skeleton" };
    }
    if fam("zombie") {
        return "zombie";
    }
    if fam("spider") || fam("arthropod") {
        return if w >= 1.0 { "spider" } else { "cave_spider" };
    }
    // 横に長い・低い: 四つ足
    if h < 1.0 {
        return if w >= 1.0 { "spider" } else if w >= 0.55 { "cave_spider" } else { "silverfish" };
    }
    if w >= h * 0.85 {
        return if h < 1.8 { "hoglin" } else if h < 3.0 { "ravager" } else { "iron_golem" };
    }
    // 縦に長い: 二本足
    if w >= 1.1 {
        return if h >= 3.0 { "warden" } else { "iron_golem" };
    }
    if h >= 2.2 {
        "wither_skeleton"
    } else {
        "zombie"
    }
}

/// Java で何として見せるか
#[derive(Clone)]
struct Sub {
    /// 本体の種類
    ty: u32,
    /// attribute の scale（1 = そのまま）
    scale: f32,
    baby: bool,
    /// 本体が interaction（触れる箱）。幅・高さ
    hitbox: Option<(f32, f32)>,
    /// 物の見た目（item_display）: Java の物の番号・独自モデル・大きさ
    visual: Option<(i32, &'static str, f32)>,
    /// 頭上の文字だけ（本体を出さない）
    label_only: bool,
}

/// rp = その人がリソースパックを読み込めた（独自の形はそのときだけ。無いと形の無い箱になるのでバニラの姿のまま）
fn custom(data: &JavaData, m: &Mob, rp: bool) -> Option<Sub> {
    let d = m.def();
    let k = m.scale();
    let (w, h) = m.size();
    let row = lookup(&d.id);
    let java: &'static str = match row {
        Some(r) => r.java.as_str(),
        None => guess(d, w, h),
    };
    let item = |name: &str| -> Option<i32> {
        if name.is_empty() {
            return None;
        }
        data.item_of(name, 0).map(|i| i as i32)
    };
    // 独自の形: 表の model 列が先、無ければリソースパックの担当の一覧（data/java/entity-models.tsv）。形の大きさ = モブの大きさ × 一覧の倍率
    let (model, mscale): (&'static str, f32) = match row.map(|r| r.model.as_str()).filter(|x| !x.is_empty()) {
        Some(x) => (x, 1.0),
        None => models().get(d.id.as_str()).map(|(x, f)| (x.as_str(), *f)).unwrap_or(("", 1.0)),
    };
    let model = if rp { model } else { "" };
    let model_size = k * mscale;
    if java == "label" {
        return Some(Sub { ty: jtype(data, "text_display")?, scale: 1.0, baby: false, hitbox: None, visual: None, label_only: true });
    }
    if java == "display" {
        let it = row.and_then(|r| item(&r.item)).or_else(|| item("minecraft:lodestone")).unwrap_or(1);
        let size = if model.is_empty() { w.max(h).clamp(0.25, 8.0) } else { model_size };
        return Some(Sub { ty: jtype(data, "interaction")?, scale: 1.0, baby: false, hitbox: Some((w.max(0.3), h.max(0.3))), visual: Some((it, model, size)), label_only: false });
    }
    let ty = jtype(data, java)?;
    let base = &data.entities[ty as usize];
    let baby = row.is_some_and(|r| r.baby) || m.is_baby();
    let scale = match row {
        Some(r) if r.fixed.is_some() => r.fixed.unwrap_or(1.0),
        Some(r) if r.noscale => 1.0,
        _ if base.height > 0.0 && h > 0.05 => (h / base.height).clamp(0.0625, 16.0),
        _ => 1.0,
    };
    let visual = if model.is_empty() { None } else { Some((item("minecraft:paper").unwrap_or(1), model, model_size)) };
    Some(Sub { ty, scale, baby, hitbox: None, visual, label_only: false })
}

/// バニラのモブ: Java の同じ種類（表に無い名前は custom へ）
fn mob_sub(data: &JavaData, m: &Mob, rp: bool) -> Option<Sub> {
    let d = m.def();
    // ボートの木の種類（統合版は Variant、Java は木ごとに別の種類）
    if matches!(d.id.as_str(), "minecraft:boat" | "minecraft:chest_boat") {
        let woods = ["oak", "spruce", "birch", "jungle", "acacia", "dark_oak", "mangrove", "bamboo", "cherry", "pale_oak"];
        let w = woods.get(m.variant as usize).copied().unwrap_or("oak");
        let chest = if d.id == "minecraft:chest_boat" { "_chest" } else { "" };
        let name = if w == "bamboo" { format!("bamboo{chest}_raft") } else { format!("{w}{chest}_boat") };
        if let Some(ty) = jtype(data, &name) {
            return Some(Sub { ty, scale: 1.0, baby: false, hitbox: None, visual: None, label_only: false });
        }
    }
    if d.custom.is_none() {
        if let Some(ty) = data.entity_of(&d.id) {
            return Some(Sub { ty, scale: 1.0, baby: m.is_baby(), hitbox: None, visual: None, label_only: false });
        }
    }
    custom(data, m, rp)
}

/// 絵画の位置と向き（ADD_ENTITY の data）。
/// 統合版: 位置 = 絵の所のブロックの中心の平均から壁へ 15/32。向き 0 南・1 西・2 北・3 東。
/// Java: 位置は「掛かっている所の基準のブロック」（BlockPos.containing）。クライアントが Painting.calculateBoundingBox で、
/// 基準のブロックの中心 + 幅が偶数なら反時計回りへ 0.5・高さが偶数なら上へ 0.5、を絵の中心にする。向きは 2 北・3 南・4 西・5 東。
fn painting_place(pos: [f32; 3], motive: usize, dir: u8) -> ([f32; 3], i32) {
    let mo = &crate::game::mobs::hanging::MOTIVES[motive.min(crate::game::mobs::hanging::MOTIVES.len() - 1)];
    let d = dir & 3;
    // 外向き（絵の向いている向き）と、反時計回り（幅の伸びる向き。Java の getCounterClockWise と同じ）
    let n: [f32; 3] = [[0.0, 0.0, 1.0], [-1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]][d as usize];
    let ccw: [f32; 3] = [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [-1.0, 0.0, 0.0], [0.0, 0.0, -1.0]][d as usize];
    let c = [pos[0] + n[0] * 15.0 / 32.0, pos[1], pos[2] + n[2] * 15.0 / 32.0];
    let ow = if mo.w % 2 == 0 { 0.5 } else { 0.0 };
    let oh = if mo.h % 2 == 0 { 0.5 } else { 0.0 };
    let a = [(c[0] - ccw[0] * ow).floor() + 0.5, (c[1] - oh).floor() + 0.5, (c[2] - ccw[2] * ow).floor() + 0.5];
    (a, [3, 4, 2, 5][d as usize])
}

// ---------------- 1 tick ぶん ----------------

/// 見えるもの 1 つ（その tick の写し）
struct Seen<'a> {
    rid: u64,
    ty: u32,
    pos: [f32; 3],
    yaw: f32,
    pitch: f32,
    head: f32,
    health: f32,
    item: Option<JI>,
    equip: Eq<'a>,
    on_ground: bool,
    /// ADD_ENTITY の data（浮きの持ち主など）
    data: i32,
    src: Src<'a>,
}

enum Src<'a> {
    Player(ConnId, &'a Session),
    Mob(&'a Mob, Sub),
    Item,
    Orb(i32),
    Hook,
    /// 飛ぶ物（shot.rs）
    Shot(super::shot::Look<'a>),
    /// 残留ポーションの雲・ドラゴンの息（半径・色・ドラゴンの息か）
    Cloud(f32, i32, bool),
}

/// 見えるものの装備（生のまま。変わったときだけ直す）
enum Eq<'a> {
    Inv(&'a crate::game::inventory::PlayerInventory),
    Mob(&'a Mob),
    None,
}

fn inv_equip_raw(inv: &crate::game::inventory::PlayerInventory) -> u64 {
    equip_raw(&[inv.held(), inv.offhand.first().and_then(|x| x.as_ref()), inv.armor.first().and_then(|x| x.as_ref()), inv.armor.get(1).and_then(|x| x.as_ref()), inv.armor.get(2).and_then(|x| x.as_ref()), inv.armor.get(3).and_then(|x| x.as_ref())])
}

fn equip_of(data: &JavaData, shared: &Shared, inv: &crate::game::inventory::PlayerInventory) -> Vec<(u8, Option<JI>)> {
    // EquipmentSlot の順: 0 手・1 左手・2 足・3 脚・4 胴・5 頭・6 体（馬の鎧・ラマのじゅうたん）・7 鞍
    let mut e = vec![(0, jitem(data, shared, inv.held())), (1, jitem(data, shared, inv.offhand.first().and_then(|x| x.as_ref())))];
    for (i, slot) in [5u8, 4, 3, 2].iter().enumerate() {
        e.push((*slot, jitem(data, shared, inv.armor.get(i).and_then(|x| x.as_ref()))));
    }
    e
}

/// モブの体の装備（馬の鎧は持ち物の 1 番・ラマのじゅうたん）
fn mob_body(m: &Mob) -> Option<&Stack> {
    m.decor.as_ref().or_else(|| m.inv.as_ref().and_then(|v| v.get(1)).and_then(|x| x.as_ref()).filter(|_| m.def().id.ends_with("horse") || m.def().id.ends_with("nautilus")))
}

fn mob_equip_raw(m: &Mob) -> u64 {
    // 防具立ての防具か、ほかのモブの防具（src/game/mobs/gear.rs）
    let a = |i: usize| m.stand.as_ref().and_then(|s| s.armor[i].as_ref()).or_else(|| m.armor().get(i).and_then(|x| x.as_ref()));
    equip_raw(&[m.equipment.as_ref(), a(0), a(1), a(2), a(3), mob_body(m)]) ^ (m.saddled as u64) << 63
}

fn mob_equip(data: &JavaData, shared: &Shared, m: &Mob) -> Vec<(u8, Option<JI>)> {
    // 硫黄キューブが取り込んだブロックは、手ではなく体の枠（Java の SulfurCube.equipItem）
    if m.def().id == "minecraft:sulfur_cube" {
        return vec![(6, jitem(data, shared, m.equipment.as_ref()))];
    }
    let mut e = vec![(0u8, jitem(data, shared, m.equipment.as_ref()))];
    if let Some(st) = &m.stand {
        // 防具立て: 頭・胴・脚・足
        for (i, slot) in [5u8, 4, 3, 2].iter().enumerate() {
            e.push((*slot, jitem(data, shared, st.armor[i].as_ref())));
        }
    } else if m.gear.is_some() {
        // ほかのモブの防具（gear.rs）。脱いだ場所も空で送る
        let a = m.armor();
        for (i, slot) in [5u8, 4, 3, 2].iter().enumerate() {
            e.push((*slot, jitem(data, shared, a.get(i).and_then(|x| x.as_ref()))));
        }
    }
    // 体（馬の鎧・じゅうたん・ハーネス）と鞍は、外した時も空で送る（送らないと Java の人には付いたままに見える）
    if m.stand.is_none() {
        e.push((6, jitem(data, shared, mob_body(m))));
        let saddle = if m.saddled { data.item_of("minecraft:saddle", 0).map(|i| (i as i32, 1u8, 0u32)) } else { None };
        e.push((7, saddle));
    }
    e
}

fn send_equipment(tx: &Sender<super::net::WCmd>, data: &JavaData, rid: u64, e: &[(u8, Option<JI>)]) {
    if e.is_empty() {
        return;
    }
    let mut w = pk!(data, "CLIENTBOUND_SET_EQUIPMENT");
    w.varint(eid(rid));
    for (i, (slot, it)) in e.iter().enumerate() {
        let last = i + 1 == e.len();
        w.u8(if last { *slot } else { *slot | 0x80 });
        write_slot(&mut w, *it);
    }
    send(tx, w);
}

fn send_meta(tx: &Sender<super::net::WCmd>, data: &JavaData, id: i32, m: &Meta) {
    let mut w = pk!(data, "CLIENTBOUND_SET_ENTITY_DATA");
    w.varint(id).bytes(m.bytes());
    w.u8(0xff);
    send(tx, w);
}

fn add_entity(tx: &Sender<super::net::WCmd>, data: &JavaData, id: i32, uuid: &[u8; 16], ty: u32, pos: [f32; 3], rot: [u8; 3], extra: i32) {
    let mut w = pk!(data, "CLIENTBOUND_ADD_ENTITY");
    w.varint(id).uuid(uuid).varint(ty as i32).f64(pos[0] as f64).f64(pos[1] as f64).f64(pos[2] as f64).u8(0).u8(rot[1]).u8(rot[0]).u8(rot[2]).varint(extra);
    send(tx, w);
}

fn move_entity(tx: &Sender<super::net::WCmd>, data: &JavaData, id: i32, pos: [f32; 3], yaw: f32, pitch: f32, on_ground: bool) {
    let mut w = pk!(data, "CLIENTBOUND_ENTITY_POSITION_SYNC");
    w.varint(id).varint(0).f64(pos[0] as f64).f64(pos[1] as f64).f64(pos[2] as f64).f32(yaw).f32(pitch).bool(on_ground);
    send(tx, w);
}

/// SET_ENTITY_LINK（リードでつながれた者・持っている者。0 = 外す）
fn send_link(tx: &Sender<super::net::WCmd>, data: &JavaData, id: i32, holder: i32) {
    let mut w = pk!(data, "CLIENTBOUND_SET_ENTITY_LINK");
    w.i32(id).i32(holder);
    send(tx, w);
}

/// 大きさ（attribute 30 = scale。26.3 の BuiltInRegistries.ATTRIBUTE）
const ATTR_SCALE: i32 = 30;
/// 26.3 の属性の番号（minecraft-data pc/26.3 attributes.json）
const ATTR_MOVEMENT_SPEED: i32 = 26;
const ATTR_JUMP_STRENGTH: i32 = 19;
const ATTR_MAX_HEALTH: i32 = 23;
/// 26.3 の Attributes の登録順（air_drag_modifier 0・armor 1・…・attack_speed 5）
const ATTR_ATTACK_SPEED: i32 = 5;

fn send_attr(tx: &Sender<super::net::WCmd>, data: &JavaData, id: i32, attrs: &[(i32, f64)]) {
    let mut w = pk!(data, "CLIENTBOUND_UPDATE_ATTRIBUTES");
    w.varint(id).varint(attrs.len() as i32);
    for (a, v) in attrs {
        w.varint(*a).f64(*v).varint(0);
    }
    send(tx, w);
}

/// 物の見た目（item_display）の物: 独自モデルがあれば item_model（部品 10）を付ける
fn write_visual_item(w: &mut W, item: i32, model: &str) {
    w.varint(1).varint(item);
    if model.is_empty() {
        w.varint(0).varint(0);
    } else {
        w.varint(1).varint(0).varint(ITEM_MODEL).string(model);
    }
}
/// 部品 item_model の番号（26.3 の BuiltInRegistries.DATA_COMPONENT_TYPE）
const ITEM_MODEL: i32 = 10;

/// 頭上に出す文字（無ければ None）
fn label_of(jp: &JP, x: &Seen) -> Option<String> {
    match &x.src {
        Src::Player(_, o) => {
            let t = jp.ev.tags.get(&x.rid)?;
            if t.is_empty() || *t == o.identity.display_name || o.dead || o.body.meta().extra_flags & (1 << 5) != 0 {
                return None;
            }
            Some(t.clone())
        }
        Src::Mob(m, sub) => {
            // 色の印（§x）と空白だけの名前（スクリプトが "§r" で名前を消す）は出さない（空の文字の板が出る）
            let n = m.name.as_deref().filter(|n| n.split('§').enumerate().any(|(i, s)| s.chars().skip(usize::from(i > 0)).any(|c| !c.is_whitespace())))?;
            // 独自の形のモブは本体が透明 → Java は透明な者の名札を描かない（LivingEntityRenderer.shouldShowName）ので文字で出す
            if sub.label_only || sub.hitbox.is_some() || sub.visual.is_some() || n.contains('\n') {
                Some(n.to_string())
            } else {
                None
            }
        }
        _ => None,
    }
}

fn text_hash(s: &str) -> u64 {
    let mut h: u64 = 1469598103934665603;
    for b in s.bytes() {
        h = (h ^ b as u64).wrapping_mul(1099511628211);
    }
    h | 1
}

/// 見えるものを合わせる（play::sync から毎 tick）
#[allow(clippy::too_many_arguments)]
pub(crate) fn sync(jp: &mut JP, s: &Session, sessions: &HashMap<ConnId, Session>, shared: &Shared, ents: &crate::game::entities::Entities, data: &JavaData, roster: &Roster) {
    let roster_changed = jp.roster != roster.key;
    let rp = super::rpack::loaded(&jp.uuid);
    let range = (jp.view * 16) as f32;
    let loaded = &jp.loaded;
    let near = |p: [f32; 3]| (p[0] - s.position[0]).abs() <= range && (p[2] - s.position[2]).abs() <= range && loaded.contains(&((p[0].floor() as i32) >> 4, (p[2].floor() as i32) >> 4));
    let mut seen: Vec<Seen> = vec![];
    let mut to_list: Vec<ConnId> = vec![];
    let player_ty = data.entity_of("minecraft:player").unwrap_or(0);
    for (&cid, o) in sessions {
        if cid == jp.conn || o.state != State::InGame || o.dim != s.dim || o.game_mode == 6 {
            continue;
        }
        let feet = [o.position[0], o.position[1] - EYE, o.position[2]];
        if !near(feet) {
            // 一覧には出す
            if roster_changed && !jp.listed.contains(&o.uuid) {
                to_list.push(cid);
            }
            continue;
        }
        seen.push(Seen {
            rid: o.runtime_id,
            ty: player_ty,
            pos: feet,
            yaw: o.yaw,
            pitch: o.pitch,
            head: o.head_yaw,
            health: if o.dead { 0.0 } else { o.health },
            item: None,
            equip: Eq::Inv(&o.inv),
            on_ground: true,
            data: 0,
            src: Src::Player(cid, o),
        });
    }
    for cid in to_list {
        if let Some(o) = sessions.get(&cid) {
            send_player_info(jp, data, o);
            jp.listed.insert(o.uuid);
        }
    }
    // 一覧から消えた人
    let gone: Vec<[u8; 16]> = if roster_changed { jp.listed.iter().copied().filter(|u| !roster.present.contains(u)).collect() } else { vec![] };
    jp.roster = roster.key;
    if !gone.is_empty() {
        let mut w = pk!(data, "CLIENTBOUND_PLAYER_INFO_REMOVE");
        w.varint(gone.len() as i32);
        for u in &gone {
            w.uuid(u);
            jp.listed.remove(u);
        }
        jp.send(w);
    }
    let loaded = &jp.loaded;
    let near = |p: [f32; 3]| (p[0] - s.position[0]).abs() <= range && (p[2] - s.position[2]).abs() <= range && loaded.contains(&((p[0].floor() as i32) >> 4, (p[2].floor() as i32) >> 4));
    for m in ents.mobs.list.values() {
        if m.dim != s.dim || !near(m.pos) {
            continue;
        }
        let Some(sub) = mob_sub(data, m, rp) else { continue };
        let (mut pos, extra) = match m.hang.as_deref() {
            Some(crate::game::mobs::hanging::Hang::Painting { motive, dir }) => painting_place(m.pos, *motive, *dir),
            _ => (m.pos, 0),
        };
        // ボート・トロッコは統合版と Java で位置と向きの決め方が違う（vehicle_to_java）
        let (dy, dyaw) = vehicle_to_java(m);
        pos[1] -= dy;
        // 眠っている村人は、枕の側のマスの真ん中（Java の LivingEntity.setPosToBed）
        if let Some(b) = super::mob_look::bed(m) {
            pos = [b[0] as f32 + 0.5, b[1] as f32 + 0.6875, b[2] as f32 + 0.5];
        }
        seen.push(Seen {
            rid: m.rid,
            ty: sub.ty,
            pos,
            yaw: m.yaw - dyaw,
            pitch: m.pitch,
            head: m.head_yaw - dyaw,
            health: if m.dead.is_some() { 0.0 } else { m.health },
            item: None,
            equip: Eq::Mob(m),
            on_ground: m.on_ground,
            data: extra,
            src: Src::Mob(m, sub),
        });
    }
    let item_ty = data.entity_of("minecraft:item").unwrap_or(0);
    for e in ents.items.values() {
        if e.dim != s.dim || !near(e.pos) {
            continue;
        }
        seen.push(Seen { rid: e.rid, ty: item_ty, pos: e.pos, yaw: 0.0, pitch: 0.0, head: 0.0, health: 1.0, item: jitem(data, shared, Some(&e.stack)), equip: Eq::None, on_ground: e.on_ground, data: 0, src: Src::Item });
    }
    // 経験値のオーブ（量で大きさ・色が変わる）
    if let Some(orb_ty) = jtype(data, "experience_orb") {
        for o in ents.orbs.list.values() {
            if o.dim != s.dim || !near(o.pos) {
                continue;
            }
            seen.push(Seen { rid: o.rid, ty: orb_ty, pos: o.pos, yaw: 0.0, pitch: 0.0, head: 0.0, health: 1.0, item: None, equip: Eq::None, on_ground: false, data: 0, src: Src::Orb(o.value) });
        }
    }
    // 釣りの浮き（data = 投げた人。Java は持ち主の分からない浮きを消す）
    if let Some(hook_ty) = jtype(data, "fishing_bobber") {
        for h in ents.mobs.hooks.values() {
            if h.dim != s.dim || !near(h.pos) {
                continue;
            }
            let owner = if h.owner == jp.conn { Some(jp.rid) } else { sessions.get(&h.owner).map(|o| o.runtime_id) };
            let Some(owner) = owner else { continue };
            // 寄ってくる魚の航跡・待つ間のしぶき（Java のサーバーと同じく 32 マスまで）
            if let Some(st) = h.stir.filter(|_| (0..3).map(|i| (h.pos[i] - s.position[i]).powi(2)).sum::<f32>() < 32.0 * 32.0) {
                super::fx::stir(jp, data, st);
            }
            seen.push(Seen { rid: h.rid, ty: hook_ty, pos: h.pos, yaw: 0.0, pitch: 0.0, head: 0.0, health: 1.0, item: None, equip: Eq::None, on_ground: false, data: owner as i32, src: Src::Hook });
        }
    }
    // 残留ポーションの雲・ドラゴンの息（E2）
    if let Some(cloud_ty) = jtype(data, "area_effect_cloud") {
        for c in ents.mobs.clouds.values() {
            if c.dim != s.dim || !near(c.pos) {
                continue;
            }
            let (r, col, dragon) = c.look();
            seen.push(Seen { rid: c.rid, ty: cloud_ty, pos: c.pos, yaw: 0.0, pitch: 0.0, head: 0.0, health: 1.0, item: None, equip: Eq::None, on_ground: false, data: 0, src: Src::Cloud(r, col, dragon) });
        }
    }
    // 飛ぶ物（矢・トライデント・火の玉・投げ物・花火・TNT。一覧と向きは shot.rs）
    for p in super::shot::list(&ents.mobs, s.dim) {
        if !near(p.pos) {
            continue;
        }
        let Some(ty) = data.entity_of(p.name) else { continue };
        seen.push(Seen { rid: p.rid, ty, pos: p.pos, yaw: p.yaw, pitch: p.pitch, head: p.yaw, health: 1.0, item: None, equip: Eq::None, on_ground: false, data: p.block.map(|b| data.state_of(b) as i32).unwrap_or(p.data), src: Src::Shot(p.look) });
    }
    let rm: Vec<u64> = if jp.ents.is_empty() {
        vec![]
    } else {
        let mut ids: Vec<u64> = seen.iter().map(|x| x.rid).collect();
        ids.sort_unstable();
        // 消えた物は 1 tick 待ってから消す（拾う動き TakeItemActor → fx.rs の TAKE_ITEM_ENTITY は消えた次の tick に届く。先に消すと Java は吸い込まれる動きを出せない）
        let mut rm = vec![];
        for (k, t) in jp.ents.iter_mut() {
            if ids.binary_search(k).is_err() {
                if t.gone {
                    rm.push(*k);
                } else {
                    t.gone = true;
                }
            }
        }
        rm
    };
    if !rm.is_empty() {
        let mut w = pk!(data, "CLIENTBOUND_REMOVE_ENTITIES");
        let mut ids: Vec<i32> = vec![];
        for r in &rm {
            ids.push(*r as i32);
            if let Some(t) = jp.ents.remove(r) {
                if t.label != 0 {
                    ids.push(label_id(*r));
                }
                if t.visual {
                    ids.push(visual_id(*r));
                }
                for i in 0..t.bones as usize {
                    ids.push(bone_id(*r, i));
                }
                for i in 0..t.seats as usize {
                    ids.push(seat_id(*r, i));
                }
            }
        }
        w.varint(ids.len() as i32);
        for i in ids {
            w.varint(i);
        }
        jp.send(w);
    }
    let tx = jp.tx.clone();
    for x in seen {
        let rot = rot_bytes(x.yaw, x.pitch, x.head);
        let eh = match x.equip {
            Eq::Inv(inv) => inv_equip_raw(inv),
            Eq::Mob(m) => mob_equip_raw(m),
            Eq::None => 0,
        };
        let conv = |e: &Eq| -> Vec<(u8, Option<JI>)> {
            match e {
                Eq::Inv(inv) => equip_of(data, shared, inv),
                Eq::Mob(m) => mob_equip(data, shared, m),
                Eq::None => vec![],
            }
        };
        let ih = x.item.map(|(i, n, c)| ((i as u64) << 8 | n as u64) ^ (c as u64) << 32).unwrap_or(0);
        // entity data（人・モブ・オーブ）
        let info = &data.entities[x.ty as usize];
        let mut md = Meta::new(info);
        let (scale, height) = match &x.src {
            Src::Player(_, o) => {
                meta::player(&mut md, o);
                (1.0, 1.8)
            }
            Src::Mob(m, sub) => {
                if let Some(crate::game::mobs::hanging::Hang::Painting { motive, .. }) = m.hang.as_deref() {
                    meta::painting(&mut md, data, crate::game::mobs::hanging::MOTIVES[*motive].id, x.data);
                } else if let Some((w, h)) = sub.hitbox {
                    meta::hitbox(&mut md, w, h);
                } else if !sub.label_only {
                    let owner = m.owner.and_then(|o| sessions.values().find(|p| p.runtime_id as i64 == o).map(|p| p.uuid));
                    meta::mob(&mut md, data, jname(data, sub.ty), m, owner, sub.baby, sub.visual.is_some());
                    if rp {
                        super::ent_skin::apply(&mut md, jname(data, sub.ty), &m.def().id, m.variant);
                    }
                }
                (sub.scale, (m.size().1).max(0.2))
            }
            Src::Orb(v) => {
                meta::orb(&mut md, *v);
                (1.0, 0.5)
            }
            Src::Cloud(r, col, dragon) => {
                meta::cloud(&mut md, *r, *col, *dragon);
                (1.0, 0.5)
            }
            Src::Shot(look) => {
                super::shot::put(&mut md, data, shared, *look, !jp.ents.contains_key(&x.rid));
                (1.0, 0.25)
            }
            Src::Item | Src::Hook => (1.0, 0.25),
        };
        // リード（持っている人・結び目。統合版は metadata 37、Java は SET_ENTITY_LINK）
        let leash = if let Src::Mob(m, _) = &x.src { m.leash.map(|l| l.1).or(m.knot).map_or(0, eid) } else { 0 };
        let mh = if md.bytes().is_empty() { 0 } else { md.hash() };
        let want_label = label_of(jp, &x);
        let lh = want_label.as_deref().map(text_hash).unwrap_or(0);
        let label_only = matches!(&x.src, Src::Mob(_, s) if s.label_only);
        let lpos = |p: [f32; 3]| [p[0], p[1] + if label_only { 0.0 } else { height + 0.1 }, p[2]];
        let is_player = matches!(x.src, Src::Player(..));
        match jp.ents.get_mut(&x.rid) {
            None => {
                if let Src::Player(cid, _) = x.src {
                    if let Some(o) = sessions.get(&cid) {
                        if !jp.listed.contains(&o.uuid) {
                            send_player_info(jp, data, o);
                            jp.listed.insert(o.uuid);
                        }
                    }
                }
                let uuid = match &x.src {
                    Src::Player(_, o) => o.uuid,
                    _ => uuid_of(x.rid),
                };
                let mut visual = false;
                let mut bones = 0u8;
                let mut rig_state = super::rig::State::default();
                if !label_only {
                    add_entity(&tx, data, eid(x.rid), &uuid, x.ty, x.pos, rot, x.data);
                    if let Some(it) = x.item {
                        let idx = info.meta_index("item").unwrap_or(8);
                        let mut w = pk!(data, "CLIENTBOUND_SET_ENTITY_DATA");
                        w.varint(eid(x.rid)).u8(idx).varint(7);
                        write_slot(&mut w, Some(it));
                        w.u8(0xff);
                        send(&tx, w);
                    }
                    if mh != 0 {
                        send_meta(&tx, data, eid(x.rid), &md);
                    }
                    if scale != 1.0 {
                        send_attr(&tx, data, eid(x.rid), &[(ATTR_SCALE, scale as f64)]);
                    }
                    // 馬の仲間: 速さと跳ぶ力（Java は乗った人のクライアントが馬を動かすので、無いと既定の 0.7 / 0.225 で動く）
                    if let Src::Mob(m, _) = &x.src {
                        if m.jump_strength > 0.0 {
                            let sp = m.move_speed.unwrap_or(m.def().speed);
                            send_attr(&tx, data, eid(x.rid), &[(ATTR_MOVEMENT_SPEED, sp as f64), (ATTR_JUMP_STRENGTH, m.jump_strength as f64)]);
                        }
                    }
                    if eh != 0 {
                        send_equipment(&tx, data, x.rid, &conv(&x.equip));
                    }
                    // 物の見た目（item_display）
                    if let Src::Mob(_, sub) = &x.src {
                        let rig = sub.visual.filter(|v| !v.1.is_empty()).and_then(|_| super::rig::rig(match &x.src { Src::Mob(m, _) => m.def().id.as_str(), _ => "" }));
                        if let (Some(rig), Some((it, _, size)), Some(vt)) = (rig, sub.visual, jtype(data, "item_display")) {
                            // 骨ごとに動かす（rig.rs）: 形のある骨ごとに item_display を 1 つ
                            let Src::Mob(m, _) = &x.src else { unreachable!() };
                            let mut st = super::rig::State::default();
                            let poses = super::rig::pose(rig, &mut st, m, 0.0, size, m.scale());
                            let models = rig.bones.iter().filter_map(|b| b.model.as_deref());
                            for (i, (model, p)) in models.zip(poses.iter()).take(64).enumerate() {
                                add_entity(&tx, data, bone_id(x.rid, i), &uuid_tagged(x.rid, 0x80 | i as u8), vt, x.pos, rot, 0);
                                let mut vm = Meta::new(&data.entities[vt as usize]);
                                meta::visual(&mut vm, size, true, |w| write_visual_item(w, it, model));
                                send_meta(&tx, data, bone_id(x.rid, i), &vm);
                                send_meta(&tx, data, bone_id(x.rid, i), &rig_meta(data, vt, p, false));
                                super::rig::changed(&mut st, i, p);
                                bones += 1;
                            }
                            rig_state = st;
                        } else if let (Some((it, model, size)), Some(vt)) = (sub.visual, jtype(data, "item_display")) {
                            add_entity(&tx, data, visual_id(x.rid), &uuid_tagged(x.rid, 0x55), vt, x.pos, rot, 0);
                            let mut vm = Meta::new(&data.entities[vt as usize]);
                            meta::visual(&mut vm, size, !model.is_empty(), |w| write_visual_item(w, it, model));
                            send_meta(&tx, data, visual_id(x.rid), &vm);
                            visual = true;
                        }
                    }
                }
                if leash != 0 && !label_only {
                    send_link(&tx, data, eid(x.rid), leash);
                }
                let seats = match &x.src {
                    Src::Mob(m, _) if !label_only => add_seats(&tx, data, x.rid, &seat_points(m, x.pos, x.yaw)),
                    _ => 0,
                };
                let mut t = Tracked { pos: x.pos, rot, health: x.health, equip: eh, item: ih, meta: mh, scale, label: 0, mounted: false, visual, height, ty: x.ty, leash, gone: false, anim: Default::default(), bones, seats, seat_live: 0, rig: rig_state, rig_moved: 0.0, cues: cues_of(data, &x), voice: voice_of(data, &x) };
                set_label(&tx, data, &mut t, x.rid, is_player, lpos(x.pos), want_label.as_deref(), lh);
                jp.ents.insert(x.rid, t);
            }
            Some(t) => {
                t.gone = false;
                // 骨ごとの動き（rig.rs）
                if let (true, Src::Mob(m, sub)) = (t.bones > 0, &x.src) {
                    let near = (0..3).map(|i| (x.pos[i] - s.position[i]).powi(2)).sum::<f32>() < RIG_DIST * RIG_DIST;
                    let step = ((x.pos[0] - t.pos[0]).powi(2) + (x.pos[2] - t.pos[2]).powi(2)).sqrt();
                    t.rig_moved += step;
                    if let (Some(rig), Some((_, _, size)), Some(vt), true) = (super::rig::rig(&m.def().id), sub.visual, jtype(data, "item_display"), super::rig::due(&mut t.rig) && near) {
                        let moved = std::mem::take(&mut t.rig_moved) / super::rig::EVERY as f32;
                        let poses = super::rig::pose(rig, &mut t.rig, m, moved, size, m.scale());
                        for (i, p) in poses.iter().enumerate().take(t.bones as usize) {
                            if super::rig::changed(&mut t.rig, i, p) {
                                send(&tx, super::ent_anim::packet(data, bone_id(x.rid, i), &rig_meta(data, vt, p, true)));
                            }
                        }
                    }
                }
                // 独自モデルの形の動き（石像にしない）
                if let (true, Src::Mob(m, sub)) = (t.visual, &x.src) {
                    if let (Some((_, model, size)), Some(vt)) = (sub.visual, jtype(data, "item_display")) {
                        if !model.is_empty() {
                            let moved = ((x.pos[0] - t.pos[0]).powi(2) + (x.pos[2] - t.pos[2]).powi(2)).sqrt();
                            if let Some(am) = super::ent_anim::step(&mut t.anim, data, vt, size, moved, x.health < t.health, m.dead.is_some()) {
                                send(&tx, super::ent_anim::packet(data, visual_id(x.rid), &am));
                            }
                        }
                    }
                }
                if t.pos != x.pos || t.rot[0] != rot[0] || t.rot[1] != rot[1] {
                    if !label_only {
                        move_entity(&tx, data, eid(x.rid), x.pos, x.yaw, x.pitch, x.on_ground);
                        if t.visual {
                            move_entity(&tx, data, visual_id(x.rid), x.pos, x.yaw, 0.0, x.on_ground);
                        }
                        for i in 0..t.bones as usize {
                            move_entity(&tx, data, bone_id(x.rid, i), x.pos, x.yaw, 0.0, x.on_ground);
                        }
                        // 席は人が乗っている所だけ（空いた席を毎 tick 動かすと、汽車 3 両で 1 人に 1 tick 18 個になる）
                        if let (true, Src::Mob(m, _)) = (t.seat_live != 0, &x.src) {
                            for (i, p) in seat_points(m, x.pos, x.yaw).iter().enumerate().take(t.seats as usize) {
                                if t.seat_live & (1 << i) != 0 {
                                    move_entity(&tx, data, seat_id(x.rid, i), *p, 0.0, 0.0, false);
                                }
                            }
                        }
                    }
                    if t.label != 0 && !t.mounted && t.pos != x.pos {
                        move_entity(&tx, data, label_id(x.rid), lpos(x.pos), 0.0, 0.0, false);
                    }
                    t.pos = x.pos;
                }
                // 席に人が乗った: 止めていた席を今の位置へ（SET_PASSENGERS は ride::sync がこのあとに送る）
                if let (true, Src::Mob(m, _)) = (t.seats > 0, &x.src) {
                    let occ = occupied_seats(roster, x.rid, t.seats);
                    let new = occ & !t.seat_live;
                    if new != 0 {
                        for (i, p) in seat_points(m, x.pos, x.yaw).iter().enumerate().take(t.seats as usize) {
                            if new & (1 << i) != 0 {
                                move_entity(&tx, data, seat_id(x.rid, i), *p, 0.0, 0.0, false);
                            }
                        }
                    }
                    t.seat_live = occ;
                }
                if t.leash != leash {
                    t.leash = leash;
                    send_link(&tx, data, eid(x.rid), leash);
                }
                if label_only {
                    t.rot = rot;
                } else {
                    if t.rot[2] != rot[2] {
                        let mut w = pk!(data, "CLIENTBOUND_ROTATE_HEAD");
                        w.varint(eid(x.rid)).u8(rot[2]);
                        send(&tx, w);
                    }
                    t.rot = rot;
                    if x.health < t.health {
                        let mut w = pk!(data, "CLIENTBOUND_HURT_ANIMATION");
                        w.varint(eid(x.rid)).f32(x.yaw);
                        send(&tx, w);
                        if x.health <= 0.0 {
                            // 3 = 死ぬ
                            let mut w = pk!(data, "CLIENTBOUND_ENTITY_EVENT");
                            w.i32(eid(x.rid)).u8(3);
                            send(&tx, w);
                        }
                    }
                    t.health = x.health;
                    if t.equip != eh {
                        t.equip = eh;
                        send_equipment(&tx, data, x.rid, &conv(&x.equip));
                    }
                    if t.item != ih {
                        t.item = ih;
                        if let Some(it) = x.item {
                            let idx = info.meta_index("item").unwrap_or(8);
                            let mut w = pk!(data, "CLIENTBOUND_SET_ENTITY_DATA");
                            w.varint(eid(x.rid)).u8(idx).varint(7);
                            write_slot(&mut w, Some(it));
                            w.u8(0xff);
                            send(&tx, w);
                        }
                    }
                    if t.meta != mh && mh != 0 {
                        t.meta = mh;
                        t.voice = voice_of(data, &x);
                        send_meta(&tx, data, eid(x.rid), &md);
                    }
                    let cues = cues_of(data, &x);
                    if t.cues != cues {
                        for ev in super::mob_look::events(t.cues, cues) {
                            let mut w = pk!(data, "CLIENTBOUND_ENTITY_EVENT");
                            w.i32(eid(x.rid)).u8(ev);
                            send(&tx, w);
                        }
                        t.cues = cues;
                    }
                    if (t.scale - scale).abs() > 1e-3 {
                        t.scale = scale;
                        send_attr(&tx, data, eid(x.rid), &[(ATTR_SCALE, scale as f64)]);
                    }
                }
                t.height = height;
                if t.label != lh {
                    set_label(&tx, data, t, x.rid, is_player, lpos(x.pos), want_label.as_deref(), lh);
                }
            }
        }
    }
    sync_names(jp, sessions, data);
    sync_self(jp, s, data);
}

fn cues_of(data: &JavaData, x: &Seen) -> u8 {
    match &x.src {
        Src::Mob(m, _) => super::mob_look::cues(jname(data, x.ty), m),
        _ => 0,
    }
}

fn voice_of(data: &JavaData, x: &Seen) -> &'static str {
    match &x.src {
        Src::Mob(m, _) => super::mob_look::voice(jname(data, x.ty), m),
        _ => "",
    }
}

/// 頭上の文字（text_display）を出す・変える・消す。人には乗せる（動きに付いてくる）
#[allow(clippy::too_many_arguments)]
fn set_label(tx: &Sender<super::net::WCmd>, data: &JavaData, t: &mut Tracked, rid: u64, mount: bool, pos: [f32; 3], text: Option<&str>, lh: u64) {
    let Some(ty) = jtype(data, "text_display") else { return };
    let id = label_id(rid);
    match text {
        None => {
            if t.label != 0 {
                let mut w = pk!(data, "CLIENTBOUND_REMOVE_ENTITIES");
                w.varint(1).varint(id);
                send(tx, w);
            }
            t.label = 0;
            t.mounted = false;
        }
        Some(s) => {
            if t.label == 0 {
                add_entity(tx, data, id, &uuid_tagged(rid, 0x33), ty, pos, [0, 0, 0], 0);
                if mount {
                    let mut w = pk!(data, "CLIENTBOUND_SET_PASSENGERS");
                    w.varint(eid(rid)).varint(1).varint(id);
                    send(tx, w);
                    t.mounted = true;
                }
            }
            let mut m = Meta::new(&data.entities[ty as usize]);
            meta::label(&mut m, s);
            send_meta(tx, data, id, &m);
            t.label = lh;
        }
    }
}

/// 頭上の文字を出している人の、本来の名前を隠す（チーム karo_nametag・名札を出さない）
fn sync_names(jp: &mut JP, sessions: &HashMap<ConnId, Session>, data: &JavaData) {
    let want: HashSet<String> = sessions
        .values()
        .filter(|o| jp.ents.get(&o.runtime_id).is_some_and(|t| t.label != 0 && t.mounted))
        .map(|o| o.identity.display_name.chars().take(16).collect())
        .collect();
    if want == jp.ev.hidden {
        return;
    }
    const TEAM: &str = "karo_nametag";
    if !jp.ev.team {
        // 作る（mode 0）。26.3 の Parameters の並び（jar の STREAM_CODEC.composite）: 表示名・前・後ろ（文）・名札の見え方（1 = never）・
        // 押し合い（0 = always）・色（Optional。なし）・印（byte）。そのあと人の並び
        let mut w = pk!(data, "CLIENTBOUND_SET_PLAYER_TEAM");
        w.string(TEAM).u8(0);
        for _ in 0..3 {
            Nbt::Str(String::new()).write(&mut w.0);
        }
        w.varint(1).varint(0).bool(false).u8(0);
        w.varint(0);
        jp.send(w);
        jp.ev.team = true;
    }
    let add: Vec<&String> = want.difference(&jp.ev.hidden).collect();
    let del: Vec<&String> = jp.ev.hidden.difference(&want).collect();
    for (mode, list) in [(3u8, add), (4u8, del)] {
        if list.is_empty() {
            continue;
        }
        let mut w = pk!(data, "CLIENTBOUND_SET_PLAYER_TEAM");
        w.string(TEAM).u8(mode).varint(list.len() as i32);
        for n in list {
            w.string(n);
        }
        jp.send(w);
    }
    jp.ev.hidden = want;
}

/// 自分: 眠る姿（M12）・最大体力（V8・体力増強）・吸収の黄色いハート
fn sync_self(jp: &mut JP, s: &Session, data: &JavaData) {
    let Some(pt) = data.entity_of("minecraft:player") else { return };
    let info = &data.entities[pt as usize];
    let bed = s.body.sleeping.filter(|_| !s.dead);
    if jp.ev.self_sleep != Some(bed) {
        // 眠っていたのが起きた: 自分にも ANIMATE 0（起きる）を送る。Java の画面はこれで寝床の暗い画面を閉じる
        // （姿勢を立つに戻すだけでは「眠っている」のまま。ほかの人の起きるは observe が送る）
        if matches!(jp.ev.self_sleep, Some(Some(_))) && bed.is_none() {
            let mut w = pk!(data, "CLIENTBOUND_ANIMATE");
            w.varint(eid(jp.rid)).u8(0);
            jp.send(w);
        }
        jp.ev.self_sleep = Some(bed);
        let mut m = Meta::new(info);
        m.pose(if bed.is_some() { meta::SLEEPING } else { meta::STANDING });
        m.opt_block_pos("sleeping_pos", bed);
        send_meta(&jp.tx, data, eid(jp.rid), &m);
    }
    let hp = (s.body.max_health(), s.body.absorption.ceil());
    if jp.ev.self_hp != hp {
        if jp.ev.self_hp.0 != hp.0 {
            // 攻撃の待ち（C5）: 統合版には待ちが無いので、Java の目盛りがいつも満ちるよう attack_speed を大きく
            send_attr(&jp.tx, data, eid(jp.rid), &[(ATTR_MAX_HEALTH, hp.0 as f64), (ATTR_ATTACK_SPEED, 1024.0)]);
        }
        if jp.ev.self_hp.1 != hp.1 {
            let mut m = Meta::new(info);
            m.float("player_absorption", hp.1);
            send_meta(&jp.tx, data, eid(jp.rid), &m);
        }
        jp.ev.self_hp = hp;
    }
    // スキンのパーツ（上着・袖・ズボン・帽子の層）。Java は自分のエンティティにもこの値が来ないと 0 とみなし、
    // 三人称や持ち物の画面で外側の層を描かない（バニラは ClientInformation を受けて自分にも送る）。RESPAWN のあとも送り直す
    if jp.ev.self_skin != Some(s.skin_parts) {
        jp.ev.self_skin = Some(s.skin_parts);
        let mut m = Meta::new(info);
        m.byte("player_mode_customisation", s.skin_parts);
        send_meta(&jp.tx, data, eid(jp.rid), &m);
    }
}

/// 腕を振る（26.3 は SWING_ANIMATION: 番号・手 0 = 右・振り方 1 = whack・長さ 6 tick。ANIMATE には腕振りが無い）
fn swing(jp: &JP, data: &JavaData, rid: u64) {
    let mut w = pk!(data, "CLIENTBOUND_SWING_ANIMATION");
    w.varint(eid(rid)).varint(0).varint(1).varint(6);
    jp.send(w);
}

/// Java の人に積まれた統合版のパケットのうち、見た目に要るものを読む（捨てる前に。ほかの担当の読み替えの邪魔はしない）。
/// - Animate(44) 1 = 腕を振る → SWING_ANIMATION、3 = 起きる → ANIMATE 0
/// - ActorEvent(27) 4 = 攻撃（ゴーレム等は ENTITY_EVENT 4、ほかは腕を振る）
/// - SetActorData(39) の名札（4）だけの物 = スクリプトの Player.nameTag
pub(crate) fn observe(jp: &mut JP, data: &JavaData, id: u32, p: &[u8]) {
    if !matches!(id, 27 | 39 | 44) {
        return;
    }
    let mut r = crate::proto::io::Reader::new(p);
    if crate::proto::batch::read_header(&mut r).is_err() {
        return;
    }
    let _ = (|| -> crate::proto::io::Result<()> {
        match id {
            44 => {
                let action = r.u8()?;
                let rid = r.varu64()?;
                if rid == jp.rid || !jp.ents.contains_key(&rid) {
                    return Ok(());
                }
                match action {
                    1 => swing(jp, data, rid),
                    3 => {
                        // 26.3 の ANIMATE: 0 = 起きる・1 クリティカル・2 魔法のクリティカル（粒は fx の担当）
                        let mut w = pk!(data, "CLIENTBOUND_ANIMATE");
                        w.varint(eid(rid)).u8(0);
                        jp.send(w);
                    }
                    _ => {}
                }
            }
            27 => {
                let rid = r.varu64()?;
                let ev = r.u8()?;
                if ev != 4 || rid == jp.rid || !jp.ents.contains_key(&rid) {
                    return Ok(());
                }
                let ty = jp.ents.get(&rid).map(|t| t.ty).unwrap_or(u32::MAX);
                if let Some(t) = jp.ents.get_mut(&rid) {
                    t.anim.attack();
                }
                let golem = matches!(jname(data, ty), "iron_golem" | "ravager" | "hoglin" | "zoglin" | "warden" | "creaking" | "evoker_fangs");
                if golem {
                    let mut w = pk!(data, "CLIENTBOUND_ENTITY_EVENT");
                    w.i32(eid(rid)).u8(4);
                    jp.send(w);
                } else {
                    swing(jp, data, rid);
                }
            }
            39 => {
                let rid = r.varu64()?;
                if r.varu32()? != 1 {
                    return Ok(());
                }
                let (key, ty) = (r.varu32()?, r.varu32()?);
                if key != 4 || ty != 4 {
                    return Ok(());
                }
                let _legacy = r.u8()?;
                let name = r.string()?;
                jp.ev.tags.insert(rid, name);
            }
            _ => {}
        }
        Ok(())
    })();
}

/// モブがモブに乗る（ジョッキー・ラヴェジャーの襲撃者。Mob.mount）を「乗り物 → 乗っている者」に足す（play::Roster。全員で 1 回）
pub(crate) fn add_mob_riders(riders: &mut super::fast::FastMap<u64, Vec<i32>>, ents: &crate::game::entities::Entities, sessions: &HashMap<ConnId, Session>) {
    let mut any = false;
    for m in ents.mobs.list.values() {
        if let Some(v) = m.mount {
            riders.entry(v).or_default().push(eid(m.rid));
            any = true;
        }
    }
    if any {
        for v in riders.values_mut() {
            v.sort_unstable();
            v.dedup();
        }
    }
    // 並びを席の順に（操る人 → 2 人目 → ほか）。Java の SET_PASSENGERS は 1 人目を操る人として扱い、
    // 2 人乗りのボート・ラクダでは 1 人目を前の席、2 人目を後ろの席に置く（クライアントが自分で置く）。
    // 前は runtime id の順だったので、乗客の id が小さいと前後が入れ替わり、Java の乗客が操る人だと思い込んでいた
    for (v, list) in riders.iter_mut() {
        if list.len() < 2 {
            continue;
        }
        if let Some(m) = ents.mobs.list.get(v) {
            // 乗った順（操る人 → 2 人目 → 3 人目…。独自の乗り物の席も、この順に 0 番の席から割り当てる）
            let order: Vec<i32> = m.people().map(|r| eid(r.1)).collect();
            list.sort_by_key(|p| (order.iter().position(|x| x == p).unwrap_or(usize::MAX), *p));
        }
    }
    // 独自の乗り物（seat_points）: 並びを席の枠にする。i 番目 = rideable の i 番目の席に乗っている人（空は SEAT_EMPTY）、
    // そのあとに席の分からない人（BDS で合う席が無く [0,0,0] に座った人・モブ）。統合版の人の席は乗ったときに決まり、
    // 降りた人がいても変わらない（mobs/ride.rs）ので、人数の順ではなく Session.body.riding の席から決める
    for (v, list) in riders.iter_mut() {
        let Some(m) = ents.mobs.list.get(v) else { continue };
        let n = seat_points(m, m.pos, m.yaw).len();
        if n == 0 {
            continue;
        }
        let mut slots = vec![SEAT_EMPTY; n];
        let mut rest = vec![];
        for &p in list.iter() {
            let j = sessions
                .values()
                .find(|o| eid(o.runtime_id) == p)
                .and_then(|o| o.body.riding)
                .filter(|r| r.0 == *v)
                .and_then(|r| crate::game::mobs::ride::seat_index(m, r.1))
                .filter(|&j| j < n && slots[j] == SEAT_EMPTY);
            match j {
                Some(j) => slots[j] = p,
                None => rest.push(p),
            }
        }
        slots.extend(rest);
        *list = slots;
    }
}

/// 乗り物の、統合版の値 → Java の値の差（高さ・向き）。ゲームの中の値は統合版の決め方。
/// - ボートの高さ: 統合版は体の底 + 0.375 を位置にする（mobs/hull.rs の base_offset。BDS 1.26.70.3 で測った値）。Java の位置は体の底。
/// - トロッコの高さ:
///   - レールの外: 統合版は体の底 + 0.35（同じく測った値）、Java は体の底。
///   - レールの上: 統合版はレールのブロックの高さ + 0.5（mobs/cart.rs の RAIL_UP。BDS で測った値。坂は端から端へ + 1）。
///     Java は + 0.0625（26.3 の server.jar の OldMinecartBehavior.getPos。moveAlongTrack の終わりに setPos でこの y にする。坂も同じく + 1）。差は 0.4375。
///   Geyser はトロッコをいつも 0.35 で直している（VanillaEntities の minecart offset）。レールの上は BDS の値に合わせてここで 0.4375 にした。
/// - ボートの向き: 統合版の向きは Java の向き + 90 度（Geyser の BoatEntity: Java → 統合版で yaw + 90、統合版 → Java の MOVE_VEHICLE で − 90）。
/// - 馬・ロバ・ラバ・ブタ・ストライダー・ラクダ・ラマ・ハッピーガストは、統合版と Java で位置（足元）も向きも同じ（Geyser も直していない）。
/// これを直さずに送ると、Java の画面でボート・トロッコが浮き、ボートが横を向いて、2 人乗りの前後の席が左右にずれる
/// （乗る人の位置は Java のクライアントが乗り物の位置・向き・SET_PASSENGERS の並びから自分で決めるため、乗る人ごとずれる）。
/// 返り値: （Java の y = 統合版の y − 1 つ目、Java の yaw = 統合版の yaw − 2 つ目）
pub(crate) fn vehicle_to_java(m: &Mob) -> (f32, f32) {
    use crate::game::mobs::defs::VehicleKind;
    let d = m.def();
    match d.vehicle {
        Some(VehicleKind::Boat) => (crate::game::mobs::hull::base_offset(d), 90.0),
        Some(VehicleKind::Minecart) if m.rail => (0.5 - 0.0625, 0.0),
        _ => (crate::game::mobs::hull::base_offset(d), 0.0),
    }
}

/// Java の人が動かした乗り物（MOVE_VEHICLE）の位置・向きを、統合版の決め方に戻す（vehicle_to_java の逆）
pub(crate) fn vehicle_from_java(ents: &crate::game::entities::Entities, rid: u64, pos: [f32; 3], yaw: f32) -> ([f32; 3], f32) {
    match ents.mobs.list.get(&rid) {
        Some(m) => {
            let (dy, dyaw) = vehicle_to_java(m);
            ([pos[0], pos[1] + dy, pos[2]], yaw + dyaw)
        }
        None => (pos, yaw),
    }
}

/// RESPAWN（死んだ・次元を移った）のあと: Java のクライアントは自分の属性・entity data を捨てるので、最大体力・吸収・攻撃の待ちを送り直させる
pub(crate) fn reset_self(jp: &mut JP) {
    jp.ev.self_hp = (-1.0, -1.0);
    jp.ev.self_sleep = None;
    jp.ev.self_skin = None;
}
