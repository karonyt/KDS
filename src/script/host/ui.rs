//! N.* の フォーム（@minecraft/server-ui）とコマンド（runCommand・独自コマンドの引数・AvailableCommands への登録）。登録は host/mod.rs の PARTS。
//! JS 側は js/api/80-ui.js・70-commands.js。形は BDS 1.26.66 で撮って確かめた（PLAN の ScriptAPI の節）。

use super::*;

/// エンティティ → スクリプトの id（プレイヤーは保存された番号、ほかは runtime id）と種類
fn script_id(w: &W, e: Ent) -> Option<(String, &'static str)> {
    match e {
        Ent::Player(c) => {
            let rid = w.sessions.get(&c)?.runtime_id;
            st(|s| s.id_of.get(&rid).cloned()).flatten().map(|id| (id, "player"))
        }
        Ent::Mob(r) => Some((r.to_string(), "entity")),
        Ent::Item(r) | Ent::Proj(r) => Some((r.to_string(), "entity")),
    }
}

/// 打つ人の文脈（id が空ならサーバー）
fn cmd_ctx(w: &W, id: &str, dim: f64) -> Option<commands::Ctx> {
    if id.is_empty() {
        Some(server_ctx(dim.max(0.0) as i32))
    } else {
        target(w, id).map(|e| ent_ctx(w, e))
    }
}

pub(super) fn register<'js>(ctx: &Ctx<'js>, o: &Object<'js>, p: &Pk) -> Result<()> {
    #[allow(unused_variables)]
    let (pi, uuid, pack_name) = (p.pi, p.uuid.clone(), p.name.clone());
    // フォームを見せる。番号を返す（返事は tick で __karo_form_done）
    o.set(
        "form",
        Function::new(ctx.clone(), move |id: String, json: String| -> f64 {
            with_w(|w| {
                let Some(cn) = player_conn(w, &id) else { return 0.0 };
                let rid = w.sessions[&cn].runtime_id;
                let form = st(|s| {
                    let f = s.next_form;
                    s.next_form = s.next_form.wrapping_add(1).max(1);
                    s.forms.insert(f, (pi, rid));
                    f
                })
                .unwrap_or(0);
                crate::script::send_form(w, cn, form, &json);
                if std::env::var_os("KARO_DEBUG").is_some() {
                    eprintln!("script: フォーム {form} を {} に: {}", w.sessions[&cn].identity.display_name, json.chars().take(300).collect::<String>());
                }
                form as f64
            })
            .unwrap_or(0.0)
        })?,
    )?;
    // uiManager.closeAllForms: ClientboundCloseForm（310・中身なし）。BDS も約束はそのまま（クライアントの返事で決まる）
    o.set(
        "close_forms",
        Function::new(ctx.clone(), |id: String| {
            with_w(|w| {
                if let Some(cn) = player_conn(w, &id) {
                    w.out.push(cn, crate::proto::packets::packet(310, |_| {}));
                }
            });
        })?,
    )?;

    // runCommand: [成功の数, 最初の失敗のキー, その引数]
    o.set(
        "run_cmd",
        Function::new(ctx.clone(), |c: Ctx<'js>, id: String, dim: f64, line: String| -> String {
            with_w(|w| {
                let Some(cctx) = cmd_ctx(w, &id, dim) else { return r#"[0,"invalid",[]]"#.to_string() };
                let mut o = commands::Out::default();
                // karo の commandRun の送り主（Entity.runCommand・Dimension.runCommand。src/script/kevents_text.rs）
                crate::script::kevents_text::mark("Script");
                // /damage・/effect・/gamemode・/kill の before も呼び出しの中で出す（BDS 1.26.70.3。events::nested）
                crate::script::events::nested(&c, || commands::run_line(w, &cctx, &line, &mut o));
                let err = o.msgs.iter().find(|m| !m.1);
                if std::env::var_os("KARO_DEBUG").is_some() || (o.success == 0 && std::env::var_os("KARO_SCRIPT_CMDLOG").is_some()) {
                    eprintln!("script: runCommand /{line} → {} {:?}", o.success, o.msgs.iter().map(|m| &m.0).collect::<Vec<_>>());
                }
                serde_json::json!([o.success, err.map(|m| m.0.as_str()).unwrap_or(""), err.map(|m| m.2.clone()).unwrap_or_default()]).to_string()
            })
            .unwrap_or_else(|| r#"[0,"",[]]"#.to_string())
        })?,
    )?;
    // 独自コマンドの PlayerSelector・EntitySelector: セレクタ（名前も）→ [[id, 種類], ...]。読めなければ null
    o.set(
        "cmd_select",
        Function::new(ctx.clone(), |c: Ctx<'js>, id: String, dim: f64, tok: String, players: bool| -> Result<Value<'js>> {
            let r = with_w(|w| {
                let cctx = cmd_ctx(w, &id, dim)?;
                let t = crate::game::selector::parse(&tok).ok()?;
                let _dim = crate::game::dim::enter(cctx.dim);
                let es = crate::game::selector::select(w, &cctx, &t);
                let v: Vec<serde_json::Value> = es
                    .into_iter()
                    .filter(|e| !players || matches!(e, Ent::Player(_)))
                    .filter_map(|e| script_id(w, e))
                    .map(|(i, k)| serde_json::json!([i, k]))
                    .collect();
                Some(serde_json::Value::Array(v).to_string())
            })
            .flatten();
            match r {
                Some(s) => js_str(&c, &s),
                None => Ok(Value::new_null(c.clone())),
            }
        })?,
    )?;
    // 独自コマンドの BlockType・ItemType・EntityType: 名前があるか（minecraft: は補う）→ 名前か null
    o.set(
        "cmd_type",
        Function::new(ctx.clone(), |c: Ctx<'js>, kind: String, name: String| -> Result<Value<'js>> {
            let n = name.to_ascii_lowercase();
            let n = if n.contains(':') { n } else { format!("minecraft:{n}") };
            let ok = match kind.as_str() {
                "EntityType" => crate::game::mobs::tables().find(&n).is_some() || n == "minecraft:player",
                // ブロックは置けるアイテムの表で見る（独自ブロックも入る）
                _ => crate::script::shared().is_some_and(|s| s.tables.by_name(&n).is_some()),
            };
            if ok { js_str(&c, &n) } else { Ok(Value::new_null(c.clone())) }
        })?,
    )?;
    // 独自コマンドの形（AvailableCommands に入れる）。{"cmds":[...],"enums":[[名前,[値...]]...]} をパックの分すべて
    o.set(
        "cmd_define",
        Function::new(ctx.clone(), move |json: String| {
            let Ok(j) = serde_json::from_str::<serde_json::Value>(&json) else { return };
            let cmds = j["cmds"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|c| crate::game::command_tree::CustomCmd {
                    name: c["name"].as_str().unwrap_or("").to_string(),
                    desc: c["desc"].as_str().unwrap_or("").to_string(),
                    level: c["level"].as_u64().unwrap_or(0).min(4) as u8,
                    cheats: c["cheats"].as_bool().unwrap_or(true),
                    params: c["params"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|p| crate::game::command_tree::CustomParam {
                            name: p["name"].as_str().unwrap_or("").to_string(),
                            kind: p["type"].as_str().unwrap_or("String").to_string(),
                            enum_name: p["enum"].as_str().map(String::from),
                            optional: p["optional"].as_bool().unwrap_or(false),
                        })
                        .collect(),
                })
                .collect();
            let enums = j["enums"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|e| Some((e[0].as_str()?.to_string(), e[1].as_array()?.iter().filter_map(|v| v.as_str().map(String::from)).collect())))
                .collect();
            crate::game::command_tree::set_custom(pi, cmds, enums);
        })?,
    )?;
    Ok(())
}
