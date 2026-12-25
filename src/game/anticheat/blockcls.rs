//! ブロックの分類（動きの検査で毎 tick 引くので、起動時に全状態ぶん作っておく）。

use std::collections::HashMap;
use std::sync::OnceLock;

/// 当たり判定がある
pub const SOLID: u16 = 1;
/// 当たり判定が丸ごとの四角
pub const FULL: u16 = 2;
/// 不透明で丸ごとの四角（壁越しの判定・アンチ X-ray）
pub const OPAQUE_FULL: u16 = 4;
/// 水・溶岩・泡の柱・昆布・海草
pub const LIQUID: u16 = 8;
/// はしご・つた・足場・ねじれ/しだれつた・洞窟のつた
pub const CLIMB: u16 = 16;
/// クモの巣・粉雪・スイートベリー・ハチミツ（落ちるのが遅い・張り付く）
pub const STICKY: u16 = 32;
/// スライム・ベッド（跳ねる）
pub const BOUNCE: u16 = 64;
/// 氷（滑る）
pub const ICE: u16 = 128;
/// 当たり判定が四角でない（階段・ハーフ・柵など。水を含められる物が多い）
pub const PARTIAL: u16 = 256;
/// ソウルサンド・ソウルソイル（ソウルスピード）
pub const SOUL: u16 = 512;
/// 当たり判定の表に箱は無いが、上の面に立てる（足場は上の面だけ当たる・粉雪は革のブーツで立てる）。
/// 12/14 Earth: 足場の柱の上に立っている人を「足もとに何も無い」と見ていた（足場の上を歩くと、重力より上にいる tick を数えていた）
pub const TOP: u16 = 1024;
/// シュルカーボックス（開くとふたが 0.5 上がり、上に乗っている人を押し上げる。開いている間はふたの上が床）。
/// 12/14 Earth: 上に立って開けると、押し上げられた所を「重力より上に浮いている」と見て戻していた（弾かれる）
pub const LID: u16 = 2048;
/// ピストンで動いている途中のブロックと、ピストンの頭
pub const MOVING: u16 = 4096;
/// 柵・板ガラス・鉄格子。表の箱は柱だけで、隣とつながる腕は置かれた所で決まる（mobs/physics.rs の arms_with）。
/// 12/24 Earth: 柵の列の、柱と柱のちょうど間に立っている人を「足もとに何も無い」と見て「飛ぶ 重力より上に（縦 0.00）」を 212 行出した
pub const CONN: u16 = 8192;

pub struct Info {
    pub cls: u16,
    pub boxes: Vec<[f32; 6]>,
}

static TABLE: OnceLock<HashMap<u32, Info>> = OnceLock::new();

pub fn init(blocks: &crate::data::Blocks, shared: &crate::game::session::Shared) {
    let mut m = HashMap::with_capacity(blocks.states.len());
    for st in &blocks.states {
        let n = st.name.strip_prefix("minecraft:").unwrap_or(&st.name);
        let props = shared.tables.blocks.get(&st.network_hash);
        let boxes = if st.network_hash == shared.air { vec![] } else { shared.tables.boxes(st.network_hash, shared.air) };
        let mut c = 0u16;
        if !boxes.is_empty() {
            c |= SOLID;
        }
        let full = boxes.len() == 1 && boxes[0] == [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        if full {
            c |= FULL;
            if props.is_some_and(|p| p.diffuse.is_none()) && !n.contains("glass") && !n.contains("leaves") && !n.contains("ice") && n != "barrier" && n != "slime" && n != "honey_block" && !n.contains("spawner") {
                c |= OPAQUE_FULL;
            }
        } else if !boxes.is_empty() {
            c |= PARTIAL;
        }
        if matches!(n, "water" | "flowing_water" | "lava" | "flowing_lava" | "bubble_column" | "kelp" | "seagrass" | "tall_seagrass") {
            c |= LIQUID;
        }
        if matches!(n, "ladder" | "vine" | "scaffolding" | "twisting_vines" | "weeping_vines" | "cave_vines" | "cave_vines_body_with_berries" | "cave_vines_head_with_berries") {
            c |= CLIMB;
        }
        if matches!(n, "web" | "powder_snow" | "sweet_berry_bush" | "honey_block") {
            c |= STICKY;
        }
        if n == "slime" || n == "bed" {
            c |= BOUNCE;
        }
        if matches!(n, "ice" | "packed_ice" | "blue_ice" | "frosted_ice") {
            c |= ICE;
        }
        if matches!(n, "soul_sand" | "soul_soil") {
            c |= SOUL;
        }
        if n.ends_with("shulker_box") {
            c |= LID;
        }
        if matches!(n, "moving_block" | "piston_arm_collision" | "sticky_piston_arm_collision") {
            c |= MOVING;
        }
        if boxes.is_empty() && matches!(n, "scaffolding" | "powder_snow") {
            c |= TOP;
        }
        use crate::game::mobs::physics::{conn_of, Conn};
        // 階段も、角の形は隣で決まる（表にあるのはまっすぐの形）
        if matches!(conn_of(shared, st.network_hash), Conn::Fence(_) | Conn::Thin | Conn::Stair(..)) {
            c |= CONN;
        }
        // 当たり判定の無い物は箱を持たない（引くたびに数えない）
        m.insert(st.network_hash, Info { cls: c, boxes });
    }
    let _ = TABLE.set(m);
}

/// 分類のビット（知らないブロックは丸ごとの固いブロックとみなす）
pub fn get(rid: u32) -> u16 {
    match TABLE.get().and_then(|t| t.get(&rid)) {
        Some(i) => i.cls,
        None => SOLID | FULL,
    }
}

/// 試験用: 表を直に入れる（init の代わり。1 回だけ）
#[cfg(test)]
pub fn init_for_test(m: HashMap<u32, Info>) {
    let _ = TABLE.set(m);
}

pub fn info(rid: u32) -> Option<&'static Info> {
    TABLE.get().and_then(|t| t.get(&rid))
}
