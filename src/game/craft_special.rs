//! 作業台の特別なレシピ（BDS の CraftingData の multi。統合版・Java で同じ決まり）。
//! 統合版はクライアントが multi の番号で CraftRecipe を送ってくる（inventory.rs の crafting_multi）。
//! Java はレシピの表に当たらないとき、ここで出来上がりを決める（java/play.rs の craft_take・見本）。
//!
//! BDS の multi（1.26.66 で撮った CraftingData の 14 個。UUID の意味は PocketMine-MP の MultiRecipe の表）:
//! | 番号 | UUID | 中身 | ここ |
//! |---|---|---|---|
//! | 2859 | b5c5d105… | 旗の模様を写す | `banner_duplicate` |
//! | 2860 | d81aaeaf… | 作業台で旗に模様（古い。今は機織り機） | 作らない（BDS のクライアントも出さない） |
//! | 2861 | …00c8 | 盾に旗の模様 | `shield_decoration` |
//! | 2862 | …0002 | 花火・花火の星・星の色あせ | `firework_rocket`・`firework_star`・`firework_star_fade` |
//! | 2863 | 85939755… | 地図を写す（作業台） | `map_clone` |
//! | 2864・2866・2867・2869 | 442d85ed… など | 製図台（写す・広げる・固定・位置） | inventory.rs の cartography |
//! | 2865 | d392b075… | 地図を広げる（作業台。地図 + 紙 8 枚） | `map_extend` |
//! | 2868 | aecd2294… | 地図に位置を出す（作業台。地図 + コンパス） | `map_upgrade` |
//! | 2870 | …0001 | 同じ道具 2 つを直す | `repair_item` |
//! | 2871 | d1ca6b84… | 署名した本を写す | `book_clone` |
//! | 2872 | 685a742a… | 飾り壺（陶片） | `decorated_pot` |
//!
//! multi ではないが中身を引き継ぐもの: シュルカーボックス・バンドルの染め直し（BDS の user_data_shapeless。carry_user_data）。
//! 怪しげなシチュー・効能付きの矢は BDS では普通のレシピ（shapeless・shaped）なので表のまま。
//! 革の防具を染めるのは統合版では大釜（作業台の multi は無い）。Java の作業台の armordye だけここで作る（`armor_dye`）。

use super::items::{Stack, Tables};
use crate::proto::nbt::{Compound, Value};

/// 並べた 1 つ（場所の番号・升の x と y・物）
#[derive(Clone)]
pub struct Cell {
    pub slot: usize,
    pub x: usize,
    pub y: usize,
    pub st: Stack,
}

/// 出来上がり
pub struct Special {
    pub kind: &'static str,
    pub out: Stack,
    /// 使わない（残す）場所（写す元の本・旗）
    pub keep: Vec<usize>,
    /// 写す地図の番号（地図の写しを止める仕組み。game/maps.rs の F の節）
    pub map: Option<i64>,
}

/// 統合版の作業台の場所 → 升（2×2 は 28〜31、3×3 は 32〜40）
pub fn bedrock_cell(slot: usize, st: Stack) -> Cell {
    let (x, y) = if (32..=40).contains(&slot) { ((slot - 32) % 3, (slot - 32) / 3) } else { ((slot - 28) % 2, (slot - 28) / 2) };
    Cell { slot, x, y, st }
}

/// 色の番号（統合版の古い染料の番号: 0 黒 … 15 白。花火の FireworkColor と同じ）
pub fn dye_index(name: &str) -> Option<u8> {
    Some(match name.trim_start_matches("minecraft:") {
        "black_dye" | "ink_sac" => 0,
        "red_dye" => 1,
        "green_dye" => 2,
        "brown_dye" | "cocoa_beans" => 3,
        "blue_dye" | "lapis_lazuli" => 4,
        "purple_dye" => 5,
        "cyan_dye" => 6,
        "light_gray_dye" => 7,
        "gray_dye" => 8,
        "pink_dye" => 9,
        "lime_dye" => 10,
        "yellow_dye" => 11,
        "light_blue_dye" => 12,
        "magenta_dye" => 13,
        "orange_dye" => 14,
        "white_dye" | "bone_meal" => 15,
        _ => return None,
    })
}

/// 花火の色（番号 → RGB。バニラの花火の色）
const FIREWORK_RGB: [u32; 16] = [
    0x1E1B1B, 0xB3312C, 0x3B511A, 0x51301A, 0x253192, 0x7B2FBE, 0x287697, 0xABABAB, 0x434343, 0xD88198, 0x41CD34, 0xDECF2A, 0x6689D3, 0xC354CD, 0xEB8844, 0xF0F0F0,
];
/// 染料の色（革を染める。バニラの染料の色）
pub const DYE_RGB: [u32; 16] = [
    0x1D1D21, 0xB02E26, 0x5E7C16, 0x835432, 0x3C44AA, 0x8932B8, 0x169C9C, 0x9D9D97, 0x474F52, 0xF38BAA, 0x80C71F, 0xFED83D, 0x3AB3DA, 0xC74EBD, 0xF9801D, 0xF9FFFE,
];

fn stack(t: &Tables, name: &str, meta: u32, count: u8) -> Option<Stack> {
    t.by_name(name).map(|i| Stack { id: i.id, meta, count, block_rid: 0, nbt: None, stack_id: 0 })
}

/// 色を混ぜる（バニラの革の染め方: 平均を、いちばん明るい成分の平均に合わせる）
fn mix(cols: &[u32]) -> u32 {
    if cols.is_empty() {
        return 0;
    }
    let n = cols.len() as u32;
    let (mut r, mut g, mut b, mut m) = (0u32, 0u32, 0u32, 0u32);
    for c in cols {
        let (cr, cg, cb) = ((c >> 16) & 255, (c >> 8) & 255, c & 255);
        r += cr;
        g += cg;
        b += cb;
        m += cr.max(cg).max(cb);
    }
    let (r, g, b) = (r / n, g / n, b / n);
    let avg_max = m / n;
    let cur_max = r.max(g).max(b).max(1);
    let f = |v: u32| (v * avg_max / cur_max).min(255);
    (f(r) << 16) | (f(g) << 8) | f(b)
}

fn is_head(n: &str) -> bool {
    matches!(
        n.trim_start_matches("minecraft:"),
        "skull" | "skeleton_skull" | "wither_skeleton_skull" | "zombie_head" | "player_head" | "creeper_head" | "dragon_head" | "piglin_head"
    )
}

/// 並べた物に当たる特別なレシピ。当たらなければ Err（理由）
pub fn find(t: &Tables, grid: &[Cell]) -> Result<Special, String> {
    let names: Vec<&str> = grid.iter().map(|c| t.name(c.st.id)).collect();
    let count = |n: &str| names.iter().filter(|x| **x == n).count();
    let only = |ok: &dyn Fn(&str) -> bool| names.iter().all(|n| ok(n));
    let one = |n: &str| grid.iter().find(|c| t.name(c.st.id) == n);
    let mk = |kind: &'static str, out: Stack| Ok(Special { kind, out, keep: vec![], map: None });
    if grid.is_empty() {
        return Err("何も無い".into());
    }
    // ---- 地図 ----
    if count("minecraft:filled_map") == 1 {
        let m = one("minecraft:filled_map").unwrap();
        let id = super::maps::uuid_of(&m.st);
        // 写す: 描いた地図 1 枚 + 白紙の地図 1〜8 枚 → 1 + 白紙の枚数
        if grid.len() >= 2 && only(&|n| n == "minecraft:filled_map" || n == "minecraft:empty_map") {
            let mut out = m.st.clone();
            out.count = grid.len() as u8;
            out.stack_id = 0;
            return Ok(Special { kind: "map_clone", out, keep: vec![], map: id });
        }
        // 広げる: 描いた地図（真ん中）+ 紙 8 枚
        if grid.len() == 9 && count("minecraft:paper") == 8 && m.x == 1 && m.y == 1 {
            let mut tag = m.st.nbt.clone().unwrap_or_default();
            let scale = tag.int("map_scale").unwrap_or(0) as i32;
            if scale >= 4 || tag.int("map_is_locked").unwrap_or(0) != 0 {
                return Err("これ以上広げられない".into());
            }
            tag.insert("map_scale", Value::Int(scale + 1));
            tag.insert("map_is_scaling", Value::Byte(1));
            let mut out = m.st.clone();
            out.count = 1;
            out.stack_id = 0;
            out.nbt = Some(tag);
            return mk("map_extend", out);
        }
        // 位置を出す: 描いた地図 + コンパス
        if grid.len() == 2 && count("minecraft:compass") == 1 {
            let mut tag = m.st.nbt.clone().unwrap_or_default();
            tag.insert("map_display_players", Value::Byte(1));
            let mut out = m.st.clone();
            out.count = 1;
            out.stack_id = 0;
            out.nbt = Some(tag);
            return mk("map_upgrade", out);
        }
    }
    // ---- 盾に旗の模様・旗の模様を写す ----
    let pats = |s: &Stack| match s.nbt.as_ref().and_then(|n| n.get("Patterns")) {
        Some(Value::List(_, l)) if !l.is_empty() => Some(l.clone()),
        _ => None,
    };
    if grid.len() == 2 && count("minecraft:shield") == 1 && count("minecraft:banner") == 1 {
        let shield = &one("minecraft:shield").unwrap().st;
        let banner = &one("minecraft:banner").unwrap().st;
        if shield.nbt.as_ref().is_some_and(|n| n.get("Base").is_some()) {
            return Err("模様の付いた盾".into());
        }
        let mut out = shield.clone();
        out.count = 1;
        out.stack_id = 0;
        let mut tag = out.nbt.clone().unwrap_or_default();
        // BDS 1.26.70.3（12/26 bp/KaroUi1）: {Base, Damage: 0, Type: 0}。旗の中の情報を写し、模様の無い旗なら Patterns は付かない。
        // BDS で作られて残っている Earth の盾 30 枚余りも Type つき。前は Type が無く、模様の無い旗で空の Patterns を付けていた
        for k in ["Type", "Patterns", "BlockEntityVersion"] {
            if let Some(v) = banner.nbt.as_ref().and_then(|n| n.get(k)) {
                if !matches!(v, Value::List(_, l) if l.is_empty()) {
                    tag.insert(k, v.clone());
                }
            }
        }
        if tag.get("Type").is_none() {
            tag.insert("Type", Value::Int(0));
        }
        if tag.get("Damage").is_none() {
            tag.insert("Damage", Value::Int(0));
        }
        tag.insert("Base", Value::Int(banner.meta as i32));
        out.nbt = Some(tag);
        return mk("shield_decoration", out);
    }
    if grid.len() == 2 && count("minecraft:banner") == 2 && grid[0].st.meta == grid[1].st.meta {
        let (src, _) = match (pats(&grid[0].st), pats(&grid[1].st)) {
            (Some(_), None) => (&grid[0], &grid[1]),
            (None, Some(_)) => (&grid[1], &grid[0]),
            _ => return Err("模様のある旗と無地の旗を並べる".into()),
        };
        let mut out = src.st.clone();
        out.count = 1;
        out.stack_id = 0;
        return Ok(Special { kind: "banner_duplicate", out, keep: vec![src.slot], map: None });
    }
    // ---- 署名した本を写す: 署名した本（原本か写しの写しまで）+ 本と羽ペン 1〜8 冊 ----
    if count("minecraft:written_book") == 1 && grid.len() >= 2 && only(&|n| n == "minecraft:written_book" || n == "minecraft:writable_book") {
        let src = one("minecraft:written_book").unwrap();
        let mut tag = src.st.nbt.clone().unwrap_or_default();
        let generation = tag.int("generation").unwrap_or(0) as i32;
        if generation >= 2 {
            return Err("写しの写しはもう写せない".into());
        }
        tag.insert("generation", Value::Int(generation + 1));
        let mut out = src.st.clone();
        out.count = (grid.len() - 1) as u8;
        out.stack_id = 0;
        out.nbt = Some(tag);
        return Ok(Special { kind: "book_clone", out, keep: vec![src.slot], map: None });
    }
    // ---- 花火 ----
    let gunpowder = count("minecraft:gunpowder");
    if count("minecraft:paper") == 1 && (1..=3).contains(&gunpowder) && only(&|n| matches!(n, "minecraft:paper" | "minecraft:gunpowder" | "minecraft:firework_star")) {
        // 花火: 紙 + 火薬 1〜3 + 星 0〜7 → 3 本（Flight = 火薬の数）
        let stars: Vec<Value> = grid.iter().filter(|c| t.name(c.st.id) == "minecraft:firework_star").filter_map(|c| c.st.nbt.as_ref()?.compound("FireworksItem").cloned().map(Value::Compound)).collect();
        let mut fw = Compound::new();
        fw.insert("Explosions", Value::List(10, stars));
        fw.insert("Flight", Value::Byte(gunpowder as i8));
        let mut out = stack(t, "minecraft:firework_rocket", 0, 3).ok_or("花火が無い")?;
        out.nbt = Some(Compound::new().with("Fireworks", Value::Compound(fw)));
        return mk("firework_rocket", out);
    }
    let dyes: Vec<u8> = names.iter().filter_map(|n| dye_index(n)).collect();
    if gunpowder == 1 && !dyes.is_empty() {
        // 花火の星: 火薬 1 + 染料 1〜8 + 形（火の玉・金塊・頭・羽根のどれか 1 つ）+ ダイヤ（尾）+ グロウストーンダスト（瞬き）
        let mut shape: Option<i8> = None;
        let (mut trail, mut flicker) = (false, false);
        for n in &names {
            let s = match n.trim_start_matches("minecraft:") {
                "gunpowder" => continue,
                "fire_charge" => Some(1),
                "gold_nugget" => Some(2),
                x if is_head(x) => Some(3),
                "feather" => Some(4),
                "diamond" if !trail => {
                    trail = true;
                    None
                }
                "glowstone_dust" if !flicker => {
                    flicker = true;
                    None
                }
                _ if dye_index(n).is_some() => None,
                _ => return Err("花火の星に使えない物".into()),
            };
            if let Some(s) = s {
                if shape.replace(s).is_some() {
                    return Err("形は 1 つだけ".into());
                }
            }
        }
        let mut c = Compound::new();
        c.insert("FireworkColor", Value::ByteArray(dyes.clone()));
        c.insert("FireworkFade", Value::ByteArray(vec![]));
        c.insert("FireworkFlicker", Value::Byte(flicker as i8));
        c.insert("FireworkTrail", Value::Byte(trail as i8));
        c.insert("FireworkType", Value::Byte(shape.unwrap_or(0)));
        let rgb = mix(&dyes.iter().map(|&d| FIREWORK_RGB[d as usize]).collect::<Vec<_>>());
        let mut out = stack(t, "minecraft:firework_star", dyes[0] as u32, 1).ok_or("花火の星が無い")?;
        out.nbt = Some(Compound::new().with("FireworksItem", Value::Compound(c)).with("customColor", Value::Int((0xFF00_0000 | rgb) as i32)));
        return mk("firework_star", out);
    }
    if count("minecraft:firework_star") == 1 && !dyes.is_empty() && dyes.len() == grid.len() - 1 {
        // 星の色あせ: 星 + 染料 1〜8
        let star = one("minecraft:firework_star").unwrap();
        let mut tag = star.st.nbt.clone().ok_or("色の無い星")?;
        let mut c = tag.compound("FireworksItem").cloned().ok_or("色の無い星")?;
        c.insert("FireworkFade", Value::ByteArray(dyes));
        tag.insert("FireworksItem", Value::Compound(c));
        let mut out = star.st.clone();
        out.count = 1;
        out.stack_id = 0;
        out.nbt = Some(tag);
        return mk("firework_star_fade", out);
    }
    // ---- 革の防具を染める（Java の armordye。統合版は大釜）----
    let leather = |n: &str| matches!(n.trim_start_matches("minecraft:"), "leather_helmet" | "leather_chestplate" | "leather_leggings" | "leather_boots" | "leather_horse_armor" | "wolf_armor");
    if names.iter().filter(|n| leather(n)).count() == 1 && !dyes.is_empty() && dyes.len() == grid.len() - 1 {
        let arm = grid.iter().find(|c| leather(t.name(c.st.id))).unwrap();
        let mut cols: Vec<u32> = dyes.iter().map(|&d| DYE_RGB[d as usize]).collect();
        if let Some(c) = arm.st.nbt.as_ref().and_then(|n| n.int("customColor")) {
            cols.push(c as u32 & 0xFFFFFF);
        }
        let mut tag = arm.st.nbt.clone().unwrap_or_default();
        tag.insert("customColor", Value::Int((0xFF00_0000 | mix(&cols)) as i32));
        let mut out = arm.st.clone();
        out.count = 1;
        out.stack_id = 0;
        out.nbt = Some(tag);
        return mk("armor_dye", out);
    }
    // ---- 飾り壺: 陶片かレンガ 4 つを菱形に（上・左・右・下）----
    let sherd = |n: &str| n == "minecraft:brick" || n.ends_with("_pottery_sherd");
    if grid.len() == 4 && only(&|n| sherd(n)) && !only(&|n| n == "minecraft:brick") {
        let at = |x: usize, y: usize| grid.iter().find(|c| c.x == x && c.y == y);
        // 3×3 の菱形だけ（真ん中の列・行）
        if let (Some(top), Some(left), Some(right), Some(bottom)) = (at(1, 0), at(0, 1), at(2, 1), at(1, 2)) {
            let list = [top, left, right, bottom].iter().map(|c| Value::String(t.name(c.st.id).to_string())).collect();
            let mut out = stack(t, "minecraft:decorated_pot", 0, 1).ok_or("飾り壺が無い")?;
            out.nbt = Some(Compound::new().with("sherds", Value::List(8, list)));
            return mk("decorated_pot", out);
        }
    }
    // ---- 同じ道具 2 つを直す（耐久を足して 5% 足す。呪い以外のエンチャントは消える）----
    if grid.len() == 2 && grid[0].st.id == grid[1].st.id && grid.iter().all(|c| c.st.count == 1) {
        let max = super::enchant::max_durability(t, grid[0].st.id);
        if max > 0 {
            let left = |s: &Stack| (max - super::enchant::damage(s)).max(0);
            let sum = left(&grid[0].st) + left(&grid[1].st) + max * 5 / 100;
            let mut out = stack(t, t.name(grid[0].st.id), grid[0].st.meta, 1).ok_or("道具が無い")?;
            super::enchant::set_damage(&mut out, (max - sum).max(0));
            let curses: Vec<(i32, i32)> = [&grid[0].st, &grid[1].st]
                .iter()
                .flat_map(|s| super::enchant::list(s))
                .filter(|e| super::enchant::def(e.0).is_some_and(|d| d.curse))
                .fold(vec![], |mut v, e| {
                    if !v.iter().any(|x: &(i32, i32)| x.0 == e.0) {
                        v.push(e);
                    }
                    v
                });
            super::enchant::set_list(&mut out, &curses);
            return mk("repair_item", out);
        }
    }
    Err("作業台の特別なレシピに合わない".into())
}

/// 中身を引き継ぐレシピ（BDS の user_data_shapeless: シュルカーボックス・バンドルの染め直しなど）。
/// 出来上がりに、並べた物のうち染料ではない物の tag を写す（中身・名前）
pub fn carry_user_data(t: &Tables, grid: &[Cell], out: &mut Stack) {
    if let Some(src) = grid.iter().find(|c| c.st.nbt.is_some() && dye_index(t.name(c.st.id)).is_none()) {
        out.nbt = src.st.nbt.clone();
    }
}
