//! プレイヤーの持ち物をサーバーで持つ（BDS の server_authoritative_inventory と同じ）。
//! ItemStackRequest の取る・置く・入れ替え・捨てる・消す・クリエイティブ・クラフトを処理して返事をする。
//! 作りは dragonfly の session/handler_item_stack_request.go（MIT）にならう。

use super::items::{Stack, Tables};
use crate::proto::io::{Reader, Result, Writer};
use crate::proto::nbt::{Compound, Value};
use std::collections::HashMap;

/// 入れ物の番号（protocol/container.go）
pub mod cid {
    pub const ARMOR: u8 = 6;
    pub const LEVEL_ENTITY: u8 = 7;
    pub const COMBINED: u8 = 12;
    pub const CRAFTING_INPUT: u8 = 13;
    pub const HOTBAR: u8 = 28;
    pub const INVENTORY: u8 = 29;
    pub const SHULKER: u8 = 30;
    pub const OFFHAND: u8 = 34;
    pub const BARREL: u8 = 58;
    /// クラフターの 3×3
    pub const CRAFTER: u8 = 62;
    pub const CURSOR: u8 = 59;
    pub const CREATED_OUTPUT: u8 = 60;
    pub const FURNACE_FUEL: u8 = 24;
    pub const FURNACE_INGREDIENT: u8 = 25;
    pub const FURNACE_RESULT: u8 = 26;
    pub const BLAST_FURNACE_INGREDIENT: u8 = 45;
    pub const SMOKER_INGREDIENT: u8 = 46;
    pub const ANVIL_INPUT: u8 = 0;
    pub const ANVIL_MATERIAL: u8 = 1;
    pub const SMITHING_INPUT: u8 = 3;
    pub const SMITHING_MATERIAL: u8 = 4;
    pub const BREWING_INPUT: u8 = 9;
    pub const BREWING_RESULT: u8 = 10;
    pub const BREWING_FUEL: u8 = 11;
    pub const ENCHANTING_INPUT: u8 = 22;
    pub const ENCHANTING_MATERIAL: u8 = 23;
    pub const LOOM_INPUT: u8 = 41;
    pub const LOOM_DYE: u8 = 42;
    pub const LOOM_MATERIAL: u8 = 43;
    pub const GRINDSTONE_INPUT: u8 = 50;
    pub const GRINDSTONE_ADDITIONAL: u8 = 51;
    pub const STONECUTTER_INPUT: u8 = 53;
    pub const CARTOGRAPHY_INPUT: u8 = 55;
    pub const BEACON_PAYMENT: u8 = 8;
    pub const CARTOGRAPHY_ADDITIONAL: u8 = 56;
    pub const SMITHING_TEMPLATE: u8 = 61;
}

/// UI の窓（124）の中の場所（dragonfly の session/handler_*.go）
pub mod ui_slot {
    pub const ANVIL_INPUT: usize = 1;
    pub const ANVIL_MATERIAL: usize = 2;
    pub const STONECUTTER_INPUT: usize = 3;
    pub const CARTOGRAPHY_INPUT: usize = 12;
    pub const BEACON_PAYMENT: usize = 27;
    pub const CARTOGRAPHY_ADDITIONAL: usize = 13;
    pub const LOOM_INPUT: usize = 9;
    pub const LOOM_DYE: usize = 10;
    pub const LOOM_MATERIAL: usize = 11;
    pub const ENCHANTING_INPUT: usize = 14;
    pub const ENCHANTING_LAPIS: usize = 15;
    pub const GRINDSTONE_INPUT: usize = 16;
    pub const GRINDSTONE_ADDITIONAL: usize = 17;
    pub const SMITHING_INPUT: usize = 51;
    pub const SMITHING_MATERIAL: usize = 52;
    pub const SMITHING_TEMPLATE: usize = 53;
}

/// 開いている作業ブロック（ContainerOpen の種類。gophertunnel protocol/container.go）
pub mod station {
    pub const WORKBENCH: u8 = 1;
    pub const BEACON: u8 = 13;
    pub const ENCHANTMENT: u8 = 3;
    pub const BREWING_STAND: u8 = 4;
    pub const ANVIL: u8 = 5;
    pub const LOOM: u8 = 24;
    pub const GRINDSTONE: u8 = 26;
    pub const STONECUTTER: u8 = 29;
    pub const CARTOGRAPHY: u8 = 30;
    pub const SMITHING_TABLE: u8 = 33;
}

/// 作業ブロックの文脈（入れる物）と結果（出す物）。セッションが作って handle_at に渡す。
#[derive(Default)]
pub struct StationCtx {
    /// 開いている作業ブロックの種類（station::*。0 = なし）
    pub kind: u8,
    /// 経験値のレベル
    pub level: i32,
    /// エンチャントテーブルで見せた候補（番号・必要レベル・エンチャント）
    pub enchant: Vec<(u32, i32, Vec<(i32, i32)>)>,
    // ---- 結果 ----
    /// 使った経験値のレベル
    pub levels_used: i32,
    /// 出た経験値（砥石）
    pub xp_out: i32,
    /// 金床を使った（12% で傷む）
    pub anvil_used: bool,
    /// エンチャントした（種を変える）
    pub enchanted: bool,
    /// ビーコンに払った（主・副の効果）。呼んだ側が beacon::pay でブロックへ書く
    pub beacon: Option<(i32, i32)>,
    /// 通ったクラフト（レシピ・回数）。スクリプトの playerCraftRecipe
    pub crafted: Vec<(u32, u8)>,
    /// カーソルに掴んだ（true）・カーソルから置いた（false）物。スクリプトの playerCursorItemGrab/Release
    pub cursor: Vec<(bool, Stack)>,
    /// karo だけのイベント（E: 取引・エンチャント・金床・砥石・作業台・かまど・落とす。script/kevents_work.rs）。購読が無ければ None
    pub kev: Option<Box<crate::script::kevents_work::ReqCtx>>,
    // ==== F: 地図（jfx） ここから ====
    /// 地図を写す人（写せない印の持ち主と比べる・mapCopy のイベント。script/kevents_maps.rs）
    pub map_who: crate::script::kevents_maps::Who,
    // ==== F ここまで ====
}

/// apply の中で場所を書き換える関数の形
type SetC<'a> = dyn Fn(&mut PlayerInventory, u8, Inv, usize, Option<Stack>, &mut Vec<Change>) + 'a;

/// 窓の番号（InventoryContent）
pub mod window {
    pub const INVENTORY: u32 = 0;
    pub const OFFHAND: u32 = 119;
    pub const ARMOUR: u32 = 120;
    pub const UI: u32 = 124;
}

/// UI の窓の場所
pub const CRAFT_RESULT: usize = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Inv {
    Main,
    Armor,
    Offhand,
    Ui,
    /// 開いている入れ物（チェストなど）
    Opened,
    /// バンドルの中（入れ物 63 + bundle_id。bundle.rs）
    Bundle(u32),
    /// エンダーチェストの中身（27 か所。開いている間は opened に写して窓で見せ、閉じるときに戻す。blocks/mod.rs の open_ender）
    Ender,
}

/// クラフトの材料を確かめる（バニラ・行動パックのレシピ共通）。
/// - 使った物（Consume）は、どれもレシピの材料のどれかに当たること（名前と meta。meta の無い材料・耐久のある物は meta を見ない）。
/// - item_tag（minecraft:planks など）は、バニラの物なら BDS で測ったタグの表で見る（表に無い独自の物と、特別な材料は何でも通す）。
/// - 使った数の合計が、材料の数の合計 × 回数 以上であること（空きの材料は数えない）。
pub fn check_ingredients(t: &Tables, r: &super::items::Recipe, times: u8, consumed: &[(i16, u32, u32)]) -> std::result::Result<(), String> {
    use super::items::Descriptor;
    let need: u32 = r.inputs.iter().filter(|(d, _)| !matches!(d, Descriptor::Any)).map(|(_, c)| (*c).max(1)).sum::<u32>() * times as u32;
    let got: u32 = consumed.iter().map(|c| c.2).sum();
    if got < need {
        return Err(format!("レシピ {} の材料が足りない（{got}/{need}）", r.id));
    }
    for (id, meta, _) in consumed {
        let name = t.name(*id);
        let ok = r.inputs.iter().any(|(d, _)| match d {
            // 名前に値が付いている材料（石切台の minecraft:stone:0・矢の minecraft:lingering_potion:16 など。recipes.json では値はいつも MetadataValue と同じ）は、
            // 名前の部分が同じで、値が持ち物の物の meta と同じこと（耐久のある物は meta を見ない）
            Descriptor::Item { name: n, meta: m } => (n == name || n.rsplit_once(':').is_some_and(|(b, v)| b == name && v.parse::<u32>().is_ok_and(|v| v == *meta || t.info(*id).is_some_and(|i| i.durability > 0)))) && m.is_none_or(|m| m == *meta || t.info(*id).is_some_and(|i| i.durability > 0)),
            Descriptor::Tag(tag) => super::bds_items::has_tag(name, tag).unwrap_or(true),
            Descriptor::Other => true,
            Descriptor::Any => false,
        });
        if !ok {
            return Err(format!("レシピ {} の材料ではない物（{name}:{meta}）を使った", r.id));
        }
    }
    Ok(())
}

/// 束縛の呪い（27）が付いている（身に着けたらクリエイティブ以外では外せない。死ねば落ちる）
pub fn bound(st: &Stack) -> bool {
    super::enchant::level(st, 27) > 0
}

/// minecraft:item_lock（ScriptAPI の ItemLockMode）: 0 なし・1 slot（その枠から動かせない）・2 inventory（持ち物の外へ出せない）
pub fn lock_of(st: &Stack) -> u8 {
    match st.nbt.as_ref().and_then(|n| n.get("minecraft:item_lock")) {
        Some(crate::proto::nbt::Value::Byte(b)) => (*b as u8).min(2),
        Some(crate::proto::nbt::Value::Int(i)) => (*i).clamp(0, 2) as u8,
        _ => 0,
    }
}

/// 持ち物の中（持ち物・防具・左手・カーソル）。lock_in_inventory の物が動ける所
fn in_player(inv: Inv, container: u8) -> bool {
    matches!(inv, Inv::Main | Inv::Armor | Inv::Offhand) || container == cid::CURSOR
}

/// ロックされた物を (ia, ca) から (ib, cb) へ動かしてよいか。BDS と同じく、slot はその枠から動かさない・inventory は持ち物の外へ出さない
/// （12/21 #1613・#1618: KDS は見ていなかった。アドオンは鯖を移る前に全部を slot にして元のロックを枠ごとに覚えるので、
/// その間に動かせた物は、移った先で slot のまま残った）
fn lock_move_ok(st: &Stack, ib: Inv, cb: u8) -> std::result::Result<(), String> {
    match lock_of(st) {
        1 => Err("その枠に固定された物は動かせない".into()),
        2 if !in_player(ib, cb) => Err("持ち物に固定された物は持ち物の外へ出せない".into()),
        _ => Ok(()),
    }
}

/// 防具の枠（0 頭・1 胴・2 脚・3 足）に入る物。BDS 1.26.70.3 の画面の要求で測った（12/23）: その場所の防具・頭は彫ったカボチャと
/// 頭蓋骨も・胴はエリトラも。アドオンの防具は minecraft:wearable の場所（ItemInfo.armour）
pub fn armor_slot_ok(slot: usize, id: i16, t: &Tables) -> bool {
    super::mobs::armor_stand::slot_of(t.name(id), t.info(id)) == Some(slot)
}

/// 左手の枠に入る物（BDS 1.26.70.3・12/23）: 盾・矢・トーテム・ロケット花火・描いた地図・オウムガイの殻と、allow_off_hand のアドオンの物だけ
pub fn offhand_ok(id: i16, t: &Tables) -> bool {
    let n = t.name(id);
    matches!(n.strip_prefix("minecraft:").unwrap_or(n), "shield" | "arrow" | "totem_of_undying" | "firework_rocket" | "filled_map" | "nautilus_shell")
        || super::bp::item::get(n).is_some_and(|x| x.off_hand)
}

pub fn inv_of(container: u8) -> Option<Inv> {
    use cid::*;
    Some(match container {
        HOTBAR | INVENTORY | COMBINED => Inv::Main,
        ARMOR => Inv::Armor,
        OFFHAND => Inv::Offhand,
        CURSOR | CRAFTING_INPUT | CREATED_OUTPUT => Inv::Ui,
        LEVEL_ENTITY | SHULKER | BARREL | CRAFTER => Inv::Opened,
        // 醸造台（材料 0・瓶 1〜3・燃料 4）はブロックエンティティ
        BREWING_INPUT | BREWING_RESULT | BREWING_FUEL => Inv::Opened,
        // かまど（燃料・材料・できた物）・溶鉱炉・燻製器の材料
        FURNACE_FUEL | FURNACE_INGREDIENT | FURNACE_RESULT | BLAST_FURNACE_INGREDIENT | SMOKER_INGREDIENT => Inv::Opened,
        // 作業台・金床などの UI の入力は UI の窓にある
        // 27（HorseEquip）は馬の画面を開いている間だけ（verify）。前はここで UI の窓に入り、開いていないのに指すと手の中へ入った
        0..=5 | 8 | 22..=26 | 31..=33 | 35..=57 | 61 => Inv::Ui,
        _ => return None,
    })
}

/// 馬の鞍・鎧の入れ物（ContainerHorseEquip）
pub const HORSE_EQUIP: u8 = 27;

pub struct PlayerInventory {
    /// 要求を断った（呼んだ側が持ち物を送り直す）
    pub rejected: bool,
    /// 要求は通ったが、サーバーがクライアントの見込みと違う所へ物を入れた（呼んだ側が持ち物を送り直す。after のイベントは出す）
    pub resync: bool,
    /// 番号が合わなかった場所（送り直すとき、いったん空を送ってから中身を送る。同じ物を送り直しても
    /// クライアントは番号を書き換えないらしく、12/12 資源4 で左手の盾が何度押しても同じ番号で断られ続けた）
    pub stale: std::cell::RefCell<Vec<(Inv, usize)>>,
    /// 最後の要求で作った物（終わると CRAFT_RESULT は空にする。Java の窓の見本が読む: java/station.rs）
    pub last_created: Option<Stack>,
    /// 馬の持ち物を開いている（HorseEquip を opened の 0 番へ）
    pub horse: bool,
    /// 開いている入れ物の種類（ブロックエンティティの名前。馬の仲間は生き物の名前）。枠に入る物を決める（slot_ok）
    pub opened_id: String,
    pub main: Vec<Option<Stack>>,
    pub armor: Vec<Option<Stack>>,
    pub offhand: Vec<Option<Stack>>,
    pub ui: Vec<Option<Stack>>,
    pub opened: Option<Vec<Option<Stack>>>,
    /// エンダーチェストの中身（保存は EnderChestInventory。BDS と同じ名前）
    pub ender: Vec<Option<Stack>>,
    /// opened がエンダーチェスト（閉じるときに ender へ戻す）
    pub ender_open: bool,
    pub held_slot: u8,
    next_id: i32,
    /// 前の要求で変えた場所（要求の番号 → (入れ物, 場所) → 新しい番号）。クライアントは負の番号で前の要求を指す
    changes: HashMap<i32, HashMap<(Inv, u8), i32>>,
    change_order: Vec<i32>,
    /// legacy の取引（手で使う・着る・捨てる。InventoryTransaction と PlayerAuthInput の使う）でクライアントが「変えた」と
    /// 言ってきた枠 → (LegacyRequestID, 取引を処理し終えたときのサーバーの番号)。クライアントはその枠を、次にサーバーの番号を
    /// 受け取るまで LegacyRequestID（負の偶数）で指してくる（note_legacy・resolve）。枠ごとに新しいものだけ持つ
    legacy: HashMap<(Inv, u8), (i32, i32)>,
    /// この tick に set で空にした・別の物に替えた枠の、tick の頭にあった物（番号つき）。同じ tick のうちに同じ物が戻ってきたら
    /// 番号を戻す（set）。tick の境目に end_tick で忘れる。
    /// アドオンの鯖移動は、着いた先で持ち物を全部消してから保存を入れ直す（clearAll → setItem）。前はこのとき全部の枠が新しい番号に
    /// なり、tick の境目に送るのは最後の中身だけなので、クライアントには「同じ物で番号だけ違う」更新が届いて番号が書き換わらず、
    /// 動かそうとすると枠ごとに 1 回ずつ断られていた（12/16 Earth: 「番号が合わない Main/35: クライアント 36 サーバー 256」）
    replaced: Vec<((Inv, usize), Stack)>,
    /// 中身が変わったバンドル（番号）。呼んだ側が窓 125 で送る
    pub bundle_dirty: Vec<u32>,
    /// 次の bundle_sync で、全部のバンドルの中身を送る（入ったとき・送り直したとき）
    pub bundle_resend_all: bool,
    /// 要求の途中で、指されたバンドルが見つからなかった（自分の中へ入れたなど）
    bundle_missing: bool,
    /// 中身をクライアントへ送ったバンドル
    bundle_known: std::collections::HashSet<u32>,
}

impl Default for PlayerInventory {
    fn default() -> Self {
        Self {
            rejected: false,
            resync: false,
            stale: Default::default(),
            last_created: None,
            horse: false,
            opened_id: String::new(),
            main: vec![None; 36],
            armor: vec![None; 4],
            offhand: vec![None; 1],
            ui: vec![None; 54],
            opened: None,
            ender: vec![None; 27],
            ender_open: false,
            held_slot: 0,
            next_id: 1,
            changes: HashMap::new(),
            change_order: vec![],
            legacy: HashMap::new(),
            replaced: vec![],
            bundle_dirty: vec![],
            bundle_resend_all: false,
            bundle_missing: false,
            bundle_known: Default::default(),
        }
    }
}

/// ItemStackRequest の 1 つの動き
#[derive(Debug, Clone)]
pub struct Slot {
    pub container: u8,
    /// 入れ物 63（Dynamic）のときの番号（バンドルの bundle_id）
    pub dyn_id: Option<u32>,
    pub slot: u8,
    pub stack_id: i32,
}

#[derive(Debug, Clone)]
pub enum Action {
    Take { count: u8, src: Slot, dst: Slot },
    Place { count: u8, src: Slot, dst: Slot },
    Swap { src: Slot, dst: Slot },
    Drop { count: u8, src: Slot, randomly: bool },
    Destroy { count: u8, src: Slot },
    Consume { count: u8, src: Slot },
    Create { slot: u8 },
    MineBlock { hotbar: i32, durability: i32, stack_id: i32 },
    CraftRecipe { recipe: u32, times: u8 },
    AutoCraft { recipe: u32, times: u8 },
    CraftCreative { creative: u32, times: u8 },
    /// 金床・地図製作台（名前は要求の filter 文字列）
    CraftOptional { recipe: u32, filter: i32 },
    CraftGrindstone,
    /// 機織り機（模様の略号・作る回数。シフトクリックは、旗と染料の少ないほうの数で来る）
    CraftLoom { pattern: String, times: u8 },
    /// ビーコンの支払い（主・副の効果の番号）
    BeaconPayment { primary: i32, secondary: i32 },
    ResultsDeprecated,
    Other(u8),
}

#[derive(Clone)]
pub struct Request {
    pub id: i32,
    pub actions: Vec<Action>,
    /// 名前などの文字列（金床の名前）
    pub filters: Vec<String>,
}

fn read_slot(r: &mut Reader) -> Result<Slot> {
    let container = r.u8()?;
    let dyn_id = if r.bool()? { Some(r.u32()?) } else { None };
    let slot = r.u8()?;
    let stack_id = r.i32()?;
    Ok(Slot { container, dyn_id, slot, stack_id })
}

fn skip_descriptor_count(r: &mut Reader) -> Result<()> {
    // 26.70: 型（varu32）＋昔の型（u8）＋中身＋数（u16）。型 0 = 空・1 = 名前と meta・2 = MoLang（式と版）・3 = タグ。
    // 前は型のあとに文字列が来る形で読んでいて、レシピ本から作る要求（CraftRecipeAuto）がまるごと読めず、
    // 返事を返さないまま捨てていた（12/12 実機: 作った物が閉じると消え、材料が戻る。ログは「パケット 147 を読めない」）
    let variant = r.varu32()?;
    r.u8()?;
    match variant {
        0 => {}
        1 => {
            r.string()?;
            r.vari32()?;
        }
        2 => {
            r.string()?;
            r.i16()?;
        }
        3 => {
            r.string()?;
        }
        x => return Err(crate::proto::io::DecodeError(format!("知らない材料の型 {x}"))),
    }
    r.u16()?;
    Ok(())
}

/// ItemStackRequest を読む。
pub fn read_requests(r: &mut Reader) -> Result<Vec<Request>> {
    let n = r.varu32()?;
    read_requests_n(r, n)
}

/// 数の無い ItemStackRequest を n 個読む（PlayerAuthInput の中の 1 個は数が付かない）
pub fn read_requests_n(r: &mut Reader, n: u32) -> Result<Vec<Request>> {
    let mut out = vec![];
    for _ in 0..n.min(64) {
        let id = r.vari32()?;
        let na = r.varu32()?;
        let mut actions = vec![];
        for _ in 0..na.min(256) {
            let variant = r.varu32()?;
            let _legacy = r.u8()?;
            let t = if variant >= 7 { variant as u8 + 2 } else { variant as u8 };
            let a = match t {
                0 => Action::Take { count: r.u8()?, src: read_slot(r)?, dst: read_slot(r)? },
                1 => Action::Place { count: r.u8()?, src: read_slot(r)?, dst: read_slot(r)? },
                2 => Action::Swap { src: read_slot(r)?, dst: read_slot(r)? },
                3 => Action::Drop { count: r.u8()?, src: read_slot(r)?, randomly: r.bool()? },
                4 => Action::Destroy { count: r.u8()?, src: read_slot(r)? },
                5 => Action::Consume { count: r.u8()?, src: read_slot(r)? },
                6 => Action::Create { slot: r.u8()? },
                9 => Action::Other(9),
                10 => Action::BeaconPayment { primary: r.vari32()?, secondary: r.vari32()? },
                11 => Action::MineBlock { hotbar: r.vari32()?, durability: r.vari32()?, stack_id: r.i32()? },
                12 => Action::CraftRecipe { recipe: r.varu32()?, times: r.u8()? },
                13 => {
                    let recipe = r.varu32()?;
                    let times = r.u8()?;
                    let ni = r.varu32()?;
                    for _ in 0..ni.min(64) {
                        skip_descriptor_count(r)?;
                    }
                    Action::AutoCraft { recipe, times }
                }
                14 => Action::CraftCreative { creative: r.varu32()?, times: r.u8()? },
                15 => Action::CraftOptional { recipe: r.varu32()?, filter: r.i32()? },
                16 => {
                    r.i32()?;
                    r.u8()?;
                    r.vari32()?;
                    Action::CraftGrindstone
                }
                17 => {
                    let pattern = r.string()?;
                    Action::CraftLoom { pattern, times: r.u8()? }
                }
                18 => {
                    r.string()?;
                    r.u8()?;
                    Action::Other(18)
                }
                19 => Action::Other(19),
                20 => {
                    let ni = r.varu32()?;
                    for _ in 0..ni.min(64) {
                        let v = r.varu32()?;
                        r.u8()?;
                        if v == 1 {
                            r.string()?;
                            r.vari32()?;
                        }
                        r.i16()?;
                        r.varu32()?;
                        r.byte_slice()?;
                    }
                    r.u8()?;
                    Action::ResultsDeprecated
                }
                x => return Err(crate::proto::io::DecodeError(format!("知らない動き {x}"))),
            };
            actions.push(a);
        }
        let nf = r.varu32()?;
        let mut filters = vec![];
        for _ in 0..nf.min(64) {
            filters.push(r.string()?);
        }
        r.i32()?; // filter cause
        out.push(Request { id, actions, filters });
    }
    Ok(out)
}

/// ItemInstance を書く。
pub fn write_instance(w: &mut Writer, s: &Option<Stack>, t: &Tables) {
    match s {
        Some(s) if !s.is_empty() => {
            w.i16(s.id).u16(s.count as u16).varu32(s.meta);
            w.bool(s.stack_id != 0);
            if s.stack_id != 0 {
                w.vari32(s.stack_id);
            }
            w.varu32(s.block_rid);
            super::items::write_extra(w, &s.nbt, s.id == t.shield_id);
        }
        _ => {
            w.i16(0).u16(0).varu32(0).bool(false).varu32(0).varu32(0);
        }
    }
}

/// クライアントが送った ItemInstance を読む。
pub fn read_instance(r: &mut Reader) -> Result<Option<Stack>> {
    let id = r.i16()?;
    let count = r.u16()?;
    let meta = r.varu32()?;
    let stack_id = if r.bool()? { r.vari32()? } else { 0 };
    let block_rid = r.varu32()?;
    let extra = r.byte_slice()?;
    if id == 0 {
        return Ok(None);
    }
    Ok(Some(Stack { id, meta, count: count as u8, block_rid, nbt: super::items::parse_extra(extra), stack_id }))
}

pub fn inventory_content(win: u32, slots: &[Option<Stack>], t: &Tables) -> Vec<u8> {
    crate::proto::packets::packet(49, |w| {
        w.varu32(win).varu32(slots.len() as u32);
        for s in slots {
            write_instance(w, s, t);
        }
        w.u8(0).bool(false); // container
        write_instance(w, &None, t); // storage item
    })
}

pub fn inventory_slot(win: u32, slot: u32, s: &Option<Stack>, t: &Tables) -> Vec<u8> {
    crate::proto::packets::packet(50, |w| {
        w.varu32(win).varu32(slot);
        w.bool(false); // container
        w.bool(false); // storage item
        write_instance(w, s, t);
    })
}

/// MobEquipment（手に持つ物）
pub fn mob_equipment(runtime_id: u64, s: &Option<Stack>, slot: u8, win: u8, t: &Tables) -> Vec<u8> {
    crate::proto::packets::packet(31, |w| {
        w.varu64(runtime_id);
        write_instance(w, s, t);
        w.u8(slot).u8(slot).u8(win);
    })
}

/// MobArmorEquipment（32）: ほかの人に見せる防具（頭・胴・脚・足・体）。
pub fn mob_armor(runtime_id: u64, armor: &[Option<Stack>], t: &Tables) -> Vec<u8> {
    crate::proto::packets::packet(32, |w| {
        w.varu64(runtime_id);
        for i in 0..4 {
            write_instance(w, &armor.get(i).cloned().flatten(), t);
        }
        write_instance(w, &None, t);
    })
}

/// MobArmorEquipment の体の場所（5 番目）だけ（馬の鎧・ラマのじゅうたん）。
pub fn mob_armor_body(runtime_id: u64, body: &Option<Stack>, t: &Tables) -> Vec<u8> {
    crate::proto::packets::packet(32, |w| {
        w.varu64(runtime_id);
        for _ in 0..4 {
            write_instance(w, &None, t);
        }
        write_instance(w, body, t);
    })
}

/// 人の見た目の装備（手・左手・防具）をまとめて。
pub fn equipment_all(runtime_id: u64, inv: &PlayerInventory, t: &Tables) -> [Vec<u8>; 3] {
    [
        mob_equipment(runtime_id, &inv.held().cloned(), inv.held_slot, 0, t),
        // 左手: 窓 119・場所 1
        mob_equipment(runtime_id, &inv.offhand.first().cloned().flatten(), 1, 119, t),
        mob_armor(runtime_id, &inv.armor, t),
    ]
}

/// MobEquipment を読む（runtime id, アイテム, 場所, 窓）。
pub fn read_mob_equipment(r: &mut Reader) -> Result<(Option<Stack>, u8, u8)> {
    r.varu64()?;
    let it = read_instance(r)?;
    let slot = r.u8()?;
    let _hot = r.u8()?;
    let win = r.u8()?;
    Ok((it, slot, win))
}

/// 返事の 1 か所
struct Change {
    container: u8,
    /// バンドルの中なら bundle_id
    dyn_id: Option<u32>,
    slot: u8,
    count: u8,
    stack_id: i32,
    /// 名前（金床で付けた名前。BDS も返事に入れる）
    name: String,
    /// 耐久の減り（NBT の Damage）。返事の DurabilityCorrection に入れる。クライアントはこの値をその枠の物の減りにする
    /// （BDS 1.26.70.3 で撮った: 今の Damage そのもの・空になった枠は 0。12/13: いつも 0 を返していて、持ち物の中で動かすたびに
    /// 道具・防具・エリトラが画面の上だけ新品に見えた。サーバーの値は減ったままで、入り直すと戻る）
    damage: i32,
}

pub struct Outcome {
    /// ItemStackResponse（まとめて 1 つ）
    pub response: Vec<u8>,
    /// 地面に落とす物
    pub dropped: Vec<Stack>,
    /// 手に持つ物が変わった
    pub held_changed: bool,
}

impl PlayerInventory {
    pub fn new_id(&mut self) -> i32 {
        self.next_id += 1;
        self.next_id
    }

    pub fn slots(&self, inv: Inv) -> &Vec<Option<Stack>> {
        match inv {
            Inv::Main => &self.main,
            Inv::Armor => &self.armor,
            Inv::Offhand => &self.offhand,
            Inv::Ui => &self.ui,
            Inv::Opened => self.opened.as_ref().unwrap_or(&self.ui),
            Inv::Ender => &self.ender,
            // バンドルの中は get_owned・set で扱う
            Inv::Bundle(_) => &self.ui,
        }
    }
    fn slots_mut(&mut self, inv: Inv) -> Option<&mut Vec<Option<Stack>>> {
        Some(match inv {
            Inv::Main => &mut self.main,
            Inv::Armor => &mut self.armor,
            Inv::Offhand => &mut self.offhand,
            Inv::Ui => &mut self.ui,
            Inv::Opened => self.opened.as_mut()?,
            Inv::Ender => &mut self.ender,
            Inv::Bundle(_) => return None,
        })
    }

    /// バンドルをそろえる（毎 tick）: 番号の無いバンドルに番号を付けてその場所を送り直し、
    /// まだ送っていない・中身が変わったバンドルの中身を窓 125 で送る。opened_window は開いている入れ物の窓。
    pub fn bundle_sync(&mut self, t: &Tables, opened_window: Option<u32>) -> Vec<Vec<u8>> {
        use super::bundle;
        let mut out = vec![];
        if std::mem::take(&mut self.bundle_resend_all) {
            self.bundle_known.clear();
        }
        let mut spots: Vec<(Inv, usize, u32)> =
            (0..self.main.len()).filter(|&i| self.main[i].as_ref().is_some_and(|s| bundle::is_bundle(t, s.id))).map(|i| (Inv::Main, i, window::INVENTORY)).collect();
        if self.offhand[0].as_ref().is_some_and(|s| bundle::is_bundle(t, s.id)) {
            spots.push((Inv::Offhand, 0, window::OFFHAND));
        }
        if self.ui[0].as_ref().is_some_and(|s| bundle::is_bundle(t, s.id)) {
            spots.push((Inv::Ui, 0, window::UI));
        }
        if let (Some(o), Some(w)) = (&self.opened, opened_window) {
            for (i, s) in o.iter().enumerate() {
                if s.as_ref().is_some_and(|s| bundle::is_bundle(t, s.id)) {
                    spots.push((Inv::Opened, i, w));
                }
            }
        }
        let dirty = std::mem::take(&mut self.bundle_dirty);
        // 手元から無くなったバンドルは忘れる（捨てて拾い直したら、また中身を送る）
        if !self.bundle_known.is_empty() {
            let here: Vec<u32> = spots.iter().filter_map(|(inv, i, _)| self.slots(*inv)[*i].as_ref().and_then(bundle::id_of)).collect();
            self.bundle_known.retain(|id| here.contains(id));
        }
        for (inv, i, win) in spots {
            let Some(b) = self.slots_mut(inv).and_then(|v| v.get_mut(i)).and_then(|s| s.as_mut()) else { continue };
            if bundle::ensure_id(b) {
                let b = b.clone();
                // 左手は InventoryContent で送る（クライアントは左手の InventorySlot を無視する）
                out.push(if inv == Inv::Offhand { inventory_content(win, &[Some(b)], t) } else { inventory_slot(win, i as u32, &Some(b), t) });
            }
            let Some(b) = self.slots(inv)[i].clone() else { continue };
            let id = bundle::id_of(&b).unwrap_or(0);
            if self.bundle_known.contains(&id) && !dirty.contains(&id) {
                continue;
            }
            // 初めて送るバンドル（読み込んだ・拾った）は、中の物に番号を付け直す（前の持ち主の番号と重ならないように）
            let mut v = bundle::contents(&b, t);
            let fresh = !self.bundle_known.contains(&id);
            if fresh && v.iter().any(|s| s.is_some()) {
                for s in v.iter_mut().flatten() {
                    s.stack_id = self.new_id();
                }
                if let Some(b) = self.slots_mut(inv).and_then(|x| x.get_mut(i)).and_then(|s| s.as_mut()) {
                    bundle::set_contents(b, &v, t);
                }
            }
            if let Some(Some(b)) = self.slots(inv).get(i) {
                if let Some(p) = bundle::content_packet(b, t) {
                    out.push(p);
                }
            }
            self.bundle_known.insert(id);
        }
        out
    }

    /// 番号 id のバンドルがある場所（持ち物・オフハンド・カーソル・開いている入れ物）
    fn find_bundle(&self, id: u32) -> Option<(Inv, usize)> {
        let has = |s: &Option<Stack>| s.as_ref().is_some_and(|s| super::bundle::id_of(s) == Some(id));
        if let Some(i) = self.main.iter().position(has) {
            return Some((Inv::Main, i));
        }
        if has(&self.offhand[0]) {
            return Some((Inv::Offhand, 0));
        }
        if has(&self.ui[0]) {
            return Some((Inv::Ui, 0));
        }
        self.opened.as_ref().and_then(|o| o.iter().position(has)).map(|i| (Inv::Opened, i))
    }

    fn bundle_mut(&mut self, id: u32) -> Option<&mut Stack> {
        let (inv, i) = self.find_bundle(id)?;
        self.slots_mut(inv)?.get_mut(i)?.as_mut()
    }

    /// 場所の物を写して返す（バンドルの中も）。
    pub fn get_owned(&self, inv: Inv, slot: usize, t: &Tables) -> Option<Stack> {
        if let Inv::Bundle(id) = inv {
            let (bi, i) = self.find_bundle(id)?;
            let b = self.slots(bi)[i].as_ref()?;
            return super::bundle::contents(b, t).get(slot).cloned().flatten();
        }
        self.get(inv, slot).cloned()
    }

    /// set と同じ（バンドルの中も）。バンドルの中を変えたら bundle_dirty に入れる。
    fn set_in(&mut self, inv: Inv, slot: usize, s: Option<Stack>, t: &Tables) -> i32 {
        let Inv::Bundle(id) = inv else { return self.set(inv, slot, s) };
        let s = s.filter(|s| !s.is_empty()).map(|mut s| {
            s.stack_id = self.new_id();
            s
        });
        let sid = s.as_ref().map(|s| s.stack_id).unwrap_or(0);
        let Some(b) = self.bundle_mut(id) else {
            self.bundle_missing = true;
            return 0;
        };
        let mut v = super::bundle::contents(b, t);
        if slot >= v.len() {
            self.bundle_missing = true;
            return 0;
        }
        v[slot] = s;
        super::bundle::set_contents(b, &v, t);
        if !self.bundle_dirty.contains(&id) {
            self.bundle_dirty.push(id);
        }
        sid
    }

    pub fn get(&self, inv: Inv, slot: usize) -> Option<&Stack> {
        let slot = if inv == Inv::Offhand { 0 } else { slot };
        self.slots(inv).get(slot).and_then(|s| s.as_ref()).filter(|s| !s.is_empty())
    }

    pub fn held(&self) -> Option<&Stack> {
        self.get(Inv::Main, self.held_slot as usize)
    }

    /// 場所に入れる（番号を付け直す）。空なら None。
    /// その場所にある物をその場で変えた（耐久が減った・数が減った = 入れる物の番号が今の物の番号と同じ）ときは、番号を変えない。
    /// BDS 1.26.70.3 で撮った: ツルハシで 3 回掘ると InventorySlot は Damage 1・2・3 で番号はずっと同じ。
    /// 12/14 実機「1 度使った道具をチェストに戻せない」: 前は傷むたびに新しい番号にしていて、手の物を自分で傷めて先読みする
    /// クライアントは前の番号で動かしてきて「番号が合わない」で断られていた
    ///
    /// 中身が今の物と、クライアントから見て同じ（種類・値・数・送る NBT）物を入れ直したときも、番号を変えない（スクリプトの
    /// setItem・setEquipment、/replaceitem）。BDS 1.26.70.3 で撮った（12/17）: 同じ物を /replaceitem で左手・胴・ホットバーへ 2 回入れると、2 回目も
    /// 同じ番号で送ってくる。クライアントは「同じ物」の更新では防具・左手の番号を書き換えないので、ここで付け直すと
    /// サーバーだけ番号が進み、画面から外せなくなる（12/16 Earth: 左手が「クライアント 27 サーバー 100」で何度押しても断られた）
    ///
    /// いったん空にして（別の物に替えて）から、同じ tick のうちに元と同じ物を入れたときも、元の番号に戻す（replaced）。
    pub fn set(&mut self, inv: Inv, slot: usize, s: Option<Stack>) -> i32 {
        let slot = if inv == Inv::Offhand { 0 } else { slot };
        let s = s.filter(|s| !s.is_empty());
        // 「同じ物」はクライアントから見て同じかで決める（送らない NBT = アイテムの動的プロパティなどは見ない。items.rs same_to_client）
        let same = |n: &Stack, o: &Stack| n.same_to_client(o);
        let cur = self.get(inv, slot);
        let mut keep = match (&s, cur) {
            (Some(n), Some(o)) if o.stack_id > 0 && (n.stack_id == o.stack_id || same(n, o)) => Some(o.stack_id),
            _ => None,
        };
        let own = matches!(inv, Inv::Main | Inv::Armor | Inv::Offhand);
        if keep.is_none() && own {
            // この tick の頭にあった物を覚える（最初の 1 回だけ。クライアントが最後に知っているのはそれ）
            if let Some(o) = cur.filter(|o| o.stack_id > 0) {
                if !self.replaced.iter().any(|(k, _)| *k == (inv, slot)) {
                    self.replaced.push(((inv, slot), o.clone()));
                }
            }
            // 同じ tick のうちに同じ物が戻ってきた: 元の番号に戻す（ほかの枠でその番号が生きていなければ）
            if let Some(n) = &s {
                let back = self.replaced.iter().find(|(k, o)| *k == (inv, slot) && same(n, o)).map(|(_, o)| o.stack_id);
                keep = back.filter(|&id| !self.id_in_use(id));
            }
        }
        let s = s.map(|mut s| {
            s.stack_id = keep.unwrap_or_else(|| self.new_id());
            s
        });
        let id = s.as_ref().map(|s| s.stack_id).unwrap_or(0);
        if let Some(v) = self.slots_mut(inv) {
            if slot < v.len() {
                v[slot] = s;
            }
        }
        id
    }

    /// その番号の物が、どこかの枠にあるか
    fn id_in_use(&self, id: i32) -> bool {
        let has = |v: &Vec<Option<Stack>>| v.iter().flatten().any(|x| x.stack_id == id);
        has(&self.main) || has(&self.armor) || has(&self.offhand) || has(&self.ui) || self.opened.as_ref().is_some_and(has)
    }

    /// tick の境目（main.rs が送り直す枠を送ったあと）: この tick に替えた枠の覚えを忘れる
    pub fn end_tick(&mut self) {
        self.replaced.clear();
    }

    /// 持ち物に入れる（同じ物に重ね、余りを空きへ）。入らなかった分を返す。
    pub fn add(&mut self, mut s: Stack, t: &Tables) -> (Option<Stack>, Vec<usize>) {
        let max = t.max_count(s.id);
        let mut touched = vec![];
        // ホットバー → 残り の順
        for i in 0..36 {
            if s.count == 0 {
                break;
            }
            if let Some(Some(e)) = self.main.get_mut(i) {
                if e.same_kind(&s) && e.count < max {
                    let n = (max - e.count).min(s.count);
                    e.count += n;
                    s.count -= n;
                    touched.push(i);
                }
            }
        }
        for i in 0..36 {
            if s.count == 0 {
                break;
            }
            if self.main[i].is_none() {
                let n = s.count.min(max);
                let mut p = s.clone();
                p.count = n;
                s.count -= n;
                self.set(Inv::Main, i, Some(p));
                touched.push(i);
            }
        }
        (if s.count > 0 { Some(s) } else { None }, touched)
    }

    /// 持ち物（36 枠）に、あと何個入るか
    pub fn room(&self, s: &Stack, t: &Tables) -> u32 {
        let max = t.max_count(s.id).max(1) as u32;
        self.main
            .iter()
            .take(36)
            .map(|e| match e {
                None => max,
                Some(e) if e.same_kind(s) => max.saturating_sub(e.count as u32),
                Some(_) => 0,
            })
            .sum()
    }

    /// スクリプトの Container.addItem（BDS 1.26.66 で撮った: 前から順に「空き」か「重ねられる所」の最初へ入れる。重ねる所を先に探さない）
    pub fn add_first_fit(&mut self, mut s: Stack, t: &Tables) -> (Option<Stack>, Vec<usize>) {
        let max = t.max_count(s.id).max(1);
        let mut touched = vec![];
        for i in 0..36 {
            if s.count == 0 {
                break;
            }
            if let Some(e) = &mut self.main[i] {
                if e.same_kind(&s) && e.count < max {
                    let n = (max - e.count).min(s.count);
                    e.count += n;
                    s.count -= n;
                    touched.push(i);
                }
            } else {
                let mut p = s.clone();
                p.count = s.count.min(max);
                s.count -= p.count;
                self.set(Inv::Main, i, Some(p));
                touched.push(i);
            }
        }
        (if s.count > 0 { Some(s) } else { None }, touched)
    }

    /// legacy の表の鍵（左手は入れ物 34 の枠 1 で来る。中では 0 番）
    fn legacy_key(inv: Inv, slot: u8) -> (Inv, u8) {
        (inv, if inv == Inv::Offhand { 0 } else { slot })
    }

    /// legacy の取引を処理し終えた: クライアントが変えたと言ってきた枠（入れ物, 枠）の、今のサーバーの番号を覚える。
    /// BDS 1.26.70.3 で撮った（12/17。tools/gt-join-2670 の legacy）:
    ///  - 胸当てを手で使って着る（LegacyRequestID -2・枠 {6,[1]}）→ そのあと Take の出どころを「6/1 番号 -2」で指すと通る
    ///  - 一覧にあれば、取引で変わっていない枠（頭 6/0）も同じ番号で通る。一覧の無い取引の番号は通らない（49）
    ///  - 着たあと同じ物を /replaceitem しても（番号が変わらないので）通る。別の legacy の取引を挟んでも通る
    /// 前は LegacyRequestID を読み捨てていて、手で着た防具を画面から外そうとすると「前の要求 -N の Armor/1 が見つからない」で
    /// 何度でも断っていた（12/16 Earth: 2 時間半で 54 回・全部が負の偶数）。
    pub fn note_legacy(&mut self, id: i32, slots: &[(u8, u8)]) {
        if !crate::proto::packets::Legacy::is_legacy_id(id) {
            return;
        }
        for &(container, slot) in slots {
            // 自分の持ち物だけ（開いている入れ物・UI・バンドルの中は、要求の番号で足りる）
            let Some(inv) = inv_of(container).filter(|i| matches!(i, Inv::Main | Inv::Armor | Inv::Offhand)) else { continue };
            let (inv, slot) = Self::legacy_key(inv, slot);
            if slot as usize >= self.slots(inv).len() {
                continue;
            }
            let have = self.get(inv, slot as usize).map(|x| x.stack_id).unwrap_or(0);
            self.legacy.insert((inv, slot), (id, have));
        }
    }

    /// クライアントの番号（負なら前の要求で変わったもの）を、今の番号にする。
    /// 負の奇数は前の ItemStackRequest の番号（changes）、負の偶数は legacy の取引の番号（legacy）。
    fn resolve(&self, inv: Inv, s: &Slot) -> std::result::Result<i32, String> {
        if s.stack_id >= 0 {
            return Ok(s.stack_id);
        }
        if let Some(id) = self.changes.get(&s.stack_id).and_then(|m| m.get(&(inv, s.slot))).copied() {
            return Ok(id);
        }
        if let Some(&(lid, id)) = self.legacy.get(&Self::legacy_key(inv, s.slot)) {
            if lid == s.stack_id {
                // 本番で、この道が使われていることを確かめられるように（手で着た防具を外すとき。多くない）
                if inv != Inv::Main {
                    eprintln!("持ち物: legacy の番号 {} で {:?}/{} を受けた（サーバーの番号 {id}）", s.stack_id, inv, s.slot);
                }
                return Ok(id);
            }
        }
        Err(format!("前の要求 {} の {:?}/{} が見つからない", s.stack_id, inv, s.slot))
    }

    fn verify(&self, s: &Slot, t: &Tables) -> std::result::Result<Inv, String> {
        let inv = if s.container == super::bundle::CONTAINER {
            // バンドルの中（dyn = bundle_id）
            let id = s.dyn_id.ok_or("入れ物 63 に番号が無い")?;
            self.find_bundle(id).ok_or_else(|| format!("バンドル {id} が見つからない"))?;
            Inv::Bundle(id)
        } else if s.container == HORSE_EQUIP && self.horse {
            // 馬の鞍の場所（HorseEquip 27）は、馬の持ち物を開いている間はその 0 番（mobs/ride.rs）
            Inv::Opened
        } else {
            inv_of(s.container).ok_or_else(|| format!("知らない入れ物 {}", s.container))?
        };
        if inv == Inv::Opened && self.opened.is_none() {
            return Err("入れ物を開いていない".into());
        }
        // 開いている物に無い枠は断る（set は枠の外を受けない）。
        // 左手はクライアントが枠 1 で送ってくるので、ここでは見ない
        if inv == Inv::Opened && s.slot as usize >= self.slots(inv).len() {
            return Err(format!("{inv:?} に枠 {} は無い（{} 枠）", s.slot, self.slots(inv).len()));
        }
        // 馬の画面: 鞍・鎧・じゅうたんの枠は HorseEquip（27）だけ、チェストの枠は 27 以外だけで受ける（BDS 1.26.70.3 で測った 12/23）
        if inv == Inv::Opened && self.horse {
            if let Some((_, armor)) = super::mobs::ride::mount_slots(&self.opened_id) {
                if (s.slot == 0 || s.slot == 1 && armor.is_some()) != (s.container == HORSE_EQUIP) {
                    return Err(format!("{} の枠 {} を入れ物 {} で指した", self.opened_id, s.slot, s.container));
                }
            }
        }
        let want = match self.resolve(inv, s) {
            Ok(w) => w,
            Err(e) => {
                // クライアントはこの枠を、サーバーの知らない番号で覚えている。送り直すとき、いったん空を送って番号を取り直させる
                // （前はここで stale に入れず、同じ物を送り直すだけだったので、クライアントの番号が直らず何度でも断っていた）
                self.stale.borrow_mut().push((inv, s.slot as usize));
                return Err(e);
            }
        };
        let have = self.get_owned(inv, s.slot as usize, t).map(|x| x.stack_id).unwrap_or(0);
        if want != have {
            self.stale.borrow_mut().push((inv, s.slot as usize));
            return Err(format!("番号が合わない {:?}/{}: クライアント {want} サーバー {have}", inv, s.slot));
        }
        Ok(inv)
    }

    /// その枠に「新しく」入れてよい物か（画面の移動・Shift・入れ替え・ドラッグは全部ここを通る）。断ると handle_at が控えに戻すので、
    /// 手の物も枠の物も変わらない。すでに入っている物は見ない（取り出せる・残る）。
    /// 枠は、クライアントの言う入れ物の番号ではなく、実際に開いている物と場所で決める。値は BDS 1.26.70.3 で測った（12/23）。
    fn slot_ok(&self, st: &Stack, n: u8, to: Inv, slot: usize, t: &Tables) -> std::result::Result<(), String> {
        let ok = match to {
            Inv::Armor => n == 1 && armor_slot_ok(slot, st.id, t),
            Inv::Offhand => offhand_ok(st.id, t),
            // 馬の仲間: 0 番は鞍（ラマはじゅうたん）・1 番は鎧だけ（mobs/ride.rs は 0 番のほかの物を捨てるので、通すと品が消える）
            Inv::Opened if self.horse => super::mobs::ride::mount_accepts(&self.opened_id, slot, t.name(st.id)),
            Inv::Opened => super::blocks::entity::slot_accepts(&self.opened_id, slot, t.name(st.id), t),
            _ => true,
        };
        if ok {
            Ok(())
        } else {
            Err(format!("{} は {to:?}/{slot}（{}）に入らない", t.name(st.id), self.opened_id))
        }
    }

    /// 1 つの要求を処理する。失敗したら元に戻して Err。
    fn apply(
        &mut self,
        req: &Request,
        t: &Tables,
        creative: bool,
        changes: &mut Vec<Change>,
        dropped: &mut Vec<Stack>,
        st: &mut StationCtx,
        trade: Option<&crate::game::mobs::trade::OpenTrade>,
        traded: &mut Vec<(usize, u8)>,
    ) -> std::result::Result<(), String> {
        let mut pending: Vec<Stack> = vec![];
        // 作業ブロックの処理で材料を減らした（このあとの Consume は数えない。dragonfly と同じ）
        let mut special = false;
        // ビーコンに払った時の支払いの数（Consume が来なかったら減らす）
        let mut beacon_paid: Option<u8> = None;
        // 取引: 使った材料（種類・meta・数）と、求められた材料
        let mut consumed: Vec<(i16, u32, u32)> = vec![];
        let mut wanted: Vec<(i16, u32, u32)> = vec![];
        // ふつうのクラフト（作業台・石切台・パックの作業台）で作ったレシピと回数（材料をあとで確かめる）
        let mut crafted: Option<(u32, u8)> = None;
        // ふつうのクラフト（下の CraftRecipe・AutoCraft の最後の腕）。出来上がりの取り残しを持ち物へ戻す対象
        let mut plain_craft = false;
        // 機織り機で作った（取り残しは、ふつうのクラフトと同じく持ち物へ戻す）
        let mut loomed = false;
        let mut cursor_moves: Vec<(bool, Stack)> = vec![];
        let rid = req.id;
        let setc = move |inv_: &mut PlayerInventory, container: u8, inv: Inv, slot: usize, s: Option<Stack>, changes: &mut Vec<Change>| {
            let count = s.as_ref().map(|s| s.count).unwrap_or(0);
            let name = s.as_ref().and_then(super::enchant::custom_name).unwrap_or_default();
            let damage = s.as_ref().filter(|s| !s.is_empty()).map(super::enchant::damage).unwrap_or(0).clamp(0, i16::MAX as i32);
            let id = inv_.set_in(inv, slot, s, t);
            // 同じ要求の中で、あとの動きが負の番号（この要求）で指せるように
            inv_.changes.entry(rid).or_default().insert((inv, slot as u8), id);
            let dyn_id = if let Inv::Bundle(d) = inv { Some(d) } else { None };
            changes.retain(|c| !(c.container == container && c.dyn_id == dyn_id && c.slot == slot as u8));
            changes.push(Change { container, dyn_id, slot: slot as u8, count, stack_id: id, name, damage });
        };
        self.bundle_missing = false;
        for a in &req.actions {
            match a {
                Action::Take { count, src, dst } | Action::Place { count, src, dst } => {
                    let ia = self.verify(src, t)?;
                    let ib = self.verify(dst, t)?;
                    let from = self.get_owned(ia, src.slot as usize, t).ok_or("取る物が無い")?;
                    if ia == Inv::Armor && ib != Inv::Armor && !creative && bound(&from) {
                        return Err("束縛の呪いの防具は外せない".into());
                    }
                    if !(ia == ib && src.container == dst.container && src.slot == dst.slot) {
                        lock_move_ok(&from, ib, dst.container)?;
                    }
                    let to = self.get_owned(ib, dst.slot as usize, t);
                    // 同じ入れ物の中で動かすだけなら「新しく入れる」ではない（すでに中にあるシュルカーを動かせる）
                    if ia != ib || (src.slot != dst.slot && !(ib == Inv::Opened && self.opened_id == "ShulkerBox")) {
                        let have = to.as_ref().map(|x| x.count).unwrap_or(0);
                        self.slot_ok(&from, have.saturating_add(*count), ib, dst.slot as usize, t)?;
                    }
                    // karo の before（E）が出来上がりを書き換えた: クライアントの見込みの数・置き先と合わなければ動かさない（残りは handle_at が持ち物へ）
                    if src.container == cid::CREATED_OUTPUT && st.kev.as_ref().is_some_and(|k| k.rewrote) {
                        let fits = to.as_ref().is_none_or(|to| to.same_kind(&from) && to.count as u16 + *count as u16 <= t.max_count(to.id) as u16);
                        if from.count != *count || !fits {
                            continue;
                        }
                    }
                    // かまど・溶鉱炉・燻製器の出来上がりを取る（karo.beforeEvents.furnaceTake）
                    if src.container == cid::FURNACE_RESULT && dst.container != cid::FURNACE_RESULT {
                        if let Some(k) = st.kev.as_deref_mut() {
                            let mut one = from.clone();
                            one.count = (*count).min(from.count);
                            crate::script::kevents_work::furnace_take(k, t, &one)?;
                        }
                    }
                    if *count == 0 || from.count < *count {
                        return Err(format!("{} 個は取れない（{} 個ある）", count, from.count));
                    }
                    if let Some(to) = &to {
                        if !to.same_kind(&from) {
                            return Err("違う物の上に置こうとした".into());
                        }
                        if to.count as u16 + *count as u16 > t.max_count(to.id) as u16 {
                            return Err("重ねられる数を越える".into());
                        }
                    }
                    if src.container == cid::CURSOR || dst.container == cid::CURSOR {
                        let mut one = from.clone();
                        one.count = *count;
                        cursor_moves.push((dst.container == cid::CURSOR, one));
                    }
                    let mut moved = from.clone();
                    moved.count = to.as_ref().map(|x| x.count).unwrap_or(0) + count;
                    let mut rest = from.clone();
                    rest.count -= count;
                    setc(self, src.container, ia, src.slot as usize, Some(rest), changes);
                    setc(self, dst.container, ib, dst.slot as usize, Some(moved), changes);
                }
                Action::Swap { src, dst } => {
                    let ia = self.verify(src, t)?;
                    let ib = self.verify(dst, t)?;
                    let x = self.get_owned(ia, src.slot as usize, t);
                    let y = self.get_owned(ib, dst.slot as usize, t);
                    if !creative && ((ia == Inv::Armor && x.as_ref().is_some_and(bound)) || (ib == Inv::Armor && y.as_ref().is_some_and(bound))) {
                        return Err("束縛の呪いの防具は外せない".into());
                    }
                    if let Some(x) = &x {
                        lock_move_ok(x, ib, dst.container)?;
                    }
                    if let Some(y) = &y {
                        lock_move_ok(y, ia, src.container)?;
                    }
                    if ia != ib || (src.slot != dst.slot && !(ib == Inv::Opened && self.opened_id == "ShulkerBox")) {
                        if let Some(x) = &x {
                            self.slot_ok(x, x.count, ib, dst.slot as usize, t)?;
                        }
                        if let Some(y) = &y {
                            self.slot_ok(y, y.count, ia, src.slot as usize, t)?;
                        }
                    }
                    if src.container == cid::CURSOR || dst.container == cid::CURSOR {
                        let (c, o) = if src.container == cid::CURSOR { (&x, &y) } else { (&y, &x) };
                        if let Some(c) = c {
                            cursor_moves.push((false, c.clone()));
                        }
                        if let Some(o) = o {
                            cursor_moves.push((true, o.clone()));
                        }
                    }
                    setc(self, src.container, ia, src.slot as usize, y, changes);
                    setc(self, dst.container, ib, dst.slot as usize, x, changes);
                }
                Action::Drop { count, src, .. } => {
                    let ia = self.verify(src, t)?;
                    let from = self.get_owned(ia, src.slot as usize, t).ok_or("捨てる物が無い")?;
                    if lock_of(&from) != 0 {
                        return Err("固定された物は捨てられない".into());
                    }
                    if ia == Inv::Armor && !creative && bound(&from) {
                        return Err("束縛の呪いの防具は外せない".into());
                    }
                    // karo の before（E）が出来上がりを書き換えた: 出来上がりを捨てるなら、見込みの数ではなく全部
                    let count = &if src.container == cid::CREATED_OUTPUT && st.kev.as_ref().is_some_and(|k| k.rewrote) { from.count } else { *count };
                    if from.count < *count {
                        return Err("捨てる数が多い".into());
                    }
                    let mut d = from.clone();
                    d.count = *count;
                    d.stack_id = 0;
                    // karo.beforeEvents.playerItemDrop（止めたら要求ごと断る＝持ち物に戻る）
                    if let Some(k) = st.kev.as_deref_mut() {
                        let slot = (ia == Inv::Main).then_some(src.slot);
                        crate::script::kevents_work::drop_req(k, t, &d, slot)?;
                    }
                    dropped.push(d);
                    let mut rest = from;
                    rest.count -= count;
                    setc(self, src.container, ia, src.slot as usize, Some(rest), changes);
                }
                Action::Destroy { count, src } => {
                    // ビーコンの支払い: クライアントは BeaconPayment のあとに支払いの場所を Destroy(1) する（BDS 1.26.70.3。
                    // Consume は BDS が断る）。サバイバルでも通す。前は断っていて、品が減らず効果も変わらなかった（12/14）
                    let beacon_pay = st.beacon.is_some() && src.container == cid::BEACON_PAYMENT && *count == 1;
                    if !creative && !beacon_pay {
                        return Err("消せるのはクリエイティブだけ".into());
                    }
                    let ia = self.verify(src, t)?;
                    let from = self.get_owned(ia, src.slot as usize, t).ok_or("消す物が無い")?;
                    let mut rest = from;
                    rest.count = rest.count.saturating_sub(*count);
                    setc(self, src.container, ia, src.slot as usize, Some(rest), changes);
                }
                Action::Consume { count, src } => {
                    if special {
                        continue;
                    }
                    // クラフトで材料を使う
                    let ia = self.verify(src, t)?;
                    let from = self.get_owned(ia, src.slot as usize, t).ok_or("使う材料が無い")?;
                    if lock_of(&from) != 0 {
                        return Err("固定された物は材料にできない".into());
                    }
                    if from.count < *count {
                        return Err("材料が足りない".into());
                    }
                    consumed.push((from.id, from.meta, *count as u32));
                    let mut rest = from;
                    rest.count -= count;
                    setc(self, src.container, ia, src.slot as usize, Some(rest), changes);
                }
                Action::CraftCreative { creative: cid, .. } => {
                    if !creative {
                        return Err("クリエイティブではない".into());
                    }
                    let mut s = t.creative.get(cid).cloned().ok_or_else(|| format!("クリエイティブの {cid} が無い"))?;
                    s.count = t.max_count(s.id);
                    pending.push(s);
                    let s = pending.remove(0);
                    setc(self, cid::CREATED_OUTPUT, Inv::Ui, CRAFT_RESULT, Some(s), changes);
                }
                Action::CraftRecipe { recipe, times } | Action::AutoCraft { recipe, times } if trade.is_some_and(|tr| tr.find(*recipe).is_some()) => {
                    // 村人との取引（mobs/trade.rs）。番号は Offer の netId
                    let tr = trade.unwrap();
                    let o = tr.find(*recipe).unwrap();
                    let times = (*times).max(1);
                    // 同じ知らせの中で先に通った分も数える（村人の回数は、あとでまとめて進む）
                    let idx = (*recipe - crate::game::mobs::trade::NET_ID_BASE) as usize;
                    let before: i32 = traded.iter().filter(|x| x.0 == idx).map(|x| x.1 as i32).sum();
                    if o.uses + before + times as i32 > o.max_uses {
                        return Err("この取引は使い切った".into());
                    }
                    for w in std::iter::once(&o.a).chain(o.b.iter()) {
                        wanted.push((w.id, w.meta, w.count as u32 * times as u32));
                    }
                    let mut s = o.sell.clone();
                    s.count = s.count.saturating_mul(times);
                    // karo.beforeEvents.villagerTrade（止めたら断る・もらう物を書き換えられる）
                    if let Some(k) = st.kev.as_deref_mut() {
                        let inputs: Vec<Stack> = std::iter::once(&o.a)
                            .chain(o.b.iter())
                            .map(|w| {
                                let mut x = w.clone();
                                x.count = x.count.saturating_mul(times);
                                x
                            })
                            .collect();
                        if let Some(n) = crate::script::kevents_work::trade(k, t, &inputs, &s)? {
                            s = n;
                        }
                    }
                    traded.push((idx, times));
                    setc(self, cid::CREATED_OUTPUT, Inv::Ui, CRAFT_RESULT, Some(s), changes);
                }
                Action::CraftRecipe { recipe, .. } if st.kind == station::ENCHANTMENT => {
                    let input = st.kev.as_ref().and_then(|_| self.get(Inv::Ui, ui_slot::ENCHANTING_INPUT).cloned());
                    let mut s = self.enchant_table(t, creative, st, *recipe, changes, &setc)?;
                    // karo.beforeEvents.itemEnchant
                    if st.kev.is_some() {
                        let (cost, need, ench) = st.enchant.iter().position(|o| o.0 == *recipe).map(|i| (i as i32 + 1, st.enchant[i].1, st.enchant[i].2.clone())).unwrap_or_default();
                        let k = st.kev.as_deref_mut().unwrap();
                        if let Some(n) = crate::script::kevents_work::enchant(k, t, input.as_ref(), &s, &ench, cost, need)? {
                            s = n;
                        }
                    }
                    special = true;
                    pending.push(s.clone());
                    setc(self, cid::CREATED_OUTPUT, Inv::Ui, CRAFT_RESULT, Some(s), changes);
                }
                Action::CraftRecipe { recipe, .. } if st.kind == station::SMITHING_TABLE => {
                    let s = self.smithing(t, *recipe, changes, &setc)?;
                    special = true;
                    pending.push(s.clone());
                    setc(self, cid::CREATED_OUTPUT, Inv::Ui, CRAFT_RESULT, Some(s), changes);
                }
                Action::CraftRecipe { recipe, times } if t.recipes.get(recipe).is_some_and(|r| r.id.starts_with("cartography_")) => {
                    if st.kind != station::CARTOGRAPHY {
                        return Err("地図製作台を開いていない".into());
                    }
                    let kind = t.recipes[recipe].id.clone();
                    // ==== F: 地図（jfx） ここから ====
                    let clone_of = (kind == "cartography_clone").then(|| self.get(Inv::Ui, ui_slot::CARTOGRAPHY_INPUT).and_then(|m| super::maps::uuid_of(m))).flatten();
                    if let Some(id) = clone_of {
                        crate::script::kevents_maps::copy_before(&st.map_who, id, "cartography_table", (*times).max(1))?;
                    }
                    // ==== F ここまで ====
                    let out = self.cartography(t, &kind, (*times).max(1), changes, &setc)?;
                    // ==== F: 地図（jfx） ここから ====
                    if let Some(id) = clone_of {
                        crate::script::kevents_maps::copied(&st.map_who, id, "cartography_table", out.count);
                    }
                    // ==== F ここまで ====
                    special = true;
                    pending.push(out.clone());
                    setc(self, cid::CREATED_OUTPUT, Inv::Ui, CRAFT_RESULT, Some(out), changes);
                }
                Action::CraftOptional { recipe, filter } if st.kind == station::CARTOGRAPHY => {
                    // 地図製作台の名前の欄（統合版は製図台でも名前を付けられる。経験値は使わない）。
                    // 材料もあれば、その multi（写す・広げる・固定・位置）を作ってから名前を付ける
                    let name = req.filters.get(*filter as usize).cloned().unwrap_or_default();
                    let kind = t.recipes.get(recipe).map(|r| r.id.clone()).filter(|k| k.starts_with("cartography_"));
                    let has_add = self.get(Inv::Ui, ui_slot::CARTOGRAPHY_ADDITIONAL).is_some_and(|s| s.count > 0);
                    let mut out = if let (Some(kind), true) = (kind, has_add) {
                        let clone_of = (kind == "cartography_clone").then(|| self.get(Inv::Ui, ui_slot::CARTOGRAPHY_INPUT).and_then(|m| super::maps::uuid_of(m))).flatten();
                        if let Some(id) = clone_of {
                            crate::script::kevents_maps::copy_before(&st.map_who, id, "cartography_table", 1)?;
                        }
                        let out = self.cartography(t, &kind, 1, changes, &setc)?;
                        if let Some(id) = clone_of {
                            crate::script::kevents_maps::copied(&st.map_who, id, "cartography_table", out.count);
                        }
                        out
                    } else {
                        let input = self.get(Inv::Ui, ui_slot::CARTOGRAPHY_INPUT).cloned().ok_or("地図が無い")?;
                        if !matches!(t.name(input.id), "minecraft:filled_map" | "minecraft:empty_map") {
                            return Err("地図ではない".into());
                        }
                        setc(self, cid::CARTOGRAPHY_INPUT, Inv::Ui, ui_slot::CARTOGRAPHY_INPUT, None, changes);
                        let mut out = input;
                        out.stack_id = 0;
                        out
                    };
                    super::enchant::set_name(&mut out, &name);
                    special = true;
                    pending.push(out.clone());
                    setc(self, cid::CREATED_OUTPUT, Inv::Ui, CRAFT_RESULT, Some(out), changes);
                }
                Action::CraftOptional { filter, .. } => {
                    if st.kind != station::ANVIL {
                        return Err("金床を開いていない".into());
                    }
                    // 名前の欄が来なければ「名前なし」（BDS 1.26.70.3 12/26 bp/KaroUi1: 欄なしでも空の文字でも名前が消えて 1 レベル。材料があっても同じ）。
                    // 前は欄なしを「名前に触らない」と読み、付けた名前を消して元に戻す要求を「何もしていない」で断っていた
                    let name = Some(req.filters.get(*filter as usize).map_or("", |x| x.as_str()));
                    let input = self.get(Inv::Ui, ui_slot::ANVIL_INPUT).cloned().ok_or("金床に物が無い")?;
                    let material = self.get(Inv::Ui, ui_slot::ANVIL_MATERIAL).cloned();
                    let (mut out, cost, used) = super::enchant::anvil(t, &input, material.as_ref(), name, creative)?;
                    // karo.beforeEvents.anvilUse（結果・名前を書き換えられる）
                    if let Some(k) = st.kev.as_deref_mut() {
                        if let Some(n) = crate::script::kevents_work::anvil(k, t, &input, material.as_ref(), &out, name, cost)? {
                            out = n;
                        }
                    }
                    if !creative && st.level < cost {
                        return Err(format!("レベルが足りない（{cost} 要る）"));
                    }
                    if !creative {
                        st.levels_used += cost;
                    }
                    st.anvil_used = true;
                    special = true;
                    setc(self, cid::ANVIL_INPUT, Inv::Ui, ui_slot::ANVIL_INPUT, None, changes);
                    if material.is_some() {
                        let rest = material.filter(|_| used > 0).map(|mut m| {
                            m.count = m.count.saturating_sub(used);
                            m
                        });
                        setc(self, cid::ANVIL_MATERIAL, Inv::Ui, ui_slot::ANVIL_MATERIAL, rest, changes);
                    }
                    pending.push(out.clone());
                    setc(self, cid::CREATED_OUTPUT, Inv::Ui, CRAFT_RESULT, Some(out), changes);
                }
                Action::CraftGrindstone => {
                    if st.kind != station::GRINDSTONE {
                        return Err("砥石を開いていない".into());
                    }
                    let a = self.get(Inv::Ui, ui_slot::GRINDSTONE_INPUT).cloned();
                    let b = self.get(Inv::Ui, ui_slot::GRINDSTONE_ADDITIONAL).cloned();
                    let (mut out, mut xp) = super::enchant::grindstone(t, a.as_ref(), b.as_ref(), &mut super::items::Rng::new())?;
                    // karo.beforeEvents.grindstoneUse（結果・経験値を書き換えられる）
                    if let Some(k) = st.kev.as_deref_mut() {
                        if let Some(n) = crate::script::kevents_work::grindstone(k, t, a.as_ref(), b.as_ref(), &out, &mut xp)? {
                            out = n;
                        }
                    }
                    st.xp_out += xp;
                    special = true;
                    setc(self, cid::GRINDSTONE_INPUT, Inv::Ui, ui_slot::GRINDSTONE_INPUT, None, changes);
                    setc(self, cid::GRINDSTONE_ADDITIONAL, Inv::Ui, ui_slot::GRINDSTONE_ADDITIONAL, None, changes);
                    pending.push(out.clone());
                    setc(self, cid::CREATED_OUTPUT, Inv::Ui, CRAFT_RESULT, Some(out), changes);
                }
                Action::CraftRecipe { recipe, .. } if t.recipes.get(recipe).is_some_and(|r| r.id == "crafting_multi") => {
                    // 作業台の特別なレシピ（盾に旗の模様・旗の模様を写す）。材料はここで減らす
                    let out = self.crafting_multi(t, changes, &setc, &st.map_who)?;
                    special = true;
                    pending.push(out.clone());
                    setc(self, cid::CREATED_OUTPUT, Inv::Ui, CRAFT_RESULT, Some(out), changes);
                }
                Action::CraftLoom { pattern, times } => {
                    if st.kind != station::LOOM {
                        return Err("機織り機を開いていない".into());
                    }
                    // 回数は、このあとの旗の Consume の数とも同じ（大きいほう。足りるかは loom が見る）
                    let used = req.actions.iter().filter_map(|a| match a {
                        Action::Consume { count, src } if src.container == cid::LOOM_INPUT => Some(*count),
                        _ => None,
                    });
                    let n = used.chain([*times, 1]).max().unwrap_or(1);
                    let out = self.loom(t, pattern, n, changes, &setc)?;
                    special = true;
                    loomed = true;
                    pending.push(out.clone());
                    setc(self, cid::CREATED_OUTPUT, Inv::Ui, CRAFT_RESULT, Some(out), changes);
                }
                Action::CraftRecipe { recipe, times } | Action::AutoCraft { recipe, times } => {
                    let r = t.recipes.get(recipe).ok_or_else(|| format!("レシピ {recipe} が無い"))?;
                    if matches!(r.block.as_str(), "furnace" | "smoker" | "blast_furnace" | "campfire" | "soul_campfire" | "delete") {
                        return Err(format!("かまどのレシピ {} は作業台では作れない", r.id));
                    }
                    let times = (*times).max(1);
                    crafted = Some((*recipe, times));
                    plain_craft = true;
                    for o in &r.outputs {
                        let mut s = o.clone();
                        s.count = s.count.saturating_mul(times);
                        pending.push(s);
                    }
                    // シュルカーボックス・バンドルの染め直し（BDS の user_data_shapeless）: 中身を引き継ぐ
                    if pending.len() == 1 && t.user_data_recipes.contains(recipe) {
                        // 写すのは、この要求で実際に使う材料（あとに続く Consume）から。レシピ本から作ると（AutoCraft）材料は格子に並ばず
                        // 持ち物から直接減るので、格子だけを見ていた前の版では中身が消えていた（12/23）
                        let mut used: Vec<super::craft_special::Cell> = vec![];
                        for x in &req.actions {
                            if let Action::Consume { src, .. } = x {
                                let ia = self.verify(src, t)?;
                                used.extend(self.get_owned(ia, src.slot as usize, t).filter(|s| s.count > 0).map(|s| super::craft_special::bedrock_cell(28, s)));
                            }
                        }
                        // 使う材料が分からないなら作らない（中身を消さない）
                        if used.is_empty() {
                            return Err("染め直す材料が分からない".into());
                        }
                        super::craft_special::carry_user_data(t, &used, &mut pending[0]);
                    }
                    // karo.beforeEvents.playerCraft（出来上がりが 1 つのレシピ。止めたら断る・書き換えられる）
                    if let (Some(k), 1) = (st.kev.as_deref_mut(), pending.len()) {
                        if let Some(n) = crate::script::kevents_work::craft(k, t, &r.id, &pending[0])? {
                            pending[0] = n;
                        }
                    }
                    if pending.len() == 1 {
                        let s = pending.remove(0);
                        setc(self, cid::CREATED_OUTPUT, Inv::Ui, CRAFT_RESULT, Some(s), changes);
                    }
                }
                Action::Create { slot } => {
                    let s = pending.get(*slot as usize).cloned().ok_or("作った物の場所が無い")?;
                    setc(self, cid::CREATED_OUTPUT, Inv::Ui, CRAFT_RESULT, Some(s), changes);
                }
                Action::MineBlock { hotbar, stack_id, .. } => {
                    let s = Slot { container: cid::INVENTORY, dyn_id: None, slot: *hotbar as u8, stack_id: *stack_id };
                    self.verify(&s, t)?;
                }
                Action::BeaconPayment { primary, secondary } => {
                    if st.kind != station::BEACON {
                        return Err("ビーコンを開いていない（または選べない効果）".into());
                    }
                    let pay = self.get(Inv::Ui, ui_slot::BEACON_PAYMENT).cloned().ok_or("支払いの物が無い")?;
                    if !crate::game::beacon::is_payment(t.name(pay.id)) {
                        return Err("ビーコンに払えない物".into());
                    }
                    st.beacon = Some((*primary, *secondary));
                    // クライアントはこのあと支払いの場所を Consume する。来なければここで 1 つ減らす（下）
                    beacon_paid = Some(pay.count);
                }
                Action::ResultsDeprecated => {}
                Action::Other(x) => return Err(format!("まだ対応していない動き {x}")),
            }
        }
        if let Some(before) = beacon_paid {
            if let Some(pay) = self.get(Inv::Ui, ui_slot::BEACON_PAYMENT).cloned() {
                if pay.count == before {
                    let mut rest = pay;
                    rest.count -= 1;
                    setc(self, cid::BEACON_PAYMENT, Inv::Ui, ui_slot::BEACON_PAYMENT, Some(rest), changes);
                }
            }
        }
        // バンドル: 指したバンドルが最後まであるか、中身の重さ・入れられない物
        if self.bundle_missing {
            return Err("バンドルが見つからない（自分の中へは入れられない）".into());
        }
        for id in self.bundle_dirty.clone() {
            if let Some((bi, i)) = self.find_bundle(id) {
                if let Some(b) = &self.slots(bi)[i] {
                    super::bundle::check(&super::bundle::contents(b, t), t)?;
                }
            }
        }
        // クラフトなら、使った材料がレシピの材料か・数が足りるか（クリエイティブは見ない）
        let mut ingredients_ok = true;
        if let (Some((recipe, times)), false) = (crafted, creative) {
            // 実機の Consume の形を確かめるまでは記録だけ（KARO_STRICT_CRAFT=1 で断る）
            if let Err(e) = check_ingredients(t, &t.recipes[&recipe], times, &consumed) {
                ingredients_ok = false;
                // チート対策の持ち物が enforce なら断る（KARO_STRICT_CRAFT=1 でも）
                if std::env::var_os("KARO_STRICT_CRAFT").is_some() || crate::game::anticheat::items::strict_craft() {
                    eprintln!("不正: クラフトの偽装（断った）: {e}");
                    return Err(e);
                }
                eprintln!("クラフト: 材料が合わない（通した）: {e}");
            }
            // 材料を多く使った（レシピ×回数より多い Consume）。サーバーの回数とクライアントの回数がずれると、多く減って出来上がりは少なくなる（#1605 の調べ用）
            let r = &t.recipes[&recipe];
            let need: u32 = r.inputs.iter().filter(|(d, _)| !matches!(d, super::items::Descriptor::Any)).map(|(_, c)| (*c).max(1)).sum::<u32>() * times as u32;
            let got: u32 = consumed.iter().map(|c| c.2).sum();
            if got > need {
                eprintln!("クラフト: 材料が多い（{} ×{times}: {got}/{need}）: {:?}", r.id, req.actions);
            }
        }
        // 取引なら、求められた材料を使ったか（種類ごとの合計。meta はアイテムの形の違いなので見ない物もある）
        // Consume が足りない（来ない・数が違う）ときは、取引の材料の場所（UI の 4・5）に置かれた物から残りを減らす。
        // ビーコンの支払いと同じ扱い。置いてある物でも足りなければ断る
        for (id, meta, n) in &wanted {
            let any = *meta == 0 || *meta == 32767;
            let got: u32 = consumed.iter().filter(|c| c.0 == *id && (c.1 == *meta || any)).map(|c| c.2).sum();
            let mut need = n.saturating_sub(got);
            for (slot, c) in [(4usize, 47u8), (5, 48)] {
                if need == 0 {
                    break;
                }
                let Some(x) = self.get(Inv::Ui, slot).cloned() else { continue };
                if x.id != *id || (!any && x.meta != *meta) || x.count == 0 {
                    continue;
                }
                let k = need.min(x.count as u32);
                let mut rest = x;
                rest.count -= k as u8;
                need -= k;
                setc(self, c, Inv::Ui, slot, Some(rest), changes);
            }
            if need > 0 {
                return Err(format!("取引の材料が足りない（{} が {}/{n}）", t.name(*id), n - need));
            }
        }
        // ふつうのクラフトで、出来上がり（CRAFT_RESULT）が取り切られずに残った: 持ち物へ入れる（入らない分は足もと）。
        // 前は要求の終わりに黙って捨てていて、材料は Consume どおり全部減るのに出来上がりは置いた分だけになり、残りが消えた
        // （12/20 #1605: Earth で魔法石 D 1218 個を C にして、C は 87 個しか残らなかった。PocketMine は取り残しのある要求を断る
        // 「Not all of the previous created item was taken」。dragonfly は捨てる）。材料が足りていたときだけ（増やせないように）
        if (plain_craft || loomed) && !creative && ingredients_ok && !st.kev.as_ref().is_some_and(|k| k.rewrote) {
            if let Some(mut left) = self.ui[CRAFT_RESULT].take().filter(|x| !x.is_empty()) {
                eprintln!("クラフト: 出来上がりの残り {} ×{} を持ち物へ戻す（要求 {rid}: {:?}）", t.name(left.id), left.count, req.actions);
                left.stack_id = 0;
                if let (Some(mut rest), _) = self.add(left, t) {
                    // 足もとへは重ねられる数ずつ（出来上がりは 64 を越えることがある: 1 個のレシピ ×times）
                    let max = t.max_count(rest.id).max(1);
                    while rest.count > 0 {
                        let mut one = rest.clone();
                        one.count = rest.count.min(max);
                        rest.count -= one.count;
                        dropped.push(one);
                    }
                }
                self.resync = true;
            }
        }
        if let Some(c) = crafted {
            st.crafted.push(c);
        }
        st.cursor.extend(cursor_moves);
        Ok(())
    }

    /// エンチャントテーブル: 見せた候補 recipe を付ける（材料と経験値を確かめ、入力とラピスを減らす）。
    fn enchant_table(&mut self, t: &Tables, creative: bool, st: &mut StationCtx, recipe: u32, changes: &mut Vec<Change>, setc: &SetC<'_>) -> std::result::Result<Stack, String> {
        let i = st.enchant.iter().position(|o| o.0 == recipe).ok_or_else(|| format!("見せていない候補 {recipe}"))?;
        let (_, need, ench) = st.enchant[i].clone();
        if ench.is_empty() {
            return Err("空の候補".into());
        }
        let input = self.get(Inv::Ui, ui_slot::ENCHANTING_INPUT).cloned().ok_or("テーブルに物が無い")?;
        if input.count > 1 {
            return Err("1 個ずつ".into());
        }
        let cost = i as i32 + 1;
        if !creative {
            if st.level < need || st.level < cost {
                return Err(format!("レベルが足りない（{need} 要る）"));
            }
            let lapis = self.get(Inv::Ui, ui_slot::ENCHANTING_LAPIS).cloned().ok_or("ラピスが無い")?;
            if t.name(lapis.id) != "minecraft:lapis_lazuli" || (lapis.count as i32) < cost {
                return Err("ラピスが足りない".into());
            }
            let mut rest = lapis;
            rest.count -= cost as u8;
            setc(self, cid::ENCHANTING_MATERIAL, Inv::Ui, ui_slot::ENCHANTING_LAPIS, Some(rest), changes);
            st.levels_used += cost;
        }
        st.enchanted = true;
        setc(self, cid::ENCHANTING_INPUT, Inv::Ui, ui_slot::ENCHANTING_INPUT, None, changes);
        Ok(super::enchant::apply_table(t, &input, &ench))
    }

    /// 鍛冶台: ネザライトへの強化（エンチャント・名前・傷はそのまま）と装飾（tag.Trim）。
    fn smithing(&mut self, t: &Tables, recipe: u32, changes: &mut Vec<Change>, setc: &SetC<'_>) -> std::result::Result<Stack, String> {
        let r = t.recipes.get(&recipe).ok_or_else(|| format!("鍛冶台のレシピ {recipe} が無い"))?;
        if r.block != "smithing_table" {
            return Err("鍛冶台のレシピではない".into());
        }
        let base = self.get(Inv::Ui, ui_slot::SMITHING_INPUT).cloned().ok_or("強化する物が無い")?;
        let add = self.get(Inv::Ui, ui_slot::SMITHING_MATERIAL).cloned().ok_or("材料が無い")?;
        let tmpl = self.get(Inv::Ui, ui_slot::SMITHING_TEMPLATE).cloned().ok_or("型が無い")?;
        let ok = |d: &super::items::Descriptor, s: &Stack| match d {
            super::items::Descriptor::Item { name, meta } => t.name(s.id) == name && meta.is_none_or(|m| m == s.meta),
            // 装飾の型・材料・防具のタグ（前は見ていなくて、棒やネザライト強化の型でも通った。表に無い物は通す）
            super::items::Descriptor::Tag(tag) => super::bds_items::has_tag(t.name(s.id), tag).unwrap_or(true),
            _ => true,
        };
        if r.inputs.len() >= 3 && !(ok(&r.inputs[0].0, &tmpl) && ok(&r.inputs[1].0, &base) && ok(&r.inputs[2].0, &add)) {
            return Err("鍛冶台の材料が合わない".into());
        }
        let mut out = base.clone();
        out.count = 1;
        out.stack_id = 0;
        if let Some(o) = r.outputs.first() {
            // 強化: 種類だけ変える
            out.id = o.id;
            out.meta = o.meta;
        } else {
            // 装飾: 型の名前（minecraft:coast_armor_trim_smithing_template → coast）と材料（iron_ingot → iron）
            if t.info(base.id).and_then(|i| i.armour.as_ref()).is_none() {
                return Err("装飾できない物".into());
            }
            let pattern = t.name(tmpl.id).trim_start_matches("minecraft:").trim_end_matches("_armor_trim_smithing_template").to_string();
            let m = t.name(add.id).trim_start_matches("minecraft:");
            let material = match m {
                "lapis_lazuli" => "lapis",
                "amethyst_shard" => "amethyst",
                "resin_brick" => "resin",
                x => x.trim_end_matches("_ingot"),
            }
            .to_string();
            let mut tag = out.nbt.clone().unwrap_or_default();
            tag.insert("Trim", Value::Compound(Compound::new().with("Material", Value::String(material)).with("Pattern", Value::String(pattern))));
            out.nbt = Some(tag);
        }
        let dec = |s: Stack| {
            let mut s = s;
            s.count -= 1;
            Some(s)
        };
        setc(self, cid::SMITHING_INPUT, Inv::Ui, ui_slot::SMITHING_INPUT, dec(base), changes);
        setc(self, cid::SMITHING_MATERIAL, Inv::Ui, ui_slot::SMITHING_MATERIAL, dec(add), changes);
        setc(self, cid::SMITHING_TEMPLATE, Inv::Ui, ui_slot::SMITHING_TEMPLATE, dec(tmpl), changes);
        Ok(out)
    }

    /// 地図製作台（BDS の multi レシピ）。入力 12 に地図、追加 13 に材料。
    /// - 写す（clone）: 地図 + 白紙の地図 → 同じ地図 2 枚
    /// - 広げる（extend）: 地図 + 紙 → 縮尺 +1（最大 4）。map_is_scaling = 1 にして、新しい地図は開いたときに作る（BDS と同じ持ち方）
    /// - 位置を出す（upgrade）: 地図 + コンパス → map_display_players = 1
    /// - 固定する（lock）: 地図 + ガラス板 → map_is_locked = 1（地図の中身はまだ持たない）
    fn cartography(&mut self, t: &Tables, kind: &str, times: u8, changes: &mut Vec<Change>, setc: &SetC) -> std::result::Result<Stack, String> {
        let map = self.get(Inv::Ui, ui_slot::CARTOGRAPHY_INPUT).cloned().ok_or("地図が無い")?;
        let add = self.get(Inv::Ui, ui_slot::CARTOGRAPHY_ADDITIONAL).cloned().ok_or("材料が無い")?;
        let mn = t.name(map.id);
        if mn != "minecraft:filled_map" {
            return Err("描いた地図ではない".into());
        }
        let an = t.name(add.id);
        let times = times.min(map.count).min(add.count).max(1);
        let mut tag = map.nbt.clone().unwrap_or_default();
        let mut out = map.clone();
        out.stack_id = 0;
        out.count = times;
        match kind {
            "cartography_clone" => {
                if an != "minecraft:empty_map" {
                    return Err("写すには白紙の地図".into());
                }
                out.count = times.saturating_mul(2);
            }
            "cartography_extend" => {
                if an != "minecraft:paper" {
                    return Err("広げるには紙".into());
                }
                let scale = tag.int("map_scale").unwrap_or(0) as i32;
                if scale >= 4 || tag.int("map_is_locked").unwrap_or(0) != 0 {
                    return Err("これ以上広げられない".into());
                }
                tag.insert("map_scale", Value::Int(scale + 1));
                tag.insert("map_is_scaling", Value::Byte(1));
            }
            "cartography_upgrade" => {
                if an != "minecraft:compass" {
                    return Err("位置を出すにはコンパス".into());
                }
                tag.insert("map_display_players", Value::Byte(1));
            }
            "cartography_lock" => {
                if an != "minecraft:glass_pane" {
                    return Err("固定するにはガラス板".into());
                }
                tag.insert("map_is_locked", Value::Byte(1));
            }
            _ => return Err(format!("知らない地図のレシピ {kind}")),
        }
        out.nbt = (!tag.0.is_empty()).then_some(tag);
        if out.count > t.max_count(out.id) {
            return Err("重ねられる数を越える".into());
        }
        let dec = |s: Stack| {
            let mut s = s;
            s.count -= times;
            Some(s)
        };
        setc(self, cid::CARTOGRAPHY_INPUT, Inv::Ui, ui_slot::CARTOGRAPHY_INPUT, dec(map), changes);
        setc(self, cid::CARTOGRAPHY_ADDITIONAL, Inv::Ui, ui_slot::CARTOGRAPHY_ADDITIONAL, dec(add), changes);
        Ok(out)
    }

    /// 作業台の特別なレシピ（BDS の multi。どの UUID がどれかは確かめていないので、並べた物で決める）
    /// - 盾 + 旗 → 旗の色（Base）と模様（Patterns）・種類（Type）の付いた盾（模様の付いた盾には付けない）
    /// - 模様のある旗 + 同じ色の無地の旗 → 模様を写した旗（元の旗は残す）
    fn crafting_multi(&mut self, t: &Tables, changes: &mut Vec<Change>, setc: &SetC<'_>, who: &crate::script::kevents_maps::Who) -> std::result::Result<Stack, String> {
        // 作業台の場所（2×2 は 28〜31、3×3 は 32〜40）。中身の決まりは craft_special.rs（Java と同じ）
        let grid: Vec<super::craft_special::Cell> = (28..=40).filter_map(|i| self.get(Inv::Ui, i).cloned().filter(|s| s.count > 0).map(|s| super::craft_special::bedrock_cell(i, s))).collect();
        let sp = super::craft_special::find(t, &grid)?;
        // ==== F: 地図（jfx） ここから ====
        if let (Some(id), "map_clone") = (sp.map, sp.kind) {
            crate::script::kevents_maps::copy_before(who, id, "crafting_table", sp.out.count)?;
        }
        // ==== F ここまで ====
        if sp.out.count > t.max_count(sp.out.id) {
            return Err("重ねられる数を越える".into());
        }
        for c in &grid {
            if !sp.keep.contains(&c.slot) {
                let mut r = c.st.clone();
                r.count -= 1;
                setc(self, cid::CRAFTING_INPUT, Inv::Ui, c.slot, Some(r), changes);
            }
        }
        // ==== F: 地図（jfx） ここから ====
        if let (Some(id), "map_clone") = (sp.map, sp.kind) {
            crate::script::kevents_maps::copied(who, id, "crafting_table", sp.out.count);
        }
        // ==== F ここまで ====
        Ok(sp.out)
    }

    /// 機織り機: 旗 times 枚に模様を 1 つ足す（tag.Patterns: Color・Pattern。色は 15 − 羊毛の色の番号）。旗と染料を 1 枚に 1 つずつ使う。
    /// 前は回数（TimesCrafted）を読み捨てて 1 枚しか作らず、シフトクリックの要求を「16 個は取れない」で断っていた（12/24 Earth）
    fn loom(&mut self, t: &Tables, pattern: &str, times: u8, changes: &mut Vec<Change>, setc: &SetC<'_>) -> std::result::Result<Stack, String> {
        let banner = self.get(Inv::Ui, ui_slot::LOOM_INPUT).cloned().ok_or("旗が無い")?;
        if t.name(banner.id) != "minecraft:banner" {
            return Err("旗ではない".into());
        }
        let dye = self.get(Inv::Ui, ui_slot::LOOM_DYE).cloned().ok_or("染料が無い")?;
        const COLOURS: [&str; 16] = ["white", "orange", "magenta", "light_blue", "yellow", "lime", "pink", "gray", "light_gray", "cyan", "purple", "blue", "brown", "green", "red", "black"];
        let dn = t.name(dye.id).trim_start_matches("minecraft:");
        // イカスミ・骨粉・ラピスラズリ・カカオ豆は染料にならない（BDS 1.26.70.3: 機織り機の染料の場所に置けない）
        let c = COLOURS.iter().position(|c| dn == format!("{c}_dye")).ok_or("染料ではない")?;
        const PATTERNS: [&str; 42] = [
            "bs", "ts", "ls", "rs", "cs", "ms", "drs", "dls", "ss", "cr", "sc", "ld", "rud", "lud", "rd", "vh", "vhr", "hh", "hhb", "bl", "br", "tl", "tr", "bt", "tt", "bts", "tts", "mc", "mr", "bo",
            "cbo", "bri", "gra", "gru", "cre", "sku", "flo", "moj", "glb", "pig", "flw", "gus",
        ];
        if !PATTERNS.contains(&pattern) {
            return Err(format!("無い模様 {pattern}"));
        }
        // 旗の模様の物が要る模様（物は減らない）
        let need = match pattern {
            "cre" => Some("creeper_banner_pattern"),
            "sku" => Some("skull_banner_pattern"),
            "flo" => Some("flower_banner_pattern"),
            "moj" => Some("mojang_banner_pattern"),
            "bri" => Some("field_masoned_banner_pattern"),
            "cbo" => Some("bordure_indented_banner_pattern"),
            "glb" => Some("globe_banner_pattern"),
            "pig" => Some("piglin_banner_pattern"),
            "flw" => Some("flow_banner_pattern"),
            "gus" => Some("guster_banner_pattern"),
            _ => None,
        };
        if let Some(need) = need {
            let have = self.get(Inv::Ui, ui_slot::LOOM_MATERIAL).map(|m| t.name(m.id).trim_start_matches("minecraft:").to_string());
            if have.as_deref() != Some(need) {
                return Err(format!("模様 {pattern} には {need} が要る"));
            }
        }
        if banner.count < times || dye.count < times {
            return Err(format!("旗か染料が足りない（旗 {}・染料 {}・{times} 回）", banner.count, dye.count));
        }
        let mut out = banner.clone();
        out.count = times;
        out.stack_id = 0;
        let mut tag = out.nbt.clone().unwrap_or_default();
        let mut list = match tag.get("Patterns") {
            Some(Value::List(_, l)) => l.clone(),
            _ => vec![],
        };
        if list.len() >= 6 {
            return Err("模様は 6 つまで".into());
        }
        list.push(Value::Compound(Compound::new().with("Color", Value::Int(15 - c as i32)).with("Pattern", Value::String(pattern.to_string()))));
        tag.insert("Patterns", Value::List(10, list));
        out.nbt = Some(tag);
        let dec = |s: Stack| {
            let mut s = s;
            s.count -= times;
            Some(s)
        };
        setc(self, cid::LOOM_INPUT, Inv::Ui, ui_slot::LOOM_INPUT, dec(banner), changes);
        setc(self, cid::LOOM_DYE, Inv::Ui, ui_slot::LOOM_DYE, dec(dye), changes);
        Ok(out)
    }

    /// ItemStackRequest をまとめて処理する。
    /// 取引を開いていれば trade（通った取引の (番号, 回数) を返す）。
    pub fn handle(&mut self, reqs: &[Request], t: &Tables, creative: bool, trade: Option<&crate::game::mobs::trade::OpenTrade>) -> (Vec<u8>, Vec<Stack>, Vec<(usize, u8)>) {
        self.handle_at(reqs, t, creative, &mut StationCtx::default(), trade)
    }

    /// 作業ブロックの文脈つき。
    pub fn handle_at(&mut self, reqs: &[Request], t: &Tables, creative: bool, st: &mut StationCtx, trade: Option<&crate::game::mobs::trade::OpenTrade>) -> (Vec<u8>, Vec<Stack>, Vec<(usize, u8)>) {
        let mut dropped_all = vec![];
        let mut traded_all = vec![];
        let resp = crate::proto::packets::packet(148, |w| {
            w.varu32(reqs.len() as u32);
            for req in reqs {
                let backup = (self.main.clone(), self.armor.clone(), self.offhand.clone(), self.ui.clone(), self.opened.clone());
                let mut changes = vec![];
                let mut dropped = vec![];
                let before = (st.levels_used, st.xp_out, st.anvil_used, st.enchanted);
                let traded_before = traded_all.len();
                match self.apply(req, t, creative, &mut changes, &mut dropped, st, trade, &mut traded_all) {
                    Ok(()) => {
                        // karo のイベント（E）: after を出す。書き換えた出来上がりの残りは持ち物へ（入らなければ足もと）
                        if let Some(k) = st.kev.as_deref_mut() {
                            if k.rewrote {
                                if let Some(left) = self.ui[CRAFT_RESULT].take().filter(|x| !x.is_empty()) {
                                    let mut left = left;
                                    left.stack_id = 0;
                                    if let (Some(rest), _) = self.add(left, t) {
                                        dropped.push(rest);
                                    }
                                }
                            }
                            k.commit();
                        }
                        // 前の要求の番号を覚える（新しい 64 件まで。中身は apply の中で入れた）
                        self.change_order.push(req.id);
                        if self.change_order.len() > 64 {
                            // 古い要求の記録は、その枠がまだ同じ物の所だけ残す。クライアントは触っていない枠（防具など）を
                            // ずっと前の要求の番号で指してくる（12/12 実機: 64 件より前に着た胸当てを画面から外せなかった）
                            let old = self.change_order.remove(0);
                            if let Some(mut m) = self.changes.remove(&old) {
                                m.retain(|&(inv, slot), id| self.get_owned(inv, slot as usize, t).map(|x| x.stack_id) == Some(*id));
                                if !m.is_empty() {
                                    self.changes.insert(old, m);
                                    self.change_order.push(old);
                                }
                            }
                        }
                        dropped_all.extend(dropped);
                        w.u8(0).vari32(req.id);
                        // 入れ物ごとにまとめる
                        let mut by: Vec<((u8, Option<u32>), Vec<&Change>)> = vec![];
                        for c in &changes {
                            match by.iter_mut().find(|(k, _)| *k == (c.container, c.dyn_id)) {
                                Some((_, v)) => v.push(c),
                                None => by.push(((c.container, c.dyn_id), vec![c])),
                            }
                        }
                        w.bool(!by.is_empty());
                        if !by.is_empty() {
                            w.varu32(by.len() as u32);
                            for ((container, dyn_id), cs) in by {
                                w.u8(container).bool(dyn_id.is_some());
                                if let Some(d) = dyn_id {
                                    w.u32(d);
                                }
                                w.varu32(cs.len() as u32);
                                for c in cs {
                                    w.u8(c.slot).u8(c.slot).u8(c.count);
                                    w.bool(c.stack_id > 0);
                                    if c.stack_id > 0 {
                                        w.vari32(c.stack_id);
                                    }
                                    w.string(&c.name).bool(false).vari32(c.damage);
                                }
                            }
                        }
                    }
                    Err(e) => {
                        if let Some(k) = st.kev.as_deref_mut() {
                            k.discard();
                        }
                        eprintln!("持ち物: 要求 {} を断った: {e}（{:?}{}）", req.id, req.actions, if req.filters.is_empty() { String::new() } else { format!(" 文字 {:?}", req.filters) });
                        // 番号がずれたまま続けると、何をしても戻される。持ち物を丸ごと送り直してそろえる
                        self.rejected = true;
                        self.changes.remove(&req.id);
                        (self.main, self.armor, self.offhand, self.ui, self.opened) = backup;
                        (st.levels_used, st.xp_out, st.anvil_used, st.enchanted) = before;
                        traded_all.truncate(traded_before);
                        w.u8(1).vari32(req.id).bool(false);
                    }
                }
                // UI（作業台の結果など）は終わったら空にする
                self.last_created = self.ui[CRAFT_RESULT].take();
            }
        });
        (resp, dropped_all, traded_all)
    }
}

// ---- 保存（BDS の player_server_* と同じ形の NBT） ----

pub fn stack_to_nbt(s: &Stack, slot: u8, t: &Tables, blocks: &crate::data::Blocks) -> Compound {
    let mut c = Compound::new();
    c.insert("Count", Value::Byte(s.count as i8));
    c.insert("Damage", Value::Short(s.meta as i16));
    c.insert("Name", Value::String(t.name(s.id).to_string()));
    c.insert("Slot", Value::Byte(slot as i8));
    c.insert("WasPickedUp", Value::Byte(0));
    // block_placer で別のブロックを置くだけの物（mc:sesame など）には Block を付けない（BDS 1.26.70.3・#1598。items.rs の PLACER_ONLY）
    if s.block_rid != 0 && !super::items::is_placer_only(t.name(s.id)) {
        if let Some(b) = blocks.by_hash(s.block_rid) {
            let mut bc = Compound::new();
            bc.insert("name", Value::String(b.name.clone()));
            bc.insert("states", Value::Compound(b.states.clone()));
            bc.insert("version", Value::Int(b.version));
            c.insert("Block", Value::Compound(bc));
        }
    }
    if let Some(n) = &s.nbt {
        let n = if n.get(super::bundle::ID).is_some() || n.get(super::bundle::CONTENT).is_some() { super::bundle::tag_for_save(n, t, blocks) } else { n.clone() };
        c.insert("tag", Value::Compound(n));
    }
    c
}

pub fn stack_from_nbt(c: &Compound, t: &Tables) -> Option<(u8, Stack)> {
    let name = c.str("Name")?;
    let info = t.by_name(name)?;
    let block_rid = c
        .compound("Block")
        .and_then(|b| Some(crate::data::network_block_hash(b.str("name")?, &b.compound("states").cloned().unwrap_or_default())))
        // BDS は行動パックの block_placer のアイテム（作物の種など）を Block なしで保存する（12/14 Earth の bds-players で確認）。
        // 0 のままだと置けず（block_for_item が名前で探して見つからない）、KDS で手に入れた物と重ならなかった
        .unwrap_or_else(|| t.item_block(name, c.int("Damage").unwrap_or(0) as u32));
    let mut s = Stack {
        id: info.id,
        meta: c.int("Damage").unwrap_or(0) as u32,
        count: c.int("Count").unwrap_or(1).clamp(1, 255) as u8,
        block_rid,
        nbt: c.compound("tag").cloned().filter(|n| !n.0.is_empty()).and_then(|mut n| {
            // BDS の品の動的プロパティ（DynamicProperties）を karo_dp へ（item_dp.rs。12/13 Earth でバックパックの中身などが空に見えた）
            if super::item_dp::adopt(&mut n) && n.0.is_empty() {
                return None;
            }
            // バンドルの中身を中の形へ（bundle.rs）
            if n.get(super::bundle::CONTENT).is_some() || n.get(super::bundle::ID).is_some() {
                super::bundle::tag_from_save(&mut n, t);
                return (!n.0.is_empty()).then_some(n);
            }
            Some(n)
        }),
        stack_id: 0,
    };
    t.fill_made(&mut s, name);
    Some((c.int("Slot").unwrap_or(0) as u8, s))
}

fn list_of(v: &[Option<Stack>], t: &Tables, blocks: &crate::data::Blocks) -> Value {
    Value::List(10, v.iter().enumerate().map(|(i, s)| Value::Compound(s.as_ref().map(|s| stack_to_nbt(s, i as u8, t, blocks)).unwrap_or_else(|| empty_item(i as u8)))).collect())
}

fn empty_item(slot: u8) -> Compound {
    let mut c = Compound::new();
    c.insert("Count", Value::Byte(0));
    c.insert("Damage", Value::Short(0));
    c.insert("Name", Value::String(String::new()));
    c.insert("Slot", Value::Byte(slot as i8));
    c.insert("WasPickedUp", Value::Byte(0));
    c
}

impl PlayerInventory {
    /// BDS と同じ名前の項目（Inventory・Armor・Offhand・SelectedInventorySlot）。
    pub fn to_nbt(&self, c: &mut Compound, t: &Tables, blocks: &crate::data::Blocks) {
        c.insert("Inventory", list_of(&self.main, t, blocks));
        c.insert("Armor", list_of(&self.armor, t, blocks));
        c.insert("Offhand", list_of(&self.offhand, t, blocks));
        // 開いている間は opened が新しい
        let ender = if self.ender_open { self.opened.as_ref().unwrap_or(&self.ender) } else { &self.ender };
        c.insert("EnderChestInventory", list_of(ender, t, blocks));
        c.insert("SelectedInventorySlot", Value::Int(self.held_slot as i32));
    }

    pub fn from_nbt(&mut self, c: &Compound, t: &Tables) {
        let load = |k: &str, n: usize, inv: &mut PlayerInventory, which: Inv| {
            if let Some(Value::List(_, l)) = c.get(k) {
                for (i, v) in l.iter().enumerate() {
                    if let Value::Compound(e) = v {
                        if let Some((slot, s)) = stack_from_nbt(e, t) {
                            let slot = if k == "Inventory" || k == "EnderChestInventory" { slot as usize } else { i };
                            if slot < n {
                                inv.set(which, slot, Some(s));
                            }
                        }
                    }
                }
            }
        };
        load("Inventory", 36, self, Inv::Main);
        load("Armor", 4, self, Inv::Armor);
        load("Offhand", 1, self, Inv::Offhand);
        load("EnderChestInventory", 27, self, Inv::Ender);
        self.held_slot = c.int("SelectedInventorySlot").unwrap_or(0).clamp(0, 8) as u8;
    }
}

#[cfg(test)]
mod cartography_tests {
    use super::*;
    use crate::game::items::Tables;

    fn slot(container: u8, slot: u8, stack_id: i32) -> Slot {
        Slot { container, dyn_id: None, slot, stack_id }
    }

    /// 製図台: 名前の欄つきの要求（CraftRecipeOptional）で写す・名前だけ付ける。金床と取り違えて断らないこと
    #[test]
    fn cartography_optional() {
        let t = Tables::load(&crate::data::vanilla_items());
        let map = t.by_name("minecraft:filled_map").expect("地図").id;
        let empty = t.by_name("minecraft:empty_map").expect("白紙").id;
        let clone = *t.recipes.iter().find(|(_, r)| r.id == "cartography_clone").expect("写すレシピ").0;
        let tag = || Some(crate::proto::nbt::Compound::new().with("map_uuid", Value::Long(7)).with("map_name_index", Value::Int(7)));
        for (rid, with_add, want) in [(clone, true, 2u8), (0, false, 1u8), (clone, false, 1u8)] {
            let mut inv = PlayerInventory::default();
            let a = inv.set(Inv::Ui, ui_slot::CARTOGRAPHY_INPUT, Some(Stack { id: map, meta: 0, count: 1, block_rid: 0, nbt: tag(), stack_id: 0 }));
            let b = if with_add { inv.set(Inv::Ui, ui_slot::CARTOGRAPHY_ADDITIONAL, Some(Stack { id: empty, meta: 0, count: 1, block_rid: 0, nbt: None, stack_id: 0 })) } else { 0 };
            let mut st = StationCtx { kind: station::CARTOGRAPHY, ..Default::default() };
            let mut acts = vec![Action::CraftOptional { recipe: rid, filter: 0 }, Action::Consume { count: 1, src: slot(cid::CARTOGRAPHY_INPUT, 12, a) }];
            if with_add {
                acts.push(Action::Consume { count: 1, src: slot(cid::CARTOGRAPHY_ADDITIONAL, 13, b) });
            }
            acts.push(Action::Take { count: want, src: slot(cid::CREATED_OUTPUT, 50, -3), dst: slot(cid::CURSOR, 0, 0) });
            let req = Request { id: -3, actions: acts, filters: vec!["なまえ".into()] };
            let _ = inv.handle_at(&[req], &t, false, &mut st, None);
            assert!(!inv.rejected, "断られた（{rid} {with_add}）");
            let got = inv.get(Inv::Ui, 0).cloned().expect("カーソルに地図");
            assert_eq!((t.name(got.id), got.count), ("minecraft:filled_map", want));
            assert_eq!(uuid_of_test(&got), Some(7));
            assert_eq!(crate::game::enchant::custom_name(&got).as_deref(), Some("なまえ"));
            assert!(inv.get(Inv::Ui, ui_slot::CARTOGRAPHY_INPUT).is_none());
        }
    }

    /// 機織り機: シフトクリックは 1 つの要求で何枚も作る（12/24 Earth で断っていた要求と同じ形）
    #[test]
    fn loom_many() {
        let t = Tables::load(&crate::data::vanilla_items());
        let id = |n: &str| t.by_name(n).unwrap_or_else(|| panic!("{n} が無い")).id;
        let st = |n: &str, meta: u32, count: u8| Stack { id: id(n), meta, count, block_rid: 0, nbt: None, stack_id: 0 };
        // (旗, 染料, 回数, 置く数, 通るか, 残る旗, 残る染料, 出来た数)
        for (banner, dye, times, put, ok, b2, d2, made) in
            [(16u8, 16u8, 16u8, 16u8, true, 0u8, 0u8, 16u32), (16, 20, 16, 16, true, 0, 4, 16), (16, 3, 3, 3, true, 13, 0, 3), (5, 5, 1, 1, true, 4, 4, 1), (16, 16, 16, 10, true, 0, 0, 16), (16, 3, 16, 16, false, 16, 3, 0)]
        {
            let mut inv = PlayerInventory::default();
            let a = inv.set(Inv::Ui, ui_slot::LOOM_INPUT, Some(st("minecraft:banner", 0, banner)));
            let b = inv.set(Inv::Ui, ui_slot::LOOM_DYE, Some(st("minecraft:red_dye", 0, dye)));
            let mut c = StationCtx { kind: station::LOOM, ..Default::default() };
            let acts = vec![
                Action::CraftLoom { pattern: "drs".into(), times },
                Action::ResultsDeprecated,
                Action::Consume { count: times, src: slot(cid::LOOM_INPUT, ui_slot::LOOM_INPUT as u8, a) },
                Action::Consume { count: times, src: slot(cid::LOOM_DYE, ui_slot::LOOM_DYE as u8, b) },
                Action::Place { count: put, src: slot(cid::CREATED_OUTPUT, 50, -3), dst: slot(cid::COMBINED, 8, 0) },
            ];
            let (_, dropped, _) = inv.handle_at(&[Request { id: -3, actions: acts, filters: vec![] }], &t, false, &mut c, None);
            let what = format!("旗 {banner}・染料 {dye}・{times} 回・置く {put}");
            assert_eq!(!inv.rejected, ok, "{what}");
            let n = |u: usize| inv.get(Inv::Ui, u).map(|s| s.count).unwrap_or(0);
            assert_eq!((n(ui_slot::LOOM_INPUT), n(ui_slot::LOOM_DYE)), (b2, d2), "{what}");
            let got: Vec<&Stack> = inv.main.iter().flatten().collect();
            assert_eq!(got.iter().map(|s| s.count as u32).sum::<u32>(), made, "{what}");
            assert!(dropped.is_empty(), "{what}");
            for s in got {
                assert_eq!(t.name(s.id), "minecraft:banner");
                let Some(Value::List(_, l)) = s.nbt.as_ref().and_then(|n| n.get("Patterns")) else { panic!("模様が無い: {what}") };
                assert_eq!(l.len(), 1);
            }
        }
    }

    /// 持っている花火・旗の上へ、作業台で作った物を重ねる（12/25 #1640 Earth で断っていた要求と同じ形: レシピ本から 21 回・63 個を、1 個ある枠へ）。
    /// 前の版が中の情報を付けずに残した品も、読み込めば重なる
    #[test]
    fn craft_onto_same_item() {
        let t = Tables::load(&crate::data::vanilla_items());
        let id = |n: &str| t.by_name(n).unwrap_or_else(|| panic!("{n} が無い")).id;
        let st = |n: &str, meta: u32, count: u8| Stack { id: id(n), meta, count, block_rid: 0, nbt: None, stack_id: 0 };
        let find = |r: &str| *t.recipes.iter().find(|(_, x)| x.id == r).unwrap_or_else(|| panic!("{r} が無い")).0;
        // 本家で作った花火（空のリストの型は 0〜10 のどれでも同じ物）・旗
        let bds = |n: &str| match n {
            "firework_rocket" => Compound::new().with("Fireworks", Value::Compound(Compound::new().with("Flight", Value::Byte(1)).with("Explosions", Value::List(0, vec![])))),
            _ => Compound::new().with("Type", Value::Int(0)),
        };
        let saved = |n: &str, meta: i16, tag: Option<Compound>| {
            let mut c = Compound::new().with("Name", Value::String(format!("minecraft:{n}"))).with("Count", Value::Byte(1)).with("Damage", Value::Short(meta)).with("Slot", Value::Byte(5));
            if let Some(x) = tag {
                c.insert("tag", Value::Compound(x));
            }
            stack_from_nbt(&c, &t).expect("読めない").1
        };
        // (レシピ, 作る物, meta, 材料, 回数, 置く数)
        let white = [("minecraft:white_wool", 6u8), ("minecraft:stick", 1)];
        let rocket = [("minecraft:paper", 1u8), ("minecraft:gunpowder", 1)];
        for (recipe, what, meta, mats, times, put) in [("paper_sulphur_recipeId", "firework_rocket", 0i16, &rocket, 21u8, 63u8), ("minecraft:white_banner", "banner", 15, &white, 3, 3)] {
            let rid = find(recipe);
            for tag in [Some(bds(what)), None] {
                for auto in [true, false] {
                    let mut inv = PlayerInventory::default();
                    let have = inv.set(Inv::Main, 5, Some(saved(what, meta, tag.clone())));
                    let mut acts = vec![if auto { Action::AutoCraft { recipe: rid, times } } else { Action::CraftRecipe { recipe: rid, times } }, Action::ResultsDeprecated];
                    for (i, (n, k)) in mats.iter().enumerate() {
                        let need = k * times;
                        let a = inv.set(Inv::Main, 15 + i, Some(st(n, 0, need)));
                        acts.push(Action::Consume { count: need, src: slot(cid::COMBINED, 15 + i as u8, a) });
                    }
                    acts.push(Action::Place { count: put, src: slot(cid::CREATED_OUTPUT, 50, -5), dst: slot(cid::COMBINED, 5, have) });
                    let (_, dropped, _) = inv.handle_at(&[Request { id: -5, actions: acts, filters: vec![] }], &t, false, &mut StationCtx::default(), None);
                    let note = format!("{recipe} 中の情報 {} auto={auto}", tag.is_some());
                    assert!(!inv.rejected && dropped.is_empty(), "{note}");
                    let got = inv.main[5].as_ref().expect("出来上がりが無い");
                    assert_eq!((t.name(got.id), got.count, got.meta), (format!("minecraft:{what}").as_str(), put + 1, meta as u32), "{note}");
                    assert!(crate::proto::nbt::same_item_nbt(&got.nbt, &Some(bds(what))), "{note} {:?}", got.nbt);
                    assert_eq!(inv.main.iter().flatten().count(), 1, "{note}");
                }
            }
        }
    }

    /// 機織り機の動きの読み方（番号 17: 略号の文字列・回数）
    #[test]
    fn loom_action_reads_times() {
        let mut w = crate::proto::io::Writer::new();
        w.vari32(-3165).varu32(1).varu32(15).u8(17).string("drs").u8(16).varu32(0).i32(0);
        let b = w.into_inner();
        let v = read_requests_n(&mut Reader::new(&b), 1).unwrap();
        assert!(matches!(&v[0].actions[0], Action::CraftLoom { pattern, times: 16 } if pattern == "drs"));
    }

    /// 村人の取引: Consume ありは通る・Consume が無くても材料の場所の物で通る・足りなければ断って回数を数えない（12/14）
    #[test]
    fn villager_trade() {
        use crate::game::mobs::trade::{OpenTrade, Offer, NET_ID_BASE};
        let t = Tables::load(&crate::data::vanilla_items());
        let wheat = t.by_name("minecraft:wheat").expect("小麦").id;
        let emerald = t.by_name("minecraft:emerald").expect("エメラルド").id;
        let st_ = |id, count| Stack { id, meta: 0, count, block_rid: 0, nbt: None, stack_id: 0 };
        let offer = Offer { a: st_(wheat, 20), b: None, sell: st_(emerald, 1), uses: 0, max_uses: 16, tier: 0, trader_exp: 2, reward_exp: true, demand: 0, mult: 0.05, mult_b: 0.0 };
        let tr = OpenTrade { villager: 1, window: 2, offers: vec![(0, offer)], exp: 0 };
        for (put, consume, ok) in [(20u8, true, true), (20, false, true), (19, false, false), (19, true, false)] {
            let mut inv = PlayerInventory::default();
            let a = inv.set(Inv::Ui, 4, Some(st_(wheat, put)));
            let mut acts = vec![Action::CraftRecipe { recipe: NET_ID_BASE, times: 1 }];
            if consume {
                acts.push(Action::Consume { count: put, src: slot(47, 4, a) });
            }
            acts.push(Action::Take { count: 1, src: slot(cid::CREATED_OUTPUT, 50, -7), dst: slot(cid::HOTBAR, 8, 0) });
            let req = Request { id: -7, actions: acts, filters: vec![] };
            let (_, _, traded) = inv.handle_at(&[req], &t, false, &mut StationCtx::default(), Some(&tr));
            assert_eq!(!inv.rejected, ok, "{put} {consume}");
            assert_eq!(traded.len(), ok as usize);
            if ok {
                assert_eq!(inv.get(Inv::Main, 8).map(|x| (x.id, x.count)), Some((emerald, 1)));
                assert!(inv.get(Inv::Ui, 4).is_none_or(|x| x.count == 0));
            } else {
                assert_eq!(inv.get(Inv::Ui, 4).map(|x| x.count), Some(put));
                assert!(inv.get(Inv::Main, 8).is_none());
            }
        }
    }

    /// 取引の残りの回数は、1 つの知らせの中で先に通った分も数える
    #[test]
    fn villager_trade_uses_in_one_packet() {
        use crate::game::mobs::trade::{NET_ID_BASE, Offer, OpenTrade};
        let t = Tables::load(&crate::data::vanilla_items());
        let wheat = t.by_name("minecraft:wheat").expect("小麦").id;
        let emerald = t.by_name("minecraft:emerald").expect("エメラルド").id;
        let st_ = |id, count| Stack { id, meta: 0, count, block_rid: 0, nbt: None, stack_id: 0 };
        let offer = |uses| Offer { a: st_(wheat, 1), b: None, sell: st_(emerald, 1), uses, max_uses: 3, tier: 0, trader_exp: 2, reward_exp: true, demand: 0, mult: 0.05, mult_b: 0.0 };
        let tr = OpenTrade { villager: 1, window: 2, offers: vec![(0, offer(1)), (1, offer(0))], exp: 0 };
        let mut inv = PlayerInventory::default();
        let a = inv.set(Inv::Ui, 4, Some(st_(wheat, 64)));
        let req = |id: i32, k: u32, times: u8, to: u8| Request {
            id,
            actions: vec![
                Action::CraftRecipe { recipe: NET_ID_BASE + k, times },
                Action::Consume { count: times, src: slot(47, 4, a) },
                Action::Take { count: times, src: slot(cid::CREATED_OUTPUT, 50, id), dst: slot(cid::HOTBAR, to, 0) },
            ],
            filters: vec![],
        };
        // 0 番はあと 2 回。1 回・1 回は通り、3 つ目は断る。1 番は別に数える（3 回まとめては通る）
        let (_, _, traded) = inv.handle_at(&[req(-3, 0, 1, 0), req(-5, 0, 1, 1), req(-7, 0, 1, 2), req(-9, 1, 3, 3)], &t, false, &mut StationCtx::default(), Some(&tr));
        assert_eq!(traded, vec![(0, 1), (0, 1), (1, 3)]);
        assert_eq!((0..4).map(|i| inv.get(Inv::Main, i).map(|x| x.count).unwrap_or(0)).collect::<Vec<_>>(), vec![1, 1, 0, 3]);
        assert_eq!(inv.get(Inv::Ui, 4).map(|x| x.count), Some(59));
    }

    fn uuid_of_test(s: &Stack) -> Option<i64> {
        crate::game::maps::uuid_of(s)
    }
}

#[cfg(test)]
mod legacy_tests {
    use super::*;
    use crate::game::items::Tables;

    fn slot(container: u8, slot: u8, stack_id: i32) -> Slot {
        Slot { container, dyn_id: None, slot, stack_id }
    }
    fn st(id: i16, count: u8) -> Stack {
        Stack { id, meta: 0, count, block_rid: 0, nbt: None, stack_id: 0 }
    }

    /// 手で着た防具（legacy の取引）を、legacy の番号で指して外せる（BDS 1.26.70.3 と同じ。12/17）。
    /// 一覧に無い枠・別の番号は通らない。通らなかった枠は stale に入る（送り直しで空を挟む）
    #[test]
    fn legacy_id_resolves_listed_slots() {
        let t = Tables::load(&crate::data::vanilla_items());
        let chest = t.by_name("minecraft:iron_chestplate").expect("胸当て").id;
        let helm = t.by_name("minecraft:iron_helmet").expect("かぶと").id;
        let mut inv = PlayerInventory::default();
        let a = inv.set(Inv::Armor, 1, Some(st(chest, 1)));
        inv.set(Inv::Armor, 0, Some(st(helm, 1)));
        // 取引 -926 が「防具 1 と ホットバー 0 を変えた」と言ってきた
        inv.note_legacy(-926, &[(cid::ARMOR, 1), (cid::HOTBAR, 0)]);
        // Swap: カーソル（空）と胴（legacy の番号）。12/16 Earth のログと同じ形
        let take = |id: i32, sid: i32, c: u8, s: u8| Request { id, actions: vec![Action::Take { count: 1, src: slot(c, s, sid), dst: slot(cid::CURSOR, 0, 0) }], filters: vec![] };
        let _ = inv.handle(&[take(-213, -926, cid::ARMOR, 1)], &t, false, None);
        assert!(!inv.rejected, "legacy の番号で外せない");
        assert!(inv.get(Inv::Armor, 1).is_none());
        assert_eq!(inv.get(Inv::Ui, 0).map(|x| x.id), Some(chest));
        assert_ne!(a, 0);
        // 一覧に無い頭は、同じ番号では外せない（BDS は 49）
        let _ = inv.handle(&[take(-215, -926, cid::ARMOR, 0)], &t, false, None);
        assert!(std::mem::take(&mut inv.rejected));
        assert_eq!(std::mem::take(&mut *inv.stale.borrow_mut()), vec![(Inv::Armor, 0)]);
        assert_eq!(inv.get(Inv::Armor, 0).map(|x| x.id), Some(helm));
        // 番号が奇数（ItemStackRequest の番号）・0・-1 は legacy として覚えない
        inv.note_legacy(-927, &[(cid::ARMOR, 0)]);
        inv.note_legacy(0, &[(cid::ARMOR, 0)]);
        let _ = inv.handle(&[take(-217, -927, cid::ARMOR, 0)], &t, false, None);
        assert!(std::mem::take(&mut inv.rejected));
    }

    /// item_lock: slot（1）はその枠から動かせない・捨てられない。inventory（2）は持ち物の中なら動かせるが捨てられない（BDS と同じ。12/21 #1613）
    #[test]
    fn item_lock_blocks_moves() {
        let t = Tables::load(&crate::data::vanilla_items());
        let ely = t.by_name("minecraft:elytra").expect("エリトラ").id;
        let locked = |m: i8| {
            let mut x = st(ely, 1);
            x.nbt = Some(Compound::new().with("minecraft:item_lock", Value::Byte(m)));
            x
        };
        let mut inv = PlayerInventory::default();
        let a = inv.set(Inv::Armor, 1, Some(locked(1)));
        let take = |id: i32, sid: i32, c: u8, s: u8, dc: u8, ds: u8| Request { id, actions: vec![Action::Take { count: 1, src: slot(c, s, sid), dst: slot(dc, ds, 0) }], filters: vec![] };
        // slot: 胸から持ち物へ外せない
        let _ = inv.handle(&[take(-3, a, cid::ARMOR, 1, cid::INVENTORY, 9)], &t, false, None);
        assert!(std::mem::take(&mut inv.rejected), "slot の物を外せた");
        assert_eq!(inv.get(Inv::Armor, 1).map(|x| x.id), Some(ely));
        // slot: 捨てられない
        let drop = |id: i32, sid: i32| Request { id, actions: vec![Action::Drop { count: 1, src: slot(cid::ARMOR, 1, sid), randomly: false }], filters: vec![] };
        let _ = inv.handle(&[drop(-5, a)], &t, false, None);
        assert!(std::mem::take(&mut inv.rejected), "slot の物を捨てられた");
        // inventory: 持ち物の中へは動かせる
        let b = inv.set(Inv::Armor, 1, Some(locked(2)));
        let _ = inv.handle(&[take(-7, b, cid::ARMOR, 1, cid::INVENTORY, 9)], &t, false, None);
        assert!(!std::mem::take(&mut inv.rejected), "inventory の物を持ち物の中で動かせない");
        assert_eq!(inv.get(Inv::Main, 9).map(|x| x.id), Some(ely));
        // inventory: 捨てられない
        let c = inv.get(Inv::Main, 9).map(|x| x.stack_id).unwrap();
        let dropm = Request { id: -9, actions: vec![Action::Drop { count: 1, src: slot(cid::INVENTORY, 9, c), randomly: false }], filters: vec![] };
        let _ = inv.handle(&[dropm], &t, false, None);
        assert!(std::mem::take(&mut inv.rejected), "inventory の物を捨てられた");
        // ロックなしはそのまま動く
        let d = inv.set(Inv::Main, 9, Some(st(ely, 1)));
        let _ = inv.handle(&[take(-11, d, cid::INVENTORY, 9, cid::ARMOR, 1)], &t, false, None);
        assert!(!std::mem::take(&mut inv.rejected));
    }

    /// 枠の中身が変わったあとは、古い legacy の番号では通らない（番号が合わない → stale）。同じ物の入れ直しでは通る
    #[test]
    fn legacy_id_follows_slot_changes() {
        let t = Tables::load(&crate::data::vanilla_items());
        let chest = t.by_name("minecraft:iron_chestplate").expect("胸当て").id;
        let dia = t.by_name("minecraft:diamond_chestplate").expect("ダイヤ").id;
        let shield = t.by_name("minecraft:shield").expect("盾").id;
        let take = |id: i32, sid: i32, c: u8, s: u8| Request { id, actions: vec![Action::Take { count: 1, src: slot(c, s, sid), dst: slot(cid::CURSOR, 0, 0) }], filters: vec![] };
        let mut inv = PlayerInventory::default();
        inv.set(Inv::Armor, 1, Some(st(chest, 1)));
        inv.set(Inv::Offhand, 0, Some(st(shield, 1)));
        // 左手は入れ物 34 の枠 1 で来る
        inv.note_legacy(-10, &[(cid::ARMOR, 1), (cid::OFFHAND, 1)]);
        // 同じ物を入れ直す（スクリプト・/replaceitem）: 番号は変わらないので、legacy の番号のまま通る
        inv.set(Inv::Armor, 1, Some(st(chest, 1)));
        inv.set(Inv::Offhand, 0, Some(st(shield, 1)));
        let _ = inv.handle(&[take(-1, -10, cid::OFFHAND, 1)], &t, false, None);
        assert!(!inv.rejected, "左手を legacy の番号で外せない");
        assert_eq!(inv.get(Inv::Ui, 0).map(|x| x.id), Some(shield));
        // 別の物に入れ替えたら、古い legacy の番号では通らない
        inv.set(Inv::Armor, 1, Some(st(dia, 1)));
        inv.ui[0] = None;
        let _ = inv.handle(&[take(-3, -10, cid::ARMOR, 1)], &t, false, None);
        assert!(std::mem::take(&mut inv.rejected));
        assert_eq!(std::mem::take(&mut *inv.stale.borrow_mut()), vec![(Inv::Armor, 1)]);
        assert_eq!(inv.get(Inv::Armor, 1).map(|x| x.id), Some(dia));
    }

    /// 同じ物の入れ直しは番号を変えない（BDS 1.26.70.3: /replaceitem を 2 回しても同じ番号）。数・種類・NBT が違えば新しい番号
    #[test]
    fn set_keeps_id_for_identical_item() {
        let t = Tables::load(&crate::data::vanilla_items());
        let shield = t.by_name("minecraft:shield").expect("盾").id;
        let dirt = t.by_name("minecraft:dirt").expect("土").id;
        let mut inv = PlayerInventory::default();
        for (which, n) in [(Inv::Offhand, 0usize), (Inv::Armor, 1), (Inv::Main, 2)] {
            let a = inv.set(which, n, Some(st(shield, 1)));
            let b = inv.set(which, n, Some(st(shield, 1)));
            assert_eq!(a, b, "{which:?} 同じ物で番号が変わった");
            // NBT のキー順・空の compound は同じ物
            let c = inv.set(which, n, Some(Stack { nbt: Some(Compound::new()), ..st(shield, 1) }));
            assert_eq!(a, c);
            let named = Stack { nbt: Some(Compound::new().with("Damage", Value::Int(3))), ..st(shield, 1) };
            let d = inv.set(which, n, Some(named.clone()));
            assert_ne!(a, d, "{which:?} 違う物なのに番号が同じ");
            assert_eq!(inv.set(which, n, Some(named)), d);
        }
        // 消してから同じ tick のうちに同じ物を入れ直す（アドオンの鯖移動: clearAll → setItem）: 元の番号に戻る
        for (which, n) in [(Inv::Offhand, 0usize), (Inv::Armor, 1), (Inv::Main, 2)] {
            inv.end_tick();
            let a = inv.set(which, n, Some(st(shield, 1)));
            inv.end_tick();
            assert_eq!(inv.set(which, n, None), 0);
            assert_eq!(inv.set(which, n, Some(st(shield, 1))), a, "{which:?} 消して入れ直したら番号が変わった");
            // 別の物を挟んでも、tick の頭にあった物が戻れば元の番号
            assert_ne!(inv.set(which, n, Some(st(dirt, 1))), a);
            assert_eq!(inv.set(which, n, Some(st(shield, 1))), a);
            // tick をまたいだら（空がクライアントに届いているので）新しい番号
            inv.set(which, n, None);
            inv.end_tick();
            assert_ne!(inv.set(which, n, Some(st(shield, 1))), a);
        }
        // 元の番号がほかの枠で生きているときは使い回さない
        inv.end_tick();
        let a = inv.set(Inv::Main, 20, Some(st(shield, 1)));
        inv.end_tick();
        inv.set(Inv::Main, 20, None);
        inv.main[21] = Some(Stack { stack_id: a, ..st(shield, 1) });
        assert_ne!(inv.set(Inv::Main, 20, Some(st(shield, 1))), a);
        inv.end_tick();
        let a = inv.set(Inv::Main, 5, Some(st(dirt, 3)));
        assert_eq!(inv.set(Inv::Main, 5, Some(st(dirt, 3))), a);
        assert_ne!(inv.set(Inv::Main, 5, Some(st(dirt, 4))), a);
        assert_eq!(inv.set(Inv::Main, 5, None), 0);
        assert_ne!(inv.set(Inv::Main, 5, Some(st(dirt, 4))), 0);
    }

    /// クライアントへ送らない NBT（アイテムの動的プロパティ = karo_dp など）だけが違う物の入れ直しは、番号を変えない。
    /// クライアントから見ると「同じ物」なので、番号を付け直すとサーバーだけ番号が進む（スクリプトが装備の動的プロパティを
    /// 書き換えて setEquipment し直すたびにずれる）。入る物は新しい方
    #[test]
    fn set_keeps_id_when_only_server_side_nbt_differs() {
        let t = Tables::load(&crate::data::vanilla_items());
        let shield = t.by_name("minecraft:shield").expect("盾").id;
        let dp = |n: i32| Compound::new().with("karo_dp", Value::Compound(Compound::new().with("x", Value::Int(n))));
        let mut inv = PlayerInventory::default();
        for (which, n) in [(Inv::Offhand, 0usize), (Inv::Armor, 1), (Inv::Main, 2)] {
            let a = inv.set(which, n, Some(st(shield, 1)));
            // 動的プロパティが付いた・値が変わった・消えた: どれも番号は同じ
            assert_eq!(inv.set(which, n, Some(Stack { nbt: Some(dp(1)), ..st(shield, 1) })), a, "{which:?}");
            assert_eq!(inv.get(which, n).and_then(|x| x.nbt.clone()), Some(dp(1)), "入る物は新しい方");
            assert_eq!(inv.set(which, n, Some(Stack { nbt: Some(dp(2)), ..st(shield, 1) })), a);
            assert_eq!(inv.get(which, n).and_then(|x| x.nbt.clone()), Some(dp(2)));
            assert_eq!(inv.set(which, n, Some(st(shield, 1))), a);
            // 見える所（Damage）も違えば新しい番号。そこから動的プロパティだけ変えても同じ番号
            let worn = |d: i32| Stack { nbt: Some(dp(d).with("Damage", Value::Int(3))), ..st(shield, 1) };
            let b = inv.set(which, n, Some(worn(1)));
            assert_ne!(b, a, "{which:?} 見える所が違うのに番号が同じ");
            assert_eq!(inv.set(which, n, Some(worn(2))), b);
            // 消して同じ tick のうちに、動的プロパティだけ違う物を入れ直しても元の番号
            inv.end_tick();
            inv.set(which, n, None);
            assert_eq!(inv.set(which, n, Some(worn(9))), b);
        }
        // same_to_client: 数が違えば別の物・送らないキーだけの NBT は「NBT なし」と同じ
        let a = st(shield, 1);
        assert!(a.same_to_client(&Stack { nbt: Some(dp(5)), ..st(shield, 1) }));
        assert!(!a.same_to_client(&st(shield, 2)));
        assert!(!a.same_to_client(&Stack { nbt: Some(Compound::new().with("Damage", Value::Int(1))), ..st(shield, 1) }));
        assert!(a.same_to_client(&Stack { nbt: Some(Compound::new().with(crate::game::item_dp::BDS_KEY, Value::Compound(Compound::new()))), ..st(shield, 1) }));
    }
}

#[cfg(test)]
mod craft_leftover_tests {
    use super::*;
    use crate::game::items::{Descriptor, Tables};

    fn slot(container: u8, slot: u8, stack_id: i32) -> Slot {
        Slot { container, dyn_id: None, slot, stack_id }
    }

    /// 9 個 → 1 個のレシピ（鉄インゴット 9 → 鉄ブロック）
    fn nine_to_one(t: &Tables) -> (u32, i16, i16) {
        let (rid, r) = t
            .recipes
            .iter()
            .find(|(_, r)| r.outputs.len() == 1 && t.name(r.outputs[0].id) == "minecraft:iron_block" && r.inputs.iter().map(|(_, c)| (*c).max(1)).sum::<u32>() == 9)
            .expect("鉄ブロックのレシピ");
        assert!(r.inputs.iter().all(|(d, _)| matches!(d, Descriptor::Item { name, .. } if name.starts_with("minecraft:iron_ingot"))));
        let ingot = t.by_name("minecraft:iron_ingot").expect("鉄インゴット").id;
        (*rid, ingot, r.outputs[0].id)
    }

    fn total(inv: &PlayerInventory, id: i16) -> u32 {
        inv.main.iter().flatten().filter(|s| s.id == id).map(|s| s.count as u32).sum()
    }

    /// 格子の 9 枠に 64 個ずつ置いて 64 回作り、クライアントが出来上がりを 23 個しか置かなかった:
    /// 前は残りの 41 個を捨てていた（#1605）。今は持ち物へ入れる
    #[test]
    fn leftover_goes_to_inventory() {
        let t = Tables::load(&crate::data::vanilla_items());
        let (rid, ingot, block) = nine_to_one(&t);
        let mut inv = PlayerInventory::default();
        let mut acts = vec![Action::CraftRecipe { recipe: rid, times: 64 }];
        for i in 32u8..=40 {
            let id = inv.set(Inv::Ui, i as usize, Some(Stack { id: ingot, meta: 0, count: 64, block_rid: 0, nbt: None, stack_id: 0 }));
            acts.push(Action::Consume { count: 64, src: slot(cid::CRAFTING_INPUT, i, id) });
        }
        acts.push(Action::Place { count: 23, src: slot(cid::CREATED_OUTPUT, 50, -5), dst: slot(cid::HOTBAR, 0, 0) });
        let req = Request { id: -5, actions: acts, filters: vec![] };
        let (_, dropped, _) = inv.handle_at(&[req], &t, false, &mut StationCtx::default(), None);
        assert!(!inv.rejected);
        assert!(inv.resync, "送り直す");
        assert!(dropped.is_empty());
        assert_eq!(total(&inv, block), 64);
        assert!((32..=40).all(|i| inv.get(Inv::Ui, i).is_none_or(|x| x.count == 0)));
        assert!(inv.get(Inv::Ui, CRAFT_RESULT).is_none());
    }

    /// 取り切ったときは何もしない（送り直さない）
    #[test]
    fn taken_all_no_resync() {
        let t = Tables::load(&crate::data::vanilla_items());
        let (rid, ingot, block) = nine_to_one(&t);
        let mut inv = PlayerInventory::default();
        let mut acts = vec![Action::CraftRecipe { recipe: rid, times: 2 }];
        for i in 32u8..=40 {
            let id = inv.set(Inv::Ui, i as usize, Some(Stack { id: ingot, meta: 0, count: 2, block_rid: 0, nbt: None, stack_id: 0 }));
            acts.push(Action::Consume { count: 2, src: slot(cid::CRAFTING_INPUT, i, id) });
        }
        acts.push(Action::Place { count: 2, src: slot(cid::CREATED_OUTPUT, 50, -9), dst: slot(cid::HOTBAR, 3, 0) });
        let req = Request { id: -9, actions: acts, filters: vec![] };
        let _ = inv.handle_at(&[req], &t, false, &mut StationCtx::default(), None);
        assert!(!inv.rejected && !inv.resync);
        assert_eq!(total(&inv, block), 2);
    }

    /// 材料が足りない（回数だけ大きい）要求では、取り残しを持ち物へ入れない（増やせないように）
    #[test]
    fn short_ingredients_no_dupe() {
        let t = Tables::load(&crate::data::vanilla_items());
        let (rid, ingot, block) = nine_to_one(&t);
        let mut inv = PlayerInventory::default();
        let mut acts = vec![Action::CraftRecipe { recipe: rid, times: 64 }];
        for i in 32u8..=40 {
            let id = inv.set(Inv::Ui, i as usize, Some(Stack { id: ingot, meta: 0, count: 1, block_rid: 0, nbt: None, stack_id: 0 }));
            acts.push(Action::Consume { count: 1, src: slot(cid::CRAFTING_INPUT, i, id) });
        }
        acts.push(Action::Place { count: 1, src: slot(cid::CREATED_OUTPUT, 50, -11), dst: slot(cid::HOTBAR, 0, 0) });
        let req = Request { id: -11, actions: acts, filters: vec![] };
        let _ = inv.handle_at(&[req], &t, false, &mut StationCtx::default(), None);
        assert!(!inv.resync);
        assert!(total(&inv, block) <= 1);
    }
}

/// 枠に入らない物を断る・シュルカーの中のシュルカー（12/23）
#[cfg(test)]
mod slot_tests {
    use super::*;
    use crate::game::blocks::entity;

    fn t() -> Tables {
        Tables::load(&crate::data::vanilla_items())
    }
    fn mk(t: &Tables, n: &str, count: u8) -> Stack {
        Stack { id: t.by_name(&format!("minecraft:{n}")).unwrap_or_else(|| panic!("{n} が無い")).id, meta: 0, count, block_rid: 0, nbt: None, stack_id: 0 }
    }
    fn open(id: &str, n: usize) -> PlayerInventory {
        PlayerInventory { opened: Some(vec![None; n]), opened_id: id.into(), ..Default::default() }
    }
    /// 持っている物の全部（種類・数）。断られた前後で変わらないことを見る
    fn all(inv: &PlayerInventory, t: &Tables) -> Vec<(String, u8)> {
        let mut v: Vec<(String, u8)> = [&inv.main, &inv.armor, &inv.offhand, &inv.ui]
            .into_iter()
            .chain(inv.opened.iter())
            .flat_map(|x| x.iter().flatten())
            .filter(|x| !x.is_empty())
            .map(|x| (t.name(x.id).to_string(), x.count))
            .collect();
        v.sort();
        v
    }
    fn at(inv: &PlayerInventory, c: u8, s: u8) -> Slot {
        let i = inv_of(c).unwrap();
        Slot { container: c, dyn_id: None, slot: s, stack_id: inv.get(i, if i == Inv::Offhand { 0 } else { s as usize }).map(|x| x.stack_id).unwrap_or(0) }
    }
    /// 1 回送る。通ったか
    fn send(inv: &mut PlayerInventory, t: &Tables, id: i32, a: Action) -> bool {
        let (_, dropped, _) = inv.handle(&[Request { id, actions: vec![a], filters: vec![] }], t, false, None);
        assert!(dropped.is_empty());
        !std::mem::take(&mut inv.rejected)
    }
    fn place(inv: &mut PlayerInventory, t: &Tables, id: i32, n: u8, a: (u8, u8), b: (u8, u8)) -> bool {
        let (src, dst) = (at(inv, a.0, a.1), at(inv, b.0, b.1));
        send(inv, t, id, Action::Place { count: n, src, dst })
    }
    fn swap(inv: &mut PlayerInventory, t: &Tables, id: i32, a: (u8, u8), b: (u8, u8)) -> bool {
        let (src, dst) = (at(inv, a.0, a.1), at(inv, b.0, b.1));
        send(inv, t, id, Action::Swap { src, dst })
    }

    /// 入る物・入らない物（BDS 1.26.70.3 の表）。断られても全部の数が変わらない
    #[test]
    fn slots_accept_only_fitting() {
        let t = t();
        // (入れ物, 番号, 枠, 入る物, 入らない物)
        let cases: &[(&str, u8, u8, &[&str], &[&str])] = &[
            ("Furnace", cid::FURNACE_FUEL, 1, &["coal", "lava_bucket", "bucket", "oak_planks", "bamboo"], &["stone", "water_bucket", "raw_iron", "blaze_powder", "potion"]),
            ("Furnace", cid::FURNACE_INGREDIENT, 0, &["stone", "coal", "potion"], &[]),
            ("BrewingStand", cid::BREWING_RESULT, 1, &["potion", "splash_potion", "lingering_potion"], &["glass_bottle", "stone", "experience_bottle"]),
            ("BrewingStand", cid::BREWING_INPUT, 0, &["nether_wart", "blaze_powder", "redstone", "gunpowder", "dragon_breath", "turtle_helmet", "stone", "web", "slime"], &["coal", "potion", "raw_iron"]),
            ("BrewingStand", cid::BREWING_FUEL, 4, &["blaze_powder"], &["stone", "coal"]),
            ("", cid::ARMOR, 0, &["iron_helmet", "turtle_helmet", "skeleton_skull", "carved_pumpkin", "player_head"], &["stone", "iron_chestplate", "shield"]),
            ("", cid::ARMOR, 1, &["iron_chestplate", "elytra"], &["stone", "iron_helmet"]),
            ("", cid::ARMOR, 2, &["iron_leggings"], &["stone", "iron_boots", "arrow"]),
            ("", cid::ARMOR, 3, &["iron_boots"], &["stone", "iron_leggings"]),
            ("", cid::OFFHAND, 1, &["shield", "totem_of_undying", "arrow", "firework_rocket", "filled_map", "nautilus_shell"], &["stone", "iron_helmet", "coal"]),
            ("Chest", cid::LEVEL_ENTITY, 0, &["red_shulker_box", "stone"], &[]),
            // 段ボールなどアドオンの入れ物は今までどおり
            ("BlockContainer27", cid::LEVEL_ENTITY, 0, &["undyed_shulker_box", "red_shulker_box"], &[]),
        ];
        for (id, c, s, ok, ng) in cases {
            for (list, want) in [(ok, true), (ng, false)] {
                for n in *list {
                    // 番号をごまかして（7 番の入れ物として）送っても同じ
                    let cs: Vec<u8> = if inv_of(*c) == Some(Inv::Opened) { vec![*c, cid::LEVEL_ENTITY] } else { vec![*c] };
                    for c in cs {
                        let mut inv = if id.is_empty() { PlayerInventory::default() } else { open(id, 27) };
                        inv.set(Inv::Main, 0, Some(mk(&t, n, 1)));
                        let before = all(&inv, &t);
                        assert_eq!(place(&mut inv, &t, -1, 1, (cid::HOTBAR, 0), (c, *s)), want, "{id} {c}/{s} ← {n}");
                        assert_eq!(all(&inv, &t), before, "{id} {c}/{s} ← {n}: 数が変わった");
                        assert_eq!(inv.get(Inv::Main, 0).is_none(), want);
                        // 入れ替えでも同じ
                        let mut inv = if id.is_empty() { PlayerInventory::default() } else { open(id, 27) };
                        inv.set(Inv::Main, 0, Some(mk(&t, n, 1)));
                        assert_eq!(swap(&mut inv, &t, -1, (c, *s), (cid::HOTBAR, 0)), want, "入れ替え {id} {c}/{s} ← {n}");
                        assert_eq!(all(&inv, &t), before);
                    }
                }
            }
        }
        // 防具の枠は 1 個まで（カボチャ 2 個は断る）
        let mut inv = PlayerInventory::default();
        inv.set(Inv::Main, 0, Some(mk(&t, "carved_pumpkin", 3)));
        assert!(!place(&mut inv, &t, -1, 2, (cid::HOTBAR, 0), (cid::ARMOR, 0)));
        assert!(place(&mut inv, &t, -3, 1, (cid::HOTBAR, 0), (cid::ARMOR, 0)));
        assert!(!place(&mut inv, &t, -5, 1, (cid::HOTBAR, 0), (cid::ARMOR, 0)));
        assert_eq!(all(&inv, &t), vec![("minecraft:carved_pumpkin".to_string(), 1), ("minecraft:carved_pumpkin".to_string(), 2)]);
    }

    /// 馬の鞍の枠: 鞍だけ。ほかの物は断って手に残る（前は通って、閉じると品が消えた）
    #[test]
    fn horse_saddle_slot() {
        let t = t();
        for (n, want) in [("saddle", true), ("stone", false), ("diamond_horse_armor", false)] {
            let mut inv = open("minecraft:horse", 2);
            inv.horse = true;
            inv.set(Inv::Main, 0, Some(mk(&t, n, 1)));
            let src = at(&inv, cid::HOTBAR, 0);
            let ok = send(&mut inv, &t, -1, Action::Place { count: 1, src, dst: Slot { container: HORSE_EQUIP, dyn_id: None, slot: 0, stack_id: 0 } });
            assert_eq!(ok, want, "{n}");
            assert_eq!(all(&inv, &t).len(), 1);
        }
    }

    /// 開いている物に無い枠へは置けない
    #[test]
    fn slot_out_of_range_refused() {
        let t = t();
        for (id, n, horse) in [("minecraft:horse", 2, true), ("minecraft:donkey", 1, true), ("Hopper", 5, false), ("ShulkerBox", 27, false)] {
            for slot in [n as u8, 53] {
                let mut inv = open(id, n);
                inv.horse = horse;
                inv.set(Inv::Main, 0, Some(mk(&t, "stone", 5)));
                let src = at(&inv, cid::HOTBAR, 0);
                let dst = Slot { container: cid::LEVEL_ENTITY, dyn_id: None, slot, stack_id: 0 };
                assert!(!send(&mut inv, &t, -1, Action::Place { count: 5, src, dst }), "{id} {slot}");
                assert_eq!(all(&inv, &t), vec![("minecraft:stone".to_string(), 5)], "{id} {slot}");
            }
        }
    }

    /// 前から枠に入っている合わない物（12/23 より前に入れた物）は、取り出せる
    #[test]
    fn misfits_already_in_slots_can_leave() {
        let t = t();
        let mut inv = PlayerInventory::default();
        inv.set(Inv::Armor, 2, Some(mk(&t, "stone", 4)));
        inv.set(Inv::Main, 0, Some(mk(&t, "iron_leggings", 1)));
        // 合う物との入れ替えも通る
        assert!(swap(&mut inv, &t, -1, (cid::HOTBAR, 0), (cid::ARMOR, 2)));
        assert_eq!(inv.get(Inv::Main, 0).map(|x| x.count), Some(4));
        let mut inv = open("Furnace", 3);
        inv.set(Inv::Opened, 1, Some(mk(&t, "stone", 4)));
        assert!(place(&mut inv, &t, -1, 4, (cid::FURNACE_FUEL, 1), (cid::INVENTORY, 9)));
        assert_eq!(all(&inv, &t), vec![("minecraft:stone".to_string(), 4)]);
    }

    /// シュルカーへシュルカーは入らない。連打・カーソル・入れ替え・色つきでも、消えない・増えない
    #[test]
    fn shulker_into_shulker_refused() {
        let t = t();
        for n in ["undyed_shulker_box", "white_shulker_box", "red_shulker_box", "black_shulker_box"] {
            let mut inv = open("ShulkerBox", 27);
            inv.set(Inv::Main, 0, Some(mk(&t, n, 1)));
            inv.set(Inv::Opened, 0, Some(mk(&t, "stone", 5)));
            let before = all(&inv, &t);
            for i in 0..20 {
                let id = -1 - i * 2;
                let ok = match i % 4 {
                    0 => place(&mut inv, &t, id, 1, (cid::HOTBAR, 0), (cid::SHULKER, 3)),
                    1 => swap(&mut inv, &t, id, (cid::HOTBAR, 0), (cid::SHULKER, 0)),
                    2 => swap(&mut inv, &t, id, (cid::SHULKER, 0), (cid::HOTBAR, 0)),
                    _ => place(&mut inv, &t, id, 1, (cid::HOTBAR, 0), (cid::LEVEL_ENTITY, 5)),
                };
                assert!(!ok, "{n} {i} が通った");
                assert_eq!(all(&inv, &t), before);
            }
            // カーソルに持ってから
            assert!(place(&mut inv, &t, -101, 1, (cid::HOTBAR, 0), (cid::CURSOR, 0)));
            assert!(!place(&mut inv, &t, -103, 1, (cid::CURSOR, 0), (cid::SHULKER, 3)));
            assert!(!swap(&mut inv, &t, -105, (cid::CURSOR, 0), (cid::SHULKER, 0)));
            assert_eq!(all(&inv, &t), before);
            assert!(place(&mut inv, &t, -107, 1, (cid::CURSOR, 0), (cid::HOTBAR, 4)));
            // ほかの物は入る
            assert!(place(&mut inv, &t, -109, 5, (cid::SHULKER, 0), (cid::SHULKER, 1)));
            assert_eq!(all(&inv, &t), before);
        }
    }

    /// シュルカーを染めても中身が残る: 格子に並べて作る・レシピ本から作る（材料は持ち物から直接減る）の両方。
    /// 使っていない別のシュルカー（格子に置いたまま）の中身は写さない（増えない）
    #[test]
    fn dyed_shulker_keeps_items() {
        let t = t();
        let blocks = crate::data::Blocks::load();
        let full = |n: &str, item: &str| {
            let mut x = mk(&t, n, 1);
            x.nbt = Some(Compound::new().with("Items", entity::items_to_nbt(&[Some(mk(&t, item, 7))], &t, &blocks)));
            x
        };
        let inside = |x: &Stack| entity::items_from_nbt(x.nbt.as_ref().expect("中身が消えた"), 27, &t)[0].as_ref().map(|y| (t.name(y.id).to_string(), y.count));
        let lime = t.by_name("minecraft:lime_shulker_box").unwrap().id;
        let (src, dye) = (t.by_name("minecraft:undyed_shulker_box").unwrap().id, t.by_name("minecraft:lime_dye").unwrap().id);
        let rid = *t
            .user_data_recipes
            .iter()
            .find(|r| {
                // 元の色ごとに別のレシピ。無地の箱と黄緑の染料の物
                let r = &t.recipes[*r];
                let has = |id: i16| r.inputs.iter().any(|(d, _)| matches!(d, crate::game::items::Descriptor::Item { name, .. } if name.trim_end_matches(":0") == t.name(id)));
                r.outputs[0].id == lime && has(src) && has(dye)
            })
            .expect("黄緑に染めるレシピ");
        for auto in [false, true] {
            for stray in [false, true] {
                let mut inv = PlayerInventory::default();
                let (inv_src, a, b, c) = if auto { (Inv::Main, 3usize, 4usize, cid::HOTBAR) } else { (Inv::Ui, 32, 33, cid::CRAFTING_INPUT) };
                let ia = inv.set(inv_src, a, Some(full("undyed_shulker_box", "stone")));
                let ib = inv.set(inv_src, b, Some(mk(&t, "lime_dye", 1)));
                if stray {
                    inv.set(Inv::Ui, 28, Some(full("red_shulker_box", "diamond")));
                }
                let slot = |c: u8, s: usize, id: i32| Slot { container: c, dyn_id: None, slot: s as u8, stack_id: id };
                let craft = if auto { Action::AutoCraft { recipe: rid, times: 1 } } else { Action::CraftRecipe { recipe: rid, times: 1 } };
                let acts = vec![
                    craft,
                    Action::Consume { count: 1, src: slot(c, a, ia) },
                    Action::Consume { count: 1, src: slot(c, b, ib) },
                    Action::Place { count: 1, src: slot(cid::CREATED_OUTPUT, 50, -5), dst: slot(cid::HOTBAR, 0, 0) },
                ];
                let (_, dropped, _) = inv.handle_at(&[Request { id: -5, actions: acts, filters: vec![] }], &t, false, &mut StationCtx::default(), None);
                assert!(!inv.rejected && dropped.is_empty(), "auto={auto} stray={stray}");
                let got = inv.main[0].as_ref().expect("出来上がりが無い");
                assert_eq!((got.id, got.count), (lime, 1));
                assert_eq!(inside(got), Some(("minecraft:stone".into(), 7)), "auto={auto} stray={stray}");
                let left = all(&inv, &t);
                assert!(!left.iter().any(|x| x.0 == t.name(src) || x.0 == t.name(dye)), "{left:?}");
                if stray {
                    assert_eq!(inside(inv.get(Inv::Ui, 28).unwrap()), Some(("minecraft:diamond".into(), 7)));
                }
            }
        }
    }

    /// すでに中に入っているシュルカーは消えない: 保存と読み込み・持ち物の品として（壊して拾う・置き直す）・ほかの操作のあとも残り、取り出せる
    #[test]
    fn nested_shulker_survives_and_can_leave() {
        let t = t();
        let blocks = crate::data::Blocks::load();
        // 中のシュルカーには石が 7 個
        let mut inner = mk(&t, "red_shulker_box", 1);
        inner.nbt = Some(Compound::new().with("Items", entity::items_to_nbt(&[Some(mk(&t, "stone", 7))], &t, &blocks)));
        let mut items = vec![None; 27];
        items[0] = Some(inner.clone());
        items[4] = Some(mk(&t, "coal", 2));
        let inside = |v: &[Option<Stack>], i: usize| {
            let x = v[i].as_ref().expect("中のシュルカーが消えた");
            assert_eq!(t.name(x.id), "minecraft:red_shulker_box");
            let c = entity::items_from_nbt(x.nbt.as_ref().expect("中身が消えた"), 27, &t);
            assert_eq!(c[0].as_ref().map(|y| (t.name(y.id).to_string(), y.count)), Some(("minecraft:stone".into(), 7)));
        };
        // 1) ブロックの保存と読み込み（本体の入れ替えも同じ道）
        let be = Compound::new().with("Items", entity::items_to_nbt(&items, &t, &blocks));
        let v = entity::items_from_nbt(&be, 27, &t);
        inside(&v, 0);
        // 2) 壊して品になり、持ち物として保存・読み込みして、置き直す
        let mut outer = mk(&t, "undyed_shulker_box", 1);
        outer.nbt = Some(Compound::new().with("Items", entity::items_to_nbt(&v, &t, &blocks)));
        let (_, back) = stack_from_nbt(&stack_to_nbt(&outer, 3, &t, &blocks), &t).expect("品が読めない");
        let v = entity::items_from_nbt(back.nbt.as_ref().unwrap(), 27, &t);
        inside(&v, 0);
        // 3) 開いて、別の物を動かしても残る。中の別の枠へも動かせる。取り出せる（戻すのは断る）
        let mut inv = open("ShulkerBox", 27);
        for (i, x) in v.into_iter().enumerate() {
            inv.set(Inv::Opened, i, x);
        }
        assert!(place(&mut inv, &t, -1, 2, (cid::SHULKER, 4), (cid::INVENTORY, 10)));
        inside(inv.opened.as_ref().unwrap(), 0);
        assert!(place(&mut inv, &t, -3, 1, (cid::SHULKER, 0), (cid::SHULKER, 8)));
        inside(inv.opened.as_ref().unwrap(), 8);
        assert!(place(&mut inv, &t, -5, 1, (cid::SHULKER, 8), (cid::INVENTORY, 9)));
        inside(&inv.main, 9);
        assert!(!place(&mut inv, &t, -7, 1, (cid::INVENTORY, 9), (cid::SHULKER, 8)));
        inside(&inv.main, 9);
    }
}
