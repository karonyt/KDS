//! Java のストラクチャーブロック。Java のクライアントは、OP の段 2 以上・クリエイティブで右クリックすると、自分で画面を開く
//! （中身はクライアントの持つブロックエンティティ。ここで統合版の StructureBlock を Java の structure_block（21）にして送る）。
//! 画面の「保存」「読み込み」「完了」で SET_STRUCTURE_BLOCK が来るので、統合版の StructureBlockUpdate
//! （Event::StructureBlock → game/structure_block.rs の update）にする。保存先・置き方は統合版と同じ。
//! 番号の対応（26.3 の jar）: 種類 SAVE 0・LOAD 1・CORNER 2・DATA 3 → 統合版 1・2・3・0。
//! 鏡 NONE 0・LEFT_RIGHT 1（z を返す）・FRONT_BACK 2（x を返す）→ 統合版 0・2・1。回す NONE・CW90・CW180・CCW90 は統合版の 0〜3 と同じ。
//! 確かさ: 本物の Java クライアントで開くところは確かめていない（gt-join は統合版だけ）。
use super::codec::Nbt;
use crate::game::session::{Event, Session, Shared};
use crate::proto::nbt::Compound;

/// block_entity_type の structure_block（26.3 の BlockEntityTypes の登録順）
pub const KIND: i32 = 21;

const MODES: [&str; 4] = ["DATA", "SAVE", "LOAD", "CORNER"]; // 統合版の data の番号 → Java の名前
const ROT: [&str; 4] = ["NONE", "CLOCKWISE_90", "CLOCKWISE_180", "COUNTERCLOCKWISE_90"];

/// 統合版の StructureBlock → Java の NBT（StructureBlockEntity.loadAdditional が読む名前）
pub fn java(be: &Compound) -> Option<(i32, Nbt)> {
    let i = |k: &str| be.int(k).unwrap_or(0) as i32;
    let b = |k: &str| Nbt::Byte((be.int(k).unwrap_or(0) != 0) as i8);
    let mode = MODES.get(i("data") as usize).copied().unwrap_or("DATA");
    let mirror = match i("mirror") {
        1 => "FRONT_BACK",
        2 => "LEFT_RIGHT",
        _ => "NONE",
    };
    let integ = match be.get("integrity") {
        Some(crate::proto::nbt::Value::Float(f)) => *f / 100.0,
        _ => 1.0,
    };
    let v = vec![
        ("name".into(), Nbt::Str(be.str("structureName").unwrap_or("").to_string())),
        ("author".into(), Nbt::Str(String::new())),
        ("metadata".into(), Nbt::Str(be.str("dataField").unwrap_or("").to_string())),
        ("posX".into(), Nbt::Int(i("xStructureOffset"))),
        ("posY".into(), Nbt::Int(i("yStructureOffset"))),
        ("posZ".into(), Nbt::Int(i("zStructureOffset"))),
        ("sizeX".into(), Nbt::Int(i("xStructureSize"))),
        ("sizeY".into(), Nbt::Int(i("yStructureSize"))),
        ("sizeZ".into(), Nbt::Int(i("zStructureSize"))),
        ("rotation".into(), Nbt::Str(ROT[(i("rotation") & 3) as usize].into())),
        ("mirror".into(), Nbt::Str(mirror.into())),
        ("mode".into(), Nbt::Str(mode.into())),
        ("ignoreEntities".into(), b("ignoreEntities")),
        ("strict".into(), Nbt::Byte(0)),
        ("powered".into(), b("isPowered")),
        ("showair".into(), Nbt::Byte(0)),
        ("showboundingbox".into(), b("showBoundingBox")),
        ("integrity".into(), Nbt::Float(integ)),
        ("seed".into(), Nbt::Long(be.int("seed").unwrap_or(0))),
    ];
    Some((KIND, Nbt::Compound(v)))
}

/// SET_STRUCTURE_BLOCK の中身（読んだまま）
pub(crate) struct Set {
    pub pos: [i32; 3],
    /// 0 UPDATE_DATA・1 SAVE_AREA・2 LOAD_AREA・3 SCAN_AREA
    pub update: i32,
    pub mode: i32,
    pub name: String,
    pub offset: [i32; 3],
    pub size: [i32; 3],
    pub mirror: i32,
    pub rotation: i32,
    pub data: String,
    pub integrity: f32,
    pub seed: i64,
    pub flags: u8,
}

/// Java の設定 → 統合版の StructureBlockUpdate（画面に無い値は今のブロックエンティティのまま）
pub(crate) fn set(s: &mut Session, shared: &Shared, j: Set) {
    let be = shared.world().and_then(|w| w.block_entity(j.pos, &shared.blocks, shared.fallback_block)).unwrap_or_default();
    let mut u = crate::game::structure_block::from_nbt(j.pos, &be);
    u.name = j.name.chars().take(128).collect();
    u.filtered = None;
    u.data_field = j.data.chars().take(128).collect();
    u.ty = match j.mode {
        0 => 1,
        1 => 2,
        2 => 3,
        _ => 0,
    };
    u.st.offset = j.offset;
    u.st.size = j.size;
    u.st.rotation = (j.rotation & 3) as u8;
    u.st.mirror = match j.mirror {
        1 => 2,
        2 => 1,
        _ => 0,
    };
    u.st.integrity = (j.integrity * 100.0).clamp(0.0, 100.0);
    u.st.seed = j.seed as u32;
    u.st.ignore_entities = j.flags & 1 != 0;
    u.show_bb = j.flags & 4 != 0;
    // 保存・読み込みのボタンは、種類が合うときだけ動かす（Java と同じ）
    u.trigger = matches!((j.update, u.ty), (1, 1) | (2, 2));
    s.events.push(Event::StructureBlock(Box::new(u)));
}
