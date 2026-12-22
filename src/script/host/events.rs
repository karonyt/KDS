//! N.* の イベント（A）: 購読を Rust へ知らせる。登録は host/mod.rs の PARTS。出す所は src/script/events.rs。

use super::*;

pub(super) fn register<'js>(ctx: &Ctx<'js>, o: &Object<'js>, _p: &Pk) -> Result<()> {
    // Signal.subscribe のたびに（"WorldAfterEvents.entityDie" など）。購読の無いイベントは Rust の側で何もしない
    o.set("ev_sub", Function::new(ctx.clone(), |key: String| super::super::events::sub(&key))?)?;
    // karo だけのイベント（src/script/kevents.rs・js/api/99-karo.js）
    use super::super::kevents as kv;
    o.set("k_names", Function::new(ctx.clone(), || kv::NAMES.iter().map(|s| s.to_string()).collect::<Vec<_>>())?)?;
    o.set("k_inputs", Function::new(ctx.clone(), || kv::INPUT_NAMES.iter().map(|s| s.to_string()).collect::<Vec<_>>())?)?;
    o.set("k_unsub", Function::new(ctx.clone(), |key: String| kv::unsub(&key))?)?;
    o.set("k_opts", Function::new(ctx.clone(), |j: String| kv::set_opts(&j))?)?;
    o.set("k_region_set", Function::new(ctx.clone(), |id: String, j: String| kv::region_set(&id, &j).err().unwrap_or_default())?)?;
    o.set("k_region_del", Function::new(ctx.clone(), |id: String| kv::region_del(&id))?)?;
    o.set("k_region_ids", Function::new(ctx.clone(), kv::region_ids)?)?;
    o.set("k_region_of", Function::new(ctx.clone(), |rid: String| kv::region_of(rid.parse().unwrap_or(0)))?)?;
    o.set("k_region_at", Function::new(ctx.clone(), |d: i32, x: f64, y: f64, z: f64| kv::region_at(d, [x, y, z]))?)?;
    o.set("k_near_set", Function::new(ctx.clone(), |id: String, j: String| kv::near_set(&id, &j).err().unwrap_or_default())?)?;
    o.set("k_near_del", Function::new(ctx.clone(), |id: String| kv::near_del(&id))?)?;
    // karo.abilities（能力の印を外す。game/session.rs の ability_deny）。Player.id・外す印（pk::ability のビット）
    // → 変えて送ったか。人がいなければ null。get は外している印（いなければ -1）
    o.set(
        "k_abil_set",
        Function::new(ctx.clone(), |id: String, deny: u32| -> Option<bool> {
            with_w(|w| {
                let c = player_conn(w, &id)?;
                Some(w.sessions.get_mut(&c)?.set_ability_deny(deny))
            })
            .flatten()
        })?,
    )?;
    o.set(
        "k_abil_get",
        Function::new(ctx.clone(), |id: String| -> i64 {
            with_w(|w| {
                let c = player_conn(w, &id)?;
                Some(w.sessions.get(&c)?.ability_deny as i64)
            })
            .flatten()
            .unwrap_or(-1)
        })?,
    )?;
    // karo.commands（独自コマンドの候補・一覧を人ごとに変える。Session.cmd_enums / cmd_hidden）。値は JS で整えた文字列の並び
    // → 1 変えて送った・0 同じ・-1 人がいない・-2 その列挙/コマンドは登録していない
    o.set(
        "k_cmd_enum",
        Function::new(ctx.clone(), |id: String, name: String, values: Option<Vec<String>>| -> i32 {
            if crate::game::command_tree::custom_enum(&name).is_none() {
                return -2;
            }
            with_w(|w| {
                let c = player_conn(w, &id)?;
                Some(w.sessions.get_mut(&c)?.set_cmd_enum(&name, values) as i32)
            })
            .flatten()
            .unwrap_or(-1)
        })?,
    )?;
    o.set(
        "k_cmd_enum_all",
        Function::new(ctx.clone(), |name: String, values: Vec<String>| -> i32 {
            match crate::game::command_tree::set_custom_enum(&name, &values) {
                None => -2,
                Some(false) => 0,
                Some(true) => {
                    with_w(|w| {
                        for id in w.players() {
                            // 自分だけの候補を持つ人には、そちらを出したままにする
                            if let Some(s) = w.sessions.get_mut(&id).filter(|s| !s.cmd_enums.contains_key(&name)) {
                                s.queue(crate::proto::packets_cmd::update_soft_enum(&name, &values, 2));
                            }
                        }
                    });
                    1
                }
            }
        })?,
    )?;
    o.set(
        "k_cmd_hidden",
        Function::new(ctx.clone(), |id: String, names: Vec<String>| -> i32 {
            if names.iter().any(|n| !crate::game::command_tree::has_custom(n)) {
                return -2;
            }
            with_w(|w| {
                let cheats = crate::game::cmd_extra::cheats(&w.shared.config);
                let c = player_conn(w, &id)?;
                let s = w.sessions.get_mut(&c)?;
                let set: std::collections::BTreeSet<String> = names.into_iter().collect();
                if s.cmd_hidden == set {
                    return Some(0);
                }
                s.cmd_hidden = set;
                s.send_commands(cheats);
                Some(1)
            })
            .flatten()
            .unwrap_or(-1)
        })?,
    )?;
    // ==== F: 地図（jfx） ここから ====
    // karo.maps（写せない印。game/maps.rs の F の節）。地図の番号は数（i64 を f64 で。地図の番号は 2^53 より小さい）
    o.set(
        "k_map_set",
        Function::new(ctx.clone(), |id: f64, on: bool, owner: Option<String>| with_w(|w| crate::game::maps::copy_lock_set(w.shared, id as i64, on, owner)).unwrap_or(false))?,
    )?;
    o.set(
        "k_map_get",
        Function::new(ctx.clone(), |id: f64| -> Option<Vec<Option<String>>> {
            let (on, owner) = with_w(|w| crate::game::maps::copy_lock_get(w.shared, id as i64)).flatten()?;
            Some(vec![on.then(|| "1".to_string()), owner])
        })?,
    )?;
    o.set(
        "k_map_item",
        Function::new(ctx.clone(), |json: String| -> Option<f64> {
            let j = serde_json::from_str::<serde_json::Value>(&json).ok()?;
            with_w(|w| crate::game::maps::item_map_id(&w.shared.tables, &super::inventory::item_from_json_pub(w, &j)?).map(|v| v as f64)).flatten()
        })?,
    )?;
    // ==== F ここまで ====
    // B（容器・ホッパー。src/script/kevents_cont.rs）: hopperItemMove の regionIds・containerItemMove の includePlayerInventory
    o.set("k_cont_opts", Function::new(ctx.clone(), |j: String| super::super::kevents_cont::set_opts(&j))?)?;
    // A: blockChange の options（causes・regionIds）の和
    o.set("kb_opts", Function::new(ctx.clone(), |j: String| super::super::kevents_blocks::set_opts(&j))?)?;
    Ok(())
}

/// イベントで渡す持ち物の 1 つ（C の inventory::item_json と同じ形。JS は ItemStack._from(d)）
pub(crate) fn item(t: &crate::game::items::Tables, s: &crate::game::items::Stack) -> serde_json::Value {
    super::inventory::item_json_t(t, s)
}

/// JS から返った持ち物（ItemStack._to() の形）→ Stack。kevents_work（before で書き換えた結果）も使う
pub(crate) fn item_from(t: &crate::game::items::Tables, j: &serde_json::Value) -> Option<crate::game::items::Stack> {
    super::inventory::item_from_json_t(t, j)
}
