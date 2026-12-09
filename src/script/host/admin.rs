//! N.* の @minecraft/server-admin（variables・secrets・transferPlayer・kick/op/deop・beforeEvents.asyncPlayerJoin）。登録は host/mod.rs の PARTS。
//!
//! variables・secrets は `<KARO_ROOT>/config/default/` と `config/<パックの uuid>/` の variables.json・secrets.json（試験では偽の値だけを置く）。
//! secrets の値は JS へ渡さず、http の見出しに入れるときだけ Rust で引く（BDS と同じく、スクリプトからは中身が見えない）。
//!
//! asyncPlayerJoin: 入る人が資源パックを受け取り終えたところ（StartGame の前）で止め（session.rs）、
//! スクリプトの購読者の Promise がすべて解けたら入れる（main の tick で `join::poll`）。断られたら理由を出して切る。

use super::*;

pub(super) fn register<'js>(ctx: &Ctx<'js>, o: &Object<'js>, p: &Pk) -> Result<()> {
    #[allow(unused_variables)]
    let (pi, uuid, pack_name) = (p.pi, p.uuid.clone(), p.name.clone());
    // variables・secrets の名前の一覧（name が空）か値（JSON の文字）。secrets は名前の一覧と、あるかどうか（true）だけ
    o.set(
        "vars",
        Function::new(ctx.clone(), move |c: Ctx<'js>, name: String, secret: f64| -> Result<Value<'js>> {
            let m = read_vars(pi, secret != 0.0);
            if name.is_empty() {
                return js_str(&c, &serde_json::to_string(&m.keys().collect::<Vec<_>>()).unwrap_or_default());
            }
            match m.get(&name) {
                Some(_) if secret != 0.0 => js_str(&c, "true"),
                Some(v) => js_str(&c, &v.to_string()),
                None => Ok(undef(&c)),
            }
        })?,
    )?;
    o.set(
        "transfer",
        Function::new(ctx.clone(), |id: String, host: String, port: f64| -> bool {
            with_w(|w| {
                let Some(cn) = player_conn(w, &id) else { return false };
                // 行き先が入口の別の本体なら、切らずに渡す（ロード画面なし: src/game/moving.rs）
                let moved = w.sessions.get(&cn).and_then(|s| crate::game::moving::try_transfer(s, w.shared, cn, &host, port as u16));
                match moved {
                    Some(None) => {}
                    Some(Some(msg)) => w.out.push(cn, msg),
                    None => w.out.push(cn, crate::proto::packets::transfer(&host, port as u16)),
                }
                true
            })
            .unwrap_or(false)
        })?,
    )?;
    // kick・op・deop（BDS のコマンドと同じ処理を通す）。[成功の数, 最初の失敗のキー]
    o.set(
        "adm_cmd",
        Function::new(ctx.clone(), |id: String, what: String, reason: String| -> String {
            with_w(|w| {
                let Some(e) = target(w, &id) else { return r#"[0,"invalid"]"#.to_string() };
                let name = w.name(e).replace('"', "");
                let line = match what.as_str() {
                    "kick" if reason.is_empty() => format!("kick \"{name}\""),
                    "kick" => format!("kick \"{name}\" {reason}"),
                    "op" => format!("op \"{name}\""),
                    _ => format!("deop \"{name}\""),
                };
                let mut o = commands::Out::default();
                commands::run_line(w, &server_ctx(0), &line, &mut o);
                let err = o.msgs.iter().find(|m| !m.1).map(|m| m.0.clone()).unwrap_or_default();
                serde_json::json!([o.success, err]).to_string()
            })
            .unwrap_or_else(|| r#"[0,"invalid"]"#.to_string())
        })?,
    )?;
    // asyncPlayerJoin: このパックの購読の数（0 なら止めない）
    o.set("join_subs", Function::new(ctx.clone(), move |n: f64| join::set_subs(pi, n as usize))?)?;
    // 新しく待っている人 [[番号, 名前, persistentId], ...]（無ければ空の文字）
    o.set("join_poll", Function::new(ctx.clone(), move || -> String { join::take_new(pi) })?)?;
    // 決めた（allow 1 / 断る 0、理由）
    o.set("join_done", Function::new(ctx.clone(), move |n: f64, allow: bool, reason: String| join::done(pi, n as u64, allow, reason))?)?;
    // まだ待っているか（切れていない）
    o.set(
        "join_valid",
        Function::new(ctx.clone(), |n: f64| -> bool {
            let rid = n as u64;
            // Java の人（src/java/mod.rs の gated）は決まるまで Session が無いので、Session が無ければ待っている印だけで見る
            join::waiting(rid)
                && with_w(|w| w.sessions.values().find(|s| s.runtime_id == rid).is_none_or(|s| s.state == crate::game::session::State::Packs)).unwrap_or(true)
        })?,
    )?;
    Ok(())
}

/// secrets の値（http の見出しに入れるときだけ）。無ければ None
pub(super) fn secret_value(pack: usize, name: &str) -> Option<String> {
    read_vars(pack, true).get(name).map(|v| match v {
        serde_json::Value::String(s) => s.clone(),
        v => v.to_string(),
    })
}

/// 入る前に止める（beforeEvents.asyncPlayerJoin）
pub mod join {
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    /// 決まらないまま、これより長く待たせたら断る（BDS も「一定の時間で解けなければ断る」）
    const LIMIT: Duration = Duration::from_secs(60);

    struct Wait {
        since: Instant,
        /// まだ答えていないパック
        left: Vec<usize>,
        result: Option<Result<(), String>>,
    }

    #[derive(Default)]
    struct G {
        subs: HashMap<usize, usize>,
        /// パック → 知らせていない人
        fresh: HashMap<usize, Vec<(u64, String, String)>>,
        waits: HashMap<u64, Wait>,
    }

    static S: Mutex<Option<G>> = Mutex::new(None);

    fn with<R>(f: impl FnOnce(&mut G) -> R) -> R {
        let mut g = S.lock().unwrap();
        f(g.get_or_insert_with(Default::default))
    }

    pub(super) fn set_subs(pack: usize, n: usize) {
        with(|g| {
            g.subs.insert(pack, n);
        });
    }

    /// session.rs から: 止めるなら true（あとで `take` が結果を返す）
    pub fn begin(rid: u64, name: &str, pfid: &str) -> bool {
        if !crate::script::active() {
            return false;
        }
        with(|g| {
            let packs: Vec<usize> = g.subs.iter().filter(|(_, n)| **n > 0).map(|(p, _)| *p).collect();
            if packs.is_empty() {
                return false;
            }
            for &p in &packs {
                g.fresh.entry(p).or_default().push((rid, name.to_string(), pfid.to_string()));
            }
            g.waits.insert(rid, Wait { since: Instant::now(), left: packs, result: None });
            true
        })
    }

    /// main の tick から: 決まっていれば結果（Err は切る理由）
    pub fn take(rid: u64) -> Option<Result<(), String>> {
        with(|g| {
            let w = g.waits.get_mut(&rid)?;
            if w.result.is_none() && w.since.elapsed() > LIMIT {
                eprintln!("script: asyncPlayerJoin が {} 秒で決まらないので断る", LIMIT.as_secs());
                w.result = Some(Err("disconnectionScreen.timeout".into()));
            }
            let r = w.result.clone()?;
            g.waits.remove(&rid);
            Some(r)
        })
    }

    /// 切れた（入る前に抜けた）
    pub fn forget(rid: u64) {
        with(|g| {
            g.waits.remove(&rid);
        });
    }

    pub(super) fn waiting(rid: u64) -> bool {
        with(|g| g.waits.get(&rid).is_some_and(|w| w.result.is_none()))
    }

    pub(super) fn take_new(pack: usize) -> String {
        let v = with(|g| g.fresh.remove(&pack)).unwrap_or_default();
        if v.is_empty() {
            return String::new();
        }
        serde_json::to_string(&v.iter().map(|(r, n, p)| serde_json::json!([r, n, p])).collect::<Vec<_>>()).unwrap_or_default()
    }

    pub(super) fn done(pack: usize, rid: u64, allow: bool, reason: String) {
        with(|g| {
            let Some(w) = g.waits.get_mut(&rid) else { return };
            if w.result.is_some() {
                return;
            }
            if !allow {
                w.result = Some(Err(reason));
                return;
            }
            w.left.retain(|&p| p != pack);
            if w.left.is_empty() {
                w.result = Some(Ok(()));
            }
        });
    }
}
