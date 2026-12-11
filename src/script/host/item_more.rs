//! N.* のアイテムの残り（受け持ち 2、12/7〜）: 独自コンポーネント（ItemComponentRegistry）・タグ・堆肥。登録は host/mod.rs の PARTS。
//! アドオンのアイテムの要る所（独自コンポーネント・タグ・堆肥）は、起動時に addon_items が作った表から読む。

use super::*;
use std::collections::HashMap;
use std::sync::OnceLock;

use crate::game::addon_items::ScriptMeta as Meta;

/// アドオンのアイテムの性質（起動時に addon_items::build が items/ を読むついでに作ったもの）
fn pack_items() -> &'static HashMap<String, Meta> {
    static EMPTY: OnceLock<HashMap<String, Meta>> = OnceLock::new();
    crate::game::addon_items::SCRIPT_META.get().unwrap_or_else(|| EMPTY.get_or_init(HashMap::new))
}

/// バニラのアイテムのタグ（BDS の表は手元に無いので、道具・防具・食べ物の性質から作れるものだけ）
fn vanilla_tags(sh: &crate::game::session::Shared, name: &str) -> Vec<String> {
    let mut v = vec![];
    let Some(i) = sh.tables.by_name(name) else { return v };
    if let Some((tool, tier)) = &i.tool {
        if matches!(tool.as_str(), "pickaxe" | "axe" | "shovel" | "hoe" | "sword") {
            v.push(format!("minecraft:is_{tool}"));
            if tool != "sword" {
                v.push("minecraft:is_tool".into());
            }
            v.push("minecraft:digger".into());
            let t = match tier {
                1 if name.contains("golden") => "golden",
                1 => "wooden",
                2 => "stone",
                3 => "iron",
                4 if name.contains("netherite") => "netherite",
                4 => "diamond",
                _ => "",
            };
            if !t.is_empty() {
                v.push(format!("minecraft:{t}_tier"));
            }
        }
    }
    if i.armour.is_some() {
        v.push("minecraft:is_armor".into());
        v.push("minecraft:trimmable_armors".into());
    }
    if sh.body.foods.by_id.contains_key(&i.id) {
        v.push("minecraft:is_food".into());
    }
    if name.ends_with("_planks") {
        v.push("minecraft:planks".into());
    }
    if name.ends_with("_log") || name.ends_with("_stem") || name.ends_with("_wood") || name.ends_with("_hyphae") {
        v.push("minecraft:logs".into());
    }
    if name.ends_with("_wool") {
        v.push("minecraft:wool".into());
    }
    v
}

pub(super) fn register<'js>(ctx: &Ctx<'js>, o: &Object<'js>, _p: &Pk) -> Result<()> {
    // アイテムの種類の [独自コンポーネント {名前: params}, タグ, 堆肥の確率（無ければ -1）] の JSON
    o.set(
        "item_meta",
        Function::new(ctx.clone(), |t: String| -> String {
            let mut cc = serde_json::Map::new();
            let tags: Vec<String>;
            let mut compost = -1.0;
            if let Some(m) = pack_items().get(&t) {
                for (k, v) in &m.cc {
                    cc.insert(k.clone(), v.clone());
                }
                tags = m.tags.clone();
                compost = m.compost.unwrap_or(-1.0);
            } else if !t.starts_with("minecraft:") {
                // アドオンの物は、定義の minecraft:tags に書いたものだけ（防具でも is_armor は付かない）。スポーンエッグだけ minecraft:spawn_egg（BDS 1.26.70.3）
                tags = if t.ends_with("_spawn_egg") { vec!["minecraft:spawn_egg".to_string()] } else { vec![] };
            } else {
                tags = crate::script::shared().map(|sh| vanilla_tags(sh, &t)).unwrap_or_default();
                if let Some(c) = crate::game::blocks::hopper::compost_chance(&t) {
                    compost = c as f64;
                }
            }
            serde_json::json!([cc, tags, compost]).to_string()
        })?,
    )?;
    // アイテムの中の入れ物（ItemInventoryComponent）: バンドル 64 か所・シュルカーボックス 27 か所。アイテムの JSON の写しを相手にする
    // iinv(アイテム JSON) → [大きさ（無ければ -1）, [中身の JSON か null …]]
    o.set(
        "iinv",
        Function::new(ctx.clone(), |j: String| -> String {
            let r = (|| {
                let sh = crate::script::shared()?;
                let t = &sh.tables;
                let st = super::inventory::item_from_json_t(t, &serde_json::from_str(&j).ok()?)?;
                let (n, v) = inner(sh, &st)?;
                let items: Vec<serde_json::Value> = v.iter().map(|x| x.as_ref().map(|x| super::inventory::item_json_t(t, x)).unwrap_or(serde_json::Value::Null)).collect();
                Some(serde_json::json!([n, items]))
            })();
            r.unwrap_or_else(|| serde_json::json!([-1, []])).to_string()
        })?,
    )?;
    // iinv_set(アイテム JSON, 場所, 入れる物の JSON か "") → 変えたあとのアイテムの JSON（入らなければ "!理由"）
    o.set(
        "iinv_set",
        Function::new(ctx.clone(), |j: String, slot: f64, it: String| -> String {
            let r = (|| -> Option<String> {
                let sh = crate::script::shared()?;
                let t = &sh.tables;
                let mut st = super::inventory::item_from_json_t(t, &serde_json::from_str(&j).ok()?)?;
                let (n, mut v) = inner(sh, &st)?;
                let i = slot as usize;
                if i >= n {
                    return Some("!slot".into());
                }
                v[i] = if it.is_empty() { None } else { super::inventory::item_from_json_t(t, &serde_json::from_str(&it).ok()?) };
                if crate::game::bundle::is_bundle(t, st.id) {
                    if let Err(e) = crate::game::bundle::check(&v, t) {
                        return Some(format!("!{e}"));
                    }
                    crate::game::bundle::set_contents(&mut st, &v, t);
                } else {
                    // BDS 1.26.70.3 の文（入れようとした物の名前）
                    if let Some(x) = v.iter().flatten().find(|x| t.name(x.id).ends_with("shulker_box")) {
                        return Some(format!("!The item '{}' cannot be stored inside a shulker box.", t.name(x.id)));
                    }
                    let n = st.nbt.get_or_insert_with(crate::proto::nbt::Compound::new);
                    n.0.retain(|(k, _)| k != "Items");
                    n.insert("Items", crate::game::blocks::entity::items_to_nbt(&v, t, &sh.blocks));
                }
                Some(super::inventory::item_json_t(t, &st).to_string())
            })();
            r.unwrap_or_default()
        })?,
    )?;
    Ok(())
}

/// アイテムの中の入れ物の大きさと中身（無い物は None）
fn inner(sh: &crate::game::session::Shared, st: &crate::game::items::Stack) -> Option<(usize, Vec<Option<crate::game::items::Stack>>)> {
    let t = &sh.tables;
    if crate::game::bundle::is_bundle(t, st.id) {
        return Some((crate::game::bundle::SLOTS, crate::game::bundle::contents(st, t)));
    }
    if t.name(st.id).ends_with("shulker_box") {
        let v = st.nbt.as_ref().map(|n| crate::game::blocks::entity::items_from_nbt(n, 27, t)).unwrap_or_else(|| vec![None; 27]);
        return Some((27, v));
    }
    None
}
