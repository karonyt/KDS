//! bds_enhancer の約束を karo の中で受ける（ロビー・Earth のパックが使う）。既定は切っておき、KARO_BDS_ENHANCER=1 のときだけ動く
//! （本物の bds_enhancer を親にして karo を起こすときは二重になるので付けない。12/8 コンソールの担当と取り決め）。
//!
//! 本番の BDS は `./bds_enhancer`（BDS を包む外のプロセス）で起こしていて、パックとはコンソールでやり取りする。
//! 12/8 に本番と同じ bds_enhancer を写しの BDS 1.26.66.1 で動かして確かめた形に合わせる:
//! - 入ったとき（ログの `Player connected: 名前, xuid: 数字`）→ `scriptevent system:on_join 名前|xuid`
//! - 出てきたとき（`Player Spawned: 名前 xuid: 数字, pfid: …`）→ `scriptevent system:on_spawn 名前|xuid|pfid`
//!   どちらも xuid が数字のときだけ（BDS のオフライン試験では出ない）。KARO_ENH_ANY_XUID=1 で空でも出す（試験用）。
//! - パックの `console.*("bds_enhancer:{\"action\":…,\"payload\":…}")` を読んで、
//!   - getplayer {name}: `system:playerinfo` に `{"deviceId","id","name","xuid"}`（deviceId は listd の deviceSessionId ＝
//!     クライアントの DeviceId、id は Entity.id の文字）。その名前の人がいなければ何もしない。
//!   - execute {command, result}: サーバーとしてコマンドを打つ。result が true なら
//!     `bds_enhancer:result` に `{"command","result_message","count":0,"end":true}`（result_message は BDS のログ行の形
//!     「[日時 INFO] 文」）。`listd` は karo の持つ値で BDS と同じ `###* {"command":"listd","result":[…]} *###` をログに出す。
//!   - transfer {player, host, port}・kick {player, reason}・stop・reload: その名前の人を転送・追い出す／止める／読み直す。
//!   - executeshell: 外のシェルを動かす約束。karo では動かさず、断ったことをログに出す（運営の判断待ち）。

use crate::game::commands;
use crate::game::session::{Session, State};

pub fn enabled() -> bool {
    std::env::var("KARO_BDS_ENHANCER").is_ok_and(|v| v == "1")
}

fn digits(x: &str) -> bool {
    !x.is_empty() && x.bytes().all(|b| b.is_ascii_digit())
}

fn xuid_ok(x: &str) -> bool {
    digits(x) || std::env::var_os("KARO_ENH_ANY_XUID").is_some()
}

fn cd_str(s: &Session, k: &str) -> String {
    s.client.raw.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string()
}

/// script::on_join から（Join・最初の Spawn を積んだ直後）。scriptevent を積む。
pub(crate) fn on_join(s: &Session, q: &mut Vec<super::Ev>) {
    if !enabled() || !xuid_ok(&s.identity.xuid) {
        return;
    }
    let name = &s.identity.display_name;
    let xuid = &s.identity.xuid;
    // pfid: BDS のログはオンラインのときだけ PlayFab の ID が入る
    let pfid = if s.identity.authenticated { cd_str(s, "PlayFabId") } else { String::new() };
    q.push(super::Ev::ScriptEvent { id: "system:on_join".into(), msg: format!("{name}|{xuid}"), source: Default::default() });
    q.push(super::Ev::ScriptEvent { id: "system:on_spawn".into(), msg: format!("{name}|{xuid}|{pfid}"), source: Default::default() });
}

pub(crate) fn log_time() -> String {
    now_log()
}

fn now_log() -> String {
    // BDS のログの時刻の形（2026-12-08 14:24:52:710）。地方時
    let d = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let (y, mo, dd, h, mi, s) = crate::os::local_time(d.as_secs() as i64);
    format!("{y:04}-{mo:02}-{dd:02} {h:02}:{mi:02}:{s:02}:{:03}", d.subsec_millis())
}

fn find<'a>(w: &'a commands::W, name: &str) -> Option<(crate::nethernet::server::ConnId, &'a Session)> {
    w.sessions.iter().find(|(_, s)| s.state == State::InGame && s.identity.display_name == name).map(|(c, s)| (*c, s))
}

/// listd の 1 人ぶん（BDS と同じ欄。karo に無い値は BDS が出す形の空・0）
fn listd_entry(s: &Session, id: &str) -> serde_json::Value {
    serde_json::json!({
        "activeSessionId": "",
        "clientId": cd_str(s, "ClientRandomId"),
        "color": "ffededed",
        "deviceSessionId": cd_str(s, "DeviceId"),
        "globalMultiplayerCorrelationId": "",
        "id": id.parse::<i64>().unwrap_or(0),
        "name": s.identity.display_name,
        "pfid": if s.identity.authenticated { cd_str(s, "PlayFabId") } else { String::new() },
        "randomId": s.client.raw.get("ClientRandomId").and_then(|v| v.as_i64()).unwrap_or(0),
        "split-screen-player": false,
        "uuid": s.identity.uuid,
        "xuid": s.identity.xuid,
    })
}

fn script_id(s: &Session) -> String {
    super::st(|st| st.id_of.get(&s.runtime_id).cloned()).flatten().unwrap_or_default()
}

fn push_event(id: &str, msg: String) -> Option<()> {
    super::st(|st| st.queue.push(super::Ev::ScriptEvent { id: id.into(), msg, source: Default::default() }))
}

/// コマンドの返事を文字にする（BDS の en_US の文）
fn out_text(o: &commands::Out) -> String {
    o.msgs.iter().map(|(k, _, p)| crate::java::lang::text(k, p)).collect::<Vec<_>>().join("\n")
}

/// host/core.rs の console から。`bds_enhancer:` で始まる行なら受けて true
pub(crate) fn on_log(msg: &str) -> bool {
    if !enabled() {
        return false;
    }
    let Some(j) = msg.strip_prefix("bds_enhancer:") else { return false };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(j.trim()) else {
        eprintln!("bds_enhancer: 読めない: {}", j.chars().take(200).collect::<String>());
        return true;
    };
    let action = v["action"].as_str().unwrap_or("");
    let p = &v["payload"];
    let s = |k: &str| p[k].as_str().unwrap_or("").to_string();
    match action {
        "getplayer" => {
            let name = s("name");
            let info = super::with_w(|w| find(w, &name).map(|(_, se)| (cd_str(se, "DeviceId"), script_id(se), se.identity.xuid.clone())));
            if let Some(Some((dev, id, xuid))) = info {
                // 欄の並びは BDS と同じ（名前の順）
                let m = format!("{{\"deviceId\":{},\"id\":{},\"name\":{},\"xuid\":{}}}", serde_json::json!(dev), serde_json::json!(id), serde_json::json!(name), serde_json::json!(xuid));
                if push_event("system:playerinfo", m).is_none() {
                    eprintln!("bds_enhancer: getplayer {name}: 返事を積めなかった（スクリプトの状態を借りられない）");
                }
            } else {
                eprintln!("bds_enhancer: getplayer {name}: その名前の人が見つからない（{:?}）", info.is_some());
            }
        }
        "execute" => {
            let cmd = s("command");
            let want = p["result"].as_bool().unwrap_or(false);
            if cmd.trim() == "listd" {
                // BDS の listd は list と同じ 2 行のあとに「###* {json}」「 *###」を出す（12/8 BDS で確かめた）
                let (list_text, line) = super::with_w(|w| {
                    let mut o = commands::Out::default();
                    commands::run_line(w, &super::host::server_ctx_pub(0), "list", &mut o);
                    let list: Vec<_> = w.sessions.values().filter(|se| se.state == State::InGame).map(|se| listd_entry(se, &script_id(se))).collect();
                    (out_text(&o), serde_json::json!({"command": "listd", "result": list}).to_string())
                })
                .unwrap_or_default();
                let ts = now_log();
                eprintln!("[{ts} INFO] {list_text}\n###* {line}\n *###");
                if want {
                    push_event("bds_enhancer:result", serde_json::json!({"command": cmd, "result_message": format!("[{ts} INFO] {list_text}\n###* {line}\n *###"), "count": 0, "end": true}).to_string());
                }
                return true;
            }
            let text = super::with_w(|w| {
                let mut o = commands::Out::default();
                commands::run_line(w, &super::host::server_ctx_pub(0), &cmd, &mut o);
                out_text(&o)
            })
            .unwrap_or_default();
            if want {
                let rm = if text.is_empty() { String::new() } else { format!("[{} INFO] {text}", now_log()) };
                push_event("bds_enhancer:result", serde_json::json!({"command": cmd, "result_message": rm, "count": 0, "end": true}).to_string());
            }
        }
        "transfer" => {
            let (name, host) = (s("player"), s("host"));
            let port = p["port"].as_f64().or_else(|| p["port"].as_str().and_then(|x| x.parse().ok())).unwrap_or(19132.0) as u16;
            super::with_w(|w| {
                if let Some((c, _)) = find(w, &name) {
                    if crate::java::is_java(c) {
                        crate::java::request_transfer(c, &host, port);
                    } else {
                        w.out.push(c, crate::proto::packets::transfer(&host, port));
                    }
                }
            });
        }
        "kick" => {
            let (name, reason) = (s("player"), s("reason"));
            super::with_w(|w| {
                let line = if reason.is_empty() { format!("kick \"{name}\"") } else { format!("kick \"{name}\" {reason}") };
                let mut o = commands::Out::default();
                commands::run_line(w, &super::host::server_ctx_pub(0), &line, &mut o);
            });
        }
        "stop" | "reload" => {
            super::with_w(|w| {
                let mut o = commands::Out::default();
                commands::run_line(w, &super::host::server_ctx_pub(0), action, &mut o);
            });
        }
        "executeshell" => {
            eprintln!("bds_enhancer: executeshell は karo では動かさない（{}）", s("main_command"));
        }
        _ => eprintln!("bds_enhancer: 知らない action {action}"),
    }
    true
}
