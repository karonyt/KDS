//! Java の人の作業ブロックの窓（金床・砥石・エンチャントテーブル・鍛冶台・石切台・地図製作台・機織り機・ビーコン）。
//!
//! 統合版と同じ処理を通す: 入れた物は統合版と同じ UI の場所（inventory::ui_slot）に置き、出来上がりを取ったときは
//! 統合版の ItemStackRequest（金床なら CraftOptional・砥石なら CraftGrindstone…）を作って Session::run_requests に渡す。
//! レベル・ラピス・経験値・金床の傷み・材料の減り方は統合版の処理のまま。
//! 出来上がりの見本は、同じ要求を「試しに」通して（クリエイティブ扱い）結果を読み、入れ物を元に戻して作る。
//!
//! 窓の形（26.3 の jar の MenuType と各 Menu の場所の並び）:
//! - 金床 anvil(8): 0 入力・1 材料・2 結果。property 0 = レベル
//! - 砥石 grindstone(15): 0・1 入力・2 結果
//! - エンチャントテーブル enchantment(13): 0 物・1 ラピス。property 0〜2 レベル・3 種・4〜6 エンチャント・7〜9 その強さ。ボタン 0〜2
//! - 鍛冶台 smithing(21): 0 型・1 元・2 材料・3 結果
//! - 石切台 stonecutter(24): 0 入力・1 結果。ボタン = 入力に合うレシピの何番目か（UPDATE_RECIPES で送った並び）
//! - 地図製作台 cartography_table(23): 0 地図・1 材料・2 結果
//! - 機織り機 loom(18): 0 旗・1 染料・2 模様・3 結果。ボタン = 選べる模様の何番目か
//! - ビーコン beacon(9): 0 支払い。SET_BEACON（主・副の効果）
use super::codec::W;
use super::data::JavaData;
use crate::game::inventory::{Action, Inv, Request, Slot, StationCtx, cid, station, ui_slot};
use crate::game::items::{Descriptor, Stack};
use crate::game::session::{Session, Shared};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicI32, Ordering};

pub(crate) struct Spec {
    pub menu: i32,
    pub title: &'static str,
    /// Java の窓の 0 番から: 入れる場所（統合版の UI の場所）
    pub inputs: &'static [usize],
    /// 出来上がりの場所があるか（あれば inputs の次の番号）
    pub result: bool,
}

impl Spec {
    pub fn size(&self) -> usize {
        self.inputs.len() + self.result as usize
    }
}

/// 村人との取引（統合版の入れ物の種類 15。Session.trading）
pub(crate) const TRADE: u8 = 15;
/// 取引の材料の場所（統合版の UI の 4・5。入れ物 47・48）
const TRADE_A: usize = 4;
const TRADE_B: usize = 5;

pub(crate) fn spec(kind: u8) -> Option<Spec> {
    use station::*;
    Some(match kind {
        TRADE => Spec { menu: 19, title: "entity.minecraft.villager", inputs: &[TRADE_A, TRADE_B], result: true },
        ANVIL => Spec { menu: 8, title: "container.repair", inputs: &[ui_slot::ANVIL_INPUT, ui_slot::ANVIL_MATERIAL], result: true },
        GRINDSTONE => Spec { menu: 15, title: "container.grindstone_title", inputs: &[ui_slot::GRINDSTONE_INPUT, ui_slot::GRINDSTONE_ADDITIONAL], result: true },
        ENCHANTMENT => Spec { menu: 13, title: "container.enchant", inputs: &[ui_slot::ENCHANTING_INPUT, ui_slot::ENCHANTING_LAPIS], result: false },
        SMITHING_TABLE => Spec { menu: 21, title: "container.upgrade", inputs: &[ui_slot::SMITHING_TEMPLATE, ui_slot::SMITHING_INPUT, ui_slot::SMITHING_MATERIAL], result: true },
        STONECUTTER => Spec { menu: 24, title: "container.stonecutter", inputs: &[ui_slot::STONECUTTER_INPUT], result: true },
        CARTOGRAPHY => Spec { menu: 23, title: "container.cartography_table", inputs: &[ui_slot::CARTOGRAPHY_INPUT, ui_slot::CARTOGRAPHY_ADDITIONAL], result: true },
        LOOM => Spec { menu: 18, title: "container.loom", inputs: &[ui_slot::LOOM_INPUT, ui_slot::LOOM_DYE, ui_slot::LOOM_MATERIAL], result: true },
        BEACON => Spec { menu: 9, title: "container.beacon", inputs: &[ui_slot::BEACON_PAYMENT], result: false },
        _ => return None,
    })
}

/// 作業ブロックの UI の場所（閉じた・抜けたときに持ち物へ戻す）
pub(crate) const UI_SLOTS: [usize; 18] = [
    TRADE_A,
    TRADE_B,
    ui_slot::ANVIL_INPUT,
    ui_slot::ANVIL_MATERIAL,
    ui_slot::STONECUTTER_INPUT,
    ui_slot::LOOM_INPUT,
    ui_slot::LOOM_DYE,
    ui_slot::LOOM_MATERIAL,
    ui_slot::CARTOGRAPHY_INPUT,
    ui_slot::CARTOGRAPHY_ADDITIONAL,
    ui_slot::ENCHANTING_INPUT,
    ui_slot::ENCHANTING_LAPIS,
    ui_slot::GRINDSTONE_INPUT,
    ui_slot::GRINDSTONE_ADDITIONAL,
    ui_slot::BEACON_PAYMENT,
    ui_slot::SMITHING_INPUT,
    ui_slot::SMITHING_MATERIAL,
    ui_slot::SMITHING_TEMPLATE,
];

/// 窓の j 番 → Some(Some(UI の場所)) 入れる場所・Some(None) 出来上がり・None 作業ブロックの場所ではない
pub(crate) fn ui_of(kind: u8, j: usize) -> Option<Option<usize>> {
    let sp = spec(kind)?;
    if j < sp.inputs.len() {
        Some(Some(sp.inputs[j]))
    } else if sp.result && j == sp.inputs.len() {
        Some(None)
    } else {
        None
    }
}

/// 作業ブロックのその場所（統合版の UI の場所）に置ける物か（Java の各 Menu の Slot.mayPlace）。
/// 前は何でも置けたので、染料を先にシフトクリックすると旗の場所へ入っていた（12/24）
pub(crate) fn fits(ui: usize, name: &str) -> bool {
    let n = name.trim_start_matches("minecraft:");
    let template = n.ends_with("_smithing_template");
    // 強化のネザライトと、装飾の材料（data/minecraft/tags/item/trim_materials.json）
    let material =
        matches!(n, "netherite_ingot" | "iron_ingot" | "copper_ingot" | "gold_ingot" | "lapis_lazuli" | "emerald" | "diamond" | "redstone" | "amethyst_shard" | "quartz" | "resin_brick");
    match ui {
        ui_slot::LOOM_INPUT => n == "banner",
        ui_slot::LOOM_DYE => n.ends_with("_dye"),
        ui_slot::LOOM_MATERIAL => n.ends_with("_banner_pattern"),
        ui_slot::CARTOGRAPHY_INPUT => matches!(n, "filled_map" | "empty_map"),
        ui_slot::CARTOGRAPHY_ADDITIONAL => matches!(n, "paper" | "empty_map" | "glass_pane" | "compass"),
        ui_slot::ENCHANTING_INPUT => n != "lapis_lazuli",
        ui_slot::ENCHANTING_LAPIS => n == "lapis_lazuli",
        ui_slot::BEACON_PAYMENT => crate::game::beacon::is_payment(name),
        ui_slot::SMITHING_TEMPLATE => template,
        ui_slot::SMITHING_MATERIAL => material,
        ui_slot::SMITHING_INPUT => !template && !material,
        _ => true,
    }
}

/// 砥石に置ける物: 傷む物か、エンチャントのある物（GrindstoneMenu の 0・1 の mayPlace）
pub(crate) fn grinds(shared: &Shared, st: &Stack) -> bool {
    shared.tables.info(st.id).is_some_and(|i| i.durability > 0)
        || shared.tables.name(st.id) == "minecraft:enchanted_book"
        || st.nbt.as_ref().is_some_and(|n| matches!(n.get("ench"), Some(crate::proto::nbt::Value::List(_, l)) if !l.is_empty()))
}

/// シフトクリックで、その入れる場所へ送る物か（quickMoveStack）。手で置く時より狭い: 石切台は切れる物だけ、
/// 砥石は空いた場所だけ（両方埋まっていれば、持ち物とホットバーの間で動く）
pub(crate) fn shift_into(data: &JavaData, shared: &Shared, ui: usize, st: &Stack, empty: bool) -> bool {
    match ui {
        ui_slot::STONECUTTER_INPUT => data.item_of(shared.tables.name(st.id), st.meta).is_some_and(|i| cuts(data, shared).iter().any(|c| c.input == i)),
        ui_slot::GRINDSTONE_INPUT | ui_slot::GRINDSTONE_ADDITIONAL => empty,
        _ => true,
    }
}

#[derive(Default)]
pub(crate) struct State {
    /// 出来上がりの見本（統合版の物）
    pub out: Option<Stack>,
    /// 金床の名前（RENAME_ITEM）
    pub rename: Option<String>,
    /// 石切台・機織り機で選んだもの
    pub pick: Option<usize>,
    /// 石切台に入っている物（種類が変わったら、選んだものを忘れる）
    cut_in: Option<(i16, u32)>,
    /// 見本を作ったときの入れ物（変わったら作り直す）
    key: u64,
    /// 金床のレベル（property 0）
    pub cost: i32,
    /// 送った取引の一覧の指紋
    pub offers_key: u64,
    /// 書見台の送ったページ（lectern.rs）
    pub page: Option<i32>,
    /// クラフターの送った止めた場所（play.rs）
    pub crafter_off: Option<u16>,
    /// クラフターの送った信号の有無（play.rs）
    pub crafter_on: Option<bool>,
    /// クラフターの結果の見本（並びの指紋・作れる物。play.rs）
    pub crafter_res: Option<(u64, Option<Stack>)>,
}

impl State {
    pub fn reset(&mut self) {
        *self = State::default();
        self.key = u64::MAX;
    }
}

static RID: AtomicI32 = AtomicI32::new(-1_000_000);

fn next_rid() -> i32 {
    let v = RID.fetch_sub(1, Ordering::Relaxed);
    if v < -2_000_000_000 {
        RID.store(-1_000_000, Ordering::Relaxed);
    }
    v
}

fn stack_id(s: &Session, ui: usize) -> i32 {
    s.inv.get(Inv::Ui, ui).map(|x| x.stack_id).unwrap_or(0)
}

/// 石切台のレシピ（Java に送る並び）: (Java の入力の番号・統合版のレシピの番号・Java の出来上がり (番号, 数))
pub(crate) struct Cut {
    pub input: u32,
    pub recipe: u32,
    pub out: (i32, u8),
}

pub(crate) fn cuts(data: &JavaData, shared: &Shared) -> &'static [Cut] {
    static C: OnceLock<Vec<Cut>> = OnceLock::new();
    C.get_or_init(|| {
        let t = &shared.tables;
        let mut ids: Vec<&u32> = t.recipes.iter().filter(|(_, r)| r.block == "stonecutter").map(|(k, _)| k).collect();
        ids.sort();
        let mut v = vec![];
        for k in ids {
            let r = &t.recipes[k];
            let Some((Descriptor::Item { name, meta }, _)) = r.inputs.first() else { continue };
            // 名前に値が付いているもの（minecraft:stone:0）は外す
            let name = match name.rsplit_once(':') {
                Some((n, m)) if n.contains(':') && m.parse::<u32>().is_ok() => n,
                _ => name.as_str(),
            };
            let Some(input) = data.item_of(name, meta.unwrap_or(0)) else { continue };
            if std::env::var_os("KARO_JAVA_DEBUG").is_some() && v.len() < 8 {
                eprintln!("java-debug: 石切台のレシピ {k} {name}:{meta:?} → Java {input}");
            }
            let Some(o) = r.outputs.first() else { continue };
            let Some(out) = data.item_of(t.name(o.id), o.meta) else { continue };
            v.push(Cut { input, recipe: *k, out: (out as i32, o.count) });
        }
        eprintln!("java: 石切台のレシピ {} 件", v.len());
        v
    })
}

/// UPDATE_RECIPES（26.3: 物の組の表（送らない）・石切台のレシピの並び（材料の HolderSet・出来上がりの SlotDisplay item_stack））
pub(crate) fn recipes_packet(data: &JavaData, shared: &Shared) -> W {
    let mut w = W::packet(data.pid("play", "clientbound", "CLIENTBOUND_UPDATE_RECIPES"));
    w.varint(0);
    let c = cuts(data, shared);
    w.varint(c.len() as i32);
    for x in c {
        // HolderSet: 数 + 1 のあとに物の番号（0 ならタグ）
        w.varint(2).varint(x.input as i32);
        // SlotDisplay: item_stack（5）= ItemStack（数・番号・足す部品 0・消す部品 0）
        w.varint(5).varint(x.out.0).varint(x.out.1 as i32).varint(0).varint(0);
    }
    w
}

/// 入れ物の値の指紋（変わったら見本を作り直す）
fn key_of(s: &Session, kind: u8, st: &State) -> u64 {
    let mut h: u64 = 1469598103934665603 ^ kind as u64;
    let mut mix = |v: u64| h = (h ^ v).wrapping_mul(1099511628211);
    if let Some(sp) = spec(kind) {
        for &u in sp.inputs {
            match s.inv.get(Inv::Ui, u) {
                Some(x) => {
                    mix(x.id as u64);
                    mix(x.meta as u64);
                    mix(x.count as u64);
                    mix(x.nbt.as_ref().map(|n| format!("{n:?}").len() as u64).unwrap_or(0));
                }
                None => mix(0xffff),
            }
        }
    }
    mix(st.pick.map(|p| p as u64 + 1).unwrap_or(0));
    for b in st.rename.as_deref().unwrap_or("").bytes() {
        mix(b as u64);
    }
    h
}

/// 出来上がりを作る統合版の動き（と金床の名前）。作れないなら None
fn action(kind: u8, s: &Session, shared: &Shared, data: &JavaData, st: &State) -> Option<(Vec<Action>, Vec<String>)> {
    let t = &shared.tables;
    let get = |u: usize| s.inv.get(Inv::Ui, u).cloned();
    match kind {
        station::ANVIL => {
            get(ui_slot::ANVIL_INPUT)?;
            let filters: Vec<String> = st.rename.clone().into_iter().collect();
            Some((vec![Action::CraftOptional { recipe: 0, filter: if filters.is_empty() { -1 } else { 0 } }], filters))
        }
        station::GRINDSTONE => {
            if get(ui_slot::GRINDSTONE_INPUT).is_none() && get(ui_slot::GRINDSTONE_ADDITIONAL).is_none() {
                return None;
            }
            Some((vec![Action::CraftGrindstone], vec![]))
        }
        station::SMITHING_TABLE => {
            let (tm, b, a) = (get(ui_slot::SMITHING_TEMPLATE)?, get(ui_slot::SMITHING_INPUT)?, get(ui_slot::SMITHING_MATERIAL)?);
            let ok = |d: &Descriptor, x: &Stack| match d {
                Descriptor::Item { name, meta } => t.name(x.id) == name && meta.is_none_or(|m| m == x.meta),
                Descriptor::Tag(_) | Descriptor::Any | Descriptor::Other => true,
            };
            let mut ids: Vec<(&u32, &crate::game::items::Recipe)> = t.recipes.iter().filter(|(_, r)| r.block == "smithing_table" && r.inputs.len() >= 3).collect();
            ids.sort_by_key(|x| *x.0);
            // 名前で合うもの（強化）を先に、タグ（装飾）を後に
            let exact = ids.iter().find(|(_, r)| matches!(r.inputs[0].0, Descriptor::Item { .. }) && matches!(r.inputs[1].0, Descriptor::Item { .. }) && ok(&r.inputs[0].0, &tm) && ok(&r.inputs[1].0, &b) && ok(&r.inputs[2].0, &a));
            let any = || ids.iter().find(|(_, r)| r.outputs.is_empty() && ok(&r.inputs[0].0, &tm) && ok(&r.inputs[1].0, &b) && ok(&r.inputs[2].0, &a) && t.name(tm.id).ends_with("_armor_trim_smithing_template"));
            let (id, _) = exact.or_else(any)?;
            Some((vec![Action::CraftRecipe { recipe: **id, times: 1 }], vec![]))
        }
        station::STONECUTTER => {
            let input = get(ui_slot::STONECUTTER_INPUT)?;
            let jin = data.item_of(t.name(input.id), input.meta)?;
            let pick = st.pick?;
            let c = cuts(data, shared).iter().filter(|c| c.input == jin).nth(pick);
            if std::env::var_os("KARO_JAVA_DEBUG").is_some() {
                eprintln!("java-debug: 石切台 入力 {} → Java {jin}・選んだ {pick}・合う {}", t.name(input.id), cuts(data, shared).iter().filter(|c| c.input == jin).count());
            }
            let c = c?;
            Some((
                vec![
                    Action::CraftRecipe { recipe: c.recipe, times: 1 },
                    Action::Consume { count: 1, src: Slot { container: cid::STONECUTTER_INPUT, dyn_id: None, slot: ui_slot::STONECUTTER_INPUT as u8, stack_id: stack_id(s, ui_slot::STONECUTTER_INPUT) } },
                ],
                vec![],
            ))
        }
        station::CARTOGRAPHY => {
            get(ui_slot::CARTOGRAPHY_INPUT)?;
            let add = get(ui_slot::CARTOGRAPHY_ADDITIONAL)?;
            let want = match t.name(add.id) {
                "minecraft:empty_map" => "cartography_clone",
                "minecraft:paper" => "cartography_extend",
                "minecraft:glass_pane" => "cartography_lock",
                "minecraft:compass" => "cartography_upgrade",
                _ => return None,
            };
            let id = t.recipes.iter().find(|(_, r)| r.id == want).map(|(k, _)| *k)?;
            Some((vec![Action::CraftRecipe { recipe: id, times: 1 }], vec![]))
        }
        TRADE => {
            let tr = s.trading.as_ref()?;
            let (a, b) = (get(TRADE_A), get(TRADE_B));
            let fits = |want: &Stack, have: &Option<Stack>| have.as_ref().is_some_and(|h| h.id == want.id && (h.meta == want.meta || want.meta == 0) && h.count >= want.count);
            let ok = |o: &crate::game::mobs::trade::Offer| o.uses < o.max_uses && fits(&o.a, &a) && o.b.as_ref().is_none_or(|ob| fits(ob, &b));
            // 選んだ取引（SELECT_TRADE）か、入れた物に合う最初の取引（Java と同じ）
            let (k, o) = match st.pick {
                Some(p) => tr.offers.get(p).filter(|(_, o)| ok(o))?,
                None => tr.offers.iter().find(|(_, o)| ok(o))?,
            };
            let mut acts = vec![
                Action::CraftRecipe { recipe: crate::game::mobs::trade::NET_ID_BASE + *k as u32, times: 1 },
                Action::Consume { count: o.a.count, src: Slot { container: 47, dyn_id: None, slot: TRADE_A as u8, stack_id: stack_id(s, TRADE_A) } },
            ];
            if let Some(ob) = &o.b {
                acts.push(Action::Consume { count: ob.count, src: Slot { container: 48, dyn_id: None, slot: TRADE_B as u8, stack_id: stack_id(s, TRADE_B) } });
            }
            Some((acts, vec![]))
        }
        station::LOOM => {
            get(ui_slot::LOOM_INPUT)?;
            get(ui_slot::LOOM_DYE)?;
            let have = get(ui_slot::LOOM_MATERIAL).map(|m| t.name(m.id).trim_start_matches("minecraft:").to_string());
            let list = loom_patterns(have.as_deref());
            // 模様の物を入れたときは選べる模様が 1 つだけで、押さなくても選ばれる（LoomMenu.slotsChanged）
            let i = if list.len() == 1 { 0 } else { st.pick? };
            Some((vec![Action::CraftLoom { pattern: list.get(i)?.1.to_string(), times: 1 }], vec![]))
        }
        _ => None,
    }
}

/// 機織り機で選べる模様（Java の並び: 模様の物が無ければ #no_item_required、あればその物の模様）。(Java の名前, 統合版の略号)
pub(crate) fn loom_patterns(item: Option<&str>) -> Vec<(&'static str, &'static str)> {
    // 26.3 の jar の data/minecraft/tags/banner_pattern/no_item_required.json の順
    const FREE: [(&str, &str); 32] = [
        ("square_bottom_left", "bl"),
        ("square_bottom_right", "br"),
        ("square_top_left", "tl"),
        ("square_top_right", "tr"),
        ("stripe_bottom", "bs"),
        ("stripe_top", "ts"),
        ("stripe_left", "ls"),
        ("stripe_right", "rs"),
        ("stripe_center", "cs"),
        ("stripe_middle", "ms"),
        ("stripe_downright", "drs"),
        ("stripe_downleft", "dls"),
        ("small_stripes", "ss"),
        ("cross", "cr"),
        ("straight_cross", "sc"),
        ("triangle_bottom", "bt"),
        ("triangle_top", "tt"),
        ("triangles_bottom", "bts"),
        ("triangles_top", "tts"),
        ("diagonal_left", "ld"),
        ("diagonal_up_right", "rd"),
        ("diagonal_up_left", "lud"),
        ("diagonal_right", "rud"),
        ("circle", "mc"),
        ("rhombus", "mr"),
        ("half_vertical", "vh"),
        ("half_horizontal", "hh"),
        ("half_vertical_right", "vhr"),
        ("half_horizontal_bottom", "hhb"),
        ("border", "bo"),
        ("gradient", "gra"),
        ("gradient_up", "gru"),
    ];
    let special: Option<(&'static str, &'static str)> = match item {
        Some("creeper_banner_pattern") => Some(("creeper", "cre")),
        Some("skull_banner_pattern") => Some(("skull", "sku")),
        Some("flower_banner_pattern") => Some(("flower", "flo")),
        Some("mojang_banner_pattern") => Some(("mojang", "moj")),
        Some("field_masoned_banner_pattern") => Some(("bricks", "bri")),
        Some("bordure_indented_banner_pattern") => Some(("curly_border", "cbo")),
        Some("globe_banner_pattern") => Some(("globe", "glb")),
        Some("piglin_banner_pattern") => Some(("piglin", "pig")),
        Some("flow_banner_pattern") => Some(("flow", "flw")),
        Some("guster_banner_pattern") => Some(("guster", "gus")),
        _ => None,
    };
    match special {
        Some(p) => vec![p],
        None => FREE.to_vec(),
    }
}

/// 統合版の要求を 1 つ作る
fn request(actions: Vec<Action>, filters: Vec<String>, rid: i32) -> Request {
    Request { id: rid, actions, filters }
}

/// 選んだ番号を忘れる所（Java のクライアントも同じ所で忘れる。残すと、押していない物の見本が出る）
/// - 機織り機: 旗か染料が無くなった・模様の物を入れた（LoomMenu.slotsChanged）
/// - 石切台: 入れた物の種類が変わった（StonecutterMenu.slotsChanged）
fn forget_pick(st: &mut State, s: &Session, kind: u8) {
    let at = |u: usize| s.inv.get(Inv::Ui, u);
    if kind == station::LOOM && (at(ui_slot::LOOM_INPUT).is_none() || at(ui_slot::LOOM_DYE).is_none() || at(ui_slot::LOOM_MATERIAL).is_some()) {
        st.pick = None;
    }
    if kind == station::STONECUTTER {
        let now = at(ui_slot::STONECUTTER_INPUT).map(|x| (x.id, x.meta));
        if now != st.cut_in {
            st.cut_in = now;
            st.pick = None;
        }
    }
}

/// 見本を作り直す（入れ物が変わったときだけ）。作り直したら true
pub(crate) fn refresh(st: &mut State, s: &mut Session, shared: &Shared, data: &JavaData, kind: u8) -> bool {
    forget_pick(st, s, kind);
    let k = key_of(s, kind, st);
    if k == st.key {
        return false;
    }
    st.key = k;
    st.out = None;
    st.cost = 0;
    if kind == station::ANVIL {
        if let Some(input) = s.inv.get(Inv::Ui, ui_slot::ANVIL_INPUT).cloned() {
            let m = s.inv.get(Inv::Ui, ui_slot::ANVIL_MATERIAL).cloned();
            if let Ok((_, cost, _)) = crate::game::enchant::anvil(&shared.tables, &input, m.as_ref(), st.rename.as_deref(), false) {
                st.cost = cost;
            }
        }
    }
    if let Some((acts, filters)) = action(kind, s, shared, data, st) {
        // 試しに通す（クリエイティブ扱い・レベルは足りることに）→ 出来上がりを読んで元に戻す
        let sp = spec(kind);
        let keep: Vec<(usize, Option<Stack>)> = sp.iter().flat_map(|sp| sp.inputs.iter().copied()).chain([0, crate::game::inventory::CRAFT_RESULT]).map(|u| (u, s.inv.get(Inv::Ui, u).cloned())).collect();
        let rejected = s.inv.rejected;
        s.inv.set(Inv::Ui, crate::game::inventory::CRAFT_RESULT, None);
        let mut ctx = StationCtx { kind, level: 10000, enchant: s.enchant_offer.clone(), ..Default::default() };
        // ==== F: 地図（jfx） ここから ====
        // 写せない地図は見本も出さない（イベントは出さない）
        ctx.map_who = crate::script::kevents_maps::Who { preview: true, ..crate::script::kevents_maps::who(s, shared) };
        // ==== F ここまで ====
        let rid = next_rid();
        let _ = s.inv.handle_at(&[request(acts, filters, rid)], &shared.tables, true, &mut ctx, s.trading.as_ref());
        st.out = s.inv.last_created.take().filter(|x| x.count > 0);
        for (u, v) in keep {
            s.inv.set(Inv::Ui, u, v);
        }
        s.inv.rejected = rejected;
    }
    if kind == station::ENCHANTMENT {
        // 候補を作り直す（統合版と同じ。s.enchant_offer）
        s.send_enchant_options(shared);
    }
    true
}

/// 出来上がりを押した（mode 0: 手に 1 回分・1: シフトクリック）。
/// シフトクリックは、同じ物が出来るあいだ続けて持ち物へ取る（26.3 の AbstractContainerMenu.doClick の QUICK_MOVE が、出来上がりの種類が
/// 同じあいだ quickMoveStack をくり返す）。機織り機・石切台・製図台・取引で、材料の分だけまとめて作れる。
/// 1 回分が持ち物に入り切らなければ取らない（足もとへ落とさない）
pub(crate) fn take(st: &mut State, s: &mut Session, shared: &Shared, data: &JavaData, kind: u8, cursor: &mut Option<Stack>, mode: i32) {
    if mode != 1 {
        take_one(st, s, shared, data, kind, cursor, mode);
        return;
    }
    let Some(first) = st.out.as_ref().map(|o| o.id) else { return };
    for _ in 0..64 {
        let fits = st.out.as_ref().is_some_and(|o| o.id == first && s.inv.room(o, &shared.tables) >= o.count as u32);
        if !fits || !take_one(st, s, shared, data, kind, cursor, 1) {
            break;
        }
        refresh(st, s, shared, data, kind);
    }
    st.key = u64::MAX;
}

/// 出来上がりを 1 回分取る（統合版の要求を本当に通す）。取れたら true
fn take_one(st: &mut State, s: &mut Session, shared: &Shared, data: &JavaData, kind: u8, cursor: &mut Option<Stack>, mode: i32) -> bool {
    let Some(out) = st.out.clone() else { return false };
    if mode == 0 && cursor.as_ref().is_some_and(|c| !c.same_kind(&out) || c.count as u16 + out.count as u16 > shared.tables.max_count(c.id) as u16) {
        return false;
    }
    if mode != 0 && mode != 1 {
        return false;
    }
    let Some((mut acts, filters)) = action(kind, s, shared, data, st) else { return false };
    // 統合版の手（UI の 0）は使っていないはず。残っていたら持ち物へ
    if let Some(x) = s.inv.get(Inv::Ui, 0).cloned() {
        s.inv.set(Inv::Ui, 0, None);
        let (rest, _) = s.inv.add(x, &shared.tables);
        if let Some(r) = rest {
            s.events.push(crate::game::session::Event::Drop(vec![r]));
        }
    }
    let rid = next_rid();
    acts.push(Action::Place {
        count: out.count,
        src: Slot { container: cid::CREATED_OUTPUT, dyn_id: None, slot: crate::game::inventory::CRAFT_RESULT as u8, stack_id: rid },
        dst: Slot { container: cid::CURSOR, dyn_id: None, slot: 0, stack_id: 0 },
    });
    s.run_requests(&[request(acts, filters, rid)], shared);
    let Some(got) = s.inv.get(Inv::Ui, 0).cloned() else {
        // 通らなかった（レベル・材料が足りない）
        st.key = u64::MAX;
        return false;
    };
    s.inv.set(Inv::Ui, 0, None);
    if mode == 0 {
        match cursor {
            Some(c) => c.count += got.count,
            None => *cursor = Some(got),
        }
    } else {
        let (rest, _) = s.inv.add(got, &shared.tables);
        if let Some(r) = rest {
            s.events.push(crate::game::session::Event::Drop(vec![r]));
        }
    }
    if kind == station::ANVIL {
        st.rename = None;
    }
    st.key = u64::MAX;
    true
}

/// エンチャントテーブルのボタン（0〜2）: 見せた候補を統合版の要求で付ける
pub(crate) fn enchant(s: &mut Session, shared: &Shared, button: i32) {
    let Some(o) = s.enchant_offer.get(button.max(0) as usize).cloned() else { return };
    let rid = next_rid();
    let acts = vec![
        Action::CraftRecipe { recipe: o.0, times: 1 },
        Action::Place {
            count: 1,
            src: Slot { container: cid::CREATED_OUTPUT, dyn_id: None, slot: crate::game::inventory::CRAFT_RESULT as u8, stack_id: rid },
            dst: Slot { container: cid::ENCHANTING_INPUT, dyn_id: None, slot: ui_slot::ENCHANTING_INPUT as u8, stack_id: 0 },
        },
    ];
    s.run_requests(&[request(acts, vec![], rid)], shared);
}

/// ビーコンの支払い（SET_BEACON: 主・副の効果。Java の mob_effect の番号 → 統合版の効果の番号）
pub(crate) fn beacon(s: &mut Session, shared: &Shared, primary: Option<i32>, secondary: Option<i32>) {
    // Java の番号（0 speed・2 haste・4 strength・7 jump_boost・9 regeneration・10 resistance）→ 統合版（1・3・5・8・10・11）
    let bed = |j: Option<i32>| j.map(|x| x + 1).unwrap_or(0);
    let pay = stack_id(s, ui_slot::BEACON_PAYMENT);
    if pay == 0 {
        return;
    }
    let rid = next_rid();
    let acts = vec![
        Action::BeaconPayment { primary: bed(primary), secondary: bed(secondary) },
        Action::Consume { count: 1, src: Slot { container: cid::BEACON_PAYMENT, dyn_id: None, slot: ui_slot::BEACON_PAYMENT as u8, stack_id: pay } },
    ];
    s.run_requests(&[request(acts, vec![], rid)], shared);
}

/// 窓の値（property）: 金床のレベル・エンチャントテーブルの候補
pub(crate) fn props(kind: u8, st: &State, s: &Session, data: &JavaData) -> Vec<(i32, i32)> {
    match kind {
        station::ANVIL => vec![(0, st.cost)],
        station::ENCHANTMENT => {
            let mut v = vec![];
            for i in 0..3usize {
                let o = s.enchant_offer.get(i);
                v.push((i as i32, o.map(|o| o.1).unwrap_or(0)));
                let first = o.and_then(|o| o.2.first());
                let jid = first.and_then(|(id, _)| crate::game::enchant::def(*id)).and_then(|d| data.registry_index("minecraft:enchantment", &format!("minecraft:{}", d.name)));
                v.push((4 + i as i32, jid.map(|x| x as i32).unwrap_or(-1)));
                v.push((7 + i as i32, first.map(|f| f.1).unwrap_or(-1)));
            }
            v.push((3, (s.body.enchant_seed & 0x7fff_fff0) as i32));
            v
        }
        _ => vec![],
    }
}

/// 取引を選んだ（SELECT_TRADE）: 材料の場所を持ち物へ戻し、持ち物から要る物を入れる（Java の MerchantMenu と同じ）
pub(crate) fn select_trade(st: &mut State, s: &mut Session, shared: &Shared, idx: i32) {
    st.pick = Some(idx.max(0) as usize);
    let Some((_, o)) = s.trading.as_ref().and_then(|t| t.offers.get(idx.max(0) as usize)).cloned() else { return };
    for (slot, want) in [(TRADE_A, Some(o.a.clone())), (TRADE_B, o.b.clone())] {
        if let Some(x) = s.inv.get(Inv::Ui, slot).cloned() {
            s.inv.set(Inv::Ui, slot, None);
            let (rest, _) = s.inv.add(x, &shared.tables);
            if let Some(r) = rest {
                s.events.push(crate::game::session::Event::Drop(vec![r]));
            }
        }
        let Some(want) = want else { continue };
        let max = shared.tables.max_count(want.id);
        let mut got: Option<Stack> = None;
        for i in 0..36 {
            let Some(mut h) = s.inv.get(Inv::Main, i).cloned() else { continue };
            if h.id != want.id || (want.meta != 0 && h.meta != want.meta) {
                continue;
            }
            let have = got.as_ref().map(|g| g.count).unwrap_or(0);
            let n = h.count.min(max.saturating_sub(have));
            if n == 0 {
                break;
            }
            h.count -= n;
            let mut moved = s.inv.get(Inv::Main, i).cloned().unwrap();
            moved.count = have + n;
            s.inv.set(Inv::Main, i, (h.count > 0).then_some(h));
            got = Some(moved);
        }
        if got.is_some() {
            s.inv.set(Inv::Ui, slot, got);
        }
    }
    st.key = u64::MAX;
}

/// 取引の一覧（MERCHANT_OFFERS。26.3: 窓・取引の並び・村人の段・経験値・進みを見せるか・補充できるか）
/// 取引 = ItemCost A（番号・数・部品の条件 0 個）・結果 ItemStack・Optional ItemCost B・売り切れ・回数・最大・経験値・特価・倍率・需要
pub(crate) fn offers_packet(data: &JavaData, shared: &Shared, s: &Session, win: u8) -> Option<W> {
    let tr = s.trading.as_ref()?;
    // 持ち物と同じ変換（独自アイテムは土台の番号＋item_model）
    let ji = |x: &Stack| super::play::jitem(data, shared, Some(x)).unwrap_or((1, x.count, 0));
    let jid = |x: &Stack| ji(x).0;
    let mut w = W::packet(data.pid("play", "clientbound", "CLIENTBOUND_MERCHANT_OFFERS"));
    w.varint(win as i32).varint(tr.offers.len() as i32);
    for (_, o) in &tr.offers {
        w.varint(jid(&o.a)).varint(o.a.count as i32).varint(0);
        w.varint(o.sell.count as i32).varint(jid(&o.sell));
        super::comp::write(&mut w, ji(&o.sell).2);
        match &o.b {
            Some(b) => {
                w.bool(true).varint(jid(b)).varint(b.count as i32).varint(0);
            }
            None => {
                w.bool(false);
            }
        }
        w.bool(o.uses >= o.max_uses).i32(o.uses).i32(o.max_uses).i32(o.trader_exp).i32(0).f32(o.mult).i32(o.demand);
    }
    // 村人の段（1 見習い〜5 達人）と経験。段の境目は Java も統合版も 0・10・70・150・250 なので、目盛りは Java がそのまま描ける
    let tier = [0, 10, 70, 150, 250].iter().rposition(|&e| tr.exp >= e).unwrap_or(0) as i32;
    w.varint(tier + 1).varint(tr.exp).bool(true).bool(true);
    Some(w)
}

/// 取引の一覧の指紋（回数・村人の経験が変わったら送り直す）
pub(crate) fn offers_key(s: &Session) -> u64 {
    s.trading.as_ref().map(|t| t.offers.iter().fold((t.window as u64 + 1).wrapping_mul(1_000_003).wrapping_add(t.exp as u64), |h, (k, o)| h.wrapping_mul(31).wrapping_add(*k as u64 * 1000 + o.uses as u64))).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use crate::game::items::{Descriptor, Tables};
    use crate::game::inventory::check_ingredients;

    /// 石切台の材料は "minecraft:stone:0" の形（名前に値）。チート対策の材料の確かめ（統合版と Java の両方が通る）で断らないこと
    #[test]
    fn suffixed_ingredients() {
        let t = Tables::load(&crate::data::vanilla_items());
        let item = |n: &str| t.by_name(n).unwrap_or_else(|| panic!("{n} が無い")).id;
        let r = t.recipes.values().find(|r| r.id == "minecraft:stonecutter_cobblestone_from_stone").expect("石切台のレシピ");
        assert!(check_ingredients(&t, r, 1, &[(item("minecraft:stone"), 0, 1)]).is_ok());
        assert!(check_ingredients(&t, r, 1, &[(item("minecraft:dirt"), 0, 1)]).is_err());
        // 値が 0 でないもの: 花火の星 5 の材料は 5 だけ
        let star5 = "minecraft:firework_star:5";
        let r = t.recipes.values().find(|r| r.inputs.iter().any(|(d, _)| matches!(d, Descriptor::Item { name, .. } if name == star5))).expect("花火の星 5 のレシピ");
        let base = |n: &str| n.rsplit_once(':').filter(|(b, v)| b.contains(':') && v.parse::<u32>().is_ok()).map(|x| x.0.to_string()).unwrap_or_else(|| n.to_string());
        let others: Vec<(i16, u32, u32)> = r
            .inputs
            .iter()
            .filter_map(|(d, c)| match d {
                Descriptor::Item { name, meta } if name != star5 => Some((item(&base(name)), meta.unwrap_or(0), (*c).max(1))),
                _ => None,
            })
            .collect();
        let star = item("minecraft:firework_star");
        let mut ok = others.clone();
        ok.push((star, 5, 1));
        assert!(check_ingredients(&t, r, 1, &ok).is_ok(), "{}", r.id);
        let mut bad = others;
        bad.push((star, 6, 1));
        assert!(check_ingredients(&t, r, 1, &bad).is_err(), "{}", r.id);
    }
}
