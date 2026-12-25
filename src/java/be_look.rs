//! B2・B3: ブロックエンティティで描くブロックの見た目（Java 26.3）。
//!
//! - B2: Java のクライアントは、チャンクを読んだときにパケットに入っているブロックエンティティだけを作る。
//!   チェスト・エンダーチェスト・シュルカー・旗・頭・ベル・飾り壺は、ブロックエンティティが無いと描かれない（透明）。
//!   そこで Java の状態がこれらのとき、チャンクに中身（統合版の BE から作る。無ければ空）を入れる。
//!   種類の番号は 26.3 の jar の BlockEntityTypes の登録順（chest 1・trapped_chest 2・ender_chest 3・skull 16・banner 20・
//!   shulker_box 24・bell 30・decorated_pot 41。銅のチェストは chest）。26.3 のベッドはブロックエンティティではない。
//!   ブロックの種類に合わない BE を送るとクライアントが落ちうるので、種類は統合版の BE ではなく Java のブロックで決める。
//!   12/25 に足した: エンドポータル・エンドゲートウェイ・コンジット・銅のゴーレムの像（透明だった）と、ビーコンの光・エンチャント台と書見台の本・
//!   焚き火と棚の上の物・怪しげな砂の中の物・トライアルスポナーの中のモブ・保管庫の中の物・硫黄の噴き出しとガス（そこだけ見えなかった）
//! - B3: 統合版は色や中身を BE に持つが、Java はブロックの状態に持つものを、BE を見て状態を直す。
//!   ベッドの色（color: 羊毛の順）・旗の地の色（Base: 染料の順 = 15 − Java の順）・植木鉢の中身（PlantBlock → potted_xxx）・
//!   チェストのつながり（pairx/pairz → type=left/right）・床の頭の向き（Rotation 度 → rotation 0〜15）・
//!   書見台の本（hasBook → has_book）・銅のゴーレムの像の姿（Pose → copper_golem_pose）。
//!   旗の模様は BE の patterns で送る。
//!   ブロックが変わったときの BLOCK_UPDATE（play.rs）も `fix` を通す。

use super::codec::Nbt;
use super::data::JavaData;
use crate::game::session::Shared;
use crate::proto::nbt::{Compound, Value};
use std::collections::HashMap;
use std::sync::OnceLock;

/// Java の染料の順
const COLORS: [&str; 16] = ["white", "orange", "magenta", "light_blue", "yellow", "lime", "pink", "gray", "light_gray", "cyan", "purple", "blue", "brown", "green", "red", "black"];

#[derive(Clone, Copy, PartialEq)]
enum K {
    None,
    Chest,
    Trapped,
    Ender,
    Shulker,
    Banner,
    WallBanner,
    Skull,
    WallSkull,
    Bell,
    Pot,
    Bed,
    FlowerPot,
    EnchantTable,
    EndPortal,
    Beacon,
    EndGateway,
    Conduit,
    Lectern,
    Campfire,
    Shelf,
    Brushable,
    TrialSpawner,
    Vault,
    Statue,
    Sulfur,
    Sign,
    HangingSign,
}

struct Tab {
    kind: Vec<K>,
    /// ブロックの名前（minecraft: なし）→ 番号（data.blocks）
    by_name: HashMap<String, usize>,
}

fn tab(data: &JavaData) -> &'static Tab {
    static T: OnceLock<Tab> = OnceLock::new();
    T.get_or_init(|| {
        let mut kind = vec![K::None; data.state_block.len()];
        let mut by_name = HashMap::new();
        for (i, b) in data.blocks.iter().enumerate() {
            let n = b.name.trim_start_matches("minecraft:");
            by_name.insert(n.to_string(), i);
            let k = if n == "chest" || n.ends_with("copper_chest") {
                K::Chest
            } else if n == "trapped_chest" {
                K::Trapped
            } else if n == "ender_chest" {
                K::Ender
            } else if n.ends_with("shulker_box") {
                K::Shulker
            } else if n.ends_with("_wall_banner") {
                K::WallBanner
            } else if n.ends_with("_banner") {
                K::Banner
            } else if n.ends_with("_wall_skull") || n.ends_with("_wall_head") {
                K::WallSkull
            } else if n.ends_with("_skull") || (n.ends_with("_head") && !n.contains("piston")) {
                K::Skull
            } else if n == "bell" {
                K::Bell
            } else if n == "decorated_pot" {
                K::Pot
            } else if n.ends_with("_bed") {
                K::Bed
            } else if n == "flower_pot" {
                K::FlowerPot
            } else if n.ends_with("_hanging_sign") {
                K::HangingSign
            } else if n.ends_with("_sign") {
                K::Sign
            } else if n.ends_with("_shelf") {
                K::Shelf
            } else if n.ends_with("copper_golem_statue") {
                K::Statue
            } else {
                match n {
                    "enchanting_table" => K::EnchantTable,
                    "end_portal" => K::EndPortal,
                    "beacon" => K::Beacon,
                    "end_gateway" => K::EndGateway,
                    "conduit" => K::Conduit,
                    "lectern" => K::Lectern,
                    "campfire" | "soul_campfire" => K::Campfire,
                    "suspicious_sand" | "suspicious_gravel" => K::Brushable,
                    "trial_spawner" => K::TrialSpawner,
                    "vault" => K::Vault,
                    "potent_sulfur" => K::Sulfur,
                    _ => K::None,
                }
            };
            for s in b.min..=b.max {
                if let Some(x) = kind.get_mut(s as usize) {
                    *x = k;
                }
            }
        }
        Tab { kind, by_name }
    })
}

fn kind(data: &JavaData, st: u32) -> K {
    tab(data).kind.get(st as usize).copied().unwrap_or(K::None)
}

/// 状態が BE を必要とする（チャンクの中を探す前に早く飛ばす）
pub(crate) fn wants(data: &JavaData, st: u32) -> bool {
    kind(data, st) != K::None
}

/// 同じ並びの状態を持つ別のブロックへ（white_bed の 5 番目 → red_bed の 5 番目）
fn rename(data: &JavaData, st: u32, to: &str) -> Option<u32> {
    let t = tab(data);
    let from = &data.blocks[*data.state_block.get(st as usize)? as usize];
    let b = &data.blocks[*t.by_name.get(to)?];
    let off = st - from.min;
    (b.max - b.min == from.max - from.min).then_some(b.min + off)
}

fn block_name(data: &JavaData, st: u32) -> &str {
    data.state_block.get(st as usize).map(|&b| data.blocks[b as usize].name.trim_start_matches("minecraft:")).unwrap_or("")
}

fn num(be: &Compound, k: &str) -> Option<f64> {
    match be.get(k)? {
        Value::Byte(x) => Some(*x as f64),
        Value::Short(x) => Some(*x as f64),
        Value::Int(x) => Some(*x as f64),
        Value::Long(x) => Some(*x as f64),
        Value::Float(x) => Some(*x as f64),
        Value::Double(x) => Some(*x),
        _ => None,
    }
}

/// BE を見て Java の状態を直す（B3）。直すものが無ければそのまま
pub(crate) fn fix(data: &JavaData, shared: &Shared, p: [i32; 3], st: u32, be: Option<&Compound>) -> u32 {
    let Some(be) = be else { return st };
    let k = kind(data, st);
    let colored = |base: &str, idx: Option<f64>| -> Option<u32> {
        let i = idx? as i64;
        if !(0..16).contains(&i) {
            return None;
        }
        let cur = block_name(data, st);
        let want = format!("{}_{base}", COLORS[i as usize]);
        if cur == want { None } else { rename(data, st, &want) }
    };
    let out = match k {
        K::Bed => colored("bed", num(be, "color")),
        K::Banner => colored("banner", num(be, "Base").map(|b| 15.0 - b)),
        K::WallBanner => colored("wall_banner", num(be, "Base").map(|b| 15.0 - b)),
        K::FlowerPot => (|| {
            let plant = be.compound("PlantBlock")?;
            let name = plant.str("name")?;
            let bs = match plant.compound("states") {
                Some(s) => shared.blocks.find(name, s).or_else(|| shared.blocks.default_of(name)),
                None => shared.blocks.default_of(name),
            }?;
            let j = data.state_of(bs.network_hash);
            let n = format!("potted_{}", block_name(data, j));
            let b = &data.blocks[*tab(data).by_name.get(&n)?];
            Some(b.default)
        })(),
        K::Chest | K::Trapped => (|| {
            // facing（north south west east）× 6 + type（single left right）× 2 + waterlogged
            let (px, pz) = (num(be, "pairx")? as i32, num(be, "pairz")? as i32);
            let d = (px - p[0], pz - p[2]);
            let b = &data.blocks[*data.state_block.get(st as usize)? as usize];
            let off = st - b.min;
            let (f, wl) = (off / 6, off % 2);
            // 時計回り: north→east south→west west→north east→south
            let (cw, ccw) = match f {
                0 => ((1, 0), (-1, 0)),
                1 => ((-1, 0), (1, 0)),
                2 => ((0, -1), (0, 1)),
                _ => ((0, 1), (0, -1)),
            };
            let ty = if d == cw {
                1
            } else if d == ccw {
                2
            } else {
                return None;
            };
            Some(b.min + f * 6 + ty * 2 + wl)
        })(),
        K::Skull => (|| {
            // powered（true false）× 16 + rotation
            let r = num(be, "Rotation")?;
            let b = &data.blocks[*data.state_block.get(st as usize)? as usize];
            if b.max - b.min != 31 {
                return None;
            }
            let off = st - b.min;
            let rot = ((r / 22.5).round() as i64).rem_euclid(16) as u32;
            Some(b.min + (off / 16) * 16 + rot)
        })(),
        K::Lectern => (|| {
            // facing × 4 + has_book（true false）× 2 + powered
            let b = &data.blocks[*data.state_block.get(st as usize)? as usize];
            let empty = num(be, "hasBook").unwrap_or(0.0) == 0.0;
            (b.max - b.min == 15).then(|| b.min + ((st - b.min) & !2) + if empty { 2 } else { 0 })
        })(),
        K::Statue => (|| {
            // copper_golem_pose（standing sitting running star）× 8 + facing × 2 + waterlogged
            let pose = (num(be, "Pose")? as i64).rem_euclid(4) as u32;
            let b = &data.blocks[*data.state_block.get(st as usize)? as usize];
            (b.max - b.min == 31).then(|| b.min + pose * 8 + (st - b.min) % 8)
        })(),
        _ => None,
    };
    out.unwrap_or(st)
}

/// 旗の模様の短い名前（統合版の Pattern）→ Java の banner_pattern
pub(crate) fn pattern_name(code: &str) -> Option<&'static str> {
    Some(match code {
        "bs" => "stripe_bottom",
        "ts" => "stripe_top",
        "ls" => "stripe_left",
        "rs" => "stripe_right",
        "cs" => "stripe_center",
        "ms" => "stripe_middle",
        "drs" => "stripe_downright",
        "dls" => "stripe_downleft",
        "ss" => "small_stripes",
        "cr" => "cross",
        "sc" => "straight_cross",
        "bt" => "triangle_bottom",
        "tt" => "triangle_top",
        "bts" => "triangles_bottom",
        "tts" => "triangles_top",
        "ld" => "diagonal_left",
        "rd" => "diagonal_up_right",
        "lud" => "diagonal_up_left",
        "rud" => "diagonal_right",
        "mc" => "circle",
        "mr" => "rhombus",
        "vh" => "half_vertical",
        "hh" => "half_horizontal",
        "vhr" => "half_vertical_right",
        "hhb" => "half_horizontal_bottom",
        "bl" => "square_bottom_left",
        "br" => "square_bottom_right",
        "tl" => "square_top_left",
        "tr" => "square_top_right",
        "bo" => "border",
        "cbo" => "curly_border",
        "gra" => "gradient",
        "gru" => "gradient_up",
        "bri" => "bricks",
        "glb" => "globe",
        "cre" => "creeper",
        "sku" => "skull",
        "flo" => "flower",
        "moj" => "mojang",
        "pig" => "piglin",
        "flw" => "flow",
        "gus" => "guster",
        _ => return None,
    })
}

fn banner_nbt(be: Option<&Compound>) -> Nbt {
    let mut list = vec![];
    if let Some(Value::List(_, l)) = be.and_then(|b| b.get("Patterns")) {
        for v in l {
            let Value::Compound(c) = v else { continue };
            let Some(pat) = c.str("Pattern").and_then(pattern_name) else { continue };
            let col = c.int("Color").unwrap_or(0).clamp(0, 15);
            list.push(Nbt::Compound(vec![("pattern".into(), Nbt::Str(format!("minecraft:{pat}"))), ("color".into(), Nbt::Str(COLORS[(15 - col) as usize].into()))]));
        }
    }
    Nbt::Compound(vec![("patterns".into(), Nbt::List(list))])
}

fn pot_nbt(be: Option<&Compound>) -> Nbt {
    let mut v = vec![];
    if let Some(Value::List(_, l)) = be.and_then(|b| b.get("sherds")) {
        let s: Vec<Nbt> = l.iter().filter_map(|x| if let Value::String(s) = x { Some(Nbt::Str(s.clone())) } else { None }).take(4).collect();
        if s.len() == 4 {
            v.push(("sherds".into(), Nbt::List(s)));
        }
    }
    Nbt::Compound(v)
}

/// 統合版の物（NBT）→ Java の ItemStack（NBT）。ブロックの中や上に見せる分だけ: 独自アイテムのモデル・エンチャントの光・革の色
fn item_nbt(data: &JavaData, c: &Compound) -> Option<Vec<(String, Nbt)>> {
    let name = c.str("Name").filter(|n| !n.is_empty())?;
    let count = c.int("Count").unwrap_or(1).min(99) as i32;
    if count <= 0 {
        return None;
    }
    let mut parts: Vec<(String, Nbt)> = vec![];
    let id = match super::rpack::map(data).items.get(name) {
        Some(m) => {
            if let Some(model) = &m.model {
                parts.push(("minecraft:item_model".into(), Nbt::Str(model.clone())));
            }
            m.base
        }
        None => data.item_of(name, c.int("Damage").unwrap_or(0) as u32)?,
    };
    let tag = c.compound("tag");
    if tag.is_some_and(|t| t.get("ench").is_some()) {
        parts.push(("minecraft:enchantment_glint_override".into(), Nbt::Byte(1)));
    }
    if let Some(col) = tag.and_then(|t| t.int("customColor")) {
        parts.push(("minecraft:dyed_color".into(), Nbt::Int((col & 0xFF_FFFF) as i32)));
    }
    // 薬の色（効能付きの矢は、統合版では矢の値で分かれる）
    let meta = c.int("Damage").unwrap_or(0) as u32;
    let mut id = id;
    let kind = match name.trim_start_matches("minecraft:") {
        "potion" | "splash_potion" | "lingering_potion" => super::comp_more::potion_name(meta),
        "arrow" if meta > 0 => {
            id = super::comp_more::tipped_arrow(data).map_or(id, |t| t as _);
            super::comp_more::potion_name(meta - 1)
        }
        _ => None,
    };
    if let Some(p) = kind {
        parts.push(("minecraft:potion_contents".into(), Nbt::Compound(vec![("potion".into(), Nbt::Str(format!("minecraft:{p}")))])));
    }
    let java = data.items.get(id as usize)?.name.trim_start_matches("minecraft:");
    let mut v = vec![("id".to_string(), Nbt::Str(format!("minecraft:{java}"))), ("count".to_string(), Nbt::Int(count))];
    if !parts.is_empty() {
        v.push(("components".into(), Nbt::Compound(parts)));
    }
    Some(v)
}

/// 番号つきの物の並び（焚き火・棚の Items）
fn items_nbt<'a>(data: &JavaData, items: impl Iterator<Item = (usize, &'a Compound)>) -> Nbt {
    let list = items.filter_map(|(i, c)| {
        let mut v = item_nbt(data, c)?;
        v.push(("Slot".into(), Nbt::Byte(i as i8)));
        Some(Nbt::Compound(v))
    });
    Nbt::Compound(vec![("Items".into(), Nbt::List(list.collect()))])
}

fn campfire_nbt(data: &JavaData, be: Option<&Compound>) -> Nbt {
    items_nbt(data, (0..4).filter_map(|i| Some((i, be?.compound(&format!("Item{}", i + 1))?))))
}

fn shelf_nbt(data: &JavaData, be: Option<&Compound>) -> Nbt {
    let list: &[Value] = match be.and_then(|b| b.get("Items")) {
        Some(Value::List(_, l)) => l,
        _ => &[],
    };
    items_nbt(data, list.iter().take(3).enumerate().filter_map(|(i, v)| if let Value::Compound(c) = v { Some((i, c)) } else { None }))
}

/// 怪しげな砂・砂利: 中の物と、はいた面（6 = まだ）
fn brushable_nbt(data: &JavaData, be: Option<&Compound>) -> Nbt {
    let mut v = vec![];
    if let Some(i) = be.and_then(|b| b.compound("item")).and_then(|c| item_nbt(data, c)) {
        v.push(("item".to_string(), Nbt::Compound(i)));
    }
    if let Some(d) = be.and_then(|b| b.int("brush_direction")).filter(|d| (0..6).contains(d)) {
        v.push(("hit_direction".to_string(), Nbt::Int(d as i32)));
    }
    Nbt::Compound(v)
}

/// コンジット: 攻撃している相手（UUID。相手へ流れる粒の行き先）。目が開くかは、クライアントがまわりの枠の数で決める
fn conduit_nbt(be: &Compound) -> Nbt {
    let Some(t) = be.int("Target").filter(|&t| t > 0) else { return Nbt::Compound(vec![]) };
    let u = super::ents::uuid_of(t as u64);
    let ints = u.chunks(4).map(|c| Nbt::Int(i32::from_be_bytes([c[0], c[1], c[2], c[3]])));
    Nbt::Compound(vec![("Target".into(), Nbt::List(ints.collect()))])
}

/// トライアルスポナーの中で回るモブ
fn trial_nbt(be: Option<&Compound>) -> Nbt {
    let mob = be.and_then(|b| b.compound("spawn_data")).and_then(|d| d.str("TypeId")).filter(|m| !m.is_empty());
    let Some(mob) = mob else { return Nbt::Compound(vec![]) };
    let ent = Nbt::Compound(vec![("id".into(), Nbt::Str(super::blockent::java_mob(mob)))]);
    Nbt::Compound(vec![("spawn_data".into(), Nbt::Compound(vec![("entity".into(), ent)]))])
}

/// 保管庫の中に浮かぶ物（vault_show.rs）
fn vault_nbt(data: &JavaData, be: Option<&Compound>) -> Nbt {
    let Some(i) = be.and_then(|b| b.compound("display_item")).and_then(|c| item_nbt(data, c)) else { return Nbt::Compound(vec![("shared_data".into(), Nbt::Compound(vec![]))]) };
    Nbt::Compound(vec![("shared_data".into(), Nbt::Compound(vec![("display_item".into(), Nbt::Compound(i))]))])
}

/// Java の状態に要る BE（種類・NBT）。要らなければ None（B2）
pub(crate) fn java(data: &JavaData, st: u32, be: Option<&Compound>) -> Option<(i32, Nbt)> {
    let empty = || Nbt::Compound(vec![]);
    Some(match kind(data, st) {
        K::Chest => (1, empty()),
        K::Trapped => (2, empty()),
        K::Ender => (3, empty()),
        K::Skull | K::WallSkull => (16, empty()),
        K::Banner | K::WallBanner => (20, banner_nbt(be)),
        K::Shulker => (24, empty()),
        K::Bell => (30, empty()),
        K::Pot => (41, pot_nbt(be)),
        K::EnchantTable => (13, empty()),
        K::EndPortal => (14, empty()),
        // 光の柱と段は、クライアントが下と上のブロックを見て決める
        K::Beacon => (15, empty()),
        // 出来て 200 tick までは光の柱を出すので、古いことにする
        K::EndGateway => (22, Nbt::Compound(vec![("Age".into(), Nbt::Long(1000))])),
        // 殻が開くかは、クライアントがまわりのブロックを見て決める
        K::Conduit => (25, empty()),
        // 本があるかは状態（fix）
        K::Lectern => (29, empty()),
        K::Campfire => (32, campfire_nbt(data, be)),
        K::Shelf => (39, shelf_nbt(data, be)),
        K::Brushable => (40, brushable_nbt(data, be)),
        K::TrialSpawner => (43, trial_nbt(be)),
        K::Vault => (44, vault_nbt(data, be)),
        // 姿は状態（fix）
        K::Statue => (47, empty()),
        K::Sulfur => (48, empty()),
        // 中身のある看板は blockent.rs。ここは、実体の無い看板（地形や構造物の物・壊れたデータ）が透明にならないため
        K::Sign | K::HangingSign if be.is_some_and(|b| super::blockent::java(b).is_some()) => return None,
        K::Sign => (super::blockent::SIGN, empty()),
        K::HangingSign => (super::blockent::HANGING_SIGN, empty()),
        K::None | K::Bed | K::FlowerPot => return None,
    })
}

/// 統合版の BE（BlockActorData）が届いたときに送ってよい Java の BE（統合版の種類で決まるものだけ。チェストはブロックで種類が変わるので送らない）
pub(crate) fn from_update(data: &JavaData, be: &Compound) -> Option<(i32, Nbt)> {
    let b = Some(be);
    Some(match be.str("id")? {
        "Banner" => (20, banner_nbt(b)),
        "Campfire" => (32, campfire_nbt(data, b)),
        "Shelf" => (39, shelf_nbt(data, b)),
        "BrushableBlock" => (40, brushable_nbt(data, b)),
        "DecoratedPot" => (41, pot_nbt(b)),
        "Conduit" => (25, conduit_nbt(be)),
        "TrialSpawner" => (43, trial_nbt(b)),
        "Vault" => (44, vault_nbt(data, b)),
        _ => return None,
    })
}

/// チャンクの BE を Java の形に（看板などは blockent.rs、B2 の物はここ）。状態も B3 で直す
pub(crate) fn chunk(shared: &Shared, data: &JavaData, dim: i32, cx: i32, cz: i32, g: &mut super::chunk::Grid) -> Vec<(u8, i16, (i32, Nbt))> {
    let mut out = vec![];
    let mut by_pos: HashMap<[i32; 3], Compound> = HashMap::new();
    if let Some(src) = shared.world_in(dim) {
        for be in src.block_entities_in(cx, cz, &shared.blocks, shared.fallback_block) {
            let (Some(x), Some(y), Some(z)) = (be.int("x"), be.int("y"), be.int("z")) else { continue };
            let (x, y, z) = (x as i32, y as i32, z as i32);
            if x >> 4 != cx || z >> 4 != cz {
                continue;
            }
            by_pos.insert([x, y, z], be);
        }
    }
    let (min_y, height) = (g.min_y, g.height);
    let idx = |p: [i32; 3]| -> Option<usize> {
        let ry = p[1] - min_y;
        (ry >= 0 && ry < height).then(|| (ry as usize) << 8 | ((p[2] & 15) as usize) << 4 | (p[0] & 15) as usize)
    };
    for (p, be) in &by_pos {
        if let Some(i) = idx(*p) {
            let st = g.states[i];
            if wants(data, st) {
                g.states[i] = fix(data, shared, *p, st, Some(be));
            }
        }
        if let Some(j) = super::blockent::java(be) {
            out.push((((p[0] & 15) << 4 | (p[2] & 15)) as u8, p[1] as i16, j));
        }
    }
    for (i, &st) in g.states.iter().enumerate() {
        if !wants(data, st) {
            continue;
        }
        let (x, z, ry) = ((i & 15) as i32, ((i >> 4) & 15) as i32, (i >> 8) as i32);
        let y = ry + g.min_y;
        if let Some(j) = java(data, st, by_pos.get(&[cx * 16 + x, y, cz * 16 + z])) {
            out.push(((x << 4 | z) as u8, y as i16, j));
        }
    }
    out
}

/// 変わったブロックの Java の状態（B3 の直しを当てる）
pub(crate) fn state_at(shared: &Shared, data: &JavaData, w: &crate::world::source::KwfWorld, p: [i32; 3], st: u32) -> u32 {
    if !wants(data, st) {
        return st;
    }
    let be = w.block_entity(p, &shared.blocks, shared.fallback_block);
    fix(data, shared, p, st, be.as_ref())
}

/// BE が届いたあと（ベッド・旗の色・植木鉢）に、直した状態を送り直す。変わらなければ None（always なら、いつも送る）
pub(crate) fn block_packet(shared: &Shared, data: &JavaData, dim: i32, p: [i32; 3], always: bool) -> Option<super::codec::W> {
    let w = shared.world_in(dim)?;
    let b = w.layers_at(p, &shared.blocks, shared.air, shared.fallback_block)?;
    let st = data.state_of(b.0);
    let mut nst = state_at(shared, data, w, p, st);
    // 直しが無くても送る（植木鉢から取り出した・色の BE が消えた: クライアントは前の直しを持っている）
    if nst == st && !always && !wants(data, st) {
        return None;
    }
    if shared.blocks.by_hash(b.1).is_some_and(|x| x.name == "minecraft:water" || x.name == "minecraft:flowing_water") {
        nst = data.waterlogged[nst as usize];
    }
    let mut wr = super::codec::W::packet(data.pid("play", "clientbound", "CLIENTBOUND_BLOCK_UPDATE"));
    wr.position(p).varint(nst as i32);
    Some(wr)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 実体が無いと見えないブロックに、26.3 の番号の実体を付ける。書見台の本・像の姿は状態で見せる
    #[test]
    fn unseen_blocks_get_entities() {
        let _ = crate::data::vanilla();
        let sh = Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap());
        let d = JavaData::load(&sh.blocks);
        let st = |n: &str| d.blocks[tab(&d).by_name[n]].default;
        for (n, ty) in [
            ("enchanting_table", 13),
            ("end_portal", 14),
            ("beacon", 15),
            ("end_gateway", 22),
            ("conduit", 25),
            ("lectern", 29),
            ("soul_campfire", 32),
            ("oak_shelf", 39),
            ("suspicious_sand", 40),
            ("trial_spawner", 43),
            ("vault", 44),
            ("waxed_copper_golem_statue", 47),
            ("potent_sulfur", 48),
            ("oak_wall_sign", 7),
            ("oak_wall_hanging_sign", 8),
        ] {
            assert_eq!(java(&d, st(n), None).map(|x| x.0), Some(ty), "{n}");
        }
        assert!(java(&d, st("chiseled_bookshelf"), None).is_none());

        // 書見台の既定は 北・本なし・信号なし
        let (l, mut be) = (st("lectern"), Compound::new());
        be.insert("hasBook", Value::Byte(1));
        assert_eq!(fix(&d, &sh, [0; 3], l, Some(&be)), l - 2);
        be.insert("hasBook", Value::Byte(0));
        assert_eq!(fix(&d, &sh, [0; 3], l - 2, Some(&be)), l);
        let g = st("copper_golem_statue");
        be.insert("Pose", Value::Int(3));
        assert_eq!(fix(&d, &sh, [0; 3], g, Some(&be)), g + 24);
    }

    /// 中身のある看板は blockent.rs だけが出す（二重に入れない）・コンジットの相手・薬の色
    #[test]
    fn signs_conduit_and_potions() {
        let _ = crate::data::vanilla();
        let sh = Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap());
        let d = JavaData::load(&sh.blocks);
        let sign = d.blocks[tab(&d).by_name["oak_sign"]].default;
        let mut be = Compound::new();
        be.insert("id", Value::String("Sign".into()));
        assert!(super::super::blockent::java(&be).is_some() && java(&d, sign, Some(&be)).is_none());
        assert_eq!(java(&d, sign, None).map(|x| x.0), Some(7));

        let mut c = Compound::new();
        c.insert("Target", Value::Long(-1));
        assert!(matches!(conduit_nbt(&c), Nbt::Compound(v) if v.is_empty()));
        c.insert("Target", Value::Long(7));
        assert!(matches!(conduit_nbt(&c), Nbt::Compound(v) if matches!(&v[0].1, Nbt::List(l) if l.len() == 4)));

        let name = |item: &str, meta: i16| {
            let mut c = Compound::new();
            c.insert("Name", Value::String(item.into()));
            c.insert("Count", Value::Byte(1));
            c.insert("Damage", Value::Short(meta));
            let mut raw = vec![];
            Nbt::Compound(item_nbt(&d, &c).unwrap()).write(&mut raw);
            String::from_utf8_lossy(&raw).into_owned()
        };
        // 統合版の 21 は治癒・25 は毒。効能付きの矢は 1 つずれる
        assert!(name("minecraft:potion", 21).contains("minecraft:healing"));
        assert!(name("minecraft:splash_potion", 25).contains("minecraft:poison"));
        let a = name("minecraft:arrow", 26);
        assert!(a.contains("minecraft:tipped_arrow") && a.contains("minecraft:poison"));
        assert!(!name("minecraft:arrow", 0).contains("potion_contents"));
    }

    /// 棚の物: 空の枠は飛ばし、エンチャントした物は光らせる
    #[test]
    fn shelf_items() {
        let _ = crate::data::vanilla();
        let sh = Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap());
        let d = JavaData::load(&sh.blocks);
        let item = |name: &str, n: i8| {
            let mut c = Compound::new();
            c.insert("Name", Value::String(name.into()));
            c.insert("Count", Value::Byte(n));
            c
        };
        let mut sword = item("minecraft:iron_sword", 1);
        let mut tag = Compound::new();
        tag.insert("ench", Value::List(10, vec![]));
        sword.insert("tag", Value::Compound(tag));
        let mut be = Compound::new();
        be.insert("Items", Value::List(10, vec![Value::Compound(item("", 0)), Value::Compound(sword), Value::Compound(item("minecraft:apple", 64))]));
        let Nbt::Compound(root) = shelf_nbt(&d, Some(&be)) else { panic!() };
        let Nbt::List(items) = &root[0].1 else { panic!() };
        assert_eq!(items.len(), 2);
        let mut raw = vec![];
        items[0].write(&mut raw);
        let has = |w: &str| raw.windows(w.len()).any(|x| x == w.as_bytes());
        assert!(has("minecraft:iron_sword") && has("minecraft:enchantment_glint_override"));
    }
}
