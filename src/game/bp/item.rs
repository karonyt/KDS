//! 行動パックのアイテムの、サーバーで動かす部品（addon_items.rs が読む）。
//! - fuel: かまどの燃料（秒）
//! - entity_placer: 使うとモブを置く（use_on があればそのブロックの上だけ）
//! - throwable + projectile: 投げると projectile_entity の独自モブ（飛び道具）が飛ぶ
//! - shooter: 引いて放すと、ammunition のアイテムの projectile_entity が飛ぶ（引いた時間で強さ）
//! - cooldown: 同じ category を使ってから duration の間は使えない
//!
//! 起動時に addon.rs の apply が set で入れる。毎回は名前で 1 回引くだけ。

use std::collections::HashMap;
use std::sync::OnceLock;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ItemX {
    pub fuel: Option<f32>,
    pub place_entity: Option<String>,
    pub place_on: Vec<String>,
    /// block_placer の use_on（クリックしたブロックがこのどれかのときだけ置く。空なら制限なし。BDS 1.26.70.3）
    pub block_on: Vec<super::block::BF>,
    pub projectile: Option<String>,
    pub throw_power: Option<f32>,
    pub ammo: Vec<String>,
    /// 左手（オフハンド）から使える弾（ammunition の use_offhand）
    pub ammo_off: Vec<String>,
    /// tick
    pub max_draw: u32,
    pub scale_by_draw: bool,
    /// shooter の charge_on_draw（クロスボウのように引いて溜めておく物。モブの charge_held_item が溜める）
    pub charge_on_draw: bool,
    /// (category, tick)
    pub cooldown: Option<(String, u32)>,
    /// digger の destroy_speeds（ブロック・速さ）と use_efficiency
    pub digger: Vec<(super::block::BF, f32)>,
    pub dig_eff: bool,
    /// enchantable の (slot, value)
    pub enchant: Option<(String, i32)>,
    /// repairable の repair_items（金床で直す材料の名前）
    pub repair: Vec<String>,
    /// damage_absorption の absorbable_causes（"all" か EntityDamageCause の snake_case）。
    /// BDS 1.26.66 で確かめた: 耐久のある防具だけ効き、受けた分を丸ごと防具の耐久で受ける（耐久なしの Earth の mc:mod_* は効かない）
    pub absorb: Vec<String>,
    /// use_modifiers の use_duration（tick）。食べ物でない物も ClickAir で使い始め・使い終わり（itemStartUse・itemCompleteUse）を出す（BDS 1.26.66 で撮った）
    pub use_ticks: Option<u32>,
    /// use_modifiers の movement_modifier（使っている間の歩く速さの倍率）。Java の人のクライアントへ渡す（java/rpack.rs）
    pub move_mod: Option<f32>,
    /// use_animation の番号（addon_items.rs の use_anim。0 = なし）。Java の人のクライアントへ渡す
    pub anim: i32,
    /// minecraft:allow_off_hand（ScriptAPI の setEquipment(Offhand) が通すか。BDS 1.26.66 で撮った）
    pub off_hand: bool,
    /// minecraft:display_name の value（ScriptAPI の localizationKey はこの文字そのもの。BDS 1.26.70.3 で測った）
    pub display_name: Option<String>,
}

/// enchantable の slot → enchant.rs の cat のビット
pub fn enchant_bits(slot: &str) -> u32 {
    use crate::game::enchant::cat::*;
    match slot {
        "sword" => SWORD,
        "axe" => AXE,
        "pickaxe" => PICKAXE,
        "shovel" => SHOVEL,
        "hoe" => HOE,
        "bow" => BOW,
        "crossbow" => CROSSBOW,
        "spear" => TRIDENT,
        "fishing_rod" => ROD,
        "armor_head" => HEAD,
        "armor_torso" => CHEST,
        "armor_legs" => LEGS,
        "armor_feet" => FEET,
        "g_armor" => ARMOUR,
        "g_digging" | "g_tool" => DIGGER,
        "flintsteel" | "shears" | "shield" | "elytra" | "carrot_stick" | "cosmetic_head" | "all" => DURABLE,
        _ => 0,
    }
}

impl ItemX {
    pub fn is_empty(&self) -> bool {
        *self == ItemX::default()
    }
}

static ITEMS: OnceLock<HashMap<String, ItemX>> = OnceLock::new();

pub fn set(m: HashMap<String, ItemX>) {
    let _ = ITEMS.set(m);
}

pub fn get(name: &str) -> Option<&'static ItemX> {
    ITEMS.get()?.get(name)
}

thread_local! {
    /// (人の runtime_id, category) → 使えるようになる tick
    static COOL: std::cell::RefCell<HashMap<(u64, String), u64>> = std::cell::RefCell::new(HashMap::new());
}

/// cooldown の間なら true
pub fn cooling(who: u64, x: &ItemX, now: u64) -> bool {
    let Some((cat, _)) = &x.cooldown else { return false };
    COOL.with(|c| c.borrow().get(&(who, cat.clone())).is_some_and(|&t| now < t))
}

pub fn start_cooldown(who: u64, x: &ItemX, now: u64) {
    if let Some((cat, d)) = &x.cooldown {
        COOL.with(|c| {
            let mut c = c.borrow_mut();
            if c.len() > 4096 {
                c.retain(|_, t| *t > now);
            }
            c.insert((who, cat.clone()), now + *d as u64);
        });
    }
}

/// digger の destroy_speeds がこのブロック（名前 full）に合えば、道具の種類（タグ minecraft:is_<種類>_item_destructible の <種類>。
/// 名前で挙げてあるだけなら空の文字列）。合わなければ None
pub fn dig_tool(x: &ItemX, full: &str) -> Option<String> {
    let (b, _) = x.digger.iter().find(|(b, _)| super::block::matches(b, full))?;
    Some(match b {
        super::block::BF::Tags(_, t) => t.iter().find_map(|x| x.strip_prefix("minecraft:is_").and_then(|r| r.strip_suffix("_item_destructible"))).unwrap_or("").to_string(),
        super::block::BF::Name(_) => String::new(),
    })
}

/// digger の速さ（ブロックの名前 full）。合わなければ None。タグは bp/block.rs の has_tag（バニラは BDS の表）
pub fn dig_speed(x: &ItemX, full: &str) -> Option<f32> {
    x.digger.iter().find(|(b, _)| super::block::matches(b, full)).map(|x| x.1)
}
