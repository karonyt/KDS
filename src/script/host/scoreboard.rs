//! N.* の スコアボード（/scoreboard と同じ表）。登録は host/mod.rs の PARTS。

use super::*;

pub(super) fn register<'js>(ctx: &Ctx<'js>, o: &Object<'js>, p: &Pk) -> Result<()> {
    #[allow(unused_variables)]
    let (pi, uuid, pack_name) = (p.pi, p.uuid.clone(), p.name.clone());
    // スコアボード（/scoreboard と同じ表。world_state.rs）
    o.set(
        "sb",
        Function::new(ctx.clone(), |c: Ctx<'js>, op: String, a: String, b: String, n: f64| -> Result<Value<'js>> {
            let r = with_w(|w| -> Result<Value<'js>> {
                let sbm = &w.shared.ws.scoreboard;
                match op.as_str() {
                    "exists" => sbm.lock().unwrap().objective(&a).is_some().into_js(&c),
                    "display" => match sbm.lock().unwrap().objective(&a) {
                        Some(o) => o.display.clone().into_js(&c),
                        None => Ok(undef(&c)),
                    },
                    "addobj" => {
                        let mut o = commands::Out::default();
                        let disp = b.replace('\\', "\\\\").replace('"', "\\\"");
                        commands::run_line(w, &server_ctx(0), &format!("scoreboard objectives add {} dummy \"{disp}\"", quoted(&a)), &mut o);
                        (o.success > 0).into_js(&c)
                    }
                    "removeobj" => {
                        let mut o = commands::Out::default();
                        commands::run_line(w, &server_ctx(0), &format!("scoreboard objectives remove {}", quoted(&a)), &mut o);
                        (o.success > 0).into_js(&c)
                    }
                    // どこかの objective に点のある参加者か（BDS の「identity」がある）
                    "known" => sbm.lock().unwrap().objectives.iter().any(|o| o.scores.contains_key(&b)).into_js(&c),
                    "get" => match sbm.lock().unwrap().objective(&a).and_then(|o| o.scores.get(&b).copied()) {
                        Some(v) => v.into_js(&c),
                        None => Ok(Value::new_null(c.clone())),
                    },
                    "set" | "add" | "reset" => {
                        let res = {
                            let mut sb = sbm.lock().unwrap();
                            let Some(o) = sb.objective_mut(&a) else {
                                return Err(rquickjs::Exception::throw_message(&c, &format!("Objective {a} does not exist")));
                            };
                            match op.as_str() {
                                "set" => {
                                    o.scores.insert(b.clone(), n as i32);
                                    n as i32 as f64
                                }
                                "add" => {
                                    let v = o.scores.entry(b.clone()).or_insert(0);
                                    *v = v.wrapping_add(n as i32);
                                    *v as f64
                                }
                                _ => {
                                    if o.scores.remove(&b).is_some() {
                                        1.0
                                    } else {
                                        0.0
                                    }
                                }
                            }
                        };
                        crate::game::cmd_score::changed(w, &a, std::slice::from_ref(&b));
                        if op == "reset" { (res > 0.0).into_js(&c) } else { res.into_js(&c) }
                    }
                    "participants" | "scores" => {
                        let sb = sbm.lock().unwrap();
                        let Some(o) = sb.objective(&a) else { return js_str(&c, "[]") };
                        let j = if op == "participants" {
                            serde_json::to_string(&o.scores.keys().collect::<Vec<_>>())
                        } else {
                            serde_json::to_string(&o.scores.iter().collect::<Vec<_>>())
                        };
                        js_str(&c, &j.unwrap_or_default())
                    }
                    "objectives" => {
                        let sb = sbm.lock().unwrap();
                        js_str(&c, &serde_json::to_string(&sb.objectives.iter().map(|o| &o.name).collect::<Vec<_>>()).unwrap_or_default())
                    }
                    "allparticipants" => {
                        let sb = sbm.lock().unwrap();
                        let mut all: Vec<&String> = sb.objectives.iter().flat_map(|o| o.scores.keys()).collect();
                        all.sort();
                        all.dedup();
                        js_str(&c, &serde_json::to_string(&all).unwrap_or_default())
                    }
                    "id" => (sbm.lock().unwrap().entry_id(&a) as f64).into_js(&c),
                    _ => Ok(undef(&c)),
                }
            });
            r.unwrap_or_else(|| Ok(undef(&c)))
        })?,
    )?;

    Ok(())
}

/// 空白などの入った名前だけ引用符で囲む（addObjective("a b")。前は作れずに何も起きなかった）
fn quoted(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || "_-.#:".contains(c)) {
        s.to_string()
    } else {
        format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
    }
}
