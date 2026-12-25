//! 行動パックの items/*.json → ItemRegistry（BDS 1.26.66 と同じ番号・NBT）と、サーバーで使う性質。
//!
//! 番号（BDS で確かめた）: バニラの固定の番号（版 2 の最大）の次から、パックの優先順・readdir の順に独自アイテム
//! （バニラのデータ定義アイテムを上書きしたものもその位置）→ 上書きされなかったバニラのデータ定義アイテム（バニラの順）
//! → スポーンエッグ（BDS はハッシュの順なので、ここだけ entities の readdir の順。番号は保存に使わないので困らない）。
//! 独自ブロックのアイテムは 255 - block_id。

use super::addon::{b, byte, comp, f, list_c, list_s, ns_group, s, ver, version_num, walk_json, Pack};
use crate::proto::nbt::{Compound, Value};
use crate::proto::packets::ItemEntry;
use serde_json::Value as J;
use std::collections::{HashMap, HashSet};

/// サーバーで使う性質
#[derive(Clone, Debug, Default)]
pub struct Props {
    pub max_count: u8,
    /// -1 なら耐久なし
    pub durability: i32,
    pub damage: i32,
    /// head・chest・legs・feet
    pub armour: Option<String>,
    pub protection: i32,
    /// (満腹度, 隠し満腹度の倍率, いつでも食べられる, 食べたあとに残る物)
    pub food: Option<(i32, f32, bool, Option<String>)>,
    /// 置くブロック（block_placer）
    pub block: Option<String>,
    pub fv: u64,
    /// menu_category
    pub category: Option<String>,
    pub group: String,
    pub hidden: bool,
    /// サーバーで動かす部品（燃料・置くモブ・投げる・撃つ・冷却。bp/item.rs）
    pub x: crate::game::bp::item::ItemX,
}

pub struct Registry {
    /// 全部（番号順）
    pub items: Vec<ItemEntry>,
    pub props: HashMap<String, Props>,
    pub remap: HashMap<i16, i16>,
    /// 名前 → 番号
    pub ids: HashMap<String, i16>,
    /// パックで定義されたアイテム（登録順）
    pub custom: Vec<String>,
    /// スポーンエッグ（登録順）
    pub eggs: Vec<String>,
}

fn use_anim(s: &str) -> i32 {
    match s {
        "eat" => 1,
        "drink" => 2,
        "block" => 3,
        "bow" => 4,
        "camera" => 5,
        "spear" => 6,
        "crossbow" => 9,
        "spyglass" => 10,
        "brush" => 12,
        _ => 0,
    }
}

/// 色の名前 → § の色
fn color_code(c: &str) -> String {
    let k = match c {
        "black" => "0",
        "dark_blue" => "1",
        "dark_green" => "2",
        "dark_aqua" => "3",
        "dark_red" => "4",
        "dark_purple" => "5",
        "gold" => "6",
        "gray" => "7",
        "dark_gray" => "8",
        "blue" => "9",
        "green" => "a",
        "aqua" => "b",
        "red" => "c",
        "light_purple" => "d",
        "yellow" => "e",
        "white" => "f",
        "minecoin_gold" => "g",
        "material_quartz" => "h",
        "material_iron" => "i",
        "material_netherite" => "j",
        "material_redstone" => "m",
        "material_copper" => "n",
        "material_gold" => "p",
        "material_emerald" => "q",
        "material_diamond" => "s",
        "material_lapis" => "t",
        "material_amethyst" => "u",
        "material_resin" => "v",
        _ => return String::new(),
    };
    format!("§{k}")
}

fn hex_rgb(h: &str) -> Option<[i32; 3]> {
    let h = h.trim_start_matches('#');
    if h.len() < 6 {
        return None;
    }
    let p = |i: usize| i32::from_str_radix(&h[i..i + 2], 16).ok();
    Some([p(0)?, p(2)?, p(4)?])
}

fn block_desc(x: &J) -> Compound {
    match x {
        J::String(n) => Compound::new().with("name", s(n)).with("states", Value::Compound(Compound::new())).with("tags", s("")),
        _ => Compound::new()
            .with("name", s(x["name"].as_str().unwrap_or("")))
            .with("states", Value::Compound(Compound::new()))
            .with("tags", s(x["tags"].as_str().unwrap_or(""))),
    }
}

/// 新しい形式（1.16.100 から）のアイテム → (NBT, 性質)。creative_category と creative_group は後で入れる。
pub fn convert(j: &J) -> (Compound, Props) {
    let fv = version_num(&j["format_version"]);
    let it = &j["minecraft:item"];
    let d = &it["description"];
    let c = &it["components"];
    let mc = &d["menu_category"];
    let mut p = Props {
        max_count: 64,
        durability: -1,
        fv,
        category: mc["category"].as_str().map(String::from),
        group: ns_group(mc["group"].as_str().unwrap_or("")),
        hidden: b(&mc["is_hidden_in_commands"], false),
        ..Default::default()
    };
    let mut out = Compound::new();
    // item_properties
    let mut ip = Compound::new();
    let mut allow_off_hand = false;
    let mut can_destroy = true;
    let mut damage = 0;
    let mut ench = ("none".to_string(), 0);
    let mut foil = false;
    let mut hand_equipped = false;
    let mut liquid_clipped = false;
    let mut max_stack = 64;
    let mut should_despawn = true;
    let mut stacked = false;
    let mut anim = 0;
    let mut use_ticks = 0;
    let mut hover = None;
    let mut icon = Compound::new();
    let mut tags: Vec<String> = vec![];
    let mut use_modifiers: Option<(f32, Option<f32>)> = None;
    let val = |v: Value| comp(vec![("value", v)]);
    for (k, v) in c.as_object().into_iter().flatten() {
        let k = k.as_str();
        let one = |v: &J| if v.is_object() { v["value"].clone() } else { v.clone() };
        match k {
            "minecraft:icon" => {
                match v {
                    J::String(t) => {
                        icon.insert("default", s(t));
                    }
                    _ => {
                        if let Some(t) = v["texture"].as_str() {
                            icon.insert("default", s(t));
                        }
                        for (tk, tv) in v["textures"].as_object().into_iter().flatten() {
                            if let Some(t) = tv.as_str() {
                                icon.insert(tk.clone(), s(t));
                            }
                        }
                    }
                }
            }
            "minecraft:allow_off_hand" => {
                allow_off_hand = b(&one(v), false);
                out.insert(k, val(byte(allow_off_hand)));
            }
            "minecraft:can_destroy_in_creative" => {
                can_destroy = b(&one(v), true);
                out.insert(k, val(byte(can_destroy)));
            }
            "minecraft:glint" => {
                foil = b(&one(v), false);
                out.insert(k, val(byte(foil)));
            }
            "minecraft:hand_equipped" => {
                hand_equipped = b(&one(v), false);
                out.insert(k, val(byte(hand_equipped)));
            }
            "minecraft:liquid_clipped" => {
                liquid_clipped = b(&one(v), false);
                out.insert(k, val(byte(liquid_clipped)));
            }
            "minecraft:should_despawn" => {
                should_despawn = b(&one(v), true);
                out.insert(k, val(byte(should_despawn)));
            }
            "minecraft:stacked_by_data" => {
                stacked = b(&one(v), false);
                out.insert(k, val(byte(stacked)));
            }
            "minecraft:max_stack_size" => {
                max_stack = one(v).as_i64().unwrap_or(64).clamp(1, 64) as i32;
                out.insert(k, val(Value::Byte(max_stack as i8)));
            }
            "minecraft:damage" => {
                damage = one(v).as_i64().unwrap_or(0) as i32;
                out.insert(k, val(Value::Short(damage as i16)));
            }
            "minecraft:display_name" => {
                p.x.display_name = one(v).as_str().map(String::from);
                out.insert(k, val(s(one(v).as_str().unwrap_or(""))));
            }
            "minecraft:rarity" => {
                out.insert(k, val(s(one(v).as_str().unwrap_or("common"))));
            }
            "minecraft:hover_text_color" => {
                let cn = one(v).as_str().unwrap_or("").to_string();
                hover = Some(color_code(&cn));
                out.insert(k, val(Value::String(cn)));
            }
            "minecraft:swing_duration" => {
                out.insert(k, val(Value::Float(f(&one(v), 0.3))));
            }
            "minecraft:use_animation" => {
                let a = one(v).as_str().unwrap_or("").to_string();
                anim = use_anim(&a);
                out.insert(k, val(Value::String(a)));
            }
            "minecraft:use_duration" => {
                // 古い形式（1.20.50 より前）。use_modifiers として送る
                if use_modifiers.is_none() {
                    use_modifiers = Some((f(&one(v), 0.0), None));
                }
            }
            "minecraft:use_modifiers" if fv >= ver(1, 20, 50) => {
                use_modifiers = Some((f(&v["use_duration"], 0.0), v["movement_modifier"].as_f64().map(|x| x as f32)));
            }
            "minecraft:enchantable" => {
                ench = (v["slot"].as_str().unwrap_or("none").to_string(), v["value"].as_i64().unwrap_or(0) as i32);
                p.x.enchant = Some(ench.clone());
                out.insert(k, comp(vec![("slot", s(&ench.0)), ("value", Value::Byte(ench.1 as i8))]));
            }
            "minecraft:durability" => {
                let dc = &v["damage_chance"];
                let max = v["max_durability"].as_i64().unwrap_or(0) as i32;
                p.durability = max;
                out.insert(
                    k,
                    comp(vec![
                        ("damage_chance", comp(vec![("max", Value::Int(dc["max"].as_i64().unwrap_or(100) as i32)), ("min", Value::Int(dc["min"].as_i64().unwrap_or(100) as i32))])),
                        ("max_durability", Value::Int(max)),
                    ]),
                );
            }
            "minecraft:food" if fv >= ver(1, 20, 30) => {
                let conv = v["using_converts_to"].as_str().map(String::from);
                let nut = v["nutrition"].as_i64().unwrap_or(0) as i32;
                let sat = f(&v["saturation_modifier"], 0.6);
                let always = b(&v["can_always_eat"], false);
                p.food = Some((nut, sat, always, conv.clone()));
                out.insert(
                    k,
                    comp(vec![
                        ("can_always_eat", byte(always)),
                        ("nutrition", Value::Int(nut)),
                        ("saturation_modifier", Value::Float(sat)),
                        ("using_converts_to", Value::Compound(conv.map(|n| Compound::new().with("name", Value::String(n))).unwrap_or_default())),
                    ]),
                );
            }
            "minecraft:fuel" => {
                p.x.fuel = Some(f(&v["duration"], 0.0));
                out.insert(k, comp(vec![("duration", Value::Float(f(&v["duration"], 0.0)))]));
            }
            "minecraft:cooldown" => {
                p.x.cooldown = Some((v["category"].as_str().unwrap_or("").to_string(), (f(&v["duration"], 0.0) * 20.0) as u32));
                out.insert(
                    k,
                    comp(vec![
                        ("category", s(v["category"].as_str().unwrap_or(""))),
                        ("duration", Value::Float(f(&v["duration"], 0.0))),
                        ("type", s(v["type"].as_str().unwrap_or("use"))),
                    ]),
                );
            }
            "minecraft:interact_button" => {
                let t = match v {
                    J::String(t) => t.clone(),
                    _ => "action.interact.use".to_string(),
                };
                if !matches!(v, J::Bool(false)) {
                    out.insert(k, comp(vec![("interact_text", Value::String(t)), ("requires_interact", byte(true))]));
                }
            }
            "minecraft:wearable" => {
                let slot = v["slot"].as_str().unwrap_or("").to_string();
                let prot = v["protection"].as_i64().unwrap_or(0) as i32;
                p.armour = match slot.as_str() {
                    "slot.armor.head" => Some("head".into()),
                    "slot.armor.chest" => Some("chest".into()),
                    "slot.armor.legs" => Some("legs".into()),
                    "slot.armor.feet" => Some("feet".into()),
                    _ => None,
                };
                p.protection = prot;
                out.insert(
                    k,
                    comp(vec![("hides_player_location", byte(b(&v["hides_player_location"], false))), ("protection", Value::Int(prot)), ("slot", Value::String(slot))]),
                );
            }
            // 1.20.30 では送られず、1.21.50 では送られた（間の版は確かめていない。1.20.50 で区切る）
            "minecraft:tags" if fv >= ver(1, 20, 50) => {
                tags = v["tags"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
                out.insert(k, comp(vec![("tags", list_s(tags.clone()))]));
            }
            "minecraft:digger" => {
                use crate::game::bp::block::{full, tags_expr, BF};
                p.x.dig_eff = b(&v["use_efficiency"], false);
                p.x.digger = v["destroy_speeds"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|x| {
                        let bl = &x["block"];
                        let k = match bl.as_str() {
                            Some(n) => BF::Name(full(n)),
                            None => bl["name"].as_str().map(|n| BF::Name(full(n))).or_else(|| bl["tags"].as_str().map(tags_expr))?,
                        };
                        Some((k, x["speed"].as_f64().unwrap_or(1.0) as f32))
                    })
                    .collect();
                let sp = v["destroy_speeds"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|x| Compound::new().with("block", Value::Compound(block_desc(&x["block"]))).with("speed", Value::Int(x["speed"].as_i64().unwrap_or(1) as i32)))
                    .collect();
                out.insert(k, comp(vec![("destroy_speeds", list_c(sp)), ("use_efficiency", byte(b(&v["use_efficiency"], false)))]));
            }
            "minecraft:block_placer" => {
                let blk = v["block"].as_str().or_else(|| v["block"]["name"].as_str()).unwrap_or("").to_string();
                p.block = Some(blk.clone());
                p.x.block_on = v["use_on"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|x| match x {
                        serde_json::Value::String(n) => Some(crate::game::bp::block::BF::Name(crate::game::bp::block::full(n))),
                        _ => x["name"].as_str().map(|n| crate::game::bp::block::BF::Name(crate::game::bp::block::full(n))).or_else(|| x["tags"].as_str().map(crate::game::bp::block::tags_expr)),
                    })
                    .collect();
                let on = v["use_on"].as_array().into_iter().flatten().map(block_desc).collect();
                out.insert(
                    k,
                    comp(vec![
                        ("alignedPlacement", byte(b(&v["aligned_placement"], false))),
                        ("block", Value::String(blk)),
                        ("canUseBlockAsIcon", byte(false)),
                        ("replaceBlockItem", byte(b(&v["replace_block_item"], false))),
                        ("use_on", list_c(on)),
                    ]),
                );
                out.insert("minecraft:publisher_on_use_on", comp(vec![("autoSucceedOnClient", byte(false))]));
            }
            "minecraft:entity_placer" => {
                p.x.place_entity = v["entity"].as_str().map(String::from);
                p.x.place_on = v["use_on"].as_array().into_iter().flatten().filter_map(|x| x.as_str().or_else(|| x["name"].as_str())).map(crate::game::bp::entity::item_name).collect();
                let on = |key: &str| list_c(v[key].as_array().into_iter().flatten().map(block_desc).collect());
                out.insert(
                    k,
                    comp(vec![("dispense_on", on("dispense_on")), ("entity", s(&format!("{}<>", v["entity"].as_str().unwrap_or("")))), ("use_on", on("use_on"))]),
                );
                out.insert("minecraft:publisher_on_use_on", comp(vec![("autoSucceedOnClient", byte(false))]));
            }
            "minecraft:shooter" => {
                p.x.ammo = v["ammunition"].as_array().into_iter().flatten().filter_map(|a| a["item"].as_str().or_else(|| a["item"]["name"].as_str())).map(crate::game::bp::entity::item_name).collect();
                p.x.ammo_off = v["ammunition"].as_array().into_iter().flatten().filter(|a| a["use_offhand"].as_bool() == Some(true)).filter_map(|a| a["item"].as_str().or_else(|| a["item"]["name"].as_str())).map(crate::game::bp::entity::item_name).collect();
                p.x.max_draw = (f(&v["max_draw_duration"], 0.0) * 20.0) as u32;
                p.x.scale_by_draw = b(&v["scale_power_by_draw_duration"], false);
                p.x.charge_on_draw = b(&v["charge_on_draw"], false);
                let am = v["ammunition"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|a| {
                        Compound::new()
                            .with("item", comp(vec![("name", s(a["item"].as_str().or_else(|| a["item"]["name"].as_str()).unwrap_or("")))]))
                            .with("search_inventory", byte(b(&a["search_inventory"], false)))
                            .with("use_in_creative", byte(b(&a["use_in_creative"], false)))
                            .with("use_offhand", byte(b(&a["use_offhand"], false)))
                    })
                    .collect();
                out.insert(
                    k,
                    comp(vec![
                        ("ammunition", list_c(am)),
                        ("charge_on_draw", byte(b(&v["charge_on_draw"], false))),
                        ("max_draw_duration", Value::Float(f(&v["max_draw_duration"], 0.0))),
                        ("scale_power_by_draw_duration", byte(b(&v["scale_power_by_draw_duration"], false))),
                    ]),
                );
            }
            "minecraft:projectile" => {
                p.x.projectile = v["projectile_entity"].as_str().filter(|x| !x.is_empty()).map(String::from);
                out.insert(
                    k,
                    comp(vec![
                        ("minimum_critical_power", Value::Float(f(&v["minimum_critical_power"], 0.0))),
                        ("projectile_entity", s(&format!("{}<>", v["projectile_entity"].as_str().unwrap_or("")))),
                    ]),
                );
            }
            "minecraft:throwable" => {
                p.x.throw_power = Some(f(&v["max_launch_power"], 1.0) * f(&v["launch_power_scale"], 1.0));
                out.insert(
                    k,
                    comp(vec![
                        ("do_swing_animation", byte(b(&v["do_swing_animation"], false))),
                        ("launch_power_scale", Value::Float(f(&v["launch_power_scale"], 1.0))),
                        ("max_draw_duration", Value::Float(f(&v["max_draw_duration"], 0.0))),
                        ("max_launch_power", Value::Float(f(&v["max_launch_power"], 1.0))),
                        ("min_draw_duration", Value::Float(f(&v["min_draw_duration"], 0.0))),
                        ("scale_power_by_draw_duration", byte(b(&v["scale_power_by_draw_duration"], false))),
                    ]),
                );
            }
            "minecraft:record" => {
                out.insert(
                    k,
                    comp(vec![
                        ("comparator_signal", Value::Int(v["comparator_signal"].as_i64().unwrap_or(1) as i32)),
                        ("duration", Value::Float(f(&v["duration"], 0.0))),
                        ("sound_event", s(v["sound_event"].as_str().unwrap_or(""))),
                    ]),
                );
            }
            "minecraft:damage_absorption" => {
                p.x.absorb = v["absorbable_causes"].as_array().into_iter().flatten().filter_map(|x| x.as_str()).map(|x| x.to_ascii_lowercase()).collect();
            }
            "minecraft:repairable" => {
                p.x.repair = v["repair_items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .flat_map(|r| r["items"].as_array().into_iter().flatten().filter_map(|x| x.as_str().or_else(|| x["name"].as_str())).map(crate::game::bp::block::full))
                    .collect();
                let ri = v["repair_items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|r| {
                        let items = r["items"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .map(|x| Compound::new().with("name", s(x.as_str().or_else(|| x["name"].as_str()).unwrap_or(""))))
                            .collect();
                        Compound::new().with("items", list_c(items)).with("repair_amount", Value::Float(f(&r["repair_amount"], 0.0)))
                    })
                    .collect();
                out.insert(k, comp(vec![("repair_items", list_c(ri))]));
            }
            "minecraft:dyeable" => {
                let rgb = v["default_color"].as_str().and_then(hex_rgb).unwrap_or([0, 0, 0]);
                out.insert(k, comp(vec![("default_color", Value::List(3, rgb.iter().map(|x| Value::Int(*x)).collect()))]));
            }
            "minecraft:compostable" => {
                out.insert(k, comp(vec![("composting_chance", Value::Byte(v["composting_chance"].as_i64().unwrap_or(0) as i8))]));
            }
            // 送らないもの（BDS も送らない）: 独自コンポーネントなど
            _ => {}
        }
    }
    if let Some((dur, mm)) = use_modifiers {
        p.x.use_ticks = Some((dur * 20.0).round().max(0.0) as u32);
        p.x.move_mod = mm;
    }
    p.x.anim = anim;
    if let Some((dur, mm)) = use_modifiers {
        use_ticks = (dur * 20.0).round() as i32;
        let mut um = Compound::new().with("emit_vibrations", byte(true));
        if let Some(m) = mm {
            um.insert("movement_modifier", Value::Float(m));
        }
        um.insert("start_using", s("always"));
        um.insert("use_duration", Value::Float(dur));
        out.insert("minecraft:use_modifiers", Value::Compound(um));
    }
    // 耐久のあるものは max_stack_size を書かなければ 1（BDS で 51 個確かめた）
    if p.durability >= 0 && c.get("minecraft:max_stack_size").is_none() {
        max_stack = 1;
    }
    p.x.off_hand = allow_off_hand;
    ip.insert("allow_off_hand", byte(allow_off_hand));
    ip.insert("can_destroy_in_creative", byte(can_destroy));
    if !can_destroy {
        if let Some(n) = j["minecraft:item"]["description"]["identifier"].as_str() {
            NO_CREATIVE_BREAK.lock().unwrap().get_or_insert_with(Default::default).insert(n.to_string());
        }
    }
    ip.insert("creative_category", Value::Int(0));
    ip.insert("creative_group", s(&p.group));
    ip.insert("damage", Value::Int(damage));
    ip.insert("enchantable_slot", Value::String(ench.0));
    ip.insert("enchantable_value", Value::Int(ench.1));
    ip.insert("foil", byte(foil));
    ip.insert("frame_count", Value::Int(1));
    ip.insert("hand_equipped", byte(hand_equipped));
    ip.insert("hidden_in_commands", Value::Byte(if p.hidden { 1 } else { 2 }));
    if let Some(h) = hover {
        ip.insert("hover_text_color", Value::String(h));
    }
    ip.insert("liquid_clipped", byte(liquid_clipped));
    ip.insert("max_stack_size", Value::Int(max_stack));
    ip.insert("minecraft:icon", comp(vec![("textures", Value::Compound(icon))]));
    ip.insert("mining_speed", Value::Float(1.0));
    ip.insert("should_despawn", byte(should_despawn));
    ip.insert("stacked_by_data", byte(stacked));
    ip.insert("use_animation", Value::Int(anim));
    ip.insert("use_duration", Value::Int(use_ticks));
    out.insert("item_properties", Value::Compound(ip));
    out.insert("item_tags", list_s(tags));
    p.max_count = max_stack as u8;
    p.damage = damage;
    (Compound::new().with("components", Value::Compound(out)), p)
}

/// 古い形式（1.16.100 より前）でバニラのアイテムを上書きしたもの: 版 0、max_stack_size が 64 でなければそれだけ
fn convert_legacy(j: &J) -> Compound {
    let c = &j["minecraft:item"]["components"];
    let ms = c["minecraft:max_stack_size"].as_i64().unwrap_or(64);
    if ms != 64 {
        Compound::new().with("components", comp(vec![("minecraft:max_stack_size", Value::Int(ms as i32))]))
    } else {
        Compound::new()
    }
}

/// creative_category（カタログに入っていなければ menu_category と format_version から。BDS で確かめた表）
pub fn menu_category_number(p: &Props) -> i32 {
    match p.category.as_deref() {
        Some("construction") => 1,
        Some("nature") => 2,
        Some("equipment") => 3,
        Some("items") => 4,
        Some(_) => {
            if p.fv >= ver(1, 21, 110) {
                5
            } else if p.fv >= ver(1, 20, 20) {
                6
            } else {
                4
            }
        }
        None => {
            if p.fv >= ver(1, 21, 110) {
                5
            } else if p.fv >= ver(1, 21, 60) {
                6
            } else {
                4
            }
        }
    }
}

/// スクリプトが聞くアイテムの性質（独自コンポーネント・タグ・堆肥）。起動時に items/ を読むついでに作る
/// （スクリプトの側で初めて聞かれたときに読み直すと、Earth の 8500 個を HDD から読んで 1 tick が 60 秒を超えた）。
/// 何か持っているアイテムだけ入れる。
pub struct ScriptMeta {
    /// 独自コンポーネント（名前 → params の JSON。古い形の custom_components は Null）
    pub cc: Vec<(String, J)>,
    pub tags: Vec<String>,
    pub compost: Option<f64>,
}
/// 古い形式（1.16.100 より前）でパックが定義し直したバニラの物の名前
static LEGACY_OVERRIDES: std::sync::OnceLock<HashSet<String>> = std::sync::OnceLock::new();
/// 古い形式でパックが定義し直したバニラの物か。BDS 1.26.70.3: コーラスフルーツは食べ物のままクールダウンが無くなる
/// （クールダウンはバニラの定義ファイルの食べ物の部品に書いてあり、上書きで消える。パールは本体の決まりなので残る）
pub fn legacy_override(name: &str) -> bool {
    LEGACY_OVERRIDES.get().is_some_and(|s| s.contains(name))
}
/// components の無いアドオンの物（BDS は古い形と同じ扱いで、翻訳キーが item.<名前>.name になる。12/11 BDS 1.26.70.3）
static BARE_ITEMS: std::sync::OnceLock<HashSet<String>> = std::sync::OnceLock::new();
pub fn bare_item(name: &str) -> bool {
    BARE_ITEMS.get().is_some_and(|s| s.contains(name))
}
static NO_CREATIVE_BREAK: std::sync::Mutex<Option<HashSet<String>>> = std::sync::Mutex::new(None);
/// クリエイティブでこれを持っているとブロックを壊せない（剣・トライデント・メイス・槍と、can_destroy_in_creative が false のアドオンの物。BDS と同じ）
pub fn no_creative_break(name: &str) -> bool {
    let s = name.trim_start_matches("minecraft:");
    if !name.contains(':') || name.starts_with("minecraft:") {
        return s.ends_with("_sword") || s.ends_with("_spear") || s == "trident" || s == "mace";
    }
    NO_CREATIVE_BREAK.lock().unwrap().as_ref().is_some_and(|x| x.contains(name))
}
static CMD_HIDDEN: std::sync::OnceLock<HashSet<String>> = std::sync::OnceLock::new();
/// コマンド（/give・/replaceitem）でアイテム名として受け付けない物か（名前空間の無い名前も見る）
pub fn hidden_in_commands(name: &str) -> bool {
    let Some(s) = CMD_HIDDEN.get() else { return false };
    s.contains(name) || (!name.contains(':') && s.contains(&format!("minecraft:{name}")))
}
/// アドオンの物（と定義し直したバニラの物）の翻訳キー。BDS 1.26.70.3 の ItemStack.localizationKey と /give の返事に出る名前
pub fn addon_lk(name: &str, is_block: bool) -> String {
            if let Some(d) = crate::game::bp::item::get(name).and_then(|x| x.display_name.clone()) {
                return d;
            }
            if is_block {
                return format!("tile.{name}.name");
            }
            if bare_item(name) {
                return format!("item.{name}.name");
            }
            match name.strip_suffix("_spawn_egg") {
                Some(e) => format!("item.spawn_egg.entity.{e}.name"),
                // 定義し直したバニラの物は名前空間を付けない（BDS: item.wind_charge）
                None => format!("item.{}", name.strip_prefix("minecraft:").unwrap_or(name)),
            }
}
pub static SCRIPT_META: std::sync::OnceLock<HashMap<String, ScriptMeta>> = std::sync::OnceLock::new();

fn script_meta(j: &J) -> Option<ScriptMeta> {
    let c = &j["minecraft:item"]["components"];
    let mut cc: Vec<(String, J)> = vec![];
    for n in c["minecraft:custom_components"].as_array().into_iter().flatten().filter_map(|x| x.as_str()) {
        cc.push((n.to_string(), J::Null));
    }
    for (k, v) in c.as_object().into_iter().flatten() {
        if k.contains(':') && !k.starts_with("minecraft:") && !cc.iter().any(|x| x.0 == *k) {
            cc.push((k.clone(), v.clone()));
        }
    }
    // minecraft:tags は 1.20.50 から（それより前の版の定義は BDS が読まない。12/11 BDS 1.26.70.3: 1.20.30 の剣 4 種はタグなし）
    let tags_ok = version_num(&j["format_version"]) >= ver(1, 20, 50);
    let tags: Vec<String> = c["minecraft:tags"]["tags"].as_array().filter(|_| tags_ok).into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
    let compost = c["minecraft:compostable"]["composting_chance"].as_f64();
    (!cc.is_empty() || !tags.is_empty() || compost.is_some()).then_some(ScriptMeta { cc, tags, compost })
}

pub fn build(packs: &[Pack], vanilla: Vec<ItemEntry>, blocks: &[super::addon_blocks::Block]) -> Registry {
    let first_dyn = vanilla.iter().filter(|i| i.runtime_id > 0 && i.version == 2).map(|i| i.runtime_id).max().unwrap_or(0) + 1;
    let vnames: HashSet<String> = vanilla.iter().map(|i| i.name.clone()).collect();
    let block_names: HashSet<&str> = blocks.iter().map(|b| b.name.as_str()).collect();
    let (mut items, mut dyn_v): (Vec<ItemEntry>, Vec<ItemEntry>) = vanilla.into_iter().partition(|i| i.runtime_id < first_dyn);
    let mut index: HashMap<String, usize> = items.iter().enumerate().map(|(i, e)| (e.name.clone(), i)).collect();
    let mut props = HashMap::new();
    let mut custom = vec![];
    let mut next = first_dyn;
    let mut seen = HashSet::new();
    let mut meta = HashMap::new();
    let mut legacy_over = HashSet::new();
    let mut bare = HashSet::new();
    let mut cmd_hidden = HashSet::new();
    for p in packs {
        for (path, j) in walk_json(&p.dir, "items") {
            let Some(name) = j["minecraft:item"]["description"]["identifier"].as_str() else { continue };
            if !seen.insert(name.to_string()) {
                continue;
            }
            if let Some(m) = script_meta(&j) {
                meta.insert(name.to_string(), m);
            }
            if block_names.contains(name) {
                continue;
            }
            let fv = version_num(&j["format_version"]);
            let legacy = fv < ver(1, 16, 100);
            // コマンドに出ない物（BDS 1.26.70.3 で /give を試した: menu_category が none の物は、版 1.21.50 以下だと
            // is_hidden_in_commands が false でも構文の誤り・1.21.120 以上なら通る。間の版は手元に無く未確認なので 1.21.60 で分ける）
            let mc = &j["minecraft:item"]["description"]["menu_category"];
            if mc["is_hidden_in_commands"].as_bool() == Some(true) || (mc["category"].as_str() == Some("none") && fv < ver(1, 21, 60)) {
                cmd_hidden.insert(name.to_string());
            }
            if let Some(&i) = index.get(name) {
                // 固定の番号のバニラを上書き（番号はそのまま）
                if legacy {
                    legacy_over.insert(name.to_string());
                    items[i].data = convert_legacy(&j);
                    items[i].version = 0;
                } else {
                    let (data, pr) = convert(&j);
                    items[i].data = data;
                    items[i].component_based = true;
                    items[i].version = 1;
                    props.insert(name.to_string(), pr);
                }
                continue;
            }
            if legacy && !vnames.contains(name) {
                eprintln!("アドオン: 古い形式のアイテムは読まない {}", path.display());
                continue;
            }
            index.insert(name.to_string(), items.len());
            if !j["minecraft:item"]["components"].is_object() {
                // components の無いもの（書き間違いで description の中に入ったものなど）: BDS は版 0・中身なしで登録する
                // クリエイティブでは「アイテム」に並ぶ（古い版と同じ扱い）
                items.push(ItemEntry { name: name.to_string(), runtime_id: next, component_based: false, version: 0, data: Compound::new() });
                bare.insert(name.to_string());
                props.insert(name.to_string(), Props { max_count: 64, durability: -1, ..Default::default() });
                custom.push(name.to_string());
                next += 1;
                continue;
            }
            let (data, pr) = convert(&j);
            items.push(ItemEntry { name: name.to_string(), runtime_id: next, component_based: true, version: 1, data });
            props.insert(name.to_string(), pr);
            custom.push(name.to_string());
            next += 1;
        }
    }
    let _ = SCRIPT_META.set(meta);
    let _ = LEGACY_OVERRIDES.set(legacy_over);
    let _ = BARE_ITEMS.set(bare);
    let _ = CMD_HIDDEN.set(cmd_hidden);
    // 上書きされなかったバニラのデータ定義アイテム
    let mut remap = HashMap::new();
    dyn_v.sort_by_key(|i| i.runtime_id);
    for v in dyn_v {
        match index.get(&v.name) {
            Some(&i) => {
                remap.insert(v.runtime_id, items[i].runtime_id);
            }
            None => {
                index.insert(v.name.clone(), items.len());
                let mut e = v;
                remap.insert(e.runtime_id, next);
                e.runtime_id = next;
                items.push(e);
                next += 1;
            }
        }
    }
    remap.retain(|a, b| a != b);
    // スポーンエッグ
    let mut eggs = vec![];
    let mut eseen = HashSet::new();
    for p in packs {
        for (_, j) in walk_json(&p.dir, "entities") {
            let d = &j["minecraft:entity"]["description"];
            let Some(id) = d["identifier"].as_str() else { continue };
            if !eseen.insert(id.to_string()) || id.starts_with("minecraft:") || !b(&d["is_spawnable"], false) {
                continue;
            }
            let name = format!("{id}_spawn_egg");
            if index.contains_key(&name) {
                continue;
            }
            index.insert(name.clone(), items.len());
            items.push(ItemEntry { name: name.clone(), runtime_id: next, component_based: false, version: 2, data: Compound::new() });
            eggs.push(name);
            next += 1;
        }
    }
    // 独自ブロックのアイテム
    for blk in blocks {
        let id = (255 - blk.id) as i16;
        index.insert(blk.name.clone(), items.len());
        items.push(ItemEntry { name: blk.name.clone(), runtime_id: id, component_based: false, version: 2, data: Compound::new() });
    }
    items.sort_by_key(|i| i.runtime_id);
    let ids = items.iter().map(|i| (i.name.clone(), i.runtime_id)).collect();
    Registry { items, props, remap, ids, custom, eggs }
}

/// item_properties の creative_category を入れる
pub fn set_category(e: &mut ItemEntry, cat: i32) {
    if let Some(Value::Compound(c)) = e.data.0.iter_mut().find(|(k, _)| k == "components").map(|(_, v)| v) {
        if let Some(Value::Compound(ip)) = c.0.iter_mut().find(|(k, _)| k == "item_properties").map(|(_, v)| v) {
            ip.insert("creative_category", Value::Int(cat));
        }
    }
}
